// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Folders on the Mac.

use std::fs;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use tether_core::{DateTime, EntryKind};

use super::pane::Item;
use super::words;

/// How many items are handed over at once.
const PAGE: usize = 500;

/// Reads a folder. `add` returns `false` if nobody wants to know any more. Returns the number
/// of items that couldn't be described, or why the folder can't be read, as text to show.
pub fn read(folder: &Path, add: &mut dyn FnMut(Vec<Item>) -> bool) -> Result<usize, String> {
    let zone = TimeZone::system();
    let mut unreadable = 0;
    let mut page = Vec::new();
    for entry in fs::read_dir(folder).map_err(|error| explain(&error))? {
        let entry = entry.map_err(|error| explain(&error))?;
        // Without valid text, there is no name to find the file again.
        let (Ok(name), Ok(info)) = (entry.file_name().into_string(), entry.metadata()) else {
            unreadable += 1;
            continue;
        };
        page.push(describe(name, &info, &zone));
        if page.len() == PAGE && !add(std::mem::take(&mut page)) {
            return Ok(unreadable);
        }
    }
    add(page);
    Ok(unreadable)
}

/// Describes one item, whose link wasn't followed for `info`.
pub fn item(name: String, info: &fs::Metadata) -> Item {
    describe(name, info, &TimeZone::system())
}

fn describe(name: String, info: &fs::Metadata, zone: &TimeZone) -> Item {
    Item {
        name,
        kind: if info.is_dir() {
            EntryKind::Folder
        } else {
            EntryKind::File { size: info.len() }
        },
        modified: info.modified().ok().and_then(|time| date(time, zone)),
        is_link: info.is_symlink(),
    }
}

pub fn free(folder: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(folder).ok()?;
    disk.f_bavail.checked_mul(disk.f_frsize)
}

fn date(time: SystemTime, zone: &TimeZone) -> Option<DateTime> {
    let time = zone.to_datetime(Timestamp::try_from(time).ok()?);
    let part = |number: i8| u8::try_from(number).ok();
    Some(DateTime::new(
        (
            u16::try_from(time.year()).ok()?,
            part(time.month())?,
            part(time.day())?,
        ),
        (
            part(time.hour())?,
            part(time.minute())?,
            part(time.second())?,
        ),
        None,
    ))
}

fn explain(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "This folder isn't there any more.".into(),
        // macOS itself says EPERM. EACCES comes from the permissions of the folder.
        io::ErrorKind::PermissionDenied
            if error.raw_os_error() == Some(rustix::io::Errno::PERM.raw_os_error()) =>
        {
            words::NO_ACCESS.into()
        }
        io::ErrorKind::PermissionDenied => words::NO_PERMISSION.into(),
        kind => format!("This folder can't be read ({kind})."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_never_folders_and_folders_say_why_they_cannot_be_read() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("real")).unwrap();
        fs::write(folder.path().join("file"), "abc").unwrap();
        std::os::unix::fs::symlink(folder.path().join("real"), folder.path().join("link")).unwrap();
        let mut items = Vec::new();
        let result = read(folder.path(), &mut |page| {
            items.extend(page);
            true
        });
        assert_eq!(result, Ok(0));
        items.sort_by(|a, b| a.name.cmp(&b.name));
        let kinds: Vec<_> = items
            .iter()
            .map(|i| (i.name.as_str(), i.is_folder(), i.is_link))
            .collect();
        assert_eq!(
            kinds,
            [
                ("file", false, false),
                ("link", false, true),
                ("real", true, false)
            ]
        );
        assert_eq!(items[0].size(), 3);
        assert!(items[0].modified.is_some() && free(folder.path()).is_some());

        let refused = |errno: rustix::io::Errno| explain(&errno.into());
        assert_eq!(refused(rustix::io::Errno::PERM), words::NO_ACCESS);
        assert_eq!(refused(rustix::io::Errno::ACCESS), words::NO_PERMISSION);

        let missing = read(&folder.path().join("none"), &mut |_| true);
        assert!(missing.unwrap_err().contains("isn't there"));
    }
}
