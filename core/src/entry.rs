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

    /// Whether two connections of one phone can mean the same moment.
    ///
    /// Over the cable, many phones report local time without its zone. Over Wi-Fi, the exact
    /// time is known. The zone can have been another one, so whole quarter hours up to 14 hours
    /// don't count then. A card can store only every second second.
    ///
    /// Two dates without a zone have to be equal, and two exact ones have to be the same moment.
    pub(crate) fn can_be(self, other: Self, is_on_card: bool) -> bool {
        const QUARTER: i64 = 15 * 60;
        const MOST: i64 = 14 * 60 * 60;
        if self == other {
            return true;
        }
        let Some((a, b)) = self.shown().zip(other.shown()) else {
            return false;
        };
        let between = match (self.utc_offset_minutes, other.utc_offset_minutes) {
            (None, None) => return false,
            (Some(zone_a), Some(zone_b)) => {
                return a - i64::from(zone_a) * 60 == b - i64::from(zone_b) * 60;
            }
            _ => (a - b).abs(),
        };
        let slack = if is_on_card { 2 } else { 0 };
        let rest = between % QUARTER;
        between <= MOST + slack && rest.min(QUARTER - rest) <= slack
    }

    /// What the clock shows, in seconds. `None` if there is no such date.
    fn shown(self) -> Option<i64> {
        let part = |value: u8| i8::try_from(value).ok();
        let date = jiff::civil::DateTime::new(
            i16::try_from(self.year).ok()?,
            part(self.month)?,
            part(self.day)?,
            part(self.hour)?,
            part(self.minute)?,
            part(self.second)?,
            0,
        );
        let date = jiff::tz::Offset::UTC.to_timestamp(date.ok()?).ok()?;
        Some(date.as_second())
    }
}
