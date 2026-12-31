// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The full-screen interface, which `freight` opens without a command.
//!
//! [`App`] decides, [`draw`] shows, and this file does the work: each thread waits for one
//! thing and sends an [`Event`] when it happens, and the main thread does the rest. So keys
//! always work, whatever a phone does.

mod app;
mod change;
mod desk;
mod draw;
mod line;
mod mac;
mod measure;
mod pane;
mod release;
mod words;

use std::io::{self, IsTerminal, Read, Write};
use std::mem::ManuallyDrop;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::cursor::Show;
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event as Input, KeyCode, KeyEventKind,
};
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ferry_core::{
    AddError, ChangeError, ConnectedBy, DeviceId, DeviceManager, DevicePath, DeviceStatus,
    DeviceWatch, Entry, Error, ImportHistory, ImportPlan, ImportTarget, MacFolder, NewImport,
    OperationId, Queue, QueueApp, QueueOptions, Route, SamePhone, Stop, Storage, Transfer,
    WatchedDevice,
};
use futures_executor::block_on;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

use crate::Hooks;
use crate::failure::{FAILED, STOPPED};
use crate::reason::Reason;
use crate::text::printable;
use crate::wifi::{FOLDER, Wifi};
use app::{
    App, Change, Changed, Deletion, Effect, Ending, Event, Found, Importing, Job, Listed, Overlay,
    Paired, Phone, Problem, Status, What,
};
use change::{MacError, Trash};
use desk::Order;
use draw::Look;
use measure::Ask;
use pane::{Item, Place};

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

/// Shows the interface until the user quits. `hooks` are for tests.
pub fn run(
    manager: DeviceManager,
    wifi: Wifi,
    support: Option<&Path>,
    hooks: &mut Hooks,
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
    let end = panic::catch_unwind(AssertUnwindSafe(|| show(manager, wifi, support, hooks)));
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

fn show(manager: DeviceManager, wifi: Wifi, support: Option<&Path>, hooks: &mut Hooks) -> End {
    let home = std::env::home_dir().filter(|home| home.is_absolute());
    let here = std::env::current_dir().ok().or_else(|| home.clone());
    let here = here.unwrap_or_else(|| PathBuf::from("/"));
    let (send, events) = mpsc::channel();
    let Ok((work, no_queue)) = Work::start(manager, wifi, support, send, hooks.trash) else {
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
            match work.run(effect) {
                Ok(operations) => app.added(operations),
                Err(reason) => app.not_added(&reason),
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
                                (hooks.on_key)(c);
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
    /// How much is being done with phones or files besides the transfers.
    reading: AtomicUsize,
    is_ending: AtomicBool,
    /// Moves files on the Mac to the Trash.
    trash: Box<Trash>,
    history: Option<ImportHistory>,
    /// The photos that the user is looking at, with the number of the search.
    plan: Mutex<Option<(u64, ImportPlan)>>,
    /// Ends the search for photos.
    search: Mutex<Stop>,
    /// Ends the present deletion. There is only one at a time.
    deleting: Mutex<Stop>,
    /// Phones that were there, to close them at the end.
    phones: Mutex<Vec<DeviceId>>,
    /// For the thread that phones over Wi-Fi connect through.
    orders: Sender<Order>,
    /// For the thread that finds out what fills a phone.
    asks: Mutex<Option<Sender<Ask>>>,
}

impl Work {
    /// Also returns why nothing can be copied, if that is so.
    fn start(
        manager: DeviceManager,
        wifi: Wifi,
        support: Option<&Path>,
        events: Sender<Event>,
        trash: Option<fn(&Path) -> io::Result<()>>,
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
        if queue.is_none() {
            // Otherwise the queue does it.
            wifi.follow_answers(&manager, support);
        }
        let (orders, wanted) = mpsc::channel();
        let shared = Arc::new(Shared {
            events,
            manager,
            watch,
            requests: [const { AtomicU64::new(0) }; 2],
            reading: AtomicUsize::new(0),
            is_ending: AtomicBool::new(false),
            trash: match trash {
                Some(trash) => Box::new(move |paths| {
                    let results = paths.iter().map(|path| trash(path).map_err(Into::into));
                    results.collect()
                }),
                None => Box::new(change::real_trash),
            },
            history: support.map(ImportHistory::new),
            plan: Mutex::default(),
            search: Mutex::default(),
            deleting: Mutex::default(),
            phones: Mutex::default(),
            orders,
            asks: Mutex::default(),
        });
        shared.spawn(move |shared| desk::run(shared, wifi, &wanted));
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

    /// Returns the operations that were added, or why something hasn't worked, if that is known
    /// at once.
    fn run(&self, effect: Effect) -> Result<Vec<OperationId>, String> {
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
                let added = queue.add(operation).map(|operation| vec![operation]);
                return added.map_err(|error| {
                    let text = match error {
                        AddError::InvalidPath => words::UNUSABLE_NAME,
                        AddError::NotSaved | AddError::Stopped => words::NOT_ADDED,
                    };
                    text.into()
                });
            }
            (Effect::Pause(transfers), Some(queue)) => queue.pause(&transfers),
            (Effect::Resume(transfers), Some(queue)) => queue.resume(&transfers),
            (Effect::Retry(transfers), Some(queue)) => queue.retry(&transfers),
            (Effect::Cancel(transfers), Some(queue)) => queue.cancel(&transfers),
            (Effect::Clear(transfers), Some(queue)) => queue.clear(&transfers),
            (Effect::Decide(questions, answer), Some(queue)) => queue.decide(&questions, answer),
            (Effect::Change(change), _) => shared.change(change),
            (
                Effect::Search {
                    request,
                    device,
                    model,
                },
                Some(queue),
            ) => shared.search(Arc::clone(queue), request, device, model),
            (Effect::EndSearch, _) => shared.end_search(),
            (Effect::StopDeleting, _) => shared.deleting().stop(),
            (Effect::Import(importing), Some(queue)) => {
                shared.import(Arc::clone(queue), importing);
            }
            (Effect::Check, _) => {
                shared.watch.check_now();
            }
            (Effect::Look { device, location }, _) => {
                let _ = self.looks.send((device, location));
            }
            (Effect::Release { device, location }, _) => shared.release(device, location),
            (
                Effect::Measure {
                    request,
                    device,
                    storage,
                    search,
                    filter,
                },
                _,
            ) => {
                let (ask, asked) = mpsc::channel();
                let _ = ask.send(Ask::List { search, filter });
                let _ = ask.send(Ask::Read);
                // The thread for another storage ends without its sender.
                *shared.asks.lock().unwrap_or_else(PoisonError::into_inner) = Some(ask);
                shared.spawn(move |shared| {
                    measure::run(shared, request, &device, storage, &asked);
                });
            }
            (Effect::StopMeasuring, _) => shared.ask(Ask::Pause),
            (Effect::GoOnMeasuring, _) => shared.ask(Ask::Read),
            (Effect::ListFiles { search, filter }, _) => shared.ask(Ask::List { search, filter }),
            (Effect::Forget(paths), _) => shared.ask(Ask::Forget(paths)),
            (Effect::DeleteFiles(deletion), _) => shared.delete_files(deletion),
            (Effect::Pair { with_code }, _) => shared.order(Order::Pair { with_code }),
            (Effect::EndPairing, _) => shared.order(Order::EndPairing),
            (Effect::AnswerPairing(attempt, is_allowed), _) => {
                shared.order(Order::Answer(attempt, is_allowed));
            }
            (Effect::Unpair(paired), _) => shared.order(Order::Remove(paired)),
            (Effect::AskSame(paired), _) => shared.look_up(paired),
            (Effect::SaySame { paired, answer }, Some(queue)) => {
                shared.remember(Arc::clone(queue), paired, answer);
            }
            (Effect::SaySame { paired, .. }, None) => {
                let result = Err(words::NOT_ADDED.into());
                shared.send(Event::SaidSame { paired, result });
            }
            (Effect::Quit, queue) => {
                shared.is_ending.store(true, Ordering::Release);
                shared.end_search();
                shared.deleting().stop();
                // Ends the reading of a storage too.
                drop(shared.asks.lock().map(|mut asks| asks.take()));
                match queue {
                    // `follow_jobs` does the rest.
                    Some(queue) => queue.stop(),
                    None => shared.spawn(Shared::finish),
                }
            }
            // There is nothing without a queue, and `Leave` never gets here.
            (_, _) => {}
        }
        Ok(Vec::new())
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
        // The phones hear that this Mac is gone, and look for it again by themselves.
        let (done, has_ended) = mpsc::channel();
        self.order(Order::End(done));
        let _ = has_ended.recv_timeout(Duration::from_secs(5));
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

    // Changing files

    fn change(self: &Arc<Self>, change: Change) {
        // The phones aren't closed before this is over. A drive of the Mac may never answer, so
        // nobody waits for it.
        let reading = change.place.device().map(|_| Reading::new(self));
        let stop = self.new_deletion();
        self.spawn(move |shared| {
            let _reading = reading;
            let (done, problem) = shared.make(&change, &stop);
            shared.send(Event::Changed(Changed {
                change,
                done,
                problem,
            }));
        });
    }

    fn deleting(&self) -> MutexGuard<'_, Stop> {
        self.deleting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What stops the change that begins now, if it is a deletion. Quitting stops it too.
    fn new_deletion(&self) -> Stop {
        let mut deleting = self.deleting();
        *deleting = Stop::new();
        if self.is_ending.load(Ordering::Acquire) {
            deleting.stop();
        }
        deleting.clone()
    }

    fn make(&self, change: &Change, stop: &Stop) -> (usize, Option<Problem>) {
        let on_mac = |(name, error): (String, MacError)| Problem {
            name,
            reason: words::mac_problem(&error),
            is_uncertain: false,
        };
        let on_phone = |(name, error): (String, ChangeError)| Problem {
            name,
            reason: words::phone_problem(&error),
            is_uncertain: change::is_uncertain(&error),
        };
        let (device, storage, path) = match &change.place {
            Place::Mac(folder) => {
                let (name, result) = match &change.what {
                    What::Delete(items) => {
                        let (done, problem) = change::trash(folder, items, &*self.trash, stop);
                        return (done, problem.map(on_mac));
                    }
                    What::Create(name) => (name, change::create(folder, name)),
                    What::Rename(item, name) => (&item.name, change::rename(folder, item, name)),
                };
                let problem = result.err().map(|error| on_mac((name.clone(), error)));
                return (usize::from(problem.is_none()), problem);
            }
            Place::Phone {
                device,
                storage: Some(storage),
                path,
            } => (device, storage.id, path),
            Place::Phone { .. } | Place::AnyPhone => {
                let error = ChangeError::Failed(Error::Disconnected);
                return (0, Some(on_phone((name_of(&change.what), error))));
            }
        };
        block_on(async {
            let Some(session) = self.manager.open_session(device).await else {
                let error = ChangeError::Failed(Error::Disconnected);
                return (0, Some(on_phone((name_of(&change.what), error))));
            };
            let (name, result) = match &change.what {
                What::Delete(items) => {
                    let (done, problem) =
                        change::delete(&session, storage, path, items, stop).await;
                    return (done, problem.map(on_phone));
                }
                What::Create(name) => (name, session.create_folder(storage, path, name).await),
                What::Rename(item, name) => {
                    let result = match path.child(&item.name) {
                        Ok(path) => session.rename(storage, &path, name).await,
                        Err(error) => Err(error.into()),
                    };
                    (&item.name, result)
                }
            };
            let problem = result.err().map(|error| on_phone((name.clone(), error)));
            (usize::from(problem.is_none()), problem)
        })
    }

    // What fills a phone

    fn ask(&self, ask: Ask) {
        let asks = self.asks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(asks) = &*asks {
            let _ = asks.send(ask);
        }
    }

    fn delete_files(self: &Arc<Self>, deletion: Deletion) {
        let reading = Reading::new(self);
        let stop = self.new_deletion();
        self.spawn(move |shared| {
            let _reading = reading;
            let (done, problem) = block_on(async {
                let Some(session) = shared.manager.open_session(&deletion.device).await else {
                    let name = deletion
                        .files
                        .first()
                        .and_then(|f| f.path.components().last());
                    let error = ChangeError::Failed(Error::Disconnected);
                    return (
                        Vec::new(),
                        Some((name.unwrap_or_default().to_owned(), error)),
                    );
                };
                let (storage, files) = (deletion.storage, &deletion.files);
                change::delete_files(&session, storage, files, &stop).await
            });
            let problem = problem.map(|(name, error)| Problem {
                name,
                reason: words::phone_problem(&error),
                is_uncertain: change::is_uncertain(&error),
            });
            shared.send(Event::FilesDeleted {
                deletion,
                done,
                problem,
            });
        });
    }

    // Importing

    fn end_search(&self) {
        let mut stop = self.search.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *stop).stop();
    }

    fn search(
        self: &Arc<Self>,
        queue: Arc<Queue>,
        request: u64,
        device: DeviceId,
        model: Option<String>,
    ) {
        self.end_search();
        let stop = Stop::new();
        *self.search.lock().unwrap_or_else(PoisonError::into_inner) = stop.clone();
        let reading = Reading::new(self);
        self.spawn(move |shared| {
            let _reading = reading;
            let plan = block_on(async {
                let session = shared.manager.open_session(&device).await;
                let session = session.ok_or(Error::Disconnected)?;
                queue
                    .find_new_photos(&session, model.as_deref(), &stop)
                    .await
            });
            let result = match (plan, &shared.history) {
                (Ok(plan), _) => {
                    let found = found(&plan);
                    let mut kept = shared.plan.lock().unwrap_or_else(PoisonError::into_inner);
                    // An older search can end later.
                    if kept.as_ref().is_none_or(|(other, _)| *other < request) {
                        *kept = Some((request, plan));
                    }
                    Ok(found)
                }
                (Err(error), Some(history)) => Err(words::import_problem(
                    &error,
                    &words::phone_name(model.as_deref()),
                    history,
                )),
                (Err(_), None) => Err(words::NO_HOME.into()),
            };
            shared.send(Event::Found { request, result });
        });
    }

    fn import(self: &Arc<Self>, queue: Arc<Queue>, importing: Importing) {
        self.spawn(move |shared| {
            let mut plan = shared.plan.lock().unwrap_or_else(PoisonError::into_inner);
            let plan = plan.take_if(|(request, _)| *request == importing.request);
            let Some((_, plan)) = plan else {
                shared.send(Event::Imported(Err(words::IMPORT_PHONE_GONE.into())));
                return;
            };
            let result = add_import(&queue, &plan, importing);
            shared.send(Event::Imported(result));
        });
    }

    // Phones over Wi-Fi

    fn order(&self, order: Order) {
        let _ = self.orders.send(order);
    }

    /// Finds out which phones with a cable this one could be.
    fn look_up(self: &Arc<Self>, paired: Paired) {
        self.spawn(move |shared| {
            let Some(history) = &shared.history else {
                return;
            };
            let known = history
                .known_phones(paired.model.as_deref())
                .and_then(|known| Ok((known, history.same_phones()?)));
            let result = known.map(|(known, answers)| {
                let mut answers = answers.into_iter();
                let answer = answers.find(|(id, _)| *id == paired.id);
                (known, answer.map(|(_, answer)| answer))
            });
            let result = result.map_err(|error| words::history_problem(&error, history));
            shared.send(Event::Known { paired, result });
        });
    }

    fn remember(self: &Arc<Self>, queue: Arc<Queue>, paired: DeviceId, answer: SamePhone) {
        self.spawn(move |shared| {
            let Some(history) = &shared.history else {
                return;
            };
            let result = queue.set_same_phone(&paired, &answer);
            let result = result.map(|()| shared.manager.known_as(&paired));
            let result = result.map_err(|error| words::history_problem(&error, history));
            shared.send(Event::SaidSame { paired, result });
            shared.order(Order::Reload);
        });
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

/// Counts down when a folder has been read, or files were changed.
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
        DeviceStatus::Away => Status::Away,
        DeviceStatus::Reconnecting => Status::Reconnecting,
        DeviceStatus::NotPaired => Status::NotPaired,
        DeviceStatus::NetworkBlocked => Status::Blocked,
        DeviceStatus::NotAllowed => Status::NotAllowed,
        // Only this program closes phones, when it ends.
        DeviceStatus::Closed => return None,
    };
    Some(Phone {
        id: device.id.clone(),
        name: words::phone_name(device.name.as_deref()),
        model: device.name.clone(),
        status,
        connections: phone.connections,
        location: phone.location,
        is_wifi: device.connected_by == Some(ConnectedBy::Wifi),
    })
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
        storage: transfer.storage.clone(),
        name: original.unwrap_or_else(|| "/".into()),
        route: Route::clone(&transfer.route),
        moves: transfer.moves,
        state: transfer.state,
        is_stopping: transfer.is_stopping,
        bytes: transfer.bytes,
        total_bytes: transfer.total_bytes,
        speed: transfer.speed,
        question: transfer.question,
        outcome: Arc::clone(outcome),
        error: outcome.error.as_ref().or(first).map(words::reason),
    }
}

/// Makes the folder, and looks at the space before anything is copied (TRF-8).
fn add_import(
    queue: &Queue,
    plan: &ImportPlan,
    importing: Importing,
) -> Result<Vec<OperationId>, String> {
    let into = importing.into;
    if importing.creates_folder {
        std::fs::create_dir_all(&into)
            .map_err(|error| words::no_import_folder(&error.kind().to_string()))?;
    }
    let explain = |error| words::no_import_folder(&crate::reason::Reason::from(&error).text);
    let folder = MacFolder::open(&into).map_err(explain)?;
    let target = ImportTarget {
        into: &folder,
        by_day: importing.by_day,
    };
    let space = plan.space(target).map_err(explain)?;
    let drive = |path: &Path| std::fs::metadata(path).map(|info| info.dev()).ok();
    let own = drive(&into);
    let to_come = importing.to_come.iter();
    let to_come = to_come.filter(|(path, _)| drive(path) == own);
    let to_come: u64 = to_come.fold(0, |sum, (_, bytes)| sum.saturating_add(*bytes));
    let needed = space.needed().saturating_add(to_come);
    if needed > space.available() {
        let text = crate::reason::no_space(needed, space.available());
        return Err(format!("{}.", words::sentence(&text)));
    }
    let import = NewImport {
        into,
        by_day: importing.by_day,
        delete_originals: importing.deletes,
    };
    queue
        .import(plan, &import)
        .map_err(|_| words::NOT_ADDED.into())
}

fn name_of(what: &What) -> String {
    match what {
        What::Create(name) => name.clone(),
        What::Rename(item, _) => item.name.clone(),
        What::Delete(items) => items
            .first()
            .map_or_else(String::new, |item| item.name.clone()),
    }
}

fn found(plan: &ImportPlan) -> Found {
    Found {
        items: plan.items().len(),
        photos: plan.photos(),
        videos: plan.videos(),
        bytes: plan.bytes(),
        imported: plan.imported(),
        waiting: plan.waiting(),
        other_files: plan.other_files(),
        unreadable: plan.incomplete_folders().len(),
        is_history_damaged: plan.is_history_damaged(),
        could_be: plan.could_be().to_vec(),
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
