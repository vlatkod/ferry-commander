// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use ferry_link::{Door, Limits, SoftwareKey, Stranger};

use super::*;
use crate::wifi::tests::{Phone, key, links};
use crate::{Announcement, DeviceId, Listener, PairedPhone, Reception, WifiPhones};

const QUICK: Times = Times {
    connect: Duration::from_secs(2),
    handshake: Duration::from_millis(700),
    pause: [Duration::from_millis(50), Duration::from_millis(400)],
    gap: [Duration::from_millis(20), Duration::from_millis(200)],
    memory: Duration::from_secs(1),
    again: Duration::from_mins(10),
    trouble: Duration::from_millis(1_500),
    good: Duration::from_millis(200),
    is_test: true,
};
const TIME: Duration = Duration::from_secs(15);
const LOOKING: MacState = MacState::Looking {
    again: false,
    trouble: None,
};
const AGAIN: MacState = MacState::Looking {
    again: true,
    trouble: None,
};

fn trouble(trouble: Trouble) -> MacState {
    MacState::Looking {
        again: false,
        trouble: Some(trouble),
    }
}

#[derive(Debug, PartialEq)]
enum Told {
    Nearby(Fingerprint, bool),
    State(Fingerprint, MacState),
    Address(Fingerprint, SocketAddrV4),
}

struct App(Mutex<Sender<Told>>);

impl App {
    fn tell(&self, told: Told) {
        // The test can be over already.
        let _ = self.0.lock().unwrap().send(told);
    }
}

impl SearchApp for App {
    fn nearby(&self, mac: Fingerprint, is_nearby: bool) {
        self.tell(Told::Nearby(mac, is_nearby));
    }

    fn show(&self, mac: Fingerprint, state: &MacState) {
        self.tell(Told::State(mac, state.clone()));
    }

    fn remember(&self, mac: Fingerprint, address: SocketAddrV4) {
        self.tell(Told::Address(mac, address));
    }
}

struct Quiet;

impl Reception for Quiet {
    fn announce(&self, _: &[Announcement]) {}
    fn stranger(&self, _: Stranger) {}
}

struct Mac {
    key: Arc<SoftwareKey>,
    devices: Devices,
    phones: WifiPhones,
    listener: Option<Listener>,
}

impl Mac {
    fn new(phone: &Phone) -> Self {
        let fingerprint = phone.key.public_key().fingerprint();
        let mut this = Self {
            key: key(),
            devices: Devices::new([fingerprint]),
            phones: WifiPhones::new([PairedPhone {
                id: DeviceId::paired([7; 16]),
                fingerprint,
                name: None,
            }]),
            listener: None,
        };
        this.open();
        this
    }

    /// Opens the app, or opens it again with another port.
    fn open(&mut self) -> SocketAddrV4 {
        let door = Door::new(self.key.clone(), self.devices.clone(), Limits::default()).unwrap();
        self.listener = None;
        let listener = Listener::start(door, self.phones.clone(), Arc::new(Quiet)).unwrap();
        self.listener = Some(listener);
        self.address()
    }

    fn address(&self) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.listener.as_ref().unwrap().port())
    }

    fn id(&self) -> Fingerprint {
        self.key.public_key().fingerprint()
    }

    fn is_connected(&self) -> bool {
        use crate::transport::Transport;
        let found = futures_executor::block_on(self.phones.discover()).unwrap();
        found[0].absent.is_none()
    }
}

struct Search {
    search: MacSearch,
    told: Receiver<Told>,
}

impl Search {
    fn new(phone: &Phone, macs: &[&Mac]) -> Self {
        Self::with_times(phone, macs, QUICK)
    }

    fn with_times(phone: &Phone, macs: &[&Mac], times: Times) -> Self {
        let (sender, told) = channel();
        let macs = Devices::new(macs.iter().map(|mac| mac.id()));
        let app = Arc::new(App(Mutex::new(sender)));
        let (server, key) = (Arc::clone(&phone.server), phone.key.clone());
        let search = MacSearch::with_times(server, key, macs, app, times).unwrap();
        Self { search, told }
    }

    fn next(&self) -> Told {
        self.told.recv_timeout(TIME).unwrap()
    }

    /// Waits for a state, and returns everything that came before it.
    fn until(&self, mac: &Mac, state: &MacState) -> Vec<Told> {
        let mut before = Vec::new();
        loop {
            match self.next() {
                Told::State(who, found) if who == mac.id() && found == *state => return before,
                other => before.push(other),
            }
        }
    }

    fn says_nothing(&self, time: Duration) {
        let told = self.told.recv_timeout(time);
        assert!(told.is_err(), "{told:?}");
    }
}

fn until(what: impl Fn() -> bool) {
    let start = Instant::now();
    while !what() {
        assert!(start.elapsed() < TIME);
        thread::sleep(Duration::from_millis(5));
    }
}

/// An address where somebody takes the connection and says nothing, or nobody listens.
fn silent() -> (TcpListener, SocketAddrV4) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
}

#[test]
fn only_the_person_starts_a_connection() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    assert_eq!(search.next(), Told::Nearby(mac.id(), true));
    search.says_nothing(Duration::from_millis(500));
    assert!(!mac.is_connected());

    search.search.connect(mac.id()).unwrap();
    // A second tap changes nothing.
    search.search.connect(mac.id()).unwrap();
    assert_eq!(search.next(), Told::State(mac.id(), LOOKING));
    assert_eq!(search.next(), Told::Address(mac.id(), mac.address()));
    assert_eq!(search.next(), Told::State(mac.id(), MacState::Connected));
    until(|| mac.is_connected());

    search.search.disconnect(&mac.id(), Farewell::Stopped);
    let ended = MacState::Ended(Ending::Here);
    assert_eq!(search.next(), Told::State(mac.id(), ended));
    until(|| !mac.is_connected());
    search.says_nothing(Duration::from_millis(500));
    search.search.lost("a");
    assert_eq!(search.next(), Told::Nearby(mac.id(), false));
}

#[test]
fn a_mac_with_a_new_address_is_found_again() {
    let phone = Phone::new();
    let mut mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    let old = mac.address();
    // Without any announcement.
    search.search.try_address(mac.id(), old);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
    until(|| mac.is_connected());
    thread::sleep(QUICK.good);

    // The app on the Mac was closed, and is opened again.
    let new = mac.open();
    assert_ne!(old, new);
    mac.phones.disconnect_all(Farewell::Ended);
    search.until(&mac, &AGAIN);
    search.search.found("b", new);
    let before = search.until(&mac, &MacState::Connected);
    assert!(before.contains(&Told::Address(mac.id(), new)));
    until(|| mac.is_connected());
}

#[test]
fn a_connection_that_was_cut_comes_back() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
    for _ in 0..3 {
        until(|| mac.is_connected());
        // As if the Wi-Fi was gone: nobody says goodbye.
        let fingerprint = phone.key.public_key().fingerprint();
        mac.devices.remove(&fingerprint);
        mac.devices.add(fingerprint);
        search.until(&mac, &AGAIN);
        search.until(&mac, &MacState::Connected);
    }
}

#[test]
fn two_macs_are_told_apart() {
    let phone = Phone::new();
    let (one, two, unknown) = (Mac::new(&phone), Mac::new(&phone), Mac::new(&phone));
    let search = Search::new(&phone, &[&one, &two]);
    // The one that is wanted comes last, and the address says nothing about who is there.
    search.search.connect(two.id()).unwrap();
    search.search.found("a", unknown.address());
    search.search.found("b", one.address());
    search.search.found("c", two.address());
    search.until(&two, &MacState::Connected);
    until(|| two.is_connected());
    assert!(!one.is_connected() && !unknown.is_connected());
    // Both at once are possible too.
    search.search.connect(one.id()).unwrap();
    search.until(&one, &MacState::Connected);
    until(|| one.is_connected() && two.is_connected());
    search.search.disconnect_all(Farewell::Stopped);
    until(|| !one.is_connected() && !two.is_connected());
}

#[test]
fn the_phone_says_what_is_probably_wrong() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    // Nothing at all.
    let search = Search::new(&phone, &[&mac]);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &trouble(Trouble::NotFound));

    // The Mac is on, but its app is closed.
    let search = Search::new(&phone, &[&mac]);
    let (listener, closed) = silent();
    drop(listener);
    search.search.try_address(mac.id(), closed);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &trouble(Trouble::NotOpen));

    // It is asleep: there is no announcement, and nothing answers.
    let search = Search::new(&phone, &[&mac]);
    let (_asleep, address) = silent();
    search.search.try_address(mac.id(), address);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &trouble(Trouble::NotFound));

    // It is announced, but the network keeps the two apart.
    let search = Search::new(&phone, &[&mac]);
    let (_blocked, address) = silent();
    search.search.found("a", address);
    let start = Instant::now();
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &trouble(Trouble::Blocked));
    assert!(start.elapsed() >= QUICK.trouble);

    // The search goes on nevertheless.
    search.search.network_changed();
    search.search.found("a", mac.address());
    search.until(&mac, &MacState::Connected);
}

/// The requirement is ten seconds.
#[test]
fn the_hint_comes_in_time() {
    let times = Times::default();
    assert!(times.trouble < Duration::from_secs(10));
    assert!(times.connect < times.trouble);
}

/// The Mac refuses a phone after so many failures within a minute, and each question is one. A
/// connection that is refused after it is another one.
#[test]
fn an_address_is_not_asked_too_often() {
    let times = Times::default();
    let mut state = State::default();
    let mut place = |port| {
        let place = state.place(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port), true);
        place.unwrap();
        state.places.pop().unwrap()
    };
    let mac = place(1);
    let address = mac.address;
    let start = Instant::now();
    let mut looks = Looks::default();
    let mut asked = Vec::new();
    let mut now = start;
    while now < start + Duration::from_mins(5) {
        looks.add(address, now, &times);
        asked.push(now);
        now = looks.next(&mac, now, &times).unwrap();
    }
    for first in &asked {
        let minute = asked.iter().filter(|look| *look >= first);
        let minute = minute.filter(|look| **look < *first + Duration::from_mins(1));
        let minute = u32::try_from(minute.count()).unwrap();
        assert!(minute * 2 < Limits::default().failures);
    }
    // Asking many others doesn't make it forget this one. They have to wait instead.
    let now = *asked.last().unwrap();
    for port in 2..200 {
        let other = place(port);
        match looks.next(&other, now, &times) {
            None => looks.add(other.address, now, &times),
            Some(next) => assert!(next > now),
        }
    }
    assert_eq!(looks.0.len(), MAX_LOOKS);
    assert!(looks.next(&mac, now, &times).unwrap() > now);
    let mut other = place(300);
    other.is_old = true;
    assert_eq!(looks.next(&other, now, &times), None);
    // It doesn't remember them for ever.
    let later = now + times.memory * 2;
    looks.add(other.address, later, &times);
    assert_eq!(looks.0.len(), 1);
}

#[test]
fn a_phone_that_was_removed_does_not_try_again() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    mac.devices.remove(&phone.key.public_key().fingerprint());
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Ended(Ending::Removed));
    search.says_nothing(Duration::from_millis(500));

    // Also if that happens during a connection.
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
    until(|| mac.is_connected());
    mac.phones.remove(&DeviceId::paired([7; 16]));
    search.until(&mac, &MacState::Ended(Ending::Removed));
}

#[test]
fn whoever_ends_it_on_the_mac_is_not_called_back() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
    until(|| mac.is_connected());
    mac.phones.disconnect_all(Farewell::Stopped);
    search.until(&mac, &MacState::Ended(Ending::OnTheMac));
    search.says_nothing(Duration::from_millis(500));
}

/// Otherwise a phone could stay connected after its person has tapped Stop.
#[test]
fn stopping_wins_at_every_moment() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    assert_eq!(search.next(), Told::Nearby(mac.id(), true));
    for round in 0..60 {
        search.search.connect(mac.id()).unwrap();
        thread::sleep(Duration::from_micros(round * 200));
        search.search.disconnect(&mac.id(), Farewell::Stopped);
        search.until(&mac, &MacState::Ended(Ending::Here));
    }
    search.says_nothing(Duration::from_millis(300));
    until(|| !phone.server.is_connected() && !mac.is_connected());
}

/// The connection is made, and the person taps Stop before the phone begins to answer.
#[test]
fn a_connection_that_was_given_up_is_not_answered() {
    let phone = Phone::new();
    let (mac, of_phone) = links(key(), phone.key.clone());
    let ended = phone.server.serve_if(of_phone, || false);
    assert_eq!(ended, ServeEnd::ByPhone);
    assert!(!phone.server.is_connected());
    drop(mac);
}

/// Another known Mac has got the address of the one that is wanted.
#[test]
fn another_mac_at_the_address_is_not_taken_for_the_wanted_one() {
    let phone = Phone::new();
    let (one, two) = (Mac::new(&phone), Mac::new(&phone));
    let search = Search::new(&phone, &[&one, &two]);
    search.search.found("a", one.address());
    assert_eq!(search.next(), Told::Nearby(one.id(), true));
    search.search.0.state().places[0].seen = Seen::Mac(two.id());
    search.search.connect(two.id()).unwrap();
    let before = search.until(&two, &trouble(Trouble::NotFound));
    assert!(!before.contains(&Told::State(two.id(), MacState::Connected)));
    assert!(!one.is_connected());
}

/// The Mac hangs up right away, for example because something is wrong there.
#[test]
fn a_mac_that_hangs_up_at_once_is_not_called_all_the_time() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    mac.phones.remove(&DeviceId::paired([7; 16]));
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    search.search.connect(mac.id()).unwrap();
    thread::sleep(Duration::from_millis(1_500));
    let told = search.told.try_iter();
    let connected = Told::State(mac.id(), MacState::Connected);
    let times = told.filter(|told| *told == connected).count();
    assert!((1..=7).contains(&times), "{times}");
}

/// Whoever announces a lot can't keep the phone from the Mac, nor lead it anywhere else.
#[test]
fn a_flood_of_announcements_changes_little() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.try_address(mac.id(), mac.address());
    // The Mac doesn't answer at the moment.
    until(|| search.search.0.state().places[0].seen == Seen::Mac(mac.id()));
    search.search.0.state().places[0].seen = Seen::NoAnswer;
    let silent: Vec<_> = (0..40).map(|_| silent()).collect();
    for (number, (_, address)) in silent.iter().enumerate() {
        search.search.found(&number.to_string(), *address);
    }
    assert!(search.search.0.state().places.len() <= MAX_PLACES);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
}

#[test]
fn only_addresses_nearby_are_tried() {
    let phone = Phone::new();
    let search = Search::with_times(&phone, &[], Times::default());
    let is_near = |a, b, c, d, port| {
        let address = SocketAddrV4::new(Ipv4Addr::new(a, b, c, d), port);
        search.search.0.is_near(address)
    };
    assert!(is_near(192, 168, 1, 2, 1) && is_near(10, 1, 2, 3, 1) && is_near(172, 20, 0, 1, 1));
    assert!(is_near(169, 254, 3, 4, 1));
    for (a, b, c, d) in [
        (127, 0, 0, 1),
        (0, 0, 0, 0),
        (255, 255, 255, 255),
        (224, 0, 0, 251),
    ] {
        assert!(!is_near(a, b, c, d, 1), "{a}.{b}.{c}.{d}");
    }
    // For documentation, so no computer has it.
    assert!(!is_near(203, 0, 113, 5, 1));
    let far = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 5), 1);
    search.search.found("a", far);
    search
        .search
        .try_address(key().public_key().fingerprint(), far);
    assert!(search.search.0.state().places.is_empty());
    assert!(!is_near(192, 168, 1, 2, 0));
    // Not to other apps on the phone itself either.
    if let Some(own) = own_address(far) {
        let [a, b, c, d] = own.octets();
        assert!(!is_near(a, b, c, d, 1), "{own}");
    }
}

/// The app on the Mac has another port whenever it is opened.
#[test]
fn a_mac_is_found_after_any_number_of_restarts() {
    let phone = Phone::new();
    let mut mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    for round in 0..MAX_PLACES + 4 {
        let name = round.to_string();
        search.search.found(&name, mac.address());
        search.search.connect(mac.id()).unwrap();
        search.until(&mac, &MacState::Connected);
        until(|| mac.is_connected());
        search.search.disconnect(&mac.id(), Farewell::Stopped);
        search.search.lost(&name);
        mac.open();
        assert!(search.search.0.state().places.len() <= 2);
    }
}

#[test]
fn dropping_the_search_cuts_its_connections() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("a", mac.address());
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
    until(|| mac.is_connected() && phone.server.is_connected());
    let inside = Arc::downgrade(&search.search.0);
    drop(search);
    until(|| !mac.is_connected() && !phone.server.is_connected());
    // No thread goes on either.
    until(|| inside.strong_count() == 0);
}

/// Several addresses of a Mac that hangs: each attempt takes its time, but the hint doesn't.
#[test]
fn the_hint_does_not_wait_for_attempts() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    let silent: Vec<_> = (0..6).map(|_| silent()).collect();
    for (number, (_, address)) in silent.iter().enumerate() {
        search.search.found(&number.to_string(), *address);
    }
    until(|| search.search.0.state().checks == 0);
    for place in &mut search.search.0.state().places {
        place.seen = Seen::Mac(mac.id());
    }
    let start = Instant::now();
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &trouble(Trouble::Blocked));
    let time = start.elapsed();
    assert!(time >= QUICK.trouble, "{time:?}");
    // Six attempts would take more than four seconds.
    assert!(time < QUICK.trouble + Duration::from_secs(1), "{time:?}");
}

/// Somebody announces the address of the Mac too, and takes that back.
#[test]
fn nobody_else_can_take_an_announcement_back() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.found("real", mac.address());
    search.search.found("evil", mac.address());
    search.search.lost("evil");
    assert_eq!(search.next(), Told::Nearby(mac.id(), true));
    // Or announces it under many names first.
    let search = Search::new(&phone, &[&mac]);
    for number in 0..=MAX_NAMES {
        search.search.found(&number.to_string(), mac.address());
    }
    search.search.found("real", mac.address());
    for number in 0..=MAX_NAMES {
        search.search.lost(&number.to_string());
    }
    assert_eq!(search.search.0.state().places.len(), 1);
    // Or uses its name for another address, before or after the Mac was asked.
    let search = Search::new(&phone, &[&mac]);
    let (_silent, early) = silent();
    search.search.found("real", mac.address());
    search.search.found("real", early);
    assert_eq!(search.next(), Told::Nearby(mac.id(), true));
    let (_silent, other) = silent();
    search.search.found("real", other);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
}

/// Announced and taken back again and again, which would make the Mac refuse the phone.
#[test]
fn announcing_again_and_again_does_not_make_the_phone_ask() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let times = Times {
        gap: Times::default().gap,
        memory: Times::default().memory,
        ..QUICK
    };
    let search = Search::with_times(&phone, &[&mac], times);
    let start = Instant::now();
    for _ in 0..50 {
        search.search.found("a", mac.address());
        thread::sleep(Duration::from_millis(20));
        search.search.lost("a");
    }
    let looks = search.search.0.state().looks.0[&mac.address()].len();
    // One at the beginning, and then one a second at most. A slow computer takes many seconds.
    let most = 2 + start.elapsed().as_secs();
    assert!((1..=most).contains(&(looks as u64)), "{looks} of {most}");
    search.search.found("a", mac.address());
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
}

/// The places are full before the phone gets to know where the Mac was.
#[test]
fn where_the_mac_was_comes_before_what_others_announce() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let times = Times {
        handshake: Duration::from_secs(5),
        ..QUICK
    };
    let search = Search::with_times(&phone, &[&mac], times);
    let silent: Vec<_> = (0..MAX_PLACES).map(|_| silent()).collect();
    for (number, (_, address)) in silent.iter().enumerate() {
        search.search.found(&number.to_string(), *address);
    }
    until(|| search.search.0.state().checks == MAX_CHECKS);
    let start = Instant::now();
    search.search.try_address(mac.id(), mac.address());
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
    // None of the others has given up yet.
    assert!(start.elapsed() < Duration::from_secs(3));
    assert!(search.search.0.state().places.len() <= MAX_PLACES);

    // Also if each of them passes the connection on to the Mac.
    let search = Search::new(&phone, &[&mac]);
    for (number, (_, address)) in silent.iter().enumerate() {
        search.search.found(&number.to_string(), *address);
        for place in &mut search.search.0.state().places {
            place.seen = Seen::Mac(mac.id());
        }
    }
    search.search.try_address(mac.id(), mac.address());
    let state = search.search.0.state();
    assert!(state.places.iter().any(|p| p.address == mac.address()));
}

#[test]
fn a_mac_that_goes_without_a_word_is_not_nearby_any_more() {
    let phone = Phone::new();
    let mut mac = Mac::new(&phone);
    let times = Times {
        again: Duration::from_millis(300),
        ..QUICK
    };
    let search = Search::with_times(&phone, &[&mac], times);
    search.search.found("a", mac.address());
    assert_eq!(search.next(), Told::Nearby(mac.id(), true));
    mac.listener = None;
    assert_eq!(search.next(), Told::Nearby(mac.id(), false));
    // While it is connected, it isn't asked.
    let address = mac.open();
    search.search.found("b", address);
    assert_eq!(search.next(), Told::Nearby(mac.id(), true));
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &MacState::Connected);
    let before = search.search.0.state().looks.0[&address].len();
    thread::sleep(times.again * 3);
    assert_eq!(search.search.0.state().looks.0[&address].len(), before);
}

/// What is wrong with one Mac says nothing about another.
#[test]
fn the_hint_is_about_the_wanted_mac() {
    let phone = Phone::new();
    let (one, two) = (Mac::new(&phone), Mac::new(&phone));
    let search = Search::new(&phone, &[&one, &two]);
    let (listener, closed) = silent();
    drop(listener);
    search.search.try_address(one.id(), closed);
    search.search.connect(two.id()).unwrap();
    search.until(&two, &trouble(Trouble::NotFound));
    search.search.connect(one.id()).unwrap();
    search.until(&one, &trouble(Trouble::NotOpen));
}

#[test]
fn a_full_list_makes_room_only_for_what_counts() {
    let address = |port| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let full = |change: &dyn Fn(u16, &mut Place)| {
        let mut state = State::default();
        for port in 1..=16 {
            change(port, state.place(address(port), false).unwrap());
        }
        assert_eq!(state.places.len(), MAX_PLACES);
        state
    };
    let first = |state: &State| state.places[0].address.port();
    let mac = || key().public_key().fingerprint();

    // Nothing is known about them, so the oldest goes.
    let mut state = full(&|_, _| {});
    assert!(state.place(address(20), false).is_some());
    assert_eq!(first(&state), 2);
    // Different Macs, or places that are just being asked, only go for one that is needed.
    for change in [
        &(|_, place: &mut Place| place.seen = Seen::Mac(mac())) as &dyn Fn(u16, &mut Place),
        &|_, place| place.is_checked = true,
        &|_, place| place.is_old = true,
    ] {
        let mut state = full(change);
        assert!(state.place(address(20), false).is_none());
        assert_eq!(first(&state), 1);
        assert!(state.place(address(20), true).is_some());
        assert_eq!((first(&state), state.places.len()), (2, MAX_PLACES));
    }
    // One Mac at many addresses makes room.
    let same = mac();
    let mut state = full(&|_, place| place.seen = Seen::Mac(same));
    assert!(state.place(address(20), false).is_some());
    // Where a Mac was goes last.
    let mut state = full(&|port, place| place.is_old = port < 16);
    assert!(state.place(address(20), true).is_some());
    assert_eq!(first(&state), 1);
}

#[test]
fn an_answer_from_the_old_network_does_not_count() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    let (_silent, address) = silent();
    search.search.try_address(mac.id(), address);
    let inside = &search.search.0;
    until(|| inside.state().places[0].is_checked);
    search.search.network_changed();
    let number = inside.state().places[0].number;
    // As if the Mac had answered right before.
    inside.checked(number, Seen::Mac(mac.id()));
    search.says_nothing(Duration::from_millis(100));
    // The other check still ends.
    inside.state().checks += 1;
}

/// Otherwise another hint would flash up right before the connection.
#[test]
fn a_hint_does_not_change_when_the_mac_has_come() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let search = Search::new(&phone, &[&mac]);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &trouble(Trouble::NotFound));
    search.search.found("a", mac.address());
    let before = search.until(&mac, &MacState::Connected);
    let is_state = |told: &&Told| matches!(told, Told::State(..));
    assert_eq!(before.iter().find(is_state), None);
}

/// Whatever goes wrong in the app, the search goes on.
#[test]
fn a_mistake_in_the_app_does_not_end_the_search() {
    struct Broken(AtomicBool);
    impl SearchApp for Broken {
        fn nearby(&self, _: Fingerprint, _: bool) {
            panic!("a test");
        }
        fn show(&self, _: Fingerprint, state: &MacState) {
            self.0
                .fetch_or(*state == MacState::Connected, Ordering::SeqCst);
            panic!("a test");
        }
        fn remember(&self, _: Fingerprint, _: SocketAddrV4) {
            panic!("a test");
        }
    }
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let app = Arc::new(Broken(AtomicBool::new(false)));
    let server = Arc::clone(&phone.server);
    let macs = Devices::new([mac.id()]);
    let search =
        MacSearch::with_times(server, phone.key.clone(), macs, app.clone(), QUICK).unwrap();
    search.connect(mac.id()).unwrap();
    // The hint comes from the clock.
    thread::sleep(QUICK.trouble + Duration::from_millis(300));
    search.found("a", mac.address());
    until(|| mac.is_connected() && app.0.load(Ordering::SeqCst));
}

#[test]
fn a_mac_that_was_removed_is_not_asked_any_more() {
    let phone = Phone::new();
    let mac = Mac::new(&phone);
    let times = Times {
        again: Duration::from_millis(100),
        ..QUICK
    };
    let search = Search::with_times(&phone, &[&mac], times);
    search.search.try_address(mac.id(), mac.address());
    assert_eq!(search.next(), Told::Nearby(mac.id(), true));
    search.search.0.macs.remove(&mac.id());
    until(|| search.search.0.state().places.is_empty());
    search.search.network_changed();
    assert_eq!(search.next(), Told::Nearby(mac.id(), false));
}
