// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a running copy and the transfer queue tell each other.
//!
//! [`Session::pull`](crate::Session::pull) and [`Session::push`](crate::Session::push)
//! know one copy. The queue knows what earlier ones have done, such as which files of a
//! folder are finished.

use serde::{Deserialize, Serialize};

use crate::mac_folder::MacFolder;
use crate::transport::BoxFuture;
use crate::{DateTime, DevicePath};

/// One state of an original, to recognise it later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Version {
    /// The path on the device, or the names that lead to it on the Mac.
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) stamp: Stamp,
}

/// When an original was last changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Stamp {
    /// The device doesn't tell. Such a file never counts as unchanged.
    Unknown,
    Device(DateTime),
    /// Seconds and nanoseconds.
    Mac(i64, i64),
}

impl Stamp {
    pub(crate) fn device(self) -> Option<DateTime> {
        match self {
            Self::Device(date) => Some(date),
            Self::Unknown | Self::Mac(..) => None,
        }
    }
}

impl From<Option<DateTime>> for Stamp {
    fn from(date: Option<DateTime>) -> Self {
        date.map_or(Self::Unknown, Self::Device)
    }
}

/// An unfinished copy, noted before it is created so that it can be removed after a
/// crash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Temporary {
    /// On the Mac. The number stands for the original, see
    /// [`Source`](crate::mac_folder::Source).
    Mac { place: u64 },
    /// On the device. Nobody else can come up with this name.
    Device { folder: String, name: String },
}

/// What recognises a complete copy after a crash, if it has its final name by then. Noted
/// right before it gets that name. The file has to be complete until then, so nothing else
/// is needed to know that this copy was made, and by which transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Mark {
    /// The numbers of the folder and of the file on the Mac. The name doesn't matter.
    Mac { folder: u64, file: u64 },
    /// The path that it is about to get on the device, which is free or belongs to the file
    /// that it replaces, and the date that the device gave it.
    Device {
        path: String,
        modified: Option<DateTime>,
    },
}

/// Hears about each file of a copy. The calls come from the thread of the copy, which
/// waits for them.
pub(crate) trait Follow<File>: Send + Sync {
    /// Whether an earlier run has copied this original. It is then left out.
    fn is_done(&self, original: &Version) -> bool;

    /// What earlier attempts have sent to the device of the original with this path, the newest
    /// first. It can be gone.
    fn begun(&self, _: &Version) -> Vec<Part> {
        Vec::new()
    }

    /// How many bytes of them were on the device before this copy began. They are used, or removed
    /// before more is sent.
    fn there(&self, _: &Version) -> u64 {
        0
    }

    /// Whether somebody takes care of the file with this temporary name.
    fn is_noted(&self, _: &DevicePath, _: &str) -> bool {
        false
    }

    /// Something about the file with this temporary name doesn't work. Returns whether that has
    /// happened before, since the device last went on with it.
    fn doubt(&mut self, _: &str) -> bool {
        true
    }

    /// The device goes on with the file that has this temporary name, after so many bytes that are
    /// right.
    fn went_on(&mut self, _: &str, _: u64) {}

    /// Whether somebody goes on later with a file that is stopped now, or removes it.
    fn goes_on_later(&self) -> bool {
        false
    }

    /// Whether the rest has to wait, because the person doesn't share all files any more.
    fn is_withheld(&self) -> bool {
        false
    }

    /// A file is about to be created under a temporary name, or to be continued under the one that
    /// it has. Returns `false` if this
    /// version of the original must not be copied.
    fn begin(&mut self, original: Version, temporary: Temporary) -> bool;

    /// The copy of the original with this path is complete and is about to get its final
    /// name.
    fn mark(&mut self, path: &str, mark: Mark);

    /// The result of a file is known. `copies` is the folder of the copy, if that is on
    /// the Mac.
    fn end<'a>(&'a mut self, file: &'a File, copies: Option<&'a MacFolder>) -> BoxFuture<'a, ()>;
}

/// What an earlier attempt has sent to a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) folder: String,
    pub(crate) name: String,
    /// The size of the original that it belongs to.
    pub(crate) size: u64,
    /// That is still the same original.
    pub(crate) is_same: bool,
}

/// For a copy without a queue.
pub(crate) struct Alone;

impl<File: Sync> Follow<File> for Alone {
    fn is_done(&self, _: &Version) -> bool {
        false
    }

    fn begin(&mut self, _: Version, _: Temporary) -> bool {
        true
    }

    fn mark(&mut self, _: &str, _: Mark) {}

    fn end<'a>(&'a mut self, _: &'a File, _: Option<&'a MacFolder>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// What a copy will need, and what is in its way.
#[derive(Default)]
pub(crate) struct Survey {
    pub(crate) space: Space,
    /// Files whose names are taken, if nobody has decided about them.
    pub(crate) conflicts: usize,
    /// The first of them, as it is called at the original's place.
    pub(crate) first_conflict: Option<String>,
}

impl Survey {
    pub(crate) fn add_conflict(&mut self, name: &str) {
        self.conflicts += 1;
        self.first_conflict.get_or_insert_with(|| name.into());
    }
}

/// Works out how much free space a copy needs. Files are copied one after the other,
/// so one that is replaced makes room for the next.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Space {
    /// Bytes added so far. Less than 0 if more were freed.
    used: i128,
    peak: i128,
}

impl Space {
    /// Counts a file of `new` bytes, after which `freed` bytes are deleted.
    pub(crate) fn add(&mut self, new: u64, freed: u64) {
        self.used += i128::from(new);
        self.peak = self.peak.max(self.used);
        self.used -= i128::from(freed);
    }

    /// Counts another copy that follows this one.
    pub(crate) fn follow_with(&mut self, next: Self) {
        self.peak = self.peak.max(self.used + next.peak);
        self.used += next.used;
    }

    /// What is left of it once this many bytes have been written.
    pub(crate) fn after(self, written: u64) -> Self {
        let written = i128::from(written);
        Self {
            used: (self.used - written).max(0),
            peak: (self.peak - written).max(0),
        }
    }

    /// The most that is needed at any time.
    pub(crate) fn needed(&self) -> u64 {
        u64::try_from(self.peak).unwrap_or(u64::MAX)
    }
}
