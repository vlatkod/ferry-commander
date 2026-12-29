// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the kit keeps on the Mac: reports, copies during a run, and a list of the
//! folders it has made on phones. That list is written before a folder is created, so
//! that whatever an interrupted run leaves can be found and removed later.

use std::fs::{self, File, TryLockError};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The start of the name of the kit's folder on a phone.
pub const FOLDER: &str = "Freight-Hardware-Test-";

/// What it was until 1.0.0. Such a folder can still be there.
pub const OLD_FOLDER: &str = "Ferry-Hardware-Test-";

/// The names of everything that the kit creates in its folders.
pub const SMALL: &str = "freight-test-small.bin";
pub const BIG: &str = "freight-test-big.bin";
pub const MOVED: &str = "freight-test-moved";
pub const CHANGES: [&str; 4] = [
    "freight-test-1.txt",
    "freight-test-1-renamed.txt",
    "freight-test-2.txt",
    "freight-test-3.txt",
];
pub const SAMPLES: [&str; 4] = [
    "freight-test.jpg",
    "freight-test.heic",
    "freight-test.png",
    "freight-test.mp4",
];

/// Whether the kit has made a file with this name. Only meant for files in folders that
/// the kit has made too.
pub fn is_ours(name: &str) -> bool {
    let between = |start, end| name.starts_with(start) && name.ends_with(end);
    [SMALL, BIG].contains(&name)
        || CHANGES.contains(&name)
        || SAMPLES.contains(&name)
        // Unfinished copies, which the core and `mtp-rs` name like this.
        || between(".ferry-", ".partial")
        || name.starts_with(".mtp-rs-date-probe-")
}

/// One run that made something on a phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// Makes the names of its folders unique.
    pub id: String,
    /// The phone's name, to tell people which one to connect.
    pub phone: String,
}

impl Run {
    pub fn new(phone: &str) -> Self {
        // The standard library's only source of random numbers.
        let number = RandomState::new().hash_one(std::process::id());
        Self {
            id: format!("{number:016x}"),
            phone: phone.into(),
        }
    }

    /// The name of its folder on the phone.
    pub fn folder(&self) -> String {
        format!("{FOLDER}{}", self.id)
    }
}

/// Writes a file, or empties it if that fails, for example because the disk is full.
pub fn write_or_empty(
    mut file: File,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let result = write(&mut file).and_then(|()| file.sync_all());
    if result.is_err() {
        file.set_len(0)?;
    }
    result
}

pub struct Store {
    home: PathBuf,
    /// Held as long as the kit runs. Otherwise a second one would take the folders of
    /// the first for leftovers.
    _lock: File,
}

#[derive(Debug)]
pub enum OpenError {
    AlreadyRunning,
    Io(io::Error),
}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Store {
    pub fn open(home: &Path) -> Result<Self, OpenError> {
        fs::create_dir_all(home)?;
        let lock = File::create(home.join(".lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(OpenError::AlreadyRunning),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        Ok(Self {
            home: home.into(),
            _lock: lock,
        })
    }

    fn list(&self) -> PathBuf {
        self.home.join("unfinished.json")
    }

    /// The runs whose folders may still be on a phone.
    pub fn unfinished(&self) -> io::Result<Vec<Run>> {
        let runs: Vec<Run> = match fs::read(self.list()) {
            Ok(text) => serde_json::from_slice(&text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
        };
        // What is deleted depends on this, so a damaged list is refused.
        let is_id = |run: &Run| run.id.len() == 16 && run.id.chars().all(|c| c.is_ascii_hexdigit());
        if runs.iter().all(is_id) {
            Ok(runs)
        } else {
            Err(io::Error::from(io::ErrorKind::InvalidData))
        }
    }

    fn save(&self, runs: &[Run]) -> io::Result<()> {
        let new = self.home.join("unfinished.json.new");
        let mut file = File::create(&new)?;
        file.write_all(&serde_json::to_vec_pretty(runs)?)?;
        file.sync_all()?;
        fs::rename(new, self.list())?;
        File::open(&self.home)?.sync_all()
    }

    /// Notes a run. Call this before it creates anything.
    pub fn begin(&self, run: &Run) -> io::Result<()> {
        let mut runs = self.unfinished()?;
        runs.push(run.clone());
        self.save(&runs)?;
        fs::create_dir(self.work(run))
    }

    /// Forgets a run whose folders are gone from the phone.
    pub fn end(&self, run: &Run) -> io::Result<()> {
        let mut runs = self.unfinished()?;
        runs.retain(|other| other != run);
        self.save(&runs)
    }

    /// The folder for a run's copies on the Mac.
    pub fn work(&self, run: &Run) -> PathBuf {
        self.home.join(format!("copies-{}", run.id))
    }

    /// Removes a run's copies from the Mac. Anything that the kit didn't make stays.
    /// Returns whether nothing is left.
    pub fn clear_work(&self, run: &Run) -> io::Result<bool> {
        let folder = self.work(run);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let is_ours = entry.file_name().to_str().is_some_and(is_ours);
            if is_ours && entry.file_type()?.is_file() {
                fs::remove_file(entry.path())?;
            }
        }
        // Refuses if something is left.
        Ok(fs::remove_dir(&folder).is_ok())
    }

    /// Saves a report under a name that is free, and returns where.
    pub fn save_report(&self, text: &str, is_virtual: bool) -> io::Result<PathBuf> {
        let kind = if is_virtual { "-VIRTUAL-PHONE" } else { "" };
        for number in 1.. {
            let path = self.home.join(format!("report{kind}-{number}.md"));
            match File::create_new(&path) {
                Ok(file) => {
                    // Better none than one that isn't complete.
                    return match write_or_empty(file, |file| file.write_all(text.as_bytes())) {
                        Ok(()) => Ok(path),
                        Err(error) => {
                            let _ = fs::remove_file(&path);
                            Err(error)
                        }
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_are_remembered_until_they_are_cleaned_up() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(home.path()).unwrap();
        let runs = [Run::new("A"), Run::new("B")];
        for run in &runs {
            store.begin(run).unwrap();
        }
        drop(store);
        let store = Store::open(home.path()).unwrap();
        assert_eq!(store.unfinished().unwrap(), runs);
        store.end(&runs[0]).unwrap();
        assert_eq!(store.unfinished().unwrap(), runs[1..]);
    }

    #[test]
    fn a_second_kit_is_refused_while_one_runs() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(home.path());
        let second = Store::open(home.path());
        assert!(matches!(second, Err(OpenError::AlreadyRunning)));
        drop(store);
        assert!(Store::open(home.path()).is_ok());
    }

    #[test]
    fn a_damaged_list_is_not_used() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(home.path()).unwrap();
        for text in ["", "[", r#"[{"id":"../../DCIM","phone":"A"}]"#] {
            fs::write(store.list(), text).unwrap();
            assert!(store.unfinished().is_err(), "{text}");
        }
    }

    #[test]
    fn files_of_the_person_on_the_mac_stay() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(home.path()).unwrap();
        let run = Run::new("A");
        store.begin(&run).unwrap();
        let work = store.work(&run);
        for name in [BIG, ".ferry-0123.partial", "holiday.jpg"] {
            fs::write(work.join(name), "").unwrap();
        }
        assert!(!store.clear_work(&run).unwrap());
        let left: Vec<_> = fs::read_dir(&work).unwrap().collect();
        assert_eq!(left.len(), 1);
        fs::remove_file(work.join("holiday.jpg")).unwrap();
        assert!(store.clear_work(&run).unwrap());
        assert!(!work.exists());
        assert!(store.clear_work(&run).unwrap());
    }

    #[test]
    fn a_report_that_does_not_fit_leaves_nothing() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("report");
        let result = write_or_empty(File::create(&path).unwrap(), |file| {
            file.write_all(b"half a rep")?;
            Err(io::ErrorKind::StorageFull.into())
        });
        assert!(result.is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        write_or_empty(File::create(&path).unwrap(), |file| file.write_all(b"all")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"all");
    }

    #[test]
    fn a_report_never_replaces_another() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(home.path()).unwrap();
        let first = store.save_report("1", false).unwrap();
        let second = store.save_report("2", false).unwrap();
        assert_eq!(fs::read_to_string(first).unwrap(), "1");
        assert_eq!(fs::read_to_string(second).unwrap(), "2");
        let pretend = store.save_report("3", true).unwrap();
        assert!(pretend.ends_with("report-VIRTUAL-PHONE-1.md"));
    }
}
