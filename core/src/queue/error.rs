// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use serde::{Deserialize, Serialize};

use crate::{ChangeError, Error, NameError, PullError, PushError};

/// Why something in the queue wasn't copied, in either direction.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum TransferError {
    /// The original isn't there, or no longer.
    #[error("the original is gone")]
    OriginalMissing,
    /// The original changed while it was copied.
    #[error("the original changed")]
    OriginalChanged,
    /// The folder for the copy isn't there, or its drive isn't connected.
    #[error("the target folder is gone")]
    TargetMissing,
    /// The app has no access to the folder on the Mac. The user has to choose it again.
    #[error("no access to the folder")]
    NoAccess,
    /// The device has no storage like the one that was chosen, for example because the
    /// SD card was taken out.
    #[error("the storage is gone")]
    StorageMissing,
    /// There is too little free space for this and what comes before it in the queue.
    /// Nothing was written.
    #[error("not enough space: {needed} bytes needed, {available} available")]
    NotEnoughSpace {
        /// What is needed, together with the transfers before this one.
        needed: u64,
        /// Bytes that are free.
        available: u64,
    },
    /// The target filled up during the copy.
    #[error("the target is full")]
    Full,
    /// The target can't store this name.
    #[error("name not allowed")]
    NameNotAllowed,
    /// Something is in the way that isn't replaced: a folder, a link, or a copy that this
    /// queue has made.
    #[error("name taken")]
    NameTaken,
    /// The target is read-only.
    #[error("the target is read-only")]
    ReadOnly,
    /// The device can't receive or rename files.
    #[error("the device doesn't support this")]
    Unsupported,
    /// The device refuses access.
    #[error("access denied by the device")]
    AccessDenied,
    /// Some items in a folder couldn't be read, or their names mean several.
    #[error("a folder can't be read completely")]
    IncompleteFolder,
    /// Too many folders inside each other.
    #[error("too many nested folders")]
    TooDeep,
    /// The copy didn't have the size of the original.
    #[error("wrong size")]
    WrongSize,
    /// The connection has ended, or the device was locked or busy, each time this was
    /// tried.
    #[error("the connection ends each time")]
    ConnectionEnds,
    /// Any other problem with the device.
    #[error("device error: {detail}")]
    Device {
        /// Technical detail for logs.
        detail: String,
    },
    /// Any other problem on the Mac.
    #[error("disk error: {detail}")]
    Disk {
        /// Technical detail for logs.
        detail: String,
    },
    /// A programming error.
    #[error("internal error")]
    Internal,
}

/// Why a copy ended although it wasn't finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum End {
    /// [`Stop`](crate::Stop) was used.
    Stopped,
    Unplugged,
    Locked,
    /// The person shares less than when it was added. It waits until they share more.
    NotShared,
    Failed(TransferError),
}

impl End {
    fn from_device(error: Error, missing: TransferError) -> Self {
        Self::Failed(match error {
            Error::Disconnected
            | Error::Away
            | Error::Reconnecting
            | Error::NotPaired
            | Error::NetworkBlocked => return Self::Unplugged,
            Error::NotReady | Error::NotAllowed => return Self::Locked,
            Error::NotShared => return Self::NotShared,
            Error::NotFound | Error::NotAFolder => missing,
            Error::Changed => TransferError::OriginalChanged,
            Error::DuplicateName => TransferError::IncompleteFolder,
            Error::InvalidPath => TransferError::NameNotAllowed,
            Error::AccessDenied => TransferError::AccessDenied,
            Error::InUse => TransferError::Device {
                detail: "in use".into(),
            },
            Error::Discovery { detail } | Error::Device { detail } => {
                TransferError::Device { detail }
            }
        })
    }
}

impl From<Error> for End {
    fn from(error: Error) -> Self {
        Self::from_device(error, TransferError::OriginalMissing)
    }
}

impl From<PullError> for End {
    fn from(error: PullError) -> Self {
        Self::Failed(match error {
            PullError::Device(error) => return error.into(),
            PullError::Stopped => return Self::Stopped,
            PullError::NotEnoughSpace { needed, available } => {
                TransferError::NotEnoughSpace { needed, available }
            }
            PullError::DiskFull => TransferError::Full,
            PullError::NameNotAllowed => TransferError::NameNotAllowed,
            PullError::NameTaken => TransferError::NameTaken,
            PullError::WrongSize { .. } => TransferError::WrongSize,
            PullError::Unreadable { .. } => TransferError::IncompleteFolder,
            PullError::TooDeep => TransferError::TooDeep,
            PullError::Disk { detail } => TransferError::Disk { detail },
        })
    }
}

impl From<PushError> for End {
    fn from(error: PushError) -> Self {
        Self::Failed(match error {
            PushError::Device(error) => {
                return Self::from_device(error, TransferError::TargetMissing);
            }
            PushError::Stopped => return Self::Stopped,
            PushError::Name(NameError::Taken) => TransferError::NameTaken,
            PushError::Name(_) => TransferError::NameNotAllowed,
            PushError::ReadOnly => TransferError::ReadOnly,
            PushError::Unsupported => TransferError::Unsupported,
            PushError::NotEnoughSpace { needed, available } => {
                TransferError::NotEnoughSpace { needed, available }
            }
            PushError::DeviceFull => TransferError::Full,
            PushError::IncompleteFolder => TransferError::IncompleteFolder,
            PushError::OriginalMissing => TransferError::OriginalMissing,
            PushError::OriginalChanged => TransferError::OriginalChanged,
            PushError::WrongSize { .. } => TransferError::WrongSize,
            PushError::TooDeep => TransferError::TooDeep,
            PushError::Disk { detail } => TransferError::Disk { detail },
        })
    }
}

impl From<ChangeError> for End {
    fn from(error: ChangeError) -> Self {
        PushError::from(error).into()
    }
}
