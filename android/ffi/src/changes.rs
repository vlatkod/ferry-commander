// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Changes to the files of the phone. The core does the work, one item after the other.

use std::collections::HashSet;
use std::sync::Mutex;

use ferry_core::{
    ChangeError, DevicePath, EntryKind, Error, FileResult, LocalStorage, PhoneCopyError,
    PhoneFiles, Progress, PullError, PullReport, Stop, StorageId,
};
use futures_executor::block_on;

use crate::NameProblem;
use crate::files::{FileProblem, Files, lock};

/// Why something wasn't changed, or not completely. The app has its own words for each.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum ChangeProblem {
    /// The name can't be used.
    #[error("the name can't be used")]
    Name {
        /// Why.
        problem: NameProblem,
    },
    /// A folder can't go into itself or a folder inside it.
    #[error("a folder can't go into itself")]
    IntoItself,
    /// There isn't enough space for everything. Nothing was copied.
    #[error("not enough space")]
    NoSpace {
        /// The bytes of everything.
        needed: u64,
        /// The bytes that are free.
        free: u64,
    },
    /// The storage is full now, although there was enough space at first.
    #[error("the storage is full")]
    Full,
    /// Only a part of a folder was deleted.
    #[error("the folder was deleted only in part")]
    PartlyDeleted,
    /// The person has stopped it.
    #[error("stopped")]
    Stopped,
    /// Something else.
    #[error(transparent)]
    Files {
        /// What.
        #[from]
        problem: FileProblem,
    },
}

impl From<Error> for ChangeProblem {
    fn from(error: Error) -> Self {
        FileProblem::from(error).into()
    }
}

impl From<ChangeError> for ChangeProblem {
    fn from(error: ChangeError) -> Self {
        match error {
            ChangeError::Name(name) => Self::Name {
                problem: name.into(),
            },
            ChangeError::IntoItself => Self::IntoItself,
            ChangeError::PartlyDeleted(_) => Self::PartlyDeleted,
            ChangeError::Stopped | ChangeError::StoppedInside => Self::Stopped,
            ChangeError::ReadOnly | ChangeError::Unsupported | ChangeError::StorageRoot => {
                FileProblem::Denied.into()
            }
            ChangeError::IncompleteFolder => FileProblem::Storage.into(),
            ChangeError::Failed(error)
            | ChangeError::Refused(error)
            | ChangeError::Unknown(error) => error.into(),
        }
    }
}

impl From<PullError> for ChangeProblem {
    fn from(error: PullError) -> Self {
        match error {
            PullError::Device(error) => error.into(),
            PullError::Stopped => Self::Stopped,
            PullError::NotEnoughSpace { needed, available } => Self::NoSpace {
                needed,
                free: available,
            },
            PullError::DiskFull => Self::Full,
            PullError::NameNotAllowed | PullError::NameTaken => FileProblem::Denied.into(),
            // The rest are problems of the storage, also those that newer versions add.
            _ => FileProblem::Storage.into(),
        }
    }
}

impl From<PhoneCopyError> for ChangeProblem {
    fn from(error: PhoneCopyError) -> Self {
        match error {
            PhoneCopyError::IntoItself => Self::IntoItself,
            PhoneCopyError::Copy(error) => error.into(),
            PhoneCopyError::Move(error) => error.into(),
        }
    }
}

/// A folder, or where a file is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FilePlace {
    /// The number of the storage.
    pub storage: u64,
    /// The path in it.
    pub path: String,
}

/// Something as the person has seen it in a list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListedFile {
    /// Where it is.
    pub place: FilePlace,
    /// The bytes of a file. Nothing for a folder.
    pub size: Option<u64>,
    /// When it was changed, in seconds since 1970.
    pub modified: Option<i64>,
}

/// What a job does with its items.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FileTask {
    /// Copies them into a folder.
    Copy {
        /// The folder.
        into: FilePlace,
    },
    /// Moves them into a folder.
    Move {
        /// The folder.
        into: FilePlace,
    },
}

/// How far a job is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct JobProgress {
    /// How much is done. These are bytes for copies, and items otherwise.
    pub done: u64,
    /// How much there is. Nothing as long as that isn't known, or if a single item is deleted.
    pub total: u64,
}

/// What became of the items.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct JobReport {
    /// So many were copied, moved or deleted completely.
    pub finished: u32,
    /// So many files weren't copied, or items weren't moved or deleted. Their originals are there.
    pub failed: u32,
    /// So many originals are still there although they were to be moved. Files among them were
    /// copied.
    pub kept: u32,
    /// Why, for the first of them.
    pub problem: Option<ChangeProblem>,
    /// The names of the copies that are new in the folder. Android's gallery doesn't notice them
    /// by itself.
    pub arrived: Vec<String>,
}

impl JobReport {
    fn fail(&mut self, count: usize, problem: ChangeProblem) {
        self.failed = self
            .failed
            .saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
        self.problem.get_or_insert(problem);
    }
}

#[uniffi::export]
#[allow(
    clippy::needless_pass_by_value,
    reason = "UniFFI hands over values of its own"
)]
impl Files {
    /// Gives a file or folder another name.
    ///
    /// # Errors
    ///
    /// Returns an error if it still has its old name.
    pub fn rename(&self, item: FilePlace, name: String) -> Result<(), ChangeProblem> {
        let (storage, path) = self.find(&item)?;
        Ok(block_on(
            self.aside().session().rename(storage, &path, &name),
        )?)
    }

    /// Creates a folder.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no new folder.
    pub fn create_folder(&self, parent: FilePlace, name: String) -> Result<(), ChangeProblem> {
        let (storage, path) = self.find(&parent)?;
        let phone = self.aside();
        Ok(block_on(
            phone.session().create_folder(storage, &path, &name),
        )?)
    }

    /// Prepares a job. Nothing happens before [`FileJob::run`].
    #[must_use]
    pub fn job(&self, task: FileTask, items: Vec<FilePlace>) -> FileJob {
        let items = items.iter().map(|place| self.find(place)).collect();
        self.prepare(match task {
            FileTask::Copy { into } => Work::Copy(items, self.find(&into)),
            FileTask::Move { into } => Work::Move(items, self.find(&into)),
        })
    }

    /// Prepares a job that deletes items for good. A file that isn't what the person has seen any
    /// more is left alone. Of a folder, only the name is known.
    #[must_use]
    pub fn deletion(&self, items: Vec<ListedFile>) -> FileJob {
        let find = |item: ListedFile| (self.find(&item.place), item);
        self.prepare(Work::Delete(items.into_iter().map(find).collect()))
    }
}

impl Files {
    fn find(&self, place: &FilePlace) -> Result<(StorageId, DevicePath), FileProblem> {
        Ok((self.storage(place.storage)?, DevicePath::new(&place.path)?))
    }

    fn prepare(&self, work: Work) -> FileJob {
        FileJob {
            // Its session forgets everything with the job.
            phone: self.aside(),
            work,
            stop: Stop::new(),
            progress: Mutex::default(),
        }
    }
}

enum Work {
    Copy(Vec<Found>, Found),
    Move(Vec<Found>, Found),
    Delete(Vec<(Found, ListedFile)>),
}

type Place = (StorageId, DevicePath);
type Found = Result<Place, FileProblem>;

/// Copies, moves or deletes several items, one after the other. A problem with one doesn't stop
/// the others.
///
/// If the app is ended in the middle, no original is lost, and no file is there with its final name
/// unless it is complete. But a folder has its name from the start, so it can be there in part.
#[derive(uniffi::Object)]
pub struct FileJob {
    phone: PhoneFiles,
    work: Work,
    stop: Stop,
    progress: Mutex<JobProgress>,
}

#[uniffi::export]
impl FileJob {
    /// Does the work, and returns when it is done. Call it once.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was changed at all, for example because there isn't enough
    /// space for everything.
    pub fn run(&self) -> Result<JobReport, ChangeProblem> {
        block_on(self.work())
    }

    /// How far it is.
    pub fn progress(&self) -> JobProgress {
        *lock(&self.progress)
    }

    /// Stops it soon. What is done stays. An unfinished copy is removed.
    pub fn stop(&self) {
        self.stop.stop();
    }
}

impl FileJob {
    async fn work(&self) -> Result<JobReport, ChangeProblem> {
        match &self.work {
            Work::Copy(items, into) => self.transfer(items, into.as_ref(), false).await,
            Work::Move(items, into) => self.transfer(items, into.as_ref(), true).await,
            Work::Delete(items) => Ok(self.delete_all(items).await),
        }
    }

    async fn transfer(
        &self,
        items: &[Found],
        into: Result<&Place, &FileProblem>,
        is_move: bool,
    ) -> Result<JobReport, ChangeProblem> {
        let into = into.map_err(Clone::clone)?;
        let sizes = self.sizes(items, into, is_move).await?;
        let mut report = JobReport::default();
        let mut before = 0;
        for (number, (item, size)) in items.iter().zip(&sizes).enumerate() {
            if self.stop.is_stopped() {
                report.fail(items.len() - number, ChangeProblem::Stopped);
                break;
            }
            let result = match (item, size) {
                (Err(problem), _) => Err(problem.clone().into()),
                (_, Err(problem)) => Err(problem.clone()),
                (Ok(item), _) if is_move => self.move_one(item, into, before, &mut report).await,
                (Ok(item), _) => self.copy(item, into, before, &mut report).await,
            };
            match result {
                Ok(true) => report.finished += 1,
                Ok(false) => {}
                Err(problem) => report.fail(1, problem),
            }
            before += size.as_ref().unwrap_or(&1);
            lock(&self.progress).done = before;
        }
        Ok(report)
    }

    /// Checks everything that can be checked before, and returns how much work each item is, or
    /// what is wrong with it.
    async fn sizes(
        &self,
        items: &[Found],
        (to, into): &Place,
        is_move: bool,
    ) -> Result<Vec<Result<u64, ChangeProblem>>, ChangeProblem> {
        let mut sizes = Vec::new();
        let mut needed = 0_u64;
        for item in items {
            let Ok((storage, path)) = item else {
                // Reported when it is its turn.
                sizes.push(Ok(1));
                continue;
            };
            PhoneFiles::check(*storage, path, *to, into)?;
            if is_move && storage == to {
                sizes.push(Ok(1));
                continue;
            }
            let size = match self.phone.size(*storage, path, &self.stop).await {
                Err(PullError::Stopped) => return Err(ChangeProblem::Stopped),
                size => size.map_err(ChangeProblem::from),
            };
            needed = needed.saturating_add(*size.as_ref().unwrap_or(&0));
            // Empty files are work too.
            sizes.push(size.map(|size| size.max(1)));
        }
        if needed > 0 {
            let storages = self.phone.session().storages().await?;
            let target = storages.iter().find(|storage| storage.id == *to);
            let free = target.ok_or(FileProblem::Gone)?.free;
            if needed > free {
                return Err(ChangeProblem::NoSpace { needed, free });
            }
        }
        let work = sizes.iter().map(|size| size.as_ref().unwrap_or(&1));
        lock(&self.progress).total = work.fold(0, |all, size| all.saturating_add(*size));
        Ok(sizes)
    }

    fn follow(&self, before: u64) -> impl FnMut(Progress) + Send {
        move |now: Progress| lock(&self.progress).done = before.saturating_add(now.bytes)
    }

    /// Returns whether everything of it was copied.
    async fn copy(
        &self,
        (storage, path): &Place,
        (to, into): &Place,
        before: u64,
        report: &mut JobReport,
    ) -> Result<bool, ChangeProblem> {
        let mut follow = self.follow(before);
        let copies = self
            .phone
            .copy((*storage, path), (*to, into), &self.stop, &mut follow)
            .await?;
        Ok(note(&copies, report))
    }

    async fn move_one(
        &self,
        (storage, path): &Place,
        (to, into): &Place,
        before: u64,
        report: &mut JobReport,
    ) -> Result<bool, ChangeProblem> {
        let mut follow = self.follow(before);
        let moved = self
            .phone
            .move_item((*storage, path), (*to, into), &self.stop, &mut follow)
            .await?;
        let Some(copies) = &moved.copies else {
            return Ok(moved.is_complete());
        };
        let is_copied = note(copies, report);
        let files: HashSet<_> = copies
            .files()
            .iter()
            .filter_map(|file| file.folder.child(&file.name).ok())
            .collect();
        let files = moved.kept.iter().filter(|(path, _)| files.contains(path));
        // The folders around a file that stayed are there because of it. They count only if there
        // is no other reason.
        let kept = match files.count() {
            0 if is_copied => moved.kept.len(),
            files => files,
        };
        report.kept = report
            .kept
            .saturating_add(u32::try_from(kept).unwrap_or(u32::MAX));
        Ok(moved.is_complete())
    }

    async fn delete_all(&self, items: &[(Found, ListedFile)]) -> JobReport {
        // How much is in a folder isn't known, so the only one says nothing about its progress.
        if let 2.. = items.len() {
            lock(&self.progress).total = items.len() as u64;
        }
        let mut report = JobReport::default();
        for (number, (place, item)) in items.iter().enumerate() {
            let result = self.delete(place, item).await;
            // It says itself that it was stopped, also in the middle of a folder.
            if result.is_err() && self.stop.is_stopped() {
                report.fail(items.len() - number, ChangeProblem::Stopped);
                break;
            }
            match result {
                Ok(()) => report.finished += 1,
                Err(problem) => report.fail(1, problem),
            }
            lock(&self.progress).done += 1;
        }
        report
    }

    async fn delete(&self, place: &Found, item: &ListedFile) -> Result<(), ChangeProblem> {
        let (storage, path) = place.as_ref().map_err(Clone::clone)?;
        let kind = item
            .size
            .map_or(EntryKind::Folder, |size| EntryKind::File { size });
        let looks = (kind, item.modified.and_then(LocalStorage::date));
        let session = self.phone.session();
        Ok(session
            .delete_listed(*storage, path, looks, &self.stop)
            .await?)
    }
}

/// Notes the files that weren't copied. Returns whether there are none.
fn note(copies: &PullReport, report: &mut JobReport) -> bool {
    report.arrived.extend(copies.arrived().map(str::to_owned));
    let mut is_stopped = false;
    let files = copies.files().iter().filter_map(|file| match &file.result {
        FileResult::NotCopied(error) => Some(error),
        _ => None,
    });
    let folders = copies.incomplete_folders().iter();
    for error in files.chain(folders.map(|folder| &folder.reason)) {
        // Nothing is wrong with those that had no turn, however many they are.
        if matches!(error, PullError::Stopped) {
            is_stopped = true;
        } else {
            report.fail(1, error.clone().into());
        }
    }
    if is_stopped {
        report.fail(1, ChangeProblem::Stopped);
    }
    copies.is_complete()
}

#[cfg(test)]
mod tests;
