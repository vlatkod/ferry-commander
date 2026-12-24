// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finding photos and importing them without a queue.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use futures_executor::block_on;
use rustix::io::Errno;

use super::*;
use crate::fake::{FakePhone, folder};
use crate::mac_folder::faults;
use crate::transport::Item;
use crate::{DeviceManager, Error, MacFolder, Progress, Session, Stop};

const CAMERA: Option<u64> = Some(2);

fn date(day: u8, second: u8) -> DateTime {
    DateTime::new((2026, 7, day), (12, 30, second), None)
}

/// A phone with `/DCIM/Camera`, and a folder on the Mac.
struct World {
    phone: FakePhone,
    manager: DeviceManager,
    files: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let phone = FakePhone::default();
        {
            let mut state = phone.state();
            state.folders.insert(None, vec![folder(1, "DCIM")]);
            state.folders.insert(Some(1), vec![folder(2, "Camera")]);
            state.folders.insert(CAMERA, Vec::new());
        }
        let files = tempfile::tempdir().unwrap();
        fs::create_dir(files.path().join("mac")).unwrap();
        Self {
            manager: DeviceManager::with_transport(Box::new(vec![phone.clone()])),
            phone,
            files,
        }
    }

    fn put(&self, id: u64, name: &str, day: u8, contents: &[u8]) {
        let mut state = self.phone.state();
        state.put(CAMERA, id, name, Some(date(day, 0)), contents);
    }

    fn history(&self) -> ImportHistory {
        ImportHistory::new(self.files.path())
    }

    fn session(&self) -> Arc<Session> {
        block_on(self.manager.open(&FakePhone::id())).unwrap()
    }

    fn try_find(&self) -> Result<ImportPlan, ImportError> {
        let history = self.history();
        block_on(history.find_new(&self.session(), Some("Fake"), &Stop::new()))
    }

    fn find(&self) -> ImportPlan {
        self.try_find().unwrap()
    }

    fn mac(&self) -> std::path::PathBuf {
        self.files.path().join("mac")
    }

    fn try_import(&self, plan: &ImportPlan, by_day: bool) -> Result<ImportReport, ImportError> {
        let into = MacFolder::open(&self.mac()).unwrap();
        let target = ImportTarget {
            into: &into,
            by_day,
        };
        let (session, history) = (self.session(), self.history());
        let mut progress = |_: Progress| {};
        block_on(session.import(plan, target, &history, &Stop::new(), &mut progress))
    }

    fn import(&self, by_day: bool) -> ImportReport {
        self.try_import(&self.find(), by_day).unwrap()
    }

    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        fn read(folder: &Path, path: &str, files: &mut BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                let path = format!("{path}{}", entry.file_name().to_str().unwrap());
                if entry.path().is_dir() {
                    read(&entry.path(), &format!("{path}/"), files);
                } else {
                    files.insert(path, fs::read(entry.path()).unwrap());
                }
            }
        }
        let mut files = BTreeMap::new();
        read(&self.mac(), "", &mut files);
        files
    }
}

fn names(plan: &ImportPlan) -> Vec<&str> {
    let names = plan.items().iter();
    names.map(|item| item.path.split().unwrap().1).collect()
}

fn copied(report: &ImportReport) -> Vec<&str> {
    let files = report.files.iter();
    let copies = files.filter_map(|file| match &file.result {
        ImportResult::Copied { copy, .. } => Some(&**copy),
        ImportResult::NotCopied(_) => None,
    });
    copies.collect()
}

#[test]
fn when_one_of_ten_photos_fails_only_that_one_is_offered_again() {
    let world = World::new();
    for number in 1..=10_u8 {
        world.put(
            9 + u64::from(number),
            &format!("{number}.jpg"),
            number,
            &[number; 2500],
        );
    }
    // The fifth one changes while it is read.
    world.phone.state().on_read = Some(Box::new(|state, _| {
        if state.reads.len() == 5 {
            state.put(CAMERA, 14, "5.jpg", Some(date(5, 1)), &[55; 2500]);
        }
    }));
    let plan = world.find();
    assert_eq!((plan.photos(), plan.bytes()), (10, 25_000));
    let report = world.try_import(&plan, false).unwrap();
    assert_eq!((copied(&report).len(), &report.ended), (9, &None));
    assert_eq!(
        report.files[4].result,
        ImportResult::NotCopied(Error::Changed.into())
    );
    world.phone.state().on_read = None;

    let plan = world.find();
    assert_eq!((names(&plan), plan.imported()), (vec!["5.jpg"], 9));
    assert_eq!(copied(&world.import(false)), ["5.jpg"]);
    assert_eq!(names(&world.find()), [""; 0]);
    assert_eq!(world.files()["5.jpg"], [55; 2500]);
    assert_eq!(world.files().len(), 10);
}

#[test]
fn unplugging_ends_the_import_and_the_rest_is_offered_again() {
    let world = World::new();
    for number in 1..=4_u8 {
        world.put(
            9 + u64::from(number),
            &format!("{number}.jpg"),
            number,
            &[number; 2500],
        );
    }
    world.phone.state().on_read = Some(Box::new(|state, _| state.broken |= state.reads.len() == 3));
    let report = world.import(false);
    assert_eq!(copied(&report), ["1.jpg", "2.jpg"]);
    let unplugged = PullError::from(Error::Disconnected);
    assert_eq!(report.ended, Some(unplugged.into()));
    assert_eq!(report.files.len(), 3);
    world.phone.state().on_read = None;
    assert_eq!(names(&world.find()), ["3.jpg", "4.jpg"]);
}

#[test]
fn a_full_disk_in_the_middle_loses_no_photo() {
    let world = World::new();
    world.put(10, "large.jpg", 1, &[1; 5000]);
    world.put(11, "small.jpg", 2, &[2; 500]);
    faults::FULL_AT.set(Some(2000));
    let report = world.import(false);
    faults::FULL_AT.set(None);
    assert_eq!(copied(&report), ["small.jpg"]);
    assert_eq!(names(&world.find()), ["large.jpg"]);

    // Too little space for all is noticed before anything is copied.
    faults::FREE.set(Some(4999));
    let error = world.try_import(&world.find(), true).unwrap_err();
    faults::FREE.set(None);
    let (needed, available) = (5000, 4999);
    let expected = PullError::NotEnoughSpace { needed, available };
    assert_eq!(error, expected.into());
    assert_eq!(world.files().len(), 1);
}

/// Otherwise all others would be copied again next time.
#[test]
fn nothing_more_is_copied_if_photos_can_not_be_remembered() {
    let world = World::new();
    world.put(10, "1.jpg", 1, b"first");
    world.put(11, "2.jpg", 2, b"second");
    let plan = world.find();
    // The third flush is that of the history, after those of the copy.
    faults::FAIL_FLUSH.set(Some((2, Errno::NOSPC)));
    let report = world.try_import(&plan, false).unwrap();
    assert!(matches!(
        report.ended,
        Some(ImportError::History(HistoryError::Disk { .. }))
    ));
    let is_remembered = false;
    let copy = "1.jpg".into();
    let expected = ImportResult::Copied {
        copy,
        is_remembered,
    };
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.files[0].result, expected);
    assert_eq!(names(&world.find()), ["1.jpg", "2.jpg"]);

    // Nor if that is known before.
    let path = world.history().path();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let error = world.try_import(&plan, false).unwrap_err();
    assert!(matches!(error, ImportError::History(_)));
    assert!(matches!(world.try_find(), Err(ImportError::History(_))));
    assert_eq!(world.files().len(), 1);
}

#[test]
fn a_new_photo_with_a_known_name_is_imported_too() {
    let world = World::new();
    world.put(10, "IMG_1.jpg", 1, b"old");
    let _ = world.import(false);
    // The phone was reset and counts from the beginning again. It has the same size.
    world.put(10, "IMG_1.jpg", 2, b"new");
    assert_eq!(copied(&world.import(false)), ["IMG_1 2.jpg"]);
    // Or it has the same date, because the clock was wrong.
    world.put(10, "IMG_1.jpg", 2, b"newer");
    // And one in another folder.
    {
        let mut state = world.phone.state();
        let folders = state.folders.get_mut(&Some(1)).unwrap();
        folders.push(folder(3, "Camera 2"));
        state.put(Some(3), 30, "IMG_1.jpg", Some(date(1, 0)), b"old");
    }
    let report = world.import(false);
    assert_eq!(copied(&report), ["IMG_1 3.jpg", "IMG_1 4.jpg"]);
    let mut contents: Vec<_> = world.files().into_values().collect();
    contents.sort();
    assert_eq!(contents, [&b"new"[..], b"newer", b"old", b"old"]);
    assert_eq!(world.find().imported(), 2);
}

/// Something with its name on the Mac doesn't mean that it was imported.
#[test]
fn a_file_that_is_there_already_is_neither_trusted_nor_replaced() {
    let world = World::new();
    world.put(10, "1.jpg", 1, b"photo");
    fs::write(world.mac().join("1.jpg"), b"other").unwrap();
    assert_eq!(copied(&world.import(false)), ["1 2.jpg"]);
    assert_eq!(world.files()["1.jpg"], b"other");
}

#[test]
fn a_photo_without_a_date_is_always_offered() {
    let world = World::new();
    world.phone.state().put(CAMERA, 10, "1.jpg", None, b"photo");
    for copy in ["1.jpg", "1 2.jpg"] {
        let report = world.import(true);
        assert_eq!(copied(&report), [copy]);
        let is_remembered = false;
        let copy = copy.into();
        let expected = ImportResult::Copied {
            copy,
            is_remembered,
        };
        assert_eq!(report.files[0].result, expected);
        assert_eq!(report.ended, None);
    }
}

#[test]
fn everything_in_the_camera_folder_is_found_with_what_belongs_to_it() {
    let world = World::new();
    {
        let mut state = world.phone.state();
        state.folders.insert(
            None,
            vec![
                folder(1, "DCIM"),
                folder(8, "Pictures"),
                folder(9, "Android"),
            ],
        );
        state.put(Some(8), 80, "drawing.jpg", Some(date(1, 0)), b"no");
        let folders = vec![
            folder(2, "Camera"),
            folder(3, "100ANDRO"),
            folder(4, ".thumbnails"),
        ];
        state.folders.insert(Some(1), folders);
        state.put(Some(4), 40, "1.jpg", Some(date(1, 0)), b"no");
        state.put(Some(3), 30, "IMG_1.jpg", Some(date(9, 0)), b"other");
        for (id, name, second) in [
            (10, "IMG_1.jpg", 5),
            (11, "IMG_1.DNG", 6),
            (12, "img_1.jpg.xmp", 59),
            (13, "video.MP4", 0),
            (14, "notes.txt", 0),
            (15, ".pending-1-2.mp4", 0),
        ] {
            state.put(
                CAMERA,
                id,
                name,
                Some(date(if id == 12 { 20 } else { 3 }, second)),
                b"x",
            );
        }
        state.put(Some(2), 16, "a/b.jpg", Some(date(3, 0)), b"x");
    }
    let plan = world.find();
    assert_eq!(
        names(&plan),
        [
            "video.MP4",
            "IMG_1.DNG",
            "IMG_1.jpg",
            "img_1.jpg.xmp",
            "IMG_1.jpg"
        ]
    );
    assert_eq!((plan.photos(), plan.videos()), (3, 1));
    assert_eq!(plan.items()[3].kind, ImportKind::Related);
    assert_eq!(plan.other_files(), 1);
    // A path can't lead to this one.
    let [incomplete] = plan.incomplete_folders() else {
        panic!("{:?}", plan.incomplete_folders());
    };
    assert_eq!(incomplete.reason, PullError::NameNotAllowed);

    let report = world.try_import(&plan, true).unwrap();
    assert_eq!(
        copied(&report),
        [
            "2026-07-03/video.MP4",
            "2026-07-03/IMG_1.DNG",
            "2026-07-03/IMG_1.jpg",
            "2026-07-03/img_1.jpg.xmp",
            "2026-07-09/IMG_1.jpg"
        ]
    );
    // What is left of a group gets into the same folder.
    world.put(17, "IMG_1.aae", 21, b"x");
    assert_eq!(copied(&world.import(true)), ["2026-07-03/IMG_1.aae"]);
}

/// Dates come from the phone, and folders get their names from them.
#[test]
fn an_impossible_date_makes_no_folder() {
    let world = World::new();
    for (id, day) in [(10, (0, 0, 0)), (11, (2026, 2, 30)), (12, (60_000, 1, 1))] {
        let date = Some(DateTime::new(day, (99, 99, 99), Some(-999)));
        let mut state = world.phone.state();
        state.put(CAMERA, id, &format!("{id}.jpg"), date, b"x");
    }
    assert_eq!(copied(&world.import(true)), ["10.jpg", "11.jpg", "12.jpg"]);
    assert_eq!(names(&world.find()), [""; 0]);
}

#[test]
fn a_folder_that_can_not_be_read_is_reported() {
    let world = World::new();
    world.put(10, "1.jpg", 1, b"x");
    {
        let mut state = world.phone.state();
        let items = state.folders.get_mut(&CAMERA).unwrap();
        items.push(Item::Unreadable);
        // One that the phone doesn't list although it says that it is there.
        let folders = state.folders.get_mut(&Some(1)).unwrap();
        folders.push(folder(7, "Gone"));
    }
    let plan = world.find();
    assert_eq!(names(&plan), ["1.jpg"]);
    let reasons = plan.incomplete_folders().iter();
    let reasons: Vec<_> = reasons.map(|folder| folder.reason.clone()).collect();
    assert_eq!(reasons.len(), 2);
    assert!(reasons.contains(&PullError::Unreadable { count: 1 }));

    // A locked phone isn't one without new photos.
    world.phone.state().locked = true;
    let locked = PullError::from(Error::NotReady);
    assert_eq!(world.try_find().err(), Some(locked.into()));
    world.phone.state().locked = false;
    // Nor is one without a camera folder a problem.
    world.phone.state().folders.insert(None, Vec::new());
    assert_eq!(names(&world.find()), [""; 0]);
    assert!(world.find().incomplete_folders().is_empty());
}

#[test]
fn a_plan_from_before_a_new_connection_is_refused() {
    let world = World::new();
    world.put(10, "1.jpg", 1, b"x");
    let plan = world.find();
    world.phone.state().storage = Some(StorageId(5));
    let error = world.try_import(&plan, false).unwrap_err();
    assert_eq!(error, PullError::from(Error::Changed).into());
    assert!(world.files().is_empty());
}

#[test]
fn an_interrupted_video_continues() {
    let world = World::new();
    world.put(10, "1.mp4", 1, &vec![7; 3_000_000]);
    world.phone.state().on_read = Some(Box::new(|state, at| state.broken |= at >= 2_000_000));
    assert_eq!(copied(&world.import(true)), [""; 0]);
    world.phone.state().on_read = None;
    let plan = world.find();
    let into = MacFolder::open(&world.mac()).unwrap();
    let target = ImportTarget {
        into: &into,
        by_day: true,
    };
    // Only for the rest.
    assert!(plan.space(target).unwrap().needed() <= 1_000_000);
    world.phone.state().reads.clear();
    assert_eq!(copied(&world.import(true)), ["2026-07-01/1.mp4"]);
    assert!(world.phone.state().reads[0] > 0);
}

/// Two phones without a serial number get their ID from the USB port.
#[test]
fn another_phone_at_the_same_port_is_told_apart_by_its_photos() {
    let world = World::new();
    world.put(10, "IMG_1.jpg", 1, b"first phone");
    let _ = world.import(false);
    // The same model, with a photo of its own that has the same name.
    world.put(10, "IMG_1.jpg", 2, b"other phone");
    assert_eq!(names(&world.find()), ["IMG_1.jpg"]);
    // Another model could even have one from the same second.
    world.put(10, "IMG_1.jpg", 1, b"third phone");
    assert_eq!(names(&world.find()), [""; 0]);
    let history = world.history();
    let (session, stop) = (world.session(), Stop::new());
    let plan = history.find_new(&session, Some("Other"), &stop);
    assert_eq!(names(&block_on(plan).unwrap()), ["IMG_1.jpg"]);
}
