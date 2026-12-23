// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Creating, renaming, moving and deleting on a device.
//!
//! A mistake here can destroy files, so every change follows the same rules.
//! The device is asked about the item, by its ID, directly before the change.
//! Nothing is overwritten. Looking up may be tried again, but a change is sent
//! once.

use std::sync::Arc;

use crate::name::is_taken;
use crate::session::{Folder, Seen};
use crate::transport::{BoxFuture, ObjectId};
use crate::{DevicePath, Error, NameError, Session, StorageId, check_name};

/// How a device answered a change: done, or not done and why.
///
/// It is wrapped in another `Result` whose error means that no answer came, so
/// nobody knows whether the change was made.
pub(crate) type Answer = Result<(), Error>;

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
/// Except for [`PartlyDeleted`](Self::PartlyDeleted) and
/// [`Unknown`](Self::Unknown), nothing on the device was changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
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
    /// No answer came, usually because the connection was lost. The change may
    /// or may not have been made, or a folder may be partly deleted. Read the
    /// folder again to find out.
    #[error("unknown whether the change was made: {0}")]
    Unknown(Error),
}

/// Turns the device's answer into the result of a change.
fn outcome(answer: Result<Answer, Error>) -> Result<(), ChangeError> {
    match answer {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(ChangeError::Refused(error)),
        Err(error) => Err(ChangeError::Unknown(error)),
    }
}

/// Runs a lookup, and runs it once more if an ID went out of date on the way.
/// Nothing may be changed in it.
///
/// A macro because a function that takes the lookup as a closure gives a future
/// that can't move between threads.
macro_rules! look_up {
    ($session:ident, $lookup:expr) => {{
        let mut result: Result<_, ChangeError> = $lookup.await;
        if matches!(result, Err(ChangeError::Failed(Error::Changed))) {
            $session.forget_all();
            result = $lookup.await;
        }
        if matches!(
            result,
            Err(ChangeError::Failed(Error::NotFound | Error::AccessDenied))
        ) {
            // A phone that was locked in the meantime may answer like this too.
            $session.storages().await?;
        }
        result?
    }};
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
        let _changing = self.changing.lock().await;
        self.require(storage, |abilities| abilities.create_folder)
            .await?;
        check_name(name, [])?;
        let folder = look_up!(self, async {
            let folder = self.find_folder(storage, parent).await?;
            self.require_free(folder, name, None).await?;
            self.require_same(folder, parent).await?;
            Ok(folder)
        });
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
        let _changing = self.changing.lock().await;
        let (parent, old) = path.split().ok_or(ChangeError::StorageRoot)?;
        self.require(storage, |abilities| abilities.rename).await?;
        if name != old {
            check_name(name, [])?;
        }
        let (folder, target) = look_up!(self, async {
            let folder = self.find_folder(storage, &parent).await?;
            if name != old {
                self.require_free(folder, name, Some(old)).await?;
                self.require_same(folder, &parent).await?;
            }
            Ok((folder, self.locate_again(folder, old).await?))
        });
        if name == old {
            return Ok(());
        }
        self.forget(folder, old);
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
        let _changing = self.changing.lock().await;
        let (parent, name) = path.split().ok_or(ChangeError::StorageRoot)?;
        // Names along both paths are looked up exactly, so comparing them is
        // enough to tell whether one folder is inside the other.
        let mut inside = into.components();
        if path.components().all(|part| inside.next() == Some(part)) {
            return Err(ChangeError::IntoItself);
        }
        self.require(storage, |abilities| abilities.move_items)
            .await?;
        let (folder, target, destination) = look_up!(self, async {
            let destination = self.find_folder(storage, into).await?;
            self.require_free(destination, name, None).await?;
            self.require_same(destination, into).await?;
            let folder = self.find_folder(storage, &parent).await?;
            self.locate(folder, name).await?;
            // That may have read a large folder.
            self.require_same(destination, into).await?;
            let target = self.locate(folder, name).await?;
            Ok((folder, target, destination))
        });
        self.forget(folder, name);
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
        let _changing = self.changing.lock().await;
        let (parent, name) = path.split().ok_or(ChangeError::StorageRoot)?;
        self.require(storage, |abilities| abilities.delete).await?;
        let (folder, target) = look_up!(self, async {
            let folder = self.find_folder(storage, &parent).await?;
            Ok((folder, self.locate_again(folder, name).await?))
        });
        let Seen {
            object, is_folder, ..
        } = target;
        self.forget(folder, name);
        match outcome(
            self.request(self.connection().delete(storage, object))
                .await,
        ) {
            // Android answers like this when it could delete only some of a
            // folder, and doesn't say which.
            Err(ChangeError::Refused(error @ Error::Device { .. })) if is_folder => {
                Err(ChangeError::PartlyDeleted(error))
            }
            result => result,
        }
    }

    async fn require(
        &self,
        storage: StorageId,
        is_able: fn(Abilities) -> bool,
    ) -> Result<(), ChangeError> {
        let abilities = self.abilities(storage).await?;
        if abilities.read_only {
            Err(ChangeError::ReadOnly)
        } else if !is_able(abilities) {
            Err(ChangeError::Unsupported)
        } else {
            Ok(())
        }
    }

    /// Finds the item to change. A lookup that had to read the folder took a
    /// while, so the device is then asked about the item once more.
    async fn locate_again(self: &Arc<Self>, folder: Folder, name: &str) -> Result<Seen, Error> {
        self.locate(folder, name).await?;
        self.locate(folder, name).await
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

    /// Reading a large folder takes long enough for its ID to go to another one,
    /// so the path is checked again before the ID is used.
    async fn require_same(
        self: &Arc<Self>,
        folder: Folder,
        path: &DevicePath,
    ) -> Result<(), ChangeError> {
        if self.find_folder(folder.0, path).await? != folder {
            return Err(Error::Changed.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
