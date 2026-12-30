// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `freight pull` and `freight push` say about each file.

use ferry_core::SpaceNeeded;
use serde::Serialize;

use crate::failure::{self, FAILED, Failure};
use crate::reason::{End, Reason, no_space};
use crate::text::{self, printable};
use crate::{Terminal, json};

/// One result.
#[derive(Debug, Clone)]
pub struct Record {
    /// `None` if nobody knows, because it couldn't be looked at.
    pub kind: Option<Kind>,
    /// The last part of the source, unchanged.
    pub name: String,
    pub bytes: Option<u64>,
    pub source: Option<String>,
    pub target: Option<String>,
    pub result: Outcome,
    pub reason: Option<Reason>,
    /// Only for `import`: whether it won't be offered again.
    pub remembered: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// A file that a copy has left on the phone.
    Leftover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Copied,
    Skipped,
    LeftOut,
    Failed,
    LeftBehind,
    WouldCopy,
    WouldReplace,
    WouldKeepBoth,
    WouldSkip,
    WouldLeaveOut,
    WouldFail,
}

impl Outcome {
    /// The word for scripts, which is part of the promise in `docs/cli.md`, and the one for
    /// people.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Copied => ("copied", "copied"),
            Self::Skipped => ("skipped", "skipped"),
            Self::LeftOut => ("left_out", "left out"),
            Self::Failed => ("failed", "failed"),
            Self::LeftBehind => ("left_behind", "left behind"),
            Self::WouldCopy => ("would_copy", "would copy"),
            Self::WouldReplace => ("would_replace", "would replace"),
            Self::WouldKeepBoth => ("would_keep_both", "would keep both"),
            Self::WouldSkip => ("would_skip", "would skip"),
            Self::WouldLeaveOut => ("would_leave_out", "would leave out"),
            Self::WouldFail => ("would_fail", "would fail"),
        }
    }
}

/// The numbers at the end. After a dry run, they are what would happen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub copied: usize,
    pub skipped: usize,
    pub left_out: usize,
    pub failed: usize,
    /// Bytes of the copied files.
    pub bytes: u64,
}

/// What `import` sums up in addition.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ImportTotals {
    pub photos: usize,
    pub videos: usize,
    pub already_imported: usize,
    pub other_files: usize,
    pub history_damaged: bool,
}

pub struct Report {
    is_json: bool,
    is_dry_run: bool,
    counts: Counts,
    /// Files that only macOS needs, which nobody misses.
    mac_only: usize,
    end: Option<End>,
    /// The results can't be written any more. The copy goes on.
    lost: Option<Failure>,
    import: Option<ImportTotals>,
}

impl Report {
    pub fn new(is_json: bool, is_dry_run: bool) -> Self {
        Self {
            is_json,
            is_dry_run,
            counts: Counts::default(),
            mac_only: 0,
            end: None,
            lost: None,
            import: None,
        }
    }

    pub fn set_import(&mut self, totals: ImportTotals) {
        self.import = Some(totals);
    }

    /// Why nothing else can be copied.
    pub fn end(&self) -> Option<End> {
        self.end
    }

    pub fn add(&mut self, record: &Record, terminal: &mut Terminal<'_>) {
        self.count(record, true, terminal);
    }

    /// A file that had no turn. One sentence at the end says why for all of them.
    pub fn add_untried(&mut self, record: &Record, terminal: &mut Terminal<'_>) {
        self.count(record, false, terminal);
    }

    fn count(&mut self, record: &Record, says_why: bool, terminal: &mut Terminal<'_>) {
        let is_mac_only = record.reason.as_ref().is_some_and(|r| r.code == "mac_only");
        match record.result {
            Outcome::Copied
            | Outcome::WouldCopy
            | Outcome::WouldReplace
            | Outcome::WouldKeepBoth => {
                self.counts.copied += 1;
                self.counts.bytes += record.bytes.unwrap_or(0);
            }
            Outcome::Skipped | Outcome::WouldSkip => self.counts.skipped += 1,
            Outcome::LeftOut | Outcome::WouldLeaveOut => {
                self.counts.left_out += 1;
                self.mac_only += usize::from(is_mac_only);
            }
            Outcome::Failed | Outcome::WouldFail => self.counts.failed += 1,
            Outcome::LeftBehind => {}
        }
        let end = record.reason.as_ref().and_then(|reason| reason.end);
        self.end = self.end.or(end);

        if self.is_json {
            self.print(&json::record(record), terminal);
        }
        let is_problem = matches!(record.result, Outcome::Failed | Outcome::LeftBehind);
        if is_problem {
            // One sentence at the end says it for all of them.
            if says_why && end.is_none() {
                terminal.note(&problem(record));
            }
        } else if !self.is_json && !is_mac_only {
            self.print(&line(record), terminal);
        }
    }

    fn print(&mut self, text: &str, terminal: &mut Terminal<'_>) {
        if self.lost.is_none() {
            self.lost = terminal.print(text).err();
        }
    }

    /// Sums up. `again` says what the same command does if it is run again.
    pub fn finish(
        mut self,
        terminal: &mut Terminal<'_>,
        phone: &str,
        again: &str,
        space: Option<SpaceNeeded>,
    ) -> Result<(), Failure> {
        let counts = self.counts;
        if self.is_json {
            let summary = json::summary(&counts, self.is_dry_run, space.as_ref(), self.import);
            self.print(&summary, terminal);
        } else {
            terminal.note(&self.summary(space.as_ref()));
        }

        let is_all_done = counts.failed == 0;
        if terminal.interrupt.is_set() || self.end == Some(End::Stopped) {
            return Err(Failure::new(
                failure::STOPPED,
                match (self.is_dry_run, is_all_done) {
                    (true, _) => "Stopped.".into(),
                    (false, true) => "Stopped, but everything was finished already.".into(),
                    (false, false) => format!("Stopped. {again}"),
                },
            ));
        }
        match self.end {
            Some(End::Disconnected) => {
                return Err(Failure::new(
                    failure::NO_PHONE,
                    format!("{phone} was disconnected. Check the cable. {again}"),
                ));
            }
            Some(End::NotPaired) => {
                return Err(Failure::new(
                    FAILED,
                    format!("{phone} has to be paired with this Mac again. {again}"),
                ));
            }
            Some(End::NotReady) => {
                return Err(Failure::new(
                    failure::NOT_READY,
                    format!(
                        "{phone} is locked or not ready. Unlock it and choose File transfer. {again}"
                    ),
                ));
            }
            _ => {}
        }
        if let Some(space) = space.filter(|space| !space.is_enough()) {
            return Err(Failure::new(
                FAILED,
                format!("{}.", no_space(space.needed(), space.available())),
            ));
        }
        if !is_all_done {
            let items = if counts.failed == 1 { "item" } else { "items" };
            let verb = match (self.is_dry_run, counts.failed) {
                (true, _) => "could not be copied",
                (false, 1) => "was not copied",
                (false, _) => "were not copied",
            };
            return Err(Failure::new(
                FAILED,
                format!("{} {items} {verb}.", counts.failed),
            ));
        }
        self.lost.map_or(Ok(()), Err)
    }

    fn summary(&self, space: Option<&SpaceNeeded>) -> String {
        let Counts {
            copied,
            skipped,
            left_out,
            failed,
            bytes,
        } = self.counts;
        let (start, verb) = if self.is_dry_run {
            ("Dry run, nothing was changed. ", "to copy")
        } else {
            ("", "copied")
        };
        let mut text = format!("{start}{copied} {verb} ({})", text::size(bytes));
        for (count, what) in [
            (skipped, "skipped because the name is taken"),
            (left_out - self.mac_only, "left out"),
            (failed, "failed"),
        ] {
            if count > 0 {
                text.extend([", ", &count.to_string(), " ", what]);
            }
        }
        text.push('.');
        if let Some(space) = space {
            let [needed, free] = [space.needed(), space.available()].map(text::size);
            text.extend([" ", &needed, " needed, ", &free, " free."]);
        }
        text
    }
}

fn line(record: &Record) -> String {
    let (_, word) = record.result.words();
    let source = shown(record);
    let rest = match (&record.reason, &record.target) {
        (Some(reason), _) => format!(": {}", reason.text),
        (None, Some(target)) => format!(" -> {}", printable(target)),
        (None, None) => String::new(),
    };
    format!("{word}  {source}{rest}\n")
}

fn problem(record: &Record) -> String {
    let reason = record.reason.as_ref();
    let reason = reason.map_or("unknown reason", |reason| reason.text.as_str());
    match record.result {
        Outcome::LeftBehind => format!("note: {}: {reason}.", shown(record)),
        _ => format!("error: {}: {reason}.", shown(record)),
    }
}

/// The source, or for a leftover where it is.
fn shown(record: &Record) -> String {
    let path = record.source.as_ref().or(record.target.as_ref());
    printable(path.unwrap_or(&record.name))
}
