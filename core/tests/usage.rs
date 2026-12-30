// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finds out what fills virtual phones, which run the whole MTP exchange without hardware.

use std::fs;

use ferry_core::{
    Amount, DeviceManager, FileType, StorageUsage, UsageFilter, UsageState,
    register_virtual_device, unregister_virtual_device,
};
use futures_executor::block_on;
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};

#[test]
fn a_card_with_many_folders_is_read_completely() {
    let folder = tempfile::tempdir().unwrap();
    for number in 0..60 {
        let path = format!("DCIM/{}/{number}", number % 7);
        let path = folder.path().join(path);
        fs::create_dir_all(&path).unwrap();
        for name in ["a.jpg", "b.mp4", ".thumbnail.jpg", "c"] {
            fs::write(path.join(name), vec![1; number + 1]).unwrap();
        }
    }
    let storage = |name: &str, folder: &std::path::Path| VirtualStorageConfig {
        description: name.into(),
        capacity: 1_000_000_000,
        backing_dir: folder.to_path_buf(),
        read_only: false,
    };
    let internal = tempfile::tempdir().unwrap();
    fs::write(internal.path().join("x.zip"), "123").unwrap();
    let config = VirtualDeviceConfig {
        model: "freight-usage".into(),
        serial: "freight-usage".into(),
        storages: vec![
            storage("Internal", internal.path()),
            storage("Card", folder.path()),
        ],
        watch_backing_dirs: false,
        ..Default::default()
    };
    let info = register_virtual_device(&config);
    block_on(async {
        let manager = DeviceManager::for_virtual_phones();
        let found = manager.discover().await.unwrap();
        let phone = found
            .iter()
            .find(|phone| phone.name.as_deref() == Some("freight-usage"));
        let phone = phone.unwrap().id.clone();
        let session = manager.open(&phone).await.unwrap();
        let storages = session.storages().await.unwrap();
        let mut sizes = Vec::new();
        for storage in &storages {
            let usage = StorageUsage::new(storage.id);
            usage.read(&session);
            let mut snapshot = usage.next(0).await;
            while snapshot.state != UsageState::Complete {
                assert_eq!(snapshot.state, UsageState::Reading);
                snapshot = usage.next(snapshot.revision).await;
            }
            assert_eq!(snapshot.unreadable, 0);
            let files = usage.files(&UsageFilter::default(), 5);
            sizes.push((snapshot.types.map(|(_, amount)| amount), files.files));
        }
        let amount = |count, size| Amount { count, size };
        let none = Amount::default();
        // 1 + 2 + … + 60 bytes for each of the four names.
        let card = [
            amount(120, 3660),
            amount(60, 1830),
            none,
            none,
            none,
            amount(60, 1830),
        ];
        assert_eq!(sizes[1].0, card);
        assert!(sizes[1].1[..4].iter().all(|file| file.size == 60));
        assert_eq!(sizes[0].0, [none, none, none, none, amount(1, 3), none]);
        assert_eq!(sizes[0].1[0].file_type, FileType::Archive);
        manager.close(&phone).await;
    });
    unregister_virtual_device(info.location_id);
}
