// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files of the phone that this program runs on, as a [`Connection`].
//!
//! So everything above it, such as listing, copying, numbering and deleting, works on the
//! phone in the same way as from the Mac. A paired Mac reaches the files through [`shared`].
//!
//! Only what is below a storage can be reached. Each request opens the folders along the way
//! one name at a time, relative to the one before and without following links. So neither
//! `..` nor a link leads out, not even one that appears between checking and opening.
//!
//! Android ends programs that hold something open on a card that is taken out. So a folder
//! that is only read in part isn't kept open. A file is open while it is copied, and the folder
//! that it goes to.
//!
//! Requests block the thread until the storage has answered.

pub(crate) mod shared;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags, Stat, StatVfsMountFlags};
use rustix::io::Errno;

use crate::change::{Abilities, Answer, Deleted, Modify};
use crate::mac_folder::{MacFolder, flush, is_unsupported, numbered, system_time};
use crate::pull::MAX_DEPTH;
use crate::transport::{
    BoxFuture, Connection, Contents, Item, Items, ObjectId, Part, Proof, SendError, SendFailure,
    Small, Upload,
};
use crate::{DateTime, Entry, EntryKind, Error, Stop, Storage, StorageId};

/// The bytes that are read at once.
const PIECE: u64 = 256 * 1024;

/// The most bytes of one [`Connection::read_part`]. The request can come from another device.
const MAX_PART: u32 = 16 * 1024 * 1024;

/// The longest name with a number, in bytes. Android has the same limit in units of UTF-16,
/// of which a name never has more.
pub(crate) const MAX_NAME: usize = 254;

const FOLDER: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// A storage of the phone that this program runs on.
#[derive(Debug, Clone)]
pub struct LocalStorage {
    /// A number of its own, from [`id_of`](Self::id_of). It has to be the same whenever the
    /// program starts, or what an ended copy has left isn't found again.
    pub id: u64,
    /// What Android calls it.
    pub name: String,
    /// Whether it can be taken out, like an SD card.
    pub removable: bool,
    /// Its top folder, as Android says. Nothing outside of it can be reached.
    pub path: PathBuf,
}

impl LocalStorage {
    /// The date of an [`Entry`] that was changed at this time, in seconds since 1970.
    #[must_use]
    pub fn date(seconds: i64) -> Option<DateTime> {
        date_at(seconds, &zone())
    }

    /// How [`Session`](crate::Session) calls this storage.
    #[must_use]
    pub fn storage_id(&self) -> StorageId {
        StorageId(self.id)
    }

    /// The number for a storage: 1 for the internal one, and otherwise from its UUID. If
    /// Android doesn't know that, its path has to do.
    #[must_use]
    pub fn id_of(is_internal: bool, uuid: Option<&str>, path: &str) -> u64 {
        if is_internal {
            return 1;
        }
        lasting_hash(uuid.unwrap_or(path).to_ascii_lowercase().as_bytes())
    }
}

/// FNV-1a. Unlike the hashes of the standard library, it stays the same after an update.
fn lasting_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[derive(Clone)]
pub(crate) struct Local(Arc<Shared>);

struct Shared {
    roots: Mutex<Vec<Root>>,
    known: Mutex<Known>,
    is_open: AtomicBool,
}

#[derive(Clone)]
struct Root {
    storage: LocalStorage,
    /// The number of its file system. Once a card is taken out, its path can lead to
    /// something else. Another card can get the same number, but then it usually has another
    /// path, because Android makes it from the number of the card.
    drive: u64,
}

/// The items that have an ID. An ID stands for a name in a folder, so everything in a folder
/// that is renamed or moved keeps its ID.
#[derive(Default)]
struct Known {
    items: HashMap<u64, Named>,
    ids: HashMap<Named, u64>,
    folders: HashMap<(StorageId, Option<ObjectId>), Inside>,
    /// How many IDs there were. None is used twice.
    last: u64,
    /// Goes up whenever a folder is used.
    clock: u64,
}

/// What is known of the items in one folder.
#[derive(Default)]
struct Inside {
    items: HashSet<u64>,
    used: u64,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Named {
    storage: StorageId,
    parent: Option<ObjectId>,
    name: String,
}

/// If there are more, folders that weren't used for a while are forgotten. Whoever still has an
/// old ID gets [`Error::Changed`] and looks the path up again.
const MAX_KNOWN: usize = 100_000;
/// So many folders are never forgotten, however much is in them.
const MIN_FOLDERS: usize = 32;

impl Known {
    fn id(&mut self, storage: StorageId, parent: Option<ObjectId>, name: &str) -> ObjectId {
        let named = Named {
            storage,
            parent,
            name: name.to_owned(),
        };
        if let Some(id) = self.ids.get(&named) {
            return ObjectId(*id);
        }
        self.last += 1;
        self.add(self.last, named);
        ObjectId(self.last)
    }

    fn add(&mut self, id: u64, named: Named) {
        let folder = self.folders.entry((named.storage, named.parent));
        folder.or_default().items.insert(id);
        self.items.insert(id, named.clone());
        if let Some(replaced) = self.ids.insert(named, id) {
            self.remove(ObjectId(replaced));
        }
    }

    fn remove(&mut self, object: ObjectId) -> Option<Named> {
        let old = self.items.remove(&object.0)?;
        // Something else can have the name already.
        if self.ids.get(&old) == Some(&object.0) {
            self.ids.remove(&old);
        }
        if let Some(folder) = self.folders.get_mut(&(old.storage, old.parent)) {
            folder.items.remove(&object.0);
        }
        Some(old)
    }

    fn get(&self, object: ObjectId) -> Option<&Named> {
        self.items.get(&object.0)
    }

    /// The names that lead to an item from the top of its storage.
    fn path(&self, storage: StorageId, object: ObjectId) -> Option<Vec<String>> {
        let mut path = Vec::new();
        let mut next = Some(object);
        while let Some(object) = next {
            let item = self.get(object).filter(|item| item.storage == storage)?;
            // Moving folders around at the same moment could make a circle.
            if path.len() > 2 * MAX_DEPTH {
                return None;
            }
            path.push(item.name.clone());
            next = item.parent;
        }
        path.reverse();
        Some(path)
    }

    /// Notes that a folder is being used.
    fn touch(&mut self, storage: StorageId, folder: Option<ObjectId>) {
        self.clock += 1;
        self.folders.entry((storage, folder)).or_default().used = self.clock;
    }

    /// Forgets folders that weren't used for a while, if there are more than `most` items. A
    /// folder stays as long as something in it is known, because its ID is a part of the way.
    fn make_room(&mut self, most: usize, folders: usize) {
        while self.items.len() > most && self.folders.len() > folders {
            let is_last = |inside: &Inside, storage| {
                let mut items = inside.items.iter();
                !items.any(|id| self.folders.contains_key(&(storage, Some(ObjectId(*id)))))
            };
            let used = self.folders.iter();
            let used = used.filter(|(folder, inside)| is_last(inside, folder.0));
            let Some((&oldest, _)) = used.min_by_key(|(_, inside)| inside.used) else {
                return;
            };
            for id in self.folders.remove(&oldest).unwrap_or_default().items {
                if let Some(old) = self.items.remove(&id) {
                    self.ids.remove(&old);
                }
            }
        }
    }

    /// The item is somewhere else now.
    fn set(&mut self, object: ObjectId, parent: Option<ObjectId>, name: &str) {
        if let Some(old) = self.remove(object) {
            let new = Named {
                parent,
                name: name.to_owned(),
                ..old
            };
            self.add(object.0, new);
        }
    }

    /// The item is gone.
    fn forget(&mut self, object: ObjectId) {
        if let Some(old) = self.remove(object) {
            self.folders.remove(&(old.storage, Some(object)));
        }
    }
}

impl Local {
    pub(crate) fn new(storages: Vec<LocalStorage>) -> Self {
        let local = Self(Arc::new(Shared {
            roots: Mutex::default(),
            known: Mutex::default(),
            is_open: AtomicBool::new(true),
        }));
        local.set_storages(storages);
        local
    }

    /// A card was put in or taken out. The IDs stay valid.
    ///
    /// Leaves out storages that aren't there, and those with a number that another one has.
    pub(crate) fn set_storages(&self, storages: Vec<LocalStorage>) {
        let mut ids = HashSet::new();
        let roots = storages.into_iter().filter_map(|storage| {
            if !ids.insert(storage.id) {
                return None;
            }
            let stat = rustix::fs::stat(&storage.path).ok()?;
            Some(Root {
                storage,
                drive: drive(&stat),
            })
        });
        let roots = roots.collect();
        *self.0.roots.lock().unwrap_or_else(PoisonError::into_inner) = roots;
    }

    /// Opens a folder, for copies into it.
    pub(crate) fn folder(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
    ) -> Result<MacFolder, Error> {
        self.0.open_folder(storage, folder).map(MacFolder::from)
    }
}

impl Shared {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn roots(&self) -> Vec<Root> {
        let roots = self.roots.lock();
        roots.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn check_open(&self) -> Result<(), Error> {
        let is_open = self.is_open.load(Ordering::Acquire);
        is_open.then_some(()).ok_or(Error::Disconnected)
    }

    /// Opens the top folder of a storage. Its path comes from Android, so it may be a link.
    fn open_root(&self, storage: StorageId) -> Result<OwnedFd, Error> {
        self.check_open()?;
        let mut roots = self.roots().into_iter();
        let root = roots.find(|root| root.storage.id == storage.0);
        let root = root.ok_or(Error::NotFound)?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let folder = rustix::fs::openat(CWD, &root.storage.path, flags, Mode::empty());
        let folder = folder.map_err(|error| match from_errno(error) {
            denied @ Error::AccessDenied => denied,
            _ => Error::NotFound,
        })?;
        let stat = rustix::fs::fstat(&folder).map_err(|_| Error::NotFound)?;
        (drive(&stat) == root.drive)
            .then_some(folder)
            .ok_or(Error::NotFound)
    }

    fn open_folder(&self, storage: StorageId, folder: Option<ObjectId>) -> Result<OwnedFd, Error> {
        self.known().touch(storage, folder);
        let mut open = self.open_root(storage)?;
        let Some(folder) = folder else {
            return Ok(open);
        };
        let path = self.known().path(storage, folder).ok_or(Error::Changed)?;
        if belongs_to_other_apps(&path) {
            return Err(Error::AccessDenied);
        }
        for name in path {
            let next = rustix::fs::openat(&open, &*name, FOLDER, Mode::empty());
            open = next.map_err(from_errno)?;
        }
        Ok(open)
    }

    /// Everything in a folder, and what the folder looked like right before.
    fn names(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
    ) -> Result<(Stat, Vec<CString>), Error> {
        self.known().make_room(MAX_KNOWN, MIN_FOLDERS);
        let open = self.open_folder(storage, folder)?;
        let stat = rustix::fs::fstat(&open).map_err(from_errno)?;
        let mut names = Vec::new();
        for found in Dir::read_from(&open).map_err(from_errno)? {
            let found = found.map_err(from_errno)?;
            if !matches!(found.file_name().to_bytes(), b"." | b"..") {
                names.push(found.file_name().to_owned());
            }
        }
        Ok((stat, names))
    }

    /// Whether a path still leads to this file.
    fn look(&self, storage: StorageId, folder: Option<ObjectId>, name: &str, ours: &Stat) -> Look {
        let there = match self.open_folder(storage, folder) {
            Ok(folder) => stat_at(&folder, OsStr::new(name)),
            Err(Error::Changed) => return Look::Gone,
            Err(_) => return Look::Unknown,
        };
        match there {
            Ok(Some(there)) if (there.st_dev, there.st_ino) == (ours.st_dev, ours.st_ino) => {
                Look::There(there)
            }
            Ok(_) => Look::Gone,
            Err(_) => Look::Unknown,
        }
    }

    /// The folder that an item is in, and the item's name.
    fn open_parent(
        &self,
        storage: StorageId,
        object: ObjectId,
    ) -> Result<(OwnedFd, String), Error> {
        let item = self.known().get(object).cloned();
        let item = item.filter(|item| item.storage == storage);
        let (parent, name) = item
            .map(|item| (item.parent, item.name))
            .ok_or(Error::Changed)?;
        Ok((self.open_folder(storage, parent)?, name))
    }

    /// Refuses changes to the folders that [`belongs_to_other_apps`] is about, and to what they
    /// are in. Under another name, their contents would be open to everybody.
    fn check_movable(&self, storage: StorageId, object: ObjectId) -> Result<(), Error> {
        let path = self.known().path(storage, object).ok_or(Error::Changed)?;
        check_place(&path)
    }

    /// Refuses to give their names to something else, which would close that.
    fn check_target(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
        name: &str,
    ) -> Result<(), Error> {
        let mut path = match folder {
            Some(folder) => self.known().path(storage, folder).ok_or(Error::Changed)?,
            None => Vec::new(),
        };
        path.push(name.to_owned());
        check_place(&path)
    }

    fn open_file(&self, storage: StorageId, file: ObjectId) -> Result<(File, Stat), Error> {
        let (folder, name) = self.open_parent(storage, file)?;
        // Without NONBLOCK, opening a pipe could wait for ever.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = rustix::fs::openat(&folder, &*name, flags, Mode::empty());
        let file = file.map_err(from_errno)?;
        let stat = rustix::fs::fstat(&file).map_err(from_errno)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(Error::Changed);
        }
        Ok((File::from(file), stat))
    }
}

/// Whether a folder holds the private files of apps. Android closes these folders to every other
/// app, but how that looks depends on its version. It can look as if they were empty.
fn belongs_to_other_apps(path: &[String]) -> bool {
    path.len() >= 2 && leads_to_other_apps(&path[..2])
}

/// Whether it is `Android`, `Android/data` or `Android/obb`.
fn leads_to_other_apps(path: &[String]) -> bool {
    let is = |name: &String, wanted: &str| name.eq_ignore_ascii_case(wanted);
    match path {
        [top] => is(top, "Android"),
        [top, name] => is(top, "Android") && (is(name, "data") || is(name, "obb")),
        _ => false,
    }
}

fn check_place(path: &[String]) -> Result<(), Error> {
    if leads_to_other_apps(path) {
        Err(Error::AccessDenied)
    } else {
        Ok(())
    }
}

/// Makes a change that affects one item, and says whether it was made.
fn change<T>(change: impl FnOnce() -> Result<T, Error>) -> Result<Result<T, Error>, Error> {
    match change() {
        Err(Error::Disconnected) => Err(Error::Disconnected),
        answer => Ok(answer),
    }
}

/// Refuses names that would lead somewhere else. They can come from another device.
fn check(name: &str) -> Result<(), Error> {
    let is_bad = matches!(name, "" | "." | "..") || name.contains(['/', '\0']);
    if is_bad {
        Err(Error::InvalidPath)
    } else {
        Ok(())
    }
}

fn from_errno(error: Errno) -> Error {
    match error {
        Errno::ACCESS | Errno::PERM | Errno::ROFS => Error::AccessDenied,
        // It is gone, or something else has its name now.
        Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::STALE => Error::Changed,
        error => Error::Device {
            detail: error.to_string(),
        },
    }
}

fn from_io(error: &std::io::Error) -> Error {
    Errno::from_io_error(error).map_or_else(
        || Error::Device {
            detail: error.kind().to_string(),
        },
        from_errno,
    )
}

#[allow(
    clippy::unnecessary_cast,
    clippy::cast_sign_loss,
    reason = "the types depend on the system"
)]
fn drive(stat: &Stat) -> u64 {
    stat.st_dev as u64
}

/// The exact time, with the time zone of the phone.
#[allow(
    clippy::unnecessary_cast,
    clippy::cast_lossless,
    reason = "the types depend on the system"
)]
fn date(stat: &Stat, zone: &TimeZone) -> Option<DateTime> {
    date_at(stat.st_mtime as i64, zone)
}

fn date_at(seconds: i64, zone: &TimeZone) -> Option<DateTime> {
    let time = Timestamp::from_second(seconds).ok()?;
    let offset = offset(time, zone);
    let shown = Timestamp::from_second(time.as_second() + i64::from(offset)).ok()?;
    let shown = TimeZone::UTC.to_datetime(shown);
    let part = |value: i8| u8::try_from(value).ok();
    Some(DateTime {
        year: u16::try_from(shown.year()).ok()?,
        month: part(shown.month())?,
        day: part(shown.day())?,
        hour: part(shown.hour())?,
        minute: part(shown.minute())?,
        second: part(shown.second())?,
        utc_offset_minutes: Some(i16::try_from(offset / 60).ok()?),
    })
}

/// The seconds east of UTC at this time.
fn offset(time: Timestamp, zone: &TimeZone) -> i32 {
    let offset = zone.to_offset(time).seconds();
    // Long ago, clocks showed the time of the sun.
    if offset % 60 == 0 { offset } else { 0 }
}

fn zone() -> TimeZone {
    TimeZone::try_system().unwrap_or(TimeZone::UTC)
}

/// A number that is another one after every change of the file. The number of the file itself
/// isn't in it: some cards give a file a new one at any time.
fn revision(stat: &Stat) -> u64 {
    let parts = format!(
        "{} {} {} {} {}",
        stat.st_size, stat.st_mtime, stat.st_mtime_nsec, stat.st_ctime, stat.st_ctime_nsec
    );
    lasting_hash(parts.as_bytes())
}

/// Whether a second change would be noticed: nothing has touched the file for a while.
#[allow(
    clippy::unnecessary_cast,
    clippy::cast_lossless,
    reason = "the types depend on the system"
)]
fn is_settled(stat: &Stat) -> bool {
    let is_settled = crate::mac_folder::is_settled([stat.st_mtime as i64, stat.st_ctime as i64]);
    #[cfg(test)]
    let is_settled = is_settled || !faults::JUST_CHANGED.get();
    is_settled
}

fn size(stat: &Stat) -> u64 {
    u64::try_from(stat.st_size).unwrap_or(0)
}

/// `None` for a link, a pipe or something else that isn't a file or a folder.
fn entry(name: &str, stat: &Stat, zone: &TimeZone) -> Option<Entry> {
    let kind = match FileType::from_raw_mode(stat.st_mode) {
        FileType::RegularFile => EntryKind::File { size: size(stat) },
        FileType::Directory => EntryKind::Folder,
        _ => return None,
    };
    Some(Entry {
        name: name.to_owned(),
        kind,
        modified: date(stat, zone),
    })
}

fn stat_at(folder: &OwnedFd, name: &OsStr) -> Result<Option<Stat>, Errno> {
    match rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => Ok(Some(stat)),
        Err(Errno::NOENT) => Ok(None),
        Err(error) => Err(error),
    }
}

impl Connection for Local {
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>> {
        Box::pin(async {
            self.0.check_open()?;
            let mut storages = Vec::new();
            let mut is_forbidden = false;
            for root in self.0.roots() {
                let id = StorageId(root.storage.id);
                let folder = match self.0.open_root(id) {
                    Ok(folder) => folder,
                    // The card was taken out.
                    Err(error) => {
                        is_forbidden |= error == Error::AccessDenied;
                        continue;
                    }
                };
                let Ok(space) = rustix::fs::fstatvfs(&folder) else {
                    continue;
                };
                storages.push(Storage {
                    id,
                    name: root.storage.name,
                    removable: root.storage.removable,
                    capacity: space.f_blocks.saturating_mul(space.f_frsize),
                    free: space.f_bavail.saturating_mul(space.f_frsize),
                    shares: crate::Shares::AllFiles,
                });
            }
            if storages.is_empty() && is_forbidden {
                return Err(Error::NotAllowed);
            }
            Ok(storages)
        })
    }

    fn list(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>> {
        Box::pin(async move {
            let (_, names) = self.0.names(storage, folder)?;
            Ok(Box::new(LocalItems::new(&self.0, (storage, folder), names)) as Box<dyn Items>)
        })
    }

    fn child(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Entry>, Error>> {
        Box::pin(async move {
            let parent = self.0.known().get(object).map(|item| item.parent);
            if parent.ok_or(Error::Changed)? != folder {
                return Ok(None);
            }
            let (folder, name) = self.0.open_parent(storage, object)?;
            let stat = stat_at(&folder, OsStr::new(&name)).map_err(from_errno)?;
            let stat = stat.ok_or(Error::Changed)?;
            entry(&name, &stat, &zone()).map(Some).ok_or(Error::Changed)
        })
    }

    fn read(
        &self,
        storage: StorageId,
        file: ObjectId,
        _size: u64,
        from: u64,
    ) -> BoxFuture<'_, Result<Option<Box<dyn Contents>>, Error>> {
        Box::pin(async move {
            let (mut file, stat) = self.0.open_file(storage, file)?;
            file.seek(SeekFrom::Start(from)).map_err(|e| from_io(&e))?;
            Ok(Some(Box::new(LocalContents {
                shared: Arc::clone(&self.0),
                file: Some(file),
                size: size(&stat),
                modified: date(&stat, &zone()),
                revision: revision(&stat),
                is_settled: is_settled(&stat),
            }) as Box<dyn Contents>))
        })
    }

    fn thumbnail(&self, _: StorageId, _: ObjectId) -> BoxFuture<'_, Result<Small, Error>> {
        // Android makes those, not this part.
        Box::pin(async { Ok(Small::Nothing) })
    }

    fn read_part(
        &self,
        storage: StorageId,
        file: ObjectId,
        from: u64,
        len: u32,
    ) -> BoxFuture<'_, Result<Option<Part>, Error>> {
        Box::pin(async move {
            let (file, stat) = self.0.open_file(storage, file)?;
            let size = size(&stat);
            if len > MAX_PART {
                return Err(Error::Device {
                    detail: "too much was asked for at once".into(),
                });
            }
            // Never more than there is.
            let len = size.saturating_sub(from).min(len.into());
            let mut bytes = vec![0; usize::try_from(len).unwrap_or(0)];
            let mut done = 0;
            while done < bytes.len() {
                match file.read_at(&mut bytes[done..], from + done as u64) {
                    Ok(0) => break,
                    Ok(read) => done += read,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(from_io(&error)),
                }
            }
            bytes.truncate(done);
            let now = rustix::fs::fstat(&file).map_err(from_errno)?;
            if revision(&now) != revision(&stat) {
                return Err(Error::Changed);
            }
            Ok(Some(Part {
                bytes,
                size,
                modified: date(&stat, &zone()),
                timed: None,
            }))
        })
    }

    fn is_fast(&self) -> bool {
        true
    }

    fn send<'a>(
        &'a self,
        storage: StorageId,
        folder: Option<ObjectId>,
        name: &'a str,
        size: u64,
        modified: Option<DateTime>,
    ) -> BoxFuture<'a, Result<Box<dyn Upload>, SendError>> {
        Box::pin(async move {
            check(name)?;
            let parent = self.0.open_folder(storage, folder)?;
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let file = rustix::fs::openat(&parent, name, flags, Mode::from_raw_mode(0o666));
            let file = file.map_err(send_failure)?;
            Ok(Box::new(LocalUpload {
                shared: Arc::clone(&self.0),
                storage,
                folder,
                parent,
                name: name.to_owned(),
                file: File::from(file),
                size,
                sent: 0,
                modified: modified.and_then(|date| system_time(date, &zone())),
                is_kept: false,
            }) as Box<dyn Upload>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.release() })
    }

    fn release(&self) {
        self.0.is_open.store(false, Ordering::Release);
    }
}

fn send_failure(error: Errno) -> SendError {
    SendError {
        reason: match error {
            Errno::NOSPC | Errno::DQUOT | Errno::FBIG => SendFailure::Full,
            error => SendFailure::Device(from_errno(error)),
        },
        left: None,
    }
}

struct LocalItems {
    shared: Arc<Shared>,
    storage: StorageId,
    folder: Option<ObjectId>,
    /// What isn't looked at yet. The names alone are read at once, which is fast.
    names: std::vec::IntoIter<CString>,
    /// With what the system says about it, if it can be read.
    ready: VecDeque<(Item, Option<Stat>)>,
    zone: TimeZone,
}

impl LocalItems {
    fn new(
        shared: &Arc<Shared>,
        (storage, folder): (StorageId, Option<ObjectId>),
        names: Vec<CString>,
    ) -> Self {
        Self {
            shared: Arc::clone(shared),
            storage,
            folder,
            names: names.into_iter(),
            ready: VecDeque::new(),
            zone: zone(),
        }
    }

    fn next_item(&mut self) -> Option<Result<(Item, Option<Stat>), Error>> {
        while self.ready.is_empty() && !self.names.as_slice().is_empty() {
            if let Err(error) = self.look() {
                return Some(Err(error));
            }
        }
        self.ready.pop_front().map(Ok)
    }

    /// Looks at some items at once, and doesn't keep the folder open afterwards.
    fn look(&mut self) -> Result<(), Error> {
        self.shared.check_open()?;
        let folder = self.shared.open_folder(self.storage, self.folder)?;
        for name in self.names.by_ref().take(256) {
            let name = name.as_bytes();
            let item = match stat_at(&folder, OsStr::from_bytes(name)) {
                Ok(Some(stat)) => std::str::from_utf8(name)
                    .ok()
                    .and_then(|name| entry(name, &stat, &self.zone))
                    .map(|entry| (entry, stat)),
                // Deleted in the meantime.
                Ok(None) => continue,
                // One damaged item doesn't hide the others.
                Err(_) => None,
            };
            let mut known = self.shared.known();
            self.ready
                .push_back(item.map_or((Item::Unreadable, None), |(entry, stat)| {
                    let id = known.id(self.storage, self.folder, &entry.name);
                    (Item::Known(id, entry), Some(stat))
                }));
        }
        Ok(())
    }
}

impl Items for LocalItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async { self.next_item().map(|item| item.map(|(item, _)| item)) })
    }
}

struct LocalContents {
    shared: Arc<Shared>,
    /// `None` once the reading is over.
    file: Option<File>,
    size: u64,
    modified: Option<DateTime>,
    revision: u64,
    is_settled: bool,
}

impl Contents for LocalContents {
    fn size(&self) -> u64 {
        self.size
    }

    fn modified(&self) -> Option<DateTime> {
        self.modified
    }

    fn proof(&self) -> Proof {
        if self.is_settled {
            Proof::Revision(self.revision)
        } else {
            Proof::JustChanged
        }
    }

    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, Error>>> {
        Box::pin(async {
            let file = self.file.as_ref()?;
            let mut bytes = Vec::new();
            #[cfg(test)]
            faults::ON_READ.with_borrow_mut(|on_read| on_read.iter_mut().for_each(|f| f()));
            let read = self.shared.check_open().and_then(|()| {
                let read = file.take(PIECE).read_to_end(&mut bytes);
                let read = read.map_err(|error| from_io(&error))?;
                // At the end, it must still be what it was at the start.
                let is_same = read > 0
                    || rustix::fs::fstat(file).is_ok_and(|now| revision(&now) == self.revision);
                is_same.then_some(read).ok_or(Error::Changed)
            });
            match read {
                Ok(0) => {
                    self.file = None;
                    None
                }
                Ok(_) => Some(Ok(bytes)),
                Err(error) => {
                    self.file = None;
                    Some(Err(error))
                }
            }
        })
    }

    fn stop(&mut self) -> BoxFuture<'_, Result<(), Error>> {
        self.file = None;
        Box::pin(async { Ok(()) })
    }
}

/// A file that is being written. It is deleted unless it is finished.
struct LocalUpload {
    shared: Arc<Shared>,
    storage: StorageId,
    folder: Option<ObjectId>,
    parent: OwnedFd,
    name: String,
    file: File,
    size: u64,
    sent: u64,
    modified: Option<SystemTime>,
    is_kept: bool,
}

impl LocalUpload {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Errno> {
        // Its folder is still needed at the end.
        self.shared.known().touch(self.storage, self.folder);
        let written = self.file.write_all(bytes);
        written.map_err(|error| Errno::from_io_error(&error).unwrap_or(Errno::IO))
    }

    fn complete(&mut self) -> Result<ObjectId, Errno> {
        // The contents matter more than the date.
        let _ = self.modified.map(|date| self.file.set_modified(date));
        flush(&self.file)?;
        let _ = flush(&self.parent);
        // Somebody else may have moved it or its folder away, or put another one there.
        if !matches!(self.look(), Look::There(_)) {
            return Err(Errno::STALE);
        }
        self.is_kept = true;
        Ok(self.id())
    }

    /// What is now at the path that was wanted, even if its folder was replaced.
    fn look(&self) -> Look {
        let Ok(ours) = rustix::fs::fstat(&self.file) else {
            return Look::Unknown;
        };
        self.shared
            .look(self.storage, self.folder, &self.name, &ours)
    }

    /// Whether this file still has its name in the folder that is open, wherever that is now.
    fn is_there(&self) -> bool {
        let ours = rustix::fs::fstat(&self.file);
        let there = stat_at(&self.parent, OsStr::new(&self.name));
        let is_same = |a: Stat, b: Stat| (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino);
        matches!((ours, there), (Ok(ours), Ok(Some(there))) if is_same(ours, there))
    }

    fn id(&self) -> ObjectId {
        let mut known = self.shared.known();
        known.id(self.storage, self.folder, &self.name)
    }
}

/// What was found at the path of a file.
enum Look {
    /// The same file.
    There(Stat),
    /// Nothing, or another file.
    Gone,
    /// The storage isn't there, or doesn't answer.
    Unknown,
}

impl Upload for LocalUpload {
    fn holds_device(&self) -> bool {
        false
    }

    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), SendError>> {
        Box::pin(async move {
            self.shared.check_open()?;
            self.sent = self.sent.saturating_add(bytes.len() as u64);
            if self.sent > self.size {
                return Err(wrong_size());
            }
            self.put(&bytes).map_err(send_failure)
        })
    }

    fn finish(mut self: Box<Self>) -> BoxFuture<'static, Result<ObjectId, SendError>> {
        Box::pin(async move {
            self.shared.check_open()?;
            if self.sent != self.size {
                return Err(wrong_size());
            }
            self.complete().map_err(send_failure)
        })
    }

    fn cancel(self: Box<Self>) -> BoxFuture<'static, Option<ObjectId>> {
        // Dropping it deletes the file.
        Box::pin(async move {
            drop(self);
            None
        })
    }
}

fn wrong_size() -> SendError {
    Error::Device {
        detail: "not the promised size".into(),
    }
    .into()
}

impl Drop for LocalUpload {
    fn drop(&mut self) {
        if !self.is_kept && self.is_there() {
            let _ = rustix::fs::unlinkat(&self.parent, &*self.name, AtFlags::empty());
        }
    }
}

impl Modify for Local {
    fn abilities(&self, storage: StorageId) -> BoxFuture<'_, Result<Abilities, Error>> {
        Box::pin(async move {
            let folder = self.0.open_root(storage)?;
            let space = rustix::fs::fstatvfs(&folder).map_err(from_errno)?;
            let is_writable = !space.f_flag.contains(StatVfsMountFlags::RDONLY);
            Ok(Abilities {
                read_only: !is_writable,
                create_folder: is_writable,
                rename: is_writable,
                move_items: is_writable,
                delete: is_writable,
            })
        })
    }

    fn create_folder<'a>(
        &'a self,
        storage: StorageId,
        folder: Option<ObjectId>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        Box::pin(async move {
            change(|| {
                check(name)?;
                let parent = self.0.open_folder(storage, folder)?;
                let made = rustix::fs::mkdirat(&parent, name, Mode::from_raw_mode(0o777));
                made.map_err(from_errno)
            })
        })
    }

    fn rename<'a>(
        &'a self,
        storage: StorageId,
        object: ObjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        Box::pin(async move {
            change(|| {
                check(name)?;
                self.0.check_movable(storage, object)?;
                let folder = self.0.known().get(object).and_then(|item| item.parent);
                self.0.check_target(storage, folder, name)?;
                let (parent, old) = self.0.open_parent(storage, object)?;
                rename((&parent, &old), (&parent, name)).map_err(from_errno)?;
                self.0.known().set(object, folder, name);
                Ok(())
            })
        })
    }

    fn move_object(
        &self,
        storage: StorageId,
        object: ObjectId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            change(|| {
                self.0.check_movable(storage, object)?;
                let (parent, name) = self.0.open_parent(storage, object)?;
                self.0.check_target(storage, folder, &name)?;
                let target = self.0.open_folder(storage, folder)?;
                rename((&parent, &name), (&target, &name)).map_err(from_errno)?;
                self.0.known().set(object, folder, &name);
                Ok(())
            })
        })
    }

    fn delete(&self, storage: StorageId, object: ObjectId) -> BoxFuture<'_, Result<Answer, Error>> {
        let deleting = self.delete_until(storage, object, &Stop::new());
        // Nobody stops it.
        Box::pin(async move { Ok(deleting.await?.map(|_| ())) })
    }

    fn delete_until(
        &self,
        storage: StorageId,
        object: ObjectId,
        stop: &Stop,
    ) -> BoxFuture<'_, Result<Result<Deleted, Error>, Error>> {
        let stop = stop.clone();
        Box::pin(async move {
            change(|| {
                self.0.check_movable(storage, object)?;
                let (parent, name) = self.0.open_parent(storage, object)?;
                let name = OsStr::new(&name);
                let stat = stat_at(&parent, name).map_err(from_errno)?;
                let mut deleting = Deleting {
                    expected: identity(&stat.ok_or(Error::Changed)?),
                    stop: &stop,
                    until: None,
                    has_begun: false,
                };
                let checked = TreeCheck::new(&parent, name)
                    .and_then(|mut check| check.go_on(&parent, name, None, &stop));
                match checked {
                    Ok(_) => {}
                    Err(Errno::CANCELED) => return Ok(Deleted::Stopped { is_any_gone: false }),
                    Err(error) => {
                        return Err(match from_errno(error) {
                            Error::Changed => Error::Changed,
                            // Any other error would mean that something is gone already.
                            _ => Error::AccessDenied,
                        });
                    }
                }
                match deleting.delete(&parent, name, 0) {
                    Ok(()) => {}
                    Err(Errno::CANCELED) => {
                        let is_any_gone = deleting.has_begun;
                        return Ok(Deleted::Stopped { is_any_gone });
                    }
                    // This kind of error means that something is gone.
                    Err(error) if deleting.has_begun => {
                        let detail = error.to_string();
                        return Err(Error::Device { detail });
                    }
                    Err(error) => return Err(from_errno(error)),
                }
                self.0.known().forget(object);
                Ok(Deleted::All)
            })
        })
    }

    fn delete_copied(
        &self,
        storage: StorageId,
        file: ObjectId,
        proof: Proof,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            change(|| {
                let (parent, name) = self.0.open_parent(storage, file)?;
                let stat = stat_at(&parent, OsStr::new(&name)).map_err(from_errno)?;
                let is_same = stat.is_some_and(|stat| {
                    FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                        && proof == Proof::Revision(revision(&stat))
                });
                if !is_same {
                    return Err(Error::Changed);
                }
                // This never deletes a folder.
                rustix::fs::unlinkat(&parent, &*name, AtFlags::empty()).map_err(from_errno)?;
                self.0.known().forget(file);
                Ok(())
            })
        })
    }

    fn delete_empty(
        &self,
        storage: StorageId,
        folder: ObjectId,
    ) -> BoxFuture<'_, Result<Result<bool, Error>, Error>> {
        Box::pin(async move {
            change(|| {
                self.0.check_movable(storage, folder)?;
                let (parent, name) = self.0.open_parent(storage, folder)?;
                match rustix::fs::unlinkat(&parent, &*name, AtFlags::REMOVEDIR) {
                    // Linux has the one, and other systems may have the other.
                    Err(Errno::NOTEMPTY | Errno::EXIST) => return Ok(false),
                    deleted => deleted.map_err(from_errno)?,
                }
                self.0.known().forget(folder);
                Ok(true)
            })
        })
    }
}

/// Renames without replacing anything.
fn rename(from: (&OwnedFd, &str), to: (&OwnedFd, &str)) -> Result<(), Errno> {
    let exclusive =
        || rustix::fs::renameat_with(from.0, from.1, to.0, to.1, RenameFlags::NOREPLACE);
    #[cfg(test)]
    let exclusive = || {
        if crate::mac_folder::faults::NO_EXCLUSIVE_RENAME.get() {
            return Err(Errno::NOTSUP);
        }
        exclusive()
    };
    let renamed = exclusive();
    let is_taken = renamed == Err(Errno::EXIST);
    if !is_taken && !renamed.is_err_and(is_unsupported) {
        return renamed;
    }
    // Android's shared storage can't do that in one step. Something that takes the name right
    // after this check could be replaced, as over the cable.
    let old = stat_at(from.0, OsStr::new(from.1))?.ok_or(Errno::NOENT)?;
    match stat_at(to.0, OsStr::new(to.1))? {
        Some(new) if is_same_item(&old, &new) && from.1 != to.1 => return change_case(from, to),
        Some(_) => return Err(Errno::EXIST),
        None if is_taken => return Err(Errno::EXIST),
        None => {}
    }
    rustix::fs::renameat(from.0, from.1, to.0, to.1)
}

/// Changes only upper and lower case. Android's shared storage would say that it has done so,
/// and do nothing. So this takes two steps. If the phone stops in between, the item still has
/// a name that people recognise.
fn change_case(from: (&OwnedFd, &str), to: (&OwnedFd, &str)) -> Result<(), Errno> {
    for number in 2..100 {
        let between = numbered(to.1, number, MAX_NAME);
        if stat_at(to.0, OsStr::new(&between))?.is_some() {
            continue;
        }
        rustix::fs::renameat(from.0, from.1, to.0, &*between)?;
        #[cfg(test)]
        faults::BETWEEN.with_borrow_mut(|between| between.iter_mut().for_each(|f| f()));
        // Somebody else could have taken the names in the meantime. Then it keeps the one that
        // it has now, which the next look into the folder shows.
        let item = stat_at(to.0, OsStr::new(&between))?.ok_or(Errno::NOENT)?;
        let move_to = |(folder, name): (&OwnedFd, &str)| match stat_at(folder, OsStr::new(name))? {
            // Android remembers for a moment that the item itself had this name.
            Some(found) if !is_same_item(&item, &found) => Err(Errno::EXIST),
            _ => rustix::fs::renameat(to.0, &*between, folder, name),
        };
        let renamed = move_to(to);
        if renamed.is_err() {
            let _ = move_to(from);
        }
        return renamed;
    }
    Err(Errno::EXIST)
}

/// A file with two names isn't meant by this: replacing one by the other would do nothing.
fn is_same_item(a: &Stat, b: &Stat) -> bool {
    let is_folder = FileType::from_raw_mode(a.st_mode) == FileType::Directory;
    (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino) && (is_folder || a.st_nlink == 1)
}

/// Looks through everything that would be deleted, so that nothing is gone yet if it can't all
/// be deleted: folders that are too deep, that can't be read, or that belong to another storage.
///
/// It can stop anywhere and go on later. No folder stays open meanwhile, because Android ends an
/// app that keeps something open on a card that is taken out.
#[derive(Debug, PartialEq, Eq)]
struct TreeCheck {
    drive: u64,
    /// The folders on the way to where it is, beginning with the one that would be deleted.
    way: Vec<Level>,
}

#[derive(Debug, PartialEq, Eq)]
struct Level {
    name: OsString,
    /// The folders in it that weren't looked at.
    left: Vec<OsString>,
}

impl TreeCheck {
    /// Begins with an item in a folder. If that isn't a folder, there is nothing to check.
    fn new(parent: &OwnedFd, name: &OsStr) -> Result<Self, Errno> {
        let drive = drive(&rustix::fs::fstat(parent)?);
        // Others can go at any time, but the first one has to be there.
        stat_at(parent, name)?.ok_or(Errno::NOENT)?;
        let first = Level::open(parent, name, 0, drive)?;
        Ok(Self {
            drive,
            way: first.map(|(level, _)| level).into_iter().collect(),
        })
    }

    /// Looks further, and returns whether that was all. Each time, it gets a bit further.
    fn go_on(
        &mut self,
        parent: &OwnedFd,
        name: &OsStr,
        until: Option<Instant>,
        stop: &Stop,
    ) -> Result<bool, Errno> {
        let mut open: Vec<OwnedFd> = Vec::with_capacity(self.way.len());
        for level in &self.way {
            let (above, name) = match open.last() {
                None => (parent, name),
                Some(above) => (above, &*level.name),
            };
            match rustix::fs::openat(above, name, FOLDER, Mode::empty()) {
                Ok(folder) => open.push(folder),
                // Somebody else has deleted or moved it.
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => break,
                Err(error) => return Err(error),
            }
        }
        self.way.truncate(open.len());
        while let (Some(level), Some(folder)) = (self.way.last_mut(), open.last()) {
            if stop.is_stopped() {
                return Err(Errno::CANCELED);
            }
            if let Some(name) = level.left.pop() {
                if let Some((level, folder)) =
                    Level::open(folder, &name, self.way.len(), self.drive)?
                {
                    self.way.push(level);
                    open.push(folder);
                }
            } else {
                self.way.pop();
                open.pop();
            }
            if until.is_some_and(|until| Instant::now() >= until) {
                break;
            }
        }
        Ok(self.way.is_empty())
    }
}

impl Level {
    /// `None` if it isn't a folder, or gone.
    fn open(
        parent: &OwnedFd,
        name: &OsStr,
        depth: usize,
        drive_above: u64,
    ) -> Result<Option<(Self, OwnedFd)>, Errno> {
        let Some(stat) = stat_at(parent, name)? else {
            return Ok(None);
        };
        if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
            return Ok(None);
        }
        if depth == MAX_DEPTH {
            return Err(Errno::MLINK);
        }
        if drive(&stat) != drive_above {
            return Err(Errno::XDEV);
        }
        let folder = rustix::fs::openat(parent, name, FOLDER, Mode::empty())?;
        let mut left = Vec::new();
        for found in Dir::read_from(&folder)? {
            let found = found?;
            let is_folder = !matches!(found.file_name().to_bytes(), b"." | b"..")
                && matches!(found.file_type(), FileType::Directory | FileType::Unknown);
            if is_folder {
                left.push(OsStr::from_bytes(found.file_name().to_bytes()).to_owned());
            }
        }
        let name = name.to_owned();
        Ok(Some((Self { name, left }, folder)))
    }
}

/// Which item it is on the disk, whatever its name is.
fn identity(stat: &Stat) -> (u64, u64) {
    (drive(stat), stat.st_ino)
}

struct Deleting<'a> {
    /// What was checked. Another item can have its name by now.
    expected: (u64, u64),
    stop: &'a Stop,
    /// When to stop, but not before something is gone.
    until: Option<Instant>,
    /// Something is gone already.
    has_begun: bool,
}

/// So many names of a folder are read at once.
const NAMES_AT_ONCE: usize = 1_000;

impl Deleting<'_> {
    fn is_late(&self) -> bool {
        self.has_begun && self.until.is_some_and(|until| Instant::now() >= until)
    }

    /// Deletes an item, and first everything in it if it is a folder. Links are deleted, never
    /// followed.
    fn delete(&mut self, parent: &OwnedFd, name: &OsStr, depth: usize) -> Result<(), Errno> {
        if self.stop.is_stopped() || self.is_late() {
            return Err(Errno::CANCELED);
        }
        let stat = stat_at(parent, name)?.ok_or(Errno::NOENT)?;
        let is_expected = |stat: &Stat| depth > 0 || identity(stat) == self.expected;
        if !is_expected(&stat) {
            return Err(Errno::NOENT);
        }
        if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
            rustix::fs::unlinkat(parent, name, AtFlags::empty())?;
            self.has_begun = true;
            return Ok(());
        }
        if depth == MAX_DEPTH {
            return Err(Errno::MLINK);
        }
        let folder = rustix::fs::openat(parent, name, FOLDER, Mode::empty())?;
        // From here on, a new name changes nothing.
        if !is_expected(&rustix::fs::fstat(&folder)?) {
            return Err(Errno::NOENT);
        }
        loop {
            // Names first, because deleting while reading can leave some out. Not all of them, so
            // that going on in a very large folder doesn't take long each time.
            let mut names = Vec::new();
            for found in Dir::read_from(&folder)? {
                let found = found?;
                if !matches!(found.file_name().to_bytes(), b"." | b"..") {
                    names.push(found.file_name().to_owned());
                }
                if names.len() == NAMES_AT_ONCE {
                    break;
                }
            }
            let mut is_any_gone = false;
            for name in &names {
                let name = OsStr::from_bytes(name.to_bytes());
                match self.delete(&folder, name, depth + 1) {
                    Ok(()) => is_any_gone = true,
                    // Somebody else was faster.
                    Err(Errno::NOENT) => {}
                    Err(error) => return Err(error),
                }
            }
            if names.len() < NAMES_AT_ONCE || !is_any_gone {
                break;
            }
        }
        rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
        self.has_begun = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_that_were_not_used_for_a_while_are_forgotten() {
        let storage = StorageId(1);
        let mut known = Known::default();
        let [a, b, big] = ["a", "b", "big"].map(|name| known.id(storage, None, name));
        known.touch(storage, None);
        let inside = |known: &mut Known, folder, count: u64| {
            known.touch(storage, Some(folder));
            let mut ids = (0..count).map(|n| known.id(storage, Some(folder), &n.to_string()));
            let first = ids.next().unwrap();
            ids.for_each(drop);
            first
        };
        let in_a = inside(&mut known, a, 5);
        let in_b = inside(&mut known, b, 5);
        known.touch(storage, Some(a));
        let in_big = inside(&mut known, big, 50);
        known.make_room(58, 2);
        // The oldest one is enough.
        assert_eq!(known.path(storage, in_b), None);
        assert_eq!(known.path(storage, in_a).unwrap(), ["a", "0"]);
        // The one in use and the way to it stay, however large it is.
        known.touch(storage, None);
        known.make_room(10, 2);
        assert_eq!(known.path(storage, in_a), None);
        assert_eq!(known.path(storage, in_big).unwrap(), ["big", "0"]);
        // Nothing gets an old number.
        assert!(known.id(storage, Some(b), "0").0 > in_big.0);
        assert_eq!(known.id(storage, None, "b"), b);
        known.forget(big);
        assert_eq!(known.path(storage, in_big), None);
    }

    #[test]
    fn a_circle_of_folders_ends() {
        let storage = StorageId(1);
        let mut known = Known::default();
        let a = known.id(storage, None, "a");
        let b = known.id(storage, Some(a), "b");
        known.set(a, Some(b), "a");
        assert_eq!(known.path(storage, a), None);
    }
}

#[cfg(test)]
pub(crate) mod faults {
    use std::cell::{Cell, RefCell};

    type Hook = Box<dyn FnMut()>;

    thread_local! {
        /// Runs while an item has neither its old nor its new name.
        pub(crate) static BETWEEN: RefCell<Option<Hook>> = const { RefCell::new(None) };
        /// Files count as just changed. Otherwise tests would have to wait before each move.
        pub(crate) static JUST_CHANGED: Cell<bool> = const { Cell::new(false) };
        /// Runs before each piece of a file is read.
        pub(crate) static ON_READ: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }
}
