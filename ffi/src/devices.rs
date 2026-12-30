// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use ferry_core::{DeviceManager, DeviceWatch, Farewell, Previews, Session, WifiPhones};
use futures_util::stream::{self, AbortHandle, Abortable, BoxStream};
use futures_util::{StreamExt, lock};

use crate::error::DeviceError;
use crate::preview::CorePreviews;
use crate::queue::{self, CoreQueue, MacFolders};
use crate::requests::{DropElsewhere, Requests, Turns};
use crate::session::CoreSession;
use crate::transfer::QueueOpenError;
use crate::types::{DeviceId, DeviceSnapshot};

/// Finds devices and keeps them open. Create one for the whole app.
#[derive(uniffi::Object)]
pub struct CoreDevices {
    manager: DropElsewhere<Arc<DeviceManager>>,
    /// Phones over Wi-Fi. There are none before the app names some, see `CoreWifi`.
    pub(crate) wifi: WifiPhones,
    pub(crate) requests: Arc<Requests>,
    /// Shared by all windows. Starts when the first one asks.
    watch: Mutex<Option<Arc<DeviceWatch>>>,
    /// The one queue of the app, once it was opened. Kept until the app is gone, so that
    /// `shut_down` can always wait for it.
    queue: Arc<Mutex<Option<Arc<queue::Inner>>>>,
    /// The previews of the app, once they were asked for.
    previews: Mutex<Option<Arc<Previews>>>,
    /// The queue of requests of each open session. The core returns the same session every time.
    turns: Mutex<Vec<(Weak<Session>, Arc<Turns>)>>,
}

impl CoreDevices {
    /// The watch that all share, or `None` if the app quits.
    fn watch(&self) -> Result<Option<Arc<DeviceWatch>>, DeviceError> {
        let mut current = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        // Asked under the lock, so that `shut_down` can't miss a new watch.
        if self.requests.is_quitting() {
            return Ok(None);
        }
        let working = current.take_if(|watch| !watch.has_failed());
        let watch = if let Some(watch) = working {
            watch
        } else {
            // A queue would wait for the old watch for ever.
            if let Some(queue) = &*queue::lock(&self.queue) {
                queue.stop();
            }
            Arc::new(self.manager.watch()?)
        };
        *current = Some(Arc::clone(&watch));
        Ok(Some(watch))
    }

    /// Stops the queue, if there is one, and waits until it uses no device any more.
    async fn finish_queue(&self) {
        let queue = queue::lock(&self.queue).clone();
        if let Some(queue) = queue {
            queue.finish().await;
        }
    }

    fn turns(&self, session: &Arc<Session>) -> Arc<Turns> {
        let mut all = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|(session, _)| session.strong_count() > 0);
        let known = all
            .iter()
            .find(|(known, _)| known.as_ptr() == Arc::as_ptr(session));
        if let Some((_, turns)) = known {
            return Arc::clone(turns);
        }
        let turns = Arc::default();
        all.push((Arc::downgrade(session), Arc::clone(&turns)));
        turns
    }
}

#[uniffi::export]
impl CoreDevices {
    /// Does nothing yet. The first call to `updates` looks for devices.
    #[uniffi::constructor]
    #[expect(clippy::new_without_default, reason = "Swift can't use `Default`")]
    #[must_use]
    pub fn new() -> Self {
        #[cfg(not(any(test, feature = "virtual-phone")))]
        let manager = DeviceManager::new();
        // A test must never open a phone that somebody is using with this Mac.
        #[cfg(any(test, feature = "virtual-phone"))]
        let manager = DeviceManager::for_virtual_phones();
        let wifi = WifiPhones::default();
        let manager = manager.with_wifi(wifi.clone());
        Self {
            manager: DropElsewhere::new(Arc::new(manager)),
            wifi,
            requests: Arc::default(),
            watch: Mutex::default(),
            queue: Arc::default(),
            previews: Mutex::default(),
            turns: Mutex::default(),
        }
    }

    /// Follows the devices, for one reader. The first snapshot is the current state.
    /// Returns `None` when the app quits.
    ///
    /// # Errors
    ///
    /// Returns `Discovery` if the system can't start a thread.
    pub fn updates(&self) -> Result<Option<Arc<CoreUpdates>>, DeviceError> {
        let watch = self.watch()?;
        Ok(watch.map(|watch| Arc::new(CoreUpdates::new(watch))))
    }

    /// Opens the transfer queue, with everything that wasn't finished when the app quit.
    /// That continues by itself once its device is ready, unless it was paused.
    ///
    /// `folder` holds the files of the queue, and is created if necessary. If a queue has
    /// failed, call this again.
    ///
    /// `passage` is a folder of the app that copies only pass through, on their way to a
    /// place that the queue doesn't know. Nothing can be moved there, only copied.
    ///
    /// # Errors
    ///
    /// Returns why the queue can't be used. Its files are then as before.
    pub async fn open_queue(
        &self,
        folder: String,
        folders: Arc<dyn MacFolders>,
        passage: String,
    ) -> Result<CoreQueue, QueueOpenError> {
        let watch = self.watch().map_err(|_| QueueOpenError::Internal)?;
        let watch = watch.ok_or(QueueOpenError::Internal)?;
        let manager = Arc::clone(&self.manager);
        let slot = Arc::clone(&self.queue);
        let requests = Arc::clone(&self.requests);
        let opened = self.requests.run(async move {
            // Lets go of the file, unless something still copies.
            let old = queue::lock(&slot).take();
            let is_again = old.is_some();
            if let Some(old) = old {
                old.finish().await;
            }
            let queue = queue::Inner::open(
                folder.as_ref(),
                &folders,
                passage.as_ref(),
                &manager,
                watch,
                requests,
                is_again,
            )?;
            *queue::lock(&slot) = Some(Arc::clone(&queue));
            CoreQueue::new(queue)
        });
        opened.await?
    }

    /// The previews of the app. `folder` is its folder for caches. The first call decides
    /// which one is used. Nothing is loaded any more once the app quits.
    #[must_use]
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn previews(&self, folder: String) -> CorePreviews {
        let mut current = queue::lock(&self.previews);
        let previews = current.get_or_insert_with(|| Arc::new(Previews::new(folder.as_ref())));
        // Asked under the lock, so that `shut_down` can't miss new ones.
        if self.requests.is_quitting() {
            previews.stop();
        }
        CorePreviews::new(Arc::clone(previews), Arc::clone(&self.requests))
    }

    /// Checks all devices now, for "Try Again". Returns the number that the `checks`
    /// of a device reach once it was checked, or 0 if nobody follows the devices.
    pub fn check_now(&self) -> u64 {
        if self.requests.is_quitting() {
            return 0;
        }
        let watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        watch.as_ref().map_or(0, |watch| watch.check_now())
    }

    /// Returns the device's session, opening the device first if necessary.
    ///
    /// Call it only for a device whose status is `Ready`. That one is usually open
    /// already. Calls for a device that doesn't answer wait for each other, up to 30
    /// seconds each, also if nobody is interested in the result any more.
    ///
    /// # Errors
    ///
    /// Returns why the device can't be opened.
    pub async fn open(&self, id: Arc<DeviceId>) -> Result<CoreSession, DeviceError> {
        let manager = Arc::clone(&self.manager);
        let opened = self
            .requests
            .run(async move { manager.open(&id.0).await })
            .await?;
        let session = opened?;
        let turns = self.turns(&session);
        Ok(CoreSession::new(session, Arc::clone(&self.requests), turns))
    }

    /// Ends the device's session, so that it can be unplugged or used by another app.
    /// It is left alone until it is plugged in again or opened.
    ///
    /// # Errors
    ///
    /// Returns `Internal` if it isn't known whether the device was closed, or
    /// `Disconnected` while the app quits.
    pub async fn close(&self, id: Arc<DeviceId>) -> Result<(), DeviceError> {
        let manager = Arc::clone(&self.manager);
        let wifi = self.wifi.clone();
        self.requests
            .run(async move {
                manager.close(&id.0).await;
                // Nobody unplugs a phone without a cable. So it is told, and is away then.
                wifi.disconnect(&id.0, Farewell::Stopped);
                manager.has_disconnected(&id.0);
            })
            .await?;
        Ok(())
    }

    /// Lets nothing new begin and waits until everything that runs has ended,
    /// including changes that wait for others.
    ///
    /// Copies come first. They stop where they are, and continue after the next start.
    ///
    /// There is no limit. Most requests fail after 30 seconds if the phone doesn't
    /// answer, but it may take as long as it wants to delete or move something. So the
    /// user must be able to give up. This can be called again after that.
    pub async fn shut_down(&self) {
        let mut finish = Box::pin(self.requests.finish());
        // Polled once, so that nothing can begin from here on.
        let finished = futures_util::poll!(&mut finish);
        // Previews come before the copies, because they need only a moment.
        let previews = queue::lock(&self.previews).clone();
        if let Some(previews) = &previews {
            previews.stop();
        }
        self.finish_queue().await;
        let watch = self
            .watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(watch) = watch {
            watch.stop();
            while watch.next(0).await.is_some() {}
        }
        if finished.is_pending() {
            finish.await;
        }
        // One that was just being opened.
        self.finish_queue().await;
        if let Some(previews) = previews {
            previews.stopped().await;
        }
    }
}

/// The snapshots for one reader, such as a window.
#[derive(uniffi::Object)]
pub struct CoreUpdates {
    pub(crate) watch: Arc<DeviceWatch>,
    /// Locked while someone waits, so a second caller gets the snapshot after that.
    snapshots: lock::Mutex<Abortable<BoxStream<'static, ferry_core::DeviceSnapshot>>>,
    end: AbortHandle,
}

impl CoreUpdates {
    fn new(watch: Arc<DeviceWatch>) -> Self {
        let snapshots = stream::unfold((Arc::clone(&watch), 0), async |(watch, last)| {
            let snapshot = watch.next(last).await?;
            let revision = snapshot.revision;
            Some((snapshot, (watch, revision)))
        });
        let (snapshots, end) = stream::abortable(snapshots.boxed());
        Self {
            watch,
            snapshots: lock::Mutex::new(snapshots),
            end,
        }
    }
}

#[uniffi::export]
impl CoreUpdates {
    /// Waits for the next snapshot. Changes that happen between two calls are
    /// combined. Returns `None` after `cancel`, or when the app quits.
    ///
    /// This only waits, so it needs no thread and can be cancelled at any time.
    ///
    /// # Errors
    ///
    /// Returns `Internal` if following the devices failed because of a mistake in
    /// Freight Commander. `updates` then starts afresh.
    pub async fn next(&self) -> Result<Option<DeviceSnapshot>, DeviceError> {
        let snapshot = self.snapshots.lock().await.next().await;
        if snapshot.is_none() && !self.end.is_aborted() && self.watch.has_failed() {
            return Err(DeviceError::Internal);
        }
        Ok(snapshot.map(Into::into))
    }

    /// Ends the waiting of this reader, now and in future. Others go on.
    pub fn cancel(&self) {
        self.end.abort();
    }
}
