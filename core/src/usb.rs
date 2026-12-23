// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Devices connected over USB, through `mtp-rs`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mtp_rs::{ListingItem, MtpDevice, MtpDeviceInfo, ObjectHandle, ObjectListing};

use crate::transport::{BoxFuture, Connection, Discovered, Item, Items, ObjectId, Transport};
use crate::{DateTime, DeviceId, Entry, EntryKind, Error, FoundDevice, Storage, StorageId};

/// Connects over USB.
pub(crate) struct Usb;

impl Transport for Usb {
    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        Box::pin(async {
            let found = MtpDevice::list_devices().map_err(|error| Error::Discovery {
                detail: error.to_string(),
            })?;
            Ok(identify(&found))
        })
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

fn identify(found: &[MtpDeviceInfo]) -> Vec<Discovered> {
    let keys: Vec<_> = found
        .iter()
        // The product ID is left out because phones change it with the USB mode.
        .map(|info| match info.serial_number.as_deref() {
            Some(serial) if !serial.is_empty() => Some(format!("{:04x}:{serial}", info.vendor_id)),
            _ => None,
        })
        .collect();
    let id = |index: usize, port: u64| {
        // Some makers give every phone the same serial number. Two of those must
        // not be taken for one phone, so they are told apart by their USB ports.
        let unique = keys.iter().filter(|key| **key == keys[index]).count() == 1;
        match &keys[index] {
            Some(key) if unique => DeviceId::new(key.clone()),
            _ => DeviceId::new(format!("port:{port:x}")),
        }
    };
    found
        .iter()
        .enumerate()
        .map(|(index, info)| Discovered {
            device: FoundDevice {
                id: id(index, info.location_id),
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
            Ok(Box::new(UsbItems(listing)) as Box<dyn Items>)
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

struct UsbItems(ObjectListing);

impl Items for UsbItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async {
            Some(match self.0.next().await? {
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

fn storage(storage: &mtp_rs::Storage) -> Storage {
    use mtp_rs::mtp::StorageType::{RemovableRam, RemovableRom};

    let info = storage.info();
    Storage {
        id: StorageId(storage.id().0),
        name: info.description.clone(),
        removable: matches!(info.storage_type, RemovableRam | RemovableRom),
        capacity: info.total_capacity,
        free: info.free_space,
    }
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
    use mtp_rs::virtual_device::{
        VirtualDeviceConfig, register_virtual_device, unregister_virtual_device,
    };

    use super::*;

    #[test]
    fn a_device_held_by_another_app_is_in_use() {
        assert_eq!(from_mtp(mtp_rs::Error::ExclusiveAccess), Error::InUse);
    }

    #[test]
    fn phones_with_the_same_serial_number_are_told_apart() {
        let info = |serial: &str| {
            let info = register_virtual_device(&VirtualDeviceConfig {
                serial: serial.into(),
                ..Default::default()
            });
            unregister_virtual_device(info.location_id);
            info
        };
        let found = identify(&[info("same"), info("other"), info("same"), info("")]);
        let id = |index: usize| found[index].device.id.clone();

        assert_ne!(id(0), id(2));
        assert_ne!(id(0), id(3));
        assert_eq!(id(1), DeviceId::new("ffff:other".into()));
    }
}
