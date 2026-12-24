// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The file that holds the queue.
//!
//! The first line says which version it has. Each other line is one [`Record`] with a
//! checksum, and later ones replace earlier ones. A change is added at the end and
//! flushed, so its cost doesn't depend on the size of the queue. From time to time the
//! file is written anew without what is out of date, under another name first, so there
//! is a complete file at every moment.
//!
//! - After a crash, the last line can be incomplete. That change never happened: whoever
//!   made it wasn't told that it was saved.
//! - If a line in the middle is damaged, the file is kept under another name.
//! - A file with a newer version is not touched.
//!
//! The file holds names and serial numbers, so only the user can read it.

use std::fmt::Write as _;
use std::fs::{DirBuilder, File, TryLockError};
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::QueueError;
use super::record::Record;
use crate::device::stable_hash;
use crate::mac_folder::flush;

/// Has to go up with every change to a saved type. A newer version reads all older ones.
pub(super) const VERSION: u32 = 3;

const FORMAT: &str = "tether-queue";

/// Far more than any real queue needs, in bytes. An import takes about 2.5 KB for each
/// photo. Never written, because a larger file counts as damaged.
const MAX_SIZE: u64 = 1024 * 1024 * 1024;

/// The file is written anew after this many bytes were added, or as many as it had.
const REWRITE_AFTER: u64 = 1024 * 1024;

const PRIVATE: Mode = Mode::from_raw_mode(0o600);

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
    version: u32,
}

/// The open file. Nobody else can open it as long as this exists.
pub(super) struct Journal {
    folder: File,
    path: PathBuf,
    name: String,
    file: Option<File>,
    /// The end of the last record that is safe.
    len: u64,
    /// What it was when the file was written anew.
    first_len: u64,
    /// Smaller in some tests.
    pub(super) max_size: u64,
    _lock: File,
}

/// What was in the file.
#[derive(Default)]
pub(super) struct Loaded {
    pub(super) records: Vec<Record>,
    /// Where the damaged file is now.
    pub(super) damaged: Option<PathBuf>,
}

impl Journal {
    /// Opens the file called `name`, or starts one. The caller has to call
    /// [`rewrite`](Self::rewrite) before anything can be added.
    pub(super) fn open(path: &Path, name: &str) -> Result<(Self, Loaded), QueueError> {
        let created = DirBuilder::new().recursive(true).mode(0o700).create(path);
        created.map_err(|error| QueueError::disk(&error))?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let folder = File::from(rustix::fs::openat(CWD, path, flags, Mode::empty())?);

        // A file of its own, because the other one is replaced from time to time. It is
        // never deleted: another process could be about to lock it.
        let flags = OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let lock = rustix::fs::openat(&folder, format!("{name}.lock"), flags, PRIVATE)?;
        let lock = File::from(lock);
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(QueueError::InUse),
            // Without a lock, two apps could overwrite each other's queue.
            Err(TryLockError::Error(error)) => return Err(QueueError::disk(&error)),
        }

        let journal = Self {
            folder,
            path: path.into(),
            name: name.into(),
            file: None,
            len: 0,
            first_len: 0,
            max_size: MAX_SIZE,
            _lock: lock,
        };
        let loaded = journal.load()?;
        Ok((journal, loaded))
    }

    fn load(&self) -> Result<Loaded, QueueError> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = match rustix::fs::openat(&self.folder, &*self.name, flags, Mode::empty()) {
            Ok(file) => File::from(file),
            Err(Errno::NOENT) => return Ok(Loaded::default()),
            Err(error) => return Err(error.into()),
        };
        let stat = rustix::fs::fstat(&file)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(Errno::INVAL.into());
        }
        let mut bytes = Vec::new();
        // One that is too large counts as damaged, without reading it.
        if u64::try_from(stat.st_size).is_ok_and(|size| size <= MAX_SIZE) {
            let read = file.take(MAX_SIZE).read_to_end(&mut bytes);
            read.map_err(|error| QueueError::disk(&error))?;
        }

        let (records, is_damaged) = read_records(&bytes)?;
        Ok(Loaded {
            records,
            damaged: is_damaged.then(|| self.set_aside()).transpose()?,
        })
    }

    /// Gives a damaged file another name, so that nothing overwrites it.
    fn set_aside(&self) -> Result<PathBuf, QueueError> {
        for number in 1..1000 {
            let aside = format!("{}.damaged-{number}", self.name);
            let folder = &self.folder;
            match rustix::fs::renameat_with(
                folder,
                &*self.name,
                folder,
                &*aside,
                RenameFlags::NOREPLACE,
            ) {
                Ok(()) => return Ok(self.path.join(aside)),
                Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(Errno::EXIST.into())
    }

    /// Whether the file should be written anew, because it can't be added to or has
    /// become much larger than necessary.
    pub(super) fn wants_rewrite(&self) -> bool {
        self.file.is_none() || self.len > self.first_len.saturating_mul(2) + REWRITE_AFTER
    }

    /// Whether transfers may still be added. The other half is for what happens to them.
    pub(super) fn has_room(&self) -> bool {
        self.len <= self.max_size / 2
    }

    /// Adds records and waits until they are on the disk. After an error, only
    /// [`rewrite`](Self::rewrite) can save anything.
    pub(super) fn append(&mut self, records: &[Record], is_flushed: bool) -> Result<(), Errno> {
        let Some(file) = self.file.take() else {
            return Err(Errno::BADF);
        };
        // Someone may have deleted or replaced it. What is added then would be lost.
        let named = rustix::fs::statat(&self.folder, &*self.name, AtFlags::SYMLINK_NOFOLLOW)?;
        let open = rustix::fs::fstat(&file)?;
        if (named.st_dev, named.st_ino) != (open.st_dev, open.st_ino) {
            return Err(Errno::STALE);
        }
        let mut lines = String::new();
        for record in records {
            add_line(&mut lines, record)?;
        }
        if self.len + lines.len() as u64 > self.max_size {
            return Err(Errno::FBIG);
        }
        crate::steps::step("append");
        let written = write_at(&file, lines.as_bytes(), self.len)
            .and_then(|()| crate::steps::queue_disk())
            .and_then(|()| if is_flushed { sync(&file) } else { Ok(()) });
        if let Err(error) = written {
            // So that a change that failed doesn't come back after a restart.
            let _ = file.set_len(self.len);
            return Err(error);
        }
        self.len += lines.len() as u64;
        self.file = Some(file);
        crate::steps::step("appended");
        Ok(())
    }

    /// Replaces the file with one that holds exactly these records.
    pub(super) fn rewrite(&mut self, records: impl Iterator<Item = Record>) -> Result<(), Errno> {
        let new = format!("{}.new", self.name);
        let written = self.replace_with(&new, records);
        if written.is_err() {
            // It would only take up space on a disk that may be full.
            let _ = rustix::fs::unlinkat(&self.folder, &*new, AtFlags::empty());
        }
        written
    }

    fn replace_with(
        &mut self,
        new: &str,
        records: impl Iterator<Item = Record>,
    ) -> Result<(), Errno> {
        let header = Header {
            format: FORMAT.into(),
            version: VERSION,
        };
        let mut text = serde_json::to_string(&header).map_err(|_| Errno::INVAL)?;
        text.push('\n');
        for record in records {
            add_line(&mut text, &record)?;
        }
        if text.len() as u64 > self.max_size {
            return Err(Errno::FBIG);
        }
        crate::steps::queue_disk()?;
        // Left over from a crash. Whoever holds the lock may delete it.
        match rustix::fs::unlinkat(&self.folder, new, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => {}
            Err(error) => return Err(error),
        }
        let flags =
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut file = File::from(rustix::fs::openat(&self.folder, new, flags, PRIVATE)?);
        crate::steps::step("create the new file");
        let written = file.write_all(text.as_bytes());
        written.map_err(|error| Errno::from_io_error(&error).unwrap_or(Errno::IO))?;
        sync(&file)?;
        crate::steps::step("replace the file");
        rustix::fs::renameat(&self.folder, new, &self.folder, &*self.name)?;
        sync(&self.folder)?;
        crate::steps::step("replaced");
        self.len = text.len() as u64;
        self.first_len = self.len;
        self.file = Some(file);
        Ok(())
    }
}

fn write_at(file: &File, bytes: &[u8], position: u64) -> Result<(), Errno> {
    let written = file.write_all_at(bytes, position);
    written.map_err(|error| Errno::from_io_error(&error).unwrap_or(Errno::IO))
}

fn sync(file: impl AsFd) -> Result<(), Errno> {
    flush(file)
}

fn add_line(lines: &mut String, record: &Record) -> Result<(), Errno> {
    let json = serde_json::to_string(record).map_err(|_| Errno::INVAL)?;
    writeln!(lines, "{:016x} {json}", stable_hash(&json)).map_err(|_| Errno::INVAL)
}

fn read_line(line: &str) -> Option<Record> {
    let (hash, json) = line.split_at_checked(16)?;
    let json = json.strip_prefix(' ')?;
    if hash != format!("{:016x}", stable_hash(json)) {
        return None;
    }
    let record: Record = serde_json::from_str(json).ok()?;
    match &record {
        Record::Transfer(saved) => saved.is_valid().then_some(record),
        Record::Next { .. }
        | Record::Begin { .. }
        | Record::Mark { .. }
        | Record::File { .. }
        | Record::Question { .. }
        | Record::Remove { .. } => Some(record),
    }
}

/// Reads all records that make sense, and whether anything else is in the file.
fn read_records(bytes: &[u8]) -> Result<(Vec<Record>, bool), QueueError> {
    let mut lines = bytes.split(|byte| *byte == b'\n');
    let header = lines.next().unwrap_or_default();
    let header = serde_json::from_slice::<Header>(header).ok();
    let is_known = match header.filter(|header| header.format == FORMAT) {
        Some(header) if header.version > VERSION => return Err(QueueError::Newer),
        Some(header) => (1..=VERSION).contains(&header.version),
        None => false,
    };
    let mut records = Vec::new();
    let mut bad = false;
    let mut is_damaged = !is_known;
    let mut lines = lines.peekable();
    while let Some(line) = lines.next() {
        // What follows the last line break is empty, or a record that was cut off.
        if lines.peek().is_none() {
            break;
        }
        match std::str::from_utf8(line).ok().and_then(read_line) {
            Some(record) => {
                // The end can be missing after a power failure, but not the middle.
                is_damaged |= bad;
                records.push(record);
            }
            None => bad = true,
        }
    }
    Ok((records, is_damaged))
}

#[cfg(test)]
mod tests;
