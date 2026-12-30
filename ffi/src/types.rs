// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What Swift gets to see of devices and files.
//!
//! Every type that holds a text exports `Eq` and `Hash` from here. Swift would compare
//! the text itself, and takes two ways of writing an accented letter as equal. A phone
//! can have a file for each, so one of them would disappear from a set or list.

use std::sync::Arc;

use crate::error::DeviceError;

/// Identifies one physical phone. It survives reconnecting, but it alone doesn't
/// prove that it is the same phone: check the files as well before resuming a copy
/// or deleting anything.
///
/// It contains the serial number, so printing it shows nothing. The short form is
/// safe to log.
#[derive(Debug, PartialEq, Eq, Hash, uniffi::Object)]
#[uniffi::export(Eq, Hash)]
pub struct DeviceId(pub(crate) ferry_core::DeviceId);

#[uniffi::export]
impl DeviceId {
    /// Four hexadecimal digits. Two phones can share them.
    #[must_use]
    pub fn short(&self) -> String {
        self.0.short()
    }

    /// Whether it is a phone that was added over Wi-Fi. A copy to it goes on in the middle of a
    /// file.
    #[must_use]
    pub fn is_paired(&self) -> bool {
        self.0.is_paired()
    }
}

/// Identifies a storage while its device stays connected. Don't save it.
#[derive(Debug, PartialEq, Eq, Hash, uniffi::Object)]
#[uniffi::export(Eq, Hash)]
pub struct StorageId(pub(crate) ferry_core::StorageId);

/// An absolute path on one storage of a device, such as `/DCIM/Camera`.
///
/// Names are compared exactly. Swift's own `==` treats two ways of writing an
/// accented letter as equal, but on a phone they can be two different files.
#[derive(Debug, PartialEq, Eq, Hash, uniffi::Object)]
#[uniffi::export(Eq, Hash)]
pub struct DevicePath(pub(crate) ferry_core::DevicePath);

#[uniffi::export]
impl DevicePath {
    /// Reads a path. It starts with `/`, and `/` alone is the top folder.
    ///
    /// # Errors
    ///
    /// Returns `InvalidPath` if it is relative or has a `.` or `..` part.
    #[uniffi::constructor]
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn new(text: String) -> Result<Self, DeviceError> {
        Ok(Self(ferry_core::DevicePath::new(&text)?))
    }

    /// The path of an item in this folder. Use this instead of joining texts: a name
    /// from a phone can contain `/`.
    ///
    /// # Errors
    ///
    /// Returns `InvalidPath` if the name would lead somewhere else.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn child(&self, name: String) -> Result<Self, DeviceError> {
        Ok(Self(self.0.child(&name)?))
    }

    /// The names along the path, from the top. Empty for the top folder.
    #[must_use]
    pub fn components(&self) -> Vec<String> {
        self.0.components().map(str::to_owned).collect()
    }

    /// The path as text. The names in it are untrusted.
    #[must_use]
    pub fn text(&self) -> String {
        self.0.to_string()
    }
}

/// All connected devices at one moment, in the order in which they appeared.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Eq)]
pub struct DeviceSnapshot {
    /// Empty while no device is connected.
    pub devices: Vec<Device>,
    /// Why the system can't list USB devices right now. The devices are then the
    /// ones known before.
    pub error: Option<DeviceError>,
}

/// A connected phone or tablet. Printing it shows the name, so don't log it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Eq)]
pub struct Device {
    /// Tells this device apart from all others.
    pub id: Arc<DeviceId>,
    /// The model name, if the device reports one. This is untrusted text.
    pub name: Option<String>,
    /// Whether its files can be used right now.
    pub status: DeviceStatus,
    /// Goes up when the device is opened again after it was unplugged or its
    /// connection broke. Its old session is then over.
    pub connections: u64,
    /// The last `checkNow` that this status answers.
    pub checks: u64,
    /// Where it is plugged in: the `locationID` in the Mac's I/O Registry. `None` over Wi-Fi.
    pub location: Option<u64>,
}

/// Whether a device's files can be used right now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
#[uniffi::export(Eq)]
pub enum DeviceStatus {
    /// The device is being opened.
    Connecting,
    /// Files are available on at least one storage.
    Ready {
        /// Internal storage, SD cards and similar. Never empty.
        storages: Vec<DeviceStorage>,
    },
    /// The device shares no files. It is probably locked, or "File transfer" isn't
    /// selected.
    NotReady,
    /// Another app, or macOS itself, is using the device.
    InUse,
    /// A paired phone that isn't connected. Its owner has to connect it in the app on the phone.
    Away,
    /// The connection over Wi-Fi was lost a moment ago and may come back by itself.
    Reconnecting,
    /// The phone doesn't know this Mac any more. They have to be paired again.
    NotPaired,
    /// The network keeps the phone and this Mac apart.
    NetworkBlocked,
    /// The app on the phone may not use any files. Its owner has to allow it on the phone.
    NotAllowed,
    /// The device couldn't be opened for another reason.
    Unavailable {
        /// What the device or the system said.
        detail: Arc<crate::Detail>,
    },
    /// The app closed the device, so that it can be unplugged.
    Closed,
}

/// One storage on a device, such as the internal storage or an SD card. Printing it
/// shows the name, so don't log it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Eq)]
pub struct DeviceStorage {
    /// Tells this storage apart from the others on the same device.
    pub id: Arc<StorageId>,
    /// The name the device gives it. This is untrusted text.
    pub name: String,
    /// Whether it can be taken out, like an SD card.
    pub is_removable: bool,
    /// Total size in bytes.
    pub capacity: u64,
    /// Free space in bytes.
    pub free: u64,
    /// Which of its files can be used.
    pub shares: Shares,
}

/// Which files the person has shared. With less than all files, nothing can be changed on the
/// phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Shares {
    /// Everything. Over the cable, that is always so.
    AllFiles,
    /// All photos and videos.
    Photos,
    /// Only some photos and videos, which the person has chosen.
    ChosenPhotos,
}

/// What a device lets an app change on one storage. It may still refuse a single
/// change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
#[expect(clippy::struct_excessive_bools, reason = "independent abilities")]
pub struct Abilities {
    /// Nothing on the storage can be changed. The other fields are then `false`.
    pub is_read_only: bool,
    /// Folders can be created.
    pub can_create_folders: bool,
    /// Items can be renamed.
    pub can_rename: bool,
    /// Items can be moved to another folder.
    pub can_move: bool,
    /// Items can be deleted.
    pub can_delete: bool,
}

/// A part of a folder's contents. Printing it shows the names, so don't log it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
#[uniffi::export(Eq, Hash)]
pub struct FolderPage {
    /// Some of the entries, in the device's own order. The last page has none.
    pub entries: Vec<FolderEntry>,
    /// How many items the device listed but couldn't describe, up to and including
    /// this page. If there are any, don't treat the folder as completely known.
    pub unreadable: u64,
    /// Everything has been read.
    pub is_last: bool,
}

/// One file or folder on a device. Printing it shows the name, so don't log it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
#[uniffi::export(Eq, Hash)]
pub struct FolderEntry {
    /// Its name within the folder.
    ///
    /// This is untrusted text. It can hold control characters, `/` or `..`, and two
    /// entries can have the same name, or names that Swift's `==` takes for the
    /// same.
    pub name: String,
    /// Whether it is a file or a folder.
    pub kind: EntryKind,
    /// When it was last changed, if the device says so.
    pub modified: Option<DeviceDate>,
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum EntryKind {
    /// A file.
    File {
        /// Its size in bytes.
        size: u64,
    },
    /// A folder.
    Folder,
}

/// A date and time as the device reports it, to the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Record)]
pub struct DeviceDate {
    /// Year, 0 to 9999.
    pub year: u16,
    /// Month, 1 to 12.
    pub month: u8,
    /// Day of the month, from 1.
    pub day: u8,
    /// Hour, 0 to 23.
    pub hour: u8,
    /// Minute, 0 to 59.
    pub minute: u8,
    /// Second, 0 to 59.
    pub second: u8,
    /// Minutes east of UTC. Android phones leave it out: the time is then the
    /// phone's local time, in a time zone the phone doesn't tell.
    pub utc_offset_minutes: Option<i16>,
}
