// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Deletes originals that were copied, which turns a copy into a move.
//!
//! A file is deleted only with the proof of its copy. The proof can't be saved, so
//! after a restart there is none. Right before deleting, the original must still be
//! what was copied, and the copy must still be there. In any doubt the original stays:
//! two copies are better than none.
//!
//! A folder is deleted only when nothing is left in it. So nothing has to be known
//! about its contents: whatever wasn't moved keeps the folder and those around it.
//!
//! Neither MTP nor macOS can check and delete in one step. What changes in the moment
//! between the two is not noticed. A phone that deletes its own files checks them itself, more
//! exactly and right before, and never deletes a folder that has something in it.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::transport::Proof;
use crate::{
    ChangeError, DevicePath, EntryKind, Error, MacFolder, Session, StorageId, VerifiedCopy,
    VerifiedUpload,
};

/// Why an original stayed although it was copied and was to be moved. The copy is
/// complete in every case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeptReason {
    /// The original isn't what was copied any more: it was changed, replaced or moved,
    /// or the device numbered its files anew.
    Changed,
    /// The original had been changed less than about two seconds before it was copied.
    /// Another change right after that could have gone unnoticed.
    JustChanged,
    /// The copy isn't where it was put any more, or was changed.
    CopyMissing,
    /// The original's place is read-only, or it may not be deleted.
    NotAllowed,
    /// Something is left in the folder, or it couldn't be read completely.
    NotEmpty,
    /// The transfer was interrupted between copying and deleting. The original may be
    /// gone, but nothing deletes it now, because the proof was lost.
    Interrupted,
    /// The queue couldn't be saved, and nothing is deleted without a note.
    NotSaved,
    /// The device or the Mac had a problem before anything was deleted.
    Problem,
    /// No answer came after the device was asked to delete it, so it may be gone.
    Unknown,
}

impl From<Error> for KeptReason {
    fn from(error: Error) -> Self {
        ChangeError::Failed(error).into()
    }
}

impl From<ChangeError> for KeptReason {
    fn from(error: ChangeError) -> Self {
        match error {
            ChangeError::ReadOnly | ChangeError::Unsupported | ChangeError::StorageRoot => {
                Self::NotAllowed
            }
            ChangeError::Failed(Error::NotFound | Error::Changed | Error::NotAFolder)
            | ChangeError::Refused(Error::Changed) => Self::Changed,
            ChangeError::Refused(_) | ChangeError::Failed(Error::NotShared) => Self::NotAllowed,
            ChangeError::Failed(_)
            | ChangeError::Name(_)
            | ChangeError::IntoItself
            | ChangeError::IncompleteFolder => Self::Problem,
            ChangeError::PartlyDeleted(_)
            | ChangeError::Stopped
            | ChangeError::StoppedInside
            | ChangeError::Unknown(_) => Self::Unknown,
        }
    }
}

impl Session {
    /// Deletes a file on the device that was copied to the Mac. `copies` is the folder
    /// that holds the copy.
    pub(crate) async fn delete_original(
        self: &Arc<Self>,
        copy: &VerifiedCopy,
        copies: &MacFolder,
    ) -> Result<(), KeptReason> {
        if copy.proof() == Proof::JustChanged {
            return Err(KeptReason::JustChanged);
        }
        let _changing = self.start_change().await?;
        let storage = copy.storage();
        let (parent, name) = copy.path().split().ok_or(KeptReason::NotAllowed)?;
        self.require(storage, |abilities| abilities.delete).await?;
        let (folder, steps) = self
            .trace(storage, &parent)
            .await
            .map_err(ChangeError::Failed)?;
        self.confirm(&steps).await.map_err(ChangeError::Failed)?;
        match copies.has_copy(copy.copy(), copy.size()) {
            Ok(true) => {}
            Ok(false) => return Err(KeptReason::CopyMissing),
            Err(_) => return Err(KeptReason::Problem),
        }
        // The file is found by the ID that was read, never by its name. This is the last
        // request before the deletion.
        let now = self.connection().child(storage, folder.1, copy.object());
        let now = self.request(now).await.map_err(ChangeError::Failed)?;
        let is_same = now.is_some_and(|now| {
            now.name == name
                && now.kind == EntryKind::File { size: copy.size() }
                && now.modified == copy.modified()
        });
        if !is_same {
            return Err(KeptReason::Changed);
        }
        let delete = self
            .connection()
            .delete_copied(storage, copy.object(), copy.proof());
        Ok(crate::change::outcome(self.request(delete).await)?)
    }

    /// Deletes a file on the Mac that was copied to the device. `from` and `original`
    /// are those of the request and its report.
    pub(crate) async fn delete_mac_original(
        self: &Arc<Self>,
        copy: &VerifiedUpload,
        from: &MacFolder,
        original: &Path,
    ) -> Result<(), KeptReason> {
        if !copy.is_settled() {
            return Err(KeptReason::JustChanged);
        }
        // Nothing else that goes through this session can touch the copy meanwhile.
        let _changing = self.start_change().await?;
        let (parent, name) = copy.path().split().ok_or(KeptReason::CopyMissing)?;
        let there = async {
            let (folder, steps) = self.trace(copy.storage(), &parent).await?;
            self.confirm(&steps).await?;
            self.file(folder, copy.object(), name).await
        };
        match there.await {
            Ok(Some((size, _))) if size == copy.size() => {}
            Ok(_) | Err(Error::NotFound | Error::Changed | Error::NotAFolder) => {
                return Err(KeptReason::CopyMissing);
            }
            Err(_) => return Err(KeptReason::Problem),
        }
        match copy.delete_original(from, original) {
            Ok(true) => Ok(()),
            Ok(false) => Err(KeptReason::Changed),
            Err(_) => Err(KeptReason::NotAllowed),
        }
    }

    /// Deletes a folder on the device if nothing is in it.
    pub(crate) async fn delete_empty_folder(
        self: &Arc<Self>,
        storage: StorageId,
        path: &DevicePath,
    ) -> Result<(), KeptReason> {
        if path.split().is_none() {
            return Err(KeptReason::NotAllowed);
        }
        let _changing = self.start_change().await?;
        self.require(storage, |abilities| abilities.delete).await?;
        let (folder, steps) = self
            .trace(storage, path)
            .await
            .map_err(ChangeError::Failed)?;
        let object = folder.1.ok_or(KeptReason::NotAllowed)?;
        self.confirm(&steps).await.map_err(ChangeError::Failed)?;
        // Read last, because a device deletes a folder with everything in it.
        let names = self.names(folder).await.map_err(ChangeError::Failed)?;
        if !names.is_some_and(|names| names.is_empty()) {
            return Err(KeptReason::NotEmpty);
        }
        let delete = self.connection().delete_empty(storage, object);
        let is_deleted = crate::change::outcome(self.request(delete).await)?;
        is_deleted.then_some(()).ok_or(KeptReason::NotEmpty)
    }
}

/// Deletes a folder on the Mac if nothing is in it but what macOS put there itself.
/// `path` holds the names that lead to it from `from`.
pub(crate) fn delete_empty_mac_folder(from: &MacFolder, path: &Path) -> Result<(), KeptReason> {
    let mut names = Vec::new();
    for name in path {
        names.push(name.to_str().ok_or(KeptReason::Problem)?);
    }
    let (name, parents) = names.split_last().ok_or(KeptReason::NotAllowed)?;
    let mut parent: Option<MacFolder> = None;
    for name in parents {
        let next = parent.as_ref().unwrap_or(from).subfolder(name);
        parent = Some(next.ok().flatten().ok_or(KeptReason::Changed)?);
    }
    match parent.as_ref().unwrap_or(from).delete_empty_folder(name) {
        Ok(true) => Ok(()),
        Ok(false) => Err(KeptReason::NotEmpty),
        Err(_) => Err(KeptReason::NotAllowed),
    }
}
