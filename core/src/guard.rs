// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Decides whether a copy may replace a file. Nothing else does.
//!
//! The rule: "Replace" may only replace a file that was there when the question it
//! answers was looked up, that is still the same file, and that no transfer of this queue
//! put there. If that isn't certain, nothing is replaced. After a move, a copy is the only
//! one there is, so replacing it would lose a file.
//!
//! This needs two things. [`Ledger`] knows every copy that the queue has made, by its
//! folder and name and by the number of the file: a copy that was edited can have another
//! number, and one that was renamed has another name. [`Answer`] knows the files that a
//! question was about.
//!
//! No number is compared with one that was saved earlier unless that is safe. A Mac
//! numbers a drive anew each time it is connected, and a phone its files and storages. So
//! the copies are looked up again, and phones and storages count by what they are.
//!
//! A copy that somebody moved to another drive, or anywhere on a phone, can't be
//! recognised. But a file with its size and date looks like it. An answer that was given
//! before there was a question doesn't cover such a file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use crate::follow::Stamp;
use crate::mac_folder::{MacFolder, Replaceable};
use crate::name::fold;
use crate::session::Seen;
use crate::{DateTime, DeviceId, Storage};

/// What to do with a file that has the name of a copy, after "Replace".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Replace,
    /// It is a copy that has to stay.
    Keep,
    /// The answer doesn't cover this file.
    Ask,
    /// An earlier copy can't be looked up, and this could be it.
    Missing,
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

/// A file that a question was about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Asked {
    #[serde(flatten)]
    pub(crate) file: Found,
    /// The earlier copies on the Mac that looked like this file, and were no longer in their
    /// place. Any of them could be this file, or could be moved over it later. Since
    /// version 4.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) strays: Vec<Numbers>,
    /// When anything about the file was changed last, on the Mac. Some disks don't know it, so
    /// it isn't enough alone. Since version 4.
    #[serde(default)]
    pub(crate) changed: Option<(i64, i64)>,
}

impl Asked {
    fn on_mac(old: &Replaceable, strays: Vec<Numbers>) -> Self {
        Self {
            file: Found::on_mac(old),
            strays,
            changed: Some(old.changed()),
        }
    }

    fn on_device(old: &Seen) -> Self {
        Self {
            file: Found::on_device(old),
            strays: Vec::new(),
            changed: None,
        }
    }
}

/// The files that a question was about, by the path of the original, see
/// [`Version::path`](crate::follow::Version::path).
pub(crate) type Answer = HashMap<String, Asked>;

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

/// What tells a copy on the Mac apart from other files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Numbers {
    pub(crate) folder: Identity,
    pub(crate) file: Identity,
    size: u64,
    /// In seconds.
    modified: i64,
}

impl Numbers {
    pub(crate) fn new(folder: Identity, file: &Replaceable) -> Self {
        let (size, (modified, _)) = file.version();
        Self {
            folder,
            file: file.identity(),
            size,
            modified,
        }
    }

    /// Whether a file has the same size and date.
    pub(crate) fn look_like(&self, file: &Replaceable) -> bool {
        let (size, (modified, _)) = file.version();
        // FAT32 only stores every second second.
        self.size == size && self.modified.abs_diff(modified) <= 2
    }
}

/// What a storage is called here. Its number changes, and over Wi-Fi it can have another name and
/// size than over the cable. So only what kind it is counts. If a phone has two of a kind, a copy
/// on one of them also protects the file with its path on the other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct StorageKey {
    device: String,
    is_card: bool,
}

impl StorageKey {
    pub(crate) fn new(device: &DeviceId, storage: &Storage) -> Self {
        Self {
            device: device.key().into(),
            is_card: storage.removable,
        }
    }

    /// The same storage, if the device has this ID too.
    fn on(&self, device: &str) -> Self {
        Self {
            device: device.into(),
            is_card: self.is_card,
        }
    }
}

/// A copy on a device, as it was when it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceCopy {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) modified: Option<DateTime>,
}

/// An earlier copy that looks like a file in the way.
#[derive(Debug)]
pub(crate) enum Twin {
    /// On the Mac, see [`Asked::strays`].
    Mac,
    /// On the same device, but maybe on another storage.
    Device(StorageKey, DeviceCopy),
}

/// What a guard has noticed, by the path of the original.
#[derive(Debug, Default)]
pub(crate) struct Findings {
    /// The files in the way that the answer doesn't cover. The next question is about
    /// these.
    pub(crate) files: Answer,
    /// Those that could be an earlier copy that can't be looked up.
    pub(crate) missing: HashSet<String>,
    /// Those that look like an earlier copy, also if they are in `missing`. On the Mac only
    /// if a copy isn't in its place.
    pub(crate) twins: HashMap<String, Vec<Twin>>,
}

/// The folder of a copy, and the file that has its name, as they are now.
#[derive(Clone, Copy)]
pub(crate) struct Located {
    pub(crate) folder: Identity,
    pub(crate) file: Option<Identity>,
    /// Whether that file has the size and date of the copy.
    pub(crate) looks_the_same: bool,
}

/// Whether a copy is still where it was made, so that a file somewhere else isn't it.
///
/// Its number alone doesn't prove that. Linux, and so many network drives, give the number of
/// a deleted file to the next new one.
fn is_in_place(copy: &MacCopy, now: Option<Located>) -> bool {
    let Some(now) = now else {
        return false;
    };
    let is_same_number = now.file.is_some_and(|file| file.1 == copy.numbers.file.1);
    is_same_number && now.looks_the_same
}

/// Those of these copies that are no longer in their place.
fn strays<'c>(copies: impl Iterator<Item = (&'c MacCopy, Option<Located>)>) -> Vec<Numbers> {
    // One file can't be two copies.
    let mut files = HashSet::new();
    copies
        .filter(|(copy, now)| {
            !(is_in_place(copy, *now) && files.insert(now.and_then(|now| now.file)))
        })
        .map(|(copy, _)| copy.numbers)
        .collect()
}

/// Looks for a copy. `None` if its folder can't be opened.
pub(crate) type Locate<'a> = dyn Fn(&MacCopy) -> Option<Located> + Send + Sync + 'a;

/// Every copy that the queue has made, as long as anything in it can continue.
#[derive(Default)]
pub(crate) struct Ledger(Mutex<Copies>);

#[derive(Default)]
struct Copies {
    /// See [`QueueOptions::passage`](crate::QueueOptions::passage).
    passage: Option<PathBuf>,
    /// By [`fold`]ed name, which finds more names equal than any disk does.
    names: HashMap<String, Vec<Arc<MacCopy>>>,
    /// The same ones by the number of the file, without empty ones.
    numbers: HashMap<u64, Vec<Arc<MacCopy>>>,
    /// The same ones by size.
    sizes: HashMap<u64, Vec<Arc<MacCopy>>>,
    /// By storage and [`fold`]ed path.
    on_device: HashSet<(StorageKey, String)>,
    /// By device and size, without empty ones.
    device_sizes: HashMap<(String, u64), Vec<(StorageKey, DeviceCopy)>>,
    /// Devices that are one, or were at some time since the start. See [`Ledger::join`].
    joined: Vec<HashSet<String>>,
}

impl Ledger {
    pub(crate) fn new(passage: Option<PathBuf>) -> Self {
        Self(Mutex::new(Copies {
            passage,
            ..Copies::default()
        }))
    }

    fn copies(&self) -> MutexGuard<'_, Copies> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add_on_mac(&self, copy: MacCopy) {
        self.copies().add(copy);
    }

    pub(crate) fn add_on_device(&self, storage: &StorageKey, copy: &DeviceCopy) {
        self.copies().add_on_device(storage, copy);
    }

    /// The owner of these two says that they are one device, so a copy on one is a copy on the
    /// other, also if it is made later.
    ///
    /// This is never taken back. If the owner says something else later, a transfer can still
    /// run over the connection of the other one, and nobody can tell what is where. At worst, a
    /// name is taken that could have been replaced.
    pub(crate) fn join(&self, one: &DeviceId, other: &DeviceId) {
        let mut copies = self.copies();
        let mut all = HashSet::from([one.key().to_owned(), other.key().to_owned()]);
        copies.joined.retain(|group| {
            let is_apart = group.is_disjoint(&all);
            if !is_apart {
                all.extend(group.iter().cloned());
            }
            is_apart
        });
        let places = copies.on_device.iter();
        let places: Vec<_> = places
            .filter(|(storage, _)| all.contains(&storage.device))
            .cloned()
            .collect();
        for (storage, path) in places {
            let everywhere = all.iter().map(|device| (storage.on(device), path.clone()));
            copies.on_device.extend(everywhere);
        }
        let mut sizes: HashMap<u64, Vec<(StorageKey, DeviceCopy)>> = HashMap::new();
        copies.device_sizes.retain(|(device, size), same| {
            let is_apart = !all.contains(device);
            if !is_apart {
                sizes.entry(*size).or_default().append(same);
            }
            is_apart
        });
        for (size, same) in sizes {
            for device in &all {
                let mut here: Vec<(StorageKey, DeviceCopy)> = Vec::new();
                for (storage, copy) in &same {
                    let storage = storage.on(device);
                    // Those that were known under more than one ID are here more than once.
                    if !here
                        .iter()
                        .any(|known| *known == (storage.clone(), copy.clone()))
                    {
                        here.push((storage, copy.clone()));
                    }
                }
                copies.device_sizes.insert((device.clone(), size), here);
            }
        }
        copies.joined.push(all);
    }

    /// Whether the file with this path on a device is a copy.
    pub(crate) fn has_on_device(&self, storage: &StorageKey, path: &str) -> bool {
        let place = (storage.clone(), fold(path));
        self.copies().on_device.contains(&place)
    }

    pub(crate) fn forget(&self) {
        let mut copies = self.copies();
        let passage = copies.passage.take();
        let joined = std::mem::take(&mut copies.joined);
        *copies = Copies {
            passage,
            joined,
            ..Copies::default()
        };
    }
}

impl Copies {
    fn add_on_device(&mut self, storage: &StorageKey, copy: &DeviceCopy) {
        let group = self
            .joined
            .iter()
            .find(|group| group.contains(&storage.device));
        let storages: Vec<_> = match group {
            Some(group) => group.iter().map(|device| storage.on(device)).collect(),
            None => vec![storage.clone()],
        };
        for storage in storages {
            self.on_device.insert((storage.clone(), fold(&copy.path)));
            if copy.size > 0 {
                let same = (storage.device.clone(), copy.size);
                let same = self.device_sizes.entry(same).or_default();
                same.push((storage, copy.clone()));
            }
        }
    }

    fn add(&mut self, copy: MacCopy) {
        let copy = Arc::new(copy);
        let Numbers { file, size, .. } = copy.numbers;
        if size > 0 {
            let same = self.numbers.entry(file.1).or_default();
            same.push(Arc::clone(&copy));
            let same = self.sizes.entry(size).or_default();
            same.push(Arc::clone(&copy));
        }
        self.names.entry(fold(&copy.name)).or_default().push(copy);
    }

    /// Whether a copy matters to one that goes to `into`.
    ///
    /// A copy in the passage doesn't matter elsewhere. The app takes it away from there, so
    /// it could never be looked up again, and every file with its name would seem to be it.
    /// Nothing is lost if it is replaced later, wherever it is by then: the queue never moves
    /// anything into the passage, so it hasn't deleted the original. In the passage itself,
    /// the files of one folder still can't replace each other.
    fn matters(&self, copy: &MacCopy, into: &Path) -> bool {
        let passage = self.passage.as_ref();
        *copy.into == *into || !passage.is_some_and(|passage| copy.into.starts_with(passage))
    }

    /// The copies that a file could be, for a copy that goes to `into`.
    fn candidates(
        &self,
        into: &Path,
        name: &str,
        number: Option<u64>,
    ) -> impl Iterator<Item = &Arc<MacCopy>> {
        let names = self.names.get(&fold(name));
        let numbers = number.and_then(|number| self.numbers.get(&number));
        let all = names.into_iter().chain(numbers).flatten();
        all.filter(move |copy| self.matters(copy, into))
    }

    /// The copies that look like this file, for a copy that goes to `into`.
    fn twins_on_mac(&self, into: &Path, file: &Replaceable) -> impl Iterator<Item = &Arc<MacCopy>> {
        let same = self.sizes.get(&file.version().0).into_iter().flatten();
        same.filter(|copy| copy.numbers.look_like(file))
            .filter(|copy| self.matters(copy, into))
    }

    /// On all storages, because a copy can be moved from a card to the phone.
    fn twins_on_device(&self, storage: &StorageKey, file: &Seen) -> Vec<Twin> {
        let same = (storage.device.clone(), file.size);
        let same = self.device_sizes.get(&same).into_iter().flatten();
        let same = same.filter(|(storage, copy)| {
            let dates = copy.modified.zip(file.modified);
            dates.is_none_or(|(copy, file)| copy.can_be(file, storage.is_card))
        });
        same.map(|(storage, copy)| Twin::Device(storage.clone(), copy.clone()))
            .collect()
    }
}

/// The guard of one running copy.
pub(crate) struct Guard<'a> {
    ledger: &'a Ledger,
    /// `None` if the caller answers for everything that is there.
    answer: Option<&'a Answer>,
    /// The target on the Mac.
    into: Arc<Path>,
    storage: StorageKey,
    /// `None` if nothing can have changed since the copies were made.
    locate: Option<&'a Locate<'a>>,
    findings: Mutex<Findings>,
}

impl<'a> Guard<'a> {
    /// For a copy without a queue. It never replaces what it has copied itself.
    pub(crate) fn alone(ledger: &'a Ledger) -> Self {
        Self {
            ledger,
            answer: None,
            into: Path::new("").into(),
            storage: StorageKey::default(),
            locate: None,
            findings: Mutex::default(),
        }
    }

    pub(crate) fn new(
        ledger: &'a Ledger,
        answer: &'a Answer,
        into: Arc<Path>,
        storage: StorageKey,
        locate: &'a Locate<'a>,
    ) -> Self {
        Self {
            ledger,
            answer: Some(answer),
            into,
            storage,
            locate: Some(locate),
            findings: Mutex::default(),
        }
    }

    /// Notes a file on the Mac that is in the way.
    pub(crate) fn see_on_mac(&self, original: &str, old: &Replaceable) {
        let (_, strays, _) = self.look_up(|copies| self.twins(copies, old)).twins(old);
        self.note(original, Asked::on_mac(old, strays), false, Vec::new());
    }

    /// Notes a file on the device that is in the way.
    pub(crate) fn see_on_device(&self, original: &str, old: &Seen) {
        self.note(original, Asked::on_device(old), false, Vec::new());
    }

    /// What was noticed last about an original counts.
    fn note(&self, original: &str, found: Asked, is_missing: bool, twins: Vec<Twin>) {
        let findings = self.findings.lock();
        let mut findings = findings.unwrap_or_else(PoisonError::into_inner);
        findings.files.insert(original.into(), found);
        if is_missing {
            findings.missing.insert(original.into());
        } else {
            findings.missing.remove(original);
        }
        if twins.is_empty() {
            findings.twins.remove(original);
        } else {
            findings.twins.insert(original.into(), twins);
        }
    }

    pub(crate) fn into_findings(self) -> Findings {
        self.findings
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the answer covers this file. `has_twins` says whether copies look like it.
    fn is_covered(&self, original: &str, found: &Asked, has_twins: bool) -> bool {
        let Some(answer) = self.answer else {
            return true;
        };
        let asked = answer.get(original);
        let Some(asked) = asked.filter(|asked| asked.file.is(&found.file)) else {
            return false;
        };
        if asked.file.number != found.file.number {
            // Nothing else could have taken its place.
            return !has_twins;
        }
        // A copy can also be written into a file that keeps its number. If all copies are
        // still in their place, none of them was.
        if found.strays.is_empty() {
            return true;
        }
        if asked.changed != found.changed {
            return false;
        }
        let mut known = asked.strays.clone();
        found.strays.iter().all(|stray| {
            let place = known.iter().position(|known| known == stray);
            place.map(|place| known.swap_remove(place)).is_some()
        })
    }

    /// Keeps every other copy from getting its final name on the Mac, until the result is
    /// dropped. All copies that `name` could stand for are looked up by then, and those that
    /// look like the file there.
    pub(crate) fn lock(&self, folder: &MacFolder, name: &str) -> Locked<'_> {
        let old = folder.replaceable(name).ok().flatten();
        let number = old.map(|old| old.identity().1);
        self.look_up(|copies| {
            let candidates = copies.candidates(&self.into, name, number);
            let mut wanted: Vec<_> = candidates.cloned().collect();
            if let Some(old) = &old {
                wanted.extend(self.twins(copies, old));
            }
            wanted
        })
    }

    fn twins(&self, copies: &Copies, old: &Replaceable) -> Vec<Arc<MacCopy>> {
        copies.twins_on_mac(&self.into, old).cloned().collect()
    }

    /// Looks up the wanted copies, and then keeps others from being added.
    fn look_up(&self, wanted: impl Fn(&Copies) -> Vec<Arc<MacCopy>>) -> Locked<'_> {
        let mut located = HashMap::new();
        loop {
            let copies = self.ledger.copies();
            let mut unknown = wanted(&copies);
            unknown.retain(|copy| !located.contains_key(copy));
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
                        looks_the_same: true,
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
        if self.ledger.has_on_device(&self.storage, path) {
            return Verdict::Keep;
        }
        let twins = self.ledger.copies().twins_on_device(&self.storage, old);
        let found = Asked::on_device(old);
        if self.is_covered(original, &found, !twins.is_empty()) {
            return Verdict::Replace;
        }
        self.note(original, found, false, twins);
        Verdict::Ask
    }

    pub(crate) fn add_on_device(&self, copy: &DeviceCopy) {
        self.ledger.add_on_device(&self.storage, copy);
    }

    /// Whether the file with this name is a copy that is known already, or could be one.
    pub(crate) fn is_known(&self, folder: &MacFolder, name: &str, file: &Replaceable) -> bool {
        self.lock(folder, name).find(folder, name, file) != Some(false)
    }
}

/// See [`Guard::lock`].
pub(crate) struct Locked<'a> {
    guard: &'a Guard<'a>,
    copies: MutexGuard<'a, Copies>,
    located: HashMap<Arc<MacCopy>, Option<Located>>,
}

impl Locked<'_> {
    pub(crate) fn verdict(
        &self,
        folder: &MacFolder,
        name: &str,
        original: &str,
        old: &Replaceable,
    ) -> Verdict {
        let is_copy = self.find(folder, name, old);
        if is_copy == Some(true) {
            return Verdict::Keep;
        }
        let (mut twins, strays, is_certain) = self.twins(old);
        let found = Asked::on_mac(old, strays);
        let is_covered = || self.guard.is_covered(original, &found, !twins.is_empty());
        if is_copy == Some(false) && is_certain && is_covered() {
            return Verdict::Replace;
        }
        if is_certain && found.strays.is_empty() {
            // They are all in their place, so this is another file.
            twins.clear();
        }
        // If a copy is missing, nobody looks for these any more once it can be looked up.
        self.guard.note(original, found, is_copy.is_none(), twins);
        if is_copy.is_none() {
            Verdict::Missing
        } else {
            Verdict::Ask
        }
    }

    /// The copies that look like `old`, and those of them that are no longer in their place.
    /// `false` if not all of them were looked up, because `old` was changed since.
    fn twins(&self, old: &Replaceable) -> (Vec<Twin>, Vec<Numbers>, bool) {
        let twins: Vec<_> = self.copies.twins_on_mac(&self.guard.into, old).collect();
        let located = twins.iter().filter_map(|copy| {
            let now = self.located.get(*copy)?;
            Some((&***copy, *now))
        });
        let strays = strays(located);
        let is_certain = twins.iter().all(|copy| self.located.contains_key(*copy));
        let twins = twins.iter().map(|_| Twin::Mac).collect();
        (twins, strays, is_certain)
    }

    /// Whether `old`, which has this name in this folder, is any copy of the queue. `None`
    /// if nobody can tell.
    fn find(&self, folder: &MacFolder, name: &str, old: &Replaceable) -> Option<bool> {
        let here = folder.identity().ok()?;
        let mut is_certain = true;
        let number = Some(old.identity().1);
        for copy in self.copies.candidates(&self.guard.into, name, number) {
            match self.is_copy(copy, folder, here, name, old) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => is_certain = false,
            }
        }
        is_certain.then_some(false)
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
    pub(crate) fn add(&mut self, folders: &[String], name: &str, numbers: Numbers) {
        let copy = MacCopy {
            into: Arc::clone(&self.guard.into),
            folders: folders.to_vec(),
            name: name.into(),
            numbers,
        };
        self.copies.add(copy);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// The user has said "Replace" about the file `name`. An earlier copy is known.
    fn verdict(folder: &Path, copy: MacCopy, name: &str) -> (Verdict, Findings) {
        let ledger = Ledger::default();
        ledger.add_on_mac(copy);
        let here = MacFolder::open(folder).unwrap();
        let old = here.replaceable(name).unwrap().unwrap();
        let asked = Asked::on_mac(&old, Vec::new());
        let answer = Answer::from([("original".into(), asked)]);
        let locate = |copy: &MacCopy| {
            let folder = MacFolder::open(&copy.into).ok()?;
            let file = folder.replaceable(&copy.name).ok()?;
            Some(Located {
                folder: folder.identity().ok()?,
                file: file.map(|file| file.identity()),
                looks_the_same: file.is_some_and(|file| copy.numbers.look_like(&file)),
            })
        };
        let guard = Guard::new(
            &ledger,
            &answer,
            folder.into(),
            StorageKey::default(),
            &locate,
        );
        let verdict = guard.verdict_on_mac(&here, name, "original", &old);
        (verdict, guard.into_findings())
    }

    fn copy(folder: &Path, name: &str) -> MacCopy {
        let here = MacFolder::open(folder).unwrap();
        let file = here.replaceable(name).unwrap().unwrap();
        MacCopy {
            into: folder.into(),
            folders: Vec::new(),
            name: name.into(),
            numbers: Numbers::new(here.identity().unwrap(), &file),
        }
    }

    #[test]
    fn a_name_that_can_not_be_compared_is_not_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        fs::write(path.join("a.jpg"), "copy").unwrap();
        let copy = copy(path, "a.jpg");
        // Somebody has saved the copy anew, and nobody may open it now.
        fs::remove_file(path.join("a.jpg")).unwrap();
        fs::write(path.join("A.jpg"), "edited").unwrap();
        let forbid = fs::Permissions::from_mode(0o000);
        fs::set_permissions(path.join("A.jpg"), forbid).unwrap();
        let (verdict, findings) = verdict(path, copy, "A.jpg");
        assert_eq!(verdict, Verdict::Missing);
        assert_eq!(findings.missing, HashSet::from(["original".into()]));
        assert_eq!(findings.files.len(), 1);
    }

    #[test]
    fn a_copy_with_another_name_in_another_folder_is_not_replaced() {
        let [first, second] = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let [a, b] = [&first, &second].map(|folder| folder.path().join("a.jpg"));
        fs::write(&a, "copy").unwrap();
        let copy = copy(first.path(), "a.jpg");
        fs::hard_link(&a, &b).unwrap();
        let (verdict, _) = verdict(second.path(), copy, "a.jpg");
        assert_eq!(verdict, Verdict::Keep);
    }

    #[test]
    fn one_file_does_not_stand_for_two_copies() {
        let folder = tempfile::tempdir().unwrap();
        let here = MacFolder::open(folder.path()).unwrap();
        let make = |name: &str| {
            fs::write(folder.path().join(name), "copy").unwrap();
            copy(folder.path(), name)
        };
        let count = |copies: [MacCopy; 2]| {
            let located = copies.iter().map(|copy| {
                let file = here.replaceable(&copy.name).unwrap().unwrap();
                let now = Located {
                    folder: copy.numbers.folder,
                    file: Some(file.identity()),
                    looks_the_same: copy.numbers.look_like(&file),
                };
                (copy, Some(now))
            });
            strays(located).len()
        };
        assert_eq!(count(["a.jpg", "b.jpg"].map(make)), 0);
        // The first copy was moved away, and the second got its name and number.
        assert_eq!(count(["a.jpg", "a.jpg"].map(make)), 1);
    }
}
