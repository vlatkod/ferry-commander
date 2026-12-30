// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Turns what the core returns into the types that Swift gets.

use std::sync::Arc;

use crate::error::detail;
use crate::types::{
    Abilities, Device, DeviceDate, DeviceId, DeviceSnapshot, DeviceStatus, DeviceStorage,
    EntryKind, FolderEntry, StorageId,
};

impl From<ferry_core::DeviceSnapshot> for DeviceSnapshot {
    fn from(snapshot: ferry_core::DeviceSnapshot) -> Self {
        Self {
            devices: snapshot.devices.into_iter().map(Into::into).collect(),
            error: snapshot.error.map(Into::into),
        }
    }
}

impl From<ferry_core::WatchedDevice> for Device {
    fn from(watched: ferry_core::WatchedDevice) -> Self {
        Self {
            id: Arc::new(DeviceId(watched.device.id)),
            name: watched.device.name,
            status: watched.device.status.into(),
            connections: watched.connections,
            checks: watched.checks,
            location: watched.location,
        }
    }
}

impl From<ferry_core::DeviceStatus> for DeviceStatus {
    fn from(status: ferry_core::DeviceStatus) -> Self {
        use ferry_core::DeviceStatus as Status;

        match status {
            Status::Connecting => Self::Connecting,
            Status::Ready { storages } => Self::Ready {
                storages: storages.into_iter().map(Into::into).collect(),
            },
            Status::NotReady => Self::NotReady,
            Status::InUse => Self::InUse,
            // The Mac app gets words of its own for these together with Wi-Fi.
            Status::Away => unavailable("not connected"),
            Status::Reconnecting => unavailable("reconnecting"),
            Status::NotPaired => unavailable("not paired"),
            Status::NetworkBlocked => unavailable("the network blocks the connection"),
            Status::NotAllowed => unavailable("no files are shared"),
            Status::Unavailable { detail: text } => Self::Unavailable {
                detail: detail(text),
            },
            Status::Closed => Self::Closed,
        }
    }
}

fn unavailable(text: &str) -> DeviceStatus {
    DeviceStatus::Unavailable {
        detail: detail(text.into()),
    }
}

impl From<ferry_core::Storage> for DeviceStorage {
    fn from(storage: ferry_core::Storage) -> Self {
        Self {
            id: Arc::new(StorageId(storage.id)),
            name: storage.name,
            is_removable: storage.removable,
            capacity: storage.capacity,
            free: storage.free,
        }
    }
}

impl From<ferry_core::Abilities> for Abilities {
    fn from(abilities: ferry_core::Abilities) -> Self {
        // Named one by one, so that a new ability can't be forgotten.
        let ferry_core::Abilities {
            read_only,
            create_folder,
            rename,
            move_items,
            delete,
        } = abilities;
        Self {
            is_read_only: read_only,
            can_create_folders: create_folder,
            can_rename: rename,
            can_move: move_items,
            can_delete: delete,
        }
    }
}

impl From<ferry_core::Entry> for FolderEntry {
    fn from(entry: ferry_core::Entry) -> Self {
        Self {
            name: entry.name,
            kind: match entry.kind {
                ferry_core::EntryKind::File { size } => EntryKind::File { size },
                ferry_core::EntryKind::Folder => EntryKind::Folder,
            },
            modified: entry.modified.map(Into::into),
        }
    }
}

impl From<EntryKind> for ferry_core::EntryKind {
    fn from(kind: EntryKind) -> Self {
        match kind {
            EntryKind::File { size } => Self::File { size },
            EntryKind::Folder => Self::Folder,
        }
    }
}

impl From<ferry_core::DateTime> for DeviceDate {
    fn from(date: ferry_core::DateTime) -> Self {
        Self {
            year: date.year,
            month: date.month,
            day: date.day,
            hour: date.hour,
            minute: date.minute,
            second: date.second,
            utc_offset_minutes: date.utc_offset_minutes,
        }
    }
}

impl From<DeviceDate> for ferry_core::DateTime {
    fn from(date: DeviceDate) -> Self {
        Self::new(
            (date.year, date.month, date.day),
            (date.hour, date.minute, date.second),
            date.utc_offset_minutes,
        )
    }
}
