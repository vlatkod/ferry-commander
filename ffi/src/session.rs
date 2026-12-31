// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use ferry_core::{Listing, Session};
use futures_util::lock;

use crate::error::{ChangeError, DeviceError};
use crate::requests::{Cancellation, DropElsewhere, Requests, Turns};
use crate::types::{
    Abilities, DeviceDate, DevicePath, DeviceStorage, EntryKind, FolderPage, StorageId,
};

/// An open connection to one device.
///
/// Everything that was started is finished, even if this object or the task that
/// waits is gone by then. Requests to one device begin in the order they were made.
#[derive(uniffi::Object)]
pub struct CoreSession {
    session: DropElsewhere<Arc<Session>>,
    requests: Arc<Requests>,
    /// Shared with every other `CoreSession` for the same `session`.
    turns: Arc<Turns>,
}

/// Withdraws a request that only reads, as long as it is waiting for others to end.
///
/// UniFFI doesn't tell Rust about a cancelled task. Without this, reads that nobody
/// wants any more would still be carried out, and the wanted one would wait for them.
#[derive(uniffi::Object)]
pub struct CoreCancellation(pub(crate) Cancellation);

#[uniffi::export]
impl CoreCancellation {
    /// For one request.
    #[uniffi::constructor]
    #[expect(clippy::new_without_default, reason = "Swift can't use `Default`")]
    #[must_use]
    pub fn new() -> Self {
        Self(Cancellation::new())
    }

    /// If the request hasn't begun, it never will, and it returns `Internal`. If it
    /// has, it goes on.
    pub fn cancel(&self) {
        self.0.cancel();
    }
}

/// Stops deleting in the middle of a folder.
#[derive(Default, uniffi::Object)]
pub struct CoreStop(ferry_core::Stop);

#[uniffi::export]
impl CoreStop {
    /// For any number of items that are deleted together.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks to stop. This can't be taken back. What is deleted stays deleted.
    pub fn stop(&self) {
        self.0.stop();
    }

    /// Whether somebody has asked for it.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.0.is_stopped()
    }
}

impl CoreSession {
    pub(crate) fn new(session: Arc<Session>, requests: Arc<Requests>, turns: Arc<Turns>) -> Self {
        Self {
            session: DropElsewhere::new(session),
            requests,
            turns,
        }
    }

    pub(crate) fn session(&self) -> &Arc<Session> {
        &self.session
    }

    async fn read<T, F>(
        &self,
        cancellation: &CoreCancellation,
        request: impl FnOnce(Arc<Session>) -> F,
    ) -> Result<T, DeviceError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, ferry_core::Error>> + Send + 'static,
    {
        let request = request(Arc::clone(&self.session));
        let result = self.requests.read(&self.turns, &cancellation.0, request);
        Ok(result.await??)
    }

    async fn change<F>(&self, change: impl FnOnce(Arc<Session>) -> F) -> Result<(), ChangeError>
    where
        F: Future<Output = Result<(), ferry_core::ChangeError>> + Send + 'static,
    {
        let change = change(Arc::clone(&self.session));
        Ok(self.requests.change(&self.turns, change).await??)
    }
}

#[uniffi::export]
impl CoreSession {
    /// Reads the storages with their current free space. The list is never empty.
    ///
    /// # Errors
    ///
    /// Returns `NotReady` if the device is locked, or why it can't be read.
    pub async fn storages(
        &self,
        cancellation: Arc<CoreCancellation>,
    ) -> Result<Vec<DeviceStorage>, DeviceError> {
        let storages = self
            .read(&cancellation, async move |session| session.storages().await)
            .await?;
        Ok(storages.into_iter().map(Into::into).collect())
    }

    /// Reads what can be changed on a storage.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` if there is no such storage, or why it can't be read.
    pub async fn abilities(
        &self,
        storage: Arc<StorageId>,
        cancellation: Arc<CoreCancellation>,
    ) -> Result<Abilities, DeviceError> {
        let abilities = self
            .read(&cancellation, async move |session| {
                session.abilities(storage.0).await
            })
            .await?;
        Ok(abilities.into())
    }

    /// Starts reading a folder.
    ///
    /// # Errors
    ///
    /// Returns why the path can't be read as a folder.
    pub async fn list(
        &self,
        storage: Arc<StorageId>,
        folder: Arc<DevicePath>,
        cancellation: Arc<CoreCancellation>,
    ) -> Result<CoreListing, DeviceError> {
        let listing = self
            .read(&cancellation, async move |session| {
                session.list(storage.0, &folder.0).await
            })
            .await?;
        Ok(CoreListing {
            listing: DropElsewhere::new(Arc::new(lock::Mutex::new(listing))),
            requests: Arc::clone(&self.requests),
            turns: Arc::clone(&self.turns),
        })
    }

    /// Creates a folder in `parent`.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't created, or `Unknown`.
    pub async fn create_folder(
        &self,
        storage: Arc<StorageId>,
        parent: Arc<DevicePath>,
        name: String,
    ) -> Result<(), ChangeError> {
        self.change(async move |session| session.create_folder(storage.0, &parent.0, &name).await)
            .await
    }

    /// Renames a file or folder.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't renamed, or `Unknown`.
    pub async fn rename(
        &self,
        storage: Arc<StorageId>,
        path: Arc<DevicePath>,
        name: String,
    ) -> Result<(), ChangeError> {
        self.change(async move |session| session.rename(storage.0, &path.0, &name).await)
            .await
    }

    /// Moves a file or folder into another folder of the same storage.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't moved, or `Unknown`.
    pub async fn move_item(
        &self,
        storage: Arc<StorageId>,
        path: Arc<DevicePath>,
        into: Arc<DevicePath>,
    ) -> Result<(), ChangeError> {
        self.change(async move |session| session.move_item(storage.0, &path.0, &into.0).await)
            .await
    }

    /// Deletes a file, or a folder with everything in it. It can't be recovered.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't deleted, `PartlyDeleted` or `Unknown`.
    pub async fn delete(
        &self,
        storage: Arc<StorageId>,
        path: Arc<DevicePath>,
    ) -> Result<(), ChangeError> {
        self.change(async move |session| session.delete(storage.0, &path.0).await)
            .await
    }

    /// Like `delete`, but only if the item still has this kind, size and date. For an item
    /// that the user chose from a list, which can be out of date.
    ///
    /// Over Wi-Fi, `stop` works in the middle of a folder. Over USB, a phone deletes a folder in
    /// one step, so it only keeps the next one from beginning.
    ///
    /// # Errors
    ///
    /// The same, `Stopped`, and `Changed` if the item is another one by now.
    pub async fn delete_seen(
        &self,
        storage: Arc<StorageId>,
        path: Arc<DevicePath>,
        kind: EntryKind,
        modified: Option<DeviceDate>,
        stop: Arc<CoreStop>,
    ) -> Result<(), ChangeError> {
        let looks = (kind.into(), modified.map(Into::into));
        self.change(async move |session| {
            session
                .delete_seen(storage.0, &path.0, looks, &stop.0)
                .await
        })
        .await
    }
}

/// The contents of one folder, read page by page. Other requests get their turn
/// between two pages.
#[derive(uniffi::Object)]
pub struct CoreListing {
    /// Locked while a page is read. Two callers get two different pages.
    listing: DropElsewhere<Arc<lock::Mutex<Listing>>>,
    requests: Arc<Requests>,
    turns: Arc<Turns>,
}

#[uniffi::export]
impl CoreListing {
    /// Reads the next page. A page belongs to whoever asked for it, so there should
    /// be one reader, and it should stop for good if it doesn't wait for a page.
    ///
    /// # Errors
    ///
    /// Returns why the device can't be read any further. The listing is then over,
    /// and what it returned so far is incomplete.
    pub async fn next_page(
        &self,
        cancellation: Arc<CoreCancellation>,
    ) -> Result<FolderPage, DeviceError> {
        let listing = Arc::clone(&self.listing);
        let page = self
            .requests
            .read(&self.turns, &cancellation.0, async move {
                let mut listing = listing.lock().await;
                let entries = listing.next_page().await?;
                Ok(FolderPage {
                    is_last: entries.is_none(),
                    entries: entries.into_iter().flatten().map(Into::into).collect(),
                    unreadable: listing.unreadable() as u64,
                })
            });
        page.await?
    }
}

#[cfg(test)]
impl CoreSession {
    /// Panics while the core is in the middle of a change.
    pub(crate) async fn panic_during_a_change(
        &self,
        path: Arc<DevicePath>,
    ) -> crate::requests::Lost {
        use futures_util::FutureExt;

        let session = Arc::clone(&self.session);
        let request = self.requests.change(&self.turns, async move {
            let storage = session.storages().await.unwrap()[0].id;
            let mut change = Box::pin(session.delete(storage, &path.0));
            assert!((&mut change).now_or_never().is_none(), "not in the middle");
            panic!("this panic is part of the test")
        });
        request.await.unwrap_err()
    }
}
