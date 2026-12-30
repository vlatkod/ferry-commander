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
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{Devices, Fingerprint, KeyError, Link, LinkError, PrivateKey, connect, look};
use ferry_messages::Farewell;

use super::phone::{PhoneServer, ServeEnd};

/// More addresses aren't remembered, whoever announces them.
const MAX_PLACES: usize = 16;
/// So many are asked at the same time.
const MAX_CHECKS: usize = 6;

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
    /// The Mac refuses an address after 20 failures in a minute.
    pause: [Duration; 2],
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
            trouble: Duration::from_secs(8),
            good: Duration::from_secs(10),
            is_test: false,
        }
    }
}

/// Looks for known Macs while the app needs it, and keeps the connections that the person asked
/// for. Ends them without a word when it is dropped, so call
/// [`disconnect_all`](Self::disconnect_all) before.
pub struct MacSearch(Arc<Inside>);

struct Inside {
    server: Arc<PhoneServer>,
    key: Arc<dyn PrivateKey>,
    macs: Devices,
    app: Arc<dyn SearchApp>,
    times: Times,
    state: Mutex<State>,
    news: Condvar,
    /// Which Macs the app was told are nearby. Held while the app is told something, and taken
    /// before `state`.
    showing: Mutex<HashSet<Fingerprint>>,
}

#[derive(Default)]
struct State {
    places: Vec<Place>,
    checks: usize,
    /// The connections that the person has asked for, each with a number of its own.
    wanted: HashMap<Fingerprint, u64>,
    count: u64,
}

/// An address at which a Mac could be.
struct Place {
    number: u64,
    address: SocketAddrV4,
    /// Under which it is announced now, if it is.
    name: Option<String>,
    /// A Mac was here before, so it is worth trying without an announcement.
    is_old: bool,
    is_checked: bool,
    is_due: bool,
    since: Option<Instant>,
    seen: Seen,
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

impl State {
    fn is_current(&self, mac: &Fingerprint, number: u64) -> bool {
        self.wanted.get(mac) == Some(&number)
    }

    fn number(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    /// Notes an address. Returns whether there was room for it.
    fn place(&mut self, address: SocketAddrV4) -> Option<&mut Place> {
        if let Some(place) = self.places.iter().position(|p| p.address == address) {
            return self.places.get_mut(place);
        }
        if self.places.len() >= MAX_PLACES {
            // The oldest that nobody needs.
            let is_useless =
                |p: &Place| !p.is_checked && !p.is_old && !matches!(p.seen, Seen::Mac(_));
            let useless = self.places.iter().position(is_useless)?;
            self.places.remove(useless);
        }
        let number = self.number();
        self.places.push(Place {
            number,
            address,
            name: None,
            is_old: false,
            is_checked: false,
            is_due: true,
            since: None,
            seen: Seen::Nothing,
        });
        self.places.last_mut()
    }

    fn trouble(&self) -> Trouble {
        let has = |seen: Seen| self.places.iter().any(|place| place.seen == seen);
        let is_blocked = |place: &Place| place.name.is_some() && place.seen == Seen::NoAnswer;
        if has(Seen::NoNetwork) {
            Trouble::NoNetwork
        } else if self.places.iter().any(is_blocked) {
            Trouble::Blocked
        } else if has(Seen::Closed) {
            Trouble::NotOpen
        } else {
            Trouble::NotFound
        }
    }
}

impl MacSearch {
    /// `server` answers the Macs, and `macs` are those that were paired.
    #[must_use]
    pub fn new(
        server: Arc<PhoneServer>,
        key: Arc<dyn PrivateKey>,
        macs: Devices,
        app: Arc<dyn SearchApp>,
    ) -> Self {
        Self::with_times(server, key, macs, app, Times::default())
    }

    fn with_times(
        server: Arc<PhoneServer>,
        key: Arc<dyn PrivateKey>,
        macs: Devices,
        app: Arc<dyn SearchApp>,
        times: Times,
    ) -> Self {
        server.start();
        Self(Arc::new(Inside {
            server,
            key,
            macs,
            app,
            times,
            state: Mutex::default(),
            news: Condvar::new(),
            showing: Mutex::default(),
        }))
    }

    /// Something in the network is announced as a Mac, under this name.
    pub fn found(&self, name: &str, address: SocketAddrV4) {
        if !self.0.is_near(address) {
            return;
        }
        {
            let mut state = self.0.state();
            for place in &mut state.places {
                if place.address != address && place.name.as_deref() == Some(name) {
                    place.name = None;
                }
            }
            let Some(place) = state.place(address) else {
                return;
            };
            place.name = Some(name.to_owned());
            // Android reports the same thing several times.
            let is_recent = |since: Instant| since.elapsed() < Duration::from_secs(2);
            let is_known = matches!(place.seen, Seen::Mac(_));
            place.is_due |= !is_known && !place.since.is_some_and(is_recent);
            state.forget_useless();
        }
        self.0.check();
        self.0.settle();
    }

    /// Something isn't announced any more.
    pub fn lost(&self, name: &str) {
        {
            let mut state = self.0.state();
            for place in &mut state.places {
                if place.name.as_deref() == Some(name) {
                    place.name = None;
                    place.seen = Seen::Nothing;
                }
            }
            state.forget_useless();
        }
        self.0.settle();
    }

    /// Tries where a Mac was the last time, see [`SearchApp::remember`].
    pub fn try_address(&self, address: SocketAddrV4) {
        if !self.0.is_near(address) {
            return;
        }
        if let Some(place) = self.0.state().place(address) {
            place.is_old = true;
            place.is_due |= !matches!(place.seen, Seen::Mac(_));
        }
        self.0.check();
    }

    /// The phone is in another network, or in none. What was announced doesn't count any more, so
    /// look for announcements again.
    pub fn network_changed(&self) {
        {
            let mut state = self.0.state();
            for place in &mut state.places {
                place.name = None;
                place.seen = Seen::Nothing;
                place.is_due = true;
                // The answer to a check that is still going on is from the old network.
                place.since = None;
            }
            state.forget_useless();
        }
        self.0.check();
        self.0.settle();
        self.0.news.notify_all();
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
            state.wanted.insert(mac, number);
            state.all_are_due();
            number
        };
        let mut keeper = Keeper {
            inside: Arc::clone(&self.0),
            mac,
            number,
            pause: self.0.times.pause[0],
            since: Instant::now(),
            again: false,
        };
        let started = thread::Builder::new()
            .name("connection".into())
            .spawn(move || keeper.run());
        if let Err(error) = started {
            self.0.state().wanted.remove(&mac);
            return Err(error);
        }
        self.0.check();
        Ok(())
    }

    /// The person doesn't want the connection any more, or the Mac is about to be removed, which
    /// `why` tells the Mac. Takes up to three seconds if the Mac doesn't react.
    pub fn disconnect(&self, mac: &Fingerprint, why: Farewell) {
        self.0.give_up(|one| one == mac);
        self.0.server.stop_one(mac, why);
    }

    /// Ends all connections and the search for them. Can take as long as
    /// [`disconnect`](Self::disconnect).
    pub fn disconnect_all(&self, why: Farewell) {
        self.0.give_up(|_| true);
        self.0.server.end_all(why);
    }
}

impl Drop for MacSearch {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.wanted.clear();
        state.places.clear();
        drop(state);
        self.0.news.notify_all();
    }
}

impl State {
    fn all_are_due(&mut self) {
        for place in &mut self.places {
            place.is_due |= !matches!(place.seen, Seen::Mac(_));
        }
    }

    fn forget_useless(&mut self) {
        self.places
            .retain(|place| place.name.is_some() || place.is_old);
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
        let ip = *address.ip();
        if address.port() == 0 || ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
            return false;
        }
        if ip.is_loopback() {
            return self.times.is_test;
        }
        // Some universities and companies give public addresses to everybody in their Wi-Fi.
        ip.is_private()
            || ip.is_link_local()
            || own_address(address).is_some_and(|own| own.octets()[..2] == ip.octets()[..2])
    }

    /// Asks at all addresses that are due who is there, a few at a time.
    fn check(self: &Arc<Self>) {
        loop {
            let (number, address) = {
                let mut state = self.state();
                if state.checks >= MAX_CHECKS {
                    return;
                }
                let is_due = |place: &&mut Place| place.is_due && !place.is_checked;
                let Some(place) = state.places.iter_mut().find(is_due) else {
                    return;
                };
                place.is_due = false;
                place.is_checked = true;
                place.since = Some(Instant::now());
                let next = (place.number, place.address);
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
        self.settle();
        self.news.notify_all();
        self.check();
    }

    fn note(&self, number: u64, seen: Seen) {
        let mut state = self.state();
        state.checks -= 1;
        if let Some(place) = state.places.iter_mut().find(|p| p.number == number) {
            place.is_checked = false;
            // Otherwise the network has changed meanwhile.
            if place.since.is_some() {
                place.seen = seen;
            }
        }
    }

    fn ask(&self, address: SocketAddrV4) -> Seen {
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
                Seen::Mac(mac) => Some(mac),
                _ => None,
            });
            macs.collect()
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
        self.news.notify_all();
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
    /// When this search began.
    since: Instant,
    again: bool,
}

impl Keeper {
    fn run(&mut self) {
        self.tell(None);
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
            if !self.show(&MacState::Connected, Some(address)) {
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
            self.again = true;
            self.since = Instant::now();
            if start.elapsed() >= self.inside.times.good {
                // The Mac is probably still there, so the first attempt is right now.
                self.pause = self.inside.times.pause[0];
            } else {
                self.try_later(place, Seen::Nothing);
            }
            self.tell(None);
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
        let mut told = None;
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
                drop(state);
                inside.check();
                self.pause = (self.pause * 2).min(inside.times.pause[1]);
                next = now + self.pause;
                state = inside.state();
                continue;
            }
            let tells = self.since + inside.times.trouble;
            let trouble = (now >= tells).then(|| state.trouble());
            if trouble != told {
                told = trouble;
                drop(state);
                self.tell(trouble);
                state = inside.state();
                continue;
            }
            let until = if trouble.is_none() {
                next.min(tells)
            } else {
                next
            };
            let waited = inside.news.wait_timeout(state, until - now);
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

    fn tell(&self, trouble: Option<Trouble>) {
        let again = self.again;
        self.show(&MacState::Looking { again, trouble }, None);
    }

    /// Returns whether the connection is still wanted. Otherwise the app has got the end already,
    /// and nothing may come after that.
    fn show(&self, state: &MacState, address: Option<SocketAddrV4>) -> bool {
        let inside = &self.inside;
        let _showing = inside.showing();
        {
            let mut state = inside.state();
            if !state.is_current(&self.mac, self.number) {
                return false;
            }
            let place = state.places.iter_mut().find(|p| Some(p.address) == address);
            if let Some(place) = place {
                place.is_old = true;
            }
        }
        if let Some(address) = address {
            inside.app.remember(self.mac, address);
        }
        inside.app.show(self.mac, state);
        true
    }

    fn end(&self, ending: Ending) {
        let inside = &self.inside;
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

#[cfg(test)]
mod tests;
