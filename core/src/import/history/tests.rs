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
    assert_eq!(fs::read_to_string(history.path()).unwrap(), expected);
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
    let json = serde_json::to_string(&Line::new(&phone(), &photo(1))).unwrap();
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
