// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A scripted phone for unit tests, for what the virtual phone can't do: being
//! locked, being unplugged or slow at a chosen moment, or holding duplicate names.

use std::collections::{HashMap, VecDeque};
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{Stream, StreamExt};

use crate::transport::{
    Address, BoxFuture, Change, Changes, Connection, Contents, Discovered, Item, Items, ObjectId,
    Part, SendError, Small, Transport, Upload,
};
use crate::{
    Abilities, ConnectedBy, DateTime, DeviceId, Entry, EntryKind, Error, FoundDevice, Storage,
    StorageId,
};

pub(crate) const STORAGE: StorageId = StorageId(1);

mod change;
mod upload;

pub(crate) use change::Fault;
pub(crate) use upload::Sending;

impl State {
    fn apply_later(&mut self) {
        if let Some(folders) = self.folders_later.take() {
            self.folders = folders;
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct FakePhone(Arc<Mutex<State>>);

/// Called with the number of bytes read so far.
type OnRead = Box<dyn FnMut(&mut State, usize) + Send>;

type OnLook = Box<dyn FnMut(&mut State) + Send>;

type AfterChild = Box<dyn FnOnce(&mut State) + Send>;

#[derive(Default)]
#[expect(clippy::struct_excessive_bools, reason = "independent test switches")]
pub(crate) struct State {
    pub(crate) folders: HashMap<Option<u64>, Vec<Item>>,
    /// Replaces the folders right after the next one is read.
    pub(crate) folders_later: Option<HashMap<Option<u64>, Vec<Item>>>,
    /// Folders that are still read before `folders_later` applies.
    pub(crate) reads_before_later: usize,
    /// `folders_later` applies just before that read answers, not after it.
    pub(crate) later_during: bool,
    /// What the files contain. Set with [`put`](Self::put).
    pub(crate) contents: HashMap<u64, Vec<u8>>,
    /// Runs before each piece of a file is returned.
    pub(crate) on_read: Option<OnRead>,
    /// Runs once, right after the next question about a single object.
    pub(crate) after_child: Option<AfterChild>,
    /// What proves later that a file is still the same. `None` for a USB device.
    pub(crate) proof: Option<crate::transport::Proof>,
    /// Files can only be read from the start.
    pub(crate) whole_files_only: bool,
    /// The small pictures that the phone has.
    pub(crate) thumbnails: HashMap<u64, Vec<u8>>,
    /// The files whose thumbnail the phone was asked for.
    pub(crate) thumbnails_asked: Vec<u64>,
    /// The parts of files that were read, with their start and length.
    pub(crate) parts: Vec<(u64, u64, u32)>,
    /// How long a part took, for whoever wants to know the speed.
    pub(crate) part_time: Option<Duration>,
    /// How many players are open.
    pub(crate) players: usize,
    /// Runs before each answer with a thumbnail or part.
    pub(crate) on_look: Option<OnLook>,
    pub(crate) is_fast: bool,
    /// How often it was asked about a single object.
    pub(crate) children: usize,
    /// The date that a file has only while it is being opened.
    pub(crate) date_when_read: Option<DateTime>,
    /// Reading a file fails like this.
    pub(crate) read_error: Option<Error>,
    /// Every request ends in a timeout.
    pub(crate) hangs: bool,
    pub(crate) timeouts: usize,
    /// Where each reading started.
    pub(crate) reads: Vec<u64>,
    /// Readings that hold the phone, because they are neither over nor stopped.
    pub(crate) unfinished_reads: usize,
    /// Readings that were dropped, which some phones don't survive.
    pub(crate) abandoned_reads: usize,
    pub(crate) locked: bool,
    /// Requests don't get an answer until this is turned off.
    pub(crate) stuck: bool,
    /// Items of a listing after this many don't arrive until this is `None`.
    pub(crate) stuck_after: Option<usize>,
    /// The next item of a listing fails once like this.
    pub(crate) item_error: Option<Error>,
    /// The phone refuses to be opened or to name its storages.
    pub(crate) refuses: bool,
    /// Requests fail as if the phone had been unplugged and plugged in again.
    pub(crate) broken: bool,
    /// Set with [`unplug`](FakePhone::unplug) to have it reported too.
    pub(crate) unplugged: bool,
    /// Why it isn't there, for a phone over Wi-Fi. Usually [`Error::Away`].
    pub(crate) absent: Option<Error>,
    /// Whether it was plugged in, for each change that wasn't reported yet.
    reports: VecDeque<bool>,
    /// The system can't report changes.
    pub(crate) silent: bool,
    /// Looking for phones panics.
    pub(crate) panics: bool,
    /// How often phones were looked for.
    pub(crate) looks: usize,
    /// Used instead of the usual ID.
    pub(crate) id: Option<DeviceId>,
    pub(crate) connects: usize,
    pub(crate) connected: usize,
    pub(crate) lists: usize,
    /// What the phone or storage can't change.
    pub(crate) abilities: Option<Abilities>,
    /// The changes the phone was asked to make.
    pub(crate) changes: Vec<String>,
    /// How the next change is answered instead of being made.
    pub(crate) answer: Option<Result<Result<(), Error>, Error>>,
    /// What goes wrong with a change, by the number of changes before it.
    pub(crate) faults: HashMap<usize, Fault>,
    /// The number of the storage now, instead of the usual one.
    pub(crate) storage: Option<StorageId>,
    /// The name of the storage, whether it is a card, and its size, instead of the usual ones.
    pub(crate) looks_like: Option<(&'static str, bool, u64)>,
    /// Reading the storages fails like this.
    pub(crate) storages_error: Option<Error>,
    /// Reading a folder fails like this. A lost connection stays lost.
    pub(crate) list_error: Option<Error>,
    /// Free space, or 1.
    pub(crate) free: Option<u64>,
    /// How files are received.
    pub(crate) sending: Sending,
    /// Requests for the storages that were driven to their end.
    pub(crate) answers: usize,
}

impl State {
    /// Adds a file to a folder, or replaces it.
    pub(crate) fn put(
        &mut self,
        folder: Option<u64>,
        id: u64,
        name: &str,
        modified: Option<DateTime>,
        contents: &[u8],
    ) {
        let items = self.folders.entry(folder).or_default();
        items.retain(|item| !matches!(item, Item::Known(ObjectId(known), _) if *known == id));
        items.push(Item::Known(
            ObjectId(id),
            Entry {
                name: name.into(),
                kind: EntryKind::File {
                    size: contents.len() as u64,
                },
                modified,
            },
        ));
        self.contents.insert(id, contents.to_vec());
    }

    fn check_hanging(&mut self) -> Result<(), Error> {
        if self.hangs {
            self.timeouts += 1;
            return Err(Error::Device {
                detail: "timeout".into(),
            });
        }
        Ok(())
    }

    fn entry(&self, object: ObjectId) -> Option<(Option<u64>, &Entry)> {
        self.folders.iter().find_map(|(folder, items)| {
            items.iter().find_map(|item| match item {
                Item::Known(id, entry) if *id == object => Some((*folder, entry)),
                _ => None,
            })
        })
    }
}

impl FakePhone {
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub(crate) fn unplug(&self) {
        let mut state = self.state();
        state.unplugged = true;
        state.reports.push_back(false);
    }

    pub(crate) fn plug_in(&self) {
        let mut state = self.state();
        state.unplugged = false;
        state.reports.push_back(true);
    }

    /// The ID of the only phone, or of the first one.
    pub(crate) fn id() -> DeviceId {
        DeviceId::new("fake-0".into())
    }

    /// Waits while the phone is stuck.
    async fn answer(&self) {
        poll_fn(|context| {
            if self.state().stuck {
                context.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
    }
}

pub(crate) fn folder(id: u64, name: &str) -> Item {
    item(id, name, EntryKind::Folder)
}

pub(crate) fn file(id: u64, name: &str) -> Item {
    item(id, name, EntryKind::File { size: 1 })
}

fn item(id: u64, name: &str, kind: EntryKind) -> Item {
    Item::Known(
        ObjectId(id),
        Entry {
            name: name.into(),
            kind,
            modified: None,
        },
    )
}

/// The connected phones.
impl Transport for Vec<FakePhone> {
    fn way(&self) -> ConnectedBy {
        ConnectedBy::Cable
    }

    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        let found = (0..).zip(self).filter_map(|(address, phone)| {
            let mut state = phone.state();
            state.looks += 1;
            assert!(!state.panics, "expected by the test");
            let id = state.id.clone();
            let id = id.unwrap_or_else(|| DeviceId::new(format!("fake-{address}")));
            (!state.unplugged).then(|| Discovered {
                own: id.clone(),
                device: FoundDevice {
                    id,
                    name: Some("Fake".into()),
                },
                address: Address::Cable(address),
                absent: None,
            })
        });
        let found = found.collect();
        Box::pin(async { Ok(found) })
    }

    fn changes(&self) -> Option<Changes> {
        let is_silent = self.iter().any(|phone| phone.state().silent);
        (!is_silent).then(|| Box::pin(FakeChanges(self.clone())) as Changes)
    }

    fn connect(&self, address: Address) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        Box::pin(async move {
            let phone = &self[usize::try_from(address.port().unwrap()).unwrap()];
            let mut state = phone.state();
            if state.refuses {
                return Err(Error::AccessDenied);
            }
            if state.connected > 0 {
                return Err(Error::InUse);
            }
            state.connects += 1;
            state.connected += 1;
            state.broken = false;
            Ok(Box::new(FakeConnection {
                phone: phone.clone(),
                released: Mutex::new(false),
            }) as Box<dyn Connection>)
        })
    }
}

/// Phones that were paired over Wi-Fi. They are listed even while they aren't there.
#[derive(Clone)]
pub(crate) struct Wireless(pub(crate) Vec<FakePhone>);

impl Wireless {
    /// The ID of the only phone, or of the first one.
    pub(crate) fn id() -> DeviceId {
        DeviceId::paired([0; 16])
    }
}

fn wifi(address: Address) -> Address {
    Address::Wifi(address.port().unwrap())
}

impl Transport for Wireless {
    fn way(&self) -> ConnectedBy {
        ConnectedBy::Wifi
    }

    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        let found = (0..).zip(&self.0).map(|(number, phone)| {
            let state = phone.state();
            let absent = state.absent.clone().unwrap_or(Error::Away);
            Discovered {
                own: DeviceId::paired([number; 16]),
                device: FoundDevice {
                    id: DeviceId::paired([number; 16]),
                    name: Some("Fake".into()),
                },
                address: Address::Wifi(number.into()),
                absent: state.unplugged.then_some(absent),
            }
        });
        let found = found.collect();
        Box::pin(async { Ok(found) })
    }

    fn changes(&self) -> Option<Changes> {
        let changes = self.0.changes()?.map(|change| match change {
            Change::Left(address) => Change::Left(wifi(address)),
            Change::Arrived => Change::Arrived,
        });
        Some(Box::pin(changes))
    }

    fn connect(&self, address: Address) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        let Address::Wifi(number) = address else {
            panic!("this isn't a phone over Wi-Fi");
        };
        Box::pin(async move { self.0.connect(Address::Cable(number)).await })
    }
}

/// It doesn't wake anyone, so tests have to look by themselves.
struct FakeChanges(Vec<FakePhone>);

impl Stream for FakeChanges {
    type Item = Change;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Change>> {
        for (address, phone) in (0..).zip(&self.0) {
            if let Some(is_here) = phone.state().reports.pop_front() {
                return Poll::Ready(Some(if is_here {
                    Change::Arrived
                } else {
                    Change::Left(Address::Cable(address))
                }));
            }
        }
        Poll::Pending
    }
}

struct FakeConnection {
    phone: FakePhone,
    released: Mutex<bool>,
}

impl FakeConnection {
    fn state(&self) -> Result<MutexGuard<'_, State>, Error> {
        // Read first, because `release` takes the locks in this order.
        let is_released = *self.released.lock().unwrap();
        let mut state = self.phone.state();
        if state.broken || state.unplugged || is_released {
            return Err(Error::Disconnected);
        }
        state.check_hanging()?;
        state.remove_dropped();
        let unfinished = state.unfinished_reads + state.sending.holding;
        if unfinished > 0 {
            drop(state);
            panic!("a real phone would never answer during a transfer");
        }
        Ok(state)
    }
}

impl FakeConnection {
    /// The state after the test had its say.
    fn look(&self) -> Result<MutexGuard<'_, State>, Error> {
        let on_look = self.state()?.on_look.take();
        if let Some(mut on_look) = on_look {
            let mut state = self.phone.state();
            on_look(&mut state);
            state.on_look = Some(on_look);
        }
        self.state()
    }
}

impl Connection for FakeConnection {
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>> {
        Box::pin(async {
            self.phone.answer().await;
            self.phone.state().answers += 1;
            if self.state()?.refuses {
                return Err(Error::AccessDenied);
            }
            if let Some(error) = self.state()?.storages_error.clone() {
                return Err(error);
            }
            let id = self.state()?.storage.unwrap_or(STORAGE);
            let looks = self.state()?.looks_like;
            let (name, removable, capacity) = looks.unwrap_or(("Internal storage", false, 2));
            Ok(if self.state()?.locked {
                Vec::new()
            } else {
                vec![Storage {
                    id,
                    name: name.into(),
                    removable,
                    capacity,
                    free: self.state()?.free.unwrap_or(1),
                    shares: crate::Shares::AllFiles,
                }]
            })
        })
    }

    fn list(
        &self,
        _storage: StorageId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>> {
        Box::pin(async move {
            let mut state = self.state()?;
            state.lists += 1;
            if state.locked {
                return Err(Error::NotFound);
            }
            if let Some(error) = state.list_error.clone() {
                state.broken |= error == Error::Disconnected;
                return Err(error);
            }
            let due = state.reads_before_later == 0;
            state.reads_before_later = state.reads_before_later.saturating_sub(1);
            if due && state.later_during {
                state.apply_later();
            }
            let items = state.folders.get(&folder.map(|folder| folder.0));
            let items = items.cloned().ok_or(Error::Changed)?;
            if due && !state.later_during {
                state.apply_later();
            }
            Ok(Box::new(FakeItems {
                phone: self.phone.clone(),
                items: items.into(),
                returned: 0,
            }) as Box<dyn Items>)
        })
    }

    fn child(
        &self,
        _storage: StorageId,
        folder: Option<ObjectId>,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Entry>, Error>> {
        Box::pin(async move {
            let mut state = self.state()?;
            state.children += 1;
            let (parent, entry) = state.entry(object).ok_or(Error::Changed)?;
            let is_there = parent == folder.map(|folder| folder.0);
            let answer = is_there.then(|| entry.clone());
            if let Some(after_child) = state.after_child.take() {
                after_child(&mut state);
            }
            Ok(answer)
        })
    }

    fn read(
        &self,
        _storage: StorageId,
        file: ObjectId,
        _size: u64,
        from: u64,
    ) -> BoxFuture<'_, Result<Option<Box<dyn Contents>>, Error>> {
        Box::pin(async move {
            let mut state = self.state()?;
            if from > 0 && state.whole_files_only {
                return Ok(None);
            }
            let (_, entry) = state.entry(file).ok_or(Error::Changed)?;
            let mut entry = entry.clone();
            entry.modified = state.date_when_read.or(entry.modified);
            state.reads.push(from);
            state.unfinished_reads += 1;
            Ok(Some(Box::new(FakeContents {
                phone: self.phone.clone(),
                file,
                entry,
                position: usize::try_from(from).unwrap(),
                proof: state.proof.unwrap_or(crate::transport::Proof::Looks),
                is_over: false,
            }) as Box<dyn Contents>))
        })
    }

    fn thumbnail(
        &self,
        _storage: StorageId,
        file: ObjectId,
    ) -> BoxFuture<'_, Result<Small, Error>> {
        Box::pin(async move {
            self.state()?.thumbnails_asked.push(file.0);
            self.phone.answer().await;
            let state = self.look()?;
            state.entry(file).ok_or(Error::Changed)?;
            if let Some(error) = state.read_error.clone() {
                return Err(error);
            }
            Ok(state.thumbnails.get(&file.0).cloned().into())
        })
    }

    fn read_part(
        &self,
        _storage: StorageId,
        file: ObjectId,
        from: u64,
        len: u32,
    ) -> BoxFuture<'_, Result<Option<Part>, Error>> {
        Box::pin(async move {
            if self.state()?.whole_files_only {
                return Ok(None);
            }
            self.state()?.parts.push((file.0, from, len));
            self.phone.answer().await;
            let state = self.look()?;
            if let Some(error) = state.read_error.clone() {
                return Err(error);
            }
            let (_, entry) = state.entry(file).ok_or(Error::Changed)?;
            let entry = entry.clone();
            let all = &state.contents[&file.0];
            let from = usize::try_from(from).unwrap().min(all.len());
            let end = all.len().min(from + len as usize);
            Ok(Some(Part {
                bytes: all[from..end].to_vec(),
                size: match entry.kind {
                    EntryKind::File { size } => size,
                    EntryKind::Folder => 0,
                },
                modified: state.date_when_read.or(entry.modified),
                timed: state.part_time.map(|time| ((end - from) as u64, time)),
            }))
        })
    }

    fn set_playing(&self, is_playing: bool) {
        let mut state = self.phone.state();
        state.players = if is_playing {
            state.players + 1
        } else {
            state.players - 1
        };
    }

    fn is_fast(&self) -> bool {
        self.phone.state().is_fast
    }

    fn send<'a>(
        &'a self,
        _storage: StorageId,
        folder: Option<ObjectId>,
        name: &'a str,
        size: u64,
        modified: Option<DateTime>,
    ) -> BoxFuture<'a, Result<Box<dyn Upload>, SendError>> {
        Box::pin(self.start_sending(folder, name, size, modified))
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.release() })
    }

    fn release(&self) {
        let mut released = self.released.lock().unwrap();
        if !*released {
            *released = true;
            self.phone.state().connected -= 1;
        }
    }
}

struct FakeItems {
    phone: FakePhone,
    items: VecDeque<Item>,
    returned: usize,
}

impl Items for FakeItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async {
            self.phone.answer().await;
            let is_gone = poll_fn(|context| {
                let state = self.phone.state();
                if state.broken || state.unplugged {
                    Poll::Ready(true)
                } else if state.stuck_after == Some(self.returned) {
                    context.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(false)
                }
            });
            if is_gone.await {
                return Some(Err(Error::Disconnected));
            }
            if let Some(error) = self.phone.state().item_error.take() {
                return Some(Err(error));
            }
            self.returned += 1;
            self.items.pop_front().map(Ok)
        })
    }
}

/// Bytes in one piece of a file.
pub(crate) const PIECE: usize = 1000;

struct FakeContents {
    phone: FakePhone,
    file: ObjectId,
    entry: Entry,
    proof: crate::transport::Proof,
    position: usize,
    is_over: bool,
}

impl FakeContents {
    fn end(&mut self) {
        if !self.is_over {
            self.is_over = true;
            self.phone.state().unfinished_reads -= 1;
        }
    }
}

impl Drop for FakeContents {
    fn drop(&mut self) {
        if !self.is_over {
            self.phone.state().abandoned_reads += 1;
            self.end();
        }
    }
}

impl Contents for FakeContents {
    fn size(&self) -> u64 {
        match self.entry.kind {
            EntryKind::File { size } => size,
            EntryKind::Folder => 0,
        }
    }

    fn modified(&self) -> Option<DateTime> {
        self.entry.modified
    }

    fn proof(&self) -> crate::transport::Proof {
        self.proof
    }

    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, Error>>> {
        Box::pin(async {
            let on_read = self.phone.state().on_read.take();
            if let Some(mut on_read) = on_read {
                on_read(&mut self.phone.state(), self.position);
                self.phone.state().on_read = Some(on_read);
            }
            self.phone.answer().await;
            let is_gone = {
                let state = self.phone.state();
                state.broken || state.unplugged
            };
            if is_gone {
                self.end();
                return Some(Err(Error::Disconnected));
            }
            let hangs = self.phone.state().check_hanging().err();
            let error = hangs.or_else(|| self.phone.state().read_error.clone());
            if let Some(error) = error {
                self.end();
                return Some(Err(error));
            }
            let all = self.phone.state().contents[&self.file.0].clone();
            let end = all.len().min(self.position + PIECE);
            let piece = all.get(self.position..end).unwrap_or_default().to_vec();
            self.position = end;
            if piece.is_empty() {
                self.end();
                return None;
            }
            Some(Ok(piece))
        })
    }

    fn stop(&mut self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async {
            self.end();
            Ok(())
        })
    }
}
