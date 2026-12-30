// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::net::{Ipv4Addr, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{
    Devices, Link, Paired, PairingError, PhonePairing, PrivateKey, Question, SoftwareKey, Way,
    connect,
};

use super::*;
use crate::key::tests::{core_key, make};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

const TIME: Duration = Duration::from_secs(10);

/// What the app was told.
#[derive(Debug)]
enum Told {
    Announced(Vec<WifiAnnouncement>),
    Saved(PairedPhone),
    Forgotten,
    News(u64, PairingNews),
}

struct App {
    told: Mutex<Sender<Told>>,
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
        true
    }

    fn forget(&self, _: Vec<u8>) -> bool {
        self.tell(Told::Forgotten);
        true
    }

    fn show(&self, attempt: u64, news: PairingNews) {
        self.tell(Told::News(attempt, news));
    }
}

struct Mac {
    wifi: CoreWifi,
    told: Receiver<Told>,
}

impl Mac {
    fn new(phones: Vec<PairedPhone>) -> Self {
        Self::with_key(phones, &core_key())
    }

    fn with_key(phones: Vec<PairedPhone>, key: &CoreKey) -> Self {
        let (sender, told) = channel();
        let app = Arc::new(App {
            told: Mutex::new(sender),
        });
        let wifi = CoreWifi::new(&CoreDevices::new(), phones, app);
        wifi.start(key, "Studio Mac".into()).unwrap();
        Self { wifi, told }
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
        self.wifi.0.port()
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

    /// The connection lasts until the link is dropped.
    fn link(&self, port: u16) -> Option<Link> {
        connect(Self::socket(port), self.key.clone(), &self.macs, TIME).ok()
    }

    fn connects(&self, port: u16) -> bool {
        self.link(port).is_some()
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
        let link = phone.link(port);
        assert!(link.is_some());
        assert!(mac.wifi.remove(saved.number));
        // Nobody else could want to connect.
        assert_eq!(mac.port(), None);
        // The thread that accepts closes the port a moment later, and lets nobody in until then.
        until(|| TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        let last = mac.told.try_iter().last();
        assert!(matches!(last, Some(Told::Announced(entries)) if entries.is_empty()));
    }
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
        // The code or address is of no use any more.
        assert!(Phone::new().ask(&mac, None).is_err());
    }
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
    let key = core_key();
    let mac = Mac::with_key(vec![paired, broken.clone()], &key);
    // The broken one alone isn't worth listening for.
    assert_eq!(Mac::new(vec![broken]).port(), None);
    phone.macs.add(core_key().key.public_key().fingerprint());
    // The phone knows another Mac.
    assert!(!phone.connects(mac.port().unwrap()));
    phone.macs.add(key.key.public_key().fingerprint());
    assert!(phone.connects(mac.port().unwrap()));
    // Another phone doesn't get in.
    let other = Phone::new();
    other.macs.add(key.key.public_key().fingerprint());
    assert!(!other.connects(mac.port().unwrap()));
    mac.wifi.shut_down();
    assert_eq!(mac.port(), None);
    assert!(matches!(mac.wifi.open(true), Err(WifiProblem::System)));
    assert_eq!(mac.port(), None);
}
