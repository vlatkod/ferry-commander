// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Creates, renames, moves and deletes on virtual phones, and checks the files
//! behind them.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferry_core::{
    Abilities, ChangeError, DateTime, DeviceManager, DevicePath, EntryKind, Error, NameError,
    Session, StorageId, register_virtual_device, unregister_virtual_device,
};
use futures_executor::block_on;
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig, rekey_virtual_object};

/// Every file and folder below `root`, with the contents of the files.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn files(root: &Path) -> Vec<String> {
    fn add(root: &Path, folder: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().display().to_string();
            if path.is_dir() {
                found.push(format!("{name}/"));
                add(root, &path, found);
            } else {
                let contents = fs::read_to_string(&path).unwrap();
                found.push(format!("{name}={contents}"));
            }
        }
    }
    let mut found = Vec::new();
    add(root, root, &mut found);
    found.sort();
    found
}

/// What every test phone holds.
const START: [&str; 7] = [
    "A/",
    "A/Sub/",
    "A/Sub/deep.txt=deep",
    "A/a.txt=a",
    "A/b.txt=b",
    "B/",
    "B/A.TXT=other",
];

struct Phone {
    folder: tempfile::TempDir,
    session: Arc<Session>,
    storage: StorageId,
}

impl Phone {
    fn files(&self) -> Vec<String> {
        files(self.folder.path())
    }
}

fn path(text: &str) -> DevicePath {
    DevicePath::new(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

/// Connects a virtual phone holding [`START`], and passes it to `test`.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn with_phone(
    serial: &str,
    configure: impl FnOnce(&mut VirtualDeviceConfig),
    test: impl AsyncFnOnce(Phone),
) {
    let folder = tempfile::tempdir().unwrap();
    for name in START {
        match name.split_once('=') {
            Some((name, contents)) => fs::write(folder.path().join(name), contents).unwrap(),
            None => fs::create_dir(folder.path().join(name)).unwrap(),
        }
    }
    let mut config = VirtualDeviceConfig {
        model: serial.into(),
        serial: serial.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal storage".into(),
            capacity: 1_000_000_000,
            backing_dir: PathBuf::from(folder.path()),
            read_only: false,
        }],
        watch_backing_dirs: false,
        ..Default::default()
    };
    configure(&mut config);
    let info = register_virtual_device(&config);
    block_on(async {
        let manager = DeviceManager::for_virtual_phones();
        let found = manager.discover().await.unwrap();
        let found = found
            .into_iter()
            .find(|device| device.name.as_deref() == Some(serial))
            .unwrap();
        let session = manager.open(&found.id).await.unwrap();
        let storage = session.storages().await.unwrap()[0].id;
        test(Phone {
            folder,
            session,
            storage,
        })
        .await;
        manager.close(&found.id).await;
    });
    unregister_virtual_device(info.location_id);
}

/// `START` after some entries were removed and others added.
fn changed(removed: &[&str], added: &[&str]) -> Vec<String> {
    let mut expected: Vec<String> = START
        .iter()
        .filter(|name| !removed.contains(name))
        .chain(added)
        .map(|&name| name.to_owned())
        .collect();
    expected.sort();
    expected
}

#[test]
fn creates_folders() {
    with_phone(
        "freight-new",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let storage = phone.storage;
            session
                .create_folder(storage, &path("/"), "New 写真")
                .await
                .unwrap();
            session
                .create_folder(storage, &path("/A/Sub"), "inner")
                .await
                .unwrap();
            assert_eq!(phone.files(), changed(&[], &["New 写真/", "A/Sub/inner/"]));

            for (parent, name) in [("/", "a"), ("/A", "SUB"), ("/A", "A.txt")] {
                let result = session.create_folder(storage, &path(parent), name).await;
                assert_eq!(result, Err(NameError::Taken.into()), "{name}");
            }
            let result = session.create_folder(storage, &path("/A"), "x:y").await;
            assert_eq!(result, Err(NameError::Forbidden(':').into()));
            let result = session.create_folder(storage, &path("/nowhere"), "x").await;
            assert_eq!(result, Err(Error::NotFound.into()));
            let result = session.create_folder(storage, &path("/A/a.txt"), "x").await;
            assert_eq!(result, Err(Error::NotAFolder.into()));
            assert_eq!(phone.files(), changed(&[], &["New 写真/", "A/Sub/inner/"]));
        },
    );
}

#[test]
fn renames_without_overwriting() {
    with_phone(
        "freight-rename",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let storage = phone.storage;
            for name in ["b.txt", "B.TXT", "sub"] {
                let result = session.rename(storage, &path("/A/a.txt"), name).await;
                assert_eq!(result, Err(NameError::Taken.into()), "{name}");
            }
            for name in ["", "..", "../x", "a.txt."] {
                let result = session.rename(storage, &path("/A/a.txt"), name).await;
                assert!(matches!(result, Err(ChangeError::Name(_))), "{name}");
            }
            assert_eq!(phone.files(), START);

            // The same name again changes nothing, but the item has to be there.
            let same = session.rename(storage, &path("/A/a.txt"), "a.txt").await;
            assert_eq!(same, Ok(()));
            let gone = session.rename(storage, &path("/A/c.txt"), "c.txt").await;
            assert_eq!(gone, Err(Error::NotFound.into()));

            // Only the case.
            session
                .rename(storage, &path("/A/a.txt"), "A.txt")
                .await
                .unwrap();
            assert_eq!(phone.files(), changed(&["A/a.txt=a"], &["A/A.txt=a"]));

            session
                .rename(storage, &path("/A/A.txt"), "c.txt")
                .await
                .unwrap();
            assert_eq!(phone.files(), changed(&["A/a.txt=a"], &["A/c.txt=a"]));
            let old = session.rename(storage, &path("/A/A.txt"), "d.txt").await;
            assert_eq!(old, Err(Error::NotFound.into()));

            // A folder keeps what is in it.
            session.rename(storage, &path("/A"), "C").await.unwrap();
            let expected = [
                "B/",
                "B/A.TXT=other",
                "C/",
                "C/Sub/",
                "C/Sub/deep.txt=deep",
                "C/b.txt=b",
                "C/c.txt=a",
            ];
            assert_eq!(phone.files(), expected);
        },
    );
}

#[test]
fn moves_without_overwriting() {
    with_phone(
        "freight-move",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let storage = phone.storage;
            let refused = [
                // Another case of the name is there.
                ("/A/a.txt", "/B", ChangeError::Name(NameError::Taken)),
                // Where it already is.
                ("/A/a.txt", "/A", ChangeError::Name(NameError::Taken)),
                ("/A", "/A", ChangeError::IntoItself),
                ("/A", "/A/Sub", ChangeError::IntoItself),
                ("/A/a.txt", "/A/b.txt", Error::NotAFolder.into()),
                ("/A/a.txt", "/nowhere", Error::NotFound.into()),
                ("/A/gone", "/B", Error::NotFound.into()),
            ];
            for (from, into, error) in refused {
                let result = session.move_item(storage, &path(from), &path(into)).await;
                assert_eq!(result, Err(error), "{from} into {into}");
            }
            assert_eq!(phone.files(), START);

            session
                .move_item(storage, &path("/A/b.txt"), &path("/B"))
                .await
                .unwrap();
            session
                .move_item(storage, &path("/A/Sub"), &path("/"))
                .await
                .unwrap();
            let expected = [
                "A/",
                "A/a.txt=a",
                "B/",
                "B/A.TXT=other",
                "B/b.txt=b",
                "Sub/",
                "Sub/deep.txt=deep",
            ];
            assert_eq!(phone.files(), expected);

            session
                .move_item(storage, &path("/Sub"), &path("/B"))
                .await
                .unwrap();
            assert!(phone.files().contains(&"B/Sub/deep.txt=deep".to_owned()));
        },
    );
}

#[test]
fn the_capital_sharp_s_does_not_hide_an_existing_file() {
    with_phone(
        "freight-sharp-s",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let storage = phone.storage;
            let root = phone.folder.path();
            fs::write(root.join("A/STRA\u{1e9e}E.txt"), "new").unwrap_or_else(|e| panic!("{e}"));
            fs::write(root.join("B/stra\u{df}e.txt"), "old").unwrap_or_else(|e| panic!("{e}"));
            fs::write(root.join("B/other.txt"), "other").unwrap_or_else(|e| panic!("{e}"));
            let before = phone.files();
            let capital = path("/A/STRA\u{1e9e}E.txt");
            let taken = Err(NameError::Taken.into());
            let moved = session.move_item(storage, &capital, &path("/B")).await;
            assert_eq!(moved, taken);
            let other = path("/B/other.txt");
            let renamed = session.rename(storage, &other, "STRA\u{1e9e}E.txt").await;
            assert_eq!(renamed, taken);
            assert_eq!(phone.files(), before);
        },
    );
}

#[test]
fn deletes_files_and_folders() {
    with_phone(
        "freight-delete",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let storage = phone.storage;
            session.delete(storage, &path("/A/a.txt")).await.unwrap();
            assert_eq!(phone.files(), changed(&["A/a.txt=a"], &[]));

            let again = session.delete(storage, &path("/A/a.txt")).await;
            assert_eq!(again, Err(Error::NotFound.into()));
            let other_case = session.delete(storage, &path("/A/B.txt")).await;
            assert_eq!(other_case, Err(Error::NotFound.into()));

            session.delete(storage, &path("/A")).await.unwrap();
            assert_eq!(phone.files(), ["B/", "B/A.TXT=other"]);
        },
    );
}

#[test]
fn deletes_only_what_was_seen() {
    with_phone(
        "freight-delete-seen",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let (storage, file) = (phone.storage, path("/A/a.txt"));
            let before = phone.files();
            let mut listing = session.list(storage, &path("/A")).await.unwrap();
            let mut seen = None;
            while let Some(entries) = listing.next_page().await.unwrap() {
                seen = seen.or(entries.into_iter().find(|entry| entry.name == "a.txt"));
            }
            let seen = seen.unwrap();
            let EntryKind::File { size } = seen.kind else {
                panic!("a.txt is a folder");
            };
            let changed_since = Err(ChangeError::Failed(Error::Changed));
            let date = Some(DateTime::new((1999, 1, 2), (3, 4, 5), None));
            let larger = EntryKind::File { size: size + 1 };
            for (kind, modified) in [
                (larger, seen.modified),
                (seen.kind, date),
                (EntryKind::Folder, seen.modified),
            ] {
                let result = session.delete_seen(storage, &file, kind, modified).await;
                assert_eq!(result, changed_since);
                assert_eq!(phone.files(), before);
            }
            let result = session.delete_seen(storage, &file, seen.kind, seen.modified);
            result.await.unwrap();
            assert_eq!(phone.files(), changed(&["A/a.txt=a"], &[]));
        },
    );
}

#[test]
fn a_storage_root_is_never_changed() {
    with_phone(
        "freight-root",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let storage = phone.storage;
            let top = path("/");
            let root = Err(ChangeError::StorageRoot);
            assert_eq!(session.delete(storage, &top).await, root);
            assert_eq!(session.rename(storage, &top, "x").await, root);
            assert_eq!(session.move_item(storage, &top, &path("/A")).await, root);
            assert_eq!(phone.files(), START);
        },
    );
}

#[test]
fn finds_items_again_after_the_phone_renumbered_them() {
    with_phone(
        "freight-change-rekey",
        |_| {},
        async |phone| {
            let session = &phone.session;
            let storage = phone.storage;
            let missing = session.delete(storage, &path("/A/none")).await;
            assert_eq!(missing, Err(Error::NotFound.into()));
            for name in ["A", "A/a.txt"] {
                rekey_virtual_object("freight-change-rekey", Path::new(name)).unwrap();
            }
            session.delete(storage, &path("/A/a.txt")).await.unwrap();
            assert_eq!(phone.files(), changed(&["A/a.txt=a"], &[]));
        },
    );
}

#[cfg(unix)]
#[test]
fn a_folder_that_was_only_partly_deleted_is_reported() {
    use std::os::unix::fs::PermissionsExt;

    with_phone(
        "freight-partly",
        |_| {},
        async |phone| {
            // What is in a folder without write permission can't be removed.
            let locked = phone.folder.path().join("A/Sub");
            let set = |mode| fs::set_permissions(&locked, fs::Permissions::from_mode(mode));
            set(0o500).unwrap();
            let result = phone.session.delete(phone.storage, &path("/A")).await;
            set(0o700).unwrap();
            assert!(
                matches!(result, Err(ChangeError::PartlyDeleted(_))),
                "{result:?}"
            );
            assert!(phone.files().contains(&"A/Sub/deep.txt=deep".to_owned()));
        },
    );
}

#[test]
fn a_read_only_storage_is_reported_and_left_alone() {
    let read_only = |config: &mut VirtualDeviceConfig| config.storages[0].read_only = true;
    with_phone("freight-read-only", read_only, async |phone| {
        let session = &phone.session;
        let storage = phone.storage;
        let abilities = session.abilities(storage).await.unwrap();
        assert_eq!(
            abilities,
            Abilities {
                read_only: true,
                create_folder: false,
                rename: false,
                move_items: false,
                delete: false,
            }
        );
        let file = path("/A/a.txt");
        let refused = Err(ChangeError::ReadOnly);
        let created = session.create_folder(storage, &path("/"), "x").await;
        assert_eq!(created, refused);
        assert_eq!(session.rename(storage, &file, "x").await, refused);
        assert_eq!(session.move_item(storage, &file, &path("/")).await, refused);
        assert_eq!(session.delete(storage, &file).await, refused);
        assert_eq!(phone.files(), START);
    });
}

#[test]
fn a_phone_that_cannot_rename_says_so_first() {
    let no_rename = |config: &mut VirtualDeviceConfig| config.supports_rename = false;
    with_phone("freight-no-rename", no_rename, async |phone| {
        let session = &phone.session;
        let storage = phone.storage;
        let abilities = session.abilities(storage).await.unwrap();
        assert!(!abilities.rename && !abilities.read_only);
        assert!(abilities.create_folder && abilities.move_items && abilities.delete);
        let result = session.rename(storage, &path("/A/a.txt"), "x").await;
        assert_eq!(result, Err(ChangeError::Unsupported));
        assert_eq!(phone.files(), START);
    });
}
