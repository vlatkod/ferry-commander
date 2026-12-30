// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The key of the terminal app, in a file.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use rustix::fs::{CWD, FileType, Mode, OFlags};
use rustix::io::Errno;
use zeroize::Zeroizing;

use crate::{KeyError, KeyStore};

/// Much more than a key needs.
const MAX: u16 = 1_024;

/// Keeps a key in a file that only this user can read, like the keys of `ssh`. Time Machine
/// leaves it out.
///
/// It checks the owner and the mode of the file, as `ssh` does, and not the access control lists
/// of macOS. Those exist only if somebody has set them.
#[derive(Debug, Clone)]
pub struct KeyFile(PathBuf);

impl KeyFile {
    /// The path of the file. Its folder has to be there.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    fn write_new(&self, temporary: &Path, key: &[u8]) -> io::Result<bool> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        let mut file = File::from(rustix::fs::openat(CWD, temporary, flags, mode)?);
        leave_out_of_backups(&file)?;
        file.write_all(key)?;
        file.sync_all()?;
        // Unlike renaming, this never replaces anything.
        match std::fs::hard_link(temporary, &self.0) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
            linked => linked?,
        }
        File::open(self.folder())?.sync_all()?;
        Ok(true)
    }

    fn folder(&self) -> &Path {
        let folder = self.0.parent().filter(|path| !path.as_os_str().is_empty());
        folder.unwrap_or(Path::new("."))
    }

    /// If the app was ended right after it had made the key, the file has a second name.
    fn remove_second_names(&self, inode: u64) -> io::Result<()> {
        let start = self.0.file_name().unwrap_or_default().as_encoded_bytes();
        for entry in std::fs::read_dir(self.folder())? {
            let entry = entry?;
            let name = entry.file_name();
            let rest = name.as_encoded_bytes().strip_prefix(start);
            let is_temporary = rest.is_some_and(|rest| rest.len() == 21 && rest.ends_with(b".new"));
            if is_temporary && entry.metadata()?.ino() == inode {
                std::fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

impl KeyStore for KeyFile {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        // Without `NONBLOCK`, a pipe with this name would stop the app here.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = match rustix::fs::openat(CWD, &self.0, flags, Mode::empty()) {
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP) => return Err(KeyError::NotSecret),
            opened => File::from(opened.map_err(io::Error::from)?),
        };
        let stat = rustix::fs::fstat(&file).map_err(io::Error::from)?;
        let is_own = stat.st_uid == rustix::process::geteuid().as_raw();
        let others = Mode::from_raw_mode(stat.st_mode) & (Mode::RWXG | Mode::RWXO);
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || !is_own
            || !others.is_empty()
        {
            return Err(KeyError::NotSecret);
        }
        let mut key = Zeroizing::new(Vec::with_capacity(usize::from(MAX) + 1));
        file.take(u64::from(MAX) + 1).read_to_end(&mut key)?;
        if key.is_empty() || key.len() > usize::from(MAX) {
            return Err(KeyError::Damaged);
        }
        if stat.st_nlink > 1 {
            // Another program could be faster, or the key is used all the same.
            let _ = self.remove_second_names(stat.st_ino);
        }
        Ok(Some(key))
    }

    fn store_first(&self, key: &[u8]) -> Result<bool, KeyError> {
        let mut random = [0; 8];
        let filled = SystemRandom::new().fill(&mut random);
        filled.map_err(|_| KeyError::Unavailable("no random numbers".into()))?;
        let mut name = self.0.file_name().unwrap_or_default().to_owned();
        name.push(format!(".{:016x}.new", u64::from_be_bytes(random)));
        let temporary = self.0.with_file_name(name);
        let stored = self.write_new(&temporary, key);
        // The file has two names now, or it isn't needed.
        let _ = std::fs::remove_file(&temporary);
        Ok(stored?)
    }
}

/// What `tmutil addexclusion` writes: "com.apple.backupd" as a binary property list.
#[cfg(target_vendor = "apple")]
const NO_BACKUP: &[u8] = b"bplist00\x5f\x10\x11com.apple.backupd\x08\
    \0\0\0\0\0\0\x01\x01\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x1c";

/// Keeps this file out of Time Machine and other backups, which could bring back what was removed.
/// Does nothing on other systems than macOS.
///
/// # Errors
///
/// Returns the problem of the disk.
#[cfg_attr(
    not(target_vendor = "apple"),
    allow(clippy::unnecessary_wraps, reason = "it can fail only on a Mac")
)]
pub fn leave_out_of_backups(file: &File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        let name = "com.apple.metadata:com_apple_backup_excludeItem";
        let flags = rustix::fs::XattrFlags::empty();
        match rustix::fs::fsetxattr(file, name, NO_BACKUP, flags) {
            // Such a disk can't say it, and has no key to protect from its own backup.
            Err(Errno::NOTSUP) => {}
            set => set?,
        }
    }
    #[cfg(not(target_vendor = "apple"))]
    let _ = file;
    Ok(())
}
