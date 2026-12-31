// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One phone with a cable and over Wi-Fi, whose owner says that it is the same one.

use super::*;
use crate::fake::Wireless;
use crate::guard::StorageKey;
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

fn over_wifi_storage() -> Storage {
    Storage {
        id: StorageId(77),
        name: "Phone".into(),
        capacity: 128,
        ..storage()
    }
}

fn other_cable() -> DeviceId {
    DeviceId::new("18d1:OTHER".into())
}

/// the answer changes twice, or to another phone, while a photo is copied.
fn change_the_answer_during_a_copy(last: &SamePhone, wanted: &DeviceId, via_no: bool) {
    let both = Both::new();
    both.put(1..=4, |number| vec![number; 10 * PIECE]);
    let queue = both.world.open();
    queue.set_same_phone(&paired(), &same()).unwrap();
    both.pull_out();
    let (say, hear) = std::sync::mpsc::channel();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let mut first = true;
    both.wifi.state().on_read = Some(Box::new(move |_, _| {
        if std::mem::take(&mut first) {
            say.send(()).unwrap();
            let _ = wait.recv_timeout(LIMIT);
        }
    }));
    assert_eq!(both.import(&queue, &id(0), false), 4);
    hear.recv_timeout(LIMIT).unwrap();
    if via_no {
        queue.set_same_phone(&paired(), &SamePhone::No).unwrap();
    }
    queue.set_same_phone(&paired(), last).unwrap();
    both.world.source.remove(&id(0));
    go.send(()).unwrap();
    let start = Instant::now();
    queue.wait_for(|s| {
        s.transfers.iter().any(|t| t.state == TransferState::Done)
            && !s.transfers.iter().any(|t| t.state.is_running())
    });
    thread::sleep(Duration::from_millis(500));
    loop {
        let snapshot = queue.wait_for(|_| true);
        let waiting: Vec<_> = snapshot
            .transfers
            .iter()
            .filter(|t| !t.state.is_finished())
            .map(|t| (t.device.key().to_owned(), t.state))
            .collect();
        if !waiting.is_empty() && waiting.iter().all(|(d, _)| *d == wanted.key()) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "wanted {}, history {:?}, but {waiting:?}",
            wanted.key(),
            queue.history().same_phones()
        );
        thread::sleep(Duration::from_millis(20));
    }
    queue.end();
}

#[test]
fn an_answer_can_change_twice_during_a_copy() {
    change_the_answer_during_a_copy(&same(), &id(0), true);
}

#[test]
fn an_answer_can_change_to_another_phone_during_a_copy() {
    let answer = SamePhone::Yes {
        cable: other_cable(),
        model: None,
    };
    change_the_answer_during_a_copy(&answer, &other_cable(), false);
}

#[test]
fn an_answer_can_be_taken_back_while_the_app_is_not_open() {
    let both = Both::new();
    both.put(1..=3, contents);
    let queue = both.world.open();
    assert_eq!(both.import(&queue, &paired(), false), 3);
    queue.set_same_phone(&paired(), &same()).unwrap();
    queue.wait_for(|s| s.transfers.iter().all(|t| t.device == id(0)));
    queue.end();
    let history = ImportHistory::new(both.world.files.path());
    history
        .set_same_phone(&paired(), &SamePhone::Unknown)
        .unwrap();
    let queue = both.world.open();
    both.find(&queue, &paired());
    thread::sleep(Duration::from_millis(500));
    let snapshot = queue.wait_for(|_| true);
    let devices: Vec<_> = snapshot
        .transfers
        .iter()
        .map(|t| t.device.key().to_owned())
        .collect();
    assert!(devices.iter().all(|d| d == paired().key()), "{devices:?}");
    queue.end();
}

/// a pane still shows the earlier ID for a moment.
#[test]
fn a_transfer_for_the_earlier_id_belongs_to_the_phone() {
    let both = Both::new();
    both.world.write("a.jpg", &contents(1));
    let queue = both.world.open();
    both.connect(&paired());
    queue.set_same_phone(&paired(), &same()).unwrap();
    let mut operation = copy_all(vec![both.world.to_device("a.jpg")]);
    operation.device = paired();
    both.world.source.remove(&paired());
    queue.add(operation).unwrap();
    both.pull_out();
    // What another search does.
    both.find(&queue, &id(0));
    thread::sleep(Duration::from_secs(1));
    let snapshot = queue.wait_for(|_| true);
    let t = &snapshot.transfers[0];
    assert_eq!(
        (t.device.key(), t.state),
        (id(0).key(), TransferState::Done)
    );
    queue.end();
}

/// a wrong answer is taken back. `links` is false for the control.
fn replace_after_taking_back(links: bool, restarts: bool) {
    let both = Both::new();
    both.world.write("one/a.jpg", &contents(1));
    both.world.write("two/a.jpg", &contents(2));
    both.world.write("later.jpg", &contents(3));
    let mut queue = both.world.open();
    let mut device = paired();
    if links {
        queue.set_same_phone(&paired(), &same()).unwrap();
        device = id(0);
        both.pull_out();
    } else {
        both.connect(&paired());
    }
    // Something waits for another phone, so nothing is over.
    let mut waits = copy_all(vec![both.world.to_device("later.jpg")]);
    waits.device = other_cable();
    queue.add(waits).unwrap();
    let mut first = copy_all(vec![both.world.to_device("one/a.jpg")]);
    first.device = device;
    if !links {
        first.storage = over_wifi_storage();
    }
    first.moves = true;
    queue.add(first).unwrap();
    queue.wait_for(|s| s.transfers.iter().any(|t| t.state == TransferState::Done));
    assert!(!both.world.mac("one/a.jpg").exists());
    if links {
        queue.set_same_phone(&paired(), &SamePhone::No).unwrap();
        both.world.source.remove(&id(0));
        both.connect(&paired());
    }
    if restarts {
        queue.end();
        queue = both.world.open();
    }
    let mut second = copy_all(vec![both.world.to_device("two/a.jpg")]);
    second.device = paired();
    second.storage = over_wifi_storage();
    second.on_conflict = Some(OnConflict::Replace);
    queue.add(second).unwrap();
    let s = queue.wait_for(|s| {
        s.transfers.len() == 3 && {
            let t = &s.transfers[2];
            t.state.is_finished() || t.state.wants_answer()
        }
    });
    let files = phone_files(&both.wifi.state());
    assert!(
        files.values().any(|c| *c == contents(1)),
        "links {links}: the only copy of one/a.jpg is gone, {:?}",
        s.transfers[2].state
    );
    queue.end();
}

#[test]
fn a_moved_file_is_protected() {
    replace_after_taking_back(false, true);
}

#[test]
fn a_moved_file_stays_protected_after_an_answer_is_taken_back() {
    replace_after_taking_back(true, false);
    // It is in the queue's file, too.
    replace_after_taking_back(true, true);
}

/// a move that was added over Wi-Fi while the wrong answer counted.
#[test]
fn a_move_never_goes_to_a_phone_that_nobody_chose() {
    let both = Both::new();
    // The phone with the cable is another one, with other photos.
    both.wifi
        .state()
        .put(CAMERA, 101, "a.jpg", Some(over_wifi(DATE)), &contents(1));
    both.world
        .state()
        .put(CAMERA, 101, "a.jpg", Some(DATE), &contents(1));
    both.world
        .state()
        .put(CAMERA, 102, "b.jpg", Some(DATE), &contents(7));
    let queue = both.world.open();
    queue.set_same_phone(&paired(), &same()).unwrap();
    // Chosen in the folder of the phone over Wi-Fi, which is away before it begins.
    let mut operation = copy_all(vec![both.world.camera_to_mac()]);
    operation.moves = true;
    queue.add(operation).unwrap();
    queue.set_same_phone(&paired(), &SamePhone::No).unwrap();
    both.plug_in();
    thread::sleep(Duration::from_secs(1));
    let state = queue.wait_for(|_| true).transfers[0].state;
    assert_eq!(state, TransferState::Paused);
    let left = both.world.phone_files();
    assert_eq!(
        left.len(),
        2,
        "the phone with the cable has lost files to the move"
    );
    queue.end();
}

/// The same with a phone that is there: then it is known which one was meant.
#[test]
fn a_waiting_copy_stays_with_the_connection_it_was_added_for() {
    let both = Both::new();
    both.world.write("a.jpg", &contents(1));
    both.world.write("b.jpg", &contents(2));
    let queue = both.world.open();
    queue.set_same_phone(&paired(), &same()).unwrap();
    let add = |name: &str| {
        both.world.source.remove(&id(0));
        let item = copy_all(vec![both.world.to_device(name)]);
        queue.add(item).unwrap();
    };
    both.pull_out();
    add("a.jpg");
    // As the watch does it.
    block_on(both.world.manager.close(&id(0)));
    both.plug_in();
    add("b.jpg");
    queue.set_same_phone(&paired(), &SamePhone::No).unwrap();
    let devices = || {
        let transfers = &queue.wait_for(|_| true).transfers;
        let devices = transfers.iter().map(|t| t.device.clone());
        devices.collect::<Vec<_>>()
    };
    assert_eq!(devices(), [paired(), id(0)]);
    queue.end();
}

/// Added while no connection was open, asked about a name over Wi-Fi, and then the answer is taken
/// back. The pause is not possible while it asks.
#[test]
fn an_answer_does_not_send_a_move_to_a_phone_that_nobody_chose() {
    let both = Both::new();
    both.wifi
        .state()
        .put(CAMERA, 101, "a.jpg", Some(over_wifi(DATE)), &contents(1));
    both.world
        .state()
        .put(CAMERA, 101, "a.jpg", Some(DATE), &contents(4));
    both.world
        .state()
        .put(CAMERA, 102, "b.jpg", Some(DATE), &contents(7));
    let queue = both.world.open();
    queue.set_same_phone(&paired(), &same()).unwrap();
    both.world.write("Camera/a.jpg", b"in the way");
    let mut operation = copy_all(vec![both.world.camera_to_mac()]);
    operation.moves = true;
    operation.on_conflict = None;
    queue.add(operation).unwrap();
    both.pull_out();
    let snapshot = queue.wait_for(|s| s.transfers[0].state == TransferState::Asking);
    queue.set_same_phone(&paired(), &SamePhone::No).unwrap();
    both.world.source.remove(&id(0));
    block_on(both.world.manager.close(&id(0)));
    both.plug_in();
    let one = &snapshot.transfers[0];
    queue.decide(&[(one.id, one.question.unwrap())], OnConflict::KeepBoth);
    thread::sleep(Duration::from_secs(1));
    let state = queue.wait_for(|_| true).transfers[0].state;
    let left = both.world.phone_files().len();
    queue.end();
    assert_eq!(left, 2, "the other phone has lost files, {state:?}");
}

/// Like `replace_after_taking_back`, but the first one was added before the phone was there.
fn replace_after_moving(restarts: bool) {
    let both = Both::new();
    both.world.write("one/a.jpg", &contents(1));
    both.world.write("two/a.jpg", &contents(2));
    both.world.write("later.jpg", &contents(3));
    let mut queue = both.world.open();
    queue.set_same_phone(&paired(), &same()).unwrap();
    let mut waits = copy_all(vec![both.world.to_device("later.jpg")]);
    waits.device = other_cable();
    queue.add(waits).unwrap();
    let mut first = copy_all(vec![both.world.to_device("one/a.jpg")]);
    first.moves = true;
    queue.add(first).unwrap();
    both.pull_out();
    queue.wait_for(|s| s.transfers.iter().any(|t| t.state == TransferState::Done));
    assert!(!both.world.mac("one/a.jpg").exists());
    queue.set_same_phone(&paired(), &SamePhone::No).unwrap();
    both.world.source.remove(&id(0));
    both.connect(&paired());
    if restarts {
        queue.end();
        queue = both.world.open();
    }
    let mut second = copy_all(vec![both.world.to_device("two/a.jpg")]);
    second.device = paired();
    second.storage = over_wifi_storage();
    second.on_conflict = Some(OnConflict::Replace);
    queue.add(second).unwrap();
    let s = queue.wait_for(|s| {
        s.transfers.len() == 3
            && (s.transfers[2].state.is_finished() || s.transfers[2].state.wants_answer())
    });
    let files = phone_files(&both.wifi.state());
    let state = s.transfers[2].state;
    queue.end();
    assert!(
        files.values().any(|c| *c == contents(1)),
        "the only copy of one/a.jpg is gone, {state:?}"
    );
}

#[test]
fn a_moved_file_added_without_a_connection_is_protected() {
    replace_after_moving(false);
}

#[test]
fn a_moved_file_added_without_a_connection_is_protected_after_a_restart() {
    replace_after_moving(true);
}

/// A copy runs under the ID of the pairing when the owner says that it is the same phone. What it
/// copies from then on has to be known to the thread of the cable, which begins at once.
#[test]
fn a_running_copy_protects_its_files_under_both_ids() {
    let both = Both::new();
    for number in 1..=6 {
        both.world
            .write(&format!("all/{number}.jpg"), &vec![number; 40 * PIECE]);
    }
    let queue = both.world.open();
    both.connect(&paired());
    let mut operation = copy_all(vec![both.world.to_device("all")]);
    operation.device = paired();
    operation.storage = over_wifi_storage();
    operation.moves = true;
    queue.add(operation).unwrap();
    queue.wait_for(|s| s.transfers[0].state.is_running());
    queue.set_same_phone(&paired(), &same()).unwrap();
    let newest = queue.0.board().last();
    let at_answer = queue.copies(newest).len();
    let start = Instant::now();
    let mut missing = None;
    while start.elapsed() < LIMIT {
        let state = queue.0.board().state(1);
        let is_running = state.is_some_and(TransferState::is_running);
        let files: Vec<_> = phone_files(&both.wifi.state()).into_keys().collect();
        let ledger = Arc::clone(&queue.0.board().ledger);
        let cable = StorageKey::new(&id(0), &storage());
        let wifi = StorageKey::new(&paired(), &storage());
        let copied = files
            .iter()
            .map(|f| format!("/{}", f.trim_start_matches('/')));
        let lost: Vec<_> = copied
            .filter(|f| ledger.has_on_device(&wifi, f) && !ledger.has_on_device(&cable, f))
            .collect();
        if is_running && !lost.is_empty() {
            missing = Some(lost);
            break;
        }
        if !is_running {
            break;
        }
        thread::yield_now();
    }
    queue.end();
    assert_eq!(missing, None, "copied at the answer: {at_answer}");
}
