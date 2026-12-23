// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a running copy and the transfer queue tell each other.
//!
//! [`Session::pull`](crate::Session::pull) and [`Session::push`](crate::Session::push)
//! know one copy. The queue knows what earlier ones have done: which files of a
//! folder are finished, and which names were created by other transfers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::DateTime;
use crate::mac_folder::{MacFolder, Replaceable};
use crate::transport::BoxFuture;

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

/// Hears about each file of a copy. The calls come from the thread of the copy, which
/// waits for them.
pub(crate) trait Follow<File>: Send + Sync {
    /// Whether an earlier run has copied this original. It is then left out.
    fn is_done(&self, original: &Version) -> bool;

    /// A file is about to be created under a temporary name. Returns `false` if this
    /// version of the original must not be copied.
    fn begin(&mut self, original: Version, temporary: Temporary) -> bool;

    /// The result of a file is known. `copies` is the folder of the copy, if that is on
    /// the Mac.
    fn end<'a>(&'a mut self, file: &'a File, copies: Option<&'a MacFolder>) -> BoxFuture<'a, ()>;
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

/// The copies made so far, with the moment of each. Replacing one of them would lose a
/// file that nobody has seen yet.
///
/// The queue has one of these for all its transfers, also when two devices copy to the
/// same folder at the same time.
#[derive(Default)]
pub(crate) struct Written {
    clock: AtomicU64,
    made: Mutex<Made>,
}

#[derive(Default)]
pub(crate) struct Made {
    /// On the Mac, by [`Replaceable::identity`]. The disk decides which names mean the
    /// same file, because every one does it differently.
    files: HashMap<(u64, u64), u64>,
    /// The empty ones with their folders. exFAT and FAT32 number an empty file anew
    /// each time.
    empty: Vec<((u64, u64), String, u64)>,
    /// On devices, by storage and path in the form that [`fold`](crate::name::fold)
    /// gives.
    paths: HashMap<String, u64>,
}

impl Written {
    /// The next moment. Every one is later than all before.
    pub(crate) fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Makes sure that the next moment is later than this one from an earlier run.
    pub(crate) fn continue_after(&self, moment: u64) {
        self.clock.fetch_max(moment, Ordering::AcqRel);
    }

    /// While this is kept, no other copy gets its final name on the Mac.
    pub(crate) fn made(&self) -> MutexGuard<'_, Made> {
        self.made.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Once nothing is waiting, nothing can be replaced by mistake.
    pub(crate) fn forget(&self) {
        *self.made() = Made::default();
    }
}

impl Made {
    pub(crate) fn add_file(
        &mut self,
        folder: (u64, u64),
        name: &str,
        file: &Replaceable,
        moment: u64,
    ) {
        self.files.insert(file.identity(), moment);
        if file.is_empty() {
            self.empty.push((folder, name.into(), moment));
        }
    }

    pub(crate) fn add_path(&mut self, path: String, moment: u64) {
        self.paths.insert(path, moment);
    }

    fn has_file(&self, after: u64, into: &MacFolder, name: &str, old: &Replaceable) -> bool {
        if self
            .files
            .get(&old.identity())
            .is_some_and(|at| *at > after)
        {
            return true;
        }
        let Ok(folder) = into.identity() else {
            return true;
        };
        let mut empty = self.empty.iter().filter(|_| old.is_empty());
        empty.any(|(parent, copy, at)| {
            // In doubt, nothing is replaced.
            *at > after && *parent == folder && into.is_same(name, copy).unwrap_or(true)
        })
    }

    fn has_path(&self, after: u64, path: &str) -> bool {
        self.paths.get(path).is_some_and(|at| *at > after)
    }
}

/// Keeps a copy from replacing what was copied after the user decided about it.
#[derive(Clone, Copy)]
pub(crate) struct Guard<'a> {
    pub(crate) written: &'a Written,
    /// The moment of the decision.
    pub(crate) decided: u64,
}

impl Guard<'_> {
    /// Whether the file that `name` stands for is a copy that must stay.
    pub(crate) fn keeps_file(
        &self,
        made: &Made,
        into: &MacFolder,
        name: &str,
        old: &Replaceable,
    ) -> bool {
        made.has_file(self.decided, into, name, old)
    }

    pub(crate) fn keeps_path(&self, path: &str) -> bool {
        self.written.made().has_path(self.decided, path)
    }
}
