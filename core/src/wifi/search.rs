// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The phone finds the Macs that it knows, and connects again after an interruption.
//!
//! Anybody can announce anything in a network, so an address is only a hint. The phone asks at
//! each who is there, and the Mac has to prove its key before the phone shows its own.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, TcpStream, UdpSocket};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{
    Devices, Fingerprint, KeyError, Link, LinkError, PrivateKey, Sender, connect, look,
};
use ferry_messages::Farewell;

use super::phone::{PhoneServer, ServeEnd};

/// More addresses aren't remembered, whoever announces them.
const MAX_PLACES: usize = 16;
/// So many are asked at the same time. Where a Mac was before doesn't have to wait for others.
const MAX_CHECKS: usize = 6;
/// Under so many names an address is known at most.
const MAX_NAMES: usize = 8;
/// For so many addresses it is remembered when they were asked, also if they are forgotten.
const MAX_LOOKS: usize = 64;
/// So many times an address is asked quickly.
const QUICK_LOOKS: usize = 5;

/// What the search tells the app. Called from any thread, but only one call at a time. Return
/// quickly, and don't call the search from here.
pub trait SearchApp: Send + Sync + 'static {
    /// Whether a known Mac can be reached, for the list of Macs.
    fn nearby(&self, mac: Fingerprint, is_nearby: bool);

    /// The state of a connection that the person has asked for.
    fn show(&self, mac: Fingerprint, state: &MacState);

    /// Where a Mac was. Store it for [`MacSearch::try_address`], but not in a backup.
    fn remember(&self, mac: Fingerprint, address: SocketAddrV4);
}

/// The state of a connection that the person has asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacState {
    /// It is searched for, or the connection is being made. This goes on until the person ends it.
    Looking {
        /// There was a connection, and it was lost.
        again: bool,
        /// What is probably wrong, after a few seconds.
        trouble: Option<Trouble>,
    },
    /// The Mac can ask for files.
    Connected,
    /// It is over. Only the person can start it again.
    Ended(Ending),
}

/// What is probably wrong. A cable always helps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// The phone is in no network.
    NoNetwork,
    /// The Mac is announced here, but can't be reached: this network keeps devices apart, or a
    /// firewall is in the way.
    Blocked,
    /// There is a device where the Mac was, but the app isn't open on it.
    NotOpen,
    /// There is no sign of the Mac. It can be asleep or somewhere else, and networks that keep
    /// devices apart look like this too.
    NotFound,
}

/// Why the search or the connection is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// On the phone, by the person.
    Here,
    /// On the Mac, by the person.
    OnTheMac,
    /// The Mac doesn't know this phone any more. It has to be paired again.
    Removed,
    /// The app on the phone is too old for the one on the Mac.
    UpdatePhone,
    /// The app on the Mac is too old for this one.
    UpdateMac,
    /// The key of the phone can't be used.
    Key(KeyError),
}

#[derive(Debug, Clone, Copy)]
struct Times {
    /// Until an address has to answer.
    connect: Duration,
    /// Until it has to prove who it is.
    handshake: Duration,
    /// Until addresses that didn't help are tried again. It doubles each time, up to the second.
    pause: [Duration; 2],
    /// At least this between two questions at the same address, and after a few of them within
    /// `memory` the second one. The Mac refuses a phone after 20 failures in a minute, and counts
    /// each question as one.
    gap: [Duration; 2],
    memory: Duration,
    /// Until the phone asks again whether a Mac is still there.
    again: Duration,
    /// Until the person is told what is probably wrong.
    trouble: Duration,
    /// A connection that lasted so long was a good one.
    good: Duration,
    /// Only tests look on the same device.
    is_test: bool,
}

impl Default for Times {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(4),
            handshake: Duration::from_secs(5),
            pause: [Duration::from_secs(1), Duration::from_secs(15)],
            gap: [Duration::from_secs(1), Duration::from_secs(12)],
            memory: Duration::from_mins(1),
            again: Duration::from_secs(30),
            trouble: Duration::from_secs(8),
            good: Duration::from_secs(10),
            is_test: false,
        }
    }
}

/// Whether an address can be in the same network as this phone. The phone never connects to others,
/// also not if a code or a person says so.
#[must_use]
pub fn is_near(address: SocketAddrV4) -> bool {
    let ip = *address.ip();
    let is_nobody = ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast();
    if address.port() == 0 || is_nobody || ip.is_loopback() {
        return false;
    }
    let own = own_address(address);
    if own == Some(ip) {
        return false;
    }
    // Some universities and companies give public addresses to everybody in their Wi-Fi.
    ip.is_private()
        || ip.is_link_local()
        || own.is_some_and(|own| own.octets()[..2] == ip.octets()[..2])
}

/// Looks for known Macs while the app needs it, and keeps the connections that the person asked
/// for. Cuts them without a word when it is dropped, so call
/// [`disconnect_all`](Self::disconnect_all) before.
pub struct MacSearch(Arc<Inside>);

struct Inside {
    server: Arc<PhoneServer>,
    key: Arc<dyn PrivateKey>,
    macs: Devices,
    app: Screen,
    times: Times,
    state: Mutex<State>,
    news: Condvar,
    /// Which Macs the app was told are nearby. Held while the app is told something, and taken
    /// before `state`.
    showing: Mutex<HashSet<Fingerprint>>,
}

/// The app, whose mistakes don't end the search.
struct Screen(Arc<dyn SearchApp>);

impl Screen {
    fn tell(&self, tell: impl FnOnce(&dyn SearchApp)) {
        let _ = catch_unwind(AssertUnwindSafe(|| tell(&*self.0)));
    }

    fn nearby(&self, mac: Fingerprint, is_nearby: bool) {
        self.tell(|app| app.nearby(mac, is_nearby));
    }

    fn show(&self, mac: Fingerprint, state: &MacState) {
        self.tell(|app| app.show(mac, state));
    }

    fn remember(&self, mac: Fingerprint, address: SocketAddrV4) {
        self.tell(|app| app.remember(mac, address));
    }
}

#[derive(Default)]
struct State {
    places: Vec<Place>,
    looks: Looks,
    checks: usize,
    /// The connections that the person has asked for.
    wanted: HashMap<Fingerprint, Wish>,
    count: u64,
    /// Goes up with everything that the clock has to look at.
    changes: u64,
    has_ended: bool,
}

/// A connection that the person has asked for.
struct Wish {
    /// Every wish has another one.
    number: u64,
    /// When this search began.
    since: Instant,
    /// There was a connection, and it was lost.
    again: bool,
    /// What the app was told is probably wrong.
    told: Option<Trouble>,
    /// While there is a connection.
    link: Option<Sender>,
}

/// An address at which a Mac could be.
#[expect(clippy::struct_excessive_bools, reason = "independent of each other")]
struct Place {
    number: u64,
    address: SocketAddrV4,
    /// Under which it is announced now. Anybody can announce it too, so there can be several.
    names: HashSet<String>,
    /// There were too many names to know which of them are left. So it stays until the network
    /// changes.
    has_many_names: bool,
    /// Which Mac was here the last time.
    was: Option<Fingerprint>,
    /// That Mac is worth trying here also without an announcement.
    is_old: bool,
    is_checked: bool,
    /// The network has changed since the check began, so its answer doesn't count.
    is_outdated: bool,
    /// When to ask next who is there.
    due: Option<Instant>,
    seen: Seen,
}

impl Place {
    fn is_announced(&self) -> bool {
        self.has_many_names || !self.names.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Nothing,
    Mac(Fingerprint),
    Somebody,
    /// It says that nobody listens there.
    Closed,
    NoAnswer,
    NoNetwork,
}

/// When which address was asked, so that nobody can make the phone ask all the time.
#[derive(Default)]
struct Looks(HashMap<SocketAddrV4, Vec<Instant>>);

impl Looks {
    /// From when an address may be asked. Nothing if there is no reason to wait. If too many were
    /// asked a moment ago, new ones have to wait too, except where a Mac was.
    fn next(&self, place: &Place, now: Instant, times: &Times) -> Option<Instant> {
        let Some(looks) = self.0.get(&place.address) else {
            let last = self.0.values().filter_map(|looks| looks.last()).min();
            let is_full = self.0.len() >= MAX_LOOKS && !place.is_old;
            return last.filter(|_| is_full).map(|last| *last + times.memory);
        };
        let is_recent = |look: &&Instant| now.saturating_duration_since(**look) < times.memory;
        let is_often = looks.iter().filter(is_recent).count() >= QUICK_LOOKS;
        Some(*looks.last()? + times.gap[usize::from(is_often)])
    }

    fn add(&mut self, address: SocketAddrV4, now: Instant, times: &Times) {
        if self.0.len() >= MAX_LOOKS {
            let is_recent = |look: &Instant| now.saturating_duration_since(*look) < times.memory;
            self.0
                .retain(|_, looks| looks.last().is_some_and(is_recent));
        }
        let looks = self.0.entry(address).or_default();
        looks.push(now);
        if looks.len() > QUICK_LOOKS {
            looks.remove(0);
        }
    }
}

impl State {
    fn wish(&mut self, mac: &Fingerprint, number: u64) -> Option<&mut Wish> {
        self.wanted
            .get_mut(mac)
            .filter(|wish| wish.number == number)
    }

    fn is_current(&self, mac: &Fingerprint, number: u64) -> bool {
        self.wanted
            .get(mac)
            .is_some_and(|wish| wish.number == number)
    }

    fn is_connected(&self, mac: &Fingerprint) -> bool {
        self.wanted.get(mac).is_some_and(|wish| wish.link.is_some())
    }

    fn number(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    /// Notes an address. If there is no room, the oldest that is needed least goes. An address
    /// that is only announced can't push out one where a Mac is or was.
    fn place(&mut self, address: SocketAddrV4, is_needed: bool) -> Option<&mut Place> {
        if let Some(place) = self.places.iter().position(|p| p.address == address) {
            return self.places.get_mut(place);
        }
        if self.places.len() >= MAX_PLACES {
            let is_mac = |p: &Place| matches!(p.seen, Seen::Mac(_));
            // Somebody can pass connections on to the same Mac from many addresses.
            let is_double = |p: &Place| {
                is_mac(p) && self.places.iter().filter(|one| one.seen == p.seen).count() > 1
            };
            let can_go =
                |p: &Place| is_needed || !p.is_old && !p.is_checked && (!is_mac(p) || is_double(p));
            let places = self.places.iter().enumerate().filter(|(_, p)| can_go(p));
            let least = places.min_by_key(|(_, p)| (p.is_old, is_mac(p), p.is_checked));
            let least = least.map(|(index, _)| index)?;
            self.places.remove(least);
        }
        let number = self.number();
        self.places.push(Place {
            number,
            address,
            names: HashSet::new(),
            has_many_names: false,
            was: None,
            is_old: false,
            is_checked: false,
            is_outdated: false,
            due: Some(Instant::now()),
            seen: Seen::Nothing,
        });
        self.places.last_mut()
    }

    /// Notes where a Mac was the last time. Only one such address is kept for each, because the
    /// port is another one whenever the app on the Mac is opened.
    fn keep(&mut self, mac: Fingerprint, address: SocketAddrV4) -> Option<&mut Place> {
        for place in &mut self.places {
            place.is_old &= place.was != Some(mac) || place.address == address;
        }
        self.forget_useless();
        let place = self.place(address, true)?;
        place.is_old = true;
        place.was = Some(mac);
        Some(place)
    }

    /// When a place can be asked. Never while the Mac there is connected.
    fn ready(&self, place: &Place, now: Instant, times: &Times) -> Option<Instant> {
        let due = place.due?;
        let is_connected = matches!(place.seen, Seen::Mac(mac) if self.is_connected(&mac));
        let has_turn = place.is_old || self.checks < MAX_CHECKS;
        if place.is_checked || is_connected || !has_turn {
            return None;
        }
        Some(due.max(self.looks.next(place, now, times).unwrap_or(due)))
    }

    /// When something has to be done, if nothing happens before.
    fn next(&self, now: Instant, times: &Times) -> Option<Instant> {
        let places = self.places.iter();
        let places = places.filter_map(|place| self.ready(place, now, times));
        let wishes = self.wanted.values();
        let hints = wishes
            .filter(|wish| wish.link.is_none() && wish.told.is_none())
            .map(|wish| wish.since + times.trouble);
        places.chain(hints).min()
    }

    /// What probably keeps the phone from this Mac.
    fn trouble(&self, mac: &Fingerprint) -> Trouble {
        let is_possible = |place: &&Place| match place.seen {
            Seen::Mac(found) => found == *mac,
            _ => place.was.is_none_or(|was| was == *mac),
        };
        // If the Mac was seen, and there is still no connection, it doesn't answer any more.
        let is_silent = |seen: Seen| matches!(seen, Seen::NoAnswer | Seen::Mac(_));
        let mut places = self.places.iter().filter(is_possible);
        if self.places.iter().any(|p| p.seen == Seen::NoNetwork) {
            Trouble::NoNetwork
        } else if places
            .clone()
            .any(|place| place.is_announced() && is_silent(place.seen))
        {
            Trouble::Blocked
        } else if places.any(|place| place.seen == Seen::Closed) {
            Trouble::NotOpen
        } else {
            Trouble::NotFound
        }
    }
}

impl MacSearch {
    /// `server` answers the Macs, and `macs` are those that were paired.
    ///
    /// # Errors
    ///
    /// Returns an error if the system has no thread left.
    pub fn new(
        server: Arc<PhoneServer>,
        key: Arc<dyn PrivateKey>,
        macs: Devices,
        app: Arc<dyn SearchApp>,
    ) -> io::Result<Self> {
        Self::with_times(server, key, macs, app, Times::default())
    }

    fn with_times(
        server: Arc<PhoneServer>,
        key: Arc<dyn PrivateKey>,
        macs: Devices,
        app: Arc<dyn SearchApp>,
        times: Times,
    ) -> io::Result<Self> {
        let inside = Arc::new(Inside {
            server,
            key,
            macs,
            app: Screen(app),
            times,
            state: Mutex::default(),
            news: Condvar::new(),
            showing: Mutex::default(),
        });
        let for_clock = Arc::clone(&inside);
        thread::Builder::new()
            .name("search".into())
            .spawn(move || for_clock.watch())?;
        inside.server.start();
        Ok(Self(inside))
    }

    /// Something in the network is announced as a Mac, under this name.
    pub fn found(&self, name: &str, address: SocketAddrV4) {
        if !self.0.is_near(address) {
            return;
        }
        {
            let mut state = self.0.state();
            for place in &mut state.places {
                // Somebody else can use the name of a Mac. So only an address where none was
                // found loses it.
                let is_open = matches!(place.seen, Seen::Mac(_) | Seen::Nothing);
                if place.address != address && !is_open {
                    place.names.remove(name);
                }
            }
            let Some(place) = state.place(address, false) else {
                return;
            };
            if place.names.len() < MAX_NAMES {
                place.names.insert(name.to_owned());
            } else if !place.names.contains(name) {
                place.has_many_names = true;
            }
            if !matches!(place.seen, Seen::Mac(_)) {
                place.due = Some(Instant::now());
            }
            state.forget_useless();
        }
        self.0.news();
    }

    /// Something isn't announced any more.
    pub fn lost(&self, name: &str) {
        {
            let mut state = self.0.state();
            for place in &mut state.places {
                if place.names.remove(name) && !place.is_announced() {
                    place.seen = Seen::Nothing;
                }
            }
            state.forget_useless();
        }
        self.0.news();
    }

    /// Tries where a Mac was the last time, see [`SearchApp::remember`].
    pub fn try_address(&self, mac: Fingerprint, address: SocketAddrV4) {
        if !self.0.is_near(address) {
            return;
        }
        if let Some(place) = self.0.state().keep(mac, address)
            && !matches!(place.seen, Seen::Mac(_))
        {
            place.due = Some(Instant::now());
        }
        self.0.news();
    }

    /// The phone is in another network, or in none. What was announced doesn't count any more, so
    /// look for announcements again.
    pub fn network_changed(&self) {
        {
            let mut state = self.0.state();
            for place in &mut state.places {
                place.names.clear();
                place.has_many_names = false;
                place.seen = Seen::Nothing;
                place.due = Some(Instant::now());
                place.is_outdated = place.is_checked;
            }
            state.forget_useless();
        }
        self.0.news();
    }

    /// The person wants to connect to a Mac. This goes on until [`disconnect`](Self::disconnect),
    /// or until the Mac ends it.
    ///
    /// # Errors
    ///
    /// Returns an error if the system has no thread left.
    pub fn connect(&self, mac: Fingerprint) -> io::Result<()> {
        let number = {
            let mut state = self.0.state();
            if state.wanted.contains_key(&mac) {
                return Ok(());
            }
            let number = state.number();
            let wish = Wish {
                number,
                since: Instant::now(),
                again: false,
                told: None,
                link: None,
            };
            state.wanted.insert(mac, wish);
            state.all_are_due();
            number
        };
        let mut keeper = Keeper {
            inside: Arc::clone(&self.0),
            mac,
            number,
            pause: self.0.times.pause[0],
        };
        let started = thread::Builder::new()
            .name("connection".into())
            .spawn(move || keeper.run());
        if let Err(error) = started {
            self.0.state().wanted.remove(&mac);
            return Err(error);
        }
        self.0.wake();
        Ok(())
    }

    /// The person doesn't want the connection any more, or the Mac is about to be removed, which
    /// `why` tells the Mac. Takes up to three seconds if the Mac doesn't react.
    pub fn disconnect(&self, mac: &Fingerprint, why: Farewell) {
        self.0.give_up(|one| one == mac);
        self.0.server.stop_one(mac, why);
        self.0.settle();
    }

    /// Ends all connections and the search for them. Can take as long as
    /// [`disconnect`](Self::disconnect).
    pub fn disconnect_all(&self, why: Farewell) {
        self.0.give_up(|_| true);
        self.0.server.end_all(why);
        self.0.settle();
    }
}

impl Drop for MacSearch {
    fn drop(&mut self) {
        let wanted = {
            let mut state = self.0.state();
            state.has_ended = true;
            state.places.clear();
            std::mem::take(&mut state.wanted)
        };
        self.0.wake();
        for link in wanted.into_values().filter_map(|wish| wish.link) {
            link.close();
        }
    }
}

impl State {
    fn all_are_due(&mut self) {
        let now = Instant::now();
        for place in &mut self.places {
            if !matches!(place.seen, Seen::Mac(_)) {
                place.due = Some(now);
            }
        }
    }

    /// Forgets where Macs were that were removed.
    fn forget_removed(&mut self, macs: &Devices) {
        for place in &mut self.places {
            if place.was.is_some_and(|was| !macs.is_known(&was)) {
                place.was = None;
                place.is_old = false;
                place.seen = Seen::Nothing;
                place.due = None;
            }
        }
        self.forget_useless();
    }

    fn forget_useless(&mut self) {
        self.places
            .retain(|place| place.is_announced() || place.is_old);
    }
}

impl Inside {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn showing(&self) -> MutexGuard<'_, HashSet<Fingerprint>> {
        self.showing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether an address can be in the same network. Anybody can announce one, and the phone
    /// must not contact computers in the internet or other apps on the phone because of that.
    fn is_near(&self, address: SocketAddrV4) -> bool {
        if address.ip().is_loopback() {
            return self.times.is_test && address.port() != 0;
        }
        is_near(address)
    }

    /// Something has changed.
    fn news(&self) {
        self.settle();
        self.wake();
    }

    /// Wakes everybody who waits.
    fn wake(&self) {
        self.state().changes += 1;
        self.news.notify_all();
    }

    /// Does everything that has its time, until the search is over. Attempts to connect take
    /// long, so nothing here may wait for them.
    fn watch(self: &Arc<Self>) {
        loop {
            let changes = self.state().changes;
            self.check();
            self.hint();
            let state = self.state();
            if state.has_ended {
                return;
            }
            // It came too late for the above, and nobody was waiting yet.
            if state.changes != changes {
                continue;
            }
            let now = Instant::now();
            match state.next(now, &self.times) {
                Some(next) if next <= now => {}
                Some(next) => drop(self.news.wait_timeout(state, next - now)),
                None => drop(self.news.wait(state)),
            }
        }
    }

    /// Tells the person what is probably wrong, if it is time or has changed.
    fn hint(&self) {
        let _showing = self.showing();
        let hints: Vec<_> = {
            let mut state = self.state();
            let now = Instant::now();
            let is_due =
                |wish: &Wish| wish.link.is_none() && now >= wish.since + self.times.trouble;
            let due = state.wanted.iter().filter(|(_, wish)| is_due(wish));
            let hints = due.filter_map(|(mac, wish)| {
                let has_come = state.places.iter().any(|p| p.seen == Seen::Mac(*mac));
                let trouble = state.trouble(mac);
                // The connection is probably just being made.
                let is_new = wish.told != Some(trouble) && !(wish.told.is_some() && has_come);
                is_new.then_some((*mac, wish.again, trouble))
            });
            let hints: Vec<_> = hints.collect();
            for (mac, _, trouble) in &hints {
                if let Some(wish) = state.wanted.get_mut(mac) {
                    wish.told = Some(*trouble);
                }
            }
            hints
        };
        for (mac, again, trouble) in hints {
            let trouble = Some(trouble);
            self.app.show(mac, &MacState::Looking { again, trouble });
        }
    }

    /// Asks at all addresses that are due who is there, a few at a time.
    fn check(self: &Arc<Self>) {
        loop {
            let (number, address) = {
                let mut state = self.state();
                state.forget_removed(&self.macs);
                let now = Instant::now();
                let is_ready = |place: &Place| {
                    let ready = state.ready(place, now, &self.times);
                    ready.is_some_and(|ready| ready <= now)
                };
                let places = state.places.iter().enumerate();
                let first = places
                    .filter(|(_, place)| is_ready(place))
                    .min_by_key(|(_, place)| !place.is_old);
                let Some(index) = first.map(|(index, _)| index) else {
                    return;
                };
                let place = &mut state.places[index];
                place.due = None;
                place.is_checked = true;
                let next = (place.number, place.address);
                state.looks.add(next.1, now, &self.times);
                state.checks += 1;
                next
            };
            let this = Arc::clone(self);
            let checking = thread::Builder::new()
                .name("who is there".into())
                .spawn(move || {
                    let seen = this.ask(address);
                    this.checked(number, seen);
                });
            if checking.is_err() {
                self.note(number, Seen::NoAnswer);
                return;
            }
        }
    }

    fn checked(self: &Arc<Self>, number: u64, seen: Seen) {
        self.note(number, seen);
        self.news();
    }

    fn note(&self, number: u64, seen: Seen) {
        let mut state = self.state();
        state.checks -= 1;
        if let Some(place) = state.places.iter_mut().find(|p| p.number == number) {
            place.is_checked = false;
            if std::mem::take(&mut place.is_outdated) {
                return;
            }
            place.seen = seen;
            if let Seen::Mac(mac) = seen {
                place.was = Some(mac);
                // It can go without a word.
                place.due.get_or_insert(Instant::now() + self.times.again);
            }
        }
    }

    fn ask(&self, address: SocketAddrV4) -> Seen {
        // The phone can have another address by now.
        if !self.is_near(address) {
            return Seen::NoAnswer;
        }
        let socket = match TcpStream::connect_timeout(&address.into(), self.times.connect) {
            Ok(socket) => socket,
            Err(error) => {
                return match error.kind() {
                    io::ErrorKind::ConnectionRefused => Seen::Closed,
                    io::ErrorKind::NetworkUnreachable | io::ErrorKind::NetworkDown => {
                        Seen::NoNetwork
                    }
                    _ => Seen::NoAnswer,
                };
            }
        };
        match look(socket, &self.macs, self.times.handshake) {
            Ok(mac) => Seen::Mac(mac),
            Err(LinkError::Lost) => Seen::NoAnswer,
            Err(_) => Seen::Somebody,
        }
    }

    /// Tells the app which Macs are nearby, if that has changed.
    fn settle(&self) {
        let mut shown = self.showing();
        let now: HashSet<_> = {
            let state = self.state();
            let macs = state.places.iter().filter_map(|place| match place.seen {
                Seen::Mac(mac) => self.macs.is_known(&mac).then_some(mac),
                _ => None,
            });
            let connected = state.wanted.iter().filter(|(_, wish)| wish.link.is_some());
            macs.chain(connected.map(|(mac, _)| *mac)).collect()
        };
        for gone in shown.difference(&now) {
            self.app.nearby(*gone, false);
        }
        for new in now.difference(&shown) {
            self.app.nearby(*new, true);
        }
        *shown = now;
    }

    fn give_up(&self, is_meant: impl Fn(&Fingerprint) -> bool) {
        let _showing = self.showing();
        let mut ended = Vec::new();
        self.state().wanted.retain(|mac, _| {
            let goes_on = !is_meant(mac);
            if !goes_on {
                ended.push(*mac);
            }
            goes_on
        });
        self.wake();
        for mac in ended {
            self.app.show(mac, &MacState::Ended(Ending::Here));
        }
    }
}

/// The phone's own address on the way to another one. Nothing is sent for this.
fn own_address(to: SocketAddrV4) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(to).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(own) => Some(own),
        IpAddr::V6(_) => None,
    }
}

/// Keeps one connection that the person has asked for. Runs on a thread of its own.
struct Keeper {
    inside: Arc<Inside>,
    mac: Fingerprint,
    number: u64,
    /// Until the addresses are tried again.
    pause: Duration,
}

impl Keeper {
    fn run(&mut self) {
        self.search(false);
        while let Some((place, address)) = self.wait_for_place() {
            let link = match self.connect(address) {
                Ok(link) => link,
                Err(error) => {
                    if let Some(ending) = ending(&error) {
                        return self.end(ending);
                    }
                    self.try_later(place, Seen::NoAnswer);
                    continue;
                }
            };
            let start = Instant::now();
            if !self.arrived(address, &link.sender) {
                link.sender.close();
                return;
            }
            let inside = &self.inside;
            let is_wanted = || inside.state().is_current(&self.mac, self.number);
            match inside.server.serve_if(link, is_wanted) {
                // Both know already.
                ServeEnd::ByPhone | ServeEnd::Lost(LinkError::Removed) => {
                    return self.end(Ending::Here);
                }
                ServeEnd::ByMac(Farewell::Stopped) => return self.end(Ending::OnTheMac),
                ServeEnd::ByMac(Farewell::Removed) => return self.end(Ending::Removed),
                ServeEnd::ByMac(Farewell::Ended) | ServeEnd::Lost(_) => {}
            }
            if start.elapsed() >= self.inside.times.good {
                // The Mac is probably still there, so the first attempt is right now.
                self.pause = self.inside.times.pause[0];
            } else {
                self.try_later(place, Seen::Nothing);
            }
            self.search(true);
        }
    }

    fn connect(&self, address: SocketAddrV4) -> Result<Link, LinkError> {
        let inside = &self.inside;
        let socket = TcpStream::connect_timeout(&address.into(), inside.times.connect)?;
        let key = Arc::clone(&inside.key);
        let link = connect(socket, key, &inside.macs, inside.times.handshake)?;
        if link.device == self.mac {
            Ok(link)
        } else {
            link.sender.close();
            Err(LinkError::NotRecognised)
        }
    }

    /// Waits until the Mac has proved that it is at some address. Returns nothing if the person
    /// doesn't want the connection any more.
    fn wait_for_place(&mut self) -> Option<(u64, SocketAddrV4)> {
        let inside = Arc::clone(&self.inside);
        let mut next = Instant::now() + self.pause;
        let mut state = inside.state();
        loop {
            if !state.is_current(&self.mac, self.number) {
                return None;
            }
            let is_it = |place: &&Place| place.seen == Seen::Mac(self.mac);
            if let Some(place) = state.places.iter().find(is_it) {
                return Some((place.number, place.address));
            }
            let now = Instant::now();
            if now >= next {
                state.all_are_due();
                state.changes += 1;
                inside.news.notify_all();
                self.pause = (self.pause * 2).min(inside.times.pause[1]);
                next = now + self.pause;
            }
            let waited = inside.news.wait_timeout(state, next - now);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// The address didn't help. It is asked again after the pause.
    fn try_later(&self, number: u64, seen: Seen) {
        {
            let mut state = self.inside.state();
            if let Some(place) = state.places.iter_mut().find(|p| p.number == number) {
                place.seen = seen;
            }
        }
        self.inside.settle();
    }

    /// The search begins, or begins again.
    fn search(&self, again: bool) {
        let inside = &self.inside;
        {
            let _showing = inside.showing();
            {
                let mut state = inside.state();
                let Some(wish) = state.wish(&self.mac, self.number) else {
                    return;
                };
                wish.since = Instant::now();
                wish.again = again;
                wish.told = None;
                wish.link = None;
            }
            let trouble = None;
            let looking = MacState::Looking { again, trouble };
            inside.app.show(self.mac, &looking);
        }
        inside.news();
    }

    /// There is a connection. Returns whether it is still wanted. Otherwise the app has got the
    /// end already, and nothing may come after that.
    fn arrived(&self, address: SocketAddrV4, link: &Sender) -> bool {
        let inside = &self.inside;
        {
            let _showing = inside.showing();
            {
                let mut state = inside.state();
                let Some(wish) = state.wish(&self.mac, self.number) else {
                    return false;
                };
                wish.link = Some(link.clone());
                state.keep(self.mac, address);
            }
            inside.app.remember(self.mac, address);
            inside.app.show(self.mac, &MacState::Connected);
        }
        inside.settle();
        true
    }

    fn end(&self, ending: Ending) {
        let inside = &self.inside;
        {
            let _showing = inside.showing();
            {
                let mut state = inside.state();
                if !state.is_current(&self.mac, self.number) {
                    return;
                }
                state.wanted.remove(&self.mac);
            }
            inside.app.show(self.mac, &MacState::Ended(ending));
        }
        inside.settle();
    }
}

/// Errors after which trying again would be of no use.
fn ending(error: &LinkError) -> Option<Ending> {
    match error {
        LinkError::Refused => Some(Ending::Removed),
        LinkError::Removed => Some(Ending::Here),
        LinkError::UpdateThis => Some(Ending::UpdatePhone),
        LinkError::UpdateOther => Some(Ending::UpdateMac),
        LinkError::Key(error) => Some(Ending::Key(error.clone())),
        LinkError::NotRecognised
        | LinkError::TooMany
        | LinkError::Ended
        | LinkError::Closed
        | LinkError::Replaced
        | LinkError::Lost
        | LinkError::Format(_)
        | LinkError::Encryption(_) => None,
    }
}

// They need the part of the Mac, which the Android app doesn't have.
#[cfg(not(target_os = "android"))]
#[cfg(test)]
mod tests;
