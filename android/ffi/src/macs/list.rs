// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Macs that this phone knows, in a file in the private folder of the app.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::net::SocketAddrV4;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ferry_link::Fingerprint;
use serde::{Deserialize, Serialize};

/// A Mac that is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Entry {
    /// Its fingerprint, in hexadecimal digits.
    pub(super) mac: String,
    /// How it calls itself.
    pub(super) name: String,
    /// Where it was the last time.
    address: Option<SocketAddrV4>,
}

/// Who may connect. Whatever can't be read lets nobody in.
pub(super) struct List {
    file: PathBuf,
    state: Mutex<State>,
}

struct State {
    macs: Vec<Entry>,
    /// The file is there, but can't be read now. Then it is never replaced.
    is_unreadable: bool,
}

pub(super) fn name_of(mac: &Fingerprint) -> String {
    use std::fmt::Write as _;
    mac.as_bytes().iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

pub(super) fn mac_of(name: &str) -> Option<Fingerprint> {
    let mut bytes = [0; Fingerprint::LENGTH];
    let is_long = name.len() == 2 * bytes.len() && name.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_long {
        return None;
    }
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&name[2 * at..2 * at + 2], 16).ok()?;
    }
    Some(Fingerprint::new(bytes))
}

impl List {
    pub(super) fn open(file: PathBuf) -> Self {
        let (macs, is_unreadable) = match fs::read(&file) {
            // A damaged list is as good as none. The Macs are added again then.
            Ok(bytes) => (serde_json::from_slice(&bytes).unwrap_or_default(), false),
            Err(error) => (Vec::new(), error.kind() != io::ErrorKind::NotFound),
        };
        let mut macs: Vec<Entry> = macs;
        macs.retain(|one| mac_of(&one.mac).is_some());
        Self {
            file,
            state: Mutex::new(State {
                macs,
                is_unreadable,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn all(&self) -> Vec<Entry> {
        self.state().macs.clone()
    }

    /// Where the Macs were the last time.
    pub(super) fn addresses(&self) -> Vec<(Fingerprint, SocketAddrV4)> {
        let known = |one: &Entry| Some((mac_of(&one.mac)?, one.address?));
        self.state().macs.iter().filter_map(known).collect()
    }

    /// Adds a Mac, or gives one that is known its new name. Returns whether it was saved.
    pub(super) fn add(&self, mac: &Fingerprint, name: &str, address: SocketAddrV4) -> bool {
        let entry = Entry {
            mac: name_of(mac),
            name: name.to_owned(),
            address: Some(address),
        };
        self.change(|macs| {
            macs.retain(|one| one.mac != entry.mac);
            macs.push(entry);
        })
    }

    /// Notes where a Mac is now.
    pub(super) fn set_address(&self, mac: &Fingerprint, address: SocketAddrV4) {
        let mac = name_of(mac);
        self.change(|macs| {
            for one in macs.iter_mut().filter(|one| one.mac == mac) {
                one.address = Some(address);
            }
        });
    }

    /// Returns whether it is gone for good.
    pub(super) fn remove(&self, mac: &Fingerprint) -> bool {
        let mac = name_of(mac);
        self.change(|macs| macs.retain(|one| one.mac != mac))
    }

    /// What can't be saved doesn't count.
    fn change(&self, change: impl FnOnce(&mut Vec<Entry>)) -> bool {
        let mut state = self.state();
        let mut macs = state.macs.clone();
        change(&mut macs);
        if macs == state.macs {
            return true;
        }
        if state.is_unreadable || write(&self.file, &macs).is_err() {
            return false;
        }
        state.macs = macs;
        true
    }
}

/// There is always a whole list, the old one or the new one.
fn write(file: &Path, macs: &[Entry]) -> io::Result<()> {
    let new = file.with_extension("new");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    let mut output = options.open(&new)?;
    output.write_all(&serde_json::to_vec(macs)?)?;
    output.sync_all()?;
    fs::rename(&new, file)?;
    File::open(file.parent().unwrap_or(Path::new("/")))?.sync_all()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const PLACE: SocketAddrV4 = SocketAddrV4::new(std::net::Ipv4Addr::new(192, 168, 1, 20), 50_123);

    fn mac(number: u8) -> Fingerprint {
        Fingerprint::new([number; 32])
    }

    #[test]
    fn a_fingerprint_can_be_written_down() {
        assert_eq!(mac_of(&name_of(&mac(0xa7))), Some(mac(0xa7)));
        for wrong in ["", "a7", &"é".repeat(32), &"+7".repeat(32)] {
            assert_eq!(mac_of(wrong), None);
        }
    }

    #[test]
    fn macs_are_there_after_the_next_start() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("macs.json");
        let list = List::open(file.clone());
        assert!(list.add(&mac(1), "Studio", PLACE) && list.add(&mac(2), "Air", PLACE));
        assert!(list.add(&mac(1), "Studio 2", PLACE));
        let other = SocketAddrV4::new(*PLACE.ip(), 50_999);
        list.set_address(&mac(2), other);
        let list = List::open(file.clone());
        let names: Vec<_> = list.all().into_iter().map(|one| one.name).collect();
        assert_eq!(names, ["Air", "Studio 2"]);
        assert_eq!(list.addresses(), [(mac(2), other), (mac(1), PLACE)]);
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(list.remove(&mac(2)));
        assert_eq!(List::open(file).addresses(), [(mac(1), PLACE)]);
    }

    #[test]
    fn a_damaged_list_lets_nobody_in() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("macs.json");
        for damaged in ["[{", "{}", r#"[{"mac":"07","name":"x","address":null}]"#] {
            fs::write(&file, damaged).unwrap();
            let list = List::open(file.clone());
            assert_eq!(list.all(), []);
            assert!(list.add(&mac(1), "Studio", PLACE));
        }
    }

    #[test]
    fn what_cannot_be_saved_is_not_there() {
        let folder = tempfile::tempdir().unwrap();
        // It can't be read, because it is a folder.
        let file = folder.path().join("macs.json");
        fs::create_dir(&file).unwrap();
        let list = List::open(file);
        assert!(!list.add(&mac(1), "Studio", PLACE) && list.all().is_empty());

        let file = folder.path().join("sub").join("macs.json");
        fs::create_dir(folder.path().join("sub")).unwrap();
        let list = List::open(file);
        assert!(list.add(&mac(1), "Studio", PLACE));
        fs::remove_dir_all(folder.path().join("sub")).unwrap();
        assert!(!list.remove(&mac(1)));
        assert_eq!(list.all().len(), 1);
    }
}
