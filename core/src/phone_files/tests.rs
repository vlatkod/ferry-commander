// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use futures_executor::block_on;

use super::*;
use crate::change::Modify;
use crate::local::faults::{BETWEEN, JUST_CHANGED, ON_READ};
use crate::mac_folder::faults;
use crate::transport::{Connection, SendFailure};
use crate::{DateTime, Entry, EntryKind, StorageId};

const INTERNAL: StorageId = StorageId(1);
const CARD: StorageId = StorageId(2);

/// A phone with a card.
struct Phone {
    folder: tempfile::TempDir,
    files: PhoneFiles,
}

impl Phone {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["internal", "card", "outside"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        fs::write(folder.path().join("outside/secret.txt"), "secret").unwrap();
        // Android's own paths go through links too. Its shared storage can't have any.
        let card = symlink("card", folder.path().join("card-link"));
        let card = card.map_or_else(
            |error| {
                assert_eq!(std::env::consts::OS, "android", "{error}");
                "card"
            },
            |()| "card-link",
        );
        let storage = |id: StorageId, name: &str| LocalStorage {
            id: id.0,
            name: name.into(),
            removable: id == CARD,
            path: folder.path().join(name),
        };
        let files = PhoneFiles::new(vec![storage(INTERNAL, "internal"), storage(CARD, card)]);
        Self { folder, files }
    }

    /// `None` in Android's shared storage, which has no links.
    fn with_links() -> Option<Self> {
        let phone = Self::new();
        if !phone.has_links() {
            eprintln!("skipped: this storage has no links");
        }
        phone.has_links().then_some(phone)
    }

    fn has_links(&self) -> bool {
        self.path("card-link").exists()
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        fs::create_dir_all(self.path(path).parent().unwrap()).unwrap();
        fs::write(self.path(path), contents).unwrap();
    }

    fn list(&self, storage: StorageId, folder: &str) -> Result<(Vec<Entry>, usize), Error> {
        block_on(async {
            let mut listing = self.files.session().list(storage, &at(folder)).await?;
            let mut entries = Vec::new();
            while let Some(page) = listing.next_page().await? {
                entries.extend(page);
            }
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            Ok((entries, listing.unreadable()))
        })
    }

    fn names(&self, folder: &str) -> Vec<String> {
        names(&self.path(folder))
    }

    fn copy(
        &self,
        from: (StorageId, &str),
        to: (StorageId, &str),
    ) -> Result<PullReport, PhoneCopyError> {
        block_on(self.files.copy(
            (from.0, &at(from.1)),
            (to.0, &at(to.1)),
            &Stop::new(),
            &mut |_| {},
        ))
    }

    fn move_item(
        &self,
        from: (StorageId, &str),
        to: (StorageId, &str),
    ) -> Result<MoveReport, PhoneCopyError> {
        block_on(self.files.move_item(
            (from.0, &at(from.1)),
            (to.0, &at(to.1)),
            &Stop::new(),
            &mut |_| {},
        ))
    }
}

fn at(path: &str) -> DevicePath {
    DevicePath::new(path).unwrap()
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

/// The number that the phone gave an item in the top folder.
fn object(phone: &Phone, storage: StorageId, name: &str) -> crate::transport::ObjectId {
    object_in(phone, storage, None, name)
}

fn object_in(
    phone: &Phone,
    storage: StorageId,
    folder: Option<crate::transport::ObjectId>,
    name: &str,
) -> crate::transport::ObjectId {
    let mut items = block_on(phone.files.local.list(storage, folder)).unwrap();
    loop {
        match block_on(items.next()).unwrap().unwrap() {
            crate::transport::Item::Known(id, entry) if entry.name == name => return id,
            _ => {}
        }
    }
}

#[test]
fn storages_say_how_much_is_free() {
    let phone = Phone::new();
    let storages = block_on(phone.files.session().storages()).unwrap();
    let shown: Vec<_> = storages.iter().map(|s| (s.id, s.removable)).collect();
    assert_eq!(shown, [(INTERNAL, false), (CARD, true)]);
    assert!(storages.iter().all(|s| s.free > 0 && s.free < s.capacity));
}

#[test]
fn links_pipes_and_odd_names_are_counted_and_never_followed() {
    let Some(phone) = Phone::with_links() else {
        return;
    };
    phone.write("internal/a.txt", "a");
    symlink("../outside", phone.path("internal/link")).unwrap();
    symlink("../outside/secret.txt", phone.path("internal/file")).unwrap();
    let mut mkfifo = std::process::Command::new("mkfifo");
    // Android doesn't let programs make any.
    let has_pipe = mkfifo.arg(phone.path("internal/pipe")).status().unwrap();
    fs::create_dir(phone.path("internal/folder")).unwrap();
    let expected = 2 + usize::from(has_pipe.success());
    let (entries, unreadable) = phone.list(INTERNAL, "/").unwrap();
    let names: Vec<_> = entries.iter().map(|entry| &*entry.name).collect();
    assert_eq!((names, unreadable), (vec!["a.txt", "folder"], expected));
    assert!(phone.list(INTERNAL, "/link").is_err());
    assert!(phone.copy((INTERNAL, "/file"), (CARD, "/")).is_err());
    assert!(
        phone
            .copy((INTERNAL, "/a.txt"), (INTERNAL, "/link"))
            .is_err()
    );
    assert_eq!(phone.names("outside"), ["secret.txt"]);

    // Links in a folder are left out, and the report says that something is missing.
    phone.write("internal/folder/b.txt", "b");
    symlink("../../outside", phone.path("internal/folder/link")).unwrap();
    let report = phone.copy((INTERNAL, "/folder"), (CARD, "/")).unwrap();
    assert_eq!(phone.names("card/folder"), ["b.txt"]);
    assert!(!report.is_complete());
}

#[test]
fn the_folders_of_other_apps_are_closed_and_not_empty() {
    let phone = Phone::new();
    for path in ["Android/media/a", "Trip/Android/data/b", "data/c"] {
        phone.write(&format!("internal/{path}"), "x");
    }
    for folder in ["data", "OBB"] {
        fs::create_dir(phone.path("internal/Android").join(folder)).unwrap();
    }
    // They are there, and only what is in them is closed.
    let (entries, _) = phone.list(INTERNAL, "/Android").unwrap();
    assert_eq!(entries.len(), 3);
    for folder in ["/Android/data", "/Android/OBB"] {
        let list = phone.list(INTERNAL, folder);
        assert_eq!(list.unwrap_err(), Error::AccessDenied);
        let folder = at(folder);
        let made = phone.files.session().create_folder(INTERNAL, &folder, "x");
        let denied = crate::ChangeError::Failed(Error::AccessDenied);
        assert_eq!(block_on(made), Err(denied));
    }
    for folder in ["/Android/media", "/Trip/Android/data", "/data"] {
        assert_eq!(phone.list(INTERNAL, folder).unwrap().0.len(), 1);
    }
}

/// Under another name, their contents would be open.
#[test]
fn the_folders_of_other_apps_keep_their_names_and_places() {
    let phone = Phone::new();
    for path in [
        "Android/data",
        "Android/obb",
        "Android/media/a",
        "Trip/data",
    ] {
        fs::create_dir_all(phone.path("internal").join(path)).unwrap();
    }
    let local = &phone.files.local;
    let android = object(&phone, INTERNAL, "Android");
    let trip = object(&phone, INTERNAL, "Trip");
    let own = ["data", "obb"].map(|name| object_in(&phone, INTERNAL, Some(android), name));
    let media = object_in(&phone, INTERNAL, Some(android), "media");
    for folder in [own[0], own[1], android] {
        let answers = [
            block_on(local.rename(INTERNAL, folder, "x")),
            block_on(local.move_object(INTERNAL, folder, Some(trip))),
            block_on(local.delete(INTERNAL, folder)),
            block_on(local.delete_empty(INTERNAL, folder)).map(|answer| answer.map(drop)),
        ];
        for answer in answers {
            assert_eq!(answer, Ok(Err(Error::AccessDenied)));
        }
    }
    // Nothing else may take their places either, however it is written.
    let denied = Ok(Err(Error::AccessDenied));
    assert_eq!(block_on(local.rename(INTERNAL, trip, "ANDROID")), denied);
    assert_eq!(block_on(local.rename(INTERNAL, media, "Data")), denied);
    let other = object_in(&phone, INTERNAL, Some(trip), "data");
    let moved = block_on(local.move_object(INTERNAL, other, Some(android)));
    assert_eq!(moved, denied);
    // Everything around them can be changed.
    assert_eq!(block_on(local.rename(INTERNAL, media, "x")), Ok(Ok(())));
    assert_eq!(block_on(local.rename(INTERNAL, other, "obb")), Ok(Ok(())));
    assert_eq!(block_on(local.delete(INTERNAL, trip)), Ok(Ok(())));
    assert!(phone.path("internal/Android/data").exists());
    assert!(phone.path("internal/Android/obb").exists());
}

#[test]
fn a_link_that_replaces_a_folder_leads_nowhere() {
    let Some(phone) = Phone::with_links() else {
        return;
    };
    phone.write("internal/folder/secret.txt", "mine");
    let session = phone.files.session();
    let folder = at("/folder");
    phone.list(INTERNAL, "/folder").unwrap();
    let id = object(&phone, INTERNAL, "folder");
    fs::rename(phone.path("internal/folder"), phone.path("old")).unwrap();
    symlink("../outside", phone.path("internal/folder")).unwrap();

    let local = &phone.files.local;
    assert!(block_on(local.list(INTERNAL, Some(id))).is_err());
    let sent = block_on(local.send(INTERNAL, Some(id), "new", 1, None));
    assert!(sent.is_err());
    assert!(
        block_on(local.create_folder(INTERNAL, Some(id), "new"))
            .unwrap()
            .is_err()
    );
    let deleted = block_on(session.delete(INTERNAL, &folder.child("secret.txt").unwrap()));
    assert!(deleted.is_err());
    assert_eq!(phone.names("outside"), ["secret.txt"]);
    // Deleting the link itself doesn't touch what it leads to.
    assert_eq!(block_on(local.delete(INTERNAL, id)), Ok(Ok(())));
    assert_eq!(phone.names("internal"), Vec::<String>::new());
    assert_eq!(phone.names("outside"), ["secret.txt"]);
}

#[test]
fn names_from_outside_never_leave_their_folder() {
    let phone = Phone::new();
    phone.write("internal/folder/a.txt", "a");
    phone.write("internal/b.txt", "b");
    let local = &phone.files.local;
    let id = object(&phone, INTERNAL, "b.txt");
    for name in ["", ".", "..", "../x", "a/b", "/tmp/x", "a\0b"] {
        let made = block_on(local.create_folder(INTERNAL, None, name));
        assert_eq!(made, Ok(Err(Error::InvalidPath)), "{name:?}");
        let renamed = block_on(local.rename(INTERNAL, id, name));
        assert_eq!(renamed, Ok(Err(Error::InvalidPath)), "{name:?}");
        assert!(block_on(local.send(INTERNAL, None, name, 0, None)).is_err());
    }
    // An ID of another storage, and one that never was.
    assert!(block_on(local.list(CARD, Some(id))).is_err());
    for id in [0, 999, u64::MAX] {
        let id = crate::transport::ObjectId(id);
        assert!(block_on(local.list(INTERNAL, Some(id))).is_err());
        assert_eq!(
            block_on(local.delete(INTERNAL, id)),
            Ok(Err(Error::Changed))
        );
    }
    assert_eq!(phone.names("internal"), ["b.txt", "folder"]);
}

#[test]
fn odd_names_are_copied_as_they_are() {
    let phone = Phone::new();
    let odd = [
        "-rf",
        "a\u{202e}gpj.exe",
        "back\\slash",
        "new\nline",
        "✈️ é.txt",
    ];
    fs::create_dir(phone.path("internal/odd")).unwrap();
    for name in odd {
        // Android's shared storage takes only some of them.
        let written = fs::write(phone.path("internal/odd").join(name), name);
        assert!(
            written.is_ok() || std::env::consts::OS == "android",
            "{name:?}"
        );
    }
    assert!(phone.names("internal/odd").len() >= 3);
    let report = phone.copy((INTERNAL, "/odd"), (CARD, "/")).unwrap();
    assert!(report.is_complete(), "{report:?}");
    assert_eq!(phone.names("card/odd"), phone.names("internal/odd"));
}

#[test]
fn a_name_that_is_taken_gets_a_number() {
    let phone = Phone::new();
    phone.write("internal/a.txt", "a");
    phone.write("internal/folder/b.txt", "b");
    for expected in [2, 4] {
        for path in ["/a.txt", "/folder"] {
            assert!(
                phone
                    .copy((INTERNAL, path), (CARD, "/"))
                    .unwrap()
                    .is_complete()
            );
        }
        assert_eq!(phone.names("card").len(), expected);
    }
    assert_eq!(
        phone.names("card"),
        ["a 2.txt", "a.txt", "folder", "folder 2"]
    );
    // Beside itself.
    for path in ["/a.txt", "/folder"] {
        let report = phone.copy((INTERNAL, path), (INTERNAL, "/"));
        assert!(report.unwrap().is_complete());
    }
    let all = ["a 2.txt", "a.txt", "folder", "folder 2"];
    assert_eq!(phone.names("internal"), all);
    assert_eq!(phone.names("card/folder"), ["b.txt"]);
}

#[test]
fn nothing_goes_into_itself() {
    let phone = Phone::new();
    phone.write("internal/folder/inside/a.txt", "a");
    for into in ["/folder", "/folder/inside"] {
        let copied = phone.copy((INTERNAL, "/folder"), (INTERNAL, into));
        assert_eq!(copied.unwrap_err(), PhoneCopyError::IntoItself);
        let moved = phone.move_item((INTERNAL, "/folder"), (INTERNAL, into));
        assert_eq!(moved.unwrap_err(), PhoneCopyError::IntoItself);
    }
    // The same path on another storage is something else.
    fs::create_dir(phone.path("card/folder")).unwrap();
    assert!(phone.copy((INTERNAL, "/folder"), (CARD, "/folder")).is_ok());
}

#[test]
fn moving_within_a_storage_copies_nothing() {
    for is_exclusive in [true, false] {
        // Android's shared storage doesn't have that rename.
        faults::NO_EXCLUSIVE_RENAME.set(!is_exclusive);
        let phone = Phone::new();
        phone.write("internal/from/a.txt", "a");
        phone.write("internal/to/b.txt", "b");
        phone.write("internal/to/a.txt", "other");
        let moved = phone.move_item((INTERNAL, "/from/a.txt"), (INTERNAL, "/to"));
        let moved = moved.unwrap();
        assert!(moved.is_complete() && moved.copies.is_none());
        assert_eq!(phone.names("internal/from"), Vec::<String>::new());
        assert_eq!(phone.names("internal/to"), ["a 2.txt", "a.txt", "b.txt"]);
        let other = fs::read_to_string(phone.path("internal/to/a.txt"));
        assert_eq!(other.unwrap(), "other");
        assert_eq!(
            fs::read_to_string(phone.path("internal/to/a 2.txt")).unwrap(),
            "a"
        );
        // A folder that was moved keeps its contents, also for whoever has it open.
        let _ = phone
            .move_item((INTERNAL, "/to"), (INTERNAL, "/from"))
            .unwrap();
        assert_eq!(phone.list(INTERNAL, "/from/to").unwrap().0.len(), 3);
        faults::NO_EXCLUSIVE_RENAME.set(false);
    }
}

#[test]
fn moving_to_the_card_deletes_only_what_was_copied() {
    let phone = Phone::new();
    phone.write("internal/folder/a.txt", "a");
    phone.write("internal/folder/inside/b.txt", "b");
    let moved = phone.move_item((INTERNAL, "/folder"), (CARD, "/")).unwrap();
    assert!(moved.is_complete(), "{moved:?}");
    assert_eq!(phone.names("internal"), Vec::<String>::new());
    assert_eq!(phone.names("card/folder"), ["a.txt", "inside"]);

    // What can't be copied stays, and the folder around it too.
    if !phone.has_links() {
        return;
    }
    phone.write("internal/folder/a.txt", "new");
    symlink("a.txt", phone.path("internal/folder/link")).unwrap();
    let moved = phone.move_item((INTERNAL, "/folder"), (CARD, "/")).unwrap();
    assert!(!moved.is_complete());
    assert_eq!(phone.names("internal/folder"), ["link"]);
    assert_eq!(moved.kept, [(at("/folder"), KeptReason::NotEmpty)]);
    assert_eq!(phone.names("card/folder 2"), ["a.txt"]);
}

/// Runs something before a file is read for the fifth time.
fn after_a_megabyte(mut action: impl FnMut() + 'static) {
    let mut pieces = 0;
    ON_READ.set(Some(Box::new(move || {
        pieces += 1;
        if pieces == 5 {
            action();
        }
    })));
}

#[test]
fn an_interrupted_copy_never_looks_complete() {
    let phone = Phone::new();
    phone.write("internal/big.bin", vec![7; 5 << 20]);
    for has_notes in [true, false] {
        faults::NO_NOTES.set(!has_notes);
        let stop = Stop::new();
        let request = stop.clone();
        after_a_megabyte(move || request.stop());
        let (path, root) = (at("/big.bin"), at("/"));
        let files = &phone.files;
        let mut ignore = |_| {};
        let moved = files.move_item((INTERNAL, &path), (CARD, &root), &stop, &mut ignore);
        let moved = block_on(moved);
        assert!(moved.is_err() || !moved.unwrap().is_complete());
        ON_READ.set(None);
        faults::NO_NOTES.set(false);
        assert!(!phone.names("card").contains(&"big.bin".into()));
        assert_eq!(phone.names("internal"), ["big.bin"]);
    }
}

#[test]
fn a_storage_without_notes_takes_large_files() {
    // Android's shared storage is like that.
    faults::NO_NOTES.set(true);
    let phone = Phone::new();
    let file = fs::File::create(phone.path("internal/big.bin")).unwrap();
    file.set_len(300 << 20).unwrap();
    let report = phone.copy((INTERNAL, "/big.bin"), (CARD, "/"));
    faults::NO_NOTES.set(false);
    assert!(report.unwrap().is_complete());
    let copy = fs::metadata(phone.path("card/big.bin")).unwrap();
    assert_eq!(copy.len(), 300 << 20);
}

#[test]
fn a_card_that_is_taken_out_is_noticed() {
    let Some(phone) = Phone::with_links() else {
        return;
    };
    phone.write("internal/a.txt", "a");
    phone.write("card/b.txt", "b");
    phone.list(CARD, "/").unwrap();
    fs::remove_file(phone.path("card-link")).unwrap();
    // Nothing is there, or another file system. Both mean that the card is gone.
    for is_other in [false, true] {
        if is_other {
            symlink("/dev", phone.path("card-link")).unwrap();
        }
        let storages = block_on(phone.files.session().storages()).unwrap();
        assert_eq!(storages.len(), 1);
        assert_eq!(phone.list(CARD, "/"), Err(Error::NotFound));
        assert!(phone.copy((INTERNAL, "/a.txt"), (CARD, "/")).is_err());
        assert!(phone.move_item((CARD, "/b.txt"), (INTERNAL, "/")).is_err());
        assert_eq!(phone.list(INTERNAL, "/").unwrap().0.len(), 1);
    }
}

#[test]
fn a_card_that_is_taken_out_during_a_copy_ends_it() {
    let Some(phone) = Phone::with_links() else {
        return;
    };
    phone.write("card/folder/a.bin", vec![1; 3 << 20]);
    phone.write("card/folder/b.bin", vec![2; 3 << 20]);
    let link = phone.path("card-link");
    after_a_megabyte(move || fs::remove_file(&link).unwrap());
    let moved = phone.move_item((CARD, "/folder"), (INTERNAL, "/"));
    ON_READ.set(None);
    assert!(moved.is_err() || !moved.unwrap().is_complete());
    // Every original is still there, because its copy or its deletion failed.
    assert_eq!(phone.names("card/folder"), ["a.bin", "b.bin"]);
    let copies = phone.names("internal/folder");
    assert!(!copies.contains(&"b.bin".into()), "{copies:?}");
}

#[test]
fn an_upload_is_complete_or_not_there() {
    let phone = Phone::new();
    let local = &phone.files.local;
    let date = DateTime {
        year: 2026,
        month: 7,
        day: 1,
        hour: 12,
        minute: 30,
        second: 5,
        utc_offset_minutes: Some(120),
    };
    let send = |name| block_on(local.send(INTERNAL, None, name, 3, Some(date)));

    let mut upload = send("a.txt").unwrap();
    block_on(upload.write(b"ab".to_vec())).unwrap();
    block_on(upload.write(b"c".to_vec())).unwrap();
    let id = block_on(upload.finish()).unwrap();
    let entry = block_on(local.child(INTERNAL, None, id)).unwrap().unwrap();
    assert_eq!(
        (&*entry.name, entry.kind),
        ("a.txt", EntryKind::File { size: 3 })
    );
    let time = fs::metadata(phone.path("internal/a.txt")).unwrap();
    let since = time
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH);
    assert_eq!(since.unwrap().as_secs(), 1_782_901_805);

    // Too much, too little, stopped, or dropped.
    let mut upload = send("b.txt").unwrap();
    assert!(block_on(upload.write(b"abcd".to_vec())).is_err());
    drop(upload);
    let mut upload = send("b.txt").unwrap();
    block_on(upload.write(b"ab".to_vec())).unwrap();
    assert!(block_on(upload.finish()).is_err());
    assert_eq!(block_on(send("b.txt").unwrap().cancel()), None);
    // Nothing is replaced.
    let taken = send("a.txt").err().unwrap();
    assert!(matches!(taken.reason, SendFailure::Device(_)));
    assert_eq!(phone.names("internal"), ["a.txt"]);
}

#[test]
fn files_are_read_from_any_position() {
    let phone = Phone::new();
    phone.write("internal/a.txt", "0123456789");
    let id = object(&phone, INTERNAL, "a.txt");
    let local = &phone.files.local;
    let part = |from, len| {
        let part = block_on(local.read_part(INTERNAL, id, from, len));
        part.unwrap().unwrap().bytes
    };
    assert_eq!(part(3, 4), b"3456");
    assert_eq!(part(8, 16 << 20), b"89");
    // Never as much memory as somebody asks for.
    assert!(block_on(local.read_part(INTERNAL, id, 0, u32::MAX)).is_err());
    assert_eq!(part(u64::MAX, 4), b"");
}

#[test]
fn only_the_case_of_a_name_can_change() {
    for name in ["photo.JPG", "folder"] {
        let phone = Phone::new();
        phone.write("internal/photo 2.jpg", "other");
        if name == "folder" {
            phone.write("internal/folder/a.txt", "a");
        } else {
            phone.write("internal/photo.JPG", "a");
        }
        let new = if name == "folder" {
            "Folder"
        } else {
            "photo.jpg"
        };
        let session = phone.files.session();
        let path = at("/").child(name).unwrap();
        block_on(session.rename(INTERNAL, &path, new)).unwrap();
        let mut expected = [new, "photo 2.jpg"];
        expected.sort_unstable();
        assert_eq!(phone.names("internal"), expected);
    }
}

#[test]
fn a_large_folder_appears_bit_by_bit() {
    let phone = Phone::new();
    fs::create_dir(phone.path("internal/many")).unwrap();
    std::thread::scope(|scope| {
        for start in 0..8 {
            let folder = phone.path("internal/many");
            scope.spawn(move || {
                for number in (start..10_000).step_by(8) {
                    fs::File::create(folder.join(number.to_string())).unwrap();
                }
            });
        }
    });
    let list = async {
        let session = phone.files.session();
        let mut listing = session.list(INTERNAL, &at("/many")).await.unwrap();
        let first = listing.next_page().await.unwrap().unwrap().len();
        let mut all = first;
        while let Some(page) = listing.next_page().await.unwrap() {
            all += page.len();
        }
        (first, all)
    };
    let (first, all) = block_on(list);
    assert!(first < 1000, "{first}");
    assert_eq!(all, 10_000);
}

#[test]
fn deleting_and_renaming_keep_the_numbers_of_everything_else() {
    let phone = Phone::new();
    phone.write("internal/folder/a.txt", "a");
    let session = phone.files.session();
    let folder = object(&phone, INTERNAL, "folder");
    block_on(session.rename(INTERNAL, &at("/folder"), "Folder")).unwrap();
    // The same one has a new name, even if only its case is another.
    assert_eq!(object(&phone, INTERNAL, "Folder"), folder);
    block_on(session.delete(INTERNAL, &at("/Folder"))).unwrap();
    phone.write("internal/Folder/b.txt", "b");
    assert_ne!(object(&phone, INTERNAL, "Folder"), folder);
    let old = block_on(phone.files.local.list(INTERNAL, Some(folder)));
    assert_eq!(old.err(), Some(Error::Changed));
}

#[test]
fn a_file_that_appears_in_an_empty_folder_is_not_deleted_with_it() {
    let phone = Phone::new();
    phone.write("internal/folder/a.txt", "a");
    let local = &phone.files.local;
    let id = object(&phone, INTERNAL, "folder");
    // Something was saved in it after it was found to be empty.
    assert_eq!(block_on(local.delete_empty(INTERNAL, id)), Ok(Ok(false)));
    assert_eq!(phone.names("internal/folder"), ["a.txt"]);
    fs::remove_file(phone.path("internal/folder/a.txt")).unwrap();
    assert_eq!(block_on(local.delete_empty(INTERNAL, id)), Ok(Ok(true)));
    assert_eq!(phone.names("internal"), Vec::<String>::new());
}

/// The size and the date in seconds stay the same.
#[test]
fn an_original_that_changes_is_never_deleted() {
    let phone = Phone::new();
    let old = vec![1; 2 << 20];
    let mut new = old.clone();
    new[0] = 2;
    let date = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_782_901_805);
    let write = move |path: &Path, contents: &[u8]| {
        // Two changes within the same tick of the system's clock look the same. The app never
        // deletes a file that was just changed, but the tests turn that off.
        std::thread::sleep(std::time::Duration::from_millis(30));
        fs::write(path, contents).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(date).unwrap();
    };
    let path = phone.path("internal/a.bin");
    for is_replaced in [false, true] {
        write(&path, &old);
        let (place, new, other) = (path.clone(), new.clone(), phone.path("internal/new"));
        after_a_megabyte(move || {
            if is_replaced {
                write(&other, &new);
                fs::rename(&other, &place).unwrap();
            } else {
                write(&place, &new);
            }
        });
        let moved = phone.move_item((INTERNAL, "/a.bin"), (CARD, "/"));
        ON_READ.set(None);
        assert!(moved.is_err() || !moved.unwrap().is_complete());
        assert_eq!(fs::read(&path).unwrap()[0], 2);
    }

    // After it was read.
    write(&path, &old);
    let id = object(&phone, INTERNAL, "a.bin");
    let local = &phone.files.local;
    let contents = block_on(local.read(INTERNAL, id, 0, 0)).unwrap().unwrap();
    let proof = contents.proof();
    write(&path, &new);
    let deleted = block_on(local.delete_copied(INTERNAL, id, proof));
    assert_eq!(deleted, Ok(Err(Error::Changed)));
    let contents = block_on(local.read(INTERNAL, id, 0, 0)).unwrap().unwrap();
    // A folder with its name is something else.
    fs::remove_file(&path).unwrap();
    phone.write("internal/a.bin/b.txt", "b");
    let deleted = block_on(local.delete_copied(INTERNAL, id, contents.proof()));
    assert_eq!(deleted, Ok(Err(Error::Changed)));
    assert_eq!(phone.names("internal/a.bin"), ["b.txt"]);
}

#[test]
fn an_original_that_was_just_changed_stays() {
    let phone = Phone::new();
    phone.write("internal/a.txt", "a");
    JUST_CHANGED.set(true);
    let moved = phone.move_item((INTERNAL, "/a.txt"), (CARD, "/"));
    JUST_CHANGED.set(false);
    assert_eq!(
        moved.unwrap().kept,
        [(at("/a.txt"), KeptReason::JustChanged)]
    );
    assert_eq!(phone.names("internal"), ["a.txt"]);
    assert_eq!(phone.names("card"), ["a.txt"]);
}

#[test]
fn empty_folders_stay_if_a_move_is_stopped() {
    let phone = Phone::new();
    phone.write("internal/folder/big.bin", vec![7; 5 << 20]);
    fs::create_dir_all(phone.path("internal/folder/empty/sub")).unwrap();
    let stop = Stop::new();
    let request = stop.clone();
    after_a_megabyte(move || request.stop());
    let moved = block_on(phone.files.move_item(
        (INTERNAL, &at("/folder")),
        (CARD, &at("/")),
        &stop,
        &mut |_| {},
    ));
    ON_READ.set(None);
    let kept = moved.unwrap().kept.len();
    assert_eq!(kept, 3);
    assert_eq!(phone.names("internal/folder"), ["big.bin", "empty"]);
    assert_eq!(phone.names("internal/folder/empty"), ["sub"]);
}

#[test]
fn an_empty_folder_that_was_not_created_stays() {
    use std::os::unix::fs::PermissionsExt;
    let phone = Phone::new();
    fs::create_dir_all(phone.path("internal/folder/empty")).unwrap();
    fs::create_dir(phone.path("card/target")).unwrap();
    let target = phone.path("card/target");
    let set = |mode| fs::set_permissions(&target, fs::Permissions::from_mode(mode)).unwrap();
    set(0o555);
    let is_closed = fs::write(target.join("x"), "").is_err();
    if is_closed {
        let moved = phone.move_item((INTERNAL, "/folder"), (CARD, "/target"));
        assert!(moved.is_err() || moved.unwrap().kept.len() == 2);
        assert_eq!(phone.names("internal/folder"), ["empty"]);
    } else {
        eprintln!("skipped: this storage has no permissions");
    }
    set(0o755);
}

#[test]
fn a_full_storage_ends_a_move_without_losing_anything() {
    let phone = Phone::new();
    phone.write("internal/folder/a.bin", vec![1; 1 << 20]);
    phone.write("internal/folder/b.bin", vec![2; 1 << 20]);
    let all = ["a.bin", "b.bin"];
    // It is known before, or it fills up meanwhile.
    faults::FREE.set(Some(1 << 20));
    let moved = phone.move_item((INTERNAL, "/folder"), (CARD, "/"));
    faults::FREE.set(None);
    assert!(matches!(
        moved,
        Err(PhoneCopyError::Copy(PullError::NotEnoughSpace { .. }))
    ));
    assert_eq!(phone.names("internal/folder"), all);
    assert_eq!(phone.names("card"), Vec::<String>::new());

    faults::FULL_AT.set(Some(600_000));
    let moved = phone.move_item((INTERNAL, "/folder"), (CARD, "/"));
    faults::FULL_AT.set(None);
    assert!(moved.is_err() || !moved.unwrap().is_complete());
    assert_eq!(phone.names("internal/folder"), all);
    let copies = phone.path("card/folder");
    if copies.exists() {
        assert!(
            names(&copies)
                .iter()
                .all(|name| name.starts_with(".ferry-"))
        );
    }
}

#[test]
fn what_ended_copies_have_left_is_removed() {
    let phone = Phone::new();
    phone.write("internal/a.txt", "all of it");
    faults::NO_NOTES.set(true);
    let size = 9;
    let session = phone.files.session();
    let (entries, _) = phone.list(INTERNAL, "/").unwrap();
    let path = at("/a.txt");
    let modified = entries[0].modified;
    let source = crate::mac_folder::Source::new(session.device(), INTERNAL, &path, size, modified);
    // As if Android had ended the app three times.
    for number in 0..3 {
        let name = format!("card/.ferry-{:016x}-{number}.partial", source.place());
        phone.write(&name, "all");
    }
    phone.write("card/.ferry-0000000000000000-0.partial", "of another file");
    // Not while another copy of it is running, which may be using them.
    let card = phone.files.local.folder(CARD, None).unwrap();
    let running = card.remove_leftovers(source.place());
    let name = format!("card/.ferry-{:016x}-0.partial", source.place());
    phone.write(&name, "all");
    let second = card.remove_leftovers(source.place());
    assert!(phone.path(&name).exists());
    drop((running, second));

    let copied = phone.copy((INTERNAL, "/a.txt"), (CARD, "/"));
    faults::NO_NOTES.set(false);
    assert!(copied.unwrap().is_complete());
    let left = [".ferry-0000000000000000-0.partial", "a.txt"];
    assert_eq!(phone.names("card"), left);
}

#[test]
fn a_storage_keeps_its_number() {
    // A changed number would leave files behind after an update.
    let id = |uuid| LocalStorage::id_of(false, uuid, "/storage/x");
    assert_eq!(LocalStorage::id_of(true, None, "/storage/x"), 1);
    assert_eq!(id(Some("1234-ABCD")), CARD_NUMBER);
    assert_eq!(id(Some("1234-abcd")), CARD_NUMBER);
    // Android may not know the UUID of a card.
    assert!(id(None) != 1 && id(None) != CARD_NUMBER);

    let phone = Phone::new();
    let storage = LocalStorage {
        id: 1,
        name: "x".into(),
        removable: true,
        path: phone.path("card"),
    };
    let files = PhoneFiles::new(vec![storage.clone(), storage]);
    assert_eq!(block_on(files.session().storages()).unwrap().len(), 1);
}

const CARD_NUMBER: u64 = 0xbd84_3d14_b01a_299c;

#[test]
fn a_name_that_only_looks_taken_gets_a_number() {
    let phone = Phone::new();
    phone.write("internal/kız.jpg", "new");
    phone.write("internal/folder/kiz.jpg", "old");
    let moved = phone.move_item((INTERNAL, "/kız.jpg"), (INTERNAL, "/folder"));
    assert!(moved.unwrap().is_complete());
    assert_eq!(phone.names("internal/folder"), ["kiz.jpg", "kız 2.jpg"]);
}

#[test]
fn a_file_that_takes_the_name_meanwhile_is_not_replaced() {
    let phone = Phone::new();
    phone.write("internal/photo.JPG", "mine");
    let other = phone.path("internal/photo.jpg");
    BETWEEN.set(Some(Box::new(move || fs::write(&other, "other").unwrap())));
    let session = phone.files.session();
    let renamed = block_on(session.rename(INTERNAL, &at("/photo.JPG"), "photo.jpg"));
    let has_run = phone.names("internal").len() == 2;
    BETWEEN.set(None);
    // Only storage that ignores the case needs the second step.
    if has_run {
        assert!(renamed.is_err());
        let read = |name: &str| fs::read_to_string(phone.path("internal").join(name)).unwrap();
        assert_eq!(read("photo.jpg"), "other");
        assert_eq!(read("photo 2.jpg"), "mine");
    }
}

#[test]
fn a_tree_that_is_too_deep_is_not_deleted_in_part() {
    let phone = Phone::new();
    let deep = ["d"; crate::pull::MAX_DEPTH + 1].join("/");
    fs::create_dir_all(phone.path("internal/folder").join(deep)).unwrap();
    phone.write("internal/folder/a.txt", "a");
    let deleted = block_on(phone.files.session().delete(INTERNAL, &at("/folder")));
    assert_eq!(deleted, Err(ChangeError::Refused(Error::AccessDenied)));
    assert_eq!(phone.names("internal/folder"), ["a.txt", "d"]);
}
