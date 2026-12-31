// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the rest of the core can ask a phone over Wi-Fi.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ferry_messages::{
    Access, Answer, Date, Folder, Item as Listed, ItemKind, LONGEST_ANSWER, MAX_FOLDER, MAX_PART,
    Name, Object, Problem, Request, StorageInfo,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::line::{Line, Reply, unexpected};
use super::upload::{WifiUpload, check};
use crate::change::{Abilities, Answer as Changed, Deleted, Modify};
use crate::mac_folder::system_time;
use crate::transport::{
    BoxFuture, Connection, Contents, Continues, Digest, Item, Items, ObjectId, Part, Proof,
    SendError, Small, Upload,
};
use crate::{DateTime, Entry, EntryKind, Error, MacProgress, Shares, Stop, Storage, StorageId};

/// A phone says something about at least so many bytes at once, or about all that it was asked for.
const SMALLEST_DIGEST: u64 = 1024 * 1024;

/// How long the longer edge of a small picture should be. As on phones with a cable.
const EDGE: std::num::NonZeroU16 = std::num::NonZeroU16::new(512).unwrap();

/// How often a folder is read again if something was added, removed or renamed meanwhile.
const READ_AGAIN: u32 = 3;

/// The connection stays when this is released, so that the phone can be used again.
pub(super) struct WifiConnection {
    line: Mutex<Option<Arc<Line>>>,
    pace: Arc<Pace>,
}

impl WifiConnection {
    pub(super) fn new(line: Arc<Line>) -> Self {
        Self {
            line: Mutex::new(Some(line)),
            pace: Arc::default(),
        }
    }

    fn line(&self) -> Result<Arc<Line>, Error> {
        let line = self.line.lock().unwrap_or_else(PoisonError::into_inner);
        line.clone().ok_or(Error::Disconnected)
    }

    /// Asks something that has one answer.
    async fn ask(&self, request: Request) -> Result<Answer, Error> {
        match self.line()?.ask(request).await?.last()? {
            Answer::Failed { problem } => Err(from_problem(problem)),
            answer => Ok(answer),
        }
    }

    /// Asks for a change.
    async fn change(&self, request: Request) -> Result<Changed, Error> {
        Ok(match self.line()?.ask(request).await?.last()? {
            Answer::Done | Answer::Renamed { .. } => Ok(()),
            Answer::Failed { problem } => Err(from_problem(problem)),
            _ => return Err(unexpected()),
        })
    }

    /// Asks to begin a file, or to go on with one.
    async fn begin(&self, request: Request) -> Result<Box<dyn Upload>, SendError> {
        let line = self.line()?;
        let turn = Arc::clone(&line.sending).lock_owned().await;
        let answer = line.ask(request);
        // If this is dropped now, the file must not stay open on the phone.
        let upload = WifiUpload::new(line, Arc::clone(&self.pace), turn);
        let begun = match answer.await {
            Ok(reply) => check(reply),
            Err(error) => Err(error.into()),
        };
        begun.map(|_| Box::new(upload) as Box<dyn Upload>)
    }

    async fn infos(&self) -> Result<(Shares, Vec<StorageInfo>), Error> {
        match self.ask(Request::Storages).await? {
            Answer::Storages { access, storages } => {
                let shares = match access {
                    Access::Nothing => return Err(Error::NotAllowed),
                    Access::AllFiles => Shares::AllFiles,
                    Access::Photos => Shares::Photos,
                    Access::ChosenPhotos => Shares::ChosenPhotos,
                };
                Ok((shares, storages))
            }
            _ => Err(unexpected()),
        }
    }
}

/// How long the parts of a file are. Everybody else waits for the end of one, so they take about
/// as long whether the network is fast or slow.
pub(super) struct Pace {
    length: AtomicU32,
    players: AtomicUsize,
}

/// How long one part should take, also while a video plays.
const PART: Duration = Duration::from_millis(700);
const WHILE_PLAYING: Duration = Duration::from_millis(250);
const SHORTEST: u32 = 128 * 1024;

impl Default for Pace {
    fn default() -> Self {
        Self {
            length: AtomicU32::new(1024 * 1024),
            players: AtomicUsize::new(0),
        }
    }
}

impl Pace {
    pub(super) fn length(&self) -> u32 {
        let length = self.length.load(Ordering::Relaxed);
        if self.players.load(Ordering::Relaxed) > 0 {
            let share = u128::from(length) * WHILE_PLAYING.as_millis() / PART.as_millis();
            return u32::try_from(share).unwrap_or(length).max(SHORTEST);
        }
        length
    }

    /// Learns from a part how fast the network is. The time contains the turns of others, which
    /// makes the next part shorter while there are some. It also contains the time that this Mac
    /// was busy with something else, so `asked` is when the part was asked for.
    pub(super) async fn measure(
        &self,
        length: u32,
        asked: Instant,
        answer: impl Future<Output = Result<Reply, Error>>,
    ) -> Result<Reply, Error> {
        let reply = answer.await?;
        // Short ones say more about the way there and back than about the speed.
        if length >= SHORTEST {
            let best = f64::from(length) * PART.as_secs_f64() / asked.elapsed().as_secs_f64();
            // Not twice this part, because parts are shorter while a video plays.
            let most = f64::from(self.length.load(Ordering::Relaxed)) * 2.0;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "it is limited right after"
            )]
            let next = best.min(most) as u32;
            let next = next.clamp(SHORTEST, MAX_PART);
            self.length.store(next, Ordering::Relaxed);
        }
        Ok(reply)
    }
}

pub(super) fn from_problem(problem: Problem) -> Error {
    let detail = match problem {
        Problem::NotFound | Problem::StorageGone => return Error::NotFound,
        Problem::NotShared => return Error::NotShared,
        Problem::Denied => return Error::AccessDenied,
        // Another item has its place by now.
        Problem::Changed | Problem::WrongKind => return Error::Changed,
        Problem::Taken => "the name is taken",
        Problem::BadName => "the storage can't have this name",
        Problem::Full => "the storage is full",
        Problem::FileTooLarge => "the file is too large for this storage",
        Problem::Unsupported => "the phone can't do this",
        Problem::NotEmpty => "the folder isn't empty",
        Problem::PartlyDeleted => "the folder is partly deleted",
        Problem::Busy => "the phone is busy",
        Problem::Other => "the phone couldn't do this",
    };
    Error::Device {
        detail: detail.into(),
    }
}

fn object(storage: StorageId, object: ObjectId) -> Object {
    Object {
        storage: storage.0,
        object: object.0,
    }
}

fn folder(storage: StorageId, folder: Option<ObjectId>) -> Folder {
    Folder {
        storage: storage.0,
        folder: folder.map(|folder| folder.0),
    }
}

/// The phone gets only names that fit into a message. Others can't be on it either.
fn name(name: &str) -> Result<Name, Error> {
    Name::new(name).ok_or_else(|| from_problem(Problem::BadName))
}

/// What a clock on the phone shows, and its time zone.
fn from_date(date: Date) -> Option<DateTime> {
    let shown = Timestamp::from_second(date.seconds() + i64::from(date.offset()) * 60).ok()?;
    let shown = TimeZone::UTC.to_datetime(shown);
    let part = |value: i8| u8::try_from(value).ok();
    Some(DateTime {
        year: u16::try_from(shown.year()).ok()?,
        month: part(shown.month())?,
        day: part(shown.day())?,
        hour: part(shown.hour())?,
        minute: part(shown.minute())?,
        second: part(shown.second())?,
        utc_offset_minutes: Some(date.offset()),
    })
}

/// A date without a time zone is one of this Mac.
fn to_date(date: DateTime) -> Option<Date> {
    let zone = TimeZone::try_system().ok()?;
    let time = Timestamp::try_from(system_time(date, &zone)?).ok()?;
    let offset = match date.utc_offset_minutes {
        Some(minutes) => minutes,
        None => i16::try_from(zone.to_offset(time).seconds() / 60).ok()?,
    };
    Date::new(time.as_second(), offset)
}

fn entry(item: Listed) -> Entry {
    Entry {
        name: item.name.into_string(),
        kind: match item.kind {
            ItemKind::Folder => EntryKind::Folder,
            ItemKind::File { size, .. } => EntryKind::File { size },
        },
        modified: item.modified.and_then(from_date),
    }
}

impl Connection for WifiConnection {
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>> {
        Box::pin(async {
            let (shares, infos) = self.infos().await?;
            let storages = infos.into_iter().map(|info| Storage {
                id: StorageId(info.id),
                name: info.name.as_str().to_owned(),
                removable: info.removable,
                capacity: info.capacity,
                free: info.free,
                shares,
            });
            Ok(storages.collect())
        })
    }

    fn list(
        &self,
        storage: StorageId,
        folder_: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>> {
        Box::pin(async move {
            let mut items = WifiItems {
                line: self.line()?,
                folder: folder(storage, folder_),
                start: Instant::now(),
                list: None,
                ready: VecDeque::new(),
                is_incomplete: false,
                has_said_so: false,
                hides: false,
                seen: HashSet::new(),
                readings: 0,
                is_done: false,
            };
            // Whether the folder is there turns out now.
            items.read_page().await?;
            Ok(Box::new(items) as Box<dyn Items>)
        })
    }

    fn child(
        &self,
        storage: StorageId,
        folder_: Option<ObjectId>,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Entry>, Error>> {
        Box::pin(async move {
            let request = Request::Child {
                folder: folder(storage, folder_),
                object: object.0,
            };
            match self.ask(request).await? {
                Answer::Child { item } => Ok(item.map(entry)),
                _ => Err(unexpected()),
            }
        })
    }

    fn read(
        &self,
        storage: StorageId,
        file: ObjectId,
        size: u64,
        from: u64,
    ) -> BoxFuture<'_, Result<Option<Box<dyn Contents>>, Error>> {
        Box::pin(async move {
            let mut contents = WifiContents {
                line: self.line()?,
                pace: Arc::clone(&self.pace),
                file: object(storage, file),
                at: from,
                first: None,
                has_just_changed: false,
                ready: VecDeque::new(),
                next: None,
            };
            contents.ask_for_next(size);
            contents.receive().await?;
            Ok(Some(Box::new(contents) as Box<dyn Contents>))
        })
    }

    fn thumbnail(&self, storage: StorageId, file: ObjectId) -> BoxFuture<'_, Result<Small, Error>> {
        Box::pin(async move {
            let request = Request::Thumbnail {
                file: object(storage, file),
                edge: EDGE,
            };
            match self.line()?.ask(request).await?.last()? {
                Answer::Picture { bytes } => Ok(Small::Picture(bytes.into_vec())),
                Answer::NoPicture => Ok(Small::Nothing),
                Answer::Failed {
                    problem: Problem::Busy,
                } => Ok(Small::NotYet),
                Answer::Failed { problem } => Err(from_problem(problem)),
                _ => Err(unexpected()),
            }
        })
    }

    fn read_part(
        &self,
        storage: StorageId,
        file: ObjectId,
        from: u64,
        len: u32,
    ) -> BoxFuture<'_, Result<Option<Part>, Error>> {
        Box::pin(async move {
            let Some(length) = ferry_messages::Part::new(len.min(MAX_PART)) else {
                return Err(unexpected());
            };
            let file = object(storage, file);
            let reply = self.line()?.ask(Request::Read { file, from, length });
            let read = Read::new(reply.await?)?;
            Ok(Some(Part {
                bytes: read.pieces.into_iter().flatten().collect(),
                size: read.file.size,
                modified: read.file.modified.and_then(from_date),
                timed: read.timed,
            }))
        })
    }

    fn set_playing(&self, is_playing: bool) {
        if is_playing {
            self.pace.players.fetch_add(1, Ordering::Relaxed);
        } else {
            self.pace.players.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Some networks are, but nobody can rely on that.
    fn is_fast(&self) -> bool {
        false
    }

    fn send<'a>(
        &'a self,
        storage: StorageId,
        folder_: Option<ObjectId>,
        name_: &'a str,
        size: u64,
        modified: Option<DateTime>,
    ) -> BoxFuture<'a, Result<Box<dyn Upload>, SendError>> {
        Box::pin(async move {
            let request = Request::Send {
                folder: folder(storage, folder_),
                name: name(name_)?,
                size,
                modified: modified.and_then(to_date),
            };
            self.begin(request).await
        })
    }

    fn report(&self, progress: Option<MacProgress>) {
        if let Ok(line) = self.line() {
            line.tell(Request::Progress { progress });
        }
    }

    fn continues(&self) -> Option<&dyn Continues> {
        Some(self)
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.release();
        Box::pin(async {})
    }

    fn release(&self) {
        let mut line = self.line.lock().unwrap_or_else(PoisonError::into_inner);
        line.take();
    }
}

impl Continues for WifiConnection {
    fn digest(
        &self,
        storage: StorageId,
        file: ObjectId,
        from: u64,
        to: u64,
    ) -> BoxFuture<'_, Result<Digest, Error>> {
        Box::pin(async move {
            let file = object(storage, file);
            let wanted = to;
            match self.ask(Request::Digest { file, from, to }).await? {
                // Whether it is at the right place was checked with the order of the answers.
                Answer::Digest {
                    revision,
                    to,
                    sha256,
                } if to == wanted || to - from >= SMALLEST_DIGEST => Ok(Digest {
                    revision,
                    to,
                    sha256,
                }),
                // The file has become shorter. Or the phone wants to be asked for ever.
                Answer::Digest { .. } => Err(Error::Changed),
                _ => Err(unexpected()),
            }
        })
    }

    fn go_on(
        &self,
        storage: StorageId,
        file: ObjectId,
        revision: u64,
        from: u64,
        size: u64,
        modified: Option<DateTime>,
    ) -> BoxFuture<'_, Result<Box<dyn Upload>, SendError>> {
        Box::pin(self.begin(Request::Resume {
            file: object(storage, file),
            revision,
            from,
            size,
            modified: modified.and_then(to_date),
        }))
    }
}

impl Modify for WifiConnection {
    fn abilities(&self, storage: StorageId) -> BoxFuture<'_, Result<Abilities, Error>> {
        Box::pin(async move {
            let (shares, infos) = self.infos().await?;
            let info = infos.iter().find(|info| info.id == storage.0);
            let can = info.ok_or(Error::NotFound)?.abilities;
            Ok(Abilities {
                read_only: !can.send || shares != Shares::AllFiles,
                create_folder: can.send && can.create_folder,
                rename: can.send && can.rename,
                move_items: can.send && can.move_items,
                delete: can.send && can.delete,
            })
        })
    }

    fn create_folder<'a>(
        &'a self,
        storage: StorageId,
        folder_: Option<ObjectId>,
        name_: &'a str,
    ) -> BoxFuture<'a, Result<Changed, Error>> {
        Box::pin(async move {
            let name = match name(name_) {
                Ok(name) => name,
                Err(error) => return Ok(Err(error)),
            };
            let folder = folder(storage, folder_);
            self.change(Request::CreateFolder { folder, name }).await
        })
    }

    fn rename<'a>(
        &'a self,
        storage: StorageId,
        item: ObjectId,
        name_: &'a str,
    ) -> BoxFuture<'a, Result<Changed, Error>> {
        Box::pin(async move {
            let name = match name(name_) {
                Ok(name) => name,
                Err(error) => return Ok(Err(error)),
            };
            let item = object(storage, item);
            let revision = None;
            let request = Request::Rename {
                item,
                name,
                revision,
            };
            self.change(request).await
        })
    }

    fn move_object(
        &self,
        storage: StorageId,
        item: ObjectId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Changed, Error>> {
        Box::pin(self.change(Request::Move {
            item: object(storage, item),
            to: folder.map(|folder| folder.0),
            revision: None,
        }))
    }

    fn delete(&self, storage: StorageId, item: ObjectId) -> BoxFuture<'_, Result<Changed, Error>> {
        let deleting = self.delete_until(storage, item, &Stop::new());
        // Nobody stops it.
        Box::pin(async move { Ok(deleting.await?.map(|_| ())) })
    }

    /// The phone checks or deletes for a moment each time, so that others get their turn in
    /// between. A stop counts after the first time. Whoever calls this looks at it before.
    fn delete_until(
        &self,
        storage: StorageId,
        item: ObjectId,
        stop: &Stop,
    ) -> BoxFuture<'_, Result<Result<Deleted, Error>, Error>> {
        let stop = stop.clone();
        Box::pin(async move {
            let item = object(storage, item);
            // As soon as something is gone, whatever goes wrong means that.
            let mut is_any_gone = false;
            let mut goes_on = false;
            loop {
                let request = Request::Delete {
                    item,
                    revision: None,
                    goes_on,
                };
                match self.line()?.ask(request).await?.last()? {
                    Answer::Done => return Ok(Ok(Deleted::All)),
                    Answer::Deleting {
                        is_any_gone: is_now,
                    } => is_any_gone |= is_now,
                    Answer::Failed { .. } if is_any_gone => {
                        return Ok(Err(from_problem(Problem::PartlyDeleted)));
                    }
                    Answer::Failed { problem } => return Ok(Err(from_problem(problem))),
                    _ => return Err(unexpected()),
                }
                if stop.is_stopped() {
                    return Ok(Ok(Deleted::Stopped { is_any_gone }));
                }
                goes_on = true;
            }
        })
    }

    fn delete_copied(
        &self,
        storage: StorageId,
        file: ObjectId,
        proof: Proof,
    ) -> BoxFuture<'_, Result<Changed, Error>> {
        Box::pin(async move {
            let Proof::Revision(revision) = proof else {
                // Nobody can tell whether it is still what was copied.
                return Ok(Err(Error::Changed));
            };
            let request = Request::Delete {
                item: object(storage, file),
                revision: Some(revision),
                goes_on: false,
            };
            self.change(request).await
        })
    }

    fn delete_empty(
        &self,
        storage: StorageId,
        folder: ObjectId,
    ) -> BoxFuture<'_, Result<Result<bool, Error>, Error>> {
        Box::pin(async move {
            let item = object(storage, folder);
            let request = Request::DeleteEmpty { item };
            Ok(match self.line()?.ask(request).await?.last()? {
                Answer::Done => Ok(true),
                Answer::Failed {
                    problem: Problem::NotEmpty,
                } => Ok(false),
                Answer::Failed { problem } => Err(from_problem(problem)),
                _ => return Err(unexpected()),
            })
        })
    }
}

/// A folder that arrives in pages.
#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
struct WifiItems {
    line: Arc<Line>,
    folder: Folder,
    start: Instant,
    /// The phone has more.
    list: Option<u32>,
    ready: VecDeque<Listed>,
    /// Some items can't be read. Once is enough to say that the folder isn't complete, because
    /// the phone could send any number.
    is_incomplete: bool,
    has_said_so: bool,
    /// The phone has more here that it doesn't share.
    hides: bool,
    /// Everything so far, so that nothing comes twice if the folder is read again.
    seen: HashSet<u64>,
    /// How often the folder was read to its end.
    readings: u32,
    is_done: bool,
}

impl WifiItems {
    async fn read_page(&mut self) -> Result<(), Error> {
        let request = match self.list.take() {
            Some(list) => Request::More { list },
            None => Request::List {
                folder: self.folder,
            },
        };
        let answer = self.line.ask(request).await?.last()?;
        let (items, more, has_changed, unreadable) = match answer {
            Answer::Items {
                items,
                more,
                has_changed,
                unreadable,
                has_hidden,
            } => {
                self.hides |= has_hidden;
                (items, more, has_changed, unreadable)
            }
            Answer::Failed { problem } => return Err(from_problem(problem)),
            _ => return Err(unexpected()),
        };
        self.list = more;
        // An item that was renamed keeps its number, so it doesn't come twice either.
        let new = items
            .into_iter()
            .filter(|item| self.seen.insert(item.object));
        self.ready.extend(new);
        self.is_incomplete |= unreadable > 0;
        if more.is_none() {
            self.readings += 1;
            self.is_done = !has_changed || self.readings > READ_AGAIN;
        }
        if self.seen.len() >= MAX_FOLDER {
            // There can be more, and nobody may take this for all.
            self.is_incomplete = true;
            self.is_done = true;
        }
        if !self.is_done && self.start.elapsed() > LONGEST_ANSWER {
            self.line.cut();
            return Err(Error::Disconnected);
        }
        Ok(())
    }
}

impl Items for WifiItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async {
            loop {
                if let Some(item) = self.ready.pop_front() {
                    let object = ObjectId(item.object);
                    return Some(Ok(Item::Known(object, entry(item))));
                }
                if self.is_incomplete && !self.has_said_so {
                    self.has_said_so = true;
                    return Some(Ok(Item::Unreadable));
                }
                if self.is_done {
                    return std::mem::take(&mut self.hides).then_some(Ok(Item::NotShared));
                }
                if let Err(error) = self.read_page().await {
                    self.is_done = true;
                    return Some(Err(error));
                }
            }
        })
    }
}

impl Drop for WifiItems {
    fn drop(&mut self) {
        if let Some(list) = self.list.take() {
            self.line.tell(Request::CloseList { list });
        }
    }
}

/// The answer to one [`Request::Read`].
struct Read {
    file: Looks,
    just_changed: bool,
    pieces: Vec<Vec<u8>>,
    timed: Option<(u64, Duration)>,
}

/// What the phone says about a file with every part. If any of it is different, it is another
/// file.
#[derive(Clone, Copy)]
struct Looks {
    size: u64,
    modified: Option<Date>,
    revision: u64,
}

impl Looks {
    /// The time zone of the phone can change in the middle.
    fn is_same(&self, other: &Self) -> bool {
        let seconds = |looks: &Self| looks.modified.map(Date::seconds);
        (self.size, self.revision) == (other.size, other.revision)
            && seconds(self) == seconds(other)
    }
}

impl Read {
    fn new(reply: Reply) -> Result<Self, Error> {
        let Reply { answers, timed } = reply;
        let mut answers = answers.into_iter();
        let (file, just_changed) = match answers.next() {
            Some(Answer::Reading {
                size,
                modified,
                revision,
                just_changed,
            }) => (
                Looks {
                    size,
                    modified,
                    revision,
                },
                just_changed,
            ),
            Some(Answer::Failed { problem }) => return Err(from_problem(problem)),
            _ => return Err(unexpected()),
        };
        let mut pieces = Vec::new();
        for answer in answers {
            match answer {
                Answer::Data { bytes } => pieces.push(bytes.into_vec()),
                Answer::Done => {}
                Answer::Failed { problem } => return Err(from_problem(problem)),
                _ => return Err(unexpected()),
            }
        }
        Ok(Self {
            file,
            just_changed,
            pieces,
            timed,
        })
    }
}

/// A file that arrives in parts. While one of them is used, the next one is on its way.
struct WifiContents {
    line: Arc<Line>,
    pace: Arc<Pace>,
    file: Object,
    /// Up to where parts were asked for.
    at: u64,
    first: Option<Looks>,
    has_just_changed: bool,
    ready: VecDeque<Vec<u8>>,
    next: Option<BoxFuture<'static, Result<Reply, Error>>>,
}

impl WifiContents {
    /// Asks for the next part of a file with this size, if there is one.
    fn ask_for_next(&mut self, size: u64) {
        let is_first = self.first.is_none();
        if self.at >= size && !is_first {
            return;
        }
        let missing = u32::try_from(size.saturating_sub(self.at)).unwrap_or(u32::MAX);
        // The first one also says what the file looks like, even if there is nothing to read.
        let length = self.pace.length().min(missing).max(1);
        let Some(length) = ferry_messages::Part::new(length) else {
            return;
        };
        let request = Request::Read {
            file: self.file,
            from: self.at,
            length,
        };
        self.at = self.at.saturating_add(length.get().into());
        let (pace, asked) = (Arc::clone(&self.pace), Instant::now());
        let answer = self.line.ask(request);
        let answer = async move { pace.measure(length.get(), asked, answer).await };
        self.next = Some(Box::pin(answer));
    }

    /// Waits for the part that is on its way.
    async fn receive(&mut self) -> Result<(), Error> {
        let Some(next) = &mut self.next else {
            return Ok(());
        };
        let reply = next.await;
        self.next = None;
        let read = Read::new(reply?)?;
        let first = *self.first.get_or_insert(read.file);
        if !first.is_same(&read.file) {
            return Err(Error::Changed);
        }
        self.has_just_changed |= read.just_changed;
        self.ready.extend(read.pieces);
        self.ask_for_next(first.size);
        Ok(())
    }
}

impl Contents for WifiContents {
    fn size(&self) -> u64 {
        self.first.map_or(0, |first| first.size)
    }

    fn modified(&self) -> Option<DateTime> {
        self.first?.modified.and_then(from_date)
    }

    fn proof(&self) -> Proof {
        match self.first {
            Some(first) if !self.has_just_changed => Proof::Revision(first.revision),
            _ => Proof::JustChanged,
        }
    }

    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, Error>>> {
        Box::pin(async {
            loop {
                if let Some(piece) = self.ready.pop_front() {
                    return Some(Ok(piece));
                }
                self.next.as_ref()?;
                if let Err(error) = self.receive().await {
                    return Some(Err(error));
                }
            }
        })
    }

    fn stop(&mut self) -> BoxFuture<'_, Result<(), Error>> {
        // The phone answers others after the part that is on its way.
        self.next = None;
        self.ready.clear();
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use futures_executor::block_on;

    use super::*;

    /// Parts are only shorter while a video plays. They don't shrink from one to the next.
    #[test]
    fn parts_keep_their_length_while_a_video_plays() {
        let pace = Pace::default();
        pace.players.store(1, Ordering::Relaxed);
        let first = pace.length();
        for _ in 0..10 {
            // A network that needs almost no time.
            let answer = std::future::ready(Ok(Reply {
                answers: Vec::new(),
                timed: None,
            }));
            block_on(pace.measure(pace.length(), Instant::now(), answer)).unwrap();
            assert!(pace.length() >= first);
        }
        assert!(pace.length() > first);
    }
}
