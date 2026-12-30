// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::traffic::Traffic;
use crate::transport::{Address, Connection, Item, Items, ObjectId};
use crate::{DateTime, DeviceId, DevicePath, Entry, EntryKind, Error, Storage, StorageId};

/// Items in one page of a listing. A phone that has to describe files one by one
/// needs about a second for this many.
const PAGE_SIZE: usize = 200;

/// A folder as the device knows it. `None` is the top of the storage.
pub(crate) type Folder = (StorageId, Option<ObjectId>);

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
    device: DeviceId,
    own: DeviceId,
    /// `None` for the files of the phone that this program runs on.
    address: Option<Address>,
    connection: Box<dyn Connection>,
    open: AtomicBool,
    /// There is a better connection to the device. This one ends as soon as nobody uses it.
    leaving: AtomicBool,
    /// How many operations need it until they are done, or [`ENDED`] if there can be no more.
    users: AtomicUsize,
    /// Requests being made right now.
    pub(crate) requests: AtomicUsize,
    /// Those that others may overtake.
    pub(crate) in_background: AtomicUsize,
    /// The storages as last read, unless the device wasn't ready.
    storages: Mutex<Option<Vec<Storage>>>,
    /// The items of folders that were read to the end, so that a path is looked
    /// up without reading every folder along it again.
    ///
    /// The device can delete, rename and renumber items at any time, so this is
    /// only a hint. [`locate`](Self::locate) checks it before it is used.
    seen: Mutex<SeenFolders>,
    /// Held while something is changed, so that two changes can't both find
    /// the same name free.
    pub(crate) changing: futures_util::lock::Mutex<()>,
    /// What keeps the device from answering previews quickly.
    pub(crate) traffic: Traffic,
    players: AtomicUsize,
    /// Different for each connection.
    pub(crate) visit: u64,
    /// The temporary names of files that are being sent to the device right now.
    pub(crate) sending: Mutex<HashSet<String>>,
}

/// The items of one folder by name.
pub(crate) type Names = HashMap<String, Seen>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) object: ObjectId,
    pub(crate) is_folder: bool,
    /// 0 for a folder.
    pub(crate) size: u64,
    pub(crate) modified: Option<DateTime>,
    /// Another item in the folder has the same name.
    pub(crate) is_duplicate: bool,
}

/// The folders that were read to the end.
#[derive(Default)]
struct SeenFolders {
    folders: HashMap<Folder, (Arc<Names>, u64)>,
    /// Goes up whenever a folder is used.
    clock: u64,
}

/// With more names, folders that weren't used for a while are forgotten and read again if
/// necessary.
const MAX_SEEN: usize = 100_000;
/// So many folders always stay, however many names they have.
const MIN_FOLDERS: usize = 32;

impl SeenFolders {
    fn get(&mut self, folder: &Folder) -> Option<&Arc<Names>> {
        self.clock += 1;
        let (names, used) = self.folders.get_mut(folder)?;
        *used = self.clock;
        Some(names)
    }

    fn insert(&mut self, folder: Folder, names: Arc<Names>) {
        self.clock += 1;
        self.folders.insert(folder, (names, self.clock));
        self.make_room(MAX_SEEN, MIN_FOLDERS);
    }

    fn make_room(&mut self, most: usize, folders: usize) {
        let mut count: usize = self.folders.values().map(|(names, _)| names.len()).sum();
        while count > most && self.folders.len() > folders {
            let oldest = self.folders.iter().min_by_key(|(_, (_, used))| *used);
            let Some((&oldest, (names, _))) = oldest else {
                return;
            };
            count -= names.len();
            self.folders.remove(&oldest);
        }
    }

    fn clear(&mut self) {
        self.folders.clear();
    }
}

impl Session {
    /// `own` is the ID of this very connection. It differs from `device` if a paired phone counts
    /// as the one with a cable.
    pub(crate) fn with_own_id(mut self, own: DeviceId) -> Self {
        self.own = own;
        self
    }

    pub(crate) fn new(
        device: DeviceId,
        address: Option<Address>,
        connection: Box<dyn Connection>,
    ) -> Self {
        Self {
            own: device.clone(),
            device,
            address,
            connection,
            open: AtomicBool::new(true),
            leaving: AtomicBool::new(false),
            users: AtomicUsize::new(0),
            requests: AtomicUsize::new(0),
            in_background: AtomicUsize::new(0),
            storages: Mutex::default(),
            seen: Mutex::default(),
            changing: futures_util::lock::Mutex::default(),
            traffic: Traffic::default(),
            players: AtomicUsize::new(0),
            // The standard library's only source of random numbers.
            visit: RandomState::new().hash_one(std::process::id()),
            sending: Mutex::default(),
        }
    }

    /// Call this once with `true` when a player opens, and once with `false` when it closes.
    pub(crate) fn set_playing(&self, is_playing: bool) {
        if is_playing {
            self.players.fetch_add(1, Ordering::AcqRel);
        } else {
            self.players.fetch_sub(1, Ordering::AcqRel);
        }
        self.connection.set_playing(is_playing);
    }

    /// Whether a player is open.
    pub(crate) fn is_playing(&self) -> bool {
        self.players.load(Ordering::Acquire) > 0
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    pub(crate) fn device(&self) -> &DeviceId {
        &self.device
    }

    /// See [`with_own_id`](Self::with_own_id).
    pub(crate) fn own_id(&self) -> &DeviceId {
        &self.own
    }

    /// The ID from pairing if this connection is one over Wi-Fi, also for a phone that counts as
    /// the one with a cable. [`ImportHistory::set_same_phone`](crate::ImportHistory::set_same_phone)
    /// needs it.
    #[must_use]
    pub fn paired_id(&self) -> Option<&DeviceId> {
        Some(&self.own).filter(|own| own.is_paired())
    }

    /// Marks the session as busy for as long as the result is kept, for an
    /// operation that consists of many requests.
    pub(crate) fn busy(&self) -> impl Sized + '_ {
        (Running::new(&self.requests), self.traffic.copy())
    }

    /// Whether anyone else is making a request. Always true during a copy.
    pub(crate) fn is_asked(&self) -> bool {
        self.requests.load(Ordering::Acquire) > 0
    }

    pub(crate) fn address(&self) -> Option<Address> {
        self.address
    }

    /// Whether somebody would notice if it ended now: during a request, a copy or a video.
    pub(crate) fn is_in_use(&self) -> bool {
        let has_users = !matches!(self.users.load(Ordering::Acquire), 0 | ENDED);
        self.is_asked() || self.is_read() || self.is_playing() || has_users
    }

    /// Ends it if nobody would notice, and returns whether that is so. No operation can
    /// [begin](Self::hold) in between.
    pub(crate) fn end_if_unused(&self) -> bool {
        if self.is_asked() || self.is_read() || self.is_playing() {
            return false;
        }
        let (old, new) = (Ordering::AcqRel, Ordering::Acquire);
        let ended = self.users.compare_exchange(0, ENDED, old, new);
        let is_ended = matches!(ended, Ok(_) | Err(ENDED));
        if is_ended {
            self.abandon();
        }
        is_ended
    }

    /// Keeps the session from being replaced by a better connection, for an operation that
    /// consists of several requests with pauses in between.
    pub(crate) fn hold(&self) -> Result<Running<'_>, Error> {
        let add = |users| (users != ENDED).then_some(users + 1);
        let (old, new) = (Ordering::AcqRel, Ordering::Acquire);
        let added = self.users.try_update(old, new, add);
        added.map_err(|_| Error::Disconnected)?;
        Ok(Running(&self.users))
    }

    /// Waits until no other change is made, and keeps the session for this one.
    pub(crate) async fn start_change(&self) -> Result<impl Sized + '_, Error> {
        let turn = self.changing.lock().await;
        Ok((turn, self.hold()?))
    }

    /// Whether it is to end once it isn't [in use](Self::is_in_use) any more. The queue starts
    /// no other copy with it then.
    pub(crate) fn set_leaving(&self, is_leaving: bool) {
        self.leaving.store(is_leaving, Ordering::Release);
    }

    pub(crate) fn is_leaving(&self) -> bool {
        self.leaving.load(Ordering::Acquire)
    }

    /// Whether the device is connected with more than USB 2.
    pub(crate) fn is_fast(&self) -> bool {
        self.connection.is_fast()
    }

    /// The storage as last read.
    pub(crate) fn known_storage(&self, id: StorageId) -> Option<Storage> {
        let storages = lock(&self.storages);
        storages.iter().flatten().find(|s| s.id == id).cloned()
    }

    /// Whether this folder was read to the end.
    pub(crate) fn knows(&self, folder: Folder) -> bool {
        lock(&self.seen).get(&folder).is_some()
    }

    pub(crate) async fn close(&self) {
        self.open.store(false, Ordering::Release);
        self.connection.close().await;
    }

    /// Ends the session of a device that is gone. Running requests end by
    /// themselves.
    pub(crate) fn abandon(&self) {
        self.open.store(false, Ordering::Release);
        self.connection.release();
    }

    /// Reads the storages with their current free space. The list is never empty.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotReady`] if the device shares no storage, which usually
    /// means it is locked.
    pub async fn storages(&self) -> Result<Vec<Storage>, Error> {
        let storages = match self.request(self.connection.storages()).await {
            Ok(storages) if storages.is_empty() => Err(Error::NotReady),
            Err(error) => Err(error.or_not_ready()),
            storages => storages,
        };
        *lock(&self.storages) = storages.as_ref().ok().cloned();
        storages
    }

    /// Like [`storages`](Self::storages), but doesn't wait behind other requests.
    /// One of them can take minutes, such as sending a large file, so the
    /// storages as last read are returned instead.
    pub(crate) async fn storages_without_waiting(&self) -> Result<Vec<Storage>, Error> {
        if self.requests.load(Ordering::Acquire) > 0 || self.is_read() {
            let known = lock(&self.storages).clone();
            if let Some(storages) = known {
                return Ok(storages);
            }
        }
        self.storages().await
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
        let listing = match self.find_folder(storage, path).await {
            Ok(folder) => self.start(folder).await,
            Err(error) => Err(error),
        };
        if matches!(
            listing,
            Err(Error::NotFound | Error::AccessDenied | Error::NotShared)
        ) {
            // A phone that was locked in the meantime may answer like this too.
            self.storages().await?;
        }
        listing
    }

    /// Finds the folder at a path. If an ID goes out of date on the way, starts
    /// again from the top once.
    pub(crate) async fn find_folder(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
    ) -> Result<Folder, Error> {
        match self.walk(storage, path).await {
            Err(Error::Changed) => {
                lock(&self.seen).clear();
                self.walk(storage, path).await
            }
            result => result,
        }
    }

    async fn walk(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
    ) -> Result<Folder, Error> {
        let mut folder = (storage, None);
        for name in path.components() {
            let found = self.locate(folder, name).await?;
            if !found.is_folder {
                return Err(Error::NotAFolder);
            }
            folder.1 = Some(found.object);
        }
        Ok(folder)
    }

    /// Finds a file or folder by name, and makes sure that the device means the
    /// same item by its ID right now.
    ///
    /// Everything that changes or deletes an item must get its ID from here, for
    /// every step of the path. A phone can give the ID of a deleted item to
    /// another one.
    pub(crate) async fn locate(
        self: &Arc<Self>,
        folder: Folder,
        name: &str,
    ) -> Result<Seen, Error> {
        let known = lock(&self.seen)
            .get(&folder)
            .and_then(|names| names.get(name).copied());
        if let Some(seen) = known.filter(|seen| !seen.is_duplicate) {
            let (storage, parent) = folder;
            let child = self.connection.child(storage, parent, seen.object);
            match self.request(child).await {
                Ok(Some(entry)) if entry.name == name => {
                    return Ok(Seen {
                        is_folder: entry.kind == EntryKind::Folder,
                        size: size(entry.kind),
                        modified: entry.modified,
                        ..seen
                    });
                }
                Err(error) if error.ends_everything() => return Err(error),
                // Phones can renumber everything at once, so no other ID can be
                // trusted either.
                _ => lock(&self.seen).clear(),
            }
        }

        let mut listing = self.start(folder).await?;
        while listing.next_page().await?.is_some() {}
        match listing.names.get(name) {
            Some(seen) if seen.is_duplicate => Err(Error::DuplicateName),
            Some(seen) => Ok(*seen),
            None if listing.unreadable() > 0 => Err(unreadable()),
            // It can be there. The phone doesn't say.
            None if listing.has_unshared() => Err(Error::NotShared),
            None => Err(Error::NotFound),
        }
    }

    /// The names in a folder, read from the device now, for changing something there. `None` if
    /// the device couldn't describe every item, so that any name might be missing. If it doesn't
    /// share every file, that is an error, because nothing can be changed then, and nothing here
    /// may take a hidden file for one that is gone.
    pub(crate) async fn names(
        self: &Arc<Self>,
        folder: Folder,
    ) -> Result<Option<Arc<Names>>, Error> {
        let mut listing = self.start(folder).await?;
        loop {
            match listing.next_page().await {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(Error::Device { .. }) if listing.unreadable() > 0 => break,
                Err(error) => return Err(error),
            }
        }
        if listing.has_unshared() {
            return Err(Error::NotShared);
        }
        let is_complete = listing.unreadable() == 0;
        Ok(is_complete.then(|| Arc::clone(&listing.names)))
    }

    /// Whether nothing can be changed because the person doesn't share all files any more, and
    /// not because the storage is read-only.
    pub(crate) async fn shares_less(&self, storage: StorageId) -> Result<bool, Error> {
        let storages = self.storages().await?;
        let mut storages = storages.iter();
        Ok(storages.any(|found| found.id == storage && found.shares != crate::Shares::AllFiles))
    }

    /// Forgets all remembered names, when IDs turn out to be out of date.
    pub(crate) fn forget_all(&self) {
        lock(&self.seen).clear();
    }

    /// Whether these are the files of the phone that this program runs on.
    pub(crate) fn is_this_device(&self) -> bool {
        self.address().is_none()
    }

    /// The connection, for requests made through [`request`](Self::request).
    pub(crate) fn connection(&self) -> &dyn Connection {
        &*self.connection
    }

    async fn start(self: &Arc<Self>, folder: Folder) -> Result<Listing, Error> {
        let items = self
            .request(self.connection.list(folder.0, folder.1))
            .await?;
        Ok(Listing {
            session: Arc::clone(self),
            folder,
            state: State::Reading(items),
            names: Arc::default(),
            unreadable: 0,
            hides: false,
        })
    }

    fn is_read(&self) -> bool {
        self.in_background.load(Ordering::Acquire) > 0
    }

    /// Like [`request`](Self::request), for something that everybody else may overtake. So it
    /// doesn't count for [`is_asked`](Self::is_asked).
    pub(crate) async fn request_in_background<T>(
        &self,
        request: impl Future<Output = Result<T, Error>>,
    ) -> Result<T, Error> {
        let _running = Running::new(&self.in_background);
        let result = request.await;
        if matches!(result, Err(Error::Disconnected)) {
            self.abandon();
        }
        result
    }

    /// Makes a request. If the device turns out to be gone, ends the session so
    /// that the device can be opened again.
    pub(crate) async fn request<T>(
        &self,
        request: impl Future<Output = Result<T, Error>>,
    ) -> Result<T, Error> {
        let _running = Running::new(&self.requests);
        let result = request.await;
        if matches!(result, Err(Error::Disconnected)) {
            self.abandon();
        }
        result
    }
}

/// The number of users of a session that was replaced.
const ENDED: usize = usize::MAX;

/// A session that isn't replaced by a better connection for as long as this is kept.
pub(crate) struct InUse(Arc<Session>);

impl InUse {
    pub(crate) fn new(session: &Arc<Session>) -> Result<Self, Error> {
        std::mem::forget(session.hold()?);
        Ok(Self(Arc::clone(session)))
    }

    pub(crate) fn session(&self) -> &Arc<Session> {
        &self.0
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        self.0.users.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Counts one request for as long as it runs, even if it is dropped.
pub(crate) struct Running<'a>(&'a AtomicUsize);

impl<'a> Running<'a> {
    pub(crate) fn new(requests: &'a AtomicUsize) -> Self {
        requests.fetch_add(1, Ordering::AcqRel);
        Self(requests)
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn size(kind: EntryKind) -> u64 {
    match kind {
        EntryKind::File { size } => size,
        EntryKind::Folder => 0,
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The contents of one folder, delivered in pages.
///
/// To stop early, drop it between two pages.
pub struct Listing {
    session: Arc<Session>,
    folder: Folder,
    state: State,
    /// Everything read so far. The session gets it only once it is complete.
    names: Arc<Names>,
    unreadable: usize,
    hides: bool,
}

enum State {
    Reading(Box<dyn Items>),
    Complete,
    Failed(Error),
}

impl Listing {
    /// Reads the next page, in the device's own order. `None` means the folder is
    /// complete.
    ///
    /// # Errors
    ///
    /// Returns an error if the device can't be read any further. The listing is
    /// then over, what it returned so far is incomplete, and calling this again
    /// returns the same error.
    ///
    /// Dropping the future before it finishes ends the listing too. The next call
    /// then returns [`Error::Changed`], because entries may be missing.
    pub async fn next_page(&mut self) -> Result<Option<Vec<Entry>>, Error> {
        // An unfinished request blocks the whole device until it is continued or
        // dropped, and the reader holds on to it. So the reader is taken out while
        // it is used: if this future is dropped, the reader goes with it.
        let taken = std::mem::replace(&mut self.state, State::Failed(Error::Changed));
        let mut page = Vec::new();
        self.state = match taken {
            State::Reading(items) => self.read(items, &mut page).await,
            finished => finished,
        };
        if let State::Failed(error) = &self.state {
            return Err(error.clone());
        }
        Ok((!page.is_empty()).then_some(page))
    }

    /// Fills a page and returns the state that the listing is in afterwards.
    async fn read(&mut self, mut items: Box<dyn Items>, page: &mut Vec<Entry>) -> State {
        while page.len() < PAGE_SIZE {
            let item = async { items.next().await.transpose() };
            match self.session.request(item).await {
                Ok(Some(Item::Known(object, entry))) => {
                    self.remember(object, &entry);
                    page.push(entry);
                }
                Ok(Some(Item::Unreadable)) => self.unreadable += 1,
                Ok(Some(Item::NotShared)) => self.hides = true,
                // Showing this as an empty folder would look like data loss.
                Ok(None) if self.names.is_empty() && self.unreadable > 0 => {
                    return State::Failed(unreadable());
                }
                Ok(None) => {
                    let mut seen = lock(&self.session.seen);
                    seen.insert(self.folder, Arc::clone(&self.names));
                    return State::Complete;
                }
                Err(error) => return State::Failed(error),
            }
        }
        State::Reading(items)
    }

    fn remember(&mut self, object: ObjectId, entry: &Entry) {
        Arc::make_mut(&mut self.names)
            .entry(entry.name.clone())
            .and_modify(|seen| seen.is_duplicate |= seen.object != object)
            .or_insert(Seen {
                object,
                is_folder: entry.kind == EntryKind::Folder,
                size: size(entry.kind),
                modified: entry.modified,
                is_duplicate: false,
            });
    }

    /// How many items the device listed but couldn't describe, so far. They are
    /// missing from the pages, so the folder must not be treated as complete, for
    /// example when it is deleted after a copy.
    #[must_use]
    pub fn unreadable(&self) -> usize {
        self.unreadable
    }

    /// Whether the folder has more that the person doesn't share, as far as it was read. The phone
    /// doesn't say what that is.
    #[must_use]
    pub fn has_unshared(&self) -> bool {
        self.hides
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
    use futures_util::FutureExt;

    use super::*;
    use crate::DeviceManager;
    use crate::fake::{FakePhone, STORAGE, file, folder};

    fn phone(folders: &[(Option<u64>, &[Item])]) -> (FakePhone, Arc<Session>) {
        let phone = FakePhone::default();
        phone.state().folders = folders
            .iter()
            .map(|(id, items)| (*id, items.to_vec()))
            .collect();
        let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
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
    fn folders_that_were_not_used_for_a_while_are_read_again() {
        let mut seen = SeenFolders::default();
        let folder = |id| (STORAGE, Some(ObjectId(id)));
        let names = |count: u64| {
            let seen = Seen {
                object: ObjectId(1),
                is_folder: false,
                size: 0,
                modified: None,
                is_duplicate: false,
            };
            Arc::new((0..count).map(|n| (n.to_string(), seen)).collect::<Names>())
        };
        for id in 0..4 {
            seen.insert(folder(id), names(10));
        }
        assert!(seen.get(&folder(0)).is_some());
        seen.insert(folder(4), names(100));
        seen.make_room(120, 2);
        let mut is_known = |id| seen.folders.contains_key(&folder(id));
        assert_eq!(
            [0, 1, 2, 3, 4].map(&mut is_known),
            [true, false, false, true, true]
        );
        // A folder and the one above it stay, however large they are.
        seen.make_room(0, 2);
        let mut is_known = |id| seen.folders.contains_key(&folder(id));
        assert_eq!([0, 3, 4].map(&mut is_known), [true, false, true]);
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
    fn folders_renumbered_during_a_lookup_are_found_again() {
        let (phone, session) = phone(&[(None, &[folder(1, "DCIM")])]);
        phone.state().folders_later = Some(
            [
                (None, vec![folder(11, "DCIM")]),
                (Some(11), vec![folder(12, "Camera")]),
                (Some(12), vec![file(13, "a.jpg")]),
            ]
            .into(),
        );
        assert_eq!(names(&session, "/DCIM/Camera").unwrap(), ["a.jpg"]);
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

    #[test]
    fn a_known_id_that_now_means_another_folder_is_not_used() {
        let (phone, session) = phone(&[
            (None, &[folder(1, "A"), folder(9, "Other")]),
            (Some(1), &[file(2, "a.jpg")]),
            (Some(9), &[]),
        ]);
        assert_eq!(names(&session, "/A").unwrap(), ["a.jpg"]);

        // Renamed, with a new folder in its place.
        phone.state().folders = [
            (None, vec![folder(1, "Old"), folder(5, "A")]),
            (Some(1), vec![file(2, "a.jpg")]),
            (Some(5), vec![file(6, "right.jpg")]),
        ]
        .into();
        assert_eq!(names(&session, "/A").unwrap(), ["right.jpg"]);

        // Moved into another folder, under the same name.
        phone.state().folders = [
            (None, vec![folder(7, "Other"), folder(8, "A")]),
            (Some(7), vec![folder(5, "A")]),
            (Some(5), vec![file(6, "right.jpg")]),
            (Some(8), vec![file(10, "new.jpg")]),
        ]
        .into();
        assert_eq!(names(&session, "/A").unwrap(), ["new.jpg"]);

        // A file now.
        phone.state().folders = [(None, vec![file(8, "A")])].into();
        assert_eq!(names(&session, "/A"), Err(Error::NotAFolder));
    }

    #[test]
    fn an_unfinished_listing_does_not_affect_lookups() {
        let mut items: Vec<_> = (100..400).map(|id| file(id, &id.to_string())).collect();
        items.insert(0, folder(1, "same"));
        items.push(folder(2, "same"));
        items.push(folder(3, "last"));
        let (_, session) = phone(&[(None, &items), (Some(1), &[]), (Some(3), &[])]);
        block_on(async {
            let root = DevicePath::new("/").unwrap();
            let mut first = session.list(STORAGE, &root).await.unwrap();
            first.next_page().await.unwrap();
            let duplicate = session.list(STORAGE, &root.child("same").unwrap()).await;
            assert_eq!(duplicate.err(), Some(Error::DuplicateName));

            // The lookup reads the folder while another listing starts it again.
            let last = root.child("last").unwrap();
            session.list(STORAGE, &last).await.unwrap();
            let mut second = session.list(STORAGE, &root).await.unwrap();
            second.next_page().await.unwrap();
            assert!(session.list(STORAGE, &last).await.is_ok());
            drop(first);
            let duplicate = session.list(STORAGE, &root.child("same").unwrap()).await;
            assert_eq!(duplicate.err(), Some(Error::DuplicateName));
        });
    }

    #[test]
    fn a_dropped_call_ends_the_listing() {
        let (phone, session) = phone(&[(None, &[file(1, "a"), file(2, "b"), file(3, "c")])]);
        block_on(async {
            let root = DevicePath::new("/").unwrap();
            let mut listing = session.list(STORAGE, &root).await.unwrap();
            phone.state().stuck_after = Some(2);
            assert_eq!(listing.next_page().now_or_never(), None);
            phone.state().stuck_after = None;
            assert_eq!(listing.next_page().await, Err(Error::Changed));
            assert_eq!(listing.next_page().await, Err(Error::Changed));
        });
    }

    #[test]
    fn a_failed_listing_never_looks_complete() {
        let (phone, session) = phone(&[(None, &[file(1, "a")])]);
        block_on(async {
            let root = DevicePath::new("/").unwrap();
            let mut listing = session.list(STORAGE, &root).await.unwrap();
            phone.state().broken = true;
            assert_eq!(listing.next_page().await, Err(Error::Disconnected));
            assert_eq!(listing.next_page().await, Err(Error::Disconnected));
        });
    }
}
