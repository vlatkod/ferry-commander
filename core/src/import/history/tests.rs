// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::StorageId;
use crate::mac_folder::faults;
use crate::steps::Hooks;

const DATE: DateTime = DateTime {
    year: 2026,
    month: 7,
    day: 1,
    hour: 12,
    minute: 30,
    second: 5,
    utc_offset_minutes: None,
};

fn storage(name: &str) -> Storage {
    Storage {
        id: StorageId(1),
        name: name.into(),
        removable: false,
        capacity: 100,
        free: 1,
        shares: crate::Shares::AllFiles,
    }
}

fn place(device: &str, model: Option<&str>) -> Place {
    let device = DeviceId::new(device.into());
    Place::new(
        &device,
        model.map(String::from).as_ref(),
        &storage("Internal"),
    )
}

fn phone() -> Place {
    place("18d1:SERIAL", Some("Pixel"))
}

fn photo(number: usize) -> Photo {
    Photo::new(format!("/DCIM/IMG_{number}.jpg"), 100, Some(DATE)).unwrap()
}

/// A history with these photos.
fn history(count: usize) -> (tempfile::TempDir, ImportHistory) {
    let folder = tempfile::tempdir().unwrap();
    let history = ImportHistory::new(folder.path());
    for number in 0..count {
        history.add(&phone(), &photo(number)).unwrap();
    }
    (folder, history)
}

/// Which of the first photos another app would find in the file.
fn known(folder: &Path, count: usize) -> Vec<usize> {
    try_known(folder, count).unwrap().0
}

fn try_known(folder: &Path, count: usize) -> Result<(Vec<usize>, bool), HistoryError> {
    let place = phone();
    let photos: Vec<_> = (0..count).map(|n| (&place, Some(photo(n)))).collect();
    let (known, is_damaged) = ImportHistory::new(folder).contains(&photos)?;
    let known = known.iter().enumerate().filter(|(_, known)| **known);
    Ok((known.map(|(number, _)| number).collect(), is_damaged))
}

fn aside(history: &ImportHistory) -> PathBuf {
    history.path().with_file_name(format!("{NAME}.damaged-1"))
}

#[test]
fn only_the_same_version_of_a_photo_on_the_same_storage_counts() {
    let (_folder, history) = history(1);
    let contains = |place: &Place, photo: Option<Photo>| {
        let (known, _) = history.contains(&[(place, photo)]).unwrap();
        known[0]
    };
    let photo = |path: &str, size, date| Photo::new(path.into(), size, date);
    let path = "/DCIM/IMG_0.jpg";
    assert!(contains(&phone(), photo(path, 100, Some(DATE))));
    // A phone that doesn't tell its model once.
    assert!(contains(
        &place("18d1:SERIAL", None),
        photo(path, 100, Some(DATE))
    ));

    let later = DateTime { second: 6, ..DATE };
    let elsewhere = DateTime {
        utc_offset_minutes: Some(0),
        ..DATE
    };
    for other in [
        photo("/DCIM/IMG_0.JPG", 100, Some(DATE)),
        photo("/DCIM/Camera/IMG_0.jpg", 100, Some(DATE)),
        photo(path, 101, Some(DATE)),
        photo(path, 100, Some(later)),
        photo(path, 100, Some(elsewhere)),
        photo(path, 100, None),
    ] {
        assert!(!contains(&phone(), other.clone()), "{other:?}");
    }
    let device = DeviceId::new("18d1:SERIAL".into());
    let model = Some("Pixel".to_owned());
    let on = |storage| Place::new(&device, model.as_ref(), &storage);
    let internal = storage("Internal");
    for other in [
        place("18d1:OTHER", Some("Pixel")),
        place("18d1:SERIAL", Some("Galaxy")),
        on(storage("Card")),
        on(Storage {
            capacity: 101,
            ..internal.clone()
        }),
        on(Storage {
            removable: true,
            ..internal
        }),
    ] {
        assert!(!contains(&other, photo(path, 100, Some(DATE))), "{other:?}");
    }
}

/// Other versions of the apps have to understand this. If it changes, their photos are offered
/// again, or worse.
#[test]
fn the_format_stays_the_same() {
    let (_folder, history) = history(1);
    let expected = concat!(
        r#"1 80a576281c255107 {"device":"18d1:SERIAL","model":"Pixel","storage":"Internal","#,
        r#""removable":false,"capacity":100,"path":"/DCIM/IMG_0.jpg","size":100,"#,
        r#""modified":"2026-07-01T12:30:05"}"#,
        "\n"
    );
    // Version 1.0 has written exactly this.
    let line = Line::new(&phone(), &photo(0), None).text().unwrap();
    assert_eq!(line, expected);
    let written = fs::read_to_string(history.path()).unwrap();
    let (_, json) = written.rsplit_once(' ').unwrap();
    let start = expected.rsplit_once(' ').unwrap().1.trim_end();
    let start = start.strip_suffix('}').unwrap();
    assert!(
        json.starts_with(&format!("{start},\"imported\":")),
        "{json}"
    );
}

fn paired(number: u8) -> DeviceId {
    DeviceId::paired([number; 16])
}

fn same() -> SamePhone {
    SamePhone::Yes {
        cable: DeviceId::new("18d1:SERIAL".into()),
        model: Some("Pixel".into()),
    }
}

/// SAME-6. The reader is the one of version 1.0, which must not change.
#[test]
fn version_1_0_still_reads_a_history_with_answers() {
    let (_folder, history) = history(3);
    history.set_same_phone(&paired(1), &same()).unwrap();
    let wifi = Place::new(&paired(1), None, &storage("Phone"));
    history.add(&wifi, &photo(7)).unwrap();
    history.set_same_phone(&paired(1), &SamePhone::No).unwrap();
    history
        .set_same_phone(&paired(1), &SamePhone::Unknown)
        .unwrap();
    history.add(&phone(), &photo(3)).unwrap();
    let file = fs::read(history.path()).unwrap();
    let lines: Vec<_> = file.split_inclusive(|byte| *byte == b'\n').collect();
    let mut found = Vec::new();
    for line in &lines {
        match version_1_0::read_line(line) {
            version_1_0::Found::Photo(photo) => found.push((photo.device, photo.path)),
            // Left alone, also when it repairs the file.
            version_1_0::Found::Other => {}
            version_1_0::Found::Newer | version_1_0::Found::Bad => panic!("it can't go on"),
        }
    }
    let path = |number: usize| format!("/DCIM/IMG_{number}.jpg");
    let cable = "18d1:SERIAL".to_owned();
    let expected = [
        (cable.clone(), path(0)),
        (cable.clone(), path(1)),
        (cable.clone(), path(2)),
        (paired(1).key().to_owned(), path(7)),
        (cable, path(3)),
    ];
    assert_eq!((lines.len(), &found[..]), (8, &expected[..]));
}

/// The code of version 1.0 that reads a line.
mod version_1_0 {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[allow(dead_code, reason = "they have to be there")]
    pub(super) struct Line {
        pub(super) device: String,
        model: Option<String>,
        storage: String,
        removable: bool,
        capacity: u64,
        pub(super) path: String,
        size: u64,
        modified: String,
    }

    pub(super) enum Found {
        Photo(Line),
        Other,
        Newer,
        Bad,
    }

    fn stable_hash(text: &str) -> u64 {
        text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    pub(super) fn read_line(line: &[u8]) -> Found {
        let parts = || {
            let line = std::str::from_utf8(line).ok()?.strip_suffix('\n')?;
            let (format, rest) = line.split_once(' ')?;
            let (hash, json) = rest.split_once(' ')?;
            let is_whole = hash == format!("{:016x}", stable_hash(&format!("{format} {json}")));
            is_whole.then_some((format.parse::<u32>().ok()?, json))
        };
        match parts() {
            None => Found::Bad,
            Some((format, _)) if format > 1 => Found::Newer,
            Some((_, json)) => serde_json::from_str(json).map_or(Found::Other, Found::Photo),
        }
    }
}

#[test]
fn the_last_answer_counts_and_survives_a_repair() {
    let (folder, history) = history(1);
    let answers = || ImportHistory::new(folder.path()).same_phones().unwrap();
    assert_eq!(answers(), []);
    history.set_same_phone(&paired(1), &SamePhone::No).unwrap();
    history.set_same_phone(&paired(2), &SamePhone::No).unwrap();
    history.set_same_phone(&paired(1), &same()).unwrap();
    let size = fs::metadata(history.path()).unwrap().len();
    // Saying it again adds nothing.
    history.set_same_phone(&paired(1), &same()).unwrap();
    assert_eq!(fs::metadata(history.path()).unwrap().len(), size);
    let expected = [(paired(1), same()), (paired(2), SamePhone::No)];
    assert_eq!(answers(), expected);
    history.add(&phone(), &photo(2)).unwrap();

    // Damaged in the middle. The answer before it counts again, because it offers everything.
    let file = fs::read_to_string(history.path()).unwrap();
    fs::write(
        history.path(),
        file.replace(r#""answer":"same""#, r#""answer":"sane""#),
    )
    .unwrap();
    let history = ImportHistory::new(folder.path());
    history.add(&phone(), &photo(1)).unwrap();
    assert!(aside(&history).exists());
    assert_eq!(known(folder.path(), 3), [0, 1, 2]);
    let no = |number| (paired(number), SamePhone::No);
    assert_eq!(answers(), [no(1), no(2)]);
}

#[test]
fn an_answer_that_makes_no_sense_links_nothing() {
    let (_folder, history) = history(1);
    let cable = |key: &str| SamePhone::Yes {
        cable: DeviceId::new(key.into()),
        model: None,
    };
    let serial = DeviceId::new("18d1:SERIAL".into());
    history
        .set_same_phone(&serial, &cable("18d1:OTHER"))
        .unwrap();
    history
        .set_same_phone(&paired(1), &cable("port:1"))
        .unwrap();
    history
        .set_same_phone(&paired(1), &cable(paired(2).key()))
        .unwrap();
    assert_eq!(history.same_phones().unwrap(), []);
    // The same in the file.
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(history.path())
        .unwrap();
    for json in [
        r#"{"paired":"18d1:SERIAL","answer":"different"}"#,
        r#"{"paired":"wifi:1","answer":"same","cable":"wifi:2"}"#,
        r#"{"paired":"wifi:1","answer":"same"}"#,
        r#"{"paired":"wifi:1","answer":"perhaps"}"#,
    ] {
        file.write_all(line(1, json).as_bytes()).unwrap();
    }
    assert_eq!(history.same_phones().unwrap(), []);
}

/// SAME-7
#[test]
fn phones_of_the_same_model_are_listed_with_their_last_import() {
    let (_folder, history) = history(2);
    let old = place("18d1:OLD", Some("Pixel"));
    // Version 1.0 didn't note when.
    let line = Line::new(&old, &photo(1), None).text().unwrap();
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(history.path())
        .unwrap();
    file.write_all(line.as_bytes()).unwrap();
    for (key, model) in [
        ("04e8:S1", Some("SAMSUNG_Android")),
        ("04e8:S2", None),
        ("18d1:NEW", Some("Pixel 9")),
        ("port:1", Some("Pixel")),
        (paired(3).key(), Some("Pixel")),
    ] {
        history.add(&place(key, model), &photo(1)).unwrap();
    }
    let phones = |model| {
        let phones = history.known_phones(Some(model)).unwrap();
        let mut keys: Vec<_> = phones.iter().map(|p| p.id.key().to_owned()).collect();
        // Those that say nothing about their model can be any.
        keys.retain(|key| !key.starts_with("04e8"));
        (keys, phones)
    };
    let (keys, all) = phones("Pixel");
    assert_eq!(keys, ["18d1:SERIAL", "18d1:OLD"]);
    assert_eq!(all.len(), 4);
    let old = all
        .iter()
        .find(|phone| phone.id.key() == "18d1:OLD")
        .unwrap();
    assert_eq!(
        (old.photos, old.last_import, old.newest_photo),
        (1, None, Some(DATE))
    );
    assert_eq!(phones("SM-G991B").0, [""; 0]);
    assert_eq!(phones("SM-G991B").1.len(), 2);
    assert_eq!(history.known_phones(None).unwrap(), []);
}

#[test]
fn dates_of_two_connections_are_compared_carefully() {
    let date = |hour, minute, second, zone| DateTime {
        hour,
        minute,
        second,
        utc_offset_minutes: zone,
        ..DATE
    };
    let wall = date(12, 30, 5, None);
    for (other, itself, card) in [
        (date(12, 30, 5, Some(120)), true, true),
        (date(11, 30, 5, Some(60)), true, true),
        (date(18, 15, 5, Some(345)), true, true),
        (date(12, 30, 7, Some(120)), false, true),
        (date(12, 45, 3, Some(0)), false, true),
        (date(12, 30, 8, Some(120)), false, false),
        (date(12, 37, 5, Some(120)), false, false),
        // Without a zone, both come from the cable.
        (date(13, 30, 5, None), false, false),
    ] {
        for (a, b) in [(wall, other), (other, wall)] {
            assert_eq!(
                (a.can_be(b, false), a.can_be(b, true)),
                (itself, card),
                "{other:?}"
            );
        }
    }
    // Two exact dates are the same moment or not.
    assert!(date(12, 0, 0, Some(120)).can_be(date(10, 0, 0, Some(0)), false));
    assert!(!date(12, 0, 0, Some(120)).can_be(date(12, 0, 0, Some(0)), true));
    // 14 hours are the most.
    let day = |day, hour| DateTime {
        day,
        ..date(hour, 30, 5, Some(0))
    };
    assert!(wall.can_be(day(2, 2), false));
    assert!(!wall.can_be(day(2, 3), false));
    // There is no such date.
    let never = DateTime { month: 13, ..wall };
    assert!(!never.can_be(wall, true));
    assert_eq!(
        read_date("2026-07-01T12:30:05+120"),
        Some(date(12, 30, 5, Some(120)))
    );
    for text in [
        "",
        "2026-07-01",
        "2026-07-01T12:30:05Z",
        "ü026-07-01T12:30:05",
    ] {
        assert_eq!(read_date(text), None, "{text}");
    }
}

#[test]
fn a_photo_is_only_added_once() {
    let (folder, history) = history(3);
    let len = fs::metadata(history.path()).unwrap().len();
    for number in 0..3 {
        history.add(&phone(), &photo(number)).unwrap();
        ImportHistory::new(folder.path())
            .add(&phone(), &photo(number))
            .unwrap();
    }
    assert_eq!(fs::metadata(history.path()).unwrap().len(), len);
}

#[test]
fn a_line_that_was_cut_off_is_no_photo_and_does_not_harm_the_next_one() {
    let (folder, history) = history(3);
    let all = fs::read(history.path()).unwrap();
    for len in 0..all.len() {
        fs::write(history.path(), &all[..len]).unwrap();
        let count = all[..len].split(|byte| *byte == b'\n').count() - 1;
        let expected: Vec<_> = (0..count).collect();
        assert_eq!(try_known(folder.path(), 3), Ok((expected, false)), "{len}");
        // A power failure can leave zeros too.
        let mut zeros = all[..len].to_vec();
        zeros.resize(len + 1000, 0);
        fs::write(history.path(), zeros).unwrap();

        ImportHistory::new(folder.path())
            .add(&phone(), &photo(2))
            .unwrap();
        let text = fs::read_to_string(history.path()).unwrap();
        assert!(text.ends_with('\n') && !text.contains('\0'), "{len}");
        let expected: Vec<_> = (0..count).chain([2]).collect();
        assert_eq!(try_known(folder.path(), 3), Ok((expected, false)), "{len}");
        assert!(!aside(&history).exists());
    }
}

#[test]
fn a_damaged_file_is_kept_and_only_its_unreadable_photos_are_forgotten() {
    let (folder, history) = history(4);
    let mut bytes = fs::read(history.path()).unwrap();
    let second = bytes.iter().position(|byte| *byte == b'\n').unwrap() + 60;
    bytes[second] ^= 1;
    fs::write(history.path(), &bytes).unwrap();
    assert_eq!(try_known(folder.path(), 4), Ok((vec![0, 2, 3], true)));
    // Looking changes nothing.
    assert_eq!(fs::read(history.path()).unwrap(), bytes);
    assert!(!aside(&history).exists());

    // This one has read the file before it was damaged.
    history.add(&phone(), &photo(9)).unwrap();
    let other = ImportHistory::new(folder.path());
    other.add(&phone(), &photo(8)).unwrap();
    let kept = fs::read(aside(&history)).unwrap();
    assert!(kept.starts_with(&bytes));
    assert_eq!(
        try_known(folder.path(), 10),
        Ok((vec![0, 2, 3, 8, 9], false))
    );
    // The first app goes on with the new file.
    history.add(&phone(), &photo(1)).unwrap();
    let all = vec![0, 1, 2, 3, 8, 9];
    assert_eq!(try_known(folder.path(), 10), Ok((all, false)));
}

#[test]
fn a_file_with_something_else_in_it_is_kept() {
    for garbage in [
        vec![0; 3_000_000],
        b"a\nb\nc\n".to_vec(),
        vec![b'x'; 10_000],
    ] {
        let (folder, history) = history(0);
        history.check_writable().unwrap();
        fs::write(history.path(), &garbage).unwrap();
        assert_eq!(try_known(folder.path(), 1), Ok((vec![], true)));
        history.add(&phone(), &photo(0)).unwrap();
        assert_eq!(try_known(folder.path(), 1), Ok((vec![0], false)));
        assert_eq!(fs::read(aside(&history)).unwrap(), garbage);
    }
}

#[test]
fn a_slightly_newer_version_can_add_fields_and_lines() {
    let (folder, history) = history(1);
    let json = serde_json::to_string(&Line::new(&phone(), &photo(1), None)).unwrap();
    let more = json.replacen('{', r#"{"copied_to":"/Volumes/Photos","rating":5,"#, 1);
    let new = [line(1, &more), line(1, r#"{"album":["new"]}"#)].concat();
    let mut file = fs::File::options()
        .append(true)
        .open(history.path())
        .unwrap();
    file.write_all(new.as_bytes()).unwrap();

    history.add(&phone(), &photo(2)).unwrap();
    assert_eq!(try_known(folder.path(), 3), Ok((vec![0, 1, 2], false)));
    assert!(fs::read_to_string(history.path()).unwrap().contains(&new));

    // They also survive a repair.
    file.write_all(b"damaged\n").unwrap();
    history.add(&phone(), &photo(3)).unwrap();
    ImportHistory::new(folder.path())
        .add(&phone(), &photo(4))
        .unwrap();
    assert!(fs::read_to_string(history.path()).unwrap().contains(&new));
}

#[test]
fn a_much_newer_file_is_not_touched() {
    let (folder, history) = history(1);
    let mut bytes = fs::read(history.path()).unwrap();
    bytes.extend(b"damaged\n");
    bytes.extend(line(2, r#"{"everything":"is different"}"#).as_bytes());
    fs::write(history.path(), &bytes).unwrap();
    let newer = Err(HistoryError::Newer);
    assert_eq!(try_known(folder.path(), 1), Err(HistoryError::Newer));
    assert_eq!(history.add(&phone(), &photo(1)), newer);
    assert_eq!(history.add(&phone(), &photo(1)), newer);
    assert_eq!(history.check_writable(), newer);
    assert_eq!(fs::read(history.path()).unwrap(), bytes);
    assert_eq!(fs::read_dir(folder.path().join(FOLDER)).unwrap().count(), 1);
}

#[test]
fn several_apps_can_add_photos_at_the_same_time() {
    for is_damaged in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        if is_damaged {
            // One of them replaces it while the others wait.
            let history = ImportHistory::new(folder.path());
            history.check_writable().unwrap();
            fs::write(history.path(), "damaged\ndamaged\n").unwrap();
        }
        add_at_the_same_time(folder.path());
    }
}

fn add_at_the_same_time(folder: &Path) {
    thread::scope(|scope| {
        for app in 0..4 {
            scope.spawn(move || {
                let history = ImportHistory::new(folder);
                for number in 0..25 {
                    // Some are added by two of them.
                    let number = 20 * app + number;
                    history.add(&phone(), &photo(number)).unwrap();
                }
            });
        }
    });
    let all: Vec<_> = (0..85).collect();
    assert_eq!(try_known(folder, 100), Ok((all, false)));
    let text = fs::read_to_string(ImportHistory::new(folder).path()).unwrap();
    assert_eq!(text.lines().count(), 85);
}

/// Another app repairs the file after this one has opened it, but before it has the lock.
#[test]
fn nothing_is_added_to_a_file_that_was_replaced() {
    let (folder, history) = history(1);
    let path = history.path();
    let is_first = AtomicBool::new(true);
    let hooks = Hooks {
        on_step: Some(Arc::new(move |step| {
            if step == "the history is open" && is_first.swap(false, Ordering::SeqCst) {
                let new = path.with_extension("new");
                fs::copy(&path, &new).unwrap();
                fs::rename(new, &path).unwrap();
            }
        })),
        ..Hooks::default()
    };
    hooks.install();
    history.add(&phone(), &photo(1)).unwrap();
    Hooks::default().install();
    assert_eq!(known(folder.path(), 2), [0, 1]);
}

/// Several apps create the folder and the file at the same moment, again and again.
#[test]
fn several_apps_can_start_a_history_at_the_same_time() {
    for _ in 0..200 {
        let folder = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(4);
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let history = ImportHistory::new(folder.path());
                    start.wait();
                    history.check_writable().unwrap();
                });
            }
        });
    }
}

#[test]
fn many_photos_need_only_one_flush() {
    let (folder, history) = history(1);
    let photos: Vec<_> = (0..50).map(photo).collect();
    let place = phone();
    // The same one twice, too.
    let all: Vec<_> = photos.iter().chain(&photos).map(|p| (&place, p)).collect();
    faults::FAIL_FLUSH.set(Some((1, Errno::NOSPC)));
    history.add_all(&all).unwrap();
    assert!(faults::FAIL_FLUSH.take().is_some());
    assert_eq!(known(folder.path(), 50).len(), 50);
    let text = fs::read_to_string(history.path()).unwrap();
    assert_eq!(text.lines().count(), 50);
}

/// The running app has read the photos before their lines were damaged.
#[test]
fn a_repair_keeps_what_was_readable_before() {
    let (folder, history) = history(4);
    let mut bytes = fs::read(history.path()).unwrap();
    bytes[60] ^= 1;
    // So that it is noticed.
    bytes.extend(b"damaged\ndamaged\n");
    fs::write(history.path(), bytes).unwrap();
    assert_eq!(try_known(folder.path(), 4), Ok((vec![1, 2, 3], true)));
    history.add(&phone(), &photo(4)).unwrap();
    let all = vec![0, 1, 2, 3, 4];
    assert_eq!(try_known(folder.path(), 5), Ok((all, false)));
    let text = fs::read_to_string(history.path()).unwrap();
    assert_eq!(text.lines().count(), 5);
}

/// Another app may open the new file as soon as it has its name.
#[test]
fn a_repaired_file_is_locked_from_the_start() {
    let (_folder, history) = history(1);
    let mut file = fs::File::options()
        .append(true)
        .open(history.path())
        .unwrap();
    file.write_all(b"damaged\ndamaged\n").unwrap();
    let is_locked = Arc::new(AtomicBool::new(false));
    let (path, locked) = (history.path(), Arc::clone(&is_locked));
    let hooks = Hooks {
        on_step: Some(Arc::new(move |step| {
            if step == "about to remember a photo" {
                let lock = fs::File::open(&path).unwrap().try_lock();
                let is_locked = matches!(lock, Err(TryLockError::WouldBlock));
                locked.store(is_locked, Ordering::SeqCst);
            }
        })),
        ..Hooks::default()
    };
    hooks.install();
    history.add(&phone(), &photo(1)).unwrap();
    Hooks::default().install();
    assert!(aside(&history).exists());
    assert!(is_locked.load(Ordering::SeqCst));
}

/// Takes a picture at each step of adding a photo, and then goes on from there.
#[test]
fn a_crash_at_any_moment_forgets_nothing_that_was_remembered() {
    for is_damaged in [false, true] {
        let (folder, history) = history(3);
        if is_damaged {
            let mut bytes = fs::read(history.path()).unwrap();
            bytes.splice(0..0, *b"damaged\n");
            fs::write(history.path(), bytes).unwrap();
        }
        let pictures = Arc::new(Mutex::new(Vec::new()));
        let (from, all) = (folder.path().join(FOLDER), Arc::clone(&pictures));
        let hooks = Hooks {
            on_step: Some(Arc::new(move |_| {
                let copy = tempfile::tempdir().unwrap();
                fs::create_dir(copy.path().join(FOLDER)).unwrap();
                for entry in fs::read_dir(&from).unwrap() {
                    let entry = entry.unwrap();
                    let to = copy.path().join(FOLDER).join(entry.file_name());
                    fs::copy(entry.path(), to).unwrap();
                }
                all.lock().unwrap().push(copy);
            })),
            ..Hooks::default()
        };
        hooks.install();
        ImportHistory::new(folder.path())
            .add(&phone(), &photo(3))
            .unwrap();
        Hooks::default().install();

        let pictures = std::mem::take(&mut *pictures.lock().unwrap());
        assert_eq!(pictures.len(), if is_damaged { 5 } else { 3 });
        for (step, picture) in pictures.iter().enumerate() {
            let before = known(picture.path(), 3);
            assert_eq!(before, [0, 1, 2], "step {step}");
            ImportHistory::new(picture.path())
                .add(&phone(), &photo(4))
                .unwrap();
            assert_eq!(known(picture.path(), 3), [0, 1, 2], "step {step}");
            assert!(known(picture.path(), 5).contains(&4), "step {step}");
        }
    }
}

#[test]
fn a_full_disk_adds_nothing() {
    let (folder, history) = history(1);
    let is_full = Arc::new(AtomicBool::new(true));
    let hooks = Hooks {
        is_full: Arc::clone(&is_full),
        ..Hooks::default()
    };
    hooks.install();
    assert!(matches!(
        history.add(&phone(), &photo(1)),
        Err(HistoryError::Disk { .. })
    ));
    is_full.store(false, Ordering::SeqCst);

    // Only noticed at the end.
    faults::FAIL_FLUSH.set(Some((0, Errno::NOSPC)));
    assert!(history.add(&phone(), &photo(1)).is_err());
    assert_eq!(known(folder.path(), 2), [0]);
    history.add(&phone(), &photo(1)).unwrap();
    assert_eq!(known(folder.path(), 2), [0, 1]);
}

#[test]
fn only_the_user_can_read_it_and_looking_creates_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let history = ImportHistory::new(folder.path());
    assert_eq!(try_known(folder.path(), 1), Ok((vec![], false)));
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);

    history.add(&phone(), &photo(0)).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&folder.path().join(FOLDER)), 0o700);
    assert_eq!(mode(&history.path()), 0o600);
    fs::set_permissions(history.path(), fs::Permissions::from_mode(0o644)).unwrap();
    history.add(&phone(), &photo(1)).unwrap();
    assert_eq!(mode(&history.path()), 0o600);
    assert!(!format!("{history:?}").contains("SERIAL"));

    let other = folder.path().join("other");
    fs::rename(history.path(), &other).unwrap();
    symlink(&other, history.path()).unwrap();
    let error = history.add(&phone(), &photo(2)).unwrap_err();
    assert!(matches!(error, HistoryError::Disk { .. }));
}

#[test]
fn a_history_that_was_deleted_or_restored_is_read_again() {
    let (folder, history) = history(2);
    let contains = |number| {
        let (known, _) = history
            .contains(&[(&phone(), Some(photo(number)))])
            .unwrap();
        known[0]
    };
    let old = fs::read(history.path()).unwrap();
    history.add(&phone(), &photo(2)).unwrap();
    assert!(contains(2));
    fs::write(history.path(), old).unwrap();
    assert!(contains(1) && !contains(2));
    fs::remove_dir_all(folder.path().join(FOLDER)).unwrap();
    assert!(!contains(1));
}

/// A lock that is never given back must not block anyone for ever, but nothing is written
/// without it.
#[test]
fn nothing_is_read_or_written_without_the_lock() {
    let (folder, history) = history(1);
    let holder = fs::File::open(history.path()).unwrap();
    holder.lock().unwrap();
    let is_free = Arc::new(AtomicBool::new(false));
    let waiting = {
        let (folder, is_free) = (folder.path().to_owned(), Arc::clone(&is_free));
        thread::spawn(move || {
            let added = ImportHistory::new(&folder).add(&phone(), &photo(1));
            (added, is_free.load(Ordering::SeqCst))
        })
    };
    assert_eq!(
        fs::read_to_string(history.path()).unwrap().lines().count(),
        1
    );
    is_free.store(true, Ordering::SeqCst);
    holder.unlock().unwrap();
    assert_eq!(waiting.join().unwrap(), (Ok(()), true));
}

/// `brew uninstall --zap freight-commander` must not delete what the terminal app still needs.
#[test]
fn removing_the_mac_app_keeps_the_history() {
    let release = include_str!("../../../../scripts/release/release.py");
    let (_, zap) = release.split_once("zap trash: [").unwrap();
    let (zap, _) = zap.split_once(']').unwrap();
    let paths: Vec<_> = zap.split('"').skip(1).step_by(2).collect();
    let folder = Path::new("~/Library/Application Support").join(FOLDER);
    assert!(paths.len() > 1);
    for path in paths {
        assert!(!path.contains('*') && !folder.starts_with(path), "{path}");
    }
}

#[test]
fn a_damaged_answer_does_not_bring_an_earlier_one_back() {
    let (folder, history) = history(1);
    let wifi = Place::new(&paired(1), None, &storage("Phone"));
    history.set_same_phone(&paired(1), &same()).unwrap();
    history.set_same_phone(&paired(1), &SamePhone::No).unwrap();
    let hidden = |h: &ImportHistory| h.contains(&[(&wifi, Some(photo(0)))]).unwrap();
    assert_eq!(hidden(&history), (vec![false], false));
    let file = fs::read_to_string(history.path()).unwrap();
    fs::write(history.path(), file.replace("different", "diffErent")).unwrap();
    let history = ImportHistory::new(folder.path());
    history.add(&phone(), &photo(5)).unwrap();
    assert_eq!(
        hidden(&ImportHistory::new(folder.path())).0,
        [false],
        "{:?}",
        history.same_phones()
    );
}

#[test]
fn two_models_with_one_serial_number_are_two_phones() {
    let (_folder, history) = history(0);
    for model in ["SAMSUNG_Android", "Other Android"] {
        history
            .add(&place("04e8:0123", Some(model)), &photo(1))
            .unwrap();
    }
    let phones = history.known_phones(Some("SM-G991B")).unwrap();
    assert_eq!(phones.len(), 2, "{phones:?}");
}
