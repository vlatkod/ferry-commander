// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;

use ferry_link::{Devices, Fingerprint, Limits, MacPairing, PrivateKey, connect, connect_to_pair};
use ferry_link::{WhichMac, look};

use super::*;
use crate::wifi::tests::key;
use crate::{DeviceId, PairedPhone};

const TIME: Duration = Duration::from_secs(10);
const HERE: Local = (Ipv4Addr::LOCALHOST, 1);

struct App {
    announced: Mutex<mpsc::Sender<Vec<Announcement>>>,
    strangers: AtomicUsize,
}

impl Reception for App {
    fn announce(&self, entries: &[Announcement]) {
        self.announced
            .lock()
            .unwrap()
            .send(entries.to_vec())
            .unwrap();
    }

    fn stranger(&self, _: Stranger) {
        self.strangers.fetch_add(1, Ordering::SeqCst);
    }
}

type Network = Arc<Mutex<Vec<Local>>>;

fn start(
    door: Door,
    phones: WifiPhones,
) -> (
    Listener,
    mpsc::Receiver<Vec<Announcement>>,
    Network,
    Arc<App>,
) {
    let (sender, announced) = mpsc::channel();
    let app = Arc::new(App {
        announced: Mutex::new(sender),
        strangers: AtomicUsize::new(0),
    });
    let network = Arc::new(Mutex::new(vec![HERE]));
    let addresses = Arc::clone(&network);
    let watch = Watch {
        addresses: Box::new(move || addresses.lock().unwrap().clone()),
        every: Duration::from_millis(20),
    };
    let listener = Listener::with(door, phones, app.clone(), watch).unwrap();
    (listener, announced, network, app)
}

fn until(what: impl Fn() -> bool) {
    let start = Instant::now();
    while !what() {
        assert!(start.elapsed() < TIME);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn what_is_announced_says_nothing_and_changes_with_the_network() {
    let own = key();
    let door = Door::new(own.clone(), Devices::default(), Limits::default()).unwrap();
    let (listener, announced, network, _) = start(door, WifiPhones::default());
    let first = announced.recv_timeout(TIME).unwrap();
    assert_eq!(first.len(), 1);
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.port());
    assert_eq!((first[0].address, first[0].interface), (address, 1));
    // Nothing happens as long as the network stays the same.
    assert!(announced.recv_timeout(Duration::from_millis(200)).is_err());

    *network.lock().unwrap() = vec![(Ipv4Addr::new(10, 0, 0, 7), 4), HERE];
    let second = announced.recv_timeout(TIME).unwrap();
    assert_eq!(second.len(), 2);
    network.lock().unwrap().clear();
    assert_eq!(announced.recv_timeout(TIME).unwrap(), []);
    *network.lock().unwrap() = vec![HERE];
    let third = announced.recv_timeout(TIME).unwrap();

    let entries = || first.iter().chain(&second).chain(&third);
    let names: std::collections::HashSet<_> = entries()
        .flat_map(|entry| [&entry.name, &entry.host])
        .collect();
    assert_eq!(names.len(), 8, "a name was used twice");
    let fingerprint = format!("{:02x?}", own.public_key().fingerprint().as_bytes());
    let fingerprint = fingerprint.replace([',', ' ', '[', ']'], "");
    for name in names {
        assert!(name.len() == 16 && name.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!fingerprint.contains(name));
    }
    drop(listener);
    assert_eq!(announced.recv_timeout(TIME).unwrap(), []);
    // Nobody listens any more.
    until(|| TcpStream::connect(address).is_err());
}

/// The usual functions of the system would tell the name of the Mac here.
#[test]
fn the_addresses_of_this_computer_are_no_vpn_and_not_itself() {
    let all = addresses();
    assert!(all.len() <= 4);
    for (address, interface) in all {
        assert!(!address.is_loopback() && !address.is_unspecified());
        assert_ne!(interface, 0);
    }
}

#[test]
fn known_phones_get_in_and_others_only_to_pair() {
    let (mac, phone, other) = (key(), key(), key());
    let of = |key: &Arc<ferry_link::SoftwareKey>| -> Fingerprint { key.public_key().fingerprint() };
    let devices = Devices::new([of(&phone)]);
    let paired = PairedPhone {
        id: DeviceId::paired([1; 16]),
        fingerprint: of(&phone),
        name: None,
    };
    let door = Door::new(mac.clone(), devices.clone(), Limits::default()).unwrap();
    let (listener, _announced, _, app) = start(door, WifiPhones::new([paired]));
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.port());
    let macs = Devices::new([of(&mac)]);
    let socket = || TcpStream::connect(address).unwrap();

    // Looking shows nothing of the phone, and is no connection.
    assert_eq!(look(socket(), &macs, TIME), Ok(of(&mac)));
    assert!(look(socket(), &Devices::new([of(&other)]), TIME).is_err());
    assert!(!devices.is_connected(&of(&phone)));

    let link = connect(socket(), phone.clone(), &macs, TIME).unwrap();
    until(|| devices.is_connected(&of(&phone)));
    let to_pair = || connect_to_pair(socket(), other.clone(), WhichMac::AnyWithComparison, TIME);
    assert!(connect(socket(), other.clone(), &macs, TIME).is_err());
    assert!(to_pair().is_err());
    assert_eq!(app.strangers.load(Ordering::SeqCst), 0);

    let pairing = MacPairing::new(devices.clone(), of(&mac), "Mac");
    let _offer = pairing.open(None).unwrap();
    let _stranger = to_pair().unwrap();
    until(|| app.strangers.load(Ordering::SeqCst) == 1);
    drop(link);
}

#[test]
fn sleep_is_noticed_but_not_a_slow_mac() {
    let last = (SystemTime::now(), Instant::now());
    let after = |by_date: u64, awake: u64| {
        let by_date = last.0 + Duration::from_secs(by_date);
        (by_date, last.1 + Duration::from_secs(awake))
    };
    assert!(has_slept(last, after(60, 2)));
    assert!(!has_slept(last, after(60, 60)));
    // Somebody has set the clock back.
    let earlier = last.0 - Duration::from_hours(1);
    assert!(!has_slept(last, (earlier, last.1 + Duration::from_secs(2))));
}
