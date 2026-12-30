// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use ferry_messages::FormatError;

use super::words::Word;
use super::*;
use crate::tests::{key, sockets};
use crate::{Door, Limits, Met, PrivateKey, SoftwareKey, WhichMac, connect, connect_to_pair};

const TIME: Duration = Duration::from_secs(10);
const ADDRESS: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));

struct Mac {
    key: Arc<SoftwareKey>,
    phones: Devices,
    door: Door,
    pairing: MacPairing,
    seconds: Arc<AtomicU64>,
}

struct Phone {
    key: Arc<SoftwareKey>,
    macs: Devices,
    pairing: PhonePairing,
    seconds: Arc<AtomicU64>,
}

type Asked = Result<Question, PairingError>;

impl Mac {
    fn new() -> Self {
        let (key, phones, seconds) = (key(), Devices::default(), Arc::<AtomicU64>::default());
        let door = Door::new(key.clone(), phones.clone(), Limits::default()).unwrap();
        let time = Arc::clone(&seconds);
        let clock = Arc::new(move || Duration::from_secs(time.load(Ordering::SeqCst)));
        let own = key.public_key().fingerprint();
        let pairing = MacPairing::with_clock(phones.clone(), own, "Vera's Mac\u{202e}", clock);
        Self {
            key,
            phones,
            door,
            pairing,
            seconds,
        }
    }

    fn id(&self) -> Fingerprint {
        self.key.public_key().fingerprint()
    }

    fn show_code(&self) -> Code {
        let offer = self.pairing.open(Some((&[ADDRESS], 5_000))).unwrap();
        offer.code.unwrap()
    }

    /// Answers one connection on a thread.
    fn answers(&self) -> (TcpStream, thread::JoinHandle<Asked>) {
        let (end, other) = sockets();
        let (visitor, pairing) = (self.door.enter(end).unwrap(), self.pairing.clone());
        let asked = thread::spawn(move || match visitor.meet()? {
            Met::Stranger(stranger) => pairing.meet(stranger),
            Met::Known(_) => panic!("should be a stranger"),
        });
        (other, asked)
    }
}

impl Phone {
    fn new() -> Self {
        let (key, macs, seconds) = (key(), Devices::default(), Arc::<AtomicU64>::default());
        let time = Arc::clone(&seconds);
        let clock = Arc::new(move || Duration::from_secs(time.load(Ordering::SeqCst)));
        let pairing = PhonePairing::with_clock(macs.clone(), "Pixel\n", clock);
        Self {
            key,
            macs,
            pairing,
            seconds,
        }
    }

    fn id(&self) -> Fingerprint {
        self.key.public_key().fingerprint()
    }

    fn connect(&self, socket: TcpStream, way: Way<'_>) -> Asked {
        self.pairing.connect(socket, self.key.clone(), way, TIME)
    }

    fn asks(&self, mac: &Mac, way: Way<'_>) -> (Asked, Asked) {
        let (socket, asked) = mac.answers();
        let phone = self.connect(socket, way);
        (asked.join().unwrap(), phone)
    }
}

/// Both wait on their own thread until it is decided.
fn decide(
    mac: Question,
    phone: Question,
    press: impl FnOnce(&Answerer, &Answerer),
) -> [Result<Paired, PairingError>; 2] {
    let answerers = [mac.answerer(), phone.answerer()];
    let waits = [mac, phone].map(|question| thread::spawn(|| question.wait(|_| true, |_| {})));
    press(&answerers[0], &answerers[1]);
    waits.map(|wait| wait.join().unwrap())
}

fn declined<T>(why: Refusal) -> Result<T, PairingError> {
    Err(PairingError::Declined(why))
}

fn refused<T>(why: Refusal) -> Result<T, PairingError> {
    Err(PairingError::Refused(why))
}

#[test]
fn a_phone_and_a_mac_get_to_know_each_other() {
    for with_code in [true, false] {
        for mac_first in [true, false] {
            let (mac, phone) = (Mac::new(), Phone::new());
            let code = with_code.then(|| mac.show_code());
            if !with_code {
                assert!(mac.pairing.open(None).unwrap().code.is_none());
            }
            let way = code.as_ref().map_or(Way::Address, Way::Code);
            let (on_mac, on_phone) = phone.asks(&mac, way);
            let (on_mac, on_phone) = (on_mac.unwrap(), on_phone.unwrap());
            assert_eq!(on_mac.digits(), on_phone.digits());
            assert_eq!(on_mac.digits().to_string().len(), 6);
            let [on_mac, on_phone] = decide(on_mac, on_phone, |mac_button, phone_button| {
                let buttons = [mac_button, phone_button];
                let [first, second] = if mac_first { [0, 1] } else { [1, 0] }.map(|n| buttons[n]);
                first.equal();
                thread::sleep(Duration::from_millis(50));
                // Not before both have confirmed.
                assert!(!mac.phones.is_known(&phone.key.public_key().fingerprint()));
                assert!(!phone.macs.is_known(&mac.key.public_key().fingerprint()));
                second.equal();
            });
            let (on_mac, on_phone) = (on_mac.unwrap(), on_phone.unwrap());
            assert_eq!(on_mac.device, phone.key.public_key().fingerprint());
            assert_eq!(on_phone.device, mac.key.public_key().fingerprint());
            // Without characters that can't be seen.
            assert_eq!((&*on_mac.name, &*on_phone.name), ("Pixel", "Vera's Mac"));

            // Now they know each other, and the screen is closed.
            let (end, socket) = sockets();
            let visitor = mac.door.enter(end).unwrap();
            let met = thread::spawn(|| visitor.meet());
            connect(socket, phone.key.clone(), &phone.macs, TIME).unwrap();
            assert!(matches!(met.join().unwrap(), Ok(Met::Known(_))));
            let (on_mac, on_phone) = phone.asks(&mac, way);
            assert_eq!(
                on_mac.unwrap_err(),
                PairingError::Link(LinkError::NotRecognised)
            );
            // Known, so it gets an answer.
            assert_eq!(
                on_phone.unwrap_err(),
                PairingError::Refused(Refusal::NotOpen)
            );
        }
    }
}

#[test]
fn a_known_phone_can_pair_again() {
    let (mac, phone) = (Mac::new(), Phone::new());
    mac.phones.add(phone.key.public_key().fingerprint());
    let code = mac.show_code();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    let results = decide(on_mac.unwrap(), on_phone.unwrap(), |mac, phone| {
        mac.equal();
        phone.equal();
    });
    assert!(results.iter().all(Result::is_ok));
}

#[test]
fn a_code_works_for_two_minutes() {
    let (mac, phone) = (Mac::new(), Phone::new());
    let code = mac.show_code();
    mac.seconds.store(120, Ordering::SeqCst);
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    assert_eq!(on_mac.map(|_| ()), declined(Refusal::NotOpen));
    assert_eq!(on_phone.map(|_| ()), refused(Refusal::NotOpen));

    let code = mac.show_code();
    mac.seconds.store(239, Ordering::SeqCst);
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    assert!(on_mac.is_ok() && on_phone.is_ok());
}

#[test]
fn a_code_works_once() {
    let (mac, phone) = (Mac::new(), Phone::new());
    let code = mac.show_code();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    let results = decide(on_mac.unwrap(), on_phone.unwrap(), |mac, _| mac.decline());
    assert_eq!(results[0], declined(Refusal::Declined));
    assert_eq!(results[1], refused(Refusal::Declined));
    // The screen shows a new code, and the old one is of no use.
    let offer = mac.pairing.renew(Some((&[ADDRESS], 5_000))).unwrap();
    assert_ne!(*offer.code.unwrap().key, *code.key);
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    assert_eq!(on_mac.map(|_| ()), declined(Refusal::WrongKey));
    assert_eq!(on_phone.map(|_| ()), refused(Refusal::WrongKey));
}

/// Somebody has photographed the code.
#[test]
fn if_two_phones_use_the_same_code_nobody_gets_in() {
    let (mac, phone, thief) = (Mac::new(), Phone::new(), Phone::new());
    let code = mac.show_code();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    let (on_mac, on_phone) = (on_mac.unwrap(), on_phone.unwrap());
    on_mac.answerer().equal();
    let (second, on_thief) = thief.asks(&mac, Way::Code(&code));
    assert_eq!(second.map(|_| ()), declined(Refusal::WrongKey));
    assert_eq!(on_thief.map(|_| ()), refused(Refusal::WrongKey));
    let results = decide(on_mac, on_phone, |_, phone| phone.equal());
    assert_eq!(results[0], Err(PairingError::CodeSeen));
    assert!(results[1].is_err());
    assert!(!mac.phones.is_known(&phone.key.public_key().fingerprint()));
    assert_eq!((mac.pairing.failures(), phone.pairing.failures()), (1, 1));
}

#[test]
fn only_one_phone_at_a_time_and_only_in_the_way_that_is_shown() {
    let (mac, phone, other) = (Mac::new(), Phone::new(), Phone::new());
    mac.pairing.open(None).unwrap();
    let (on_mac, _on_phone) = phone.asks(&mac, Way::Address);
    let (second, on_other) = other.asks(&mac, Way::Address);
    assert_eq!(second.map(|_| ()), declined(Refusal::Busy));
    assert_eq!(on_other.map(|_| ()), refused(Refusal::Busy));
    // That one had no influence on the first, and didn't count.
    assert!(on_mac.is_ok());
    assert_eq!(other.pairing.failures(), 0);
    drop(on_mac);
    assert_eq!(mac.pairing.failures(), 1);

    let code = mac.show_code();
    let (on_mac, on_other) = other.asks(&mac, Way::Address);
    assert_eq!(on_mac.map(|_| ()), declined(Refusal::OtherWay));
    assert_eq!(on_other.map(|_| ()), refused(Refusal::OtherWay));
    mac.pairing.open(None).unwrap();
    let (on_mac, _) = other.asks(&mac, Way::Code(&code));
    assert_eq!(on_mac.map(|_| ()), declined(Refusal::OtherWay));
    assert_eq!(mac.pairing.failures(), 0);
}

#[test]
fn the_code_of_another_mac_leads_nowhere() {
    let (mac, phone) = (Mac::new(), Phone::new());
    mac.show_code();
    let code = Mac::new().show_code();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    assert_eq!(on_mac.unwrap_err(), PairingError::Link(LinkError::Lost));
    let other = PairingError::Link(LinkError::NotRecognised);
    assert_eq!(on_phone.unwrap_err(), other);
}

#[test]
fn whoever_declines_ends_it_for_both() {
    for by_mac in [true, false] {
        let (mac, phone) = (Mac::new(), Phone::new());
        let code = mac.show_code();
        let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
        let results = decide(on_mac.unwrap(), on_phone.unwrap(), |mac, phone| {
            let (yes, no) = if by_mac { (phone, mac) } else { (mac, phone) };
            yes.equal();
            no.decline();
            // Too late.
            no.equal();
        });
        let expected = [declined(Refusal::Declined), refused(Refusal::Declined)];
        let [first, second] = expected;
        assert_eq!(
            results,
            if by_mac {
                [first, second]
            } else {
                [second, first]
            }
        );
        assert!(!mac.phones.is_known(&phone.key.public_key().fingerprint()));
        assert!(!phone.macs.is_known(&mac.key.public_key().fingerprint()));
    }
}

#[test]
fn after_three_failures_a_person_has_to_start_again() {
    let (mac, phone) = (Mac::new(), Phone::new());
    mac.pairing.open(None).unwrap();
    for count in 1..=3 {
        let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
        // One that just ends counts too, on both sides.
        drop(on_phone.unwrap());
        assert!(on_mac.unwrap().wait(|_| true, |_| {}).is_err());
        assert_eq!(mac.pairing.failures(), count);
        assert_eq!(phone.pairing.failures(), count);
        assert_eq!(mac.pairing.renew(None).is_ok(), count < 3);
    }
    let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
    assert_eq!(on_phone.unwrap_err(), PairingError::TooMany);
    assert!(on_mac.is_err());
    phone.pairing.open();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
    assert!(on_mac.is_err() && on_phone.is_err());
    mac.pairing.open(None).unwrap();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
    assert!(on_mac.is_ok() && on_phone.is_ok());
}

#[test]
fn closing_the_screen_ends_the_attempt() {
    for on_mac_side in [true, false] {
        let (mac, phone) = (Mac::new(), Phone::new());
        mac.pairing.open(None).unwrap();
        let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
        let results = decide(on_mac.unwrap(), on_phone.unwrap(), |on_mac, on_phone| {
            if on_mac_side {
                on_phone.equal();
                mac.pairing.close();
            } else {
                on_mac.equal();
                phone.pairing.close();
            }
        });
        let own = &results[usize::from(!on_mac_side)];
        assert_eq!(*own, declined(Refusal::Declined));
        assert!(results.iter().all(Result::is_err));
    }
}

/// The thread of an old attempt can take a while to notice that it is over.
#[test]
fn an_old_attempt_has_no_influence_on_a_new_screen() {
    let (mac, phone) = (Mac::new(), Phone::new());
    mac.pairing.open(None).unwrap();
    let (old_mac, old_phone) = phone.asks(&mac, Way::Address);
    let (old_mac, old_phone) = (old_mac.unwrap(), old_phone.unwrap());
    mac.pairing.open(None).unwrap();
    phone.pairing.open();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
    old_mac.answerer().equal();
    old_phone.answerer().equal();
    assert_eq!(old_mac.wait(|_| true, |_| {}), declined(Refusal::Declined));
    drop(old_phone);
    assert_eq!((mac.pairing.failures(), phone.pairing.failures()), (0, 0));
    let results = decide(on_mac.unwrap(), on_phone.unwrap(), |mac, phone| {
        mac.equal();
        phone.equal();
    });
    assert!(results.iter().all(Result::is_ok));
}

/// Only one screen saying "paired" would be wrong.
#[test]
fn if_one_side_cannot_save_nobody_is_let_in() {
    for on_the_mac in [true, false] {
        for was_known in [false, true] {
            let (mac, phone) = (Mac::new(), Phone::new());
            if was_known {
                mac.phones.add(phone.id());
                phone.macs.add(mac.id());
            }
            mac.pairing.open(None).unwrap();
            let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
            let (on_mac, on_phone) = (on_mac.unwrap(), on_phone.unwrap());
            on_mac.answerer().equal();
            on_phone.answerer().equal();
            let (bad, good) = if on_the_mac {
                (on_mac, on_phone)
            } else {
                (on_phone, on_mac)
            };
            let good = thread::spawn(move || {
                let mut undone = false;
                (good.wait(|_| true, |_| undone = true), undone)
            });
            let bad = bad.wait(|_| false, |_| panic!("nothing was saved"));
            assert_eq!(bad, declined(Refusal::NotSaved));
            // What was saved by an earlier pairing stays.
            let good = good.join().unwrap();
            assert_eq!(good, (refused(Refusal::NotSaved), !was_known));
            assert_eq!(mac.phones.is_known(&phone.id()), was_known);
            assert_eq!(phone.macs.is_known(&mac.id()), was_known);
        }
    }
}

/// The time for a code can be over while the persons still compare the digits.
#[test]
fn a_new_code_never_ends_an_attempt() {
    let (mac, phone) = (Mac::new(), Phone::new());
    let code = mac.show_code();
    let (on_mac, on_phone) = phone.asks(&mac, Way::Code(&code));
    mac.seconds.fetch_add(121, Ordering::SeqCst);
    let renewed = mac.pairing.renew(Some((&[ADDRESS], 5_000)));
    assert_eq!(renewed.unwrap_err(), PairingError::Running);
    let results = decide(on_mac.unwrap(), on_phone.unwrap(), |mac, phone| {
        mac.equal();
        phone.equal();
    });
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(mac.pairing.failures(), 0);
}

#[test]
fn sleep_ends_an_attempt() {
    for on_the_mac in [true, false] {
        let (mac, phone) = (Mac::new(), Phone::new());
        mac.pairing.open(None).unwrap();
        let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
        let sleeper = if on_the_mac {
            &mac.seconds
        } else {
            &phone.seconds
        };
        sleeper.fetch_add(8 * 3600, Ordering::SeqCst);
        let waits = [on_mac.unwrap(), on_phone.unwrap()].map(|question| {
            question.answerer().equal();
            // The other one has saved already, or hasn't yet.
            thread::spawn(|| question.wait(|_| true, |_| {}))
        });
        let [mac_says, phone_says] = waits.map(|wait| wait.join().unwrap());
        let (slept, other) = if on_the_mac {
            (mac_says, phone_says)
        } else {
            (phone_says, mac_says)
        };
        assert_eq!(slept, declined(Refusal::NotOpen));
        assert_eq!(other, refused(Refusal::NotOpen));
        assert!(!mac.phones.is_known(&phone.id()));
        assert!(!phone.macs.is_known(&mac.id()));
    }
}

/// A phone that the Mac knows pairs again, and is removed at that moment.
#[test]
fn removing_a_device_ends_its_attempt() {
    for on_the_mac in [true, false] {
        let (mac, phone) = (Mac::new(), Phone::new());
        mac.phones.add(phone.id());
        phone.macs.add(mac.id());
        mac.pairing.open(None).unwrap();
        let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
        let results = decide(on_mac.unwrap(), on_phone.unwrap(), |on_mac, on_phone| {
            // Another device doesn't matter.
            mac.pairing.remove(&mac.id());
            phone.pairing.remove(&phone.id());
            if on_the_mac {
                on_phone.equal();
                mac.pairing.remove(&phone.id());
            } else {
                on_mac.equal();
                phone.pairing.remove(&mac.id());
            }
            on_mac.equal();
            on_phone.equal();
        });
        // The other side learns why.
        let (removed, other) = if on_the_mac { (0, 1) } else { (1, 0) };
        assert_eq!(results[removed], declined(Refusal::Declined));
        assert_eq!(results[other], refused(Refusal::Declined));
        assert_eq!(mac.phones.is_known(&phone.id()), !on_the_mac);
        assert_eq!(phone.macs.is_known(&mac.id()), on_the_mac);
    }
}

/// The storage can be slow, and the person removes the device just then.
#[test]
fn removing_a_device_while_it_is_stored_wins() {
    for on_the_mac in [true, false] {
        let (mac, phone) = (Mac::new(), Phone::new());
        mac.pairing.open(None).unwrap();
        let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
        let (on_mac, on_phone) = (on_mac.unwrap(), on_phone.unwrap());
        on_mac.answerer().equal();
        on_phone.answerer().equal();
        let mut undone = false;
        let (result, other) = thread::scope(|scope| {
            let (one, other) = if on_the_mac {
                (on_mac, on_phone)
            } else {
                (on_phone, on_mac)
            };
            let other = scope.spawn(|| other.wait(|_| true, |_| {}));
            let save = |_: &Paired| {
                // Closing the screen is too late now.
                if on_the_mac {
                    mac.pairing.close();
                    mac.pairing.remove(&phone.id());
                } else {
                    phone.pairing.close();
                    phone.pairing.remove(&mac.id());
                }
                true
            };
            (one.wait(save, |_| undone = true), other.join().unwrap())
        });
        assert_eq!(result, declined(Refusal::Declined));
        assert_eq!(other, refused(Refusal::Declined));
        assert!(undone);
        assert!(!mac.phones.is_known(&phone.id()));
        assert!(!phone.macs.is_known(&mac.id()));
        assert!(mac.pairing.open(None).is_ok());
    }
}

/// Otherwise a Mac could try more often.
#[test]
fn an_attempt_that_the_person_cancels_counts_too() {
    let (mac, phone) = (Mac::new(), Phone::new());
    for count in 1..=3 {
        mac.pairing.open(None).unwrap();
        let (on_mac, on_phone) = phone.asks(&mac, Way::Address);
        phone.pairing.close();
        drop((on_mac, on_phone));
        assert_eq!(phone.pairing.failures(), count);
    }
    let (_, on_phone) = phone.asks(&mac, Way::Address);
    assert_eq!(on_phone.unwrap_err(), PairingError::TooMany);
}

/// It got the digits, and then neither answers nor hangs up.
#[test]
fn declining_never_takes_long() {
    let mac = Mac::new();
    mac.pairing.open(None).unwrap();
    let (rogue, question) = Rogue::with_question(&mac);
    let answerer = question.answerer();
    let start = std::time::Instant::now();
    let wait = thread::spawn(|| question.wait(|_| true, |_| {}));
    answerer.decline();
    assert_eq!(wait.join().unwrap(), declined(Refusal::Declined));
    assert!(start.elapsed() < Duration::from_secs(5));
    drop(rogue);
}

/// A device that doesn't follow the rules of the app.
struct Rogue(Stranger, Side);

impl Rogue {
    fn on_phone(mac: &Mac) -> (Self, thread::JoinHandle<Asked>) {
        let (socket, asked) = mac.answers();
        let any = WhichMac::AnyWithComparison;
        let stranger = connect_to_pair(socket, key(), any, TIME).unwrap();
        (Self(stranger, Side::Phone), asked)
    }

    /// Exchanges the numbers, so the Mac asks its person.
    fn with_question(mac: &Mac) -> (Self, Question) {
        let (mut rogue, asked) = Self::on_phone(mac);
        rogue.say(&Word::StartWithAddress);
        assert!(matches!(rogue.hear(), Ok(Word::Commit(_))));
        rogue.say(&Word::Number([7; 16]));
        assert!(matches!(rogue.hear(), Ok(Word::Number(_))));
        (rogue, asked.join().unwrap().unwrap())
    }

    fn say(&self, word: &Word) {
        self.0.send(&word.encode(self.1)).unwrap();
    }

    fn hear(&mut self) -> Result<Word, PairingError> {
        hear(&mut self.0, self.1.other())
    }
}

/// While the persons compare, nobody gets further by claiming that they are done.
#[test]
fn nothing_can_be_skipped() {
    let steps = [
        vec![Word::Name("Pixel".into())],
        vec![Word::Equal, Word::Name("Pixel".into())],
        vec![Word::Equal, Word::Saved],
        vec![Word::Equal, Word::Equal],
        vec![Word::Saved],
        vec![Word::Number([0; 16])],
    ];
    for words in steps {
        let mac = Mac::new();
        mac.pairing.open(None).unwrap();
        let (mut rogue, asked) = Rogue::on_phone(&mac);
        rogue.say(&Word::StartWithAddress);
        assert!(matches!(rogue.hear(), Ok(Word::Commit(_))));
        rogue.say(&Word::Number([7; 16]));
        assert!(matches!(rogue.hear(), Ok(Word::Number(_))));
        for word in &words {
            // The Mac may have hung up before the last one.
            let _ = rogue.0.send(&word.encode(Side::Phone));
        }
        let question = asked.join().unwrap().unwrap();
        let result = question.wait(|_| panic!("must not be saved"), |_| {});
        let error = PairingError::Link(LinkError::Format(FormatError::OutOfOrder));
        assert_eq!(result, Err(error), "{words:?}");
        assert_eq!(mac.pairing.failures(), 1);
    }
}

#[test]
fn a_phone_that_begins_wrongly_is_refused() {
    for word in [Word::Equal, Word::Number([0; 16]), Word::Saved] {
        let mac = Mac::new();
        mac.pairing.open(None).unwrap();
        let (rogue, asked) = Rogue::on_phone(&mac);
        rogue.say(&word);
        assert!(asked.join().unwrap().is_err());
        // It hasn't begun, so the right phone can still come.
        assert_eq!(mac.pairing.failures(), 0);
        let (on_mac, on_phone) = Phone::new().asks(&mac, Way::Address);
        assert!(on_mac.is_ok() && on_phone.is_ok());
    }
}

/// Talks to a phone as a Mac that it doesn't know.
fn rogue_mac(phone: &Phone, acts: impl FnOnce(&mut Rogue) + Send + 'static) -> Asked {
    let (end, socket) = sockets();
    let everybody = Devices::default();
    everybody.let_strangers_in(TIME);
    let door = Door::new(key(), everybody, Limits::default()).unwrap();
    let visitor = door.enter(end).unwrap();
    let mac = thread::spawn(move || {
        let Ok(Met::Stranger(stranger)) = visitor.meet() else {
            panic!("should be a stranger");
        };
        let mut rogue = Rogue(stranger, Side::Mac);
        assert_eq!(rogue.hear(), Ok(Word::StartWithAddress));
        acts(&mut rogue);
    });
    let asked = phone.connect(socket, Way::Address);
    mac.join().unwrap();
    asked
}

/// A Mac that chooses its number only after it knows that of the phone could try until the
/// digits are equal.
#[test]
fn a_mac_that_changes_its_number_is_caught() {
    let phone = Phone::new();
    let asked = rogue_mac(&phone, |rogue| {
        rogue.say(&Word::Commit([1; 32]));
        assert!(matches!(rogue.hear(), Ok(Word::Number(_))));
        rogue.say(&Word::Number([2; 16]));
        assert_eq!(rogue.hear(), Err(PairingError::Refused(Refusal::Declined)));
    });
    assert_eq!(asked.unwrap_err(), PairingError::NotPrivate);
    assert_eq!(phone.pairing.failures(), 1);
}

/// Once the other side has seen the number of the phone, it could know that the digits won't be
/// equal. If it gives up then, that must not be a free attempt.
#[test]
fn giving_up_early_counts_too() {
    let phone = Phone::new();
    let asked = rogue_mac(&phone, |rogue| {
        rogue.say(&Word::No(Refusal::Busy));
    });
    assert_eq!(asked.map(|_| ()), refused(Refusal::Busy));
    assert_eq!(phone.pairing.failures(), 0);
    for count in 1..=3 {
        let asked = rogue_mac(&phone, move |rogue| {
            rogue.say(&Word::Commit([1; 32]));
            assert!(matches!(rogue.hear(), Ok(Word::Number(_))));
            if count == 2 {
                rogue.0.sender().close();
            } else {
                rogue.say(&Word::No(Refusal::Busy));
            }
        });
        assert!(asked.is_err());
        assert_eq!(phone.pairing.failures(), count);
    }

    // The same on the Mac.
    let mac = Mac::new();
    mac.pairing.open(None).unwrap();
    let (mut rogue, asked) = Rogue::on_phone(&mac);
    rogue.say(&Word::StartWithAddress);
    assert!(matches!(rogue.hear(), Ok(Word::Commit(_))));
    rogue.say(&Word::No(Refusal::Busy));
    assert!(asked.join().unwrap().is_err());
    assert_eq!(mac.pairing.failures(), 1);
}

#[test]
fn silent_phones_dont_fill_the_mac() {
    let mac = Mac::new();
    mac.pairing.open(None).unwrap();
    let silent: Vec<_> = (0..4).map(|_| Rogue::on_phone(&mac)).collect();
    // Whoever has a connection has its place already.
    let (on_mac, on_phone) = Phone::new().asks(&mac, Way::Address);
    assert_eq!(on_mac.unwrap_err(), PairingError::Link(LinkError::TooMany));
    assert_eq!(on_phone.map(|_| ()), refused(Refusal::Busy));
    for (rogue, asked) in silent {
        drop(rogue);
        assert!(asked.join().unwrap().is_err());
    }
    assert!(Phone::new().asks(&mac, Way::Address).0.is_ok());
}

/// Whoever sits in the middle has two connections with different secrets, so the digits differ.
/// These are the values of version 1, which must never change.
#[test]
fn everything_counts_for_the_digits() {
    let attempt = |change: usize| {
        let bytes = |n: usize| [u8::from(change == n) + u8::try_from(n).unwrap(); 32];
        Attempt {
            version: 1 + u16::from(change == 1),
            kind: if change == 2 {
                Kind::Address
            } else {
                Kind::Code
            },
            mac: Fingerprint::new(bytes(3)),
            phone: Fingerprint::new(bytes(4)),
            binding: bytes(5),
        }
    };
    let own = attempt(0);
    let (mac, phone) = ([8; 16], [9; 16]);
    for change in 1..=5 {
        let other = attempt(change);
        assert_ne!(other.digits(&mac, &phone), own.digits(&mac, &phone));
        assert_ne!(other.commitment(&mac), own.commitment(&mac));
    }
    assert_ne!(own.digits(&[7; 16], &phone), own.digits(&mac, &phone));
    assert_ne!(own.digits(&mac, &[7; 16]), own.digits(&mac, &phone));
    // Worked out with another program.
    assert_eq!(own.digits(&mac, &phone).to_string(), "888697");
    assert_eq!(own.commitment(&mac)[..4], [0xad, 0x27, 0xef, 0x2c]);
    assert_eq!(Digits(42).to_string(), "000042");
}

#[test]
fn every_message_can_be_read_again() {
    let both = [
        Word::Number([3; 16]),
        Word::Equal,
        Word::Name("Pixel".into()),
        Word::Name(String::new()),
        Word::Saved,
    ];
    let both = both.into_iter().chain(Refusal::ALL.map(Word::No));
    let mac = both.clone().chain([Word::Commit([4; 32])]);
    let phone = both.chain([Word::StartWithCode([5; 16]), Word::StartWithAddress]);
    let text = include_str!("../../../docs/wifi-messages.md");
    for (side, words) in [
        (Side::Mac, mac.collect::<Vec<_>>()),
        (Side::Phone, phone.collect()),
    ] {
        for word in words {
            let bytes = word.encode(side);
            let body = &bytes[4..];
            assert!(body.len() <= 64);
            assert_eq!(Word::decode(side, body), Ok(word.clone()));
            assert!(Word::decode(side.other(), body).is_err());
            let has_open_end = matches!(word, Word::Name(_));
            assert!(has_open_end || Word::decode(side, &[body, &[0]].concat()).is_err());
            assert!(has_open_end || Word::decode(side, &body[..body.len() - 1]).is_err());
            // And it is described.
            let name = format!("{word:?}");
            let name = name.split('(').next().unwrap();
            let row = text
                .lines()
                .find(|line| line.contains(&format!("| `{name}` |")));
            assert!(row.unwrap().contains(&format!("`{:02x}`", body[0])));
        }
    }
    for (number, why) in Refusal::ALL.iter().enumerate() {
        assert_eq!(*why as usize, number);
        assert!(text.contains(&format!("| {number} | `{why:?}`: ")));
    }
    assert!(Word::decode(Side::Mac, &[0x6f, 6]).is_err());
    assert!(Word::decode(Side::Mac, &[&[0x63][..], &[b'a'; 61]].concat()).is_err());
    assert!(Word::decode(Side::Mac, &[0x63, 0xff]).is_err());
    assert!(Word::decode(Side::Mac, &[]).is_err());
    assert_eq!(words::shorten(&"ä".repeat(40)).len(), 60);
    assert_eq!(words::clean(" a\u{200b}\u{2067}b\u{7} "), "ab");
    let unseen = "\u{34f}\u{115f}\u{1160} \u{2800}\u{3164}\u{ffa0}\u{fe0f}\u{e0101}";
    assert_eq!(words::clean(unseen), "");
    assert_eq!(
        words::clean("Vera's Mac 📱 Ферибот 渡轮"),
        "Vera's Mac 📱 Ферибот 渡轮"
    );
}

#[test]
fn a_code_can_be_read_again_and_fits_into_a_terminal() {
    let v6 = |last| IpAddr::V6(Ipv6Addr::new(0xfd00, 1, 2, 3, 4, 5, 6, last));
    let v4 = |last| IpAddr::V4(Ipv4Addr::new(10, 0, 0, last));
    for (addresses, expected) in [
        (vec![v4(1)], 1),
        (vec![v6(1)], 1),
        (vec![v4(1), v6(1)], 2),
        (vec![v6(1), v6(2), v4(1)], 2),
        (vec![v4(1), v4(2), v4(3), v4(4), v4(5)], 4),
    ] {
        let code = Code::new(&addresses, 65_535, [0xa5; 16], [0x5a; 16]);
        assert_eq!(code.addresses.len(), expected);
        assert_eq!(code.addresses[0].ip(), addresses[0]);
        let text = code.text();
        let read = Code::read(&text).unwrap();
        assert_eq!(read.addresses, code.addresses);
        assert!(read.key == code.key && read.mac == code.mac);

        // Two lines of squares fit into one line of text, with a border of four squares.
        #[cfg(not(target_os = "android"))]
        {
            let squares = code.squares().unwrap();
            assert!(squares.iter().all(|line| line.len() == squares.len()));
            let size = squares.len() + 8;
            assert!(size <= 80 && size.div_ceil(2) <= 21, "{size}");
        }

        for end in 0..text.len() {
            assert!(Code::read(&text[..end]).is_none_or(|read| {
                // An address may be missing, but nothing else.
                read.addresses.len() < code.addresses.len()
            }));
        }
        assert!(Code::read(&text.to_lowercase()).is_none());
        assert!(Code::read(&format!("{}A", *text)).is_none());
    }
    for address in [
        "127.0.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "fe80::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:192.168.1.20",
    ] {
        let address: IpAddr = address.parse().unwrap();
        // One that can't work doesn't take the place of others.
        let code = Code::new(&[address, v4(1)], 1, [0; 16], [0; 16]);
        assert_eq!(code.addresses, [(v4(1), 1).into()]);
        // And from others it isn't accepted.
        let code = Code {
            addresses: vec![(address, 1).into()],
            ..code
        };
        assert!(Code::read(&code.text()).is_none(), "{address}");
    }
    assert!(Code::read(&Code::new(&[v4(1)], 0, [0; 16], [0; 16]).text()).is_none());
    assert!(Code::read(&Code::new(&[], 1, [0; 16], [0; 16]).text()).is_none());
    for other in [
        "",
        "FRGT1:",
        "https://example.com",
        "WIFI:S:x;;",
        "FRGT2:AAAA",
    ] {
        assert!(Code::read(other).is_none());
    }
    // It can't get into a log.
    assert_eq!(
        format!("{:?}", Code::new(&[v4(1)], 1, [1; 16], [2; 16])),
        "Code(…)"
    );
}

#[test]
fn the_real_clock_goes_on() {
    let own = key().public_key().fingerprint();
    let pairing = MacPairing::new(Devices::default(), own, "Mac");
    let before = pairing.time();
    thread::sleep(Duration::from_millis(20));
    let passed = pairing.time().checked_sub(before).unwrap();
    assert!((Duration::from_millis(20)..TIME).contains(&passed));
}
