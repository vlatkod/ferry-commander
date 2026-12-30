// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Lists folders on virtual phones, which run the whole MTP exchange without
//! hardware.

use std::path::Path;
use std::sync::Arc;

use ferry_core::{
    DeviceManager, DevicePath, Entry, EntryKind, Error, Listing, Session, StorageId,
    register_virtual_device, unregister_virtual_device,
};
use futures_executor::block_on;
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig, rekey_virtual_object};

mod network;

fn phone(serial: &str, folder: &Path) -> VirtualDeviceConfig {
    VirtualDeviceConfig {
        model: serial.into(),
        serial: serial.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal storage".into(),
            capacity: 1_000_000_000,
            backing_dir: folder.to_path_buf(),
            read_only: false,
        }],
        watch_backing_dirs: false,
        ..Default::default()
    }
}

/// Connects a virtual phone, opens it and passes its session to `test`.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn with_phone(config: &VirtualDeviceConfig, test: impl AsyncFnOnce(Arc<Session>, StorageId)) {
    let info = register_virtual_device(config);
    block_on(async {
        let manager = DeviceManager::for_virtual_phones();
        let found = manager.discover().await.unwrap();
        let phone = found
            .into_iter()
            .find(|device| device.name.as_deref() == Some(config.model.as_str()))
            .unwrap();
        let session = manager.open(&phone.id).await.unwrap();
        let storage = session.storages().await.unwrap()[0].id;
        test(session, storage).await;
        manager.close(&phone.id).await;
    });
    unregister_virtual_device(info.location_id);
}

async fn list(session: &Arc<Session>, storage: StorageId, path: &str) -> Result<Listing, Error> {
    session.list(storage, &DevicePath::new(path)?).await
}

async fn read(session: &Arc<Session>, storage: StorageId, path: &str) -> Result<Vec<Entry>, Error> {
    let mut listing = list(session, storage, path).await?;
    let mut entries = Vec::new();
    while let Some(page) = listing.next_page().await? {
        entries.extend(page);
    }
    Ok(entries)
}

#[test]
fn reads_names_sizes_and_dates() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(folder.path().join("Download/写真 😀")).unwrap();
    let file = std::fs::File::create(folder.path().join("Download/a:b.pdf")).unwrap();
    file.set_len(156_000).unwrap();
    // 2026-12-19 08:20:05 UTC.
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_797_668_405))
        .unwrap();
    drop(file);

    with_phone(
        &phone("freight-ls-basic", folder.path()),
        async |session, storage| {
            let mut entries = read(&session, storage, "/Download").await.unwrap();
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].name, "a:b.pdf");
            assert_eq!(entries[0].kind, EntryKind::File { size: 156_000 });
            let date = entries[0].modified.unwrap();
            assert_eq!(
                (date.year, date.month, date.day, date.hour, date.minute),
                (2026, 12, 19, 8, 20)
            );
            assert_eq!(date.utc_offset_minutes, None);
            assert_eq!(entries[1].name, "写真 😀");
            assert_eq!(entries[1].kind, EntryKind::Folder);

            let empty = read(&session, storage, "/Download/写真 😀").await;
            assert_eq!(empty, Ok(vec![]));
            let file = read(&session, storage, "/Download/a:b.pdf").await;
            assert_eq!(file, Err(Error::NotAFolder));
            let missing = read(&session, storage, "/download").await;
            assert_eq!(missing, Err(Error::NotFound));
        },
    );
}

#[test]
fn delivers_ten_thousand_files_in_pages() {
    let folder = tempfile::tempdir().unwrap();
    let camera = folder.path().join("Camera");
    std::fs::create_dir(&camera).unwrap();
    for number in 0..10_000 {
        std::fs::File::create(camera.join(format!("{number:05}.jpg"))).unwrap();
    }

    // Describing files one by one is the slow way for a real phone, but the
    // virtual one needs quadratic time to describe a whole folder at once.
    let config = VirtualDeviceConfig {
        supports_object_prop_list: false,
        ..phone("freight-ls-many", folder.path())
    };
    let test = async |session: Arc<Session>, storage| {
        let mut listing = list(&session, storage, "/Camera").await.unwrap();
        let mut names = Vec::new();
        while let Some(page) = listing.next_page().await.unwrap() {
            assert!(page.len() <= 200);
            names.extend(page.into_iter().map(|entry| entry.name));
        }
        assert_eq!(listing.unreadable(), 0);
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 10_000);
    };
    with_phone(&config, test);
    network::with_wifi_phone(folder.path(), test);
}

#[test]
fn finds_a_folder_again_after_the_phone_renumbered_it() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("Documents")).unwrap();
    std::fs::write(folder.path().join("Documents/a.txt"), "a").unwrap();

    with_phone(
        &phone("freight-ls-rekey", folder.path()),
        async |session, storage| {
            assert_eq!(
                read(&session, storage, "/Documents").await.unwrap().len(),
                1
            );
            rekey_virtual_object("freight-ls-rekey", Path::new("Documents")).unwrap();
            assert_eq!(
                read(&session, storage, "/Documents").await.unwrap().len(),
                1
            );
        },
    );
}
