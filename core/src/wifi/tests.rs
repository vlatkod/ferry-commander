// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A Mac and a phone on one computer, with a real encrypted connection between them.

use std::fs;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ferry_link::{
    Devices, Door, Fingerprint, KeyError, KeyStore, Limits, Link, LinkError, Met, PrivateKey,
    SoftwareKey, connect,
};
use ferry_messages::{
    Access, Answer, Answers, Date, Direction, Farewell, Folder, Item, ItemKind, MAX_LISTS, Name,
    Object, Part, Piece, Problem, Progress, Request,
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

fn key() -> Arc<SoftwareKey> {
    SoftwareKey::load_or_make(&InMemory::default()).unwrap()
}

/// The app on the phone.
struct App {
    access: Mutex<Access>,
    storages: Mutex<Vec<LocalStorage>>,
    shown: Mutex<Vec<Option<Progress>>>,
    /// How long a picture takes.
    slow: Mutex<Duration>,
    pictures: AtomicUsize,
}

impl PhoneApp for App {
    fn access(&self) -> Access {
        *self.access.lock().unwrap()
    }

    fn storages(&self) -> Vec<LocalStorage> {
        self.storages.lock().unwrap().clone()
    }

    fn thumbnail(&self, file: &Path, edge: u16) -> Option<Vec<u8>> {
        self.pictures.fetch_add(1, Ordering::SeqCst);
        let slow = *self.slow.lock().unwrap();
        thread::sleep(slow);
        assert!(file.is_file());
        assert!(edge != 13, "Android can fail in any way");
        file.ends_with("a.jpg").then(|| vec![7; edge.into()])
    }

    fn show(&self, _: Fingerprint, progress: Option<&Progress>) {
        self.shown.lock().unwrap().push(progress.cloned());
    }
}

struct Phone {
    folder: TempDir,
    app: Arc<App>,
    server: Arc<PhoneServer>,
    key: Arc<SoftwareKey>,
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
    picture: [Duration::from_secs(5), Duration::from_millis(50)],
};

impl Phone {
    fn new() -> Self {
        Self::with_times(QUICK)
    }

    fn with_times(times: Times) -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("files")).unwrap();
        let app = Arc::new(App {
            access: Mutex::new(Access::AllFiles),
            storages: Mutex::new(vec![storage(1, &folder.path().join("files"))]),
            shown: Mutex::default(),
            slow: Mutex::default(),
            pictures: AtomicUsize::new(0),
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

    /// The app was ended and is started again.
    fn restart(&mut self) {
        self.server = server(&self.app, &self.folder, QUICK);
        self.server.start();
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join("files").join(path)
    }

    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        fs::create_dir_all(self.path(path).parent().unwrap()).unwrap();
        fs::write(self.path(path), bytes).unwrap();
    }

    fn allow(&self, access: Access) {
        *self.app.access.lock().unwrap() = access;
    }

    fn connects(&self) -> Mac {
        self.connects_to(key())
    }

    fn connects_to(&self, mac: Arc<SoftwareKey>) -> Mac {
        let phones = Devices::new([self.key.public_key().fingerprint()]);
        let macs = Devices::new([mac.public_key().fingerprint()]);
        let door = Door::new(mac, phones, Limits::default()).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let visitor = door.enter(listener.accept().unwrap().0).unwrap();
        let (key, server) = (self.key.clone(), Arc::clone(&self.server));
        let phone = thread::spawn(move || {
            let link = connect(socket, key, &macs, TIME).unwrap();
            server.serve(link)
        });
        let Met::Known(link) = visitor.meet().unwrap() else {
            panic!("the phone is known");
        };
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

    let delete = |item, revision| Request::Delete { item, revision };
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
        assert!(not_sent(&mac.ask(&resume)));

        assert_eq!(mac.ask(&read(secret, 0, 5)), hidden);
        assert_eq!(mac.ask(&thumbnail(secret, 9)), hidden);
        let child = |object: Object| Request::Child {
            folder: dcim,
            object: object.object,
        };
        assert_eq!(mac.ask(&child(secret)), hidden);
        if is_nothing {
            assert_eq!(mac.ask(&read(photo, 0, 5)), hidden);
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
        assert_eq!(mac.changes, 1);
        assert_eq!(snapshot(&phone), before);

        phone.allow(Access::AllFiles);
        assert_eq!(mac.ask(&read(secret, 0, 5)), Answer::Done);
        assert_eq!(mac.ask(&resume), Answer::Done);
        assert_eq!(mac.changes, 2);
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
        },
        Request::Delete {
            item,
            revision: None,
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
        | Request::Thumbnail { .. }
        | Request::Ping
        | Request::Progress { .. }
        | Request::Goodbye { .. } => false,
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

    *phone.app.slow.lock().unwrap() = Duration::from_millis(400);
    // While nothing is copied, it can take its time, and the phone says that it is there.
    assert!(matches!(mac.ask(&thumbnail(a, 65)), Answer::Picture { .. }));
    assert!(mac.working >= 2);
    assert_eq!(mac.ask(&begin("new", 3)), Answer::Done);
    let start = Instant::now();
    assert_eq!(mac.ask(&thumbnail(a, 66)), failed(Problem::Busy));
    assert_eq!(mac.write(b"abc"), Answer::Done);
    assert!(start.elapsed() < Duration::from_millis(350));
    // It is made meanwhile, and only once.
    thread::sleep(Duration::from_millis(500));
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
        },
        Request::Delete {
            item: photo,
            revision: None,
        },
    ] {
        let answer = mac.ask(&request);
        assert!(matches!(answer, Answer::Failed { .. }), "{request:?}");
    }
    assert_eq!(fs::read(secret.join("a.jpg")).unwrap(), b"secret");
}
