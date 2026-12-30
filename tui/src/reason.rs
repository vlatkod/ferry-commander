// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Why a file wasn't copied: a word for scripts and a sentence for people.
//!
//! The words are part of the promise in `docs/cli.md`.

use ferry_core::{Error, LeftOut, NameError, PullError, PushError};

use crate::text::{self, printable};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub code: &'static str,
    /// Without control characters, as part of a sentence.
    pub text: String,
    /// Nothing else can be copied either.
    pub end: Option<End>,
}

/// Why a whole command ends early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Stopped,
    Disconnected,
    NotReady,
    NotPaired,
}

impl Reason {
    pub fn new(code: &'static str, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
            end: None,
        }
    }

    pub fn skipped() -> Self {
        Self::new("name_taken", "the name is taken")
    }

    pub fn in_the_way() -> Self {
        Self::new(
            "name_taken",
            "something else has its name and isn't replaced",
        )
    }

    fn stopped() -> Self {
        Self {
            end: Some(End::Stopped),
            ..Self::new("stopped", "stopped")
        }
    }

    fn no_space(needed: u64, available: u64) -> Self {
        Self::new("not_enough_space", no_space(needed, available))
    }

    fn wrong_size(expected: u64, actual: u64) -> Self {
        Self::new(
            "wrong_size",
            format!("{actual} bytes arrived instead of {expected}"),
        )
    }

    fn too_deep() -> Self {
        Self::new("too_deep", "too many folders inside each other")
    }

    fn disk(detail: &str) -> Self {
        Self::new(
            "disk_error",
            format!("a problem on the Mac ({})", printable(detail)),
        )
    }

    /// The name isn't text, which only some disks allow.
    pub fn not_text() -> Self {
        Self::new("name_not_allowed", "its name isn't valid text")
    }
}

/// What to say if something doesn't fit.
pub fn no_space(needed: u64, available: u64) -> String {
    let sizes = [needed, available].map(text::size);
    let [needed, available] = if sizes[0] == sizes[1] {
        [needed, available].map(|bytes| format!("{bytes} bytes"))
    } else {
        sizes
    };
    format!("not enough space: {needed} needed, {available} free")
}

impl From<&Error> for Reason {
    fn from(error: &Error) -> Self {
        let (code, text) = match error {
            Error::Disconnected | Error::Away | Error::Reconnecting | Error::NetworkBlocked => {
                return Self {
                    end: Some(End::Disconnected),
                    ..Self::new("disconnected", "the phone was disconnected")
                };
            }
            Error::NotReady => {
                return Self {
                    end: Some(End::NotReady),
                    ..Self::new("not_ready", "the phone is locked or not ready")
                };
            }
            Error::NotAllowed => {
                return Self {
                    end: Some(End::NotReady),
                    ..Self::new("not_allowed", "the phone shares no files")
                };
            }
            Error::NotPaired => {
                return Self {
                    end: Some(End::NotPaired),
                    ..Self::new("not_paired", "the phone has to be paired again")
                };
            }
            Error::InUse => ("in_use", "another app is using the phone".into()),
            Error::NotFound => ("not_found", "it doesn't exist on the phone".into()),
            Error::NotAFolder => ("not_a_folder", "its path leads through a file".into()),
            Error::DuplicateName => (
                "duplicate_name",
                "several items on the phone have this name".into(),
            ),
            Error::InvalidPath => ("name_not_allowed", "its name can't be used".into()),
            Error::AccessDenied => (
                "access_denied",
                "the phone doesn't allow access to it".into(),
            ),
            Error::NotShared => ("not_shared", "the phone doesn't share it".into()),
            Error::Changed => ("changed", "it changed in the meantime".into()),
            Error::Discovery { detail } | Error::Device { detail } => (
                "device_error",
                format!("the phone reported a problem ({})", printable(detail)),
            ),
        };
        Self::new(code, text)
    }
}

impl From<&PullError> for Reason {
    fn from(error: &PullError) -> Self {
        match error {
            PullError::Device(error) => error.into(),
            PullError::Stopped => Self::stopped(),
            PullError::NotEnoughSpace { needed, available } => Self::no_space(*needed, *available),
            PullError::DiskFull => Self::new("disk_full", "the disk is full"),
            PullError::NameNotAllowed => {
                Self::new("name_not_allowed", "the Mac can't store its name")
            }
            PullError::NameTaken => Self::in_the_way(),
            PullError::WrongSize { expected, actual } => Self::wrong_size(*expected, *actual),
            PullError::Unreadable { count } => Self::new(
                "unreadable",
                format!("the phone couldn't describe {count} of the items in it"),
            ),
            PullError::TooDeep => Self::too_deep(),
            PullError::Disk { detail } => Self::disk(detail),
            other => Self::disk(&other.to_string()),
        }
    }
}

impl From<&PushError> for Reason {
    fn from(error: &PushError) -> Self {
        match error {
            PushError::Device(error) => error.into(),
            PushError::Stopped => Self::stopped(),
            PushError::Name(NameError::Taken) => Self::in_the_way(),
            PushError::Name(error) => Self::new(
                "name_not_allowed",
                match error {
                    NameError::Forbidden(char::REPLACEMENT_CHARACTER) => {
                        "its name isn't valid text".into()
                    }
                    NameError::Forbidden(c) => format!(
                        "a phone can't store “{}” in a name",
                        printable(&c.to_string())
                    ),
                    NameError::TrailingDotOrSpace => {
                        "a phone can't store a name that ends with a dot or a space".into()
                    }
                    NameError::TooLong => "its name is too long for a phone".into(),
                    _ => "a phone can't store its name".to_owned(),
                },
            ),
            PushError::ReadOnly => Self::new("read_only", "the storage is read-only"),
            PushError::Unsupported => Self::new(
                "unsupported",
                "the phone can't receive files safely, because it can't rename them",
            ),
            PushError::NotEnoughSpace { needed, available } => Self::no_space(*needed, *available),
            PushError::DeviceFull => Self::new("disk_full", "the storage of the phone is full"),
            PushError::IncompleteFolder => Self::new(
                "unreadable",
                "the phone couldn't describe everything in the target folder, so the name could be taken",
            ),
            PushError::OriginalMissing => Self::new("not_found", "it doesn't exist"),
            PushError::OriginalChanged => Self::new("changed", "it changed in the meantime"),
            PushError::WrongSize { expected, actual } => Self::wrong_size(*expected, *actual),
            PushError::TooDeep => Self::too_deep(),
            PushError::Disk { detail } => Self::disk(detail),
            other => Self::disk(&other.to_string()),
        }
    }
}

impl From<LeftOut> for Reason {
    fn from(reason: LeftOut) -> Self {
        match reason {
            LeftOut::Link => Self::new("link", "it is a link, and links aren't followed"),
            LeftOut::MacOnly => Self::new("mac_only", "only macOS needs it"),
            LeftOut::Unfinished => Self::new("unfinished_copy", "it is an unfinished copy"),
            _ => Self::new("special_file", "it isn't a normal file"),
        }
    }
}
