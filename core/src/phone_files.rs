// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copies and moves files on the phone that this program runs on.
//!
//! The copies are the same as from a phone to a Mac: a temporary name first, then a check,
//! then the final name. Here, nothing is ever replaced, and a name that is taken gets a
//! number.

use std::sync::Arc;

use crate::follow::{Alone, Follow, Mark, Temporary, Version};
use crate::guard::{Guard, Ledger};
use crate::local::{Local, LocalStorage, MAX_NAME};
use crate::mac_folder::{MacFolder, numbered};
use crate::name::is_taken;
use crate::session::Folder;
use crate::transport::BoxFuture;
use crate::{
    ChangeError, DeviceId, DevicePath, Error, FileResult, KeptReason, OnConflict, Progress,
    PullError, PullReport, PullRequest, PulledFile, Session, Stop, StorageId,
};

/// The files of the phone that this program runs on.
///
/// [`session`](Self::session) lists, reads, renames, creates and deletes them, just like those
/// of a phone that is connected to a Mac. This adds copying and moving within the phone.
///
/// Create a new one when a card is put in or taken out. Until then, a card that was taken out
/// is missing in [`Session::storages`], and copies on it end with an error.
///
/// Requests block the thread until the storage has answered, so never make them on the thread
/// that draws the screen.
pub struct PhoneFiles {
    local: Local,
    session: Arc<Session>,
}

/// Why something wasn't copied or moved on the phone.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PhoneCopyError {
    /// A folder can't go into itself or a folder inside it.
    #[error("a folder can't go into itself")]
    IntoItself,
    /// It couldn't be copied. Nothing was changed.
    #[error(transparent)]
    Copy(#[from] PullError),
    /// It couldn't be moved to another folder of the same storage.
    #[error(transparent)]
    Move(#[from] ChangeError),
}

impl From<Error> for PhoneCopyError {
    fn from(error: Error) -> Self {
        Self::Copy(error.into())
    }
}

/// What became of files that were moved.
#[derive(Debug, Default)]
#[must_use = "it says which files are still at their old place"]
pub struct MoveReport {
    /// The copies, if it went to another storage. Within one storage nothing is copied.
    pub copies: Option<PullReport>,
    /// Files that were copied and folders whose original stayed, and why.
    pub kept: Vec<(DevicePath, KeptReason)>,
}

impl MoveReport {
    /// Whether everything is at its new place, and only there.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.kept.is_empty() && self.copies.as_ref().is_none_or(PullReport::is_complete)
    }
}

impl PhoneFiles {
    /// The files on these storages. One that isn't there is left out.
    #[must_use]
    pub fn new(storages: Vec<LocalStorage>) -> Self {
        let local = Local::new(storages);
        let device = DeviceId::new("this-phone".into());
        let session = Session::new(device, None, Box::new(local.clone()));
        Self {
            local,
            session: Arc::new(session),
        }
    }

    /// To list, read and change the files.
    #[must_use]
    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    /// Copies a file, or a folder with everything in it, into the folder `into`. One failed
    /// file doesn't stop the others, so look at the report.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was copied, for example because there isn't enough space.
    pub async fn copy(
        &self,
        (storage, path): (StorageId, &DevicePath),
        (to, into): (StorageId, &DevicePath),
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<PullReport, PhoneCopyError> {
        Self::check(storage, path, to, into)?;
        self.copy_with((storage, path), (to, into), stop, progress, &mut Alone)
            .await
    }

    /// Moves a file, or a folder with everything in it, into the folder `into`. On the same
    /// storage, that takes a moment. To another one, each original is deleted once its copy is
    /// complete and checked, and a folder once nothing is left in it.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was moved.
    pub async fn move_item(
        &self,
        (storage, path): (StorageId, &DevicePath),
        (to, into): (StorageId, &DevicePath),
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<MoveReport, PhoneCopyError> {
        Self::check(storage, path, to, into)?;
        if storage == to {
            self.move_within(storage, path, into).await?;
            return Ok(MoveReport::default());
        }
        let mut mover = Mover {
            session: &self.session,
            kept: Vec::new(),
        };
        let folders = self.folders(storage, path, stop).await?;
        let copies = self
            .copy_with((storage, path), (to, into), stop, progress, &mut mover)
            .await?;
        let mut kept = mover.kept;
        for folder in folders.iter().rev() {
            // An empty one could be missing at the new place.
            let is_incomplete = copies.incomplete_folders().iter().any(|incomplete| {
                let mut inside = incomplete.folder.components();
                folder.components().all(|part| inside.next() == Some(part))
            });
            let deleted = if is_incomplete {
                Err(KeptReason::NotEmpty)
            } else if stop.check().is_err() {
                Err(KeptReason::Interrupted)
            } else {
                // It says itself what is left in it.
                self.session.delete_empty_folder(storage, folder).await
            };
            if let Err(reason) = deleted {
                kept.push((folder.clone(), reason));
            }
        }
        Ok(MoveReport {
            copies: Some(copies),
            kept,
        })
    }

    /// The bytes of a file, or of all files in a folder. Items that can't be read are left out.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such item, or it was stopped.
    pub async fn size(
        &self,
        storage: StorageId,
        path: &DevicePath,
        stop: &Stop,
    ) -> Result<u64, PullError> {
        let plan = self.session.plan_pull(storage, path, stop).await?;
        Ok(plan.total().1)
    }

    /// Checks whether something can go into a folder, as far as the paths tell.
    /// [`copy`](Self::copy) and [`move_item`](Self::move_item) do this themselves.
    ///
    /// # Errors
    ///
    /// Returns an error if it is a whole storage, or the folder is in it.
    pub fn check(
        storage: StorageId,
        path: &DevicePath,
        to: StorageId,
        into: &DevicePath,
    ) -> Result<(), PhoneCopyError> {
        let mut inside = into.components();
        let is_inside = path.components().all(|part| inside.next() == Some(part));
        if path.split().is_none() {
            return Err(ChangeError::StorageRoot.into());
        }
        if storage == to && is_inside {
            return Err(PhoneCopyError::IntoItself);
        }
        Ok(())
    }

    /// The folder at a path. The names along it are exactly those of the storage.
    async fn find_folder(&self, storage: StorageId, path: &DevicePath) -> Result<Folder, Error> {
        let (folder, steps) = self.session.trace(storage, path).await?;
        self.session.confirm(&steps).await?;
        Ok(folder)
    }

    /// The folders that are to be moved, each after the one it is in.
    async fn folders(
        &self,
        storage: StorageId,
        path: &DevicePath,
        stop: &Stop,
    ) -> Result<Vec<DevicePath>, PhoneCopyError> {
        Ok(self.session.plan_pull(storage, path, stop).await?.paths())
    }

    async fn copy_with(
        &self,
        (storage, path): (StorageId, &DevicePath),
        (to, into): (StorageId, &DevicePath),
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
        follow: &mut dyn Follow<PulledFile>,
    ) -> Result<PullReport, PhoneCopyError> {
        let _busy = self.session.busy();
        let mut plan = self.session.plan_pull(storage, path, stop).await?;
        let target = self.find_folder(to, into).await?;
        let target = self.local.folder(target.0, target.1)?;
        // Files get their number when they are complete. A folder needs it now, or its files
        // would go into the one that is there.
        if let Some(name) = plan.top_folder() {
            let name = free_name(name, |name| target.has(name))?;
            plan.rename_top_folder(&name);
        }
        let request = PullRequest {
            storage,
            path,
            into: &target,
            on_conflict: OnConflict::KeepBoth,
        };
        let ledger = Ledger::default();
        let guard = Guard::alone(&ledger);
        let report = self
            .session
            .pull_planned(request, plan, stop, progress, &guard, follow)
            .await?;
        Ok(report)
    }

    /// Moves something within a storage. If its name is taken there, it first gets a number,
    /// in its old folder.
    async fn move_within(
        &self,
        storage: StorageId,
        path: &DevicePath,
        into: &DevicePath,
    ) -> Result<(), PhoneCopyError> {
        let session = &self.session;
        let (parent, name) = path.split().ok_or(ChangeError::StorageRoot)?;
        if parent == *into {
            return Ok(());
        }
        let folders = [
            self.find_folder(storage, &parent).await?,
            self.find_folder(storage, into).await?,
        ];
        let [from, target] = folders;
        // Moving refuses even a name that only looks the same.
        let names = session.names(target).await?;
        let names = names.ok_or(ChangeError::IncompleteFolder)?;
        let is_taken = |new: &str| is_taken(new, names.keys().map(String::as_str));
        let target = self.local.folder(target.0, target.1)?;
        if !is_taken(name) && !target.has(name)? {
            return Ok(session.move_item(storage, path, into).await?);
        }
        let from = self.local.folder(from.0, from.1)?;
        let new = free_name(name, |new| {
            Ok(is_taken(new) || target.has(new)? || new != name && from.has(new)?)
        })?;
        session.rename(storage, path, &new).await?;
        let renamed = parent.child(&new)?;
        let moved = session.move_item(storage, &renamed, into).await;
        if moved.is_err() {
            // It stays, so it should be called what it was.
            let _ = session.rename(storage, &renamed, name).await;
        }
        Ok(moved?)
    }
}

/// The name itself, or the first one with a number that isn't taken.
fn free_name(
    name: &str,
    is_taken: impl Fn(&str) -> Result<bool, PullError>,
) -> Result<String, PullError> {
    let mut new = name.to_owned();
    for number in 2..10_000 {
        if !is_taken(&new)? {
            return Ok(new);
        }
        new = numbered(name, number, MAX_NAME);
    }
    Err(PullError::NameTaken)
}

/// Deletes each original as soon as its copy is complete.
struct Mover<'a> {
    session: &'a Arc<Session>,
    kept: Vec<(DevicePath, KeptReason)>,
}

impl Follow<PulledFile> for Mover<'_> {
    fn is_done(&self, _: &Version) -> bool {
        false
    }

    fn begin(&mut self, _: Version, _: Temporary) -> bool {
        true
    }

    fn mark(&mut self, _: &str, _: Mark) {}

    fn end<'a>(
        &'a mut self,
        file: &'a PulledFile,
        copies: Option<&'a MacFolder>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let (FileResult::Complete(copy), Some(copies)) = (&file.result, copies) else {
                return;
            };
            if let Err(reason) = self.session.delete_original(copy, copies).await {
                self.kept.push((copy.path().clone(), reason));
            }
        })
    }
}

#[cfg(test)]
mod tests;
