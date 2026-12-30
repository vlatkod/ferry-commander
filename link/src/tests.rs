// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ferry_messages::{Answer, FormatError, HEADER, MAX_BODY, Request};
use zeroize::Zeroizing;

use super::*;

const TIME: Duration = Duration::from_secs(10);

/// Keeps nothing.
struct Nowhere(std::sync::Mutex<Option<Vec<u8>>>);

impl KeyStore for Nowhere {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        Ok(self.0.lock().unwrap().clone().map(Zeroizing::new))
    }

    fn store_first(&self, key: &[u8]) -> Result<bool, KeyError> {
        *self.0.lock().unwrap() = Some(key.to_vec());
        Ok(true)
    }
}

pub(crate) fn key() -> Arc<SoftwareKey> {
    SoftwareKey::load_or_make(&Nowhere(None.into())).unwrap()
}

pub(crate) fn sockets() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let phone = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    (listener.accept().unwrap().0, phone)
}

struct Pair {
    mac: Arc<dyn PrivateKey>,
    phone: Arc<dyn PrivateKey>,
    /// Whom the Mac knows.
    phones: Devices,
    /// Whom the phone knows.
    macs: Devices,
}

impl Pair {
    fn strangers() -> Self {
        Self {
            mac: key(),
            phone: key(),
            phones: Devices::default(),
            macs: Devices::default(),
        }
    }

    fn known() -> Self {
        let pair = Self::strangers();
        pair.phones.add(pair.phone.public_key().fingerprint());
        pair.macs.add(pair.mac.public_key().fingerprint());
        pair
    }

    fn door(&self) -> Door {
        Door::new(
            Arc::clone(&self.mac),
            self.phones.clone(),
            Limits::default(),
        )
        .unwrap()
    }

    fn meet(&self) -> (Result<Met, LinkError>, Result<Link, LinkError>) {
        self.meet_with(|socket| connect(socket, Arc::clone(&self.phone), &self.macs, TIME))
    }

    fn pair(&self, which: WhichMac) -> (Result<Met, LinkError>, Result<Stranger, LinkError>) {
        self.meet_with(|socket| connect_to_pair(socket, Arc::clone(&self.phone), which, TIME))
    }

    fn meet_with<T>(&self, phone: impl FnOnce(TcpStream) -> T) -> (Result<Met, LinkError>, T) {
        let (mac_end, phone_end) = sockets();
        let visitor = self.door().enter(mac_end).unwrap();
        let mac = thread::spawn(|| visitor.meet());
        let phone = phone(phone_end);
        (mac.join().unwrap(), phone)
    }

    fn links(&self) -> (Link, Link) {
        let (mac, phone) = self.meet();
        (known(mac), phone.unwrap())
    }
}

fn known(met: Result<Met, LinkError>) -> Link {
    match met.unwrap() {
        Met::Known(link) => link,
        Met::Stranger(_) => panic!("should be known"),
    }
}

fn stranger(met: Result<Met, LinkError>) -> Stranger {
    match met.unwrap() {
        Met::Stranger(stranger) => stranger,
        Met::Known(_) => panic!("should be a stranger"),
    }
}

fn ping() -> Vec<u8> {
    Request::Ping.encode().unwrap()
}

/// How it arrives, without its length.
fn ping_body() -> Vec<u8> {
    ping().split_off(4)
}

/// A key that shows one public key and signs with another.
struct Copied {
    public: PublicKey,
    signs: Arc<SoftwareKey>,
}

impl PrivateKey for Copied {
    fn public_key(&self) -> PublicKey {
        self.public.clone()
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        self.signs.sign(message)
    }
}

/// Counts how often the key was used, so whether it was shown to somebody.
struct Counting(Arc<dyn PrivateKey>, AtomicUsize);

impl PrivateKey for Counting {
    fn public_key(&self) -> PublicKey {
        self.0.public_key()
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.sign(message)
    }
}

#[test]
fn devices_that_know_each_other_can_talk() {
    let pair = Pair::known();
    let (mut mac, mut phone) = pair.links();
    assert_eq!(mac.device, pair.phone.public_key().fingerprint());
    assert_eq!(phone.device, pair.mac.public_key().fingerprint());
    assert_eq!((mac.version, phone.version), (1, 1));
    assert!(pair.phones.is_connected(&mac.device));

    mac.sender.send(&ping()).unwrap();
    assert_eq!(
        Request::decode(&phone.receiver.receive().unwrap()),
        Ok(Request::Ping)
    );
    phone.sender.send(&Answer::Done.encode().unwrap()).unwrap();
    assert_eq!(
        Answer::decode(&mac.receiver.receive().unwrap()),
        Ok(Answer::Done)
    );
    mac.sender.end();
    assert_eq!(phone.receiver.receive(), Err(LinkError::Ended));
    let device = mac.device;
    drop(mac);
    assert!(!pair.phones.is_connected(&device));
}

#[test]
fn both_can_send_a_lot_at_the_same_time() {
    let (mac, phone) = Pair::known().links();
    let start = Instant::now();
    let sides = [mac, phone].map(|link| {
        let Link {
            sender,
            mut receiver,
            ..
        } = link;
        let mut message = u32::try_from(MAX_BODY).unwrap().to_be_bytes().to_vec();
        message.extend((0..MAX_BODY).map(|at| u8::try_from(at % 251).unwrap()));
        let expected = message[HEADER..].to_vec();
        let sends = thread::spawn(move || {
            for _ in 0..40 {
                sender.send(&message).unwrap();
            }
            sender.end();
        });
        let receives = thread::spawn(move || {
            for _ in 0..40 {
                assert!(receiver.receive().unwrap() == expected);
            }
            assert_eq!(receiver.receive(), Err(LinkError::Ended));
            receiver
        });
        (sends, receives)
    });
    // Dropping a receiver would close the connection.
    let _receivers = sides.map(|(sends, receives)| {
        sends.join().unwrap();
        receives.join().unwrap()
    });
    assert!(start.elapsed() < Duration::from_secs(60));
}

#[test]
fn somebody_unknown_is_refused_on_both_sides() {
    // The Mac doesn't know the phone.
    let pair = Pair::known();
    pair.phones.remove(&pair.phone.public_key().fingerprint());
    let (mac, phone) = pair.meet();
    assert_eq!(mac.unwrap_err(), LinkError::NotRecognised);
    assert_eq!(phone.unwrap_err(), LinkError::Refused);

    // The phone doesn't know the Mac, and doesn't show it its own key.
    let mut pair = Pair::known();
    let phone_key = Arc::new(Counting(Arc::clone(&pair.phone), AtomicUsize::new(0)));
    pair.phone = Arc::<Counting>::clone(&phone_key);
    pair.macs = Devices::new([key().public_key().fingerprint()]);
    // This is only for a Mac.
    pair.macs.let_strangers_in(TIME);
    let (mac, phone) = pair.meet();
    // Anybody could have sent this refusal, so the Mac doesn't believe it.
    assert_eq!(mac.unwrap_err(), LinkError::Lost);
    assert_eq!(phone.unwrap_err(), LinkError::NotRecognised);
    assert_eq!(phone_key.1.load(Ordering::SeqCst), 0);
}

#[test]
fn a_copied_public_key_is_of_no_use() {
    for is_mac in [true, false] {
        let mut pair = Pair::known();
        let side = if is_mac {
            &mut pair.mac
        } else {
            &mut pair.phone
        };
        *side = Arc::new(Copied {
            public: side.public_key(),
            signs: key(),
        });
        let (mac, phone) = pair.meet();
        let (mac, phone) = (mac.unwrap_err(), phone.unwrap_err());
        if is_mac {
            assert_eq!((mac, phone), (LinkError::Lost, LinkError::NotRecognised));
        } else {
            assert_eq!((mac, phone), (LinkError::NotRecognised, LinkError::Refused));
        }
    }
}

/// The phone only looks who is there.
#[test]
fn looking_needs_proof_and_shows_nothing() {
    let look_at = |pair: &Pair| pair.meet_with(|socket| look(socket, &pair.macs, TIME));
    let pair = Pair::known();
    let id = pair.mac.public_key().fingerprint();
    let (mac, seen) = look_at(&pair);
    assert_eq!(seen, Ok(id));
    // It got no key, so this could have been anybody.
    assert_eq!(mac.unwrap_err(), LinkError::Lost);

    let mut pair = Pair::known();
    pair.mac = Arc::new(Copied {
        public: pair.mac.public_key(),
        signs: key(),
    });
    assert_eq!(look_at(&pair).1, Err(LinkError::NotRecognised));

    let mut pair = Pair::known();
    pair.macs = Devices::new([key().public_key().fingerprint()]);
    assert_eq!(look_at(&pair).1, Err(LinkError::NotRecognised));
}

/// Somebody in the middle talks to both sides with a key of their own, and passes on what they
/// say.
#[test]
fn somebody_in_the_middle_is_refused() {
    let pair = Pair::known();
    let middle: Arc<dyn PrivateKey> = key();
    let everybody = Devices::default();
    everybody.let_strangers_in(TIME);
    let to_phone = Door::new(Arc::clone(&middle), everybody, Limits::default()).unwrap();

    let (end, phone_end) = sockets();
    let visitor = to_phone.enter(end).unwrap();
    let met = thread::spawn(|| visitor.meet());
    let phone = connect(phone_end, Arc::clone(&pair.phone), &pair.macs, TIME);
    assert_eq!(phone.unwrap_err(), LinkError::NotRecognised);
    assert!(met.join().unwrap().is_err());

    let (mac, end) = pair.meet_with(|socket| {
        connect_to_pair(socket, middle, WhichMac::AnyWithComparison, TIME).map(|_| ())
    });
    assert_eq!(mac.unwrap_err(), LinkError::NotRecognised);
    assert_eq!(end, Err(LinkError::Refused));
}

/// While pairing, somebody in the middle is possible at first. Then both ends have different
/// secrets, which is what the comparison finds.
#[test]
fn only_the_two_ends_of_one_connection_have_the_same_secret() {
    let pair = Pair::strangers();
    pair.phones.let_strangers_in(TIME);
    let (mac, phone) = pair.pair(WhichMac::AnyWithComparison);
    let (mac, phone) = (stranger(mac), phone.unwrap());
    assert_eq!(mac.binding, phone.binding);
    assert_eq!(phone.device, pair.mac.public_key().fingerprint());
    let (_, other) = pair.pair(WhichMac::AnyWithComparison);
    assert_ne!(other.unwrap().binding, phone.binding);
}

#[test]
fn strangers_come_in_only_for_pairing_and_with_short_messages() {
    let pair = Pair::strangers();
    let (mac, phone) = pair.pair(WhichMac::AnyWithComparison);
    assert_eq!(mac.unwrap_err(), LinkError::NotRecognised);
    assert_eq!(phone.unwrap_err(), LinkError::Refused);

    pair.phones.let_strangers_in(TIME);
    let (mac, phone) = pair.pair(WhichMac::AnyWithComparison);
    let (mut mac, mut phone) = (stranger(mac), phone.unwrap());
    let message = |length: u8| [&[0, 0, 0, length][..], &vec![7; length.into()]].concat();
    phone.send(&message(64)).unwrap();
    assert_eq!(mac.receive().unwrap(), [7; 64]);
    mac.send(&message(64)).unwrap();
    assert_eq!(phone.receive().unwrap(), [7; 64]);
    phone.send(&message(65)).unwrap();
    assert_eq!(mac.receive(), Err(LinkError::Format(FormatError::TooLarge)));
    // And it is over then.
    assert_eq!(mac.receive(), Err(LinkError::Format(FormatError::TooLarge)));
    // The secret can't get into a log.
    assert_eq!(format!("{mac:?}"), "Stranger");
}

#[test]
fn a_code_belongs_to_one_mac() {
    let pair = Pair::strangers();
    pair.phones.let_strangers_in(TIME);
    let start = |key: &dyn PrivateKey| {
        let fingerprint = key.public_key().fingerprint();
        WhichMac::FromCode(*fingerprint.as_bytes().first_chunk().unwrap())
    };
    let (mac, phone) = pair.pair(start(&*pair.mac));
    stranger(mac);
    assert!(phone.is_ok());
    let (mac, phone) = pair.pair(start(&*key()));
    assert_eq!(mac.unwrap_err(), LinkError::Lost);
    assert_eq!(phone.unwrap_err(), LinkError::NotRecognised);
}

#[test]
fn removing_a_device_ends_its_connection_at_once() {
    let pair = Pair::known();
    let (mut mac, mut phone) = pair.links();
    // More than one is on its way already.
    phone.sender.send(&ping()).unwrap();
    phone.sender.send(&ping()).unwrap();
    mac.receiver.receive().unwrap();
    let device = mac.device;
    let sender = mac.sender.clone();
    let waits = thread::spawn(move || phone.receiver.receive());
    pair.phones.remove(&device);
    assert_eq!(mac.receiver.receive(), Err(LinkError::Removed));
    assert_eq!(sender.send(&ping()), Err(LinkError::Removed));
    assert_eq!(waits.join().unwrap(), Err(LinkError::Lost));
    assert!(!pair.phones.is_connected(&device));
    assert_eq!(pair.meet().1.unwrap_err(), LinkError::Refused);
}

/// However the two moments fall together, no connection is left.
#[test]
fn a_device_that_is_removed_while_it_connects_stays_out() {
    let pair = Pair::known();
    let device = pair.phone.public_key().fingerprint();
    for wait in 0..40 {
        pair.phones.add(device);
        let phones = pair.phones.clone();
        let removes = thread::spawn(move || {
            thread::sleep(Duration::from_micros(wait * 100));
            phones.remove(&device);
        });
        let (mac, _phone) = pair.meet();
        removes.join().unwrap();
        assert!(!pair.phones.is_connected(&device));
        if let Ok(Met::Known(mut link)) = mac {
            assert_eq!(link.receiver.receive(), Err(LinkError::Removed));
        }
    }
}

#[test]
fn a_new_connection_replaces_the_old_one() {
    let pair = Pair::known();
    let (mut old, _old_phone) = pair.links();
    let (new, mut phone) = pair.links();
    assert_eq!(old.receiver.receive(), Err(LinkError::Replaced));
    drop(old);
    assert!(pair.phones.is_connected(&new.device));
    new.sender.send(&ping()).unwrap();
    assert!(phone.receiver.receive().is_ok());
}

#[test]
fn a_connection_that_is_cut_off_is_lost() {
    let pair = Pair::known();
    let (mut mac, phone) = pair.links();
    phone.sender.close();
    assert_eq!(mac.receiver.receive(), Err(LinkError::Lost));

    // Ended properly, but in the middle of a message.
    let (mut mac, phone) = pair.links();
    phone.sender.send(&[0, 0, 0, 9, 1]).unwrap();
    phone.sender.end();
    assert_eq!(mac.receiver.receive(), Err(LinkError::Lost));
}

/// Bytes that only a TLS 1.2 client sends.
fn hello_of_tls12() -> Vec<u8> {
    let extensions = [
        // Groups: P-256. Signatures: ECDSA with P-256 and SHA-256.
        &[0, 10, 0, 4, 0, 2, 0, 23][..],
        &[0, 13, 0, 4, 0, 2, 4, 3],
        &[0, 11, 0, 2, 1, 0],
    ]
    .concat();
    let mut hello = vec![3, 3];
    hello.extend([7; 32]);
    // No session, and TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256.
    hello.extend([0, 0, 2, 0xc0, 0x2b, 1, 0]);
    hello.extend(u16::try_from(extensions.len()).unwrap().to_be_bytes());
    hello.extend(extensions);
    let length = u8::try_from(hello.len()).unwrap();
    let mut record = vec![22, 3, 1, 0, length + 4, 1, 0, 0, length];
    record.extend(hello);
    record
}

#[test]
fn old_versions_of_tls_are_refused() {
    let pair = Pair::known();
    let (mac, answer) = pair.meet_with(|mut socket| {
        socket.write_all(&hello_of_tls12()).unwrap();
        let mut answer = Vec::new();
        socket.read_to_end(&mut answer).unwrap();
        answer
    });
    assert!(matches!(mac.unwrap_err(), LinkError::Encryption(_)));
    // An alert: fatal, "protocol_version".
    assert_eq!(answer, [21, 3, 3, 0, 2, 2, 70]);
}

/// Connects with settings that the app never has.
fn connect_with(
    socket: TcpStream,
    change: impl FnOnce(&mut rustls::ClientConfig),
) -> Result<(), LinkError> {
    let all = tls::Expected::Mac(WhichMac::AnyWithComparison);
    let mut config = tls::client_config(key(), all)?;
    change(&mut config);
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let connection = rustls::ClientConnection::new(Arc::new(config), name)?;
    link::greet(
        socket,
        connection.into(),
        ferry_messages::Hello::OURS.to_pair(),
        Instant::now() + TIME,
    )
    .map(|_| ())
}

#[test]
fn a_phone_without_a_key_is_refused() {
    #[derive(Debug)]
    struct NoKey(bool);
    impl rustls::client::ResolvesClientCert for NoKey {
        fn resolve(
            &self,
            _: &[&[u8]],
            _: &[rustls::SignatureScheme],
        ) -> Option<Arc<rustls::sign::CertifiedKey>> {
            None
        }

        fn has_certs(&self) -> bool {
            false
        }

        fn only_raw_public_keys(&self) -> bool {
            self.0
        }
    }

    // Even while everybody can pair.
    let pair = Pair::known();
    pair.phones.let_strangers_in(TIME);
    let (mac, phone) = pair.meet_with(|socket| connect_with(socket, |_| ()));
    stranger(mac);
    phone.unwrap();
    let (mac, phone) = pair.meet_with(|socket| {
        connect_with(socket, |config| {
            config.client_auth_cert_resolver = Arc::new(NoKey(true));
        })
    });
    assert_eq!(mac.unwrap_err(), LinkError::NotRecognised);
    assert_eq!(phone.unwrap_err(), LinkError::Refused);
    // Or one that would send a certificate.
    let (mac, phone) = pair.meet_with(|socket| {
        connect_with(socket, |config| {
            config.client_auth_cert_resolver = Arc::new(NoKey(false));
        })
    });
    assert!(mac.is_err() && phone.is_err());
}

#[test]
fn recordings_stay_safe_and_nothing_names_the_mac() {
    let (mut end, phone) = sockets();
    let pair = Pair::known();
    let connects = thread::spawn(move || connect(phone, pair.phone, &pair.macs, TIME));
    let mut hello = vec![0; 16 * 1024];
    end.read_exact(&mut hello[..5]).unwrap();
    let length = usize::from(u16::from_be_bytes([hello[3], hello[4]]));
    hello.truncate(length);
    end.read_exact(&mut hello).unwrap();
    drop(end);
    assert_eq!(connects.join().unwrap().unwrap_err(), LinkError::Lost);

    let session = 38 + 1 + usize::from(hello[38]);
    let ciphers = 2 + usize::from(u16::from_be_bytes([hello[session], hello[session + 1]]));
    let mut left = &hello[session + ciphers + 2 + 2..];
    let mut extensions = Vec::new();
    while let [a, b, c, d, rest @ ..] = left {
        let (content, rest) = rest.split_at(u16::from_be_bytes([*c, *d]).into());
        extensions.push((u16::from_be_bytes([*a, *b]), content));
        left = rest;
    }
    let find = |number| extensions.iter().find(|(kind, _)| *kind == number);
    // No name, no old session, and no data before the handshake.
    for number in [0, 35, 41, 42] {
        assert!(find(number).is_none(), "{number}");
    }
    // Only TLS 1.3.
    assert_eq!(find(43).unwrap().1, [2, 3, 4]);
    // The first choice for the exchange of keys is X25519 together with ML-KEM, which a quantum
    // computer couldn't break later either.
    assert_eq!(find(10).unwrap().1[2..4], [0x11, 0xec]);
}

#[test]
fn slow_and_silent_connections_end() {
    let limits = Limits {
        handshake: Duration::from_millis(300),
        ..Limits::default()
    };
    let pair = Pair::known();
    let door = Door::new(pair.mac, pair.phones, limits).unwrap();
    for is_silent in [true, false] {
        let (end, mut other) = sockets();
        let visitor = door.enter(end).unwrap();
        let start = Instant::now();
        let slow = thread::spawn(move || {
            for byte in hello_of_tls12() {
                if is_silent || other.write_all(&[byte]).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            // Stays open until the Mac ends it.
            let _ = other.read(&mut [0]);
        });
        assert_eq!(visitor.meet().unwrap_err(), LinkError::Lost);
        assert!(start.elapsed() < Duration::from_secs(5));
        slow.join().unwrap();
    }
}

#[test]
fn only_so_many_connections_wait() {
    let limits = Limits {
        waiting: 3,
        waiting_from_one: 2,
        failures: 4,
        pause: Duration::from_millis(700),
        ..Limits::default()
    };
    let pair = Pair::known();
    let door = Door::new(Arc::clone(&pair.mac), pair.phones.clone(), limits).unwrap();
    let mut others = Vec::new();
    let mut enter = || {
        let (end, other) = sockets();
        others.push(other);
        door.enter(end)
    };
    let first = enter().unwrap();
    let second = enter().unwrap();
    assert_eq!(enter().err(), Some(TooMany));
    drop(first);
    let third = enter().unwrap();
    drop((second, third));

    // Ends at once, so each one is a failure.
    let fails = || {
        let (end, other) = sockets();
        drop(other);
        assert!(door.enter(end).unwrap().meet().is_err());
    };
    let start = Instant::now();
    (0..4).for_each(|_| fails());
    if start.elapsed() < limits.pause {
        let refused = enter().err();
        assert!(refused == Some(TooMany) || start.elapsed() >= limits.pause);
    }
    thread::sleep(limits.pause);

    // A success makes up for failures.
    let succeeds = || {
        let (end, phone) = sockets();
        let visitor = door.enter(end).unwrap();
        let met = thread::spawn(|| visitor.meet());
        connect(phone, Arc::clone(&pair.phone), &pair.macs, TIME).unwrap();
        known(met.join().unwrap());
    };
    for _ in 0..3 {
        (0..3).for_each(|_| fails());
        succeeds();
    }
}

#[test]
fn an_answer_that_is_no_hello_ends_the_connection() {
    for (message, error) in [
        (
            // Another program, or a request before the hello.
            Request::Ping.encode().unwrap(),
            LinkError::Format(FormatError::Invalid),
        ),
        (
            [&[0, 0, 0, 65][..], &[0; 65]].concat(),
            LinkError::Format(FormatError::TooLarge),
        ),
        (
            ferry_messages::Hello::new(7, 9).unwrap().encode(),
            LinkError::UpdateThis,
        ),
    ] {
        let pair = Pair::known();
        let (mac, ()) = pair.meet_with(|socket| {
            let known = tls::Expected::KnownMac(pair.macs.clone());
            let mut tls = tls::client(Arc::clone(&pair.phone), known).unwrap();
            while tls.is_handshaking() {
                tls.complete_io(&mut &socket).unwrap();
            }
            tls.writer().write_all(&message).unwrap();
            while tls.wants_write() {
                tls.write_tls(&mut &socket).unwrap();
            }
            let _ = (&socket).read_to_end(&mut Vec::new());
        });
        let refused = mac.unwrap_err();
        let is_format = matches!(
            (&refused, &error),
            (
                LinkError::Format(_),
                LinkError::Format(FormatError::Invalid)
            )
        );
        assert!(refused == error || is_format, "{refused:?}");
    }
}

/// The phone was removed on the Mac, but doesn't know it. Even while others can pair, it learns
/// that, and gets no place.
#[test]
fn a_removed_phone_learns_it_while_pairing_is_open() {
    let pair = Pair::known();
    pair.phones.remove(&pair.phone.public_key().fingerprint());
    pair.phones.let_strangers_in(TIME);
    let (mac, phone) = pair.meet();
    assert_eq!(mac.unwrap_err(), LinkError::NotRecognised);
    let goodbye = Request::decode(&phone.unwrap().receiver.receive().unwrap());
    let reason = ferry_messages::Farewell::Removed;
    assert_eq!(goodbye, Ok(Request::Goodbye { reason }));
}

/// What the other side has said before it went is still heard, and a send that fails doesn't look
/// like something that this side wanted.
#[test]
fn a_farewell_is_heard_even_if_sending_fails() {
    let (mut mac, phone) = Pair::known().links();
    phone.sender.send(&ping()).unwrap();
    phone.sender.close();
    let big = vec![0; 1 << 20];
    let failed = loop {
        if let Err(error) = mac.sender.send(&big) {
            break error;
        }
    };
    assert_eq!(failed, LinkError::Lost);
    assert_eq!(mac.sender.send(&ping()), Err(LinkError::Lost));
    assert_eq!(mac.receiver.receive(), Ok(ping_body()));
    assert_eq!(mac.receiver.receive(), Err(LinkError::Lost));
}

#[test]
fn after_the_end_answers_can_still_come() {
    let (mut mac, mut phone) = Pair::known().links();
    mac.sender.end();
    assert_eq!(mac.sender.send(&ping()), Err(LinkError::Closed));
    assert_eq!(phone.receiver.receive(), Err(LinkError::Ended));
    phone.sender.send(&ping()).unwrap();
    assert!(mac.receiver.receive().is_ok());
}

/// The copy of the sender keeps the socket open.
#[test]
fn closing_reaches_a_side_that_has_ended_already() {
    let (mac, mut phone) = Pair::known().links();
    let (first, _sender) = (mac.sender.clone(), phone.sender.clone());
    first.end();
    assert_eq!(phone.receiver.receive(), Err(LinkError::Ended));
    drop(phone.receiver);
    let mut receiver = mac.receiver;
    let start = Instant::now();
    assert_eq!(receiver.receive(), Err(LinkError::Lost));
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// The other side doesn't read, and a thread is stuck because of that.
#[test]
fn ending_never_takes_long() {
    let (mac, _phone) = Pair::known().links();
    let sender = mac.sender.clone();
    let stuck = thread::spawn(move || while sender.send(&vec![0; 1 << 20]).is_ok() {});
    thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    mac.sender.end();
    assert!(start.elapsed() < Duration::from_secs(5));
    stuck.join().unwrap();
}

/// Closing is what wakes the thread that is stuck, so it can't wait for it.
#[test]
fn closing_never_waits_for_a_stuck_sender() {
    let (mac, _phone) = Pair::known().links();
    let sender = mac.sender.clone();
    let stuck = thread::spawn(move || while sender.send(&vec![0; 1 << 20]).is_ok() {});
    thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    drop(mac.receiver);
    assert!(start.elapsed() < Duration::from_secs(1));
    stuck.join().unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// Somebody presses "Disconnect" during a copy. The other side has to hear that, and not take it
/// for a lost connection.
#[test]
fn a_busy_connection_ends_properly() {
    for _ in 0..5 {
        let (mac, mut phone) = Pair::known().links();
        let senders = [(); 2].map(|()| {
            let sender = mac.sender.clone();
            let part = [0, 0, 0, 1, 7].repeat(50_000);
            thread::spawn(move || while sender.send(&part).is_ok() {})
        });
        let heard = thread::spawn(move || {
            let mut last = Vec::new();
            loop {
                match phone.receiver.receive() {
                    Ok(message) => last = message,
                    Err(error) => return (last, error),
                }
            }
        });
        thread::sleep(Duration::from_millis(50));
        mac.sender.end_with(&ping());
        assert_eq!(heard.join().unwrap(), (ping_body(), LinkError::Ended));
        for sender in senders {
            sender.join().unwrap();
        }
    }
}

#[test]
fn only_so_many_strangers_stay() {
    only_two_stay(2, 9);
    // Or from one address.
    only_two_stay(9, 2);
}

fn only_two_stay(strangers: usize, from_one: usize) {
    let pair = Pair::strangers();
    pair.phones.let_strangers_in(TIME);
    let limits = Limits {
        strangers,
        strangers_from_one: from_one,
        ..Limits::default()
    };
    let door = Door::new(pair.mac, pair.phones, limits).unwrap();
    let connect = || {
        let (end, socket) = sockets();
        let visitor = door.enter(end).unwrap();
        let met = thread::spawn(|| visitor.meet());
        let any = WhichMac::AnyWithComparison;
        let phone = connect_to_pair(socket, key(), any, TIME);
        (met.join().unwrap(), phone)
    };
    let mut open: Vec<_> = (0..2).map(|_| connect()).collect();
    assert!(open.iter().all(|(mac, _)| mac.is_ok()));
    assert_eq!(connect().0.unwrap_err(), LinkError::TooMany);
    // One that is gone makes room for another.
    open.pop();
    assert!(connect().0.is_ok());
}

#[test]
fn a_listener_that_does_not_wait_is_fine() {
    let pair = Pair::known();
    let (end, socket) = sockets();
    end.set_nonblocking(true).unwrap();
    let visitor = pair.door().enter(end).unwrap();
    let met = thread::spawn(|| visitor.meet());
    thread::sleep(Duration::from_millis(50));
    connect(socket, pair.phone, &pair.macs, TIME).unwrap();
    known(met.join().unwrap());
}

/// Anybody in the network can send this before the encryption begins.
#[test]
fn a_forged_refusal_is_not_believed() {
    let pair = Pair::known();
    for alert in [49, 51, 116] {
        let (mut end, socket) = sockets();
        end.write_all(&[21, 3, 3, 0, 2, 2, alert]).unwrap();
        let phone = connect(socket, Arc::clone(&pair.phone), &pair.macs, TIME);
        assert_eq!(phone.unwrap_err(), LinkError::Lost);
    }
}

#[test]
fn a_key_that_fails_is_reported() {
    struct Locked(PublicKey);
    impl PrivateKey for Locked {
        fn public_key(&self) -> PublicKey {
            self.0.clone()
        }

        fn sign(&self, _: &[u8]) -> Result<Vec<u8>, KeyError> {
            Err(KeyError::Unavailable("locked".into()))
        }
    }
    let locked = LinkError::Key(KeyError::Unavailable("locked".into()));
    for is_mac in [true, false] {
        let mut pair = Pair::known();
        let side = if is_mac {
            &mut pair.mac
        } else {
            &mut pair.phone
        };
        *side = Arc::new(Locked(side.public_key()));
        let (mac, phone) = pair.meet();
        let own = if is_mac { mac.err() } else { phone.err() };
        assert_eq!(own, Some(locked.clone()));
    }
}

#[test]
fn only_one_kind_of_key_is_accepted() {
    let info = key().public_key().as_info().to_vec();
    assert!(PublicKey::from_info(&info[..90]).is_none());
    assert!(PublicKey::from_info(&[&info[..], &[0]].concat()).is_none());
    // Every byte in front of the key itself matters.
    for at in 0..27 {
        let mut other = info.clone();
        other[at] ^= 1;
        assert!(PublicKey::from_info(&other).is_none(), "{at}");
    }
}

#[cfg(not(target_os = "android"))]
mod key_file {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn a_key_stays_the_same() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key");
        let store = KeyFile::new(&path);
        let first = SoftwareKey::load_or_make(&store).unwrap().public_key();
        let again = SoftwareKey::load_or_make(&store).unwrap().public_key();
        assert_eq!(first, again);
        assert_ne!(first, key().public_key());
        assert_eq!(PublicKey::from_info(first.as_info()), Some(first.clone()));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o600);
        // Nothing else is left there.
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        // The app was ended while it made the key.
        let second = folder.path().join("key.0123456789abcdef.new");
        std::fs::hard_link(&path, &second).unwrap();
        SoftwareKey::load_or_make(&store).unwrap();
        assert!(!second.exists());
        // Never replaced.
        assert_eq!(store.store_first(b"other"), Ok(false));
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        let last = SoftwareKey::load_or_make(&store).unwrap();
        assert_eq!(last.public_key(), first);
        // Neither key nor fingerprint can get into a log.
        let shown = format!("{last:?} {first:?} {:?}", first.fingerprint());
        assert_eq!(
            shown,
            "SoftwareKey(…) PublicKey(Fingerprint(…)) Fingerprint(…)"
        );
    }

    #[test]
    fn many_programs_that_start_together_get_the_same_key() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key");
        let keys: Vec<_> = (0..8)
            .map(|_| {
                let store = KeyFile::new(&path);
                thread::spawn(move || SoftwareKey::load_or_make(&store).unwrap().public_key())
            })
            .collect();
        let mut keys = keys.into_iter().map(|key| key.join().unwrap());
        let first = keys.next().unwrap();
        assert!(keys.all(|key| key == first));
    }

    #[test]
    fn a_key_that_others_can_read_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key");
        let store = KeyFile::new(&path);
        let load = || SoftwareKey::load_or_make(&store).map(|_| ());
        load().unwrap();
        let key = std::fs::read(&path).unwrap();
        for mode in [0o640, 0o604, 0o620, 0o601, 0o644] {
            std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
            assert_eq!(load(), Err(KeyError::NotSecret), "{mode:o}");
        }
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).unwrap();
        load().unwrap();

        // A damaged key isn't replaced, because no phone would know this Mac any more.
        for wrong in [&b""[..], &key[1..], &[7; 5_000]] {
            std::fs::write(&path, wrong).unwrap();
            assert_eq!(load(), Err(KeyError::Damaged));
            assert_eq!(std::fs::read(&path).unwrap(), wrong);
        }

        // Something else with this name.
        std::fs::rename(&path, folder.path().join("real")).unwrap();
        symlink(folder.path().join("real"), &path).unwrap();
        assert_eq!(load(), Err(KeyError::NotSecret));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(load(), Err(KeyError::NotSecret));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn time_machine_leaves_the_key_out() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key");
        SoftwareKey::load_or_make(&KeyFile::new(&path)).unwrap();
        let asked = std::process::Command::new("/usr/bin/tmutil")
            .arg("isexcluded")
            .arg(&path)
            .output()
            .unwrap();
        // `scripts/without-usb.sh` kills Apple's program, because that looks at the hardware. Then
        // the mark that it would have read has to do.
        if std::os::unix::process::ExitStatusExt::signal(&asked.status) == Some(9) {
            let name = c"com.apple.metadata:com_apple_backup_excludeItem";
            let mut mark = [0; 200];
            let length = rustix::fs::getxattr(&path, name, &mut mark).unwrap();
            let is_set = mark[..length]
                .windows(16)
                .any(|part| part == b"com.apple.backup");
            assert!(is_set, "{:?}", &mark[..length]);
            return;
        }
        let answer = String::from_utf8_lossy(&asked.stdout).into_owned();
        assert!(answer.contains("[Excluded]"), "{answer}");
    }
}
