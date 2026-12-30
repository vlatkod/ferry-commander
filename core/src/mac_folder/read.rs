// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reads files from folders on the Mac. Symbolic links are never followed.

use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;

use super::{MacFolder, local_time, system_time};
use crate::DateTime;

/// What a name in a folder stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MacItem {
    File {
        size: u64,
        /// Seconds and nanoseconds.
        modified: (i64, i64),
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
                    modified: modified(&stat),
                },
                FileType::Directory => MacItem::Folder,
                FileType::Symlink => MacItem::Link,
                _ => MacItem::Special,
            }),
        )
    }

    /// Deletes a file. The caller has just made sure that it is the right one.
    pub(crate) fn delete_file(&self, name: &str) -> Result<(), Errno> {
        crate::steps::step("about to delete an original");
        rustix::fs::unlinkat(&self.0, name, AtFlags::empty())?;
        crate::steps::step("an original was deleted");
        Ok(())
    }

    /// Deletes a folder in this one if nothing is left in it. Returns whether it is
    /// gone.
    ///
    /// What only means something together with the folder's other files goes with it:
    /// `.DS_Store`, and a `._photo.jpg` that macOS made for a `photo.jpg` which isn't
    /// there any more.
    pub(crate) fn delete_empty_folder(&self, name: &str) -> Result<bool, Errno> {
        let Ok(Some(folder)) = self.subfolder(name) else {
            return Ok(false);
        };
        let names = folder.names()?;
        let is_useless = |file: &OsString| {
            let Some(file) = file.to_str() else {
                return false;
            };
            let is_file = matches!(folder.item(file), Ok(Some(MacItem::File { .. })));
            is_file && (file == ".DS_Store" || folder.is_orphaned_companion(file, &names))
        };
        if !names.iter().all(is_useless) {
            return Ok(false);
        }
        for file in &names {
            rustix::fs::unlinkat(&folder.0, file.as_os_str(), AtFlags::empty())?;
            crate::steps::step("a useless file was deleted");
        }
        // Refuses if something was added in the meantime.
        match rustix::fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR) {
            Ok(()) => {
                crate::steps::step("a folder was deleted");
                Ok(true)
            }
            Err(Errno::NOTEMPTY | Errno::EXIST) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Whether a file only holds the extended attributes of a file that is gone. One
    /// that is merely called like that could be anything.
    fn is_orphaned_companion(&self, name: &str, names: &[OsString]) -> bool {
        let Some(owner) = name.strip_prefix("._") else {
            return false;
        };
        self.holds_attributes(name) && !names.iter().any(|name| name == owner)
    }

    /// Whether macOS made this file to keep the extended attributes of another one.
    pub(super) fn holds_attributes(&self, name: &str) -> bool {
        const MAGIC: [u8; 4] = [0, 5, 22, 7];
        let start = self.original(name).ok().flatten();
        let start = start.and_then(|mut file| file.read(MAGIC.len() as u64).ok());
        start.is_some_and(|start| start == MAGIC)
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

/// The date in seconds and nanoseconds.
#[allow(
    clippy::unnecessary_cast,
    clippy::cast_lossless,
    clippy::cast_possible_wrap,
    reason = "the types depend on the system, and there are less than 10^9 nanoseconds"
)]
pub(super) fn modified(stat: &Stat) -> (i64, i64) {
    (stat.st_mtime as i64, stat.st_mtime_nsec as i64)
}

/// When anything about it was changed last, in seconds and nanoseconds.
#[allow(
    clippy::unnecessary_cast,
    clippy::cast_lossless,
    clippy::cast_possible_wrap,
    reason = "the types depend on the system, and there are less than 10^9 nanoseconds"
)]
pub(super) fn changed(stat: &Stat) -> (i64, i64) {
    (stat.st_ctime as i64, stat.st_ctime_nsec as i64)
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

    /// When it was changed, in seconds and nanoseconds.
    pub(crate) fn modified(&self) -> (i64, i64) {
        self.modified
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

    pub(crate) fn modified(&self) -> Option<SystemTime> {
        self.file.metadata().ok()?.modified().ok()
    }

    /// Reads the next bytes, at most `len`. There are fewer only at the end.
    pub(crate) fn read(&mut self, len: u64) -> Result<Vec<u8>, Errno> {
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        let read = (&self.file).take(len).read_to_end(&mut bytes);
        read.map_err(|error| errno(&error))?;
        Ok(bytes)
    }

    /// The next [`read`](Self::read) begins at this byte.
    pub(crate) fn go_to(&mut self, byte: u64) -> Result<(), Errno> {
        let moved = (&self.file).seek(SeekFrom::Start(byte));
        moved.map(drop).map_err(|error| errno(&error))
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
            is_settled: is_settled([metadata.mtime(), metadata.ctime()]),
        }
    }

    /// Whether nothing had touched the file for a while when it was opened. If not,
    /// [`is_at`](Self::is_at) is always `false`.
    pub(crate) fn is_settled(&self) -> bool {
        self.is_settled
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

/// Whether nothing has touched a file for a while, if it was last changed at these times.
pub(crate) fn is_settled(times: [i64; 2]) -> bool {
    times.into_iter().all(is_past)
}

/// Whether a time in seconds is so far from now that a change made now gets another.
fn is_past(seconds: i64) -> bool {
    let now = SystemTime::now();
    #[cfg(test)]
    let now = super::faults::CLOCK.get().unwrap_or(now) + super::faults::CLOCK_AHEAD.get();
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
    if now.utc_offset_minutes.is_some() {
        // Over Wi-Fi, phones tell their time zone, which can be another one.
        let here = TimeZone::try_system().unwrap_or(TimeZone::UTC);
        let times = (system_time(sent, &here), system_time(now, &here));
        if matches!(times, (Some(sent), Some(now)) if is_close(sent, now)) {
            return true;
        }
        // Over the cable, some name a time zone that their clock isn't in.
    }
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
    is_close(sent, now)
}

fn is_close(sent: SystemTime, now: SystemTime) -> bool {
    let distance = now
        .duration_since(sent)
        .or_else(|_| sent.duration_since(now));
    // SD cards often store only every second second.
    distance.is_ok_and(|distance| distance <= Duration::from_secs(2))
}

fn errno(error: &std::io::Error) -> Errno {
    Errno::from_io_error(error).unwrap_or(Errno::IO)
}
