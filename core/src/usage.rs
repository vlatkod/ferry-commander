// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finds out what fills a storage: the sizes by type of file, and the largest files.
//!
//! A thread of its own reads one folder after another, without opening any file. It reads
//! nothing while something is copied, and between two pages it lets others go first. What it
//! finds stays in memory and is never saved.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::poll_fn;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

use crate::import::{ImportKind, media_kind};
use crate::transport::ObjectId;
use crate::{DateTime, DevicePath, Entry, EntryKind, Error, Session, Storage, StorageId};

#[cfg(test)]
mod tests;
mod worker;

const MUSIC: &[&str] = &[
    "3ga", "aac", "aif", "aiff", "amr", "ape", "flac", "m4a", "m4b", "m4p", "mid", "midi", "mka",
    "mp3", "oga", "ogg", "opus", "wav", "wma",
];

const DOCUMENTS: &[&str] = &[
    "azw3", "csv", "doc", "docm", "docx", "epub", "fb2", "htm", "html", "key", "log", "md", "mobi",
    "numbers", "odp", "ods", "odt", "pages", "pdf", "ppt", "pptm", "pptx", "rtf", "tex", "txt",
    "vcf", "xls", "xlsm", "xlsx", "xml",
];

const ARCHIVES: &[&str] = &[
    "7z", "aab", "apk", "apkm", "apks", "bz2", "cab", "deb", "dmg", "exe", "gz", "img", "iso",
    "jar", "msi", "obb", "pkg", "rar", "rpm", "tar", "tgz", "xapk", "xz", "zip", "zst",
];

/// What a phone says over USB about a file with 4 GB or more, if it can't say how much.
const UNKNOWN_SIZE: u64 = u32::MAX as u64;

/// What a file is, as far as its name says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileType {
    /// A photo or another picture.
    Photo,
    /// A video.
    Video,
    /// Music, or another recording.
    Music,
    /// Something to read.
    Document,
    /// An archive or an installer.
    Archive,
    /// Anything else.
    Other,
}

impl FileType {
    /// All of them, in the order in which they are shown.
    pub const ALL: [Self; 6] = [
        Self::Photo,
        Self::Video,
        Self::Music,
        Self::Document,
        Self::Archive,
        Self::Other,
    ];

    /// The type of a file with this name.
    #[must_use]
    pub fn of(name: &str) -> Self {
        match media_kind(name) {
            Some(ImportKind::Video) => return Self::Video,
            Some(_) => return Self::Photo,
            None => {}
        }
        let extension = match name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => extension.to_ascii_lowercase(),
            _ => return Self::Other,
        };
        let is_in = |list: &[&str]| list.contains(&&*extension);
        if is_in(MUSIC) {
            Self::Music
        } else if is_in(DOCUMENTS) {
            Self::Document
        } else if is_in(ARCHIVES) {
            Self::Archive
        } else {
            Self::Other
        }
    }
}

/// How many files there are, and their size together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Amount {
    /// The number of files.
    pub count: u64,
    /// Their size in bytes.
    pub size: u64,
}

impl Amount {
    // The sizes come from the device, so together they can be more than fits.
    fn add(&mut self, size: u64) {
        self.count += 1;
        self.size = self.size.saturating_add(size);
    }

    fn remove(&mut self, size: u64) {
        self.count -= 1;
        self.size = self.size.saturating_sub(size);
    }
}

/// How far the reading is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageState {
    /// It goes on.
    Reading,
    /// It goes on by itself as soon as nothing is copied or played any more.
    GivesWay,
    /// It goes on after [`StorageUsage::read`].
    Paused,
    /// Everything was read, except [`UsageSnapshot::unreadable`].
    Complete,
    /// The device can't be used, or not over this connection any more. What was read is kept, and
    /// [`StorageUsage::read`] goes on. [`Error::NotFound`] says that the storage is gone, for
    /// example because a card was taken out. After [`Error::Disconnected`], it needs a new session.
    /// If a better connection is about to replace this one, that takes a moment, so wait until the
    /// device says that it was connected again.
    Failed(Error),
}

/// What was found so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSnapshot {
    /// Different for each snapshot.
    pub revision: u64,
    /// How far the reading is.
    pub state: UsageState,
    /// The files of each type, in the order of [`FileType::ALL`].
    pub types: [(FileType, Amount); 6],
    /// Files and folders that the device couldn't describe or read, and files that have 4 GB or
    /// more without the device saying how much. Folders that belong to other apps don't count.
    pub unreadable: usize,
}

impl UsageSnapshot {
    /// The size of all files together.
    #[must_use]
    pub fn size(&self) -> u64 {
        let sizes = self.types.iter().map(|(_, amount)| amount.size);
        sizes.fold(0, u64::saturating_add)
    }

    /// The used space that is in none of the files. Once everything was read, these are apps and
    /// the system, and until then also what comes next. If the phone shares only photos,
    /// it is everything else.
    ///
    /// Read the storages again after something was deleted. During the reading,
    /// [`DeviceManager`](crate::DeviceManager) reports the free space from before.
    #[must_use]
    pub fn rest(&self, storage: &Storage) -> u64 {
        let used = storage.capacity.saturating_sub(storage.free);
        used.saturating_sub(self.size())
    }
}

/// Folders that many files end up in without anybody thinking about them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UsagePlace {
    /// The folder for downloads.
    Downloads,
    /// The folders for pictures of the screen.
    Screenshots,
}

/// Which files to show. The default is all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageFilter {
    /// Only this type.
    pub file_type: Option<FileType>,
    /// Only files with at least so many bytes.
    pub at_least: u64,
    /// Only files that weren't changed since then, in the phone's local time. Files without a
    /// believable date are left out.
    pub unchanged_since: Option<DateTime>,
    /// Only files in this place, and in the folders in it.
    pub place: Option<UsagePlace>,
    /// Only files with this text in their name, in upper or lower case. Empty for all.
    pub name: String,
}

/// One file that takes up space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageFile {
    /// Where it is.
    pub path: DevicePath,
    /// Its size in bytes.
    pub size: u64,
    /// When it was last changed, if the device says so.
    pub modified: Option<DateTime>,
    /// What it is.
    pub file_type: FileType,
}

/// The files that fit a filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageFiles {
    /// The largest ones, and the largest one first.
    pub files: Vec<UsageFile>,
    /// All of them, also those that aren't in the list.
    pub all: Amount,
}

/// Finds out what fills one storage.
///
/// Dropping it ends the reading. Nothing here blocks.
pub struct StorageUsage(Arc<Shared>);

impl StorageUsage {
    /// Nothing is read before [`read`](Self::read).
    #[must_use]
    pub fn new(storage: StorageId) -> Self {
        Self(Arc::new(Shared {
            storage,
            state: Mutex::new(State {
                revision: 1,
                progress: UsageState::Paused,
                session: None,
                run: 0,
                waiting: vec![Waiting::top()],
                gone: HashSet::new(),
                current: None,
                folders: Vec::new(),
                files: HashMap::new(),
                types: FileType::ALL.map(|file_type| (file_type, Amount::default())),
                unreadable: 0,
                readers: Vec::new(),
                workers: 0,
            }),
            wake: Condvar::new(),
        }))
    }

    /// Begins to read, or goes on. After the device was connected again, pass its new session.
    /// The storage must still have the same ID. Does nothing if everything was read, or while it
    /// is being read with this session.
    pub fn read(&self, session: &Arc<Session>) {
        worker::start(&self.0, session);
    }

    /// Stops for now. What was found is kept. Only the folder that is just being read has to be
    /// read again.
    pub fn pause(&self) {
        self.0.change(|state| {
            if !state.is_running() {
                return None;
            }
            state.put_back();
            state.progress = UsageState::Paused;
            state.session = None;
            Some(())
        });
    }

    /// Whether the last request has ended after a [`pause`](Self::pause). Only then nothing uses
    /// the session any more.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.0.state().workers == 0
    }

    /// What was found so far.
    #[must_use]
    pub fn snapshot(&self) -> UsageSnapshot {
        self.0.state().snapshot()
    }

    /// Returns a snapshot as soon as its revision isn't `after`. So 0 returns it at once, and the
    /// revision of the last snapshot waits for the next change. Changes that happen between two
    /// calls are combined, and dropping the future is safe.
    pub async fn next(&self, after: u64) -> UsageSnapshot {
        poll_fn(|context| {
            let mut state = self.0.state();
            if state.revision != after {
                return Poll::Ready(state.snapshot());
            }
            let waker = context.waker();
            if !state.readers.iter().any(|known| known.will_wake(waker)) {
                state.readers.push(waker.clone());
            }
            Poll::Pending
        })
        .await
    }

    /// The files that fit, as far as they were read. The list has at most `most` files.
    #[must_use]
    pub fn files(&self, filter: &UsageFilter, most: usize) -> UsageFiles {
        self.0.state().files(filter, most)
    }

    /// These were deleted or moved away on the device. Removes them, with everything in them.
    pub fn forget(&self, paths: &[DevicePath]) {
        if !paths.is_empty() {
            self.0.change(|state| {
                state.forget(paths);
                Some(())
            });
        }
    }
}

impl Drop for StorageUsage {
    fn drop(&mut self) {
        self.pause();
    }
}

impl fmt::Debug for StorageUsage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StorageUsage")
    }
}

struct Shared {
    storage: StorageId,
    state: Mutex<State>,
    /// After every change.
    wake: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None` says that nothing was changed, so nobody has to know.
    fn change<T>(&self, change: impl FnOnce(&mut State) -> Option<T>) -> Option<T> {
        let (result, readers) = {
            let mut state = self.state();
            let result = change(&mut state)?;
            state.revision += 1;
            (result, std::mem::take(&mut state.readers))
        };
        self.wake.notify_all();
        readers.into_iter().for_each(Waker::wake);
        Some(result)
    }
}

struct State {
    revision: u64,
    progress: UsageState,
    /// The one that is read with.
    session: Option<Arc<Session>>,
    /// Counts the threads. Only the newest one may change anything.
    run: u64,
    /// The next folder is the last one.
    waiting: Vec<Waiting>,
    /// The folder that is being read, with its number.
    current: Option<(usize, Waiting)>,
    /// What was deleted in the folder that is being read. The device may have listed it before.
    gone: HashSet<DevicePath>,
    /// All that were begun.
    folders: Vec<ReadFolder>,
    /// By the number of their folder.
    files: HashMap<usize, Vec<Found>>,
    types: [(FileType, Amount); 6],
    unreadable: usize,
    readers: Vec<Waker>,
    /// The threads that haven't ended yet, also those that were replaced.
    workers: usize,
}

/// The folders in a folder, by name.
struct Subfolders<'a> {
    path: &'a DevicePath,
    object: Option<ObjectId>,
    visit: u64,
    folders: &'a HashMap<String, Vec<ObjectId>>,
    /// Everything in it could be read.
    is_complete: bool,
}

/// A folder that wasn't read yet.
#[derive(Clone)]
struct Waiting {
    path: DevicePath,
    /// `None` for the top.
    object: Option<ObjectId>,
    /// The number of the folder that it is in.
    parent: Option<ObjectId>,
    /// The [`Session::visit`] that both numbers are from. In another one, they can belong to
    /// other folders.
    visit: u64,
    /// It wasn't read completely, or its number wasn't right any more. This is the last try.
    is_retry: bool,
}

impl Waiting {
    fn top() -> Self {
        Self {
            path: DevicePath::top(),
            object: None,
            parent: None,
            visit: 0,
            is_retry: false,
        }
    }
}

struct ReadFolder {
    path: DevicePath,
    is_download: bool,
    is_screenshot: bool,
    /// What wasn't readable in it, so that it doesn't count twice.
    unreadable: usize,
}

struct Found {
    name: Box<str>,
    /// Its name can be in a path. Otherwise it is counted but can't be shown.
    has_path: bool,
    size: u64,
    modified: Option<DateTime>,
    file_type: FileType,
}

impl State {
    fn snapshot(&self) -> UsageSnapshot {
        UsageSnapshot {
            revision: self.revision,
            state: self.progress.clone(),
            types: self.types,
            unreadable: self.unreadable,
        }
    }

    fn is_running(&self) -> bool {
        matches!(self.progress, UsageState::Reading | UsageState::GivesWay)
    }

    /// Takes the next folder, or returns `None` if there are no more.
    fn next_folder(&mut self) -> Option<Waiting> {
        let next = self.waiting.pop()?;
        let is = |name: &str, wanted: &[&str]| wanted.iter().any(|w| name.eq_ignore_ascii_case(w));
        let first = next.path.components().next().unwrap_or_default();
        let is_screenshots = |name| is(name, &["Screenshots", "Screenshot"]);
        self.folders.push(ReadFolder {
            is_download: is(first, &["Download", "Downloads"]),
            is_screenshot: next.path.components().any(is_screenshots),
            path: next.path.clone(),
            unreadable: 0,
        });
        self.gone.clear();
        self.current = Some((self.folders.len() - 1, next.clone()));
        Some(next)
    }

    /// Adds what is in the folder that is being read.
    fn add(&mut self, page: Vec<(ObjectId, Entry)>) {
        let Some((number, folder)) = &self.current else {
            return;
        };
        let (number, path) = (*number, folder.path.clone());
        let (parent, visit) = (folder.object, folder.visit);
        let files = self.files.entry(number).or_default();
        let mut folders = Vec::new();
        let mut unreadable = 0;
        for (object, entry) in page {
            let place = path.child(&entry.name).ok();
            if place
                .as_ref()
                .is_some_and(|place| self.gone.contains(place))
            {
                continue;
            }
            let size = match entry.kind {
                EntryKind::Folder => {
                    match place {
                        Some(path) => folders.push(Waiting {
                            path,
                            object: Some(object),
                            parent,
                            visit,
                            is_retry: false,
                        }),
                        None => unreadable += 1,
                    }
                    continue;
                }
                EntryKind::File { size } => size,
            };
            unreadable += usize::from(size == UNKNOWN_SIZE);
            let file_type = FileType::of(&entry.name);
            amount(&mut self.types, file_type).add(size);
            files.push(Found {
                name: entry.name.into(),
                has_path: place.is_some(),
                size,
                modified: entry.modified,
                file_type,
            });
        }
        if path.components().next().is_none() {
            // The last one is read first. This one holds little that can be read.
            let is_android = |folder: &Waiting| {
                let name = folder.path.components().next();
                name.is_some_and(|name| name.eq_ignore_ascii_case("Android"))
            };
            folders.sort_by_key(|folder| !is_android(folder));
        }
        self.waiting.append(&mut folders);
        if unreadable > 0 {
            self.miss(unreadable);
        }
    }

    /// Something in the folder that is being read can't be read.
    fn miss(&mut self, count: usize) {
        if let Some((number, _)) = &self.current {
            self.folders[*number].unreadable += count;
            self.unreadable += count;
        }
    }

    /// The folder that is being read has to be read again, now or later.
    fn put_back(&mut self) {
        if let Some((number, folder)) = self.current.take() {
            self.clear(number);
            // What is in it is found again. Another one can have the same name.
            self.waiting.retain(|other| {
                let is_other = other.path == folder.path && other.object != folder.object;
                is_other || !is_in(&other.path, &folder.path)
            });
            self.waiting.push(folder);
        }
    }

    /// The folder that was put back gets only one more try.
    fn note_retry(&mut self, path: &DevicePath) {
        if let Some(next) = self.waiting.last_mut().filter(|next| next.path == *path) {
            next.is_retry = true;
        }
    }

    /// Leaves out the folder that was put back if nobody knows its number in this session.
    fn skip_unknown(&mut self, path: &DevicePath, visit: u64) {
        let next = self.waiting.last();
        if next.is_some_and(|next| next.path == *path && next.visit != visit) {
            self.next_folder();
            self.miss(1);
            self.current = None;
        }
    }

    /// Gives those that wait the numbers that they have now. What isn't there any more doesn't
    /// have to be read.
    fn renumber(&mut self, now: &Subfolders<'_>) {
        // If several have the same name, they still wait in the order in which they were listed.
        let mut used: HashMap<String, usize> = HashMap::new();
        self.waiting.retain_mut(|folder| {
            let Some((place, name)) = folder.path.split() else {
                return true;
            };
            if place != *now.path {
                return true;
            }
            let used = used.entry(name.to_owned()).or_default();
            let object = now.folders.get(name).and_then(|all| all.get(*used));
            *used += 1;
            let Some(object) = object else {
                // It may only be hidden.
                return !now.is_complete;
            };
            folder.object = Some(*object);
            folder.parent = now.object;
            folder.visit = now.visit;
            true
        });
    }

    fn clear(&mut self, number: usize) {
        for file in self.files.remove(&number).into_iter().flatten() {
            amount(&mut self.types, file.file_type).remove(file.size);
        }
        self.unreadable -= std::mem::take(&mut self.folders[number].unreadable);
    }

    fn forget(&mut self, paths: &[DevicePath]) {
        let gone: HashSet<_> = paths.iter().collect();
        let is_gone = |path: &DevicePath| {
            let mut place = Some(path.clone());
            while let Some(path) = place {
                if gone.contains(&path) {
                    return true;
                }
                place = path.split().map(|(parent, _)| parent);
            }
            false
        };
        let current = self.current.as_ref();
        if let Some(number) = current.and_then(|(n, folder)| is_gone(&folder.path).then_some(*n)) {
            self.clear(number);
            self.current = None;
        }
        self.gone.extend(paths.iter().cloned());
        self.waiting.retain(|folder| !is_gone(&folder.path));
        let mut files: HashMap<DevicePath, HashSet<&str>> = HashMap::new();
        for (parent, name) in paths.iter().filter_map(DevicePath::split) {
            files.entry(parent).or_default().insert(name);
        }
        for number in 0..self.folders.len() {
            let is_gone = is_gone(&self.folders[number].path);
            if let Some(names) = files.get(&self.folders[number].path)
                && let Some(found) = self.files.get_mut(&number)
            {
                for file in found.extract_if(.., |file| names.contains(&*file.name)) {
                    amount(&mut self.types, file.file_type).remove(file.size);
                    if file.size == UNKNOWN_SIZE {
                        self.folders[number].unreadable -= 1;
                        self.unreadable -= 1;
                    }
                }
            }
            if is_gone && self.files.contains_key(&number) {
                self.clear(number);
            }
        }
    }

    fn files(&self, filter: &UsageFilter, most: usize) -> UsageFiles {
        let mut all = Amount::default();
        let mut found = Vec::new();
        let filter = &UsageFilter {
            name: filter.name.to_lowercase(),
            ..filter.clone()
        };
        for (number, files) in &self.files {
            let folder = &self.folders[*number];
            let is_there = match filter.place {
                None => true,
                Some(UsagePlace::Downloads) => folder.is_download,
                Some(UsagePlace::Screenshots) => folder.is_screenshot,
            };
            if !is_there {
                continue;
            }
            for file in files.iter().filter(|file| file.fits(filter)) {
                all.add(file.size);
                if file.has_path {
                    found.push((Reverse(file.size), &folder.path, file));
                }
            }
        }
        let order = |a: &Listed<'_>, b: &Listed<'_>| {
            let by_place = || a.1.components().cmp(b.1.components());
            let by_name = || by_place().then_with(|| a.2.name.cmp(&b.2.name));
            a.0.cmp(&b.0).then_with(by_name)
        };
        // There can be hundreds of thousands, and only some are shown.
        if most < found.len() {
            found.select_nth_unstable_by(most, order);
            found.truncate(most);
        }
        found.sort_unstable_by(order);
        let files = found.into_iter().filter_map(|(_, folder, file)| {
            Some(UsageFile {
                path: folder.child(&file.name).ok()?,
                size: file.size,
                modified: file.modified,
                file_type: file.file_type,
            })
        });
        UsageFiles {
            files: files.collect(),
            all,
        }
    }
}

type Listed<'a> = (Reverse<u64>, &'a DevicePath, &'a Found);

impl Found {
    /// The name in the filter has to be in lower case.
    fn fits(&self, filter: &UsageFilter) -> bool {
        let is_old = |since: DateTime| {
            // Clocks that were never set begin in 1970 or 1980.
            let date = self.modified.filter(|date| date.year > 1980);
            date.is_some_and(|date| date < since)
        };
        self.size >= filter.at_least
            && filter
                .file_type
                .is_none_or(|wanted| wanted == self.file_type)
            && filter.unchanged_since.is_none_or(is_old)
            && (filter.name.is_empty() || self.name.to_lowercase().contains(&filter.name))
    }
}

fn amount(types: &mut [(FileType, Amount); 6], wanted: FileType) -> &mut Amount {
    // In the order of `ALL`, which is the order of the type itself.
    &mut types[wanted as usize].1
}

/// Whether something is a folder, or somewhere below it.
fn is_in(path: &DevicePath, folder: &DevicePath) -> bool {
    let mut names = path.components();
    folder.components().all(|name| names.next() == Some(name))
}
