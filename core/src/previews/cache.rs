// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Previews on the Mac's disk.
//!
//! There are two folders, each with a limit of its own: `small` for thumbnails and starts of
//! files, and `files` for whole files. Every preview has an entry, a file with
//! what it belongs to and a checksum. The bytes of a small one follow in the same file. A
//! whole file is next to its entry, so that macOS can open it.
//!
//! - **The right file:** an entry says which device, storage, path, size and date it is for,
//!   and only counts if all of that is the same. IDs of objects aren't used, because phones
//!   give them to other files.
//! - **Crashes:** everything is written under another name first. The order of the writes
//!   isn't enforced, so after a power failure an entry can be wrong. The checksum shows it.
//! - **Two apps** can use the folder. A whole file is locked while it is written, and while
//!   somebody shows it, so nobody else removes it. The lock ends with the process.
//! - **Private:** only the user can read it, and Time Machine leaves it out. macOS may delete
//!   it at any time.

use std::collections::HashMap;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, PoisonError};
use std::time::SystemTime;

use rustix::fs::OFlags;
use serde::{Deserialize, Serialize};

use super::{MAX_THUMBNAIL, PreviewSource};
use crate::mac_folder::set_quarantine;
use crate::{DateTime, Session};

/// The name tells Spotlight to stay out.
const FOLDER: &str = "Previews.noindex";

/// Has to change with everything that is saved. Entries with another one are not used.
const FORMAT: &str = "ferry-preview-1";

/// More than an entry can have besides its bytes: MTP names have a limit.
const MAX_HEADER: u64 = 256 * 1024;

/// What a whole file is called while it arrives.
const NEW: &str = "new-";

/// The end of the name of an entry.
const ENTRY: &str = ".entry";

/// Which file a preview is of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Key {
    /// Only a hash, because this could be a serial number.
    device: String,
    /// Two phones can have the same serial number, and a card can be another one.
    storage: (String, bool, u64),
    path: String,
    size: u64,
    modified: Option<DateTime>,
    /// If the rest is only good for one connection, its number.
    visit: Option<u64>,
    /// If even that isn't enough, the number of the request. Nothing is kept with this. A
    /// whole file is there only for as long as it is shown.
    #[serde(skip_deserializing)]
    once: Option<u64>,
}

impl Key {
    /// For the file as the app saw it.
    pub(super) fn new(session: &Session, source: &PreviewSource) -> Self {
        let storage = session.known_storage(source.storage);
        // A changed file could not be told from the old one without a date.
        let is_certain = storage.is_some() && source.modified.is_some();
        // Next time, another phone could be at the same port.
        let has_number = session.device().has_serial_number();
        Self {
            device: format!("{:032x}", hash(session.device().key().as_bytes())),
            storage: storage.map_or_else(Default::default, |storage| {
                (storage.name, storage.removable, storage.capacity)
            }),
            path: source.path.to_string(),
            size: source.size,
            modified: source.modified,
            visit: (!has_number).then_some(session.visit),
            once: (!is_certain).then(random),
        }
    }

    /// The name for its files. Two keys could have the same, so entries are compared.
    fn name(&self) -> String {
        let text = serde_json::to_string(self).unwrap_or_default();
        format!("{:032x}", hash(text.as_bytes()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Kind {
    Thumbnail,
    Start,
    File,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
    kind: Kind,
    key: Key,
    len: u64,
    sum: u64,
}

/// Why something isn't in the cache.
#[derive(Debug)]
pub(super) enum CacheError {
    /// The disk is full, or the cache is full of files that are being shown.
    NoSpace,
    Disk(String),
}

impl From<io::Error> for CacheError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::NoSpace,
            // Has no path in it.
            _ => Self::Disk(error.to_string()),
        }
    }
}

pub(super) struct Cache {
    root: PathBuf,
    small: Shelf,
    files: Shelf,
    /// Bytes that have to stay free on the disk after a whole file was loaded.
    reserve: u64,
    tidied: Once,
}

impl Cache {
    /// Doesn't touch the disk yet.
    pub(super) fn new(folder: &Path, (small, files): (u64, u64), reserve: u64) -> Self {
        let root = folder.join(FOLDER);
        Self {
            small: Shelf::new(root.join("small"), small),
            files: Shelf::new(root.join("files"), files),
            root,
            reserve,
            tidied: Once::new(),
        }
    }

    /// Removes whole files that a crash has left. Only the first time does something.
    pub(super) fn tidy(&self) {
        self.tidied.call_once(|| {
            // Usually there is no folder yet, and otherwise the next file reports it.
            let _ = self.files.read();
        });
    }

    /// A file without a name, for the parts of a video. `None` if there is too little room.
    /// Also returns how much has to stay free: it must not be in the way of a copy.
    pub(super) fn nameless(&self) -> Option<(File, u64)> {
        self.prepare().ok()?;
        let reserve = self.reserve.saturating_mul(4);
        if free(&self.root).ok()? < reserve {
            return None;
        }
        let path = self.root.join(format!("{NEW}{:016x}", random()));
        let file = create(&path).ok()?;
        fs::remove_file(&path).ok()?;
        Some((file, reserve))
    }

    /// The largest file that fits.
    pub(super) fn largest_file(&self) -> u64 {
        self.files.most()
    }

    /// Returns the bytes of a small preview. Anything that is wrong is removed.
    pub(super) fn small(&self, key: &Key, kind: Kind) -> Option<Vec<u8>> {
        let path = self.small.folder.join(small_name(key, kind));
        let (header, bytes) = read_entry(&path, key, kind)?;
        if header.len != bytes.len() as u64 || header.sum != sum(&bytes) {
            let _ = fs::remove_file(&path);
            return None;
        }
        Some(bytes)
    }

    /// Keeps a small preview. It isn't worth an error if that is impossible.
    pub(super) fn keep_small(&self, key: &Key, kind: Kind, bytes: &[u8]) {
        if key.once.is_some() {
            return;
        }
        let keep = || -> Result<(), CacheError> {
            self.prepare()?;
            let entry = entry(key, kind, bytes.len() as u64, sum(bytes), bytes)?;
            self.small.make_room(entry.len() as u64)?;
            self.small.write_entry(&small_name(key, kind), &entry)
        };
        let _ = keep();
    }

    /// Returns a whole file, after reading all of it, unless `is_unwanted` says to stop.
    pub(super) fn file(
        &self,
        key: &Key,
        extension: &str,
        is_unwanted: &dyn Fn() -> bool,
    ) -> Option<PreviewFile> {
        let entry = self.files.folder.join(key.name() + ENTRY);
        let (header, _) = read_entry(&entry, key, Kind::File)?;
        let path = self.files.folder.join(file_name(key, extension));
        let open = || -> Option<PreviewFile> {
            let mut file = open(&path).ok()?;
            // Fails only if somebody is removing it.
            file.try_lock_shared().ok()?;
            let metadata = file.metadata().ok()?;
            if metadata.nlink() == 0 || metadata.len() != header.len || header.len != key.size {
                return None;
            }
            let mut sum = Sum::default();
            let mut piece = vec![0; 256 * 1024];
            loop {
                if is_unwanted() {
                    return None;
                }
                match file.read(&mut piece).ok()? {
                    0 => break,
                    len => sum.add(&piece[..len]),
                }
            }
            (sum.finish() == header.sum).then_some(PreviewFile {
                path,
                is_kept: true,
                _file: file,
            })
        };
        let file = open();
        if file.is_some() {
            // What was used last is removed last.
            let now = File::options().write(true).open(&entry);
            let _ = now.and_then(|entry| entry.set_modified(SystemTime::now()));
        } else if !is_unwanted() {
            let _ = fs::remove_file(&entry);
        }
        file
    }

    /// Makes room for a whole file and starts it.
    pub(super) fn start_file(&self, key: Key, extension: &str) -> Result<Incoming, CacheError> {
        self.prepare()?;
        self.files.make_room(key.size)?;
        if free(&self.root)? < key.size.saturating_add(self.reserve) {
            return Err(CacheError::NoSpace);
        }
        for _ in 0..3 {
            let path = self.files.folder.join(format!("{NEW}{:016x}", random()));
            let file = create(&path)?;
            // Between the two, somebody who tidies up can take it for a leftover.
            if file.try_lock().is_err() || file.metadata()?.nlink() == 0 {
                continue;
            }
            // Counts with its full size from now on, also for another app.
            let sized = file.set_len(key.size);
            let incoming = Incoming {
                file,
                path: Some(path),
                folder: self.files.folder.clone(),
                name: file_name(&key, extension),
                key,
                len: 0,
                sum: Sum::default(),
            };
            sized?;
            return Ok(incoming);
        }
        Err(CacheError::Disk("a new file disappeared".into()))
    }

    /// Removes everything except files that are arriving right now, also in another app. Files
    /// that are being shown go too: whoever has one open can still read it.
    pub(super) fn clear(&self) -> Result<(), CacheError> {
        let small = self.small.clear();
        self.files.clear()?;
        small
    }

    /// Creates the folders, also again if macOS has removed them.
    fn prepare(&self) -> Result<(), CacheError> {
        if let Some(parent) = self.root.parent() {
            fs::create_dir_all(parent)?;
        }
        for folder in [&self.root, &self.small.folder, &self.files.folder] {
            match DirBuilder::new().mode(0o700).create(folder) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let metadata = fs::symlink_metadata(folder)?;
                    if !metadata.is_dir() {
                        return Err(not_a_folder());
                    }
                    if metadata.mode() & 0o777 != 0o700 {
                        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
                    }
                }
                created => {
                    created?;
                    if *folder == self.root {
                        leave_out_of_backups(folder);
                    }
                }
            }
        }
        Ok(())
    }
}

/// One folder with a limit.
struct Shelf {
    folder: PathBuf,
    limit: u64,
    room: Mutex<Room>,
}

/// What is known without reading the folder again.
#[derive(Default)]
struct Room {
    /// The size when it was last read.
    total: Option<u64>,
    /// What this process has added since then. Another one could have added as much.
    added: u64,
}

/// The files that belong to one preview.
#[derive(Default)]
struct Group {
    size: u64,
    used: Option<SystemTime>,
    entry: Option<PathBuf>,
    others: Vec<PathBuf>,
}

impl Shelf {
    fn new(folder: PathBuf, limit: u64) -> Self {
        Self {
            folder,
            limit,
            room: Mutex::default(),
        }
    }

    /// The rest is for what another process adds without this one knowing.
    fn most(&self) -> u64 {
        self.limit / 10 * 9
    }

    /// Removes what wasn't used for the longest time, until `needed` bytes fit.
    fn make_room(&self, needed: u64) -> Result<(), CacheError> {
        let mut room = self.room.lock().unwrap_or_else(PoisonError::into_inner);
        let most = self.most().checked_sub(needed).ok_or(CacheError::NoSpace)?;
        let added = room.added + needed;
        if let Some(total) = room.total
            && added <= self.limit / 20
            && total + added <= self.most()
        {
            room.added = added;
            return Ok(());
        }
        let mut groups = self.read()?;
        let mut total = groups.iter().map(|group| group.size).sum::<u64>();
        if total > most {
            // Some more, so that this isn't necessary again for the next one.
            let goal = most.min(self.limit / 10 * 8);
            groups.sort_by_key(|group| group.used);
            for group in groups {
                if total <= goal {
                    break;
                }
                if group.remove(false) {
                    total -= group.size;
                }
            }
        }
        *room = Room {
            total: Some(total),
            added: needed,
        };
        if total > most {
            return Err(CacheError::NoSpace);
        }
        Ok(())
    }

    /// Everything in the folder. Removes what a crash has left.
    ///
    /// Everything that is ever removed was found here. So this makes sure that it is the
    /// folder of the cache, and not a link to one of the user's.
    fn read(&self) -> Result<Vec<Group>, CacheError> {
        for folder in self.folder.ancestors().take(2) {
            if !fs::symlink_metadata(folder)?.is_dir() {
                return Err(not_a_folder());
            }
        }
        let mut groups: HashMap<String, Group> = HashMap::new();
        for found in fs::read_dir(&self.folder)? {
            let found = found?;
            // It can be gone by now.
            let Ok(metadata) = found.metadata() else {
                continue;
            };
            let name = found.file_name().to_string_lossy().into_owned();
            let stem = name.split('.').next().unwrap_or(&name);
            let group = groups.entry(stem.to_owned()).or_default();
            group.size += metadata.len();
            group.used = group.used.max(metadata.modified().ok());
            if name.ends_with(ENTRY) && !name.starts_with(NEW) {
                group.used = metadata.modified().ok();
                group.entry = Some(found.path());
            } else {
                group.others.push(found.path());
            }
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        // Without an entry, nobody can find it. If it is just being written, it is locked.
        groups.retain(|group| group.entry.is_some() || !group.remove(false));
        Ok(groups)
    }

    fn clear(&self) -> Result<(), CacheError> {
        let mut room = self.room.lock().unwrap_or_else(PoisonError::into_inner);
        *room = Room::default();
        let groups = match self.read() {
            Ok(groups) => groups,
            // There never was anything, or macOS was faster.
            Err(error) => {
                let is_gone = fs::symlink_metadata(&self.folder)
                    .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
                return if is_gone { Ok(()) } else { Err(error) };
            }
        };
        for group in groups {
            if !group.is_arriving() && !group.remove(true) {
                return Err(CacheError::Disk("a preview can't be removed".into()));
            }
        }
        Ok(())
    }

    fn write_entry(&self, name: &str, bytes: &[u8]) -> Result<(), CacheError> {
        let new = self.folder.join(format!("{NEW}{:016x}", random()));
        let write = || -> Result<(), CacheError> {
            let mut file = create(&new)?;
            // If it is taken for a leftover, it can't be renamed, and that is all.
            let _ = file.try_lock();
            file.write_all(bytes)?;
            fs::rename(&new, self.folder.join(name))?;
            Ok(())
        };
        let written = write();
        if written.is_err() {
            let _ = fs::remove_file(&new);
        }
        written
    }
}

impl Group {
    /// Whether somebody is still writing it. Whoever only shows it shares the lock.
    fn is_arriving(&self) -> bool {
        self.entry.is_none()
            && self.others.iter().any(|path| {
                let lock = open(path).map(|file| file.try_lock_shared());
                matches!(lock, Ok(Err(TryLockError::WouldBlock)))
            })
    }

    /// Removes it, unless somebody needs it. Returns whether it is gone.
    fn remove(&self, even_if_shown: bool) -> bool {
        let mut locks = Vec::new();
        for path in &self.others {
            let Ok(file) = open(path) else { continue };
            match file.try_lock() {
                Err(TryLockError::WouldBlock) if !even_if_shown => return false,
                _ => locks.push(file),
            }
        }
        let paths = self.entry.iter().chain(&self.others);
        // All of them, also after one that failed.
        let mut is_gone = true;
        for path in paths {
            if let Err(error) = fs::remove_file(path) {
                is_gone &= error.kind() == io::ErrorKind::NotFound;
            }
        }
        is_gone
    }
}

/// A whole file that is arriving. It is removed if it doesn't get complete.
pub(super) struct Incoming {
    file: File,
    /// `None` once it has its final name.
    path: Option<PathBuf>,
    folder: PathBuf,
    name: String,
    key: Key,
    len: u64,
    sum: Sum,
}

impl Incoming {
    pub(super) fn len(&self) -> u64 {
        self.len
    }

    /// Adds the next bytes. Never pass more than the size of the file in total.
    pub(super) fn write(&mut self, bytes: &[u8]) -> Result<(), CacheError> {
        self.file.write_all(bytes)?;
        self.sum.add(bytes);
        self.len += bytes.len() as u64;
        Ok(())
    }

    /// Lets others find the complete file.
    pub(super) fn finish(mut self, cache: &Cache) -> Result<PreviewFile, CacheError> {
        debug_assert_eq!(self.len, self.key.size, "incomplete");
        let path = self.folder.join(&self.name);
        if let Some(new) = &self.path {
            // Quick Look can open it in another app.
            set_quarantine(&self.file);
            fs::rename(new, &path)?;
            self.path = None;
        }
        // Without an entry, it counts as a leftover as soon as nobody shows it any more.
        let is_kept = self.key.once.is_none();
        if is_kept {
            let sum = std::mem::take(&mut self.sum).finish();
            let entry = entry(&self.key, Kind::File, self.len, sum, &[])?;
            let name = self.key.name() + ENTRY;
            if let Err(error) = cache.files.write_entry(&name, &entry) {
                let _ = fs::remove_file(&path);
                return Err(error);
            }
        }
        let file = self.file.try_clone()?;
        // The clone shares the lock. For a moment nobody has it.
        if file.try_lock_shared().is_err() || file.metadata()?.nlink() == 0 {
            return Err(CacheError::Disk("a new file disappeared".into()));
        }
        Ok(PreviewFile {
            path,
            is_kept,
            _file: file,
        })
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

/// A copy of a file in the cache, for macOS to show. Its name isn't the original's, but it
/// has the same extension.
///
/// Keep this for as long as the file is shown. After that it can be removed at any time. Even
/// before that, it goes if the user clears the cache, or if macOS needs the space.
pub struct PreviewFile {
    path: PathBuf,
    /// Whether it can be found again.
    is_kept: bool,
    /// Holds the lock.
    _file: File,
}

impl Drop for PreviewFile {
    fn drop(&mut self) {
        if !self.is_kept {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl PreviewFile {
    /// Where it is. Don't change it, and don't log it.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl std::fmt::Debug for PreviewFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PreviewFile")
    }
}

/// The extension that a copy of this file may have. macOS chooses the preview by it.
pub(super) fn extension(name: &str) -> String {
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    let is_plain = extension.len() <= 12 && extension.bytes().all(|b| b.is_ascii_alphanumeric());
    if is_plain {
        extension.to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn not_a_folder() -> CacheError {
    CacheError::Disk("a cache folder is something else".into())
}

fn small_name(key: &Key, kind: Kind) -> String {
    let kind = match kind {
        Kind::Thumbnail => 't',
        Kind::Start => 's',
        Kind::File => 'f',
    };
    format!("{}-{kind}{ENTRY}", key.name())
}

fn file_name(key: &Key, extension: &str) -> String {
    // The middle keeps it apart from the entry, whatever the extension is.
    let dot = if extension.is_empty() { "" } else { "." };
    format!("{}.file{dot}{extension}", key.name())
}

fn entry(key: &Key, kind: Kind, len: u64, sum: u64, bytes: &[u8]) -> Result<Vec<u8>, CacheError> {
    let header = Header {
        format: FORMAT.into(),
        kind,
        key: key.clone(),
        len,
        sum,
    };
    let header = serde_json::to_string(&header);
    let mut entry = header
        .map_err(|error| CacheError::Disk(error.to_string()))?
        .into_bytes();
    entry.push(b'\n');
    entry.extend_from_slice(bytes);
    Ok(entry)
}

/// Reads an entry if it is for this file.
fn read_entry(path: &Path, key: &Key, kind: Kind) -> Option<(Header, Vec<u8>)> {
    let most = MAX_HEADER + MAX_THUMBNAIL as u64;
    let mut bytes = Vec::new();
    let file = open(path).ok()?;
    file.take(most).read_to_end(&mut bytes).ok()?;
    let end = bytes.iter().position(|byte| *byte == b'\n');
    let header = end.and_then(|end| serde_json::from_slice::<Header>(&bytes[..end]).ok());
    let header = header.filter(|header| header.format == FORMAT);
    let Some((end, header)) = end.zip(header) else {
        let _ = fs::remove_file(path);
        return None;
    };
    if header.key != *key || header.kind != kind {
        return None;
    }
    bytes.drain(..=end);
    if kind != Kind::File {
        let now = File::options().write(true).open(path);
        let _ = now.and_then(|entry| entry.set_modified(SystemTime::now()));
    }
    Some((header, bytes))
}

fn open(path: &Path) -> io::Result<File> {
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits();
    let flags = i32::try_from(flags).unwrap_or(0);
    OpenOptions::new().read(true).custom_flags(flags).open(path)
}

fn create(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true).mode(0o600);
    options.open(path)
}

fn free(folder: &Path) -> Result<u64, CacheError> {
    let stat = rustix::fs::statvfs(folder).map_err(io::Error::from)?;
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}

/// macOS leaves the usual folder for caches out of backups anyway, but not necessarily every
/// other one. This is what `tmutil addexclusion` does.
fn leave_out_of_backups(folder: &Path) {
    // The text "com.apple.backupd" as a binary property list.
    const VALUE: &[u8] = b"bplist00\x5f\x10\x11com.apple.backupd\x08\
        \0\0\0\0\0\0\x01\x01\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x1c";
    // Not every disk can store it.
    let _ = rustix::fs::setxattr(
        folder,
        "com.apple.metadata:com_apple_backup_excludeItem",
        VALUE,
        rustix::fs::XattrFlags::empty(),
    );
}

fn random() -> u64 {
    RandomState::new().hash_one(std::process::id())
}

/// FNV-1a with 128 bits. It never changes, unlike the standard library's.
fn hash(bytes: &[u8]) -> u128 {
    let start = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    bytes.iter().fold(start, |hash, byte| {
        (hash ^ u128::from(*byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b)
    })
}

/// A checksum against damage, not against anybody. It takes eight bytes at a time, because a
/// whole file is checked each time it is shown.
#[derive(Default)]
struct Sum {
    state: u64,
    /// The bytes that don't fill eight yet.
    rest: Vec<u8>,
    len: u64,
}

impl Sum {
    fn add(&mut self, bytes: &[u8]) {
        self.len += bytes.len() as u64;
        let missing = (8 - self.rest.len()) % 8;
        let (first, bytes) = bytes.split_at(missing.min(bytes.len()));
        self.rest.extend_from_slice(first);
        if self.rest.len() == 8 || self.rest.is_empty() {
            let rest = std::mem::take(&mut self.rest);
            let (words, _) = rest.as_chunks();
            for word in words {
                self.mix(*word);
            }
            let (words, rest) = bytes.as_chunks();
            for word in words {
                self.mix(*word);
            }
            self.rest.extend_from_slice(rest);
        }
    }

    fn mix(&mut self, word: [u8; 8]) {
        // Each step can be undone, so a single wrong word always changes the result.
        let mixed = (self.state ^ u64::from_le_bytes(word)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.state = mixed ^ (mixed >> 32);
    }

    fn finish(mut self) -> u64 {
        let mut last = [0; 8];
        last[..self.rest.len()].copy_from_slice(&self.rest);
        self.mix(last);
        self.mix(self.len.to_le_bytes());
        self.state
    }
}

fn sum(bytes: &[u8]) -> u64 {
    let mut sum = Sum::default();
    sum.add(bytes);
    sum.finish()
}

#[cfg(test)]
mod tests;
