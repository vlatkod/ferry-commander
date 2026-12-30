// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The threads that look into the cache and ask the devices.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::task::Waker;
use std::thread;
use std::time::{Duration, Instant};

use futures_executor::block_on;

use super::board::{Board, Job, Next, Stage};
use super::cache::{Key, Kind, extension};
use super::stream::BLOCK;
use super::{
    Device, MAX_THUMBNAIL, Preview, PreviewError, PreviewLack, PreviewState, START, Shared, Slot,
    State, Wanted,
};
use crate::session::{Folder, Seen};
use crate::transport::Small;
use crate::watch::Alarm;
use crate::{DevicePath, EntryKind, Error, Session};

/// How long to wait if nothing happens. Whatever does happen rings the alarm.
const IDLE: Duration = Duration::from_mins(1);

/// How long others are let in first, and how often to look. A listing makes many requests, so
/// the device has to be free for longer than it takes to make the next one.
const OTHERS_FIRST: Duration = Duration::from_millis(500);
const LOOK_AGAIN: Duration = Duration::from_millis(2);
const QUIET: Duration = Duration::from_millis(5);

/// When to ask again for a thumbnail that isn't ready yet: soon at first, then less often.
const NOT_YET: Duration = Duration::from_millis(200);
const NOT_YET_LATER: Duration = Duration::from_secs(1);

/// How long to do that. The device makes one after the other, so this one can be quick and still
/// wait for a slow one. For most photos there is another way. For others this is longer than a
/// phone keeps trying to make one before it goes on with the next.
const PATIENCE_PHOTO: Duration = Duration::from_secs(10);
const PATIENCE: Duration = Duration::from_secs(90);

/// Photos that usually have a small picture near their start.
const WITH_PICTURE: [&str; 17] = [
    "jpg", "jpeg", "heic", "heif", "hif", "avif", "dng", "tif", "tiff", "cr2", "cr3", "nef", "arw",
    "orf", "rw2", "raf", "pef",
];

/// Pictures that have none, so only a small one is worth reading.
const PLAIN: [&str; 4] = ["png", "gif", "webp", "bmp"];

/// Counts a thread for as long as it runs, also if it panics.
struct Thread(Arc<Shared>);

impl Drop for Thread {
    fn drop(&mut self) {
        let waiting = {
            let mut state = self.0.state();
            state.threads -= 1;
            if state.threads > 0 {
                return;
            }
            std::mem::take(&mut state.waiting)
        };
        waiting.into_iter().for_each(Waker::wake);
    }
}

fn spawn(
    shared: &Arc<Shared>,
    state: &mut State,
    name: &str,
    run: impl FnOnce(&Arc<Shared>) + Send + 'static,
) -> bool {
    let thread = Arc::clone(shared);
    let spawned = thread::Builder::new().name(name.into()).spawn(move || {
        let thread = Thread(thread);
        run(&thread.0);
    });
    // The thread can't end before this: the caller holds the lock on the state.
    state.threads += usize::from(spawned.is_ok());
    spawned.is_ok()
}

/// Runs something that must not take others down with it.
fn guarded(slot: &Slot, run: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(run)).is_err() {
        slot.end(PreviewState::Failed(PreviewError::Internal));
    }
}

/// Begins with a new request.
pub(super) fn look_up(shared: &Arc<Shared>, slot: Arc<Slot>) {
    let mut state = shared.state();
    if state.is_stopped {
        slot.cancel();
        return;
    }
    state.new.push_back(slot);
    if !state.is_looking {
        state.is_looking = spawn(shared, &mut state, "ferry-preview-cache", |shared| {
            loop {
                let slot = {
                    let mut state = shared.state();
                    state.looking_for = state.new.pop_front();
                    let Some(slot) = state.looking_for.clone() else {
                        state.is_looking = false;
                        return;
                    };
                    slot
                };
                guarded(&slot, || look_for(shared, &slot));
            }
        });
        if !state.is_looking {
            give_up(state.new.drain(..));
        }
    }
}

/// There are no more threads.
fn give_up(slots: impl Iterator<Item = Arc<Slot>>) {
    slots.for_each(|slot| slot.end(PreviewState::Failed(PreviewError::Internal)));
}

/// Looks for one file in the cache, and passes it on if there is something better.
fn look_for(shared: &Arc<Shared>, slot: &Arc<Slot>) {
    if slot.is_cancelled() {
        return;
    }
    shared.cache.tidy();
    if slot.source.size == 0 {
        slot.end(PreviewState::Unavailable(PreviewLack::Nothing));
        return;
    }
    let key = Key::new(&slot.session, &slot.source);
    let cache = &shared.cache;
    if slot.wanted != Wanted::Thumbnail {
        let is_unwanted = || slot.is_cancelled();
        if let Some(file) = cache.file(&key, &extension(name(&slot.source.path)), &is_unwanted) {
            slot.show(Preview::File(Arc::new(file)));
            slot.end(PreviewState::Ready);
            return;
        }
    }
    let stage = if let Some(bytes) = cache.small(&key, Kind::Thumbnail) {
        slot.show(Preview::Thumbnail(bytes.into()));
        improve(shared, slot, true)
    } else if let Some(bytes) = cache.small(&key, Kind::Start) {
        slot.show(start(slot, bytes));
        improve(shared, slot, true)
    } else {
        Some(Stage::Thumbnail)
    };
    if let Some(stage) = stage {
        ask(shared, slot, key, stage);
    }
}

/// Puts a request on the board of its device, and starts a thread for that if necessary.
pub(super) fn ask(shared: &Arc<Shared>, slot: &Arc<Slot>, key: Key, stage: Stage) {
    // A player has already waited for as long as it could.
    let settle = match stage {
        Stage::Part(..) => Duration::ZERO,
        _ => shared.settings.settle,
    };
    let job = Job {
        slot: Arc::clone(slot),
        key,
        stage,
        due: slot.asked + settle,
        waits_since: None,
    };
    let mut all = shared.state();
    if all.is_stopped {
        slot.cancel();
        return;
    }
    if let Some(device) = all.device(&slot.session) {
        device.board.add(job);
        device.alarm.ring();
        return;
    }
    let alarm = Arc::<Alarm>::default();
    let mut board = Board::new(shared.settings.pace.clone());
    board.add(job);
    all.devices.push(Device {
        session: Arc::clone(&slot.session),
        board,
        current: None,
        alarm: Arc::clone(&alarm),
    });
    let session = Arc::clone(&slot.session);
    let is_started = spawn(shared, &mut all, "ferry-preview", move |shared| {
        let _ = alarm.thread.set(thread::current());
        work(shared, &session, &alarm);
    });
    if !is_started && let Some(mut device) = all.devices.pop() {
        give_up(device.board.take().into_iter());
    }
}

/// What to do after a small preview was found, or not. Ends the request if that was all.
fn improve(shared: &Shared, slot: &Slot, has_preview: bool) -> Option<Stage> {
    let lack = match slot.wanted {
        Wanted::Thumbnail if has_preview => {
            slot.end(PreviewState::Ready);
            return None;
        }
        Wanted::Thumbnail => PreviewLack::Nothing,
        Wanted::Best | Wanted::File => {
            let (usb_2, usb_3) = shared.settings.automatic;
            let mut limit = shared.cache.largest_file();
            if slot.wanted == Wanted::Best {
                limit = limit.min(if slot.session.is_fast() { usb_3 } else { usb_2 });
            }
            if slot.source.size <= limit {
                return Some(Stage::File(None));
            }
            PreviewLack::TooLarge { limit }
        }
    };
    slot.end(PreviewState::Unavailable(lack));
    None
}

/// Takes care of one device until there is nothing left to do.
fn work(shared: &Arc<Shared>, session: &Arc<Session>, alarm: &Arc<Alarm>) {
    let waker = Waker::from(Arc::clone(alarm));
    let mut listener = session.traffic.listen();
    loop {
        listener.wake_later(&waker);
        let (is_copying, is_held) = (session.traffic.is_copying(), session.traffic.is_held());
        let (next, part) = {
            let mut state = shared.state();
            let is_stopped = state.is_stopped;
            let Some(device) = state.device(session) else {
                return;
            };
            // Whoever has got a preview decides how long it is kept.
            device.current = None;
            if is_stopped {
                let slots = device.board.take();
                state.end(session);
                drop(state);
                for slot in slots {
                    slot.cancel();
                }
                return;
            }
            let now = Instant::now();
            let next = device.board.next(now, is_copying, is_held);
            let is_playing = matches!(&next, Next::Run(job) if job.is_part());
            let part = device.board.part(now, is_copying, is_playing);
            if let Next::Run(job) = &next {
                device.current = Some(Arc::clone(&job.slot));
            }
            // A player asks for one part after another. In between, the board has to remember
            // the turn and the speed.
            let is_playing = session.is_playing() && session.is_open();
            if matches!(next, Next::End) && !is_playing {
                // Under the same lock, so that a new request can't get lost.
                state.end(session);
                return;
            }
            (next, part)
        };
        let mut job = match next {
            Next::Run(job) => job,
            Next::Wait(time) => {
                alarm.wait(time);
                continue;
            }
            Next::Sleep | Next::End => {
                alarm.wait(IDLE);
                continue;
            }
        };
        let slot = Arc::clone(&job.slot);
        let is_part = job.is_part();
        if !is_copying {
            let_others_in(session, &slot);
        }
        guarded(&slot, || {
            let mut step = Step {
                shared,
                session,
                began: None,
                first: None,
                part,
                speed: None,
                untimed: None,
            };
            let next = block_on(step.take(&mut job));
            let (began, first) = (step.began, step.first);
            let (speed, untimed) = (step.speed, step.untimed);
            let mut state = shared.state();
            let Some(device) = state.device(session) else {
                return;
            };
            let now = Instant::now();
            if let Some(began) = began {
                device.board.ran(began, first.unwrap_or(now), now, is_part);
            }
            if let Some((bytes, time)) = speed {
                device.board.learn(bytes, time);
            } else if let Some(bytes) = untimed {
                device.board.could_not_learn(bytes);
            }
            match next {
                Ok(Some(next)) => {
                    job.stage = next;
                    device.board.add(*job);
                }
                Ok(None) => {}
                Err(error) => slot.end(PreviewState::Failed(error)),
            }
        });
    }
}

/// Waits until nobody else uses the device, but not for ever. The lock in `mtp-rs` isn't
/// fair, so one preview after another could keep a listing waiting.
fn let_others_in(session: &Session, slot: &Slot) {
    let start = Instant::now();
    let mut quiet = session.is_asked().then_some(None);
    while let Some(since) = &mut quiet
        && start.elapsed() < OTHERS_FIRST
        && !slot.is_cancelled()
    {
        if session.is_asked() {
            *since = None;
        } else if since.get_or_insert_with(Instant::now).elapsed() >= QUIET {
            return;
        }
        thread::sleep(LOOK_AGAIN);
    }
}

/// One turn of one request.
struct Step<'a> {
    shared: &'a Shared,
    session: &'a Arc<Session>,
    /// When it asked the device first, if it did.
    began: Option<Instant>,
    /// When the device had answered where the file is.
    first: Option<Instant>,
    /// The most bytes to read.
    part: u32,
    /// The bytes that arrived and the time they took.
    speed: Option<(u64, Duration)>,
    /// The bytes that arrived, if there were too few to tell the time.
    untimed: Option<u64>,
}

impl Step<'_> {
    /// Returns what comes next, or `None` if the request has ended or isn't wanted any more.
    async fn take(&mut self, job: &mut Job) -> Result<Option<Stage>, PreviewError> {
        if !self.session.is_open() {
            return Err(Error::Disconnected.into());
        }
        let slot = Arc::clone(&job.slot);
        // It was taken from the board, but others were let in first.
        if slot.is_cancelled() {
            return Ok(None);
        }
        self.began = Some(Instant::now());
        let file = match self.find(&slot).await {
            Ok(None) => return Ok(None),
            Ok(Some(file)) => file,
            Err(error @ (Error::NotFound | Error::AccessDenied | Error::NotShared)) => {
                // A phone that was locked in the meantime may answer like this too.
                self.session.storages().await?;
                return Err(error.into());
            }
            Err(error) => return Err(error.into()),
        };
        if slot.is_cancelled() {
            return Ok(None);
        }
        match std::mem::replace(&mut job.stage, Stage::Thumbnail) {
            Stage::Part(parts, from) => {
                // Somebody else may have asked for the same.
                if let Some((start, len)) = parts.missing(from, self.part) {
                    let Some(bytes) = self.read(&slot, file, start, len).await? else {
                        slot.end(PreviewState::Unavailable(PreviewLack::WholeFilesOnly));
                        return Ok(None);
                    };
                    let mut bytes = bytes;
                    // A short answer is allowed, but only whole blocks are kept.
                    while (bytes.len() as u64) < u64::from(len).min(BLOCK) {
                        let had = bytes.len() as u64;
                        let missing = len - u32::try_from(had).unwrap_or(len);
                        let more = self.read(&slot, file, start + had, missing).await?;
                        bytes.extend(more.unwrap_or_default());
                    }
                    self.check(&slot, file).await?;
                    parts.put(start, &bytes, || self.shared.cache.nameless());
                }
                slot.end(PreviewState::Ready);
                Ok(None)
            }
            Stage::Thumbnail => self.thumbnail(job, file).await,
            Stage::Start => self.start(&slot, &job.key, file).await,
            Stage::File(incoming) => {
                let mut incoming = if let Some(incoming) = incoming {
                    incoming
                } else {
                    let extension = extension(name(&slot.source.path));
                    let cache = &self.shared.cache;
                    // Somebody else may have loaded it in the meantime.
                    if let Some(file) = cache.file(&job.key, &extension, &|| slot.is_cancelled()) {
                        slot.show(Preview::File(Arc::new(file)));
                        slot.end(PreviewState::Ready);
                        return Ok(None);
                    }
                    Box::new(cache.start_file(job.key.clone(), &extension)?)
                };
                let from = incoming.len();
                let missing = slot.source.size - from;
                let len =
                    u32::try_from(missing).map_or(self.part, |missing| missing.min(self.part));
                let Some(bytes) = self.read(&slot, file, from, len).await? else {
                    slot.end(PreviewState::Unavailable(PreviewLack::WholeFilesOnly));
                    return Ok(None);
                };
                incoming.write(&bytes)?;
                if incoming.len() < slot.source.size {
                    return Ok(Some(Stage::File(Some(incoming))));
                }
                self.check(&slot, file).await?;
                let file = incoming.finish(&self.shared.cache)?;
                slot.show(Preview::File(Arc::new(file)));
                slot.end(PreviewState::Ready);
                Ok(None)
            }
        }
    }

    async fn thumbnail(
        &mut self,
        job: &mut Job,
        file: (Folder, Seen),
    ) -> Result<Option<Stage>, PreviewError> {
        let (slot, key) = (&*Arc::clone(&job.slot), &job.key);
        let connection = self.session.connection();
        let answer = connection.thumbnail(slot.source.storage, file.1.object);
        let answer = match self.session.request(answer).await {
            // It couldn't make sense of the answer, or there was none. There are other ways,
            // unless the phone hangs.
            Err(Error::Device { .. }) => self.session.storages().await.map(|_| Small::Nothing),
            answer => answer,
        };
        let bytes = match answer? {
            Small::Picture(bytes) if is_picture(&bytes) => Some(bytes),
            Small::NotYet => {
                let now = Instant::now();
                let waited = now - *job.waits_since.get_or_insert(now);
                let patience = if is_start_useful(slot) {
                    PATIENCE_PHOTO
                } else {
                    PATIENCE
                };
                if waited < patience {
                    job.due = now + (waited / 5).clamp(NOT_YET, NOT_YET_LATER);
                    return Ok(Some(Stage::Thumbnail));
                }
                None
            }
            _ => None,
        };
        let Some(bytes) = bytes else {
            if is_start_useful(slot) {
                return Ok(Some(Stage::Start));
            }
            return Ok(improve(self.shared, slot, false));
        };
        self.check(slot, file).await?;
        self.shared.cache.keep_small(key, Kind::Thumbnail, &bytes);
        slot.show(Preview::Thumbnail(bytes.into()));
        Ok(improve(self.shared, slot, true))
    }

    async fn start(
        &mut self,
        slot: &Slot,
        key: &Key,
        file: (Folder, Seen),
    ) -> Result<Option<Stage>, PreviewError> {
        let len = u32::try_from(slot.source.size).map_or(START, |size| size.min(START));
        let mut bytes = Vec::new();
        while bytes.len() < len as usize {
            let missing = len - u32::try_from(bytes.len()).unwrap_or(len);
            let Some(more) = self.read(slot, file, bytes.len() as u64, missing).await? else {
                slot.end(PreviewState::Unavailable(PreviewLack::WholeFilesOnly));
                return Ok(None);
            };
            bytes.extend(more);
        }
        self.check(slot, file).await?;
        self.shared.cache.keep_small(key, Kind::Start, &bytes);
        slot.show(start(slot, bytes));
        Ok(improve(self.shared, slot, true))
    }

    /// Reads at least one byte and at most `len`. `None` if the device can't do that.
    async fn read(
        &mut self,
        slot: &Slot,
        file: (Folder, Seen),
        from: u64,
        len: u32,
    ) -> Result<Option<Vec<u8>>, PreviewError> {
        let source = &slot.source;
        let connection = self.session.connection();
        let part = connection.read_part(source.storage, file.1.object, from, len);
        let Some(part) = self.session.request(part).await? else {
            return Ok(None);
        };
        if (part.size, part.modified) != (source.size, source.modified) {
            return Err(Error::Changed.into());
        }
        if part.bytes.is_empty() || part.bytes.len() > len as usize {
            return Err(PreviewError::Device(Error::Device {
                detail: "the device sent a wrong number of bytes".into(),
            }));
        }
        self.speed = part.timed;
        self.untimed = part.timed.is_none().then_some(part.bytes.len() as u64);
        Ok(Some(part.bytes))
    }

    /// Finds the file and makes sure that it is the one from the listing. `None` if nobody
    /// waits for it any more.
    async fn find(&mut self, slot: &Slot) -> Result<Option<(Folder, Seen)>, Error> {
        let source = &slot.source;
        let names: Vec<_> = source.path.components().collect();
        let (name, parents) = names.split_last().ok_or(Error::NotFound)?;
        let parent = parents
            .iter()
            .try_fold(DevicePath::top(), |path, name| path.child(name))?;
        let folder = self.session.find_folder(source.storage, &parent).await?;
        if !self.session.knows(folder) {
            // `locate` would do the same, but not stop in between.
            let mut listing = self.session.list(source.storage, &parent).await?;
            while listing.next_page().await?.is_some() {
                if slot.is_cancelled() {
                    return Ok(None);
                }
            }
        }
        let seen = self.session.locate(folder, name).await?;
        self.first.get_or_insert_with(Instant::now);
        if seen.is_folder || (seen.size, seen.modified) != (source.size, source.modified) {
            return Err(Error::Changed);
        }
        Ok(Some((folder, seen)))
    }

    /// Makes sure that the ID still means the same file. The phone could have given it to
    /// another one while the bytes were on their way.
    async fn check(&self, slot: &Slot, (folder, seen): (Folder, Seen)) -> Result<(), Error> {
        let connection = self.session.connection();
        let entry = connection.child(folder.0, folder.1, seen.object);
        let entry = self.session.request(entry).await?;
        let source = &slot.source;
        let is_same = entry.is_some_and(|entry| {
            entry.name == name(&source.path)
                && entry.kind == EntryKind::File { size: source.size }
                && entry.modified == source.modified
        });
        if is_same { Ok(()) } else { Err(Error::Changed) }
    }
}

fn name(path: &DevicePath) -> &str {
    path.components().last().unwrap_or_default()
}

fn start(slot: &Slot, bytes: Vec<u8>) -> Preview {
    Preview::Start {
        is_whole: bytes.len() as u64 == slot.source.size,
        bytes: bytes.into(),
    }
}

fn is_start_useful(slot: &Slot) -> bool {
    let is_whole = slot.source.size <= u64::from(START);
    // Otherwise the same bytes would be read twice.
    if is_whole && slot.wanted != Wanted::Thumbnail {
        return false;
    }
    let extension = extension(name(&slot.source.path));
    WITH_PICTURE.contains(&&*extension) || is_whole && PLAIN.contains(&&*extension)
}

/// Whether this begins like a picture. The app still can't trust the rest.
fn is_picture(bytes: &[u8]) -> bool {
    let kinds: [&[u8]; 6] = [
        b"\xff\xd8\xff",
        b"\x89PNG\r\n\x1a\n",
        b"GIF8",
        b"BM",
        b"II*\0",
        b"MM\0*",
    ];
    let is_known = kinds.iter().any(|kind| bytes.starts_with(kind))
        || bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
        || bytes.get(4..8) == Some(b"ftyp");
    is_known && bytes.len() <= MAX_THUMBNAIL
}
