// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;

use mtp_rs::{MtpDevice, MtpDeviceInfo};

use crate::Error;

/// Identifies one physical phone, even next to another of the same model.
///
/// It is built from the serial number, so it survives reconnecting. A phone
/// that reports no serial number is identified by its USB port instead, and
/// gets a new ID when it is plugged in elsewhere.
///
/// The `Debug` output shows only the short form, to keep serial numbers out of
/// logs.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DeviceId(String);

impl DeviceId {
    fn new(info: &MtpDeviceInfo) -> Self {
        // The product ID is left out because phones change it with the USB mode.
        match info.serial_number.as_deref() {
            Some(serial) if !serial.is_empty() => Self(format!("{:04x}:{serial}", info.vendor_id)),
            _ => Self(format!("port:{:x}", info.location_id)),
        }
    }

    /// Four hexadecimal digits that people can type.
    ///
    /// Two phones can share a short ID, though it is very unlikely. Compare
    /// whole [`DeviceId`] values to tell devices apart.
    #[must_use]
    pub fn short(&self) -> String {
        // FNV-1a. Unlike the standard library's hasher, its result is fixed, so
        // a short ID used in a script keeps working after an update.
        let hash = self
            .0
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        format!("{:04x}", hash & 0xffff)
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({})", self.short())
    }
}

/// A connected phone or tablet.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Device {
    /// Tells this device apart from all others.
    pub id: DeviceId,
    /// The model name, if the device reports one. This is untrusted text.
    pub name: Option<String>,
    /// Whether its files can be used right now.
    pub status: DeviceStatus,
}

/// Whether a device's files can be used right now.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeviceStatus {
    /// Files are available on at least one storage.
    Ready {
        /// Internal storage, SD cards and similar. Never empty.
        storages: Vec<Storage>,
    },
    /// The device answers but shares no files. It is probably locked, or
    /// "File transfer" isn't selected.
    NotReady,
    /// Another app, or macOS itself, is using the device.
    InUse,
    /// The device couldn't be opened for another reason.
    Unavailable {
        /// Technical detail for logs.
        detail: String,
    },
}

/// One storage on a device, such as the internal storage or an SD card.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Storage {
    /// The name the device gives it. This is untrusted text.
    pub name: String,
    /// Total size in bytes.
    pub capacity: u64,
    /// Free space in bytes.
    pub free: u64,
}

/// Lists the connected devices with their status and storages.
///
/// Each device is opened briefly to read its storages, then released. A device
/// that is unplugged in the meantime is left out.
///
/// # Errors
///
/// Returns [`Error::Discovery`] if USB devices can't be listed. A problem with
/// a single device is reported in its [`DeviceStatus`] instead.
pub async fn devices() -> Result<Vec<Device>, Error> {
    let found = MtpDevice::list_devices().map_err(|error| Error::Discovery {
        detail: error.to_string(),
    })?;

    let mut devices = Vec::with_capacity(found.len());
    for info in found {
        let status = match read_storages(info.location_id).await {
            Ok(storages) => status_from_storages(storages),
            Err(mtp_rs::Error::Disconnected | mtp_rs::Error::NoDevice) => continue,
            Err(error) => status_from_error(&error),
        };
        devices.push(Device {
            id: DeviceId::new(&info),
            name: info.product.filter(|name| !name.trim().is_empty()),
            status,
        });
    }
    Ok(devices)
}

async fn read_storages(location_id: u64) -> Result<Vec<Storage>, mtp_rs::Error> {
    let device = MtpDevice::open_by_location(location_id).await?;
    let storages = device.storages().await.map(|storages| {
        storages
            .iter()
            .map(|storage| Storage {
                name: storage.info().description.clone(),
                capacity: storage.info().total_capacity,
                free: storage.info().free_space,
            })
            .collect()
    });
    // Closing is a courtesy to the phone. If it fails, what was read still counts.
    let _ = device.close().await;
    storages
}

fn status_from_storages(storages: Vec<Storage>) -> DeviceStatus {
    if storages.is_empty() {
        DeviceStatus::NotReady
    } else {
        DeviceStatus::Ready { storages }
    }
}

// Provisional: how real phones report being locked still has to be measured.
fn status_from_error(error: &mtp_rs::Error) -> DeviceStatus {
    match error {
        mtp_rs::Error::ExclusiveAccess => DeviceStatus::InUse,
        mtp_rs::Error::AccessDenied | mtp_rs::Error::Busy => DeviceStatus::NotReady,
        other => DeviceStatus::Unavailable {
            detail: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(key: &str) -> DeviceId {
        DeviceId(key.to_owned())
    }

    #[test]
    fn short_id_never_changes_between_releases() {
        // Reference value computed separately from the FNV-1a definition.
        assert_eq!(id("18d1:SERIAL").short(), "ce27");
    }

    #[test]
    fn debug_output_hides_the_serial_number() {
        assert!(!format!("{:?}", id("18d1:SERIAL")).contains("SERIAL"));
    }

    #[test]
    fn a_device_that_shares_no_storage_is_not_ready() {
        assert_eq!(status_from_storages(Vec::new()), DeviceStatus::NotReady);
    }

    #[test]
    fn a_device_held_by_another_app_is_in_use() {
        assert_eq!(
            status_from_error(&mtp_rs::Error::ExclusiveAccess),
            DeviceStatus::InUse
        );
    }
}
