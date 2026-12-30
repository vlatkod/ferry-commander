// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What Swift gets to see of transfers. Names and paths in here are untrusted, and
//! printing them shows them, so don't log any of these types.

use std::path::Path;
use std::sync::Arc;

use ferry_core::{NewOperation, OnConflict, QueueLeftover, Route, TransferOutcome};

use crate::error::{Detail, detail};
use crate::queue::TransferQuestion;
use crate::requests::Lost;
use crate::types::{DeviceDate, DeviceId, DevicePath, EntryKind, StorageId};

/// Files and folders that are copied or moved together, from or to one storage.
#[derive(Debug, Clone, uniffi::Record)]
pub struct NewTransfers {
    /// The device.
    pub device: Arc<DeviceId>,
    /// One of its storages. The device has to be ready.
    pub storage: Arc<StorageId>,
    /// Delete each original once its copy is checked.
    pub moves: bool,
    /// Each becomes a transfer.
    pub items: Vec<NewTransfer>,
    /// What to do about names that are taken, or `None` to ask.
    #[uniffi(default = None)]
    pub on_conflict: Option<Answer>,
}

/// What to copy, and where to.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum NewTransfer {
    /// From the device.
    ToMac {
        /// The file or folder on the device.
        original: Arc<DevicePath>,
        /// As in its `FolderEntry`.
        kind: EntryKind,
        /// As in its `FolderEntry`. If it has changed, that is noticed.
        modified: Option<DeviceDate>,
        /// The complete path of the folder that will contain the copy.
        folder: String,
    },
    /// To the device.
    ToDevice {
        /// The complete path of the file or folder on the Mac.
        original: String,
        /// The folder on the device that will contain the copy.
        folder: Arc<DevicePath>,
    },
}

impl NewTransfers {
    /// Adds what the core wants to know about the device to recognise it later.
    pub(crate) fn on(
        self,
        devices: Option<&ferry_core::DeviceSnapshot>,
    ) -> Result<NewOperation, QueueAddError> {
        let devices = devices.map_or(&[][..], |snapshot| &snapshot.devices);
        let device = devices.iter().find(|d| d.device.id == self.device.0);
        let device = &device.ok_or(QueueAddError::NotConnected)?.device;
        let ferry_core::DeviceStatus::Ready { storages } = &device.status else {
            return Err(QueueAddError::NotConnected);
        };
        let storage = storages.iter().find(|s| s.id == self.storage.0);
        Ok(NewOperation {
            device: self.device.0.clone(),
            device_name: device.name.clone(),
            storage: storage.ok_or(QueueAddError::NotConnected)?.clone(),
            moves: self.moves,
            on_conflict: self.on_conflict.map(Into::into),
            items: self.items.into_iter().map(Into::into).collect(),
        })
    }
}

impl From<NewTransfer> for Route {
    fn from(new: NewTransfer) -> Self {
        match new {
            NewTransfer::ToMac {
                original,
                kind,
                modified,
                folder,
            } => Self::ToMac {
                original: original.0.clone(),
                kind: kind.into(),
                modified: modified.map(Into::into),
                into: folder.into(),
            },
            NewTransfer::ToDevice { original, folder } => Self::ToDevice {
                original: original.into(),
                into: folder.0.clone(),
            },
        }
    }
}

/// What is new in the queue.
#[derive(Debug, Clone, uniffi::Record)]
pub struct QueueChange {
    /// Transfers that are new or have changed, in the order in which they were added. New
    /// ones come after all others.
    pub transfers: Vec<Transfer>,
    /// The numbers of transfers that are gone.
    pub removed: Vec<u64>,
    /// The queue can't be saved right now, for example because the disk is full.
    pub is_unsaved: bool,
}

/// One file or folder that is copied or moved.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Eq)]
pub struct Transfer {
    /// Goes up from one transfer to the next. Good until the app quits.
    pub id: u64,
    /// The same for all that were added together.
    pub operation: u64,
    /// The device it comes from or goes to.
    pub device: Arc<DeviceId>,
    /// The name that the device had, for when it isn't connected.
    pub device_name: Option<String>,
    /// The name of the original.
    pub name: String,
    /// It goes to the device, not to the Mac.
    pub is_to_device: bool,
    /// The folder on the device: that of the original or of the copy.
    pub device_folder: Arc<DevicePath>,
    /// The folder on the Mac: that of the original or of the copy.
    pub mac_folder: String,
    /// The originals are deleted after copying.
    pub moves: bool,
    /// What it is doing.
    pub state: TransferState,
    /// What the user has to answer in the states `Asking` and `EarlierCopyMissing`.
    pub question: Option<Arc<TransferQuestion>>,
    /// It was paused or canceled, and the device still has to finish something.
    pub is_stopping: bool,
    /// Bytes that are done.
    pub bytes: u64,
    /// Bytes of all files. 0 as long as a folder hasn't been read.
    pub total_bytes: u64,
    /// Files that are done, whatever became of them.
    pub files: u64,
    /// All files. 0 as long as a folder hasn't been read.
    pub total_files: u64,
    /// Bytes per second, once it is known.
    pub speed: Option<u64>,
    /// How many seconds it will probably take.
    pub seconds_left: Option<u64>,
    /// Files that were copied and checked.
    pub copied: u64,
    /// Files that were left out because their names were taken.
    pub skipped: u64,
    /// Files and folders that weren't copied, or not completely.
    pub failed: u64,
    /// Links and other things that are never copied.
    pub left_out: u64,
    /// Folders on the phone from which something is missing, because the person doesn't share it.
    pub not_shared: u64,
    /// Originals that stayed although they were to be moved.
    pub kept: u64,
    /// Files whose names are taken, while there is a question. The answer is for all.
    pub conflicts: u64,
    /// The path of the first one, from the folder that holds the original.
    pub first_conflict: Option<String>,
    /// Files that were left besides the finished copies.
    pub leftovers: u64,
    /// Why nothing was copied, if that has one reason.
    pub error: Option<TransferError>,
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn last_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| text(path), |name| name.to_string_lossy().into_owned())
}

impl Transfer {
    pub(crate) fn new(
        id: u64,
        operation: u64,
        question: Option<Arc<TransferQuestion>>,
        transfer: &ferry_core::Transfer,
    ) -> Self {
        let (name, is_to_device, device_folder, mac_folder) = match &*transfer.route {
            Route::ToMac { original, into, .. } => {
                let (folder, name) = parent(original);
                (name, false, folder, text(into))
            }
            Route::ToDevice { original, into } => {
                let folder = original.parent().map_or_default(text);
                (last_name(original), true, into.clone(), folder)
            }
        };
        let outcome = &transfer.outcome;
        let first_conflict = outcome.first_conflict.as_ref();
        Self {
            id,
            operation,
            device: Arc::new(DeviceId(transfer.device.clone())),
            device_name: transfer.device_name.clone(),
            name,
            is_to_device,
            device_folder: Arc::new(DevicePath(device_folder)),
            mac_folder,
            moves: transfer.moves,
            state: transfer.state.into(),
            question,
            is_stopping: transfer.is_stopping,
            bytes: transfer.bytes,
            total_bytes: transfer.total_bytes,
            files: transfer.files as u64,
            total_files: transfer.total_files as u64,
            speed: transfer.speed,
            seconds_left: transfer.time_left.map(|left| left.as_secs()),
            copied: outcome.copied as u64,
            skipped: outcome.skipped as u64,
            failed: outcome.failed as u64,
            left_out: outcome.left_out as u64,
            not_shared: outcome.not_shared as u64,
            kept: outcome.kept as u64,
            conflicts: outcome.conflicts as u64,
            first_conflict: first_conflict.map(|path| inside(&transfer.route, path)),
            leftovers: outcome.leftovers.len() as u64,
            error: outcome.error.clone().map(Into::into),
        }
    }
}

fn parent(path: &ferry_core::DevicePath) -> (ferry_core::DevicePath, String) {
    let names: Vec<_> = path.components().collect();
    let Some((name, folders)) = names.split_last() else {
        return (path.clone(), path.to_string());
    };
    let folder = ferry_core::DevicePath::new(&format!("/{}", folders.join("/")));
    (folder.unwrap_or_else(|_| path.clone()), (*name).to_owned())
}

/// The path of a file, seen from the folder that holds the original of its transfer. That
/// is how the core names files on the Mac. Those on a device have complete paths.
fn inside(route: &Route, path: &str) -> String {
    let Route::ToMac { original, .. } = route else {
        return path.to_owned();
    };
    let folder = parent(original).0.to_string();
    let folder = folder.trim_end_matches('/');
    let rest = path.strip_prefix(folder);
    rest.and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
        .to_owned()
}

/// What a transfer is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum TransferState {
    /// Waiting for its turn.
    Queued,
    /// Names are taken, and the user has to say what to do.
    Asking,
    /// The user has said "Replace", but the file in the way could be one that Freight Commander has
    /// copied before, and the drive or folder with that copy isn't there. "Replace" does
    /// nothing here. `retry` helps once it is back.
    EarlierCopyMissing,
    /// Bytes are moving.
    Running,
    /// All bytes are there. The copy is checked and gets its name.
    Verifying,
    /// Stopped by the user.
    Paused,
    /// The device isn't there or can't be used. Continues by itself.
    Interrupted,
    /// The device is locked. Continues by itself.
    Locked,
    /// The person shares less than this needs. Continues by itself once they share more.
    NotShared,
    /// Something wasn't copied. `retry` tries only that again.
    Failed,
    /// Ended by the user.
    Canceled,
    /// Everything was copied or skipped.
    Done,
}

impl From<ferry_core::TransferState> for TransferState {
    fn from(state: ferry_core::TransferState) -> Self {
        use ferry_core::TransferState as State;

        match state {
            State::Queued => Self::Queued,
            State::Asking => Self::Asking,
            State::EarlierCopyMissing => Self::EarlierCopyMissing,
            State::Running => Self::Running,
            State::Verifying => Self::Verifying,
            State::Paused => Self::Paused,
            State::Interrupted => Self::Interrupted,
            State::Locked => Self::Locked,
            State::NotShared => Self::NotShared,
            State::Failed => Self::Failed,
            State::Canceled => Self::Canceled,
            State::Done => Self::Done,
        }
    }
}

/// What to do about files whose names are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Answer {
    /// Replaces the files that the question was about. The old ones are gone then.
    Replace,
    /// Leaves out those files.
    Skip,
    /// Gives the copies other names.
    KeepBoth,
}

impl From<Answer> for OnConflict {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Replace => Self::Replace,
            Answer::Skip => Self::Skip,
            Answer::KeepBoth => Self::KeepBoth,
        }
    }
}

/// What has become of the files of a transfer. Each list has the first hundred.
#[derive(Debug, Clone, uniffi::Record)]
pub struct TransferDetails {
    /// What wasn't copied.
    pub failures: Vec<FailedItem>,
    /// Originals that were copied and stayed.
    pub kept: Vec<KeptOriginal>,
    /// Files that were left besides the finished copies.
    pub leftovers: Vec<LeftoverFile>,
}

/// Something that wasn't copied.
#[derive(Debug, Clone, uniffi::Record)]
pub struct FailedItem {
    /// On the device, or on the Mac seen from the folder that holds the original.
    pub path: String,
    /// What went wrong.
    pub error: TransferError,
}

/// An original that was to be moved, but only copied.
#[derive(Debug, Clone, uniffi::Record)]
pub struct KeptOriginal {
    /// Like that of a `FailedItem`.
    pub path: String,
    /// Why it is still there.
    pub reason: KeptReason,
}

/// A file that a copy has left. Freight Commander doesn't delete it, because it could be needed.
#[derive(Debug, Clone, uniffi::Record)]
pub struct LeftoverFile {
    /// Its complete path.
    pub path: String,
    /// It is on the device, not on the Mac.
    pub is_on_device: bool,
    /// What it is.
    pub kind: LeftoverKind,
}

/// What a left file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum LeftoverKind {
    /// A part of a copy. It is of no use.
    Incomplete,
    /// The new copy. It is complete, but may have a temporary name.
    Unnamed,
    /// The file that was to be replaced, perhaps under another name.
    Replaced,
}

impl From<&TransferOutcome> for TransferDetails {
    fn from(outcome: &TransferOutcome) -> Self {
        let failures = outcome.failures.iter().map(|file| FailedItem {
            path: file.path.clone(),
            error: file.error.clone().into(),
        });
        let kept = outcome.kept_originals.iter().map(|file| KeptOriginal {
            path: file.path.clone(),
            reason: file.reason.into(),
        });
        let leftovers = outcome.leftovers.iter().map(|file| match file {
            QueueLeftover::OnDevice { path, kind } => LeftoverFile {
                path: path.to_string(),
                is_on_device: true,
                kind: match kind {
                    ferry_core::LeftoverKind::Incomplete => LeftoverKind::Incomplete,
                    ferry_core::LeftoverKind::Unnamed => LeftoverKind::Unnamed,
                    // The core may add kinds. Until they have a wording of their own,
                    // nobody should be told that the file is of no use.
                    _ => LeftoverKind::Replaced,
                },
            },
            QueueLeftover::OnMac { path } => LeftoverFile {
                path: text(path),
                is_on_device: false,
                // The core says no more than that it may be this one.
                kind: LeftoverKind::Replaced,
            },
        });
        Self {
            failures: failures.collect(),
            kept: kept.collect(),
            leftovers: leftovers.collect(),
        }
    }
}

/// Why an original is still there although it was to be moved. The copy is complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum KeptReason {
    /// It isn't what was copied any more.
    Changed,
    /// It was changed right before it was copied, so another change could have gone
    /// unnoticed.
    JustChanged,
    /// The copy isn't where it was put any more, or was changed.
    CopyMissing,
    /// It may not be deleted.
    NotAllowed,
    /// Something is left in the folder.
    NotEmpty,
    /// The transfer was interrupted between copying and deleting. The original may be gone.
    Interrupted,
    /// The queue couldn't be saved, and nothing is deleted without a note.
    NotSaved,
    /// The device or the Mac had a problem before anything was deleted.
    Problem,
    /// No answer came from the device, so it may be gone.
    Unknown,
}

impl From<ferry_core::KeptReason> for KeptReason {
    fn from(reason: ferry_core::KeptReason) -> Self {
        use ferry_core::KeptReason as Reason;

        match reason {
            Reason::Changed => Self::Changed,
            Reason::JustChanged => Self::JustChanged,
            Reason::CopyMissing => Self::CopyMissing,
            Reason::NotAllowed => Self::NotAllowed,
            Reason::NotEmpty => Self::NotEmpty,
            Reason::Interrupted => Self::Interrupted,
            Reason::NotSaved => Self::NotSaved,
            Reason::Problem => Self::Problem,
            Reason::Unknown => Self::Unknown,
        }
    }
}

/// Why something wasn't copied. The app has the wording for each case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
#[uniffi::export(Eq, Hash)]
pub enum TransferError {
    /// The original isn't there, or no longer.
    OriginalMissing,
    /// The original changed while it was copied.
    OriginalChanged,
    /// The folder for the copy isn't there.
    TargetMissing,
    /// The app has no access to the folder on the Mac. That is also so while its drive
    /// isn't connected.
    NoAccess,
    /// The device has no storage like the one that was chosen.
    StorageMissing,
    /// There is too little space for this and what comes before it.
    NotEnoughSpace {
        /// What is needed, in bytes.
        needed: u64,
        /// What is free, in bytes.
        available: u64,
    },
    /// The target filled up during the copy.
    Full,
    /// The target can't store this name.
    NameNotAllowed,
    /// Something is in the way that is never replaced.
    NameTaken,
    /// The target is read-only.
    ReadOnly,
    /// The device can't receive or rename files.
    Unsupported,
    /// The device refuses access.
    AccessDenied,
    /// Some items in a folder couldn't be read, or their names mean several.
    IncompleteFolder,
    /// Too many folders inside each other.
    TooDeep,
    /// The copy didn't have the size of the original.
    WrongSize,
    /// The connection has ended each time this was tried.
    ConnectionEnds,
    /// Any other problem with the device.
    Device {
        /// What it said.
        detail: Arc<Detail>,
    },
    /// Any other problem on the Mac.
    Disk {
        /// What the system said.
        detail: Arc<Detail>,
    },
    /// A mistake in Freight Commander itself.
    Internal,
}

impl From<ferry_core::TransferError> for TransferError {
    fn from(error: ferry_core::TransferError) -> Self {
        use ferry_core::TransferError as Error;

        match error {
            Error::OriginalMissing => Self::OriginalMissing,
            Error::OriginalChanged => Self::OriginalChanged,
            Error::TargetMissing => Self::TargetMissing,
            Error::NoAccess => Self::NoAccess,
            Error::StorageMissing => Self::StorageMissing,
            Error::NotEnoughSpace { needed, available } => {
                Self::NotEnoughSpace { needed, available }
            }
            Error::Full => Self::Full,
            Error::NameNotAllowed => Self::NameNotAllowed,
            Error::NameTaken => Self::NameTaken,
            Error::ReadOnly => Self::ReadOnly,
            Error::Unsupported => Self::Unsupported,
            Error::AccessDenied => Self::AccessDenied,
            Error::IncompleteFolder => Self::IncompleteFolder,
            Error::TooDeep => Self::TooDeep,
            Error::WrongSize => Self::WrongSize,
            Error::ConnectionEnds => Self::ConnectionEnds,
            Error::Device { detail: text } => Self::Device {
                detail: detail(text),
            },
            Error::Disk { detail: text } => Self::Disk {
                detail: detail(text),
            },
            Error::Internal => Self::Internal,
        }
    }
}

/// Why the queue can't be opened.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq, Hash)]
#[error("{self:?}")]
pub enum QueueOpenError {
    /// Another copy of Freight Commander is running and uses it.
    InUse,
    /// A newer version of Freight Commander has saved it. Nothing was changed.
    Newer,
    /// Its files can't be read or created.
    Disk {
        /// What the system said.
        detail: Arc<Detail>,
    },
    /// A mistake in Freight Commander itself, the system is out of threads, or the app quits.
    Internal,
}

impl From<ferry_core::QueueError> for QueueOpenError {
    fn from(error: ferry_core::QueueError) -> Self {
        use ferry_core::QueueError as Error;

        match error {
            Error::InUse => Self::InUse,
            Error::Newer => Self::Newer,
            Error::Disk { detail: text } => Self::Disk {
                detail: detail(text),
            },
        }
    }
}

impl From<Lost> for QueueOpenError {
    fn from(_: Lost) -> Self {
        Self::Internal
    }
}

/// Why nothing was added to the queue.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error, uniffi::Error)]
#[error("{self:?}")]
pub enum QueueAddError {
    /// The device or the storage isn't there any more, or isn't ready.
    NotConnected,
    /// There is nothing to copy, or a path can't be used.
    InvalidPath,
    /// The queue can't be saved, for example because the disk is full.
    NotSaved,
    /// The app is quitting.
    Stopped,
    /// A mistake in Freight Commander itself.
    Internal,
}

impl From<ferry_core::AddError> for QueueAddError {
    fn from(error: ferry_core::AddError) -> Self {
        use ferry_core::AddError as Error;

        match error {
            Error::InvalidPath => Self::InvalidPath,
            Error::NotSaved => Self::NotSaved,
            Error::Stopped => Self::Stopped,
        }
    }
}
