// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Lists virtual phones, which run the whole MTP exchange without hardware.
//!
//! The virtual phones are shared by the whole process, so everything is checked in one
//! test that looks only at its own.

use ferry_core::{
    Device, DeviceManager, DeviceStatus, register_virtual_device, unregister_virtual_device,
};
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};

fn phone(serial: &str, storages: &[(&str, &std::path::Path)]) -> VirtualDeviceConfig {
    VirtualDeviceConfig {
        model: "Freight Commander Test Phone".into(),
        serial: serial.into(),
        storages: storages
            .iter()
            .map(|(name, folder)| VirtualStorageConfig {
                description: (*name).into(),
                capacity: 1_000_000,
                backing_dir: folder.to_path_buf(),
                read_only: false,
            })
            .collect(),
        ..Default::default()
    }
}

#[expect(clippy::unwrap_used, reason = "a failed listing should fail the test")]
fn test_phones() -> Vec<Device> {
    let mut found =
        futures_executor::block_on(DeviceManager::for_virtual_phones().devices()).unwrap();
    found.retain(|device| device.name.as_deref() == Some("Freight Commander Test Phone"));
    found
}

#[test]
fn lists_phones_of_the_same_model_separately_with_their_storages() {
    let internal = tempfile::tempdir().unwrap();
    let card = tempfile::tempdir().unwrap();
    std::fs::write(internal.path().join("photo.jpg"), [0; 1000]).unwrap();

    let first = register_virtual_device(&phone(
        "freight-test-1",
        &[
            ("Internal storage", internal.path()),
            ("SD card", card.path()),
        ],
    ));
    let second = register_virtual_device(&phone(
        "freight-test-2",
        &[("Internal storage", card.path())],
    ));

    let found = test_phones();
    assert_eq!(found.len(), 2);
    assert_ne!(found[0].id, found[1].id);

    let DeviceStatus::Ready { storages } = &found[0].status else {
        panic!("expected a ready phone, got {:?}", found[0].status);
    };
    let summary: Vec<_> = storages
        .iter()
        .map(|storage| (storage.name.as_str(), storage.capacity, storage.free))
        .collect();
    assert_eq!(
        summary,
        [
            ("Internal storage", 1_000_000, 999_000),
            ("SD card", 1_000_000, 1_000_000)
        ]
    );

    // Listing must release the phones, and give each the same ID again.
    assert_eq!(test_phones(), found);

    unregister_virtual_device(first.location_id);
    unregister_virtual_device(second.location_id);
    assert_eq!(test_phones(), Vec::new());
}
