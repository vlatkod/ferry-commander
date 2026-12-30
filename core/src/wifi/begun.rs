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

/// The oldest ones are forgotten.
const MOST: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Key {
    mac: String,
    storage: u64,
    path: String,
}

#[derive(Clone)]
pub(super) struct Begun(Arc<Inside>);

struct Inside {
    file: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The newest one is the last.
    files: Vec<Key>,
    /// Those that are being written now.
    in_use: HashSet<Key>,
}

/// A file that is being written. As long as this exists, no other connection gets the file.
pub(super) struct Claim {
    begun: Begun,
    key: Key,
    is_new: bool,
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

    /// Before the file is created. Returns `None` if another connection is writing it.
    pub(super) fn add(&self, mac: &Fingerprint, storage: u64, path: String) -> Option<Claim> {
        let key = key(mac, storage, path);
        let mut state = self.state();
        let is_new = !state.files.contains(&key);
        if !state.in_use.insert(key.clone()) {
            return None;
        }
        if is_new {
            let too_many = (state.files.len() + 1).saturating_sub(MOST);
            state.files.drain(..too_many);
            state.files.push(key.clone());
            self.save(&state.files);
        }
        Some(Claim {
            begun: self.clone(),
            key,
            is_new,
        })
    }

    /// Whether this Mac has begun the file.
    pub(super) fn contains(&self, mac: &Fingerprint, storage: u64, path: String) -> bool {
        self.state().files.contains(&key(mac, storage, path))
    }

    /// Without waiting until the storage has it. That would slow down many small files, and the
    /// file is only about continuing after the app was ended.
    fn save(&self, files: &[Key]) {
        let _ = write(&self.0.file, files);
    }
}

impl Claim {
    /// The file wasn't created after all. One with the same name can still be there.
    pub(super) fn undo(self) {
        if self.is_new {
            self.finish();
        }
    }

    /// The file is complete, or it is gone.
    pub(super) fn finish(self) {
        let mut state = self.begun.state();
        state.files.retain(|key| *key != self.key);
        self.begun.save(&state.files);
        drop(state);
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.begun.state().in_use.remove(&self.key);
    }
}

fn key(mac: &Fingerprint, storage: u64, path: String) -> Key {
    let mut hex = String::with_capacity(64);
    for byte in mac.as_bytes() {
        let _ = write!(hex, "{byte:02x}");
    }
    Key {
        mac: hex,
        storage,
        path,
    }
}

fn write(path: &Path, files: &[Key]) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    let mut file = options.open(&new)?;
    file.write_all(&serde_json::to_vec(files)?)?;
    drop(file);
    std::fs::rename(new, path)
}
