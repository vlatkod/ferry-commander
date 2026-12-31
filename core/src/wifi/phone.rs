// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The phone's side: it answers the requests of a paired Mac.
//!
//! The phone decides for every request whether it is allowed, and nothing about copies. The
//! messages and their rules are in `docs/wifi-messages.md`.

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{Context, SHA256};
use ferry_link::{Fingerprint, Link, LinkError, Receiver, Sender};
use ferry_messages::{
    Abilities, Access, Answer, BUSY_FOR, Date, Farewell, Folder, Item, ItemKind, MAX_FOLDER,
    MAX_ITEMS, MAX_LISTS, MAX_STORAGES, Name, Object, PAGE_AFTER, Picture, Piece, Problem,
    Progress, Request, Requests, StorageInfo, Text, WORKING_EVERY, take_page,
};
use futures_util::FutureExt;

use super::begun::{Begun, Claim};
use super::pictures::{Made, Pictures};
use super::pulse::Pulse;
use crate::change::Modify;
use crate::import::media_kind;
use crate::local::shared::{FolderItems, Found, Left, OpenFile, SharedUpload, Unfinished};
use crate::local::{Local, LocalStorage};
use crate::transport::Connection;

/// How much of a file is read at once for a checksum.
const DIGEST_PIECE: usize = 1024 * 1024;

/// What the server needs of the app. Called from any thread.
pub trait PhoneApp: Send + Sync + 'static {
    /// What the person shares now. Ask Android each time, and don't remember it: this decides
    /// about every single request.
    fn access(&self) -> Access;

    /// The storages that are there now. Call [`PhoneServer::changed`] when that changes, but not
    /// from here, and not while holding a lock that this needs.
    fn storages(&self) -> Vec<LocalStorage>;

    /// The small picture of a photo or video from Android, encoded as an image, with a longer
    /// edge of about so many pixels. `None` if there is none.
    fn thumbnail(&self, file: &Path, edge: u16) -> Option<Vec<u8>>;

    /// A file has got this path, for example because a copy is complete. Android doesn't always
    /// notice that by itself, so tell its gallery. Return quickly.
    fn named(&self, file: &Path);

    /// What the Mac says about its copies, for the screen, or `None` if there is none. The name
    /// comes from the Mac, so show it without control characters, and not on the locked screen.
    /// A Mac can say this as often as it likes. Return quickly: the other Macs wait meanwhile.
    fn show(&self, mac: Fingerprint, progress: Option<&Progress>);

    /// The last connection of this Mac has ended, perhaps in the middle of a copy.
    fn left(&self, mac: Fingerprint);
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
    /// How the person calls this phone. Macs are told once it is known.
    name: Mutex<Option<Text>>,
    begun: Begun,
    times: Times,
    /// For all Macs together, so that connecting again and again doesn't start more of them.
    pictures: Pictures,
    state: Mutex<State>,
    left: Condvar,
    /// Held from asking the app for its storages until every connection has them, so that an
    /// older answer never replaces a newer one.
    storages: Mutex<()>,
    showing: Mutex<()>,
    /// What tests say instead of the real one.
    #[cfg(test)]
    pub(super) free: Mutex<Option<u64>>,
    #[cfg(test)]
    pub(super) digests: super::tests::Digests,
}

/// No Mac gets a larger picture this way, whatever it asks for. It would take much memory.
const MAX_EDGE: u16 = 1024;

#[derive(Debug, Clone, Copy)]
pub(super) struct Times {
    /// How often something is sent at least while an answer takes longer.
    pub(super) working: Duration,
    /// How long the items for one page of a folder are collected.
    pub(super) page: Duration,
    /// So many names are kept for all open lists together.
    pub(super) names: usize,
    /// How long is deleted before the Mac is asked whether to go on.
    pub(super) deleting: Duration,
    /// How long a picture may take if nothing is copied, and if something is.
    pub(super) picture: [Duration; 2],
}

impl Default for Times {
    fn default() -> Self {
        Self {
            // A little earlier than the other side expects it.
            working: WORKING_EVERY.saturating_sub(Duration::from_millis(500)),
            page: PAGE_AFTER,
            names: MAX_FOLDER,
            deleting: PAGE_AFTER,
            // The Mac asks again, and other requests don't have to wait for long.
            picture: [Duration::from_secs(1), Duration::from_millis(75)],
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
    is_stopped: Arc<AtomicBool>,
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
            name: Mutex::default(),
            begun: Begun::new(begun),
            times,
            pictures: Pictures::default(),
            state: Mutex::default(),
            left: Condvar::new(),
            storages: Mutex::default(),
            showing: Mutex::default(),
            #[cfg(test)]
            free: Mutex::default(),
            #[cfg(test)]
            digests: super::tests::Digests::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hold this while something is shown, so that the end of an old connection never comes after
    /// the progress of a new one.
    fn showing(&self) -> MutexGuard<'_, ()> {
        self.showing.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// Ends all connections that there are now, but new ones are possible.
    pub(crate) fn end_all(&self, why: Farewell) {
        self.end(why, |_| true);
    }

    fn end(&self, why: Farewell, is_meant: impl Fn(&Guest) -> bool) {
        let mut senders = HashMap::new();
        for (number, guest) in &self.state().open {
            if is_meant(guest) {
                guest.is_stopped.store(true, Ordering::Release);
                senders.insert(*number, guest.sender.clone());
            }
        }
        thread::scope(|scope| {
            for sender in senders.values() {
                scope.spawn(|| say_goodbye(sender, why));
            }
        });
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
        let turn = self.storages.lock();
        let turn = turn.unwrap_or_else(PoisonError::into_inner);
        let storages = self.app.storages();
        let guests: Vec<_> = {
            let state = self.state();
            let guests = state.open.values();
            let guests = guests.map(|guest| (guest.local.clone(), Arc::clone(&guest.pulse)));
            guests.collect()
        };
        // Looking at a card that is broken can take long, and must not keep `stop` waiting.
        for (local, pulse) in guests {
            local.set_storages(storages.clone());
            pulse.tell_change();
        }
        drop(turn);
    }

    /// The person calls this phone like this from now on. Macs that are connected learn it at
    /// once, and the others when they connect.
    pub fn rename(&self, name: &str) {
        let name = Text::new(name);
        // Held to the end, so that the name before never comes after this one.
        let mut own = self.name.lock().unwrap_or_else(PoisonError::into_inner);
        *own = Some(name.clone());
        for guest in self.state().open.values() {
            guest.pulse.tell_name(name.clone());
        }
    }

    /// Whether a Mac is connected.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        !self.state().open.is_empty()
    }

    /// Answers a Mac until the connection ends. Give it a thread of its own.
    pub fn serve(&self, link: Link) -> ServeEnd {
        self.serve_if(link, || true)
    }

    /// Like [`serve`](Self::serve), if the connection is still wanted. That is asked under the
    /// lock which ending connections needs too, so none slips through that was given up a moment
    /// before.
    pub(super) fn serve_if(&self, link: Link, is_wanted: impl FnOnce() -> bool) -> ServeEnd {
        let Link {
            device,
            sender,
            receiver,
            ..
        } = link;
        let pulse = Arc::new(Pulse::new(sender.clone(), self.times.working));
        let is_stopped = Arc::<AtomicBool>::default();
        // Its storages come later, because looking for them can take long, and it must be possible
        // to end the connection meanwhile.
        let local = Local::new(Vec::new());
        let number = {
            let mut state = self.state();
            state.count += 1;
            let number = state.count;
            let guest = Guest {
                mac: device,
                local: local.clone(),
                sender: sender.clone(),
                pulse: Arc::clone(&pulse),
                is_stopped: Arc::clone(&is_stopped),
            };
            (state.is_started && is_wanted()).then(|| {
                state.open.insert(number, guest);
                number
            })
        };
        let Some(number) = number else {
            // The person has stopped it while the phone was still connecting.
            say_goodbye(&sender, Farewell::Stopped);
            return ServeEnd::ByPhone;
        };
        {
            // After it was noted above, so that no new name gets lost in between.
            let name = self.name.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(name) = &*name {
                pulse.tell_name(name.clone());
            }
        }
        let leaving = Leaving {
            server: self,
            number,
            mac: device,
        };
        {
            let turn = self.storages.lock();
            let _turn = turn.unwrap_or_else(PoisonError::into_inner);
            local.set_storages(self.app.storages());
        }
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
                last_bytes: None,
                deleting: None,
                is_stopped: &is_stopped,
            };
            visit.run(receiver)
        });
        drop(leaving);
        match ended {
            _ if is_stopped.load(Ordering::Acquire) => ServeEnd::ByPhone,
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
struct Leaving<'a> {
    server: &'a PhoneServer,
    number: u64,
    mac: Fingerprint,
}

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        let _turn = self.server.showing();
        let is_last = {
            let mut state = self.server.state();
            state.open.remove(&self.number);
            !state.open.values().any(|guest| guest.mac == self.mac)
        };
        self.server.left.notify_all();
        // Otherwise the Mac has a newer connection, and its progress must stay.
        if is_last {
            // This can run because the app has panicked. A second panic would end the whole app.
            let left = AssertUnwindSafe(|| self.server.app.left(self.mac));
            let _ = catch_unwind(left);
        }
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
    last_bytes: Option<Instant>,
    /// The folder that the Mac may ask to go on with.
    deleting: Option<Unfinished>,
    is_stopped: &'a AtomicBool,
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
            sending.keep();
        }
    }
}

impl Sending {
    /// Leaves what has arrived, so that it can be continued. Returns its ID if it is still there.
    fn keep(self) -> Option<u64> {
        Self::note(&self.claim, &self.upload.keep())
    }

    /// Returns its ID if it can't be deleted. Then it can be continued too.
    fn delete(self) -> Option<u64> {
        Self::note(&self.claim, &self.upload.delete())
    }

    fn note(claim: &Claim, left: &Left) -> Option<u64> {
        match left {
            Left::File(object, file) => {
                claim.keep(file);
                return Some(*object);
            }
            Left::Nothing => claim.forget(),
            // A card that comes back still has it. Which file it is was noted at the start.
            Left::Unknown => {}
        }
        None
    }
}

impl Visit<'_> {
    fn run(mut self, mut receiver: Receiver) -> Result<Farewell, LinkError> {
        loop {
            let body = receiver.receive()?;
            self.out.begin();
            // The person has ended it, and the Mac doesn't know yet.
            if self.is_stopped.load(Ordering::Acquire) {
                // Hanging up before it has read the goodbye would lose the reason. If it doesn't
                // hang up itself, `end` cuts the connection.
                continue;
            }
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

    /// Also refuses numbers that nobody has, so that nobody can count hidden files.
    fn check_file(&self, file: Object) -> Result<(), Problem> {
        self.check_look()?;
        match self.local.name_of(file) {
            Some(name) if self.is_shared(&name) => Ok(()),
            None if self.access == Access::AllFiles => Err(Problem::Changed),
            _ => Err(Problem::NotShared),
        }
    }

    fn open(&self, file: Object) -> Result<OpenFile, Problem> {
        self.check_file(file)?;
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
            Request::Digest { file, from, to } => self.digest(file, from, to),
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
                .map(|revision| self.named(item, revision)),
            Request::Move { item, to, revision } => self
                .check_change()
                .and_then(|()| self.local.move_shared(item, to, revision))
                .map(|revision| self.named(item, revision)),
            Request::Delete {
                item,
                revision,
                goes_on,
            } => self
                .check_change()
                .and_then(|()| {
                    let time = self.server.times.deleting;
                    let begun = self.deleting.take();
                    if goes_on {
                        let begun = begun.ok_or(Problem::Changed)?;
                        self.local.go_on_deleting(item, begun, time)
                    } else {
                        self.local.delete_shared(item, revision, time)
                    }
                })
                .map(|unfinished| {
                    self.deleting = unfinished;
                    match &self.deleting {
                        None => Answer::Done,
                        Some(unfinished) => Answer::Deleting {
                            is_any_gone: unfinished.is_any_gone,
                        },
                    }
                }),
            Request::DeleteEmpty { item } => self
                .check_change()
                .and_then(|()| self.local.delete_empty_shared(item))
                .map(|()| Answer::Done),
            // `Requests` has checked that never more than the size arrives, and that nothing is
            // missing at the end.
            Request::Send {
                folder,
                name,
                size,
                modified,
            } => {
                let begun = self.begin(folder, &name, size, modified);
                return self.reply_to_begin(begun, None);
            }
            Request::Resume {
                file,
                revision,
                from,
                size,
                modified,
            } => {
                let begun = self.go_on(file, revision, (from, size), modified);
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
                let _turn = self.server.showing();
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
            #[cfg(test)]
            let storage = crate::Storage {
                free: self.server.free.lock().unwrap().unwrap_or(storage.free),
                shares: crate::Shares::AllFiles,
                ..storage
            };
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
        let most = self.server.times.names;
        let count = |lists: &[List]| lists.iter().map(|list| list.items.count()).sum::<usize>();
        // Their names need memory.
        while self.lists.len() >= MAX_LISTS
            || (!self.lists.is_empty() && count(&self.lists) + items.count() > most)
        {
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
        let (mut unreadable, mut is_end) = (0_u32, false);
        while list.ready.len() < MAX_ITEMS && start.elapsed() < self.server.times.page {
            match list.items.next() {
                None => {
                    is_end = true;
                    break;
                }
                Some(found) => match found? {
                    Found::Unreadable => unreadable = unreadable.saturating_add(1),
                    Found::Item(item) if self.can_see(&item) => list.ready.push_back(item),
                    Found::Item(_) => {}
                },
            }
        }
        // The access can have become less since the last page.
        list.ready.retain(|item| self.can_see(item));
        let items = take_page(&mut list.ready);
        let is_last = is_end && list.ready.is_empty();
        let answer = Answer::Items {
            items,
            more: (!is_last).then_some(number),
            has_changed: is_last && list.items.has_changed(),
            unreadable,
            // Android leaves out the others without a word, so nobody knows whether there are any.
            has_hidden: self.access != Access::AllFiles,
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
        if self.access != Access::AllFiles {
            // The same for hidden ones, wherever they are, and for numbers that nobody has.
            let storage = folder.storage;
            let item = self.local.item(Object { storage, object });
            if !item.is_ok_and(|item| self.can_see(&item)) {
                return Err(Problem::NotShared);
            }
        }
        let item = self.local.item_in(folder, object)?;
        Ok(Answer::Child { item })
    }

    fn read(&mut self, file: Object, from: u64, length: u32) -> Result<(), LinkError> {
        let open = match self.open(file) {
            Ok(open) => open,
            Err(problem) => return self.reply(Err(problem)),
        };
        self.last_bytes = Some(Instant::now());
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
            self.look_at_access();
            if let Err(problem) = self.check_file(file) {
                return self.reply(Err(problem));
            }
            // There is at least one byte.
            let Some(bytes) = Piece::new(bytes) else {
                return self.reply(Err(Problem::Other));
            };
            self.out.send(&Answer::Data { bytes })?;
        }
        self.last_bytes = Some(Instant::now());
        let is_same = open.is_same();
        self.reply(is_same.then_some(Answer::Done).ok_or(Problem::Changed))
    }

    /// Only files have a revision.
    fn named(&self, item: Object, revision: Option<u64>) -> Answer {
        if revision.is_some()
            && let Some(path) = self.local.real_path(item)
        {
            self.server.app.named(&path);
        }
        Answer::Renamed { revision }
    }

    fn digest(&mut self, file: Object, from: u64, to: u64) -> Result<Answer, Problem> {
        let open = self.open(file)?;
        let start = Instant::now();
        let end = open.size().min(to);
        if end <= from {
            // The Mac has seen more of it.
            return Err(Problem::Changed);
        }
        let mut hash = Context::new(&SHA256);
        let mut at = from;
        while at < end && (at == from || start.elapsed() < self.server.times.page) {
            let count = usize::try_from(end - at).unwrap_or(usize::MAX);
            let mut bytes = vec![0; count.min(DIGEST_PIECE)];
            open.read(at, &mut bytes)?;
            hash.update(&bytes);
            at += bytes.len() as u64;
            self.look_at_access();
            self.check_file(file)?;
        }
        self.last_bytes = Some(Instant::now());
        if !open.is_same() {
            return Err(Problem::Changed);
        }
        let hash = hash.finish();
        #[cfg(test)]
        self.server.digests.pass()?;
        Ok(Answer::Digest {
            revision: open.revision(),
            to: at,
            sha256: hash.as_ref().try_into().map_err(|_| Problem::Other)?,
        })
    }

    fn thumbnail(&mut self, file: Object, edge: u16) -> Result<Answer, Problem> {
        let edge = edge.min(MAX_EDGE);
        let revision = self.open(file)?.revision();
        let path = self.local.real_path(file).ok_or(Problem::Changed)?;
        let is_copying = self.sending.is_some()
            || self
                .last_bytes
                .is_some_and(|last| last.elapsed() < BUSY_FOR);
        let [quiet, copying] = self.server.times.picture;
        let app = Arc::clone(&self.server.app);
        let key = (path.clone(), revision, edge);
        let patience = if is_copying { copying } else { quiet };
        let picture = self
            .server
            .pictures
            .get(&key, patience, move || app.thumbnail(&path, edge));
        // That can take a second, and the person can have changed what is shared.
        self.look_at_access();
        self.check_file(file)?;
        match picture {
            Made::Ready(picture) => {
                let picture = picture.and_then(Picture::new);
                Ok(picture.map_or(Answer::NoPicture, |bytes| Answer::Picture { bytes }))
            }
            Made::NotYet => Err(Problem::Busy),
        }
    }

    fn begin(
        &mut self,
        folder: Folder,
        name: &Name,
        size: u64,
        modified: Option<Date>,
    ) -> Result<Sending, Problem> {
        self.check_change()?;
        let way = self.local.way_to(folder, name.as_str());
        let way = way.ok_or(Problem::Changed)?;
        let claim = self.server.begun.claim(&self.mac, folder.storage, way);
        let claim = claim.ok_or(Problem::Busy)?;
        let upload = self.local.begin(folder, name, modified)?;
        Ok(Self::noted(upload, claim, size))
    }

    fn noted(upload: SharedUpload, claim: Claim, size: u64) -> Sending {
        if let Some(file) = upload.traits() {
            claim.open(&file, size);
        }
        Sending { upload, claim }
    }

    fn go_on(
        &mut self,
        file: Object,
        revision: u64,
        (from, size): (u64, u64),
        modified: Option<Date>,
    ) -> Result<Sending, Problem> {
        self.check_change()?;
        let way = self.local.way_of(file).ok_or(Problem::Changed)?;
        let claim = self.server.begun.claim(&self.mac, file.storage, way);
        let claim = claim.ok_or(Problem::Busy)?;
        if !claim.is_begun(&self.local.traits_of(file, revision)?) {
            return Err(Problem::Denied);
        }
        let upload = self.local.go_on(file, revision, from, modified)?;
        Ok(Self::noted(upload, claim, size))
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
                let is_allowed = self.check_change().is_ok();
                let is_there = |file: &Object| is_allowed && self.local.is_there(*file);
                self.not_sent(problem, file.filter(is_there).map(|file| file.object))
            }
        }
    }

    fn not_sent(&mut self, problem: Problem, left: Option<u64>) -> Result<(), LinkError> {
        self.order.not_sent();
        self.out.send(&Answer::NotSent { problem, left })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        // The access can have become less since the part was announced.
        if self.failed.is_none() {
            self.failed = self.check_change().err();
        }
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

    /// Ends the sending. What has arrived stays, and the Mac decides what happens to it.
    fn give_up(&mut self, problem: Problem) -> Result<(), LinkError> {
        let left = self.sending.take().and_then(Sending::keep);
        self.not_sent(problem, left)
    }

    fn finish(&mut self) -> Result<(), LinkError> {
        let finished = self.check_change().and_then(|()| {
            self.last_bytes = Some(Instant::now());
            let sending = self.sending.as_mut().ok_or(Problem::Other)?;
            sending.upload.finish()
        });
        match finished {
            Ok(object) => {
                if let Some(sending) = self.sending.take() {
                    sending.claim.forget();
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
        let end = if keep { Sending::keep } else { Sending::delete };
        let left = self.sending.take().and_then(end);
        self.out.send(&Answer::Canceled { left })
    }
}
