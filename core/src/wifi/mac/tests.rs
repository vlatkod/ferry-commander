// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Mac's side, with a phone that works, and with one that sends whatever a test wants.

use std::fs::{self, File};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use ferry_link::{Devices, Door, Limits, Link, Met, PrivateKey, connect};
use ferry_messages::{Answer, Date, Farewell, Item as Listed, ItemKind, Name, Piece};
use ferry_messages::{Problem, Request};
use futures_executor::block_on;
use futures_util::{FutureExt, StreamExt};

use super::{PairedPhone, Patience, WifiPhones};
use crate::change::Deleted;
use crate::transport::{
    Address, Change, Connection, Item, ObjectId, Proof, SendFailure, Small, Transport,
};
use crate::wifi::ServeEnd;
use crate::wifi::tests::{Phone, key, links};
use crate::{
    ChangeError, DateTime, DeviceId, DeviceManager, DevicePath, EntryKind, Error, Stop, StorageId,
};

const QUICK: Patience = Patience {
    back_soon: Duration::from_millis(300),
    busy: Duration::from_millis(50),
    ping: Duration::from_secs(10),
    longest_answer: Duration::from_secs(10),
    hangs_up: Duration::from_secs(10),
};
const TIME: Duration = Duration::from_secs(15);
const STORAGE: StorageId = StorageId(1);

fn id() -> DeviceId {
    DeviceId::paired([7; 16])
}

fn paired(phone: &Phone) -> PairedPhone {
    PairedPhone {
        id: id(),
        fingerprint: phone.key.public_key().fingerprint(),
        name: Some("Pixel".into()),
    }
}

/// A phone that is known, and that connects.
fn connected(phone: &Phone) -> (WifiPhones, JoinHandle<ServeEnd>) {
    let phones = WifiPhones::with_patience([paired(phone)], QUICK);
    let (link, serving) = phone.links_to(key());
    assert!(phones.connected(link));
    ask(&phones);
    (phones, serving)
}

/// After this, the phone knows about the connection too.
fn ask(phones: &WifiPhones) {
    assert!(block_on(open(phones).storages()).is_ok());
}

/// Its address, and why it isn't there.
fn look(phones: &WifiPhones) -> (Address, Option<Error>) {
    let found = block_on(phones.discover()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].device.id, id());
    (found[0].address, found[0].absent.clone())
}

fn open(phones: &WifiPhones) -> Box<dyn Connection> {
    block_on(phones.connect(look(phones).0)).unwrap()
}

/// Waits until the phone is absent for this reason.
fn wait_for(phones: &WifiPhones, absent: &Error) {
    let start = Instant::now();
    while look(phones).1.as_ref() != Some(absent) {
        assert!(start.elapsed() < Duration::from_secs(10), "{absent:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn items(connection: &dyn Connection) -> Vec<Result<Item, Error>> {
    block_on(async {
        let mut items = match connection.list(STORAGE, None).await {
            Ok(items) => items,
            Err(error) => return vec![Err(error)],
        };
        let mut all = Vec::new();
        while let Some(item) = items.next().await {
            all.push(item);
        }
        all
    })
}

fn find(connection: &dyn Connection, name: &str) -> ObjectId {
    let mut items = items(connection).into_iter();
    let found = items.find_map(|item| match item {
        Ok(Item::Known(object, entry)) if entry.name == name => Some(object),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no {name}"))
}

/// All bytes of a file, and what proves that it is still the same.
fn read(connection: &dyn Connection, file: ObjectId, size: u64) -> Result<(Vec<u8>, Proof), Error> {
    block_on(async {
        let mut contents = connection.read(STORAGE, file, size, 0).await?.unwrap();
        let mut all = Vec::new();
        while let Some(bytes) = contents.next().await {
            all.extend(bytes?);
        }
        Ok((all, contents.proof()))
    })
}

/// So that a change right after it can't go unnoticed.
fn make_old(phone: &Phone, name: &str) {
    let file = File::options().write(true).open(phone.path(name)).unwrap();
    let date = SystemTime::now() - Duration::from_hours(1);
    file.set_modified(date).unwrap();
}

fn name_of(phones: &WifiPhones) -> Option<String> {
    block_on(phones.discover()).unwrap()[0].device.name.clone()
}

fn wait_for_name(phones: &WifiPhones, name: &str) {
    let start = Instant::now();
    while name_of(phones).as_deref() != Some(name) {
        assert!(start.elapsed() < TIME, "{:?}", name_of(phones));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_phone_says_how_it_is_called() {
    let phone = Phone::new();
    let (phones, _) = connected(&phone);
    let (sender, named) = mpsc::channel();
    phones.when_named(move |id, name| {
        let _ = sender.send((id.clone(), name.to_owned()));
    });
    // It hasn't said anything yet, so the name from pairing stays.
    assert_eq!(name_of(&phones).as_deref(), Some("Pixel"));
    let mut changes = phones.changes().unwrap();
    phone.server.rename("Vera's \u{202e}phone\n");
    wait_for_name(&phones, "Vera's phone");
    assert!(changes.next().now_or_never().is_some());
    assert_eq!(
        named.recv_timeout(TIME).unwrap(),
        (id(), "Vera's phone".into())
    );
    // Nothing that can be seen changes nothing. The next one is too long.
    phone.server.rename("\u{200b}");
    ask(&phones);
    phone.server.rename(&"長".repeat(80));
    let long = "長".repeat(30);
    wait_for_name(&phones, &long);
    assert_eq!(named.recv_timeout(TIME).unwrap(), (id(), long.clone()));
    // Whoever connects later learns it too.
    let (link, _serving) = phone.links_to(key());
    let others = WifiPhones::with_patience([paired(&phone)], QUICK);
    assert!(others.connected(link));
    wait_for_name(&others, &long);
}

#[test]
fn a_phone_that_is_lost_is_expected_back_for_a_while() {
    let phone = Phone::new();
    let phones = WifiPhones::with_patience([paired(&phone)], QUICK);
    let mut changes = phones.changes().unwrap();
    assert_eq!(look(&phones).1, Some(Error::Away));
    assert!(block_on(phones.connect(look(&phones).0)).is_err());

    let (link, serving) = phone.links_to(key());
    assert!(phones.connected(link));
    let (first, absent) = look(&phones);
    assert_eq!(absent, None);
    assert_eq!(block_on(changes.next()), Some(Change::Arrived));
    let connection = open(&phones);
    assert_eq!(block_on(connection.storages()).unwrap().len(), 1);

    let start = Instant::now();
    phone.server.stop(Farewell::Ended);
    // It didn't have to wait for a Mac that still holds the connection.
    assert!(start.elapsed() < Duration::from_millis(500));
    assert_eq!(serving.join().unwrap(), ServeEnd::ByPhone);
    assert_eq!(block_on(changes.next()), Some(Change::Left(first)));
    wait_for(&phones, &Error::Reconnecting);
    assert_eq!(block_on(connection.storages()), Err(Error::Disconnected));
    assert_eq!(block_on(changes.next()), Some(Change::Arrived));
    assert_eq!(look(&phones).1, Some(Error::Away));

    // It has another address now, so nobody mistakes the old connection for the new one.
    phone.server.start();
    let (link, _serving) = phone.links_to(key());
    assert!(phones.connected(link));
    let (second, absent) = look(&phones);
    assert_eq!(absent, None);
    assert_ne!(first, second);
    assert!(block_on(phones.connect(first)).is_err());
    assert!(block_on(open(&phones).storages()).is_ok());
}

#[test]
fn a_phone_that_comes_back_in_time_stays() {
    let phone = Phone::new();
    let (phones, serving) = connected(&phone);
    phone.server.stop(Farewell::Ended);
    serving.join().unwrap();
    wait_for(&phones, &Error::Reconnecting);
    phone.server.start();
    let (link, _serving) = phone.links_to(key());
    assert!(phones.connected(link));
    thread::sleep(QUICK.back_soon * 2);
    assert_eq!(look(&phones).1, None);
}

#[test]
fn the_reason_for_a_goodbye_arrives() {
    let phone = Phone::new();
    for (why, absent) in [
        (Farewell::Stopped, Error::Away),
        (Farewell::Removed, Error::NotPaired),
    ] {
        phone.server.start();
        let (phones, _serving) = connected(&phone);
        phone.server.stop(why);
        wait_for(&phones, &absent);
        thread::sleep(QUICK.back_soon * 2);
        assert_eq!(look(&phones).1, Some(absent));
    }

    phone.server.start();
    let (phones, serving) = connected(&phone);
    phones.disconnect(&id(), Farewell::Stopped);
    assert_eq!(serving.join().unwrap(), ServeEnd::ByMac(Farewell::Stopped));
    assert_eq!(look(&phones).1, Some(Error::Away));

    let (link, serving) = phone.links_to(key());
    assert!(phones.connected(link));
    ask(&phones);
    phones.remove(&id());
    assert_eq!(serving.join().unwrap(), ServeEnd::ByMac(Farewell::Removed));
    assert_eq!(block_on(phones.discover()).unwrap().len(), 0);
    // It is unknown now.
    let (link, serving) = phone.links_to(key());
    assert!(!phones.connected(link));
    assert!(matches!(serving.join().unwrap(), ServeEnd::Lost(_)));
}

#[test]
fn the_reason_arrives_during_an_upload_too() {
    let phone = Phone::new();
    for number in 0..10 {
        let (phones, serving) = connected(&phone);
        let connection = open(&phones);
        let name = number.to_string();
        let upload = connection.send(STORAGE, None, &name, 50_000_000, None);
        let mut upload = block_on(upload).unwrap();
        block_on(upload.write(vec![1; 5_000_000])).unwrap();
        phones.disconnect(&id(), Farewell::Stopped);
        assert_eq!(serving.join().unwrap(), ServeEnd::ByMac(Farewell::Stopped));
    }
}

#[test]
fn a_phone_that_is_expected_back_can_be_given_up() {
    let phone = Phone::new();
    let phones = WifiPhones::with_patience([paired(&phone)], Patience::default());
    let (link, _serving) = phone.links_to(key());
    assert!(phones.connected(link));
    ask(&phones);
    phone.server.stop(Farewell::Ended);
    wait_for(&phones, &Error::Reconnecting);
    let mut changes = phones.changes().unwrap();
    phones.disconnect(&id(), Farewell::Stopped);
    assert_eq!(look(&phones).1, Some(Error::Away));
    assert_eq!(changes.next().now_or_never(), Some(Some(Change::Arrived)));

    // One that has removed this Mac doesn't come back, whatever happens here.
    phone.server.start();
    let (link, _serving) = phone.links_to(key());
    assert!(phones.connected(link));
    ask(&phones);
    phone.server.stop(Farewell::Removed);
    wait_for(&phones, &Error::NotPaired);
    phones.disconnect_all(Farewell::Ended);
    assert_eq!(look(&phones).1, Some(Error::NotPaired));
}

#[test]
fn a_phone_that_is_paired_again_is_there_once() {
    let phone = Phone::new();
    let (phones, serving) = connected(&phone);
    let old = look(&phones).0;
    let again = PairedPhone {
        id: DeviceId::paired([8; 16]),
        ..paired(&phone)
    };
    phones.add(again.clone());
    assert!(matches!(serving.join().unwrap(), ServeEnd::Lost(_)));
    let (link, _serving) = phone.links_to(key());
    assert!(phones.connected(link));
    let found = block_on(phones.discover()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((&found[0].device.id, &found[0].absent), (&again.id, &None));
    assert_ne!(found[0].address, old);

    // The same ID with another key is another phone.
    let other = PairedPhone {
        fingerprint: key().public_key().fingerprint(),
        ..again
    };
    phones.add(other);
    let found = block_on(phones.discover()).unwrap();
    assert_eq!((found.len(), &found[0].absent), (1, &Some(Error::Away)));
    let (link, _serving) = phone.links_to(key());
    assert!(!phones.connected(link));
}

#[test]
fn a_new_connection_replaces_the_old_one() {
    let phone = Phone::new();
    let (phones, old) = connected(&phone);
    let connection = open(&phones);
    let (link, _new) = phone.links_to(key());
    assert!(phones.connected(link));
    assert!(matches!(old.join().unwrap(), ServeEnd::Lost(_)));
    assert_eq!(block_on(connection.storages()), Err(Error::Disconnected));
    thread::sleep(QUICK.back_soon * 2);
    assert_eq!(look(&phones).1, None);
    assert!(block_on(open(&phones).storages()).is_ok());
    // Closing a session doesn't end the connection.
    block_on(open(&phones).close());
    assert!(block_on(open(&phones).storages()).is_ok());
}

/// Both arrive at the same moment, and the older one is slower on its way to the list.
#[test]
fn an_older_connection_does_not_replace_a_newer_one() {
    let phone = Phone::new();
    let mac = key();
    let devices = Devices::new([phone.key.public_key().fingerprint()]);
    let macs = Devices::new([mac.public_key().fingerprint()]);
    let door = Door::new(mac, devices, Limits::default()).unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let arrive = || {
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let visitor = door.enter(listener.accept().unwrap().0).unwrap();
        thread::scope(|scope| {
            let connecting = scope.spawn(|| connect(socket, phone.key.clone(), &macs, TIME));
            let Met::Known(link) = visitor.meet().unwrap() else {
                panic!("the phone is known");
            };
            (link, connecting.join().unwrap().unwrap())
        })
    };
    let (old, _old_phone) = arrive();
    let (new, new_phone) = arrive();
    let newer = new.sender.clone();
    let phones = WifiPhones::new([paired(&phone)]);
    let server = Arc::clone(&phone.server);
    let serving = thread::spawn(move || server.serve(new_phone));
    assert!(phones.connected(new));
    assert!(!phones.connected(old));
    assert!(!newer.is_closed());
    ask(&phones);
    phones.disconnect_all(Farewell::Stopped);
    serving.join().unwrap();
}

#[test]
fn only_what_was_copied_is_deleted() {
    let phone = Phone::new();
    for name in ["same", "changed"] {
        phone.write(name, "contents");
        make_old(&phone, name);
    }
    let (phones, _serving) = connected(&phone);
    let connection = open(&phones);
    let delete = |name, proof| {
        let file = find(&*connection, name);
        block_on(connection.delete_copied(STORAGE, file, proof)).unwrap()
    };
    let copy = |name| {
        let file = find(&*connection, name);
        let (bytes, proof) = read(&*connection, file, 8).unwrap();
        assert_eq!(bytes, b"contents");
        proof
    };
    let (same, changed) = (copy("same"), copy("changed"));
    assert!(matches!(same, Proof::Revision(_)));
    phone.write("changed", "CONTENTS");
    make_old(&phone, "changed");
    assert_eq!(delete("changed", changed), Err(Error::Changed));
    assert_eq!(delete("same", Proof::Looks), Err(Error::Changed));
    assert_eq!(delete("same", same), Ok(()));
    assert!(phone.path("changed").exists() && !phone.path("same").exists());
}

#[test]
fn deleting_a_folder_can_be_stopped_in_the_middle() {
    let phone = Phone::that_deletes_slowly();
    for number in 0..20 {
        phone.write(&format!("Trip/{number}"), "x");
    }
    let (phones, serving) = connected(&phone);
    let connection = open(&phones);
    let left = || std::fs::read_dir(phone.path("Trip")).map_or(0, Iterator::count);
    let trip = find(&*connection, "Trip");
    let stop = Stop::new();
    stop.stop();
    let deleted = block_on(connection.delete_until(STORAGE, trip, &stop)).unwrap();
    // The phone was still looking.
    assert_eq!(deleted, Ok(Deleted::Stopped { is_any_gone: false }));
    block_on(connection.storages()).unwrap();
    assert_eq!(left(), 20);

    let deleted = block_on(connection.delete_until(STORAGE, trip, &Stop::new()));
    assert_eq!(deleted, Ok(Ok(Deleted::All)));
    assert!(!phone.path("Trip").exists());
    drop(connection);
    phones.disconnect_all(Farewell::Ended);
    serving.join().unwrap();
}

#[test]
fn whoever_stops_in_the_middle_learns_that_a_part_is_gone() {
    let phone = Phone::that_deletes_slowly();
    for number in 0..3_000 {
        phone.write(&format!("Trip/{number}"), "");
    }
    let (phones, _) = connected(&phone);
    let manager = DeviceManager::with_transport(Box::new(phones));
    let session = block_on(manager.open(&id())).unwrap();
    let left = || std::fs::read_dir(phone.path("Trip")).map_or(0, Iterator::count);
    let trip = DevicePath::new("/Trip").unwrap();
    let stop = Stop::new();
    let delete = || {
        let looks = (EntryKind::Folder, None);
        block_on(session.delete_listed(STORAGE, &trip, looks, &stop))
    };
    let result = thread::scope(|scope| {
        let deleting = scope.spawn(delete);
        while left() == 3_000 && !deleting.is_finished() {
            thread::sleep(Duration::from_millis(1));
        }
        stop.stop();
        deleting.join().unwrap()
    });
    assert_eq!(result, Err(ChangeError::StoppedInside));
    assert!((1..3_000).contains(&left()), "{}", left());
}

/// Something goes wrong after a part of a folder is gone.
#[test]
fn a_folder_that_is_partly_gone_is_never_called_untouched() {
    let problems = [Some(Problem::Denied), Some(Problem::Changed), None];
    for problem in problems {
        let script = move |mut phone: Script| {
            let is_delete = |request: Option<Request>, on: bool| matches!(request, Some(Request::Delete { goes_on, .. }) if goes_on == on);
            assert!(is_delete(phone.next(), false));
            phone.say(&Answer::Deleting { is_any_gone: true });
            assert!(is_delete(phone.next(), true));
            if let Some(problem) = problem {
                phone.say(&Answer::Failed { problem });
                assert!(matches!(phone.next(), None | Some(Request::Goodbye { .. })));
            }
        };
        play(QUICK, script, |_, connection| {
            let result = block_on(connection.delete_until(STORAGE, ObjectId(1), &Stop::new()));
            if problem.is_some() {
                assert!(
                    matches!(result, Ok(Err(Error::Device { .. }))),
                    "{result:?}"
                );
            } else {
                // Nobody knows more.
                assert!(result.is_err(), "{result:?}");
            }
        });
    }
}

/// Whoever stops isn't blamed for what the phone couldn't do, and nothing is called gone that isn't.
#[test]
fn the_phone_says_whether_anything_is_gone() {
    let changed = Answer::Failed {
        problem: Problem::Changed,
    };
    let deleting = |is_any_gone| Answer::Deleting { is_any_gone };
    let stopped = |is_any_gone| Ok(Deleted::Stopped { is_any_gone });
    let cases = [
        (true, vec![deleting(false)], stopped(false)),
        (true, vec![deleting(true)], stopped(true)),
        (true, vec![changed.clone()], Err(Error::Changed)),
        (true, vec![Answer::Done], Ok(Deleted::All)),
        (false, vec![deleting(false), changed], Err(Error::Changed)),
    ];
    for (is_stopped, answers, expected) in cases {
        let script = move |mut phone: Script| {
            for answer in answers {
                assert!(matches!(phone.next(), Some(Request::Delete { .. })));
                phone.say(&answer);
            }
            assert!(matches!(phone.next(), None | Some(Request::Goodbye { .. })));
        };
        play(QUICK, script, |_, connection| {
            let stop = Stop::new();
            if is_stopped {
                stop.stop();
            }
            let result = block_on(connection.delete_until(STORAGE, ObjectId(1), &stop));
            assert_eq!(result, Ok(expected));
        });
    }
}

#[test]
fn what_was_changed_right_before_the_copy_is_not_deleted() {
    let script = |mut phone: Script| {
        for just_changed in [false, true] {
            let Some(Request::Read { length, .. }) = phone.next() else {
                panic!("two parts");
            };
            phone.say_part(
                length.get(),
                &Answer::Reading {
                    size: 1_048_577,
                    modified: None,
                    revision: 1,
                    just_changed,
                },
            );
        }
        // Nobody has asked for the deletion.
        assert!(matches!(phone.next(), None | Some(Request::Goodbye { .. })));
    };
    play(QUICK, script, |_, connection| {
        let file = ObjectId(1);
        // One of the two parts is enough.
        let (_, proof) = read(connection, file, 1_048_577).unwrap();
        assert_eq!(proof, Proof::JustChanged);
        let result = block_on(connection.delete_copied(STORAGE, file, proof));
        assert_eq!(result.unwrap(), Err(Error::Changed));
    });
}

#[test]
fn an_upload_that_nobody_wants_any_more_leaves_nothing() {
    let phone = Phone::new();
    phone.write("taken", "of the person");
    let (phones, serving) = connected(&phone);
    let connection = open(&phones);
    let send = |name: &'static str| connection.send(STORAGE, None, name, 3_000_000, None);

    // Before the phone has answered, and in the middle.
    drop(send("x").now_or_never());
    let mut upload = block_on(send("x")).unwrap();
    block_on(upload.write(vec![1; 2_500_000])).unwrap();
    drop(upload);
    let mut upload = block_on(send("x")).unwrap();
    block_on(upload.write(vec![1; 10])).unwrap();
    assert_eq!(block_on(upload.cancel()), None);
    // The phone has refused it. Cancelling it too would break the rules, and end the connection.
    let refused = block_on(send("taken")).err().unwrap();
    assert!(matches!(refused.reason, SendFailure::Device(_)));
    assert_eq!(refused.left, None);
    assert_eq!(block_on(connection.storages()).unwrap().len(), 1);
    assert_eq!(fs::read(phone.path("taken")).unwrap(), b"of the person");
    assert!(!phone.path("x").exists());

    let mut upload = block_on(send("x")).unwrap();
    let bytes: Vec<u8> = (0..3_000_000_u32).map(|n| n.to_le_bytes()[1]).collect();
    for piece in bytes.chunks(70_000) {
        block_on(upload.write(piece.to_vec())).unwrap();
    }
    let object = block_on(upload.finish()).unwrap();
    assert_eq!(object, find(&*connection, "x"));
    assert!(fs::read(phone.path("x")).unwrap() == bytes);
    phones.disconnect_all(Farewell::Ended);
    assert_eq!(serving.join().unwrap(), ServeEnd::ByMac(Farewell::Ended));
}

#[test]
fn a_lost_connection_ends_an_upload_and_keeps_what_has_arrived() {
    let phone = Phone::new();
    let (phones, serving) = connected(&phone);
    let connection = open(&phones);
    let mut upload = block_on(connection.send(STORAGE, None, "x", 9_000_000, None)).unwrap();
    block_on(upload.write(vec![1; 2_500_000])).unwrap();
    phone.server.stop(Farewell::Ended);
    serving.join().unwrap();
    let failure = block_on(async {
        for _ in 0..9 {
            upload.write(vec![1; 5_000_000]).await?;
        }
        upload.finish().await
    });
    let failure = failure.unwrap_err();
    assert_eq!(failure.reason, SendFailure::Device(Error::Disconnected));
    assert!(phone.path("x").exists());
}

#[test]
fn a_date_is_the_same_on_both_sides() {
    let phone = Phone::new();
    let (phones, _serving) = connected(&phone);
    let connection = open(&phones);
    let date = DateTime::new((2020, 2, 29), (23, 59, 58), Some(-330));
    let upload = block_on(connection.send(STORAGE, None, "x", 0, Some(date))).unwrap();
    block_on(upload.finish()).unwrap();
    let modified = fs::metadata(phone.path("x")).unwrap().modified().unwrap();
    // 2020-03-01 05:29:58 UTC.
    let expected = SystemTime::UNIX_EPOCH + Duration::from_secs(1_583_040_598);
    assert_eq!(modified, expected);
    let Some(Ok(Item::Known(_, entry))) = items(&*connection).pop() else {
        panic!("no x");
    };
    assert!(crate::mac_folder::is_same_date(
        date,
        entry.modified.unwrap()
    ));
}

/// What the phone was asked, and what it answers.
struct Script(Link);

impl Script {
    /// Leaves out what only says that the Mac is there.
    fn next(&mut self) -> Option<Request> {
        loop {
            let request = Request::decode(&self.0.receiver.receive().ok()?).unwrap();
            if request == Request::Ping {
                self.say(&Answer::Done);
                continue;
            }
            return Some(request);
        }
    }

    fn say(&self, answer: &Answer) {
        let _ = self.0.sender.send(&answer.encode().unwrap());
    }

    /// So many bytes of a file.
    fn say_part(&self, length: u32, reading: &Answer) {
        self.say(reading);
        for piece in vec![1; length as usize].chunks(Piece::MAX) {
            let bytes = Piece::new(piece.to_vec()).unwrap();
            self.say(&Answer::Data { bytes });
        }
        self.say(&Answer::Done);
    }

    /// Says this to the next request, whatever it is.
    fn answers(&mut self, answers: &[Answer]) -> Option<Request> {
        let request = self.next()?;
        for answer in answers {
            self.say(answer);
        }
        Some(request)
    }
}

/// Connects a phone that does what `script` says, and returns what `mac` returns.
fn play<T>(
    patience: Patience,
    script: impl FnOnce(Script) + Send + 'static,
    mac: impl FnOnce(&WifiPhones, &dyn Connection) -> T,
) -> T {
    let phone = key();
    let paired = PairedPhone {
        id: id(),
        fingerprint: phone.public_key().fingerprint(),
        name: None,
    };
    let phones = WifiPhones::with_patience([paired], patience);
    let (of_mac, of_phone) = links(key(), phone);
    let playing = thread::spawn(move || script(Script(of_phone)));
    assert!(phones.connected(of_mac));
    let result = mac(&phones, &*open(&phones));
    phones.disconnect_all(Farewell::Ended);
    playing.join().unwrap();
    result
}

fn item(object: u64, name: &str) -> Listed {
    Listed {
        object,
        name: Name::new(name).unwrap(),
        kind: ItemKind::File {
            size: 1,
            revision: 1,
        },
        modified: Date::new(1_700_000_000, 60),
    }
}

fn page(items: Vec<Listed>, more: Option<u32>, has_changed: bool) -> Answer {
    Answer::Items {
        items,
        more,
        has_changed,
        unreadable: 0,
        has_hidden: false,
    }
}

fn names(items: Vec<Result<Item, Error>>) -> Vec<Result<String, Error>> {
    let name = |item| match item {
        Item::Known(_, entry) => entry.name,
        Item::Unreadable => "?".into(),
        Item::NotShared => "hidden".into(),
    };
    items.into_iter().map(|item| item.map(name)).collect()
}

#[test]
fn an_idle_connection_is_kept_alive() {
    let patience = Patience {
        ping: Duration::from_millis(50),
        ..QUICK
    };
    let script = |phone: Script| {
        let mut receiver = phone.0.receiver;
        for _ in 0..3 {
            let request = Request::decode(&receiver.receive().unwrap());
            assert_eq!(request, Ok(Request::Ping));
            let _ = phone.0.sender.send(&Answer::Done.encode().unwrap());
        }
    };
    play(patience, script, |phones, _| {
        wait_for(phones, &Error::Reconnecting);
    });
}

#[test]
fn an_answer_that_never_ends_ends_the_connection() {
    let patience = Patience {
        longest_answer: Duration::from_millis(300),
        ..QUICK
    };
    let script = |mut phone: Script| {
        phone.next();
        for _ in 0..40 {
            phone.say(&Answer::Working);
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(phone.next(), None);
    };
    play(patience, script, |phones, connection| {
        let start = Instant::now();
        assert_eq!(block_on(connection.storages()), Err(Error::Disconnected));
        assert!(start.elapsed() >= patience.longest_answer);
        wait_for(phones, &Error::Reconnecting);
    });
}

#[test]
fn answers_that_break_the_rules_end_the_connection() {
    let data = Answer::Data {
        bytes: Piece::new(vec![1; 5]).unwrap(),
    };
    let wrong = [
        vec![Answer::Done],
        vec![data.clone()],
        vec![page(vec![], None, false), page(vec![], None, false)],
        vec![Answer::Canceled { left: None }],
    ];
    for answers in wrong {
        let script = move |mut phone: Script| {
            phone.answers(&answers);
            assert_eq!(phone.next(), None);
        };
        let start = Instant::now();
        play(QUICK, script, |phones, connection| {
            let _ = items(connection);
            wait_for(phones, &Error::Reconnecting);
        });
        // At once, and not because nothing better came for too long.
        assert!(start.elapsed() < QUICK.longest_answer / 2);
    }
    // More bytes than the Mac has asked for.
    let reading = Answer::Reading {
        size: 3,
        modified: None,
        revision: 1,
        just_changed: false,
    };
    let script = move |mut phone: Script| {
        phone.answers(&[reading, data]);
        assert_eq!(phone.next(), None);
    };
    play(QUICK, script, |_, connection| {
        let result = read(connection, ObjectId(1), 3);
        assert_eq!(result.err(), Some(Error::Disconnected));
    });
}

#[test]
fn a_busy_phone_is_asked_again_but_not_for_ever() {
    let busy = Answer::Failed {
        problem: Problem::Busy,
    };
    let none = Answer::Child { item: None };
    let script = move |mut phone: Script| {
        for _ in 0..2 {
            phone.answers(std::slice::from_ref(&busy));
        }
        phone.answers(&[none]);
        for _ in 0..5 {
            phone.answers(std::slice::from_ref(&busy));
        }
        // Nothing was asked a sixth time. Whoever wants a small picture decides about that.
        phone.answers(std::slice::from_ref(&busy));
        assert!(matches!(phone.next(), None | Some(Request::Goodbye { .. })));
    };
    play(QUICK, script, |_, connection| {
        let start = Instant::now();
        let get = || block_on(connection.child(STORAGE, None, ObjectId(1)));
        assert_eq!(get(), Ok(None));
        assert!(start.elapsed() >= QUICK.busy * 2);
        assert!(get().is_err());
        let picture = block_on(connection.thumbnail(STORAGE, ObjectId(1)));
        assert_eq!(picture, Ok(Small::NotYet));
        thread::sleep(QUICK.busy * 2);
    });
}

#[test]
fn a_folder_that_changes_meanwhile_is_read_again() {
    let script = |mut phone: Script| {
        phone.answers(&[page(vec![item(1, "a")], Some(4), false)]);
        let more = phone.answers(&[page(vec![item(2, "b")], None, true)]);
        assert_eq!(more, Some(Request::More { list: 4 }));
        let again = [item(2, "b"), item(1, "renamed"), item(3, "c")];
        let request = phone.answers(&[page(again.to_vec(), None, false)]);
        assert!(matches!(request, Some(Request::List { .. })));
        // Another one never comes to rest.
        for _ in 0..4 {
            phone.answers(&[page(vec![item(1, "a")], None, true)]);
        }
        assert!(matches!(phone.next(), None | Some(Request::Goodbye { .. })));
    };
    play(QUICK, script, |_, connection| {
        let found = names(items(connection));
        assert_eq!(found, ["a", "b", "c"].map(|name| Ok(name.to_owned())));
        let found = names(items(connection));
        assert_eq!(found, ["a"].map(|name| Ok(name.to_owned())));
    });
}

#[test]
fn a_folder_is_incomplete_if_any_reading_was() {
    let script = |mut phone: Script| {
        phone.answers(&[page(vec![item(1, "a")], None, true)]);
        for _ in 0..3 {
            phone.answers(&[Answer::Items {
                items: vec![item(1, "a")],
                more: None,
                has_changed: true,
                has_hidden: false,
                unreadable: 1,
            }]);
        }
        phone.next();
    };
    play(QUICK, script, |_, connection| {
        let found = items(connection);
        assert!(matches!(
            found[..],
            [Ok(Item::Known(..)), Ok(Item::Unreadable)]
        ));
    });
}

/// It says that it is still working, for ever.
#[test]
fn a_phone_that_ignores_the_goodbye_is_cut_off() {
    let (asked, is_asked) = mpsc::channel();
    let (gone, is_gone) = mpsc::channel();
    let script = move |mut phone: Script| {
        assert_eq!(phone.next(), Some(Request::Storages));
        asked.send(()).unwrap();
        while phone
            .0
            .sender
            .send(&Answer::Working.encode().unwrap())
            .is_ok()
        {
            thread::sleep(Duration::from_millis(10));
        }
        gone.send(()).unwrap();
    };
    let patience = Patience {
        hangs_up: Duration::from_millis(300),
        ..QUICK
    };
    play(patience, script, |phones, connection| {
        // Dropped earlier, it might never be asked.
        let mut storages = connection.storages();
        assert!((&mut storages).now_or_never().is_none());
        is_asked.recv().unwrap();
        let start = Instant::now();
        phones.disconnect(&id(), Farewell::Stopped);
        is_gone.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(4));
    });
}

/// For example while it makes a preview. Otherwise it would connect again.
#[test]
fn a_busy_phone_still_gets_the_reason() {
    let (asked, is_asked) = mpsc::channel();
    let (told, is_told) = mpsc::channel();
    let script = move |mut phone: Script| {
        assert_eq!(phone.next(), Some(Request::Storages));
        asked.send(()).unwrap();
        for _ in 0..25 {
            thread::sleep(Duration::from_millis(100));
            // A phone that can't send believes that the connection was lost.
            let sent = phone.0.sender.send(&Answer::Working.encode().unwrap());
            assert_eq!(sent, Ok(()));
        }
        phone.say(&Answer::Storages {
            access: ferry_messages::Access::AllFiles,
            storages: Vec::new(),
        });
        told.send(phone.next()).unwrap();
    };
    play(QUICK, script, |phones, connection| {
        let mut storages = connection.storages();
        assert!((&mut storages).now_or_never().is_none());
        is_asked.recv().unwrap();
        let start = Instant::now();
        phones.disconnect(&id(), Farewell::Stopped);
        // Nobody here has to wait for the phone.
        assert!(start.elapsed() < Duration::from_secs(2));
        let goodbye = Request::Goodbye {
            reason: Farewell::Stopped,
        };
        let heard = is_told.recv_timeout(Duration::from_secs(8)).unwrap();
        assert_eq!(heard, Some(goodbye));
    });
}

#[test]
fn a_list_that_nobody_reads_to_its_end_is_closed() {
    let (asked, is_asked) = mpsc::channel();
    let (closed, is_closed) = mpsc::channel();
    let script = move |mut phone: Script| {
        phone.answers(&[page(vec![item(1, "a")], Some(4), false)]);
        assert_eq!(phone.next(), Some(Request::CloseList { list: 4 }));
        // This one was dropped before the answer came.
        phone.next();
        asked.send(()).unwrap();
        thread::sleep(Duration::from_millis(20));
        phone.say(&page(vec![item(1, "a")], Some(5), false));
        assert_eq!(phone.next(), Some(Request::CloseList { list: 5 }));
        closed.send(()).unwrap();
    };
    play(QUICK, script, |_, connection| {
        drop(block_on(connection.list(STORAGE, None)).unwrap());
        let mut list = connection.list(STORAGE, None);
        assert!((&mut list).now_or_never().is_none());
        is_asked.recv().unwrap();
        drop(list);
        is_closed.recv().unwrap();
    });
}

#[test]
fn parts_of_different_files_are_never_put_together() {
    let seconds = 1_700_000_000;
    let reading = |size, revision, date| Answer::Reading {
        size,
        modified: date,
        revision,
        just_changed: false,
    };
    let size = 5_000_000_u64;
    let first = (size, 1, Date::new(seconds, 60));
    let others = [
        (size + 1, 1, first.2),
        (size, 2, first.2),
        (size, 1, Date::new(seconds + 1, 60)),
        // Only another time zone.
        (size, 1, Date::new(seconds, 120)),
    ];
    for (number, other) in others.into_iter().enumerate() {
        let script = move |mut phone: Script| {
            let mut is_first = true;
            while let Some(Request::Read { length, .. }) = phone.next() {
                let (size, revision, date) = if is_first { first } else { other };
                is_first = false;
                phone.say_part(length.get(), &reading(size, revision, date));
            }
        };
        play(QUICK, script, |_, connection| {
            let result = read(connection, ObjectId(1), size);
            if number == 3 {
                assert_eq!(result.unwrap().0.len() as u64, size);
            } else {
                assert_eq!(result.err(), Some(Error::Changed));
            }
        });
    }
}

#[test]
fn what_a_full_phone_has_kept_is_known() {
    let script = |mut phone: Script| {
        phone.answers(&[Answer::Done]);
        while let Some(request) = phone.next() {
            let is_last = matches!(&request, Request::Data { bytes } if bytes.as_slice()[0] == 2);
            if is_last {
                phone.say(&Answer::NotSent {
                    problem: Problem::Full,
                    left: Some(9),
                });
                break;
            }
        }
        // It isn't cancelled as well.
        assert!(matches!(phone.next(), None | Some(Request::Goodbye { .. })));
    };
    play(QUICK, script, |_, connection| {
        let mut upload = block_on(connection.send(STORAGE, None, "x", 1, None)).unwrap();
        block_on(upload.write(vec![2])).unwrap();
        let failure = block_on(upload.finish()).unwrap_err();
        assert_eq!(failure.reason, SendFailure::Full);
        assert_eq!(failure.left, Some(ObjectId(9)));
    });
}
