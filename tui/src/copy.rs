// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `tether pull` and `tether push` have in common.

use std::io::{Error, ErrorKind};
use std::path::Path;

use tether_core::{OnConflict, Progress, SpaceNeeded, could_be_same_name};

use crate::failure::{FAILED, Failure, WRONG_USE};
use crate::progress::{Amount, Meter};
use crate::reason::{End, Reason, no_space};
use crate::text::printable;
use crate::{CopyOptions, OnTaken, Terminal};

impl From<OnTaken> for OnConflict {
    fn from(choice: OnTaken) -> Self {
        match choice {
            OnTaken::Skip => Self::Skip,
            OnTaken::Replace => Self::Replace,
            OnTaken::KeepBoth => Self::KeepBoth,
        }
    }
}

/// Refuses sources that would get in each other's way in the target folder. One of them
/// would be skipped as if it had been there before, or two folders would be mixed.
///
/// A source without a name puts its contents straight into the target folder.
pub fn check_names(names: &[Option<&str>], options: &CopyOptions) -> Result<(), Failure> {
    if options.on_conflict == OnTaken::KeepBoth {
        return Ok(());
    }
    for (index, name) in names.iter().enumerate() {
        for other in &names[index + 1..] {
            let message = match (name, other) {
                (Some(name), Some(other)) if could_be_same_name(name, other) => {
                    format!("more than one source is called “{}”", printable(other))
                }
                (Some(_), Some(_)) => continue,
                _ => "a whole storage can't be copied together with something else".into(),
            };
            return Err(Failure::new(
                WRONG_USE,
                format!(
                    "{message}. Nothing was copied. Copy them to different folders, or add --on-conflict keep-both."
                ),
            ));
        }
    }
    Ok(())
}

/// What all copies need together, as far as it could be found out.
#[derive(Default)]
pub struct Together {
    pub space: Option<SpaceNeeded>,
    pub amount: Amount,
}

impl Together {
    pub fn add(&mut self, space: SpaceNeeded, sizes: impl Iterator<Item = u64>) {
        self.space = Some(match self.space {
            Some(before) => before.followed_by(space),
            None => space,
        });
        for size in sizes {
            self.amount.files += 1;
            self.amount.bytes += size;
        }
    }

    /// Better nothing than half of it.
    pub fn check(&self) -> Result<(), Failure> {
        match self.space {
            Some(space) if !space.is_enough() => Err(Failure::new(
                FAILED,
                format!(
                    "{}. Nothing was copied.",
                    no_space(space.needed(), space.available())
                ),
            )),
            _ => Ok(()),
        }
    }
}

/// Passes on the progress of one copy.
pub fn show<'a>(
    meter: &'a mut Meter,
    terminal: &'a mut Terminal<'_>,
) -> impl FnMut(Progress) + Send + 'a {
    let interrupt = terminal.interrupt.clone();
    let err = &mut *terminal.err;
    let on_progress = &mut *terminal.on_progress;
    move |progress| {
        // Control-C has written something in place of it.
        if !interrupt.is_set() {
            meter.show(progress, err);
        }
        on_progress(progress);
    }
}

/// Why something on the Mac can't be opened, in the form of a sentence about it.
pub fn mac_reason(error: &Error) -> Reason {
    match error.kind() {
        ErrorKind::NotFound => Reason::new("not_found", "it doesn't exist"),
        ErrorKind::NotADirectory => Reason::new("not_a_folder", "it isn't a folder"),
        // macOS answers like this if the app must not see a protected folder.
        ErrorKind::PermissionDenied if error.raw_os_error() == Some(1) => Reason::new(
            "access_denied",
            "macOS doesn't let this terminal app use it. Allow it in System Settings, under Privacy & Security, Files & Folders",
        ),
        ErrorKind::PermissionDenied => {
            Reason::new("access_denied", "you don't have permission to use it")
        }
        _ => Reason::new(
            "disk_error",
            format!("a problem on the Mac ({})", printable(&error.to_string())),
        ),
    }
}

/// Finds out why a folder on the Mac can't be opened.
pub fn folder_reason(path: &Path, otherwise: Reason) -> Reason {
    match std::fs::read_dir(path) {
        Err(error) => mac_reason(&error),
        Ok(_) => otherwise,
    }
}

/// The reason for everything that has no turn any more.
pub fn reason_of(end: End) -> Reason {
    match end {
        End::Stopped => Reason::from(&tether_core::PullError::Stopped),
        End::Disconnected => Reason::from(&tether_core::Error::Disconnected),
        End::NotReady => Reason::from(&tether_core::Error::NotReady),
    }
}
