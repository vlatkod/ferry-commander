// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::BTreeMap;
use std::fs;
use std::pin::pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use futures_executor::block_on;

use super::coordinator::{Settings, Source};
use super::*;
use crate::fake::{FakePhone, PIECE, STORAGE, State, folder as fake_folder};
use crate::steps::Hooks;
use crate::transport::Item;
use crate::watch::Alarm;
use crate::{Abilities, Device, DeviceSnapshot, DeviceStatus, Error, WatchedDevice};

#[cfg(not(target_os = "android"))]
mod both;
mod crash;
mod import;
mod random;
mod replace;
mod trouble;
#[cfg(not(target_os = "android"))]
mod wifi;

const CAMERA: Option<u64> = Some(2);
const GIB: u64 = 1 << 30;
const LIMIT: Duration = Duration::from_mins(6);

const DATE: DateTime = DateTime {
    year: 2026,
    month: 7,
    day: 1,
    hour: 12,
    minute: 30,
    second: 5,
    utc_offset_minutes: None,
};

/// Contents that differ from those of other numbers everywhere.
fn contents(number: u8) -> Vec<u8> {
    vec![number; 2 * PIECE + 500 + usize::from(number)]
}

/// Long enough to continue in the middle.
fn long() -> Vec<u8> {
    vec![5; 100 * PIECE]
}

/// Tells the queue about devices when the test wants it.
#[derive(Clone, Default)]
struct FakeSource(Arc<Mutex<Watched>>);

#[derive(Default)]
struct Watched {
    devices: BTreeMap<String, WatchedDevice>,
    revision: u64,
    checks: u64,
    readers: Vec<Waker>,
}

impl FakeSource {
    fn change(&self, change: impl FnOnce(&mut Watched)) {
        let readers = {
            let mut watched = self.0.lock().unwrap();
            change(&mut watched);
            watched.revision += 1;
            std::mem::take(&mut watched.readers)
        };
        readers.into_iter().for_each(Waker::wake);
    }

    fn set(&self, id: &DeviceId, name: &str, status: DeviceStatus, connections: u64) {
        self.change(|watched| {
            let device = WatchedDevice {
                device: Device {
                    id: id.clone(),
                    name: Some(name.into()),
                    status,
                    connected_by: Some(crate::ConnectedBy::Cable),
                },
                connections,
                checks: watched.checks,
                connected_by: crate::ConnectedBy::Cable,
                location: Some(0),
            };
            watched.devices.insert(id.key().into(), device);
        });
    }

    fn remove(&self, id: &DeviceId) {
        self.change(|watched| drop(watched.devices.remove(id.key())));
    }
}

impl Source for FakeSource {
    fn poll_next(&self, after: u64, context: &mut Context<'_>) -> Poll<Option<DeviceSnapshot>> {
        let mut watched = self.0.lock().unwrap();
        if watched.revision == after {
            watched.readers.push(context.waker().clone());
            return Poll::Pending;
        }
        Poll::Ready(Some(DeviceSnapshot {
            revision: watched.revision,
            devices: watched.devices.values().cloned().collect(),
            error: None,
        }))
    }

    fn check_now(&self) -> u64 {
        let mut watched = self.0.lock().unwrap();
        watched.checks += 1;
        watched.checks
    }
}

/// Scripted phones with `/DCIM/Camera`, a Mac folder for each direction, and the queue.
struct World {
    phones: Vec<FakePhone>,
    manager: Arc<DeviceManager>,
    source: FakeSource,
    hooks: Hooks,
    app: QueueApp,
    /// Folders on the Mac that the queue may use right now.
    accesses: Arc<AtomicUsize>,
    /// Outlives a restart of the queue.
    files: Arc<tempfile::TempDir>,
    /// See [`Settings::rest`].
    rest: Duration,
    /// Runs when the queue asks for the right to use a folder.
    on_access: Option<Arc<dyn Fn() + Send + Sync>>,
}

fn id(phone: usize) -> DeviceId {
    DeviceId::new(format!("fake-{phone}"))
}

fn storage() -> Storage {
    Storage {
        id: STORAGE,
        name: "Internal storage".into(),
        removable: false,
        capacity: 2,
        free: 0,
        shares: crate::Shares::AllFiles,
    }
}

fn copy_all(items: Vec<Route>) -> NewOperation {
    NewOperation {
        device: id(0),
        device_name: Some("Fake".into()),
        storage: storage(),
        moves: false,
        on_conflict: None,
        items,
    }
}

/// The right to use a folder, as the App Store version has it.
struct Access(Arc<AtomicUsize>);

impl Drop for Access {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn device_path(path: &str) -> DevicePath {
    DevicePath::new(path).unwrap()
}

impl World {
    fn new() -> Self {
        Self::with_phones(1)
    }

    fn with_phones(count: usize) -> Self {
        let phones: Vec<_> = (0..count).map(|_| FakePhone::default()).collect();
        for phone in &phones {
            let mut state = phone.state();
            state.folders.insert(None, vec![fake_folder(1, "DCIM")]);
            state
                .folders
                .insert(Some(1), vec![fake_folder(2, "Camera")]);
            state.folders.insert(CAMERA, Vec::new());
            state.free = Some(GIB);
        }
        let files = tempfile::tempdir().unwrap();
        for folder in ["mac", "queue"] {
            fs::create_dir(files.path().join(folder)).unwrap();
        }
        let world = Self {
            manager: Arc::new(DeviceManager::with_transport(Box::new(phones.clone()))),
            phones,
            source: FakeSource::default(),
            hooks: Hooks {
                clock_ahead: Duration::from_secs(10),
                ..Hooks::default()
            },
            app: QueueApp::Mac,
            accesses: Arc::default(),
            files: Arc::new(files),
            rest: Duration::ZERO,
            on_access: None,
        };
        for phone in 0..count {
            world.connect(phone);
        }
        world
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.phones[0].state()
    }

    /// The watch has opened a phone.
    fn connect(&self, phone: usize) {
        block_on(self.manager.open(&id(phone))).unwrap();
        self.report(phone, true);
    }

    fn report(&self, phone: usize, is_ready: bool) {
        let status = if is_ready {
            DeviceStatus::Ready {
                storages: vec![storage()],
            }
        } else {
            DeviceStatus::NotReady
        };
        let connections = self.manager.opens(&id(phone));
        self.source.set(&id(phone), "Fake", status, connections);
    }

    fn mac(&self, path: &str) -> PathBuf {
        self.files.path().join("mac").join(path)
    }

    fn queue_file(&self) -> PathBuf {
        let folder = self.files.path().join("queue");
        folder.join(self.app.file_name())
    }

    fn try_open(&self) -> Result<Queue, QueueError> {
        coordinator::start(Settings {
            folder: self.files.path().join("queue"),
            app: self.app,
            manager: Arc::clone(&self.manager),
            source: Box::new(self.source.clone()),
            access: Box::new({
                let accesses = Arc::clone(&self.accesses);
                let on_access = self.on_access.clone();
                move |_| {
                    if let Some(on_access) = &on_access {
                        on_access();
                    }
                    accesses.fetch_add(1, Ordering::SeqCst);
                    Some(Box::new(Access(Arc::clone(&accesses))))
                }
            }),
            passage: Some(self.mac("passage")),
            history: ImportHistory::new(self.files.path()),
            interval: Duration::ZERO,
            rest: self.rest,
            hooks: self.hooks.clone(),
        })
        .map(Queue)
    }

    fn open(&self) -> Queue {
        let start = Instant::now();
        loop {
            match self.try_open() {
                // Another test has just started a program, which has the lock for a moment.
                Err(QueueError::InUse) if start.elapsed() < LIMIT => thread::yield_now(),
                queue => return queue.unwrap(),
            }
        }
    }

    /// Puts a photo on the phone.
    fn put(&self, id: u64, name: &str, contents: &[u8]) {
        self.state().put(CAMERA, id, name, Some(DATE), contents);
    }

    fn write(&self, path: &str, contents: &[u8]) {
        let path = self.mac(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    /// All files below `mac`, and their contents.
    fn mac_files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        read_folder(&self.mac(""), "", &mut files);
        files
    }

    /// All files on the first phone, and their contents.
    fn phone_files(&self) -> BTreeMap<String, Vec<u8>> {
        phone_files(&self.state())
    }

    fn file_to_mac(&self, name: &str) -> Route {
        let size = self.phone_files()[&format!("/DCIM/Camera/{name}")].len() as u64;
        Route::ToMac {
            original: device_path(&format!("/DCIM/Camera/{name}")),
            kind: EntryKind::File { size },
            modified: Some(DATE),
            into: self.mac(""),
        }
    }

    fn camera_to_mac(&self) -> Route {
        Route::ToMac {
            original: device_path("/DCIM/Camera"),
            kind: EntryKind::Folder,
            modified: None,
            into: self.mac(""),
        }
    }

    fn to_device(&self, path: &str) -> Route {
        Route::ToDevice {
            original: self.mac(path),
            into: device_path("/DCIM/Camera"),
        }
    }
}

fn phone_files(state: &State) -> BTreeMap<String, Vec<u8>> {
    fn read(state: &State, folder: Option<u64>, path: &str, files: &mut BTreeMap<String, Vec<u8>>) {
        for item in state.folders.get(&folder).into_iter().flatten() {
            if let Item::Known(id, entry) = item {
                let path = format!("{path}/{}", entry.name);
                if entry.kind == EntryKind::Folder {
                    read(state, Some(id.0), &path, files);
                } else {
                    files.insert(path, state.contents[&id.0].clone());
                }
            }
        }
    }
    let mut files = BTreeMap::new();
    read(state, None, "", &mut files);
    files
}

fn read_folder(folder: &Path, path: &str, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let path = format!("{path}{}", entry.file_name().to_str().unwrap());
        if entry.file_type().unwrap().is_dir() {
            read_folder(&entry.path(), &format!("{path}/"), files);
        } else {
            match fs::read(entry.path()) {
                Ok(contents) => drop(files.insert(path, contents)),
                // An unfinished copy has just got its name.
                Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
            }
        }
    }
}

impl Queue {
    /// Waits for a state, with a limit that only a mistake reaches.
    #[track_caller]
    fn wait_for(&self, is_it: impl Fn(&QueueSnapshot) -> bool) -> Arc<QueueSnapshot> {
        // Older ones don't know what the test has just done.
        let current = self.0.board().next_revision();
        let mut after = 0;
        loop {
            let snapshot = wait(self.next(after)).expect("the queue has ended");
            if snapshot.revision >= current && is_it(&snapshot) {
                return snapshot;
            }
            after = snapshot.revision;
        }
    }

    /// Waits until all transfers have this state.
    #[track_caller]
    fn wait_for_all(&self, state: TransferState) -> Vec<Transfer> {
        let is_it = |transfer: &Transfer| transfer.state == state;
        let snapshot = self.wait_for(|snapshot| snapshot.transfers.iter().all(is_it));
        snapshot.transfers.clone()
    }

    /// What was left on the device or the Mac, after everything is done.
    #[track_caller]
    fn leftovers(&self) -> Vec<QueueLeftover> {
        self.wait_until_idle();
        let transfers = self.wait_for(|_| true).transfers.clone();
        let all = transfers.into_iter();
        all.flat_map(|one| one.outcome.leftovers.clone()).collect()
    }

    /// Waits until there is nothing left to do, such as cleaning up.
    #[track_caller]
    fn wait_until_idle(&self) {
        let start = Instant::now();
        while !self.0.board().is_idle() {
            assert!(start.elapsed() < LIMIT, "there is always more to do");
            thread::yield_now();
        }
    }

    /// The import history learns of a photo a moment after its transfer is done.
    #[track_caller]
    fn wait_until_remembered(&self) {
        let start = Instant::now();
        while !self.0.board().all_unremembered(1).is_empty() {
            assert!(start.elapsed() < LIMIT, "a photo is never remembered");
            thread::yield_now();
        }
    }

    /// Stops it and waits until everything is saved.
    #[track_caller]
    fn end(self) {
        self.stop();
        let mut after = 0;
        while let Some(snapshot) = wait(self.next(after)) {
            after = snapshot.revision;
        }
        assert!(!self.has_failed());
    }

    fn ids(&self) -> Vec<TransferId> {
        let news = self.0.news();
        news.latest.transfers.iter().map(|t| t.id).collect()
    }
}

#[track_caller]
fn wait<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let alarm = Arc::new(Alarm::default());
    alarm.thread.set(thread::current()).unwrap();
    let waker = Waker::from(Arc::clone(&alarm));
    let start = Instant::now();
    loop {
        if let Poll::Ready(result) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return result;
        }
        assert!(start.elapsed() < LIMIT, "nothing happened");
        alarm.wait(LIMIT);
    }
}

fn one<T>(mut items: Vec<T>) -> T {
    assert_eq!(items.len(), 1);
    items.remove(0)
}

fn map<const N: usize>(files: [(&str, Vec<u8>); N]) -> BTreeMap<String, Vec<u8>> {
    let files = files.into_iter();
    files
        .map(|(name, contents)| (name.into(), contents))
        .collect()
}

#[test]
fn copies_and_moves_in_both_directions() {
    for moves in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        world.put(11, "b.jpg", &contents(2));
        world.write("Out/c.jpg", &contents(3));
        world.write("d.jpg", &contents(4));
        let queue = world.open();
        let mut operation = copy_all(vec![world.camera_to_mac()]);
        operation.moves = moves;
        queue.add(operation).unwrap();
        let transfer = one(queue.wait_for_all(TransferState::Done));
        assert_eq!((transfer.outcome.copied, transfer.outcome.kept), (2, 0));
        assert_eq!((transfer.files, transfer.total_files), (2, 2));
        assert_eq!(transfer.bytes, transfer.total_bytes);
        assert_eq!(world.mac_files()["Camera/a.jpg"], contents(1));
        assert_eq!(world.mac_files()["Camera/b.jpg"], contents(2));
        let is_gone = world.phone_files().is_empty();
        assert_eq!(is_gone, moves);

        queue.clear(&queue.ids());
        let mut operation = copy_all(vec![world.to_device("Out"), world.to_device("d.jpg")]);
        for item in &mut operation.items {
            if let Route::ToDevice { into, .. } = item {
                *into = device_path("/DCIM");
            }
        }
        operation.moves = moves;
        queue.add(operation).unwrap();
        queue.wait_for(|snapshot| {
            snapshot.transfers.len() == 2
                && snapshot
                    .transfers
                    .iter()
                    .all(|t| t.state == TransferState::Done)
        });
        assert_eq!(world.phone_files()["/DCIM/Out/c.jpg"], contents(3));
        assert_eq!(world.phone_files()["/DCIM/d.jpg"], contents(4));
        assert_eq!(world.mac("Out").exists(), !moves);
        assert_eq!(world.mac("d.jpg").exists(), !moves);
        queue.end();
    }
}

#[test]
fn a_taken_name_is_asked_about_before_anything_is_copied() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "b.jpg", &contents(2));
    world.write("b.jpg", b"old");
    let queue = world.open();
    let items = vec![world.file_to_mac("a.jpg"), world.file_to_mac("b.jpg")];
    queue.add(copy_all(items)).unwrap();
    let is_asking = |snapshot: &QueueSnapshot| {
        snapshot
            .transfers
            .iter()
            .any(|t| t.state == TransferState::Asking)
    };
    let snapshot = queue.wait_for(is_asking);
    let asking = &snapshot.transfers[1];
    assert_eq!(asking.outcome.conflicts, 1);
    assert_eq!(
        asking.outcome.first_conflict.as_deref(),
        Some("/DCIM/Camera/b.jpg")
    );
    assert_eq!(snapshot.transfers[0].state, TransferState::Queued);
    assert_eq!(world.mac_files(), map([("b.jpg", b"old".to_vec())]));

    // Another operation doesn't wait for the answer.
    world.put(12, "c.jpg", &contents(3));
    queue
        .add(copy_all(vec![world.file_to_mac("c.jpg")]))
        .unwrap();
    let snapshot =
        queue.wait_for(|s| s.transfers.len() == 3 && s.transfers[2].state == TransferState::Done);
    assert_eq!(snapshot.transfers[0].state, TransferState::Queued);

    queue.answer(asking.id, OnConflict::Replace);
    queue.wait_for_all(TransferState::Done);
    let expected = [
        ("a.jpg", contents(1)),
        ("b.jpg", contents(2)),
        ("c.jpg", contents(3)),
    ];
    assert_eq!(world.mac_files(), map(expected));
    queue.end();
}

#[test]
fn a_new_file_with_a_taken_name_is_asked_about_too() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "b.jpg", &contents(2));
    let target = world.mac("b.jpg");
    world.state().on_read = Some(Box::new(move |_, _| fs::write(&target, "new").unwrap()));
    let queue = world.open();
    let items = vec![world.file_to_mac("a.jpg"), world.file_to_mac("b.jpg")];
    queue.add(copy_all(items)).unwrap();
    let snapshot = queue.wait_for(|s| s.transfers.iter().any(|t| t.state == TransferState::Asking));
    assert_eq!(snapshot.transfers[0].state, TransferState::Done);
    assert_eq!(fs::read(world.mac("b.jpg")).unwrap(), b"new");
    world.state().on_read = None;
    queue.answer(snapshot.transfers[1].id, OnConflict::KeepBoth);
    queue.wait_for_all(TransferState::Done);
    assert_eq!(world.mac_files()["b 2.jpg"], contents(2));
    queue.end();
}

/// A second folder on the phone with another `a.jpg`.
fn add_second_folder(world: &World) -> Route {
    let mut state = world.state();
    state
        .folders
        .get_mut(&Some(1))
        .unwrap()
        .push(fake_folder(3, "Other"));
    state.put(Some(3), 30, "a.jpg", Some(DATE), &contents(9));
    drop(state);
    Route::ToMac {
        original: device_path("/DCIM/Other/a.jpg"),
        kind: EntryKind::File {
            size: contents(9).len() as u64,
        },
        modified: Some(DATE),
        into: world.mac(""),
    }
}

/// Two originals with the same name, of which the second waits until the first is copied.
fn check_equal_names(world: &World, items: Vec<Route>, restarts: bool) {
    world.source.remove(&id(0));
    let mut queue = world.open();
    let mut operation = copy_all(items);
    operation.on_conflict = Some(OnConflict::Replace);
    queue.add(operation).unwrap();
    let second = queue.wait_for(|_| true).transfers[1].id;
    queue.pause(&[second]);
    world.report(0, true);
    queue.wait_for(|s| s.transfers[0].state == TransferState::Done);
    if restarts {
        queue.end();
        queue = world.open();
    }
    queue.resume(&[second]);
    let snapshot = queue.wait_for(|s| s.transfers[1].state.is_finished());
    let failure = &snapshot.transfers[1].outcome.failures[0];
    assert_eq!(failure.error, TransferError::NameTaken);
    queue.end();
}

#[test]
fn equal_names_from_two_transfers_never_replace_each_other() {
    for restarts in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        let other = add_second_folder(&world);
        check_equal_names(&world, vec![world.file_to_mac("a.jpg"), other], restarts);
        assert_eq!(world.mac_files(), map([("a.jpg", contents(1))]));

        let world = World::new();
        world.write("1/a.jpg", &contents(1));
        world.write("2/a.jpg", &contents(2));
        let items = vec![world.to_device("1/a.jpg"), world.to_device("2/a.jpg")];
        check_equal_names(&world, items, restarts);
        assert_eq!(
            world.phone_files(),
            map([("/DCIM/Camera/a.jpg", contents(1))])
        );
    }
}

#[test]
fn two_phones_copy_at_the_same_time() {
    let world = World::with_phones(2);
    // Each one only goes on once the other has begun.
    let begun = Arc::new(AtomicUsize::new(0));
    let (sender, receiver) = std::sync::mpsc::channel();
    let receiver = Arc::new(Mutex::new(Some(receiver)));
    for (number, phone) in world.phones.iter().enumerate() {
        let byte = u8::try_from(number + 1).unwrap();
        let mut state = phone.state();
        state.put(CAMERA, 10, "a.jpg", Some(DATE), &contents(byte));
        let (begun, sender, receiver) = (Arc::clone(&begun), sender.clone(), Arc::clone(&receiver));
        state.on_read = Some(Box::new(move |_, position| {
            if position > 0 {
                return;
            }
            if begun.fetch_add(1, Ordering::SeqCst) == 1 {
                sender.send(()).unwrap();
            } else if let Some(receiver) = receiver.lock().unwrap().take() {
                receiver.recv_timeout(LIMIT).unwrap();
            }
        }));
    }
    let queue = world.open();
    for phone in 0..2 {
        let mut operation = copy_all(vec![Route::ToMac {
            original: device_path("/DCIM/Camera/a.jpg"),
            kind: EntryKind::File {
                size: 2 * PIECE as u64 + 501 + phone as u64,
            },
            modified: Some(DATE),
            into: world.mac(""),
        }]);
        operation.device = id(phone);
        operation.on_conflict = Some(OnConflict::Replace);
        queue.add(operation).unwrap();
    }
    let snapshot = queue.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
    // They had the same name, so one of them stays on its phone.
    let count = |state| {
        snapshot
            .transfers
            .iter()
            .filter(|t| t.state == state)
            .count()
    };
    assert_eq!(
        (count(TransferState::Done), count(TransferState::Failed)),
        (1, 1)
    );
    assert_eq!(world.mac_files().len(), 1);
    queue.end();
}

#[test]
fn a_copy_continues_when_the_phone_is_back() {
    let world = World::new();
    world.put(10, "a.jpg", &long());
    world.state().on_read = Some(Box::new(|state, position| {
        state.unplugged |= position >= 90 * PIECE;
    }));
    let queue = world.open();
    queue
        .add(copy_all(vec![world.file_to_mac("a.jpg")]))
        .unwrap();
    queue.wait_for_all(TransferState::Interrupted);
    // The watch still calls the broken connection ready. That alone changes nothing.
    world.report(0, true);
    world.source.remove(&id(0));
    world.state().on_read = None;
    world.phones[0].plug_in();
    assert_eq!(world.state().reads.len(), 1);
    world.connect(0);
    queue.wait_for_all(TransferState::Done);
    assert_eq!(world.mac_files(), map([("a.jpg", long())]));
    assert!(world.state().reads[1] > 0);
    queue.end();
}

#[test]
fn another_phone_with_the_same_id_is_left_alone() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.source.remove(&id(0));
    let queue = world.open();
    let mut operation = copy_all(vec![world.file_to_mac("a.jpg")]);
    operation.device_name = Some("Another".into());
    queue.add(operation).unwrap();
    // The first one shows that the queue has seen the phone.
    queue
        .add(copy_all(vec![world.file_to_mac("a.jpg")]))
        .unwrap();
    world.report(0, true);
    let snapshot =
        queue.wait_for(|s| s.transfers.len() == 2 && s.transfers[1].state == TransferState::Done);
    assert_eq!(snapshot.transfers[0].state, TransferState::Interrupted);
    queue.end();
}

#[test]
fn a_file_that_is_not_the_one_the_user_saw_replaces_nothing() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.write("a.jpg", b"old");
    let mut operation = copy_all(vec![world.file_to_mac("a.jpg")]);
    operation.on_conflict = Some(OnConflict::Replace);
    world.put(10, "a.jpg", &contents(2));
    let queue = world.open();
    queue.add(operation).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Failed));
    assert_eq!(
        transfer.outcome.failures[0].error,
        TransferError::OriginalChanged
    );
    assert_eq!(world.mac_files(), map([("a.jpg", b"old".to_vec())]));
    // The user has seen that by now.
    queue.retry(&[transfer.id]);
    queue.wait_for_all(TransferState::Done);
    assert_eq!(world.mac_files(), map([("a.jpg", contents(2))]));
    queue.end();
}

#[test]
fn a_locked_phone_continues_once_it_is_unlocked() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "b.jpg", &contents(2));
    world.state().on_read = Some(Box::new(|state, position| {
        if state.reads.len() == 1 && position > PIECE {
            state.locked = true;
            state.read_error = Some(Error::NotReady);
        }
    }));
    let queue = world.open();
    queue.add(copy_all(vec![world.camera_to_mac()])).unwrap();
    queue.wait_for_all(TransferState::Locked);
    {
        let mut state = world.state();
        state.locked = false;
        state.read_error = None;
        state.on_read = None;
    }
    world.report(0, true);
    let transfer = one(queue.wait_for_all(TransferState::Done));
    assert_eq!(transfer.outcome.copied, 2);
    queue.end();
}

/// Opens the phone again each time, until the transfer is over.
fn reconnect_until_over(world: &World, queue: &Queue) {
    let start = Instant::now();
    loop {
        // This never waits for a change, because a fast queue can be a round further by then.
        let state = queue.wait_for(|_| true).transfers[0].state;
        if state.is_finished() {
            return;
        }
        if matches!(state, TransferState::Interrupted | TransferState::Locked) {
            let is_broken = world.state().broken;
            if is_broken {
                world.connect(0);
            } else {
                world.report(0, true);
            }
        }
        assert!(start.elapsed() < LIMIT, "it is tried for ever");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_transfer_that_breaks_the_connection_each_time_fails() {
    let world = World::new();
    world.write("a.jpg", &contents(1));
    world.state().sending.on_send = Some(Box::new(|state, _| state.broken = true));
    let queue = world.open();
    queue.add(copy_all(vec![world.to_device("a.jpg")])).unwrap();
    reconnect_until_over(&world, &queue);
    queue.wait_for_all(TransferState::Failed);
    assert_eq!(world.state().sending.started, 5);
    queue.end();
}

/// Holds a copy near its end until the returned sender is used or dropped.
fn hold(world: &World, at: u64) -> (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) {
    let (go, go_on) = std::sync::mpsc::channel::<()>();
    let (held, on_hold) = std::sync::mpsc::channel();
    let mut pause = Some(move || {
        held.send(()).unwrap();
        let _ = go_on.recv_timeout(LIMIT);
    });
    let mut reach = move |position: u64| {
        if position >= at
            && let Some(pause) = pause.take()
        {
            pause();
        }
    };
    let mut state = world.state();
    if state.folders[&CAMERA].is_empty() {
        state.sending.on_send = Some(Box::new(move |_, position| reach(position)));
    } else {
        state.on_read = Some(Box::new(move |_, position| reach(position as u64)));
    }
    (go, on_hold)
}

#[test]
fn pausing_keeps_what_has_arrived_and_resuming_continues() {
    let world = World::new();
    world.put(10, "a.jpg", &long());
    let (go, is_held) = hold(&world, 90 * PIECE as u64);
    let queue = world.open();
    queue
        .add(copy_all(vec![world.file_to_mac("a.jpg")]))
        .unwrap();
    is_held.recv_timeout(LIMIT).unwrap();
    assert!(queue.is_running());
    queue.pause(&queue.ids());
    let snapshot = queue.wait_for(|s| s.transfers[0].is_stopping);
    assert!(snapshot.transfers[0].state.is_running());
    drop(go);
    queue.wait_for_all(TransferState::Paused);
    assert!(!queue.is_running());
    queue.resume(&queue.ids());
    queue.wait_for_all(TransferState::Done);
    assert_eq!(world.mac_files(), map([("a.jpg", long())]));
    assert!(world.state().reads[1] > 0);
    queue.end();
}

#[test]
fn canceling_removes_the_unfinished_copy_and_nothing_else() {
    for to_device in [false, true] {
        let world = World::new();
        if to_device {
            world.write("a.jpg", &contents(1));
        } else {
            world.put(10, "a.jpg", &contents(1));
        }
        let before = (world.mac_files(), world.phone_files());
        let (go, is_held) = hold(&world, 1000);
        let queue = world.open();
        let item = if to_device {
            world.to_device("a.jpg")
        } else {
            world.file_to_mac("a.jpg")
        };
        let mut operation = copy_all(vec![item]);
        operation.moves = true;
        queue.add(operation).unwrap();
        is_held.recv_timeout(LIMIT).unwrap();
        queue.cancel(&queue.ids());
        drop(go);
        queue.wait_for_all(TransferState::Canceled);
        queue.clear(&queue.ids());
        queue.wait_for(|s| s.transfers.is_empty());
        queue.end();
        let queue = world.open();
        queue.wait_for(|s| s.transfers.is_empty());
        queue.end();
        assert_eq!((world.mac_files(), world.phone_files()), before);
    }
}

#[test]
fn an_upload_that_was_cut_off_is_removed_once_the_phone_is_back() {
    let world = World::new();
    world.write("a.jpg", &contents(1));
    world.state().sending.on_send = Some(Box::new(|state, sent| state.broken |= sent > 0));
    let queue = world.open();
    queue.add(copy_all(vec![world.to_device("a.jpg")])).unwrap();
    queue.wait_for_all(TransferState::Interrupted);
    assert_eq!(world.phone_files().len(), 1);
    queue.cancel(&queue.ids());
    queue.clear(&queue.ids());
    queue.wait_for(|s| s.transfers.is_empty());
    // The note survives, although the user doesn't see the transfer any more.
    queue.end();
    let queue = world.open();
    world.state().sending.on_send = None;
    let step = Arc::new(AtomicUsize::new(0));
    drop(step);
    world.connect(0);
    // A second transfer comes after the cleaning.
    world.write("b.jpg", &contents(2));
    queue.add(copy_all(vec![world.to_device("b.jpg")])).unwrap();
    queue.wait_for(|s| s.transfers.len() == 1 && s.transfers[0].state == TransferState::Done);
    assert_eq!(
        world.phone_files(),
        map([("/DCIM/Camera/b.jpg", contents(2))])
    );
    assert_eq!(world.mac_files().len(), 2);
    queue.end();
}

#[test]
fn a_cut_off_upload_stays_if_its_original_is_gone() {
    let world = World::new();
    world.write("a.jpg", &contents(1));
    world.state().sending.on_send = Some(Box::new(|state, sent| state.broken |= sent > 0));
    let queue = world.open();
    queue.add(copy_all(vec![world.to_device("a.jpg")])).unwrap();
    queue.wait_for_all(TransferState::Interrupted);
    fs::remove_file(world.mac("a.jpg")).unwrap();
    world.state().sending.on_send = None;
    world.connect(0);
    let transfer = one(queue.wait_for_all(TransferState::Failed));
    assert_eq!(transfer.outcome.error, Some(TransferError::OriginalMissing));
    assert_eq!(world.phone_files().len(), 1);
    let leftover = one(transfer.outcome.leftovers.clone());
    assert!(matches!(leftover, QueueLeftover::OnDevice { .. }));
    queue.end();
}

#[test]
fn a_failed_transfer_only_tries_the_rest_again() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "b.jpg", &contents(2));
    fs::create_dir_all(world.mac("Camera/b.jpg")).unwrap();
    let queue = world.open();
    let mut operation = copy_all(vec![world.camera_to_mac()]);
    operation.on_conflict = Some(OnConflict::Replace);
    queue.add(operation).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Failed));
    assert_eq!((transfer.outcome.copied, transfer.outcome.failed), (1, 1));
    fs::remove_dir(world.mac("Camera/b.jpg")).unwrap();
    let reads = world.state().reads.len();
    queue.retry(&[transfer.id]);
    let transfer = one(queue.wait_for_all(TransferState::Done));
    assert_eq!((transfer.outcome.copied, transfer.outcome.failed), (2, 0));
    assert_eq!(world.state().reads.len(), reads + 1);
    queue.end();
}

#[test]
fn a_move_keeps_every_original_that_is_in_doubt() {
    // What happens once the copy is complete, and the reason to keep the original.
    type Doubt = (fn(&World), KeptReason);
    let doubts: [Doubt; 4] = [
        (
            |world| world.put(10, "a.jpg", &contents(7)),
            KeptReason::Changed,
        ),
        (
            |world| fs::remove_file(world.mac("a.jpg")).unwrap(),
            KeptReason::CopyMissing,
        ),
        (
            // Another file with the same number and size.
            |world| fs::write(world.mac("a.jpg"), vec![7; contents(1).len()]).unwrap(),
            KeptReason::CopyMissing,
        ),
        (
            |world| {
                world.state().abilities = Some(Abilities {
                    read_only: false,
                    create_folder: true,
                    rename: true,
                    move_items: true,
                    delete: false,
                });
            },
            KeptReason::NotAllowed,
        ),
    ];
    for (doubt, reason) in doubts {
        let mut world = World::new();
        world.put(10, "a.jpg", &contents(1));
        let helper = World {
            phones: world.phones.clone(),
            manager: Arc::clone(&world.manager),
            source: world.source.clone(),
            hooks: Hooks::default(),
            app: world.app,
            accesses: Arc::default(),
            files: Arc::clone(&world.files),
            rest: Duration::ZERO,
            on_access: None,
        };
        let helper = Mutex::new(helper);
        let is_named = AtomicUsize::new(0);
        world.hooks.on_step = Some(Arc::new(move |step| match step {
            "the copy has its name" => is_named.store(1, Ordering::SeqCst),
            // The note that the original is about to go.
            "append" if is_named.swap(0, Ordering::SeqCst) == 1 => {
                doubt(&helper.lock().unwrap());
            }
            _ => {}
        }));
        let queue = world.open();
        let mut operation = copy_all(vec![world.file_to_mac("a.jpg")]);
        operation.moves = true;
        queue.add(operation).unwrap();
        let transfer = one(queue
            .wait_for(|s| s.transfers[0].state.is_finished())
            .transfers
            .clone());
        assert_eq!(
            transfer.state,
            TransferState::Done,
            "{:?}",
            transfer.outcome
        );
        assert_eq!(one(transfer.outcome.kept_originals.clone()).reason, reason);
        assert_eq!(world.phone_files().len(), 1, "{reason:?}");
        queue.end();
    }
}

#[test]
fn a_mac_original_stays_if_it_changed_or_was_just_saved() {
    let reasons = [
        KeptReason::Changed,
        KeptReason::JustChanged,
        KeptReason::CopyMissing,
        // The second time, the copy is there but was changed.
        KeptReason::CopyMissing,
    ];
    for (number, reason) in reasons.into_iter().enumerate() {
        let mut world = World::new();
        world.write("a.jpg", &contents(1));
        let (path, phone) = (world.mac("a.jpg"), world.phones[0].clone());
        if reason == KeptReason::JustChanged {
            // As if the copy began at the moment of the change.
            world.hooks.clock_ahead = Duration::ZERO;
            world.hooks.clock = Some(fs::metadata(&path).unwrap().modified().unwrap());
        } else {
            let renamed = AtomicUsize::new(0);
            world.hooks.on_step = Some(Arc::new(move |step| {
                let is_named = step == "the phone was changed";
                if is_named
                    && renamed.fetch_add(1, Ordering::SeqCst) == 0
                    && reason == KeptReason::Changed
                {
                    fs::write(&path, "changed").unwrap();
                }
                // The note right before deleting.
                if step == "appended" && reason == KeptReason::CopyMissing {
                    let mut state = phone.state();
                    if renamed.load(Ordering::SeqCst) > 0 {
                        if number == 2 {
                            state.folders.insert(CAMERA, Vec::new());
                        } else {
                            state.put(CAMERA, 1001, "a.jpg", None, b"short");
                        }
                    }
                }
            }));
        }
        let queue = world.open();
        let mut operation = copy_all(vec![world.to_device("a.jpg")]);
        operation.moves = true;
        queue.add(operation).unwrap();
        let snapshot = queue.wait_for(|s| s.transfers[0].state.is_finished());
        assert!(world.mac("a.jpg").exists());
        let kept = &snapshot.transfers[0].outcome.kept_originals;
        assert_eq!(one(kept.clone()).reason, reason);
        queue.end();
    }
}

#[test]
fn a_folder_goes_only_when_nothing_is_left_in_it() {
    let world = World::new();
    world.write("Out/a.jpg", &contents(1));
    world.write("Out/.DS_Store", b"window");
    world.write("Out/._a.jpg", &[0, 5, 22, 7, 0]);
    world.write("Out/In/b.jpg", &contents(2));
    std::os::unix::fs::symlink("a.jpg", world.mac("Out/In/link")).unwrap();
    let queue = world.open();
    let mut operation = copy_all(vec![world.to_device("Out")]);
    operation.moves = true;
    queue.add(operation.clone()).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Done));
    assert_eq!((transfer.outcome.copied, transfer.outcome.left_out), (2, 1));
    // The link stays, and with it both folders and what belongs to them.
    assert!(world.mac("Out/In/link").is_symlink());
    assert!(world.mac("Out/.DS_Store").exists());
    assert!(!world.mac("Out/a.jpg").exists());

    fs::remove_file(world.mac("Out/In/link")).unwrap();
    queue.clear(&[transfer.id]);
    queue.add(operation).unwrap();
    queue.wait_for(|s| s.transfers.len() == 1 && s.transfers[0].state == TransferState::Done);
    assert!(!world.mac("Out").exists());
    queue.end();
}

#[test]
fn a_companion_that_is_not_from_macos_keeps_its_folder() {
    let world = World::new();
    world.write("Out/a.jpg", &contents(1));
    world.write("Out/._notes", b"mine");
    world.write("Out/.DS_Store", b"window");
    let queue = world.open();
    let mut operation = copy_all(vec![world.to_device("Out")]);
    operation.moves = true;
    queue.add(operation).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Done));
    let kept = one(transfer.outcome.kept_originals.clone());
    assert_eq!(
        (kept.path.as_str(), kept.reason),
        ("Out", KeptReason::NotEmpty)
    );
    assert_eq!(fs::read(world.mac("Out/._notes")).unwrap(), b"mine");
    assert!(world.mac("Out/.DS_Store").exists());
    queue.end();
}

#[test]
fn a_folder_with_a_new_file_stays_on_the_phone() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.state().on_read = Some(Box::new(|state, _| {
        state.put(CAMERA, 11, "new.jpg", Some(DATE), &contents(2));
    }));
    let queue = world.open();
    let mut operation = copy_all(vec![world.camera_to_mac()]);
    operation.moves = true;
    queue.add(operation).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Done));
    assert_eq!(
        one(transfer.outcome.kept_originals.clone()).reason,
        KeptReason::NotEmpty
    );
    assert_eq!(
        world.phone_files(),
        map([("/DCIM/Camera/new.jpg", contents(2))])
    );
    queue.end();
}

#[test]
fn an_empty_folder_that_could_not_be_copied_is_not_deleted() {
    let world = World::new();
    {
        let mut state = world.state();
        let camera = state.folders.get_mut(&CAMERA).unwrap();
        camera.push(fake_folder(3, "Empty"));
        state.folders.insert(Some(3), Vec::new());
    }
    // A file is in the way.
    world.write("Camera/Empty", b"mine");
    let queue = world.open();
    let mut operation = copy_all(vec![world.camera_to_mac()]);
    operation.moves = true;
    queue.add(operation).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Failed));
    assert_eq!(transfer.outcome.failed, 1);
    assert_eq!(world.state().changes, [""; 0]);
    queue.end();
}

#[test]
fn space_is_counted_over_all_waiting_transfers() {
    let world = World::new();
    for number in 1..=3 {
        world.write(&format!("{number}.jpg"), &contents(number));
    }
    // Enough for two of them, but not for three.
    let two = (contents(1).len() + contents(2).len()) as u64;
    world.state().free = Some(two);
    let queue = world.open();
    let items = (1..=3).map(|number| world.to_device(&format!("{number}.jpg")));
    queue.add(copy_all(items.collect())).unwrap();
    let snapshot = queue.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
    let states: Vec<_> = snapshot.transfers.iter().map(|t| t.state).collect();
    assert_eq!(
        states,
        [
            TransferState::Done,
            TransferState::Done,
            TransferState::Failed
        ]
    );
    let needed = two + contents(3).len() as u64;
    assert_eq!(
        snapshot.transfers[2].outcome.error,
        Some(TransferError::NotEnoughSpace {
            needed,
            available: two
        })
    );
    // Nothing waits any more, so there is enough for it now.
    queue.retry(&[snapshot.transfers[2].id]);
    queue.wait_for_all(TransferState::Done);
    queue.end();
}

#[test]
fn quitting_ends_a_copy_and_the_next_start_continues_it() {
    let world = World::new();
    world.put(10, "a.jpg", &long());
    let (go, is_held) = hold(&world, 90 * PIECE as u64);
    let queue = world.open();
    queue
        .add(copy_all(vec![world.file_to_mac("a.jpg")]))
        .unwrap();
    is_held.recv_timeout(LIMIT).unwrap();
    queue.stop();
    drop(go);
    queue.end();
    assert_eq!(world.state().abandoned_reads, 0);
    let queue = world.open();
    queue.wait_for_all(TransferState::Done);
    assert!(world.state().reads[1] > 0);
    queue.end();
}

#[test]
fn paused_transfers_stay_paused_and_the_terminal_asks_first() {
    let mut world = World::new();
    world.put(10, "a.jpg", &contents(1));
    for app in [QueueApp::Mac, QueueApp::Terminal] {
        world.app = app;
        world.source.remove(&id(0));
        let queue = world.open();
        queue
            .add(copy_all(vec![world.file_to_mac("a.jpg")]))
            .unwrap();
        if app == QueueApp::Mac {
            queue.pause(&queue.ids());
            let ids: Vec<_> = queue
                .wait_for(|s| s.transfers.len() == 1)
                .transfers
                .iter()
                .map(|t| t.id)
                .collect();
            queue.pause(&ids);
            queue.wait_for_all(TransferState::Paused);
        }
        queue.end();
        world.report(0, true);
        let queue = world.open();
        queue.wait_for_all(TransferState::Paused);
        assert!(world.mac_files().is_empty());
        queue.end();
    }
}

#[test]
fn two_apps_never_share_a_queue() {
    let mut world = World::new();
    let queue = world.open();
    assert_eq!(world.try_open().unwrap_err(), QueueError::InUse);
    world.app = QueueApp::Terminal;
    world.open().end();
    world.app = QueueApp::Mac;
    queue.end();
    world.open().end();
}

#[test]
fn a_full_disk_is_reported_and_loses_nothing() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    let queue = world.open();
    world.hooks.is_full.store(true, Ordering::Release);
    let mut operation = copy_all(vec![world.file_to_mac("a.jpg")]);
    operation.moves = true;
    assert_eq!(queue.add(operation.clone()), Err(AddError::NotSaved));
    queue.wait_for(|s| s.is_unsaved && s.transfers.is_empty());

    // What was refused doesn't come back, although some of it may have been written.
    queue.end();
    world.hooks.is_full.store(false, Ordering::Release);
    let queue = world.open();
    queue.wait_for(|s| !s.is_unsaved && s.transfers.is_empty());

    // It fills up during the copy.
    world.hooks.is_full.store(false, Ordering::Release);
    let is_full = Arc::clone(&world.hooks.is_full);
    world.state().on_read = Some(Box::new(move |_, _| is_full.store(true, Ordering::Release)));
    queue.add(operation).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Done).clone());
    // Without a note, nothing is deleted.
    assert_eq!(
        one(transfer.outcome.kept_originals.clone()).reason,
        KeptReason::NotSaved
    );
    assert_eq!(world.phone_files().len(), 1);
    assert_eq!(world.mac_files().len(), 1);
    queue.wait_for(|s| s.is_unsaved);
    world.hooks.is_full.store(false, Ordering::Release);
    queue.end();
    let queue = world.open();
    let snapshot = queue.wait_for(|s| !s.is_unsaved);
    assert_eq!(snapshot.transfers[0].state, TransferState::Done);
    queue.end();
}

#[test]
fn incomplete_paths_are_refused() {
    let world = World::new();
    let queue = world.open();
    let to = |original: &str| Route::ToDevice {
        original: original.into(),
        into: device_path("/"),
    };
    for path in ["a.jpg", "/a/../b.jpg", "/", "/a/\0"] {
        let added = queue.add(copy_all(vec![to(path)]));
        assert_eq!(added, Err(AddError::InvalidPath), "{path}");
    }
    assert_eq!(queue.add(copy_all(Vec::new())), Err(AddError::InvalidPath));
    queue.stop();
    assert_eq!(queue.add(copy_all(vec![to("/a")])), Err(AddError::Stopped));
    queue.end();
}

#[test]
fn a_mistake_in_one_transfer_does_not_stop_the_others() {
    let mut world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "b.jpg", &contents(2));
    let is_over = AtomicUsize::new(0);
    world.hooks.on_step = Some(Arc::new(move |step| {
        if step == "a partial file is there" {
            assert!(
                is_over.fetch_add(1, Ordering::SeqCst) > 0,
                "expected by the test"
            );
        }
    }));
    let queue = world.open();
    let items = vec![world.file_to_mac("a.jpg"), world.file_to_mac("b.jpg")];
    queue.add(copy_all(items)).unwrap();
    let snapshot = queue.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
    assert_eq!(
        snapshot.transfers[0].outcome.error,
        Some(TransferError::Internal)
    );
    assert_eq!(snapshot.transfers[1].state, TransferState::Done);
    queue.end();
}

/// Shows that nothing gets slow with many transfers. The limits are generous, because
/// this also runs on busy machines without optimisation.
#[test]
fn ten_thousand_transfers_stay_fast() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.source.remove(&id(0));
    let queue = world.open();
    let items = (0..10_000).map(|number| Route::ToMac {
        original: device_path(&format!("/DCIM/Camera/{number}.jpg")),
        kind: EntryKind::File { size: 1000 },
        modified: Some(DATE),
        into: world.mac(""),
    });
    let measure = |name: &str, limit: Duration, action: &mut dyn FnMut()| {
        let start = Instant::now();
        action();
        let time = start.elapsed();
        eprintln!("{name}: {time:?}");
        assert!(time < limit, "{name}: {time:?}");
    };
    let operation = copy_all(items.collect());
    measure("add", Duration::from_secs(60), &mut || {
        queue.add(operation.clone()).unwrap();
    });
    queue.wait_for(|s| s.transfers.len() == 10_000);
    // This writes the file anew, because it has grown so much.
    queue.0.board().pause(&[TransferId(4)]);
    measure("snapshot", Duration::from_secs(5), &mut || {
        let mut board = queue.0.board();
        board.pause(&[TransferId(5)]);
        board.snapshot(Duration::ZERO).unwrap();
    });
    measure("save one", Duration::from_secs(5), &mut || {
        queue.0.board().pause(&[TransferId(6)]);
    });
    let ids: Vec<_> = queue.ids();
    measure("pause all", Duration::from_secs(60), &mut || {
        queue.pause(&ids);
    });
    queue.end();
    let size = fs::metadata(world.queue_file()).unwrap().len();
    eprintln!("size: {size}");
    let mut queue = None;
    measure("open", Duration::from_secs(60), &mut || {
        queue = Some(world.open());
    });
    let queue = queue.unwrap();
    queue.wait_for(|s| s.transfers.len() == 10_000);
    queue.end();
}

#[test]
fn a_folder_is_only_used_while_the_app_has_access() {
    let mut world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.write("Out/b.jpg", &contents(2));
    let accesses = Arc::clone(&world.accesses);
    let without = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&without);
    let seen = Arc::new(AtomicUsize::new(0));
    let steps = Arc::clone(&seen);
    world.hooks.on_step = Some(Arc::new(move |step| {
        let uses_mac = [
            "a partial file is there",
            "the copy has its name",
            "an original was deleted",
            "a folder was deleted",
        ];
        if uses_mac.contains(&step) {
            steps.fetch_add(1, Ordering::SeqCst);
            count.fetch_add(
                usize::from(accesses.load(Ordering::SeqCst) == 0),
                Ordering::SeqCst,
            );
        }
    }));
    let queue = world.open();
    let mut operation = copy_all(vec![world.file_to_mac("a.jpg"), world.to_device("Out")]);
    operation.moves = true;
    queue.add(operation).unwrap();
    queue.wait_for_all(TransferState::Done);
    queue.end();
    assert_eq!(seen.load(Ordering::SeqCst), 4);
    assert_eq!(without.load(Ordering::SeqCst), 0);
    assert_eq!(world.accesses.load(Ordering::SeqCst), 0);
}
