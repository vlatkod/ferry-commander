// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The queue with virtual phones, the whole MTP exchange and the real watch.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use futures_executor::block_on;
use mtp_rs::virtual_device::{
    VirtualDeviceConfig, VirtualStorageConfig, register_virtual_device, unregister_virtual_device,
};
use tether_core::{
    DeviceManager, DevicePath, DeviceStatus, DeviceWatch, EntryKind, NewOperation, OnConflict,
    Queue, QueueApp, QueueError, QueueOptions, QueueSnapshot, Route, TransferState, WatchedDevice,
};

/// Tells the test binary that it is the process that gets killed.
const FOLDER: &str = "TETHER_TEST_QUEUE_FOLDER";

const FILES: usize = 60;
const SIZE: usize = 200_000;

fn register(serial: &str, folder: &Path) -> u64 {
    let config = VirtualDeviceConfig {
        model: serial.into(),
        serial: serial.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal storage".into(),
            capacity: 1 << 30,
            backing_dir: folder.to_path_buf(),
            read_only: false,
        }],
        watch_backing_dirs: false,
        ..Default::default()
    };
    register_virtual_device(&config).location_id
}

fn contents(number: usize) -> Vec<u8> {
    vec![u8::try_from(number).unwrap_or_default(); SIZE]
}

struct App {
    queue: Queue,
    watch: Arc<DeviceWatch>,
}

#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn open(folder: &Path) -> App {
    loop {
        let devices = Arc::new(DeviceManager::new());
        let watch = Arc::new(devices.watch().unwrap());
        let queue = Queue::open(QueueOptions {
            app: QueueApp::Mac,
            folder: folder.join("queue"),
            devices,
            watch: Arc::clone(&watch),
            access: Box::new(|_| Some(Box::new(()))),
        });
        match queue {
            // A program that was started by another test has the lock for a moment.
            Err(QueueError::InUse) => std::thread::yield_now(),
            queue => {
                return App {
                    queue: queue.unwrap(),
                    watch,
                };
            }
        }
    }
}

#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
impl App {
    /// Waits for a phone that can be used.
    fn phone(&self, name: &str) -> WatchedDevice {
        let mut after = 0;
        loop {
            let snapshot = block_on(self.watch.next(after)).unwrap();
            after = snapshot.revision;
            let found = snapshot.devices.into_iter().find(|watched| {
                watched.device.name.as_deref() == Some(name)
                    && matches!(watched.device.status, DeviceStatus::Ready { .. })
            });
            if let Some(found) = found {
                return found;
            }
        }
    }

    fn move_camera(&self, name: &str, into: PathBuf) {
        let device = self.phone(name).device;
        let DeviceStatus::Ready { storages } = device.status else {
            return;
        };
        let operation = NewOperation {
            device: device.id,
            device_name: device.name,
            storage: storages[0].clone(),
            moves: true,
            on_conflict: Some(OnConflict::Skip),
            items: vec![Route::ToMac {
                original: DevicePath::new("/Camera").unwrap(),
                kind: EntryKind::Folder,
                modified: None,
                into,
            }],
        };
        self.queue.add(operation).unwrap();
    }

    fn wait_for(&self, is_it: impl Fn(&QueueSnapshot) -> bool) -> Arc<QueueSnapshot> {
        let mut after = 0;
        loop {
            let snapshot = block_on(self.queue.next(after)).unwrap();
            if is_it(&snapshot) {
                return snapshot;
            }
            after = snapshot.revision;
        }
    }

    fn end(self) {
        self.queue.stop();
        let mut after = 0;
        while let Some(snapshot) = block_on(self.queue.next(after)) {
            after = snapshot.revision;
        }
        assert!(!self.queue.has_failed());
    }
}

#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn fill(phone: &Path) {
    fs::create_dir_all(phone.join("Camera")).unwrap();
    for number in 0..FILES {
        fs::write(phone.join(format!("Camera/{number}.jpg")), contents(number)).unwrap();
    }
}

fn is_done(snapshot: &QueueSnapshot, count: usize) -> bool {
    let transfers = &snapshot.transfers;
    let is_done = |state| state == TransferState::Done;
    transfers.len() == count && transfers.iter().all(|transfer| is_done(transfer.state))
}

#[test]
fn two_phones_are_emptied_at_the_same_time() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["queue-first", "queue-second"];
    let phones = names.map(|name| {
        let phone = folder.path().join(name);
        fill(&phone);
        register(name, &phone)
    });
    let app = open(folder.path());
    for name in names {
        let into = folder.path().join(format!("{name}-mac"));
        fs::create_dir(&into).unwrap();
        app.move_camera(name, into);
    }
    let snapshot = app.wait_for(|snapshot| is_done(snapshot, 2));
    for transfer in &snapshot.transfers {
        assert_eq!((transfer.outcome.copied, transfer.outcome.kept), (FILES, 0));
    }
    app.end();
    for name in names {
        assert!(!folder.path().join(name).join("Camera").exists());
        for number in 0..FILES {
            let copy = folder
                .path()
                .join(format!("{name}-mac/Camera/{number}.jpg"));
            assert_eq!(fs::read(copy).unwrap(), contents(number));
        }
    }
    for phone in phones {
        unregister_virtual_device(phone);
    }
}

/// The process that [`a_killed_app_continues_its_move`] starts. Does nothing otherwise.
#[test]
fn moves_until_it_is_killed() {
    let Some(folder) = std::env::var_os(FOLDER).map(PathBuf::from) else {
        return;
    };
    register("queue-killed", &folder.join("phone"));
    let app = open(&folder);
    app.move_camera("queue-killed", folder.join("mac"));
    app.wait_for(|snapshot| snapshot.transfers.iter().any(|transfer| transfer.files > 2));
    // This is what the other process waits for.
    println!("\nmoving");
    app.wait_for(|snapshot| is_done(snapshot, 1));
}

#[test]
fn a_killed_app_continues_its_move() {
    let folder = tempfile::tempdir().unwrap();
    let (phone, mac) = (folder.path().join("phone"), folder.path().join("mac"));
    fill(&phone);
    fs::create_dir(&mac).unwrap();
    let mut process = Command::new(std::env::current_exe().unwrap())
        .args(["moves_until_it_is_killed", "--exact", "--nocapture"])
        .env(FOLDER, folder.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
    assert!(lines.any(|line| line.unwrap() == "moving"));
    process.kill().unwrap();
    process.wait().unwrap();

    let has = |folder: &Path, number: usize| {
        let file = fs::read(folder.join(format!("Camera/{number}.jpg")));
        file.is_ok_and(|file| file == contents(number))
    };
    let on_phone = (0..FILES).filter(|number| has(&phone, *number)).count();
    assert!(
        (1..FILES).contains(&on_phone),
        "killed too early or too late"
    );
    for number in 0..FILES {
        assert!(has(&phone, number) || has(&mac, number), "{number} is lost");
    }

    let location = register("queue-killed", &phone);
    let app = open(folder.path());
    let snapshot = app.wait_for(|snapshot| is_done(snapshot, 1));
    let outcome = &snapshot.transfers[0].outcome;
    assert_eq!((outcome.copied, outcome.skipped), (FILES, 0));
    app.end();
    for number in 0..FILES {
        assert!(has(&mac, number), "{number} is missing");
        // At most the one that was being deleted.
        assert!(!has(&phone, number) || outcome.kept > 0);
    }
    unregister_virtual_device(location);
}
