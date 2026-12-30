// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use futures_executor::block_on;

use super::*;
use crate::DeviceManager;
use crate::fake::{FakePhone, STORAGE, folder};
use crate::transport::{Item, ObjectId};

const TIME: Duration = Duration::from_secs(10);

fn date(year: u16) -> DateTime {
    DateTime::new((year, 6, 1), (12, 0, 0), None)
}

fn path(path: &str) -> DevicePath {
    DevicePath::new(path).unwrap()
}

fn sized(id: u64, name: &str, size: u64, modified: Option<DateTime>) -> Item {
    let name = name.into();
    let kind = EntryKind::File { size };
    let entry = Entry {
        name,
        kind,
        modified,
    };
    Item::Known(ObjectId(id), entry)
}

/// A phone with some of everything.
fn phone() -> FakePhone {
    let phone = FakePhone::default();
    let folders = [
        (
            None,
            vec![
                folder(1, "Android"),
                folder(2, "DCIM"),
                folder(3, "download"),
                sized(10, "notes.txt", 5, None),
            ],
        ),
        (Some(1), vec![sized(11, "game.obb", 1000, Some(date(2020)))]),
        (
            Some(2),
            vec![
                folder(4, "Screenshots"),
                sized(12, "a.JPG", 30, Some(date(2026))),
                sized(13, ".trashed-b.mp4", 500, Some(date(2024))),
            ],
        ),
        (
            Some(3),
            vec![
                sized(14, "song.mp3", 70, Some(date(1980))),
                sized(15, ".hidden", 7, Some(date(2025))),
            ],
        ),
        (Some(4), vec![sized(16, "s.png", 30, Some(date(2025)))]),
    ];
    phone.state().folders.extend(folders);
    phone
}

fn connect(phone: &FakePhone) -> Arc<Session> {
    let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
    block_on(manager.open(&FakePhone::id())).unwrap()
}

/// Waits for a state, and fails instead of hanging.
fn wait_for(usage: &StorageUsage, wanted: &UsageState) -> UsageSnapshot {
    let start = Instant::now();
    loop {
        let snapshot = usage.snapshot();
        if snapshot.state == *wanted {
            return snapshot;
        }
        assert!(start.elapsed() < TIME, "{:?}", snapshot.state);
        thread::sleep(Duration::from_millis(1));
    }
}

fn read(phone: &FakePhone) -> (StorageUsage, UsageSnapshot) {
    let usage = StorageUsage::new(STORAGE);
    usage.read(&connect(phone));
    let snapshot = wait_for(&usage, &UsageState::Complete);
    (usage, snapshot)
}

fn amounts(snapshot: &UsageSnapshot) -> [(u64, u64); 6] {
    snapshot
        .types
        .map(|(_, amount)| (amount.count, amount.size))
}

fn names(files: &UsageFiles) -> Vec<String> {
    let files = files.files.iter();
    files.map(|file| file.path.to_string()).collect()
}

const ALL: [(u64, u64); 6] = [(2, 60), (1, 500), (1, 70), (1, 5), (1, 1000), (1, 7)];

#[test]
fn everything_is_counted_by_its_type() {
    let (_usage, snapshot) = read(&phone());
    assert_eq!(
        snapshot.types.map(|(file_type, _)| file_type),
        FileType::ALL
    );
    assert_eq!(amounts(&snapshot), ALL);
    assert_eq!((snapshot.size(), snapshot.unreadable), (1642, 0));
    // What is left are apps and the system.
    let storage = |capacity, free| Storage {
        id: STORAGE,
        name: String::new(),
        removable: false,
        capacity,
        free,
    };
    assert_eq!(snapshot.rest(&storage(10_000, 3000)), 5358);
    // Phones round, or a file has disappeared by now.
    assert_eq!(snapshot.rest(&storage(10_000, 9000)), 0);
    assert_eq!(snapshot.rest(&storage(0, 9000)), 0);
}

#[test]
fn types_come_from_the_end_of_the_name() {
    for (name, file_type) in [
        ("a.heic", FileType::Photo),
        ("a.MP4", FileType::Video),
        ("a.b.flac", FileType::Music),
        ("a.pdf", FileType::Document),
        ("a.apk", FileType::Archive),
        ("a.bin", FileType::Other),
        ("mp3", FileType::Other),
        (".zip", FileType::Other),
        ("", FileType::Other),
    ] {
        assert_eq!(FileType::of(name), file_type, "{name}");
    }
}

#[test]
fn the_largest_files_that_fit_come_first() {
    let (usage, _) = read(&phone());
    let all = usage.files(&UsageFilter::default(), 3);
    assert_eq!(
        names(&all),
        [
            "/Android/game.obb",
            "/DCIM/.trashed-b.mp4",
            "/download/song.mp3"
        ]
    );
    let expected = Amount {
        count: 7,
        size: 1642,
    };
    assert_eq!(all.all, expected);
    // The same size: by their place.
    let file_type = Some(FileType::Photo);
    let photos = usage.files(
        &UsageFilter {
            file_type,
            ..UsageFilter::default()
        },
        9,
    );
    assert_eq!(names(&photos), ["/DCIM/a.JPG", "/DCIM/Screenshots/s.png"]);
    assert_eq!(photos.files[0].modified, Some(date(2026)));

    let show = |filter: UsageFilter| names(&usage.files(&filter, 9));
    let at_least = |at_least| UsageFilter {
        at_least,
        ..UsageFilter::default()
    };
    assert_eq!(show(at_least(500)).len(), 2);
    assert_eq!(show(at_least(501)).len(), 1);
    let place = |place| UsageFilter {
        place: Some(place),
        ..UsageFilter::default()
    };
    let downloads = show(place(UsagePlace::Downloads));
    assert_eq!(downloads, ["/download/song.mp3", "/download/.hidden"]);
    let screenshots = show(place(UsagePlace::Screenshots));
    assert_eq!(screenshots, ["/DCIM/Screenshots/s.png"]);
    // Neither those without a date nor those from a clock that was never set.
    let old = show(UsageFilter {
        unchanged_since: Some(date(2025)),
        ..UsageFilter::default()
    });
    assert_eq!(old, ["/Android/game.obb", "/DCIM/.trashed-b.mp4"]);
}

/// A copy has the phone for itself, and afterwards the reading goes on.
#[test]
fn copies_go_first() {
    let phone = phone();
    let session = connect(&phone);
    let usage = StorageUsage::new(STORAGE);
    let copy = session.traffic.copy();
    usage.read(&session);
    wait_for(&usage, &UsageState::GivesWay);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(phone.state().lists, 0);
    // It can be stopped meanwhile.
    usage.pause();
    assert_eq!(usage.snapshot().state, UsageState::Paused);
    usage.read(&session);
    wait_for(&usage, &UsageState::GivesWay);
    drop(copy);
    let snapshot = wait_for(&usage, &UsageState::Complete);
    assert_eq!(amounts(&snapshot), ALL);
}

#[test]
fn other_requests_go_first() {
    let phone = phone();
    let session = connect(&phone);
    let usage = StorageUsage::new(STORAGE);
    let asking = crate::session::Running::new(&session.requests);
    usage.read(&session);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(phone.state().lists, 0);
    drop(asking);
    wait_for(&usage, &UsageState::Complete);
}

/// Nothing is missing afterwards, and nothing counts twice, wherever it was stopped.
#[test]
fn it_can_be_stopped_anywhere() {
    let phone = phone();
    {
        let mut state = phone.state();
        let photo = |id| sized(id, &format!("{id}.jpg"), 1, None);
        let photos = state.folders.get_mut(&Some(2)).unwrap();
        photos.extend((100..1100).map(photo));
    }
    let session = connect(&phone);
    let usage = StorageUsage::new(STORAGE);
    phone.state().stuck_after = Some(500);
    usage.read(&session);
    let start = Instant::now();
    // It appears while it is being read.
    while usage.snapshot().types[0].1.count < 300 {
        assert!(start.elapsed() < TIME);
    }
    usage.pause();
    let paused = usage.snapshot();
    assert_eq!(paused.types[0].1.count, 0);
    phone.state().stuck_after = None;
    thread::sleep(Duration::from_millis(50));
    assert_eq!(usage.snapshot(), paused);
    // Also with a new connection.
    session.abandon();
    let session = connect(&phone);
    usage.read(&session);
    let snapshot = wait_for(&usage, &UsageState::Complete);
    let mut expected = ALL;
    expected[0] = (1002, 1060);
    assert_eq!(amounts(&snapshot), expected);

    for _ in 0..30 {
        let usage = StorageUsage::new(STORAGE);
        for _ in 0..10 {
            usage.read(&session);
            usage.pause();
            thread::yield_now();
        }
        usage.read(&session);
        usage.read(&session);
        let snapshot = wait_for(&usage, &UsageState::Complete);
        assert_eq!(amounts(&snapshot), expected);
    }
}

#[test]
fn a_lost_phone_goes_on_where_it_was() {
    let phone = phone();
    let session = connect(&phone);
    let usage = StorageUsage::new(STORAGE);
    phone.state().locked = true;
    usage.read(&session);
    wait_for(&usage, &UsageState::Failed(Error::NotReady));
    phone.state().locked = false;
    phone.state().list_error = Some(Error::Disconnected);
    usage.read(&session);
    wait_for(&usage, &UsageState::Failed(Error::Disconnected));
    phone.state().list_error = None;
    usage.read(&connect(&phone));
    let snapshot = wait_for(&usage, &UsageState::Complete);
    assert_eq!(amounts(&snapshot), ALL);
}

/// Otherwise it would seem to be full of apps.
#[test]
fn a_locked_phone_is_not_an_empty_one() {
    let phone = FakePhone::default();
    phone.state().folders.insert(None, Vec::new());
    let session = connect(&phone);
    phone.state().storages_error = Some(Error::NotReady);
    let usage = StorageUsage::new(STORAGE);
    usage.read(&session);
    wait_for(&usage, &UsageState::Failed(Error::NotReady));
}

/// The old connection may never answer.
#[test]
fn a_new_connection_replaces_one_that_hangs() {
    let phone = phone();
    let session = connect(&phone);
    let usage = StorageUsage::new(STORAGE);
    phone.state().stuck = true;
    usage.read(&session);
    let start = Instant::now();
    while !session.is_asked() {
        assert!(start.elapsed() < TIME);
    }
    // Another phone, so that the first one keeps hanging.
    let other = self::phone();
    let new = connect(&other);
    // Doing it twice changes nothing.
    usage.read(&new);
    usage.read(&new);
    let snapshot = wait_for(&usage, &UsageState::Complete);
    assert_eq!(amounts(&snapshot), ALL);
    phone.state().stuck = false;
}

/// They belong to other apps, so they are a part of the rest.
#[test]
fn closed_folders_are_no_problem() {
    let phone = phone();
    phone.state().list_error = Some(Error::AccessDenied);
    let (_, snapshot) = read(&phone);
    assert_eq!((snapshot.size(), snapshot.unreadable), (0, 0));
}

#[test]
fn what_cannot_be_read_is_counted_once() {
    let phone = phone();
    {
        let mut state = phone.state();
        let top = state.folders.get_mut(&None).unwrap();
        top.push(Item::Unreadable);
        top.push(folder(5, "a/b"));
        top.push(sized(17, "c/d", 9, None));
    }
    let (usage, snapshot) = read(&phone);
    assert_eq!(snapshot.unreadable, 2);
    // Its size counts, but there is no path to it.
    assert_eq!(amounts(&snapshot)[5], (2, 16));
    let files = usage.files(&UsageFilter::default(), 99);
    assert_eq!((files.files.len(), files.all.count), (7, 8));
}

#[test]
fn a_folder_that_changes_is_read_again() {
    let phone = phone();
    {
        let mut state = phone.state();
        let mut later = state.folders.clone();
        later.remove(&Some(3));
        let top = later.get_mut(&None).unwrap();
        top.retain(|item| !matches!(item, Item::Known(ObjectId(3), _)));
        state.folders_later = Some(later);
    }
    let (_, snapshot) = read(&phone);
    // The folder for downloads is gone before it was read.
    let expected = [(2, 60), (1, 500), (0, 0), (1, 5), (1, 1000), (0, 0)];
    assert_eq!(amounts(&snapshot), expected);
    assert_eq!(snapshot.unreadable, 0);
}

#[test]
fn what_was_deleted_is_forgotten() {
    let (usage, before) = read(&phone());
    usage.forget(&path("/DCIM/Screenshots"));
    usage.forget(&path("/download/song.mp3"));
    // Neither was there.
    usage.forget(&path("/DCI"));
    usage.forget(&path("/a.JPG"));
    let snapshot = usage.snapshot();
    assert_ne!(snapshot.revision, before.revision);
    let expected = [(1, 30), (1, 500), (0, 0), (1, 5), (1, 1000), (1, 7)];
    assert_eq!(amounts(&snapshot), expected);
    usage.forget(&path("/DCIM"));
    assert_eq!(amounts(&usage.snapshot())[..2], [(0, 0), (0, 0)]);
    assert_eq!(usage.files(&UsageFilter::default(), 9).all.count, 3);
}

/// Everybody who waits hears about it.
#[test]
fn changes_are_reported() {
    let phone = phone();
    let usage = Arc::new(StorageUsage::new(STORAGE));
    let first = block_on(usage.next(0));
    let waiting = [0, 1].map(|_| {
        let usage = Arc::clone(&usage);
        thread::spawn(move || {
            let mut revision = first.revision;
            loop {
                let snapshot = block_on(usage.next(revision));
                assert_ne!(snapshot.revision, revision);
                if snapshot.state == UsageState::Complete {
                    return;
                }
                revision = snapshot.revision;
            }
        })
    });
    usage.read(&connect(&phone));
    for thread in waiting {
        thread.join().unwrap();
    }
}

#[test]
fn sizes_that_a_phone_makes_up_do_no_harm() {
    let phone = FakePhone::default();
    let top = vec![
        sized(1, "a.bin", u64::MAX, None),
        sized(2, "b.bin", u64::MAX, None),
        sized(3, "c.jpg", u64::MAX, None),
    ];
    phone.state().folders.insert(None, top);
    let (usage, snapshot) = read(&phone);
    assert_eq!(snapshot.size(), u64::MAX);
    assert_eq!(amounts(&snapshot)[5], (2, u64::MAX));
    for name in ["/a.bin", "/b.bin", "/c.jpg"] {
        usage.forget(&path(name));
    }
    assert_eq!(usage.snapshot().size(), 0);
}

/// A phone with very many files. Run it with `--ignored --nocapture --release` to see the times.
#[test]
#[ignore = "measures"]
fn many_files() {
    let phone = FakePhone::default();
    {
        let mut state = phone.state();
        let top = (1..=300).map(|id| folder(id, &format!("folder {id}")));
        state.folders.insert(None, top.collect());
        for id in 1..=300_u64 {
            let file = |n: u64| {
                let size = (id * n * 7919) % 5_000_000;
                sized(
                    id * 10_000 + n,
                    &format!("IMG_{n:08}.jpg"),
                    size,
                    Some(date(2025)),
                )
            };
            state
                .folders
                .insert(Some(id), (0..1000).map(file).collect());
        }
    }
    let start = Instant::now();
    let (usage, _) = read(&phone);
    println!("300,000 files read in {:?}", start.elapsed());
    let start = Instant::now();
    let files = usage.files(&UsageFilter::default(), 1000);
    println!("the largest {} in {:?}", files.files.len(), start.elapsed());
}
