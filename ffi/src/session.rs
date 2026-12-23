// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use futures_util::lock;
use tether_core::{Listing, Session};

use crate::error::{ChangeError, DeviceError};
use crate::requests::{DropElsewhere, Requests};
use crate::types::{Abilities, DevicePath, DeviceStorage, FolderPage, StorageId};

/// An open connection to one device.
///
/// Everything that was started is finished, even if this object or the task that
/// waits is gone by then.
#[derive(uniffi::Object)]
pub struct CoreSession {
    session: DropElsewhere<Arc<Session>>,
    requests: Arc<Requests>,
}

impl CoreSession {
    pub(crate) fn new(session: Arc<Session>, requests: Arc<Requests>) -> Self {
        Self {
            session: DropElsewhere::new(session),
            requests,
        }
    }

    async fn read<T, F>(&self, request: impl FnOnce(Arc<Session>) -> F) -> Result<T, DeviceError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, tether_core::Error>> + Send + 'static,
    {
        let request = request(Arc::clone(&self.session));
        Ok(self.requests.run(request).await??)
    }

    async fn change<F>(&self, change: impl FnOnce(Arc<Session>) -> F) -> Result<(), ChangeError>
    where
        F: Future<Output = Result<(), tether_core::ChangeError>> + Send + 'static,
    {
        let change = change(Arc::clone(&self.session));
        Ok(self.requests.run(change).await??)
    }
}

#[uniffi::export]
impl CoreSession {
    /// Reads the storages with their current free space. The list is never empty.
    ///
    /// # Errors
    ///
    /// Returns `NotReady` if the device is locked, or why it can't be read.
    pub async fn storages(&self) -> Result<Vec<DeviceStorage>, DeviceError> {
        let storages = self
            .read(async move |session| session.storages().await)
            .await?;
        Ok(storages.into_iter().map(Into::into).collect())
    }

    /// Reads what can be changed on a storage.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` if there is no such storage, or why it can't be read.
    pub async fn abilities(&self, storage: Arc<StorageId>) -> Result<Abilities, DeviceError> {
        let abilities = self
            .read(async move |session| session.abilities(storage.0).await)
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
    ) -> Result<CoreListing, DeviceError> {
        let listing = self
            .read(async move |session| session.list(storage.0, &folder.0).await)
            .await?;
        Ok(CoreListing {
            listing: DropElsewhere::new(Arc::new(lock::Mutex::new(listing))),
            requests: Arc::clone(&self.requests),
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
}

/// The contents of one folder, read page by page.
#[derive(uniffi::Object)]
pub struct CoreListing {
    /// Locked while a page is read. Two callers get two different pages.
    listing: DropElsewhere<Arc<lock::Mutex<Listing>>>,
    requests: Arc<Requests>,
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
    pub async fn next_page(&self) -> Result<FolderPage, DeviceError> {
        let listing = Arc::clone(&self.listing);
        let page = self.requests.run(async move {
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
        let request = self.requests.run(async move {
            let storage = session.storages().await.unwrap()[0].id;
            let mut change = Box::pin(session.delete(storage, &path.0));
            assert!((&mut change).now_or_never().is_none(), "not in the middle");
            panic!("this panic is part of the test")
        });
        request.await.unwrap_err()
    }
}
