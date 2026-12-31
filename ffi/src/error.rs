// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::sync::Arc;

use crate::requests::Lost;

/// Technical text about a problem, from the system or the phone.
///
/// It is an object so that it doesn't appear when an error is printed. Ask for the
/// text only where a user has agreed to share it.
#[derive(PartialEq, Eq, Hash, uniffi::Object)]
#[uniffi::export(Eq, Hash)]
pub struct Detail(pub(crate) String);

impl fmt::Debug for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Detail")
    }
}

#[uniffi::export]
impl Detail {
    /// For what macOS says to the app itself.
    #[must_use]
    #[uniffi::constructor]
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The text. It is in English, not meant for users, and untrusted.
    #[must_use]
    pub fn text(&self) -> String {
        self.0.clone()
    }
}

/// Why a request to a device failed. The app has the wording for each case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq, Hash)]
#[error("{self:?}")]
pub enum DeviceError {
    /// The system couldn't list USB devices.
    Discovery {
        /// What the system said.
        detail: Arc<Detail>,
    },
    /// The device isn't connected, or the connection to it broke. The session is
    /// over. Also returned for everything that is started while the app quits.
    Disconnected,
    /// The device shares no files right now. It is probably locked, or "File
    /// transfer" isn't selected.
    NotReady,
    /// Another app, or macOS itself, is using the device.
    InUse,
    /// A paired phone that isn't connected over Wi-Fi.
    Away,
    /// The connection over Wi-Fi was lost a moment ago and may come back by itself.
    Reconnecting,
    /// The phone doesn't know this Mac any more.
    NotPaired,
    /// The network keeps the phone and this Mac apart.
    NetworkBlocked,
    /// The app on the phone may not use any files.
    NotAllowed,
    /// The storage or path doesn't exist on the device.
    NotFound,
    /// The path leads to a file, or through one, where a folder is needed.
    NotAFolder,
    /// Several items in one folder have this name, so the path could mean any of
    /// them.
    DuplicateName,
    /// The text or name can't be used in a path.
    InvalidPath,
    /// The device refuses access to this item.
    AccessDenied,
    /// The person doesn't share this with the Mac, or shares nothing that can be changed.
    NotShared,
    /// The device's contents changed while they were being read. Trying again may
    /// work.
    Changed,
    /// Any other problem reported by the device or the connection.
    Device {
        /// What the device or the connection said.
        detail: Arc<Detail>,
    },
    /// A mistake in Freight Commander itself, or the system is out of threads.
    Internal,
}

/// Why something on a device wasn't changed, or may not have been.
///
/// Except for `PartlyDeleted`, `StoppedInside` and `Unknown`, nothing on the device was changed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq, Hash)]
#[error("{self:?}")]
pub enum ChangeError {
    /// The name can't be used.
    Name {
        /// Why not.
        reason: NameError,
    },
    /// The storage is read-only.
    ReadOnly,
    /// The device can't do this.
    Unsupported,
    /// The top folder of a storage can't be renamed, moved or deleted.
    StorageRoot,
    /// A folder can't be moved into itself or a folder inside it.
    IntoItself,
    /// The device couldn't describe every item in the target folder, so the name
    /// might be taken.
    IncompleteFolder,
    /// The change couldn't be prepared, for example because the item is gone.
    Failed {
        /// What went wrong.
        reason: DeviceError,
    },
    /// The device was asked to make the change and said no.
    Refused {
        /// What the device said.
        reason: DeviceError,
    },
    /// The device stopped with an error while deleting a folder. Some of what was in
    /// it may be gone.
    PartlyDeleted {
        /// What the device said.
        reason: DeviceError,
    },
    /// The user has stopped it before anything was deleted.
    Stopped,
    /// The user has stopped deleting in the middle of a folder. Some of what was in it is gone.
    StoppedInside,
    /// No answer came. The change may or may not have been made, or a folder may be
    /// partly deleted. Read the folder again to find out.
    Unknown {
        /// Why there is no answer.
        reason: DeviceError,
    },
}

/// Why a name can't be used.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq, Hash)]
#[error("{self:?}")]
pub enum NameError {
    /// Nothing but spaces and invisible characters.
    Empty,
    /// `.` or `..`.
    Reserved,
    /// A character that Android or an SD card can't store.
    Forbidden {
        /// The character. It can be invisible, such as a line break.
        character: String,
    },
    /// A dot or space at the end.
    TrailingDotOrSpace,
    /// More than 255 bytes in UTF-8, or 254 units in UTF-16.
    TooLong,
    /// Another item in the folder has this name, or one that the device can't tell
    /// apart from it.
    Taken,
}

/// Checks a name for a new or renamed item, for example while it is typed.
///
/// `others` are the names of the other items in the folder. Leave out the item
/// being renamed, so that the case of its own name can be changed.
///
/// It is only `async` so that Swift doesn't run it on the main thread. With 10,000
/// names, that could be felt while typing.
///
/// # Errors
///
/// Returns why the name can't be used.
#[uniffi::export]
pub async fn check_name(name: String, others: Vec<String>) -> Result<(), NameError> {
    ferry_core::check_name(&name, others.iter().map(String::as_str))?;
    Ok(())
}

pub(crate) fn detail(text: String) -> Arc<Detail> {
    Arc::new(Detail(text))
}

impl From<ferry_core::Error> for DeviceError {
    fn from(error: ferry_core::Error) -> Self {
        use ferry_core::Error;

        match error {
            Error::Discovery { detail: text } => Self::Discovery {
                detail: detail(text),
            },
            Error::Disconnected => Self::Disconnected,
            Error::NotReady => Self::NotReady,
            Error::InUse => Self::InUse,
            Error::NotFound => Self::NotFound,
            Error::NotAFolder => Self::NotAFolder,
            Error::DuplicateName => Self::DuplicateName,
            Error::InvalidPath => Self::InvalidPath,
            Error::AccessDenied => Self::AccessDenied,
            Error::NotShared => Self::NotShared,
            Error::Changed => Self::Changed,
            Error::Device { detail: text } => Self::Device {
                detail: detail(text),
            },
            Error::Away => Self::Away,
            Error::Reconnecting => Self::Reconnecting,
            Error::NotPaired => Self::NotPaired,
            Error::NetworkBlocked => Self::NetworkBlocked,
            Error::NotAllowed => Self::NotAllowed,
        }
    }
}

impl From<Lost> for DeviceError {
    fn from(lost: Lost) -> Self {
        match lost {
            Lost::Quitting => Self::Disconnected,
            Lost::Cancelled | Lost::NoThread | Lost::Panicked => Self::Internal,
        }
    }
}

impl From<ferry_core::ChangeError> for ChangeError {
    fn from(error: ferry_core::ChangeError) -> Self {
        use ferry_core::ChangeError as Change;

        match error {
            Change::Name(reason) => Self::Name {
                reason: reason.into(),
            },
            Change::ReadOnly => Self::ReadOnly,
            Change::Unsupported => Self::Unsupported,
            Change::StorageRoot => Self::StorageRoot,
            Change::IntoItself => Self::IntoItself,
            Change::IncompleteFolder => Self::IncompleteFolder,
            Change::Failed(reason) => Self::Failed {
                reason: reason.into(),
            },
            Change::Refused(reason) => Self::Refused {
                reason: reason.into(),
            },
            Change::PartlyDeleted(reason) => Self::PartlyDeleted {
                reason: reason.into(),
            },
            Change::Stopped => Self::Stopped,
            Change::StoppedInside => Self::StoppedInside,
            Change::Unknown(reason) => Self::Unknown {
                reason: reason.into(),
            },
        }
    }
}

impl From<Lost> for ChangeError {
    fn from(lost: Lost) -> Self {
        let reason = lost.into();
        match lost {
            Lost::Quitting | Lost::Cancelled | Lost::NoThread => Self::Failed { reason },
            // The device may have been asked already.
            Lost::Panicked => Self::Unknown { reason },
        }
    }
}

impl From<ferry_core::NameError> for NameError {
    fn from(error: ferry_core::NameError) -> Self {
        use ferry_core::NameError as Name;

        match error {
            Name::Empty => Self::Empty,
            Name::Reserved => Self::Reserved,
            Name::Forbidden(character) => Self::Forbidden {
                character: character.into(),
            },
            Name::TrailingDotOrSpace => Self::TrailingDotOrSpace,
            Name::TooLong => Self::TooLong,
            Name::Taken => Self::Taken,
        }
    }
}

#[cfg(test)]
mod tests {
    use ferry_core::{ChangeError as Change, Error};

    use super::*;

    #[test]
    fn only_three_cases_say_that_something_may_have_changed() {
        let may_have_changed = |error: ChangeError| {
            matches!(
                error,
                ChangeError::PartlyDeleted { .. }
                    | ChangeError::StoppedInside
                    | ChangeError::Unknown { .. }
            )
        };
        assert!(may_have_changed(
            Change::PartlyDeleted(Error::Changed).into()
        ));
        assert!(may_have_changed(Change::StoppedInside.into()));
        assert!(!may_have_changed(Change::Stopped.into()));
        assert!(may_have_changed(
            Change::Unknown(Error::Disconnected).into()
        ));
        assert!(may_have_changed(Lost::Panicked.into()));

        for unchanged in [
            Change::Name(ferry_core::NameError::Taken),
            Change::ReadOnly,
            Change::Unsupported,
            Change::StorageRoot,
            Change::IntoItself,
            Change::IncompleteFolder,
            Change::Failed(Error::Disconnected),
            Change::Refused(Error::AccessDenied),
        ] {
            assert!(!may_have_changed(unchanged.into()));
        }
        assert!(!may_have_changed(Lost::Quitting.into()));
        assert!(!may_have_changed(Lost::NoThread.into()));
    }

    #[test]
    fn printing_an_error_does_not_show_its_detail() {
        let error = DeviceError::Device {
            detail: detail("private".into()),
        };
        assert!(!format!("{error} {error:?}").contains("private"));
    }
}
