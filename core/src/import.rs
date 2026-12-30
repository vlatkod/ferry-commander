// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copies new photos and videos from a phone, and remembers which ones have arrived.
//!
//! - `history` holds the file that remembers them, which several apps can use at once.
//! - `find` looks for what isn't in it.
//! - `copy` copies that for the `freight` command. The [`Queue`](crate::Queue) does it for
//!   the apps that stay open.
//!
//! The rule: a photo is remembered only once its copy is complete and checked. Whatever
//! goes wrong before that, it is offered again. In any doubt it is offered again too: a
//! second copy costs space, but a photo that is never offered again is lost with the phone.
//!
//! Nothing here deletes anything. The queue can, with the checks of every other move.

use crate::{DateTime, DeviceId, DevicePath, IncompleteFolder, PullError, Storage, StorageId};

mod copy;
mod find;

pub(crate) use find::media_kind;
mod history;

pub use copy::{ImportReport, ImportResult, ImportTarget, ImportedFile};
pub use history::{HistoryError, ImportHistory, KnownPhone, SamePhone};

pub(crate) use history::{Photo, Place};

/// Photos and videos that weren't imported yet, from
/// [`ImportHistory::find_new`] or [`Queue::find_new_photos`](crate::Queue::find_new_photos).
///
/// Only the core can put one together, so an app can't import something that nobody has
/// compared with the history.
#[derive(Debug)]
pub struct ImportPlan {
    device: DeviceId,
    /// The ID of the connection that was searched, see [`Session::own_id`](crate::Session).
    own: DeviceId,
    model: Option<String>,
    could_be: Vec<KnownPhone>,
    /// Those that were searched.
    storages: Vec<Storage>,
    items: Vec<ImportItem>,
    incomplete_folders: Vec<IncompleteFolder>,
    imported: usize,
    waiting: usize,
    others: usize,
    is_history_damaged: bool,
}

/// A file to import.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImportItem {
    /// The storage it is on.
    pub storage: StorageId,
    /// Where it is there. The name is untrusted text, see
    /// [`Entry::name`](crate::Entry::name).
    pub path: DevicePath,
    /// What it is, going by its name.
    pub kind: ImportKind,
    /// In bytes.
    pub size: u64,
    /// When it was last changed. Without a date, nobody can tell later whether it is still
    /// the same photo. So it is copied, but offered again next time.
    pub modified: Option<DateTime>,
    /// The name of its folder if there is one per day, such as `2026-07-01`. Files that
    /// belong together have the same one. `None` if the phone gives no usable date: such a
    /// file goes straight into the chosen folder.
    pub day: Option<String>,
}

/// What an [`ImportItem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportKind {
    /// A photo, also in a RAW format.
    Photo,
    /// A video.
    Video,
    /// Another file with the name of a photo or video next to it, such as `IMG_1.xmp`.
    Related,
}

/// Why nothing, or nothing more, was imported.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    /// The phone or the disk had a problem.
    #[error("{0}")]
    Copy(#[from] PullError),
    /// Nobody can tell which photos are new, or new ones can't be remembered.
    #[error("import history: {0}")]
    History(#[from] HistoryError),
}

impl From<crate::Error> for ImportError {
    fn from(error: crate::Error) -> Self {
        Self::Copy(error.into())
    }
}

impl ImportPlan {
    /// Everything to import, the oldest first. Files that belong together follow each other.
    #[must_use]
    pub fn items(&self) -> &[ImportItem] {
        &self.items
    }

    /// The number of photos. A photo and its RAW version count as two.
    #[must_use]
    pub fn photos(&self) -> usize {
        self.count(ImportKind::Photo)
    }

    /// The number of videos.
    #[must_use]
    pub fn videos(&self) -> usize {
        self.count(ImportKind::Video)
    }

    fn count(&self, kind: ImportKind) -> usize {
        self.items.iter().filter(|item| item.kind == kind).count()
    }

    /// The size of all files together.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        let sizes = self.items.iter().map(|item| item.size);
        sizes.fold(0, u64::saturating_add)
    }

    /// Folders that couldn't be read completely. There may be more new photos in them, so
    /// don't say that everything was imported.
    #[must_use]
    pub fn incomplete_folders(&self) -> &[IncompleteFolder] {
        &self.incomplete_folders
    }

    /// How many files were found that are imported already.
    #[must_use]
    pub fn imported(&self) -> usize {
        self.imported
    }

    /// How many files were left out because they are waiting in the queue.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.waiting
    }

    /// How many other files were left out, because nothing shows that they are photos or
    /// videos or belong to one. Hidden files aren't counted.
    #[must_use]
    pub fn other_files(&self) -> usize {
        self.others
    }

    /// Whether parts of the history couldn't be read. Photos that were imported before may
    /// then be offered again. The next import keeps the damaged file under another name.
    #[must_use]
    pub fn is_history_damaged(&self) -> bool {
        self.is_history_damaged
    }

    /// The phones with a cable that this could be, the one with the last import first. If there
    /// are any, ask the user whether it is one of them, and remember the answer with
    /// [`Queue::set_same_phone`](crate::Queue::set_same_phone). Then look for new photos again.
    ///
    /// Until then, photos that were imported over the cable can be in this plan. Always empty for
    /// a phone with a cable, and once the question is answered.
    #[must_use]
    pub fn could_be(&self) -> &[KnownPhone] {
        &self.could_be
    }

    /// The ID to remember the photos with.
    pub(crate) fn own(&self) -> &DeviceId {
        &self.own
    }

    pub(crate) fn device(&self) -> &DeviceId {
        &self.device
    }

    pub(crate) fn model(&self) -> Option<&String> {
        self.model.as_ref()
    }

    /// Each storage with what is to be imported from it.
    pub(crate) fn by_storage(&self) -> impl Iterator<Item = (&Storage, Vec<&ImportItem>)> {
        self.storages.iter().filter_map(|storage| {
            let items = self.items.iter().filter(|item| item.storage == storage.id);
            let items: Vec<_> = items.collect();
            (!items.is_empty()).then_some((storage, items))
        })
    }

    /// Leaves out what the queue is going to copy anyway.
    pub(crate) fn leave_out(&mut self, is_waiting: impl Fn(&Storage, &ImportItem) -> bool) {
        let before = self.items.len();
        let storages = &self.storages;
        self.items.retain(|item| {
            let mut storages = storages.iter();
            let storage = storages.find(|storage| storage.id == item.storage);
            !storage.is_some_and(|storage| is_waiting(storage, item))
        });
        self.waiting += before - self.items.len();
    }
}

#[cfg(test)]
mod tests;
