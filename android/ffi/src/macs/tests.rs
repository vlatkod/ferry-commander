// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::net::TcpListener;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Instant;

use ferry_link::{Door, KeyStore, Limits, MacPairing, Met, SoftwareKey};
use tempfile::TempDir;

use super::*;

const TIME: Duration = Duration::from_secs(10);

struct Memory(Mutex<Option<Vec<u8>>>);

impl KeyStore for Memory {
    fn load(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, KeyError> {
        Ok(lock(&self.0).clone().map(Into::into))
    }

    fn store_first(&self, key: &[u8]) -> Result<bool, KeyError> {
        *lock(&self.0) = Some(key.to_vec());
        Ok(true)
    }
}

fn software_key() -> Arc<SoftwareKey> {
    SoftwareKey::load_or_make(&Memory(Mutex::default())).unwrap()
}

/// Stands in for Android's Keystore.
struct Keystore {
    key: Arc<SoftwareKey>,
    problem: Mutex<Option<KeyProblem>>,
}

impl PhoneKey for Keystore {
    fn public_info(&self) -> Result<Vec<u8>, KeyProblem> {
        match *lock(&self.problem) {
            Some(problem) => Err(problem),
            None => Ok(self.key.public_key().as_info().to_vec()),
        }
    }

    fn sign(&self, message: Vec<u8>) -> Result<Vec<u8>, KeyProblem> {
        self.key.sign(&message).map_err(|_| KeyProblem::Unavailable)
    }
}

struct App {
    told: Mutex<Sender<(String, ConnectionState)>>,
    near: Arc<Mutex<Vec<bool>>>,
}

impl MacsApp for App {
    fn shared(&self) -> SharedFiles {
        SharedFiles::AllFiles
    }

    fn storages(&self) -> Vec<StoragePlace> {
        Vec::new()
    }

    fn arrived(&self, _: String) {}

    fn picture(&self, _: String, _: u16) -> Option<Vec<u8>> {
        None
    }

    fn nearby(&self, _: String, is_nearby: bool) {
        lock(&self.near).push(is_nearby);
    }

    fn show(&self, mac: String, state: ConnectionState) {
        let _ = lock(&self.told).send((mac, state));
    }

    fn copying(&self, _: String, _: Option<MacCopy>) {}
}

struct Phone {
    macs: Arc<Macs>,
    keystore: Arc<Keystore>,
    told: Receiver<(String, ConnectionState)>,
    /// What the app was told about Macs that are nearby.
    near: Arc<Mutex<Vec<bool>>>,
    folder: TempDir,
}

impl Phone {
    fn new() -> Self {
        let keystore = Arc::new(Keystore {
            key: software_key(),
            problem: Mutex::default(),
        });
        let folder = tempfile::tempdir().unwrap();
        let near = Arc::default();
        let (macs, told) = start(&folder, &keystore, &near);
        Self {
            macs,
            keystore,
            told,
            near,
            folder,
        }
    }

    /// The app is started again.
    fn restart(&mut self) {
        (self.macs, self.told) = start(&self.folder, &self.keystore, &self.near);
    }

    fn has_search(&self) -> bool {
        self.macs.0.search().is_some()
    }

    fn state(&self) -> ConnectionState {
        self.told.recv_timeout(TIME).unwrap().1
    }
}

fn start(
    folder: &TempDir,
    keystore: &Arc<Keystore>,
    near: &Arc<Mutex<Vec<bool>>>,
) -> (Arc<Macs>, Receiver<(String, ConnectionState)>) {
    let (sender, told) = channel();
    let phone = PhoneInfo {
        name: "Pixel 9".into(),
        manufacturer: "Google".into(),
        model: "Pixel 9".into(),
    };
    let app = Arc::new(App {
        told: Mutex::new(sender),
        near: Arc::clone(near),
    });
    let macs = Macs::make(folder.path(), &phone, keystore.clone(), app, true);
    (Arc::new(macs), told)
}

struct Mac {
    pairing: MacPairing,
    devices: Devices,
    door: Door,
    socket: TcpListener,
    id: Fingerprint,
}

impl Mac {
    fn new() -> Arc<Self> {
        let key = software_key();
        let id = key.public_key().fingerprint();
        let devices = Devices::default();
        Arc::new(Self {
            pairing: MacPairing::new(devices.clone(), id, "Studio Mac"),
            door: Door::new(key, devices.clone(), Limits::default()).unwrap(),
            devices,
            socket: TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap(),
            id,
        })
    }

    fn port(&self) -> u16 {
        self.socket.local_addr().unwrap().port()
    }

    /// Shows a code, and returns what the phone scans.
    fn code(&self) -> Arc<MacCode> {
        self.code_for(self.port())
    }

    fn code_for(&self, port: u16) -> Arc<MacCode> {
        let usual = [Ipv4Addr::new(192, 168, 1, 20).into()];
        let offer = self.pairing.open(Some((&usual, port))).unwrap();
        let read = read_mac_code(offer.code.unwrap().text().to_string()).unwrap();
        assert_eq!(read.0.addresses, [SocketAddr::new(usual[0], port)]);
        // No code that is read can lead to the phone itself, but this test has nothing else.
        let mut code = read.0.clone();
        code.addresses = vec![SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)];
        Arc::new(MacCode(code))
    }

    fn address(&self) -> Arc<MacAddress> {
        self.pairing.open(None).unwrap();
        read_mac_address(format!("127.0.0.1:{}", self.port())).unwrap()
    }

    /// Answers one phone. Returns the digits that it has shown, if it came to that.
    fn answer(self: &Arc<Self>, is_equal: bool) -> JoinHandle<Option<String>> {
        let this = Arc::clone(self);
        thread::spawn(move || {
            let (socket, _) = this.socket.accept().unwrap();
            let Ok(Met::Stranger(stranger)) = this.door.enter(socket).unwrap().meet() else {
                return None;
            };
            let question = this.pairing.meet(stranger).ok()?;
            let digits = question.digits().to_string();
            if is_equal {
                question.answerer().equal();
            } else {
                question.answerer().decline();
            }
            let _ = question.wait(|_| true, |_| {});
            Some(digits)
        })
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
fn only_an_address_with_a_port_can_be_typed() {
    let read = |text: &str| read_mac_address(text.into()).map(|address| address.0.to_string());
    for text in [
        "192.168.1.20:50123",
        " 192.168.1.20 : 50123\n",
        "192,168,1,20:50123",
        "\u{661}\u{669}\u{662}.\u{661}\u{666}\u{668}.\u{661}.\u{662}\u{660}:\u{665}\u{660}\u{661}\u{662}\u{663}",
        "\u{ff11}92.168.1.20\u{ff1a}50123",
    ] {
        assert_eq!(read(text).as_deref(), Some("192.168.1.20:50123"), "{text}");
    }
    for text in [
        "",
        "192.168.1.20",
        "192.168.1.20:0",
        "192.168.1.20:66000",
        "192.168.1:50123",
        "mac.local:50123",
        "[fe80::1]:50123",
        "https://192.168.1.20:50123",
    ] {
        assert_eq!(read(text), None, "{text}");
    }
}

#[test]
fn a_name_is_short_and_can_be_seen() {
    let name = |text: &str| phone_name(text.into());
    assert_eq!(name("  Vera's Pixel\n"), "Vera's Pixel");
    assert_eq!(name("\u{202e}a\u{200b}"), "a");
    assert_eq!(name(" \u{2066}\t"), "");
    assert_eq!(name(&"長".repeat(40)), "長".repeat(30));
    assert_eq!(name(&format!("{} b", "a".repeat(29))), "a".repeat(29));
}

#[test]
fn nothing_that_a_mac_says_can_confuse_the_screen() {
    let name = "\u{202e}gpj.a\u{202c}b\n\u{1b}[2J\u{2066}c\u{65e5}\u{200d}.jpg";
    let copy = MacCopy::from(&MacProgress {
        direction: Direction::ToPhone,
        name: ferry_messages::Name::new(name),
        files_done: u64::MAX,
        files: 3,
        bytes_done: u64::MAX,
        bytes: u64::MAX,
        speed: Some(u64::MAX),
        is_complete: false,
    });
    let most = i64::MAX.unsigned_abs();
    assert_eq!(copy.file.as_deref(), Some("gpj.ab[2Jc\u{65e5}\u{200d}.jpg"));
    assert_eq!((copy.files_done, copy.files), (3, 3));
    assert_eq!((copy.bytes_done, copy.bytes), (most, most));
    assert_eq!(copy.speed, Some(most));
    assert!(!copy.is_to_mac);
}

#[test]
fn other_codes_are_nothing() {
    for text in ["", "https://example.org", "WIFI:S:Home;T:WPA;P:secret;;"] {
        assert!(read_mac_code(text.into()).is_none());
    }
}

#[test]
fn a_mac_is_added_with_a_code_and_with_an_address() {
    let mut phone = Phone::new();
    let mac = Mac::new();
    for with_code in [true, false] {
        phone.macs.open_pairing();
        let question = if with_code {
            let code = mac.code();
            let answer = mac.answer(true);
            (phone.macs.pair_with_code(code), answer)
        } else {
            let address = mac.address();
            let answer = mac.answer(true);
            (phone.macs.pair_with_address(address), answer)
        };
        let (question, answer) = (question.0.unwrap(), question.1);
        // Nothing is saved before both have agreed.
        assert_eq!(phone.macs.all(), []);
        question.equal();
        let answered = question.wait().unwrap();
        assert!(answered.is_confirmed);
        assert_eq!(answered.mac.name, "Studio Mac");
        assert_eq!(answer.join().unwrap(), Some(question.digits()));
        assert_eq!(question.wait(), Err(PairingProblem::Cancelled));
        phone.macs.close_pairing();

        phone.restart();
        assert_eq!(phone.macs.all(), std::slice::from_ref(&answered.mac));
        assert!(phone.macs.0.known.is_known(&mac.id));
        let id = phone.keystore.key.public_key().fingerprint();
        assert!(mac.devices.is_known(&id));

        assert!(phone.macs.remove(answered.mac.id));
        assert_eq!(phone.macs.all(), []);
        assert!(!phone.macs.0.known.is_known(&mac.id));
        phone.restart();
        assert_eq!(phone.macs.all(), []);
    }
}

#[test]
fn whoever_says_no_ends_it_for_both() {
    let phone = Phone::new();
    let mac = Mac::new();
    phone.macs.open_pairing();
    let address = mac.address();
    let answer = mac.answer(false);
    let question = phone.macs.pair_with_address(address);
    if let Ok(question) = question {
        assert_eq!(question.wait(), Err(PairingProblem::Declined));
    }
    answer.join().unwrap();

    phone.macs.open_pairing();
    let address = mac.address();
    let answer = mac.answer(true);
    let question = phone.macs.pair_with_address(address).unwrap();
    question.decline();
    assert_eq!(question.wait(), Err(PairingProblem::Cancelled));
    answer.join().unwrap();

    // Leaving the screen is a "no" too.
    phone.macs.open_pairing();
    let address = mac.address();
    let answer = mac.answer(true);
    let question = phone.macs.pair_with_address(address).unwrap();
    question.equal();
    phone.macs.close_pairing();
    assert!(question.wait().is_err());
    answer.join().unwrap();
    assert_eq!(phone.macs.all(), []);
    assert!(!phone.macs.0.known.is_known(&mac.id));
}

#[test]
fn the_person_gets_to_know_what_is_wrong() {
    let phone = Phone::new();
    let mac = Mac::new();
    let with = |address: Arc<MacAddress>| phone.macs.pair_with_address(address).err();

    // Without the screen, nothing begins.
    assert_eq!(with(mac.address()), Some(PairingProblem::Cancelled));
    phone.macs.open_pairing();
    phone.macs.close_pairing();
    assert_eq!(with(mac.address()), Some(PairingProblem::Cancelled));

    phone.macs.open_pairing();
    // Never outside the own network, whatever a code says.
    let far = read_mac_address("8.8.8.8:443".into()).unwrap();
    assert_eq!(with(far), Some(PairingProblem::Elsewhere));

    // Nobody listens there.
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let nobody = read_mac_address(format!("127.0.0.1:{port}")).unwrap();
    assert_eq!(with(nobody), Some(PairingProblem::NotOpen));

    // The code of a window that was closed.
    let mac = Mac::new();
    phone.macs.open_pairing();
    let old = mac.code();
    mac.pairing.close();
    let answer = mac.answer(true);
    let problem = phone.macs.pair_with_code(old).err();
    assert_eq!(problem, Some(PairingProblem::Expired));
    answer.join().unwrap();

    // Another Mac is at the address now.
    let (first, second) = (Mac::new(), Mac::new());
    let wrong = first.code_for(second.port());
    phone.macs.open_pairing();
    let answer = second.answer(true);
    let problem = phone.macs.pair_with_code(wrong).err();
    assert_eq!(problem, Some(PairingProblem::OtherDevice));
    answer.join().unwrap();
}

#[test]
fn a_key_that_cannot_be_used_is_reported() {
    let phone = Phone::new();
    let mac = Mac::new();
    phone.macs.open_pairing();
    for (problem, shown) in [
        (KeyProblem::Damaged, PairingProblem::Key),
        (KeyProblem::Unavailable, PairingProblem::Key),
    ] {
        *lock(&phone.keystore.problem) = Some(problem);
        let result = phone.macs.pair_with_address(mac.address());
        assert_eq!(result.err(), Some(shown));
    }
    // It isn't remembered: Android may only have been busy.
    *lock(&phone.keystore.problem) = None;
    let address = mac.address();
    let answer = mac.answer(true);
    assert!(phone.macs.pair_with_address(address).is_ok());
    answer.join().unwrap();
}

#[test]
fn it_only_searches_while_somebody_needs_it() {
    let phone = Phone::new();
    let place = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), 50_123);
    // Without a Mac there is nothing to look for.
    phone.macs.look(true).unwrap();
    assert!(!phone.has_search());
    phone.macs.look(false).unwrap();

    let id = Fingerprint::new([7; 32]);
    assert!(phone.macs.0.list.add(&id, "Studio", place));
    phone.macs.0.known.add(id);
    phone.macs.look(true).unwrap();
    assert!(phone.has_search());
    phone.macs.look(false).unwrap();
    assert!(!phone.has_search());

    // A connection that the person wants goes on without the list.
    let mac = name_of(&id);
    phone.macs.connect(mac.clone()).unwrap();
    assert!(phone.has_search());
    let looking = |state| matches!(state, ConnectionState::Looking { again: false, .. });
    assert!(looking(phone.state()));
    phone.macs.look(true).unwrap();
    phone.macs.look(false).unwrap();
    assert!(phone.has_search());
    phone.macs.disconnect(mac.clone());
    let ended = |why| ConnectionState::Ended { why };
    until(|| {
        phone
            .told
            .try_iter()
            .any(|(_, state)| state == ended(ConnectionEnd::Here))
    });
    until(|| !phone.has_search());

    // Nobody connects to a Mac that isn't known, and the app doesn't wait for that.
    phone
        .macs
        .connect(name_of(&Fingerprint::new([8; 32])))
        .unwrap();
    assert_eq!(phone.state(), ended(ConnectionEnd::Removed));
    phone.macs.connect("nonsense".into()).unwrap();
    assert!(!phone.has_search());

    phone.macs.connect(mac.clone()).unwrap();
    assert!(phone.macs.remove(mac));
    until(|| !phone.has_search());
    assert_eq!(phone.macs.all(), []);
}

/// The phone can be somewhere else when the list is opened again.
#[test]
fn nobody_is_nearby_once_nobody_looks() {
    let phone = Phone::new();
    let id = Fingerprint::new([7; 32]);
    let place = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), 50_123);
    assert!(phone.macs.0.list.add(&id, "Studio", place));
    phone.macs.0.known.add(id);
    phone.macs.look(true).unwrap();
    let search = |number| Watcher(Arc::downgrade(&phone.macs.0), number);
    let first = lock(&phone.macs.0.near).search;
    search(first).nearby(id, true);
    assert_eq!(*lock(&phone.near), [true]);
    phone.macs.look(false).unwrap();
    assert_eq!(*lock(&phone.near), [true, false]);
    // The search before says something late, while the next one runs.
    search(first).nearby(id, true);
    phone.macs.look(true).unwrap();
    search(first).nearby(id, true);
    assert_eq!(*lock(&phone.near), [true, false]);
}

#[test]
fn announcements_are_kept_for_a_search_that_begins_later() {
    let phone = Phone::new();
    let announced = || {
        let announced = lock(&phone.macs.0.announced);
        announced.values().map(Vec::len).sum::<usize>()
    };
    for port in 1..9 {
        phone.macs.found("Mac".into(), "192.168.1.20".into(), port);
    }
    assert_eq!(announced(), MOST_ADDRESSES);
    for number in 0..100 {
        phone
            .macs
            .found(number.to_string(), "192.168.1.20".into(), 1);
    }
    assert_eq!(announced(), MOST_ADDRESSES + MOST_NAMES - 1);
    phone.macs.lost("Mac".into());
    assert_eq!(announced(), MOST_NAMES - 1);
    phone.macs.network_changed();
    assert_eq!(announced(), 0);
}
