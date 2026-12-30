// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files of the phone that this program runs on, as a [`Connection`].
//!
//! So everything above it, such as listing, copying, numbering and deleting, works on the
//! phone in the same way as from the Mac. Later, a paired Mac reaches the files through this
//! too.
//!
//! Only what is below a storage can be reached. Each request opens the folders along the way
//! one name at a time, relative to the one before and without following links. So neither
//! `..` nor a link leads out, not even one that appears between checking and opening.
//!
//! No storage is kept open between two requests, because Android ends programs that hold
//! something open on a card that is taken out.
//!
//! Requests block the thread until the storage has answered.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags, Stat, StatVfsMountFlags};
use rustix::io::Errno;

use crate::change::{Abilities, Answer, Modify};
use crate::mac_folder::{MacFolder, flush, is_unsupported, numbered, system_time};
use crate::pull::MAX_DEPTH;
use crate::transport::{
    BoxFuture, Connection, Contents, Item, Items, ObjectId, Part, SendError, SendFailure, Upload,
};
use crate::{DateTime, Entry, EntryKind, Error, Storage, StorageId};

/// The bytes that are read at once.
const PIECE: u64 = 256 * 1024;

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
    /// A number of its own, for as long as the program runs.
    pub id: u64,
    /// What Android calls it.
    pub name: String,
    /// Whether it can be taken out, like an SD card.
    pub removable: bool,
    /// Its top folder, as Android says. Nothing outside of it can be reached.
    pub path: PathBuf,
}

#[derive(Clone)]
pub(crate) struct Local(Arc<Shared>);

struct Shared {
    roots: Vec<Root>,
    known: Mutex<Known>,
    is_open: AtomicBool,
}

struct Root {
    storage: LocalStorage,
    /// The number of its file system. Once a card is taken out, its path can lead to
    /// something else.
    drive: u64,
}

/// The items that have an ID. An ID stands for a name in a folder, so everything in a folder
/// that is renamed or moved keeps its ID.
#[derive(Default)]
struct Known {
    items: Vec<Named>,
    ids: HashMap<Named, u64>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Named {
    storage: StorageId,
    parent: Option<ObjectId>,
    /// `None` once it was deleted, or something else has taken its name.
    name: Option<String>,
}

impl Known {
    fn id(&mut self, storage: StorageId, parent: Option<ObjectId>, name: &str) -> ObjectId {
        let named = Named {
            storage,
            parent,
            name: Some(name.to_owned()),
        };
        if let Some(id) = self.ids.get(&named) {
            return ObjectId(*id);
        }
        self.items.push(named.clone());
        let id = self.items.len() as u64;
        self.ids.insert(named, id);
        ObjectId(id)
    }

    fn get(&self, object: ObjectId) -> Option<&Named> {
        let index = usize::try_from(object.0.checked_sub(1)?).ok()?;
        self.items.get(index)
    }

    /// The names that lead to an item from the top of its storage.
    fn path(&self, storage: StorageId, object: ObjectId) -> Option<Vec<String>> {
        let mut path = Vec::new();
        let mut next = Some(object);
        while let Some(object) = next {
            let item = self.get(object).filter(|item| item.storage == storage)?;
            path.push(item.name.clone()?);
            next = item.parent;
        }
        path.reverse();
        Some(path)
    }

    /// The item is somewhere else now, or nowhere.
    fn set(&mut self, object: ObjectId, parent: Option<ObjectId>, name: Option<&str>) {
        let Some(old) = self.get(object).cloned() else {
            return;
        };
        self.ids.remove(&old);
        let new = Named {
            storage: old.storage,
            parent,
            name: name.map(str::to_owned),
        };
        if new.name.is_some()
            && let Some(replaced) = self.ids.insert(new.clone(), object.0)
            && replaced != object.0
            && let Some(replaced) = self.item_mut(replaced)
        {
            replaced.name = None;
        }
        if let Some(item) = self.item_mut(object.0) {
            *item = new;
        }
    }

    fn item_mut(&mut self, id: u64) -> Option<&mut Named> {
        self.items
            .get_mut(usize::try_from(id.checked_sub(1)?).ok()?)
    }
}

impl Local {
    /// Leaves out storages that aren't there.
    pub(crate) fn new(storages: Vec<LocalStorage>) -> Self {
        let roots = storages.into_iter().filter_map(|storage| {
            let stat = rustix::fs::stat(&storage.path).ok()?;
            Some(Root {
                storage,
                drive: drive(&stat),
            })
        });
        Self(Arc::new(Shared {
            roots: roots.collect(),
            known: Mutex::default(),
            is_open: AtomicBool::new(true),
        }))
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

    fn check_open(&self) -> Result<(), Error> {
        let is_open = self.is_open.load(Ordering::Acquire);
        is_open.then_some(()).ok_or(Error::Disconnected)
    }

    /// Opens the top folder of a storage. Its path comes from Android, so it may be a link.
    fn open_root(&self, storage: StorageId) -> Result<OwnedFd, Error> {
        self.check_open()?;
        let mut roots = self.roots.iter();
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
        let mut open = self.open_root(storage)?;
        let Some(folder) = folder else {
            return Ok(open);
        };
        let path = self.known().path(storage, folder).ok_or(Error::Changed)?;
        for name in path {
            let next = rustix::fs::openat(&open, &*name, FOLDER, Mode::empty());
            open = next.map_err(from_errno)?;
        }
        Ok(open)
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
            .and_then(|item| Some((item.parent, item.name?)))
            .ok_or(Error::Changed)?;
        Ok((self.open_folder(storage, parent)?, name))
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

/// Makes a change that affects one item, and says whether it was made.
fn change(change: impl FnOnce() -> Result<(), Error>) -> Result<Answer, Error> {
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
    let time = Timestamp::from_second(stat.st_mtime as i64).ok()?;
    let mut offset = zone.to_offset(time).seconds();
    // Long ago, clocks showed the time of the sun.
    if offset % 60 != 0 {
        offset = 0;
    }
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

fn zone() -> TimeZone {
    TimeZone::try_system().unwrap_or(TimeZone::UTC)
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
            for root in &self.0.roots {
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
                    name: root.storage.name.clone(),
                    removable: root.storage.removable,
                    capacity: space.f_blocks.saturating_mul(space.f_frsize),
                    free: space.f_bavail.saturating_mul(space.f_frsize),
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
            let open = self.0.open_folder(storage, folder)?;
            let names = Dir::read_from(&open).map_err(from_errno)?;
            Ok(Box::new(LocalItems {
                shared: Arc::clone(&self.0),
                storage,
                parent: folder,
                folder: open,
                names,
                zone: zone(),
            }) as Box<dyn Items>)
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
            }) as Box<dyn Contents>))
        })
    }

    fn thumbnail(
        &self,
        _: StorageId,
        _: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        // Android makes those, not this part.
        Box::pin(async { Ok(None) })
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
            // Never more than there is, whatever was asked for.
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
                modified,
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
    parent: Option<ObjectId>,
    folder: OwnedFd,
    names: Dir,
    zone: TimeZone,
}

impl Items for LocalItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async {
            loop {
                if let Err(error) = self.shared.check_open() {
                    return Some(Err(error));
                }
                let found = match self.names.next()? {
                    Ok(found) => found,
                    Err(error) => return Some(Err(from_errno(error))),
                };
                let name = found.file_name().to_bytes();
                if matches!(name, b"." | b"..") {
                    continue;
                }
                let stat = match stat_at(&self.folder, OsStr::from_bytes(name)) {
                    Ok(Some(stat)) => stat,
                    // Deleted in the meantime.
                    Ok(None) => continue,
                    Err(Errno::ACCESS | Errno::PERM) => return Some(Ok(Item::Unreadable)),
                    Err(error) => return Some(Err(from_errno(error))),
                };
                let name = std::str::from_utf8(name).ok();
                let entry = name.and_then(|name| entry(name, &stat, &self.zone));
                return Some(Ok(entry.map_or(Item::Unreadable, |entry| {
                    let mut known = self.shared.known();
                    let id = known.id(self.storage, self.parent, &entry.name);
                    Item::Known(id, entry)
                })));
            }
        })
    }
}

struct LocalContents {
    shared: Arc<Shared>,
    /// `None` once the reading is over.
    file: Option<File>,
    size: u64,
    modified: Option<DateTime>,
}

impl Contents for LocalContents {
    fn size(&self) -> u64 {
        self.size
    }

    fn modified(&self) -> Option<DateTime> {
        self.modified
    }

    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, Error>>> {
        Box::pin(async {
            let file = self.file.as_ref()?;
            let mut bytes = Vec::new();
            #[cfg(test)]
            faults::ON_READ.with_borrow_mut(|on_read| on_read.iter_mut().for_each(|f| f()));
            let read = self.shared.check_open().and_then(|()| {
                let read = file.take(PIECE).read_to_end(&mut bytes);
                read.map_err(|error| from_io(&error))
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
    modified: Option<DateTime>,
    is_kept: bool,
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
            let written = self.file.write_all(&bytes);
            written.map_err(|error| send_failure(Errno::from_io_error(&error).unwrap_or(Errno::IO)))
        })
    }

    fn finish(mut self: Box<Self>) -> BoxFuture<'static, Result<ObjectId, SendError>> {
        Box::pin(async move {
            self.shared.check_open()?;
            if self.sent != self.size {
                return Err(wrong_size());
            }
            // The contents matter more than the date.
            let date = self.modified.and_then(|date| system_time(date, &zone()));
            let _ = date.map(|date| self.file.set_modified(date));
            flush(&self.file).map_err(send_failure)?;
            let _ = flush(&self.parent);
            self.is_kept = true;
            let mut known = self.shared.known();
            Ok(known.id(self.storage, self.folder, &self.name))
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
        if self.is_kept {
            return;
        }
        // Somebody else may have put another file there.
        let ours = rustix::fs::fstat(&self.file);
        let there = stat_at(&self.parent, OsStr::new(&self.name));
        if let (Ok(ours), Ok(Some(there))) = (ours, there)
            && (ours.st_dev, ours.st_ino) == (there.st_dev, there.st_ino)
        {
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
                let (parent, old) = self.0.open_parent(storage, object)?;
                rename((&parent, &old), (&parent, name)).map_err(from_errno)?;
                let mut known = self.0.known();
                let folder = known.get(object).and_then(|item| item.parent);
                known.set(object, folder, Some(name));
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
                let (parent, name) = self.0.open_parent(storage, object)?;
                let target = self.0.open_folder(storage, folder)?;
                rename((&parent, &name), (&target, &name)).map_err(from_errno)?;
                self.0.known().set(object, folder, Some(&name));
                Ok(())
            })
        })
    }

    fn delete(&self, storage: StorageId, object: ObjectId) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            change(|| {
                let (parent, name) = self.0.open_parent(storage, object)?;
                let mut has_deleted = false;
                delete(&parent, OsStr::new(&name), 0, &mut has_deleted).map_err(|error| {
                    if has_deleted {
                        // This kind of error means that something is gone.
                        Error::Device {
                            detail: error.to_string(),
                        }
                    } else {
                        from_errno(error)
                    }
                })?;
                self.0.known().set(object, None, None);
                Ok(())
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
        let renamed = rustix::fs::renameat(to.0, &*between, to.0, to.1);
        if renamed.is_err() {
            let _ = rustix::fs::renameat(to.0, &*between, from.0, from.1);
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

/// Deletes an item, and first everything in it if it is a folder. Links are deleted, never
/// followed.
fn delete(
    parent: &OwnedFd,
    name: &OsStr,
    depth: usize,
    has_deleted: &mut bool,
) -> Result<(), Errno> {
    let stat = stat_at(parent, name)?.ok_or(Errno::NOENT)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        rustix::fs::unlinkat(parent, name, AtFlags::empty())?;
        *has_deleted = true;
        return Ok(());
    }
    if depth == MAX_DEPTH {
        return Err(Errno::MLINK);
    }
    let folder = rustix::fs::openat(parent, name, FOLDER, Mode::empty())?;
    // All names first, because deleting while reading can leave some out.
    let mut names = Vec::new();
    for found in Dir::read_from(&folder)? {
        let found = found?;
        if !matches!(found.file_name().to_bytes(), b"." | b"..") {
            names.push(found.file_name().to_owned());
        }
    }
    for name in names {
        let name = OsStr::from_bytes(name.to_bytes());
        match delete(&folder, name, depth + 1, has_deleted) {
            // Somebody else was faster.
            Ok(()) | Err(Errno::NOENT) => {}
            Err(error) => return Err(error),
        }
    }
    rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    *has_deleted = true;
    Ok(())
}

#[cfg(test)]
pub(crate) mod faults {
    use std::cell::RefCell;

    type Hook = Box<dyn FnMut()>;

    thread_local! {
        /// Runs before each piece of a file is read.
        pub(crate) static ON_READ: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }
}
