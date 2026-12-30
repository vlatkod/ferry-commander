// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The phone's side: it answers the requests of a paired Mac.
//!
//! The phone decides for every request whether it is allowed, and nothing about copies. The
//! messages and their rules are in `docs/wifi-messages.md`.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{Fingerprint, Link, LinkError, Receiver, Sender};
use ferry_messages::{
    Abilities, Access, Answer, BUSY_FOR, Date, Farewell, Folder, Item, ItemKind, MAX_ITEMS,
    MAX_LISTS, MAX_STORAGES, Name, Object, PAGE_AFTER, Picture, Piece, Problem, Progress, Request,
    Requests, StorageInfo, Text, WORKING_EVERY, take_page,
};
use futures_util::FutureExt;

use super::begun::{Begun, Claim};
use super::pictures::{Made, Pictures};
use super::pulse::Pulse;
use crate::change::Modify;
use crate::import::media_kind;
use crate::local::shared::{FolderItems, Found, OpenFile, SharedUpload};
use crate::local::{Local, LocalStorage};
use crate::transport::Connection;

/// What the server needs of the app. Called from any thread.
pub trait PhoneApp: Send + Sync + 'static {
    /// What the person shares now. Ask Android each time, and don't remember it: this decides
    /// about every single request.
    fn access(&self) -> Access;

    /// The storages that are there now. Call [`PhoneServer::changed`] when that changes.
    fn storages(&self) -> Vec<LocalStorage>;

    /// The small picture of a photo or video from Android, encoded as an image, with a longer
    /// edge of about so many pixels. `None` if there is none.
    fn thumbnail(&self, file: &Path, edge: u16) -> Option<Vec<u8>>;

    /// What the Mac says about its copies, for the screen, or `None` if there is none. The name
    /// comes from the Mac, so show it without control characters, and not on the locked screen.
    fn show(&self, mac: Fingerprint, progress: Option<&Progress>);
}

/// Why a connection has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeEnd {
    /// The Mac has said goodbye. Only after [`Farewell::Ended`], the phone may connect again by
    /// itself.
    ByMac(Farewell),
    /// The person has ended it on the phone.
    ByPhone,
    /// The connection was lost, or the Mac broke the rules.
    Lost(LinkError),
}

/// Answers paired Macs while the person allows it. Keep one of these for the whole app.
pub struct PhoneServer {
    app: Arc<dyn PhoneApp>,
    manufacturer: Text,
    model: Text,
    begun: Begun,
    times: Times,
    state: Mutex<State>,
    left: Condvar,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Times {
    /// How often something is sent at least while an answer takes longer.
    pub(super) working: Duration,
    /// How long the items for one page of a folder are collected.
    pub(super) page: Duration,
    /// How long a picture may take if nothing is copied, and if something is.
    pub(super) picture: [Duration; 2],
}

impl Default for Times {
    fn default() -> Self {
        Self {
            // A little earlier than the other side expects it.
            working: WORKING_EVERY.saturating_sub(Duration::from_millis(500)),
            page: PAGE_AFTER,
            picture: [Duration::from_secs(20), Duration::from_millis(200)],
        }
    }
}

#[derive(Default)]
struct State {
    is_started: bool,
    count: u64,
    open: HashMap<u64, Guest>,
}

/// A Mac that is connected.
struct Guest {
    mac: Fingerprint,
    local: Local,
    sender: Sender,
    pulse: Arc<Pulse>,
    is_stopped: bool,
}

impl PhoneServer {
    /// `begun` is a file in the private folder of the app. It holds which files Macs have begun to
    /// send, so that those can continue later.
    #[must_use]
    pub fn new(app: Arc<dyn PhoneApp>, manufacturer: &str, model: &str, begun: PathBuf) -> Self {
        Self::with_times(app, manufacturer, model, begun, Times::default())
    }

    pub(super) fn with_times(
        app: Arc<dyn PhoneApp>,
        manufacturer: &str,
        model: &str,
        begun: PathBuf,
        times: Times,
    ) -> Self {
        Self {
            app,
            manufacturer: Text::new(manufacturer),
            model: Text::new(model),
            begun: Begun::new(begun),
            times,
            state: Mutex::default(),
            left: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The person on the phone wants a connection. Before this, and after
    /// [`stop`](Self::stop), nobody gets an answer.
    pub fn start(&self) {
        self.state().is_started = true;
    }

    /// Ends all connections and says why. Takes up to three seconds if a Mac doesn't react, so
    /// don't call it on the thread that draws the screen.
    pub fn stop(&self, why: Farewell) {
        self.state().is_started = false;
        self.end(why, |_| true);
    }

    /// Ends the connection of one Mac, for example with [`Farewell::Removed`] before it is
    /// removed. Can take as long as [`stop`](Self::stop).
    pub fn stop_one(&self, mac: &Fingerprint, why: Farewell) {
        self.end(why, |guest| guest.mac == *mac);
    }

    fn end(&self, why: Farewell, is_meant: impl Fn(&Guest) -> bool) {
        let mut senders = HashMap::new();
        for (number, guest) in &mut self.state().open {
            if is_meant(guest) {
                guest.is_stopped = true;
                senders.insert(*number, guest.sender.clone());
            }
        }
        for sender in senders.values() {
            say_goodbye(sender, why);
        }
        // The Mac hangs up too then. Cutting the connection right away could lose the reason.
        let is_there = |state: &mut State| senders.keys().any(|one| state.open.contains_key(one));
        let time = Duration::from_secs(1);
        drop(self.left.wait_timeout_while(self.state(), time, is_there));
        for sender in senders.values() {
            sender.close();
        }
    }

    /// Call this when a card was put in or taken out, or the access has changed. The Macs learn
    /// that they should look again.
    pub fn changed(&self) {
        // Not while the state is locked, because the app does the work.
        let storages = self.app.storages();
        for guest in self.state().open.values() {
            guest.local.set_storages(storages.clone());
            guest.pulse.tell_change();
        }
    }

    /// Whether a Mac is connected.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        !self.state().open.is_empty()
    }

    /// Answers a Mac until the connection ends. Give it a thread of its own.
    pub fn serve(&self, link: Link) -> ServeEnd {
        let Link {
            device,
            sender,
            receiver,
            ..
        } = link;
        let pulse = Arc::new(Pulse::new(sender.clone(), self.times.working));
        let local = Local::new(self.app.storages());
        let number = {
            let mut state = self.state();
            state.count += 1;
            let number = state.count;
            if state.is_started {
                let guest = Guest {
                    mac: device,
                    local: local.clone(),
                    sender: sender.clone(),
                    pulse: Arc::clone(&pulse),
                    is_stopped: false,
                };
                state.open.insert(number, guest);
                Some(number)
            } else {
                None
            }
        };
        let Some(number) = number else {
            // The person has stopped it while the phone was still connecting.
            say_goodbye(&sender, Farewell::Stopped);
            return ServeEnd::ByPhone;
        };
        let leaving = Leaving(self, number);
        let ended = thread::scope(|scope| {
            scope.spawn(|| pulse.run());
            let _beating = pulse.until_dropped();
            let access = self.app.access();
            let visit = Visit {
                server: self,
                mac: device,
                local,
                out: &pulse,
                order: Requests::default(),
                access,
                lists: Vec::new(),
                last_list: 0,
                clock: 0,
                sending: None,
                failed: None,
                last_read: None,
                pictures: Pictures::default(),
            };
            visit.run(receiver)
        });
        self.app.show(device, None);
        let is_stopped = leaving.leave();
        match ended {
            _ if is_stopped => ServeEnd::ByPhone,
            Ok(why) => ServeEnd::ByMac(why),
            Err(error) => ServeEnd::Lost(error),
        }
    }
}

fn say_goodbye(sender: &Sender, why: Farewell) {
    if let Ok(goodbye) = (Answer::Goodbye { reason: why }).encode() {
        sender.end_with(&goodbye);
    }
}

/// Forgets the connection, also after a panic.
struct Leaving<'a>(&'a PhoneServer, u64);

impl Leaving<'_> {
    /// Returns whether this side has ended it.
    fn leave(self) -> bool {
        let state = self.0.state();
        state
            .open
            .get(&self.1)
            .is_some_and(|guest| guest.is_stopped)
    }
}

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.0.state().open.remove(&self.1);
        self.0.left.notify_all();
    }
}

/// One connection.
struct Visit<'a> {
    server: &'a PhoneServer,
    mac: Fingerprint,
    local: Local,
    out: &'a Pulse,
    order: Requests,
    /// At the last request.
    access: Access,
    lists: Vec<List>,
    last_list: u32,
    /// Goes up whenever a list is used.
    clock: u64,
    sending: Option<Sending>,
    /// Why the part that is arriving is of no use.
    failed: Option<Problem>,
    last_read: Option<Instant>,
    pictures: Pictures,
}

/// The file that the Mac is sending.
struct Sending {
    upload: SharedUpload,
    claim: Claim,
}

/// A folder that the Mac is reading.
struct List {
    number: u32,
    items: FolderItems,
    ready: VecDeque<Item>,
    used: u64,
}

impl Drop for Visit<'_> {
    fn drop(&mut self) {
        // The Mac continues it later.
        if let Some(sending) = self.sending.take() {
            sending.upload.keep();
        }
    }
}

impl Visit<'_> {
    fn run(mut self, mut receiver: Receiver) -> Result<Farewell, LinkError> {
        loop {
            let body = receiver.receive()?;
            self.out.begin();
            let request = Request::decode(&body).map_err(LinkError::Format)?;
            self.order.accept(&request).map_err(LinkError::Format)?;
            if let Request::Goodbye { reason } = request {
                return Ok(reason);
            }
            self.look_at_access();
            self.answer(request)?;
            if !self.order.waits_for_data() {
                self.out.rest();
            }
        }
    }

    fn look_at_access(&mut self) {
        let access = self.server.app.access();
        if access != self.access {
            self.access = access;
            self.out.tell_change();
        }
    }

    /// Whether the Mac may change something.
    fn check_change(&self) -> Result<(), Problem> {
        match self.access {
            Access::AllFiles => Ok(()),
            Access::Nothing | Access::Photos | Access::ChosenPhotos => Err(Problem::NotShared),
        }
    }

    /// Whether the Mac may see folders at all.
    fn check_look(&self) -> Result<(), Problem> {
        match self.access {
            Access::AllFiles | Access::Photos | Access::ChosenPhotos => Ok(()),
            Access::Nothing => Err(Problem::NotShared),
        }
    }

    /// Whether the Mac may know that this file is there. Android has rules for that too, but
    /// this doesn't rely on them.
    fn is_shared(&self, name: &str) -> bool {
        match self.access {
            Access::AllFiles => true,
            Access::Photos | Access::ChosenPhotos => media_kind(name).is_some(),
            Access::Nothing => false,
        }
    }

    fn open(&self, file: Object) -> Result<OpenFile, Problem> {
        self.check_look()?;
        let name = self.local.name_of(file).ok_or(Problem::Changed)?;
        if !self.is_shared(&name) {
            return Err(Problem::NotShared);
        }
        self.local.open_shared(file)
    }

    fn reply(&self, answer: Result<Answer, Problem>) -> Result<(), LinkError> {
        let answer = answer.unwrap_or_else(|problem| Answer::Failed { problem });
        self.out.send(&answer)
    }

    fn answer(&mut self, request: Request) -> Result<(), LinkError> {
        let answer = match request {
            Request::Describe => Ok(Answer::Phone {
                manufacturer: self.server.manufacturer.clone(),
                model: self.server.model.clone(),
            }),
            Request::Storages => Ok(self.storages()),
            Request::List { folder } => self.list(folder),
            Request::More { list } => self.page(list),
            Request::CloseList { list } => {
                self.lists.retain(|one| one.number != list);
                return Ok(());
            }
            Request::Child { folder, object } => self.child(folder, object),
            Request::Read { file, from, length } => return self.read(file, from, length.get()),
            Request::Thumbnail { file, edge } => self.thumbnail(file, edge.get()),
            Request::CreateFolder { folder, name } => self
                .check_change()
                .and_then(|()| self.local.new_folder(folder, &name))
                .map(|()| Answer::Done),
            Request::Rename {
                item,
                name,
                revision,
            } => self
                .check_change()
                .and_then(|()| self.local.rename_shared(item, &name, revision))
                .map(|revision| Answer::Renamed { revision }),
            Request::Move { item, to, revision } => self
                .check_change()
                .and_then(|()| self.local.move_shared(item, to, revision))
                .map(|revision| Answer::Renamed { revision }),
            Request::Delete { item, revision } => self
                .check_change()
                .and_then(|()| self.local.delete_shared(item, revision))
                .map(|()| Answer::Done),
            Request::DeleteEmpty { item } => self
                .check_change()
                .and_then(|()| self.local.delete_empty_shared(item))
                .map(|()| Answer::Done),
            // `Requests` has checked that never more than the size arrives, and that nothing is
            // missing at the end.
            Request::Send {
                folder,
                name,
                size: _,
                modified,
            } => {
                let begun = self.begin(folder, &name, modified);
                return self.reply_to_begin(begun, None);
            }
            Request::Resume {
                file,
                revision,
                from,
                size: _,
                modified,
            } => {
                let begun = self.go_on(file, revision, from, modified);
                return self.reply_to_begin(begun, Some(file));
            }
            Request::Write { .. } => {
                // Answered after its bytes.
                self.failed = self.check_change().err();
                return Ok(());
            }
            Request::Data { bytes } => return self.write(bytes.as_slice()),
            Request::Finish => return self.finish(),
            Request::Cancel { keep } => return self.cancel(keep),
            Request::Ping => Ok(Answer::Done),
            Request::Progress { progress } => {
                self.server.app.show(self.mac, progress.as_ref());
                return Ok(());
            }
            // `run` has returned already.
            Request::Goodbye { .. } => return Ok(()),
        };
        self.reply(answer)
    }

    fn storages(&self) -> Answer {
        let access = self.access;
        if access == Access::Nothing {
            return Answer::Storages {
                access,
                storages: Vec::new(),
            };
        }
        // Everything on the phone itself is ready at once.
        let storages = self.local.storages().now_or_never();
        let storages = storages.and_then(Result::ok).unwrap_or_default();
        let storages = storages.into_iter().take(MAX_STORAGES).map(|storage| {
            let abilities = self.local.abilities(storage.id).now_or_never();
            let abilities = abilities.and_then(Result::ok);
            let can = access == Access::AllFiles && abilities.is_some_and(|can| !can.read_only);
            StorageInfo {
                id: storage.id.0,
                name: Text::new(&storage.name),
                removable: storage.removable,
                capacity: storage.capacity,
                free: storage.free,
                abilities: Abilities {
                    send: can,
                    create_folder: can,
                    rename: can,
                    move_items: can,
                    delete: can,
                },
            }
        });
        Answer::Storages {
            access,
            storages: storages.collect(),
        }
    }

    fn list(&mut self, folder: Folder) -> Result<Answer, Problem> {
        self.check_look()?;
        let items = self.local.items(folder)?;
        if self.lists.len() >= MAX_LISTS {
            let oldest = self.lists.iter().map(|list| list.used).min();
            self.lists.retain(|list| Some(list.used) != oldest);
        }
        self.last_list += 1;
        self.lists.push(List {
            number: self.last_list,
            items,
            ready: VecDeque::new(),
            used: self.clock,
        });
        self.page(self.last_list)
    }

    /// The next items. A list that can't go on is closed.
    fn page(&mut self, number: u32) -> Result<Answer, Problem> {
        let place = self.lists.iter().position(|list| list.number == number);
        let mut list = self.lists.swap_remove(place.ok_or(Problem::Changed)?);
        self.check_look()?;
        self.clock += 1;
        list.used = self.clock;

        let start = Instant::now();
        let (mut unreadable, mut has_hidden, mut is_end) = (0_u32, false, false);
        while list.ready.len() < MAX_ITEMS && start.elapsed() < self.server.times.page {
            match list.items.next() {
                None => {
                    is_end = true;
                    break;
                }
                Some(found) => match found? {
                    Found::Unreadable => unreadable = unreadable.saturating_add(1),
                    Found::Item(item) if self.can_see(&item) => list.ready.push_back(item),
                    Found::Item(_) => has_hidden = true,
                },
            }
        }
        // The access can have become less since the last page.
        let before = list.ready.len();
        list.ready.retain(|item| self.can_see(item));
        has_hidden |= list.ready.len() < before;
        let items = take_page(&mut list.ready);
        let is_last = is_end && list.ready.is_empty();
        let answer = Answer::Items {
            items,
            more: (!is_last).then_some(number),
            has_changed: is_last && list.items.has_changed(),
            unreadable,
            has_hidden,
        };
        if !is_last {
            self.lists.push(list);
        }
        Ok(answer)
    }

    fn can_see(&self, item: &Item) -> bool {
        matches!(item.kind, ItemKind::Folder) || self.is_shared(item.name.as_str())
    }

    fn child(&self, folder: Folder, object: u64) -> Result<Answer, Problem> {
        self.check_look()?;
        let item = self.local.item_in(folder, object)?;
        if item.as_ref().is_some_and(|item| !self.can_see(item)) {
            return Err(Problem::NotShared);
        }
        Ok(Answer::Child { item })
    }

    fn read(&mut self, file: Object, from: u64, length: u32) -> Result<(), LinkError> {
        let open = match self.open(file) {
            Ok(open) => open,
            Err(problem) => return self.reply(Err(problem)),
        };
        self.last_read = Some(Instant::now());
        self.out.send(&Answer::Reading {
            size: open.size(),
            modified: open.modified(),
            revision: open.revision(),
            just_changed: open.just_changed(),
        })?;
        let end = open.size().min(from.saturating_add(length.into()));
        let mut at = from;
        while at < end {
            let count = usize::try_from(end - at).unwrap_or(usize::MAX);
            let mut bytes = vec![0; count.min(Piece::MAX)];
            if let Err(problem) = open.read(at, &mut bytes) {
                return self.reply(Err(problem));
            }
            at += bytes.len() as u64;
            // There is at least one byte.
            let Some(bytes) = Piece::new(bytes) else {
                return self.reply(Err(Problem::Other));
            };
            self.out.send(&Answer::Data { bytes })?;
        }
        self.last_read = Some(Instant::now());
        let is_same = open.is_same();
        self.reply(is_same.then_some(Answer::Done).ok_or(Problem::Changed))
    }

    fn thumbnail(&self, file: Object, edge: u16) -> Result<Answer, Problem> {
        let revision = self.open(file)?.revision();
        let path = self.local.real_path(file).ok_or(Problem::Changed)?;
        let is_copying =
            self.sending.is_some() || self.last_read.is_some_and(|last| last.elapsed() < BUSY_FOR);
        let [quiet, copying] = self.server.times.picture;
        let app = Arc::clone(&self.server.app);
        let key = (file.storage, file.object, revision, edge);
        let patience = if is_copying { copying } else { quiet };
        let picture = self
            .pictures
            .get(key, patience, move || app.thumbnail(&path, edge));
        match picture {
            Made::Ready(picture) => {
                let picture = picture.and_then(Picture::new);
                Ok(picture.map_or(Answer::NoPicture, |bytes| Answer::Picture { bytes }))
            }
            Made::NotYet if is_copying => Err(Problem::Busy),
            Made::NotYet => Ok(Answer::NoPicture),
        }
    }

    fn begin(
        &mut self,
        folder: Folder,
        name: &Name,
        modified: Option<Date>,
    ) -> Result<Sending, Problem> {
        self.check_change()?;
        let way = self.local.way_to(folder, name.as_str());
        let way = way.ok_or(Problem::Changed)?;
        // First of all, so that a file never stays without anybody knowing where it is from.
        let claim = self.server.begun.add(&self.mac, folder.storage, way);
        let claim = claim.ok_or(Problem::Busy)?;
        match self.local.begin(folder, name, modified) {
            Ok(upload) => Ok(Sending { upload, claim }),
            Err(problem) => {
                claim.undo();
                Err(problem)
            }
        }
    }

    fn go_on(
        &mut self,
        file: Object,
        revision: u64,
        from: u64,
        modified: Option<Date>,
    ) -> Result<Sending, Problem> {
        self.check_change()?;
        let way = self.local.way_of(file).ok_or(Problem::Changed)?;
        let begun = &self.server.begun;
        if !begun.contains(&self.mac, file.storage, way.clone()) {
            return Err(Problem::Denied);
        }
        let claim = begun.add(&self.mac, file.storage, way);
        let claim = claim.ok_or(Problem::Busy)?;
        let upload = self.local.go_on(file, revision, from, modified)?;
        Ok(Sending { upload, claim })
    }

    fn reply_to_begin(
        &mut self,
        begun: Result<Sending, Problem>,
        file: Option<Object>,
    ) -> Result<(), LinkError> {
        match begun {
            Ok(sending) => {
                self.sending = Some(sending);
                self.out.send(&Answer::Done)
            }
            Err(problem) => {
                let is_there = |file: &Object| self.local.is_there(*file);
                self.not_sent(problem, file.filter(is_there).map(|file| file.object))
            }
        }
    }

    fn not_sent(&mut self, problem: Problem, left: Option<u64>) -> Result<(), LinkError> {
        self.order.not_sent();
        self.out.send(&Answer::NotSent { problem, left })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        if self.failed.is_none() {
            let written = self.sending.as_mut().ok_or(Problem::Other);
            let written = written.and_then(|sending| sending.upload.write(bytes));
            self.failed = written.err();
        }
        if self.order.waits_for_data() {
            return Ok(());
        }
        match self.failed.take() {
            None => self.out.send(&Answer::Done),
            Some(problem) => self.give_up(problem),
        }
    }

    /// Ends the sending. What has arrived stays if it can be continued.
    fn give_up(&mut self, problem: Problem) -> Result<(), LinkError> {
        let is_hopeless = matches!(problem, Problem::Full | Problem::FileTooLarge);
        let left = self.stop_sending(!is_hopeless);
        self.not_sent(problem, left)
    }

    /// Returns the ID of the file if it is still there.
    fn stop_sending(&mut self, keep: bool) -> Option<u64> {
        let Sending { upload, claim } = self.sending.take()?;
        let left = if keep { upload.keep() } else { upload.delete() };
        if left.is_none() {
            claim.finish();
        }
        left
    }

    fn finish(&mut self) -> Result<(), LinkError> {
        let finished = self.check_change().and_then(|()| {
            let sending = self.sending.as_mut().ok_or(Problem::Other)?;
            sending.upload.finish()
        });
        match finished {
            Ok(object) => {
                if let Some(sending) = self.sending.take() {
                    sending.claim.finish();
                }
                self.out.send(&Answer::Created { object })
            }
            Err(problem) => self.give_up(problem),
        }
    }

    fn cancel(&mut self, keep: bool) -> Result<(), LinkError> {
        if !keep && let Err(problem) = self.check_change() {
            // Deleting it would be a change too.
            return self.give_up(problem);
        }
        let left = self.stop_sending(keep);
        self.out.send(&Answer::Canceled { left })
    }
}
