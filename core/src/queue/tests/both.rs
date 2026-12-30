// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One phone with a cable and over Wi-Fi, whose owner says that it is the same one.

use super::*;
use crate::fake::Wireless;
use crate::import::SamePhone;
use crate::{Stop, StorageId};

/// The same phone twice, because each connection describes it in its own way.
struct Both {
    world: World,
    wifi: FakePhone,
}

fn paired() -> DeviceId {
    Wireless::id()
}

fn same() -> SamePhone {
    SamePhone::Yes {
        cable: id(0),
        model: Some("Fake".into()),
    }
}

fn over_wifi(date: DateTime) -> DateTime {
    DateTime {
        utc_offset_minutes: Some(120),
        ..date
    }
}

fn day(number: u8) -> DateTime {
    DateTime {
        day: number,
        ..DATE
    }
}

impl Both {
    fn new() -> Self {
        let mut world = World::new();
        let wifi = FakePhone::default();
        {
            let mut state = wifi.state();
            state.folders = world.state().folders.clone();
            state.free = Some(GIB);
            state.looks_like = Some(("Phone", false, 128));
            state.storage = Some(StorageId(77));
        }
        let transports: Vec<Box<dyn crate::transport::Transport>> = vec![
            Box::new(vec![world.phones[0].clone()]),
            Box::new(Wireless(vec![wifi.clone()])),
        ];
        block_on(world.manager.close(&id(0)));
        world.manager = Arc::new(DeviceManager::with_transports(transports));
        world.source.remove(&id(0));
        Self { world, wifi }
    }

    /// Photos with these numbers, as both connections show them.
    fn put(&self, numbers: std::ops::RangeInclusive<u8>, contents: impl Fn(u8) -> Vec<u8>) {
        for number in numbers {
            let (id, name) = (100 + u64::from(number), format!("{number:02}.jpg"));
            let (date, contents) = (day(number), contents(number));
            let mut state = self.world.state();
            state.put(CAMERA, id, &name, Some(date), &contents);
            let mut state = self.wifi.state();
            state.put(CAMERA, id, &name, Some(over_wifi(date)), &contents);
        }
    }

    /// The watch has opened the phone with this ID, and closed it with the other one.
    fn connect(&self, id: &DeviceId) {
        for other in [self::id(0), paired()] {
            if other != *id {
                self.world.source.remove(&other);
                block_on(self.world.manager.close(&other));
            }
        }
        let start = Instant::now();
        let phones = [&self.world.phones[0], &self.wifi];
        // As the watch does, it doesn't ask during a transfer.
        while phones
            .iter()
            .any(|phone| phone.state().unfinished_reads > 0)
        {
            assert!(start.elapsed() < LIMIT, "a transfer never ends");
            thread::yield_now();
        }
        let open = || {
            let session = block_on(self.world.manager.open(id))?;
            block_on(session.storages())
        };
        // The first question can find out that the connection has ended.
        let storages = open().or_else(|_| open()).unwrap();
        let connections = self.world.manager.opens(id);
        let status = DeviceStatus::Ready { storages };
        self.world.source.set(id, "Fake", status, connections);
    }

    /// The cable is pulled out, and the phone is there over Wi-Fi.
    fn pull_out(&self) {
        self.world.source.remove(&id(0));
        self.world.state().unplugged = true;
        self.connect(&id(0));
    }

    fn plug_in(&self) {
        self.world.source.remove(&id(0));
        self.world.state().unplugged = false;
        self.connect(&id(0));
    }

    fn find(&self, queue: &Queue, id: &DeviceId) -> ImportPlan {
        let session = block_on(self.world.manager.open(id)).unwrap();
        let stop = Stop::new();
        let plan = queue.find_new_photos(&session, Some("Fake"), &stop);
        block_on(plan).unwrap()
    }

    fn import(&self, queue: &Queue, id: &DeviceId, delete_originals: bool) -> usize {
        let plan = self.find(queue, id);
        if plan.photos() > 0 {
            let import = NewImport {
                into: self.world.mac(""),
                by_day: false,
                delete_originals,
            };
            queue.import(&plan, &import).unwrap();
        }
        plan.photos()
    }

    /// Lets the phone answer nothing more after so many bytes over the cable.
    fn stop_after(phone: &FakePhone, bytes: usize) {
        phone.state().on_read = Some(Box::new(move |state, read| {
            if read >= bytes {
                state.broken = true;
                state.unplugged = true;
            }
        }));
    }
}

impl Queue {
    /// Waits until nothing goes on, and everything has worked.
    #[track_caller]
    fn all_done(&self) -> Vec<Transfer> {
        let snapshot = self.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
        for transfer in &snapshot.transfers {
            assert_eq!(transfer.state, TransferState::Done, "{transfer:?}");
        }
        snapshot.transfers.clone()
    }
}

#[test]
fn an_import_goes_on_over_wifi_and_back_with_the_cable() {
    for moves in [false, true] {
        let both = Both::new();
        both.put(1..=6, |number| vec![number; 40 * PIECE]);
        let queue = both.world.open();
        queue.set_same_phone(&paired(), &same()).unwrap();
        both.connect(&id(0));
        // The third one is cut off in the middle.
        let mut left = 2;
        let mut last = 0;
        both.world.state().on_read = Some(Box::new(move |state, read| {
            if read < last {
                left -= 1;
            }
            last = read;
            if left == 0 && read >= 20 * PIECE {
                state.broken = true;
                state.unplugged = true;
            }
        }));
        assert_eq!(both.import(&queue, &id(0), moves), 6);
        queue.wait_for(|_| both.world.state().unplugged);
        both.world.state().on_read = None;
        both.pull_out();
        let transfers = queue.all_done();
        for transfer in &transfers {
            assert_eq!(transfer.outcome.error, None, "{transfer:?}");
            assert_eq!(transfer.outcome.kept, 0);
        }
        let expected: BTreeMap<_, _> = (1..=6_u8)
            .map(|number| (format!("{number:02}.jpg"), vec![number; 40 * PIECE]))
            .collect();
        assert_eq!(both.world.mac_files(), expected);
        queue.wait_until_remembered();
        assert_ne!(both.wifi.state().reads, [] as [u64; 0]);
        // Both ways, nothing is offered twice.
        if !moves {
            assert_eq!(both.find(&queue, &id(0)).photos(), 0);
            both.plug_in();
            assert_eq!(both.find(&queue, &id(0)).photos(), 0);
        }
        queue.end();
    }
}

#[test]
fn photos_that_wait_for_the_phone_over_wifi_come_over_the_cable() {
    let both = Both::new();
    both.put(1..=4, contents);
    let queue = both.world.open();
    both.connect(&paired());
    Both::stop_after(&both.wifi, 1);
    assert_eq!(both.import(&queue, &paired(), false), 4);
    queue.wait_for(|_| both.wifi.state().unplugged);
    both.world.source.remove(&paired());
    queue.set_same_phone(&paired(), &same()).unwrap();
    both.connect(&id(0));
    queue.all_done();
    queue.wait_until_remembered();
    assert_eq!(both.world.mac_files().len(), 4);

    // They were added over Wi-Fi and stay with it. Without the answer, the cable knows none.
    assert_eq!(both.find(&queue, &id(0)).photos(), 0);
    queue
        .set_same_phone(&paired(), &SamePhone::Unknown)
        .unwrap();
    assert_eq!(both.find(&queue, &id(0)).photos(), 4);
    both.wifi.state().on_read = None;
    both.wifi.state().broken = false;
    both.wifi.state().unplugged = false;
    assert_eq!(both.find(&queue, &paired()).photos(), 0);
    queue.end();
}

/// The answer can come from another app, and it still counts after a restart.
#[test]
fn an_answer_is_followed_after_a_restart_and_taken_back() {
    let both = Both::new();
    both.put(1..=3, contents);
    let queue = both.world.open();
    // The watch hasn't seen the phone yet, so everything waits.
    assert_eq!(both.import(&queue, &paired(), false), 3);
    let wait_for = |queue: &Queue, device: DeviceId| {
        queue
            .wait_for(|s| s.transfers.len() == 3 && s.transfers.iter().all(|t| t.device == device));
    };
    wait_for(&queue, paired());
    queue.end();
    let history = ImportHistory::new(both.world.files.path());
    history.set_same_phone(&paired(), &same()).unwrap();

    let queue = both.world.open();
    wait_for(&queue, id(0));
    queue.end();
    // Also if it is taken back while nobody runs.
    history.set_same_phone(&paired(), &SamePhone::No).unwrap();
    let queue = both.world.open();
    wait_for(&queue, paired());
    // Another app says it once more. This one follows with its next search.
    history.set_same_phone(&paired(), &same()).unwrap();
    both.find(&queue, &id(0));
    wait_for(&queue, id(0));
    history
        .set_same_phone(&paired(), &SamePhone::Unknown)
        .unwrap();
    both.find(&queue, &id(0));
    wait_for(&queue, paired());
    queue.end();
}

#[test]
fn the_answer_can_change_while_photos_are_copied() {
    for round in 0..6 {
        let both = Both::new();
        both.put(1..=8, |number| vec![number; 10 * PIECE]);
        let queue = Arc::new(both.world.open());
        both.connect(&paired());
        let mut reads = 0;
        let (say, hear) = std::sync::mpsc::channel();
        both.wifi.state().on_read = Some(Box::new(move |_, _| {
            reads += 1;
            if reads == 5 + round * 7 {
                let _ = say.send(());
            }
            thread::sleep(Duration::from_micros(300));
        }));
        assert_eq!(both.import(&queue, &paired(), false), 8);
        hear.recv_timeout(LIMIT).unwrap();
        queue.set_same_phone(&paired(), &same()).unwrap();
        both.world.source.remove(&paired());
        both.connect(&id(0));
        if round % 2 == 1 {
            queue.set_same_phone(&paired(), &SamePhone::No).unwrap();
            both.world.source.remove(&id(0));
            both.connect(&paired());
        }
        let transfers = queue.all_done();
        assert_eq!(transfers.len(), 8);
        queue.wait_until_remembered();
        assert_eq!(both.world.mac_files().len(), 8, "round {round}");
        let now = if round % 2 == 1 { paired() } else { id(0) };
        assert_eq!(both.find(&queue, &now).photos(), 0);
        Arc::into_inner(queue).unwrap().end();
    }
}

/// As with one connection: what is there when it is copied counts, and only that is deleted.
#[test]
fn a_file_that_changed_meanwhile_is_copied_as_it_is_now() {
    let both = Both::new();
    both.put(1..=1, contents);
    let queue = both.world.open();
    queue.set_same_phone(&paired(), &same()).unwrap();
    // The watch hasn't seen the phone yet, so everything waits.
    assert_eq!(both.import(&queue, &id(0), true), 1);
    let later = DateTime {
        minute: 31,
        ..over_wifi(day(1))
    };
    let new = vec![9; contents(1).len()];
    let mut state = both.wifi.state();
    state.put(CAMERA, 101, "01.jpg", Some(later), &new);
    drop(state);
    both.pull_out();
    queue.all_done();
    assert_eq!(both.world.mac_files(), map([("01.jpg", new)]));
    assert_eq!(phone_files(&both.wifi.state()).len(), 0);
    queue.end();
}

/// Whoever swaps the card must not get the files of the other one.
#[test]
fn only_a_card_of_the_same_size_is_the_same_card() {
    for (size, is_same) in [(64, true), (128, false)] {
        let both = Both::new();
        both.put(1..=1, contents);
        both.world.state().looks_like = Some(("SD card", true, 64));
        both.wifi.state().looks_like = Some(("SanDisk", true, size));
        let queue = both.world.open();
        queue.set_same_phone(&paired(), &same()).unwrap();
        // The watch hasn't seen the phone yet, so everything waits.
        assert_eq!(both.import(&queue, &id(0), false), 1);
        both.pull_out();
        let snapshot = queue.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
        let state = snapshot.transfers[0].state;
        assert_eq!(state == TransferState::Done, is_same, "{size}");
        assert_eq!(both.world.mac_files().len(), usize::from(is_same));
        queue.end();
    }
}

/// Files for the phone go the other way too, and a file of that name isn't written twice.
#[test]
fn a_file_for_the_phone_goes_over_wifi_after_the_cable() {
    let both = Both::new();
    for name in ["a.jpg", "b.jpg"] {
        both.world.write(name, &contents(1));
    }
    let queue = both.world.open();
    queue.set_same_phone(&paired(), &same()).unwrap();
    // The watch hasn't seen the phone yet, so everything waits.
    let routes = ["a.jpg", "b.jpg"].map(|name| both.world.to_device(name));
    queue.add(copy_all(routes.to_vec())).unwrap();
    both.pull_out();
    queue.all_done();
    let files = phone_files(&both.wifi.state());
    assert_eq!(files.len(), 2);
    assert_eq!(both.world.phone_files().len(), 0);
    queue.end();
}
