// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Importing photos with a virtual phone and the whole MTP exchange, in a process that is
//! killed.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use futures_executor::block_on;
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};
use tether_core::{
    DeviceManager, ImportHistory, ImportPlan, ImportTarget, MacFolder, Progress, Session, Stop,
    register_virtual_device, unregister_virtual_device,
};

/// Tells the test binary that it is the process that gets killed.
const FOLDER: &str = "TETHER_TEST_IMPORT_FOLDER";
const NAME: &str = "import-killed";

const FILES: usize = 60;
const SIZE: usize = 200_000;

fn contents(number: usize) -> Vec<u8> {
    vec![u8::try_from(number).unwrap_or_default(); SIZE]
}

struct App {
    session: Arc<Session>,
    history: ImportHistory,
    into: MacFolder,
}

#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
impl App {
    /// Connects the phone and starts the app.
    fn open(folder: &Path) -> (Self, u64) {
        let config = VirtualDeviceConfig {
            model: NAME.into(),
            serial: NAME.into(),
            storages: vec![VirtualStorageConfig {
                description: "Internal storage".into(),
                capacity: 1 << 30,
                backing_dir: folder.join("phone"),
                read_only: false,
            }],
            watch_backing_dirs: false,
            ..Default::default()
        };
        let location = register_virtual_device(&config).location_id;
        let manager = DeviceManager::for_virtual_phones();
        let devices = block_on(manager.devices()).unwrap();
        let device = devices.iter().find(|d| d.name.as_deref() == Some(NAME));
        let app = Self {
            session: block_on(manager.open(&device.unwrap().id)).unwrap(),
            history: ImportHistory::new(folder),
            into: MacFolder::open(&folder.join("mac")).unwrap(),
        };
        (app, location)
    }

    fn find(&self) -> ImportPlan {
        let stop = Stop::new();
        block_on(self.history.find_new(&self.session, Some(NAME), &stop)).unwrap()
    }

    fn import(&self, plan: &ImportPlan) {
        let target = ImportTarget {
            into: &self.into,
            by_day: false,
        };
        let (stop, mut progress) = (Stop::new(), |_: Progress| {});
        let import = self
            .session
            .import(plan, target, &self.history, &stop, &mut progress);
        let report = block_on(import).unwrap();
        assert_eq!(
            (report.files.len(), report.ended),
            (plan.items().len(), None)
        );
    }
}

/// The process that the test below starts. Does nothing otherwise.
#[test]
fn imports_until_it_is_killed() {
    if let Some(folder) = std::env::var_os(FOLDER).map(PathBuf::from) {
        let (app, _) = App::open(&folder);
        app.import(&app.find());
    }
}

/// The numbers of the complete copies.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn copies(folder: &Path) -> Vec<usize> {
    let files = fs::read_dir(folder.join("mac")).unwrap();
    // A copy can get its final name just now. Then it is seen the next time.
    let files = files.filter_map(|file| fs::read(file.unwrap().path()).ok());
    let numbers = files.map(|file| (usize::from(file.first().copied().unwrap_or(255)), file));
    let whole = numbers.filter(|(number, file)| *file == contents(*number));
    whole.map(|(number, _)| number).collect()
}

/// Starts a process that imports everything, and kills it after a few photos. Returns
/// whether that was in time.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn kill_while_importing(folder: &Path) -> bool {
    fs::create_dir_all(folder.join("phone/DCIM/Camera")).unwrap();
    fs::create_dir(folder.join("mac")).unwrap();
    for number in 0..FILES {
        let path = folder.join(format!("phone/DCIM/Camera/{number}.jpg"));
        fs::write(path, contents(number)).unwrap();
    }
    let mut process = Command::new(std::env::current_exe().unwrap())
        .args(["imports_until_it_is_killed", "--exact"])
        .env(FOLDER, folder)
        .spawn()
        .unwrap();
    while copies(folder).len() < 3 {
        if process.try_wait().unwrap().is_some() {
            assert!(copies(folder).len() >= 3, "it imported nothing");
        }
        std::thread::yield_now();
    }
    process.kill().unwrap();
    process.wait().unwrap();
    copies(folder).len() < FILES
}

#[test]
fn after_a_kill_exactly_the_missing_photos_are_offered() {
    let killed = (0..50).find_map(|_| {
        let folder = tempfile::tempdir().unwrap();
        kill_while_importing(folder.path()).then_some(folder)
    });
    let folder = killed.expect("never killed in time");
    let before: HashSet<_> = copies(folder.path()).into_iter().collect();

    let (app, location) = App::open(folder.path());
    let plan = app.find();
    let offered = plan.items().iter().map(|item| {
        let path = item.path.to_string();
        let name = path.rsplit('/').next().unwrap();
        name.trim_end_matches(".jpg").parse().unwrap()
    });
    let offered: HashSet<usize> = offered.collect();
    let missing = (0..FILES).filter(|number| !before.contains(number));
    for number in missing {
        assert!(offered.contains(&number), "{number} is skipped for good");
    }
    // At most the one that was being remembered.
    assert!(offered.len() + before.len() <= FILES + 1);

    app.import(&plan);
    let after = copies(folder.path());
    assert!(after.len() <= FILES + 1);
    assert_eq!(after.into_iter().collect::<HashSet<_>>().len(), FILES);
    assert_eq!(app.find().items(), []);
    unregister_virtual_device(location);
}
