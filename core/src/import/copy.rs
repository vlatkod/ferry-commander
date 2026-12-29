// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Imports photos without a queue, for the `freight` command.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{ImportError, ImportHistory, ImportItem, ImportPlan, Photo, Place};
use crate::follow::{Alone, Space};
use crate::guard::{Guard, Ledger};
use crate::mac_folder::Source;
use crate::preview::SpaceNeeded;
use crate::pull::PullPlan;
use crate::{
    Error, FileResult, MacFolder, OnConflict, Progress, PullError, PullRequest, Session, Stop,
    VerifiedCopy,
};

/// Progress is reported at most this often.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// Where imported files go.
#[derive(Debug, Clone, Copy)]
pub struct ImportTarget<'a> {
    /// The folder that the user has chosen.
    pub into: &'a MacFolder,
    /// Makes a folder in it for each day, called like [`ImportItem::day`].
    pub by_day: bool,
}

/// What became of an import.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "it says which photos were not imported"]
pub struct ImportReport {
    /// Every file that had its turn. Compare the number with [`ImportPlan::items`].
    pub files: Vec<ImportedFile>,
    /// Why it ended before every file had its turn. The rest is offered again next time.
    pub ended: Option<ImportError>,
}

/// One file of an [`ImportReport`].
#[derive(Debug)]
#[non_exhaustive]
pub struct ImportedFile {
    /// What was to be imported.
    pub item: ImportItem,
    /// What became of it.
    pub result: ImportResult,
}

/// What became of one file.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportResult {
    /// The copy is complete and checked.
    Copied {
        /// Where it is, seen from the chosen folder. It has a number in its name if another
        /// file was there: `2026-07-01/IMG_1 2.jpg`.
        copy: String,
        /// It won't be offered again. If not, the phone gives no date for it, or the
        /// history couldn't be written.
        is_remembered: bool,
    },
    /// Not copied. It is offered again next time.
    NotCopied(PullError),
}

impl ImportPlan {
    /// The space that this import needs. Unfinished copies from an earlier one are taken
    /// into account.
    ///
    /// # Errors
    ///
    /// Returns an error if the folder can't be read.
    pub fn space(&self, target: ImportTarget<'_>) -> Result<SpaceNeeded, PullError> {
        let mut days: HashMap<&str, Option<MacFolder>> = HashMap::new();
        let mut space = Space::default();
        for item in &self.items {
            let folder = match item.day.as_deref().filter(|_| target.by_day) {
                Some(day) => days
                    .entry(day)
                    // If something else has the name, the copy fails later and says why.
                    .or_insert_with(|| target.into.subfolder(day).ok().flatten())
                    .as_ref(),
                None => Some(target.into),
            };
            let (path, size) = (&item.path, item.size);
            let source = Source::new(&self.device, item.storage, path, size, item.modified);
            let known = folder.map_or(Ok(0), |folder| folder.unfinished(&source))?;
            space.add(size.saturating_sub(known), 0);
        }
        Ok(SpaceNeeded {
            space,
            available: target.into.free()?,
        })
    }

    /// Makes sure that the plan is about this phone, and that its storages still have the
    /// numbers that they had.
    async fn check(&self, session: &Session) -> Result<(), Error> {
        let now = session.storages().await?;
        let is_there = |(storage, _): (&crate::Storage, _)| {
            let place = |storage| Place::new(&self.device, None, storage);
            let mut same = now.iter().filter(|now| now.id == storage.id);
            same.any(|now| place(now) == place(storage))
        };
        if *session.device() != self.device || !self.by_storage().all(is_there) {
            return Err(Error::Changed);
        }
        Ok(())
    }
}

impl Session {
    /// Copies everything in `plan` to the Mac, and remembers each file in `history` as soon
    /// as its copy is checked. The device is only read.
    ///
    /// Nothing on the Mac is ever replaced: if a name is taken, the copy gets a number. A
    /// file that fails doesn't stop the others. If one can't be remembered, the import ends,
    /// because the others would be copied again next time too.
    ///
    /// Everything else is like [`pull`](Self::pull), including interrupted files and what
    /// `stop` does.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was copied: the space isn't enough, the history can't be
    /// used, or the plan is from an earlier connection and has to be made again
    /// ([`Error::Changed`]).
    pub async fn import(
        self: &Arc<Self>,
        plan: &ImportPlan,
        target: ImportTarget<'_>,
        history: &ImportHistory,
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<ImportReport, ImportError> {
        let mut report = ImportReport {
            files: Vec::new(),
            ended: None,
        };
        if plan.items.is_empty() {
            return Ok(report);
        }
        let _busy = self.busy();
        plan.check(self).await?;
        history.check_writable()?;
        let space = plan.space(target)?;
        if !space.is_enough() {
            let (needed, available) = (space.needed(), space.available());
            return Err(PullError::NotEnoughSpace { needed, available }.into());
        }

        let mut meter = Meter::new(plan, progress);
        let places = plan.storages.iter();
        let places = places.map(|storage| {
            let place = Place::new(&plan.device, plan.model.as_ref(), storage);
            (storage.id, place)
        });
        let places: HashMap<_, _> = places.collect();
        for item in &plan.items {
            if stop.is_stopped() {
                report.ended = Some(PullError::Stopped.into());
                break;
            }
            let copied = self.import_file(item, target, stop, &mut meter).await;
            meter.end_file(item.size);
            let result = match copied {
                Ok((copy, name)) => {
                    let version = Photo::new(copy.path().to_string(), copy.size(), copy.modified());
                    let added = match version.zip(places.get(&item.storage)) {
                        Some((photo, place)) => history.add(place, &photo).map(|()| true),
                        None => Ok(false),
                    };
                    let is_remembered = added.as_ref() == Ok(&true);
                    report.ended = added.err().map(ImportError::from);
                    ImportResult::Copied {
                        copy: name,
                        is_remembered,
                    }
                }
                Err((error, is_over)) => {
                    if is_over {
                        report.ended = Some(error.clone().into());
                    }
                    ImportResult::NotCopied(error)
                }
            };
            report.files.push(ImportedFile {
                item: item.clone(),
                result,
            });
            if report.ended.is_some() {
                break;
            }
        }
        meter.finish();
        Ok(report)
    }

    /// Copies one file. Returns the proof, and the path of the copy. An error comes with
    /// whether nothing else can be copied either.
    async fn import_file(
        self: &Arc<Self>,
        item: &ImportItem,
        target: ImportTarget<'_>,
        stop: &Stop,
        meter: &mut Meter<'_>,
    ) -> Result<(VerifiedCopy, String), (PullError, bool)> {
        let one = |error| (error, false);
        let day = item.day.as_deref().filter(|_| target.by_day);
        let folder = day.map(|day| target.into.make_subfolder(day)).transpose();
        let folder = folder.map_err(one)?;
        let (parent, name) = item.path.split().ok_or(one(PullError::NameNotAllowed))?;
        let request = PullRequest {
            storage: item.storage,
            path: &item.path,
            into: folder.as_ref().unwrap_or(target.into),
            on_conflict: OnConflict::KeepBoth,
        };
        let plan = PullPlan::file(parent, name.into(), item.size, item.modified);
        let ledger = Ledger::default();
        let guard = Guard::alone(&ledger);
        let mut progress = |progress| meter.advance(progress);
        let report = self
            .pull_planned(request, plan, stop, &mut progress, &guard, &mut Alone)
            .await
            .map_err(one)?;
        let is_over = report.ended.is_some();
        match report.into_only_result() {
            Some(FileResult::Complete(copy)) => {
                let name = copy.name();
                let name = day.map_or_else(|| name.into(), |day| format!("{day}/{name}"));
                Ok((copy, name))
            }
            Some(FileResult::NotCopied(error)) => Err((error, is_over)),
            // Only a folder on the Mac that can't be opened, which was open before.
            Some(FileResult::Skipped) | None => Err(one(PullError::NameTaken)),
        }
    }
}

/// Adds up the progress of all files, and reports it from time to time.
struct Meter<'a> {
    report: &'a mut (dyn FnMut(Progress) + Send),
    reported: Option<Instant>,
    /// Without the current file.
    done: Progress,
    now: Progress,
}

impl<'a> Meter<'a> {
    fn new(plan: &ImportPlan, report: &'a mut (dyn FnMut(Progress) + Send)) -> Self {
        let start = Progress {
            bytes: 0,
            total_bytes: plan.bytes(),
            files: 0,
            total_files: plan.items.len(),
            transferred: 0,
        };
        Self {
            report,
            reported: None,
            done: start,
            now: start,
        }
    }

    fn advance(&mut self, file: Progress) {
        self.now.bytes = self.done.bytes.saturating_add(file.bytes);
        self.now.transferred = self.done.transferred + file.transferred;
        let last = self.reported;
        if last.is_none_or(|last| last.elapsed() >= PROGRESS_INTERVAL) {
            self.reported = Some(Instant::now());
            (self.report)(self.now);
        }
    }

    fn end_file(&mut self, size: u64) {
        self.now.files += 1;
        self.now.bytes = self.done.bytes.saturating_add(size);
        self.done = self.now;
    }

    fn finish(&mut self) {
        (self.report)(self.now);
    }
}
