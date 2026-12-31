// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The whole `freight` program with virtual phones, for `tests/program.rs`. Never released.
//!
//! `FERRY_TEST_PHONES` describes the phones, see [`Phone`]. With `FERRY_TEST_HOLD`, the
//! first copy stops in the middle of a file and follows the commands on the standard
//! input, one in each line:
//!
//! - `unplug` takes away all phones.
//! - `go` lets the copy continue.
//!
//! A phone that is `late` is only connected after a line on the standard input.
//!
//! With `FERRY_TEST_CRASH`, typing `!` in the full-screen interface crashes the program.
//!
//! The import history and the transfers of the full-screen interface are kept in
//! `FERRY_TEST_SUPPORT`. Without it, neither can be used: these tests must never write to
//! the files of whoever runs them.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use ferry_cli::Hooks;
use ferry_core::{
    Announcement, DeviceManager, Error, Progress, register_virtual_device,
    unregister_virtual_device,
};
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig, force_operation_wedge};
use serde::Deserialize;

#[derive(Deserialize)]
struct Phone {
    name: String,
    serial: String,
    storages: Vec<Storage>,
    /// Without this ability, copies to the phone are refused.
    can_rename: bool,
    /// Files that the phone can't describe, as paths on the storage.
    #[serde(default)]
    undescribable: Vec<String>,
    #[serde(default)]
    late: bool,
}

#[derive(Deserialize)]
struct Storage {
    name: String,
    folder: PathBuf,
    capacity: u64,
}

impl Phone {
    fn connect(self) -> u64 {
        let storages = self
            .storages
            .into_iter()
            .map(|storage| VirtualStorageConfig {
                description: storage.name,
                capacity: storage.capacity,
                backing_dir: storage.folder,
                read_only: false,
            });
        let config = VirtualDeviceConfig {
            model: self.name,
            serial: self.serial,
            storages: storages.collect(),
            supports_rename: self.can_rename,
            undescribable_objects: self.undescribable,
            watch_backing_dirs: false,
            ..Default::default()
        };
        register_virtual_device(&config).location_id
    }
}

/// Never the real Trash. There is a folder instead, in `FERRY_TEST_SUPPORT`.
fn trash(path: &Path) -> std::io::Result<()> {
    let folder = std::env::var_os("FERRY_TEST_SUPPORT").ok_or(ErrorKind::NotFound)?;
    let folder = PathBuf::from(folder).join("Trash");
    std::fs::create_dir_all(&folder)?;
    let name = path.file_name().ok_or(ErrorKind::NotFound)?;
    std::fs::rename(path, folder.join(name))
}

/// Never in the network. The port is in the file `port` in `FERRY_TEST_SUPPORT`, if phones can
/// connect.
fn announce(entries: &[Announcement]) {
    let Some(support) = std::env::var_os("FERRY_TEST_SUPPORT") else {
        return;
    };
    let port = PathBuf::from(support).join("port");
    let _ = match entries.first() {
        Some(entry) => std::fs::write(port, entry.address.port().to_string()),
        None => std::fs::remove_file(port),
    };
}

fn main() -> ExitCode {
    let phones = std::env::var("FERRY_TEST_PHONES").unwrap_or_default();
    let phones: Vec<Phone> = match serde_json::from_str(&phones) {
        Ok(phones) => phones,
        Err(error) => {
            eprintln!("FERRY_TEST_PHONES: {error}");
            return ExitCode::from(99);
        }
    };
    let serials: Vec<_> = phones.iter().map(|phone| phone.serial.clone()).collect();
    let (late, phones): (Vec<_>, Vec<_>) = phones.into_iter().partition(|phone| phone.late);
    let phones: Vec<_> = phones.into_iter().map(Phone::connect).collect();
    if !late.is_empty() {
        std::thread::spawn(move || {
            if std::io::stdin().read_line(&mut String::new()).is_ok() {
                late.into_iter().map(Phone::connect).for_each(drop);
            }
        });
    }

    let mut holds = std::env::var_os("FERRY_TEST_HOLD").is_some();
    let mut on_progress = |progress: Progress| {
        let is_inside = progress.bytes > 0 && progress.bytes < progress.total_bytes;
        if !is_inside || !std::mem::take(&mut holds) {
            return;
        }
        eprintln!("holding");
        for line in std::io::stdin().lines().map_while(Result::ok) {
            match line.as_str() {
                "unplug" => {
                    phones.iter().copied().for_each(unregister_virtual_device);
                    // An open connection would still work. This breaks it at the next request.
                    for serial in &serials {
                        force_operation_wedge(serial);
                    }
                }
                _ => break,
            }
        }
    };
    let manager = match std::env::var("FERRY_TEST_REFUSAL").as_deref() {
        Ok("not ready") => DeviceManager::stand_in("Pixel", Error::NotReady),
        Ok("in use") => DeviceManager::stand_in("Pixel", Error::InUse),
        _ => DeviceManager::for_virtual_phones(),
    };
    let support = std::env::var_os("FERRY_TEST_SUPPORT").map(PathBuf::from);
    let crashes = std::env::var_os("FERRY_TEST_CRASH").is_some();
    let mut on_key = |key| assert!(!crashes || key != '!', "a crash\x1b[2J for a test");
    let mut hooks = Hooks {
        on_progress: &mut on_progress,
        on_key: &mut on_key,
        trash: Some(trash),
        announce: Some(Arc::new(announce)),
    };
    ferry_cli::main_with(manager, support.as_deref(), &mut hooks)
}
