// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::{Arc, Mutex, PoisonError};

use futures_util::stream::{self, AbortHandle, Abortable, BoxStream};
use futures_util::{StreamExt, lock};
use tether_core::{DeviceManager, DeviceWatch};

use crate::error::DeviceError;
use crate::requests::{DropElsewhere, Requests};
use crate::session::CoreSession;
use crate::types::{DeviceId, DeviceSnapshot};

/// Finds devices and keeps them open. Create one for the whole app.
#[derive(uniffi::Object)]
pub struct CoreDevices {
    manager: DropElsewhere<Arc<DeviceManager>>,
    requests: Arc<Requests>,
    /// Shared by all windows. Starts when the first one asks.
    watch: Mutex<Option<Arc<DeviceWatch>>>,
}

#[uniffi::export]
impl CoreDevices {
    /// Does nothing yet. The first call to `updates` looks for devices.
    #[uniffi::constructor]
    #[expect(clippy::new_without_default, reason = "Swift can't use `Default`")]
    #[must_use]
    pub fn new() -> Self {
        Self {
            manager: DropElsewhere::new(Arc::new(DeviceManager::new())),
            requests: Arc::default(),
            watch: Mutex::default(),
        }
    }

    /// Follows the devices, for one reader. The first snapshot is the current state.
    ///
    /// # Errors
    ///
    /// Returns `Discovery` if the system can't start a thread, or `Disconnected`
    /// while the app quits.
    pub fn updates(&self) -> Result<CoreUpdates, DeviceError> {
        let mut current = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        // Asked under the lock, so that `shut_down` can't miss a new watch.
        if self.requests.is_quitting() {
            return Err(DeviceError::Disconnected);
        }
        let working = current.take_if(|watch| !watch.has_failed());
        let watch = match working {
            Some(watch) => watch,
            None => Arc::new(self.manager.watch()?),
        };
        *current = Some(Arc::clone(&watch));
        Ok(CoreUpdates::new(watch))
    }

    /// Checks all devices now, for "Try Again". Returns the number that the `checks`
    /// of a device reach once it was checked, or 0 if nobody follows the devices.
    pub fn check_now(&self) -> u64 {
        let watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        watch.as_ref().map_or(0, |watch| watch.check_now())
    }

    /// Returns the device's session, opening the device first if necessary.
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
        Ok(CoreSession::new(opened?, Arc::clone(&self.requests)))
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
        self.requests
            .run(async move { manager.close(&id.0).await })
            .await?;
        Ok(())
    }

    /// Lets nothing new begin and waits until everything that runs has ended. That
    /// takes up to 30 seconds if a phone doesn't answer.
    pub async fn shut_down(&self) {
        let mut finish = Box::pin(self.requests.finish());
        // Polled once, so that nothing can begin from here on.
        let finished = futures_util::poll!(&mut finish);
        let watch = self
            .watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(watch) = watch {
            watch.stop();
            while watch.next(0).await.is_some() {}
        }
        if finished.is_pending() {
            finish.await;
        }
    }
}

/// The snapshots for one reader, such as a window.
#[derive(uniffi::Object)]
pub struct CoreUpdates {
    watch: Arc<DeviceWatch>,
    /// Locked while someone waits, so a second caller gets the snapshot after that.
    snapshots: lock::Mutex<Abortable<BoxStream<'static, tether_core::DeviceSnapshot>>>,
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
    /// Tether. `updates` then starts afresh.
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
