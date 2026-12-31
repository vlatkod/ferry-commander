// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The queue with a phone over Wi-Fi: the real messages, encrypted, and real files on both sides.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;

use ferry_link::SoftwareKey;
use ferry_messages::{Access as Shared, Farewell, Problem};

use super::super::journal::Journal;
use super::super::record::Record;
use super::*;
use crate::wifi::tests::{Phone, key};
use crate::{Direction, MacProgress, PairedPhone, Shares, WifiPhones};

/// So large that a copy can be cut off before it is done.
const LARGE: usize = 96 * 1024 * 1024;
/// Bytes in a second. Without a limit, a busy computer can finish the copy before the test gets
/// its turn again.
const SPEED: u32 = 60_000_000;

struct Air {
    phone: Phone,
    /// The key of the Mac. The phone lets only the Mac that has begun a file go on with it.
    owner: Arc<SoftwareKey>,
    phones: WifiPhones,
    manager: Arc<DeviceManager>,
    source: FakeSource,
    files: tempfile::TempDir,
    hooks: Hooks,
}

/// Something that is different everywhere, and different for each number.
fn noise(number: u64, length: usize) -> Vec<u8> {
    let mut state = number.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut bytes = Vec::with_capacity(length + 8);
    while bytes.len() < length {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend(state.to_le_bytes());
    }
    bytes.truncate(length);
    bytes
}

fn paired_id() -> DeviceId {
    DeviceId::paired([7; 16])
}

impl Air {
    fn new() -> Self {
        let phone = Phone::new();
        fs::create_dir_all(phone.path("DCIM/Camera")).unwrap();
        let phones = WifiPhones::new([PairedPhone {
            id: paired_id(),
            fingerprint: phone.fingerprint(),
            name: Some("Pixel".into()),
        }]);
        let files = tempfile::tempdir().unwrap();
        for folder in ["mac", "queue"] {
            fs::create_dir(files.path().join(folder)).unwrap();
        }
        let air = Self {
            manager: Arc::new(DeviceManager::with_transport(Box::new(phones.clone()))),
            phone,
            owner: key(),
            phones,
            source: FakeSource::default(),
            files,
            hooks: Hooks::default(),
        };
        air.connect();
        air
    }

    fn connect(&self) {
        let link = self.phone.slow_link_to(self.owner.clone(), SPEED);
        assert!(self.phones.connected(link));
        self.report();
    }

    /// What the watch would say, which opens phones that are back.
    fn report(&self) {
        let status = match block_on(self.manager.open(&paired_id())) {
            Ok(session) => match block_on(session.storages()) {
                Ok(storages) => DeviceStatus::Ready { storages },
                Err(_) => return,
            },
            Err(_) => return,
        };
        let connections = self.manager.opens(&paired_id());
        self.source.set(&paired_id(), "Pixel", status, connections);
    }

    /// The phone is out of reach.
    fn cut(&self) {
        self.phone.server.end_all(Farewell::Ended);
        self.source.remove(&paired_id());
    }

    fn open(&self) -> Queue {
        coordinator::start(Settings {
            folder: self.files.path().join("queue"),
            app: QueueApp::Mac,
            manager: Arc::clone(&self.manager),
            source: Box::new(self.source.clone()),
            access: Box::new(|_| Some(Box::new(()))),
            passage: Some(self.mac("passage")),
            history: ImportHistory::new(self.files.path()),
            interval: Duration::ZERO,
            rest: Duration::ZERO,
            hooks: Hooks {
                clock_ahead: Duration::from_secs(10),
                ..self.hooks.clone()
            },
        })
        .map(Queue)
        .unwrap()
    }

    fn mac(&self, path: &str) -> PathBuf {
        self.files.path().join("mac").join(path)
    }

    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        fs::create_dir_all(self.mac(path).parent().unwrap()).unwrap();
        fs::write(self.mac(path), bytes).unwrap();
    }

    fn operation(&self, moves: bool, items: Vec<Route>) -> NewOperation {
        let session = block_on(self.manager.open(&paired_id())).unwrap();
        let storages = block_on(session.storages()).unwrap();
        NewOperation {
            device: paired_id(),
            device_name: Some("Pixel".into()),
            storage: one(storages),
            moves,
            on_conflict: None,
            items,
        }
    }

    fn to_phone(&self, path: &str) -> Route {
        Route::ToDevice {
            original: self.mac(path),
            into: device_path("/DCIM/Camera"),
        }
    }

    fn folder_to_mac(&self, path: &str) -> Route {
        Route::ToMac {
            original: device_path(path),
            kind: EntryKind::Folder,
            modified: None,
            into: self.mac(""),
        }
    }

    fn on_phone(&self) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        read_folder(&self.phone.path(""), "", &mut files);
        files
    }

    fn on_mac(&self) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        read_folder(&self.mac(""), "", &mut files);
        files
    }

    /// Like the watch, looks again and again, because the queue can notice only later that the
    /// connection before this one is gone.
    #[track_caller]
    fn wait_until_done(&self, queue: &Queue) {
        let start = Instant::now();
        let is_done = |one: &Transfer| one.state == TransferState::Done;
        while !queue.wait_for(|_| true).transfers.iter().all(is_done) {
            assert!(start.elapsed() < LIMIT, "{:?}", queue.wait_for(|_| true));
            self.report();
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until nothing unfinished is on the phone any more.
    #[track_caller]
    fn wait_until_clean(&self) {
        let start = Instant::now();
        while self.part().is_some() {
            assert!(start.elapsed() < LIMIT, "the part stays for ever");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// The upload that has begun and isn't complete.
    fn part(&self) -> Option<PathBuf> {
        let files = fs::read_dir(self.phone.path("DCIM/Camera")).unwrap();
        let mut files = files.map(|file| file.unwrap().path());
        files.find(|file| file.extension().is_some_and(|end| end == "partial"))
    }

    /// Waits until a part of a file has arrived, and returns which file that is.
    fn wait_for_part(&self) -> (PathBuf, u64) {
        self.wait_for_more_than(8 * 1024 * 1024)
    }

    fn wait_for_more_than(&self, bytes: u64) -> (PathBuf, u64) {
        let start = Instant::now();
        loop {
            let part = self.part();
            let found = part.and_then(|part| Some((part.metadata().ok()?, part)));
            if let Some((metadata, part)) = found
                && metadata.len() > bytes
            {
                return (part, metadata.ino());
            }
            assert!(start.elapsed() < LIMIT, "nothing arrives");
            thread::yield_now();
        }
    }
}

/// Without printing the whole file if it isn't.
#[track_caller]
fn assert_is_complete(air: &Air) {
    let files = air.on_phone();
    assert_eq!(files.keys().collect::<Vec<_>>(), ["DCIM/Camera/video.mp4"]);
    assert!(files["DCIM/Camera/video.mp4"] == noise(1, LARGE));
}

fn number_of(path: &Path) -> u64 {
    path.metadata().unwrap().ino()
}

#[test]
fn everything_that_works_over_the_cable_works_over_wifi() {
    for moves in [false, true] {
        let air = Air::new();
        for number in 0..40 {
            air.phone
                .write(&format!("DCIM/Trip/{number}.jpg"), noise(number, 3000));
        }
        air.phone
            .write("DCIM/Trip/In/video.mp4", noise(100, 9_000_000));
        air.write("Out/a.txt", noise(1, 10));
        air.write("Out/empty", []);
        air.write("Out/In/b.bin", noise(2, 5_000_000));
        // A phone deletes nothing that was changed right before.
        thread::sleep(Duration::from_millis(3200));
        let queue = air.open();
        let items = vec![air.folder_to_mac("/DCIM/Trip"), air.to_phone("Out")];
        queue.add(air.operation(moves, items)).unwrap();
        let transfers = queue.wait_for_all(TransferState::Done);
        assert_eq!(transfers[0].outcome.copied, 41);
        assert_eq!(transfers[0].outcome.kept, 0);
        let (mac, phone) = (air.on_mac(), air.on_phone());
        assert_eq!(mac["Trip/In/video.mp4"], noise(100, 9_000_000));
        assert_eq!(mac["Trip/39.jpg"], noise(39, 3000));
        assert_eq!(phone["DCIM/Camera/Out/In/b.bin"], noise(2, 5_000_000));
        assert_eq!(phone["DCIM/Camera/Out/empty"], b"");
        assert_eq!(phone["DCIM/Camera/Out/a.txt"], noise(1, 10));
        assert_eq!(air.phone.path("DCIM/Trip").exists(), !moves);
        assert_eq!(air.mac("Out").exists(), !moves);
        queue.end();
    }
}

/// Until the phone has heard the latest. It comes without an answer.
fn wait_for_report(air: &Air, wanted: impl Fn(Option<&MacProgress>) -> bool) -> MacProgresses {
    let start = Instant::now();
    loop {
        let shown = air.phone.shown();
        if shown.last().is_some_and(|last| wanted(last.as_ref())) {
            return shown;
        }
        assert!(start.elapsed() < LIMIT, "{:?}", shown.last());
        thread::sleep(Duration::from_millis(5));
    }
}

type MacProgresses = Vec<Option<MacProgress>>;

#[test]
fn the_phone_hears_how_far_the_whole_operation_is() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    air.write("Out/a.txt", noise(2, 10));
    air.write("Out/b.txt", noise(3, 20));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4"), air.to_phone("Out")];
    queue.add(air.operation(false, items)).unwrap();
    queue.wait_for_all(TransferState::Done);
    let shown = wait_for_report(&air, |last| last.is_some_and(|last| last.is_complete));
    let shown: Vec<_> = shown.into_iter().flatten().collect();
    let (last, before) = shown.split_last().unwrap();
    let bytes = LARGE as u64 + 30;
    assert_eq!((last.files_done, last.files), (3, 3));
    assert_eq!((last.bytes_done, last.bytes), (bytes, bytes));
    assert_ne!(before, []);
    for report in before {
        assert!(!report.is_complete);
        assert_eq!(report.direction, Direction::ToPhone);
        assert_eq!((report.files, report.bytes), (3, bytes));
        assert!(report.files_done <= 3 && report.bytes_done <= bytes);
    }
    let name = |report: &MacProgress| report.name.as_ref().map(|name| name.as_str().to_owned());
    assert!(
        before
            .iter()
            .any(|one| name(one).as_deref() == Some("video.mp4"))
    );
    assert!(before.is_sorted_by_key(|report| report.bytes_done));

    // A copy that isn't complete never says so.
    air.write("Out/c.txt", noise(4, 30));
    let mut again = air.operation(false, vec![air.to_phone("Out")]);
    again.on_conflict = Some(OnConflict::Skip);
    queue.add(again).unwrap();
    queue.wait_for_all(TransferState::Done);
    let shown = wait_for_report(&air, |last| last.is_none());
    let since = shown.len()
        - shown
            .iter()
            .rev()
            .position(|one| one.as_ref() == Some(last))
            .unwrap();
    assert!(shown[since..].iter().flatten().all(|one| !one.is_complete));
    queue.end();
}

/// Not even after the person has cleared from the list what failed.
#[test]
fn an_operation_with_a_failed_file_is_never_complete() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("missing.txt"), air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    let snapshot = queue.wait_for(|s| s.transfers[0].state == TransferState::Failed);
    air.wait_for_part();
    queue.clear(&[snapshot.transfers[0].id]);
    queue.wait_for(|s| s.transfers.iter().all(|one| one.state.is_finished()));
    let shown = wait_for_report(&air, |last| last.is_none());
    assert!(shown.iter().flatten().all(|report| !report.is_complete));
    queue.end();
}

#[test]
fn a_paused_copy_is_not_shown_as_running() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    air.wait_for_part();
    wait_for_report(&air, |last| last.is_some());
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    wait_for_report(&air, |last| last.is_none());
    queue.end();
}

#[test]
fn a_taken_name_is_asked_about_and_replaced() {
    let air = Air::new();
    air.phone.write("DCIM/Camera/a.txt", b"old");
    air.write("a.txt", b"new");
    let queue = air.open();
    let items = vec![air.to_phone("a.txt")];
    queue.add(air.operation(false, items)).unwrap();
    let snapshot = queue.wait_for(|s| s.transfers[0].state == TransferState::Asking);
    assert_eq!(
        air.on_phone(),
        map([("DCIM/Camera/a.txt", b"old".to_vec())])
    );
    let transfer = &snapshot.transfers[0];
    let question = transfer.question.unwrap();
    queue.decide(&[(transfer.id, question)], OnConflict::Replace);
    queue.wait_for_all(TransferState::Done);
    assert_eq!(
        air.on_phone(),
        map([("DCIM/Camera/a.txt", b"new".to_vec())])
    );
    queue.end();
}

#[test]
fn a_copy_to_the_phone_goes_on_where_it_was_cut_off() {
    // Once the connection is lost, and once the app on the phone has ended too.
    for ends in [false, true] {
        let mut air = Air::new();
        air.write("video.mp4", noise(1, LARGE));
        thread::sleep(Duration::from_millis(3200));
        let queue = air.open();
        let items = vec![air.to_phone("video.mp4")];
        queue.add(air.operation(true, items)).unwrap();
        let (_, number) = air.wait_for_part();
        air.cut();
        queue.wait_for_all(TransferState::Interrupted);
        assert!(air.part().is_some() && air.mac("video.mp4").exists());
        if ends {
            air.phone.restart();
        }
        air.connect();
        queue.wait_for_all(TransferState::Done);
        assert_is_complete(&air);
        // The same file as before has got the rest.
        assert_eq!(number_of(&air.phone.path("DCIM/Camera/video.mp4")), number);
        assert!(!air.mac("video.mp4").exists());
        queue.end();
    }
}

#[test]
fn a_copy_goes_on_only_with_the_right_bytes() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    air.wait_for_part();
    air.cut();
    queue.wait_for_all(TransferState::Interrupted);
    // As if the power had failed before everything was written, or as another app could do it.
    let part = air.part().unwrap();
    let mut bytes = fs::read(&part).unwrap();
    bytes[5_000_000] ^= 1;
    fs::write(&part, bytes).unwrap();
    air.connect();
    queue.wait_for_all(TransferState::Done);
    assert_is_complete(&air);
    queue.end();
}

#[test]
fn pausing_keeps_the_part_and_canceling_removes_it() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    let (_, number) = air.wait_for_part();
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    let part = air.part().expect("the part stays");
    assert_eq!(number_of(&part), number);
    // Also after a restart of the app on the Mac.
    queue.end();
    let queue = air.open();
    queue.wait_for(|s| s.transfers.len() == 1);
    queue.resume(&queue.ids());
    let start = Instant::now();
    while part
        .metadata()
        .is_ok_and(|now| now.len() < LARGE as u64 / 2)
    {
        assert!(start.elapsed() < LIMIT, "{:?}", queue.wait_for(|_| true));
        thread::yield_now();
    }
    queue.cancel(&queue.ids());
    let state = |s: &QueueSnapshot| s.transfers[0].state;
    let snapshot = queue.wait_for(|s| state(s).is_finished());
    if snapshot.transfers[0].state == TransferState::Canceled {
        air.wait_until_clean();
        assert_eq!(air.on_phone(), BTreeMap::new());
    }
    assert_eq!(air.on_mac().len(), 1);
    queue.end();
}

/// A part is compared before it goes on. Whenever that ends, nobody may lose sight of it.
#[test]
fn a_part_is_never_forgotten_while_it_is_compared() {
    for (nth, cuts, cancels) in [
        (1, false, true),
        (1, false, false),
        (1, true, true),
        (2, true, false),
        (3, false, true),
        (3, true, false),
    ] {
        let air = Air::new();
        air.write("video.mp4", noise(1, LARGE));
        let queue = air.open();
        let items = vec![air.to_phone("video.mp4")];
        queue.add(air.operation(false, items)).unwrap();
        let (_, number) = air.wait_for_more_than(LARGE as u64 / 2);
        queue.pause(&queue.ids());
        queue.wait_for_all(TransferState::Paused);
        // The phone takes its time with one of the answers.
        let (tell, compares) = std::sync::mpsc::channel();
        let mut count = 0;
        air.phone.on_digest(move || {
            count += 1;
            if count == nth {
                tell.send(()).unwrap();
                thread::sleep(Duration::from_millis(300));
            }
            Ok(())
        });
        queue.resume(&queue.ids());
        compares.recv_timeout(LIMIT).unwrap();
        if cuts {
            air.cut();
            queue.wait_for_all(TransferState::Interrupted);
        } else {
            queue.pause(&queue.ids());
            queue.wait_for(|s| s.transfers[0].state != TransferState::Running);
        }
        if cancels {
            queue.cancel(&queue.ids());
        }
        if cuts {
            air.connect();
        }
        if cancels {
            queue.wait_for_all(TransferState::Canceled);
            air.wait_until_clean();
            assert_eq!(air.on_phone(), BTreeMap::new());
        } else {
            queue.resume(&queue.ids());
            queue.wait_for_all(TransferState::Done);
            assert_is_complete(&air);
            assert_eq!(number_of(&air.phone.path("DCIM/Camera/video.mp4")), number);
        }
        assert_eq!(queue.leftovers(), []);
        queue.end();
    }
}

#[test]
fn a_part_of_a_later_file_is_not_forgotten() {
    let air = Air::new();
    air.write("Out/b.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("Out")];
    queue.add(air.operation(false, items)).unwrap();
    let start = Instant::now();
    let folder = air.phone.path("DCIM/Camera/Out");
    let is_there = || fs::read_dir(&folder).is_ok_and(|mut files| files.next().is_some());
    while !is_there() {
        assert!(start.elapsed() < LIMIT);
        thread::yield_now();
    }
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    // This one has its turn first now.
    air.write("Out/a.mp4", noise(2, LARGE));
    queue.resume(&queue.ids());
    while fs::read_dir(&folder).unwrap().count() < 2 {
        assert!(start.elapsed() < LIMIT);
        thread::yield_now();
    }
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    queue.cancel(&queue.ids());
    queue.wait_for_all(TransferState::Canceled);
    while fs::read_dir(&folder).unwrap().count() > 0 {
        assert!(start.elapsed() < LIMIT, "a part stays for ever");
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(queue.leftovers(), []);
    queue.end();
}

/// The queue finds the part no longer where it has noted it, so at least the person hears of it.
#[test]
fn a_part_in_a_folder_with_a_new_name_is_reported() {
    let air = Air::new();
    air.write("Out/b.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("Out")];
    queue.add(air.operation(false, items)).unwrap();
    let start = Instant::now();
    let folder = air.phone.path("DCIM/Camera/Out");
    let is_there = || fs::read_dir(&folder).is_ok_and(|mut files| files.next().is_some());
    while !is_there() {
        assert!(start.elapsed() < LIMIT);
        thread::yield_now();
    }
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    fs::rename(&folder, air.phone.path("DCIM/Camera/out")).unwrap();
    queue.resume(&queue.ids());
    queue.wait_for_all(TransferState::Done);
    assert_eq!(air.on_phone().len(), 2);
    assert_eq!(queue.leftovers().len(), 1);
    queue.end();
}

/// The space that is free on the phone, once a part has arrived, is enough only for the rest.
#[test]
fn only_the_rest_of_a_file_has_to_fit() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    air.write("b.bin", noise(2, 1000));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    air.wait_for_more_than(LARGE as u64 / 2);
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    let part = air.part().unwrap().metadata().unwrap().len();
    // As over the cable, the queue reads the space once per connection or asks again.
    let rest = LARGE as u64 - part;
    air.phone.set_free(rest + 1000);
    queue.resume(&queue.ids());
    // It gets what is left after that.
    queue
        .add(air.operation(false, vec![air.to_phone("b.bin")]))
        .unwrap();
    queue.wait_for_all(TransferState::Done);
    assert_eq!(air.on_phone().len(), 2);
    queue.end();
}

#[test]
fn a_file_that_never_gets_further_fails_in_the_end() {
    let mut air = Air::new();
    // The phone can't note its own files, so each attempt starts at 0.
    fs::create_dir(air.phone.begun()).unwrap();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    let mut before = PathBuf::new();
    for attempt in 1.. {
        assert!(attempt < 10, "it goes on for ever");
        // Until this attempt has sent something itself.
        let start = Instant::now();
        loop {
            // Not its number, which a new file can get again.
            let (part, _) = air.wait_for_part();
            if part != before {
                before = part;
                break;
            }
            assert!(start.elapsed() < LIMIT);
            air.report();
        }
        air.cut();
        let is_waiting = |s: &QueueSnapshot| s.transfers[0].state != TransferState::Running;
        let snapshot = queue.wait_for(is_waiting);
        if snapshot.transfers[0].state == TransferState::Failed {
            let error = snapshot.transfers[0].outcome.error.clone();
            assert_eq!(error, Some(TransferError::ConnectionEnds));
            break;
        }
        air.phone.restart();
        air.connect();
    }
    queue.end();
}

#[test]
fn a_file_that_gets_further_each_time_never_fails() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    let mut arrived = 0;
    for _ in 0..8 {
        air.wait_for_more_than(arrived + 4 * 1024 * 1024);
        air.cut();
        queue.wait_for_all(TransferState::Interrupted);
        arrived = air.part().unwrap().metadata().unwrap().len();
        air.connect();
    }
    queue.wait_for_all(TransferState::Done);
    assert_is_complete(&air);
    queue.end();
}

/// The phone has everything, and only the name is missing.
#[test]
fn pausing_at_the_end_keeps_everything() {
    for cuts in [false, true] {
        let air = Air::new();
        air.write("video.mp4", noise(1, LARGE));
        let queue = air.open();
        let items = vec![air.to_phone("video.mp4")];
        queue.add(air.operation(false, items)).unwrap();
        let start = Instant::now();
        let number = loop {
            // It gets its name so soon after the last byte that a busy computer can miss that.
            let copy = air.phone.path("DCIM/Camera/video.mp4");
            let found = air.part().unwrap_or(copy).metadata().ok();
            if let Some(found) = found.filter(|found| found.len() == LARGE as u64) {
                break found.ino();
            }
            assert!(start.elapsed() < LIMIT, "it never ends");
            thread::yield_now();
        };
        if cuts {
            air.cut();
            air.connect();
        } else {
            queue.pause(&queue.ids());
            queue.wait_for(|s| {
                let state = s.transfers[0].state;
                state == TransferState::Paused || state == TransferState::Done
            });
            queue.resume(&queue.ids());
        }
        air.wait_until_done(&queue);
        assert_is_complete(&air);
        assert_eq!(number_of(&air.phone.path("DCIM/Camera/video.mp4")), number);
        assert_eq!(queue.leftovers(), []);
        queue.end();
    }
}

#[test]
fn the_part_of_a_paused_copy_is_no_leftover_of_another() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    air.write("b.txt", b"b");
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    air.wait_for_part();
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    let items = vec![air.to_phone("b.txt")];
    queue.add(air.operation(false, items)).unwrap();
    queue.wait_for(|s| s.transfers[1].state == TransferState::Done);
    assert_eq!(queue.leftovers(), []);
    assert!(air.part().is_some());
    queue.end();
}

#[test]
fn the_part_of_an_older_original_is_removed() {
    // Without a new connection, and with one.
    for cuts in [false, true] {
        let air = Air::new();
        air.write("video.mp4", noise(1, LARGE));
        let queue = air.open();
        let items = vec![air.to_phone("video.mp4")];
        queue.add(air.operation(false, items)).unwrap();
        air.wait_for_part();
        queue.pause(&queue.ids());
        queue.wait_for_all(TransferState::Paused);
        air.write("video.mp4", b"short");
        if cuts {
            air.cut();
            air.connect();
        }
        queue.resume(&queue.ids());
        air.wait_until_done(&queue);
        air.wait_until_clean();
        assert_eq!(
            air.on_phone(),
            map([("DCIM/Camera/video.mp4", b"short".to_vec())])
        );
        assert_eq!(queue.leftovers(), []);
        queue.end();
    }
}

/// A power failure can take the end of what had arrived. Everything before that is of use.
#[test]
fn a_copy_goes_on_at_the_first_byte_that_is_different() {
    let mut air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    let (_, number) = air.wait_for_more_than(LARGE as u64 / 2);
    // The app is killed, so it doesn't note how the file was at the end.
    let at_that_moment = fs::read(air.phone.begun()).unwrap();
    air.cut();
    queue.wait_for_all(TransferState::Interrupted);
    fs::write(air.phone.begun(), at_that_moment).unwrap();
    let part = fs::File::options().write(true).open(air.part().unwrap());
    let part = part.unwrap();
    std::os::unix::fs::FileExt::write_all_at(&part, &[0; 4096], 40_000_000).unwrap();
    drop(part);
    air.phone.restart();
    air.connect();
    queue.wait_for_all(TransferState::Done);
    assert_is_complete(&air);
    assert_eq!(number_of(&air.phone.path("DCIM/Camera/video.mp4")), number);
    queue.end();
}

/// Everything has arrived and only the name is missing. If another app writes to the file after
/// it was compared, nobody may take it for the copy, and least of all delete the original.
#[test]
fn a_file_that_changes_after_the_comparison_gets_no_name() {
    for changes in [false, true] {
        let air = Air::new();
        air.write("video.mp4", noise(1, LARGE));
        thread::sleep(Duration::from_millis(3200));
        let queue = air.open();
        let items = vec![air.to_phone("video.mp4")];
        queue.add(air.operation(true, items)).unwrap();
        let (_, number) = air.wait_for_part();
        queue.pause(&queue.ids());
        queue.wait_for_all(TransferState::Paused);
        let part = air.part().unwrap();
        fs::write(&part, noise(1, LARGE)).unwrap();
        let file = fs::File::options().write(true).open(&part).unwrap();
        let modified = air.mac("video.mp4").metadata().unwrap().modified().unwrap();
        file.set_modified(modified).unwrap();
        let compared = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&compared);
        air.phone.on_digest(move || {
            // Only the last one, which the Mac still finds to be right.
            if count.fetch_add(1, Ordering::Relaxed) + 1 == LARGE.div_ceil(16 << 20) && changes {
                std::os::unix::fs::FileExt::write_all_at(&file, b"other bytes", 1000).unwrap();
            }
            Ok(())
        });
        queue.resume(&queue.ids());
        queue.wait_for_all(TransferState::Done);
        assert!(compared.load(Ordering::Relaxed) >= LARGE.div_ceil(16 << 20));
        assert_is_complete(&air);
        let is_same = number_of(&air.phone.path("DCIM/Camera/video.mp4")) == number;
        assert_eq!(is_same, !changes);
        assert_eq!(queue.leftovers(), []);
        queue.end();
    }
}

/// A damaged card can't read what it has written. That may pass, but the file doesn't wait for it
/// for ever.
#[test]
fn a_part_that_can_not_be_read_is_given_up_in_the_end() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    air.wait_for_part();
    queue.pause(&queue.ids());
    queue.wait_for_all(TransferState::Paused);
    air.phone.on_digest(|| Err(Problem::Other));
    queue.resume(&queue.ids());
    queue.wait_for_all(TransferState::Failed);
    assert!(air.part().is_some());
    queue.retry(&queue.ids());
    queue.wait_for_all(TransferState::Done);
    air.wait_until_clean();
    assert_is_complete(&air);
    assert_eq!(queue.leftovers(), []);
    queue.end();
}

#[test]
fn an_original_that_changed_meanwhile_is_sent_from_the_start() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let items = vec![air.to_phone("video.mp4")];
    queue.add(air.operation(false, items)).unwrap();
    air.wait_for_part();
    air.cut();
    queue.wait_for_all(TransferState::Interrupted);
    air.write("video.mp4", noise(2, LARGE + 1));
    air.connect();
    let transfer = one(queue
        .wait_for(|s| s.transfers[0].state.is_finished())
        .transfers
        .clone());
    if transfer.state == TransferState::Failed {
        queue.retry(&[transfer.id]);
        queue.wait_for_all(TransferState::Done);
    }
    let mut files = air.on_phone();
    let copy = files.remove("DCIM/Camera/video.mp4");
    assert!(copy.is_some_and(|copy| copy == noise(2, LARGE + 1)));
    // What is left of the first one isn't deleted, because its original is gone.
    assert!(files.len() <= 1);
    assert_eq!(
        files.len(),
        transfer.outcome.leftovers.len(),
        "{:?}",
        transfer.outcome.leftovers
    );
    queue.end();
}

/// Nothing is sent that doesn't fit, and nothing is left.
#[test]
fn a_file_that_does_not_fit_is_not_begun() {
    const HUGE: u64 = 1 << 42;
    let air = Air::new();
    air.phone.write("DCIM/Trip/huge.bin", []);
    air.write("huge.bin", []);
    for path in [air.phone.path("DCIM/Trip/huge.bin"), air.mac("huge.bin")] {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_len(HUGE).unwrap();
    }
    let queue = air.open();
    let items = vec![air.to_phone("huge.bin"), air.folder_to_mac("/DCIM/Trip")];
    queue.add(air.operation(true, items)).unwrap();
    for transfer in queue.wait_for_all(TransferState::Failed) {
        let error = transfer.outcome.error.clone();
        let error = error.or(transfer.outcome.failures.first().map(|f| f.error.clone()));
        let is_right = matches!(error, Some(TransferError::NotEnoughSpace { .. }));
        assert!(is_right, "{transfer:?}");
    }
    queue.end();
    assert_eq!(
        fs::read_dir(air.phone.path("DCIM/Camera")).unwrap().count(),
        0
    );
    assert!(air.mac("huge.bin").exists());
    assert!(!air.mac("Trip/huge.bin").exists());
}

/// What a crash of the app on the Mac leaves.
struct Crashed {
    step: &'static str,
    /// The folders `mac`, `queue` and `phone`.
    files: tempfile::TempDir,
    numbers: HashMap<u64, PathBuf>,
    /// Where all of that was.
    place: String,
}

/// The name of the temporary folder, which is different each time.
fn place(files: &Path) -> String {
    files.file_name().unwrap().to_str().unwrap().into()
}

/// Lets the file of the queue name another folder.
fn move_queue(files: &Path, from: &str) {
    let to = place(files);
    let name = QueueApp::Mac.file_name();
    let (mut journal, loaded) = Journal::open(&files.join("queue"), name).unwrap();
    let records = loaded.records.into_iter().map(|record| {
        let text = serde_json::to_string(&record).unwrap();
        serde_json::from_str::<Record>(&text.replace(from, &to)).unwrap()
    });
    let records: Vec<_> = records.collect();
    journal.rewrite(records.into_iter()).unwrap();
}

const PHOTOS: [&str; 2] = ["a.jpg", "b.jpg"];
const OLD: &[u8] = b"the old file";

#[derive(Clone, Copy, Debug)]
struct Case {
    to_phone: bool,
    moves: bool,
    replaces: bool,
}

impl Case {
    fn folders(self, air: &Air) -> [PathBuf; 2] {
        let [mac, phone] = if self.to_phone {
            ["Trip", "DCIM/Camera/Trip"]
        } else {
            ["Trip", "DCIM/Trip"]
        };
        let (mac, phone) = (air.mac(mac), air.phone.path(phone));
        if self.to_phone {
            [mac, phone]
        } else {
            [phone, mac]
        }
    }

    fn record(self) -> Vec<Crashed> {
        let mut air = Air::new();
        let [originals, copies] = self.folders(&air);
        fs::create_dir_all(&originals).unwrap();
        for (number, name) in (1..).zip(PHOTOS) {
            fs::write(originals.join(name), noise(number, 3_000_000)).unwrap();
        }
        if self.replaces {
            fs::create_dir_all(&copies).unwrap();
            fs::write(copies.join("a.jpg"), OLD).unwrap();
        }
        thread::sleep(Duration::from_millis(3200));
        let crashes = Arc::new(Mutex::new(Vec::new()));
        // Adding is over, so from now on nothing may be forgotten.
        let queue = air.open();
        let item = if self.to_phone {
            air.to_phone("Trip")
        } else {
            air.folder_to_mac("/DCIM/Trip")
        };
        let mut operation = air.operation(self.moves, vec![item]);
        operation.on_conflict = self.replaces.then_some(OnConflict::Replace);
        air.source.remove(&paired_id());
        queue.add(operation).unwrap();
        queue.end();

        let (files, phone) = (air.files.path().to_owned(), air.phone.path(""));
        let seen = Arc::clone(&crashes);
        air.hooks.on_step = Some(Arc::new(move |step| {
            let copy = tempfile::tempdir().unwrap();
            crash::copy_folder(&files, copy.path());
            fs::create_dir(copy.path().join("phone")).unwrap();
            crash::copy_folder(&phone, &copy.path().join("phone"));
            seen.lock().unwrap().push(Crashed {
                step,
                files: copy,
                numbers: crash::numbers(&files),
                place: place(&files),
            });
        }));
        air.report();
        let queue = air.open();
        let transfer = one(queue.wait_for_all(TransferState::Done));
        assert_eq!((transfer.outcome.copied, transfer.outcome.kept), (2, 0));
        queue.end();
        self.check(&air, "the end");
        std::mem::take(&mut *crashes.lock().unwrap())
    }

    /// Whether every original is there, or its complete copy is.
    fn check(self, air: &Air, step: &str) {
        let [originals, copies] = self.folders(air);
        for (number, name) in (1..).zip(PHOTOS) {
            let expected = noise(number, 3_000_000);
            let has = |folder: &Path| fs::read(folder.join(name)).is_ok_and(|b| b == expected);
            let is_there = has(&originals) || self.moves && has(&copies);
            assert!(is_there, "{name} is lost at '{step}', {self:?}");
        }
    }

    fn go_on_after(self, crash: &Crashed) {
        let air = Air::new();
        crash::copy_folder(crash.files.path(), air.files.path());
        fs::remove_dir_all(air.files.path().join("phone")).unwrap();
        crash::copy_folder(&crash.files.path().join("phone"), &air.phone.path(""));
        let (files, name) = (air.files.path(), QueueApp::Mac.file_name());
        crash::renumber(files, name, &crash.numbers, crash.step);
        move_queue(files, &crash.place);
        let step = crash.step;
        self.check(&air, step);
        // The files have just been put there, and the phone deletes nothing like that.
        thread::sleep(Duration::from_millis(3200));

        let queue = air.open();
        assert_eq!(queue.damaged_file(), None, "{step}");
        queue.wait_for_all(TransferState::Done);
        queue.wait_until_idle();
        let transfer = one(queue.wait_for_all(TransferState::Done));
        queue.end();
        let context = format!("'{step}', {self:?}: {:?}", transfer.outcome);
        assert_eq!(transfer.outcome.copied, 2, "{context}");
        let [originals, copies] = self.folders(&air);
        for (number, name) in (1..).zip(PHOTOS) {
            let copy = fs::read(copies.join(name)).unwrap();
            assert!(copy == noise(number, 3_000_000), "{name}: {context}");
        }
        if self.moves {
            let left = PHOTOS.iter().filter(|name| originals.join(name).exists());
            let kept = transfer.outcome.kept_originals.len();
            assert!(left.count() <= kept, "{context}");
        }
        let names = fs::read_dir(&copies).unwrap();
        let mut others: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        others.retain(|name| !PHOTOS.iter().any(|photo| name == photo));
        let count = transfer.outcome.leftovers.len();
        assert_eq!(others.len(), count, "{others:?} {context}");
    }
}

#[test]
fn a_crash_over_wifi_loses_nothing() {
    // Two at the same time, and all crashes of each together, because each one has to wait.
    for numbers in [[0, 1], [2, 3], [4, 5], [6, 7]] {
        thread::scope(|cases| {
            for number in numbers {
                let case = Case {
                    to_phone: number & 1 != 0,
                    moves: number & 2 != 0,
                    replaces: number & 4 != 0,
                };
                cases.spawn(move || {
                    let crashes = case.record();
                    assert!(crashes.len() > 10, "only {} steps", crashes.len());
                    thread::scope(|scope| {
                        for crash in &crashes {
                            scope.spawn(move || case.go_on_after(crash));
                        }
                    });
                });
            }
        });
    }
}

/// The connection ends again and again, at any moment. In the end everything is there exactly
/// once, and nothing else.
#[test]
fn moves_survive_a_connection_that_comes_and_goes() {
    let air = Air::new();
    let mut expected = (BTreeMap::new(), BTreeMap::new());
    for number in 0..60 {
        let length = if number % 10 == 0 { 20_000_000 } else { 2000 };
        air.phone
            .write(&format!("DCIM/Trip/{number}.bin"), noise(number, length));
        expected
            .0
            .insert(format!("Trip/{number}.bin"), noise(number, length));
        let number = number + 100;
        air.write(&format!("Out/{number}.bin"), noise(number, length));
        let path = format!("DCIM/Camera/Out/{number}.bin");
        expected.1.insert(path, noise(number, length));
    }
    thread::sleep(Duration::from_millis(3200));
    let queue = air.open();
    let items = vec![air.to_phone("Out"), air.folder_to_mac("/DCIM/Trip")];
    queue.add(air.operation(true, items)).unwrap();
    let mut is_over = false;
    let start = Instant::now();
    let mut cuts = 0;
    let mut pause = 1;
    while !is_over {
        pause = (pause * 37 + 11) % 251;
        thread::sleep(Duration::from_millis(20 + pause));
        let snapshot = queue.wait_for(|_| true);
        let is_done = |one: &Transfer| one.state == TransferState::Done;
        is_over = snapshot.transfers.iter().all(is_done);
        // On a slow computer, five attempts in a row can be too short for anything.
        for transfer in &snapshot.transfers {
            if transfer.state == TransferState::Failed {
                let error = transfer.outcome.error.clone();
                assert_eq!(error, Some(TransferError::ConnectionEnds));
                queue.retry(&[transfer.id]);
            }
        }
        if cuts < 25 {
            cuts += 1;
            air.cut();
            air.connect();
        } else {
            air.report();
        }
        assert!(start.elapsed() < LIMIT, "{snapshot:?}");
    }
    // What isn't needed any more is removed right after the end.
    queue.wait_until_idle();
    // How many there are depends on the speed of the computer.
    assert!(cuts > 1, "{cuts}");
    assert_eq!(queue.leftovers(), []);
    // If the connection ends right before an original is deleted, it stays, and the user hears it.
    let (mut mac, mut phone) = (air.on_mac(), air.on_phone());
    let transfers = queue.wait_for(|_| true).transfers.clone();
    for transfer in &transfers {
        let outcome = &transfer.outcome;
        assert_eq!((outcome.copied, outcome.failed), (60, 0));
        assert_eq!(outcome.kept, outcome.kept_originals.len());
        for kept in &outcome.kept_originals {
            let path = kept.path.trim_start_matches('/');
            // The folder stays with it.
            if path == "Out" || path == "DCIM/Trip" {
                assert!(outcome.kept > 1);
                continue;
            }
            let kept = mac.remove(path).or_else(|| phone.remove(path));
            assert!(kept.is_some(), "{path}");
        }
    }
    assert!(mac == expected.0, "{:?}", mac.keys());
    assert!(phone == expected.1, "{:?}", phone.keys());
    queue.end();
}

/// Larger than 4 GB, where 32 bits end, and many small ones. Takes a while and 10 GB of space, so
/// it is started by hand.
#[test]
#[ignore = "takes a while"]
fn very_large_and_very_many_files_arrive() {
    let air = Air::new();
    let size = (4 << 30) + 12_345;
    air.write("Out/large.bin", []);
    let file = fs::File::options()
        .write(true)
        .open(air.mac("Out/large.bin"))
        .unwrap();
    file.set_len(size).unwrap();
    std::os::unix::fs::FileExt::write_at(&file, b"end", size - 3).unwrap();
    for number in 0..2000 {
        air.write(&format!("Out/Small/{number}.txt"), noise(number, 500));
    }
    let queue = air.open();
    let start = Instant::now();
    let items = vec![air.to_phone("Out")];
    queue.add(air.operation(false, items)).unwrap();
    let snapshot = loop {
        thread::sleep(Duration::from_millis(100));
        let snapshot = queue.wait_for(|_| true);
        if snapshot.transfers[0].state.is_finished() {
            break snapshot;
        }
    };
    assert_eq!(snapshot.transfers[0].outcome.copied, 2001);
    println!("{:?}", start.elapsed());
    let copy = fs::File::open(air.phone.path("DCIM/Camera/Out/large.bin")).unwrap();
    assert_eq!(copy.metadata().unwrap().len(), size);
    let mut end = [0; 3];
    std::os::unix::fs::FileExt::read_exact_at(&copy, &mut end, size - 3).unwrap();
    assert_eq!(&end, b"end");
    queue.end();
}

/// The queue waits until all files are shared again. It never copies only a part of a folder that
/// was added when more was shared, and says so instead of failing.
#[test]
fn what_needs_all_files_waits_until_they_are_shared_again() {
    for access in [Shared::Photos, Shared::ChosenPhotos] {
        let air = Air::new();
        air.phone.write("DCIM/Trip/a.jpg", noise(1, 100));
        air.phone.write("DCIM/Trip/notes.pdf", noise(2, 100));
        air.phone.write("DCIM/Moved/b.jpg", noise(3, 100));
        air.write("Out/c.txt", noise(4, 100));
        thread::sleep(Duration::from_millis(3200));
        let queue = air.open();
        let copies = vec![air.folder_to_mac("/DCIM/Trip"), air.to_phone("Out")];
        let copies = air.operation(false, copies);
        let moves = air.operation(true, vec![air.folder_to_mac("/DCIM/Moved")]);
        // The queue doesn't know about the change yet, so it finds out by itself.
        air.phone.allow(access);
        queue.add(copies).unwrap();
        queue.add(moves).unwrap();
        for _ in 0..20 {
            air.report();
            thread::sleep(Duration::from_millis(5));
        }
        let waiting = queue.wait_for_all(TransferState::NotShared);
        for transfer in &waiting {
            assert_eq!((transfer.outcome.copied, transfer.outcome.failed), (0, 0));
        }
        assert_eq!(air.on_mac().keys().collect::<Vec<_>>(), ["Out/c.txt"]);

        air.phone.allow(Shared::AllFiles);
        air.report();
        let done = queue.wait_for_all(TransferState::Done);
        assert!(done.iter().all(|transfer| transfer.outcome.not_shared == 0));
        let mac = air.on_mac();
        let names = ["Moved/b.jpg", "Out/c.txt", "Trip/a.jpg", "Trip/notes.pdf"];
        assert_eq!(mac.keys().collect::<Vec<_>>(), names);
        assert!(air.phone.path("DCIM/Camera/Out/c.txt").exists());
        assert!(!air.phone.path("DCIM/Moved").exists());
        queue.end();
    }
}

impl Air {
    /// Lets the queue look again and again, until the first transfer is in this state.
    fn report_until(&self, queue: &Queue, state: TransferState) -> Transfer {
        let start = Instant::now();
        loop {
            let first = queue.wait_for(|_| true).transfers[0].clone();
            if first.state == state {
                return first;
            }
            assert!(start.elapsed() < LIMIT, "{first:?}");
            self.report();
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Alone in its operation, so nothing else has found out about the access before.
#[test]
fn an_upload_waits_instead_of_calling_the_phone_read_only() {
    let air = Air::new();
    air.write("a.txt", noise(1, 100));
    let queue = air.open();
    air.phone.allow(Shared::Photos);
    let operation = air.operation(false, vec![air.to_phone("a.txt")]);
    queue.add(operation).unwrap();
    air.report_until(&queue, TransferState::NotShared);
    air.phone.allow(Shared::AllFiles);
    let done = air.report_until(&queue, TransferState::Done);
    assert_eq!((done.outcome.copied, done.outcome.failed), (1, 0));
    queue.end();
}

/// With only photos shared, the part is hidden too. That must not be taken for gone.
#[test]
fn a_canceled_upload_is_removed_once_all_files_are_shared_again() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let operation = air.operation(false, vec![air.to_phone("video.mp4")]);
    queue.add(operation).unwrap();
    let ids = [queue.wait_for(|_| true).transfers[0].id];
    air.wait_for_part();
    queue.pause(&ids);
    queue.wait_for(|snapshot| snapshot.transfers[0].state == TransferState::Paused);
    queue.wait_until_idle();
    assert_eq!(air.on_phone().len(), 1);
    // The queue doesn't know about it yet.
    air.phone.allow(Shared::Photos);
    queue.cancel(&ids);
    for _ in 0..20 {
        air.report();
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(air.on_phone().len(), 1);
    air.phone.allow(Shared::AllFiles);
    let start = Instant::now();
    while !air.on_phone().is_empty() {
        assert!(start.elapsed() < LIMIT, "{:?}", air.on_phone().keys());
        air.report();
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(queue.leftovers(), []);
    queue.end();
}

/// Photos can still be read, so the copy would go on, and every original would stay for good.
#[test]
fn a_move_waits_as_soon_as_originals_cannot_be_deleted() {
    let air = Air::new();
    for number in 0..60 {
        let name = format!("DCIM/Trip/{number:02}.jpg");
        // So large that some are left when the access changes, also on a busy computer.
        air.phone.write(&name, noise(number, 1_000_000));
    }
    thread::sleep(Duration::from_millis(3200));
    let queue = air.open();
    let operation = air.operation(true, vec![air.folder_to_mac("/DCIM/Trip")]);
    queue.add(operation).unwrap();
    queue.wait_for(|snapshot| snapshot.transfers[0].outcome.copied >= 5);
    air.phone.allow(Shared::Photos);
    let waiting = air.report_until(&queue, TransferState::NotShared);
    assert!(waiting.outcome.kept <= 1, "{waiting:?}");
    assert!(waiting.outcome.copied < 60, "{waiting:?}");
    air.phone.allow(Shared::AllFiles);
    let done = air.report_until(&queue, TransferState::Done);
    assert_eq!((done.outcome.copied, done.outcome.failed), (60, 0));
    // At most one, which was just copied, and the folder that it is in.
    assert!(done.outcome.kept <= 2, "{done:?}");
    assert_eq!(air.on_mac().len(), 60);
    assert_eq!(air.on_phone().len(), usize::from(done.outcome.kept > 0));
    queue.end();
}

/// Android hides the others without a word, and only the access shows that something is missing.
#[test]
fn a_folder_added_with_photos_waits_while_only_some_are_shared() {
    let air = Air::new();
    air.phone.write("DCIM/Trip/a.jpg", noise(1, 100));
    air.phone.allow(Shared::Photos);
    air.report();
    let queue = air.open();
    let operation = air.operation(false, vec![air.folder_to_mac("/DCIM/Trip")]);
    air.phone.allow(Shared::ChosenPhotos);
    queue.add(operation).unwrap();
    air.report_until(&queue, TransferState::NotShared);
    assert!(air.on_mac().is_empty());
    air.phone.allow(Shared::Photos);
    let done = air.report_until(&queue, TransferState::Done);
    assert_eq!((done.outcome.copied, done.outcome.not_shared), (1, 1));
    queue.end();
}

/// Such as an import that was started with the cable.
#[test]
fn a_single_photo_goes_on_while_photos_are_shared() {
    let air = Air::new();
    air.phone.write("DCIM/a.jpg", noise(1, 100));
    let queue = air.open();
    let route = Route::ToMac {
        original: device_path("/DCIM/a.jpg"),
        kind: EntryKind::File { size: 100 },
        modified: None,
        into: air.mac(""),
    };
    let operation = air.operation(false, vec![route]);
    air.phone.allow(Shared::ChosenPhotos);
    queue.add(operation).unwrap();
    air.report();
    thread::sleep(Duration::from_millis(50));
    air.phone.allow(Shared::Photos);
    air.report_until(&queue, TransferState::Done);
    assert_eq!(air.on_mac().keys().collect::<Vec<_>>(), ["a.jpg"]);
    queue.end();
}

#[test]
fn an_upload_goes_on_after_the_access_was_gone() {
    let air = Air::new();
    air.write("video.mp4", noise(1, LARGE));
    let queue = air.open();
    let operation = air.operation(false, vec![air.to_phone("video.mp4")]);
    queue.add(operation).unwrap();
    air.wait_for_part();
    air.phone.allow(Shared::Photos);
    let start = Instant::now();
    while queue.wait_for(|_| true).transfers[0].state != TransferState::NotShared {
        assert!(start.elapsed() < LIMIT, "{:?}", queue.wait_for(|_| true));
        air.report();
        thread::sleep(Duration::from_millis(5));
    }
    air.phone.allow(Shared::AllFiles);
    air.wait_until_done(&queue);
    assert_is_complete(&air);
    queue.end();
}

/// With only photos shared, those arrive, and the user hears that there is more.
#[test]
fn a_folder_with_only_photos_shared_says_that_something_is_missing() {
    let air = Air::new();
    air.phone.write("DCIM/Trip/a.jpg", noise(1, 100));
    air.phone.write("DCIM/Trip/notes.pdf", noise(2, 100));
    air.phone.write("DCIM/Trip/In/b.jpg", noise(3, 100));
    air.phone.allow(Shared::Photos);
    air.report();
    let queue = air.open();
    let gone = Route::ToMac {
        original: device_path("/DCIM/Trip/In/gone.jpg"),
        kind: EntryKind::File { size: 100 },
        modified: None,
        into: air.mac(""),
    };
    let items = vec![air.folder_to_mac("/DCIM/Trip"), gone];
    queue.add(air.operation(false, items)).unwrap();
    let snapshot = queue.wait_for(|snapshot| {
        let mut transfers = snapshot.transfers.iter();
        transfers.all(|transfer| transfer.state.is_finished())
    });
    let [folder, gone] = &snapshot.transfers[..] else {
        panic!("{snapshot:?}");
    };
    let outcome = &folder.outcome;
    assert_eq!(folder.state, TransferState::Done);
    assert_eq!((outcome.copied, outcome.failed), (2, 0));
    assert_eq!((outcome.not_shared, outcome.left_out), (1, 0));
    // The phone doesn't say whether it was there. As much is shared as before, so waiting is
    // no use.
    assert_eq!(gone.state, TransferState::Failed);
    let failure = &gone.outcome.failures[0];
    assert_eq!(failure.error, TransferError::OriginalMissing);
    assert_eq!(
        air.on_mac().keys().collect::<Vec<_>>(),
        ["Trip/In/b.jpg", "Trip/a.jpg"]
    );
    queue.end();
}

/// What the apps hear, whatever they try.
#[test]
fn a_session_says_what_is_shared_and_changes_nothing_else() {
    for (access, shares) in [
        (Shared::Photos, Shares::Photos),
        (Shared::ChosenPhotos, Shares::ChosenPhotos),
    ] {
        let air = Air::new();
        air.phone.write("DCIM/Trip/a.jpg", noise(1, 100));
        air.phone.write("DCIM/Trip/notes.pdf", noise(2, 100));
        air.phone.write("Papers/secret.pdf", noise(3, 100));
        let session = block_on(air.manager.open(&paired_id())).unwrap();
        let storage = one(block_on(session.storages()).unwrap());
        assert_eq!(storage.shares, Shares::AllFiles);
        let id = storage.id;
        let (photo, hidden) = ("/DCIM/Trip/a.jpg", "/DCIM/Trip/notes.pdf");
        // The session remembers the names from before.
        let names = |path: &str| {
            let mut listing = block_on(session.list(id, &device_path(path)))?;
            let mut names = Vec::new();
            while let Some(page) = block_on(listing.next_page())? {
                names.extend(page.into_iter().map(|entry| entry.name));
            }
            names.sort();
            Ok::<_, Error>((names, listing.has_unshared()))
        };
        let both = vec!["a.jpg".to_owned(), "notes.pdf".into()];
        assert_eq!(names("/DCIM/Trip"), Ok((both, false)));
        let before = air.on_phone();

        air.phone.allow(access);
        assert_eq!(one(block_on(session.storages()).unwrap()).shares, shares);
        assert!(block_on(session.abilities(id)).unwrap().read_only);
        assert_eq!(names("/DCIM/Trip"), Ok((vec!["a.jpg".into()], true)));
        assert_eq!(names("/Papers"), Ok((vec![], true)));
        for path in [photo, hidden, "/DCIM/Trip/unknown.pdf"] {
            let path = device_path(path);
            let error = block_on(session.rename(id, &path, "new.jpg")).unwrap_err();
            assert!(!error.to_string().contains("notes"), "{error}");
            block_on(session.delete(id, &path)).unwrap_err();
        }
        block_on(session.create_folder(id, &device_path("/DCIM"), "New")).unwrap_err();
        // Whether it is there or not, the answer is the same.
        for path in [hidden, "/DCIM/Trip/unknown.pdf"] {
            assert_eq!(names(path), Err(Error::NotShared), "{path}");
        }

        air.phone.allow(Shared::Nothing);
        assert_eq!(block_on(session.storages()), Err(Error::NotAllowed));
        assert_eq!(names("/DCIM/Trip"), Err(Error::NotAllowed));
        assert_eq!(air.on_phone(), before);
    }
}
