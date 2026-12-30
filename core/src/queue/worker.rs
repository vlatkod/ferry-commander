// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copies and moves on a thread of its own, one transfer after the other for one device.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_executor::block_on;

use super::board::{Block, Job, Prepared, Target, Task};
use super::coordinator::Shared;
use super::error::End;
use super::record::{OriginalIs, SavedFile, Unfinished, needs};
use super::{QueueLeftover, Route, TransferError};
use crate::follow::{Follow, Mark, Part, Stamp, Survey, Temporary, Version};
use crate::guard::{
    DeviceCopy, Findings, Found, Guard, Ledger, Locate, Located, MacCopy, Numbers, StorageKey, Twin,
};
use crate::import::Place;
use crate::mac_folder::MacItem;
use crate::moving::delete_empty_mac_folder;
use crate::pull::PullPlan;
use crate::push::{Known, PushPlan};
use crate::session::{InUse, lock};
use crate::transport::BoxFuture;
use crate::{
    DateTime, DeviceId, DevicePath, EntryKind, Error, FileResult, KeptReason, LeftOut, Leftover,
    LeftoverKind, MacFolder, OnConflict, Progress, PullError, PullRequest, PulledFile, PushRequest,
    PushResult, PushedFile, Session, Shares, Storage, StorageId,
};

/// Works until there is nothing left to do for this device.
pub(super) fn work(shared: &Arc<Shared>, device: &DeviceId) {
    let mut worker = Worker {
        shared,
        device,
        link: None,
        in_use: None,
        opens: 0,
        is_connected: false,
        known: None,
        reports: Mutex::default(),
    };
    loop {
        let task = shared.board().next_task(device);
        let Some(task) = task else {
            lock(&worker.reports).end();
            // The coordinator may be waiting for this thread, or have something new.
            shared.alarm.ring();
            return;
        };
        let ids: Vec<_> = match &task {
            Task::Clean(job) | Task::Run(job) => vec![job.id],
            Task::Prepare(jobs) => jobs.iter().map(|job| job.id).collect(),
        };
        // One transfer must not take the others with it.
        let done = catch_unwind(AssertUnwindSafe(|| block_on(worker.perform(task))));
        worker.in_use = None;
        if done.is_err() {
            worker.known = None;
            shared.board().fail_task(&ids);
        }
        shared.alarm.ring();
    }
}

struct Worker<'a> {
    shared: &'a Shared,
    device: &'a DeviceId,
    link: Option<Link>,
    /// Keeps the connection during a task.
    in_use: Option<InUse>,
    /// The number of the connection that was used last. The watch may have opened a new
    /// one by now.
    opens: u64,
    /// The watch had opened the device when it was last used.
    is_connected: bool,
    /// The names in the folder that the last upload went to.
    known: Option<Known>,
    /// Only this thread uses it, but what copies has to be able to change threads.
    reports: Mutex<Reports>,
}

/// What a phone is told about the copies, for its screen.
#[derive(Default)]
struct Reports {
    /// The connection that knows about copies which haven't ended yet.
    session: Option<Arc<Session>>,
    last: Option<Instant>,
}

/// More often, nobody could read it.
const REPORTS: Duration = Duration::from_millis(500);

impl Reports {
    fn copying(&mut self, shared: &Shared, session: &Arc<Session>, id: u64) {
        // A new connection knows nothing yet.
        let is_known = |known: &Arc<Session>| Arc::ptr_eq(known, session);
        if !self.session.as_ref().is_some_and(is_known)
            || self.last.is_none_or(|last| last.elapsed() >= REPORTS)
        {
            self.last = Some(Instant::now());
            self.session = Some(Arc::clone(session));
            session.report(shared.board().report(id));
        }
    }

    /// A transfer has ended. Its operation may be complete now.
    fn ended(&mut self, report: Option<crate::MacProgress>) {
        let Some(session) = &self.session else { return };
        if report.as_ref().is_some_and(|report| report.is_complete) {
            session.report(report);
            // This stays on the screen.
            *self = Self::default();
        }
    }

    /// Nothing is copied any more, at least for now.
    fn end(&mut self) {
        if let Some(session) = std::mem::take(self).session {
            session.report(None);
        }
    }
}

#[derive(Clone)]
struct Link {
    session: Arc<Session>,
    storages: Vec<Storage>,
}

/// A folder on the Mac together with the right to use it.
struct OpenFolder {
    folder: MacFolder,
    _access: Box<dyn Send>,
}

fn open_folder(shared: &Shared, path: &Path) -> Result<OpenFolder, TransferError> {
    let access = (shared.access)(path).ok_or(TransferError::NoAccess)?;
    let folder = MacFolder::open(path).map_err(|error| {
        match std::fs::read_dir(path).map_err(|error| error.kind()) {
            Err(ErrorKind::NotFound | ErrorKind::NotADirectory) => TransferError::TargetMissing,
            Err(ErrorKind::PermissionDenied) => TransferError::NoAccess,
            _ => match End::from(error) {
                End::Failed(error) => error,
                _ => TransferError::Internal,
            },
        }
    })?;
    Ok(OpenFolder {
        folder,
        _access: access,
    })
}

impl Worker<'_> {
    async fn perform(&mut self, task: Task) {
        match task {
            Task::Clean(job) => {
                self.clean(&job).await;
                self.shared.board().finish_cleaning(job.id);
            }
            Task::Prepare(jobs) => {
                // Free space may have changed.
                self.link = None;
                let mut results = Vec::with_capacity(jobs.len());
                let mut end = None;
                for job in &jobs {
                    if end.is_some() {
                        results.push((job.id, Err(End::Stopped)));
                        continue;
                    }
                    let mut result = self.prepare(job).await;
                    if let Err(end) = result {
                        result = Err(self.explain(job, end).await);
                    }
                    if let Err(
                        error @ (End::Stopped | End::Unplugged | End::Locked | End::NotShared),
                    ) = &result
                    {
                        end = Some((job.id, error.clone()));
                        // Nothing was tried if the device is just gone.
                        if !self.is_connected {
                            result = Err(End::Stopped);
                        }
                    }
                    results.push((job.id, result));
                }
                // First, because it is about transfers that are still in line.
                self.shared.board().finish_preparing(results);
                if let Some((id, end)) = &end {
                    self.report(*id, end);
                }
            }
            Task::Run(job) => {
                let mut findings = Findings::default();
                let mut end = self.run(&job, &mut findings).await;
                if let Err(error) = end {
                    end = Err(self.explain(&job, error).await);
                }
                // What was sent to the device can still be on its way. If it has arrived, the next
                // attempt notices.
                let goes_on = matches!(*job.route, Route::ToMac { .. });
                if let Err(end) = &end {
                    self.report(job.id, end);
                }
                let report = self.shared.board().finish(job.id, end, findings, goes_on);
                lock(&self.reports).ended(report);
                if job.import.is_some() {
                    // If it doesn't work, the coordinator tries it again.
                    self.shared.remember_photo(job.id);
                }
            }
        }
    }

    /// The device's open session. This never opens one: the watch does that, unless the
    /// user has ejected the device.
    async fn link(&mut self) -> Result<Link, End> {
        // A task that has begun stays with its connection, even if there is a better one.
        if !self
            .in_use
            .as_ref()
            .is_some_and(|used| used.session().is_open())
        {
            (self.in_use, self.opens) = self.shared.manager.for_copy(self.device).await;
        }
        self.is_connected = self.in_use.is_some();
        let session = self.in_use.as_ref().ok_or(End::Unplugged)?.session();
        let session = Arc::clone(session);
        if let Some(link) = &self.link
            && Arc::ptr_eq(&link.session, &session)
        {
            return Ok(link.clone());
        }
        self.known = None;
        let storages = session.storages().await?;
        Ok(self.link.insert(Link { session, storages }).clone())
    }

    /// The phone doesn't say whether something is gone or only not shared any more.
    async fn explain(&self, job: &Job, end: End) -> End {
        let needs = needs(&job.route, job.moves, &job.storage);
        if end != End::NotShared || needs == Shares::AllFiles {
            return end;
        }
        let Some(session) = self.in_use.as_ref().map(InUse::session) else {
            return end;
        };
        match session.storages().await {
            // As much is shared as before, so that isn't the reason.
            Ok(storages) if storages.iter().all(|storage| storage.shares <= needs) => {
                End::Failed(TransferError::OriginalMissing)
            }
            Ok(_) => end,
            Err(error) => error.into(),
        }
    }

    /// Lets the queue know what a copy has found out about its device.
    fn report(&mut self, id: u64, end: &End) {
        let block = match end {
            End::Unplugged => Block::Connection(self.opens),
            End::Locked | End::NotShared => Block::Locked(self.shared.source.check_now()),
            End::Stopped | End::Failed(_) => return,
        };
        self.link = None;
        self.known = None;
        self.shared.board().block(id, self.device, block);
    }

    fn open(&self, path: &Path) -> Result<OpenFolder, TransferError> {
        open_folder(self.shared, path)
    }

    /// Opens the folder for the copies. For an import, that can be one for a day, which is
    /// made in the chosen folder. If it isn't there and `makes_day` is `false`, this is the
    /// chosen folder.
    fn open_target(&self, job: &Job, into: &Path, makes_day: bool) -> Result<OpenFolder, End> {
        let chosen = job.import.as_deref();
        let Some(chosen) = chosen.filter(|chosen| *chosen != into) else {
            return Ok(self.open(into)?);
        };
        let day = into.file_name().and_then(|name| name.to_str());
        let day = day.ok_or(TransferError::Internal)?;
        let mut opened = self.open(chosen)?;
        if makes_day {
            opened.folder = opened.folder.make_subfolder(day)?;
        } else if let Some(folder) = opened.folder.subfolder(day)? {
            opened.folder = folder;
        }
        Ok(opened)
    }

    fn find_storage<'l>(&self, link: &'l Link, job: &Job) -> Result<&'l Storage, End> {
        find_storage(&link.storages, &job.storage, self.has_two_ways(job))
    }

    /// Whether the other connection of the phone can have described the original. That stays so for
    /// a transfer that runs while its owner says that they are two phones after all.
    fn has_two_ways(&self, job: &Job) -> bool {
        self.shared.manager.has_two_ways(self.device) || job.own != *self.device
    }

    /// The transfer as this connection describes it. It can have been added while the other one
    /// was there, and then the date of a single file looks different. `None` if nothing changes.
    ///
    /// The file has to be the same as far as anybody can tell. Everything else is found out by
    /// the copy, which compares the size and the date again.
    async fn translate(&mut self, job: &Job) -> Result<Option<Job>, End> {
        let Route::ToMac {
            original,
            kind: kind @ EntryKind::File { size },
            modified: Some(modified),
            into,
        } = &*job.route
        else {
            return Ok(None);
        };
        if job.is_complete() || !self.has_two_ways(job) {
            return Ok(None);
        }
        let link = self.link().await?;
        let storage = self.find_storage(&link, job)?;
        let Some((folder, name)) = original.split() else {
            return Ok(None);
        };
        let session = &link.session;
        let found = async {
            let folder = session.find_folder(storage.id, &folder).await?;
            session.locate(folder, name).await
        };
        let seen = match found.await {
            Ok(seen) => seen,
            // The copy finds out what that means.
            Err(Error::NotFound | Error::NotAFolder | Error::Changed) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let date = seen.modified.filter(|date| {
            !seen.is_folder
                && seen.size == *size
                && date != modified
                && date.can_be(*modified, storage.removable)
        });
        Ok(date.map(|date| Job {
            route: Arc::new(Route::ToMac {
                original: original.clone(),
                kind: *kind,
                modified: Some(date),
                into: into.clone(),
            }),
            ..job.clone()
        }))
    }

    /// Whether somebody else has imported this photo since it was added.
    fn is_imported(&self, job: &Job) -> bool {
        let Some(photo) = job.photo().filter(|_| job.import.is_some()) else {
            return false;
        };
        let place = Place::new(&job.own, job.device_name.as_ref(), &job.storage);
        // In any doubt it is copied again.
        let known = self.shared.history.contains(&[(&place, Some(photo))]);
        known.is_ok_and(|(known, _)| known == [true])
    }

    /// Opens the folder that holds an original on the Mac.
    fn open_original<'p>(&self, path: &'p Path) -> Result<(OpenFolder, &'p str), TransferError> {
        let name = path.file_name().and_then(|name| name.to_str());
        let (parent, name) = path.parent().zip(name).ok_or(TransferError::Internal)?;
        match self.open(parent) {
            Err(TransferError::TargetMissing) => Err(TransferError::OriginalMissing),
            folder => Ok((folder?, name)),
        }
    }

    /// Finds out what a transfer needs. Changes nothing but the notes about an earlier
    /// attempt.
    async fn prepare(&mut self, job: &Job) -> Result<Prepared, End> {
        let translated = self.translate(job).await?;
        let job = translated.as_ref().unwrap_or(job);
        let mut link = self.link().await?;
        let storage = &self.find_storage(&link, job)?.clone();
        if job.is_complete() {
            return Ok(Prepared {
                survey: Survey::default(),
                total: (1, 0),
                target: Target::Device(self.device.clone(), storage.id),
                free: 0,
                findings: Findings::default(),
            });
        }
        let shared = self.shared;
        let ledger = Arc::clone(&shared.board().ledger);
        let locate = |copy: &MacCopy| locate(shared, copy);
        let guard = job.guard(&ledger, self.device, &locate);
        match &*job.route {
            Route::ToMac {
                original,
                kind,
                modified,
                into,
            } => {
                let folder = self.open_target(job, into, false)?;
                let (into_path, into) = (into, &folder.folder);
                let mut done = job.files.clone();
                for file in self.settle(job, original, (into_path, into), &guard) {
                    done.insert(file.path.clone(), file);
                }
                let plan = plan_pull(&link.session, storage.id, original, *kind, *modified, job);
                let plan = match plan.await {
                    Err(error) if is_moved_away(job, &error) => PullPlan::nothing(),
                    plan => plan?,
                };
                let request = PullRequest {
                    storage: storage.id,
                    path: original,
                    into,
                    on_conflict: job.decision.unwrap_or(OnConflict::Skip),
                };
                let is_single = matches!(kind, EntryKind::File { .. }) && !done.is_empty();
                let is_done = |file: &Version| is_single || is_same(done.get(&file.path), file);
                let survey = link.session.survey_pull(request, &plan, &is_done, &guard)?;
                let findings = guard.into_findings();
                Ok(Prepared {
                    survey,
                    total: plan.total(),
                    target: Target::Mac(into.identity()?.0),
                    free: into.free()?,
                    findings,
                })
            }
            Route::ToDevice { original, into } => {
                let prepared = |survey, total, findings| Prepared {
                    survey,
                    total,
                    target: Target::Device(self.device.clone(), storage.id),
                    free: storage.free,
                    findings,
                };
                let is_done = |file: &Version| is_same(job.files.get(&file.path), file);
                let opened = self.open_original(original).map_err(End::Failed);
                let plan = opened.and_then(|(from, name)| {
                    Ok((PushPlan::new(&from.folder, name, &job.stop)?, from, name))
                });
                let (plan, from, name) = match plan {
                    Ok(plan) => plan,
                    Err(error) if is_moved_away(job, &error) => {
                        return Ok(prepared(Survey::default(), (0, 0), Findings::default()));
                    }
                    Err(error) => return Err(error),
                };
                let request = PushRequest {
                    from: &from.folder,
                    name,
                    storage: storage.id,
                    into,
                    on_conflict: job.decision.unwrap_or(OnConflict::Skip),
                };
                let session = &mut link.session;
                let known = Some(&mut self.known);
                let there = begun_bytes(session, storage.id, job).await?;
                let there = |file: &Version| there.get(&file.path).copied().unwrap_or(0);
                let done = (&is_done as _, &there as _);
                let survey = session.survey_push(request, &plan, done, &guard, known);
                let (survey, _) = survey.await?;
                let mut findings = guard.into_findings();
                if job.is_first_look {
                    drop_twins_in_place(&link, self.device, storage, &mut findings).await?;
                }
                Ok(prepared(survey, plan.total(), findings))
            }
        }
    }

    #[expect(clippy::too_many_lines, reason = "two directions, step by step")]
    async fn run(&mut self, job: &Job, findings: &mut Findings) -> Result<(), End> {
        if job.is_complete() {
            return Ok(());
        }
        if self.is_imported(job) {
            let mut board = self.shared.board();
            board.note(job.id, |outcome| outcome.skipped += 1);
            return Ok(());
        }
        let translated = self.translate(job).await?;
        let job = translated.as_ref().unwrap_or(job);
        let link = self.link().await?;
        let storage = self.find_storage(&link, job)?.id;
        let shared = self.shared;
        let reports = &self.reports;
        let mut progress = |progress: Progress| {
            // Only the snapshot reads this, and it never waits meanwhile.
            *job.cell.lock().unwrap_or_else(PoisonError::into_inner) = Some(progress);
            shared.alarm.ring();
            lock(reports).copying(shared, &link.session, job.id);
        };
        let ledger = Arc::clone(&shared.board().ledger);
        let locate = |copy: &MacCopy| locate(shared, copy);
        let guard = job.guard(&ledger, self.device, &locate);
        let mut follower = Follower {
            shared: self.shared,
            session: &link.session,
            job,
            from: None,
            staying: Staying::default(),
            wrong_original: None,
            there: HashMap::new(),
            not_shared: Vec::new(),
            is_withheld: false,
        };
        match &*job.route {
            Route::ToMac {
                original,
                kind,
                modified,
                into,
            } => {
                let folder = self.open_target(job, into, true)?;
                let plan = plan_pull(&link.session, storage, original, *kind, *modified, job);
                let plan = match plan.await {
                    Err(error) if is_moved_away(job, &error) => return Ok(()),
                    plan => plan?,
                };
                let request = PullRequest {
                    storage,
                    path: original,
                    into: &folder.folder,
                    on_conflict: job.decision.unwrap_or(OnConflict::Skip),
                };
                let folders = plan.paths();
                let report = link
                    .session
                    .pull_planned(
                        request,
                        plan,
                        &job.stop,
                        &mut progress,
                        &guard,
                        &mut follower,
                    )
                    .await?;
                *findings = guard.into_findings();
                if let Some(file) = follower.wrong_original.take() {
                    let route = Route::ToMac {
                        original: original.clone(),
                        kind: EntryKind::File { size: file.size },
                        modified: file.stamp.device(),
                        into: into.clone(),
                    };
                    self.shared.board().set_original(job.id, route);
                }
                let not_shared = report.not_shared().len();
                self.shared
                    .board()
                    .note(job.id, |outcome| outcome.not_shared = not_shared);
                for folder in report.incomplete_folders() {
                    follower.add_problem(folder.folder.to_string(), folder.reason.clone().into());
                }
                if let Some(error) = report.ended {
                    return Err(error.into());
                }
                if !follower.not_shared.is_empty() {
                    let End::Failed(error) = self.explain(job, End::NotShared).await else {
                        return Err(End::NotShared);
                    };
                    for path in std::mem::take(&mut follower.not_shared) {
                        follower.note_failed(path, End::Failed(error.clone()));
                    }
                }
                if follower.is_withheld && !folders.is_empty() {
                    return Err(End::NotShared);
                }
                if job.moves {
                    let folders = folders.iter().map(ToString::to_string).collect();
                    follower.delete_folders(folders, storage).await?;
                }
            }
            Route::ToDevice { original, into } => {
                let opened = self.open_original(original).map_err(End::Failed);
                let plan = opened.and_then(|(from, name)| {
                    Ok((PushPlan::new(&from.folder, name, &job.stop)?, from, name))
                });
                let (plan, from, name) = match plan {
                    Err(error) if is_moved_away(job, &error) => return Ok(()),
                    plan => plan?,
                };
                follower.from = Some(&from.folder);
                follower.there = begun_bytes(&link.session, storage, job).await?;
                let request = PushRequest {
                    from: &from.folder,
                    name,
                    storage,
                    into,
                    on_conflict: job.decision.unwrap_or(OnConflict::Skip),
                };
                let folders = plan.paths();
                let report = link
                    .session
                    .push_planned(
                        request,
                        plan,
                        &job.stop,
                        &mut progress,
                        &guard,
                        &mut follower,
                        Some(&mut self.known),
                    )
                    .await?;
                *findings = guard.into_findings();
                for folder in report.incomplete_folders() {
                    let path = folder.folder.to_string_lossy().into_owned();
                    follower.add_problem(path, folder.reason.clone().into());
                }
                self.shared.board().note(job.id, |outcome| {
                    for leftover in report.earlier_leftovers() {
                        outcome.add_leftover(leftover.clone().into());
                    }
                });
                if let Some(error) = report.ended {
                    return Err(error.into());
                }
                if job.moves {
                    let folders = folders.iter();
                    let folders = folders.map(|path| path.to_string_lossy().into_owned());
                    follower.delete_folders(folders.collect(), storage).await?;
                }
            }
        }
        Ok(())
    }

    /// Recognises files that were complete when the app or the Mac crashed, before the
    /// queue heard of it. Only the mark shows that this transfer has made them: another one
    /// could have put a file with the same name, size and date there.
    fn settle(
        &self,
        job: &Job,
        original: &DevicePath,
        (into_path, into): (&Path, &MacFolder),
        guard: &Guard<'_>,
    ) -> Vec<Version> {
        let mut settled = Vec::new();
        for copy in &job.unfinished {
            let (Temporary::Mac { place }, Some(Mark::Mac { folder: home, file })) =
                (&copy.temporary, &copy.mark)
            else {
                continue;
            };
            let Some((folders, name)) = place_on_mac(original, &copy.original.path) else {
                continue;
            };
            let Ok(Below::Folder(folder)) = open_below(into, &folders) else {
                continue;
            };
            let folder = folder.as_ref().unwrap_or(into);
            // At the same path there can be another drive by now.
            let Some(here) = folder.identity().ok().filter(|here| here.1 == *home) else {
                continue;
            };
            let Some((name, file)) = folder.find_numbered(&name, *file) else {
                continue;
            };
            // Somebody could have changed it since.
            let is_unchanged = match copy.original.stamp.device() {
                Some(date) => folder.looks_like(&name, copy.original.size, Some(date)),
                None => file.version().0 == copy.original.size,
            };
            if !is_unchanged
                || guard.is_known(folder, &name, &file)
                || !self.shared.board().is_only_mark(job.id, copy)
            {
                continue;
            }
            // The two have traded names, and the replaced file is still there. Or it is
            // another unfinished copy of the same original.
            if !folder.unfinished_names(*place).is_empty() {
                let path = &copy.original.path;
                self.shared.board().keep_unfinished(job.id, path);
            }
            let numbers = Numbers::new(here, &file);
            let copied = MacCopy {
                into: into_path.into(),
                folders: folders.clone(),
                name: name.clone(),
                numbers,
            };
            let ledger = Arc::clone(&self.shared.board().ledger);
            ledger.add_on_mac(copied);
            let path = [folders, vec![name]].concat().join("/");
            self.add_settled(job, copy, path, (Some(numbers), None));
            settled.push(copy.original.clone());
        }
        settled
    }

    fn add_settled(
        &self,
        job: &Job,
        copy: &Unfinished,
        path: String,
        (numbers, modified): (Option<Numbers>, Option<DateTime>),
    ) {
        let file = SavedFile {
            original: copy.original.clone(),
            copy: path,
            numbers,
            modified,
            original_is: if job.moves {
                OriginalIs::Kept(KeptReason::Interrupted)
            } else {
                OriginalIs::Copied
            },
        };
        self.shared.board().add_file(job.id, file);
    }

    /// Removes the unfinished copies that a transfer has noted, as far as that is
    /// possible now.
    async fn clean(&mut self, job: &Job) {
        let mut done = Vec::new();
        let mut leftovers = Vec::new();
        for (index, copy) in job.unfinished.iter().enumerate() {
            match (&copy.temporary, &*job.route) {
                (Temporary::Mac { place }, Route::ToMac { original, into, .. }) => {
                    // The next attempt continues it.
                    if !job.is_over {
                        continue;
                    }
                    let place_on_mac = place_on_mac(original, &copy.original.path);
                    let Some((folders, _)) = place_on_mac else {
                        done.push(copy.clone());
                        continue;
                    };
                    let Ok(into_folder) = self.open(into) else {
                        continue;
                    };
                    let Ok(Below::Folder(folder)) = open_below(&into_folder.folder, &folders)
                    else {
                        // Gone, or something else has its name.
                        done.push(copy.clone());
                        continue;
                    };
                    let folder = folder.as_ref().unwrap_or(&into_folder.folder);
                    let Ok(others) = folder.discard_unfinished(*place) else {
                        continue;
                    };
                    let path = into.join(folders.iter().collect::<PathBuf>());
                    leftovers.extend(others.into_iter().map(|name| QueueLeftover::OnMac {
                        path: path.join(name),
                    }));
                    done.push(copy.clone());
                }
                (Temporary::Device { folder, name }, Route::ToDevice { original, .. }) => {
                    // The next attempt continues the last one of each original.
                    let mut later = job.unfinished[index + 1..].iter();
                    let goes_on = !job.is_over
                        && !later.any(|later| later.original.path == copy.original.path);
                    let place = (folder.as_str(), name.as_str());
                    let cleaned = self.clean_device(job, copy, original, place, goes_on);
                    match cleaned.await {
                        Ok((leftover, stays)) => {
                            leftovers.extend(leftover);
                            if !stays {
                                done.push(copy.clone());
                            }
                        }
                        Err(End::Failed(_)) => {}
                        Err(end) => {
                            self.report(job.id, &end);
                            break;
                        }
                    }
                }
                // Not something that this transfer could have noted.
                _ => done.push(copy.clone()),
            }
        }
        let mut board = self.shared.board();
        board.forget_unfinished(job.id, &done);
        board.note(job.id, |outcome| {
            for leftover in leftovers {
                outcome.add_leftover(leftover);
            }
        });
    }

    /// Removes an upload that was interrupted, and gives a file that it was to replace its
    /// name back. If the next attempt `goes_on` with the upload and the device can do that, the
    /// upload stays. Returns what is left, and whether it stays.
    async fn clean_device(
        &mut self,
        job: &Job,
        copy: &Unfinished,
        original: &Path,
        (folder, name): (&str, &str),
        goes_on: bool,
    ) -> Result<(Vec<QueueLeftover>, bool), End> {
        let link = self.link().await?;
        let storage = self.find_storage(&link, job)?.id;
        let into = DevicePath::new(folder)?;
        let leftover = |kind| {
            let path = into.child(name).ok();
            path.map(|path| QueueLeftover::OnDevice { path, kind })
        };
        let file = Path::new(&copy.original.path).file_name();
        let file = file.and_then(|file| file.to_str()).unwrap_or_default();
        let old = job.answer.get(&copy.original.path);
        let old = old.filter(|_| job.decision == Some(OnConflict::Replace));
        let mut left = Vec::new();
        let mut stays = false;
        let there = match link.session.find_folder(storage, &into).await {
            Ok(there) => link.session.names(there).await?,
            // `remove_unfinished` finds out whether that is true.
            Err(Error::NotFound) => None,
            Err(error) => return Err(error.into()),
        };
        let has_original = self.has_mac_original(original, &copy.original);
        let can_go_on = goes_on && there.is_some() && link.session.can_go_on();
        // Such devices give the size that has really arrived.
        let seen = there.as_ref().and_then(|names| names.get(name));
        let is_incomplete = link.session.can_go_on()
            && seen.is_some_and(|seen| !seen.is_folder && seen.size < copy.original.size);
        if let Some(names) = there
            && !names.contains_key(name)
        {
            // It has its final name, or it was never there. Without a mark it was never
            // complete, so a file with that name is another one.
            let marked = match &copy.mark {
                Some(Mark::Device { path, modified }) => {
                    DevicePath::new(path).ok().zip(Some(*modified))
                }
                _ => None,
            };
            let seen = marked.and_then(|(path, modified)| {
                let (parent, name) = path.split()?;
                let seen = names.get(name).filter(|seen| {
                    parent == into
                        && !seen.is_folder
                        && !seen.is_duplicate
                        && (seen.size, seen.modified) == (copy.original.size, modified)
                        && !old.is_some_and(|old| old.file.is(&Found::on_device(seen)))
                })?;
                Some((path.to_string(), *seen))
            });
            let place = StorageKey::new(self.device, &job.storage);
            let ledger = Arc::clone(&self.shared.board().ledger);
            if let Some((path, seen)) = seen
                && !job.is_over
                && has_original
                // Another transfer has put it there.
                && !ledger.has_on_device(&place, &path)
                && self.shared.board().is_only_mark(job.id, copy)
            {
                let copied = DeviceCopy {
                    path: path.clone(),
                    size: seen.size,
                    modified: seen.modified,
                };
                ledger.add_on_device(&place, &copied);
                self.add_settled(job, copy, path, (None, seen.modified));
            }
        } else if can_go_on {
            // Also without its original, which can be back by then.
            stays = true;
        } else if has_original || is_incomplete {
            self.known = None;
            let removed = link.session.remove_unfinished(storage, &into, name).await?;
            left.extend(leftover(LeftoverKind::Incomplete).filter(|_| !removed));
        } else {
            // It could be complete. Without the original, it would be the only one.
            left.extend(leftover(LeftoverKind::Unnamed));
        }
        if let Some(old) = old {
            self.known = None;
            let session = &link.session;
            let others = session
                .restore_replaced(storage, &into, file, &old.file)
                .await?;
            left.extend(others.into_iter().map(QueueLeftover::from));
        }
        Ok((left, stays))
    }

    /// Whether the Mac still has an original as it was.
    fn has_mac_original(&self, original: &Path, version: &Version) -> bool {
        let Ok((from, _)) = self.open_original(original) else {
            return false;
        };
        let mut names: Vec<_> = version.path.split('/').map(String::from).collect();
        let Some(name) = names.pop() else {
            return false;
        };
        let Ok(Below::Folder(folder)) = open_below(&from.folder, &names) else {
            return false;
        };
        let item = folder.as_ref().unwrap_or(&from.folder).item(&name);
        matches!(item, Ok(Some(MacItem::File { size, modified }))
            if size == version.size && Stamp::Mac(modified.0, modified.1) == version.stamp)
    }
}

impl Job {
    fn guard<'a>(
        &'a self,
        ledger: &'a Ledger,
        device: &DeviceId,
        locate: &'a Locate<'a>,
    ) -> Guard<'a> {
        let into = match &*self.route {
            Route::ToMac { into, .. } => into,
            Route::ToDevice { .. } => Path::new(""),
        };
        let storage = StorageKey::new(device, &self.storage);
        Guard::new(ledger, &self.answer, into.into(), storage, locate)
    }
}

/// Notes what becomes of each file, and deletes its original if it is to be moved.
struct Follower<'a> {
    shared: &'a Shared,
    session: &'a Arc<Session>,
    job: &'a Job,
    /// The folder that holds the original, if that is on the Mac.
    from: Option<&'a MacFolder>,
    staying: Staying,
    /// The file that is there instead of the one that was to be copied.
    wrong_original: Option<Version>,
    /// See [`begun_bytes`].
    there: HashMap<String, u64>,
    /// Files that the phone has refused because they aren't shared, if they are there at all.
    not_shared: Vec<String>,
    /// An original couldn't be deleted because the person doesn't share all files any more. The
    /// rest of a move waits until they are shared again.
    is_withheld: bool,
}

/// The folders that something certainly stays in. They are not looked at again, and only
/// what keeps them is reported.
#[derive(Default)]
struct Staying(HashSet<String>);

impl Staying {
    /// Notes everything around this path.
    fn add_parents(&mut self, path: &str) {
        let mut path = path;
        while let Some((parent, _)) = path.rsplit_once('/') {
            if !self.0.insert(parent.into()) {
                break;
            }
            path = parent;
        }
    }

    fn add(&mut self, path: &str) {
        self.add_parents(path);
        self.0.insert(path.into());
    }
}

impl Follower<'_> {
    fn note_begin(&self, original: Version, temporary: Temporary) {
        let copy = Unfinished {
            original,
            temporary,
            is_repeated: false,
            mark: None,
            arrived: 0,
            is_doubted: false,
        };
        self.shared.board().begin(self.job.id, copy);
    }

    /// Notes a file that has arrived. `delete` turns the copy into a move.
    async fn note_copy(
        &mut self,
        original: Version,
        (copy, numbers, modified): (String, Option<Numbers>, Option<DateTime>),
        delete: impl Future<Output = Result<(), KeptReason>>,
    ) {
        let id = self.job.id;
        let mut file = SavedFile {
            original,
            copy,
            numbers,
            modified,
            original_is: if self.job.moves {
                OriginalIs::Leaving
            } else {
                OriginalIs::Copied
            },
        };
        let is_saved = self.shared.board().add_file(id, file.clone());
        if !self.job.moves {
            return;
        }
        // Without the note, a restarted queue wouldn't know that there is a copy.
        let deleted = if is_saved {
            delete.await
        } else {
            Err(KeptReason::NotSaved)
        };
        if let Err(reason) = deleted {
            self.staying.add_parents(&file.original.path);
            // Without the proof of this connection, nothing deletes this one later. So only one
            // stays, and not every other file, too.
            if reason == KeptReason::NotAllowed && self.from.is_none() {
                self.is_withheld = self.shares_less().await;
            }
        }
        file.original_is = deleted.map_or_else(OriginalIs::Kept, |()| OriginalIs::Deleted);
        self.shared.board().add_file(id, file);
    }

    /// Whether the phone that this copy is from doesn't share all files any more.
    async fn shares_less(&self) -> bool {
        let storages = self.session.storages().await;
        storages.is_ok_and(|storages| {
            let mut storages = storages.iter();
            storages.any(|storage| storage.shares != Shares::AllFiles)
        })
    }

    fn note_skipped(&mut self, path: String) {
        self.staying.add_parents(&path);
        let mut board = self.shared.board();
        board.note(self.job.id, |outcome| {
            outcome.skipped += 1;
            if self.job.decision != Some(OnConflict::Skip) {
                outcome.first_conflict.get_or_insert(path);
            }
        });
    }

    /// Notes a file that wasn't copied. If the whole copy has ended, it is just not done
    /// yet.
    fn note_failed(&mut self, path: String, error: End) {
        self.staying.add_parents(&path);
        match error {
            End::Failed(error) => {
                let mut board = self.shared.board();
                board.note(self.job.id, |outcome| outcome.add_failure(path, error));
            }
            End::NotShared => self.not_shared.push(path),
            End::Stopped | End::Unplugged | End::Locked => {}
        }
    }

    /// Notes a folder that wasn't read or copied completely.
    fn add_problem(&mut self, path: String, error: End) {
        self.staying.add(&path);
        self.note_failed(path, error);
    }

    /// Deletes the folders that are empty now. Each one comes after the one it is in.
    async fn delete_folders(
        &mut self,
        folders: Vec<String>,
        storage: StorageId,
    ) -> Result<(), End> {
        let top = folders.first().cloned();
        for path in folders.into_iter().rev() {
            if self.job.stop.is_stopped() {
                return Err(End::Stopped);
            }
            if self.staying.0.contains(&path) {
                continue;
            }
            // After this one, nothing shows any more that there was something to move.
            let is_noted =
                top.as_ref() != Some(&path) || self.shared.board().set_emptied(self.job.id);
            let deleted = if !is_noted {
                Err(KeptReason::NotSaved)
            } else if let Some(from) = self.from {
                delete_empty_mac_folder(from, Path::new(&path))
            } else {
                let path = DevicePath::new(&path)?;
                self.session.delete_empty_folder(storage, &path).await
            };
            let Err(reason) = deleted else {
                continue;
            };
            if self.from.is_none() {
                // If the device is gone, or doesn't share all files any more, the rest follows
                // later.
                self.session.storages().await?;
                if self.shares_less().await {
                    return Err(End::NotShared);
                }
            }
            self.staying.add(&path);
            let mut board = self.shared.board();
            board.note(self.job.id, |outcome| outcome.add_kept(path, reason));
        }
        Ok(())
    }

    fn forget_unfinished(&self, path: &str, is_gone: impl Fn(&Temporary) -> bool) {
        // Also those that this run has noted.
        self.shared.board().retain_unfinished(self.job.id, |copy| {
            copy.original.path != path || !is_gone(&copy.temporary)
        });
    }
}

impl Follow<PulledFile> for Follower<'_> {
    fn is_withheld(&self) -> bool {
        self.is_withheld
    }

    fn is_done(&self, original: &Version) -> bool {
        is_same(self.job.files.get(&original.path), original)
    }

    fn begin(&mut self, original: Version, temporary: Temporary) -> bool {
        // The user has decided about another file than this one. It may even be another
        // phone with the same ID.
        if let Route::ToMac {
            kind: EntryKind::File { size },
            modified,
            ..
        } = &*self.job.route
            && self.job.decision == Some(OnConflict::Replace)
            && (original.size != *size || original.stamp != Stamp::from(*modified))
        {
            self.wrong_original = Some(original);
            return false;
        }
        self.note_begin(original, temporary);
        true
    }

    fn mark(&mut self, path: &str, mark: Mark) {
        self.shared.board().mark(self.job.id, path.into(), mark);
    }

    fn end<'a>(
        &'a mut self,
        file: &'a PulledFile,
        copies: Option<&'a MacFolder>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let path = file.folder.child(&file.name);
            let path = path.map_or_else(|_| file.name.clone(), |path| path.to_string());
            match &file.result {
                FileResult::Complete(copy) => {
                    let original = match &*self.job.route {
                        Route::ToMac { original, .. } => original,
                        Route::ToDevice { .. } => return,
                    };
                    let place = place_on_mac(original, &path);
                    let mut place = place.map_or_else(Vec::new, |(folders, _)| folders);
                    place.push(copy.name().into());
                    let session = self.session;
                    let delete = async {
                        let copies = copies.ok_or(KeptReason::Problem)?;
                        session.delete_original(copy, copies).await
                    };
                    let place = (place.join("/"), Some(copy.copy().numbers), None);
                    self.note_copy(copy.version(), place, delete).await;
                }
                FileResult::Skipped => {
                    // What an earlier attempt has left is removed at the end.
                    self.shared.board().forget_marks(self.job.id, &path);
                    self.note_skipped(path);
                }
                FileResult::NotCopied(error) => self.note_failed(path, error.clone().into()),
            }
        })
    }
}

impl Follow<PushedFile> for Follower<'_> {
    fn is_done(&self, original: &Version) -> bool {
        is_same(self.job.files.get(&original.path), original)
    }

    fn begun(&self, original: &Version) -> Vec<Part> {
        let unfinished = self.job.unfinished.iter().rev();
        let unfinished = unfinished.filter(|copy| copy.original.path == original.path);
        unfinished
            .filter_map(|copy| match &copy.temporary {
                Temporary::Device { folder, name } => Some(Part {
                    folder: folder.clone(),
                    name: name.clone(),
                    size: copy.original.size,
                    is_same: is_same(Some(&copy.original), original),
                }),
                Temporary::Mac { .. } => None,
            })
            .collect()
    }

    fn there(&self, original: &Version) -> u64 {
        self.there.get(&original.path).copied().unwrap_or(0)
    }

    fn is_noted(&self, folder: &DevicePath, name: &str) -> bool {
        self.shared.board().is_noted(folder, name)
    }

    fn doubt(&mut self, name: &str) -> bool {
        self.shared.board().doubt(self.job.id, name)
    }

    fn went_on(&mut self, name: &str, arrived: u64) {
        self.shared.board().went_on(self.job.id, name, arrived);
    }

    fn goes_on_later(&self) -> bool {
        true
    }

    fn begin(&mut self, original: Version, temporary: Temporary) -> bool {
        self.note_begin(original, temporary);
        true
    }

    fn mark(&mut self, path: &str, mark: Mark) {
        self.shared.board().mark(self.job.id, path.into(), mark);
    }

    fn end<'a>(&'a mut self, file: &'a PushedFile, _: Option<&'a MacFolder>) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let path = file.original.to_string_lossy().into_owned();
            let is_complete = matches!(file.result, PushResult::Complete(_));
            let goes_on = self.session.can_go_on();
            if is_complete {
                // What is left of earlier attempts is removed at the end.
                self.forget_unfinished(&path, |temporary| match temporary {
                    Temporary::Device { name, .. } => file.removed.contains(name),
                    Temporary::Mac { .. } => true,
                });
                let mut board = self.shared.board();
                if board.has_unfinished(self.job.id, &path) {
                    board.keep_unfinished(self.job.id, &path);
                }
            } else {
                // An upload that may still be there goes on or is removed later.
                let is_left = |folder: &str, name: &str| {
                    let mut left = file.leftovers.iter();
                    left.any(|left| {
                        left.kind == LeftoverKind::Incomplete
                            && left.path.split().is_some_and(|(parent, left)| {
                                parent.to_string() == folder && left == name
                            })
                    })
                };
                self.forget_unfinished(&path, |temporary| match temporary {
                    Temporary::Device { name, .. } if goes_on => file.removed.contains(name),
                    Temporary::Device { folder, name } => !is_left(folder, name),
                    Temporary::Mac { .. } => true,
                });
            }
            // The queue takes care of the incomplete ones, and says so if it can't. If the next
            // attempt can go on, that is true for everything.
            let is_noted = goes_on && self.shared.board().has_unfinished(self.job.id, &path);
            let is_known = |left: &Leftover| {
                let place = left.path.split();
                place.is_some_and(|(folder, name)| self.shared.board().is_noted(&folder, name))
            };
            let others: Vec<_> = file
                .leftovers
                .iter()
                .filter(|left| match left.kind {
                    LeftoverKind::Incomplete => is_complete && !is_known(left),
                    _ => is_complete || !is_noted,
                })
                .collect();
            self.shared.board().note(self.job.id, |outcome| {
                for leftover in others {
                    outcome.add_leftover(leftover.clone().into());
                }
            });
            match &file.result {
                PushResult::Complete(copy) => {
                    let (session, from) = (self.session, self.from);
                    let delete = async {
                        let from = from.ok_or(KeptReason::Problem)?;
                        session
                            .delete_mac_original(copy, from, &file.original)
                            .await
                    };
                    let place = copy.path().to_string();
                    self.note_copy(
                        copy.version(&file.original),
                        (place, None, copy.modified),
                        delete,
                    )
                    .await;
                }
                PushResult::Skipped => self.note_skipped(path),
                PushResult::LeftOut(LeftOut::MacOnly) => {}
                PushResult::LeftOut(_) => {
                    self.staying.add_parents(&path);
                    let mut board = self.shared.board();
                    board.note(self.job.id, |outcome| outcome.left_out += 1);
                }
                PushResult::NotCopied(error) => self.note_failed(path, error.clone().into()),
            }
        })
    }
}

impl From<Leftover> for QueueLeftover {
    fn from(leftover: Leftover) -> Self {
        Self::OnDevice {
            path: leftover.path,
            kind: leftover.kind,
        }
    }
}

impl From<TransferError> for End {
    fn from(error: TransferError) -> Self {
        Self::Failed(error)
    }
}

fn is_same(done: Option<&Version>, file: &Version) -> bool {
    let Some(done) = done.filter(|_| file.stamp != Stamp::Unknown) else {
        return false;
    };
    // It can have come over the other connection of the phone, which says dates in another way.
    let dates = done.stamp.device().zip(file.stamp.device());
    done == file
        || (&done.path, done.size) == (&file.path, file.size)
            && dates.is_some_and(|(a, b)| a.can_be(b, false))
}

/// Whether an original is gone because everything in it was moved.
fn is_moved_away(job: &Job, error: &End) -> bool {
    job.is_emptied && *error == End::Failed(TransferError::OriginalMissing)
}

async fn plan_pull(
    session: &Arc<Session>,
    storage: StorageId,
    path: &DevicePath,
    kind: EntryKind,
    modified: Option<DateTime>,
    job: &Job,
) -> Result<PullPlan, End> {
    if let (EntryKind::File { size }, Some((folder, name))) = (kind, path.split()) {
        // The copy itself asks for the file, so that isn't necessary now.
        return Ok(PullPlan::file(folder, name.into(), size, modified));
    }
    let plan = session.plan_pull(storage, path, &job.stop).await?;
    if !plan.not_shared().is_empty() {
        // The person can share less since a moment ago. Then something would be missing.
        let needs = needs(&job.route, job.moves, &job.storage);
        let storages = session.storages().await?;
        if needs == Shares::AllFiles || storages.iter().any(|storage| storage.shares > needs) {
            return Err(End::NotShared);
        }
    }
    Ok(plan)
}

/// How many bytes earlier attempts have sent, by the path of the original, if the device can go on
/// with them.
async fn begun_bytes(
    session: &Arc<Session>,
    storage: StorageId,
    job: &Job,
) -> Result<HashMap<String, u64>, End> {
    let mut bytes = HashMap::new();
    if !session.can_go_on() {
        return Ok(bytes);
    }
    let mut folders: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    for copy in &job.unfinished {
        if let Temporary::Device { folder, name } = &copy.temporary {
            let names = folders.entry(folder).or_default();
            names.insert(name, &copy.original.path);
        }
    }
    for (folder, wanted) in folders {
        let names = match session
            .find_folder(storage, &DevicePath::new(folder)?)
            .await
        {
            Ok(folder) => session.names(folder).await?,
            Err(Error::NotFound | Error::NotAFolder) => None,
            Err(error) => return Err(error.into()),
        };
        for (name, original) in wanted {
            if let Some(seen) = names.as_ref().and_then(|names| names.get(name)) {
                let bytes: &mut u64 = bytes.entry(original.into()).or_default();
                *bytes = bytes.saturating_add(seen.size);
            }
        }
    }
    Ok(bytes)
}

/// Finds the storage that a transfer is about. Devices may number them anew.
///
/// Over Wi-Fi, a storage can have another name than over the cable, and the phone itself another
/// size. If this is a phone with `two_ways`, its only storage of that kind is the one, but a card
/// needs the same size: people change them.
fn find_storage<'a>(
    storages: &'a [Storage],
    wanted: &Storage,
    two_ways: bool,
) -> Result<&'a Storage, End> {
    let is_same = |storage: &&Storage| {
        (&storage.name, storage.removable, storage.capacity)
            == (&wanted.name, wanted.removable, wanted.capacity)
    };
    let same: Vec<_> = storages.iter().filter(is_same).collect();
    if let [storage] = same[..] {
        return Ok(storage);
    }
    let mut found = same.into_iter().find(|storage| storage.id == wanted.id);
    if found.is_none() && two_ways {
        let mut kind = storages.iter().filter(|s| s.removable == wanted.removable);
        let only = kind.next().filter(|_| kind.next().is_none());
        found = only.filter(|only| !only.removable || only.capacity == wanted.capacity);
    }
    found.ok_or(End::Failed(TransferError::StorageMissing))
}

/// The folders below the target that the copy of a file goes to, and its name.
fn place_on_mac(original: &DevicePath, file: &str) -> Option<(Vec<String>, String)> {
    let file = DevicePath::new(file).ok()?;
    let above = original.components().count().saturating_sub(1);
    let mut names: Vec<_> = file.components().skip(above).map(String::from).collect();
    let name = names.pop()?;
    Some((names, name))
}

enum Below {
    /// `None` is the folder where the search began.
    Folder(Option<MacFolder>),
    Missing,
}

/// Opens a folder below another one.
fn open_below(folder: &MacFolder, names: &[String]) -> Result<Below, PullError> {
    let mut below: Option<MacFolder> = None;
    for name in names {
        let Some(next) = below.as_ref().unwrap_or(folder).subfolder(name)? else {
            return Ok(Below::Missing);
        };
        below = Some(next);
    }
    Ok(Below::Folder(below))
}

/// Forgets the copies on the device that are still where they were made, so that a file
/// somewhere else isn't one of them. Their numbers change, so what has the name of a copy has
/// to look like it. `target` is the storage of the transfer.
async fn drop_twins_in_place(
    link: &Link,
    device: &DeviceId,
    target: &Storage,
    findings: &mut Findings,
) -> Result<(), End> {
    let session = &link.session;
    let key = StorageKey::new(device, target);
    let find = |other: &StorageKey| {
        if *other == key {
            return Some(target.id);
        }
        let is_same = |storage: &&Storage| StorageKey::new(device, storage) == *other;
        let mut same = link.storages.iter().filter(is_same);
        let found = same.next().map(|storage| storage.id);
        found.filter(|_| same.next().is_none())
    };
    let mut folders = HashMap::new();
    let twins = std::mem::take(&mut findings.twins);
    for (original, copies) in twins {
        let mut is_there = true;
        // One file can't be two copies.
        let mut places = HashSet::new();
        for twin in &copies {
            let Twin::Device(storage, copy) = twin else {
                continue;
            };
            let path = DevicePath::new(&copy.path)?;
            let Some((storage, (folder, name))) = find(storage).zip(path.split()) else {
                is_there = false;
                continue;
            };
            let key = (storage, folder.to_string());
            if !folders.contains_key(&key) {
                let names = match session.find_folder(storage, &folder).await {
                    Ok(folder) => session.names(folder).await?,
                    Err(Error::NotFound | Error::NotAFolder) => None,
                    Err(error) => return Err(error.into()),
                };
                folders.insert(key.clone(), names);
            }
            let names = folders.get(&key).and_then(Option::as_ref);
            let seen = names.and_then(|names| names.get(name));
            is_there &= places.insert((storage, &copy.path))
                && seen.is_some_and(|seen| {
                    !seen.is_folder
                        && !seen.is_duplicate
                        && seen.size == copy.size
                        && seen.modified.is_some()
                        && seen.modified == copy.modified
                });
        }
        if !is_there {
            findings.twins.insert(original, copies);
        }
    }
    Ok(())
}

/// Looks for a copy that this queue has made.
fn locate(shared: &Shared, copy: &MacCopy) -> Option<Located> {
    let into = open_folder(shared, &copy.into).ok()?;
    let Ok(Below::Folder(folder)) = open_below(&into.folder, &copy.folders) else {
        return None;
    };
    let folder = folder.as_ref().unwrap_or(&into.folder);
    let file = folder.replaceable(&copy.name).ok().flatten();
    Some(Located {
        folder: folder.identity().ok()?,
        file: file.map(|file| file.identity()),
        looks_the_same: file.is_some_and(|file| copy.numbers.look_like(&file)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_lies_below_its_target_like_its_original() {
        let place = |original, file| place_on_mac(&DevicePath::new(original).unwrap(), file);
        let expected = |folders: &[&str], name: &str| {
            let folders = folders.iter().map(ToString::to_string).collect();
            Some((folders, name.to_string()))
        };
        assert_eq!(place("/DCIM/a.jpg", "/DCIM/a.jpg"), expected(&[], "a.jpg"));
        assert_eq!(
            place("/DCIM", "/DCIM/Camera/a.jpg"),
            expected(&["DCIM", "Camera"], "a.jpg")
        );
        assert_eq!(place("/", "/DCIM/a.jpg"), expected(&["DCIM"], "a.jpg"));
    }

    #[test]
    fn a_storage_is_recognised_without_its_number() {
        let storage = |id, name: &str| Storage {
            id: StorageId(id),
            name: name.into(),
            removable: false,
            capacity: 100,
            free: id,
            shares: Shares::AllFiles,
        };
        let found = |storages: &[Storage], wanted: &Storage| {
            find_storage(storages, wanted, false)
                .ok()
                .map(|storage| storage.id.0)
        };
        let wanted = storage(1, "Internal");
        assert_eq!(
            found(&[storage(1, "Card"), storage(2, "Internal")], &wanted),
            Some(2)
        );
        // Two that look the same are only told apart by their number.
        let twins = [storage(1, "Internal"), storage(2, "Internal")];
        assert_eq!(found(&twins, &wanted), Some(1));
        assert_eq!(found(&twins, &storage(3, "Internal")), None);
        assert_eq!(found(&[storage(1, "Card")], &wanted), None);
    }
}
