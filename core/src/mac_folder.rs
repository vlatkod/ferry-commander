// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Writes copies into folders on the Mac, and reads files from there.
//!
//! Everything is opened relative to a folder that is already open, one name at a
//! time and without following symbolic links. So no name from a device can lead
//! out of the folder, even if someone swaps a folder for a link meanwhile.

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use jiff::civil;
use jiff::tz::{Offset, TimeZone};
use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, RenameFlags, Stat, XattrFlags};
use rustix::io::Errno;

use crate::device::stable_hash;
use crate::follow::Mark;
use crate::guard::{Guard, Numbers, Verdict};
use crate::steps::step;
use crate::transport::Proof;
use crate::{DateTime, DeviceId, DevicePath, OnConflict, PullError, StorageId};

mod read;

use read::{changed, modified};

pub(crate) use read::{Copied, MacItem, Original, is_same_date, is_settled};

/// The extended attribute of a temporary file that says what it is a copy of.
#[cfg(target_vendor = "apple")]
const RECORD: &str = "dev.ferry.unfinished-copy";
/// Linux only allows names that start like this. The tests also run there.
#[cfg(not(target_vendor = "apple"))]
const RECORD: &str = "user.dev.ferry.unfinished-copy";

/// The tags that the Finder shows, in the form in which it stores them.
#[cfg(target_vendor = "apple")]
const TAGS: &str = "com.apple.metadata:_kMDItemUserTags";
#[cfg(not(target_vendor = "apple"))]
const TAGS: &str = "user.dev.ferry.tags";

/// The mark of a file that came from outside, which makes macOS check it before it is opened.
#[cfg(target_vendor = "apple")]
const QUARANTINE: &str = "com.apple.quarantine";
#[cfg(not(target_vendor = "apple"))]
const QUARANTINE: &str = "user.dev.ferry.quarantine";

/// Far more than any real list of tags needs, in bytes.
const MAX_TAGS: usize = 64 * 1024;

/// After this many bytes, what has arrived is made safe from a crash.
const SAVE_EVERY: u64 = 256 * 1024 * 1024;

/// The longest name that every Mac file system can store, in bytes.
const MAX_NAME: usize = 255;

/// A folder on the Mac to copy into, or from.
///
/// It stays the same folder if it is renamed or moved while it is in use.
#[derive(Debug)]
pub struct MacFolder(OwnedFd);

impl From<OwnedFd> for MacFolder {
    fn from(folder: OwnedFd) -> Self {
        Self(folder)
    }
}

impl MacFolder {
    /// Opens a folder.
    ///
    /// # Errors
    ///
    /// Returns [`PullError::Disk`] if it isn't there, isn't a folder, or can't be
    /// read.
    pub fn open(path: &Path) -> Result<Self, PullError> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let folder = rustix::fs::openat(CWD, path, flags, Mode::empty())?;
        Ok(Self(folder))
    }

    /// Opens a folder in this folder. `None` means there is nothing by that name.
    pub(crate) fn subfolder(&self, name: &str) -> Result<Option<Self>, PullError> {
        check_name(name)?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        match rustix::fs::openat(&self.0, name, flags, Mode::empty()) {
            Ok(folder) => Ok(Some(Self(folder))),
            Err(Errno::NOENT) => Ok(None),
            // A file or a symbolic link.
            Err(Errno::NOTDIR | Errno::LOOP) => Err(PullError::NameTaken),
            Err(error) => Err(name_error(error)),
        }
    }

    /// Opens a folder in this folder, and creates it if necessary.
    pub(crate) fn make_subfolder(&self, name: &str) -> Result<Self, PullError> {
        if let Some(folder) = self.subfolder(name)? {
            return Ok(folder);
        }
        match rustix::fs::mkdirat(&self.0, name, Mode::from_raw_mode(0o777)) {
            Ok(()) => self.flush()?,
            Err(Errno::EXIST) => {}
            Err(error) => return Err(name_error(error)),
        }
        self.subfolder(name)?.ok_or_else(|| PullError::Disk {
            detail: "a new folder disappeared".into(),
        })
    }

    /// Whether something has this name, in the sense of this file system. Most
    /// ignore upper and lower case.
    pub(crate) fn has(&self, name: &str) -> Result<bool, PullError> {
        check_name(name)?;
        Ok(self.stat(name).map_err(name_error)?.is_some())
    }

    /// The file that a copy called `name` would replace. Anything else with that name
    /// is in the way.
    pub(crate) fn replaceable(&self, name: &str) -> Result<Option<Replaceable>, PullError> {
        check_name(name)?;
        match self.stat(name).map_err(name_error)? {
            Some(stat) if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile => {
                Err(PullError::NameTaken)
            }
            found => Ok(found.map(Replaceable)),
        }
    }

    /// Whether two names stand for the same file on this disk.
    pub(crate) fn is_same(&self, a: &str, b: &str) -> Result<bool, Errno> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        // While it is open, its number can't change.
        let file = File::from(rustix::fs::openat(&self.0, a, flags, Mode::empty())?);
        self.is_at(b, &file)
    }

    /// Tells this folder apart from all others that exist at the same time.
    pub(crate) fn identity(&self) -> Result<(u64, u64), PullError> {
        let metadata = File::from(self.0.try_clone()?).metadata()?;
        #[cfg(test)]
        return Ok((crate::steps::drive(metadata.dev()), metadata.ino()));
        #[cfg(not(test))]
        Ok((metadata.dev(), metadata.ino()))
    }

    /// Free space in bytes. macOS can sometimes make more room by deleting caches,
    /// which isn't counted.
    pub(crate) fn free(&self) -> Result<u64, PullError> {
        #[cfg(test)]
        if let Some(free) = faults::FREE.get() {
            return Ok(free);
        }
        let stat = rustix::fs::fstatfs(&self.0)?;
        // The type of the block size depends on the system.
        let block = u64::try_from(i128::from(stat.f_bsize)).unwrap_or(0);
        Ok(stat.f_bavail.saturating_mul(block))
    }

    /// How many bytes of this source are here already, from an unfinished copy.
    pub(crate) fn unfinished(&self, source: &Source) -> Result<u64, PullError> {
        let found = self.find_unfinished(source)?;
        Ok(found.map_or(0, |(_, _, kept)| kept.len))
    }

    /// Continues the unfinished copy of this source, or starts a new one. `old` is the
    /// file that it will replace.
    pub(crate) fn partial(
        &self,
        source: Source,
        old: Option<&Replaceable>,
    ) -> Result<Partial<'_>, PullError> {
        // Whoever opens the file in time can read everything that is written to it
        // later. So at first it is private if the old file may be.
        let mode = Mode::from_raw_mode(if old.is_some() { 0o600 } else { 0o666 });
        let found = self.find_unfinished(&source)?;
        let (name, file, Kept { len, proof }) = if let Some(found) = found {
            found
        } else {
            let (name, file) = self.create_unfinished(&source, mode)?;
            (name, file, Kept::default())
        };
        let mut partial = Partial {
            folder: self,
            name,
            file,
            source,
            proof,
            len: 0,
            saved: 0,
            fate: Fate::Keep,
            guard: None,
        };
        if let Some(old) = old {
            partial.hide_like(old)?;
        }
        partial.cut(len)?;
        // Without the note, which some file systems can't store, the file can't be
        // recognised later.
        if partial.note(len).is_err() {
            partial.fate = Fate::Remove;
        }
        step("a partial file is there");
        Ok(partial)
    }

    /// Finds this source's temporary file, and the number of its bytes that can be
    /// trusted. That is 0 if the source has changed.
    ///
    /// The file is locked until it is closed, so two copies never share one. If this
    /// program starts another one, that holds the lock too for a moment. Then this
    /// takes the file for one in use, and the copy starts again in a second file.
    /// A lock can only ever keep a file from being used, so nothing else happens.
    ///
    /// An empty file without a note is used too, but only if there is nothing
    /// better. It is left over from a crash right after it was created, or another
    /// copy is about to lock it and will then choose another name.
    fn find_unfinished(&self, source: &Source) -> Result<Option<(String, File, Kept)>, PullError> {
        let flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let mut empty = None;
        for number in 0..4 {
            let name = source.temporary_name(number);
            let Ok(file) = rustix::fs::openat(&self.0, &*name, flags, Mode::empty()) else {
                continue;
            };
            let file = File::from(file);
            if file.try_lock().is_err() {
                continue;
            }
            let Some(size) = self.size_if_temporary(&name, &file)? else {
                continue;
            };
            let record = read_note(&file);
            if let Some(kept) = record.and_then(|record| source.trusted(&record)) {
                let kept = if kept.len <= size {
                    kept
                } else {
                    Kept::default()
                };
                return Ok(Some((name, file, kept)));
            }
            if size == 0 {
                empty = empty.or(Some((name, file, Kept::default())));
            }
        }
        Ok(empty)
    }

    /// Removes what unfinished copies of one original have left, by its
    /// [`Source::place`]. Returns the names of files that are called like one but aren't
    /// marked as one. After a crash that can be the file that was to be replaced.
    pub(crate) fn discard_unfinished(&self, place: u64) -> Result<Vec<String>, PullError> {
        let flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let mut others = Vec::new();
        for number in 0..4 {
            let name = temporary_name(place, number);
            let file = match rustix::fs::openat(&self.0, &*name, flags, Mode::empty()) {
                Ok(file) => File::from(file),
                Err(Errno::NOENT) => continue,
                Err(_) => {
                    others.push(name);
                    continue;
                }
            };
            // Another copy of the same original may be using it.
            if let Err(TryLockError::WouldBlock) = file.try_lock() {
                continue;
            }
            let Some(size) = self.size_if_temporary(&name, &file)? else {
                others.push(name);
                continue;
            };
            let start = format!("1 {place:016x} ");
            let is_ours = read_note(&file).is_some_and(|note| note.starts_with(&start));
            if is_ours || size == 0 {
                rustix::fs::unlinkat(&self.0, &*name, AtFlags::empty())?;
            } else {
                others.push(name);
            }
        }
        Ok(others)
    }

    /// On a phone: removes what ended copies of one original have left, if the storage can't
    /// note what they are. Android ends apps at any time, so there can be many. Their names
    /// are only used for that, because nothing is ever replaced there.
    ///
    /// Keep what this returns until the copy is over. Android's shared storage has no locks, so
    /// only this says that another copy of the same original is running. The app has only one
    /// process.
    #[must_use]
    pub(crate) fn remove_leftovers(&self, place: u64) -> InUse {
        // Locked until the end, so that no other copy begins meanwhile.
        let mut all = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        let count = all.entry(place).or_default();
        *count += 1;
        if *count > 1 {
            return InUse(place);
        }
        let flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        for number in 0..100 {
            let name = temporary_name(place, number);
            let Ok(file) = rustix::fs::openat(&self.0, &*name, flags, Mode::empty()) else {
                continue;
            };
            let file = File::from(file);
            // Another program is using it, or this copy can continue it.
            let is_locked = matches!(file.try_lock(), Err(TryLockError::WouldBlock));
            if is_locked || read_note(&file).is_some() {
                continue;
            }
            if let Ok(Some(_)) = self.size_if_temporary(&name, &file) {
                let _ = rustix::fs::unlinkat(&self.0, &*name, AtFlags::empty());
            }
        }
        InUse(place)
    }

    /// The names of what could be unfinished copies of this original.
    pub(crate) fn unfinished_names(&self, place: u64) -> Vec<String> {
        let names = (0..4).map(|number| temporary_name(place, number));
        names
            .filter(|name| !matches!(self.stat(name), Ok(None)))
            .collect()
    }

    /// Whether a finished copy is still where it was put.
    pub(crate) fn has_copy(&self, copy: &Placed, size: u64) -> Result<bool, Errno> {
        let Some(stat) = self.stat(&copy.name)? else {
            return Ok(false);
        };
        let is_file = FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile;
        // Some disks give an empty file a new number each time.
        let is_same = size == 0
            || (identity(&stat) == copy.numbers.file && copy.numbers.look_like(&Replaceable(stat)));
        Ok(is_file && is_same && u64::try_from(stat.st_size) == Ok(size))
    }

    /// Finds the file with this number under `name`, or under one of the names that "Keep
    /// Both" would have given it.
    pub(crate) fn find_numbered(&self, name: &str, file: u64) -> Option<(String, Replaceable)> {
        let numbers = (2..10_000).map(|number| numbered(name, number, MAX_NAME));
        let mut taken = std::iter::once(name.to_owned())
            .chain(numbers)
            .take_while(|name| self.has(name) == Ok(true));
        taken.find_map(|name| {
            let found = self.replaceable(&name).ok().flatten()?;
            (found.identity().1 == file).then_some((name, found))
        })
    }

    /// Whether the file with this name could be a copy with this size and date.
    pub(crate) fn looks_like(&self, name: &str, size: u64, modified: Option<DateTime>) -> bool {
        let date = modified.and_then(|date| system_time(date, &TimeZone::try_system().ok()?));
        let (Some(date), Ok(Some(file))) = (date, self.original(name)) else {
            return false;
        };
        let distance = |found: SystemTime| {
            let distance = found.duration_since(date);
            distance.unwrap_or_else(|error| error.duration())
        };
        // FAT32 only stores every second second.
        file.version().size() == size
            && file
                .modified()
                .is_some_and(|found| distance(found) <= Duration::from_secs(2))
    }

    fn create_unfinished(&self, source: &Source, mode: Mode) -> Result<(String, File), PullError> {
        let flags = OFlags::RDWR
            | OFlags::CREATE
            | OFlags::EXCL
            | OFlags::NOFOLLOW
            | OFlags::NONBLOCK
            | OFlags::CLOEXEC;
        for number in 0..100 {
            let name = source.temporary_name(number);
            let file = match rustix::fs::openat(&self.0, &*name, flags, mode) {
                Ok(file) => File::from(file),
                Err(Errno::EXIST) => continue,
                Err(error) => return Err(error.into()),
            };
            #[cfg(test)]
            faults::reach(faults::Moment::Created);
            // Another copy has found it already and uses it. Without support for
            // locks nobody can lock it, so nobody else uses it.
            if let Err(TryLockError::WouldBlock) = file.try_lock() {
                continue;
            }
            // Or that copy is done with it already.
            if self.size_if_temporary(&name, &file)? == Some(0) {
                return Ok((name, file));
            }
        }
        Err(PullError::NameTaken)
    }

    /// The size of a file that was just locked, or `None` if it isn't a temporary
    /// file any more. Before it was locked, another copy may have filled it and
    /// given it its final name. So check this before changing anything in it.
    fn size_if_temporary(&self, name: &str, file: &File) -> Result<Option<u64>, PullError> {
        let stat = rustix::fs::fstat(file)?;
        // A second name means that someone else relies on the contents.
        let is_temporary = self.is_at(name, file)?
            && FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
            && stat.st_nlink == 1;
        Ok(u64::try_from(stat.st_size).ok().filter(|_| is_temporary))
    }

    fn stat(&self, name: &str) -> Result<Option<Stat>, Errno> {
        match rustix::fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(stat)),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Whether this open file is the one that has this name.
    fn is_at(&self, name: &str, file: &File) -> Result<bool, Errno> {
        // Both are asked now: exFAT renumbers a file once it isn't empty any more.
        let open = rustix::fs::fstat(file)?;
        let found = self.stat(name)?;
        Ok(found.is_some_and(|found| found.st_dev == open.st_dev && found.st_ino == open.st_ino))
    }

    /// Gives a file its final name. Returns `EXIST` if anything has that name, even
    /// if it appeared just now.
    fn rename_to_free_name(&self, file: &File, from: &str, to: &str) -> Result<(), Errno> {
        // Only a note that isn't in a file of its own shows that the disk can store
        // attributes. In any doubt, the name's companion counts.
        let stores_attributes = read_note(file).is_some() && self.stat(&companion(from))?.is_none();
        if !stores_attributes {
            self.check_companion(to)?;
        }
        let rename =
            || rustix::fs::renameat_with(&self.0, from, &self.0, to, RenameFlags::NOREPLACE);
        #[cfg(test)]
        let rename = || {
            if faults::NO_EXCLUSIVE_RENAME.get() {
                return Err(Errno::NOTSUP);
            }
            rename()
        };
        let renamed = rename();
        if !renamed.is_err_and(is_unsupported) {
            return renamed;
        }

        // exFAT can't do that in one step, nor can some network drives. There, an
        // empty file reserves the name first. Creating it fails if the name is
        // taken, so the rename can only ever replace our own empty file. A crash
        // between the two steps leaves the empty file behind.
        self.check_companion(to)?;
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let reserved = rustix::fs::openat(&self.0, to, flags, Mode::from_raw_mode(0o666))?;
        let reserved = File::from(reserved);
        let is_untouched =
            || Ok(self.is_at(to, &reserved)? && rustix::fs::fstat(&reserved)?.st_size == 0);
        #[cfg(test)]
        faults::reach(faults::Moment::Reserved);
        if !is_untouched()? {
            return Err(Errno::EXIST);
        }
        #[cfg(test)]
        faults::reach(faults::Moment::Checked);
        let renamed = rustix::fs::renameat(&self.0, from, &self.0, to);
        if renamed.is_err() && is_untouched()? {
            rustix::fs::unlinkat(&self.0, to, AtFlags::empty())?;
        }
        renamed
    }

    /// exFAT, FAT32 and some network drives can't store extended attributes. There,
    /// macOS keeps those of `a.jpg` in a file called `._a.jpg`, and renaming a file
    /// to `a.jpg` silently replaces that one too. So a name is only free if both
    /// are, and a file of the phone with such a name could be lost later.
    ///
    /// One that macOS made for an `a.jpg` which is gone is in nobody's way. It stays behind
    /// if a camera, a TV or Windows deletes `a.jpg`.
    ///
    /// If `._a.jpg` appears right after this check, it is still replaced. There is
    /// no way to rename without that.
    fn check_companion(&self, name: &str) -> Result<(), Errno> {
        // Android has no such files. There, these are names like any other.
        if cfg!(target_os = "android") {
            return Ok(());
        }
        if name.starts_with("._") {
            return Err(Errno::INVAL);
        }
        let companion = companion(name);
        match self.stat(&companion) {
            Ok(Some(_)) if self.stat(name)?.is_none() && self.holds_attributes(&companion) => {
                Ok(())
            }
            Ok(Some(_)) => Err(Errno::EXIST),
            Ok(None) | Err(Errno::NAMETOOLONG) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Waits until names given or removed in this folder are on the disk.
    fn flush(&self) -> Result<(), PullError> {
        Ok(flush(&self.0)?)
    }
}

/// A file that a copy can replace, as it was when it was looked at.
#[derive(Clone, Copy)]
pub(crate) struct Replaceable(Stat);

impl Replaceable {
    pub(crate) fn identity(&self) -> (u64, u64) {
        identity(&self.0)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.st_size == 0
    }

    /// The size, and the date in seconds and nanoseconds.
    pub(crate) fn version(&self) -> (u64, (i64, i64)) {
        (
            u64::try_from(self.0.st_size).unwrap_or(0),
            modified(&self.0),
        )
    }

    /// When anything about the file was changed last. Unlike its date, no app can set this.
    pub(crate) fn changed(&self) -> (i64, i64) {
        changed(&self.0)
    }

    /// Whether the same file has other names too.
    pub(crate) fn has_links(&self) -> bool {
        self.0.st_nlink > 1
    }

    /// The bytes that become free when it is deleted. After "Duplicate" on APFS it
    /// can be less, which only shows at the next check of the free space.
    #[allow(clippy::useless_conversion, reason = "the types depend on the system")]
    pub(crate) fn space(&self) -> u64 {
        if self.has_links() {
            return 0;
        }
        let stored = u64::try_from(self.0.st_blocks).unwrap_or(0);
        let size = u64::try_from(self.0.st_size).unwrap_or(0);
        size.min(stored.saturating_mul(512))
    }

    /// Who may read and write it. Not the bits that let a program run as someone
    /// else, because the new contents come from elsewhere.
    fn mode(&self) -> Mode {
        Mode::from_raw_mode(self.0.st_mode) & (Mode::RWXU | Mode::RWXG | Mode::RWXO)
    }

    /// Whether it is still the same file with the same contents.
    fn is(&self, other: &Self) -> bool {
        let version = |stat: &Stat| {
            let modified = (stat.st_mtime, stat.st_mtime_nsec);
            (stat.st_dev, stat.st_ino, stat.st_size, modified)
        };
        version(&self.0) == version(&other.0)
    }
}

/// Tells a file or folder apart from all others that exist at the same time.
#[allow(
    clippy::unnecessary_cast,
    clippy::cast_sign_loss,
    reason = "the types depend on the system"
)]
fn identity(stat: &Stat) -> (u64, u64) {
    #[cfg(test)]
    if faults::RENUMBERS_EMPTY.get() && stat.st_size == 0 {
        return faults::new_identity();
    }
    let drive = stat.st_dev as u64;
    #[cfg(test)]
    let drive = crate::steps::drive(drive);
    (drive, stat.st_ino as u64)
}

/// What a temporary file is a copy of.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    /// Stands for the device, the storage and the path. It is a hash, because a
    /// serial number doesn't belong in a file that people may pass on.
    place: u64,
    /// The size and date. `None` if the device doesn't tell the date: then nobody
    /// can say later whether the file has changed.
    version: Option<String>,
}

impl Source {
    pub(crate) fn new(
        device: &DeviceId,
        storage: StorageId,
        path: &DevicePath,
        size: u64,
        modified: Option<DateTime>,
    ) -> Self {
        Self {
            place: stable_hash(&format!("{:?} {} {path}", device.key(), storage.0)),
            version: modified.map(|date| {
                let DateTime {
                    year,
                    month,
                    day,
                    hour,
                    minute,
                    second,
                    utc_offset_minutes: offset,
                } = date;
                let offset = offset.map_or("-".into(), |offset| offset.to_string());
                format!("{size} {year}-{month}-{day}T{hour}:{minute}:{second} {offset}")
            }),
        }
    }

    pub(crate) fn place(&self) -> u64 {
        self.place
    }

    fn temporary_name(&self, number: u32) -> String {
        temporary_name(self.place, number)
    }

    fn record(&self, kept: Kept) -> String {
        let version = self.version.as_deref().unwrap_or("unknown");
        let proof = match kept.proof {
            Proof::Looks => String::new(),
            Proof::Revision(revision) => format!(" r{revision:x}"),
            Proof::JustChanged => " changed".into(),
        };
        format!("1 {:016x} {} {version}{proof}", self.place, kept.len)
    }

    /// Reads a record. `None` means that it belongs to another source.
    fn trusted(&self, record: &str) -> Option<Kept> {
        let mut parts = record.splitn(4, ' ');
        let is_same_place = parts.next()? == "1" && parts.next()? == format!("{:016x}", self.place);
        let len = parts.next()?.parse().ok()?;
        let version = parts.next()?;
        if !is_same_place {
            return None;
        }
        let known = self.version.as_deref();
        let proof = match known.and_then(|known| version.strip_prefix(known)) {
            Some("") => Some(Proof::Looks),
            Some(" changed") => Some(Proof::JustChanged),
            Some(rest) => rest
                .strip_prefix(" r")
                .and_then(|revision| u64::from_str_radix(revision, 16).ok())
                .map(Proof::Revision),
            None => None,
        };
        Some(proof.map_or(Kept::default(), |proof| Kept { len, proof }))
    }
}

/// What an unfinished copy already has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kept {
    /// Bytes that can be trusted.
    len: u64,
    /// What the device said about the file that they came from.
    proof: Proof,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            len: 0,
            proof: Proof::Looks,
        }
    }
}

/// An original that is being copied by this program, by its [`Source::place`].
pub(crate) struct InUse(u64);

static IN_USE: Mutex<BTreeMap<u64, usize>> = Mutex::new(BTreeMap::new());

impl Drop for InUse {
    fn drop(&mut self) {
        let mut all = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = all.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                all.remove(&self.0);
            }
        }
    }
}

fn temporary_name(place: u64, number: u32) -> String {
    format!(".ferry-{place:016x}-{number}.partial")
}

/// A copy that isn't complete yet, under a temporary name.
///
/// When it is dropped, for whatever reason, what has arrived is kept to continue
/// later, unless it can't be recognised again or [`remove`](Self::remove) was
/// called.
pub(crate) struct Partial<'a> {
    folder: &'a MacFolder,
    name: String,
    file: File,
    source: Source,
    /// What the device said about the file that the bytes came from.
    proof: Proof,
    /// Bytes written without an error.
    len: u64,
    /// Bytes that are safe on the disk and noted in the record.
    saved: u64,
    fate: Fate,
    /// Decides what may be replaced.
    guard: Option<Guarded<'a>>,
}

/// What a [`Guard`] has to know about a copy.
#[derive(Clone, Copy)]
pub(crate) struct Guarded<'a> {
    pub(crate) guard: &'a Guard<'a>,
    /// The path of the original on the device.
    pub(crate) original: &'a str,
    /// The names that lead from the chosen folder to that of the copy.
    pub(crate) folders: &'a [String],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Keep,
    Remove,
    /// It has its final name.
    Placed,
}

/// A copy that has its final name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) name: String,
    pub(crate) date_kept: bool,
    /// Those of the folder and of the file.
    pub(crate) numbers: Numbers,
}

impl<'a> Partial<'a> {
    /// Protects the copies that are made at the same time or have been made before.
    pub(crate) fn guard(&mut self, guard: Guarded<'a>) {
        self.guard = Some(guard);
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    /// Whether the bytes that are here come from the file that is being read now. If it was
    /// changed right before they were read, nobody knows.
    pub(crate) fn goes_on_with(&self, now: Proof) -> bool {
        self.proof == now && now != Proof::JustChanged
    }

    /// Notes what the device says about the file, before the bytes that belong to it.
    pub(crate) fn set_proof(&mut self, proof: Proof) {
        self.proof = proof;
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), PullError> {
        let written = self.file.write_all(bytes);
        #[cfg(test)]
        let written = match faults::FULL_AT.get() {
            Some(full) if self.len >= full => Err(Errno::NOSPC.into()),
            _ => written,
        };
        if let Err(error) = written {
            self.fate = Fate::Remove;
            return Err(error.into());
        }
        self.len += bytes.len() as u64;
        step("bytes were written");
        if self.len - self.saved >= SAVE_EVERY {
            self.save()?;
        }
        Ok(())
    }

    /// The last bytes, at most `len` of them.
    pub(crate) fn tail(&mut self, len: u64) -> Result<Vec<u8>, PullError> {
        let len = len.min(self.len);
        let mut tail = Vec::new();
        self.file.seek(SeekFrom::Start(self.len - len))?;
        (&self.file).take(len).read_to_end(&mut tail)?;
        self.file.seek(SeekFrom::Start(self.len))?;
        Ok(tail)
    }

    /// Throws away what has arrived, to start again.
    pub(crate) fn restart(&mut self) -> Result<(), PullError> {
        self.cut(0)?;
        if self.fate == Fate::Keep {
            self.note(0)?;
        }
        Ok(())
    }

    /// What recognises this file under its final name. Some disks give a file another number
    /// once it isn't empty any more, so ask when it is complete.
    pub(crate) fn mark(&self) -> Result<Mark, PullError> {
        let stat = rustix::fs::fstat(&self.file)?;
        Ok(Mark::Mac {
            folder: self.folder.identity()?.1,
            file: identity(&stat).1,
        })
    }

    /// Removes the file now instead of keeping it for later.
    pub(crate) fn remove(mut self) {
        self.fate = Fate::Remove;
    }

    /// Checks the size, sets the date and gives the file its final name. Returns
    /// `None` if the name is taken and `on_conflict` says to skip, or if the user has to
    /// be asked first.
    ///
    /// Everything is on the disk before the name changes, so the final name never
    /// shows an incomplete file, not even after a power failure. If anything fails,
    /// the temporary file is removed.
    pub(crate) fn finish(
        mut self,
        name: &str,
        size: u64,
        modified: Option<DateTime>,
        on_conflict: OnConflict,
    ) -> Result<Option<Placed>, PullError> {
        self.fate = Fate::Remove;
        check_name(name)?;
        let written = self.file.metadata()?.len();
        if self.len != size || written != size {
            let actual = if self.len == size { written } else { self.len };
            return Err(PullError::WrongSize {
                expected: size,
                actual,
            });
        }
        set_quarantine(&self.file);
        // The contents matter more than the date.
        let date_kept = modified
            .and_then(|date| {
                // The time zone matters only if the date doesn't have its own.
                let zone = TimeZone::try_system().ok();
                let zone = zone.or(date.utc_offset_minutes.map(|_| TimeZone::UTC));
                system_time(date, &zone?)
            })
            .is_some_and(|date| self.file.set_modified(date).is_ok());
        flush(&self.file)?;
        step("the copy is complete");
        if !self.folder.is_at(&self.name, &self.file)? {
            return Err(PullError::Disk {
                detail: "the temporary file was moved or replaced".into(),
            });
        }

        // Held until this copy is known, so that another one that ends at the same time
        // can't take its name.
        let guarded = self.guard;
        let mut copies = guarded.map(|guarded| guarded.guard.lock(self.folder, name));
        let mut name = name.to_owned();
        let original = name.clone();
        let mut number = 2;
        loop {
            match self
                .folder
                .rename_to_free_name(&self.file, &self.name, &name)
            {
                Ok(()) => break,
                Err(Errno::EXIST) if on_conflict == OnConflict::Skip => return Ok(None),
                Err(Errno::EXIST) if on_conflict == OnConflict::Replace => {
                    let verdict = |old: &Replaceable| match guarded.zip(copies.as_ref()) {
                        Some((guarded, copies)) => {
                            copies.verdict(self.folder, &name, guarded.original, old)
                        }
                        None => Verdict::Ask,
                    };
                    if !self.replace(&name, size, verdict)? {
                        return Ok(None);
                    }
                    break;
                }
                Err(Errno::EXIST) if number < 10_000 => {
                    name = numbered(&original, number, MAX_NAME);
                    number += 1;
                }
                Err(error) => return Err(name_error(error)),
            }
        }
        self.fate = Fate::Placed;
        step("the copy has its name");
        // Only a note for ourselves, which means nothing on a finished file.
        let _ = rustix::fs::fremovexattr(&self.file, RECORD);
        self.folder.flush()?;

        #[cfg(test)]
        faults::reach(faults::Moment::Renamed);
        let written = self.file.metadata()?.len();
        if written != size || !self.folder.is_at(&name, &self.file)? {
            return Err(PullError::Disk {
                detail: "the finished copy was changed or moved".into(),
            });
        }
        let file = Replaceable(rustix::fs::fstat(&self.file)?);
        let numbers = Numbers::new(self.folder.identity()?, &file);
        if let Some((guarded, copies)) = guarded.zip(copies.as_mut()) {
            copies.add(guarded.folders, &name, numbers);
        }
        Ok(Some(Placed {
            name,
            date_kept,
            numbers,
        }))
    }

    /// Puts the checked copy in the place of the file called `name`.
    ///
    /// The two files trade their names in one step, so at every moment one of them
    /// has the final name and is complete. The old one is deleted at the very end.
    ///
    /// Returns `false` if the user has to be asked about that file first.
    fn replace(
        &self,
        name: &str,
        size: u64,
        verdict: impl Fn(&Replaceable) -> Verdict,
    ) -> Result<bool, PullError> {
        let folder = self.folder;
        // Nothing is there if only the name's companion was in the way.
        let old = folder.replaceable(name)?.ok_or(PullError::NameTaken)?;
        match verdict(&old) {
            Verdict::Replace => {}
            Verdict::Keep => return Err(PullError::NameTaken),
            Verdict::Ask | Verdict::Missing => return Ok(false),
        }
        #[cfg(test)]
        faults::reach(faults::Moment::Replacing);
        let exchange = || {
            #[cfg(test)]
            if faults::NO_EXCHANGE.get() {
                return Err(Errno::NOTSUP);
            }
            #[cfg(test)]
            if faults::ONLY_CLAIMS_EXCHANGE.get() {
                return rustix::fs::renameat(&folder.0, &*self.name, &folder.0, name);
            }
            rustix::fs::renameat_with(
                &folder.0,
                &*self.name,
                &folder.0,
                name,
                RenameFlags::EXCHANGE,
            )
        };
        self.take_attributes(name, &old)?;
        // Not every disk can undo this, so make sure right before.
        let now = folder.replaceable(name)?;
        if !now.is_some_and(|now| now.is(&old)) {
            return Err(PullError::NameTaken);
        }
        #[cfg(test)]
        faults::reach(faults::Moment::Exchanging);
        match exchange() {
            // On exFAT and some network drives, the new file can only take the name.
            // It is on the disk already, so if that is interrupted, it is complete
            // under one name or the other.
            Err(error) if is_unsupported(error) => {
                rustix::fs::renameat(&folder.0, &*self.name, &folder.0, name)?;
                return Ok(true);
            }
            result => result?,
        }
        let displaced = folder.replaceable(&self.name);
        if matches!(displaced, Ok(None)) {
            // macOS claims to exchange files on FAT32, but only renames there. The
            // caller checks that the new file is in its place.
            return Ok(true);
        }
        // Someone else's file could have taken the name since it was looked at.
        let is_old = matches!(displaced, Ok(Some(now)) if now.is(&old));
        if !is_old {
            exchange()?;
            return Err(PullError::NameTaken);
        }
        if let Err(error) = folder.flush() {
            exchange()?;
            return Err(error);
        }
        #[cfg(test)]
        faults::reach(faults::Moment::Exchanged);
        step("the files have traded names");
        if self.file.metadata()?.len() != size || !folder.is_at(name, &self.file)? {
            return Err(PullError::Disk {
                detail: format!(
                    "the finished copy was changed or moved, and the old file is now called {}",
                    self.name
                ),
            });
        }
        // The new file is safe, so failing to delete the old one costs only space.
        let _ = rustix::fs::unlinkat(&folder.0, &*self.name, AtFlags::empty());
        step("the replaced file is deleted");
        Ok(true)
    }

    /// Makes sure that while it arrives, its permissions let nobody read it who
    /// couldn't read the file that it will replace. An access control list can still
    /// do that, as [`take_attributes`](Self::take_attributes) explains.
    fn hide_like(&self, old: &Replaceable) -> Result<(), PullError> {
        // Continuing it later needs both.
        let mode = old.mode() | Mode::RUSR | Mode::WUSR;
        self.set_access(old, mode)
    }

    /// Takes over who may read the file that is replaced, and its Finder tags.
    ///
    /// Other extended attributes, such as where it was downloaded from, describe the
    /// old contents and are lost.
    ///
    /// The old file's access control list is lost too, because it can't be read here.
    /// The new file has the entries that its folder hands down to new files, from the
    /// moment it is created. macOS checks them before the permissions. So someone whom
    /// the old list kept out, or whom the folder's list lets in, may be able to read
    /// the new file although the permissions are the same.
    fn take_attributes(&self, name: &str, old: &Replaceable) -> Result<(), PullError> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        // Losing the tags is no reason to fail.
        if let Ok(file) = rustix::fs::openat(&self.folder.0, name, flags, Mode::empty())
            && let Ok(tags) = tags(&File::from(file))
        {
            let _ = set_tags(&self.file, &tags);
        }
        // Only a note for ourselves. A file that nobody may write to keeps its
        // attributes, so the permissions come last.
        let _ = rustix::fs::fremovexattr(&self.file, RECORD);
        self.set_access(old, old.mode())
    }

    fn set_access(&self, old: &Replaceable, mut mode: Mode) -> Result<(), PullError> {
        let everyone = Mode::RWXG | Mode::RWXO;
        let gid = old.0.st_gid;
        if rustix::fs::fstat(&self.file)?.st_gid != gid {
            // First without the group, so that the wrong one never gets access.
            let _ = rustix::fs::fchmod(&self.file, mode - Mode::RWXG);
            let _ = rustix::fs::fchown(&self.file, None, Some(rustix::fs::Gid::from_raw(gid)));
            if rustix::fs::fstat(&self.file)?.st_gid != gid {
                mode -= Mode::RWXG;
            }
        }
        // Some disks have the same rights for every file and refuse to change them.
        // That is fine unless more people can read it now.
        let change = || rustix::fs::fchmod(&self.file, mode);
        #[cfg(test)]
        let change = || {
            if faults::NO_MODES.get() {
                return Err(Errno::PERM);
            }
            change()
        };
        let changed = change();
        let now = Mode::from_raw_mode(rustix::fs::fstat(&self.file)?.st_mode) & everyone;
        if !mode.contains(now) {
            changed?;
            return Err(PullError::Disk {
                detail: "the permissions of the old file can't be kept".into(),
            });
        }
        Ok(())
    }

    fn cut(&mut self, len: u64) -> Result<(), PullError> {
        self.file.set_len(len)?;
        self.file.seek(SeekFrom::Start(len))?;
        self.len = len;
        self.saved = self.saved.min(len);
        Ok(())
    }

    /// Makes what has arrived safe, then notes how much it is.
    fn save(&mut self) -> Result<(), PullError> {
        if let Err(error) = flush(&self.file) {
            // What couldn't be written may be gone from memory too. Another try can
            // then succeed without having written it, so it would prove nothing.
            self.fate = Fate::Remove;
            return Err(error.into());
        }
        if self.fate == Fate::Keep {
            self.note(self.len)?;
        }
        self.saved = self.len;
        Ok(())
    }

    /// Notes how much of the file can be trusted. Android's shared storage and some network
    /// drives can't store that. The copy goes on there, but nobody can continue it later.
    fn note(&mut self, len: u64) -> Result<(), PullError> {
        match self.write_note(len) {
            Err(error) if is_unsupported(error) => {
                self.source.version = None;
                Ok(())
            }
            noted => Ok(noted?),
        }
    }

    fn write_note(&self, len: u64) -> Result<(), Errno> {
        #[cfg(test)]
        if faults::NO_NOTES.get() {
            return Err(Errno::NOTSUP);
        }
        let proof = self.proof;
        let record = self.source.record(Kept { len, proof });
        rustix::fs::fsetxattr(&self.file, RECORD, record.as_bytes(), XattrFlags::empty())
    }
}

impl Drop for Partial<'_> {
    fn drop(&mut self) {
        let is_kept = match self.fate {
            Fate::Placed => true,
            Fate::Remove => false,
            Fate::Keep => {
                self.len > 0
                    && self.source.version.is_some()
                    && (self.saved == self.len || self.save().is_ok())
                    // The disk may have refused the note just now.
                    && self.source.version.is_some()
            }
        };
        if !is_kept && self.folder.is_at(&self.name, &self.file) == Ok(true) {
            let _ = rustix::fs::unlinkat(&self.folder.0, &*self.name, AtFlags::empty());
        }
    }
}

pub(crate) fn tags(file: &File) -> Result<Vec<u8>, Errno> {
    let mut tags = vec![0; MAX_TAGS];
    let len = rustix::fs::fgetxattr(file, TAGS, &mut tags)?;
    tags.truncate(len);
    Ok(tags)
}

pub(crate) fn set_tags(file: &File, tags: &[u8]) -> Result<(), Errno> {
    rustix::fs::fsetxattr(file, TAGS, tags, XattrFlags::empty())
}

/// Marks a copy as a file from outside, as browsers do with downloads.
///
/// In a sandbox, macOS sets a mark itself and refuses this one. Some network drives can't
/// store any. Neither is a reason to lose the copy.
pub(crate) fn set_quarantine(file: &File) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |now| now.as_secs());
    // Downloaded, and not opened yet. Then the time, and the name that macOS shows. The
    // last part would be the number of an entry in the user's list of downloads.
    let mark = format!("0081;{now:x};Freight Commander;");
    let _ = rustix::fs::fsetxattr(file, QUARANTINE, mark.as_bytes(), XattrFlags::empty());
}

#[cfg(test)]
pub(crate) fn quarantine(file: &File) -> Option<String> {
    let mut mark = [0; 64];
    let len = rustix::fs::fgetxattr(file, QUARANTINE, &mut mark).ok()?;
    String::from_utf8(mark.get(..len)?.to_vec()).ok()
}

/// Reads the note that says what a temporary file is a copy of.
pub(crate) fn read_note(file: &File) -> Option<String> {
    let mut note = [0; 256];
    let len = rustix::fs::fgetxattr(file, RECORD, &mut note).ok()?;
    String::from_utf8(note.get(..len)?.to_vec()).ok()
}

/// Refuses names that would lead somewhere else, or that a Mac can't store.
fn check_name(name: &str) -> Result<(), PullError> {
    if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) {
        return Err(PullError::NameNotAllowed);
    }
    Ok(())
}

/// Where macOS keeps the extended attributes of a file if the disk can't.
fn companion(name: &str) -> String {
    format!("._{name}")
}

/// For requests in which only the name can be invalid.
fn name_error(error: Errno) -> PullError {
    match error {
        Errno::NAMETOOLONG | Errno::ILSEQ | Errno::INVAL => PullError::NameNotAllowed,
        error => error.into(),
    }
}

/// The name for "Keep Both", such as `photo 2.jpg`, with at most `max` bytes.
pub(crate) fn numbered(name: &str, number: u32, max: usize) -> String {
    with_suffix(name, &format!(" {number}"), max)
}

/// Adds something to a name before its extension.
pub(crate) fn with_suffix(name: &str, suffix: &str, max: usize) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    let end = format!("{suffix}{extension}");
    let stem = &stem[..stem.floor_char_boundary(max.saturating_sub(end.len()))];
    format!("{stem}{end}")
}

/// Whether a file system says that it can't do something.
pub(crate) fn is_unsupported(error: Errno) -> bool {
    // On Linux, the first two are the same.
    error == Errno::NOTSUP
        || error == Errno::OPNOTSUPP
        || [Errno::INVAL, Errno::NOSYS, Errno::NOTTY].contains(&error)
}

/// Waits until everything written is on the disk itself, not only in its cache.
pub(crate) fn flush(file: impl rustix::fd::AsFd) -> Result<(), Errno> {
    #[cfg(test)]
    faults::flush()?;
    #[cfg(target_vendor = "apple")]
    match rustix::fs::fcntl_fullfsync(&file) {
        // Some network drives only know the weaker kind.
        Err(error) if is_unsupported(error) => {}
        result => return result,
    }
    rustix::fs::fsync(&file)
}

/// The reverse of [`system_time`]: what a clock in this time zone showed.
fn local_time(time: SystemTime, zone: &TimeZone) -> Option<DateTime> {
    let civil = zone.to_datetime(Timestamp::try_from(time).ok()?);
    Some(DateTime {
        year: u16::try_from(civil.year()).ok()?,
        month: u8::try_from(civil.month()).ok()?,
        day: u8::try_from(civil.day()).ok()?,
        hour: u8::try_from(civil.hour()).ok()?,
        minute: u8::try_from(civil.minute()).ok()?,
        second: u8::try_from(civil.second()).ok()?,
        utc_offset_minutes: None,
    })
}

/// Phones usually give the local time without a time zone. It is read as the
/// Mac's local time, with the rules for that day, so the copy shows the same clock
/// time as the phone. An hour that happens twice, when clocks go back, means the
/// first one.
pub(crate) fn system_time(date: DateTime, zone: &TimeZone) -> Option<SystemTime> {
    let civil = civil::DateTime::new(
        i16::try_from(date.year).ok()?,
        i8::try_from(date.month).ok()?,
        i8::try_from(date.day).ok()?,
        i8::try_from(date.hour).ok()?,
        i8::try_from(date.minute).ok()?,
        i8::try_from(date.second).ok()?,
        0,
    )
    .ok()?;
    let timestamp = match date.utc_offset_minutes {
        Some(minutes) => Offset::from_seconds(i32::from(minutes) * 60)
            .ok()?
            .to_timestamp(civil)
            .ok()?,
        None => zone.to_timestamp(civil).ok()?,
    };
    let seconds = Duration::from_secs(timestamp.as_second().unsigned_abs());
    if timestamp.as_second() < 0 {
        UNIX_EPOCH.checked_sub(seconds)
    } else {
        UNIX_EPOCH.checked_add(seconds)
    }
}

/// Problems that a test can't cause for real.
#[cfg(test)]
pub(crate) mod faults {
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, SystemTime};

    use rustix::io::Errno;

    /// A step at which something else can happen.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Moment {
        /// A temporary file was created but isn't locked yet.
        Created,
        /// The final name is reserved by an empty file.
        Reserved,
        /// That file was found to be untouched.
        Checked,
        /// The copy has its final name.
        Renamed,
        /// The file to replace was looked at.
        Replacing,
        /// They are about to trade their names.
        Exchanging,
        /// The new and the old file have traded their names.
        Exchanged,
    }

    type Action = Box<dyn FnOnce()>;

    pub(crate) fn new_identity() -> (u64, u64) {
        NEXT_NUMBER.set(NEXT_NUMBER.get() + 1);
        (u64::MAX, NEXT_NUMBER.get())
    }

    /// Runs what the test wants to happen at this moment.
    pub(crate) fn reach(moment: Moment) {
        let action = AT.with_borrow_mut(|at| at.take_if(|(at, _)| *at == moment));
        if let Some((_, action)) = action {
            action();
        }
    }

    pub(super) fn flush() -> Result<(), Errno> {
        match FAIL_FLUSH.take() {
            Some((0, error)) => Err(error),
            Some((others, error)) => {
                FAIL_FLUSH.set(Some((others - 1, error)));
                Ok(())
            }
            None => Ok(()),
        }
    }

    thread_local! {
        pub(crate) static AT: RefCell<Option<(Moment, Action)>> = const { RefCell::new(None) };
        /// After this many flushes, one fails like this. The next one succeeds.
        pub(crate) static FAIL_FLUSH: Cell<Option<(usize, Errno)>> = const { Cell::new(None) };
        pub(crate) static FREE: Cell<Option<u64>> = const { Cell::new(None) };
        /// The disk is full once a file has this size.
        pub(crate) static FULL_AT: Cell<Option<u64>> = const { Cell::new(None) };
        /// Temporary files can't get a note.
        pub(crate) static NO_NOTES: Cell<bool> = const { Cell::new(false) };
        /// As on exFAT.
        pub(crate) static NO_EXCLUSIVE_RENAME: Cell<bool> = const { Cell::new(false) };
        /// As on exFAT.
        pub(crate) static NO_EXCHANGE: Cell<bool> = const { Cell::new(false) };
        /// An empty file has another number each time, as on exFAT.
        pub(crate) static RENUMBERS_EMPTY: Cell<bool> = const { Cell::new(false) };
        static NEXT_NUMBER: Cell<u64> = const { Cell::new(0) };
        /// How far the clock is ahead when an original is opened.
        pub(crate) static CLOCK_AHEAD: Cell<Duration> = const { Cell::new(Duration::ZERO) };
        /// The clock stands still at this moment.
        pub(crate) static CLOCK: Cell<Option<SystemTime>> = const { Cell::new(None) };
        /// The disk refuses to change permissions.
        pub(crate) static NO_MODES: Cell<bool> = const { Cell::new(false) };
        /// The disk says that it exchanges two files, but replaces one.
        pub(crate) static ONLY_CLAIMS_EXCHANGE: Cell<bool> = const { Cell::new(false) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATE: DateTime = DateTime {
        year: 2026,
        month: 7,
        day: 1,
        hour: 12,
        minute: 30,
        second: 5,
        utc_offset_minutes: None,
    };

    fn source(size: u64) -> Source {
        let path = DevicePath::new("/a.jpg").unwrap();
        let device = DeviceId::new("serial-number".into());
        Source::new(&device, StorageId(1), &path, size, Some(DATE))
    }

    fn folder() -> (tempfile::TempDir, MacFolder) {
        let directory = tempfile::tempdir().unwrap();
        let folder = MacFolder::open(directory.path()).unwrap();
        (directory, folder)
    }

    fn names(directory: &tempfile::TempDir) -> Vec<String> {
        let entries = std::fs::read_dir(directory.path()).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Leaves an unfinished copy of three bytes and returns its path.
    fn interrupt(directory: &tempfile::TempDir, folder: &MacFolder) -> std::path::PathBuf {
        let mut partial = folder.partial(source(5), None).unwrap();
        partial.write(b"abc").unwrap();
        let path = directory.path().join(&partial.name);
        drop(partial);
        assert_eq!(folder.unfinished(&source(5)), Ok(3));
        path
    }

    #[test]
    fn an_unfinished_copy_belongs_to_one_version_of_one_file() {
        let (directory, folder) = folder();
        let path = interrupt(&directory, &folder);
        assert!(!path.to_string_lossy().contains("serial-number"));

        assert_eq!(folder.unfinished(&source(6)), Ok(0));
        let other_date = Source::new(
            &DeviceId::new("serial-number".into()),
            StorageId(1),
            &DevicePath::new("/a.jpg").unwrap(),
            5,
            Some(DateTime { second: 6, ..DATE }),
        );
        assert_eq!(folder.unfinished(&other_date), Ok(0));
        for (device, storage, path) in [
            ("other", 1, "/a.jpg"),
            ("serial-number", 2, "/a.jpg"),
            ("serial-number", 1, "/b.jpg"),
        ] {
            let path = DevicePath::new(path).unwrap();
            let device = DeviceId::new(device.into());
            let other = Source::new(&device, StorageId(storage), &path, 5, Some(DATE));
            assert!(folder.find_unfinished(&other).unwrap().is_none());
        }

        // A new version replaces the old one's leftovers.
        let partial = folder.partial(source(6), None).unwrap();
        assert_eq!(partial.len(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        drop(partial);
        assert_eq!(names(&directory), [""; 0]);
    }

    #[test]
    fn the_revision_that_the_bytes_belong_to_is_kept() {
        let (_directory, folder) = folder();
        for (noted, now, goes_on) in [
            (Proof::Looks, Proof::Looks, true),
            (Proof::Revision(7), Proof::Revision(7), true),
            (Proof::Revision(7), Proof::Revision(8), false),
            (Proof::Revision(7), Proof::Looks, false),
            (Proof::Looks, Proof::Revision(7), false),
            (Proof::Revision(7), Proof::JustChanged, false),
            (Proof::JustChanged, Proof::Revision(7), false),
            (Proof::JustChanged, Proof::JustChanged, false),
        ] {
            let mut partial = folder.partial(source(5), None).unwrap();
            partial.restart().unwrap();
            partial.set_proof(noted);
            partial.write(b"abc").unwrap();
            drop(partial);
            let partial = folder.partial(source(5), None).unwrap();
            assert_eq!((partial.len(), partial.proof), (3, noted));
            assert_eq!(partial.goes_on_with(now), goes_on, "{noted:?} {now:?}");
        }
        // Something else after the version is a version of its own.
        let record = source(5).record(Kept::default());
        for more in ["0", " r", " rx", " other"] {
            let kept = source(5).trusted(&format!("{record}{more}"));
            assert_eq!(kept, Some(Kept::default()));
        }
    }

    #[test]
    fn bytes_after_the_last_safe_point_are_not_trusted() {
        let (directory, folder) = folder();
        let path = interrupt(&directory, &folder);
        let longer = File::options().append(true).open(&path);
        longer.unwrap().write_all(b"\0\0\0").unwrap();
        let mut partial = folder.partial(source(5), None).unwrap();
        assert_eq!(partial.tail(2).unwrap(), b"bc");
        partial.write(b"de").unwrap();
        let placed = partial.finish("a.jpg", 5, None, OnConflict::Skip);
        assert_eq!(placed.unwrap().unwrap().name, "a.jpg");
        assert_eq!(
            std::fs::read(directory.path().join("a.jpg")).unwrap(),
            b"abcde"
        );

        // Shorter than it should be.
        let path = interrupt(&directory, &folder);
        let shorter = File::options().write(true).open(&path);
        shorter.unwrap().set_len(2).unwrap();
        assert_eq!(folder.unfinished(&source(5)), Ok(0));
    }

    #[test]
    fn after_a_failed_flush_nothing_is_trusted_any_more() {
        let (directory, folder) = folder();
        interrupt(&directory, &folder);
        let mut partial = folder.partial(source(5), None).unwrap();
        partial.write(b"d").unwrap();
        faults::FAIL_FLUSH.set(Some((0, Errno::IO)));
        assert!(partial.save().is_err());
        // The next flush would succeed, but it proves nothing.
        drop(partial);
        assert_eq!(names(&directory), [""; 0]);
    }

    #[test]
    fn empty_leftovers_do_not_use_up_the_names() {
        let (directory, folder) = folder();
        let create = |number| {
            let name = source(5).temporary_name(number);
            File::create(directory.path().join(name)).unwrap();
        };
        // A file with a note is preferred.
        let path = interrupt(&directory, &folder);
        std::fs::rename(path, directory.path().join(source(5).temporary_name(2))).unwrap();
        (0..2).for_each(create);
        assert_eq!(folder.unfinished(&source(5)), Ok(3));

        std::fs::remove_file(directory.path().join(source(5).temporary_name(2))).unwrap();
        (0..100).for_each(create);
        let mut partial = folder.partial(source(5), None).unwrap();
        partial.write(b"abc").unwrap();
        drop(partial);
        assert_eq!(folder.unfinished(&source(5)), Ok(3));
        assert_eq!(names(&directory).len(), 100);
    }

    #[test]
    fn files_of_others_are_never_used_as_temporary_files() {
        let (directory, folder) = folder();
        let foreign = directory.path().join(source(5).temporary_name(0));
        std::fs::write(&foreign, "mine").unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        let link = directory.path().join(source(5).temporary_name(1));
        std::os::unix::fs::symlink(outside.path(), link).unwrap();

        let mut partial = folder.partial(source(5), None).unwrap();
        partial.write(b"abc").unwrap();
        drop(partial);
        assert_eq!(std::fs::read(foreign).unwrap(), b"mine");
        assert_eq!(outside.as_file().metadata().unwrap().len(), 0);
        assert_eq!(folder.unfinished(&source(5)), Ok(3));
    }

    #[test]
    fn a_temporary_file_with_the_note_of_another_file_is_left_alone() {
        let (directory, folder) = folder();
        let path = interrupt(&directory, &folder);
        let other = Source {
            place: 1,
            ..source(5)
        };
        std::fs::rename(path, directory.path().join(other.temporary_name(0))).unwrap();
        assert_eq!(folder.unfinished(&other), Ok(0));
        assert_eq!(folder.partial(other, None).unwrap().len(), 0);
    }

    #[test]
    fn a_temporary_file_with_a_second_name_is_left_alone() {
        let (directory, folder) = folder();
        let path = interrupt(&directory, &folder);
        std::fs::hard_link(path, directory.path().join("kept")).unwrap();
        folder
            .partial(source(5), None)
            .unwrap()
            .write(b"xyz")
            .unwrap();
        assert_eq!(
            std::fs::read(directory.path().join("kept")).unwrap(),
            b"abc"
        );
    }

    #[test]
    fn two_copies_never_share_a_temporary_file() {
        let (directory, folder) = folder();
        interrupt(&directory, &folder);
        let mut first = folder.partial(source(5), None).unwrap();
        let mut second = folder.partial(source(5), None).unwrap();
        assert_ne!(first.name, second.name);
        assert_eq!((first.len(), second.len()), (3, 0));
        first.write(b"de").unwrap();
        second.write(b"abcde").unwrap();
        for partial in [first, second] {
            let placed = partial.finish("a.jpg", 5, None, OnConflict::KeepBoth);
            assert!(placed.unwrap().is_some());
        }
        assert_eq!(names(&directory), ["a 2.jpg", "a.jpg"]);
    }

    #[test]
    fn a_new_file_that_another_copy_finishes_first_is_left_alone() {
        for contents in [&b"abcde"[..], b""] {
            let (directory, folder) = folder();
            let other = MacFolder::open(directory.path()).unwrap();
            let size = contents.len() as u64;
            let action = move || {
                let mut partial = other.partial(source(size), None).unwrap();
                partial.write(contents).unwrap();
                let placed = partial.finish("a.jpg", size, None, OnConflict::Skip);
                assert!(placed.unwrap().is_some());
            };
            faults::AT.set(Some((faults::Moment::Created, Box::new(action))));
            let mut partial = folder.partial(source(size), None).unwrap();
            assert_eq!(partial.len(), 0);
            partial.write(b"xy").unwrap();
            let finished = std::fs::read(directory.path().join("a.jpg"));
            assert_eq!(finished.unwrap(), contents);
        }
    }

    #[test]
    fn a_new_file_that_another_copy_fills_first_is_left_alone() {
        let (directory, folder) = folder();
        let other = MacFolder::open(directory.path()).unwrap();
        let action = move || {
            let mut partial = other.partial(source(5), None).unwrap();
            partial.write(b"abc").unwrap();
        };
        faults::AT.set(Some((faults::Moment::Created, Box::new(action))));
        let partial = folder.partial(source(5), None).unwrap();
        assert_eq!(partial.name, source(5).temporary_name(1));
        drop(partial);
        assert_eq!(folder.unfinished(&source(5)), Ok(3));
        assert_eq!(names(&directory).len(), 1);
    }

    #[test]
    fn a_finished_copy_is_marked_as_a_file_from_outside() {
        let seconds = || {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            now.unwrap().as_secs()
        };
        let (directory, folder) = folder();
        let start = seconds();
        // Continued, as if a version without marks had started it.
        interrupt(&directory, &folder);
        let mut partial = folder.partial(source(5), None).unwrap();
        assert_eq!(partial.len(), 3);
        partial.write(b"de").unwrap();
        let placed = partial.finish("a.jpg", 5, Some(DATE), OnConflict::Skip);
        assert!(placed.unwrap().unwrap().date_kept);

        let file = File::open(directory.path().join("a.jpg")).unwrap();
        let mark = quarantine(&file).unwrap();
        let parts: Vec<_> = mark.split(';').collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(
            (parts[0], parts[2], parts[3]),
            ("0081", "Freight Commander", "")
        );
        let time = u64::from_str_radix(parts[1], 16).unwrap();
        assert!((start..=seconds()).contains(&time), "{mark}");
    }

    #[test]
    fn a_failed_write_removes_the_file() {
        let (directory, folder) = folder();
        let mut partial = folder.partial(source(5), None).unwrap();
        partial.write(b"abc").unwrap();
        faults::FULL_AT.set(Some(3));
        assert_eq!(partial.write(b"de"), Err(PullError::DiskFull));
        faults::FULL_AT.set(None);
        drop(partial);
        assert_eq!(names(&directory), [""; 0]);
    }

    #[test]
    fn a_replaced_temporary_file_never_gets_the_final_name() {
        let (directory, folder) = folder();
        let mut partial = folder.partial(source(3), None).unwrap();
        partial.write(b"abc").unwrap();
        let path = directory.path().join(&partial.name);
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, "xyz").unwrap();
        let placed = partial.finish("a.jpg", 3, None, OnConflict::Skip);
        assert!(matches!(placed, Err(PullError::Disk { .. })));
        assert_eq!(std::fs::read(&path).unwrap(), b"xyz");
        assert!(!directory.path().join("a.jpg").exists());
    }

    #[test]
    fn a_file_that_is_too_short_on_the_disk_is_noticed() {
        let (directory, folder) = folder();
        let mut partial = folder.partial(source(3), None).unwrap();
        partial.write(b"abc").unwrap();
        partial.file.set_len(2).unwrap();
        let placed = partial.finish("a.jpg", 3, None, OnConflict::Skip);
        let wrong_size = PullError::WrongSize {
            expected: 3,
            actual: 2,
        };
        assert_eq!(placed, Err(wrong_size));
        assert_eq!(names(&directory), [""; 0]);
    }

    #[test]
    fn numbers_go_before_the_extension_and_names_stay_short_enough() {
        assert_eq!(numbered("photo.jpg", 2, MAX_NAME), "photo 2.jpg");
        assert_eq!(numbered("a.b.c", 10, MAX_NAME), "a.b 10.c");
        assert_eq!(numbered(".nomedia", 2, MAX_NAME), ".nomedia 2");
        assert_eq!(numbered("README", 2, MAX_NAME), "README 2");
        let long = numbered(&format!("{}.jpg", "é".repeat(125)), 2, MAX_NAME);
        assert_eq!(long, format!("{}.jpg", "é".repeat(124) + " 2"));
        assert!(long.len() <= MAX_NAME);
    }

    #[test]
    fn a_time_without_a_zone_is_the_macs_local_time_on_that_day() {
        let berlin = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        let seconds = |date| {
            let time = system_time(date, &berlin)?;
            Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs())
        };
        // 10:30:05 UTC, because summer time applies in July.
        assert_eq!(seconds(DATE), Some(1_782_901_805));
        let winter = DateTime { month: 1, ..DATE };
        assert_eq!(seconds(winter), Some(1_767_267_005));
        let with_zone = DateTime {
            utc_offset_minutes: Some(-90),
            ..DATE
        };
        assert_eq!(seconds(with_zone), Some(1_782_914_405));
        // 02:30 happens twice on that day. The first one is at 00:30 UTC.
        let twice = DateTime {
            month: 10,
            day: 25,
            hour: 2,
            ..DATE
        };
        assert_eq!(seconds(twice), Some(1_792_888_205));

        let before_1970 = DateTime { year: 1969, ..DATE };
        assert!(system_time(before_1970, &berlin).unwrap() < UNIX_EPOCH);
        let impossible = DateTime {
            month: 2,
            day: 30,
            ..DATE
        };
        assert_eq!(seconds(impossible), None);
    }
}
