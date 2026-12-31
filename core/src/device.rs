// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Error;

/// Identifies one physical phone, even next to another of the same model.
///
/// It is built from the serial number, so it survives reconnecting. A phone
/// without a serial number of its own is identified by its USB port instead, and
/// gets a new ID when it is plugged in elsewhere.
///
/// Some makers give many phones the same serial number. While two of those are
/// connected, their IDs differ, but after unplugging, one can get the ID that the
/// other had before. So the ID alone doesn't prove that it is the same phone:
/// before resuming a copy or deleting anything, check the files as well.
///
/// Over Wi-Fi, a phone doesn't say which one it is. It gets a random ID when it is paired,
/// see [`paired`](Self::paired).
///
/// The `Debug` output shows only the short form, to keep serial numbers out of
/// logs.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DeviceId(String);

/// How the ID of a device without a serial number of its own starts.
const PORT: &str = "port:";

/// How the ID of a device that was paired over Wi-Fi starts. The ID of a device with a cable
/// starts with the four digits of its maker, or with [`PORT`].
const WIFI: &str = "wifi:";

impl DeviceId {
    #[cfg_attr(
        target_os = "android",
        expect(dead_code, reason = "only USB uses it so far")
    )]
    pub(crate) fn at_port(location: u64) -> Self {
        Self(format!("{PORT}{location:x}"))
    }

    /// A new ID for a phone that was just paired over Wi-Fi, from random bytes. It says nothing
    /// about the phone. If the app on the phone is installed and paired again, it gets another
    /// one.
    #[must_use]
    pub fn paired(random: [u8; 16]) -> Self {
        Self(format!("{WIFI}{:032x}", u128::from_be_bytes(random)))
    }

    pub(crate) fn new(key: String) -> Self {
        Self(key)
    }

    /// The ID of a device that doesn't exist.
    #[cfg(feature = "stand-ins")]
    #[must_use]
    pub fn stand_in(key: &str) -> Self {
        Self(key.to_owned())
    }

    /// The whole ID. It can hold the serial number, so don't log it. The only file that
    /// may hold it is the transfer queue, which nobody else can read.
    pub(crate) fn key(&self) -> &str {
        &self.0
    }

    /// Whether it stays with the phone. The ID of a USB port doesn't: another phone can be
    /// there next time.
    pub(crate) fn is_lasting(&self) -> bool {
        !self.0.starts_with(PORT)
    }

    /// Whether it was paired over Wi-Fi, and nobody knows which phone with a cable it is.
    #[must_use]
    pub fn is_paired(&self) -> bool {
        self.0.starts_with(WIFI)
    }

    /// Four hexadecimal digits that people can type.
    ///
    /// Two phones can share a short ID, though it is very unlikely. Compare
    /// whole [`DeviceId`] values to tell devices apart.
    #[must_use]
    pub fn short(&self) -> String {
        let hash = stable_hash(&self.0);
        format!("{:04x}", hash & 0xffff)
    }
}

/// A hash that never changes, unlike the standard library's. A short ID used in a
/// script, or an unfinished copy, is still recognised after an update.
pub(crate) fn stable_hash(text: &str) -> u64 {
    // FNV-1a.
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({})", self.short())
    }
}

/// How a device is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectedBy {
    /// USB.
    Cable,
    /// The network, after pairing.
    Wifi,
}

/// A connected device that hasn't been opened, so its status isn't known.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FoundDevice {
    /// Tells this device apart from all others.
    pub id: DeviceId,
    /// The model name, if the device reports one. This is untrusted text.
    pub name: Option<String>,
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
    /// The connection in use. `None` for a paired phone that isn't connected.
    pub connected_by: Option<ConnectedBy>,
}

/// Whether a device's files can be used right now.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// A paired phone that isn't connected. Its owner has to connect it in the app on the phone.
    Away,
    /// The connection over Wi-Fi was lost a moment ago and may come back by itself.
    Reconnecting,
    /// The phone and this computer don't know each other any more. They have to be paired again.
    NotPaired,
    /// The network keeps the phone and this computer apart.
    NetworkBlocked,
    /// The app on the phone may not use any files. Its owner has to allow it on the phone.
    NotAllowed,
    /// The device couldn't be opened for another reason.
    Unavailable {
        /// Technical detail for logs.
        detail: String,
    },
    /// The device is being opened. Only a [`DeviceWatch`](crate::DeviceWatch)
    /// reports this.
    Connecting,
    /// The app closed the device, so that it can be unplugged or used by another
    /// app. Only a [`DeviceWatch`](crate::DeviceWatch) reports this.
    Closed,
}

impl From<Result<Vec<Storage>, Error>> for DeviceStatus {
    fn from(storages: Result<Vec<Storage>, Error>) -> Self {
        match storages {
            Ok(storages) => Self::Ready { storages },
            Err(Error::NotReady) => Self::NotReady,
            Err(Error::InUse) => Self::InUse,
            Err(Error::Away) => Self::Away,
            Err(Error::Reconnecting) => Self::Reconnecting,
            Err(Error::NotPaired) => Self::NotPaired,
            Err(Error::NetworkBlocked) => Self::NetworkBlocked,
            Err(Error::NotAllowed) => Self::NotAllowed,
            Err(Error::Device { detail }) => Self::Unavailable { detail },
            Err(other) => Self::Unavailable {
                detail: other.to_string(),
            },
        }
    }
}

/// Identifies a storage while its device stays connected.
///
/// Devices may number their storages differently next time, so don't save it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StorageId(pub(crate) u64);

#[cfg(feature = "stand-ins")]
impl StorageId {
    /// The ID of a storage that doesn't exist.
    #[must_use]
    pub fn stand_in(number: u64) -> Self {
        Self(number)
    }
}

/// One storage on a device, such as the internal storage or an SD card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Storage {
    /// Tells this storage apart from the others on the same device.
    pub id: StorageId,
    /// The name the device gives it. This is untrusted text.
    pub name: String,
    /// Whether it can be taken out, like an SD card.
    pub removable: bool,
    /// Total size in bytes.
    pub capacity: u64,
    /// Free space in bytes.
    pub free: u64,
    /// Which of its files can be used.
    #[serde(default)]
    pub shares: Shares,
}

/// Which files the person has shared. With less than all files, nothing can be changed on the
/// phone, and folders list only what is shared.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Shares {
    /// Everything. Over the cable, that is always so.
    #[default]
    AllFiles,
    /// All photos and videos.
    Photos,
    /// Only some photos and videos, which the person has chosen.
    ChosenPhotos,
}

impl Storage {
    /// Picks the storage to use when none is named: the first one that can't be
    /// taken out, which on a phone is the internal storage.
    #[must_use]
    pub fn internal(storages: &[Self]) -> Option<&Self> {
        let fixed = storages.iter().find(|storage| !storage.removable);
        fixed.or(storages.first())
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
    fn the_internal_storage_is_preferred_to_an_sd_card() {
        let storage = |id, removable| Storage {
            id: StorageId(id),
            name: String::new(),
            removable,
            capacity: 0,
            free: 0,
            shares: crate::Shares::AllFiles,
        };
        let storages = [storage(1, true), storage(2, false)];
        assert_eq!(Storage::internal(&storages), Some(&storages[1]));
        assert_eq!(Storage::internal(&storages[..1]), Some(&storages[0]));
        assert_eq!(Storage::internal(&[]), None);
    }

    #[test]
    fn the_id_of_a_paired_phone_is_only_the_random_number() {
        let paired = DeviceId::paired([0xab; 16]);
        assert_eq!(paired.key(), format!("wifi:{}", "ab".repeat(16)));
        assert_eq!(DeviceId::paired([0; 16]).key().len(), paired.key().len());
        assert!(paired.is_paired() && paired.is_lasting());
        // The ones for a cable are as they were.
        assert_eq!(DeviceId::at_port(0x1f).key(), "port:1f");
        assert!(!DeviceId::at_port(1).is_paired() && !DeviceId::at_port(1).is_lasting());
        assert!(!id("18d1:wifi:").is_paired() && id("18d1:SERIAL").is_lasting());
    }

    #[test]
    fn debug_output_hides_the_serial_number() {
        assert!(!format!("{:?}", id("18d1:SERIAL")).contains("SERIAL"));
    }
}
