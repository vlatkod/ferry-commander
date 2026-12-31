// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What fills a storage, for Swift.
//!
//! The reading has a thread of its own in the core and gives way to everybody else, so it never
//! waits in the [`Turns`](crate::requests) of a device.

use std::sync::Arc;

use ferry_core::StorageUsage;
use futures_util::stream::{self, AbortHandle, Abortable, BoxStream};
use futures_util::{StreamExt, lock};

use crate::error::DeviceError;
use crate::requests::DropElsewhere;
use crate::session::CoreSession;
use crate::types::{DeviceDate, DevicePath, StorageId};

/// Finds out what fills one storage. Letting go of it ends the reading.
#[derive(uniffi::Object)]
pub struct CoreUsage {
    usage: DropElsewhere<Arc<StorageUsage>>,
    /// Locked while someone waits, so a second caller gets the change after that.
    changes: DropElsewhere<lock::Mutex<Changes>>,
    end: AbortHandle,
}

type Changes = Abortable<BoxStream<'static, UsageSnapshot>>;

#[uniffi::export]
impl CoreUsage {
    /// Nothing is read before `read`.
    #[uniffi::constructor]
    #[must_use]
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn new(storage: Arc<StorageId>) -> Self {
        let usage = Arc::new(StorageUsage::new(storage.0));
        let changes = stream::unfold((Arc::clone(&usage), 0), async |(usage, last)| {
            let snapshot = usage.next(last).await;
            let revision = snapshot.revision;
            Some((snapshot.into(), (usage, revision)))
        });
        let (changes, end) = stream::abortable(changes.boxed());
        Self {
            usage: DropElsewhere::new(usage),
            changes: DropElsewhere::new(lock::Mutex::new(changes)),
            end,
        }
    }

    /// Begins to read, or goes on. After the phone was connected again, pass its new session.
    /// The storage must still have the same ID.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn read(&self, session: Arc<CoreSession>) {
        self.usage.read(session.session());
    }

    /// Stops for now. What was found is kept.
    pub fn pause(&self) {
        self.usage.pause();
    }

    /// Waits for the next change. The first one is returned at once. There can be hundreds in a
    /// second, so wait a moment before asking again: what happens meanwhile is combined. Returns
    /// `None` after `cancel`.
    ///
    /// This only waits, so it needs no thread and can be cancelled at any time.
    pub async fn next(&self) -> Option<UsageSnapshot> {
        self.changes.lock().await.next().await
    }

    /// Ends the waiting, now and in future.
    pub fn cancel(&self) {
        self.end.abort();
    }

    /// The largest files that fit, as far as they were read, but at most `most`. With hundreds of
    /// thousands of files, this takes longer than the main thread should be busy.
    #[must_use]
    pub fn files(&self, filter: UsageFilter, most: u32) -> UsageFiles {
        let most = usize::try_from(most).unwrap_or(usize::MAX);
        self.usage.files(&filter.into(), most).into()
    }

    /// These were deleted. Can take as long as `files`.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn forget(&self, paths: Vec<Arc<DevicePath>>) {
        let paths: Vec<_> = paths.iter().map(|path| path.0.clone()).collect();
        self.usage.forget(&paths);
    }
}

/// What a file is, as far as its name says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FileType {
    /// A photo or another picture.
    Photo,
    /// A video.
    Video,
    /// Music, or another recording.
    Music,
    /// Something to read.
    Document,
    /// An archive or an installer.
    Archive,
    /// Anything else.
    Other,
}

impl From<ferry_core::FileType> for FileType {
    fn from(file_type: ferry_core::FileType) -> Self {
        use ferry_core::FileType as Type;

        match file_type {
            Type::Photo => Self::Photo,
            Type::Video => Self::Video,
            Type::Music => Self::Music,
            Type::Document => Self::Document,
            Type::Archive => Self::Archive,
            Type::Other => Self::Other,
        }
    }
}

impl From<FileType> for ferry_core::FileType {
    fn from(file_type: FileType) -> Self {
        match file_type {
            FileType::Photo => Self::Photo,
            FileType::Video => Self::Video,
            FileType::Music => Self::Music,
            FileType::Document => Self::Document,
            FileType::Archive => Self::Archive,
            FileType::Other => Self::Other,
        }
    }
}

/// The files of one type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct UsageAmount {
    /// What they are.
    pub file_type: FileType,
    /// How many there are.
    pub count: u64,
    /// Their size in bytes.
    pub size: u64,
}

/// How far the reading is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
#[uniffi::export(Eq)]
pub enum UsageState {
    /// It goes on.
    Reading,
    /// It goes on by itself as soon as nothing is copied or played any more.
    GivesWay,
    /// It goes on after `read`.
    Paused,
    /// Everything was read, except what `unreadable` counts.
    Complete,
    /// The phone can't be used, or not over this connection any more. What was read is kept, and
    /// `read` goes on. `NotFound` says that the storage is gone.
    Failed {
        /// Why.
        reason: DeviceError,
    },
}

/// What was found so far.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Eq)]
pub struct UsageSnapshot {
    /// How far the reading is.
    pub state: UsageState,
    /// All types, always in the same order.
    pub types: Vec<UsageAmount>,
    /// All files together.
    pub size: u64,
    /// Files and folders that the phone couldn't describe or read.
    pub unreadable: u64,
}

impl From<ferry_core::UsageSnapshot> for UsageSnapshot {
    fn from(snapshot: ferry_core::UsageSnapshot) -> Self {
        use ferry_core::UsageState as State;

        let size = snapshot.size();
        let types = snapshot
            .types
            .iter()
            .map(|(file_type, amount)| UsageAmount {
                file_type: (*file_type).into(),
                count: amount.count,
                size: amount.size,
            });
        Self {
            size,
            types: types.collect(),
            unreadable: snapshot.unreadable as u64,
            state: match snapshot.state {
                State::Reading => UsageState::Reading,
                State::GivesWay => UsageState::GivesWay,
                State::Paused => UsageState::Paused,
                State::Complete => UsageState::Complete,
                State::Failed(error) => UsageState::Failed {
                    reason: error.into(),
                },
            },
        }
    }
}

/// Folders that many files end up in without anybody thinking about them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum UsagePlace {
    /// The folder for downloads.
    Downloads,
    /// The folders for pictures of the screen.
    Screenshots,
}

/// Which files to show.
#[derive(Debug, Clone, uniffi::Record)]
pub struct UsageFilter {
    /// Only this type.
    pub file_type: Option<FileType>,
    /// Only files with at least so many bytes.
    pub at_least: u64,
    /// Only files that weren't changed since then, in the phone's local time.
    pub unchanged_since: Option<DeviceDate>,
    /// Only files in this place, and in the folders in it.
    pub place: Option<UsagePlace>,
    /// Only files with this text in their name. Empty for all.
    pub name: String,
}

impl From<UsageFilter> for ferry_core::UsageFilter {
    fn from(filter: UsageFilter) -> Self {
        Self {
            file_type: filter.file_type.map(Into::into),
            at_least: filter.at_least,
            unchanged_since: filter.unchanged_since.map(Into::into),
            place: filter.place.map(|place| match place {
                UsagePlace::Downloads => ferry_core::UsagePlace::Downloads,
                UsagePlace::Screenshots => ferry_core::UsagePlace::Screenshots,
            }),
            name: filter.name,
        }
    }
}

/// One file that takes up space. Printing it shows the name, so don't log it.
#[derive(Debug, Clone, uniffi::Record)]
pub struct UsageFile {
    /// Where it is.
    pub path: Arc<DevicePath>,
    /// Its size in bytes.
    pub size: u64,
    /// When it was last changed, if the phone says so.
    pub modified: Option<DeviceDate>,
    /// What it is.
    pub file_type: FileType,
}

/// The files that fit a filter.
#[derive(Debug, Clone, uniffi::Record)]
pub struct UsageFiles {
    /// The largest ones, and the largest one first.
    pub files: Vec<UsageFile>,
    /// How many fit, also those that aren't in the list.
    pub count: u64,
    /// The size of all that fit.
    pub size: u64,
}

impl From<ferry_core::UsageFiles> for UsageFiles {
    fn from(found: ferry_core::UsageFiles) -> Self {
        let files = found.files.into_iter().map(|file| UsageFile {
            path: Arc::new(DevicePath(file.path)),
            size: file.size,
            modified: file.modified.map(Into::into),
            file_type: file.file_type.into(),
        });
        Self {
            files: files.collect(),
            count: found.all.count,
            size: found.all.size,
        }
    }
}
