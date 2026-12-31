// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files of the phone, for the app's own screens.
//!
//! Every call waits for the storage, so none of them belongs on the thread that draws.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ferry_core::{
    DateTime, DevicePath, Entry, EntryKind, Error, Listing, LocalStorage, PhoneFiles, StorageId,
};
use futures_executor::block_on;
use jiff::civil;
use jiff::tz::{Offset, TimeZone};
use unicode_normalization::UnicodeNormalization;

/// Why something in the files didn't work. The app has its own words for each.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum FileProblem {
    /// The folder, or its storage, isn't there any more.
    #[error("not found")]
    Gone,
    /// Android doesn't let the app in.
    #[error("access denied")]
    Denied,
    /// It changed in the meantime. Trying again helps.
    #[error("changed in the meantime")]
    Changed,
    /// The storage has a problem.
    #[error("the storage has a problem")]
    Storage,
}

impl From<Error> for FileProblem {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound
            | Error::NotAFolder
            | Error::InvalidPath
            | Error::Disconnected
            | Error::Away
            | Error::Reconnecting
            | Error::NotPaired
            | Error::NetworkBlocked => Self::Gone,
            Error::AccessDenied
            | Error::NotShared
            | Error::NotAllowed
            | Error::NotReady
            | Error::InUse => Self::Denied,
            Error::Changed => Self::Changed,
            Error::Discovery { .. } | Error::DuplicateName | Error::Device { .. } => Self::Storage,
        }
    }
}

/// A storage, as Android describes it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StoragePlace {
    /// From [`storage_id`].
    pub id: u64,
    /// What Android calls it.
    pub name: String,
    /// Whether it can be taken out.
    pub removable: bool,
    /// Its top folder.
    pub path: String,
}

impl From<StoragePlace> for LocalStorage {
    fn from(storage: StoragePlace) -> Self {
        Self {
            id: storage.id,
            name: storage.name,
            removable: storage.removable,
            path: storage.path.into(),
        }
    }
}

/// The number for a storage, which is the same whenever the app starts.
#[uniffi::export]
#[must_use]
#[allow(
    clippy::needless_pass_by_value,
    reason = "UniFFI hands over values of its own"
)]
pub fn storage_id(is_internal: bool, uuid: Option<String>, path: String) -> u64 {
    LocalStorage::id_of(is_internal, uuid.as_deref(), &path)
}

/// How full a storage is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct StorageSpace {
    /// The number of the storage.
    pub id: u64,
    /// All bytes.
    pub capacity: u64,
    /// Bytes that are free.
    pub free: u64,
}

/// A file or a folder.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileItem {
    /// Its name.
    pub name: String,
    /// The bytes of a file. Nothing for a folder.
    pub size: Option<u64>,
    /// When it was changed, in seconds since 1970.
    pub modified: Option<i64>,
}

/// Something that was found.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoundItem {
    /// The path of the folder that it is in.
    pub folder: String,
    /// What it is.
    pub item: FileItem,
}

/// The files on the storages of this phone. Make a new one when a card is put in or taken out.
#[derive(uniffi::Object)]
pub struct Files {
    storages: Vec<LocalStorage>,
    phone: PhoneFiles,
    counting: Mutex<Counting>,
}

/// Counts the items of folders. It knows the folders above, which would otherwise be read again
/// for every single one, and forgets them from time to time, because it remembers every name.
#[derive(Default)]
struct Counting {
    phone: Option<Arc<PhoneFiles>>,
    items: Arc<AtomicUsize>,
}

/// So many names are remembered at most, and those of one more folder.
const MOST_COUNTED: usize = 50_000;

#[uniffi::export]
impl Files {
    /// Leaves out storages that aren't there.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(storages: Vec<StoragePlace>) -> Self {
        let storages: Vec<_> = storages.into_iter().map(LocalStorage::from).collect();
        Self {
            phone: PhoneFiles::new(storages.clone()),
            storages,
            counting: Mutex::default(),
        }
    }

    /// The storages that are there now.
    ///
    /// # Errors
    ///
    /// Returns [`FileProblem::Denied`] if the app may not use any.
    pub fn spaces(&self) -> Result<Vec<StorageSpace>, FileProblem> {
        let storages = block_on(self.phone.session().storages())?;
        let space = |storage: ferry_core::Storage| {
            let place = self
                .storages
                .iter()
                .find(|one| one.storage_id() == storage.id)?;
            Some(StorageSpace {
                id: place.id,
                capacity: storage.capacity,
                free: storage.free,
            })
        };
        Ok(storages.into_iter().filter_map(space).collect())
    }

    /// Starts to read a folder. `path` starts with `/`, which alone is the top. With `with_hidden`,
    /// names that start with a dot are there too.
    ///
    /// # Errors
    ///
    /// Returns an error if the folder can't be opened.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn open(
        &self,
        storage: u64,
        path: String,
        with_hidden: bool,
    ) -> Result<FolderReader, FileProblem> {
        let listing = open(
            &self.phone,
            self.storage(storage)?,
            &DevicePath::new(&path)?,
        )?;
        Ok(FolderReader {
            listing: Mutex::new(listing),
            with_hidden,
        })
    }

    /// Starts to count the items of a folder.
    ///
    /// # Errors
    ///
    /// Returns an error if the folder can't be opened.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn count(
        &self,
        storage: u64,
        path: String,
        with_hidden: bool,
    ) -> Result<FolderCount, FileProblem> {
        let (phone, remembered) = {
            let mut counting = lock(&self.counting);
            if counting.items.load(Ordering::Relaxed) > MOST_COUNTED {
                *counting = Counting::default();
            }
            let phone = counting.phone.get_or_insert_with(|| Arc::new(self.aside()));
            (Arc::clone(phone), Arc::clone(&counting.items))
        };
        let listing = open(&phone, self.storage(storage)?, &DevicePath::new(&path)?)?;
        Ok(FolderCount {
            listing: Mutex::new(listing),
            items: AtomicUsize::new(0),
            remembered,
            with_hidden,
        })
    }

    /// Looks for names that contain `text`, in a folder and everything below it.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such storage, or `path` isn't a path.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn search(
        &self,
        storage: u64,
        path: String,
        text: String,
        with_hidden: bool,
    ) -> Result<FileSearch, FileProblem> {
        Ok(FileSearch(Mutex::new(Search {
            phone: self.aside(),
            storage: self.storage(storage)?,
            wanted: comparable(&text),
            folders: VecDeque::from([DevicePath::new(&path)?]),
            open: None,
            with_hidden,
        })))
    }
}

impl Files {
    pub(crate) fn storage(&self, id: u64) -> Result<StorageId, FileProblem> {
        let place = self.storages.iter().find(|storage| storage.id == id);
        place.map(LocalStorage::storage_id).ok_or(FileProblem::Gone)
    }

    /// Another view of the same files. A session remembers the names of all folders that it has
    /// read, which is too much for a whole storage.
    pub(crate) fn aside(&self) -> PhoneFiles {
        PhoneFiles::new(self.storages.clone())
    }
}

fn open(phone: &PhoneFiles, storage: StorageId, path: &DevicePath) -> Result<Listing, Error> {
    block_on(phone.session().list(storage, path))
}

/// Reads a folder page by page, in no order.
#[derive(uniffi::Object)]
pub struct FolderReader {
    listing: Mutex<Listing>,
    with_hidden: bool,
}

#[uniffi::export]
impl FolderReader {
    /// The next items. A page can be empty. Nothing at the end of the folder.
    ///
    /// # Errors
    ///
    /// Returns an error if the folder can't be read any further. What came before is incomplete.
    pub fn next(&self) -> Result<Option<Vec<FileItem>>, FileProblem> {
        let page = block_on(lock(&self.listing).next_page())?;
        let is_shown = |entry: &Entry| is_shown(entry, self.with_hidden);
        Ok(page.map(|page| page.into_iter().filter(is_shown).map(item).collect()))
    }

    /// How many items can't be shown, because the storage or their names are damaged.
    pub fn unreadable(&self) -> u64 {
        lock(&self.listing).unreadable() as u64
    }
}

/// Counts the items of a folder. To end it early, don't ask for more.
#[derive(uniffi::Object)]
pub struct FolderCount {
    listing: Mutex<Listing>,
    items: AtomicUsize,
    remembered: Arc<AtomicUsize>,
    with_hidden: bool,
}

#[uniffi::export]
impl FolderCount {
    /// Counts some more. Returns whether there can be more after that.
    ///
    /// # Errors
    ///
    /// Returns an error if the folder can't be read to its end.
    pub fn next(&self) -> Result<bool, FileProblem> {
        let mut listing = lock(&self.listing);
        let Some(page) = block_on(listing.next_page())? else {
            return Ok(false);
        };
        self.remembered.fetch_add(page.len(), Ordering::Relaxed);
        let shown = page.iter();
        let shown = shown
            .filter(|entry| is_shown(entry, self.with_hidden))
            .count();
        self.items.fetch_add(shown, Ordering::Relaxed);
        Ok(true)
    }

    /// How many there were until now, also those that can't be shown.
    pub fn items(&self) -> u64 {
        let unreadable = lock(&self.listing).unreadable();
        (self.items.load(Ordering::Relaxed) + unreadable) as u64
    }
}

/// A search that is going on. To end it, don't ask for more.
#[derive(uniffi::Object)]
pub struct FileSearch(Mutex<Search>);

/// After this time a search says what it has, so that it can be ended.
const TURN: Duration = Duration::from_millis(100);

#[uniffi::export]
impl FileSearch {
    /// What was found since the last call, which can be nothing yet. Nothing at all at the end.
    /// Folders that are near come first. Those that can't be read are left out.
    pub fn next(&self) -> Option<Vec<FoundItem>> {
        lock(&self.0).next(Instant::now() + TURN)
    }
}

struct Search {
    phone: PhoneFiles,
    storage: StorageId,
    wanted: String,
    /// Those that weren't opened yet.
    folders: VecDeque<DevicePath>,
    open: Option<(DevicePath, Listing)>,
    with_hidden: bool,
}

impl Search {
    fn next(&mut self, end: Instant) -> Option<Vec<FoundItem>> {
        let mut found = Vec::new();
        loop {
            let Some((path, mut listing)) = self.open.take() else {
                let Some(path) = self.folders.pop_front() else {
                    return (!found.is_empty()).then_some(found);
                };
                if let Ok(listing) = open(&self.phone, self.storage, &path) {
                    self.open = Some((path, listing));
                }
                continue;
            };
            if let Ok(Some(page)) = block_on(listing.next_page()) {
                let is_shown = |entry: &Entry| is_shown(entry, self.with_hidden);
                for entry in page.into_iter().filter(is_shown) {
                    if entry.kind == EntryKind::Folder
                        && let Ok(folder) = path.child(&entry.name)
                    {
                        self.folders.push_back(folder);
                    }
                    if comparable(&entry.name).contains(&self.wanted) {
                        found.push(FoundItem {
                            folder: path.to_string(),
                            item: item(entry),
                        });
                    }
                }
                self.open = Some((path, listing));
            }
            if Instant::now() >= end {
                return Some(found);
            }
        }
    }
}

/// Names that look the same are the same here, whatever they are made of.
fn comparable(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).nfc().collect()
}

/// Names with a dot are meant for apps, and so are the unfinished copies of this one.
fn is_shown(entry: &Entry, with_hidden: bool) -> bool {
    with_hidden || !entry.name.starts_with('.')
}

fn item(entry: Entry) -> FileItem {
    FileItem {
        size: match entry.kind {
            EntryKind::File { size } => Some(size),
            EntryKind::Folder => None,
        },
        modified: entry.modified.and_then(seconds),
        name: entry.name,
    }
}

fn seconds(date: DateTime) -> Option<i64> {
    let part = |number: u8| i8::try_from(number).ok();
    let time = civil::DateTime::new(
        i16::try_from(date.year).ok()?,
        part(date.month)?,
        part(date.day)?,
        part(date.hour)?,
        part(date.minute)?,
        part(date.second)?,
        0,
    );
    let zone = match date.utc_offset_minutes {
        Some(minutes) => Offset::from_seconds(i32::from(minutes) * 60)
            .ok()?
            .to_time_zone(),
        None => TimeZone::system(),
    };
    let time = zone.to_timestamp(time.ok()?).ok()?;
    Some(time.as_second())
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    fn files(folder: &Path) -> Files {
        Files::new(vec![StoragePlace {
            id: 1,
            name: "Internal".into(),
            removable: false,
            path: folder.to_str().unwrap().into(),
        }])
    }

    fn all(reader: &FolderReader) -> Vec<FileItem> {
        let mut items = Vec::new();
        while let Some(page) = reader.next().unwrap() {
            items.extend(page);
        }
        items.sort_by(|a, b| a.name.cmp(&b.name));
        items
    }

    fn count(files: &Files, path: &str) -> u64 {
        let count = files.count(1, path.into(), false).unwrap();
        while count.next().unwrap() {}
        count.items()
    }

    /// Reading the folder above for every single one would take minutes on a card.
    #[test]
    fn counting_many_folders_reads_the_one_above_once() {
        let folder = tempfile::tempdir().unwrap();
        for number in 0..3_000 {
            fs::write(folder.path().join(format!("file {number}")), "").unwrap();
        }
        for number in 0..60 {
            fs::create_dir(folder.path().join(format!("{number}"))).unwrap();
        }
        let files = files(folder.path());
        let start = Instant::now();
        assert_eq!(count(&files, "/0"), 0);
        let first = start.elapsed();
        let start = Instant::now();
        for number in 1..60 {
            assert_eq!(count(&files, &format!("/{number}")), 0);
        }
        assert!(start.elapsed() < first * 10);
        // Nor does it remember everything for ever.
        lock(&files.counting)
            .items
            .store(MOST_COUNTED + 1, Ordering::Relaxed);
        assert_eq!(count(&files, "/1"), 0);
        assert!(lock(&files.counting).items.load(Ordering::Relaxed) <= MOST_COUNTED);
    }

    fn found(search: &FileSearch) -> Vec<String> {
        let mut all = Vec::new();
        while let Some(found) = search.next() {
            let path = |one: FoundItem| format!("{} {}", one.folder, one.item.name);
            all.extend(found.into_iter().map(path));
        }
        all.sort();
        all
    }

    #[test]
    fn a_folder_is_read_without_hidden_items() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("DCIM")).unwrap();
        fs::write(folder.path().join("a.txt"), "four").unwrap();
        fs::write(folder.path().join(".nomedia"), "").unwrap();
        let time = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_001);
        let file = fs::File::options()
            .write(true)
            .open(folder.path().join("a.txt"))
            .unwrap();
        file.set_modified(time).unwrap();
        let files = files(folder.path());
        let reader = files.open(1, "/".into(), false).unwrap();
        let items = all(&reader);
        assert_eq!(reader.unreadable(), 0);
        assert_eq!((items[0].name.as_str(), items[0].size), ("DCIM", None));
        let text = FileItem {
            name: "a.txt".into(),
            size: Some(4),
            modified: Some(1_700_000_001),
        };
        assert_eq!(items[1..], [text]);
        assert_eq!(count(&files, "/"), 2);
        assert_eq!(count(&files, "/DCIM"), 0);
        // The next count sees what is new.
        fs::write(folder.path().join("DCIM/new"), "").unwrap();
        assert_eq!(count(&files, "/DCIM"), 1);
        assert!(files.spaces().unwrap()[0].capacity > 0);
    }

    #[test]
    fn hidden_items_are_there_for_those_who_want_them() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join(".thumbnails")).unwrap();
        fs::write(folder.path().join(".thumbnails/1.jpg"), "").unwrap();
        fs::write(folder.path().join("a.txt"), "").unwrap();
        let files = files(folder.path());
        let names = |with_hidden| {
            let items = all(&files.open(1, "/".into(), with_hidden).unwrap());
            items.into_iter().map(|item| item.name).collect::<Vec<_>>()
        };
        assert_eq!(names(true), [".thumbnails", "a.txt"]);
        assert_eq!(names(false), ["a.txt"]);
        for (with_hidden, wanted) in [(true, 2), (false, 1)] {
            let count = files.count(1, "/".into(), with_hidden).unwrap();
            while count.next().unwrap() {}
            assert_eq!(count.items(), wanted);
        }
        let search = |with_hidden| {
            let search = files.search(1, "/".into(), "1".into(), with_hidden);
            found(&search.unwrap())
        };
        assert_eq!(search(true), ["/.thumbnails 1.jpg"]);
        assert_eq!(search(false), Vec::<String>::new());
    }

    #[test]
    fn what_is_not_there_says_so() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("file"), "").unwrap();
        let files = files(folder.path());
        for path in ["/gone", "/file", "/../x", "x"] {
            let problem = files.open(1, path.into(), false).err();
            assert_eq!(problem, Some(FileProblem::Gone), "{path}");
        }
        assert_eq!(
            files.open(2, "/".into(), false).err(),
            Some(FileProblem::Gone)
        );
    }

    #[test]
    fn a_search_goes_through_everything_below() {
        let folder = tempfile::tempdir().unwrap();
        let top = folder.path();
        fs::create_dir_all(top.join("Trips/Zürich trip")).unwrap();
        fs::create_dir_all(top.join(".trip")).unwrap();
        for name in ["TRIP.txt", "Trips/other.txt", ".trip/trip.txt", ".trip2"] {
            fs::write(top.join(name), "").unwrap();
        }
        let files = files(top);
        let search = |path: &str, text: &str| {
            let search = files.search(1, path.into(), text.into(), false).unwrap();
            found(&search)
        };
        assert_eq!(
            search("/", "trip"),
            ["/ TRIP.txt", "/ Trips", "/Trips Zürich trip"]
        );
        // The same letter, put together from two characters.
        assert_eq!(search("/", "zu\u{308}R"), ["/Trips Zürich trip"]);
        assert_eq!(search("/Trips", "other"), ["/Trips other.txt"]);
        assert_eq!(search("/", "nothing"), Vec::<String>::new());
        assert_eq!(search("/gone", "trip"), Vec::<String>::new());
    }

    #[test]
    fn a_search_can_be_ended_at_any_time() {
        let folder = tempfile::tempdir().unwrap();
        for number in 0..5 {
            fs::create_dir(folder.path().join(format!("folder {number}"))).unwrap();
        }
        let files = files(folder.path());
        let search = files.search(1, "/".into(), "4".into(), false).unwrap();
        let mut search = lock(&search.0);
        // No time at all: one step each.
        let now = Instant::now();
        let mut turns = 0;
        let mut count = 0;
        while let Some(found) = search.next(now) {
            turns += 1;
            count += found.len();
        }
        assert_eq!(count, 1);
        assert!(turns > 5);
    }
}
