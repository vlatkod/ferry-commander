// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use serde::{Deserialize, Serialize};

/// One file or folder on a device.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Entry {
    /// Its name within the folder.
    ///
    /// This is untrusted text from the device. It can hold control characters,
    /// `/` or `..`, so check it before showing it or using it in a Mac path.
    pub name: String,
    /// Whether it is a file or a folder.
    pub kind: EntryKind,
    /// When it was last changed, if the device says so.
    pub modified: Option<DateTime>,
}

/// What an [`Entry`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    /// A file.
    File {
        /// Its size in bytes.
        size: u64,
    },
    /// A folder.
    Folder,
}

/// A date and time as the device reports it, to the second.
///
/// Values sort by the clock time they show, whatever their offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DateTime {
    /// Year, 0 to 9999.
    pub year: u16,
    /// Month, 1 to 12.
    pub month: u8,
    /// Day of the month, from 1.
    pub day: u8,
    /// Hour, 0 to 23.
    pub hour: u8,
    /// Minute, 0 to 59.
    pub minute: u8,
    /// Second, 0 to 59.
    pub second: u8,
    /// Minutes east of UTC. Android phones leave it out: the time is then the
    /// phone's local time, in a time zone the phone doesn't tell.
    pub utc_offset_minutes: Option<i16>,
}

impl DateTime {
    /// Puts together a date that a device has reported before, for the Mac app.
    #[must_use]
    pub const fn new(
        (year, month, day): (u16, u8, u8),
        (hour, minute, second): (u8, u8, u8),
        utc_offset_minutes: Option<i16>,
    ) -> Self {
        Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            utc_offset_minutes,
        }
    }
}
