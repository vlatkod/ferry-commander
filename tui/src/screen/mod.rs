// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The full-screen interface, which `tether` opens without a command.
//!
//! [`App`] decides, [`draw`] shows, and this file does the work: each thread waits for one
//! thing and sends an [`Event`] when it happens, and the main thread does the rest. So keys
//! always work, whatever a phone does.

mod app;
mod draw;
mod mac;
mod pane;
mod release;
mod words;

use std::io::{self, IsTerminal, Read, Write};
use std::mem::ManuallyDrop;
use std::os::unix::net::UnixStream;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::cursor::Show;
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event as Input, KeyCode, KeyEventKind,
};
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_executor::block_on;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use tether_core::{
    AddError, DeviceId, DeviceManager, DevicePath, DeviceStatus, DeviceWatch, Entry, Error,
    ImportHistory, Queue, QueueApp, QueueOptions, Route, Storage, Transfer, WatchedDevice,
};

use crate::failure::{FAILED, STOPPED};
use crate::reason::Reason;
use crate::text::printable;
use app::{App, Effect, Ending, Event, Job, Listed, Overlay, Phone, Status};
use draw::Look;
use pane::{Item, Place};

/// The folder for the transfers in "Application Support". Tether for Mac has its own.
const FOLDER: &str = "io.github.vlatkod.tether-terminal";

/// How often to look who uses a phone.
const TICK: Duration = Duration::from_secs(2);

/// How long a phone that was released may take to answer.
const PATIENCE: Duration = Duration::from_secs(35);

/// Whether there is a terminal that can show it.
pub fn is_possible() -> bool {
    let is_dumb = std::env::var_os("TERM").is_none_or(|term| term == "dumb");
    io::stdin().is_terminal() && io::stdout().is_terminal() && !is_dumb
}

/// How it has ended.
enum End {
    Quit,
    /// Someone has asked the program to end, for example by closing the window.
    Signal,
    /// Without waiting for the phone.
    Left,
    /// Because of a mistake in the program.
    Broken,
    /// It didn't even begin.
    Impossible(String),
}

/// Shows the interface until the user quits. `on_key` is for tests.
pub fn run(
    manager: DeviceManager,
    support: Option<&Path>,
    on_key: &mut dyn FnMut(char),
) -> ExitCode {
    // A message in the middle of the screen would be unreadable, and gone with it.
    let panicked = Arc::new(Mutex::new(None));
    let first = Arc::clone(&panicked);
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let mut first = first.lock().unwrap_or_else(PoisonError::into_inner);
        first.get_or_insert_with(|| info.to_string());
    }));
    // The screen is restored before anything else is said, also while a panic unwinds.
    let end = panic::catch_unwind(AssertUnwindSafe(|| show(manager, support, on_key)));
    panic::set_hook(usual);

    let mut err = io::stderr();
    match end.unwrap_or(End::Broken) {
        End::Quit => ExitCode::SUCCESS,
        End::Signal => ExitCode::from(STOPPED),
        End::Left => {
            let _ = writeln!(err, "{}", words::LEFT_AT_ONCE);
            // Nothing may wait for the phone now.
            std::process::exit(STOPPED.into());
        }
        End::Broken => {
            let _ = writeln!(err, "{}", words::BROKEN);
            let detail = panicked.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(detail) = detail.as_deref() {
                let _ = writeln!(err, "({})", printable(detail));
            }
            std::process::exit(FAILED.into());
        }
        End::Impossible(reason) => {
            let _ = writeln!(err, "{reason}");
            ExitCode::from(FAILED)
        }
    }
}

/// The terminal as a screen. It is as before when this is dropped (TUI-9).
///
/// The inner one is never dropped, because it would print an error if the window is gone.
struct Screen(ManuallyDrop<Terminal<CrosstermBackend<io::Stdout>>>);

impl Screen {
    fn open() -> io::Result<Self> {
        // First, so that it is dropped whatever fails after it.
        let screen = Self(ManuallyDrop::new(Terminal::new(CrosstermBackend::new(
            io::stdout(),
        ))?));
        enable_raw_mode()?;
        // `Terminal::clear` would ask where the cursor is, and not every terminal answers.
        crossterm::execute!(
            io::stdout(),
            EnterAlternateScreen,
            Clear(ClearType::All),
            EnableBracketedPaste
        )?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // One that fails must not keep the others from being tried.
        let _ = crossterm::execute!(io::stdout(), DisableBracketedPaste);
        let _ = crossterm::execute!(io::stdout(), LeaveAlternateScreen, Show);
        let _ = disable_raw_mode();
    }
}

fn show(manager: DeviceManager, support: Option<&Path>, on_key: &mut dyn FnMut(char)) -> End {
    let home = std::env::home_dir().filter(|home| home.is_absolute());
    let here = std::env::current_dir().ok().or_else(|| home.clone());
    let here = here.unwrap_or_else(|| PathBuf::from("/"));
    let (send, events) = mpsc::channel();
    let Ok((work, no_queue)) = Work::start(manager, support, send) else {
        return End::Impossible(words::NEEDS_WATCH.into());
    };
    let mut app = App::new(here, home.unwrap_or_else(|| "/".into()), no_queue);
    // First of all, because a signal would end the program without restoring the terminal.
    if work.listen_to_signals().is_err() {
        return End::Impossible(words::NEEDS_WATCH.into());
    }
    if let Some(kept) = work.queue.as_ref().and_then(|queue| queue.damaged_file()) {
        app.overlay = Some(Overlay::Notice(words::damaged(kept)));
    }
    let mut screen = match Screen::open() {
        Ok(screen) => screen,
        Err(error) => return End::Impossible(words::no_screen(&error.kind().to_string())),
    };
    work.listen();
    let look = Look {
        has_colors: std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()),
        year: crate::ls::current_year(),
    };

    let mut end = End::Quit;
    let mut is_gone = false;
    let mut next_tick = Instant::now() + TICK;
    loop {
        for effect in app.effects() {
            if matches!(effect, Effect::Leave) {
                return End::Left;
            }
            if let Some(reason) = work.run(effect) {
                app.not_added(&reason);
            }
        }
        if app.ending == Ending::Now {
            return end;
        }
        if !is_gone
            && screen
                .0
                .draw(|frame| draw::draw(frame, &mut app, look))
                .is_err()
        {
            // The window was closed. What is running still ends gently.
            is_gone = true;
            app.handle(Event::Broken);
            continue;
        }
        match events.recv_timeout(next_tick.saturating_duration_since(Instant::now())) {
            Ok(event) => {
                // Many can come at once, and only the last picture matters.
                for event in std::iter::once(event).chain(events.try_iter()) {
                    match &event {
                        Event::Signal => end = End::Signal,
                        Event::Broken if matches!(end, End::Quit) => end = End::Broken,
                        Event::Key(key) if key.kind != KeyEventKind::Release => {
                            if let KeyCode::Char(c) = key.code {
                                on_key(c);
                            }
                        }
                        _ => {}
                    }
                    app.handle(event);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // `work` has a sender, so this can't happen.
            Err(RecvTimeoutError::Disconnected) => return End::Broken,
        }
        if Instant::now() >= next_tick {
            app.tick();
            next_tick = Instant::now() + TICK;
        }
    }
}

/// Everything that takes time, on threads of its own.
struct Work {
    shared: Arc<Shared>,
    queue: Option<Arc<Queue>>,
    looks: Sender<(DeviceId, u64)>,
}

struct Shared {
    events: Sender<Event>,
    manager: Arc<DeviceManager>,
    watch: Arc<DeviceWatch>,
    /// The latest question of each pane. Whoever answers another one can stop.
    requests: [AtomicU64; 2],
    /// How many folders on phones are being read.
    reading: AtomicUsize,
    is_ending: AtomicBool,
    /// Phones that were there, to close them at the end.
    phones: Mutex<Vec<DeviceId>>,
}

impl Work {
    /// Also returns why nothing can be copied, if that is so.
    fn start(
        manager: DeviceManager,
        support: Option<&Path>,
        events: Sender<Event>,
    ) -> Result<(Self, Option<String>), Error> {
        let manager = Arc::new(manager);
        let watch = Arc::new(manager.watch()?);
        let queue = support.map(|support| {
            Queue::open(QueueOptions {
                app: QueueApp::Terminal,
                folder: support.join(FOLDER),
                devices: Arc::clone(&manager),
                watch: Arc::clone(&watch),
                // The terminal has the access, or macOS asks for it.
                access: Box::new(|_| Some(Box::new(()))),
                passage: None,
                history: ImportHistory::new(support),
            })
        });
        let (queue, no_queue) = match queue {
            Some(Ok(queue)) => (Some(Arc::new(queue)), None),
            Some(Err(error)) => (None, Some(words::no_queue(&error))),
            None => (None, Some(words::NO_HOME.to_owned())),
        };
        let shared = Arc::new(Shared {
            events,
            manager,
            watch,
            requests: [const { AtomicU64::new(0) }; 2],
            reading: AtomicUsize::new(0),
            is_ending: AtomicBool::new(false),
            phones: Mutex::default(),
        });
        let looks = shared.look_for_holders();
        let work = Self {
            shared,
            queue,
            looks,
        };
        Ok((work, no_queue))
    }

    fn listen_to_signals(&self) -> io::Result<()> {
        let (mut signals, signal) = UnixStream::pair()?;
        for number in [SIGHUP, SIGINT, SIGTERM] {
            signal_hook::low_level::pipe::register(number, signal.try_clone()?)?;
        }
        self.shared.spawn(move |shared| {
            let mut last: Option<Instant> = None;
            while signals.read_exact(&mut [0]).is_ok() {
                // Closing a window can send several. Only another one later means "at once".
                let is_new = last.is_none_or(|last| last.elapsed() > Duration::from_secs(1));
                last = Some(Instant::now());
                if is_new {
                    shared.send(Event::Signal);
                }
            }
        });
        Ok(())
    }

    /// From now on, there are other events too.
    fn listen(&self) {
        self.shared.spawn(|shared| {
            loop {
                shared.send(match crossterm::event::read() {
                    Ok(Input::Key(key)) => Event::Key(key),
                    Ok(Input::Paste(text)) => Event::Paste(text),
                    Ok(_) => Event::Resized,
                    Err(_) => {
                        shared.send(Event::Broken);
                        return;
                    }
                });
            }
        });
        self.shared.spawn(Shared::follow_phones);
        if let Some(queue) = &self.queue {
            let queue = Arc::clone(queue);
            self.shared.spawn(move |shared| shared.follow_jobs(&queue));
        }
    }

    /// Returns why it hasn't worked, if that is known at once.
    fn run(&self, effect: Effect) -> Option<String> {
        let shared = &self.shared;
        match (effect, &self.queue) {
            (
                Effect::Read {
                    side,
                    request,
                    place,
                },
                _,
            ) => {
                shared.requests[side].store(request, Ordering::Release);
                shared.read(side, request, place);
            }
            (Effect::Add(operation), Some(queue)) => {
                return queue.add(operation).err().map(|error| {
                    let text = match error {
                        AddError::InvalidPath => words::UNUSABLE_NAME,
                        AddError::NotSaved | AddError::Stopped => words::NOT_ADDED,
                    };
                    text.into()
                });
            }
            (Effect::Pause(transfers), Some(queue)) => queue.pause(&transfers),
            (Effect::Resume(transfers), Some(queue)) => queue.resume(&transfers),
            (Effect::Check, _) => {
                shared.watch.check_now();
            }
            (Effect::Look { device, location }, _) => {
                let _ = self.looks.send((device, location));
            }
            (Effect::Release { device, location }, _) => shared.release(device, location),
            (Effect::Quit, queue) => {
                shared.is_ending.store(true, Ordering::Release);
                match queue {
                    // `follow_jobs` does the rest.
                    Some(queue) => queue.stop(),
                    None => shared.spawn(Shared::finish),
                }
            }
            (Effect::Add(_) | Effect::Pause(_) | Effect::Resume(_) | Effect::Leave, _) => {}
        }
        None
    }
}

impl Shared {
    /// Nobody listens any more once the program ends.
    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// If the work panics, the program ends instead of waiting for it forever.
    fn spawn(self: &Arc<Self>, work: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let shared = Arc::clone(self);
        let work = move || {
            if panic::catch_unwind(AssertUnwindSafe(|| work(&shared))).is_err() {
                shared.send(Event::Broken);
            }
        };
        if thread::Builder::new().spawn(work).is_err() {
            self.send(Event::Broken);
        }
    }

    // Following

    fn follow_phones(self: &Arc<Self>) {
        let mut revision = 0;
        while let Some(snapshot) = block_on(self.watch.next(revision)) {
            revision = snapshot.revision;
            {
                let mut known = self.phones.lock().unwrap_or_else(PoisonError::into_inner);
                for phone in &snapshot.devices {
                    if !known.contains(&phone.device.id) {
                        known.push(phone.device.id.clone());
                    }
                }
            }
            self.send(Event::Phones {
                phones: snapshot.devices.iter().filter_map(phone).collect(),
                has_problem: snapshot.error.is_some(),
            });
        }
        if self.watch.has_failed() {
            self.send(Event::Broken);
        }
    }

    fn follow_jobs(self: &Arc<Self>, queue: &Queue) {
        let mut revision = 0;
        while let Some(snapshot) = block_on(queue.next(revision)) {
            revision = snapshot.revision;
            self.send(Event::Jobs {
                jobs: snapshot.transfers.iter().map(job).collect(),
                is_unsaved: snapshot.is_unsaved,
            });
        }
        if queue.has_failed() {
            self.send(Event::Broken);
        }
        self.finish();
    }

    /// Lets every request end before the phones are closed. Some phones stop answering when
    /// one is abandoned.
    fn finish(self: &Arc<Self>) {
        self.is_ending.store(true, Ordering::Release);
        self.watch.stop();
        while block_on(self.watch.next(0)).is_some() {}
        while self.reading.load(Ordering::Acquire) > 0 {
            thread::sleep(Duration::from_millis(20));
        }
        let phones = self
            .phones
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for phone in &phones {
            block_on(self.manager.close(phone));
        }
        self.send(Event::Finished);
    }

    // Reading folders

    fn read(self: &Arc<Self>, side: usize, request: u64, place: Place) {
        // Counts down in any case, also if the thread can't start or panics.
        let reading = place.device().map(|_| Reading::new(self));
        self.spawn(move |shared| {
            let _reading = reading;
            let send = |listed| {
                shared.send(Event::Listed {
                    side,
                    request,
                    listed,
                });
            };
            let is_wanted = || {
                shared.requests[side].load(Ordering::Acquire) == request
                    && !shared.is_ending.load(Ordering::Acquire)
            };
            let mut add = |items| {
                send(Listed::Some(items));
                is_wanted()
            };
            let result = match place {
                Place::Mac(folder) => {
                    let count = mac::read(&folder, &mut add);
                    count.map(|unreadable| (unreadable, mac::free(&folder)))
                }
                Place::Phone {
                    device,
                    storage: Some(storage),
                    path,
                } if is_wanted() => {
                    let result = shared.read_phone(&device, &storage, &path, &mut add);
                    block_on(result)
                        .map_err(|error| words::unreadable_folder(&Reason::from(&error).text))
                }
                Place::Phone { .. } | Place::AnyPhone => return,
            };
            send(match result {
                Ok((unreadable, free)) => Listed::End { unreadable, free },
                Err(reason) => Listed::Failed(reason),
            });
        });
    }

    async fn read_phone(
        &self,
        device: &DeviceId,
        storage: &Storage,
        path: &DevicePath,
        add: &mut dyn FnMut(Vec<Item>) -> bool,
    ) -> Result<(usize, Option<u64>), Error> {
        // Only the watch connects. It knows how long a phone needs after a broken connection.
        let session = self.manager.open_session(device).await;
        let session = session.ok_or(Error::Disconnected)?;
        let mut listing = session.list(storage.id, path).await?;
        while let Some(page) = listing.next_page().await? {
            if !add(page.into_iter().map(item).collect()) {
                return Ok((0, None));
            }
        }
        let unreadable = listing.unreadable();
        drop(listing);
        let storages = session.storages().await?;
        let now = storages.iter().find(|now| now.id == storage.id);
        Ok((unreadable, now.map(|now| now.free)))
    }

    // Phones in use

    /// One look at a time, however long it takes.
    fn look_for_holders(self: &Arc<Self>) -> Sender<(DeviceId, u64)> {
        let (looks, wanted) = mpsc::channel::<(DeviceId, u64)>();
        self.spawn(move |shared| {
            while let Ok(first) = wanted.recv() {
                let mut all = vec![first];
                for look in wanted.try_iter() {
                    if !all.contains(&look) {
                        all.push(look);
                    }
                }
                for (device, location) in all {
                    let usage = release::look(location);
                    shared.send(Event::Looked { device, usage });
                }
            }
        });
        looks
    }

    fn release(self: &Arc<Self>, device: DeviceId, location: u64) {
        self.spawn(move |shared| {
            let mut connect = || shared.connects(&device);
            let has_worked = release::release(location, &mut connect);
            shared.send(Event::Released { device, has_worked });
        });
    }

    /// Tries to open a phone now. Returns `false` if it is still in use.
    fn connects(&self, id: &DeviceId) -> bool {
        let check = self.watch.check_now();
        let start = Instant::now();
        while start.elapsed() < PATIENCE && !self.is_ending.load(Ordering::Acquire) {
            let Some(snapshot) = block_on(self.watch.next(0)) else {
                return true;
            };
            match snapshot.devices.iter().find(|phone| phone.device.id == *id) {
                Some(phone) if phone.checks >= check => {
                    return phone.device.status != DeviceStatus::InUse;
                }
                Some(_) => thread::sleep(Duration::from_millis(50)),
                None => return true,
            }
        }
        true
    }
}

/// Counts down when a folder has been read.
struct Reading(Arc<Shared>);

impl Reading {
    fn new(shared: &Arc<Shared>) -> Self {
        shared.reading.fetch_add(1, Ordering::AcqRel);
        Self(Arc::clone(shared))
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.reading.fetch_sub(1, Ordering::AcqRel);
    }
}

// From the core to the screen

fn phone(phone: &WatchedDevice) -> Option<Phone> {
    let device = &phone.device;
    let status = match &device.status {
        DeviceStatus::Ready { storages } => Status::Ready(storages.clone()),
        DeviceStatus::NotReady => Status::Locked,
        DeviceStatus::InUse => Status::InUse,
        DeviceStatus::Connecting => Status::Connecting,
        DeviceStatus::Unavailable { detail } => Status::Broken(printable(detail)),
        // Only this program closes phones, when it ends.
        DeviceStatus::Closed => return None,
    };
    Some(Phone {
        id: device.id.clone(),
        name: name(device.name.as_deref()),
        model: device.name.clone(),
        status,
        connections: phone.connections,
        location: phone.location,
    })
}

fn name(model: Option<&str>) -> String {
    let name = model.map(str::trim).filter(|name| !name.is_empty());
    name.map_or_else(|| words::UNNAMED.into(), printable)
}

fn job(transfer: &Transfer) -> Job {
    let original = match &*transfer.route {
        Route::ToMac { original, .. } => original.components().last().map(printable),
        Route::ToDevice { original, .. } => original
            .file_name()
            .map(|name| printable(&name.to_string_lossy())),
    };
    let outcome = &transfer.outcome;
    let first = outcome.failures.first().map(|failure| &failure.error);
    Job {
        id: transfer.id,
        operation: transfer.operation,
        device: transfer.device.clone(),
        name: original.unwrap_or_else(|| "/".into()),
        route: Route::clone(&transfer.route),
        moves: transfer.moves,
        state: transfer.state,
        is_stopping: transfer.is_stopping,
        bytes: transfer.bytes,
        total_bytes: transfer.total_bytes,
        speed: transfer.speed,
        copied: outcome.copied,
        skipped: outcome.skipped,
        kept: outcome.kept,
        left_out: outcome.left_out,
        error: outcome.error.as_ref().or(first).map(words::reason),
    }
}

fn item(entry: Entry) -> Item {
    Item {
        name: entry.name,
        kind: entry.kind,
        modified: entry.modified,
        is_link: false,
    }
}
