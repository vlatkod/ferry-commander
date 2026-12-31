// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The interface between the shared Rust code and the Android app, turned into Kotlin by UniFFI.
//!
//! This crate only translates. Files, copies, checks, messages and encryption are in
//! [`ferry_core`], which knows nothing about Kotlin or Android's interface.
//!
//! Each enum of the core is translated without a `_` arm, so a new case can't be forgotten.

#[cfg(panic = "abort")]
compile_error!("a panic must not end the app, so this crate needs panic = \"unwind\"");

mod changes;
mod files;
mod macs;

pub use changes::{ChangeProblem, FileJob, FilePlace, FileTask, JobProgress, JobReport};
pub use files::{
    FileItem, FileProblem, FileSearch, Files, FolderReader, FoundItem, StoragePlace, StorageSpace,
    storage_id,
};

pub use macs::{
    AnsweredQuestion, ConnectionEnd, ConnectionState, ConnectionTrouble, KeyProblem, KnownMac,
    MacAddress, MacCode, Macs, MacsApp, PairingProblem, PairingQuestion, PhoneInfo, PhoneKey,
    SharedFiles, phone_name, read_mac_address, read_mac_code,
};

uniffi::setup_scaffolding!();

/// The version of the shared code. It has to be the one of the app.
#[uniffi::export]
#[must_use]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Why a name can't be used. The app has its own words for each.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NameProblem {
    /// Nothing but spaces and invisible characters.
    Empty,
    /// `.` or `..`.
    Reserved,
    /// A character that Android or an SD card can't store.
    Forbidden {
        /// The character.
        character: String,
    },
    /// A dot or space at the end, which some SD cards drop.
    TrailingDotOrSpace,
    /// Longer than a storage can hold.
    TooLong,
    /// Another item in the folder has this name.
    Taken,
}

impl From<ferry_core::NameError> for NameProblem {
    fn from(error: ferry_core::NameError) -> Self {
        use ferry_core::NameError;
        match error {
            NameError::Empty => Self::Empty,
            NameError::Reserved => Self::Reserved,
            NameError::Forbidden(character) => Self::Forbidden {
                character: character.to_string(),
            },
            NameError::TrailingDotOrSpace => Self::TrailingDotOrSpace,
            NameError::TooLong => Self::TooLong,
            NameError::Taken => Self::Taken,
        }
    }
}

/// Checks a name for a new or renamed item, for example while it is typed. `others` are the
/// names of the other items in the folder. Returns nothing if the name can be used.
#[uniffi::export]
#[must_use]
#[allow(
    clippy::needless_pass_by_value,
    reason = "UniFFI hands over values of its own"
)]
pub fn name_problem(name: String, others: Vec<String>) -> Option<NameProblem> {
    ferry_core::check_name(&name, others.iter().map(String::as_str))
        .err()
        .map(NameProblem::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked_by_the_core() {
        assert_eq!(name_problem("Trip".into(), vec![]), None);
        assert_eq!(
            name_problem("..".into(), vec![]),
            Some(NameProblem::Reserved)
        );
        assert_eq!(
            name_problem("a/b".into(), vec![]),
            Some(NameProblem::Forbidden {
                character: "/".into()
            })
        );
        // Android ignores upper and lower case.
        assert_eq!(
            name_problem("trip".into(), vec!["Trip".into()]),
            Some(NameProblem::Taken)
        );
    }
}
