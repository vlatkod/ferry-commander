// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What went wrong, in words that are safe to publish.
//!
//! Errors from the core can carry a detail in free text. Only the parts of it that are
//! known to say nothing about the person or the phone get into a report.

use std::fmt;

use ferry_core::{ChangeError, Error, NameError, PullError, PushError};
use mtp_rs::Error as Mtp;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Code {
    /// The phone is gone, or the connection broke.
    Gone,
    NotReady,
    InUse,
    AccessDenied,
    NotFound,
    Changed,
    Unsupported,
    TimedOut,
    Full,
    Stopped,
    WrongSize,
    NameTaken,
    /// Something is wrong on the Mac, not with the phone.
    Mac,
    /// Anything else, with the parts of the detail that are safe.
    Other(String),
}

impl Code {
    /// Whether this can be what a phone answers until a person has unlocked it, plugged
    /// it in or quit another app. Anything else is a real problem with opening it.
    pub fn needs_a_person(&self) -> bool {
        matches!(self, Self::Gone | Self::NotReady | Self::InUse)
    }

    /// Whether a text from another copy of this tool is one that a code prints.
    pub fn is_text_of_one(text: &str) -> bool {
        let all = [
            Self::Gone,
            Self::NotReady,
            Self::InUse,
            Self::AccessDenied,
            Self::NotFound,
            Self::Changed,
            Self::Unsupported,
            Self::TimedOut,
            Self::Full,
            Self::Stopped,
            Self::WrongSize,
            Self::NameTaken,
            Self::Mac,
        ];
        let is_plain = |c: char| c.is_ascii_alphanumeric() || " ()'".contains(c);
        all.iter().any(|code| code.to_string() == text)
            || text.starts_with("other error (") && text.len() <= 100 && text.chars().all(is_plain)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gone => "disconnected",
            Self::NotReady => "not ready",
            Self::InUse => "in use by another app",
            Self::AccessDenied => "access denied",
            Self::NotFound => "not found",
            Self::Changed => "changed",
            Self::Unsupported => "not supported",
            Self::TimedOut => "timed out",
            Self::Full => "storage full",
            Self::Stopped => "stopped",
            Self::WrongSize => "wrong size",
            Self::NameTaken => "name taken",
            Self::Mac => "a problem on the Mac",
            Self::Other(detail) => return write!(f, "other error ({detail})"),
        })
    }
}

/// Reduces the technical detail of an error to what is safe.
fn from_detail(detail: &str) -> Code {
    // The core passes on the text of `mtp-rs`, so these are compared with the original.
    let known = [
        (Mtp::Unsupported, Code::Unsupported),
        (Mtp::Timeout, Code::TimedOut),
        (Mtp::StorageFull, Code::Full),
    ];
    if let Some((_, code)) = known.iter().find(|(error, _)| error.to_string() == detail) {
        return code.clone();
    }
    if detail == Mtp::PermissionDenied.to_string() {
        return Code::Other("macOS denied permission".into());
    }
    // The name of an MTP response, such as "GeneralError" or "Unknown(8193)".
    if let Some(response) = detail.strip_prefix("device error: ") {
        let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '(' | ')');
        if response.len() <= 40 && response.chars().all(is_name) {
            return Code::Other(format!("the phone answered {response}"));
        }
    }
    // Error numbers of macOS for USB start with "e000".
    let number = detail
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|word| word.trim_start_matches("0x"))
        .find(|word| {
            word.len() == 8
                && word.starts_with("e000")
                && word.chars().all(|c| c.is_ascii_hexdigit())
        });
    let kind = ["I/O error", "invalid data", "device error"]
        .into_iter()
        .find(|kind| detail.starts_with(kind))
        .unwrap_or("no details");
    Code::Other(match number {
        Some(number) => format!("{kind}, number {number}"),
        None => kind.into(),
    })
}

impl From<&Error> for Code {
    fn from(error: &Error) -> Self {
        match error {
            Error::Disconnected
            | Error::Away
            | Error::Reconnecting
            | Error::NotPaired
            | Error::NetworkBlocked => Self::Gone,
            Error::NotReady => Self::NotReady,
            Error::InUse => Self::InUse,
            Error::AccessDenied | Error::NotAllowed | Error::NotShared => Self::AccessDenied,
            Error::NotFound | Error::NotAFolder => Self::NotFound,
            Error::Changed => Self::Changed,
            Error::DuplicateName => Self::NameTaken,
            Error::InvalidPath => Self::Other("a path that isn't allowed".into()),
            Error::Discovery { detail } | Error::Device { detail } => from_detail(detail),
        }
    }
}

impl From<Error> for Code {
    fn from(error: Error) -> Self {
        Self::from(&error)
    }
}

impl From<&PullError> for Code {
    fn from(error: &PullError) -> Self {
        match error {
            PullError::Device(error) => error.into(),
            PullError::Stopped => Self::Stopped,
            PullError::WrongSize { .. } => Self::WrongSize,
            PullError::NameTaken => Self::NameTaken,
            PullError::NotEnoughSpace { .. } | PullError::DiskFull => {
                Self::Other("the Mac is full".into())
            }
            _ => Self::Mac,
        }
    }
}

impl From<&PushError> for Code {
    fn from(error: &PushError) -> Self {
        match error {
            PushError::Device(error) => error.into(),
            PushError::Stopped => Self::Stopped,
            PushError::WrongSize { .. } => Self::WrongSize,
            PushError::Name(error) => error.into(),
            PushError::ReadOnly => Self::Other("the storage is read-only".into()),
            PushError::Unsupported => Self::Unsupported,
            PushError::NotEnoughSpace { .. } | PushError::DeviceFull => Self::Full,
            PushError::IncompleteFolder => Self::Other("a folder can't be read completely".into()),
            _ => Self::Mac,
        }
    }
}

impl From<&NameError> for Code {
    fn from(error: &NameError) -> Self {
        match error {
            NameError::Taken => Self::NameTaken,
            _ => Self::Other("the name isn't allowed".into()),
        }
    }
}

impl From<ChangeError> for Code {
    fn from(error: ChangeError) -> Self {
        match &error {
            ChangeError::Name(error) => error.into(),
            ChangeError::ReadOnly => Self::Other("the storage is read-only".into()),
            ChangeError::Unsupported => Self::Unsupported,
            ChangeError::Stopped | ChangeError::StoppedInside => Self::Other("stopped".into()),
            ChangeError::Failed(error)
            | ChangeError::Refused(error)
            | ChangeError::PartlyDeleted(error)
            | ChangeError::Unknown(error) => error.into(),
            ChangeError::StorageRoot | ChangeError::IntoItself | ChangeError::IncompleteFolder => {
                Self::Other("a folder can't be read completely".into())
            }
        }
    }
}

impl From<Mtp> for Code {
    fn from(error: Mtp) -> Self {
        match error {
            Mtp::Disconnected | Mtp::NoDevice | Mtp::DeviceReset => Self::Gone,
            Mtp::ExclusiveAccess => Self::InUse,
            Mtp::Busy => Self::NotReady,
            Mtp::AccessDenied => Self::AccessDenied,
            Mtp::NotFound => Self::NotFound,
            Mtp::StaleHandle => Self::Changed,
            other => from_detail(&other.to_string()),
        }
    }
}

impl From<std::io::Error> for Code {
    fn from(_: std::io::Error) -> Self {
        Self::Mac
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_lose_everything_that_could_be_private() {
        let cases = [
            (
                "device error: GeneralError",
                "other error (the phone answered GeneralError)",
            ),
            (
                "device error: Unknown(8193)",
                "other error (the phone answered Unknown(8193))",
            ),
            ("device error: /Users/anna", "other error (device error)"),
            (
                "I/O error: open R58N12ABCDE (e00002c5)",
                "other error (I/O error, number e00002c5)",
            ),
            // Some serial numbers are eight hexadecimal digits.
            ("I/O error: 0123abcd", "other error (I/O error)"),
            ("Anna's Pixel", "other error (no details)"),
            ("operation timed out", "timed out"),
        ];
        for (detail, shown) in cases {
            let error = Error::Device {
                detail: detail.into(),
            };
            assert_eq!(Code::from(&error).to_string(), shown);
        }
    }
}
