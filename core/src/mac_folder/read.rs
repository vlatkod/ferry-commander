// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reads files from folders on the Mac. Symbolic links are never followed.

use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use rustix::fs::{Dir, FileType, Mode, OFlags};
use rustix::io::Errno;

use super::{MacFolder, local_time, system_time};
use crate::DateTime;

/// What a name in a folder stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MacItem {
    File {
        size: u64,
    },
    Folder,
    /// A symbolic link.
    Link,
    /// Something without contents of its own, such as a socket or a pipe.
    Special,
}

impl MacFolder {
    /// The names of everything in this folder, sorted.
    pub(crate) fn names(&self) -> Result<Vec<OsString>, Errno> {
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.0)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.push(OsStr::from_bytes(name).to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// What this name stands for, or `None` if there is nothing. The name comes
    /// from [`names`](Self::names), or has been checked.
    pub(crate) fn item(&self, name: &str) -> Result<Option<MacItem>, Errno> {
        let stat = self.stat(name)?;
        Ok(
            stat.map(|stat| match FileType::from_raw_mode(stat.st_mode) {
                FileType::RegularFile => MacItem::File {
                    size: u64::try_from(stat.st_size).unwrap_or(0),
                },
                FileType::Directory => MacItem::Folder,
                FileType::Symlink => MacItem::Link,
                _ => MacItem::Special,
            }),
        )
    }

    /// Opens a file to copy it. Returns `None` if it isn't a file any more.
    pub(crate) fn original(&self, name: &str) -> Result<Option<Original>, Errno> {
        // Without NONBLOCK, opening a pipe could wait for ever.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = match rustix::fs::openat(&self.0, name, flags, Mode::empty()) {
            Ok(file) => File::from(file),
            // Nothing, a link, or a socket.
            Err(Errno::NOENT | Errno::LOOP | Errno::NXIO | Errno::OPNOTSUPP) => return Ok(None),
            Err(error) => return Err(error),
        };
        let metadata = file.metadata().map_err(|error| errno(&error))?;
        Ok(metadata.is_file().then(|| Original {
            copied: Copied::new(&metadata),
            file,
        }))
    }
}

/// An open file that is being copied.
pub(crate) struct Original {
    file: File,
    copied: Copied,
}

/// Which file it is, and which state of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Version {
    device: u64,
    inode: u64,
    size: u64,
    /// Seconds and nanoseconds.
    modified: (i64, i64),
}

impl Version {
    fn new(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        }
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// The date as a clock on this Mac showed it. `None` if it can't be told.
    pub(crate) fn date(&self) -> Option<DateTime> {
        let (seconds, _) = self.modified;
        let distance = Duration::from_secs(seconds.unsigned_abs());
        let time = if seconds < 0 {
            std::time::UNIX_EPOCH.checked_sub(distance)
        } else {
            std::time::UNIX_EPOCH.checked_add(distance)
        };
        local_time(time?, &TimeZone::try_system().ok()?)
    }
}

impl Original {
    pub(crate) fn version(&self) -> Version {
        self.copied.version
    }

    pub(crate) fn copied(&self) -> Copied {
        self.copied
    }

    /// Reads the next bytes, at most `len`. There are fewer only at the end.
    pub(crate) fn read(&mut self, len: u64) -> Result<Vec<u8>, Errno> {
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        let read = (&self.file).take(len).read_to_end(&mut bytes);
        read.map_err(|error| errno(&error))?;
        Ok(bytes)
    }

    /// Whether the file is still what it was when it was opened, in the same place.
    ///
    /// This relies on its size and date, so a program that changes a file and then
    /// sets the old date again isn't noticed.
    pub(crate) fn is_unchanged(&self, folder: &MacFolder, name: &str) -> Result<bool, Errno> {
        let now = Version::new(&self.file.metadata().map_err(|error| errno(&error))?);
        Ok(now == self.copied.version && folder.is_at(name, &self.file)?)
    }
}

/// The state of a copied original, to compare with right before it is deleted.
///
/// Unlike [`Version`], it includes when anything about the file last changed, even
/// its name or tags. No program can set that. While copying, it would only cause
/// needless errors, because the Finder changes attributes at any time. But an
/// original that stays without need does no harm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Copied {
    pub(crate) version: Version,
    changed: (i64, i64),
    /// Nothing had touched the file for a while when it was opened.
    is_settled: bool,
}

/// FAT32 only stores every second second, and HFS+ every second. Within that time, a
/// second change leaves the same dates as the first.
const SETTLING: Duration = Duration::from_secs(2);

impl Copied {
    fn new(metadata: &Metadata) -> Self {
        Self {
            version: Version::new(metadata),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            is_settled: [metadata.mtime(), metadata.ctime()]
                .into_iter()
                .all(is_past),
        }
    }

    /// Whether the file with this name is still exactly what was copied. A link
    /// isn't followed. Always `false` if the file was changed less than about two
    /// seconds before it was opened, because another change right after that could go
    /// unnoticed.
    pub(crate) fn is_at(&self, folder: &MacFolder, name: &str) -> Result<bool, Errno> {
        let Some(now) = folder.original(name)? else {
            return Ok(false);
        };
        let Self {
            version, changed, ..
        } = now.copied;
        Ok(self.is_settled && (version, changed) == (self.version, self.changed))
    }
}

/// Whether a time in seconds is so far from now that a change made now gets another.
fn is_past(seconds: i64) -> bool {
    let now = SystemTime::now();
    #[cfg(test)]
    let now = now + super::faults::CLOCK_AHEAD.get();
    let Ok(now) = now.duration_since(UNIX_EPOCH) else {
        return false;
    };
    // A date in the future is as good as an old one, unless it is about to come.
    let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    now.abs_diff(seconds) > SETTLING.as_secs()
}

/// Whether a device that was given `sent` as a file's date has kept it.
pub(crate) fn is_same_date(sent: DateTime, now: DateTime) -> bool {
    let zone = TimeZone::UTC;
    let clock = |date| {
        let date = DateTime {
            utc_offset_minutes: None,
            ..date
        };
        system_time(date, &zone)
    };
    let (Some(sent), Some(now)) = (clock(sent), clock(now)) else {
        return false;
    };
    let distance = now
        .duration_since(sent)
        .or_else(|_| sent.duration_since(now));
    // SD cards often store only every second second.
    distance.is_ok_and(|distance| distance <= Duration::from_secs(2))
}

fn errno(error: &std::io::Error) -> Errno {
    Errno::from_io_error(error).unwrap_or(Errno::IO)
}
