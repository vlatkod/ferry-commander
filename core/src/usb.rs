// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Devices connected over USB, through `mtp-rs`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::StreamExt;
use mtp_rs::mtp::{HotplugEvent, watch_devices};
use mtp_rs::{ListingItem, MtpDevice, MtpDeviceInfo, ObjectHandle, ObjectListing, StorageType};

use crate::transport::{
    BoxFuture, Change, Changes, Connection, Discovered, Item, Items, ObjectId, Transport,
};
use crate::{DateTime, DeviceId, Entry, EntryKind, Error, FoundDevice, Storage, StorageId};

mod change;

/// Connects over USB.
#[derive(Default)]
pub(crate) struct Usb {
    last: Mutex<Last>,
    /// Listings started so far.
    listings: AtomicU64,
}

#[derive(Default)]
struct Last {
    /// The devices found last time, by address.
    devices: HashMap<u64, Identity>,
    /// The number of that listing.
    listing: u64,
}

#[derive(Clone)]
struct Identity {
    /// What the device says about itself, if it has a serial number.
    key: Option<String>,
    id: DeviceId,
}

impl Transport for Usb {
    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        Box::pin(async {
            let listing = self.listings.fetch_add(1, Ordering::Relaxed) + 1;
            // This also opens every USB device that doesn't say what it is, such as
            // some keyboards and hubs, so it must not be done all the time. It can
            // take a while, so nothing is locked yet.
            let found = MtpDevice::list_devices().map_err(|error| Error::Discovery {
                detail: error.to_string(),
            })?;
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(last.identify(listing, &found))
        })
    }

    fn changes(&self) -> Option<Changes> {
        let changes = watch_devices().ok()?.map(|event| match event {
            HotplugEvent::Arrived(_) => Change::Arrived,
            HotplugEvent::Left(info) => Change::Left(info.location_id),
        });
        Some(Box::pin(changes))
    }

    fn connect(&self, address: u64) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        Box::pin(async move {
            let device = MtpDevice::open_by_location(address)
                .await
                .map_err(from_mtp)?;
            Ok(Box::new(UsbConnection(Mutex::new(Some(Opened {
                device,
                storages: HashMap::new(),
            })))) as Box<dyn Connection>)
        })
    }
}

impl Last {
    fn identify(&mut self, listing: u64, found: &[MtpDeviceInfo]) -> Vec<Discovered> {
        if listing > self.listing {
            self.listing = listing;
            identify(found, &mut self.devices)
        } else {
            // A newer listing was faster. This one must not overwrite it.
            identify(found, &mut self.devices.clone())
        }
    }
}

/// Gives each device its ID, and remembers them in `last` for the next time.
fn identify(found: &[MtpDeviceInfo], last: &mut HashMap<u64, Identity>) -> Vec<Discovered> {
    let keys: Vec<_> = found
        .iter()
        // The product ID is left out because phones change it with the USB mode.
        .map(|info| match info.serial_number.as_deref() {
            Some(serial) if !serial.is_empty() => Some(format!("{:04x}:{serial}", info.vendor_id)),
            _ => None,
        })
        .collect();
    let identify = |info: &MtpDeviceInfo, key: &Option<String>| {
        // Sessions and transfers know a device by its ID, so it must not change
        // while the device stays connected. The key makes sure it is the same one.
        if let Some(known) = last.get(&info.location_id)
            && known.key == *key
        {
            return known.id.clone();
        }
        // Some makers give every phone the same serial number. Two of those must
        // not be taken for one phone, so they are told apart by their USB ports.
        let is_unique = keys.iter().filter(|other| *other == key).count() == 1;
        match key {
            Some(key) if is_unique => DeviceId::new(key.clone()),
            _ => DeviceId::new(format!("port:{:x}", info.location_id)),
        }
    };
    let identities: Vec<_> = std::iter::zip(found, &keys)
        .map(|(info, key)| Identity {
            key: key.clone(),
            id: identify(info, key),
        })
        .collect();

    let addresses = found.iter().map(|info| info.location_id);
    *last = addresses.zip(identities.iter().cloned()).collect();
    std::iter::zip(found, identities)
        .map(|(info, identity)| Discovered {
            device: FoundDevice {
                id: identity.id,
                name: info.product.clone().filter(|name| !name.trim().is_empty()),
            },
            address: info.location_id,
        })
        .collect()
}

/// Empty once the device has been released.
struct UsbConnection(Mutex<Option<Opened>>);

struct Opened {
    device: MtpDevice,
    /// Kept because looking up a storage costs a request each time.
    storages: HashMap<StorageId, Arc<mtp_rs::Storage>>,
}

impl UsbConnection {
    fn opened(&self) -> MutexGuard<'_, Option<Opened>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn device(&self) -> Result<MtpDevice, Error> {
        match &*self.opened() {
            Some(opened) => Ok(opened.device.clone()),
            None => Err(Error::Disconnected),
        }
    }

    async fn storage(&self, id: StorageId) -> Result<Arc<mtp_rs::Storage>, Error> {
        let known = self
            .opened()
            .as_ref()
            .and_then(|opened| opened.storages.get(&id).cloned());
        if let Some(storage) = known {
            return Ok(storage);
        }
        let storage = self.device()?.storage(mtp_rs::StorageId(id.0)).await;
        let storage = Arc::new(storage.map_err(from_mtp)?);
        if let Some(opened) = &mut *self.opened() {
            opened.storages.insert(id, Arc::clone(&storage));
        }
        Ok(storage)
    }
}

impl Connection for UsbConnection {
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>> {
        Box::pin(async {
            let found = self.device()?.storages().await.map_err(from_mtp)?;
            let storages = found.iter().map(storage).collect();
            if let Some(opened) = &mut *self.opened() {
                opened.storages = found
                    .into_iter()
                    .map(|storage| (StorageId(storage.id().0), Arc::new(storage)))
                    .collect();
            }
            Ok(storages)
        })
    }

    fn list(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>> {
        Box::pin(async move {
            let storage = self.storage(storage).await?;
            let listing = storage
                .list_objects_stream(folder.map(|folder| ObjectHandle(folder.0)))
                .await
                .map_err(from_mtp)?;
            Ok(Box::new(UsbItems {
                listing,
                is_empty: true,
            }) as Box<dyn Items>)
        })
    }

    fn child(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Entry>, Error>> {
        Box::pin(async move {
            let device_storage = self.storage(storage).await?;
            let info = device_storage
                .get_object_info(ObjectHandle(object.0))
                .await
                .map_err(from_mtp)?;
            let is_there = info.storage_id.0 == storage.0
                && match folder {
                    Some(folder) => info.parent.0 == folder.0,
                    // Some devices give the storage as the parent at the top.
                    None => {
                        [ObjectHandle::ROOT, ObjectHandle::ALL].contains(&info.parent)
                            || info.parent.0 == storage.0
                    }
                };
            Ok(is_there.then(|| entry(info)))
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            let opened = self.opened().take();
            if let Some(opened) = opened {
                // A courtesy to the phone. Dropping the device releases it anyway.
                let _ = opened.device.close().await;
            }
        })
    }

    fn release(&self) {
        self.opened().take();
    }
}

struct UsbItems {
    listing: ObjectListing,
    /// Whether nothing was returned yet, not even an unreadable item.
    is_empty: bool,
}

impl Items for UsbItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async {
            let Some(item) = self.listing.next().await else {
                return check_end(self.listing.total(), self.is_empty)
                    .err()
                    .map(Err);
            };
            self.is_empty = false;
            Some(match item {
                Ok(ListingItem::Object(object)) => {
                    Ok(Item::Known(ObjectId(object.handle.0), entry(object)))
                }
                // The second case is a file that was deleted, or got a new ID,
                // after the folder's IDs were read. The rest can still be read.
                Ok(ListingItem::Skipped(_)) | Err(mtp_rs::Error::StaleHandle) => {
                    Ok(Item::Unreadable)
                }
                Err(error) => Err(from_mtp(error)),
            })
        })
    }
}

/// `mtp-rs` leaves out objects that say they are in another folder. If that was
/// all of them, the folder isn't empty, the device just contradicts itself.
fn check_end(total: usize, is_empty: bool) -> Result<(), Error> {
    if is_empty && total > 0 {
        return Err(Error::Device {
            detail: format!("none of the {total} items in a folder say they are in it"),
        });
    }
    Ok(())
}

fn storage(storage: &mtp_rs::Storage) -> Storage {
    let info = storage.info();
    Storage {
        id: StorageId(storage.id().0),
        name: info.description.clone(),
        removable: is_removable(info.storage_type),
        capacity: info.total_capacity,
        free: info.free_space,
    }
}

fn is_removable(kind: StorageType) -> bool {
    matches!(kind, StorageType::RemovableRam | StorageType::RemovableRom)
}

fn entry(object: mtp_rs::ObjectInfo) -> Entry {
    Entry {
        kind: if object.is_folder() {
            EntryKind::Folder
        } else {
            EntryKind::File { size: object.size }
        },
        modified: object.modified.map(|date| DateTime {
            year: date.year,
            month: date.month,
            day: date.day,
            hour: date.hour,
            minute: date.minute,
            second: date.second,
            utc_offset_minutes: date.offset.map(mtp_rs::mtp::UtcOffset::minutes),
        }),
        name: object.filename,
    }
}

fn from_mtp(error: mtp_rs::Error) -> Error {
    use mtp_rs::Error as Mtp;

    match error {
        // After a reset the phone is still there, but its session is gone too.
        Mtp::Disconnected | Mtp::NoDevice | Mtp::DeviceReset => Error::Disconnected,
        Mtp::ExclusiveAccess => Error::InUse,
        Mtp::Busy => Error::NotReady,
        Mtp::AccessDenied => Error::AccessDenied,
        Mtp::NotFound => Error::NotFound,
        Mtp::StaleHandle => Error::Changed,
        other => Error::Device {
            detail: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use futures_executor::block_on;
    use futures_util::FutureExt;
    use mtp_rs::virtual_device::{
        VirtualDeviceConfig, VirtualStorageConfig, force_object_info_error,
        register_virtual_device, unregister_virtual_device,
    };

    use super::*;
    use crate::{DevicePath, Session};

    #[test]
    fn device_problems_keep_their_meaning() {
        assert_eq!(from_mtp(mtp_rs::Error::ExclusiveAccess), Error::InUse);
        assert_eq!(from_mtp(mtp_rs::Error::Busy), Error::NotReady);
        assert_eq!(from_mtp(mtp_rs::Error::DeviceReset), Error::Disconnected);
    }

    #[test]
    fn an_sd_card_is_removable() {
        assert!(is_removable(StorageType::RemovableRam));
        assert!(!is_removable(StorageType::FixedRam));
    }

    #[test]
    fn a_folder_whose_items_were_all_left_out_is_not_empty() {
        assert_eq!(check_end(0, true), Ok(()));
        assert_eq!(check_end(3, false), Ok(()));
        assert!(check_end(3, true).is_err());
    }

    fn found(serial: &str) -> MtpDeviceInfo {
        let info = register_virtual_device(&VirtualDeviceConfig {
            serial: serial.into(),
            ..Default::default()
        });
        unregister_virtual_device(info.location_id);
        info
    }

    fn ids(found: &[MtpDeviceInfo], last: &mut HashMap<u64, Identity>) -> Vec<DeviceId> {
        let found = identify(found, last);
        found.into_iter().map(|found| found.device.id).collect()
    }

    #[test]
    fn phones_with_the_same_serial_number_are_told_apart() {
        let found = ["same", "other", "same", ""].map(found);
        let ids = ids(&found, &mut HashMap::new());
        assert_ne!(ids[0], ids[2]);
        assert_ne!(ids[0], ids[3]);
        assert_eq!(ids[1], DeviceId::new("ffff:other".into()));
    }

    #[test]
    fn a_phone_keeps_its_id_while_it_stays_connected() {
        let [first, second] = ["same", "same"].map(found);
        let mut last = HashMap::new();
        let alone = ids(std::slice::from_ref(&first), &mut last);
        let both = ids(&[first.clone(), second.clone()], &mut last);
        assert_eq!(both[0], alone[0]);
        assert_ne!(both[1], alone[0]);
        assert_eq!(ids(std::slice::from_ref(&second), &mut last), both[1..]);

        // Another phone in the same port is not the same phone.
        let mut other = found("other");
        other.location_id = second.location_id;
        assert_ne!(ids(&[other], &mut last), both[1..]);
    }

    #[test]
    fn a_listing_that_ends_late_does_not_change_any_id() {
        let [first, second] = ["same", "same"].map(found);
        let mut last = Last::default();
        let id = |found: &[Discovered]| found.last().unwrap().device.id.clone();
        let alone = id(&last.identify(1, std::slice::from_ref(&second)));
        last.identify(3, &[first.clone(), second.clone()]);
        last.identify(2, std::slice::from_ref(&first));
        assert_eq!(id(&last.identify(4, &[first, second])), alone);
    }

    fn two_files() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a"), "").unwrap();
        std::fs::write(folder.path().join("b"), "").unwrap();
        folder
    }

    fn phone(serial: &str, folder: &Path) -> MtpDeviceInfo {
        register_virtual_device(&VirtualDeviceConfig {
            serial: serial.into(),
            storages: vec![VirtualStorageConfig {
                description: "Internal".into(),
                capacity: 1,
                backing_dir: folder.into(),
                read_only: false,
            }],
            watch_backing_dirs: false,
            long_operation_answer_delay: Duration::from_millis(50),
            ..Default::default()
        })
    }

    #[test]
    fn a_dropped_page_does_not_block_the_phone() {
        let folder = two_files();
        let info = phone("usb-dropped", folder.path());
        let (done, answer) = std::sync::mpsc::channel();
        // On its own thread, so that a blocked phone fails the test instead of
        // stopping it for ever.
        std::thread::spawn(move || {
            block_on(async {
                let device = MtpDevice::open_by_location(info.location_id).await.unwrap();
                let direct = device.storages().await.unwrap().remove(0);
                let objects = direct.list_objects(None).await.unwrap();
                let session = Arc::new(Session::new(Box::new(UsbConnection(Mutex::new(Some(
                    Opened {
                        device,
                        storages: HashMap::new(),
                    },
                ))))));
                let storage = StorageId(direct.id().0);
                let root = DevicePath::new("/").unwrap();
                let mut listing = session.list(storage, &root).await.unwrap();

                // The phone still owes an answer to this, so the page has to wait.
                let delete = direct.delete(objects[1].handle);
                assert!(delete.now_or_never().is_none());
                assert_eq!(listing.next_page().now_or_never(), None);

                let storages = session.storages().await;
                let page = listing.next_page().await;
                done.send((storages.is_ok(), page)).unwrap();
            });
        });
        let answer = answer.recv_timeout(Duration::from_secs(10));
        assert_eq!(answer, Ok((true, Err(Error::Changed))));
        unregister_virtual_device(info.location_id);
    }

    #[test]
    fn moved_and_vanished_files_are_noticed() {
        let folder = two_files();
        let info = phone("usb-vanish", folder.path());
        block_on(async {
            let connection = Usb::default().connect(info.location_id).await.unwrap();
            let storages = connection.storages().await.unwrap();
            assert!(!storages[0].removable);
            let storage = storages[0].id;
            let mut items = connection.list(storage, None).await.unwrap();
            let Some(Ok(Item::Known(first, _))) = items.next().await else {
                panic!("expected a file");
            };

            let here = connection.child(storage, None, first).await.unwrap();
            assert!(here.is_some());
            let elsewhere = connection.child(storage, Some(ObjectId(12345)), first);
            assert_eq!(elsewhere.await, Ok(None));

            // 0x2009 is Invalid_ObjectHandle.
            let handle = ObjectHandle(first.0);
            assert!(force_object_info_error("usb-vanish", handle, Some(0x2009)));
            let mut items = connection.list(storage, None).await.unwrap();
            let mut results = Vec::new();
            while let Some(item) = items.next().await {
                results.push(item.unwrap());
            }
            let unreadable = |item: &&Item| matches!(item, Item::Unreadable);
            assert_eq!(results.len(), 2);
            assert_eq!(results.iter().filter(unreadable).count(), 1);

            let child = connection.child(storage, None, first).await;
            assert_eq!(child, Err(Error::Changed));
        });
        unregister_virtual_device(info.location_id);
    }
}
