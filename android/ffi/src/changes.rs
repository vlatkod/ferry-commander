// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Changes to the files of the phone. The core does the work, one item after the other.

use std::sync::Mutex;

use ferry_core::{
    ChangeError, DevicePath, Error, FileResult, PhoneCopyError, PhoneFiles, Progress, PullError,
    PullReport, Stop, StorageId,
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
    /// Deletes them for good.
    Delete,
}

/// How far a job is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct JobProgress {
    /// How much is done. These are bytes for copies, and items otherwise.
    pub done: u64,
    /// How much there is. Nothing as long as that isn't known.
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
        let find = |place: &FilePlace| self.find(place);
        let items = items.iter().map(find).collect();
        let (work, into) = match task {
            FileTask::Copy { into } => (Work::Copy, Some(into)),
            FileTask::Move { into } => (Work::Move, Some(into)),
            FileTask::Delete => (Work::Delete, None),
        };
        FileJob {
            // Its session forgets everything with the job.
            phone: self.aside(),
            work,
            items,
            into: into.map(|into| self.find(&into)),
            stop: Stop::new(),
            progress: Mutex::default(),
        }
    }
}

impl Files {
    fn find(&self, place: &FilePlace) -> Result<(StorageId, DevicePath), FileProblem> {
        Ok((self.storage(place.storage)?, DevicePath::new(&place.path)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Copy,
    Move,
    Delete,
}

type Found = Result<(StorageId, DevicePath), FileProblem>;

/// Copies, moves or deletes several items, one after the other. A problem with one doesn't stop
/// the others.
///
/// If the app is ended in the middle, no original is lost, and what was being copied has no name
/// that looks complete.
#[derive(uniffi::Object)]
pub struct FileJob {
    phone: PhoneFiles,
    work: Work,
    items: Vec<Found>,
    into: Option<Found>,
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
        let items: Vec<_> = self.items.iter().cloned().collect::<Result<_, _>>()?;
        let into = self.into.clone().transpose()?;
        let sizes = self.sizes(&items, into.as_ref()).await?;
        let mut report = JobReport::default();
        let mut before = 0;
        for (number, item) in items.iter().enumerate() {
            if self.stop.is_stopped() {
                report.fail(items.len() - number, ChangeProblem::Stopped);
                break;
            }
            let result = match (self.work, &into) {
                (Work::Copy, Some(into)) => self.copy(item, into, before, &mut report).await,
                (Work::Move, Some(into)) => self.move_one(item, into, before, &mut report).await,
                _ => self.delete(item).await.map(|()| true),
            };
            match result {
                Ok(true) => report.finished += 1,
                Ok(false) => {}
                Err(problem) => report.fail(1, problem),
            }
            before += sizes.get(number).copied().unwrap_or(1);
            lock(&self.progress).done = before;
        }
        Ok(report)
    }

    /// Checks everything that can be checked before, and returns how much work each item is.
    async fn sizes(
        &self,
        items: &[(StorageId, DevicePath)],
        into: Option<&(StorageId, DevicePath)>,
    ) -> Result<Vec<u64>, ChangeProblem> {
        let mut sizes = Vec::new();
        let mut needed = 0_u64;
        for (storage, path) in items {
            let Some((to, into)) = into else {
                sizes.push(1);
                continue;
            };
            PhoneFiles::check(*storage, path, *to, into)?;
            if self.work == Work::Move && storage == to {
                sizes.push(1);
                continue;
            }
            let size = self.phone.size(*storage, path, &self.stop).await?;
            needed = needed.saturating_add(size);
            // Empty files are work too.
            sizes.push(size.max(1));
        }
        if let Some((to, _)) = into.filter(|_| needed > 0) {
            let storages = self.phone.session().storages().await?;
            let target = storages.iter().find(|storage| storage.id == *to);
            let free = target.ok_or(FileProblem::Gone)?.free;
            if needed > free {
                return Err(ChangeProblem::NoSpace { needed, free });
            }
        }
        lock(&self.progress).total = sizes.iter().fold(0, |all, size| all.saturating_add(*size));
        Ok(sizes)
    }

    fn follow(&self, before: u64) -> impl FnMut(Progress) + Send {
        move |now: Progress| lock(&self.progress).done = before.saturating_add(now.bytes)
    }

    /// Returns whether everything of it was copied.
    async fn copy(
        &self,
        (storage, path): &(StorageId, DevicePath),
        (to, into): &(StorageId, DevicePath),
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
        (storage, path): &(StorageId, DevicePath),
        (to, into): &(StorageId, DevicePath),
        before: u64,
        report: &mut JobReport,
    ) -> Result<bool, ChangeProblem> {
        let mut follow = self.follow(before);
        let moved = self
            .phone
            .move_item((*storage, path), (*to, into), &self.stop, &mut follow)
            .await?;
        let kept = u32::try_from(moved.kept.len()).unwrap_or(u32::MAX);
        let is_copied = moved
            .copies
            .as_ref()
            .is_none_or(|copies| note(copies, report));
        // If files are missing, the folders around them stay on purpose.
        if is_copied {
            report.kept = report.kept.saturating_add(kept);
        }
        Ok(is_copied && kept == 0)
    }

    async fn delete(&self, (storage, path): &(StorageId, DevicePath)) -> Result<(), ChangeProblem> {
        Ok(self.phone.session().delete(*storage, path).await?)
    }
}

/// Notes the files that weren't copied. Returns whether there are none.
fn note(copies: &PullReport, report: &mut JobReport) -> bool {
    report.arrived.extend(copies.arrived().map(str::to_owned));
    for file in copies.files() {
        if let FileResult::NotCopied(error) = &file.result {
            report.fail(1, error.clone().into());
        }
    }
    for folder in copies.incomplete_folders() {
        report.fail(1, folder.reason.clone().into());
    }
    copies.is_complete()
}

#[cfg(test)]
mod tests;
