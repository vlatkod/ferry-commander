// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Creating, renaming, moving and deleting on a device.
//!
//! A mistake here can destroy files, so every change follows the same rules.
//! The item and the folders along its path are looked up, and the device is then
//! asked about each of them again by its ID. A name that looks taken is refused.
//! Looking up may be tried again, but a change is sent once.
//!
//! MTP can't check and change in one step. The last check and the change are
//! separate requests, and another request on the device, even a long one of a
//! transfer, can come between them. A file added on the phone in that gap can't
//! be detected, and could then be overwritten. Nor can a renumbering in that
//! gap, which could make the change hit the wrong item.

use std::sync::Arc;

use crate::name::is_taken;
use crate::session::{Folder, Seen};
use crate::transport::{BoxFuture, ObjectId, Proof};
use crate::{
    DateTime, DevicePath, Entry, EntryKind, Error, NameError, Session, Stop, StorageId, check_name,
};

/// How a device answered a change: done, or not done and why.
///
/// It is wrapped in another `Result` whose error means that no answer came, so
/// nobody knows whether the change was made.
pub(crate) type Answer = Result<(), Error>;

/// How deleting has ended without an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deleted {
    All,
    /// The person has stopped it.
    Stopped {
        /// Whether something in the folder is deleted.
        is_any_gone: bool,
    },
}

/// The part of a [`Connection`](crate::transport::Connection) that changes
/// things. `None` as a folder is the top of the storage.
pub(crate) trait Modify {
    /// What can be changed on a storage.
    fn abilities(&self, storage: StorageId) -> BoxFuture<'_, Result<Abilities, Error>>;

    fn create_folder<'a>(
        &'a self,
        storage: StorageId,
        folder: Option<ObjectId>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>>;

    fn rename<'a>(
        &'a self,
        storage: StorageId,
        object: ObjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>>;

    /// Moves an object to another folder of the same storage.
    fn move_object(
        &self,
        storage: StorageId,
        object: ObjectId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Answer, Error>>;

    /// Deletes a file, or a folder with everything in it.
    fn delete(&self, storage: StorageId, object: ObjectId) -> BoxFuture<'_, Result<Answer, Error>>;

    /// The same, but a device that deletes one item after the other can be stopped in between.
    /// Over USB, a phone deletes a whole folder in one step.
    fn delete_until(
        &self,
        storage: StorageId,
        object: ObjectId,
        stop: &Stop,
    ) -> BoxFuture<'_, Result<Result<Deleted, Error>, Error>> {
        let _ = stop;
        let deleting = self.delete(storage, object);
        Box::pin(async move { Ok(deleting.await?.map(|()| Deleted::All)) })
    }

    /// Deletes a file that was copied. A device that can check and delete in one step refuses
    /// with [`Error::Changed`] unless it is a file and still what `proof` says.
    fn delete_copied(
        &self,
        storage: StorageId,
        file: ObjectId,
        proof: Proof,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        let _ = proof;
        self.delete(storage, file)
    }

    /// Deletes a folder that was empty a moment ago. A device that can do that in one step
    /// returns `false` if something is in it by now, and leaves it. Others delete that too.
    fn delete_empty(
        &self,
        storage: StorageId,
        folder: ObjectId,
    ) -> BoxFuture<'_, Result<Result<bool, Error>, Error>> {
        let deleted = self.delete(storage, folder);
        Box::pin(async { Ok(deleted.await?.map(|()| true)) })
    }
}

/// What a device lets an app change on one storage, from
/// [`Session::abilities`]. An app can turn actions off before they are tried.
///
/// This is what the device declares. It may still refuse a single change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "independent abilities")]
pub struct Abilities {
    /// Nothing on the storage can be changed. The other fields are then `false`.
    pub read_only: bool,
    /// Folders can be created.
    pub create_folder: bool,
    /// Items can be renamed.
    pub rename: bool,
    /// Items can be moved to another folder.
    pub move_items: bool,
    /// Items can be deleted.
    pub delete: bool,
}

/// Why something on a device wasn't changed, or may not have been.
///
/// Except for [`PartlyDeleted`](Self::PartlyDeleted), [`StoppedInside`](Self::StoppedInside) and
/// [`Unknown`](Self::Unknown), nothing on the device was changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChangeError {
    /// The name can't be used.
    #[error(transparent)]
    Name(#[from] NameError),
    /// The storage is read-only.
    #[error("the storage is read-only")]
    ReadOnly,
    /// The device can't do this.
    #[error("the device doesn't support this")]
    Unsupported,
    /// The top folder of a storage can't be renamed, moved or deleted.
    #[error("a storage can't be changed")]
    StorageRoot,
    /// A folder can't be moved into itself or a folder inside it.
    #[error("a folder can't be moved into itself")]
    IntoItself,
    /// The device couldn't describe every item in the target folder, so the name
    /// might be taken.
    #[error("the target folder can't be read completely")]
    IncompleteFolder,
    /// The change couldn't be prepared, for example because the item is gone.
    #[error(transparent)]
    Failed(#[from] Error),
    /// The device was asked to make the change and said no.
    #[error("the device refused: {0}")]
    Refused(Error),
    /// The device stopped with an error while deleting a folder. Some of what
    /// was in it may be gone.
    #[error("the folder may be partly deleted: {0}")]
    PartlyDeleted(Error),
    /// The person has stopped it before anything was deleted.
    #[error("stopped")]
    Stopped,
    /// The person has stopped deleting in the middle of a folder. Some of what was in it is gone.
    #[error("stopped in the middle of a folder")]
    StoppedInside,
    /// No answer came, usually because the connection was lost. The change may
    /// or may not have been made, or a folder may be partly deleted. Read the
    /// folder again to find out.
    #[error("unknown whether the change was made: {0}")]
    Unknown(Error),
}

/// Turns the device's answer into the result of a change.
pub(crate) fn outcome<T>(answer: Result<Result<T, Error>, Error>) -> Result<T, ChangeError> {
    match answer {
        Ok(Ok(done)) => Ok(done),
        Ok(Err(error)) => Err(ChangeError::Refused(error)),
        Err(error) => Err(ChangeError::Unknown(error)),
    }
}

/// One item along a path, as it was looked up.
pub(crate) struct Step {
    folder: Folder,
    name: String,
    found: Seen,
    /// What it has to be, for an item that somebody saw before.
    expected: Option<Looks>,
}

/// What tells whether a file or folder is still as somebody saw it.
#[derive(Debug, Clone, Copy)]
struct Looks {
    kind: EntryKind,
    modified: Option<DateTime>,
    /// A folder has another date as soon as something in it changes.
    any_date_for_folders: bool,
}

impl Looks {
    fn fits(self, entry: &Entry) -> bool {
        let any_date = self.any_date_for_folders && self.kind == EntryKind::Folder;
        entry.kind == self.kind && (any_date || entry.modified == self.modified)
    }
}

/// Changes to the device. Each method looks its paths up again, and only one of
/// them runs at a time.
///
/// Let a call finish instead of dropping its future. A dropped change may or may
/// not have been made.
impl Session {
    /// Reads what can be changed on a storage.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotFound`] if there is no such storage, or another error
    /// if the device can't be read.
    pub async fn abilities(&self, storage: StorageId) -> Result<Abilities, Error> {
        self.request(self.connection().abilities(storage)).await
    }

    /// Creates a folder in `parent`.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't created, or [`ChangeError::Unknown`].
    pub async fn create_folder(
        self: &Arc<Self>,
        storage: StorageId,
        parent: &DevicePath,
        name: &str,
    ) -> Result<(), ChangeError> {
        let _changing = self.start_change().await?;
        self.require(storage, |abilities| abilities.create_folder)
            .await?;
        check_name(name, [])?;
        let folder = self
            .looked_up(
                self.find_for_create(storage, parent, name),
                self.find_for_create(storage, parent, name),
            )
            .await?;
        let create = self.connection().create_folder(storage, folder.1, name);
        outcome(self.request(create).await)
    }

    /// Renames a file or folder. Giving it the name it has does nothing.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't renamed, or [`ChangeError::Unknown`].
    pub async fn rename(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
        name: &str,
    ) -> Result<(), ChangeError> {
        let _changing = self.start_change().await?;
        let (parent, old) = path.split().ok_or(ChangeError::StorageRoot)?;
        self.require(storage, |abilities| abilities.rename).await?;
        if name != old {
            check_name(name, [])?;
        }
        let target = self
            .looked_up(
                self.find_for_rename(storage, &parent, old, name),
                self.find_for_rename(storage, &parent, old, name),
            )
            .await?;
        if name == old {
            return Ok(());
        }
        let rename = self.connection().rename(storage, target.object, name);
        outcome(self.request(rename).await)
    }

    /// Moves a file or folder into another folder of the same storage, under the
    /// same name.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't moved, or [`ChangeError::Unknown`]. A folder that
    /// already holds an item with this name, such as the one the item is in,
    /// refuses with [`NameError::Taken`].
    pub async fn move_item(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
        into: &DevicePath,
    ) -> Result<(), ChangeError> {
        let _changing = self.start_change().await?;
        let (parent, name) = path.split().ok_or(ChangeError::StorageRoot)?;
        // Names along both paths are looked up exactly, so comparing them is
        // enough to tell whether one folder is inside the other.
        let mut inside = into.components();
        if path.components().all(|part| inside.next() == Some(part)) {
            return Err(ChangeError::IntoItself);
        }
        self.require(storage, |abilities| abilities.move_items)
            .await?;
        let (target, destination) = self
            .looked_up(
                self.find_for_move(storage, &parent, name, into),
                self.find_for_move(storage, &parent, name, into),
            )
            .await?;
        let moving = self
            .connection()
            .move_object(storage, target.object, destination.1);
        outcome(self.request(moving).await)
    }

    /// Deletes a file, or a folder with everything in it. It can't be recovered.
    ///
    /// # Errors
    ///
    /// Returns why it wasn't deleted, [`ChangeError::PartlyDeleted`] or
    /// [`ChangeError::Unknown`].
    pub async fn delete(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
    ) -> Result<(), ChangeError> {
        self.delete_if(storage, path, None, &Stop::new()).await
    }

    /// Like [`delete`](Self::delete), but only if the item still has this kind, size and
    /// date. For an item that a person chose from a list, which can be out of date.
    ///
    /// The date of a folder says little about what is in it. Except over USB, the person can stop
    /// it in the middle of a folder. What is deleted stays deleted.
    ///
    /// # Errors
    ///
    /// The same, [`ChangeError::Stopped`], [`ChangeError::StoppedInside`], and
    /// [`Error::Changed`] if the item is another one by now.
    pub async fn delete_seen(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
        (kind, modified): (EntryKind, Option<DateTime>),
        stop: &Stop,
    ) -> Result<(), ChangeError> {
        let looks = Looks {
            kind,
            modified,
            any_date_for_folders: false,
        };
        self.delete_if(storage, path, Some(looks), stop).await
    }

    /// Like [`delete_seen`](Self::delete_seen), but a folder can have another date by now.
    ///
    /// # Errors
    ///
    /// The same.
    pub async fn delete_listed(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
        (kind, modified): (EntryKind, Option<DateTime>),
        stop: &Stop,
    ) -> Result<(), ChangeError> {
        let looks = Looks {
            kind,
            modified,
            any_date_for_folders: true,
        };
        self.delete_if(storage, path, Some(looks), stop).await
    }

    async fn delete_if(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
        expected: Option<Looks>,
        stop: &Stop,
    ) -> Result<(), ChangeError> {
        let _changing = self.start_change().await?;
        let (parent, name) = path.split().ok_or(ChangeError::StorageRoot)?;
        self.require(storage, |abilities| abilities.delete).await?;
        let Seen {
            object, is_folder, ..
        } = self
            .looked_up(
                self.find_for_delete(storage, &parent, name, expected),
                self.find_for_delete(storage, &parent, name, expected),
            )
            .await?;
        // Getting here can take a while, for example in a large folder.
        if stop.is_stopped() {
            return Err(ChangeError::Stopped);
        }
        match outcome(
            self.request(self.connection().delete_until(storage, object, stop))
                .await,
        ) {
            // Android answers like this when it could delete only some of a
            // folder, and doesn't say which.
            Err(ChangeError::Refused(error @ Error::Device { .. })) if is_folder => {
                Err(ChangeError::PartlyDeleted(error))
            }
            Err(error) => Err(error),
            Ok(Deleted::All) => Ok(()),
            Ok(Deleted::Stopped { is_any_gone: true }) => Err(ChangeError::StoppedInside),
            Ok(Deleted::Stopped { is_any_gone: false }) => Err(ChangeError::Stopped),
        }
    }

    pub(crate) async fn require(
        &self,
        storage: StorageId,
        is_able: fn(Abilities) -> bool,
    ) -> Result<(), ChangeError> {
        let abilities = self.abilities(storage).await?;
        if abilities.read_only {
            if self.shares_less(storage).await? {
                return Err(Error::NotShared.into());
            }
            Err(ChangeError::ReadOnly)
        } else if !is_able(abilities) {
            Err(ChangeError::Unsupported)
        } else {
            Ok(())
        }
    }

    /// Runs a lookup, and if an ID went out of date on the way, runs it once
    /// more. Nothing may be changed in a lookup. It is passed twice because a
    /// future can't be run again, and an unused one does nothing.
    pub(crate) async fn looked_up<T>(
        &self,
        first: impl Future<Output = Result<T, ChangeError>>,
        again: impl Future<Output = Result<T, ChangeError>>,
    ) -> Result<T, ChangeError> {
        let mut result = first.await;
        if matches!(result, Err(ChangeError::Failed(Error::Changed))) {
            self.forget_all();
            result = again.await;
        }
        if matches!(
            result,
            Err(ChangeError::Failed(
                Error::NotFound | Error::AccessDenied | Error::NotShared
            ))
        ) {
            // A phone that was locked in the meantime may answer like this too.
            self.storages().await?;
        }
        result
    }

    /// The folder to create `name` in.
    async fn find_for_create(
        self: &Arc<Self>,
        storage: StorageId,
        parent: &DevicePath,
        name: &str,
    ) -> Result<Folder, ChangeError> {
        let (folder, path) = self.trace(storage, parent).await?;
        self.require_free(folder, name, None).await?;
        self.confirm(&path).await?;
        Ok(folder)
    }

    /// The item to rename from `old` to `name`.
    async fn find_for_rename(
        self: &Arc<Self>,
        storage: StorageId,
        parent: &DevicePath,
        old: &str,
        name: &str,
    ) -> Result<Seen, ChangeError> {
        let (folder, mut path) = self.trace(storage, parent).await?;
        if name != old {
            self.require_free(folder, name, Some(old)).await?;
        }
        let target = self.step(folder, old).await?;
        let found = target.found;
        path.push(target);
        self.confirm(&path).await?;
        Ok(found)
    }

    /// The item to move, and the folder to move it into.
    async fn find_for_move(
        self: &Arc<Self>,
        storage: StorageId,
        parent: &DevicePath,
        name: &str,
        into: &DevicePath,
    ) -> Result<(Seen, Folder), ChangeError> {
        // The item first, so that reading its folder doesn't widen the gap
        // after the name was found free.
        let (folder, mut source) = self.trace(storage, parent).await?;
        let target = self.step(folder, name).await?;
        let found = target.found;
        source.push(target);
        let (destination, path) = self.trace(storage, into).await?;
        self.require_free(destination, name, None).await?;
        self.confirm(&path).await?;
        self.confirm(&source).await?;
        Ok((found, destination))
    }

    /// The item to delete.
    async fn find_for_delete(
        self: &Arc<Self>,
        storage: StorageId,
        parent: &DevicePath,
        name: &str,
        expected: Option<Looks>,
    ) -> Result<Seen, ChangeError> {
        let (folder, mut path) = self.trace(storage, parent).await?;
        let mut target = self.step(folder, name).await?;
        target.expected = expected;
        let found = target.found;
        path.push(target);
        self.confirm(&path).await?;
        Ok(found)
    }

    async fn step(self: &Arc<Self>, folder: Folder, name: &str) -> Result<Step, Error> {
        Ok(Step {
            folder,
            name: name.into(),
            found: self.locate(folder, name).await?,
            expected: None,
        })
    }

    /// Finds the folder at a path, and the steps that led there.
    pub(crate) async fn trace(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
    ) -> Result<(Folder, Vec<Step>), Error> {
        let mut folder = (storage, None);
        let mut steps = Vec::new();
        for name in path.components() {
            let step = self.step(folder, name).await?;
            if !step.found.is_folder {
                return Err(Error::NotAFolder);
            }
            folder.1 = Some(step.found.object);
            steps.push(step);
        }
        Ok((folder, steps))
    }

    /// Asks the device by ID whether each step is still where it was, under the
    /// same name, and still a file or a folder as before. It never reads a folder: a lookup may have taken IDs from a
    /// listing of a folder whose own ID had gone to another folder meanwhile.
    pub(crate) async fn confirm(&self, steps: &[Step]) -> Result<(), Error> {
        for step in steps {
            let (storage, parent) = step.folder;
            let child = self.connection().child(storage, parent, step.found.object);
            match self.request(child).await? {
                Some(entry)
                    if entry.name == step.name
                        && (entry.kind == EntryKind::Folder) == step.found.is_folder
                        && step.expected.is_none_or(|expected| expected.fits(&entry)) => {}
                _ => return Err(Error::Changed),
            }
        }
        Ok(())
    }

    /// Makes sure that a folder has no item that the device could take for
    /// `name`, apart from the item called `except`.
    async fn require_free(
        self: &Arc<Self>,
        folder: Folder,
        name: &str,
        except: Option<&str>,
    ) -> Result<(), ChangeError> {
        let names = self
            .names(folder)
            .await?
            .ok_or(ChangeError::IncompleteFolder)?;
        let others = names.keys().map(String::as_str);
        if is_taken(name, others.filter(|&other| Some(other) != except)) {
            return Err(NameError::Taken.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
