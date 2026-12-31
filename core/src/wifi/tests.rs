// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A Mac and a phone on one computer, with a real encrypted connection between them.

use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ferry_link::{
    Devices, Door, Fingerprint, KeyError, KeyStore, Limits, Link, LinkError, Met, PrivateKey,
    SoftwareKey, connect,
};
use ferry_messages::{
    Access, Answer, Answers, Date, Direction, Farewell, Folder, Item, ItemKind, MAX_LISTS,
    MAX_PART, Name, Object, Part, Piece, Problem, Progress, Request,
};
use tempfile::TempDir;

use super::phone::Times;
use super::{PhoneApp, PhoneServer, ServeEnd};
use crate::LocalStorage;

const TIME: Duration = Duration::from_secs(10);

/// Keeps a key as long as the test runs.
#[derive(Default)]
struct InMemory(Mutex<Option<Vec<u8>>>);

impl KeyStore for InMemory {
    fn load(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, KeyError> {
        Ok(self.0.lock().unwrap().clone().map(Into::into))
    }

    fn store_first(&self, key: &[u8]) -> Result<bool, KeyError> {
        *self.0.lock().unwrap() = Some(key.to_vec());
        Ok(true)
    }
}

type Check = Box<dyn FnMut() -> Result<(), Problem> + Send>;

/// What a test does whenever the phone has read a part of a file to compare it.
#[derive(Default)]
pub(super) struct Digests(Mutex<Option<Check>>);

impl Digests {
    pub(super) fn pass(&self) -> Result<(), Problem> {
        let mut check = self.0.lock().unwrap();
        check.as_mut().map_or(Ok(()), |check| check())
    }
}

pub(crate) fn key() -> Arc<SoftwareKey> {
    SoftwareKey::load_or_make(&InMemory::default()).unwrap()
}

/// Both ends of a connection, first that of the Mac.
pub(super) fn links(mac: Arc<SoftwareKey>, phone: Arc<SoftwareKey>) -> (Link, Link) {
    links_over(mac, phone, |address| address)
}

/// The same, but the phone connects to the address that `way` gives for the one of the Mac.
fn links_over(
    mac: Arc<SoftwareKey>,
    phone: Arc<SoftwareKey>,
    way: impl FnOnce(SocketAddr) -> SocketAddr,
) -> (Link, Link) {
    let phones = Devices::new([phone.public_key().fingerprint()]);
    let macs = Devices::new([mac.public_key().fingerprint()]);
    let door = Door::new(mac, phones, Limits::default()).unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let socket = TcpStream::connect(way(listener.local_addr().unwrap())).unwrap();
    let visitor = door.enter(listener.accept().unwrap().0).unwrap();
    let connecting = thread::spawn(move || connect(socket, phone, &macs, TIME).unwrap());
    let Met::Known(link) = visitor.meet().unwrap() else {
        panic!("the phone is known");
    };
    (link, connecting.join().unwrap())
}

/// Passes on what comes to the address that it returns, but only so many bytes in a second.
fn slow_way(to: SocketAddr, speed: u32) -> SocketAddr {
    const PIECE: usize = 64 * 1024;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let there = TcpStream::connect(to).unwrap();
    thread::spawn(move || {
        let here = listener.accept().unwrap().0;
        for (mut from, mut into) in [
            (here.try_clone().unwrap(), there.try_clone().unwrap()),
            (there, here),
        ] {
            thread::spawn(move || {
                let mut piece = vec![0; PIECE];
                let mut free = Instant::now();
                while let Ok(length @ 1..) = from.read(&mut piece) {
                    let time = Duration::from_secs(1) * u32::try_from(length).unwrap() / speed;
                    free = free.max(Instant::now()) + time;
                    thread::sleep(free.saturating_duration_since(Instant::now()));
                    if into.write_all(&piece[..length]).is_err() {
                        break;
                    }
                }
                let _ = into.shutdown(std::net::Shutdown::Write);
            });
        }
    });
    address
}

/// The app on the phone.
struct App {
    access: Mutex<Access>,
    storages: Mutex<Vec<LocalStorage>>,
    shown: Mutex<Vec<Option<Progress>>>,
    named: Mutex<Vec<PathBuf>>,
    /// How long a picture takes.
    slow: Mutex<Duration>,
    /// How long it takes to find the storages.
    slow_storages: Mutex<Duration>,
    pictures: AtomicUsize,
    /// The picture of every photo, instead of one that nobody could show.
    picture: Mutex<Option<Vec<u8>>>,
    /// Showing anything panics.
    is_broken: AtomicBool,
}

impl PhoneApp for App {
    fn access(&self) -> Access {
        *self.access.lock().unwrap()
    }

    fn storages(&self) -> Vec<LocalStorage> {
        let storages = self.storages.lock().unwrap().clone();
        let slow = *self.slow_storages.lock().unwrap();
        thread::sleep(slow);
        storages
    }

    fn thumbnail(&self, file: &Path, edge: u16) -> Option<Vec<u8>> {
        self.pictures.fetch_add(1, Ordering::SeqCst);
        let slow = *self.slow.lock().unwrap();
        thread::sleep(slow);
        assert!(file.is_file());
        assert!(edge != 13, "Android can fail in any way");
        let picture = self.picture.lock().unwrap().clone();
        let is_video = file.extension().is_some_and(|name| name == "mp4");
        (is_video || file.ends_with("a.jpg"))
            .then(|| picture.unwrap_or_else(|| vec![7; edge.into()]))
    }

    fn named(&self, file: &Path) {
        assert!(file.is_file());
        self.named.lock().unwrap().push(file.to_owned());
    }

    fn show(&self, _: Fingerprint, progress: Option<&Progress>) {
        assert!(
            !self.is_broken.load(Ordering::Acquire),
            "a mistake in the app"
        );
        self.shown.lock().unwrap().push(progress.cloned());
    }

    fn left(&self, mac: Fingerprint) {
        self.show(mac, None);
    }
}

pub(crate) struct Phone {
    folder: TempDir,
    app: Arc<App>,
    pub(crate) server: Arc<PhoneServer>,
    pub(super) key: Arc<SoftwareKey>,
}

/// The Mac's end, which knows nothing but the messages.
struct Mac {
    link: Link,
    phone: JoinHandle<ServeEnd>,
    working: usize,
    changes: usize,
}

const QUICK: Times = Times {
    working: Duration::from_millis(100),
    page: Duration::from_millis(500),
    names: 1_000_000,
    deleting: Duration::from_millis(500),
    picture: [Duration::from_secs(5), Duration::from_millis(50)],
};

impl Phone {
    pub(crate) fn new() -> Self {
        Self::with_times(QUICK)
    }

    fn with_times(times: Times) -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("files")).unwrap();
        let app = Arc::new(App {
            access: Mutex::new(Access::AllFiles),
            storages: Mutex::new(vec![storage(1, &folder.path().join("files"))]),
            shown: Mutex::default(),
            named: Mutex::default(),
            slow: Mutex::default(),
            slow_storages: Mutex::default(),
            pictures: AtomicUsize::new(0),
            picture: Mutex::default(),
            is_broken: AtomicBool::new(false),
        });
        let server = server(&app, &folder, times);
        server.start();
        Self {
            folder,
            app,
            server,
            key: key(),
        }
    }

    pub(crate) fn fingerprint(&self) -> Fingerprint {
        self.key.public_key().fingerprint()
    }

    /// The app was ended and is started again.
    pub(crate) fn restart(&mut self) {
        self.server = server(&self.app, &self.folder, QUICK);
        self.server.start();
    }

    /// The picture of `a.jpg`, and how long it takes to make it. Returns how many were made.
    pub(crate) fn set_picture(&self, picture: &[u8], slow: Duration) -> usize {
        *self.app.picture.lock().unwrap() = Some(picture.into());
        *self.app.slow.lock().unwrap() = slow;
        self.app.pictures.load(Ordering::SeqCst)
    }

    /// With the times of the real app.
    pub(crate) fn as_usual() -> Self {
        Self::with_times(Times::default())
    }

    /// It never waits longer than this for a picture.
    pub(crate) fn with_patience(patience: Duration) -> Self {
        Self::with_times(Times {
            picture: [patience; 2],
            ..Times::default()
        })
    }

    /// It deletes only one item before it asks the Mac.
    pub(crate) fn that_deletes_slowly() -> Self {
        Self::with_times(Times {
            deleting: Duration::ZERO,
            ..QUICK
        })
    }

    /// From now on, it says that so many bytes are free.
    pub(crate) fn set_free(&self, bytes: u64) {
        *self.server.free.lock().unwrap() = Some(bytes);
    }

    /// Runs after each comparison, before the Mac hears about it.
    pub(crate) fn on_digest(&self, check: impl FnMut() -> Result<(), Problem> + Send + 'static) {
        *self.server.digests.0.lock().unwrap() = Some(Box::new(check));
    }

    /// Where the phone notes which files were begun.
    pub(crate) fn begun(&self) -> PathBuf {
        self.folder.path().join("begun.json")
    }

    /// What the Mac has said about its copies so far.
    pub(crate) fn shown(&self) -> Vec<Option<Progress>> {
        self.app.shown.lock().unwrap().clone()
    }

    pub(crate) fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join("files").join(path)
    }

    pub(crate) fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        fs::create_dir_all(self.path(path).parent().unwrap()).unwrap();
        fs::write(self.path(path), bytes).unwrap();
    }

    pub(crate) fn allow(&self, access: Access) {
        *self.app.access.lock().unwrap() = access;
    }

    fn connects(&self) -> Mac {
        self.connects_to(key())
    }

    /// The Mac's end, while the phone answers on a thread.
    pub(crate) fn links_to(&self, mac: Arc<SoftwareKey>) -> (Link, JoinHandle<ServeEnd>) {
        let (link, of_phone) = links(mac, self.key.clone());
        let server = Arc::clone(&self.server);
        (link, thread::spawn(move || server.serve(of_phone)))
    }

    /// Like Wi-Fi with so many bytes in a second.
    pub(crate) fn slow_link_to(&self, mac: Arc<SoftwareKey>, speed: u32) -> Link {
        let (link, of_phone) = links_over(mac, self.key.clone(), |to| slow_way(to, speed));
        let server = Arc::clone(&self.server);
        thread::spawn(move || server.serve(of_phone));
        link
    }

    fn connects_to(&self, mac: Arc<SoftwareKey>) -> Mac {
        let (link, phone) = self.links_to(mac);
        Mac {
            link,
            phone,
            working: 0,
            changes: 0,
        }
    }
}

fn server(app: &Arc<App>, folder: &TempDir, times: Times) -> Arc<PhoneServer> {
    let begun = folder.path().join("begun.json");
    let server = PhoneServer::with_times(app.clone(), "Google", "Pixel 9", begun, times);
    Arc::new(server)
}

fn storage(id: u64, path: &Path) -> LocalStorage {
    LocalStorage {
        id,
        name: "Internal storage".into(),
        removable: id != 1,
        path: path.to_owned(),
    }
}

impl Mac {
    fn send(&self, request: &Request) {
        self.link.sender.send(&request.encode().unwrap()).unwrap();
    }

    /// The notice comes from another thread, so some answers can be faster.
    fn hear_of_changes(&mut self, count: usize) {
        for _ in 0..500 {
            if self.changes >= count {
                break;
            }
            thread::sleep(Duration::from_millis(10));
            assert_eq!(self.ask(&Request::Ping), Answer::Done);
        }
        assert_eq!(self.changes, count);
    }

    fn hear(&mut self) -> Result<Answer, LinkError> {
        loop {
            let answer = Answer::decode(&self.link.receiver.receive()?).unwrap();
            match answer {
                Answer::Working => self.working += 1,
                Answer::Changed => self.changes += 1,
                answer => return Ok(answer),
            }
        }
    }

    /// Everything until the answer is complete. Checks its order.
    fn hear_all(&mut self, request: &Request) -> Vec<Answer> {
        let mut order = Answers::to(request);
        let mut all = Vec::new();
        while !order.is_complete() {
            let answer = self.hear().unwrap();
            order.accept(&answer).unwrap();
            all.push(answer);
        }
        all
    }

    fn ask(&mut self, request: &Request) -> Answer {
        self.send(request);
        self.hear_all(request).pop().unwrap()
    }

    /// Reads a whole folder, and returns the last page too.
    fn list(&mut self, folder: Folder) -> (Vec<Item>, Answer) {
        let mut all = Vec::new();
        let mut request = Request::List { folder };
        loop {
            let answer = self.ask(&request);
            let Answer::Items { items, more, .. } = &answer else {
                panic!("{answer:?}");
            };
            all.extend(items.iter().cloned());
            match more {
                Some(list) => request = Request::More { list: *list },
                None => return (all, answer),
            }
        }
    }

    fn names(&mut self, folder: Folder) -> Vec<String> {
        let items = self.list(folder).0.into_iter();
        let mut names: Vec<_> = items.map(|item| item.name.into_string()).collect();
        names.sort();
        names
    }

    fn find(&mut self, folder: Folder, name: &str) -> (Object, u64) {
        let items = self.list(folder).0;
        let item = items.iter().find(|item| item.name.as_str() == name);
        let item = item.unwrap_or_else(|| panic!("no {name}"));
        let object = Object {
            storage: folder.storage,
            object: item.object,
        };
        let revision = match item.kind {
            ItemKind::File { revision, .. } => revision,
            ItemKind::Folder => 0,
        };
        (object, revision)
    }

    fn write(&mut self, bytes: &[u8]) -> Answer {
        let length = part(bytes.len());
        self.send(&Request::Write { length });
        for piece in bytes.chunks(Piece::MAX) {
            let bytes = Piece::new(piece.to_vec()).unwrap();
            self.send(&Request::Data { bytes });
        }
        self.hear_all(&Request::Write { length }).pop().unwrap()
    }

    fn hangs_up(self) -> ServeEnd {
        drop(self.link);
        self.phone.join().unwrap()
    }
}

const TOP: Folder = Folder {
    storage: 1,
    folder: None,
};

fn name(name: &str) -> Name {
    Name::new(name).unwrap()
}

fn part(length: usize) -> Part {
    Part::new(length.try_into().unwrap()).unwrap()
}

fn failed(problem: Problem) -> Answer {
    Answer::Failed { problem }
}

fn begin(file: &str, size: u64) -> Request {
    Request::Send {
        folder: TOP,
        name: name(file),
        size,
        modified: Date::new(1_700_000_000, 60),
    }
}

fn read(file: Object, from: u64, length: usize) -> Request {
    Request::Read {
        file,
        from,
        length: part(length),
    }
}

fn digest(file: Object, from: u64, to: u64) -> Request {
    Request::Digest { file, from, to }
}

fn thumbnail(file: Object, edge: u16) -> Request {
    Request::Thumbnail {
        file,
        edge: NonZeroU16::new(edge).unwrap(),
    }
}

fn inside(folder: Object) -> Folder {
    Folder {
        storage: folder.storage,
        folder: Some(folder.object),
    }
}

#[test]
fn a_mac_looks_around_and_reads() {
    let phone = Phone::new();
    let video: Vec<u8> = (0..700_000_u32).map(|n| n.to_le_bytes()[1]).collect();
    phone.write("DCIM/a.mp4", &video);
    phone.write("DCIM/empty", "");
    let mut mac = phone.connects();
    let Answer::Phone {
        manufacturer,
        model,
    } = mac.ask(&Request::Describe)
    else {
        panic!("no description");
    };
    assert_eq!(
        (manufacturer.as_str(), model.as_str()),
        ("Google", "Pixel 9")
    );
    let Answer::Storages { access, storages } = mac.ask(&Request::Storages) else {
        panic!("no storages");
    };
    assert_eq!((access, storages.len()), (Access::AllFiles, 1));
    assert_eq!((storages[0].id, storages[0].abilities.send), (1, true));
    assert!(storages[0].free <= storages[0].capacity);

    let (dcim, _) = mac.find(TOP, "DCIM");
    assert_eq!(mac.names(inside(dcim)), ["a.mp4", "empty"]);
    let (file, revision) = mac.find(inside(dcim), "a.mp4");
    let mut all = Vec::new();
    while all.len() < video.len() {
        let request = read(file, all.len() as u64, 300_000);
        mac.send(&request);
        for answer in mac.hear_all(&request) {
            match answer {
                Answer::Reading {
                    size,
                    revision: now,
                    ..
                } => assert_eq!((size, now), (700_000, revision)),
                Answer::Data { bytes } => all.extend(bytes.into_vec()),
                other => assert_eq!(other, Answer::Done),
            }
        }
    }
    assert!(all == video);
    // Beyond the end there is nothing, and that is no problem.
    assert_eq!(mac.ask(&read(file, 700_000, 5)), Answer::Done);
    assert_eq!(mac.ask(&read(file, u64::MAX, 5)), Answer::Done);
    let (empty, _) = mac.find(inside(dcim), "empty");
    assert_eq!(mac.ask(&read(empty, 0, 5)), Answer::Done);

    let child = |folder| Request::Child {
        folder,
        object: file.object,
    };
    let Answer::Child { item: Some(item) } = mac.ask(&child(inside(dcim))) else {
        panic!("it is there");
    };
    assert_eq!(item.name.as_str(), "a.mp4");
    assert_eq!(mac.ask(&child(TOP)), Answer::Child { item: None });
    // The wrong kind, and numbers that nobody has given out.
    assert_eq!(mac.ask(&read(dcim, 0, 5)), failed(Problem::WrongKind));
    let folder = inside(file);
    assert_eq!(
        mac.ask(&Request::List { folder }),
        failed(Problem::WrongKind)
    );
    let unknown = Object {
        storage: 1,
        object: 999,
    };
    assert_eq!(mac.ask(&read(unknown, 0, 5)), failed(Problem::Changed));
    let folder = Folder {
        storage: 9,
        folder: None,
    };
    assert_eq!(
        mac.ask(&Request::List { folder }),
        failed(Problem::StorageGone)
    );
    // An ID belongs to one storage.
    let elsewhere = Object { storage: 9, ..file };
    assert_eq!(mac.ask(&read(elsewhere, 0, 5)), failed(Problem::Changed));
    assert_eq!(mac.ask(&Request::Ping), Answer::Done);
    mac.link.sender.send(&goodbye(Farewell::Ended)).unwrap();
    assert_eq!(mac.phone.join().unwrap(), ServeEnd::ByMac(Farewell::Ended));
}

/// Otherwise the Mac could put a part of the old file and one of the new file together.
#[test]
fn a_file_that_changes_while_it_is_read_is_noticed() {
    let phone = Phone::new();
    phone.write("a", vec![1; 4 << 20]);
    let mut mac = phone.connects();
    let (file, _) = mac.find(TOP, "a");
    // The connection can't hold all of it, so the phone is still reading.
    let request = read(file, 0, 4 << 20);
    mac.send(&request);
    assert!(matches!(mac.hear(), Ok(Answer::Reading { .. })));
    thread::sleep(Duration::from_millis(30));
    phone.write("a", vec![2; 4 << 20]);
    let end = loop {
        match mac.hear().unwrap() {
            Answer::Data { .. } => {}
            end => break end,
        }
    };
    assert_eq!(end, failed(Problem::Changed));
}

fn goodbye(reason: Farewell) -> Vec<u8> {
    Request::Goodbye { reason }.encode().unwrap()
}

#[test]
fn a_mac_changes_files() {
    let phone = Phone::new();
    for file in ["a", "b", "c", "Trip/x", "Trip/sub/y"] {
        phone.write(file, file);
    }
    let mut mac = phone.connects();
    let folder = |name_: &str| Request::CreateFolder {
        folder: TOP,
        name: name(name_),
    };
    assert_eq!(mac.ask(&folder("New")), Answer::Done);
    assert!(phone.path("New").is_dir());
    assert_eq!(mac.ask(&folder("New")), failed(Problem::Taken));
    assert_eq!(mac.ask(&folder(&"n".repeat(300))), failed(Problem::BadName));

    let (a, revision) = mac.find(TOP, "a");
    let rename = |item, name_: &str, revision| Request::Rename {
        item,
        name: name(name_),
        revision,
    };
    assert_eq!(mac.ask(&rename(a, "b", None)), failed(Problem::Taken));
    let wrong = Some(revision ^ 1);
    assert_eq!(mac.ask(&rename(a, "d", wrong)), failed(Problem::Changed));
    let Answer::Renamed {
        revision: Some(new),
    } = mac.ask(&rename(a, "d", Some(revision)))
    else {
        panic!("not renamed");
    };
    // The answer has the revision that a list would show, and the number stays the same.
    assert_eq!(mac.find(TOP, "d"), (a, new));
    let (trip, _) = mac.find(TOP, "Trip");
    let move_to = |item, to, revision| Request::Move { item, to, revision };
    let moved = mac.ask(&move_to(a, Some(trip.object), Some(new)));
    assert!(matches!(moved, Answer::Renamed { revision: Some(_) }));
    assert_eq!(fs::read(phone.path("Trip/d")).unwrap(), b"a");
    // Folders have no revision. They can't be renamed as if they were a file.
    assert_eq!(
        mac.ask(&rename(trip, "T", Some(0))),
        failed(Problem::Changed)
    );
    let into_itself = mac.ask(&move_to(trip, Some(trip.object), None));
    assert_eq!(into_itself, failed(Problem::Unsupported));
    let renamed = mac.ask(&rename(trip, "Journey", None));
    assert_eq!(renamed, Answer::Renamed { revision: None });
    assert_eq!(mac.names(inside(trip)), ["d", "sub", "x"]);

    let delete = |item, revision| Request::Delete {
        item,
        revision,
        goes_on: false,
    };
    let (b, revision) = mac.find(TOP, "b");
    assert_eq!(mac.ask(&delete(b, wrong)), failed(Problem::Changed));
    assert_eq!(mac.ask(&delete(b, Some(revision))), Answer::Done);
    assert!(!phone.path("b").exists());
    assert_eq!(mac.ask(&delete(b, None)), failed(Problem::Changed));
    // With a revision, a folder is never deleted.
    assert_eq!(mac.ask(&delete(trip, Some(0))), failed(Problem::Changed));
    let empty = |item| Request::DeleteEmpty { item };
    assert_eq!(mac.ask(&empty(trip)), failed(Problem::NotEmpty));
    let (c, _) = mac.find(TOP, "c");
    assert_eq!(mac.ask(&empty(c)), failed(Problem::WrongKind));
    let (new, _) = mac.find(TOP, "New");
    assert_eq!(mac.ask(&empty(new)), Answer::Done);
    assert_eq!(mac.ask(&delete(trip, None)), Answer::Done);
    assert_eq!(mac.names(TOP), ["c"]);
}

#[test]
fn a_mac_sends_files() {
    let phone = Phone::new();
    phone.write("taken", "old");
    let mut mac = phone.connects();
    let file: Vec<u8> = (0..600_000_u32).map(|n| n.to_le_bytes()[0]).collect();
    assert_eq!(mac.ask(&begin("new", 600_000)), Answer::Done);
    assert_eq!(mac.write(&file[..400_000]), Answer::Done);
    // Others get their turn between two parts.
    assert_eq!(mac.names(TOP), ["new", "taken"]);
    assert_eq!(mac.write(&file[400_000..]), Answer::Done);
    let Answer::Created { object } = mac.ask(&Request::Finish) else {
        panic!("not created");
    };
    assert_eq!(mac.find(TOP, "new").0.object, object);
    assert!(fs::read(phone.path("new")).unwrap() == file);
    let modified = fs::metadata(phone.path("new")).unwrap().modified().unwrap();
    let modified = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(modified.as_secs(), 1_700_000_000);

    // Nothing is replaced, and nothing in between.
    let taken = Answer::NotSent {
        problem: Problem::Taken,
        left: None,
    };
    assert_eq!(mac.ask(&begin("taken", 1)), taken);
    assert_eq!(fs::read(phone.path("taken")).unwrap(), b"old");
    assert_eq!(mac.ask(&begin("empty", 0)), Answer::Done);
    assert!(matches!(mac.ask(&Request::Finish), Answer::Created { .. }));

    assert_eq!(mac.ask(&begin("gone", 9)), Answer::Done);
    let cancelled = mac.ask(&Request::Cancel { keep: false });
    assert_eq!(cancelled, Answer::Canceled { left: None });
    assert_eq!(mac.names(TOP), ["empty", "new", "taken"]);
}

#[test]
fn an_interrupted_file_is_continued_by_the_same_mac_only() {
    let mut phone = Phone::new();
    phone.write("mine", "mine");
    let owner = key();
    let mut mac = phone.connects_to(owner.clone());
    assert_eq!(mac.ask(&begin("movie", 10)), Answer::Done);
    assert_eq!(mac.write(b"01234"), Answer::Done);
    let resume = |(file, revision), from| Request::Resume {
        file,
        revision,
        from,
        size: 10,
        modified: None,
    };
    let refused = |problem, file: Object| Answer::NotSent {
        problem,
        left: Some(file.object),
    };

    // Another connection of the same Mac can't get in between.
    let mut second = phone.connects_to(owner.clone());
    let movie = second.find(TOP, "movie");
    assert_eq!(
        second.ask(&resume(movie, 5)),
        refused(Problem::Busy, movie.0)
    );
    // The connection is lost, and the app is started again.
    assert!(matches!(mac.hangs_up(), ServeEnd::Lost(_)));
    second.hangs_up();
    assert_eq!(fs::read(phone.path("movie")).unwrap(), b"01234");
    phone.restart();

    let mut other = phone.connects();
    let movie = other.find(TOP, "movie");
    assert_eq!(
        other.ask(&resume(movie, 5)),
        refused(Problem::Denied, movie.0)
    );
    other.hangs_up();

    let mut mac = phone.connects_to(owner.clone());
    let movie = mac.find(TOP, "movie");
    // Only what this Mac has begun, only as it was compared, and never more than there is.
    let mine = mac.find(TOP, "mine");
    assert_eq!(mac.ask(&resume(mine, 0)), refused(Problem::Denied, mine.0));
    let wrong = (movie.0, movie.1 ^ 1);
    assert_eq!(
        mac.ask(&resume(wrong, 5)),
        refused(Problem::Changed, movie.0)
    );
    assert_eq!(
        mac.ask(&resume(movie, 6)),
        refused(Problem::Changed, movie.0)
    );
    assert_eq!(fs::read(phone.path("mine")).unwrap(), b"mine");
    // The end of what has arrived can be wrong, and is sent again.
    assert_eq!(mac.ask(&resume(movie, 3)), Answer::Done);
    assert_eq!(mac.write(b"3456789"), Answer::Done);
    assert!(matches!(mac.ask(&Request::Finish), Answer::Created { .. }));
    assert_eq!(fs::read(phone.path("movie")).unwrap(), b"0123456789");
    // It is complete, so nobody can cut it off any more.
    let movie = mac.find(TOP, "movie");
    assert_eq!(
        mac.ask(&resume(movie, 3)),
        refused(Problem::Denied, movie.0)
    );

    // "Keep" says which one it is.
    assert_eq!(mac.ask(&begin("later", 10)), Answer::Done);
    let kept = mac.ask(&Request::Cancel { keep: true });
    let later = mac.find(TOP, "later");
    let left = Some(later.0.object);
    assert_eq!(kept, Answer::Canceled { left });
    assert_eq!(mac.ask(&resume(later, 0)), Answer::Done);
}

/// A name that is taken must not make somebody else's file one that can be continued, and must
/// not forget one that can.
#[test]
fn a_name_that_is_taken_changes_nothing_about_continuing() {
    let phone = Phone::new();
    phone.write("theirs", "theirs");
    let mut mac = phone.connects();
    assert!(matches!(
        mac.ask(&begin("theirs", 9)),
        Answer::NotSent { .. }
    ));
    let (file, revision) = mac.find(TOP, "theirs");
    let resume = |file, revision| Request::Resume {
        file,
        revision,
        from: 0,
        size: 9,
        modified: None,
    };
    assert!(matches!(
        mac.ask(&resume(file, revision)),
        Answer::NotSent {
            problem: Problem::Denied,
            ..
        }
    ));
    assert_eq!(fs::read(phone.path("theirs")).unwrap(), b"theirs");
    assert_eq!(mac.ask(&begin("own", 9)), Answer::Done);
    mac.ask(&Request::Cancel { keep: true });
    assert!(matches!(mac.ask(&begin("own", 9)), Answer::NotSent { .. }));
    let (file, revision) = mac.find(TOP, "own");
    assert_eq!(mac.ask(&resume(file, revision)), Answer::Done);
}

/// Every request, with everything less than all files. The list has no `_`, so a new request
/// can't be forgotten.
#[test]
fn with_less_access_nothing_else_is_shown_or_changed() {
    for access in [Access::Photos, Access::ChosenPhotos, Access::Nothing] {
        let phone = Phone::new();
        phone.write("DCIM/a.jpg", "photo");
        phone.write("DCIM/secret.pdf", "secret");
        phone.write("DCIM/half", "");
        let mut mac = phone.connects();
        let (dcim, _) = mac.find(TOP, "DCIM");
        let dcim = inside(dcim);
        let (photo, revision) = mac.find(dcim, "a.jpg");
        let (secret, of_secret) = mac.find(dcim, "secret.pdf");
        assert_eq!(mac.ask(&begin("own", 5)), Answer::Done);
        mac.ask(&Request::Cancel { keep: true });
        let (own, of_own) = mac.find(TOP, "own");
        assert_eq!(mac.ask(&begin("running.jpg", 5)), Answer::Done);
        phone.allow(access);
        let before = snapshot(&phone);
        let is_nothing = access == Access::Nothing;
        let hidden = failed(Problem::NotShared);

        let not_sent = |answer: &Answer| {
            let problem = Problem::NotShared;
            matches!(answer, Answer::NotSent { problem: why, .. } if *why == problem)
        };
        // The file that was on its way stays, so that it can continue later.
        let answer = mac.write(b"12345");
        assert!(matches!(answer, Answer::NotSent { left: Some(_), .. }));
        assert!(not_sent(&answer));

        for (item, revision) in [(photo, revision), (secret, of_secret)] {
            for request in changes(item, revision) {
                assert!(must_be_refused(&request));
                assert_eq!(mac.ask(&request), hidden, "{request:?}");
            }
        }
        assert!(not_sent(&mac.ask(&begin("new.jpg", 0))));
        let resume = Request::Resume {
            file: own,
            revision: of_own,
            from: 0,
            size: 5,
            modified: None,
        };
        // Not even whether it is still there.
        let problem = Problem::NotShared;
        let nothing = Answer::NotSent {
            problem,
            left: None,
        };
        assert_eq!(mac.ask(&resume), nothing);
        let unknown = Object {
            storage: 1,
            object: 999,
        };
        assert_eq!(mac.ask(&read(unknown, 0, 5)), hidden);

        assert_eq!(mac.ask(&read(secret, 0, 5)), hidden);
        assert_eq!(mac.ask(&digest(secret, 0, 5)), hidden);
        assert_eq!(mac.ask(&digest(unknown, 0, 5)), hidden);
        assert_eq!(mac.ask(&thumbnail(secret, 9)), hidden);
        let child = |object: Object| Request::Child {
            folder: dcim,
            object: object.object,
        };
        assert_eq!(mac.ask(&child(secret)), hidden);
        assert_eq!(mac.ask(&child(unknown)), hidden);
        if is_nothing {
            assert_eq!(mac.ask(&read(photo, 0, 5)), hidden);
            assert_eq!(mac.ask(&digest(photo, 0, 5)), hidden);
            assert_eq!(mac.ask(&thumbnail(photo, 9)), hidden);
            assert_eq!(mac.ask(&child(photo)), hidden);
            assert_eq!(mac.ask(&Request::List { folder: TOP }), hidden);
        } else {
            assert_eq!(mac.ask(&read(photo, 0, 5)), Answer::Done);
            assert!(matches!(
                mac.ask(&thumbnail(photo, 9)),
                Answer::Picture { .. }
            ));
            assert!(matches!(mac.ask(&child(photo)), Answer::Child { .. }));
            let (items, page) = mac.list(dcim);
            assert_eq!(items.len(), 1);
            let has_said =
                |page: &Answer| matches!(page, Answer::Items { has_hidden, .. } if *has_hidden);
            assert!(has_said(&page));
            // Folders are needed to find the way.
            assert_eq!(mac.names(TOP), ["DCIM", "running.jpg"]);
        }
        let Answer::Storages {
            access: said,
            storages,
        } = mac.ask(&Request::Storages)
        else {
            panic!("no storages");
        };
        assert_eq!((said, storages.is_empty()), (access, is_nothing));
        for storage in storages {
            let can = storage.abilities;
            assert!(!(can.send || can.create_folder || can.rename));
            assert!(!(can.move_items || can.delete));
        }
        // The Mac was told, and nothing has changed.
        mac.hear_of_changes(1);
        assert_eq!(snapshot(&phone), before);

        phone.allow(Access::AllFiles);
        assert_eq!(mac.ask(&read(secret, 0, 5)), Answer::Done);
        assert_eq!(mac.ask(&resume), Answer::Done);
        mac.hear_of_changes(2);
    }
}

/// Everything that changes an item or adds a folder, in one message.
fn changes(item: Object, revision: u64) -> [Request; 6] {
    [
        Request::CreateFolder {
            folder: TOP,
            name: name("new"),
        },
        Request::Rename {
            item,
            name: name("other.jpg"),
            revision: Some(revision),
        },
        Request::Move {
            item,
            to: None,
            revision: None,
        },
        Request::Delete {
            item,
            revision: Some(revision),
            goes_on: false,
        },
        Request::Delete {
            item,
            revision: None,
            goes_on: false,
        },
        Request::DeleteEmpty { item },
    ]
}

fn snapshot(phone: &Phone) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut all = Vec::new();
    let mut folders = vec![phone.path("")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path.clone());
            }
            all.push((path.clone(), fs::read(path).ok()));
        }
    }
    all.sort();
    all
}

/// Whether a request changes something.
fn must_be_refused(request: &Request) -> bool {
    match request {
        Request::CreateFolder { .. }
        | Request::Rename { .. }
        | Request::Move { .. }
        | Request::Delete { .. }
        | Request::DeleteEmpty { .. }
        | Request::Send { .. }
        | Request::Resume { .. }
        | Request::Write { .. }
        | Request::Data { .. }
        | Request::Finish
        | Request::Cancel { .. } => true,
        Request::Describe
        | Request::Storages
        | Request::List { .. }
        | Request::More { .. }
        | Request::CloseList { .. }
        | Request::Child { .. }
        | Request::Read { .. }
        | Request::Digest { .. }
        | Request::Thumbnail { .. }
        | Request::Ping
        | Request::Progress { .. }
        | Request::Goodbye { .. } => false,
    }
}

#[test]
fn a_checksum_is_about_exactly_these_bytes() {
    let phone = Phone::new();
    phone.write("x", vec![7; 3_000_000]);
    let mut mac = phone.connects();
    let (file, revision) = mac.find(TOP, "x");
    let sum = |length: usize| {
        let sum = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &vec![7; length]);
        sum.as_ref().try_into().unwrap()
    };
    for (from, to, end) in [
        (0, 1, 1),
        (5, 2_000_000, 2_000_000),
        (0, u64::MAX, 3_000_000),
    ] {
        let expected = Answer::Digest {
            revision,
            to: end,
            sha256: sum(usize::try_from(end - from).unwrap()),
        };
        assert_eq!(mac.ask(&digest(file, from, to)), expected);
    }
    let changed = failed(Problem::Changed);
    assert_eq!(mac.ask(&digest(file, 3_000_000, 3_000_001)), changed);
    // A slow phone stops early, but never without a byte.
    let slow = Times {
        page: Duration::from_millis(5),
        ..QUICK
    };
    let phone = Phone::with_times(slow);
    let size = 1 << 32;
    let file = fs::File::create(phone.path("x")).unwrap();
    file.set_len(size).unwrap();
    let mut mac = phone.connects();
    let (file, _) = mac.find(TOP, "x");
    let answer = mac.ask(&digest(file, 0, size));
    assert!(matches!(answer, Answer::Digest { to, .. } if 0 < to && to < size));
}

/// The two Macs could otherwise mix their files, or cut off one of the person.
#[test]
fn only_the_very_file_that_was_begun_is_continued() {
    let half = |phone: &Phone, mac: &mut Mac| {
        assert_eq!(mac.ask(&begin("x", 9)), Answer::Done);
        assert_eq!(mac.write(b"half"), Answer::Done);
        mac.ask(&Request::Cancel { keep: true });
        assert_eq!(fs::read(phone.path("x")).unwrap(), b"half");
    };
    let resume = |(file, revision)| Request::Resume {
        file,
        revision,
        from: 0,
        size: 9,
        modified: None,
    };
    let ways: [fn(&Phone, &mut Mac); 3] = [
        |phone, _| fs::remove_file(phone.path("x")).unwrap(),
        |_, mac| {
            let (item, _) = mac.find(TOP, "x");
            let revision = None;
            mac.ask(&Request::Delete {
                item,
                revision,
                goes_on: false,
            });
        },
        |_, mac| {
            let (item, _) = mac.find(TOP, "x");
            let (name, revision) = (name("y"), None);
            mac.ask(&Request::Rename {
                item,
                name,
                revision,
            });
        },
    ];
    for away in ways {
        let mut phone = Phone::new();
        let owner = key();
        let mut mac = phone.connects_to(owner.clone());
        half(&phone, &mut mac);
        away(&phone, &mut mac);
        mac.hangs_up();
        phone.write("x", "of the person");
        phone.restart();
        let mut mac = phone.connects_to(owner);
        let x = mac.find(TOP, "x");
        assert_eq!(
            mac.ask(&resume(x)),
            Answer::NotSent {
                problem: Problem::Denied,
                left: Some(x.0.object)
            }
        );
        assert_eq!(fs::read(phone.path("x")).unwrap(), b"of the person");
    }

    // Another Mac has the place now.
    let phone = Phone::new();
    let (mut first, mut second) = (phone.connects(), phone.connects());
    half(&phone, &mut first);
    fs::remove_file(phone.path("x")).unwrap();
    assert_eq!(second.ask(&begin("x", 9)), Answer::Done);
    let x = first.find(TOP, "x");
    let answer = first.ask(&resume(x));
    let problem = Problem::Busy;
    assert!(matches!(answer, Answer::NotSent { problem: why, .. } if why == problem));
    assert_eq!(second.write(b"123456789"), Answer::Done);
    let created = second.ask(&Request::Finish);
    assert!(matches!(created, Answer::Created { .. }));
    assert_eq!(fs::read(phone.path("x")).unwrap(), b"123456789");
}

/// Somebody on the phone can do anything with a file while it is still arriving.
#[test]
fn a_file_that_takes_the_place_of_the_new_one_is_left_alone() {
    for request in [
        Request::Finish,
        Request::Cancel { keep: true },
        Request::Cancel { keep: false },
    ] {
        for is_replaced in [true, false] {
            let phone = Phone::new();
            let mut mac = phone.connects();
            assert_eq!(mac.ask(&begin("x", 2)), Answer::Done);
            assert_eq!(mac.write(b"12"), Answer::Done);
            fs::rename(phone.path("x"), phone.path("moved")).unwrap();
            if is_replaced {
                phone.write("x", "of the person");
            }
            // Otherwise, a move would now delete the original on the Mac.
            let expected = match request {
                Request::Finish => Answer::NotSent {
                    problem: Problem::Changed,
                    left: None,
                },
                _ => Answer::Canceled { left: None },
            };
            assert_eq!(mac.ask(&request), expected);
            assert_eq!(fs::read(phone.path("moved")).unwrap(), b"12");
            if is_replaced {
                assert_eq!(fs::read(phone.path("x")).unwrap(), b"of the person");
            }
            // Nobody remembers it.
            let begun = fs::read(phone.folder.path().join("begun.json")).unwrap();
            assert_eq!(begun, b"[]");
        }
    }
}

/// The whole folder can be replaced too.
#[test]
fn a_file_in_a_folder_that_was_replaced_is_left_alone() {
    for request in [
        Request::Finish,
        Request::Cancel { keep: true },
        Request::Cancel { keep: false },
    ] {
        let phone = Phone::new();
        phone.write("Trip/a", "a");
        let mut mac = phone.connects();
        let (trip, _) = mac.find(TOP, "Trip");
        let send = Request::Send {
            folder: inside(trip),
            name: name("x"),
            size: 2,
            modified: None,
        };
        assert_eq!(mac.ask(&send), Answer::Done);
        assert_eq!(mac.write(b"12"), Answer::Done);
        fs::rename(phone.path("Trip"), phone.path("Old")).unwrap();
        phone.write("Trip/x", "of the person");
        let expected = match request {
            Request::Finish => Answer::NotSent {
                problem: Problem::Changed,
                left: None,
            },
            _ => Answer::Canceled { left: None },
        };
        assert_eq!(mac.ask(&request), expected);
        assert_eq!(fs::read(phone.path("Trip/x")).unwrap(), b"of the person");
        // What was sent is deleted only if the Mac wanted that.
        let is_wanted = request != Request::Cancel { keep: false };
        assert_eq!(phone.path("Old/x").exists(), is_wanted);
        let begun = fs::read(phone.folder.path().join("begun.json")).unwrap();
        assert_eq!(begun, b"[]");
    }
}

/// If the app is killed, it can't write down anything any more.
#[test]
fn what_a_killed_app_had_received_is_continued() {
    // Between two parts, in the middle of one, and right before the end.
    for arrived in [4, 6, 9] {
        let mut phone = Phone::new();
        let owner = key();
        let mut mac = phone.connects_to(owner.clone());
        assert_eq!(mac.ask(&begin("x", 9)), Answer::Done);
        assert_eq!(mac.write(b"1234"), Answer::Done);
        if arrived > 4 {
            mac.send(&Request::Write { length: part(5) });
            let bytes = Piece::new(b"56789"[..arrived - 4].to_vec()).unwrap();
            mac.send(&Request::Data { bytes });
            let start = Instant::now();
            while fs::read(phone.path("x")).unwrap().len() < arrived {
                assert!(start.elapsed() < TIME);
                thread::yield_now();
            }
        }
        let begun = phone.folder.path().join("begun.json");
        let at_that_moment = fs::read(&begun).unwrap();
        mac.hangs_up();
        fs::write(begun, at_that_moment).unwrap();
        phone.restart();
        let mut mac = phone.connects_to(owner);
        let (file, revision) = mac.find(TOP, "x");
        let resume = Request::Resume {
            file,
            revision,
            from: 4,
            size: 9,
            modified: None,
        };
        assert_eq!(mac.ask(&resume), Answer::Done);
        assert_eq!(mac.write(b"56789"), Answer::Done);
        mac.ask(&Request::Finish);
        assert_eq!(fs::read(phone.path("x")).unwrap(), b"123456789");
    }
}

/// The card has a bad contact.
#[test]
fn a_file_on_a_card_that_comes_back_is_continued() {
    let phone = Phone::new();
    let owner = key();
    let mut mac = phone.connects_to(owner.clone());
    assert_eq!(mac.ask(&begin("x", 9)), Answer::Done);
    assert_eq!(mac.write(b"1234"), Answer::Done);
    let card = phone.app.storages.lock().unwrap().clone();
    phone.app.storages.lock().unwrap().clear();
    phone.server.changed();
    mac.hangs_up();
    *phone.app.storages.lock().unwrap() = card;
    phone.server.changed();
    let mut mac = phone.connects_to(owner);
    let (file, revision) = mac.find(TOP, "x");
    let resume = Request::Resume {
        file,
        revision,
        from: 4,
        size: 9,
        modified: None,
    };
    assert_eq!(mac.ask(&resume), Answer::Done);
}

/// Also while the Mac is sending, and so doesn't read anything for a while.
#[test]
fn the_reason_for_the_end_arrives() {
    for _ in 0..30 {
        let phone = Phone::new();
        let mut mac = phone.connects();
        let length = MAX_PART as usize;
        assert_eq!(mac.ask(&begin("x", length as u64)), Answer::Done);
        let sender = mac.link.sender.clone();
        let sending = thread::spawn(move || {
            let send = |request: Request| sender.send(&request.encode().unwrap());
            let _ = send(Request::Write {
                length: part(length),
            });
            for _ in 0..length / Piece::MAX {
                let bytes = Piece::new(vec![1; Piece::MAX]).unwrap();
                let _ = send(Request::Data { bytes });
            }
        });
        while !phone.path("x").exists() || fs::metadata(phone.path("x")).unwrap().len() == 0 {
            thread::yield_now();
        }
        let server = Arc::clone(&phone.server);
        let stopping = thread::spawn(move || server.stop(Farewell::Removed));
        let reason = Farewell::Removed;
        let mut answer = mac.hear();
        if answer == Ok(Answer::Done) {
            // The part was complete before.
            answer = mac.hear();
        }
        assert_eq!(answer, Ok(Answer::Goodbye { reason }));
        sending.join().unwrap();
        assert_eq!(mac.hangs_up(), ServeEnd::ByPhone);
        stopping.join().unwrap();
    }
}

#[test]
fn a_mac_can_be_removed_while_it_connects() {
    let phone = Phone::new();
    let owner = key();
    *phone.app.slow_storages.lock().unwrap() = Duration::from_millis(300);
    let mut mac = phone.connects_to(owner.clone());
    while !phone.server.is_connected() {
        thread::yield_now();
    }
    let request = Request::CreateFolder {
        folder: TOP,
        name: name("too late"),
    };
    mac.send(&request);
    let reason = Farewell::Removed;
    let server = Arc::clone(&phone.server);
    let fingerprint = owner.public_key().fingerprint();
    let removing = thread::spawn(move || server.stop_one(&fingerprint, reason));
    assert_eq!(mac.hear(), Ok(Answer::Goodbye { reason }));
    assert_eq!(mac.hangs_up(), ServeEnd::ByPhone);
    removing.join().unwrap();
    assert!(!phone.path("too late").exists());
}

#[test]
fn the_phone_says_that_it_is_there_only_while_the_mac_waits() {
    let phone = Phone::new();
    let mut mac = phone.connects();
    assert_eq!(mac.ask(&begin("x", 20)), Answer::Done);
    let length = part(20);
    mac.send(&Request::Write { length });
    // The bytes come slowly, but never with a pause as long as the time after which the phone
    // says something.
    for _ in 0..20 {
        thread::sleep(QUICK.working / 3);
        let bytes = Piece::new(vec![1]).unwrap();
        mac.send(&Request::Data { bytes });
    }
    assert_eq!(mac.hear(), Ok(Answer::Done));
    assert!(mac.working >= 4, "{}", mac.working);
    let before = mac.working;
    thread::sleep(QUICK.working * 5);
    assert_eq!(mac.ask(&Request::Ping), Answer::Done);
    // It would have been five times. A slow computer can take a moment for the last answer.
    assert!(mac.working <= before + 2, "{before} {}", mac.working);
}

#[test]
fn bytes_of_a_part_are_not_written_once_the_access_is_gone() {
    let phone = Phone::new();
    let mut mac = phone.connects();
    assert_eq!(mac.ask(&begin("x", 2)), Answer::Done);
    mac.send(&Request::Write { length: part(2) });
    let data = |byte| Request::Data {
        bytes: Piece::new(vec![byte]).unwrap(),
    };
    mac.send(&data(1));
    let start = Instant::now();
    while fs::read(phone.path("x")).unwrap() != [1] {
        assert!(start.elapsed() < TIME);
        thread::yield_now();
    }
    phone.allow(Access::Photos);
    mac.send(&data(2));
    let answer = mac.hear().unwrap();
    let problem = Problem::NotShared;
    assert!(matches!(answer, Answer::NotSent { problem: why, .. } if why == problem));
    assert_eq!(fs::read(phone.path("x")).unwrap(), [1]);
}

/// Asks for so much without reading it that the phone can't send any more.
fn stops_reading(mac: &Mac, file: Object) {
    for _ in 0..8 {
        mac.send(&read(file, 0, MAX_PART as usize));
    }
    thread::sleep(Duration::from_millis(200));
}

#[test]
fn a_mac_that_does_not_react_makes_nobody_wait_twice() {
    // How long it takes until the phone can't send any more depends on the system.
    for more in [0, 500, 2000, 5000] {
        let phone = Phone::new();
        phone.write("video.mp4", vec![1; MAX_PART as usize]);
        let mut macs = [phone.connects(), phone.connects(), phone.connects()];
        for mac in &mut macs {
            let (video, _) = mac.find(TOP, "video.mp4");
            stops_reading(mac, video);
        }
        thread::sleep(Duration::from_millis(more));
        let start = Instant::now();
        phone.server.stop(Farewell::Stopped);
        let time = start.elapsed();
        for mac in macs {
            assert_eq!(mac.phone.join().unwrap(), ServeEnd::ByPhone);
        }
        assert!(time < Duration::from_millis(3_900), "{time:?}");
        // Otherwise they were not stuck, and this shows nothing.
        if time > Duration::from_millis(1_500) {
            return;
        }
    }
    panic!("the phone could always send");
}

#[test]
fn a_part_ends_when_the_access_is_gone() {
    // Sometimes the access ends exactly between two parts, which shows nothing.
    for _ in 0..10 {
        let phone = Phone::new();
        phone.write("secret.pdf", vec![1; MAX_PART as usize]);
        let mut mac = phone.connects();
        let (secret, _) = mac.find(TOP, "secret.pdf");
        stops_reading(&mac, secret);
        phone.allow(Access::Photos);
        let request = read(secret, 0, MAX_PART as usize);
        let stopped = (0..8)
            .map(|_| mac.hear_all(&request))
            .find(|answers| answers.last() == Some(&failed(Problem::NotShared)))
            .expect("everything has arrived");
        // It was stopped in the middle of a part.
        if stopped.len() > 1 {
            return;
        }
    }
    panic!("a part never ended early");
}

#[test]
fn many_long_lists_are_not_kept_at_once() {
    let phone = Phone::with_times(Times {
        names: 2_500,
        ..QUICK
    });
    for number in 0..1_100 {
        fs::write(phone.path(&number.to_string()), "").unwrap();
    }
    let mut mac = phone.connects();
    let mut lists = Vec::new();
    for _ in 0..3 {
        let answer = mac.ask(&Request::List { folder: TOP });
        let Answer::Items {
            more: Some(list), ..
        } = answer
        else {
            panic!("no list");
        };
        lists.push(list);
    }
    let mut more = |list| mac.ask(&Request::More { list });
    assert_eq!(more(lists[0]), failed(Problem::Changed));
    for list in &lists[1..] {
        assert!(matches!(more(*list), Answer::Items { more: None, .. }));
    }
}

#[test]
fn after_stop_nothing_is_done_any_more() {
    let phone = Phone::new();
    let mut macs = [phone.connects(), phone.connects(), phone.connects()];
    for mac in &mut macs {
        assert_eq!(mac.ask(&Request::Ping), Answer::Done);
    }
    let start = Instant::now();
    thread::scope(|scope| {
        scope.spawn(|| phone.server.stop(Farewell::Stopped));
        let mac = &mut macs[0];
        let goodbye = mac.hear();
        assert!(matches!(goodbye, Ok(Answer::Goodbye { .. })));
        let request = Request::CreateFolder {
            folder: TOP,
            name: name("too late"),
        };
        // It may have hung up already.
        let _ = mac.link.sender.send(&request.encode().unwrap());
    });
    // The others didn't react at all. That takes no longer for two than for one.
    assert!(start.elapsed() < Duration::from_secs(4));
    for mac in macs {
        assert_eq!(mac.hangs_up(), ServeEnd::ByPhone);
    }
    assert!(!phone.path("too late").exists());
}

#[test]
fn items_that_wait_for_the_next_page_are_checked_again() {
    let phone = Phone::new();
    // So long that not all of them fit into one message.
    let long = "写".repeat(if cfg!(target_os = "macos") { 230 } else { 80 });
    for number in 0..1_000 {
        fs::write(phone.path(&format!("{long}{number}.pdf")), "").unwrap();
    }
    phone.write("a.jpg", "");
    let mut mac = phone.connects();
    let first = mac.ask(&Request::List { folder: TOP });
    let Answer::Items {
        items,
        more: Some(list),
        ..
    } = first
    else {
        panic!("{first:?}");
    };
    assert_ne!(items, []);
    phone.allow(Access::Photos);
    let mut request = Request::More { list };
    loop {
        let Answer::Items {
            items,
            more,
            has_hidden,
            ..
        } = mac.ask(&request)
        else {
            panic!("no page");
        };
        assert!(items.iter().all(|item| item.name.as_str() == "a.jpg"));
        assert!(has_hidden);
        match more {
            Some(list) => request = Request::More { list },
            None => break,
        }
    }
}

#[test]
fn a_page_is_sent_before_it_is_full_if_that_takes_too_long() {
    let phone = Phone::with_times(Times {
        page: Duration::from_micros(200),
        ..QUICK
    });
    for number in 0..2_000 {
        fs::write(phone.path(&number.to_string()), "").unwrap();
    }
    let mut mac = phone.connects();
    let Answer::Items { items, .. } = mac.ask(&Request::List { folder: TOP }) else {
        panic!("no page");
    };
    assert!(items.len() < 1_000, "{}", items.len());
    assert_eq!(mac.list(TOP).0.len(), 2_000);
}

#[cfg(not(target_os = "android"))]
#[test]
fn a_folder_that_cannot_be_deleted_completely_stays_complete() {
    use std::os::unix::fs::PermissionsExt;
    let phone = Phone::new();
    // The disk lists them in its own order, so that some are before the one that can't be read.
    for number in 0..20 {
        phone.write(&format!("Trip/{number}/a"), "a");
    }
    let set = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(phone.path("Trip/5"), mode).unwrap();
    };
    set(0o000);
    let mut mac = phone.connects();
    let (item, _) = mac.find(TOP, "Trip");
    let revision = None;
    let answer = mac.ask(&Request::Delete {
        item,
        revision,
        goes_on: false,
    });
    set(0o700);
    assert_eq!(answer, failed(Problem::Denied));
    assert!((0..20).all(|number| phone.path(&format!("Trip/{number}/a")).exists()));
}

fn delete_folder(item: Object, goes_on: bool) -> Request {
    Request::Delete {
        item,
        revision: None,
        goes_on,
    }
}

/// Nothing is gone yet.
const CHECKED: Answer = Answer::Deleting { is_any_gone: false };
const PARTLY: Answer = Answer::Deleting { is_any_gone: true };

/// Until the first item is gone.
fn begin_deleting(mac: &mut Mac, item: Object) {
    let mut goes_on = false;
    loop {
        match mac.ask(&delete_folder(item, goes_on)) {
            PARTLY => return,
            answer => assert_eq!(answer, CHECKED),
        }
        goes_on = true;
    }
}

#[test]
fn a_folder_is_deleted_a_part_at_a_time() {
    let phone = Phone::that_deletes_slowly();
    for name in ["Trip/1/a", "Trip/1/b", "Trip/2/c", "Trip/d", "keep"] {
        phone.write(name, "x");
    }
    let mut mac = phone.connects();
    let (item, _) = mac.find(TOP, "Trip");
    let delete = |goes_on| delete_folder(item, goes_on);
    let left = || {
        let folders = ["Trip", "Trip/1", "Trip/2"].map(|name| phone.path(name).exists());
        let files = ["1/a", "1/b", "2/c", "d"].map(|name| phone.path("Trip").join(name).exists());
        folders.into_iter().chain(files).filter(|is| *is).count()
    };
    let all = left();
    assert_eq!(mac.ask(&delete(false)), CHECKED);
    let mut parts = 0;
    loop {
        let before = left();
        let answer = mac.ask(&delete(true));
        // Others get their turn, and nothing goes on by itself.
        assert_eq!(mac.ask(&Request::Ping), Answer::Done);
        if answer == CHECKED {
            assert_eq!(left(), all, "the whole folder is checked first");
            continue;
        }
        // A folder goes together with the last item in it.
        assert!((1..=3).contains(&(before - left())), "{before} {}", left());
        if answer == Answer::Done {
            break;
        }
        assert_eq!(answer, PARTLY);
        parts += 1;
    }
    assert_eq!((left(), parts), (0, 3));
    assert!(phone.path("keep").exists());

    // The person can take back the access in between.
    phone.write("Trip/a", "x");
    phone.write("Trip/b", "x");
    let (item, _) = mac.find(TOP, "Trip");
    let delete = |goes_on| delete_folder(item, goes_on);
    assert_eq!(mac.ask(&delete(false)), CHECKED);
    phone.allow(Access::Photos);
    assert_eq!(mac.ask(&delete(true)), failed(Problem::NotShared));
    let left = || fs::read_dir(phone.path("Trip")).unwrap().count();
    assert_eq!(left(), 2, "nothing goes after the access");
    phone.allow(Access::AllFiles);
    begin_deleting(&mut mac, item);
    phone.allow(Access::Photos);
    assert_eq!(mac.ask(&delete(true)), failed(Problem::NotShared));
    phone.allow(Access::AllFiles);
    assert_eq!(left(), 1);
}

#[test]
fn another_folder_that_takes_the_name_meanwhile_stays() {
    let phone = Phone::that_deletes_slowly();
    phone.write("Trip/a", "x");
    phone.write("Trip/b", "x");
    phone.write("precious/1/c", "x");
    let mut mac = phone.connects();
    let (item, _) = mac.find(TOP, "Trip");
    begin_deleting(&mut mac, item);
    fs::rename(phone.path("Trip"), phone.path("old")).unwrap();
    fs::rename(phone.path("precious"), phone.path("Trip")).unwrap();
    // The second time, the phone doesn't know of it any more.
    for problem in [Problem::PartlyDeleted, Problem::Changed] {
        assert_eq!(mac.ask(&delete_folder(item, true)), failed(problem));
    }
    assert!(phone.path("Trip/1/c").exists());
    assert_eq!(fs::read_dir(phone.path("old")).unwrap().count(), 1);
}

#[test]
fn another_folder_that_takes_the_name_during_the_check_stays() {
    let phone = Phone::that_deletes_slowly();
    phone.write("Trip/1/a", "x");
    phone.write("precious/b", "x");
    let mut mac = phone.connects();
    let (item, _) = mac.find(TOP, "Trip");
    assert_eq!(mac.ask(&delete_folder(item, false)), CHECKED);
    fs::rename(phone.path("Trip"), phone.path("old")).unwrap();
    fs::rename(phone.path("precious"), phone.path("Trip")).unwrap();
    let answer = mac.ask(&delete_folder(item, true));
    assert_eq!(answer, failed(Problem::Changed), "nothing is gone");
    assert!(phone.path("Trip/b").exists() && phone.path("old/1/a").exists());
}

#[test]
fn what_goes_during_the_check_does_not_stop_it() {
    let phone = Phone::that_deletes_slowly();
    for number in 0..5 {
        phone.write(&format!("Trip/1/2/{number}/a"), "x");
    }
    let mut mac = phone.connects();
    let (item, _) = mac.find(TOP, "Trip");
    for goes_on in [false, true, true] {
        assert_eq!(mac.ask(&delete_folder(item, goes_on)), CHECKED);
    }
    // It is in there by now.
    fs::rename(phone.path("Trip/1/2"), phone.path("Trip/3")).unwrap();
    while mac.ask(&delete_folder(item, true)) != Answer::Done {}
    assert!(!phone.path("Trip").exists());
}

#[test]
fn nobody_goes_on_with_what_was_not_begun() {
    let phone = Phone::that_deletes_slowly();
    for name in ["Trip/a", "Trip/b", "Trip/c", "Other/d", "Other/e"] {
        phone.write(name, "x");
    }
    let mut mac = phone.connects();
    let (trip, _) = mac.find(TOP, "Trip");
    let (other, _) = mac.find(TOP, "Other");
    let left = |name| fs::read_dir(phone.path(name)).unwrap().count();
    let refused = failed(Problem::Changed);
    assert_eq!(mac.ask(&delete_folder(trip, true)), refused);
    // Only the last one, and only on the same connection.
    begin_deleting(&mut mac, trip);
    let answer = mac.ask(&delete_folder(other, true));
    assert_eq!(answer, failed(Problem::PartlyDeleted));
    assert_eq!(mac.ask(&delete_folder(trip, true)), refused);
    begin_deleting(&mut mac, trip);
    assert_eq!(phone.connects().ask(&delete_folder(trip, true)), refused);
    assert_eq!((left("Trip"), left("Other")), (1, 2));
}

/// Much later, anything can be in it.
#[cfg(not(target_os = "android"))]
#[test]
fn deleting_the_rest_later_checks_the_folder_again() {
    use std::os::unix::fs::PermissionsExt;
    let phone = Phone::that_deletes_slowly();
    phone.write("Trip/a", "x");
    phone.write("Trip/b", "x");
    let mut mac = phone.connects();
    let (item, _) = mac.find(TOP, "Trip");
    begin_deleting(&mut mac, item);
    phone.write("Trip/1/c", "x");
    let set = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(phone.path("Trip/1"), mode).unwrap();
    };
    set(0o000);
    let mut answer = mac.ask(&delete_folder(item, false));
    while answer == CHECKED {
        answer = mac.ask(&delete_folder(item, true));
    }
    set(0o700);
    assert_eq!(answer, failed(Problem::Denied));
    assert_eq!(fs::read_dir(phone.path("Trip")).unwrap().count(), 2);
}

#[test]
fn a_large_folder_is_deleted_completely() {
    let phone = Phone::with_times(Times {
        deleting: Duration::from_millis(1),
        ..QUICK
    });
    for number in 0..2_500 {
        phone.write(&format!("Trip/{number}"), "");
    }
    let mut mac = phone.connects();
    let (item, _) = mac.find(TOP, "Trip");
    let delete = |goes_on| delete_folder(item, goes_on);
    let mut parts = 0;
    while matches!(mac.ask(&delete(parts > 0)), CHECKED | PARTLY) {
        parts += 1;
    }
    assert!(parts > 1, "{parts}");
    assert!(!phone.path("Trip").exists());
}

/// A file with two names could be one of the person.
#[cfg(not(target_os = "android"))]
#[test]
fn a_file_with_a_second_name_is_not_continued() {
    let phone = Phone::new();
    let mut mac = phone.connects();
    assert_eq!(mac.ask(&begin("x", 9)), Answer::Done);
    // The link changes the revision too, so the phone has to note it after that.
    fs::hard_link(phone.path("x"), phone.path("y")).unwrap();
    mac.ask(&Request::Cancel { keep: true });
    let (file, revision) = mac.find(TOP, "x");
    let resume = Request::Resume {
        file,
        revision,
        from: 0,
        size: 9,
        modified: None,
    };
    let answer = mac.ask(&resume);
    let problem = Problem::Changed;
    assert!(matches!(answer, Answer::NotSent { problem: why, .. } if why == problem));
}

#[test]
fn a_new_connection_keeps_its_place_on_the_screen() {
    let phone = Phone::new();
    let owner = key();
    let old = phone.connects_to(owner.clone());
    let mut new = phone.connects_to(owner);
    assert_eq!(new.ask(&Request::Ping), Answer::Done);
    old.hangs_up();
    assert_eq!(*phone.app.shown.lock().unwrap(), []);
    new.hangs_up();
    assert_eq!(*phone.app.shown.lock().unwrap(), [None]);
}

#[test]
fn a_mistake_in_the_app_ends_only_one_connection() {
    let phone = Phone::new();
    let mut other = phone.connects();
    let mac = phone.connects();
    phone.app.is_broken.store(true, Ordering::Release);
    mac.send(&Request::Progress { progress: None });
    assert!(mac.phone.join().is_err());
    assert_eq!(other.ask(&Request::Ping), Answer::Done);
    phone.app.is_broken.store(false, Ordering::Release);
    other.hangs_up();
    assert!(!phone.server.is_connected());
}

#[test]
fn two_connections_that_end_together_leave_nothing_on_the_screen() {
    for _ in 0..40 {
        let phone = Phone::new();
        let owner = key();
        let macs = [phone.connects_to(owner.clone()), phone.connects_to(owner)];
        for mac in macs {
            mac.link.sender.close();
            drop(mac.link);
            // Both are still ending.
            drop(mac.phone);
        }
        let start = Instant::now();
        while phone.server.is_connected() || phone.app.shown.lock().unwrap().is_empty() {
            assert!(start.elapsed() < TIME);
            thread::yield_now();
        }
        assert_eq!(phone.app.shown.lock().unwrap().last(), Some(&None));
    }
}

#[test]
fn a_picture_that_takes_too_long_is_ready_later() {
    let phone = Phone::with_times(Times {
        picture: [Duration::from_millis(300); 2],
        ..QUICK
    });
    phone.write("a.jpg", "a");
    phone.write("b.jpg", "b");
    let mut mac = phone.connects();
    let (a, _) = mac.find(TOP, "a.jpg");
    let (b, _) = mac.find(TOP, "b.jpg");
    *phone.app.slow.lock().unwrap() = Duration::from_secs(2);
    let busy = failed(Problem::Busy);
    assert_eq!(mac.ask(&thumbnail(a, 9)), busy);
    // Nobody waits again for one that is known to be slow.
    let start = Instant::now();
    assert_eq!(mac.ask(&thumbnail(b, 9)), busy);
    assert_eq!(mac.ask(&thumbnail(a, 9)), busy);
    assert!(start.elapsed() < Duration::from_millis(500));
    *phone.app.slow.lock().unwrap() = Duration::ZERO;
    loop {
        let answer = mac.ask(&thumbnail(a, 9));
        if answer != busy {
            assert!(matches!(answer, Answer::Picture { .. }));
            break;
        }
        assert!(start.elapsed() < TIME);
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(phone.app.pictures.load(Ordering::SeqCst), 1);
}

#[test]
fn slow_pictures_do_not_pile_up() {
    let phone = Phone::new();
    phone.write("a.jpg", "photo");
    *phone.app.slow.lock().unwrap() = Duration::from_secs(10);
    for edge in 1..6 {
        let mut mac = phone.connects();
        let (a, _) = mac.find(TOP, "a.jpg");
        mac.send(&thumbnail(a, edge));
        thread::sleep(Duration::from_millis(50));
        mac.link.sender.close();
    }
    assert_eq!(phone.app.pictures.load(Ordering::SeqCst), 1);
}

#[test]
fn a_hidden_file_is_not_betrayed_by_its_folder() {
    let phone = Phone::new();
    phone.write("Trip/secret.pdf", "x");
    phone.write("Trip/a.jpg", "x");
    let mut mac = phone.connects();
    let (trip, _) = mac.find(TOP, "Trip");
    let secret = mac.find(inside(trip), "secret.pdf").0.object;
    let photo = mac.find(inside(trip), "a.jpg").0.object;
    phone.allow(Access::Photos);
    // In the right folder, in a wrong one, and a number that nobody has.
    for (folder, object) in [(inside(trip), secret), (TOP, secret), (TOP, 999)] {
        let child = Request::Child { folder, object };
        assert_eq!(mac.ask(&child), failed(Problem::NotShared));
    }
    for object in [photo, trip.object] {
        let (folder, is_there) = (TOP, object == trip.object);
        let answer = mac.ask(&Request::Child { folder, object });
        assert!(matches!(answer, Answer::Child { item } if item.is_some() == is_there));
    }
}

#[test]
fn finishing_and_deleting_need_access_too() {
    for request in [Request::Finish, Request::Cancel { keep: false }] {
        let phone = Phone::new();
        let mut mac = phone.connects();
        assert_eq!(mac.ask(&begin("a.jpg", 2)), Answer::Done);
        assert_eq!(mac.write(b"12"), Answer::Done);
        phone.allow(Access::Photos);
        assert!(matches!(
            mac.ask(&request),
            Answer::NotSent {
                problem: Problem::NotShared,
                left: Some(_)
            }
        ));
        assert_eq!(fs::read(phone.path("a.jpg")).unwrap(), b"12");
    }
}

#[test]
fn a_large_folder_comes_in_pages() {
    let phone = Phone::with_times(Times {
        page: Duration::ZERO,
        ..QUICK
    });
    for number in 0..5 {
        phone.write(&number.to_string(), "");
    }
    let mut mac = phone.connects();
    // Without any time, each page is empty, and the phone still answers.
    let Answer::Items {
        items,
        more: Some(list),
        ..
    } = mac.ask(&Request::List { folder: TOP })
    else {
        panic!("no page");
    };
    assert_eq!(items, []);
    assert!(matches!(
        mac.ask(&Request::More { list }),
        Answer::Items { more, .. } if more == Some(list)
    ));
    mac.send(&Request::CloseList { list });
    mac.send(&Request::CloseList { list });
    assert_eq!(mac.ask(&Request::More { list }), failed(Problem::Changed));

    // Only the lists that were used last stay open.
    let mut lists = Vec::new();
    for _ in 0..=MAX_LISTS {
        let answer = mac.ask(&Request::List { folder: TOP });
        let Answer::Items { more, .. } = answer else {
            panic!("no page");
        };
        lists.push(more.unwrap());
        let list = lists[0];
        if lists.len() < MAX_LISTS {
            assert!(matches!(
                mac.ask(&Request::More { list }),
                Answer::Items { .. }
            ));
        }
    }
    let gone = |mac: &mut Mac, list| mac.ask(&Request::More { list }) == failed(Problem::Changed);
    assert!(!gone(&mut mac, lists[0]));
    assert!(gone(&mut mac, lists[1]));
    assert!(!gone(&mut mac, lists[MAX_LISTS]));
}

#[test]
fn every_item_comes_once_and_changes_are_noticed() {
    let phone = Phone::new();
    for number in 0..2_500 {
        fs::write(phone.path(&number.to_string()), "").unwrap();
    }
    let mut mac = phone.connects();
    let (items, last) = mac.list(TOP);
    assert_eq!(items.len(), 2_500);
    let has_changed =
        |page: &Answer| matches!(page, Answer::Items { has_changed, .. } if *has_changed);
    assert!(!has_changed(&last));
    for change in [
        |phone: &Phone| fs::write(phone.path("new"), "").unwrap(),
        |phone: &Phone| fs::remove_file(phone.path("7")).unwrap(),
        |phone: &Phone| fs::rename(phone.path("8"), phone.path("eight")).unwrap(),
    ] {
        let mut answer = mac.ask(&Request::List { folder: TOP });
        change(&phone);
        while let Answer::Items {
            more: Some(list), ..
        } = answer
        {
            answer = mac.ask(&Request::More { list });
        }
        assert!(has_changed(&answer));
    }
}

#[test]
fn pictures_give_way_to_a_copy() {
    let phone = Phone::new();
    phone.write("a.jpg", "photo");
    phone.write("b.jpg", "photo");
    let mut mac = phone.connects();
    let (a, _) = mac.find(TOP, "a.jpg");
    let (b, _) = mac.find(TOP, "b.jpg");
    let Answer::Picture { bytes } = mac.ask(&thumbnail(a, 64)) else {
        panic!("no picture");
    };
    assert_eq!(bytes.as_slice(), [7; 64]);
    assert_eq!(mac.ask(&thumbnail(b, 64)), Answer::NoPicture);
    // One that ends in a panic is just none.
    assert_eq!(mac.ask(&thumbnail(a, 13)), Answer::NoPicture);
    // Too large for a message.
    assert_eq!(phone.app.pictures.load(Ordering::SeqCst), 3);

    // Long enough that a slow computer can't be the reason for anything.
    let slow = QUICK.working * 15;
    *phone.app.slow.lock().unwrap() = slow;
    // While nothing is copied, it can take its time, and the phone says that it is there.
    assert!(matches!(mac.ask(&thumbnail(a, 65)), Answer::Picture { .. }));
    assert!(mac.working >= 2);
    assert_eq!(mac.ask(&begin("new", 3)), Answer::Done);
    let start = Instant::now();
    assert_eq!(mac.ask(&thumbnail(a, 66)), failed(Problem::Busy));
    assert_eq!(mac.write(b"abc"), Answer::Done);
    assert!(start.elapsed() < slow * 3 / 4);
    // It is made meanwhile, and only once.
    thread::sleep(slow * 5 / 4);
    assert!(matches!(mac.ask(&thumbnail(a, 66)), Answer::Picture { .. }));
    assert_eq!(phone.app.pictures.load(Ordering::SeqCst), 5);
}

#[test]
fn a_card_comes_and_goes() {
    let phone = Phone::new();
    phone.write("a", "a");
    let card = tempfile::tempdir().unwrap();
    fs::write(card.path().join("on card"), "x").unwrap();
    let mut mac = phone.connects();
    let (a, _) = mac.find(TOP, "a");
    let set = |storages| {
        *phone.app.storages.lock().unwrap() = storages;
        phone.server.changed();
    };
    let internal = storage(1, &phone.path(""));
    set(vec![internal.clone(), storage(2, card.path())]);
    let there = Folder {
        storage: 2,
        folder: None,
    };
    let (file, _) = mac.find(there, "on card");
    assert_eq!(mac.ask(&read(file, 0, 9)), Answer::Done);
    set(vec![internal]);
    assert_eq!(mac.ask(&read(file, 0, 9)), failed(Problem::StorageGone));
    // What is known of the others stays.
    assert_eq!(mac.ask(&read(a, 0, 9)), Answer::Done);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(mac.ask(&Request::Ping), Answer::Done);
    assert!(mac.changes >= 1);
}

#[test]
fn a_card_that_comes_while_a_mac_connects_is_not_missed() {
    let phone = Phone::new();
    let card = tempfile::tempdir().unwrap();
    *phone.app.slow_storages.lock().unwrap() = Duration::from_millis(200);
    let mut mac = phone.connects();
    thread::sleep(Duration::from_millis(100));
    phone
        .app
        .storages
        .lock()
        .unwrap()
        .push(storage(2, card.path()));
    *phone.app.slow_storages.lock().unwrap() = Duration::ZERO;
    phone.server.changed();
    let Answer::Storages { storages, .. } = mac.ask(&Request::Storages) else {
        panic!("no storages");
    };
    assert_eq!(storages.len(), 2);
}

#[test]
fn only_the_person_starts_and_stops_it() {
    let phone = Phone::new();
    phone.server.stop(Farewell::Stopped);
    let mut mac = phone.connects();
    let farewell = |reason| Ok(Answer::Goodbye { reason });
    assert_eq!(mac.hear(), farewell(Farewell::Stopped));
    assert_eq!(mac.hangs_up(), ServeEnd::ByPhone);

    phone.server.start();
    let (one, other) = (key(), key());
    let mut first = phone.connects_to(one.clone());
    let mut second = phone.connects_to(other);
    assert_eq!(first.ask(&Request::Ping), Answer::Done);
    assert_eq!(second.ask(&Request::Ping), Answer::Done);
    assert!(phone.server.is_connected());
    let one = one.public_key().fingerprint();
    thread::scope(|scope| {
        scope.spawn(|| phone.server.stop_one(&one, Farewell::Removed));
        assert_eq!(first.hear(), farewell(Farewell::Removed));
        assert_eq!(first.hangs_up(), ServeEnd::ByPhone);
    });
    assert_eq!(second.ask(&Request::Ping), Answer::Done);
    // Also if the Mac doesn't react.
    let start = Instant::now();
    phone.server.stop(Farewell::Stopped);
    assert!(start.elapsed() < Duration::from_secs(4));
    assert_eq!(second.hear(), farewell(Farewell::Stopped));
    assert_eq!(second.phone.join().unwrap(), ServeEnd::ByPhone);
    assert!(!phone.server.is_connected());
}

#[test]
fn breaking_the_rules_ends_the_connection() {
    let phone = Phone::new();
    for message in [
        // Without a file, out of order, and no message at all.
        Request::Finish.encode().unwrap(),
        Request::Data {
            bytes: Piece::new(vec![1]).unwrap(),
        }
        .encode()
        .unwrap(),
        vec![0, 0, 0, 1, 0x99],
    ] {
        let mut mac = phone.connects();
        mac.link.sender.send(&message).unwrap();
        assert!(mac.hear().is_err());
        let end = mac.hangs_up();
        assert!(
            matches!(end, ServeEnd::Lost(LinkError::Format(_))),
            "{end:?}"
        );
    }
    // It asks without waiting for answers. They come one after the other.
    let mut mac = phone.connects();
    for _ in 0..3 {
        mac.send(&Request::Ping);
    }
    for _ in 0..3 {
        assert_eq!(mac.hear(), Ok(Answer::Done));
    }
}

#[test]
fn the_phone_shows_what_the_mac_does() {
    let phone = Phone::new();
    let mac = phone.connects();
    let progress = Progress {
        direction: Direction::ToMac,
        name: Some(name("a.jpg")),
        files_done: 1,
        files: 2,
        bytes_done: 3,
        bytes: 4,
        speed: Some(5),
        is_complete: false,
    };
    mac.send(&Request::Progress {
        progress: Some(progress.clone()),
    });
    mac.link.sender.end_with(&goodbye(Farewell::Stopped));
    assert_eq!(
        mac.phone.join().unwrap(),
        ServeEnd::ByMac(Farewell::Stopped)
    );
    // Nothing old stays on the screen.
    assert_eq!(*phone.app.shown.lock().unwrap(), [Some(progress), None]);
}

/// A link on the phone could lead anywhere.
#[test]
fn links_are_never_followed() {
    let phone = Phone::new();
    let secret = phone.folder.path().join("secret");
    fs::create_dir(&secret).unwrap();
    fs::write(secret.join("a.jpg"), "secret").unwrap();
    phone.write("DCIM/a.jpg", "photo");
    let mut mac = phone.connects();
    let (dcim, _) = mac.find(TOP, "DCIM");
    let (photo, revision) = mac.find(inside(dcim), "a.jpg");
    fs::remove_dir_all(phone.path("DCIM")).unwrap();
    std::os::unix::fs::symlink(&secret, phone.path("DCIM")).unwrap();
    assert_eq!(mac.names(TOP), Vec::<String>::new());
    for request in [
        read(photo, 0, 9),
        thumbnail(photo, 9),
        Request::List {
            folder: inside(dcim),
        },
        Request::CreateFolder {
            folder: inside(dcim),
            name: name("new"),
        },
        Request::Delete {
            item: photo,
            revision: Some(revision),
            goes_on: false,
        },
        Request::Delete {
            item: photo,
            revision: None,
            goes_on: false,
        },
    ] {
        let answer = mac.ask(&request);
        assert!(matches!(answer, Answer::Failed { .. }), "{request:?}");
    }
    assert_eq!(fs::read(secret.join("a.jpg")).unwrap(), b"secret");
}
