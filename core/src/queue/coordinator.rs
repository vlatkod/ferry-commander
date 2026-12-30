// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Follows the devices, starts a thread for each one that has something to do, and tells
//! the apps what has changed.

use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use super::board::{Board, Unremembered};
use super::journal::Journal;
use super::{FolderAccess, QueueApp, QueueError, QueueSnapshot, worker};
use crate::import::{HistoryError, ImportHistory, SamePhone};
use crate::watch::Alarm;
use crate::{DeviceId, DeviceManager, DeviceSnapshot, DeviceWatch};

/// At most five snapshots a second.
pub(super) const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(200);

/// How long to wait if a thread can't be started.
const RETRY: Duration = Duration::from_secs(1);

/// How long a device is left alone after its first problem.
pub(super) const REST: Duration = Duration::from_secs(1);

/// How long to wait if nothing happens. Whatever does happen rings the alarm.
const IDLE: Duration = Duration::from_mins(1);

/// So many transfers are added to the import history at once. New ones begin in between.
const REMEMBER: usize = if cfg!(test) { 2 } else { 500 };

/// Where the queue learns about devices.
pub(super) trait Source: Send + Sync {
    /// See [`DeviceWatch::next`].
    fn poll_next(&self, after: u64, context: &mut Context<'_>) -> Poll<Option<DeviceSnapshot>>;

    /// See [`DeviceWatch::check_now`].
    fn check_now(&self) -> u64;
}

impl Source for Arc<DeviceWatch> {
    fn poll_next(&self, after: u64, context: &mut Context<'_>) -> Poll<Option<DeviceSnapshot>> {
        pin!(self.next(after)).poll(context)
    }

    fn check_now(&self) -> u64 {
        DeviceWatch::check_now(self)
    }
}

pub(super) struct Settings {
    pub(super) folder: PathBuf,
    pub(super) app: QueueApp,
    pub(super) manager: Arc<DeviceManager>,
    pub(super) source: Box<dyn Source>,
    pub(super) access: FolderAccess,
    pub(super) passage: Option<PathBuf>,
    pub(super) history: ImportHistory,
    pub(super) interval: Duration,
    /// How long a device is left alone after its first problem.
    pub(super) rest: Duration,
    #[cfg(test)]
    pub(super) hooks: crate::steps::Hooks,
}

/// What the threads and the [`Queue`](super::Queue) share.
pub(super) struct Shared {
    board: Mutex<Board>,
    news: Mutex<News>,
    pub(super) alarm: Arc<Alarm>,
    pub(super) manager: Arc<DeviceManager>,
    pub(super) source: Box<dyn Source>,
    pub(super) access: FolderAccess,
    pub(super) history: ImportHistory,
    /// Held from reading or saving what the owners of phones say until it is followed. Otherwise
    /// an earlier answer could undo a later one.
    answers: Mutex<()>,
    interval: Duration,
    pub(super) damaged: Option<PathBuf>,
    #[cfg(test)]
    hooks: crate::steps::Hooks,
}

/// What the readers see. Never locked while something is saved.
pub(super) struct News {
    pub(super) latest: Arc<QueueSnapshot>,
    pub(super) readers: Vec<Waker>,
    pub(super) has_ended: bool,
    pub(super) has_failed: bool,
}

impl Shared {
    pub(super) fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn news(&self) -> MutexGuard<'_, News> {
        self.news.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes something and lets the coordinator see to the rest.
    pub(super) fn change<T>(&self, change: impl FnOnce(&mut Board) -> T) -> T {
        #[cfg(test)]
        self.hooks.clone().install();
        let result = change(&mut self.board());
        self.alarm.ring();
        result
    }

    /// Adds the photo of a transfer to the history, if it was imported. If that doesn't work,
    /// the coordinator tries it again.
    pub(super) fn remember_photo(&self, id: u64) {
        let photo = self.board().unremembered(id);
        self.remember(photo.as_slice());
    }

    /// Adds photos that were imported to the history, but not all at once, because the
    /// caller has other things to do. Returns whether there are more.
    fn remember_some_photos(&self) -> bool {
        let photos = self.board().all_unremembered(REMEMBER);
        let is_full = photos.len() == REMEMBER;
        self.remember(&photos) && is_full
    }

    fn remember(&self, photos: &[Unremembered]) -> bool {
        if photos.is_empty() {
            return true;
        }
        let all = photos.iter().flat_map(|transfer| {
            let photos = transfer.photos.iter();
            photos.map(|photo| (&transfer.place, photo))
        });
        // Not while the board is locked: another app can use the history.
        let is_added = self.history.add_all(&all.collect::<Vec<_>>()).is_ok();
        if is_added {
            let ids: Vec<_> = photos.iter().map(|transfer| transfer.id).collect();
            self.board().set_remembered(&ids);
        }
        is_added
    }

    /// Follows what the owners of paired phones have said, also with another app. Without the
    /// history, every connection is a phone of its own, and nothing gets lost.
    pub(super) fn follow_answers(&self) {
        let _one = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        let Ok(answers) = self.history.same_phones() else {
            return;
        };
        for (paired, answer) in &answers {
            self.follow_answer(paired, answer);
        }
        let known = self.board().paired_as_one();
        for paired in known {
            if !answers.iter().any(|(answered, _)| *answered == paired) {
                self.follow_answer(&paired, &SamePhone::Unknown);
            }
        }
        // Some can have been taken back while the app wasn't open.
        self.change(Board::answers_changed);
    }

    /// Saves what the owner of a paired phone says, and follows it.
    pub(super) fn answer(&self, paired: &DeviceId, answer: &SamePhone) -> Result<(), HistoryError> {
        let _one = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        self.history.set_same_phone(paired, answer)?;
        self.follow_answer(paired, answer);
        Ok(())
    }

    fn follow_answer(&self, paired: &DeviceId, answer: &SamePhone) {
        let known = self.board().same_as(paired).cloned();
        match answer {
            SamePhone::Yes { cable, .. } if known.as_ref() == Some(cable) => {}
            SamePhone::Yes { cable, .. } => {
                if self.manager.treat_as_one(paired, cable) {
                    self.change(|board| board.treat_as_one(paired, cable));
                }
            }
            SamePhone::No | SamePhone::Unknown => {
                self.manager.treat_as_two(paired);
                self.change(|board| board.treat_as_two(paired));
            }
        }
    }

    pub(super) fn stop(&self) {
        self.change(Board::quit);
    }

    /// Changes what the readers see and wakes them.
    fn tell(&self, change: impl FnOnce(&mut News)) {
        let readers = {
            let mut news = self.news();
            change(&mut news);
            std::mem::take(&mut news.readers)
        };
        readers.into_iter().for_each(Waker::wake);
    }
}

pub(super) fn start(settings: Settings) -> Result<Arc<Shared>, QueueError> {
    #[cfg(test)]
    settings.hooks.clone().install();
    let (journal, mut loaded) = Journal::open(&settings.folder, settings.app.file_name())?;
    let damaged = loaded.damaged.clone();
    loaded.records.shrink_to_fit();
    let mut board = Board::new(
        journal,
        loaded,
        settings.app,
        settings.rest,
        settings.passage,
    );
    let first = board.snapshot(Duration::ZERO).unwrap_or_default();
    let shared = Arc::new(Shared {
        board: Mutex::new(board),
        news: Mutex::new(News {
            latest: Arc::new(first),
            readers: Vec::new(),
            has_ended: false,
            has_failed: false,
        }),
        alarm: Arc::default(),
        manager: settings.manager,
        source: settings.source,
        access: settings.access,
        history: settings.history,
        answers: Mutex::default(),
        interval: settings.interval,
        damaged,
        #[cfg(test)]
        hooks: settings.hooks,
    });
    let thread = Arc::clone(&shared);
    thread::Builder::new()
        .name("ferry-queue".into())
        .spawn(move || run(&thread))
        .map_err(|error| QueueError::disk(&error))?;
    Ok(shared)
}

/// Tells the readers that the queue has ended, even if it panicked.
struct End<'a>(&'a Shared);

impl Drop for End<'_> {
    fn drop(&mut self) {
        let has_failed = thread::panicking();
        {
            let mut board = self.0.board();
            board.quit();
            if !has_failed {
                board.end();
            }
        }
        self.0.tell(|news| {
            news.has_ended = true;
            news.has_failed = has_failed;
        });
    }
}

fn run(shared: &Arc<Shared>) {
    let _end = End(shared);
    #[cfg(test)]
    shared.hooks.clone().install();
    let _ = shared.alarm.thread.set(thread::current());
    let waker = Waker::from(Arc::clone(&shared.alarm));
    let mut context = Context::from_waker(&waker);
    let start = Instant::now();
    let mut devices = Some(0);
    let mut told_at: Option<Duration> = None;
    let mut remember_at = start;
    shared.follow_answers();
    loop {
        // The watch has all changes in its latest snapshot, so one look is enough.
        if let Some(after) = devices
            && let Poll::Ready(snapshot) = shared.source.poll_next(after, &mut context)
        {
            devices = snapshot.as_ref().map(|snapshot| snapshot.revision);
            shared.board().update_devices(snapshot.as_ref());
            // Asks again for the next one.
            shared.alarm.ring();
        }

        // Those from before a restart, and those for which it didn't work.
        if remember_at <= Instant::now() {
            if shared.remember_some_photos() {
                shared.alarm.ring();
            } else {
                remember_at = Instant::now() + IDLE;
            }
        }

        let rest = shared.board().wake(Instant::now());
        let mut wait = rest.map_or(IDLE, |rest| rest.min(IDLE));
        for device in shared.board().take_wanted() {
            let worker = Arc::clone(shared);
            let started = thread::Builder::new().name("ferry-copy".into()).spawn({
                let device = device.clone();
                move || {
                    #[cfg(test)]
                    worker.hooks.clone().install();
                    worker::work(&worker, &device);
                }
            });
            if started.is_err() {
                shared.board().release(&device);
                wait = wait.min(RETRY);
            }
        }
        if shared.board().has_quit() {
            return;
        }

        let now = start.elapsed();
        let next = told_at.map_or(Duration::ZERO, |at| at + shared.interval);
        if now >= next {
            let snapshot = shared.board().snapshot(now);
            if let Some(snapshot) = snapshot {
                told_at = Some(now);
                shared.tell(|news| news.latest = Arc::new(snapshot));
            }
        } else if shared.board().has_news() {
            wait = wait.min(next.saturating_sub(now));
        }
        shared.alarm.wait(wait);
    }
}
