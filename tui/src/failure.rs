// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Exit codes, and what to tell people when something goes wrong.

use ferry_core::{DevicePath, Error};

use crate::text::printable;

/// Some files failed, or the command failed for a reason without its own code.
pub const FAILED: u8 = 1;
/// Wrong command or option. `clap` uses it too.
pub const WRONG_USE: u8 = 2;
/// The phone isn't connected.
pub const NO_PHONE: u8 = 3;
/// The phone is locked or "File transfer" isn't selected.
pub const NOT_READY: u8 = 4;
/// Another app is using the phone.
pub const IN_USE: u8 = 5;
/// A phone wasn't added.
pub const NOT_PAIRED: u8 = 6;
/// The phone shares less than the command needs.
pub const NOT_SHARED: u8 = 7;
/// Stopped with Control-C.
pub const STOPPED: u8 = 130;

/// Why a command stopped.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: u8,
    /// One or two sentences, without control characters.
    pub message: String,
}

impl Failure {
    pub fn new(code: u8, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn no_phone() -> Self {
        Self::new(
            NO_PHONE,
            "no phone found. Connect the cable, unlock the phone and choose File transfer. To use Wi-Fi, run `freight pair`.",
        )
    }

    pub fn stopped() -> Self {
        Self::new(STOPPED, "Stopped.")
    }

    /// Whether `--wait` can help: the phone has to be connected or unlocked.
    pub fn can_wait(&self) -> bool {
        matches!(self.code, NO_PHONE | NOT_READY)
    }

    /// Explains a problem with a phone, and with a folder if it concerns one.
    pub fn from_core(error: &Error, phone: &str, path: Option<&DevicePath>) -> Self {
        let folder = path.map_or_else(
            || "a folder".to_owned(),
            |path| format!("“{}”", printable(&path.to_string())),
        );
        match error {
            Error::Disconnected => Self::new(
                NO_PHONE,
                format!("{phone} was disconnected. Check the cable and try again."),
            ),
            Error::NotReady => Self::new(
                NOT_READY,
                format!(
                    "{phone} is locked or not ready. Unlock it, choose File transfer and try again, or add --wait."
                ),
            ),
            Error::InUse => Self::new(
                IN_USE,
                format!(
                    "{phone} is in use by another app. Quit Freight Commander for Mac, Photos or Image Capture, or wait for another freight command to finish. Then try again."
                ),
            ),
            Error::Away => Self::new(
                NO_PHONE,
                format!(
                    "{phone} isn't connected. Open Freight Commander on it and connect, or use a cable. Then try again, or add --wait."
                ),
            ),
            Error::Reconnecting => Self::new(
                NO_PHONE,
                format!(
                    "the connection to {phone} was lost. Try again in a moment, or add --wait."
                ),
            ),
            Error::NetworkBlocked => Self::new(
                NO_PHONE,
                format!(
                    "this network keeps {phone} and this Mac apart. Use a cable or another network."
                ),
            ),
            Error::NotPaired => Self::new(
                FAILED,
                format!(
                    "{phone} doesn't know this Mac any more. Run `freight pair` to add it again."
                ),
            ),
            Error::NotAllowed => Self::new(
                NOT_READY,
                format!(
                    "Freight Commander on {phone} may not use any files. Allow it there and try again, or add --wait."
                ),
            ),
            Error::NotFound => Self::new(FAILED, format!("{folder} doesn't exist on {phone}.")),
            Error::NotAFolder => Self::new(FAILED, format!("{folder} on {phone} is not a folder.")),
            Error::DuplicateName => Self::new(
                FAILED,
                format!("{folder} on {phone} could mean several items with the same name."),
            ),
            Error::AccessDenied => {
                Self::new(FAILED, format!("{phone} doesn't allow access to {folder}."))
            }
            Error::NotShared => Self::new(
                NOT_SHARED,
                format!(
                    "{phone} doesn't share {folder}. Share all files in Freight Commander on the phone, or use a cable."
                ),
            ),
            Error::Changed => Self::new(
                FAILED,
                format!("{folder} on {phone} changed while it was being read. Try again."),
            ),
            Error::Discovery { detail } => Self::new(
                FAILED,
                format!("could not look for phones ({}).", printable(detail)),
            ),
            Error::Device { detail } => Self::new(
                FAILED,
                format!(
                    "{phone} reported a problem ({}). Unplug it, plug it back in and try again.",
                    printable(detail)
                ),
            ),
            Error::InvalidPath => Self::new(FAILED, printable(&error.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_match_the_documentation() {
        let detail = String::new();
        let cases = [
            (Error::NotFound, 1),
            (Error::Device { detail }, 1),
            (Error::Disconnected, 3),
            (Error::NotReady, 4),
            (Error::InUse, 5),
            (Error::Away, 3),
            (Error::Reconnecting, 3),
            (Error::NetworkBlocked, 3),
            (Error::NotPaired, 1),
            (Error::NotAllowed, 4),
            (Error::NotShared, 7),
        ];
        for (error, code) in cases {
            assert_eq!(Failure::from_core(&error, "Pixel", None).code, code);
        }
    }

    #[test]
    fn waiting_helps_only_with_missing_and_locked_phones() {
        for (code, expected) in [(1, false), (2, false), (3, true), (4, true), (5, false)] {
            assert_eq!(Failure::new(code, "").can_wait(), expected);
        }
    }
}
