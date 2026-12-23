// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Follows devices as they connect, lock and disconnect.
//!
//! [`Watcher`] decides what to do and when. It is told the time and never waits,
//! so tests can run it step by step. [`DeviceWatch`] runs it on a thread.

use std::collections::HashMap;
use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use crate::transport::{BoxFuture, Discovered};
use crate::{Device, DeviceId, DeviceManager, DeviceStatus, Error, Storage};

/// How often to look for new and missing devices, and to try again while one is
/// connecting. Looking doesn't open anything.
///
/// `mtp-rs` can also report USB events. They would save little: it waits half a
/// second after each one, and locked or busy phones have to be asked anyway.
const LOOK: Duration = Duration::from_secs(1);

/// How often to try again with a device that can't be used.
const RETRY: Duration = Duration::from_secs(2);

/// How often to ask a device that works whether it was locked, and for its free
/// space.
const REFRESH: Duration = Duration::from_secs(5);

/// How long a device that was just connected may fail to open before that is
/// reported. macOS itself holds a phone briefly when it is plugged in.
///
/// Provisional: how long that takes still has to be measured on real phones.
const SETTLE: Duration = Duration::from_secs(5);

/// The connected devices at one moment, in the order in which they appeared.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeviceSnapshot {
    /// Empty while no device is connected.
    pub devices: Vec<WatchedDevice>,
    /// Why the system can't list USB devices right now. The devices are then the
    /// ones known before.
    pub error: Option<Error>,
}

/// A connected device in a [`DeviceSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WatchedDevice {
    /// The device and its status.
    pub device: Device,
    /// 1 when a device with this ID connects for the first time in this watch. It
    /// goes up when the device was unplugged and comes back, or when its connection
    /// broke and the watch restores it.
    ///
    /// A higher number means that a device with the same ID is back. That is
    /// probably the same phone, but see [`DeviceId`] for when it isn't.
    pub connections: u64,
    /// The last call to [`DeviceWatch::check_now`] that this status answers.
    pub checks: u64,
}

/// Follows all connected devices, from [`DeviceManager::watch`].
///
/// It opens each device as soon as possible and keeps the session open, so
/// [`DeviceManager::open`] then returns that session at once. It keeps trying with
/// devices that are locked or in use by another app. A device that the app closes
/// with [`DeviceManager::close`] is left alone until it is plugged in again.
///
/// The work happens on a thread of its own, so no async runtime is needed.
/// Dropping the watch stops it, like [`stop`](Self::stop).
pub struct DeviceWatch(Arc<Shared>);

impl DeviceWatch {
    pub(crate) fn start(manager: Arc<DeviceManager>) -> Result<Self, Error> {
        let shared = Arc::<Shared>::default();
        let watch = Self(Arc::clone(&shared));
        thread::Builder::new()
            .name("tether-watch".into())
            .spawn(move || run(manager, &shared))
            .map_err(|error| Error::Discovery {
                detail: error.to_string(),
            })?;
        Ok(watch)
    }

    /// Waits until something changes, then returns the current state. The first
    /// call returns as soon as the devices are known.
    ///
    /// Changes that happen between two calls are combined, so a slow reader never
    /// falls behind. Each state is returned once, so use a single reader. Dropping
    /// the future is safe.
    ///
    /// Returns `None` once the watch was stopped and has finished its last request.
    pub async fn next(&self) -> Option<DeviceSnapshot> {
        poll_fn(|context| {
            let mut state = self.0.state();
            if state.ended {
                return Poll::Ready(None);
            }
            if let Some(snapshot) = state.unread.take() {
                return Poll::Ready(Some(snapshot));
            }
            if !state.readers.iter().any(|r| r.will_wake(context.waker())) {
                state.readers.push(context.waker().clone());
            }
            Poll::Pending
        })
        .await
    }

    /// Checks all devices now instead of at the next regular time, for example
    /// when the user chooses "Try Again".
    ///
    /// Returns the number of this call. A device has been checked once its
    /// [`checks`](WatchedDevice::checks) reaches that number, even if its status is
    /// still the same.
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
            state.unread = None;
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
    unread: Option<DeviceSnapshot>,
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
struct Alarm {
    /// Needed besides the thread's own token, which other code on the thread can
    /// use up while it waits for something else.
    rung: AtomicBool,
    thread: OnceLock<Thread>,
}

impl Alarm {
    fn ring(&self) {
        self.rung.store(true, Ordering::Release);
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
    }

    /// Waits until the alarm rings or the time is over. It can return early.
    fn wait(&self, time: Duration) {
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
        self.0.tell(|state| state.ended = true);
    }
}

fn run(manager: Arc<DeviceManager>, shared: &Shared) {
    let _end = End(shared);
    let _ = shared.alarm.thread.set(thread::current());
    let waker = Waker::from(Arc::clone(&shared.alarm));
    let mut context = Context::from_waker(&waker);
    let start = Instant::now();
    let mut watcher = Watcher::new(manager);
    let mut last = None;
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
        let snapshot = watcher.snapshot();
        if snapshot != last {
            last.clone_from(&snapshot);
            shared.tell(|state| {
                if !state.stopped {
                    state.unread = snapshot;
                }
            });
        }
        shared.alarm.wait(next.saturating_sub(start.elapsed()));
    }
}

/// The answer of [`DeviceManager::check`].
type Answer = Option<(u64, Result<Vec<Storage>, Error>)>;

/// Decides when to look for devices and when to ask each of them.
///
/// Every request is driven to its end, even if its device is gone by then.
struct Watcher {
    manager: Arc<DeviceManager>,
    devices: Vec<Watched>,
    /// How often each device has connected.
    connections: HashMap<DeviceId, u64>,
    looking: Option<BoxFuture<'static, Result<Vec<Discovered>, Error>>>,
    look_at: Duration,
    has_looked: bool,
    error: Option<Error>,
    /// Requests that are running, with the [`key`](Watched::key) of their device.
    asking: Vec<(u64, BoxFuture<'static, Answer>)>,
    next_key: u64,
    /// Calls to `check_now` so far.
    checks: u64,
}

struct Watched {
    /// Different each time a device is plugged in, unlike its ID.
    key: u64,
    address: u64,
    device: Device,
    connections: u64,
    /// Since when it has been connecting.
    since: Duration,
    ask_at: Duration,
    is_asking: bool,
    /// The last call to `check_now` before the latest request.
    asked: u64,
    /// The last call to `check_now` that the status answers.
    checks: u64,
    /// How often the app had closed it when it was last known to be wanted.
    closes: u64,
    /// The connection was lost. Whether the device is still there is not known yet.
    is_lost: bool,
}

impl Watched {
    /// Whether it has been opened successfully.
    fn is_open(&self) -> bool {
        matches!(
            self.device.status,
            DeviceStatus::Ready { .. } | DeviceStatus::NotReady
        )
    }
}

impl Watcher {
    fn new(manager: Arc<DeviceManager>) -> Self {
        Self {
            manager,
            devices: Vec::new(),
            connections: HashMap::new(),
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
        loop {
            if self.looking.is_none() && now >= self.look_at {
                let manager = Arc::clone(&self.manager);
                self.looking = Some(Box::pin(async move { manager.locate().await }));
            }
            let found = self.poll_looking(context);
            let has_found = found.is_some();
            if let Some(found) = found {
                self.look_at = now + LOOK;
                self.update(now, found);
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
        let idle = self.devices.iter().filter(|device| !device.is_asking);
        let look_at = self.looking.is_none().then_some(self.look_at);
        idle.map(|device| device.ask_at)
            .chain(look_at)
            .min()
            .unwrap_or(now + LOOK)
    }

    /// Continues what is running without starting anything. Returns whether
    /// everything is done.
    fn finish(&mut self, context: &mut Context<'_>) -> bool {
        self.poll_looking(context);
        self.poll_asking(context);
        self.looking.is_none() && self.asking.is_empty()
    }

    fn poll_looking(
        &mut self,
        context: &mut Context<'_>,
    ) -> Option<Result<Vec<Discovered>, Error>> {
        match self.looking.as_mut()?.as_mut().poll(context) {
            Poll::Ready(found) => {
                self.looking = None;
                Some(found)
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
    fn update(&mut self, now: Duration, found: Result<Vec<Discovered>, Error>) {
        self.has_looked = true;
        let found = match found {
            Ok(found) => found,
            // This says nothing about the devices, so they are kept.
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        self.error = None;
        self.devices.retain(|known| {
            // With the same ID in another place, it was unplugged in between.
            let is_here = found
                .iter()
                .any(|found| found.device.id == known.device.id && found.address == known.address);
            if !is_here {
                self.manager.forget(&known.device.id);
            }
            is_here
        });
        for Discovered { device, address } in found {
            let known = self
                .devices
                .iter_mut()
                .find(|known| known.device.id == device.id);
            if let Some(known) = known {
                known.device.name = device.name;
                if std::mem::take(&mut known.is_lost) && known.is_open() {
                    known.device.status = DeviceStatus::Connecting;
                    known.connections = connect(&mut self.connections, &device.id);
                    known.since = now;
                    known.ask_at = now;
                }
                continue;
            }
            self.devices.push(Watched {
                key: self.next_key,
                address,
                connections: connect(&mut self.connections, &device.id),
                since: now,
                ask_at: now,
                is_asking: false,
                asked: 0,
                checks: 0,
                closes: self.manager.closes(&device.id),
                is_lost: false,
                device: Device {
                    id: device.id,
                    name: device.name,
                    status: DeviceStatus::Connecting,
                },
            });
            self.next_key += 1;
        }
    }

    /// Starts a request to each device that is due.
    fn ask(&mut self, now: Duration) {
        for device in &mut self.devices {
            let id = &device.device.id;
            let was_closed = device.device.status != DeviceStatus::Closed
                && self.manager.closes(id) != device.closes;
            let is_due = now >= device.ask_at || device.asked < self.checks || was_closed;
            if device.is_asking || !is_due {
                continue;
            }
            device.is_asking = true;
            device.asked = self.checks;
            let (manager, id, closes) = (Arc::clone(&self.manager), id.clone(), device.closes);
            let request = async move { manager.check(&id, closes).await };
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
            Some((closes, storages)) => {
                device.closes = closes;
                if self.manager.closes(&device.device.id) != closes {
                    // Closed while it was answering, so this is out of date.
                    device.ask_at = now;
                    return;
                }
                if storages == Err(Error::Disconnected) {
                    device.is_lost = true;
                    self.look_at = now;
                }
                if device.is_lost && device.is_open() {
                    // Nothing is reported until it is known whether it is still there.
                    device.ask_at = now + LOOK;
                    device.checks = device.asked;
                    return;
                }
                storages.into()
            }
        };
        device.checks = device.asked;
        let is_settling =
            device.device.status == DeviceStatus::Connecting && now < device.since + SETTLE;
        let is_failure = matches!(
            status,
            DeviceStatus::InUse | DeviceStatus::Unavailable { .. }
        );
        if !(is_settling && is_failure) {
            device.device.status = status;
        }
        device.ask_at = now
            + match device.device.status {
                // Asking a closed device only finds out whether the app opened it.
                DeviceStatus::Connecting | DeviceStatus::Closed => LOOK,
                DeviceStatus::Ready { .. } => REFRESH,
                _ => RETRY,
            };
    }

    /// The current state, or `None` before the first look.
    fn snapshot(&self) -> Option<DeviceSnapshot> {
        self.has_looked.then(|| DeviceSnapshot {
            devices: self
                .devices
                .iter()
                .map(|watched| WatchedDevice {
                    device: watched.device.clone(),
                    connections: watched.connections,
                    checks: watched.checks,
                })
                .collect(),
            error: self.error.clone(),
        })
    }
}

fn connect(connections: &mut HashMap<DeviceId, u64>, id: &DeviceId) -> u64 {
    let count = connections.entry(id.clone()).or_default();
    *count += 1;
    *count
}

#[cfg(test)]
mod tests {
    use futures_executor::block_on;
    use futures_util::FutureExt;

    use super::*;
    use crate::DevicePath;
    use crate::fake::{FakePhone, STORAGE};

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
                watcher: Watcher::new(Arc::clone(&manager)),
                manager,
                checks: 0,
            }
        }

        fn at(&mut self, seconds: u64) -> Vec<WatchedDevice> {
            let mut context = Context::from_waker(Waker::noop());
            let now = Duration::from_secs(seconds);
            let next = self.watcher.step(now, self.checks, &mut context);
            assert!(next > now, "it would never rest");
            self.watcher.snapshot().unwrap().devices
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
        phone.state().unplugged = true;
        let mut test = Test::new(&[&phone]);
        assert_eq!(test.at(0), []);

        phone.state().unplugged = false;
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

        phone.state().unplugged = true;
        assert_eq!(test.at(1), []);
        assert_eq!(phone.state().connected, 0);
        phone.state().unplugged = false;
        let device = test.at(2).remove(0);
        assert_eq!((device.device.id, device.connections), (id.clone(), 2));
        assert!(is_ready(&device.device.status));

        let new = block_on(test.manager.open(&id)).unwrap();
        assert!(!Arc::ptr_eq(&old, &new));
        assert_eq!(block_on(old.storages()), Err(Error::Disconnected));
    }

    #[test]
    fn a_connection_that_broke_between_two_looks_is_restored() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(0);
        phone.state().broken = true;
        let device = test.at(5).remove(0);
        assert!(is_ready(&device.device.status));
        assert_eq!((device.connections, phone.state().connects), (2, 2));
    }

    #[test]
    fn unplugging_is_not_reported_as_connecting_again() {
        let phone = FakePhone::default();
        let mut test = Test::new(&[&phone]);
        test.at(4);
        // The next regular look is at 6 seconds, after the request at 5.
        test.watcher.look_at = Duration::from_secs(6);
        test.watcher.devices[0].ask_at = Duration::from_secs(5);
        phone.state().unplugged = true;
        assert_eq!(test.at(5), []);
        phone.state().unplugged = false;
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

        hung.state().unplugged = true;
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

        phone.state().unplugged = true;
        test.at(3);
        phone.state().unplugged = false;
        assert!(is_ready(&test.status_at(4)));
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
        phone.state().broken = true;
        assert!(is_ready(&test.status_at(7)));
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
        first.state().unplugged = true;
        second.state().unplugged = false;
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
        test.watcher.update(now, Err(error.clone()));
        let snapshot = test.watcher.snapshot().unwrap();
        assert_eq!((snapshot.devices, snapshot.error), (devices, Some(error)));
    }

    #[test]
    fn stopping_finishes_the_running_request_and_then_ends() {
        let phone = FakePhone::default();
        phone.state().stuck = true;
        let transport = Box::new(vec![phone.clone()]);
        let manager = Arc::new(DeviceManager::with_transport(transport));
        let watch = manager.watch().unwrap();
        let first = block_on(watch.next()).unwrap();
        assert_eq!(first.devices[0].device.status, DeviceStatus::Connecting);

        watch.stop();
        assert_eq!(watch.next().now_or_never(), None);
        phone.state().stuck = false;
        assert_eq!(block_on(watch.next()), None);
        assert_eq!(block_on(watch.next()), None);
        assert_eq!(phone.state().answers, 1);
        assert_eq!(Arc::strong_count(&manager), 1);
    }
}
