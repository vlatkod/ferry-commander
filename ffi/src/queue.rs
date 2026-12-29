// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The transfer queue for Swift.
//!
//! Copies run on the threads of the queue itself, never in the [`Turns`](crate::requests)
//! of a device. What the user asks for goes to one more thread: the queue saves each
//! change before it returns, and a slow disk must not make the app stutter.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use ferry_core::{
    DeviceManager, DeviceWatch, ImportHistory, OperationId, QuestionId, Queue, QueueApp,
    QueueError, QueueOptions, QueueSnapshot, TransferId,
};
use futures_channel::oneshot;
use futures_util::stream::{self, AbortHandle, Abortable, BoxStream};
use futures_util::{StreamExt, lock};

use crate::error::DeviceError;
use crate::import::Searches;
use crate::requests::{DropElsewhere, Requests};
use crate::transfer::{
    Answer, NewTransfers, QueueAddError, QueueChange, QueueOpenError, Transfer, TransferDetails,
};

/// Lends folders on the Mac to the queue. Swift implements this.
///
/// Both functions are called on threads of the queue, which may be blocked.
#[uniffi::export(foreign)]
pub trait MacFolders: Send + Sync {
    /// Starts the access to a folder and returns a number for it, or `None` if the app may
    /// not use this folder. The folder is opened right afterwards.
    fn start(&self, path: String) -> Option<u64>;

    /// Nothing needs this access any more. Called exactly once for each number.
    fn end(&self, access: u64);
}

struct Access {
    folders: Arc<dyn MacFolders>,
    number: u64,
}

impl Drop for Access {
    fn drop(&mut self) {
        self.folders.end(self.number);
    }
}

/// The question that a transfer asks at one moment. An answer is for exactly this one:
/// if there is a newer question by then, nothing happens.
#[derive(Debug, PartialEq, Eq, Hash, uniffi::Object)]
#[uniffi::export(Eq, Hash)]
pub struct TransferQuestion(pub(crate) TransferId, pub(crate) QuestionId);

/// What the threads and the objects for Swift share.
pub(crate) struct Inner {
    pub(crate) queue: Queue,
    pub(crate) watch: Arc<DeviceWatch>,
    pub(crate) manager: Arc<DeviceManager>,
    /// Quitting waits for what runs through these.
    pub(crate) requests: Arc<Requests>,
    pub(crate) searches: Searches,
    numbers: Mutex<Numbers>,
    latest: Mutex<Arc<QueueSnapshot>>,
}

/// The core keeps its own numbers to itself. These are as good as long as the app runs:
/// they go up in the order of the transfers, and none is used twice.
#[derive(Default)]
struct Numbers {
    transfers: Vec<TransferId>,
    known: HashMap<TransferId, u64>,
    operations: HashMap<OperationId, u64>,
}

impl Numbers {
    fn transfer(&mut self, id: TransferId) -> u64 {
        let transfers = &mut self.transfers;
        *self.known.entry(id).or_insert_with(|| {
            transfers.push(id);
            transfers.len() as u64 - 1
        })
    }

    /// That of its first transfer.
    fn operation(&mut self, id: OperationId, transfer: u64) -> u64 {
        *self.operations.entry(id).or_insert(transfer)
    }

    fn find(&self, number: u64) -> Option<TransferId> {
        let index = usize::try_from(number).ok()?;
        self.transfers.get(index).copied()
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
    /// Opens the queue. This reads and writes files, so it needs a thread of its own.
    ///
    /// `is_again` says that this app had a queue already, which may need a moment to let go
    /// of the file.
    pub(crate) fn open(
        folder: &Path,
        folders: &Arc<dyn MacFolders>,
        passage: &Path,
        devices: &Arc<DeviceManager>,
        watch: Arc<DeviceWatch>,
        requests: Arc<Requests>,
        is_again: bool,
    ) -> Result<Arc<Self>, QueueOpenError> {
        let mut attempts = if is_again { 50 } else { 1 };
        let queue = loop {
            let folders = Arc::clone(folders);
            let opened = Queue::open(QueueOptions {
                app: QueueApp::Mac,
                folder: folder.to_owned(),
                devices: Arc::clone(devices),
                watch: Arc::clone(&watch),
                passage: Some(passage.to_owned()),
                // The folder of the queue is in "Application Support" of the app.
                history: ImportHistory::new(folder.parent().unwrap_or(folder)),
                access: Box::new(move |path| {
                    let number = folders.start(path.to_str()?.to_owned())?;
                    let folders = Arc::clone(&folders);
                    Some(Box::new(Access { folders, number }))
                }),
            });
            attempts -= 1;
            match opened {
                Err(QueueError::InUse) if attempts > 0 => {
                    thread::sleep(Duration::from_millis(100));
                }
                opened => break opened?,
            }
        };
        Ok(Arc::new(Self {
            queue,
            watch,
            manager: Arc::clone(devices),
            requests,
            searches: Searches::default(),
            numbers: Mutex::default(),
            latest: Mutex::default(),
        }))
    }

    /// Stops all transfers for now and waits until no device is used any more.
    pub(crate) async fn finish(&self) {
        self.stop();
        let mut last = 0;
        while let Some(snapshot) = self.queue.next(last).await {
            last = snapshot.revision;
        }
    }

    pub(crate) fn stop(&self) {
        self.searches.stop_all();
        self.queue.stop();
    }

    fn find(&self, numbers: &[u64]) -> Vec<TransferId> {
        let known = lock(&self.numbers);
        numbers.iter().filter_map(|n| known.find(*n)).collect()
    }

    /// What is new since the revision `after`. `shown` are the transfers that the reader
    /// knows, in their order.
    fn change(
        &self,
        snapshot: &Arc<QueueSnapshot>,
        after: u64,
        shown: &mut Vec<TransferId>,
    ) -> QueueChange {
        *lock(&self.latest) = Arc::clone(snapshot);
        let mut numbers = lock(&self.numbers);
        let mut left = snapshot.transfers.iter().map(|transfer| transfer.id);
        let mut next = left.next();
        let mut removed = Vec::new();
        // Both are in the same order.
        for id in shown.iter() {
            if next == Some(*id) {
                next = left.next();
            } else {
                removed.push(numbers.transfer(*id));
            }
        }
        shown.clear();
        shown.extend(snapshot.transfers.iter().map(|transfer| transfer.id));
        let new = snapshot.transfers.iter().filter(|t| t.revision > after);
        let transfers = new.map(|transfer| {
            let id = numbers.transfer(transfer.id);
            let operation = numbers.operation(transfer.operation, id);
            let question = transfer.question;
            let question = question.map(|q| Arc::new(TransferQuestion(transfer.id, q)));
            Transfer::new(id, operation, question, transfer)
        });
        QueueChange {
            transfers: transfers.collect(),
            removed,
            is_unsaved: snapshot.is_unsaved,
        }
    }
}

type Command = Box<dyn FnOnce(&Queue) + Send>;

/// Copies and moves files, and remembers what isn't finished. There is one for the app.
///
/// `CoreDevices::shut_down` stops it. Releasing this object doesn't.
///
/// Apart from `add`, the functions return at once, and carry out what they are asked in
/// the same order on another thread. The result is in one of the next changes. Numbers
/// of transfers that are gone are ignored.
#[derive(uniffi::Object)]
pub struct CoreQueue {
    inner: DropElsewhere<Arc<Inner>>,
    commands: mpsc::Sender<Command>,
}

impl CoreQueue {
    pub(crate) fn new(inner: Arc<Inner>) -> Result<Self, QueueOpenError> {
        let (commands, waiting) = mpsc::channel::<Command>();
        let worker = Arc::clone(&inner);
        thread::Builder::new()
            .name("ferry-queue-commands".into())
            .spawn(move || {
                for command in waiting {
                    // A mistake in one must not disable all buttons.
                    let _ = catch_unwind(AssertUnwindSafe(|| command(&worker.queue)));
                }
            })
            .map_err(|_| QueueOpenError::Internal)?;
        Ok(Self {
            inner: DropElsewhere::new(inner),
            commands,
        })
    }

    pub(crate) fn inner(&self) -> &Arc<Inner> {
        &self.inner
    }

    pub(crate) fn command(&self, command: impl FnOnce(&Queue) + Send + 'static) {
        // The thread ends only after this object.
        let _ = self.commands.send(Box::new(command));
    }

    fn command_for(&self, numbers: &[u64], command: fn(&Queue, &[TransferId])) {
        let transfers = self.inner.find(numbers);
        self.command(move |queue| command(queue, &transfers));
    }
}

#[uniffi::export]
impl CoreQueue {
    /// Where the damaged file of the queue is now, if it couldn't be read completely.
    /// Everything that could be read is paused then.
    #[must_use]
    pub fn damaged_file(&self) -> Option<String> {
        let path = self.inner.queue.damaged_file();
        path.map(|path| path.to_string_lossy().into_owned())
    }

    /// Follows the transfers, for one reader.
    #[must_use]
    pub fn updates(&self) -> CoreQueueUpdates {
        CoreQueueUpdates::new(&self.inner)
    }

    /// Adds transfers that belong together. They are saved when this returns.
    ///
    /// Nothing is replaced without a question.
    ///
    /// # Errors
    ///
    /// Returns why nothing was added.
    pub async fn add(&self, transfers: NewTransfers) -> Result<(), QueueAddError> {
        // The current state is there at once.
        let devices = self.inner.watch.next(0).await;
        let operation = transfers.on(devices.as_ref())?;
        let (sender, result) = oneshot::channel();
        self.command(move |queue| {
            let _ = sender.send(queue.add(operation));
        });
        result.await.map_err(|_| QueueAddError::Internal)??;
        Ok(())
    }

    /// Stops transfers until `resume`.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn pause(&self, transfers: Vec<u64>) {
        self.command_for(&transfers, Queue::pause);
    }

    /// Continues paused transfers.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn resume(&self, transfers: Vec<u64>) {
        self.command_for(&transfers, Queue::resume);
    }

    /// Ends transfers for good. Finished copies stay, and so do the originals.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn cancel(&self, transfers: Vec<u64>) {
        self.command_for(&transfers, Queue::cancel);
    }

    /// Tries again what has failed, or whether an earlier copy can be looked up now.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn retry(&self, transfers: Vec<u64>) {
        self.command_for(&transfers, Queue::retry);
    }

    /// Takes finished transfers off the list.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn clear(&self, transfers: Vec<u64>) {
        self.command_for(&transfers, Queue::clear);
    }

    /// Answers the questions that the user saw, and no others.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn decide(&self, questions: Vec<Arc<TransferQuestion>>, answer: Answer) {
        let questions: Vec<_> = questions.iter().map(|q| (q.0, q.1)).collect();
        self.command(move |queue| queue.decide(&questions, answer.into()));
    }

    /// What has become of the files of a transfer, as of the latest change that was read.
    #[must_use]
    pub fn details(&self, transfer: u64) -> Option<TransferDetails> {
        let id = lock(&self.inner.numbers).find(transfer)?;
        let snapshot = Arc::clone(&lock(&self.inner.latest));
        let found = snapshot.transfers.iter().find(|t| t.id == id)?;
        Some(found.outcome.as_ref().into())
    }
}

/// The changes of the queue for one reader.
#[derive(uniffi::Object)]
pub struct CoreQueueUpdates {
    inner: DropElsewhere<Arc<Inner>>,
    /// Locked while someone waits, so a second caller gets the change after that.
    changes: lock::Mutex<Abortable<BoxStream<'static, QueueChange>>>,
    end: AbortHandle,
}

impl CoreQueueUpdates {
    fn new(inner: &Arc<Inner>) -> Self {
        let first = (Arc::clone(inner), 0, Vec::new());
        let changes = stream::unfold(first, async |(inner, last, mut shown)| {
            let snapshot = inner.queue.next(last).await?;
            let change = inner.change(&snapshot, last, &mut shown);
            Some((change, (inner, snapshot.revision, shown)))
        });
        let (changes, end) = stream::abortable(changes.boxed());
        Self {
            inner: DropElsewhere::new(Arc::clone(inner)),
            changes: lock::Mutex::new(changes),
            end,
        }
    }
}

#[uniffi::export]
impl CoreQueueUpdates {
    /// Waits for the next change, at most five times a second. The first one has all
    /// transfers. Returns `None` after `cancel`, or when the app quits.
    ///
    /// This only waits, so it needs no thread and can be cancelled at any time.
    ///
    /// # Errors
    ///
    /// Returns `Internal` if the queue stopped because of a mistake in Freight Commander. Open it
    /// again then.
    pub async fn next(&self) -> Result<Option<QueueChange>, DeviceError> {
        let change = self.changes.lock().await.next().await;
        let has_failed = || self.inner.queue.has_failed() || self.inner.watch.has_failed();
        if change.is_none() && !self.end.is_aborted() && has_failed() {
            return Err(DeviceError::Internal);
        }
        Ok(change)
    }

    /// Ends the waiting of this reader, now and in future. The queue goes on.
    pub fn cancel(&self) {
        self.end.abort();
    }
}
