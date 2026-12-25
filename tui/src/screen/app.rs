// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the screen is doing. It is told what has happened and says what to do about it. It
//! never waits, draws or uses a phone itself, so tests can run it step by step.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use tether_core::{
    DeviceId, DevicePath, NewOperation, OnConflict, OperationId, Route, Storage, TransferId,
    TransferState,
};

use super::pane::{Item, Pane, Place, Reading};
use super::release::{Holder, Service, Use};
use super::words;

/// A connected phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phone {
    pub id: DeviceId,
    /// To show, without control characters.
    pub name: String,
    /// As the phone gives it.
    pub model: Option<String>,
    pub status: Status,
    /// Goes up when it is back after its connection has ended.
    pub connections: u64,
    pub location: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Ready(Vec<Storage>),
    Locked,
    InUse,
    Connecting,
    /// Technical detail, without control characters.
    Broken(String),
}

/// A transfer, as far as the screen needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: TransferId,
    pub operation: OperationId,
    pub device: DeviceId,
    /// To show, without control characters.
    pub name: String,
    pub route: Route,
    pub moves: bool,
    pub state: TransferState,
    pub is_stopping: bool,
    pub bytes: u64,
    pub total_bytes: u64,
    pub speed: Option<u64>,
    pub copied: usize,
    pub skipped: usize,
    pub kept: usize,
    /// Links and other things that are never copied.
    pub left_out: usize,
    /// Why it has failed, as text to show.
    pub error: Option<String>,
}

impl Job {
    fn can_pause(&self) -> bool {
        matches!(
            self.state,
            TransferState::Queued
                | TransferState::Running
                | TransferState::Verifying
                | TransferState::Interrupted
                | TransferState::Locked
        ) && !self.is_stopping
    }
}

/// An answer to [`Effect::Read`].
#[derive(Debug)]
pub enum Listed {
    Some(Vec<Item>),
    End {
        unreadable: usize,
        free: Option<u64>,
    },
    /// The reason, as text to show.
    Failed(String),
}

#[derive(Debug)]
pub enum Event {
    Key(KeyEvent),
    Paste(String),
    /// Only draw again.
    Resized,
    Phones {
        phones: Vec<Phone>,
        /// The system can't list USB devices.
        has_problem: bool,
    },
    Jobs {
        jobs: Vec<Job>,
        is_unsaved: bool,
    },
    Listed {
        side: usize,
        request: u64,
        listed: Listed,
    },
    /// Who uses a phone.
    Looked {
        device: DeviceId,
        usage: Use,
    },
    /// Releasing a phone is over.
    Released {
        device: DeviceId,
        has_worked: bool,
    },
    /// Someone has asked the program to end.
    Signal,
    /// The queue has finished everything after [`Effect::Quit`].
    Finished,
    /// A part of the program has ended because of a mistake in it.
    Broken,
}

#[derive(Debug)]
pub enum Effect {
    Read {
        side: usize,
        request: u64,
        place: Place,
    },
    Add(NewOperation),
    Pause(Vec<TransferId>),
    Resume(Vec<TransferId>),
    /// Look at all phones now.
    Check,
    /// Find out who uses a phone.
    Look {
        device: DeviceId,
        location: u64,
    },
    Release {
        device: DeviceId,
        location: u64,
    },
    /// End gently. [`Event::Finished`] comes when that is done.
    Quit,
    /// End at once.
    Leave,
}

/// What is above the panes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    Help,
    /// Something that the user has to know before going on.
    Notice(String),
    Info {
        item: Item,
        place: Place,
    },
    Places {
        places: Vec<Spot>,
        selected: usize,
    },
    /// The number of unfinished transfers.
    Quit(usize),
}

/// A line in the list of places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    pub label: String,
    pub place: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Good,
    Bad,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// It isn't.
    No,
    /// Waiting for the phone to finish its request.
    Soon,
    Now,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "they have nothing to do with each other"
)]
pub struct App {
    pub panes: [Pane; 2],
    pub active: usize,
    pub phones: Vec<Phone>,
    pub has_usb_problem: bool,
    pub jobs: Vec<Job>,
    pub is_unsaved: bool,
    pub overlay: Option<Overlay>,
    /// The user is typing the filter of the active pane.
    pub is_filtering: bool,
    pub message: Message,
    pub uses: HashMap<DeviceId, Use>,
    pub ending: Ending,
    /// The window is large enough. Without that, nobody sees what a key does.
    pub is_visible: bool,
    /// Why nothing can be copied, as text to show.
    pub no_queue: Option<String>,
    /// One at a time.
    releasing: Option<DeviceId>,
    shows_hidden: bool,
    home: PathBuf,
    /// Also of phones that are gone.
    names: HashMap<DeviceId, String>,
    /// Operations that weren't over the last time.
    unfinished: BTreeSet<OperationId>,
    is_first_look: bool,
    has_signal: bool,
    ticks: u32,
    effects: Vec<Effect>,
}

/// While something is copied, folders are only read again after this many ticks.
const BUSY_TICKS: u32 = 5;

impl App {
    /// `here` is the folder that the left pane starts in.
    pub fn new(here: PathBuf, home: PathBuf, no_queue: Option<String>) -> Self {
        let mut app = Self {
            panes: [Pane::new(Place::Mac(here)), Pane::new(Place::AnyPhone)],
            active: 0,
            phones: Vec::new(),
            has_usb_problem: false,
            jobs: Vec::new(),
            is_unsaved: false,
            overlay: None,
            is_filtering: false,
            message: Message {
                text: words::WELCOME.into(),
                tone: Tone::Plain,
            },
            uses: HashMap::new(),
            ending: Ending::No,
            is_visible: true,
            no_queue,
            releasing: None,
            shows_hidden: false,
            home,
            names: HashMap::new(),
            unfinished: BTreeSet::new(),
            is_first_look: true,
            has_signal: false,
            ticks: 0,
            effects: Vec::new(),
        };
        app.read(0);
        app
    }

    /// What to do now. Each one is returned once.
    pub fn effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
            Event::Paste(text) if self.is_filtering => self.type_filter(&text),
            Event::Key(_) | Event::Paste(_) | Event::Resized => {}
            Event::Phones {
                phones,
                has_problem,
            } => {
                self.has_usb_problem = has_problem;
                self.phones_changed(phones);
            }
            Event::Jobs { jobs, is_unsaved } => {
                self.is_unsaved = is_unsaved;
                self.jobs_changed(jobs);
            }
            Event::Listed {
                side,
                request,
                listed,
            } => self.listed(side, request, listed),
            Event::Looked { device, usage } => {
                if self.is_in_use(&device) {
                    self.uses.insert(device, usage);
                }
            }
            Event::Released { device, has_worked } => {
                self.releasing = None;
                if self.message.text == words::RELEASING {
                    self.say(Tone::Plain, "");
                }
                if !has_worked && self.is_in_use(&device) {
                    self.say(Tone::Bad, words::still_held(&self.name(&device)));
                }
            }
            Event::Signal => {
                // Closing the window sends one, also if this is ending already. Only another
                // one means "at once".
                if std::mem::replace(&mut self.has_signal, true) {
                    self.leave();
                } else if self.ending == Ending::No {
                    self.quit();
                }
            }
            Event::Finished => self.ending = Ending::Now,
            Event::Broken => {
                if self.ending == Ending::No {
                    self.quit();
                }
            }
        }
    }

    /// Every two seconds.
    pub fn tick(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        // Reading a large folder again and again would slow the copies down.
        if !self.is_busy() || self.ticks.is_multiple_of(BUSY_TICKS) {
            self.read_outdated();
        }
        // Who uses a phone can change without any news about the phone.
        for phone in &self.phones {
            if phone.status == Status::InUse {
                self.effects.push(Effect::Look {
                    device: phone.id.clone(),
                    location: phone.location,
                });
            }
        }
    }

    // Looking things up

    pub fn pane(&self) -> &Pane {
        &self.panes[self.active]
    }

    fn pane_mut(&mut self) -> &mut Pane {
        &mut self.panes[self.active]
    }

    pub fn phone(&self, id: &DeviceId) -> Option<&Phone> {
        self.phones.iter().find(|phone| phone.id == *id)
    }

    fn is_in_use(&self, id: &DeviceId) -> bool {
        self.phone(id)
            .is_some_and(|phone| phone.status == Status::InUse)
    }

    /// The name of a phone, also if it is gone.
    pub fn name(&self, id: &DeviceId) -> String {
        let name = self.names.get(id).cloned();
        name.unwrap_or_else(|| words::UNNAMED.into())
    }

    /// Whether the files in a pane can be used.
    pub fn is_usable(&self, side: usize) -> bool {
        match &self.panes[side].place {
            Place::Mac(_) => true,
            Place::Phone {
                device, storage, ..
            } => {
                storage.is_some()
                    && self
                        .phone(device)
                        .is_some_and(|phone| matches!(phone.status, Status::Ready(_)))
            }
            Place::AnyPhone => false,
        }
    }

    pub fn place_name(&self, place: &Place) -> String {
        match place {
            Place::Mac(path) => words::mac_path(path, &self.home),
            Place::Phone {
                device,
                storage,
                path,
            } => {
                // Like in the paths for the commands, only another storage than the internal one
                // is named.
                let internal = self.phone(device).and_then(|phone| match &phone.status {
                    Status::Ready(storages) => Storage::internal(storages),
                    _ => None,
                });
                let storage = storage.as_ref();
                let storage = storage.filter(|s| internal.is_some_and(|i| i.id != s.id));
                words::phone_path(&self.name(device), storage.map(|s| s.name.as_str()), path)
            }
            Place::AnyPhone => words::PHONE.into(),
        }
    }

    pub fn unfinished(&self) -> usize {
        let unfinished = self.jobs.iter().filter(|job| !job.state.is_finished());
        unfinished.count()
    }

    /// Something is being copied, or will be without anybody doing anything.
    pub fn is_busy(&self) -> bool {
        self.jobs.iter().any(|job| {
            matches!(
                job.state,
                TransferState::Running | TransferState::Verifying | TransferState::Queued
            )
        })
    }

    pub fn has_paused_all(&self) -> bool {
        let mut unfinished = self
            .jobs
            .iter()
            .filter(|job| !job.state.is_finished())
            .peekable();
        unfinished.peek().is_some() && unfinished.all(|job| job.state == TransferState::Paused)
    }

    fn say(&mut self, tone: Tone, text: impl Into<String>) {
        self.message = Message {
            text: text.into(),
            tone,
        };
    }

    // Keys

    fn key(&mut self, key: KeyEvent) {
        let has_control = key.modifiers.contains(KeyModifiers::CONTROL);
        if has_control && matches!(key.code, KeyCode::Char('c' | 'C')) {
            // Twice always ends the program, whatever is open.
            if matches!(self.overlay, Some(Overlay::Quit(_))) {
                self.overlay = None;
                self.quit();
            } else {
                self.ask_to_quit();
            }
            return;
        }
        if self.ending != Ending::No {
            if matches!(key.code, KeyCode::Char('q') | KeyCode::F(10)) {
                self.leave();
            }
            return;
        }
        if !self.is_visible {
            if matches!(key.code, KeyCode::Char('q') | KeyCode::F(10)) {
                // The question couldn't be read. Nothing is lost by ending: the transfers are
                // saved.
                self.quit();
            }
            return;
        }
        if self.overlay.is_some() {
            self.overlay_key(key);
        } else if self.is_filtering {
            self.filter_key(key, has_control);
        } else if has_control {
            if matches!(key.code, KeyCode::Char('l' | 'L')) {
                self.refresh_all();
            }
        } else if !key.modifiers.contains(KeyModifiers::ALT) {
            self.pane_key(key.code);
        }
    }

    fn pane_key(&mut self, code: KeyCode) {
        let page = isize::try_from(self.pane().height.saturating_sub(1).max(1)).unwrap_or(1);
        match code {
            KeyCode::Char('?') | KeyCode::F(1) => self.overlay = Some(Overlay::Help),
            KeyCode::Char('q') | KeyCode::F(10) => self.ask_to_quit(),
            KeyCode::Tab | KeyCode::BackTab => self.active = 1 - self.active,
            KeyCode::Char('d') => self.show_places(),
            KeyCode::Char('p') => self.pause_or_resume(),
            KeyCode::Char('h') => self.toggle_hidden(),
            _ if !self.is_usable(self.active) => self.problem_key(code),
            KeyCode::Up => self.pane_mut().move_by(-1),
            KeyCode::Down => self.pane_mut().move_by(1),
            KeyCode::PageUp => self.pane_mut().move_by(-page),
            KeyCode::PageDown => self.pane_mut().move_by(page),
            KeyCode::Home => self.pane_mut().go_to(0),
            KeyCode::End => self.pane_mut().go_to(usize::MAX),
            KeyCode::Enter => self.open_current(),
            KeyCode::Backspace => self.open_parent(),
            KeyCode::Char(' ') => self.pane_mut().toggle_mark(),
            KeyCode::Char('*') => self.pane_mut().toggle_all(),
            KeyCode::Char('/') => {
                self.is_filtering = true;
                self.say(Tone::Plain, "");
            }
            KeyCode::Esc => self.pane_mut().set_filter(String::new()),
            KeyCode::Char('v') | KeyCode::F(3) => self.show_info(),
            KeyCode::Char('c') | KeyCode::F(5) => self.copy(false),
            KeyCode::Char('m') | KeyCode::F(6) => self.copy(true),
            _ => {}
        }
    }

    /// For a pane that says why its phone can't be used.
    fn problem_key(&mut self, code: KeyCode) {
        let phone = self.pane().place.device().and_then(|id| self.phone(id));
        match (code, phone) {
            (KeyCode::Enter, _) => {
                self.effects.push(Effect::Check);
                self.say(Tone::Plain, words::TRYING_AGAIN);
            }
            (KeyCode::Char('x'), Some(phone)) => {
                let usage = self.uses.get(&phone.id);
                if usage.and_then(Use::releasable).is_none() {
                    return;
                }
                if self.releasing.is_some() {
                    return;
                }
                let (device, location) = (phone.id.clone(), phone.location);
                self.say(Tone::Plain, words::RELEASING);
                self.releasing = Some(device.clone());
                self.effects.push(Effect::Release { device, location });
            }
            _ => {}
        }
    }

    fn filter_key(&mut self, key: KeyEvent, has_control: bool) {
        match key.code {
            KeyCode::Enter => self.is_filtering = false,
            KeyCode::Esc => {
                self.is_filtering = false;
                self.pane_mut().set_filter(String::new());
            }
            KeyCode::Backspace => {
                let mut filter = self.pane().filter.clone();
                filter.pop();
                self.pane_mut().set_filter(filter);
            }
            KeyCode::Char('u') if has_control => self.pane_mut().set_filter(String::new()),
            KeyCode::Char(c) if !has_control => self.type_filter(&c.to_string()),
            KeyCode::Up => self.pane_mut().move_by(-1),
            KeyCode::Down => self.pane_mut().move_by(1),
            _ => {}
        }
    }

    fn type_filter(&mut self, text: &str) {
        let mut filter = self.pane().filter.clone();
        filter.extend(text.chars().filter(|c| !crate::text::is_unsafe(*c)));
        self.pane_mut().set_filter(filter);
    }

    fn overlay_key(&mut self, key: KeyEvent) {
        let Some(overlay) = &mut self.overlay else {
            return;
        };
        match overlay {
            Overlay::Help | Overlay::Notice(_) | Overlay::Info { .. } => self.overlay = None,
            Overlay::Quit(_) => match key.code {
                KeyCode::Char('y' | 'Y') => {
                    self.overlay = None;
                    self.quit();
                }
                KeyCode::Char('n' | 'N') | KeyCode::Esc => self.overlay = None,
                _ => {}
            },
            Overlay::Places { places, selected } => {
                let last = places.len().saturating_sub(1);
                match key.code {
                    KeyCode::Up => *selected = selected.checked_sub(1).unwrap_or(last),
                    KeyCode::Down => *selected = if *selected >= last { 0 } else { *selected + 1 },
                    KeyCode::Enter => {
                        let place = places.get(*selected).map(|spot| spot.place.clone());
                        self.choose(place);
                    }
                    KeyCode::Char(digit @ '1'..='9') => {
                        let index = digit.to_digit(10).unwrap_or(0) as usize - 1;
                        if let Some(spot) = places.get(index) {
                            let place = spot.place.clone();
                            self.choose(Some(place));
                        }
                    }
                    KeyCode::Esc | KeyCode::Char('q' | 'd') => self.overlay = None,
                    _ => {}
                }
            }
        }
    }

    // Going somewhere

    fn choose(&mut self, place: Option<Place>) {
        self.overlay = None;
        if let Some(place) = place {
            self.open(self.active, place, None);
        }
    }

    fn open(&mut self, side: usize, place: Place, at: Option<String>) {
        self.is_filtering = false;
        self.panes[side].open(place, at);
        self.read(side);
    }

    fn open_current(&mut self) {
        let pane = self.pane();
        let Some(item) = pane.current() else {
            // The row that leads up, unless there is nothing at all.
            if pane.cursor == 0 {
                self.open_parent();
            }
            return;
        };
        if !item.is_folder() {
            self.show_info();
            return;
        }
        match pane.place.child(&item.name) {
            Some(place) => self.open(self.active, place, None),
            None => self.say(Tone::Bad, words::UNUSABLE_NAME),
        }
    }

    fn open_parent(&mut self) {
        if let Some((place, name)) = self.pane().place.parent() {
            self.open(self.active, place, Some(name));
        }
    }

    fn show_info(&mut self) {
        let pane = self.pane();
        if let Some(item) = pane.current().cloned() {
            let place = pane.place.clone();
            self.overlay = Some(Overlay::Info { item, place });
        }
    }

    fn show_places(&mut self) {
        let places = self.places();
        let here = &self.pane().place;
        let selected = places
            .iter()
            .position(|spot| is_same_spot(&spot.place, here));
        self.overlay = Some(Overlay::Places {
            places,
            selected: selected.unwrap_or(0),
        });
    }

    /// Phones can come, go and be unlocked while the user looks at the list.
    fn update_places(&mut self) {
        let now = self.places();
        let Some(Overlay::Places { places, selected }) = &mut self.overlay else {
            return;
        };
        let old = places.get(*selected).map(|spot| &spot.place);
        let same = |place: &Place| now.iter().position(|spot| is_same_spot(&spot.place, place));
        *selected = old.and_then(same).unwrap_or(0);
        *places = now;
    }

    fn places(&self) -> Vec<Spot> {
        let mac = |label: &str, path: PathBuf| Spot {
            label: label.into(),
            place: Place::Mac(path),
        };
        let mut places = vec![
            mac(words::HOME, self.home.clone()),
            mac(words::WHOLE_MAC, "/".into()),
        ];
        for phone in &self.phones {
            let place = |storage: Option<&Storage>| Place::Phone {
                device: phone.id.clone(),
                storage: storage.cloned(),
                path: top(),
            };
            if let Status::Ready(storages) = &phone.status {
                places.extend(storages.iter().map(|storage| Spot {
                    label: words::storage(&phone.name, storage),
                    place: place(Some(storage)),
                }));
            } else {
                places.push(Spot {
                    label: words::unready_phone(&phone.name, &phone.status),
                    place: place(None),
                });
            }
        }
        places
    }

    fn toggle_hidden(&mut self) {
        self.shows_hidden = !self.shows_hidden;
        for pane in &mut self.panes {
            pane.show_hidden(self.shows_hidden);
        }
        self.say(Tone::Plain, words::hidden_files(self.shows_hidden));
    }

    // Reading folders

    fn read(&mut self, side: usize) {
        // An answer to the last question isn't wanted any more.
        self.panes[side].request += 1;
        if self.ending != Ending::No || !self.find_storage(side) {
            return;
        }
        let pane = &mut self.panes[side];
        pane.is_outdated = false;
        pane.refresh();
        self.effects.push(Effect::Read {
            side,
            request: pane.request,
            place: pane.place.clone(),
        });
    }

    /// Finds the storage of a pane by what it is, because its number may belong to another one
    /// by now. Returns whether the folder can be read.
    fn find_storage(&mut self, side: usize) -> bool {
        let Place::Phone {
            device, storage, ..
        } = &self.panes[side].place
        else {
            return self.panes[side].place != Place::AnyPhone;
        };
        let Some(Status::Ready(storages)) = self.phone(device).map(|phone| &phone.status) else {
            return false;
        };
        let now = match storage {
            Some(storage) => same_storage(storage, storages),
            None => Storage::internal(storages),
        };
        let now = now.cloned();
        let pane = &mut self.panes[side];
        if now.is_none() {
            pane.fail(words::STORAGE_GONE.into());
            return false;
        }
        if let Place::Phone { storage, .. } = &mut pane.place {
            *storage = now;
        }
        true
    }

    /// Reads folders in which something was copied. One that is still being read isn't
    /// started again, or it might never be finished.
    fn read_outdated(&mut self) {
        for side in 0..2 {
            let pane = &self.panes[side];
            let is_reading = matches!(pane.reading, Reading::First | Reading::Again(_));
            if pane.is_outdated && !is_reading && self.is_usable(side) {
                self.read(side);
            }
        }
    }

    fn refresh_all(&mut self) {
        for side in 0..2 {
            if self.is_usable(side) {
                self.read(side);
            }
        }
    }

    fn listed(&mut self, side: usize, request: u64, listed: Listed) {
        let pane = &mut self.panes[side];
        if pane.request != request {
            return;
        }
        match listed {
            Listed::Some(items) => pane.add(items),
            Listed::End { unreadable, free } => pane.finish(unreadable, free),
            Listed::Failed(reason) => pane.fail(reason),
        }
    }

    // Phones

    fn phones_changed(&mut self, phones: Vec<Phone>) {
        for phone in &phones {
            self.names.insert(phone.id.clone(), phone.name.clone());
        }
        let old = std::mem::replace(&mut self.phones, phones);
        let in_use: Vec<_> = (self.phones.iter())
            .filter(|phone| phone.status == Status::InUse)
            .map(|phone| phone.id.clone())
            .collect();
        self.uses.retain(|id, _| in_use.contains(id));
        for phone in self.phones.clone() {
            let before = old.iter().find(|old| old.id == phone.id);
            if before.map(|old| &old.status) != Some(&phone.status) {
                self.tell(&phone, before);
            }
        }
        for gone in &old {
            if self.phone(&gone.id).is_none() {
                self.say(Tone::Bad, words::gone(&gone.name));
            }
        }
        for side in 0..2 {
            self.follow_phone(side, &old);
        }
        self.update_places();
        if !self.is_usable(self.active) {
            // The keys that the pane names now have to work.
            self.is_filtering = false;
        }
    }

    /// Says what is new about a phone, and asks who uses it.
    fn tell(&mut self, phone: &Phone, before: Option<&Phone>) {
        let was_ready = before.is_some_and(|old| matches!(old.status, Status::Ready(_)));
        match &phone.status {
            // Only the free space is new.
            Status::Ready(_) if was_ready => {}
            Status::Ready(_) => self.say(Tone::Good, words::ready(&phone.name)),
            Status::InUse => self.effects.push(Effect::Look {
                device: phone.id.clone(),
                location: phone.location,
            }),
            Status::Locked | Status::Connecting | Status::Broken(_) => {}
        }
    }

    /// Reads the folder of a pane as soon as its phone can be used, and again when the phone
    /// is back.
    fn follow_phone(&mut self, side: usize, old: &[Phone]) {
        if self.panes[side].place == Place::AnyPhone {
            let is_ready = |phone: &&Phone| matches!(phone.status, Status::Ready(_));
            let phone = (self.phones.iter().find(is_ready)).or(self.phones.first());
            let Some(phone) = phone else { return };
            let place = Place::Phone {
                device: phone.id.clone(),
                storage: None,
                path: top(),
            };
            self.panes[side].open(place, None);
        }
        let Place::Phone {
            device, storage, ..
        } = &self.panes[side].place
        else {
            return;
        };
        let Some(phone) = self.phone(device) else {
            return;
        };
        let Status::Ready(storages) = &phone.status else {
            return;
        };
        let find = |all| {
            storage
                .as_ref()
                .and_then(|storage| same_storage(storage, all))
        };
        let now = find(storages);
        let before = old.iter().find(|old| old.id == phone.id);
        let is_connected = before.is_some_and(|old| old.connections == phone.connections);
        let was_there = before.is_some_and(|old| match &old.status {
            Status::Ready(all) => find(all).map(|s| s.id) == now.map(|s| s.id),
            _ => false,
        });
        let free = now.map(|storage| storage.free);
        if is_connected && was_there && free.is_some() {
            self.panes[side].free = free;
            return;
        }
        if !is_connected {
            // It could be another phone that looks the same.
            self.panes[side].start_over();
        }
        self.read(side);
    }

    // Copying

    fn copy(&mut self, moves: bool) {
        if let Err(reason) = self.start_copy(moves) {
            self.say(Tone::Bad, reason);
        }
    }

    fn start_copy(&mut self, moves: bool) -> Result<(), String> {
        let other = 1 - self.active;
        if let Some(reason) = &self.no_queue {
            return Err(reason.clone());
        }
        let (from, to) = (&self.panes[self.active], &self.panes[other]);
        if from.place.device().is_some() == to.place.device().is_some()
            && to.place != Place::AnyPhone
        {
            return Err(words::ONE_PHONE_ONE_MAC.into());
        }
        if !self.is_usable(other) {
            return Err(words::OTHER_PANE_UNUSABLE.into());
        }
        if matches!(to.reading, Reading::Failed(_)) {
            return Err(words::OTHER_PANE_UNREADABLE.into());
        }
        let chosen = from.chosen();
        if chosen.is_empty() {
            return Err(words::NOTHING_CHOSEN.into());
        }
        if chosen.iter().any(|item| item.is_link) {
            return Err(words::NO_LINKS.into());
        }
        let ((
            Place::Phone {
                device,
                storage: Some(storage),
                ..
            },
            _,
        )
        | (
            _,
            Place::Phone {
                device,
                storage: Some(storage),
                ..
            },
        )) = (&from.place, &to.place)
        else {
            return Err(words::ONE_PHONE_ONE_MAC.into());
        };
        let items: Option<Vec<_>> = chosen
            .iter()
            .map(|item| match (from.place.child(&item.name)?, &to.place) {
                (Place::Phone { path, .. }, Place::Mac(into)) => Some(Route::ToMac {
                    original: path,
                    kind: item.kind,
                    modified: item.modified,
                    into: into.clone(),
                }),
                (Place::Mac(original), Place::Phone { path, .. }) => Some(Route::ToDevice {
                    original,
                    into: path.clone(),
                }),
                _ => None,
            })
            .collect();
        let items = items.ok_or(words::UNUSABLE_NAME)?;
        let count = items.len();
        let operation = NewOperation {
            device: device.clone(),
            device_name: self.phone(device).and_then(|phone| phone.model.clone()),
            storage: storage.clone(),
            moves,
            // The transfers view, which can ask, comes later. Until then, nothing is replaced.
            on_conflict: Some(OnConflict::Skip),
            items,
        };
        let text = words::added(count, moves, &self.place_name(&to.place));
        self.effects.push(Effect::Add(operation));
        self.pane_mut().clear_marks();
        self.say(Tone::Plain, text);
        Ok(())
    }

    /// Adding hasn't worked.
    pub fn not_added(&mut self, reason: &str) {
        self.say(Tone::Bad, reason);
    }

    fn pause_or_resume(&mut self) {
        let ids = |is_wanted: fn(&Job) -> bool| -> Vec<_> {
            let wanted = self.jobs.iter().filter(|job| is_wanted(job));
            wanted.map(|job| job.id).collect()
        };
        let running = ids(Job::can_pause);
        if !running.is_empty() {
            self.say(Tone::Plain, words::PAUSED);
            self.effects.push(Effect::Pause(running));
            return;
        }
        let paused = ids(|job| job.state == TransferState::Paused);
        if paused.is_empty() {
            self.say(Tone::Plain, words::NOTHING_TO_PAUSE);
        } else {
            self.say(Tone::Plain, words::RESUMED);
            self.effects.push(Effect::Resume(paused));
        }
    }

    fn jobs_changed(&mut self, jobs: Vec<Job>) {
        let old: HashMap<TransferId, bool> = (self.jobs.iter())
            .map(|job| (job.id, job.state.is_finished()))
            .collect();
        self.jobs = jobs;
        let unfinished: BTreeSet<_> = (self.jobs.iter())
            .filter(|job| !job.state.is_finished())
            .map(|job| job.operation)
            .collect();
        let was_first = std::mem::replace(&mut self.is_first_look, false);
        if was_first {
            if !unfinished.is_empty() {
                self.say(Tone::Plain, words::left_over(self.unfinished()));
            }
            self.unfinished = unfinished;
            return;
        }

        let finished: Vec<&Job> = (self.jobs.iter())
            .filter(|job| job.state.is_finished() && old.get(&job.id) != Some(&true))
            .collect();
        // One can begin and end between two looks.
        let mut over: BTreeSet<_> = finished.iter().map(|job| job.operation).collect();
        over.retain(|operation| !unfinished.contains(operation));
        over.extend(self.unfinished.difference(&unfinished).copied());
        let mut changed: Vec<usize> = vec![0, 1];
        changed.retain(|&side| {
            let place = &self.panes[side].place;
            finished.iter().any(|job| touches(job, place))
        });
        let is_over = !over.is_empty();
        for operation in over {
            let jobs: Vec<_> = (self.jobs.iter())
                .filter(|job| job.operation == operation)
                .collect();
            if let Some((tone, text)) = words::over(&jobs) {
                self.say(tone, text);
            }
        }
        self.unfinished = unfinished;
        for side in changed {
            self.panes[side].is_outdated = true;
        }
        if is_over {
            self.read_outdated();
        }
    }

    // Ending

    fn ask_to_quit(&mut self) {
        match (self.ending, self.unfinished()) {
            (Ending::Soon | Ending::Now, _) => self.leave(),
            // Paused ones wait anyway.
            (Ending::No, count) if self.is_busy() && self.is_visible => {
                self.overlay = Some(Overlay::Quit(count));
            }
            (Ending::No, _) => self.quit(),
        }
    }

    fn quit(&mut self) {
        self.overlay = None;
        self.is_filtering = false;
        self.ending = Ending::Soon;
        self.say(Tone::Plain, words::ENDING);
        self.effects.push(Effect::Quit);
    }

    fn leave(&mut self) {
        self.ending = Ending::Now;
        self.effects.push(Effect::Leave);
    }
}

/// Whether two lines in the list of places, or a line and a pane, mean the same.
fn is_same_spot(a: &Place, b: &Place) -> bool {
    match (a, b) {
        (Place::Mac(_), Place::Mac(_)) => true,
        (
            Place::Phone {
                device: a,
                storage: from,
                ..
            },
            Place::Phone {
                device: b,
                storage: to,
                ..
            },
        ) => {
            let is_same = |(from, to): (&Storage, &Storage)| from.id == to.id;
            a == b && from.as_ref().zip(to.as_ref()).is_none_or(is_same)
        }
        _ => false,
    }
}

fn top() -> DevicePath {
    // This path is always valid.
    DevicePath::new("/").unwrap_or_else(|_| unreachable!())
}

/// The storage that was there before, which can have another number now.
fn same_storage<'a>(storage: &Storage, now: &'a [Storage]) -> Option<&'a Storage> {
    let is_same = |other: &&Storage| {
        (&other.name, other.removable, other.capacity)
            == (&storage.name, storage.removable, storage.capacity)
    };
    let with_number = now.iter().find(|other| other.id == storage.id);
    with_number.filter(is_same).or_else(|| {
        // Two that look the same can't be told apart.
        let mut same = now.iter().filter(is_same);
        same.next().filter(|_| same.next().is_none())
    })
}

/// Whether a finished transfer has changed this folder.
fn touches(job: &Job, place: &Place) -> bool {
    let is_original_of = |parent: Option<(Place, String)>| parent.is_some_and(|(p, _)| p == *place);
    match (&job.route, place) {
        (Route::ToMac { into, .. }, Place::Mac(folder)) => into == folder,
        (Route::ToDevice { into, .. }, Place::Phone { device, path, .. }) => {
            into == path && job.device == *device
        }
        (Route::ToDevice { original, .. }, Place::Mac(_)) => {
            job.moves && is_original_of(Place::Mac(original.clone()).parent())
        }
        (
            Route::ToMac { original, .. },
            Place::Phone {
                device, storage, ..
            },
        ) => {
            job.moves
                && job.device == *device
                && is_original_of(
                    Place::Phone {
                        device: device.clone(),
                        storage: storage.clone(),
                        path: original.clone(),
                    }
                    .parent(),
                )
        }
        (_, Place::AnyPhone) => false,
    }
}

impl Use {
    /// The macOS service, if it holds the phone and nothing speaks against stopping it. An
    /// open Photos may be importing, so only the user can decide when that is over.
    pub fn releasable(&self) -> Option<Service> {
        match &self.holder {
            Holder::Service(service) if self.importers.is_empty() => Some(*service),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
pub mod tests;
