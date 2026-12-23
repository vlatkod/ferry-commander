// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::transport::{Connection, Item, Items, ObjectId};
use crate::{DevicePath, Entry, EntryKind, Error, Storage, StorageId};

/// Items in one page of a listing. A phone that has to describe files one by one
/// needs about a second for this many.
const PAGE_SIZE: usize = 200;

/// A folder as the device knows it. `None` is the top of the storage.
type Folder = (StorageId, Option<ObjectId>);

/// An open connection to one device, from
/// [`DeviceManager::open`](crate::DeviceManager::open).
///
/// It can be used from several tasks at once. The device then handles their
/// requests one after another.
///
/// Let a running request finish instead of dropping its future: some phones stop
/// answering when a request is abandoned. Between two requests, such as two pages
/// of a [`Listing`], stopping is always safe.
pub struct Session {
    connection: Box<dyn Connection>,
    open: AtomicBool,
    /// Items seen in each folder, so that a path is looked up without reading
    /// every folder along it again.
    ///
    /// The device can delete items or renumber them at any time, so this is only
    /// a hint: a failed lookup is repeated with fresh data.
    seen: Mutex<HashMap<Folder, HashMap<String, Seen>>>,
}

#[derive(Clone, Copy)]
struct Seen {
    object: ObjectId,
    is_folder: bool,
    /// Another item in the folder has the same name.
    is_duplicate: bool,
}

impl Session {
    pub(crate) fn new(connection: Box<dyn Connection>) -> Self {
        Self {
            connection,
            open: AtomicBool::new(true),
            seen: Mutex::default(),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    pub(crate) async fn close(&self) {
        self.open.store(false, Ordering::Release);
        self.connection.close().await;
    }

    /// Reads the storages with their current free space. The list is never empty.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotReady`] if the device shares no storage, which usually
    /// means it is locked.
    pub async fn storages(&self) -> Result<Vec<Storage>, Error> {
        let storages = self.check(self.connection.storages().await)?;
        if storages.is_empty() {
            return Err(Error::NotReady);
        }
        Ok(storages)
    }

    /// Starts reading a folder. [`Listing::next_page`] returns its contents.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotFound`] or [`Error::NotAFolder`] if the path doesn't
    /// lead to a folder, [`Error::DuplicateName`] if it could mean several, or
    /// another error if the device can't be read.
    pub async fn list(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
    ) -> Result<Listing, Error> {
        let mut listing = self.start_at(storage, path).await;
        if matches!(listing, Err(Error::Changed)) {
            // An ID was out of date. Phones can renumber everything at once, so
            // none of them can be trusted.
            self.seen().clear();
            listing = self.start_at(storage, path).await;
        }
        if matches!(listing, Err(Error::NotFound | Error::AccessDenied)) {
            // A phone that was locked in the meantime may answer like this too.
            self.storages().await?;
        }
        listing
    }

    async fn start_at(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
    ) -> Result<Listing, Error> {
        let mut folder = (storage, None);
        for name in path.components() {
            folder.1 = Some(self.subfolder(folder, name).await?);
        }
        self.start(folder).await
    }

    /// Finds a folder by name, and reads its parent only if necessary.
    async fn subfolder(self: &Arc<Self>, parent: Folder, name: &str) -> Result<ObjectId, Error> {
        if let Some(seen) = self.lookup(parent, name)
            && seen.is_folder
            && !seen.is_duplicate
        {
            return Ok(seen.object);
        }

        // It may be new, or have changed since it was last seen.
        let mut listing = self.start(parent).await?;
        while listing.next_page().await?.is_some() {}
        match self.lookup(parent, name) {
            Some(seen) if seen.is_duplicate => Err(Error::DuplicateName),
            Some(seen) if seen.is_folder => Ok(seen.object),
            Some(_) => Err(Error::NotAFolder),
            None if listing.unreadable() > 0 => Err(unreadable()),
            None => Err(Error::NotFound),
        }
    }

    async fn start(self: &Arc<Self>, folder: Folder) -> Result<Listing, Error> {
        let items = self.check(self.connection.list(folder.0, folder.1).await)?;
        self.seen().insert(folder, HashMap::new());
        Ok(Listing {
            session: Arc::clone(self),
            folder,
            items: Some(items),
            is_empty: true,
            unreadable: 0,
        })
    }

    fn lookup(&self, folder: Folder, name: &str) -> Option<Seen> {
        self.seen().get(&folder)?.get(name).copied()
    }

    fn remember(&self, folder: Folder, object: ObjectId, entry: &Entry) {
        self.seen()
            .entry(folder)
            .or_default()
            .entry(entry.name.clone())
            .and_modify(|seen| seen.is_duplicate |= seen.object != object)
            .or_insert(Seen {
                object,
                is_folder: entry.kind == EntryKind::Folder,
                is_duplicate: false,
            });
    }

    fn seen(&self) -> MutexGuard<'_, HashMap<Folder, HashMap<String, Seen>>> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends the session if the device is gone, so that it can be opened again.
    fn check<T>(&self, result: Result<T, Error>) -> Result<T, Error> {
        if matches!(result, Err(Error::Disconnected)) {
            self.open.store(false, Ordering::Release);
            self.connection.release();
        }
        result
    }
}

/// The contents of one folder, delivered in pages.
///
/// To stop early, drop it between two pages.
pub struct Listing {
    session: Arc<Session>,
    folder: Folder,
    /// `None` once everything has been read or an error ended the listing.
    items: Option<Box<dyn Items>>,
    is_empty: bool,
    unreadable: usize,
}

impl Listing {
    /// Reads the next page, in the device's own order. `None` means the folder is
    /// complete.
    ///
    /// # Errors
    ///
    /// Returns an error if the device can't be read any further. The listing is
    /// then over, and what it returned so far is incomplete.
    pub async fn next_page(&mut self) -> Result<Option<Vec<Entry>>, Error> {
        let mut page = Vec::new();
        while let Some(items) = &mut self.items
            && page.len() < PAGE_SIZE
        {
            match items.next().await {
                Some(Ok(Item::Known(object, entry))) => {
                    self.session.remember(self.folder, object, &entry);
                    self.is_empty = false;
                    page.push(entry);
                }
                Some(Ok(Item::Unreadable)) => self.unreadable += 1,
                Some(Err(error)) => {
                    self.items = None;
                    return self.session.check(Err(error));
                }
                None => {
                    self.items = None;
                    // Showing this as an empty folder would look like data loss.
                    if self.is_empty && self.unreadable > 0 {
                        return Err(unreadable());
                    }
                }
            }
        }
        Ok((!page.is_empty()).then_some(page))
    }

    /// How many items the device listed but couldn't describe, so far. They are
    /// missing from the pages, so the folder must not be treated as complete, for
    /// example when it is deleted after a copy.
    #[must_use]
    pub fn unreadable(&self) -> usize {
        self.unreadable
    }
}

fn unreadable() -> Error {
    Error::Device {
        detail: "the device could not describe the items in a folder".into(),
    }
}

#[cfg(test)]
mod tests {
    use futures_executor::block_on;

    use super::*;
    use crate::DeviceManager;
    use crate::fake::{FakePhone, STORAGE, file, folder};

    fn phone(folders: &[(Option<u64>, &[Item])]) -> (FakePhone, Arc<Session>) {
        let phone = FakePhone::default();
        phone.state().folders = folders
            .iter()
            .map(|(id, items)| (*id, items.to_vec()))
            .collect();
        let manager = DeviceManager::with_transport(Box::new(phone.clone()));
        let session = block_on(manager.open(&FakePhone::id())).unwrap();
        (phone, session)
    }

    fn names(session: &Arc<Session>, path: &str) -> Result<Vec<String>, Error> {
        block_on(async {
            let path = DevicePath::new(path)?;
            let mut listing = session.list(STORAGE, &path).await?;
            let mut names = Vec::new();
            while let Some(page) = listing.next_page().await? {
                names.extend(page.into_iter().map(|entry| entry.name));
            }
            Ok(names)
        })
    }

    #[test]
    fn a_known_path_is_opened_without_reading_its_parents_again() {
        let (phone, session) = phone(&[
            (None, &[folder(1, "DCIM")]),
            (Some(1), &[folder(2, "Camera")]),
            (Some(2), &[file(3, "a.jpg")]),
        ]);
        assert_eq!(names(&session, "/DCIM/Camera").unwrap(), ["a.jpg"]);
        assert_eq!(phone.state().lists, 3);
        assert_eq!(names(&session, "/DCIM/Camera").unwrap(), ["a.jpg"]);
        assert_eq!(phone.state().lists, 4);
    }

    #[test]
    fn renumbered_folders_are_found_again() {
        let (phone, session) = phone(&[
            (None, &[folder(1, "DCIM")]),
            (Some(1), &[folder(2, "Camera")]),
            (Some(2), &[]),
        ]);
        names(&session, "/DCIM/Camera").unwrap();

        phone.state().folders = [
            (None, vec![folder(11, "DCIM")]),
            (Some(11), vec![folder(12, "Camera")]),
            (Some(12), vec![file(13, "new.jpg")]),
        ]
        .into();
        assert_eq!(names(&session, "/DCIM/Camera").unwrap(), ["new.jpg"]);

        phone.state().folders = [(None, vec![])].into();
        assert_eq!(names(&session, "/DCIM/Camera"), Err(Error::NotFound));
    }

    #[test]
    fn a_name_shared_by_two_items_is_refused_as_a_path() {
        let (phone, session) = phone(&[
            (None, &[folder(1, "same"), folder(2, "same")]),
            (Some(1), &[]),
            (Some(2), &[]),
        ]);
        assert_eq!(names(&session, "/").unwrap(), ["same", "same"]);
        assert_eq!(names(&session, "/same"), Err(Error::DuplicateName));

        phone.state().folders.insert(None, vec![folder(2, "same")]);
        assert_eq!(names(&session, "/same"), Ok(vec![]));
    }

    #[test]
    fn unreadable_items_are_counted_and_never_look_like_an_empty_folder() {
        let (phone, session) = phone(&[(None, &[file(1, "a"), Item::Unreadable])]);
        block_on(async {
            let root = DevicePath::new("/").unwrap();
            let mut listing = session.list(STORAGE, &root).await.unwrap();
            assert_eq!(listing.next_page().await.unwrap().unwrap().len(), 1);
            assert_eq!(listing.next_page().await, Ok(None));
            assert_eq!(listing.unreadable(), 1);
        });
        // The missing item could be the one asked for.
        assert!(matches!(names(&session, "/b"), Err(Error::Device { .. })));

        phone.state().folders.insert(None, vec![Item::Unreadable]);
        assert!(matches!(names(&session, "/"), Err(Error::Device { .. })));
    }

    #[test]
    fn a_locked_phone_is_not_reported_as_a_missing_folder() {
        let (phone, session) = phone(&[(None, &[])]);
        phone.state().locked = true;
        assert_eq!(names(&session, "/"), Err(Error::NotReady));
        phone.state().locked = false;
        assert_eq!(names(&session, "/"), Ok(vec![]));
    }

    #[test]
    fn unplugging_ends_a_listing_with_an_error() {
        let many: Vec<_> = (1..=300).map(|id| file(id, &id.to_string())).collect();
        let (phone, session) = phone(&[(None, &many)]);
        block_on(async {
            let root = DevicePath::new("/").unwrap();
            let mut listing = session.list(STORAGE, &root).await.unwrap();
            assert_eq!(listing.next_page().await.unwrap().unwrap().len(), PAGE_SIZE);
            phone.state().broken = true;
            assert_eq!(listing.next_page().await, Err(Error::Disconnected));
        });
        assert!(!session.is_open());
        // Held on to, the phone couldn't be opened again.
        assert_eq!(phone.state().connected, 0);
    }
}
