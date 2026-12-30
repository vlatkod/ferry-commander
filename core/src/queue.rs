// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The transfers of one app, which survive quitting and crashes.
//!
//! - `state` holds the states and every change between them.
//! - `board` holds the transfers and decides what comes next.
//! - `record` and `journal` save them.
//! - `worker` does the work, on one thread for each device.
//! - `coordinator` follows the devices and tells the apps what changed.
//! - `crate::guard` decides whether a copy may replace a file.
//!
//! `docs/architecture.md` explains why no file and no transfer can be lost.

use std::fmt;
use std::future::poll_fn;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use crate::follow::Stamp;
use crate::import::{HistoryError, ImportError, ImportHistory, ImportPlan, SamePhone};
use crate::{
    DateTime, DeviceId, DeviceManager, DevicePath, DeviceWatch, EntryKind, KeptReason,
    LeftoverKind, OnConflict, Session, Stop, Storage,
};

mod board;
mod coordinator;
mod error;
mod journal;
mod pace;
mod record;
mod state;
mod worker;

pub use error::TransferError;
pub use state::TransferState;

use coordinator::Shared;
use record::SavedFile;

/// Starts the access to a folder on the Mac, if the app has it. It lasts until the
/// result is dropped.
///
/// A sandboxed app returns something that ends the access when it is dropped. The path is
/// opened right afterwards. This is called on a thread that may be blocked.
pub type FolderAccess = Box<dyn Fn(&Path) -> Option<Box<dyn Send>> + Send + Sync>;

/// The app that a queue belongs to. Each one continues only what it started itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueApp {
    /// Freight Commander for Mac. Unfinished transfers continue by themselves after a restart,
    /// except paused ones.
    Mac,
    /// The `freight` command. Unfinished transfers are paused after a restart, so that
    /// the user can be asked first.
    Terminal,
}

impl QueueApp {
    /// The two never share a file, even if they are given the same folder.
    fn file_name(self) -> &'static str {
        match self {
            Self::Mac => "mac-queue.jsonl",
            Self::Terminal => "terminal-queue.jsonl",
        }
    }
}

/// What a [`Queue`] needs.
pub struct QueueOptions {
    /// The app that opens the queue.
    pub app: QueueApp,
    /// The folder for the queue's files. It is created if necessary. Only the user can
    /// read the files: they hold names and serial numbers.
    pub folder: PathBuf,
    /// Has the sessions of the devices.
    pub devices: Arc<DeviceManager>,
    /// A watch of the same manager. It has to go on for as long as the queue.
    pub watch: Arc<DeviceWatch>,
    /// Starts the access to folders on the Mac.
    pub access: FolderAccess,
    /// A folder that belongs to the app, and that copies only pass through: the app moves
    /// each one on, to a place that the queue doesn't know.
    ///
    /// Such a copy isn't protected from being replaced once it has left. So nothing can be
    /// moved into this folder, only copied, and the original stays.
    pub passage: Option<PathBuf>,
    /// Remembers the photos that this queue imports. Only used for that.
    pub history: ImportHistory,
}

/// Why the queue can't be opened. Nothing was changed, except after
/// [`Disk`](Self::Disk) possibly the creation of the folder.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    /// This app is already running and uses the queue.
    #[error("the queue is in use")]
    InUse,
    /// A newer version of the app has saved the queue. This one can't read it.
    #[error("the queue was saved by a newer version")]
    Newer,
    /// The files can't be read or created.
    #[error("disk error: {detail}")]
    Disk {
        /// Technical detail for logs. It holds no names.
        detail: String,
    },
}

impl QueueError {
    fn disk(error: &std::io::Error) -> Self {
        Self::Disk {
            detail: error.kind().to_string(),
        }
    }
}

impl From<Errno> for QueueError {
    fn from(error: Errno) -> Self {
        Self::disk(&error.into())
    }
}

/// Why an operation wasn't added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    /// There is nothing to copy, or a path isn't complete, has a `..` part or can't be
    /// saved as text. Or something was to be moved into [`QueueOptions::passage`].
    #[error("invalid path")]
    InvalidPath,
    /// It couldn't be saved, for example because the disk is full. Nothing was added.
    #[error("the queue can't be saved")]
    NotSaved,
    /// The queue was stopped.
    #[error("the queue was stopped")]
    Stopped,
}

/// Identifies a transfer. The number is never used again in the same queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TransferId(u64);

#[cfg(feature = "stand-ins")]
impl TransferId {
    /// The number of a transfer that doesn't exist.
    #[must_use]
    pub fn stand_in(number: u64) -> Self {
        Self(number)
    }
}

/// Identifies a question to the user. Each has another number, also after a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuestionId(u64);

#[cfg(feature = "stand-ins")]
impl QuestionId {
    /// The number of a question that nobody has asked.
    #[must_use]
    pub fn stand_in(number: u64) -> Self {
        Self(number)
    }
}

/// Identifies the transfers that were added together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OperationId(u64);

#[cfg(feature = "stand-ins")]
impl OperationId {
    /// The number of an operation that doesn't exist.
    #[must_use]
    pub fn stand_in(number: u64) -> Self {
        Self(number)
    }
}

/// Files and folders that the user copies or moves together, all from or to one storage.
#[derive(Debug, Clone)]
pub struct NewOperation {
    /// The device.
    pub device: DeviceId,
    /// Its name, as in [`Device::name`](crate::Device::name). A device that has another
    /// one later is taken for a different device.
    pub device_name: Option<String>,
    /// The storage to copy from or to. If the device numbers its storages differently
    /// later, this one is recognised by its name, kind and size.
    pub storage: Storage,
    /// Delete each original once its copy is checked.
    pub moves: bool,
    /// What to do about names that are taken. `None` asks the user, before anything of
    /// this operation is copied: see [`TransferState::Asking`].
    ///
    /// [`Replace`](OnConflict::Replace) covers the files that are there when the queue
    /// first looks at the transfer. The user is still asked about later ones, and about
    /// those that look like something this queue has copied and somebody moved.
    pub on_conflict: Option<OnConflict>,
    /// What to copy. Each of these becomes one transfer.
    pub items: Vec<Route>,
}

/// How to import photos, see [`Queue::import`].
#[derive(Debug, Clone)]
pub struct NewImport {
    /// The folder on the Mac that the user has chosen.
    pub into: PathBuf,
    /// Makes a folder in it for each day, called like
    /// [`ImportItem::day`](crate::ImportItem::day).
    pub by_day: bool,
    /// Deletes each original from the phone once its copy is checked. It can't be recovered
    /// there. Never remember this choice for the next import.
    pub delete_originals: bool,
}

/// What to copy, and where to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    /// From the device.
    ToMac {
        /// The file or folder on the device.
        original: DevicePath,
        /// What the device said it is, from [`Entry::kind`](crate::Entry::kind).
        kind: EntryKind,
        /// Its date, from [`Entry::modified`](crate::Entry::modified).
        modified: Option<DateTime>,
        /// The folder that will contain the copy.
        into: PathBuf,
    },
    /// To the device.
    ToDevice {
        /// The file or folder on the Mac.
        original: PathBuf,
        /// The folder on the device that will contain the copy.
        into: DevicePath,
    },
}

/// All transfers at one moment, in the order in which they were added.
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QueueSnapshot {
    /// Goes up with every change. Give it to [`Queue::next`] to wait for the next one.
    pub revision: u64,
    /// The transfers, with the finished ones that weren't cleared.
    pub transfers: Vec<Transfer>,
    /// The latest changes couldn't be saved, for example because the disk is full. It is
    /// tried again with each further change. Until then a restart may repeat something,
    /// but nothing is lost.
    pub is_unsaved: bool,
}

/// One transfer in a [`QueueSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Transfer {
    /// Tells it apart from all others.
    pub id: TransferId,
    /// The operation it belongs to.
    pub operation: OperationId,
    /// The [`QueueSnapshot::revision`] with which this transfer last changed. So a reader
    /// of a long queue can leave out what it knows.
    pub revision: u64,
    /// The device it comes from or goes to.
    pub device: DeviceId,
    /// The name that the device had, for when it isn't connected. It is untrusted text.
    pub device_name: Option<String>,
    /// The storage on the device, as it was when the transfer was added. Its name is
    /// untrusted text.
    pub storage: Storage,
    /// What is copied, and where to. Paths are untrusted text, see
    /// [`Entry::name`](crate::Entry::name).
    pub route: Arc<Route>,
    /// The originals are deleted after copying.
    pub moves: bool,
    /// What it is doing.
    pub state: TransferState,
    /// What [`Queue::decide`] needs, as long as the state
    /// [wants an answer](TransferState::wants_answer).
    pub question: Option<QuestionId>,
    /// The user has paused or canceled it, and the device still has to finish something.
    /// That takes about two seconds.
    pub is_stopping: bool,
    /// Bytes that are done, never more than [`total_bytes`](Self::total_bytes). It can go
    /// down if a file has to start again.
    pub bytes: u64,
    /// Bytes of all files. 0 as long as a folder hasn't been read.
    pub total_bytes: u64,
    /// Files that are done, whatever became of them.
    pub files: usize,
    /// All files.
    pub total_files: usize,
    /// Bytes per second, once it is known.
    pub speed: Option<u64>,
    /// How long it will probably take.
    pub time_left: Option<Duration>,
    /// What has become of its files so far.
    pub outcome: Arc<TransferOutcome>,
}

/// What became of the files of a transfer. The numbers are complete, the lists hold the
/// first hundred.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TransferOutcome {
    /// Files that were copied and checked.
    pub copied: usize,
    /// Files that were left out because their names were taken.
    pub skipped: usize,
    /// Files and folders that weren't copied, or not completely.
    pub failed: usize,
    /// Links and other things that are never copied, without what only macOS uses.
    pub left_out: usize,
    /// Folders on the phone from which something can be missing, because the person doesn't share
    /// all files. The phone doesn't know whether there is anything. This is no failure.
    #[serde(default)]
    pub not_shared: usize,
    /// Originals that stayed although they were copied and were to be moved.
    pub kept: usize,
    /// Names that are taken, while the state [wants an answer](TransferState::wants_answer).
    pub conflicts: usize,
    /// The path of the first original whose name is taken.
    pub first_conflict: Option<String>,
    /// Why nothing was copied, if that has one reason.
    pub error: Option<TransferError>,
    /// The first that failed.
    pub failures: Vec<FailedFile>,
    /// The first originals that stayed.
    pub kept_originals: Vec<KeptOriginal>,
    /// Files that this transfer or an earlier one has left besides the finished copies.
    pub leftovers: Vec<QueueLeftover>,
}

/// A file that was copied and checked. Its size and date are what was copied, whatever
/// became of the original later.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CopiedFile {
    /// Like [`FailedFile::path`].
    pub original: String,
    /// The path on the device, or on the Mac seen from the folder that was chosen.
    pub copy: String,
    /// In bytes.
    pub size: u64,
    /// When the original was last changed.
    pub modified: OriginalDate,
}

/// When an original was last changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginalDate {
    /// The device doesn't tell.
    Unknown,
    /// As the device says it.
    OnDevice(DateTime),
    /// On the Mac.
    OnMac {
        /// Since 1970 in UTC, or before it if negative.
        seconds: i64,
        /// To be added to these.
        nanoseconds: i64,
    },
}

impl From<&SavedFile> for CopiedFile {
    fn from(file: &SavedFile) -> Self {
        Self {
            original: file.original.path.clone(),
            copy: file.copy.clone(),
            size: file.original.size,
            modified: match file.original.stamp {
                Stamp::Unknown => OriginalDate::Unknown,
                Stamp::Device(date) => OriginalDate::OnDevice(date),
                Stamp::Mac(seconds, nanoseconds) => OriginalDate::OnMac {
                    seconds,
                    nanoseconds,
                },
            },
        }
    }
}

/// The lists of an outcome are no longer than this.
const MAX_DETAILS: usize = 100;

/// Something that wasn't copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FailedFile {
    /// The original: its path on the device, or on the Mac seen from the folder it is in.
    pub path: String,
    /// What went wrong.
    pub error: TransferError,
}

/// An original that was to be moved, but only copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct KeptOriginal {
    /// Like [`FailedFile::path`].
    pub path: String,
    /// Why it is still there.
    pub reason: KeptReason,
}

/// A file that a copy has left. The core doesn't delete it, because it could be needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueueLeftover {
    /// On the device.
    OnDevice {
        /// The file.
        path: DevicePath,
        /// What it is.
        kind: LeftoverKind,
    },
    /// On the Mac, under a hidden name. It may be the file that was to be replaced, after
    /// a crash in just that moment.
    OnMac {
        /// The file.
        path: PathBuf,
    },
}

/// Copies and moves files, one transfer at a time on each device.
///
/// Every change is saved at once. After a restart, each app decides through
/// [`QueueApp`] whether unfinished transfers continue. The work happens on threads of
/// its own, so no async runtime is needed.
///
/// Nothing else should copy with the session of a device while its transfers run. Reading
/// folders and changing single items is fine, and gets its turn every two seconds or so.
///
/// Dropping the queue stops it, like [`stop`](Self::stop).
pub struct Queue(Arc<Shared>);

impl Queue {
    /// Opens the queue of an app, with everything that was in it.
    ///
    /// # Errors
    ///
    /// Returns [`QueueError::InUse`] if this app is running already, or another error if
    /// the queue can't be read. A damaged file is no error, see
    /// [`damaged_file`](Self::damaged_file).
    pub fn open(options: QueueOptions) -> Result<Self, QueueError> {
        let watch = options.watch;
        let settings = coordinator::Settings {
            folder: options.folder,
            app: options.app,
            manager: options.devices,
            source: Box::new(watch),
            access: options.access,
            // Any other path could stand for every folder there is.
            passage: options
                .passage
                .filter(|passage| passage.is_absolute() && passage.parent().is_some()),
            history: options.history,
            interval: coordinator::SNAPSHOT_INTERVAL,
            rest: coordinator::REST,
            #[cfg(test)]
            hooks: crate::steps::Hooks::default(),
        };
        coordinator::start(settings).map(Self)
    }

    /// Where the queue's damaged file is now, if it couldn't be read completely. What
    /// could be read is in the queue, but paused: the newest changes may be missing.
    #[must_use]
    pub fn damaged_file(&self) -> Option<&Path> {
        self.0.damaged.as_deref()
    }

    /// Adds transfers at the end. They are saved when this returns.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was added.
    pub fn add(&self, operation: NewOperation) -> Result<OperationId, AddError> {
        let own = self.0.manager.own_id(&operation.device);
        self.0.change(|board| board.add(operation, own.as_ref()))
    }

    /// Finds the photos and videos in the camera folder of a phone that weren't imported yet,
    /// like [`ImportHistory::find_new`]. Those that are waiting in this queue are left out
    /// too, see [`ImportPlan::waiting`]. Failed and canceled ones are not.
    ///
    /// `model` is [`Device::name`](crate::Device::name), as in
    /// [`NewOperation::device_name`].
    ///
    /// # Errors
    ///
    /// The same as those of [`ImportHistory::find_new`].
    pub async fn find_new_photos(
        &self,
        session: &Arc<Session>,
        model: Option<&str>,
        stop: &Stop,
    ) -> Result<ImportPlan, ImportError> {
        // Another app may have asked.
        self.0.follow_answers();
        // First, because what is finished meanwhile is in the history afterwards.
        let waiting = self.0.board().waiting_imports(session.device());
        let mut plan = self.0.history.find_new(session, model, stop).await?;
        plan.leave_out(|storage, item| waiting.contains(storage, item));
        Ok(plan)
    }

    /// Remembers whether a paired phone is one that was connected with a cable, in the import
    /// history, and follows that: both then are one device with the ID of the cable, and
    /// transfers that wait for one of them can use both. See
    /// [`DeviceManager::treat_as_one`](crate::DeviceManager::treat_as_one).
    ///
    /// # Errors
    ///
    /// Returns an error if it can't be saved. Nothing changes then.
    pub fn set_same_phone(
        &self,
        paired: &DeviceId,
        answer: &SamePhone,
    ) -> Result<(), HistoryError> {
        self.0.answer(paired, answer)?;
        self.0.source.check_now();
        Ok(())
    }

    /// The import history that this queue adds to.
    #[must_use]
    pub fn history(&self) -> &ImportHistory {
        &self.0.history
    }

    /// Imports photos. Each file becomes a transfer, and those of each storage an operation.
    /// They are saved when this returns.
    ///
    /// The queue remembers each file by itself as soon as its copy is checked, and also after
    /// a restart. Clearing, pausing or canceling transfers doesn't change that. What wasn't
    /// copied is offered again next time.
    ///
    /// No file on the Mac is ever replaced: if a name is taken, the copy gets a number. What
    /// is waiting in the queue already isn't added twice. If a photo was imported in another
    /// way before its turn, the transfer skips it, and its original stays.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was added.
    pub fn import(
        &self,
        plan: &ImportPlan,
        import: &NewImport,
    ) -> Result<Vec<OperationId>, AddError> {
        self.0.change(|board| board.import(plan, import))
    }

    /// Stops transfers until [`resume`](Self::resume). Those that are finished, asking or
    /// unknown are left alone, here and in the methods below.
    pub fn pause(&self, transfers: &[TransferId]) {
        self.0.change(|board| board.pause(transfers));
    }

    /// Continues paused transfers.
    pub fn resume(&self, transfers: &[TransferId]) {
        self.0.change(|board| board.resume(transfers));
    }

    /// Ends transfers for good. What they have copied stays, and so do all originals that
    /// weren't moved yet. Unfinished copies are removed, on the device as soon as it is
    /// there.
    ///
    /// A file that is just being finished is still finished.
    pub fn cancel(&self, transfers: &[TransferId]) {
        self.0.change(|board| board.cancel(transfers));
    }

    /// Tries again what has failed. Files that were copied aren't copied again. If the
    /// user was asked about conflicts, that is done anew.
    ///
    /// After [`EarlierCopyMissing`](TransferState::EarlierCopyMissing), the user's answer
    /// still counts.
    pub fn retry(&self, transfers: &[TransferId]) {
        self.0.change(|board| board.retry(transfers));
    }

    /// Answers the [questions](Transfer::question) of transfers. For a folder, the answer
    /// is for everything in it.
    ///
    /// Give the numbers that the user saw. If a question was answered already, or there is
    /// a newer one, nothing happens. So a second click never answers what nobody has read.
    ///
    /// [`Replace`](OnConflict::Replace) only covers the files that the question was about,
    /// as they were then. The user is asked again about any others. A copy that this queue
    /// has made is never replaced as long as anything in it is unfinished: that is
    /// [`TransferError::NameTaken`].
    pub fn decide(&self, questions: &[(TransferId, QuestionId)], answer: OnConflict) {
        self.0.change(|board| board.decide(questions, answer));
    }

    /// The files that a transfer has copied and checked so far, without those that were
    /// skipped. They are known until the transfer is [cleared](Self::clear), also after a
    /// restart.
    #[must_use]
    pub fn copies(&self, transfer: TransferId) -> Vec<CopiedFile> {
        self.0.board().copies(transfer)
    }

    /// Removes transfers from the list that are [finished](TransferState::is_finished).
    pub fn clear(&self, transfers: &[TransferId]) {
        self.0.change(|board| board.clear(transfers));
    }

    /// Returns the current state as soon as its revision isn't `after`. So 0 returns it at
    /// once, and the revision of the last snapshot waits for the next change.
    ///
    /// There are at most five snapshots a second. Changes that happen between two calls
    /// are combined. There can be several readers, and dropping the future is safe.
    ///
    /// Returns `None` once the queue was stopped and everything is saved that can be, or
    /// if it [failed](Self::has_failed).
    pub async fn next(&self, after: u64) -> Option<Arc<QueueSnapshot>> {
        poll_fn(|context| {
            let mut news = self.0.news();
            if news.has_ended {
                return Poll::Ready(None);
            }
            if news.latest.revision != after {
                return Poll::Ready(Some(Arc::clone(&news.latest)));
            }
            if !news.readers.iter().any(|r| r.will_wake(context.waker())) {
                news.readers.push(context.waker().clone());
            }
            Poll::Pending
        })
        .await
    }

    /// Whether a transfer is using a device right now. Ask before quitting.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.0.board().is_running()
    }

    /// Stops all transfers for now, without waiting. They continue after a restart. This
    /// can't be taken back.
    ///
    /// The devices need about two seconds to finish, longer while a file gets its name or
    /// is deleted, and up to 30 seconds if one doesn't answer. [`next`](Self::next)
    /// returns `None` when it is over. Wait for that before closing the devices or
    /// quitting.
    pub fn stop(&self) {
        self.0.stop();
    }

    /// Whether the queue ended because of a programming error rather than
    /// [`stop`](Self::stop). Open it again then.
    #[must_use]
    pub fn has_failed(&self) -> bool {
        self.0.news().has_failed
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.stop();
    }
}

impl fmt::Debug for Queue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Queue").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
