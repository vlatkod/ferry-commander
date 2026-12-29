// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Previews of files on a device, without copying them first. Not to be confused with
//! `preview.rs`, which says what a copy would do.
//!
//! The cheapest useful preview comes first: from the [cache], then the thumbnail that the
//! device has, then the start of the file, then the whole file if it is small.
//!
//! One thread for each device asks for everything, one small request after another, so there
//! is never more than one on its way. Whatever nobody waits for any more is dropped before
//! the next one begins. A running request is never abandoned, because some phones then stop
//! answering. Its size is limited instead. The [board] decides what comes next, and how much
//! of the time during a copy previews may use.
//!
//! The core doesn't decode anything. What it hands out comes from the device and is
//! untrusted.

use std::collections::VecDeque;
use std::fmt;
use std::future::poll_fn;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use crate::watch::Alarm;
use crate::{DateTime, DevicePath, Error, Session, StorageId};

mod board;
mod cache;
mod stream;
mod worker;

use board::{Board, Pace};
pub use cache::PreviewFile;
use cache::{Cache, CacheError};
pub use stream::{MediaStream, StreamError};

const MIB: u64 = 1024 * 1024;

/// Android's are far smaller.
const MAX_THUMBNAIL: usize = 2 * 1024 * 1024;

/// How much is read from the start of a photo.
const START: u32 = 256 * 1024;

/// What a [`Previews`] can be told in tests.
#[derive(Clone)]
struct Settings {
    /// How long somebody has to wait for a preview before the device is asked. A selection
    /// that moves on faster costs nothing.
    settle: Duration,
    pace: Pace,
    /// Limits of the cache for small previews and for whole files.
    limits: (u64, u64),
    /// See [`Cache::new`].
    reserve: u64,
    /// The largest file that is loaded without being asked for, on USB 2 and on anything
    /// faster.
    automatic: (u64, u64),
}

// Starting guesses, to be tuned with real phones.
impl Default for Settings {
    fn default() -> Self {
        Self {
            settle: Duration::from_millis(150),
            pace: Pace::default(),
            limits: (200 * MIB, 2048 * MIB),
            reserve: 512 * MIB,
            automatic: (25 * MIB, 100 * MIB),
        }
    }
}

/// Loads previews and keeps them in a cache. Create one for the whole app.
///
/// It works on threads of its own. Nothing here blocks except [`clear`](Self::clear).
pub struct Previews(Arc<Shared>);

/// The file to show, as a listing described it. If it is another one by now, its preview
/// fails with [`Error::Changed`].
#[derive(Clone, PartialEq, Eq)]
pub struct PreviewSource {
    /// Where the file is.
    pub storage: StorageId,
    /// Its path.
    pub path: DevicePath,
    /// Its size in bytes.
    pub size: u64,
    /// Its date. Without one, nothing is kept for the next time.
    pub modified: Option<DateTime>,
}

/// How good a preview has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// Something small, for a list. The whole file is never loaded.
    Thumbnail,
    /// The whole file if it is small enough, and something small until then. For the
    /// selected file, if macOS can show files of its kind.
    Best,
    /// The whole file, whatever its size, because the user has asked for it.
    File,
}

/// Something that can be shown.
#[derive(Clone)]
pub enum Preview {
    /// A small picture that the device has made. It begins like a picture, but the rest is
    /// not checked.
    Thumbnail(Arc<[u8]>),
    /// The start of a photo, which may have a small picture in it.
    Start {
        /// The bytes.
        bytes: Arc<[u8]>,
        /// These are all bytes of the file.
        is_whole: bool,
    },
    /// The whole file.
    File(Arc<PreviewFile>),
}

/// How far a preview is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewState {
    /// It is on its way, or a better one is.
    Loading {
        /// Nothing arrives until a file has been sent to the device, which can take minutes.
        waits_for_copy: bool,
    },
    /// There won't be a better one.
    Ready,
    /// There is nothing that is as good as wanted. There may still be a smaller preview.
    Unavailable(PreviewLack),
    /// Something went wrong. There may still be a smaller preview.
    Failed(PreviewError),
}

impl PreviewState {
    /// Whether nothing will change any more.
    #[must_use]
    pub fn is_final(&self) -> bool {
        !matches!(self, Self::Loading { .. })
    }
}

/// Why there is no preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewLack {
    /// The device has no thumbnail, and the start of the file wouldn't help, or it is empty.
    Nothing,
    /// The file is larger than `limit` bytes. If this was [`Wanted::Best`], the user can still
    /// ask for the [`File`](Wanted::File). Otherwise it doesn't fit into the cache.
    TooLarge {
        /// The largest size.
        limit: u64,
    },
    /// The device can only read whole files, which would keep it busy. The file has to be
    /// copied.
    WholeFilesOnly,
}

/// Why a preview failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PreviewError {
    /// The device had a problem. After [`Error::Changed`], the file isn't the one from the
    /// listing any more.
    #[error("{0}")]
    Device(#[from] Error),
    /// The Mac has too little free space.
    #[error("not enough space")]
    NoSpace,
    /// Any other problem on the Mac.
    #[error("disk error: {detail}")]
    Disk {
        /// Technical detail for logs. It has no names in it.
        detail: String,
    },
    /// A mistake in Freight Commander itself.
    #[error("internal error")]
    Internal,
}

impl From<CacheError> for PreviewError {
    fn from(error: CacheError) -> Self {
        match error {
            CacheError::NoSpace => Self::NoSpace,
            CacheError::Disk(detail) => Self::Disk { detail },
        }
    }
}

/// What there is at one moment.
#[derive(Debug, Clone)]
pub struct PreviewSnapshot {
    /// Different for each snapshot of a request.
    pub revision: u64,
    /// The best preview so far.
    pub preview: Option<Preview>,
    /// Whether there will be more.
    pub state: PreviewState,
}

impl Previews {
    /// `folder` is the app's folder for caches. Nothing is written until there is something
    /// to keep. If that is impossible, only previews of whole files fail.
    #[must_use]
    pub fn new(folder: &Path) -> Self {
        Self::with_settings(folder, Settings::default())
    }

    fn with_settings(folder: &Path, settings: Settings) -> Self {
        Self(Arc::new(Shared {
            cache: Cache::new(folder, settings.limits, settings.reserve),
            settings,
            state: Mutex::default(),
        }))
    }

    /// Asks for a preview. Drop the result as soon as nobody looks at it any more, for example
    /// when the selection changes.
    pub fn request(
        &self,
        session: &Arc<Session>,
        source: PreviewSource,
        wanted: Wanted,
    ) -> PreviewRequest {
        let slot = Arc::new(Slot {
            session: Arc::clone(session),
            source,
            wanted,
            asked: Instant::now(),
            is_cancelled: AtomicBool::new(false),
            news: Mutex::new(News {
                revision: 1,
                preview: None,
                state: None,
                readers: Vec::new(),
            }),
        });
        worker::look_up(&self.0, Arc::clone(&slot));
        PreviewRequest {
            slot,
            shared: Arc::clone(&self.0),
        }
    }

    /// Reads parts of a file for a player. Copies let others in more often for as long as the
    /// result is open, so [close](MediaStream::close) it with the player.
    pub fn stream(&self, session: &Arc<Session>, source: PreviewSource) -> MediaStream {
        MediaStream::new(Arc::clone(&self.0), Arc::clone(session), source)
    }

    /// Deletes everything in the cache, also what is being shown. What is still being loaded
    /// is kept.
    ///
    /// This blocks the thread until it is done.
    ///
    /// # Errors
    ///
    /// Returns an error if something is left.
    pub fn clear(&self) -> Result<(), PreviewError> {
        Ok(self.0.cache.clear()?)
    }

    /// Cancels all requests, now and in future. Doesn't wait: see [`stopped`](Self::stopped).
    pub fn stop(&self) {
        self.0.stop();
    }

    /// After [`stop`](Self::stop), waits until no device is used any more. That takes as long
    /// as the one request that is running. Dropping the future is safe.
    pub async fn stopped(&self) {
        poll_fn(|context| {
            let mut state = self.0.state();
            if state.threads == 0 {
                return Poll::Ready(());
            }
            state.waiting.push(context.waker().clone());
            Poll::Pending
        })
        .await;
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        self.stop();
    }
}

impl fmt::Debug for Previews {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Previews")
    }
}

/// Somebody waits for a preview, until this is dropped or [cancelled](Self::cancel).
pub struct PreviewRequest {
    slot: Arc<Slot>,
    shared: Arc<Shared>,
}

impl PreviewRequest {
    /// What there is right now.
    #[must_use]
    pub fn snapshot(&self) -> PreviewSnapshot {
        self.slot.snapshot()
    }

    /// Returns what there is as soon as its revision isn't `after`. So 0 returns it at once,
    /// and the revision of the last snapshot waits for the next change. Changes that happen
    /// between two calls are combined, and dropping the future is safe.
    ///
    /// Returns `None` if nothing will change any more, or after [`cancel`](Self::cancel).
    pub async fn next(&self, after: u64) -> Option<PreviewSnapshot> {
        let mut listener = self.slot.session.traffic.listen();
        poll_fn(|context| {
            let waker = context.waker();
            listener.wake_later(waker);
            {
                let mut news = self.slot.news();
                if !news.readers.iter().any(|known| known.will_wake(waker)) {
                    news.readers.push(waker.clone());
                }
            }
            if self.slot.is_cancelled() {
                return Poll::Ready(None);
            }
            let snapshot = self.slot.snapshot();
            if snapshot.revision != after {
                Poll::Ready(Some(snapshot))
            } else if snapshot.state.is_final() {
                Poll::Ready(None)
            } else {
                Poll::Pending
            }
        })
        .await
    }

    /// Nobody waits for it any more. If the device hasn't been asked yet, it never will.
    pub fn cancel(&self) {
        self.slot.cancel();
        self.shared.ring(&self.slot.session);
    }
}

impl Drop for PreviewRequest {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl fmt::Debug for PreviewRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PreviewRequest")
    }
}

// Private pictures and names don't belong into a log.
impl fmt::Debug for Preview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Thumbnail(_) => "Thumbnail",
            Self::Start { .. } => "Start",
            Self::File(_) => "File",
        })
    }
}

impl fmt::Debug for PreviewSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PreviewSource")
    }
}

/// One request, shared by whoever waits and whoever works.
struct Slot {
    session: Arc<Session>,
    source: PreviewSource,
    wanted: Wanted,
    asked: Instant,
    is_cancelled: AtomicBool,
    news: Mutex<News>,
}

struct News {
    revision: u64,
    preview: Option<Preview>,
    /// `None` while something is on its way.
    state: Option<PreviewState>,
    readers: Vec<Waker>,
}

impl Slot {
    fn news(&self) -> MutexGuard<'_, News> {
        self.news.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_cancelled(&self) -> bool {
        self.is_cancelled.load(Ordering::Acquire)
    }

    fn cancel(&self) {
        self.is_cancelled.store(true, Ordering::Release);
        self.tell(|_| {});
    }

    fn snapshot(&self) -> PreviewSnapshot {
        let news = self.news();
        let waits_for_copy = news.state.is_none() && self.session.traffic.is_held();
        PreviewSnapshot {
            // So it also changes when the waiting begins or ends.
            revision: news.revision * 2 + u64::from(waits_for_copy),
            preview: news.preview.clone(),
            state: news
                .state
                .clone()
                .unwrap_or(PreviewState::Loading { waits_for_copy }),
        }
    }

    fn show(&self, preview: Preview) {
        self.tell(|news| news.preview = Some(preview));
    }

    /// Says how it ended. Only the first time counts.
    fn end(&self, state: PreviewState) {
        self.tell(|news| {
            news.state.get_or_insert(state);
        });
    }

    fn tell(&self, change: impl FnOnce(&mut News)) {
        let readers = {
            let mut news = self.news();
            change(&mut news);
            news.revision += 1;
            std::mem::take(&mut news.readers)
        };
        readers.into_iter().for_each(Waker::wake);
    }
}

struct Shared {
    cache: Cache,
    settings: Settings,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    is_stopped: bool,
    /// Not looked for in the cache yet.
    new: VecDeque<Arc<Slot>>,
    /// Whether a thread takes care of these.
    is_looking: bool,
    /// The one that is looked for right now.
    looking_for: Option<Arc<Slot>>,
    /// The devices with something to do. Each has a thread.
    devices: Vec<Device>,
    threads: usize,
    /// Whoever waits for the last thread to end.
    waiting: Vec<Waker>,
}

struct Device {
    session: Arc<Session>,
    board: Board,
    /// The one that is with the device, or was a moment ago. It isn't on the board.
    current: Option<Arc<Slot>>,
    alarm: Arc<Alarm>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets the thread of a device look what has changed.
    fn ring(&self, session: &Arc<Session>) {
        if let Some(device) = self.state().device(session) {
            device.alarm.ring();
        }
    }

    fn stop(&self) {
        let mut state = self.state();
        state.is_stopped = true;
        let mut slots: Vec<_> = state.new.drain(..).collect();
        slots.extend(state.looking_for.clone());
        for device in &mut state.devices {
            slots.extend(device.board.take());
            slots.extend(device.current.clone());
            device.alarm.ring();
        }
        drop(state);
        for slot in slots {
            slot.cancel();
        }
    }
}

impl State {
    fn device(&mut self, session: &Arc<Session>) -> Option<&mut Device> {
        let mut devices = self.devices.iter_mut();
        devices.find(|device| Arc::ptr_eq(&device.session, session))
    }

    fn end(&mut self, session: &Arc<Session>) {
        self.devices
            .retain(|device| !Arc::ptr_eq(&device.session, session));
    }
}

#[cfg(test)]
mod tests;
