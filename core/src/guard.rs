// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Decides whether a copy may replace a file. Nothing else does.
//!
//! The rule: "Replace" may only replace a file that was there when the question it
//! answers was looked up, that is still the same file, and that no transfer of this queue
//! put there. If that isn't certain, the user is asked again. After a move, a copy is the
//! only one there is, so replacing it would lose a file.
//!
//! This needs two things. [`Ledger`] knows every copy that the queue has made, by its
//! folder and name and by the number of the file: a copy that was edited can have another
//! number, and one that was renamed has another name. [`Answer`] knows the files that a
//! question was about.
//!
//! No number is compared with one that was saved earlier unless that is safe. A Mac
//! numbers a drive anew each time it is connected, and a phone its files and storages. So
//! the copies are looked up again, and phones and storages count by what they are.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use crate::follow::Stamp;
use crate::mac_folder::{MacFolder, Replaceable};
use crate::name::fold;
use crate::session::Seen;
use crate::{DeviceId, Storage};

/// What to do with a file that has the name of a copy, after "Replace".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Replace,
    /// It is a copy that has to stay.
    Keep,
    /// The answer doesn't cover this file, or nobody can tell where it comes from.
    Ask,
}

/// A file that was in the way when somebody looked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Found {
    number: u64,
    size: u64,
    stamp: Stamp,
}

impl Found {
    pub(crate) fn on_mac(file: &Replaceable) -> Self {
        let (size, (seconds, nanoseconds)) = file.version();
        Self {
            number: file.identity().1,
            size,
            stamp: Stamp::Mac(seconds, nanoseconds),
        }
    }

    pub(crate) fn on_device(file: &Seen) -> Self {
        Self {
            number: file.object.0,
            size: file.size,
            stamp: file.modified.into(),
        }
    }

    /// For a test that puts files back, which a real restart doesn't do.
    #[cfg(test)]
    pub(crate) fn renumber(&mut self, change: impl Fn(u64) -> u64) {
        self.number = change(self.number);
    }

    /// Whether this is certainly still the same file.
    pub(crate) fn is(&self, now: &Self) -> bool {
        let is_same_number = match self.stamp {
            // Some disks number an empty file anew each time.
            Stamp::Mac(..) => self.number == now.number || self.size == 0,
            // It has another number after reconnecting.
            Stamp::Device(_) => true,
            Stamp::Unknown => self.number == now.number,
        };
        is_same_number && (self.size, self.stamp) == (now.size, now.stamp)
    }
}

/// The files that a question was about, by the path of the original, see
/// [`Version::path`](crate::follow::Version::path).
pub(crate) type Answer = HashMap<String, Found>;

/// The number of a file system, and that of a file or folder on it.
type Identity = (u64, u64);

/// A copy on the Mac, as it was when it was made.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct MacCopy {
    /// The folder that was chosen as the target, and the names that lead from there.
    pub(crate) into: Arc<Path>,
    pub(crate) folders: Vec<String>,
    pub(crate) name: String,
    pub(crate) numbers: Numbers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Numbers {
    pub(crate) folder: Identity,
    pub(crate) file: Identity,
}

/// The folder of a copy, and the file that has its name, as they are now.
#[derive(Clone, Copy)]
pub(crate) struct Located {
    pub(crate) folder: Identity,
    pub(crate) file: Option<Identity>,
}

/// Looks for a copy. `None` if its folder can't be opened.
pub(crate) type Locate<'a> = dyn Fn(&MacCopy) -> Option<Located> + Send + Sync + 'a;

/// Every copy that the queue has made, as long as anything in it can continue.
#[derive(Default)]
pub(crate) struct Ledger(Mutex<Copies>);

#[derive(Default)]
struct Copies {
    /// By [`fold`]ed name, which finds more names equal than any disk does.
    names: HashMap<String, Vec<MacCopy>>,
    /// The same ones by the number of the file, without empty ones.
    numbers: HashMap<u64, Vec<MacCopy>>,
    on_device: HashSet<String>,
}

impl Ledger {
    fn copies(&self) -> MutexGuard<'_, Copies> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add_on_mac(&self, copy: MacCopy, is_empty: bool) {
        self.copies().add(copy, is_empty);
    }

    /// `place` is from [`place_on_device`].
    pub(crate) fn add_on_device(&self, place: String) {
        self.copies().on_device.insert(place);
    }

    pub(crate) fn forget(&self) {
        *self.copies() = Copies::default();
    }
}

impl Copies {
    fn add(&mut self, copy: MacCopy, is_empty: bool) {
        if !is_empty {
            let same = self.numbers.entry(copy.numbers.file.1).or_default();
            same.push(copy.clone());
        }
        self.names.entry(fold(&copy.name)).or_default().push(copy);
    }

    /// The copies that a file could be.
    fn candidates(&self, name: &str, number: Option<u64>) -> impl Iterator<Item = &MacCopy> {
        let names = self.names.get(&fold(name));
        let numbers = number.and_then(|number| self.numbers.get(&number));
        names.into_iter().chain(numbers).flatten()
    }
}

/// What a storage is called here. Its number changes, so it is recognised like
/// `find_storage` in the queue does it. Two that look the same count as one.
pub(crate) fn storage_key(device: &DeviceId, storage: &Storage) -> String {
    let Storage {
        name,
        removable,
        capacity,
        ..
    } = storage;
    format!("{:?} {name:?} {removable} {capacity}", device.key())
}

/// What a file on a device is called here.
pub(crate) fn place_on_device(storage: &str, path: &str) -> String {
    format!("{storage} {}", fold(path))
}

/// The guard of one running copy.
pub(crate) struct Guard<'a> {
    ledger: &'a Ledger,
    /// `None` if the caller answers for everything that is there.
    answer: Option<&'a Answer>,
    /// The target on the Mac.
    into: Arc<Path>,
    /// From [`storage_key`].
    storage: String,
    /// `None` if nothing can have changed since the copies were made.
    locate: Option<&'a Locate<'a>>,
    /// The files in the way that the answer doesn't cover. The next question is about
    /// these.
    seen: Mutex<Answer>,
}

impl<'a> Guard<'a> {
    /// For a copy without a queue. It never replaces what it has copied itself.
    pub(crate) fn alone(ledger: &'a Ledger) -> Self {
        Self {
            ledger,
            answer: None,
            into: Path::new("").into(),
            storage: String::new(),
            locate: None,
            seen: Mutex::default(),
        }
    }

    pub(crate) fn new(
        ledger: &'a Ledger,
        answer: &'a Answer,
        into: Arc<Path>,
        storage: String,
        locate: &'a Locate<'a>,
    ) -> Self {
        Self {
            ledger,
            answer: Some(answer),
            into,
            storage,
            locate: Some(locate),
            seen: Mutex::default(),
        }
    }

    /// Notes a file that is in the way.
    pub(crate) fn see(&self, original: &str, found: Found) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.insert(original.into(), found);
    }

    pub(crate) fn into_seen(self) -> Answer {
        self.seen
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the answer covers this file.
    fn is_covered(&self, original: &str, found: Found) -> Verdict {
        let Some(answer) = self.answer else {
            return Verdict::Replace;
        };
        if answer.get(original).is_some_and(|asked| asked.is(&found)) {
            return Verdict::Replace;
        }
        self.see(original, found);
        Verdict::Ask
    }

    /// Keeps every other copy from getting its final name on the Mac, until the result is
    /// dropped. All copies that `name` could stand for are looked up by then.
    pub(crate) fn lock(&self, folder: &MacFolder, name: &str) -> Locked<'_> {
        let old = folder.replaceable(name).ok().flatten();
        let number = old.map(|old| old.identity().1);
        let mut located = HashMap::new();
        loop {
            let copies = self.ledger.copies();
            let unknown = copies.candidates(name, number);
            let unknown: Vec<_> = unknown
                .filter(|copy| !located.contains_key(*copy))
                .cloned()
                .collect();
            if unknown.is_empty() {
                return Locked {
                    guard: self,
                    copies,
                    located,
                };
            }
            // Opening a folder can take a while, and the app has a say in it.
            drop(copies);
            for copy in unknown {
                let found = match self.locate {
                    Some(locate) => locate(&copy),
                    None => Some(Located {
                        folder: copy.numbers.folder,
                        file: Some(copy.numbers.file),
                    }),
                };
                located.insert(copy, found);
            }
        }
    }

    pub(crate) fn verdict_on_mac(
        &self,
        folder: &MacFolder,
        name: &str,
        original: &str,
        old: &Replaceable,
    ) -> Verdict {
        self.lock(folder, name).verdict(folder, name, original, old)
    }

    /// `path` is the file that would be replaced.
    pub(crate) fn verdict_on_device(&self, path: &str, original: &str, old: &Seen) -> Verdict {
        let place = place_on_device(&self.storage, path);
        if self.ledger.copies().on_device.contains(&place) {
            return Verdict::Keep;
        }
        self.is_covered(original, Found::on_device(old))
    }

    pub(crate) fn add_on_device(&self, path: &str) {
        self.ledger
            .add_on_device(place_on_device(&self.storage, path));
    }
}

/// See [`Guard::lock`].
pub(crate) struct Locked<'a> {
    guard: &'a Guard<'a>,
    copies: MutexGuard<'a, Copies>,
    located: HashMap<MacCopy, Option<Located>>,
}

impl Locked<'_> {
    pub(crate) fn verdict(
        &self,
        folder: &MacFolder,
        name: &str,
        original: &str,
        old: &Replaceable,
    ) -> Verdict {
        let Ok(here) = folder.identity() else {
            return Verdict::Ask;
        };
        let mut is_certain = true;
        for copy in self.copies.candidates(name, Some(old.identity().1)) {
            match self.is_copy(copy, folder, here, name, old) {
                Some(true) => return Verdict::Keep,
                Some(false) => {}
                None => is_certain = false,
            }
        }
        let found = Found::on_mac(old);
        if !is_certain {
            self.guard.see(original, found);
            return Verdict::Ask;
        }
        self.guard.is_covered(original, found)
    }

    /// Whether `old`, which has this name in this folder, is a copy of the queue. `None`
    /// if nobody can tell.
    fn is_copy(
        &self,
        copy: &MacCopy,
        folder: &MacFolder,
        here: Identity,
        name: &str,
        old: &Replaceable,
    ) -> Option<bool> {
        let now = (*self.located.get(copy)?)?;
        let is_same_number = !old.is_empty() && copy.numbers.file.1 == old.identity().1;
        if now.folder == here {
            // Whatever has the copy's name counts as the copy: many apps save a file by
            // replacing it.
            let has_name = copy.name == name
                || match folder.is_same(name, &copy.name) {
                    Ok(is_same) => is_same,
                    Err(Errno::NOENT) => false,
                    Err(_) => return None,
                };
            return Some(has_name || is_same_number);
        }
        // At the same path there can be another drive by now.
        if now.folder.1 != copy.numbers.folder.1 {
            return None;
        }
        // The copy's folder is another one. The copy could have been moved here from there.
        let is_moved = now.file.is_none_or(|file| file.1 != copy.numbers.file.1);
        let is_same_file = !old.is_empty() && now.file == Some(old.identity());
        Some(is_same_file || (is_same_number && is_moved && now.folder.0 == here.0))
    }

    /// Notes a copy that has its final name.
    pub(crate) fn add(&mut self, folders: &[String], name: &str, numbers: Numbers, is_empty: bool) {
        let copy = MacCopy {
            into: Arc::clone(&self.guard.into),
            folders: folders.to_vec(),
            name: name.into(),
            numbers,
        };
        self.copies.add(copy, is_empty);
    }
}
