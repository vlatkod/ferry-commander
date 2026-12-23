// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// Why a request to a device failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The system couldn't list USB devices.
    #[error("could not list USB devices: {detail}")]
    Discovery {
        /// Technical detail for logs.
        detail: String,
    },
    /// The device isn't connected, or the connection to it broke. The session is
    /// over. If the device is still there, it can be opened again.
    #[error("device disconnected")]
    Disconnected,
    /// The device answers but shares no files right now. It is probably locked,
    /// or "File transfer" isn't selected.
    #[error("device not ready")]
    NotReady,
    /// Another app, or macOS itself, is using the device.
    #[error("device in use by another app")]
    InUse,
    /// The storage or path doesn't exist on the device.
    #[error("not found on the device")]
    NotFound,
    /// The path leads to a file, or through one, where a folder is needed.
    #[error("not a folder")]
    NotAFolder,
    /// Several items in one folder have this name, so the path could mean any of
    /// them. Guessing could later change or delete the wrong one.
    #[error("several items have the same name")]
    DuplicateName,
    /// The text isn't a usable path. See [`DevicePath::new`](crate::DevicePath::new).
    #[error("invalid device path")]
    InvalidPath,
    /// The device refuses access to this item.
    #[error("access denied by the device")]
    AccessDenied,
    /// The device's contents changed while they were being read. Trying again may
    /// work.
    #[error("contents changed while being read")]
    Changed,
    /// Any other problem reported by the device or the connection.
    #[error("device error: {detail}")]
    Device {
        /// Technical detail for logs.
        detail: String,
    },
}

impl Error {
    /// For requests about the device as a whole. There, "access denied" means
    /// that the phone is locked, not that one folder is protected.
    ///
    /// Provisional: how real phones report being locked still has to be measured.
    pub(crate) fn or_not_ready(self) -> Self {
        match self {
            Self::AccessDenied => Self::NotReady,
            other => other,
        }
    }
}
