// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::net::{Ipv4Addr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{PhonePairing, PrivateKey, Question, SoftwareKey, Way, connect};

use super::*;
use crate::key::tests::{core_key, make};

const TIME: Duration = Duration::from_secs(10);

/// What the app was told.
#[derive(Debug)]
enum Told {
    Announced(Vec<WifiAnnouncement>),
    Saved(PairedPhone),
    Forgotten(PairedPhone),
    News(u64, PairingNews),
}

struct App {
    told: Mutex<Sender<Told>>,
    can_save: AtomicBool,
}

impl App {
    fn tell(&self, told: Told) {
        let _ = lock(&self.told).send(told);
    }
}

impl WifiApp for App {
    fn announce(&self, entries: Vec<WifiAnnouncement>) {
        self.tell(Told::Announced(entries));
    }

    fn save(&self, phone: PairedPhone) -> bool {
        self.tell(Told::Saved(phone));
        self.can_save.load(Ordering::SeqCst)
    }

    fn forget(&self, phone: PairedPhone) {
        self.tell(Told::Forgotten(phone));
    }

    fn show(&self, attempt: u64, news: PairingNews) {
        self.tell(Told::News(attempt, news));
    }
}

struct Mac {
    wifi: CoreWifi,
    app: Arc<App>,
    told: Receiver<Told>,
}

impl Mac {
    fn new(phones: Vec<PairedPhone>) -> Self {
        let (sender, told) = channel();
        let app = Arc::new(App {
            told: Mutex::new(sender),
            can_save: AtomicBool::new(true),
        });
        let wifi = CoreWifi::new(&CoreDevices::new(), phones, app.clone());
        wifi.start(&core_key(), "Studio Mac".into()).unwrap();
        Self { wifi, app, told }
    }

    /// The next thing that isn't about Bonjour.
    fn next(&self) -> Told {
        loop {
            match self.told.recv_timeout(TIME).unwrap() {
                Told::Announced(_) => {}
                told => return told,
            }
        }
    }

    fn port(&self) -> Option<u16> {
        let listening = lock(&self.wifi.0.listener);
        listening.listener.as_ref().map(Listener::port)
    }

    /// `None` without a network, which these tests need.
    fn open(&self, with_code: bool) -> Option<PairingOffer> {
        match self.wifi.open(with_code) {
            Err(WifiProblem::NoNetwork) if std::env::var_os("CI").is_none() => {
                eprintln!("skipped: this computer has no network");
                None
            }
            offer => Some(offer.unwrap()),
        }
    }

    fn question(&self) -> (u64, String) {
        match self.next() {
            Told::News(attempt, PairingNews::Question { digits }) => (attempt, digits),
            told => panic!("{told:?}"),
        }
    }

    fn failure(&self) -> PairingFailure {
        match self.next() {
            Told::News(_, PairingNews::Failed { reason }) => reason,
            told => panic!("{told:?}"),
        }
    }
}

struct Phone {
    key: Arc<SoftwareKey>,
    macs: Devices,
    pairing: PhonePairing,
}

impl Phone {
    fn new() -> Self {
        let macs = Devices::default();
        let pairing = PhonePairing::new(macs.clone(), "Pixel 9");
        pairing.open();
        Self {
            key: make(),
            macs,
            pairing,
        }
    }

    fn socket(port: u16) -> TcpStream {
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap()
    }

    fn ask(&self, mac: &Mac, code: Option<&PairingCode>) -> Result<Question, PairingError> {
        let way = code.map_or(Way::Address, |code| Way::Code(&code.0));
        let socket = Self::socket(mac.port().unwrap());
        self.pairing.connect(socket, self.key.clone(), way, TIME)
    }

    /// Both persons agree.
    fn pair(&self, mac: &Mac, code: Option<&PairingCode>) -> Result<Paired, PairingError> {
        let question = self.ask(mac, code)?;
        let (attempt, digits) = mac.question();
        assert_eq!(digits, question.digits().to_string());
        question.answerer().equal();
        mac.wifi.answer(attempt, true);
        question.wait(|_| true, |_| {})
    }

    fn connects(&self, port: u16) -> bool {
        let link = connect(Self::socket(port), self.key.clone(), &self.macs, TIME);
        link.is_ok()
    }
}

fn until(what: impl Fn() -> bool) {
    let start = Instant::now();
    while !what() {
        assert!(start.elapsed() < TIME);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_phone_is_added_and_removed() {
    let mac = Mac::new(Vec::new());
    // Nothing is open in the network before the person wants it.
    assert_eq!(mac.port(), None);
    assert!(mac.told.try_recv().is_err());
    let phone = Phone::new();
    for with_code in [true, false] {
        let Some(offer) = mac.open(with_code) else {
            return;
        };
        assert_eq!((offer.seconds, offer.code.is_some()), (120, with_code));
        assert_ne!(offer.addresses, Vec::<String>::new());
        let paired = phone.pair(&mac, offer.code.as_deref()).unwrap();
        assert_eq!(paired.name, "Studio Mac");
        let Told::Saved(saved) = mac.next() else {
            panic!("it wasn't saved")
        };
        assert_eq!(saved.name.as_deref(), Some("Pixel 9"));
        let fingerprint = phone.key.public_key().fingerprint();
        assert_eq!(saved.fingerprint, fingerprint.as_bytes());
        match mac.next() {
            Told::News(attempt, PairingNews::Added { phone }) => {
                assert_eq!((attempt, &phone), (offer.attempt, &saved));
            }
            told => panic!("{told:?}"),
        }
        // It can connect now, also after the screen was closed.
        mac.wifi.close();
        let port = mac.port().unwrap();
        assert!(phone.connects(port));
        until(|| mac.wifi.0.devices.is_connected(&fingerprint));
        mac.wifi.remove(saved.number);
        assert!(!mac.wifi.0.devices.is_known(&fingerprint));
        assert!(!mac.wifi.0.devices.is_connected(&fingerprint));
        // Nobody else could want to connect.
        assert_eq!(mac.port(), None);
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        let last = mac.told.try_iter().last();
        assert!(matches!(last, Some(Told::Announced(entries)) if entries.is_empty()));
    }
}

#[test]
fn a_phone_that_is_added_again_keeps_its_number() {
    let mac = Mac::new(Vec::new());
    let phone = Phone::new();
    let mut numbers = Vec::new();
    for _ in 0..2 {
        let Some(offer) = mac.open(true) else { return };
        phone.pair(&mac, offer.code.as_deref()).unwrap();
        let Told::Saved(saved) = mac.next() else {
            panic!("it wasn't saved")
        };
        numbers.push(saved.number);
        assert!(matches!(
            mac.next(),
            Told::News(_, PairingNews::Added { .. })
        ));
    }
    assert_eq!(numbers[0], numbers[1]);
    assert_eq!(lock(&mac.wifi.0.known).len(), 1);
}

#[test]
fn whoever_says_no_adds_nothing() {
    let mac = Mac::new(Vec::new());
    for on_mac in [true, false] {
        if mac.open(false).is_none() {
            return;
        }
        let question = Phone::new().ask(&mac, None).unwrap();
        let (attempt, _) = mac.question();
        // An answer to an earlier question changes nothing.
        mac.wifi.answer(attempt - 1, true);
        let expected = if on_mac {
            question.answerer().equal();
            mac.wifi.answer(attempt, false);
            PairingFailure::Declined
        } else {
            mac.wifi.answer(attempt, true);
            question.answerer().decline();
            PairingFailure::DeclinedOnPhone
        };
        assert!(question.wait(|_| true, |_| {}).is_err());
        assert_eq!(mac.failure(), expected);
        assert!(lock(&mac.wifi.0.known).is_empty());
        // The code or address is of no use any more.
        assert!(Phone::new().ask(&mac, None).is_err());
    }
}

#[test]
fn a_phone_that_cannot_be_saved_is_told_so() {
    let mac = Mac::new(Vec::new());
    mac.app.can_save.store(false, Ordering::SeqCst);
    let phone = Phone::new();
    let Some(offer) = mac.open(true) else { return };
    let refused = phone.pair(&mac, offer.code.as_deref());
    assert_eq!(refused, Err(PairingError::Refused(Refusal::NotSaved)));
    assert!(matches!(mac.next(), Told::Saved(_)));
    assert_eq!(mac.failure(), PairingFailure::NotSaved);
    assert!(
        !mac.wifi
            .0
            .devices
            .is_known(&phone.key.public_key().fingerprint())
    );
}

#[test]
fn a_phone_that_cannot_save_the_mac_is_forgotten() {
    let mac = Mac::new(Vec::new());
    let phone = Phone::new();
    let Some(offer) = mac.open(true) else { return };
    let question = phone.ask(&mac, offer.code.as_deref()).unwrap();
    let (attempt, _) = mac.question();
    question.answerer().equal();
    mac.wifi.answer(attempt, true);
    assert!(question.wait(|_| false, |_| {}).is_err());
    let (saved, forgotten) = (mac.next(), mac.next());
    match (saved, forgotten) {
        (Told::Saved(saved), Told::Forgotten(forgotten)) => assert_eq!(saved, forgotten),
        told => panic!("{told:?}"),
    }
    assert_eq!(mac.failure(), PairingFailure::NotSaved);
    assert!(lock(&mac.wifi.0.known).is_empty());
}

#[test]
fn closing_the_screen_ends_everything() {
    let mac = Mac::new(Vec::new());
    let Some(offer) = mac.open(true) else { return };
    let code = offer.code.as_deref();
    let question = Phone::new().ask(&mac, code).unwrap();
    let (attempt, _) = mac.question();
    mac.wifi.close();
    mac.wifi.answer(attempt, true);
    question.answerer().equal();
    assert!(question.wait(|_| true, |_| {}).is_err());
    assert_eq!(mac.port(), None);
    thread::sleep(Duration::from_millis(100));
    // The screen is gone, so there is nothing to show.
    let others: Vec<_> = mac.told.try_iter().collect();
    assert!(
        others.iter().all(|told| matches!(told, Told::Announced(_))),
        "{others:?}"
    );
}

/// Somebody has photographed the code.
#[test]
fn a_code_that_two_phones_use_adds_nobody() {
    let mac = Mac::new(Vec::new());
    let Some(offer) = mac.open(true) else { return };
    let code = offer.code.as_deref();
    let first = Phone::new().ask(&mac, code).unwrap();
    mac.question();
    assert!(Phone::new().ask(&mac, code).is_err());
    assert_eq!(mac.failure(), PairingFailure::CodeSeen);
    assert!(first.wait(|_| true, |_| {}).is_err());
}

#[test]
fn a_paired_phone_can_connect_from_the_start() {
    let phone = Phone::new();
    let paired = PairedPhone {
        number: vec![7; 16],
        fingerprint: phone.key.public_key().fingerprint().as_bytes().to_vec(),
        name: None,
    };
    let broken = PairedPhone {
        number: vec![7; 15],
        ..paired.clone()
    };
    let mac = Mac::new(vec![paired, broken]);
    assert_eq!(lock(&mac.wifi.0.known).len(), 1);
    let mine = core_key().key.public_key().fingerprint();
    phone.macs.add(mine);
    // Another Mac is here.
    assert!(!phone.connects(mac.port().unwrap()));
    mac.wifi.shut_down();
    assert_eq!(mac.port(), None);
    assert!(matches!(mac.wifi.open(true), Err(WifiProblem::System)));
    assert_eq!(mac.port(), None);
}
