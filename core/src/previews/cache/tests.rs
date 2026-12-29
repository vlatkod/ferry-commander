// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;
use std::time::Duration;

use super::*;

const NOBODY: &dyn Fn() -> bool = &|| false;

fn key(number: u64) -> Key {
    Key {
        device: "device".into(),
        storage: ("Internal storage".into(), false, 100),
        path: format!("/DCIM/{number}.jpg"),
        size: 1000,
        modified: None,
        visit: None,
        once: None,
    }
}

fn cache(folder: &Path) -> Cache {
    Cache::new(folder, (20_000, 20_000), 0)
}

fn contents(number: u64) -> Vec<u8> {
    (0..125_u64)
        .flat_map(|n| (n * number).to_le_bytes())
        .collect()
}

fn put(cache: &Cache, number: u64) -> PreviewFile {
    try_put(cache, number).unwrap()
}

fn try_put(cache: &Cache, number: u64) -> Result<PreviewFile, CacheError> {
    let mut incoming = cache.start_file(key(number), "jpg")?;
    // In pieces that don't fit the checksum's.
    for piece in contents(number).chunks(77) {
        incoming.write(piece)?;
    }
    incoming.finish(cache)
}

fn files(cache: &Cache) -> Vec<PathBuf> {
    let folders = [&cache.small.folder, &cache.files.folder];
    let files = folders
        .into_iter()
        .flat_map(|folder| fs::read_dir(folder).unwrap());
    files.map(|file| file.unwrap().path()).collect()
}

fn size(folder: &Path) -> u64 {
    let files = fs::read_dir(folder).unwrap();
    // Others can remove one at the same time.
    let sizes = files.filter_map(|file| Some(file.ok()?.metadata().ok()?.len()));
    sizes.sum()
}

/// Makes everything that is there older.
fn age(cache: &Cache) {
    for path in files(cache) {
        let file = File::options().write(true).open(path).unwrap();
        let old = file.metadata().unwrap().modified().unwrap() - Duration::from_mins(1);
        file.set_modified(old).unwrap();
    }
}

impl Cache {
    /// A whole file full of zeros that needs no space, with a wrong checksum.
    pub(in crate::previews) fn put_damaged(&self, key: &Key, extension: &str) {
        self.prepare().unwrap();
        let file = create(&self.files.folder.join(file_name(key, extension))).unwrap();
        file.set_len(key.size).unwrap();
        let entry = entry(key, Kind::File, key.size, 1, &[]).unwrap();
        let name = key.name() + ENTRY;
        self.files.write_entry(&name, &entry).unwrap();
    }
}

#[test]
fn what_is_kept_is_found_again_and_only_for_its_file() {
    let folder = tempfile::tempdir().unwrap();
    let first = cache(folder.path());
    first.keep_small(&key(1), Kind::Thumbnail, b"one");
    let shown = put(&first, 1);
    assert_eq!(fs::read(shown.path()).unwrap(), contents(1));
    // Quick Look can open it in another app.
    let file = File::open(shown.path()).unwrap();
    assert!(crate::mac_folder::quarantine(&file).is_some());

    let cache = cache(folder.path());
    assert_eq!(cache.small(&key(1), Kind::Thumbnail).unwrap(), b"one");
    assert!(cache.small(&key(1), Kind::Start).is_none());
    assert!(cache.file(&key(1), "jpg", NOBODY).is_some());

    let one = key(1);
    let storage = |name: &str, removable, capacity| Key {
        storage: (name.into(), removable, capacity),
        ..one.clone()
    };
    let date = DateTime {
        year: 2026,
        month: 1,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
        utc_offset_minutes: None,
    };
    let others = [
        key(2),
        storage("SD card", false, 100),
        storage("Internal storage", true, 100),
        storage("Internal storage", false, 101),
        Key {
            device: "other".into(),
            ..one.clone()
        },
        Key {
            size: 1001,
            ..one.clone()
        },
        Key {
            modified: Some(date),
            ..one.clone()
        },
        Key {
            visit: Some(1),
            ..one.clone()
        },
        Key {
            once: Some(1),
            ..one.clone()
        },
    ];
    for other in others {
        assert_ne!(other.name(), one.name());
        // Even if two had the same name by chance.
        let entry =
            |cache: &Cache, key: &Key| cache.small.folder.join(small_name(key, Kind::Thumbnail));
        fs::copy(entry(&cache, &one), entry(&cache, &other)).unwrap();
        assert!(cache.small(&other, Kind::Thumbnail).is_none(), "{other:?}");
        assert!(cache.file(&other, "jpg", NOBODY).is_none());
    }
}

#[test]
fn the_cache_stays_within_its_limit_and_drops_what_was_not_used() {
    let folder = tempfile::tempdir().unwrap();
    let cache = cache(folder.path());
    put(&cache, 1);
    put(&cache, 2);
    cache.keep_small(&key(1), Kind::Thumbnail, &[1; 300]);
    cache.keep_small(&key(2), Kind::Thumbnail, &[2; 300]);
    for number in 3..100 {
        age(&cache);
        // Using something makes it new again.
        assert!(cache.file(&key(1), "jpg", NOBODY).is_some(), "{number}");
        assert!(cache.small(&key(1), Kind::Thumbnail).is_some(), "{number}");
        put(&cache, number);
        cache.keep_small(&key(number), Kind::Thumbnail, &[3; 300]);
        assert!(size(&cache.files.folder) <= 20_000);
        assert!(size(&cache.small.folder) <= 20_000);
    }
    assert!(cache.file(&key(2), "jpg", NOBODY).is_none());
    assert!(cache.small(&key(2), Kind::Thumbnail).is_none());
    assert!(cache.file(&key(99), "jpg", NOBODY).is_some());
}

#[test]
fn a_file_that_is_shown_stays_also_for_another_app() {
    let folder = tempfile::tempdir().unwrap();
    let (cache, other) = (cache(folder.path()), cache(folder.path()));
    let shown: Vec<_> = (1..=10).map(|number| put(&cache, number)).collect();
    age(&cache);
    let more: Vec<_> = (11..30).map(|number| try_put(&other, number)).collect();
    // There is no room for more as long as they are all shown.
    assert!(matches!(more.last(), Some(Err(CacheError::NoSpace))));
    for (number, file) in (1..).zip(&shown) {
        assert_eq!(fs::read(file.path()).unwrap(), contents(number));
    }
    drop((shown, more));
    put(&other, 50);
    assert!(size(&cache.files.folder) <= 20_000);
}

#[test]
fn what_a_crash_leaves_is_removed_but_not_what_is_arriving() {
    let folder = tempfile::tempdir().unwrap();
    let cache = cache(folder.path());
    let mut arriving = cache.start_file(key(1), "jpg").unwrap();
    arriving.write(&contents(1)).unwrap();
    // As after a crash: nobody holds a lock on these.
    let new = cache.files.folder.join("new-0123");
    fs::write(&new, "half a file").unwrap();
    let without_entry = cache.files.folder.join(file_name(&key(3), "jpg"));
    fs::write(&without_entry, contents(3)).unwrap();
    let small = cache.small.folder.join("new-4567");
    fs::write(&small, "half an entry").unwrap();

    let next = super::Cache::new(folder.path(), (20_000, 20_000), 0);
    put(&next, 2);
    next.keep_small(&key(2), Kind::Start, b"start");
    for left in [new, without_entry, small] {
        assert!(!left.exists(), "{left:?}");
    }
    let shown = arriving.finish(&cache).unwrap();
    assert_eq!(fs::read(shown.path()).unwrap(), contents(1));
}

#[test]
fn an_incomplete_file_is_never_found() {
    let folder = tempfile::tempdir().unwrap();
    let cache = cache(folder.path());
    let mut arriving = cache.start_file(key(1), "jpg").unwrap();
    arriving.write(&contents(1)[..500]).unwrap();
    assert!(cache.file(&key(1), "jpg", NOBODY).is_none());
    drop(arriving);
    assert_eq!(files(&cache).len(), 0);
}

#[test]
fn a_damaged_preview_is_not_shown() {
    let folder = tempfile::tempdir().unwrap();
    let cache = cache(folder.path());
    let small = cache.small.folder.join(small_name(&key(1), Kind::Start));
    let entry = cache.files.folder.join(key(1).name() + ENTRY);
    let file = cache.files.folder.join(file_name(&key(1), "jpg"));
    let damages: [fn(&mut Vec<u8>); 5] = [
        |bytes| *bytes.last_mut().unwrap() ^= 1,
        |bytes| bytes[0] ^= 1,
        |bytes| bytes.truncate(bytes.len() / 2),
        |bytes| bytes.push(0),
        // As after a power failure, when only the length was saved.
        |bytes| bytes.fill(0),
    ];
    for (number, damage) in damages.iter().enumerate() {
        cache.keep_small(&key(1), Kind::Start, &contents(1));
        let mut bytes = fs::read(&small).unwrap();
        damage(&mut bytes);
        fs::write(&small, bytes).unwrap();
        assert!(cache.small(&key(1), Kind::Start).is_none(), "{number}");
        assert!(!small.exists());

        for path in [&entry, &file] {
            put(&cache, 1);
            let mut bytes = fs::read(path).unwrap();
            damage(&mut bytes);
            fs::write(path, bytes).unwrap();
            let found = cache.file(&key(1), "jpg", NOBODY);
            // An entry with something behind it still says the same.
            assert!(
                found.is_none() || path == &entry && number == 3,
                "{number} {path:?}"
            );
            put(&cache, 1);
            assert!(cache.file(&key(1), "jpg", NOBODY).is_some());
        }
    }
}

#[test]
fn clearing_removes_everything_that_is_complete() {
    let folder = tempfile::tempdir().unwrap();
    let cache = cache(folder.path());
    // There is nothing yet, not even the folders.
    cache.clear().unwrap();
    let shown = put(&cache, 1);
    put(&cache, 2);
    cache.keep_small(&key(1), Kind::Thumbnail, b"one");
    let mut arriving = cache.start_file(key(3), "jpg").unwrap();
    cache.clear().unwrap();
    assert_eq!(files(&cache).len(), 1);
    assert!(!shown.path().exists());

    arriving.write(&contents(3)).unwrap();
    let shown = arriving.finish(&cache).unwrap();
    assert_eq!(fs::read(shown.path()).unwrap(), contents(3));
    // macOS can remove the whole folder at any time.
    fs::remove_dir_all(folder.path().join(FOLDER)).unwrap();
    assert!(cache.file(&key(3), "jpg", NOBODY).is_none());
    put(&cache, 3);
    assert!(cache.file(&key(3), "jpg", NOBODY).is_some());
}

#[test]
fn only_the_user_can_read_it_and_backups_leave_it_out() {
    let folder = tempfile::tempdir().unwrap();
    let cache = cache(folder.path());
    let root = folder.path().join(FOLDER);
    // Somebody was less careful before.
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    put(&cache, 1);
    fs::remove_dir_all(&root).unwrap();
    fs::create_dir(&root).unwrap();
    put(&cache, 1);
    cache.keep_small(&key(1), Kind::Thumbnail, b"one");
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    for folder in [&root, &cache.small.folder, &cache.files.folder] {
        assert_eq!(mode(folder), 0o700);
    }
    let all = files(&cache);
    assert_eq!(all.len(), 3);
    for file in &all {
        assert_eq!(mode(file), 0o600);
    }

    fs::remove_dir_all(&root).unwrap();
    put(&cache, 1);
    // Not tmutil, which lists disks and is ended where the tests run.
    if cfg!(target_vendor = "apple") {
        let mut value = [0; 200];
        let name = "com.apple.metadata:com_apple_backup_excludeItem";
        let len = rustix::fs::getxattr(&root, name, &mut value).unwrap();
        assert!(value[..len].starts_with(b"bplist00"));
        assert!(
            value[..len]
                .windows(17)
                .any(|part| part == b"com.apple.backupd")
        );
    }
}

#[test]
fn a_link_in_the_place_of_the_cache_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), folder.path().join(FOLDER)).unwrap();
    assert!(matches!(
        try_put(&cache(folder.path()), 1),
        Err(CacheError::Disk(_))
    ));
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[test]
fn nothing_behind_a_link_is_ever_removed() {
    for link in ["", "small", "files"] {
        let folder = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let root = folder.path().join(FOLDER);
        for name in ["", "small", "files"] {
            fs::create_dir_all(elsewhere.path().join(name)).unwrap();
            fs::write(elsewhere.path().join(name).join("holiday.jpg"), "mine").unwrap();
        }
        let place = if link.is_empty() {
            root
        } else {
            fs::create_dir(&root).unwrap();
            root.join(link)
        };
        std::os::unix::fs::symlink(elsewhere.path(), place).unwrap();
        let cache = cache(folder.path());
        cache.tidy();
        assert!(cache.clear().is_err(), "{link}");
        for shelf in [&cache.small, &cache.files] {
            let is_behind = shelf.folder.ends_with(link) || link.is_empty();
            // What eviction does.
            assert_eq!(
                shelf.make_room(1).is_err(),
                is_behind || !shelf.folder.exists()
            );
        }
        for name in ["", "small", "files"] {
            assert!(
                elsewhere.path().join(name).join("holiday.jpg").exists(),
                "{link}"
            );
        }
    }
}

#[test]
fn a_file_that_cannot_be_found_again_is_only_there_while_it_is_shown() {
    let folder = tempfile::tempdir().unwrap();
    let cache = cache(folder.path());
    let once = Key {
        once: Some(1),
        ..key(1)
    };
    let show = || {
        let mut incoming = cache.start_file(once.clone(), "jpg").unwrap();
        incoming.write(&contents(1)).unwrap();
        incoming.finish(&cache).unwrap()
    };
    let shown = show();
    // Tidying up leaves it alone.
    super::Cache::new(folder.path(), (20_000, 20_000), 0).tidy();
    assert_eq!(files(&cache), [shown.path()]);
    drop(shown);
    assert_eq!(files(&cache).len(), 0);

    let shown = show();
    cache.clear().unwrap();
    assert!(!shown.path().exists());
}

#[test]
fn two_apps_can_use_it_at_the_same_time() {
    let folder = tempfile::tempdir().unwrap();
    let caches = [(); 2].map(|()| Arc::new(cache(folder.path())));
    caches[0].prepare().unwrap();
    let files = caches[0].files.folder.clone();
    // The other one can put its own file in the place of one that is shown. That one isn't
    // locked, so it can be removed. Then a preview is missing for once, but it is never wrong.
    let check = |file: &PreviewFile, number| match fs::read(file.path()) {
        Ok(bytes) => assert_eq!(bytes, contents(number)),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
    };
    std::thread::scope(|scope| {
        for (offset, cache) in (0..).zip(&caches) {
            scope.spawn(move || {
                for round in 0..150 {
                    // Partly the same files.
                    let number = (round + offset * 5) % 30 + 1;
                    // Without room for it, or removed by the other one: then it isn't kept.
                    if let Ok(file) = try_put(cache, number) {
                        check(&file, number);
                    }
                    if let Some(file) = cache.file(&key(number), "jpg", NOBODY) {
                        check(&file, number);
                    }
                    cache.keep_small(&key(number), Kind::Start, &contents(number));
                    if let Some(bytes) = cache.small(&key(number), Kind::Start) {
                        assert_eq!(bytes, contents(number));
                    }
                }
            });
        }
    });
    assert!(size(&files) <= 20_000);
}

#[test]
fn only_a_plain_extension_is_taken_from_the_phone() {
    assert_eq!(extension("a.JPG"), "jpg");
    for name in [
        "a",
        "a.",
        "a.b/../c",
        "a.j pg",
        "a.\u{202e}gpj",
        "a.averyveryverylong",
    ] {
        assert_eq!(extension(name), "", "{name}");
    }
}

#[test]
fn the_checksum_does_not_depend_on_the_pieces() {
    let bytes = contents(3);
    for size in [1, 3, 7, 8, 9, 64, 999] {
        let mut sum = Sum::default();
        bytes.chunks(size).for_each(|piece| sum.add(piece));
        assert_eq!(sum.finish(), super::sum(&bytes), "{size}");
    }
    assert_ne!(sum(b"a"), sum(b"a\0"));
    assert_ne!(sum(b""), sum(b"\0"));
}
