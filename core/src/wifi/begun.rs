// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files that Macs have begun to send and haven't finished. Only those can be continued, so
//! that a Mac can't cut off another file that way.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ferry_link::Fingerprint;
use serde::{Deserialize, Serialize};

use crate::local::shared::Traits;

/// The oldest ones are forgotten.
const MOST: usize = 500;

/// Where a file is: its storage, and the names on the way to it.
type Place = (u64, String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    place: Place,
    mac: String,
    /// What the file was like when this side wrote to it last. Another file that has its place
    /// by now, or one that somebody has changed, is different.
    revision: u64,
    /// Which file it is, and how long it can get, while it is being written. If Android ends the
    /// app then, nobody can write down the last revision.
    open: Option<((u64, u64), u64)>,
}

impl Entry {
    fn is(&self, file: &Traits) -> bool {
        let is_open_one = |(identity, most)| identity == file.identity && file.size <= most;
        self.revision == file.revision || self.open.is_some_and(is_open_one)
    }
}

#[derive(Clone)]
pub(super) struct Begun(Arc<Inside>);

struct Inside {
    file: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The newest one is the last. No place is there twice.
    files: Vec<Entry>,
    /// Those that are being written now, whichever Mac sends them.
    in_use: HashSet<Place>,
}

/// A place where a file is being written. As long as this exists, no other connection can write
/// there.
pub(super) struct Claim {
    begun: Begun,
    mac: String,
    place: Place,
}

impl Begun {
    /// Reads what was there when the app has ended. If that isn't possible, nothing can be
    /// continued, but everything else works.
    pub(super) fn new(file: PathBuf) -> Self {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let state = State {
            files: serde_json::from_slice(&bytes).unwrap_or_default(),
            in_use: HashSet::new(),
        };
        Self(Arc::new(Inside {
            file,
            state: Mutex::new(state),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns `None` if another connection is writing there.
    pub(super) fn claim(&self, mac: &Fingerprint, storage: u64, path: String) -> Option<Claim> {
        let place = (storage, path);
        let is_free = self.state().in_use.insert(place.clone());
        is_free.then(|| Claim {
            begun: self.clone(),
            mac: hex(mac),
            place,
        })
    }

    /// Without waiting until the storage has it. That would slow down many small files, and
    /// after the phone was cut off from its power, sending from the start is good enough.
    fn save(&self, files: &[Entry]) {
        let _ = write(&self.0.file, files);
    }
}

impl Claim {
    /// Whether this Mac has begun this file, and nobody has touched it since.
    pub(super) fn is_begun(&self, file: &Traits) -> bool {
        let state = self.begun.state();
        let mut files = state.files.iter();
        files.any(|entry| (&entry.place, &entry.mac) == (&self.place, &self.mac) && entry.is(file))
    }

    /// This Mac begins or continues the file, which gets so many bytes at most.
    pub(super) fn open(&self, file: &Traits, most: u64) {
        self.note(file.revision, Some((file.identity, most)));
    }

    /// Nobody writes to this Mac's file any more, and it isn't complete.
    pub(super) fn keep(&self, file: &Traits) {
        self.note(file.revision, None);
    }

    fn note(&self, revision: u64, open: Option<((u64, u64), u64)>) {
        let mut state = self.begun.state();
        let State { files, in_use } = &mut *state;
        files.retain(|file| file.place != self.place);
        while files.len() >= MOST
            && let Some(oldest) = files.iter().position(|file| !in_use.contains(&file.place))
        {
            files.remove(oldest);
        }
        files.push(Entry {
            place: self.place.clone(),
            mac: self.mac.clone(),
            revision,
            open,
        });
        self.begun.save(files);
    }

    /// The file is complete, or it is gone.
    pub(super) fn forget(&self) {
        let mut state = self.begun.state();
        let count = state.files.len();
        state.files.retain(|file| file.place != self.place);
        if state.files.len() < count {
            self.begun.save(&state.files);
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.begun.state().in_use.remove(&self.place);
    }
}

fn hex(mac: &Fingerprint) -> String {
    let mut hex = String::with_capacity(64);
    for byte in mac.as_bytes() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn write(path: &Path, files: &[Entry]) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    let mut file = options.open(&new)?;
    file.write_all(&serde_json::to_vec(files)?)?;
    drop(file);
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(revision: u64) -> Traits {
        Traits {
            identity: (1, 1),
            size: 5,
            revision,
        }
    }

    #[test]
    fn a_file_that_was_being_written_is_known_by_what_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let begun = Begun::new(folder.path().join("begun.json"));
        let mac = Fingerprint::new([1; Fingerprint::LENGTH]);
        let claim = begun.claim(&mac, 1, "x".into()).unwrap();
        claim.open(&file(7), 5);
        let longer = Traits { size: 6, ..file(8) };
        let another = Traits {
            identity: (1, 2),
            ..file(8)
        };
        assert!(claim.is_begun(&file(8)));
        assert!(!claim.is_begun(&longer) && !claim.is_begun(&another));
        // Once nobody writes to it any more, only the revision counts.
        claim.keep(&file(8));
        assert!(claim.is_begun(&file(8)) && !claim.is_begun(&file(9)));
    }

    #[test]
    fn only_the_newest_files_stay_but_never_without_one_in_use() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("begun.json");
        let begun = Begun::new(path.clone());
        let mac = Fingerprint::new([1; Fingerprint::LENGTH]);
        let claim = |number: usize| begun.claim(&mac, 1, number.to_string()).unwrap();
        let first = claim(0);
        first.keep(&file(7));
        for number in 1..MOST + 10 {
            claim(number).keep(&file(7));
        }
        assert_eq!(begun.state().files.len(), MOST);
        assert!(first.is_begun(&file(7)));
        assert!(!claim(5).is_begun(&file(7)) && claim(MOST).is_begun(&file(7)));
        // It is the same after a restart.
        let again = Begun::new(path);
        assert_eq!(again.state().files, begun.state().files);
    }
}
