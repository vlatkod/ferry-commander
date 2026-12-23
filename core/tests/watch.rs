// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Follows a virtual phone that is unplugged while it is used.
//!
//! Real phones may be connected too, so only the virtual one is looked at.

use std::sync::Arc;

use futures_executor::block_on;
use mtp_rs::virtual_device::{
    VirtualDeviceConfig, VirtualStorageConfig, register_virtual_device, unregister_virtual_device,
};
use tether_core::{DeviceManager, DevicePath, DeviceStatus, DeviceWatch, Error, WatchedDevice};

/// Returns the phone in the first state that has what the test waits for.
fn wait_until(
    watch: &DeviceWatch,
    is_reached: impl Fn(Option<&WatchedDevice>) -> bool,
) -> Option<WatchedDevice> {
    // The test decides when to look, so it doesn't depend on the regular times.
    watch.check_now();
    let mut revision = 0;
    while let Some(snapshot) = block_on(watch.next(revision)) {
        revision = snapshot.revision;
        let mut devices = snapshot.devices.into_iter();
        let phone = devices.find(|found| found.device.name.as_deref() == Some("Watched Phone"));
        if is_reached(phone.as_ref()) {
            return phone;
        }
    }
    panic!("the watch ended");
}

fn is_ready(phone: Option<&WatchedDevice>) -> bool {
    phone.is_some_and(|phone| matches!(phone.device.status, DeviceStatus::Ready { .. }))
}

#[test]
fn a_phone_is_followed_through_unplugging_and_reconnecting() {
    let folder = tempfile::tempdir().unwrap();
    for name in 0..300 {
        std::fs::write(folder.path().join(name.to_string()), "").unwrap();
    }
    let config = VirtualDeviceConfig {
        model: "Watched Phone".into(),
        serial: "watched-1".into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal".into(),
            capacity: 1_000_000,
            backing_dir: folder.path().into(),
            read_only: false,
        }],
        watch_backing_dirs: false,
        ..Default::default()
    };
    let manager = Arc::new(DeviceManager::new());
    let watch = manager.watch().unwrap();
    wait_until(&watch, |phone| phone.is_none());

    let info = register_virtual_device(&config);
    let first = wait_until(&watch, is_ready).unwrap();
    assert_eq!(first.location, info.location_id);
    let DeviceStatus::Ready { storages } = &first.device.status else {
        unreachable!()
    };
    let session = block_on(manager.open(&first.device.id)).unwrap();
    let root = DevicePath::new("/").unwrap();
    let mut listing = block_on(session.list(storages[0].id, &root)).unwrap();
    assert_eq!(block_on(listing.next_page()).unwrap().unwrap().len(), 200);

    unregister_virtual_device(info.location_id);
    wait_until(&watch, |phone| phone.is_none());
    assert_eq!(block_on(session.storages()), Err(Error::Disconnected));
    drop(listing);

    let info = register_virtual_device(&config);
    let second = wait_until(&watch, is_ready).unwrap();
    assert_eq!(second.device.id, first.device.id);
    assert_eq!((first.connections, second.connections), (1, 2));

    watch.stop();
    assert_eq!(block_on(watch.next(0)), None);
    unregister_virtual_device(info.location_id);
}
