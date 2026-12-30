// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::net::TcpListener;
use std::sync::mpsc::{Receiver, Sender, channel};

use ferry_link::{Door, Limits, SoftwareKey, Stranger};

use super::*;
use crate::wifi::tests::{Phone, key, links};
use crate::{Announcement, DeviceId, Listener, PairedPhone, Reception, WifiPhones};

const QUICK: Times = Times {
    connect: Duration::from_secs(2),
    handshake: Duration::from_millis(700),
    pause: [Duration::from_millis(50), Duration::from_millis(400)],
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
        let search = MacSearch::with_times(server, key, macs, app, times);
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
    search.search.try_address(old);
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
    search.search.try_address(closed);
    search.search.connect(mac.id()).unwrap();
    search.until(&mac, &trouble(Trouble::NotOpen));

    // It is asleep: there is no announcement, and nothing answers.
    let search = Search::new(&phone, &[&mac]);
    let (_asleep, address) = silent();
    search.search.try_address(address);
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
    // The Mac refuses an address after so many failures within a minute.
    let (mut attempts, mut pause, mut time) = (1, times.pause[0], Duration::ZERO);
    while time < Duration::from_mins(1) {
        attempts += 1;
        time += pause;
        pause = (pause * 2).min(times.pause[1]);
    }
    assert!(attempts * 2 < Limits::default().failures);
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
    search.search.try_address(mac.address());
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
    search.search.try_address(far);
    assert!(search.search.0.state().places.is_empty());
    assert!(!is_near(192, 168, 1, 2, 0));
}
