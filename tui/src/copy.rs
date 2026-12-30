// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `freight pull` and `freight push` have in common.

use std::collections::HashSet;
use std::io::{Error, ErrorKind};
use std::path::Path;

use ferry_core::{OnConflict, Progress, SpaceNeeded, device_name_key};

use crate::failure::{FAILED, Failure, WRONG_USE};
use crate::progress::{Amount, Meter};
use crate::reason::{End, Reason, no_space};
use crate::report::{Outcome, Record};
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
    let mut seen = HashSet::with_capacity(names.len());
    let mut names_only = names.iter().flatten();
    let message = if names.len() > 1 && names.contains(&None) {
        "a whole storage can't be copied together with something else".into()
    } else if let Some(name) = names_only.find(|name| !seen.insert(device_name_key(name))) {
        format!("more than one source is called “{}”", printable(name))
    } else {
        return Ok(());
    };
    Err(Failure::new(
        WRONG_USE,
        format!(
            "{message}. Nothing was copied. Copy them to different folders, or add --on-conflict keep-both."
        ),
    ))
}

/// What the earlier sources would have put into the target folder. A dry run looks at each
/// source by itself, so it wouldn't notice that two of them want the same name.
pub struct Foretold {
    /// The same for two paths that the target can't tell apart.
    key: fn(&str) -> String,
    keeps_both: bool,
    files: HashSet<String>,
    folders: HashSet<String>,
}

impl Foretold {
    pub fn new(key: fn(&str) -> String, options: &CopyOptions) -> Self {
        Self {
            key,
            // Otherwise such sources are refused.
            keeps_both: options.on_conflict == OnTaken::KeepBoth,
            files: HashSet::new(),
            folders: HashSet::new(),
        }
    }

    /// Adds a file, and corrects what would happen to it.
    pub fn add(&mut self, record: &mut Record) {
        if let Some(target) = record.target.as_ref()
            && self.keeps_both
            && record.result == Outcome::WouldCopy
        {
            let key = (self.key)(target);
            let above: Vec<_> = key.match_indices('/').map(|(end, _)| &key[..end]).collect();
            if above.iter().any(|&folder| self.files.contains(folder)) {
                record.result = Outcome::WouldFail;
                record.reason = Some(Reason::in_the_way());
            } else if self.files.contains(&key) || self.folders.contains(&key) {
                record.result = Outcome::WouldKeepBoth;
            } else {
                self.folders.extend(above.into_iter().map(str::to_owned));
                self.files.insert(key);
            }
        }
        if record.result == Outcome::WouldKeepBoth {
            // Its number is only chosen while copying.
            record.target = None;
        }
    }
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
        End::Stopped => Reason::from(&ferry_core::PullError::Stopped),
        End::Disconnected => Reason::from(&ferry_core::Error::Disconnected),
        End::NotReady => Reason::from(&ferry_core::Error::NotReady),
        End::NotPaired => Reason::from(&ferry_core::Error::NotPaired),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;

    #[test]
    fn thousands_of_names_are_compared_at_once() {
        let options = CopyOptions {
            on_conflict: OnTaken::Skip,
            dry_run: false,
            common: Options {
                json: false,
                wait: false,
            },
        };
        let mut names: Vec<_> = (0..5000).map(|n| format!("Photo {n}.jpg")).collect();
        let check = |names: &[String]| {
            let names: Vec<_> = names.iter().map(|name| Some(name.as_str())).collect();
            check_names(&names, &options)
        };
        let start = std::time::Instant::now();
        assert_eq!(check(&names), Ok(()));
        names.push("PHOTO 17.JPG".into());
        let message = check(&names).unwrap_err().message;
        assert!(message.contains("“PHOTO 17.JPG”"), "{message}");
        // A moment. Comparing each with each took minutes.
        assert!(start.elapsed().as_secs() < 20);
    }
}
