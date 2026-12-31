// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::net::{Ipv4Addr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{Link, PhonePairing, PrivateKey, Question, SoftwareKey, Way, connect};

use super::*;

/// A new key each time.
fn make() -> Arc<SoftwareKey> {
    crate::wifi::tests::key()
}

fn mac_key() -> Arc<dyn PrivateKey> {
    make()
}

const TIME: Duration = Duration::from_secs(10);

/// What the app was told.
#[derive(Debug)]
enum Told {
    Announced(Vec<Announcement>),
    Saved(PhoneRecord),
    Forgotten([u8; 16]),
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

impl DeskApp for App {
    fn announce(&self, entries: &[Announcement]) {
        self.tell(Told::Announced(entries.to_vec()));
    }

    fn save(&self, phone: &PhoneRecord) -> bool {
        self.tell(Told::Saved(phone.clone()));
        self.can_save.load(Ordering::SeqCst)
    }

    fn forget(&self, number: &[u8; 16]) -> bool {
        self.tell(Told::Forgotten(*number));
        self.can_save.load(Ordering::SeqCst)
    }

    fn show(&self, attempt: u64, news: PairingNews) {
        self.tell(Told::News(attempt, news));
    }
}

struct Mac {
    wifi: PhoneDesk,
    app: Arc<App>,
    told: Receiver<Told>,
}

impl Mac {
    fn new(phones: Vec<PhoneRecord>) -> Self {
        Self::with_key(phones, &mac_key())
    }

    fn with_key(phones: Vec<PhoneRecord>, key: &Arc<dyn PrivateKey>) -> Self {
        let (sender, told) = channel();
        let app = Arc::new(App {
            told: Mutex::new(sender),
            can_save: AtomicBool::new(true),
        });
        let wifi = PhoneDesk::new(WifiPhones::default(), phones, app.clone());
        wifi.start(key, "Studio Mac").unwrap();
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
        self.wifi.port()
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
            Told::News(attempt, PairingNews::Question(digits)) => (attempt, digits.to_string()),
            told => panic!("{told:?}"),
        }
    }

    fn failure(&self) -> PairingFailure {
        match self.next() {
            Told::News(_, PairingNews::Failed(reason)) => reason,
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

    fn ask(&self, mac: &Mac, code: Option<&Code>) -> Result<Question, PairingError> {
        let way = code.map_or(Way::Address, Way::Code);
        let socket = Self::socket(mac.port().unwrap());
        self.pairing.connect(socket, self.key.clone(), way, TIME)
    }

    /// Both persons agree.
    fn pair(&self, mac: &Mac, code: Option<&Code>) -> Result<Paired, PairingError> {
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
        assert_eq!(
            (offer.time, offer.code.is_some()),
            (Duration::from_mins(2), with_code)
        );
        assert_ne!(offer.addresses, Vec::<String>::new());
        let paired = phone.pair(&mac, offer.code.as_ref()).unwrap();
        assert_eq!(paired.name, "Studio Mac");
        let Told::Saved(saved) = mac.next() else {
            panic!("it wasn't saved")
        };
        assert_eq!(saved.name.as_deref(), Some("Pixel 9"));
        let fingerprint = phone.key.public_key().fingerprint();
        assert_eq!(saved.fingerprint, fingerprint);
        match mac.next() {
            Told::News(attempt, PairingNews::Added(phone)) => {
                assert_eq!((attempt, &phone), (offer.attempt, &saved));
            }
            told => panic!("{told:?}"),
        }
        // It can connect now, also after the screen was closed.
        mac.wifi.close();
        let port = mac.port().unwrap();
        let link = phone.link(port);
        assert!(link.is_some());
        until(|| mac.wifi.0.devices.is_connected(&fingerprint));
        assert!(mac.wifi.remove(&saved.number));
        assert!(!mac.wifi.0.devices.is_known(&fingerprint));
        assert!(!mac.wifi.0.devices.is_connected(&fingerprint));
        // Nobody else could want to connect.
        assert_eq!(mac.port(), None);
        // The thread that accepts closes the port a moment later, and lets nobody in until then.
        until(|| TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        let last = mac.told.try_iter().last();
        assert!(matches!(last, Some(Told::Announced(entries)) if entries.is_empty()));
    }
}

#[test]
fn a_new_name_is_saved() {
    let phone = PhoneRecord {
        number: [7; 16],
        fingerprint: make().public_key().fingerprint(),
        name: Some("Pixel 9".into()),
    };
    let mac = Mac::new(vec![phone.clone()]);
    let inside = &mac.wifi.0;
    inside.rename(&phone.id(), "Pixel 9");
    inside.rename(&DeviceId::paired([8; 16]), "Nobody");
    inside.rename(&phone.id(), "Vera's phone");
    let new = PhoneRecord {
        name: Some("Vera's phone".into()),
        ..phone.clone()
    };
    assert!(matches!(mac.next(), Told::Saved(saved) if saved == new));
    assert_eq!(*lock(&inside.known), [new]);
    // Then it is tried again the next time.
    mac.app.can_save.store(false, Ordering::SeqCst);
    inside.rename(&phone.id(), "Other");
    assert_eq!(lock(&inside.known)[0].name.as_deref(), Some("Vera's phone"));
    // Nobody can keep the disk busy with names.
    mac.app.can_save.store(true, Ordering::SeqCst);
    for number in 0..100 {
        inside.rename(&phone.id(), &format!("Phone {number}"));
    }
    let last = lock(&inside.known)[0].name.clone();
    assert_eq!(last.as_deref(), Some("Phone 2"));
}

#[test]
fn a_phone_that_is_added_again_keeps_its_number() {
    let mac = Mac::new(Vec::new());
    let phone = Phone::new();
    let mut numbers = Vec::new();
    for _ in 0..2 {
        let Some(offer) = mac.open(true) else { return };
        phone.pair(&mac, offer.code.as_ref()).unwrap();
        let Told::Saved(saved) = mac.next() else {
            panic!("it wasn't saved")
        };
        numbers.push(saved.number);
        assert!(matches!(mac.next(), Told::News(_, PairingNews::Added(_))));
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
    let refused = phone.pair(&mac, offer.code.as_ref());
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
    let question = phone.ask(&mac, offer.code.as_ref()).unwrap();
    let (attempt, _) = mac.question();
    question.answerer().equal();
    mac.wifi.answer(attempt, true);
    assert!(question.wait(|_| false, |_| {}).is_err());
    let (saved, forgotten) = (mac.next(), mac.next());
    match (saved, forgotten) {
        (Told::Saved(saved), Told::Forgotten(forgotten)) => assert_eq!(saved.number, forgotten),
        told => panic!("{told:?}"),
    }
    assert_eq!(mac.failure(), PairingFailure::NotSaved);
    assert!(lock(&mac.wifi.0.known).is_empty());
}

#[test]
fn closing_the_screen_ends_everything() {
    let mac = Mac::new(Vec::new());
    let Some(offer) = mac.open(true) else { return };
    let code = offer.code.as_ref();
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
    let code = offer.code.as_ref();
    let first = Phone::new().ask(&mac, code).unwrap();
    mac.question();
    assert!(Phone::new().ask(&mac, code).is_err());
    assert_eq!(mac.failure(), PairingFailure::CodeSeen);
    assert!(first.wait(|_| true, |_| {}).is_err());
}

#[test]
fn a_paired_phone_can_connect_from_the_start() {
    let phone = Phone::new();
    let paired = PhoneRecord {
        number: [7; 16],
        fingerprint: phone.key.public_key().fingerprint(),
        name: None,
    };
    let key = mac_key();
    let mac = Mac::with_key(vec![paired], &key);
    assert_eq!(lock(&mac.wifi.0.known).len(), 1);
    phone.macs.add(mac_key().public_key().fingerprint());
    // The phone knows another Mac.
    assert!(!phone.connects(mac.port().unwrap()));
    phone.macs.add(key.public_key().fingerprint());
    assert!(phone.connects(mac.port().unwrap()));
    // Another phone doesn't get in.
    let other = Phone::new();
    other.macs.add(key.public_key().fingerprint());
    assert!(!other.connects(mac.port().unwrap()));
    mac.wifi.shut_down();
    assert_eq!(mac.port(), None);
    assert!(matches!(mac.wifi.open(true), Err(WifiProblem::System)));
    assert_eq!(mac.port(), None);
}

/// A store whose saving takes as long as the test wants.
struct Store {
    disk: Mutex<Vec<PhoneRecord>>,
    questions: Mutex<Sender<u64>>,
    saving: Mutex<Sender<()>>,
    go: Mutex<Receiver<()>>,
    is_slow: AtomicBool,
}

impl DeskApp for Store {
    fn announce(&self, _: &[Announcement]) {}

    fn save(&self, phone: &PhoneRecord) -> bool {
        if self.is_slow.load(Ordering::SeqCst) {
            lock(&self.saving).send(()).unwrap();
            lock(&self.go).recv().unwrap();
        }
        let mut disk = lock(&self.disk);
        disk.retain(|one| one.number != phone.number);
        disk.push(phone.clone());
        true
    }

    fn forget(&self, number: &[u8; 16]) -> bool {
        lock(&self.disk).retain(|one| one.number != *number);
        true
    }

    fn show(&self, attempt: u64, news: PairingNews) {
        if let PairingNews::Question(_) = news {
            lock(&self.questions).send(attempt).unwrap();
        }
    }
}

#[test]
fn a_phone_removed_while_it_is_added_again_stays_away_after_the_next_start() {
    let (questions, asked) = channel();
    let (saving, is_saving) = channel();
    let (go, wait) = channel();
    let app = Arc::new(Store {
        disk: Mutex::default(),
        questions: Mutex::new(questions),
        saving: Mutex::new(saving),
        go: Mutex::new(wait),
        is_slow: AtomicBool::new(false),
    });
    let wifi = Arc::new(PhoneDesk::new(
        WifiPhones::default(),
        Vec::new(),
        app.clone(),
    ));
    wifi.start(&mac_key(), "Mac").unwrap();
    let phone = Phone::new();
    let mut number = [0; 16];
    for again in [false, true] {
        app.is_slow.store(again, Ordering::SeqCst);
        if let Err(WifiProblem::NoNetwork) = wifi.open(false) {
            assert!(std::env::var_os("CI").is_none());
            return;
        }
        let port = wifi.port().unwrap();
        phone.pairing.open();
        let socket = Phone::socket(port);
        let question = phone
            .pairing
            .connect(socket, phone.key.clone(), Way::Address, TIME)
            .unwrap();
        let attempt = asked.recv_timeout(TIME).unwrap();
        question.answerer().equal();
        wifi.answer(attempt, true);
        let waiting = thread::spawn(move || question.wait(|_| true, |_| {}).is_ok());
        if again {
            is_saving.recv_timeout(TIME).unwrap();
            let other = Arc::clone(&wifi);
            let removing = thread::spawn(move || other.remove(&number));
            thread::sleep(Duration::from_millis(100));
            go.send(()).unwrap();
            assert!(removing.join().unwrap());
            waiting.join().unwrap();
            until(|| lock(&app.disk).is_empty() && lock(&wifi.0.known).is_empty());
            // Nothing comes later.
            thread::sleep(Duration::from_millis(100));
            assert!(lock(&app.disk).is_empty() && lock(&wifi.0.known).is_empty());
        } else {
            assert!(waiting.join().unwrap());
            until(|| !lock(&app.disk).is_empty());
            number = lock(&app.disk)[0].number;
        }
    }
}

#[test]
fn nothing_listens_after_a_phone_could_not_save_this_mac() {
    let mac = Mac::new(Vec::new());
    let phone = Phone::new();
    if mac.open(false).is_none() {
        return;
    }
    let question = phone.ask(&mac, None).unwrap();
    let (attempt, _) = mac.question();
    question.answerer().equal();
    mac.wifi.answer(attempt, true);
    let saved = question.wait(
        |_| {
            until(|| !lock(&mac.wifi.0.known).is_empty());
            // The person closes the window meanwhile.
            mac.wifi.close();
            false
        },
        |_| {},
    );
    assert!(saved.is_err());
    until(|| lock(&mac.wifi.0.known).is_empty() && mac.port().is_none());
}

#[test]
fn another_network_makes_the_code_useless() {
    let mac = Mac::new(Vec::new());
    let Some(offer) = mac.open(true) else { return };
    let inside = &mac.wifi.0;
    let same = lock(&inside.screen).offered.clone();
    inside.check_offer(&same);
    let other = Ipv4Addr::new(10, 9, 8, 7);
    inside.check_offer(&[other]);
    match mac.next() {
        Told::News(attempt, PairingNews::Moved) => assert_eq!(attempt, offer.attempt),
        told => panic!("{told:?}"),
    }
    // Whoever compares the digits isn't disturbed.
    mac.open(false).unwrap();
    let question = Phone::new().ask(&mac, None).unwrap();
    let (attempt, _) = mac.question();
    inside.check_offer(&[other]);
    mac.wifi.answer(attempt, false);
    assert_eq!(mac.failure(), PairingFailure::Declined);
    drop(question);
    // Before sleep, nobody can be added any more.
    mac.open(true).unwrap();
    mac.wifi.rest();
    assert_eq!(mac.port(), None);
    inside.check_offer(&[other]);
    assert!(
        mac.told
            .try_iter()
            .all(|told| matches!(told, Told::Announced(_)))
    );
}

#[test]
fn a_connection_that_ends_after_two_minutes_was_too_late() {
    let lost = PairingError::Link(LinkError::Lost);
    let after = |seconds| reason_after(&lost, Duration::from_secs(seconds));
    assert_eq!(after(5), PairingFailure::Lost);
    assert_eq!(after(120), PairingFailure::TooLate);
    let declined = PairingError::Refused(Refusal::Declined);
    let reason = reason_after(&declined, Duration::from_mins(2));
    assert_eq!(reason, PairingFailure::DeclinedOnPhone);
}
