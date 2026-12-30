// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the queue saves. Every change to these types, or to a type inside them, needs a
//! new [`VERSION`](super::journal::VERSION).

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{Route, TransferOutcome, TransferState};
use crate::follow::{Mark, Temporary, Version};
use crate::guard::{Answer, Numbers};
use crate::import::media_kind;
use crate::{DateTime, DeviceId, EntryKind, KeptReason, OnConflict, Shares, Storage};

/// One line of the file.
#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Record {
    /// All numbers below this one may have been used.
    Next { id: u64 },
    /// Everything about a transfer except its finished files. Replaces what was known.
    Transfer(Box<Saved>),
    /// A file is about to be copied.
    Begin { id: u64, copy: Unfinished },
    /// The copy of the original with this path is complete and is about to get its final
    /// name. Since version 3.
    Mark { id: u64, path: String, mark: Mark },
    /// A file was copied.
    File { id: u64, file: SavedFile },
    /// The files that a question is about.
    Question { id: u64, files: Arc<Answer> },
    /// The user cleared these transfers.
    Remove { ids: Vec<u64> },
}

#[derive(Clone, Serialize, Deserialize)]
#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
pub(super) struct Saved {
    pub(super) id: u64,
    pub(super) operation: u64,
    #[serde(serialize_with = "save_device", deserialize_with = "load_device")]
    pub(super) device: DeviceId,
    /// The device's model name.
    pub(super) device_name: Option<String>,
    pub(super) storage: Storage,
    pub(super) route: Arc<Route>,
    pub(super) moves: bool,
    /// The user is asked about conflicts.
    pub(super) asks: bool,
    /// What to do about them, as far as it is known.
    pub(super) decision: Option<OnConflict>,
    /// The number of the latest question, or 0.
    pub(super) asked: u64,
    pub(super) state: SavedState,
    /// Unfinished copies that may still be there.
    pub(super) unfinished: Vec<Unfinished>,
    pub(super) outcome: Arc<TransferOutcome>,
    pub(super) total_files: usize,
    pub(super) total_bytes: u64,
    /// Everything in the folder was moved, and it is about to be deleted itself.
    pub(super) is_emptied: bool,
    /// The user cleared it. It stays here because its files matter, or because something
    /// has to be removed from the device first.
    pub(super) is_cleared: bool,
    /// Its copies don't have to be protected any more.
    pub(super) is_forgotten: bool,
    /// The photo has to be remembered once it is copied. Since version 2.
    #[serde(default)]
    pub(super) import: Option<SavedImport>,
    /// The ID that the phone had when this was added, if it has another one since its owner has
    /// said which phone it is. The import history needs it, and so does taking that back.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "save_own",
        deserialize_with = "load_own"
    )]
    pub(super) own: Option<DeviceId>,
    /// The phone had two connections when this was added, and nobody knew which one was meant.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(super) is_own_unknown: bool,
    /// The keys of all IDs under which the copies on the device have to be protected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) known_as: Vec<String>,
}

/// What a transfer has to know if it imports a photo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SavedImport {
    /// The folder that the user has chosen. The target is that, or a folder for a day in it.
    pub(super) chosen: PathBuf,
    /// The copy is in the import history. Until then, this transfer isn't forgotten.
    pub(super) is_remembered: bool,
}

/// A copy that was begun.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Unfinished {
    pub(super) original: Version,
    pub(super) temporary: Temporary,
    /// An earlier attempt was cut off, so there may be more than one file.
    pub(super) is_repeated: bool,
    /// Set once the copy was complete. Without it, nobody knows whether a file with the
    /// final name is this copy. Since version 3.
    #[serde(default)]
    pub(super) mark: Option<Mark>,
    /// So many bytes on the device were right when the last attempt went on with them.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(super) arrived: u64,
    /// The last attempt couldn't go on with it, although the device has it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(super) is_doubted: bool,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// What a state means after a restart. Everything that is unfinished waits again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SavedState {
    Waiting,
    Paused,
    Failed,
    Canceled,
    Done,
}

impl From<TransferState> for SavedState {
    fn from(state: TransferState) -> Self {
        match state {
            TransferState::Queued
            | TransferState::Asking
            | TransferState::EarlierCopyMissing
            | TransferState::Running
            | TransferState::Verifying
            | TransferState::Interrupted
            | TransferState::Locked
            | TransferState::NotShared => Self::Waiting,
            TransferState::Paused => Self::Paused,
            TransferState::Failed => Self::Failed,
            TransferState::Canceled => Self::Canceled,
            TransferState::Done => Self::Done,
        }
    }
}

/// A file that has its final name at the target.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SavedFile {
    pub(super) original: Version,
    /// Where the copy is: a path on the device, or the names that lead to it from the
    /// Mac folder.
    pub(super) copy: String,
    /// To recognise it on the Mac.
    pub(super) numbers: Option<Numbers>,
    /// The date that the device gave it.
    pub(super) modified: Option<DateTime>,
    pub(super) original_is: OriginalIs,
}

/// What became of the original of a copied file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum OriginalIs {
    /// Not touched, because it was only to be copied.
    Copied,
    /// About to be deleted. After a restart, nobody knows whether that happened.
    Leaving,
    Deleted,
    Kept(KeptReason),
}

/// What the person has to share for a transfer. Anything that changes the phone needs all files.
/// Otherwise it is what was shared when it was added: with less, something would be missing from a
/// folder. A single photo can always be copied while photos are shared.
pub(super) fn needs(route: &Route, moves: bool, storage: &Storage) -> Shares {
    if moves || matches!(route, Route::ToDevice { .. }) {
        Shares::AllFiles
    } else if let Route::ToMac {
        original,
        kind: EntryKind::File { .. },
        ..
    } = route
        && original
            .components()
            .last()
            .is_some_and(|name| media_kind(name).is_some())
    {
        storage.shares.max(Shares::Photos)
    } else {
        storage.shares
    }
}

impl Saved {
    /// The ID of the connection that it was added for.
    pub(super) fn own(&self) -> &DeviceId {
        self.own.as_ref().unwrap_or(&self.device)
    }

    /// Notes that the device can also have these IDs. Returns whether that is new.
    pub(super) fn know_as<'a>(&mut self, ids: impl IntoIterator<Item = &'a DeviceId>) -> bool {
        // On the Mac, a copy doesn't depend on the phone.
        if matches!(*self.route, Route::ToMac { .. }) {
            return false;
        }
        let before = self.known_as.len();
        for id in ids {
            if self.known_as.iter().all(|known| known != id.key()) {
                self.known_as.push(id.key().into());
            }
        }
        self.known_as.len() > before
    }

    pub(super) fn needs(&self) -> Shares {
        needs(&self.route, self.moves, &self.storage)
    }

    /// The file can be damaged or changed by someone else, so what it says has to make
    /// sense before anything is done with it.
    pub(super) fn is_valid(&self) -> bool {
        let numbers = [self.id, self.operation, self.asked];
        self.id != 0
            && !numbers.contains(&u64::MAX)
            && self.route.is_valid()
            && self.is_valid_import()
    }

    fn is_valid_import(&self) -> bool {
        let Some(SavedImport { chosen, .. }) = &self.import else {
            return true;
        };
        match &*self.route {
            Route::ToMac { into, kind, .. } => {
                let is_there = into == chosen || into.parent() == Some(chosen);
                matches!(kind, EntryKind::File { .. }) && is_plain(chosen) && is_there
            }
            Route::ToDevice { .. } => false,
        }
    }
}

impl Route {
    /// Whether every path is complete and means what it says.
    pub(super) fn is_valid(&self) -> bool {
        match self {
            Self::ToMac { into, .. } => is_plain(into),
            Self::ToDevice { original, .. } => is_plain(original) && original.file_name().is_some(),
        }
    }
}

/// An absolute path without `..`, which macOS and the core read in the same way.
fn is_plain(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|path| !path.contains('\0'))
        && path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
}

fn save_device<S: Serializer>(device: &DeviceId, serializer: S) -> Result<S::Ok, S::Error> {
    device.key().serialize(serializer)
}

#[expect(clippy::ref_option, reason = "serde gives it like this")]
fn save_own<S: Serializer>(own: &Option<DeviceId>, serializer: S) -> Result<S::Ok, S::Error> {
    own.as_ref().map(DeviceId::key).serialize(serializer)
}

fn load_own<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<DeviceId>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.map(DeviceId::new))
}

fn load_device<'de, D: Deserializer<'de>>(deserializer: D) -> Result<DeviceId, D::Error> {
    String::deserialize(deserializer).map(DeviceId::new)
}
