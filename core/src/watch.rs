// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Follows devices as they connect, lock and disconnect.
//!
//! [`Watcher`] decides what to do and when. It is told the time and never waits,
//! so tests can run it step by step. [`DeviceWatch`] runs it on a thread.

use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use crate::manager::Look;
use crate::transport::{BoxFuture, Change, Changes, Discovered};
use crate::{
    ConnectedBy, Device, DeviceId, DeviceManager, DeviceStatus, Error, FoundDevice, Storage,
};

/// How often to look for devices although nothing was reported. Looking also opens
/// USB devices that don't say what they are, so it is done rarely.
const LOOK: Duration = Duration::from_secs(30);

/// The same if the system can't report changes, or if looking failed.
const LOOK_WITHOUT_REPORTS: Duration = Duration::from_secs(5);

/// How often to try again while a device is connecting, and to find out whether the
/// app opened a closed one.
const SOON: Duration = Duration::from_secs(1);

/// How often to try again with a device that is locked or in use.
const RETRY: Duration = Duration::from_secs(2);

/// The same after [`PATIENCE`], and for a device with another problem.
const RETRY_SLOWLY: Duration = Duration::from_secs(10);

/// How long people usually need to unlock a phone or quit the other app.
const PATIENCE: Duration = Duration::from_mins(3);

/// How often to ask a device that works whether it was locked, and for its free
/// space.
const REFRESH: Duration = Duration::from_secs(5);

/// How long a device that was just connected may fail to open before that is
/// reported. macOS itself holds a phone briefly when it is plugged in.
///
/// Provisional: how long that takes still has to be measured on real phones.
const SETTLE: Duration = Duration::from_secs(5);

/// How long to leave a device alone if its connection broke while it stayed plugged
/// in. `mtp-rs` resets some phones to recover them. Opening those at once makes them
/// stop answering.
const PAUSE: Duration = Duration::from_secs(5);

/// How long to leave a device alone after its connection broke. Only phones with a cable need
/// more than a moment.
fn pause(way: ConnectedBy) -> Duration {
    match way {
        ConnectedBy::Cable => PAUSE,
        ConnectedBy::Wifi => SOON,
    }
}

/// A device that the app closed counts as unplugged once it is missing this long.
/// Phones can disappear for a moment when they are released, which must not open
/// them again.
///
/// Provisional: this still has to be measured on real phones.
const GONE: Duration = Duration::from_secs(3);

/// The connected devices at one moment, in the order in which they appeared.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeviceSnapshot {
    /// Goes up with every change. Give it to [`DeviceWatch::next`] to wait for the
    /// next one. The first one of each watch is 1.
    pub revision: u64,
    /// Empty while no device is connected.
    pub devices: Vec<WatchedDevice>,
    /// Why the system can't list USB devices right now. Those in the list are then the ones
    /// known before. Phones over Wi-Fi are still up to date.
    pub error: Option<Error>,
}

/// A connected device in a [`DeviceSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WatchedDevice {
    /// The device and its status.
    pub device: Device,
    /// How often a device with this ID was opened to stay open, by a watch or the
    /// app. 0 if it never worked.
    ///
    /// Once it is higher than before, the device is back after it was unplugged or
    /// its connection broke, and [`DeviceManager::open`] returns a new session. It is
    /// probably the same phone, but see [`DeviceId`] for when it isn't.
    pub connections: u64,
    /// The last call to [`DeviceWatch::check_now`] that this status answers.
    pub checks: u64,
    /// How it is connected now, or would be if it were there.
    pub connected_by: ConnectedBy,
    /// Where it is plugged in, as the system numbers it. On a Mac, this is the
    /// `locationID` in the I/O Registry, which tells who else uses the device. `None` over
    /// Wi-Fi.
    pub location: Option<u64>,
}

/// Follows all connected devices, from [`DeviceManager::watch`].
///
/// Phones that were paired over Wi-Fi are in the list even while they aren't connected, with a
/// status that says why.
///
/// It opens each device as soon as possible and keeps the session open, so
/// [`DeviceManager::open`] then returns that session at once. It keeps trying with
/// devices that are locked or in use by another app. A device that the app closes
/// with [`DeviceManager::close`] is left alone until it is plugged in again, after at
/// least three seconds, or the app opens it.
///
/// A phone that stops answering keeps its last status for up to 30 seconds, until
/// the request to it fails.
///
/// The work happens on a thread of its own, so no async runtime is needed.
/// Dropping the watch stops it, like [`stop`](Self::stop).
pub struct DeviceWatch(Arc<Shared>);

impl DeviceWatch {
    pub(crate) fn start(manager: Arc<DeviceManager>, wants: Wants) -> Result<Self, Error> {
        let shared = Arc::<Shared>::default();
        let watch = Self(Arc::clone(&shared));
        thread::Builder::new()
            .name("ferry-watch".into())
            .spawn(move || run(manager, wants, &shared))
            .map_err(|error| Error::Discovery {
                detail: error.to_string(),
            })?;
        Ok(watch)
    }

    /// Returns the current state as soon as its revision isn't `after`. So 0 returns
    /// it at once, or as soon as the devices are known, and the revision of the last
    /// snapshot waits for the next change. A new watch counts from 1 again, so start
    /// with 0 there.
    ///
    /// Changes that happen between two calls are combined, so a slow reader never
    /// falls behind. There can be several readers, and dropping the future is safe.
    ///
    /// Returns `None` once the watch was stopped and has finished its last request,
    /// or if it [failed](Self::has_failed).
    pub async fn next(&self, after: u64) -> Option<DeviceSnapshot> {
        poll_fn(|context| {
            let mut state = self.0.state();
            if state.ended {
                return Poll::Ready(None);
            }
            let other = state.latest.as_ref().filter(|now| now.revision != after);
            if let Some(snapshot) = other {
                return Poll::Ready(Some(snapshot.clone()));
            }
            if !state.readers.iter().any(|r| r.will_wake(context.waker())) {
                state.readers.push(context.waker().clone());
            }
            Poll::Pending
        })
        .await
    }

    /// Whether the watch ended because of a programming error rather than
    /// [`stop`](Self::stop). Start a new one then.
    #[must_use]
    pub fn has_failed(&self) -> bool {
        self.0.state().failed
    }

    /// Checks all devices now instead of at the next regular time, for example
    /// when the user chooses "Try Again".
    ///
    /// Returns the number of this call. A device has been checked once its
    /// [`checks`](WatchedDevice::checks) reaches that number, even if its status is
    /// still the same. That can take 30 seconds if the phone doesn't answer, so don't
    /// let anyone wait for it without a limit.
    #[expect(clippy::must_use_candidate, reason = "not everyone needs the number")]
    pub fn check_now(&self) -> u64 {
        let checks = {
            let mut state = self.0.state();
            state.checks += 1;
            state.checks
        };
        self.0.alarm.ring();
        checks
    }

    /// Stops watching, without waiting. No more states are returned.
    ///
    /// A request that is already running is finished first, because some phones stop
    /// answering when one is abandoned. That takes up to 30 seconds if the phone
    /// doesn't answer. [`next`](Self::next) returns `None` when it is over.
    ///
    /// Sessions stay open. Close them with [`DeviceManager::close`], or by dropping
    /// the manager.
    pub fn stop(&self) {
        {
            let mut state = self.0.state();
            state.stopped = true;
            state.latest = None;
        }
        self.0.alarm.ring();
    }
}

impl Drop for DeviceWatch {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the thread and the [`DeviceWatch`] tell each other.
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    alarm: Arc<Alarm>,
}

#[derive(Default)]
struct State {
    /// Calls to `check_now`.
    checks: u64,
    stopped: bool,
    /// The thread is done.
    ended: bool,
    /// It is done because it panicked.
    failed: bool,
    latest: Option<DeviceSnapshot>,
    readers: Vec<Waker>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the state and wakes whoever is waiting for that.
    fn tell(&self, change: impl FnOnce(&mut State)) {
        let readers = {
            let mut state = self.state();
            change(&mut state);
            std::mem::take(&mut state.readers)
        };
        readers.into_iter().for_each(Waker::wake);
    }
}

/// Wakes the thread.
#[derive(Default)]
pub(crate) struct Alarm {
    /// Needed besides the thread's own token, which other code on the thread can
    /// use up while it waits for something else.
    rung: AtomicBool,
    pub(crate) thread: OnceLock<Thread>,
}

impl Alarm {
    pub(crate) fn ring(&self) {
        self.rung.store(true, Ordering::Release);
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
    }

    /// Waits until the alarm rings or the time is over. It can return early.
    pub(crate) fn wait(&self, time: Duration) {
        if !self.rung.swap(false, Ordering::AcqRel) {
            thread::park_timeout(time);
        }
    }
}

impl Wake for Alarm {
    fn wake(self: Arc<Self>) {
        self.ring();
    }
}

/// Tells the reader that the thread is done, even if it panicked.
struct End<'a>(&'a Shared);

impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.tell(|state| {
            state.ended = true;
            state.failed = thread::panicking();
        });
    }
}

fn run(manager: Arc<DeviceManager>, wants: Wants, shared: &Shared) {
    let _end = End(shared);
    let _ = shared.alarm.thread.set(thread::current());
    let waker = Waker::from(Arc::clone(&shared.alarm));
    let mut context = Context::from_waker(&waker);
    let start = Instant::now();
    let mut watcher = Watcher::new(manager, wants);
    loop {
        let (checks, stopped) = {
            let state = shared.state();
            (state.checks, state.stopped)
        };
        if stopped {
            if watcher.finish(&mut context) {
                return;
            }
            shared.alarm.wait(RETRY);
            continue;
        }
        let next = watcher.step(start.elapsed(), checks, &mut context);
        if let Some(snapshot) = watcher.snapshot() {
            shared.tell(|state| {
                if !state.stopped {
                    state.latest = Some(snapshot);
                }
            });
        }
        shared.alarm.wait(next.saturating_sub(start.elapsed()));
    }
}

/// The answer of [`DeviceManager::check`].
type Answer = Option<(u64, Result<Vec<Storage>, Error>)>;

/// Whether a device is to be opened at all.
pub(crate) type Wants = Box<dyn Fn(&FoundDevice) -> bool + Send>;

/// Decides when to look for devices and when to ask each of them.
///
/// Every request is driven to its end, even if its device is gone by then.
struct Watcher {
    manager: Arc<DeviceManager>,
    wants: Wants,
    devices: Vec<Watched>,
    changes: Vec<Changes>,
    /// The system reports the changes of all kinds of connections.
    is_told: bool,
    /// The connections of devices that were used or closed by the app, and are not there now.
    missing: HashMap<(DeviceId, ConnectedBy), Missing>,
    /// The state as last reported.
    last: Option<DeviceSnapshot>,
    /// The look that is running, with the calls to `check_now` before it.
    looking: Option<(u64, BoxFuture<'static, Look>)>,
    look_at: Duration,
    has_looked: bool,
    error: Option<Error>,
    /// Requests that are running, with the [`key`](Watched::key) of their device.
    asking: Vec<(u64, BoxFuture<'static, Answer>)>,
    next_key: u64,
    /// Calls to `check_now` so far.
    checks: u64,
}

struct Missing {
    /// When a look missed it for the first time.
    since: Duration,
    /// Another look missed it at least [`GONE`] later, so it was really unplugged.
    is_gone: bool,
}

struct Watched {
    /// Different each time a device is plugged in, unlike its ID.
    key: u64,
    /// What is needed to open it.
    found: Discovered,
    status: DeviceStatus,
    /// Since when it has had this kind of status. Can be in the future while the
    /// device is left alone.
    since: Duration,
    connections: u64,
    ask_at: Duration,
    is_asking: bool,
    /// The last call to `check_now` before the latest request.
    asked: u64,
    /// The last call to `check_now` that the status answers.
    checks: u64,
    /// The connection was lost. Whether the device is still there is not known yet.
    is_lost: bool,
    /// It was unplugged, even if it has come back by now.
    has_left: bool,
}

impl Watched {
    fn new(manager: &DeviceManager, key: u64, now: Duration, found: Discovered) -> Self {
        let id = &found.device.id;
        Self {
            key,
            status: match &found.absent {
                Some(error) => Err(error.clone()).into(),
                None if manager.is_closed(id) => DeviceStatus::Closed,
                None => DeviceStatus::Connecting,
            },
            since: now,
            connections: manager.opens(id),
            found,
            ask_at: now,
            is_asking: false,
            asked: 0,
            checks: 0,
            is_lost: false,
            has_left: false,
        }
    }

    fn is_absent(&self) -> bool {
        self.found.absent.is_some()
    }

    /// Whether it has been opened successfully.
    fn is_open(&self) -> bool {
        matches!(
            self.status,
            DeviceStatus::Ready { .. } | DeviceStatus::NotReady | DeviceStatus::NotAllowed
        )
    }

    fn set_status(&mut self, now: Duration, status: DeviceStatus) {
        if std::mem::discriminant(&status) != std::mem::discriminant(&self.status) {
            self.since = now;
        }
        self.status = status;
    }
}

impl Watcher {
    fn new(manager: Arc<DeviceManager>, wants: Wants) -> Self {
        let (changes, is_told) = manager.changes();
        Self {
            wants,
            changes,
            is_told,
            manager,
            devices: Vec::new(),
            missing: HashMap::new(),
            last: None,
            looking: None,
            look_at: Duration::ZERO,
            has_looked: false,
            error: None,
            asking: Vec::new(),
            next_key: 0,
            checks: 0,
        }
    }

    /// Starts what is due, continues what is running, and returns when to do this
    /// again at the latest. `now` counts from any fixed moment.
    fn step(&mut self, now: Duration, checks: u64, context: &mut Context<'_>) -> Duration {
        if checks > self.checks {
            self.checks = checks;
            self.look_at = now;
        }
        self.poll_changes(now, context);
        loop {
            if self.looking.is_none() && now >= self.look_at {
                let manager = Arc::clone(&self.manager);
                let look = Box::pin(async move { manager.locate().await });
                self.looking = Some((self.checks, look));
            }
            let found = self.poll_looking(context);
            let has_found = found.is_some();
            if let Some((checks, look)) = found {
                self.update(now, look);
                // Nobody asks a device that isn't there, so this is its answer.
                for device in self.devices.iter_mut().filter(|device| device.is_absent()) {
                    device.checks = checks;
                }
                self.look_at = now
                    // A device that is back after a moment may not be reported.
                    + if self.missing.values().any(|missing| !missing.is_gone) {
                        SOON
                    } else if self.is_told && self.error.is_none() {
                        LOOK
                    } else {
                        LOOK_WITHOUT_REPORTS
                    };
            }
            self.ask(now);
            let answers = self.poll_asking(context);
            if !has_found && answers.is_empty() {
                break;
            }
            for (key, answer) in answers {
                self.answer(now, key, answer);
            }
        }
        let is_idle = |device: &&Watched| !device.is_asking && !device.is_absent();
        let idle = self.devices.iter().filter(is_idle);
        let look_at = self.looking.is_none().then_some(self.look_at);
        idle.map(|device| device.ask_at)
            .chain(look_at)
            .min()
            .unwrap_or(now + SOON)
    }

    /// Continues what is running without starting anything. Returns whether
    /// everything is done.
    fn finish(&mut self, context: &mut Context<'_>) -> bool {
        self.poll_looking(context);
        self.poll_asking(context);
        self.looking.is_none() && self.asking.is_empty()
    }

    fn poll_changes(&mut self, now: Duration, context: &mut Context<'_>) {
        let mut reported = Vec::new();
        self.changes.retain_mut(|changes| {
            loop {
                match changes.poll_next_unpin(context) {
                    Poll::Ready(Some(change)) => reported.push(change),
                    Poll::Ready(None) => {
                        self.is_told = false;
                        return false;
                    }
                    Poll::Pending => return true,
                }
            }
        });
        for change in reported {
            let left = match change {
                Change::Left(address) => Some(address),
                Change::Arrived => None,
            };
            self.look_at = now;
            for device in &mut self.devices {
                device.has_left |= left == Some(device.found.address);
                // The app that had it may have let go.
                if matches!(
                    device.status,
                    DeviceStatus::NotReady
                        | DeviceStatus::InUse
                        | DeviceStatus::NotAllowed
                        | DeviceStatus::Unavailable { .. }
                ) {
                    device.ask_at = now;
                }
            }
        }
    }

    fn poll_looking(&mut self, context: &mut Context<'_>) -> Option<(u64, Look)> {
        let (checks, look) = self.looking.as_mut()?;
        let checks = *checks;
        match look.as_mut().poll(context) {
            Poll::Ready(look) => {
                self.looking = None;
                Some((checks, look))
            }
            Poll::Pending => None,
        }
    }

    fn poll_asking(&mut self, context: &mut Context<'_>) -> Vec<(u64, Answer)> {
        let mut answers = Vec::new();
        self.asking
            .retain_mut(|(key, request)| match request.as_mut().poll(context) {
                Poll::Ready(answer) => {
                    answers.push((*key, answer));
                    false
                }
                Poll::Pending => true,
            });
        answers
    }

    /// Compares the devices with the ones known before.
    fn update(&mut self, now: Duration, look: Look) {
        self.has_looked = true;
        let mut found = look.devices;
        // A look that failed says nothing about its devices, so they are kept.
        let is_unknown = |known: &Watched| {
            let way = known.found.address.way();
            look.failed.iter().any(|(failed, _)| *failed == way)
        };
        let unknown = self.devices.iter().filter(|known| is_unknown(known));
        let kept: HashSet<_> = unknown.map(|known| known.key).collect();
        for known in self.devices.iter().filter(|k| kept.contains(&k.key)) {
            let id = &known.found.device.id;
            found.retain(|found| found.device.id != *id);
            found.push(known.found.clone());
        }
        self.error = look.failed.first().map(|(_, error)| error.clone());
        for known in self.devices.iter_mut().filter(|k| !kept.contains(&k.key)) {
            let id = &known.found.device.id;
            let now_found = found.iter().find(|found| found.device.id == *id);
            // With the same ID in another place, it was unplugged in between.
            let is_same = now_found.is_some_and(|found| {
                found.address == known.found.address && found.absent.is_some() == known.is_absent()
            });
            known.has_left |= !is_same;
            if known.has_left {
                let is_still_there = now_found.is_some_and(|found| found.absent.is_none());
                self.manager.forget(id, is_still_there);
            }
        }
        // A phone that is only connected in another way now keeps its position.
        self.devices.retain(|known| {
            let is_same_phone = |found: &Discovered| {
                let ways = [found.address.way(), known.found.address.way()];
                found.device.id == known.found.device.id && ways.contains(&ConnectedBy::Wifi)
            };
            kept.contains(&known.key) || !known.has_left || found.iter().any(is_same_phone)
        });
        self.update_missing(now, &look.ways, &look.failed);
        for found in found {
            let id = &found.device.id;
            let known = self
                .devices
                .iter_mut()
                .find(|known| known.found.device.id == *id);
            if known
                .as_ref()
                .is_some_and(|known| kept.contains(&known.key))
            {
                continue;
            }
            if let Some(known) = known.filter(|known| !known.has_left) {
                known.found = found;
                // What waits for another connection may go on with this one after all.
                known.connections = self.manager.opens(&known.found.device.id);
                if let Some(error) = &known.found.absent {
                    known.set_status(now, Err(error.clone()).into());
                } else if std::mem::take(&mut known.is_lost) && known.is_open() {
                    let pause = pause(known.found.address.way());
                    known.status = DeviceStatus::Connecting;
                    known.since = now + pause;
                    known.ask_at = now + pause;
                }
                continue;
            }
            if found.absent.is_none() {
                self.manager.set_wanted(id, (self.wants)(&found.device));
            }
            let known = self.devices.iter_mut().find(|k| k.found.device.id == *id);
            let watched = Watched::new(&self.manager, self.next_key, now, found);
            self.next_key += 1;
            match known {
                Some(known) => *known = watched,
                None => self.devices.push(watched),
            }
        }
    }

    /// Finds out which connections have really ended. If the app closed one of the devices,
    /// even afterwards, it can be used the next time it is plugged in.
    fn update_missing(
        &mut self,
        now: Duration,
        here: &HashSet<(DeviceId, ConnectedBy)>,
        failed: &[(ConnectedBy, Error)],
    ) {
        // A look that failed says nothing.
        let is_unknown = |way| failed.iter().any(|(failed, _)| *failed == way);
        for connection in self.manager.ways() {
            if !here.contains(&connection) && !is_unknown(connection.1) {
                self.missing.entry(connection).or_insert(Missing {
                    since: now,
                    is_gone: false,
                });
            }
        }
        self.missing.retain(|connection, missing| {
            let (id, way) = connection;
            if is_unknown(*way) {
                return true;
            }
            let is_here = here.contains(connection);
            missing.is_gone |= !is_here && now >= missing.since + GONE;
            // Even if it is back, because the app may have closed it in between.
            if missing.is_gone {
                self.manager.disconnected(id, *way);
            }
            !is_here
        });
        for (id, _) in here.iter().filter(|(_, way)| *way == ConnectedBy::Cable) {
            self.manager.plugged_in(id);
        }
    }

    /// Starts a request to each device that is due.
    fn ask(&mut self, now: Duration) {
        for device in &mut self.devices {
            let was_closed = device.status != DeviceStatus::Closed
                && self.manager.is_closed(&device.found.device.id);
            let is_due = now >= device.ask_at || device.asked < self.checks || was_closed;
            if device.is_asking || device.is_absent() || !is_due {
                continue;
            }
            device.is_asking = true;
            device.asked = self.checks;
            let (manager, found) = (Arc::clone(&self.manager), device.found.clone());
            let request = async move { manager.check(&found).await };
            self.asking.push((device.key, Box::pin(request)));
        }
    }

    fn answer(&mut self, now: Duration, key: u64, answer: Answer) {
        let device = self.devices.iter_mut().find(|device| device.key == key);
        // It may have been unplugged in the meantime.
        let Some(device) = device else { return };
        device.is_asking = false;

        let status = match answer {
            None => DeviceStatus::Closed,
            Some((connections, storages)) => {
                device.connections = connections;
                device.is_lost = storages == Err(Error::Disconnected);
                if device.is_lost {
                    self.look_at = now;
                    // This answers "Try Again" too if it was chosen in the meantime.
                    // Otherwise that would cut the pause short.
                    device.asked = self.checks;
                    if device.is_open() {
                        // Nothing is reported until it is known whether it is still
                        // there.
                        device.ask_at = now + SOON;
                        device.checks = device.asked;
                        return;
                    }
                }
                storages.into()
            }
        };
        device.checks = device.asked;
        let is_settling = device.status == DeviceStatus::Connecting && now < device.since + SETTLE;
        let is_failure = matches!(
            status,
            DeviceStatus::InUse | DeviceStatus::Unavailable { .. }
        );
        if !(is_settling && is_failure) {
            device.set_status(now, status);
        }
        device.ask_at = now
            + match device.status {
                // Asking a closed device only finds out whether the app opened it.
                DeviceStatus::Connecting if device.is_lost => pause(device.found.address.way()),
                DeviceStatus::Connecting | DeviceStatus::Closed => SOON,
                DeviceStatus::Ready { .. } => REFRESH,
                DeviceStatus::NotReady | DeviceStatus::InUse | DeviceStatus::NotAllowed
                    if now < device.since + PATIENCE =>
                {
                    RETRY
                }
                _ => RETRY_SLOWLY,
            };
    }

    /// The current state, if it isn't the one returned last time.
    fn snapshot(&mut self) -> Option<DeviceSnapshot> {
        if !self.has_looked {
            return None;
        }
        let devices = self.devices.iter().map(|watched| WatchedDevice {
            device: Device {
                id: watched.found.device.id.clone(),
                name: watched.found.device.name.clone(),
                status: watched.status.clone(),
                connected_by: (watched.found.absent.is_none()).then(|| watched.found.address.way()),
            },
            connections: watched.connections,
            checks: watched.checks,
            connected_by: watched.found.address.way(),
            location: watched.found.address.port(),
        });
        let last = self.last.as_ref();
        let mut snapshot = DeviceSnapshot {
            revision: last.map_or(0, |last| last.revision),
            devices: devices.collect(),
            error: self.error.clone(),
        };
        if last == Some(&snapshot) {
            return None;
        }
        snapshot.revision += 1;
        self.last = Some(snapshot.clone());
        Some(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use futures_executor::block_on;
    use futures_util::FutureExt;

    use super::*;
    use crate::DevicePath;
    use crate::fake::{FakePhone, STORAGE};

    mod both;

    /// A watcher whose clock is set by the test.
    struct Test {
        manager: Arc<DeviceManager>,
        watcher: Watcher,
        checks: u64,
    }

    impl Test {
        fn new(phones: &[&FakePhone]) -> Self {
            let phones: Vec<_> = phones.iter().copied().cloned().collect();
            let manager = Arc::new(DeviceManager::with_transport(Box::new(phones)));
            Self {
                watcher: Watcher::new(Arc::clone(&manager), Box::new(|_| true)),
                manager,
                checks: 0,
            }
        }

        fn at(&mut self, seconds: u64) -> Vec<WatchedDevice> {
            let mut context = Context::from_waker(Waker::noop());
            let now = Duration::from_secs(seconds);
            let next = self.watcher.step(now, self.checks, &mut context);
            assert!(next > now, "it would never rest");
            self.watcher.snapshot();
            self.watcher.last.clone().unwrap().devices
        }

        fn status_at(&mut self, seconds: u64) -> DeviceStatus {
            self.at(seconds).remove(0).device.status
        }
    }

    fn is_ready(status: &DeviceStatus) -> bool {
        matches!(status, DeviceStatus::Ready { .. })
    }

    #[test]
    fn a_phone_connects_locks_and_unlocks() {
        let phone = FakePhone::default();
        phone.unplug();
        let mut test = Test::new(&[&phone]);
        assert_eq!(test.at(0), []);

        phone.plug_in();
        phone.state().stuck = true;
        assert_eq!(test.status_at(1), DeviceStatus::Connecting);
        phone.state().stuck = false;
        assert!(is_ready(&test.status_at(1)));

        phone.state().locked = true;
        assert_eq!(test.status_at(6), DeviceStatus::NotReady);
        phone.state().locked = false;
        let devices = test.at(8);
        assert!(is_ready(&devices[0].device.status));
        // The same session is used all the time.
        assert_eq!((devices[0].connections, phone.state().connects), (1, 1));
    }

    #[test]
    fn a_phone_that_macos_holds_briefly_is_still_connecting() {
        let phone = FakePhone::default();
        phone.state().connected = 1;
        let mut test = Test::new(&[&phone]);
        assert_eq!(test.status_at(0), DeviceStatus::Connecting);
        assert_eq!(test.status_at(4), DeviceStatus::Connecting);
        phone.state().connected = 0;
        assert!(is_ready(&test.status_at(5)));
    }

    #[test]
    fn a_phone_that_another_app_holds_connects_once_it_is_free() {
        let phone = FakePhone::default();
        phone.state().connected = 1;
        let mut test = Test::new(&[&phone]);
        test.at(0);
        assert_eq!(test.status_at(5), DeviceStatus::InUse);
        assert_eq!(test.status_at(7), DeviceStatus::InUse);
        phone.state().connected = 0;
        assert!(is_ready(&test.status_at(9)));
    }

    #[test]
    fn trying_again_is_answered_even_if_nothing_changed() {
        let phone = FakePhone::default();
        phone.state().connected = 1;
        let mut test = Test::new(&[&phone]);
        test.at(0);
        assert_eq!(test.at(5)[0].checks, 0);
        test.checks = 1;
        let devices = test.at(5);
        assert_eq!(devices[0].device.status, DeviceStatus::InUse);
        assert_eq!(devices[0].checks, 1);
    }

    #[test]
    fn a_check_that_was_already_running_does_not_answer_a_new_one() {
        let phone = FakePhone::default();
        phone.state().stuck = true;
        let mut test = Test::new(&[&phone]);
        test.at(0);
        test.checks = 1;
        assert_eq!(test.at(0)[0].checks, 0);
        phone.state().stuck = false;
        phone.state().locked = true;
        let devices = test.at(0);
        assert_eq!(devices[0].checks, 1);
        assert_eq!(devices[0].device.status, DeviceStatus::NotReady);
    }

    #[test]
    fn a_reconnected_phone_is_recognised_and_gets_a_new_session() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        let id = test.at(0).remove(0).device.id;
        let old = block_on(test.manager.open(&id)).unwrap();

        phone.unplug();
        assert_eq!(test.at(1), []);
        assert_eq!(phone.state().connected, 0);
        phone.plug_in();
        let device = test.at(2).remove(0);
        assert_eq!((device.device.id, device.connections), (id.clone(), 2));
        assert!(is_ready(&device.device.status));

        let new = block_on(test.manager.open(&id)).unwrap();
        assert!(!Arc::ptr_eq(&old, &new));
        assert_eq!(block_on(old.storages()), Err(Error::Disconnected));
    }

    #[test]
    fn a_broken_connection_is_restored_after_a_pause() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        assert_eq!(test.at(0)[0].connections, 1);
        phone.state().broken = true;
        assert_eq!(test.status_at(5), DeviceStatus::Connecting);
        assert_eq!(test.status_at(9), DeviceStatus::Connecting);
        assert_eq!(phone.state().connects, 1);
        // macOS can take it at that moment too.
        phone.state().connected = 1;
        assert_eq!(test.status_at(10), DeviceStatus::Connecting);
        phone.state().connected = 0;
        let device = test.at(11).remove(0);
        assert!(is_ready(&device.device.status));
        assert_eq!((device.connections, phone.state().connects), (2, 2));
    }

    #[test]
    fn a_broken_connection_counts_no_matter_who_notices_it() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().broken = true;
        block_on(test.manager.devices()).unwrap();
        assert_eq!(test.at(5)[0].connections, 2);

        let session = block_on(test.manager.open(&FakePhone::id())).unwrap();
        phone.state().broken = true;
        assert!(block_on(session.storages()).is_err());
        block_on(test.manager.open(&FakePhone::id())).unwrap();
        let device = test.at(10).remove(0);
        assert!(is_ready(&device.device.status));
        assert_eq!(device.connections, 3);
    }

    #[test]
    fn a_session_that_the_app_opened_meanwhile_is_kept() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().stuck = true;
        test.at(5);
        // The app closes and opens it while the watch still waits for an answer.
        block_on(test.manager.close(&FakePhone::id()));
        let new = block_on(test.manager.open(&FakePhone::id())).unwrap();
        phone.state().stuck = false;
        let device = test.at(5).remove(0);
        assert!(is_ready(&device.device.status));
        assert_eq!(device.connections, 2);
        let same = block_on(test.manager.open(&FakePhone::id())).unwrap();
        assert!(Arc::ptr_eq(&new, &same));
    }

    #[test]
    fn phones_are_looked_for_only_when_something_happens() {
        let (phone, other) = (FakePhone::default(), FakePhone::default());
        other.state().connected = 1;
        let mut test = Test::new(&[&phone, &other]);
        test.at(0);
        // Once to find them, once to make sure the right one was opened.
        assert_eq!(phone.state().looks, 2);
        for seconds in 1..30 {
            test.at(seconds);
        }
        assert_eq!(phone.state().looks, 2);
        test.at(30);
        assert_eq!(phone.state().looks, 3);
        test.checks = 1;
        test.at(31);
        assert_eq!(phone.state().looks, 4);
        other.unplug();
        assert_eq!(test.at(32).len(), 1);
    }

    #[test]
    fn phones_are_found_even_if_the_system_reports_nothing() {
        let phone = FakePhone::default();
        phone.state().silent = true;
        phone.state().unplugged = true;
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().unplugged = false;
        assert_eq!(test.at(4).len(), 0);
        assert_eq!(test.at(5).len(), 1);
    }

    #[test]
    fn a_phone_plugged_in_again_at_once_gets_a_new_session() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.unplug();
        phone.plug_in();
        let device = test.at(1).remove(0);
        assert!(is_ready(&device.device.status));
        assert_eq!((device.connections, phone.state().connects), (2, 2));
    }

    #[test]
    fn another_phone_at_the_same_place_does_not_get_the_id() {
        let phone = FakePhone::default();
        let test = Test::new(&[&phone]);
        let mut found = block_on(test.manager.locate()).devices.remove(0);
        found.device.id = DeviceId::new("unplugged".into());
        let answer = block_on(test.manager.check(&found));
        assert_eq!(answer, Some((0, Err(Error::Disconnected))));
        assert_eq!(phone.state().connected, 0);
    }

    #[test]
    fn a_phone_that_stays_locked_is_asked_less_often_until_something_happens() {
        let phone = FakePhone::default();
        phone.state().locked = true;
        let mut test = Test::new(&[&phone]);
        test.at(0);
        let mut answers = |from: u64, to: u64| {
            let before = phone.state().answers;
            for seconds in from..to {
                test.at(seconds);
            }
            phone.state().answers - before
        };
        assert_eq!(answers(1, 21), 10);
        answers(21, 200);
        assert_eq!(answers(200, 220), 2);
        let next = (220..240).find(|&seconds| answers(seconds, seconds + 1) == 1);
        let next = next.unwrap() + 1;
        assert_eq!(answers(next, next + 1), 0);
        phone.plug_in();
        assert_eq!(answers(next + 1, next + 2), 1);
    }

    #[test]
    fn unplugging_is_not_reported_as_connecting_again() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        // The request fails before the system reports anything.
        phone.state().unplugged = true;
        assert_eq!(test.at(5), []);
        phone.plug_in();
        assert_eq!(test.at(7)[0].connections, 2);
    }

    #[test]
    fn a_phone_that_does_not_answer_holds_up_nothing_else() {
        let (hung, other) = (FakePhone::default(), FakePhone::default());
        let mut test = Test::new(&[&hung, &other]);
        test.at(0);
        hung.state().stuck = true;
        other.state().locked = true;
        let devices = test.at(5);
        assert!(is_ready(&devices[0].device.status));
        assert_eq!(devices[1].device.status, DeviceStatus::NotReady);

        hung.unplug();
        assert_eq!(test.at(6).len(), 1);
        // The request to the missing phone is still driven to its end.
        assert_eq!(test.watcher.asking.len(), 1);
        hung.state().stuck = false;
        assert_eq!(test.at(7).len(), 1);
        assert_eq!(test.watcher.asking.len(), 0);
    }

    #[test]
    fn a_busy_phone_stays_ready() {
        let phone = FakePhone::default();
        phone.state().folders.insert(None, Vec::new());
        let mut test = Test::new(&[&phone]);
        test.at(0);
        let session = block_on(test.manager.open(&FakePhone::id())).unwrap();
        let root = DevicePath::new("/").unwrap();
        let mut listing = block_on(session.list(STORAGE, &root)).unwrap();
        phone.state().stuck = true;
        let mut page = Box::pin(listing.next_page());
        assert_eq!((&mut page).now_or_never(), None);

        test.checks = 1;
        let devices = test.at(5);
        assert!(is_ready(&devices[0].device.status));
        assert_eq!(devices[0].checks, 1);
    }

    #[test]
    fn a_closed_phone_is_left_alone_until_it_is_plugged_in_again() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        block_on(test.manager.close(&FakePhone::id()));
        assert_eq!(test.status_at(1), DeviceStatus::Closed);
        test.checks = 1;
        assert_eq!(test.status_at(2), DeviceStatus::Closed);
        assert_eq!(phone.state().connects, 1);
        assert_eq!(phone.state().connected, 0);

        phone.unplug();
        test.at(3);
        test.at(6);
        phone.plug_in();
        assert!(is_ready(&test.status_at(7)));
    }

    #[test]
    fn a_closed_phone_that_disappears_for_a_moment_stays_closed() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        block_on(test.manager.close(&FakePhone::id()));
        test.at(1);
        // As when it starts again after being released.
        phone.unplug();
        assert_eq!(test.at(2), []);
        phone.plug_in();
        assert_eq!(test.status_at(4), DeviceStatus::Closed);

        // One look that misses it, long before the next regular one.
        phone.state().unplugged = true;
        test.checks = 1;
        assert_eq!(test.at(5), []);
        phone.state().unplugged = false;
        for seconds in 6..90 {
            assert_eq!(test.status_at(seconds), DeviceStatus::Closed);
        }
        assert_eq!(phone.state().connects, 1);
    }

    #[test]
    fn a_phone_that_disappears_without_a_report_is_found_again() {
        let phone = FakePhone::default();
        phone.state().locked = true;
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().unplugged = true;
        assert_eq!(test.at(2), []);
        phone.state().unplugged = false;
        assert_eq!(test.status_at(3), DeviceStatus::NotReady);

        // Once it is really gone, looking often ends.
        phone.unplug();
        for seconds in 4..10 {
            test.at(seconds);
        }
        let looks = phone.state().looks;
        for seconds in 10..30 {
            test.at(seconds);
        }
        assert_eq!(phone.state().looks, looks);
    }

    #[test]
    fn trying_again_does_not_cut_the_pause_short() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().stuck = true;
        test.at(5);
        test.checks = 1;
        assert_eq!(test.at(10)[0].checks, 0);
        phone.state().broken = true;
        phone.state().stuck = false;
        let device = test.at(35).remove(0);
        assert_eq!(device.device.status, DeviceStatus::Connecting);
        assert_eq!((device.checks, phone.state().connects), (1, 1));
        test.at(39);
        assert_eq!(phone.state().connects, 1);
        // Chosen now, it is wanted.
        test.checks = 2;
        assert!(is_ready(&test.status_at(39)));
    }

    #[test]
    fn a_phone_that_breaks_off_while_connecting_gets_a_pause_too() {
        let phone = FakePhone::default();
        phone.state().stuck = true;
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().broken = true;
        phone.state().stuck = false;
        for seconds in 1..6 {
            assert_eq!(test.status_at(seconds), DeviceStatus::Connecting);
        }
        assert_eq!(phone.state().connects, 1);
        assert!(is_ready(&test.status_at(6)));
    }

    #[test]
    fn a_phone_closed_after_unplugging_can_be_used_next_time() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.unplug();
        for seconds in 1..6 {
            test.at(seconds);
        }
        block_on(test.manager.close(&FakePhone::id()));
        phone.plug_in();
        assert!(is_ready(&test.status_at(10)));
    }

    #[test]
    fn a_late_look_does_not_open_a_closed_phone_again() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        block_on(test.manager.close(&FakePhone::id()));
        phone.unplug();
        assert_eq!(test.at(1), []);
        phone.plug_in();
        // The Mac was busy, so nobody looked in between.
        assert_eq!(test.status_at(9), DeviceStatus::Closed);
        assert_eq!(phone.state().connects, 1);
    }

    #[test]
    fn a_phone_that_nobody_wants_is_never_opened() {
        let [wanted, other] = [FakePhone::default(), FakePhone::default()];
        let mut test = Test::new(&[&wanted, &other]);
        test.watcher.wants = Box::new(|found| found.id == FakePhone::id());
        for second in [0, 1, 5, 40] {
            let devices = test.at(second);
            assert!(is_ready(&devices[0].device.status));
            assert_eq!(devices[1].device.status, DeviceStatus::Closed);
        }
        // Not even after it was plugged in again.
        other.unplug();
        assert_eq!(test.at(41).len(), 1);
        test.at(45);
        other.plug_in();
        assert_eq!(test.at(46)[1].device.status, DeviceStatus::Closed);
        assert_eq!((wanted.state().connects, other.state().connects), (1, 0));
    }

    #[test]
    fn a_new_watch_leaves_a_closed_phone_alone() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        block_on(test.manager.close(&FakePhone::id()));
        test.watcher = Watcher::new(Arc::clone(&test.manager), Box::new(|_| true));
        assert_eq!(test.status_at(0), DeviceStatus::Closed);
        assert_eq!(phone.state().connects, 1);
    }

    #[test]
    fn a_phone_closed_while_it_answers_stays_closed() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().stuck = true;
        test.at(5);
        block_on(test.manager.close(&FakePhone::id()));
        phone.state().stuck = false;
        let device = test.at(6).remove(0);
        assert_eq!(device.device.status, DeviceStatus::Closed);
        assert_eq!(device.connections, 1);
        assert_eq!(phone.state().connects, 1);
    }

    #[test]
    fn a_closed_phone_that_the_app_opens_is_followed_again() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        block_on(test.manager.close(&FakePhone::id()));
        test.at(1);
        block_on(test.manager.open(&FakePhone::id())).unwrap();
        assert!(is_ready(&test.status_at(2)));
        // It isn't taken for closed again when its connection breaks.
        phone.state().broken = true;
        assert_eq!(test.status_at(7), DeviceStatus::Connecting);
        assert!(is_ready(&test.status_at(12)));
    }

    #[test]
    fn an_id_that_moves_to_another_phone_is_a_new_connection() {
        let (first, second) = (FakePhone::default(), FakePhone::default());
        for phone in [&first, &second] {
            phone.state().id = Some(DeviceId::new("same".into()));
        }
        second.state().unplugged = true;
        let mut test = Test::new(&[&first, &second]);
        test.at(0);
        first.unplug();
        second.plug_in();
        let devices = test.at(1);
        assert_eq!((devices.len(), devices[0].connections), (1, 2));
        assert_eq!(first.state().connected, 0);
        assert_eq!(second.state().connected, 1);
    }

    #[test]
    fn a_failed_look_keeps_the_known_phones() {
        let mut test = Test::new(&[&FakePhone::default()]);
        let devices = test.at(0);
        let error = Error::Discovery {
            detail: String::new(),
        };
        let now = Duration::from_secs(1);
        let failed = vec![(ConnectedBy::Cable, error.clone())];
        let look = Look {
            failed,
            ..Look::default()
        };
        test.watcher.update(now, look);
        let snapshot = test.watcher.snapshot().unwrap();
        assert_eq!(snapshot.revision, 2);
        assert_eq!((snapshot.devices, snapshot.error), (devices, Some(error)));
    }

    fn watch(phone: &FakePhone) -> (Arc<DeviceManager>, DeviceWatch) {
        let transport = Box::new(vec![phone.clone()]);
        let manager = Arc::new(DeviceManager::with_transport(transport));
        let watch = manager.watch().unwrap();
        (manager, watch)
    }

    #[test]
    fn every_reader_gets_the_current_state() {
        let phone = FakePhone::default();
        let (_manager, watch) = watch(&phone);
        let mut last = block_on(watch.next(0)).unwrap();
        while !is_ready(&last.devices[0].device.status) {
            last = block_on(watch.next(last.revision)).unwrap();
        }
        // As when a window is closed while it waits, and opened again.
        let mut abandoned = Box::pin(watch.next(last.revision));
        assert_eq!((&mut abandoned).now_or_never(), None);
        phone.state().locked = true;
        let checks = watch.check_now();
        let mut other = block_on(watch.next(last.revision)).unwrap();
        while other.devices[0].checks < checks {
            other = block_on(watch.next(other.revision)).unwrap();
        }
        assert_eq!(other.devices[0].device.status, DeviceStatus::NotReady);
        drop(abandoned);
        assert_eq!(
            watch.next(last.revision).now_or_never(),
            Some(Some(other.clone()))
        );
        assert_eq!(watch.next(0).now_or_never(), Some(Some(other.clone())));
        // A revision from an earlier watch.
        assert_eq!(watch.next(1000).now_or_never(), Some(Some(other)));
    }

    #[test]
    fn stopping_finishes_the_running_request_and_then_ends() {
        let phone = FakePhone::default();
        phone.state().stuck = true;
        let (manager, watch) = watch(&phone);
        let first = block_on(watch.next(0)).unwrap();
        assert_eq!(first.devices[0].device.status, DeviceStatus::Connecting);

        watch.stop();
        assert_eq!(watch.next(0).now_or_never(), None);
        phone.state().stuck = false;
        assert_eq!(block_on(watch.next(0)), None);
        assert_eq!(block_on(watch.next(0)), None);
        assert!(!watch.has_failed());
        assert_eq!(phone.state().answers, 1);
        assert_eq!(Arc::strong_count(&manager), 1);
    }

    #[test]
    fn a_failure_of_the_watch_is_not_taken_for_stopping() {
        let phone = FakePhone::default();
        phone.state().panics = true;
        let (_manager, watch) = watch(&phone);
        assert_eq!(block_on(watch.next(0)), None);
        assert!(watch.has_failed());
    }
}
