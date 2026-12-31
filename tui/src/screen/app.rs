// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the screen is doing. It is told what has happened and says what to do about it. It
//! never waits, draws or uses a phone itself, so tests can run it step by step.

#[path = "dialogs.rs"]
mod dialogs;
#[path = "usage.rs"]
pub mod usage;
#[path = "wireless.rs"]
pub mod wireless;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ferry_core::{
    DeviceId, DevicePath, KnownPhone, NewOperation, OnConflict, OperationId, PairingNews,
    QuestionId, Route, SamePhone, Shares, Storage, StorageId, TransferId, TransferOutcome,
    TransferState, UsageFiles, UsageFilter, UsageSnapshot,
};

use super::pane::{Item, Pane, Place, Reading};
use super::release::{Holder, Service, Use};
use super::words;
pub use dialogs::{
    Change, Changed, Found, Import, Importing, Problem, Question, Search, Typed, Typing, What,
    import_folder,
};
pub use usage::{Deletion, Doomed, MOST, Progress, Quick, Usage};
use wireless::Renamed;
pub use wireless::{Offer, Paired, Pairing, Same, Wireless, time_left};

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
    /// The USB port. `None` over Wi-Fi.
    pub location: Option<u64>,
    pub is_wifi: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Ready(Vec<Storage>),
    Locked,
    InUse,
    Connecting,
    /// Technical detail, without control characters.
    Broken(String),
    // Only over Wi-Fi:
    /// Freight Commander isn't open on it.
    Away,
    Reconnecting,
    /// It doesn't know this Mac any more.
    NotPaired,
    Blocked,
    /// It shares no files.
    NotAllowed,
}

/// A transfer, as far as the screen needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: TransferId,
    pub operation: OperationId,
    pub device: DeviceId,
    pub storage: Storage,
    /// To show, without control characters.
    pub name: String,
    pub route: Route,
    pub moves: bool,
    pub state: TransferState,
    pub is_stopping: bool,
    pub bytes: u64,
    pub total_bytes: u64,
    pub speed: Option<u64>,
    /// What it asks, if a name is taken.
    pub question: Option<QuestionId>,
    pub outcome: Arc<TransferOutcome>,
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
                | TransferState::NotShared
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
    Changed(Changed),
    /// An answer to [`Effect::Search`].
    Found {
        request: u64,
        result: Result<Found, String>,
    },
    /// The operations that were added, or why that hasn't worked.
    Imported(Result<Vec<OperationId>, String>),
    /// Releasing a phone is over.
    Released {
        device: DeviceId,
        has_worked: bool,
    },
    /// What this Mac is called on phones.
    Named(String),
    /// The phones that were added over Wi-Fi.
    Wireless(Wireless),
    /// An answer to [`Effect::Pair`].
    Offered(Result<Offer, String>),
    Pairing {
        attempt: u64,
        news: PairingNews,
    },
    Unpaired {
        paired: Paired,
        is_gone: bool,
    },
    /// The Mac was asleep while a phone was being added.
    Slept,
    /// An answer to [`Effect::AskSame`]: phones with a cable, and what was said before.
    Known {
        paired: Paired,
        result: Result<(Vec<KnownPhone>, Option<SamePhone>), String>,
    },
    /// An answer to [`Effect::SaySame`], with the ID that the phone has now.
    SaidSame {
        /// The ID over Wi-Fi.
        paired: DeviceId,
        result: Result<DeviceId, String>,
    },
    /// What fills a phone, as far as it was read.
    Measured {
        request: u64,
        /// The filter that `files` are for.
        search: u64,
        found: UsageSnapshot,
        files: UsageFiles,
    },
    /// An answer to [`Effect::DeleteFiles`], with what is gone.
    FilesDeleted {
        deletion: Deletion,
        done: Vec<DevicePath>,
        problem: Option<Problem>,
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
    /// What is deleted stays deleted.
    StopDeleting,
    Read {
        side: usize,
        request: u64,
        place: Place,
    },
    Add(NewOperation),
    Pause(Vec<TransferId>),
    Resume(Vec<TransferId>),
    Retry(Vec<TransferId>),
    /// End transfers for good.
    Cancel(Vec<TransferId>),
    /// Take finished transfers from the list.
    Clear(Vec<TransferId>),
    /// Answer questions about names that are taken.
    Decide(Vec<(TransferId, QuestionId)>, OnConflict),
    Change(Change),
    /// Look for photos that weren't imported yet.
    Search {
        request: u64,
        device: DeviceId,
        model: Option<String>,
    },
    /// Nobody wants to know any more.
    EndSearch,
    Import(Importing),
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
    /// Show other phones how to connect.
    Pair {
        with_code: bool,
    },
    EndPairing,
    AnswerPairing(u64, bool),
    /// Forget a phone over Wi-Fi.
    Unpair(Paired),
    /// Look up which phones with a cable this one could be.
    AskSame(Paired),
    /// Remember whether they are the same.
    SaySame {
        paired: DeviceId,
        answer: SamePhone,
    },
    /// Find out what fills a storage. This ends the reading of another one.
    Measure {
        request: u64,
        device: DeviceId,
        storage: StorageId,
        search: u64,
        filter: UsageFilter,
    },
    StopMeasuring,
    GoOnMeasuring,
    /// Other files of what was read already.
    ListFiles {
        search: u64,
        filter: UsageFilter,
    },
    /// These files are gone.
    Forget(Vec<DevicePath>),
    DeleteFiles(Deletion),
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
    Typing(Typing),
    Delete {
        place: Place,
        items: Vec<Item>,
    },
    /// The transfer that the user is on.
    Transfers(Option<TransferId>),
    Question(Question),
    Import(Import),
    /// The phones over Wi-Fi, and the number of the one that the user is on.
    Wifi(Option<[u8; 16]>),
    Pairing(Pairing),
    Unpair(Paired),
    Same(Same),
    /// Files on the page that shows what fills a phone.
    DeleteFiles(Doomed),
    /// How to see all files of a phone with this name.
    Sharing(String, Shares),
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
    pub wireless: Wireless,
    /// The phone that is being removed. That it disconnects then is no news, and would hide what
    /// came of it.
    pub(super) removing: Option<DeviceId>,
    mac_name: String,
    /// Phones that are about to have another ID.
    renamed: Vec<Renamed>,
    /// What fills a phone. It is a page in place of the panes.
    pub usage: Option<Usage>,
    is_usage_open: bool,
    /// How often a storage was read.
    usages: u64,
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
    /// Files are being changed. One change at a time.
    changing: bool,
    /// They are being deleted, and the user hasn't stopped that yet.
    can_stop: bool,
    /// The pane in which something is being created or renamed, unless the user has moved the
    /// cursor there since. It goes to the new item.
    new_item_in: Option<usize>,
    /// An import is being added to the transfers.
    is_importing: bool,
    /// Operations that were added, but aren't in `jobs` yet.
    awaited: BTreeSet<OperationId>,
    /// When a transfer was last canceled with a key. Holding it must not cancel them all.
    canceled_at: Option<Instant>,
    /// Questions that were answered or put off.
    seen: HashSet<QuestionId>,
    /// How long a question is there before a key can answer it.
    reading_time: Duration,
    pub import_folder: PathBuf,
    /// How often photos were looked for.
    searches: u64,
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
        let import_folder = import_folder(&home);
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
            wireless: Wireless::default(),
            removing: None,
            mac_name: String::new(),
            renamed: Vec::new(),
            usage: None,
            is_usage_open: false,
            usages: 0,
            ending: Ending::No,
            is_visible: true,
            no_queue,
            releasing: None,
            shows_hidden: false,
            home,
            names: HashMap::new(),
            unfinished: BTreeSet::new(),
            changing: false,
            can_stop: false,
            new_item_in: None,
            is_importing: false,
            awaited: BTreeSet::new(),
            canceled_at: None,
            seen: HashSet::new(),
            reading_time: Duration::from_millis(700),
            import_folder,
            searches: 0,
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
            Event::Paste(text) => {
                if let Some(Overlay::Typing(typing)) = &mut self.overlay {
                    typing.line.insert(&text);
                    typing.problem = None;
                }
            }
            Event::Key(_) | Event::Resized => {}
            Event::Changed(changed) => self.changed(&changed),
            Event::Found { request, result } => self.found(request, result),
            Event::Imported(result) => match result {
                Ok(operations) => {
                    self.is_importing = false;
                    let is_new = !operations.is_empty();
                    let text = if is_new {
                        words::IMPORTING
                    } else {
                        words::NOT_NEW
                    };
                    self.say(Tone::Plain, text);
                    self.added(operations);
                }
                Err(reason) => {
                    self.is_importing = false;
                    self.say(Tone::Bad, reason);
                }
            },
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
            Event::Named(name) => self.mac_name = name,
            Event::Wireless(wireless) => self.wireless_changed(wireless),
            Event::Offered(offer) => self.offered(offer),
            Event::Pairing { attempt, news } => self.pairing_news(attempt, news),
            Event::Unpaired { paired, is_gone } => self.unpaired(&paired, is_gone),
            Event::Slept => self.slept(),
            Event::Known { paired, result } => self.known(paired, result),
            Event::SaidSame { paired, result } => self.said_same(&paired, result),
            Event::Measured {
                request,
                search,
                found,
                files,
            } => self.measured(request, search, found, files),
            Event::FilesDeleted {
                deletion,
                done,
                problem,
            } => self.files_deleted(&deletion, &done, problem.as_ref()),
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
        self.end_old_offer();
        self.update_usage();
        self.ask_next();
        // Reading a large folder again and again would slow the copies down.
        if !self.is_busy() || self.ticks.is_multiple_of(BUSY_TICKS) {
            self.read_outdated();
        }
        // Who uses a phone can change without any news about the phone.
        for phone in &self.phones {
            if phone.status == Status::InUse
                && let Some(location) = phone.location
            {
                self.effects.push(Effect::Look {
                    device: phone.id.clone(),
                    location,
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

    /// Where a transfer copies to.
    pub fn target(&self, job: &Job) -> String {
        self.place_name(&match &job.route {
            Route::ToMac { into, .. } => Place::Mac(into.clone()),
            Route::ToDevice { into, .. } => Place::Phone {
                device: job.device.clone(),
                storage: Some(job.storage.clone()),
                path: into.clone(),
            },
        })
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

    /// Something would stop if the program ended.
    fn has_work(&self) -> bool {
        self.is_active() || self.is_changing_files() || self.is_adding()
    }

    pub fn is_changing_files(&self) -> bool {
        self.changing
    }

    /// Something goes on by itself, now or as soon as its phone is there.
    fn is_active(&self) -> bool {
        let mut unfinished = self.jobs.iter().filter(|job| !job.state.is_finished());
        unfinished.any(|job| job.state != TransferState::Paused)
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
            if matches!(key.code, KeyCode::Char('l' | 'L')) && !self.is_usage_open {
                self.refresh_all();
            }
        } else if key.modifiers.contains(KeyModifiers::ALT) {
            // Another command was meant.
        } else if self.can_stop && key.code == KeyCode::Esc {
            self.can_stop = false;
            self.say(Tone::Plain, words::STOPPING);
            self.effects.push(Effect::StopDeleting);
        } else if self.is_usage_open {
            self.usage_key(key.code);
        } else {
            self.pane_key(key.code);
        }
    }

    fn pane_key(&mut self, code: KeyCode) {
        let is_move = matches!(
            code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
        );
        if is_move && self.new_item_in == Some(self.active) {
            // The user has chosen another item.
            self.new_item_in = None;
        }
        let page = isize::try_from(self.pane().height.saturating_sub(1).max(1)).unwrap_or(1);
        match code {
            KeyCode::Char('?') | KeyCode::F(1) => self.overlay = Some(Overlay::Help),
            KeyCode::Char('q') | KeyCode::F(10) => self.ask_to_quit(),
            KeyCode::Tab | KeyCode::BackTab => self.active = 1 - self.active,
            KeyCode::Char('d') => self.show_places(),
            KeyCode::Char('p') => self.pause_or_resume(),
            KeyCode::Char('h') => self.toggle_hidden(),
            KeyCode::Char('t') => self.show_transfers(),
            KeyCode::Char('i') => self.show_import(),
            KeyCode::Char('w') => self.show_wifi(),
            KeyCode::Char('s') => self.show_usage(),
            KeyCode::Char('a') => self.show_sharing(),
            _ if !self.is_usable(self.active) => self.problem_key(code),
            KeyCode::Enter | KeyCode::Char(' ' | 'v') | KeyCode::F(3)
                if self.new_item_in == Some(self.active) =>
            {
                self.say(Tone::Bad, words::STILL_CHANGING);
            }
            // They would mean the item that the cursor is about to leave.
            KeyCode::Enter
            | KeyCode::Char(' ' | 'v' | 'c' | 'm' | 'D' | 'r')
            | KeyCode::F(2 | 3 | 5 | 6 | 8)
                if self.pane().is_on_the_way() =>
            {
                self.say(Tone::Bad, words::STILL_READING);
            }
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
            KeyCode::Char('n' | 'D' | 'r') | KeyCode::F(2 | 7 | 8)
                if let Some(reason) = self.why_read_only(&self.pane().place) =>
            {
                self.say(Tone::Bad, reason);
            }
            KeyCode::Char('n') | KeyCode::F(7) => self.type_new_folder(),
            KeyCode::Char('D') | KeyCode::F(8) => self.ask_to_delete(),
            KeyCode::Char('r') | KeyCode::F(2) => self.type_new_name(),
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
                // Only a phone with a cable can be taken from another app.
                let Some(location) = phone.location else {
                    return;
                };
                let device = phone.id.clone();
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
        let has_modifier = (key.modifiers).intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let is_typing = matches!(self.overlay, Some(Overlay::Typing(_)));
        let Some(overlay) = &mut self.overlay else {
            return;
        };
        if has_modifier && !is_typing {
            // Another command was meant, and a dialog could delete something.
            return;
        }
        match overlay {
            Overlay::Typing(_) => self.typing_key(key),
            Overlay::Delete { .. } => self.delete_key(key.code),
            Overlay::Transfers(_) => self.transfers_key(key.code),
            Overlay::Question(_) => self.question_key(key.code),
            Overlay::Import(_) => self.import_key(key.code),
            Overlay::Wifi(_) => self.wifi_key(key.code),
            Overlay::Pairing(_) => self.pairing_key(key.code),
            Overlay::Unpair(_) => self.unpair_key(key.code),
            Overlay::Same(_) => self.same_key(key.code),
            Overlay::DeleteFiles(_) => self.delete_files_key(key.code),
            Overlay::Help | Overlay::Notice(_) | Overlay::Info { .. } | Overlay::Sharing(..) => {
                self.overlay = None;
            }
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
        let renamed = self.follow_renamed();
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
            let is_known = gone.status == Status::Away
                || renamed.contains(&gone.id)
                || self.removing.as_ref() == Some(&gone.id);
            if self.phone(&gone.id).is_none() && !is_known {
                self.say(Tone::Bad, words::gone(&gone.name));
            }
        }
        for side in 0..2 {
            self.follow_phone(side, &old);
        }
        self.usage_follows_phone();
        self.update_places();
        let now = &self.phones;
        // Also another card in the same phone.
        let connections = |all: &[Phone], id: &DeviceId| {
            let phone = all.iter().find(|phone| phone.id == *id)?;
            let Status::Ready(storages) = &phone.status else {
                return None;
            };
            let same = |s: &Storage| (s.id, s.name.clone(), s.capacity, s.shares);
            Some((
                phone.connections,
                storages.iter().map(same).collect::<Vec<_>>(),
            ))
        };
        let gone: Vec<_> = (old.iter().map(|phone| &phone.id))
            .filter(|id| connections(&old, id) != connections(now, id))
            .cloned()
            .collect();
        self.end_import_of(&|id| gone.contains(id));
        self.search_again();
        if !self.is_usable(self.active) {
            // The keys that the pane names now have to work.
            self.is_filtering = false;
        }
    }

    /// Says what is new about a phone, and asks who uses it.
    fn tell(&mut self, phone: &Phone, before: Option<&Phone>) {
        let was_ready = before.is_some_and(|old| matches!(old.status, Status::Ready(_)));
        if self.removing.as_ref() == Some(&phone.id) {
            match phone.status {
                Status::Away | Status::Reconnecting => return,
                // It was added again.
                Status::Ready(_) if !was_ready => self.removing = None,
                _ => {}
            }
        }
        match &phone.status {
            // Only the free space is new.
            Status::Ready(_) if was_ready => {}
            Status::Ready(_) => self.say(Tone::Good, words::ready(&phone.name)),
            Status::InUse => {
                let device = phone.id.clone();
                let look = phone
                    .location
                    .map(|location| Effect::Look { device, location });
                self.effects.extend(look);
            }
            Status::Away if before.is_some() => self.say(Tone::Bad, words::gone(&phone.name)),
            Status::Reconnecting if was_ready => {
                self.say(Tone::Bad, words::reconnecting(&phone.name));
            }
            Status::Locked
            | Status::Connecting
            | Status::Broken(_)
            | Status::Away
            | Status::Reconnecting
            | Status::NotPaired
            | Status::Blocked
            | Status::NotAllowed => {}
        }
    }

    /// Reads the folder of a pane as soon as its phone can be used, and again when the phone
    /// is back.
    fn follow_phone(&mut self, side: usize, old: &[Phone]) {
        if self.panes[side].place == Place::AnyPhone {
            let is_ready = |phone: &&Phone| matches!(phone.status, Status::Ready(_));
            // One that is away doesn't keep the pane from the next one that is connected.
            let is_there = |phone: &&Phone| phone.status != Status::Away;
            let mut there = self.phones.iter().filter(is_there);
            let phone = self.phones.iter().find(is_ready).or_else(|| there.next());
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
            // With other files shared, the folder has other files too.
            Status::Ready(all) => {
                find(all).map(|s| (s.id, s.shares)) == now.map(|s| (s.id, s.shares))
            }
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
        if self.changing {
            // The target could be about to be deleted.
            return Err(words::STILL_CHANGING.into());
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
        let original = if moves {
            self.why_read_only(&from.place)
        } else {
            None
        };
        if let Some(reason) = original.or_else(|| self.why_read_only(&to.place)) {
            return Err(reason);
        }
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
            // Asks.
            on_conflict: None,
            items,
        };
        let text = words::added(count, moves, &self.place_name(&to.place));
        self.effects.push(Effect::Add(operation));
        self.pane_mut().clear_marks();
        self.say(Tone::Plain, text);
        Ok(())
    }

    /// The transfers of these operations will soon be there.
    pub fn added(&mut self, operations: Vec<OperationId>) {
        self.awaited.extend(operations);
    }

    /// Whether there are transfers that aren't in `jobs` yet.
    fn is_adding(&self) -> bool {
        let is_add = |effect: &Effect| matches!(effect, Effect::Add(_));
        self.is_importing || !self.awaited.is_empty() || self.effects.iter().any(is_add)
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
        let rows: Vec<_> = self.jobs.iter().map(|job| job.id).collect();
        self.jobs = jobs;
        self.awaited
            .retain(|operation| !self.jobs.iter().any(|job| job.operation == *operation));
        self.keep_row(&rows);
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
        let on_phone = |job: &&&Job| job.moves || matches!(job.route, Route::ToDevice { .. });
        let on_phone = finished.iter().filter(on_phone);
        let phones: Vec<_> = on_phone.map(|job| job.device.clone()).collect();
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
        for device in phones {
            self.usage_changed(&device);
        }
        for side in changed {
            self.panes[side].is_outdated = true;
        }
        if is_over {
            self.read_outdated();
        }
        self.ask_next();
    }

    // Ending

    fn ask_to_quit(&mut self) {
        match (self.ending, self.unfinished()) {
            (Ending::Soon | Ending::Now, _) => self.leave(),
            // Paused ones wait anyway.
            (Ending::No, count) if self.is_visible && self.has_work() => {
                match self.overlay {
                    Some(Overlay::Import(_)) => self.effects.push(Effect::EndSearch),
                    Some(Overlay::Pairing(_)) => self.effects.push(Effect::EndPairing),
                    _ => {}
                }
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
