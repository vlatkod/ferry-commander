// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::pin::pin;
use std::sync::mpsc;
use std::task::{Context, Wake};
use std::thread;

use futures_executor::block_on;

use super::board::{Job, Next, Stage};
use super::cache::Key;
use super::*;
use crate::fake::{FakePhone, STORAGE, folder as fake_folder};
use crate::session::lock;
use crate::transport::{Item, ObjectId};
use crate::{DeviceId, DeviceManager, MacFolder, OnConflict, Progress, PushRequest, Stop};

const DCIM: Option<u64> = Some(1);
const DATE: DateTime = DateTime {
    year: 2026,
    month: 12,
    day: 19,
    hour: 8,
    minute: 20,
    second: 5,
    utc_offset_minutes: None,
};
const PICTURE: &[u8] = b"\xff\xd8\xff a small picture";

/// A phone with the folder `/DCIM`, and an empty cache.
struct Setup {
    phone: FakePhone,
    session: Arc<Session>,
    mac: tempfile::TempDir,
    previews: Previews,
}

/// Nobody waits in a test, except where it says so.
fn quick() -> Settings {
    Settings {
        settle: Duration::ZERO,
        reserve: 0,
        ..Settings::default()
    }
}

fn setup_with(settings: Settings) -> Setup {
    let phone = FakePhone::default();
    {
        let mut state = phone.state();
        state.folders.insert(None, vec![fake_folder(1, "DCIM")]);
        state.folders.insert(DCIM, Vec::new());
    }
    let mac = tempfile::tempdir().unwrap();
    Setup {
        session: connect(&phone),
        previews: Previews::with_settings(mac.path(), settings),
        phone,
        mac,
    }
}

fn setup() -> Setup {
    setup_with(quick())
}

fn connect(phone: &FakePhone) -> Arc<Session> {
    let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
    let id = phone.state().id.clone().unwrap_or_else(FakePhone::id);
    let session = block_on(manager.open(&id)).unwrap();
    // The app always knows them before it shows any file.
    block_on(session.storages()).unwrap();
    session
}

fn bytes(len: usize) -> Vec<u8> {
    (0..len)
        .map(|byte| u8::try_from(byte % 251).unwrap())
        .collect()
}

/// Like `block_on`, but fails instead of hanging if nothing wakes the future.
fn wait_for<T>(future: impl Future<Output = T>) -> T {
    struct Signal(mpsc::Sender<()>);
    impl Wake for Signal {
        fn wake(self: Arc<Self>) {
            let _ = self.0.send(());
        }
    }
    let (sender, woken) = mpsc::channel();
    let waker = Waker::from(Arc::new(Signal(sender)));
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return value;
        }
        let woken = woken.recv_timeout(Duration::from_secs(20));
        woken.expect("nothing woke the future");
    }
}

/// Waits for something that has no future.
fn until(is_so: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed().as_secs() < 20, "it never happened");
        std::thread::yield_now();
    }
}

fn last(request: &PreviewRequest) -> PreviewSnapshot {
    let mut snapshot = request.snapshot();
    while let Some(next) = wait_for(request.next(snapshot.revision)) {
        snapshot = next;
    }
    assert!(snapshot.state.is_final());
    snapshot
}

impl Setup {
    fn put(&self, id: u64, name: &str, contents: &[u8]) -> PreviewSource {
        let mut state = self.phone.state();
        state.put(DCIM, id, name, Some(DATE), contents);
        source(name, contents.len() as u64)
    }

    /// A photo with a thumbnail that no other has.
    fn put_photo(&self, id: u64) -> PreviewSource {
        self.phone.state().thumbnails.insert(id, picture(id));
        self.put(id, &format!("{id}.jpg"), &bytes(1000))
    }

    fn ask(&self, source: &PreviewSource, wanted: Wanted) -> PreviewRequest {
        self.previews.request(&self.session, source.clone(), wanted)
    }

    fn get(&self, source: &PreviewSource, wanted: Wanted) -> PreviewSnapshot {
        last(&self.ask(source, wanted))
    }

    /// Reads the folder, as an app does before it shows files.
    fn list(&self) {
        block_on(async {
            let folder = DevicePath::new("/DCIM").unwrap();
            let mut listing = self.session.list(STORAGE, &folder).await.unwrap();
            while listing.next_page().await.unwrap().is_some() {}
        });
    }

    fn asked(&self) -> usize {
        let state = self.phone.state();
        state.thumbnails_asked.len() + state.parts.len()
    }

    /// The files in the cache.
    fn files(&self) -> Vec<String> {
        let root = self.mac.path().join("Previews.noindex");
        let folders = ["small", "files"].map(|name| fs::read_dir(root.join(name)));
        let files = folders.into_iter().flatten().flatten();
        files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

fn source(name: &str, size: u64) -> PreviewSource {
    PreviewSource {
        storage: STORAGE,
        path: DevicePath::new(&format!("/DCIM/{name}")).unwrap(),
        size,
        modified: Some(DATE),
    }
}

fn picture(id: u64) -> Vec<u8> {
    [PICTURE, id.to_string().as_bytes()].concat()
}

#[track_caller]
fn assert_thumbnail(snapshot: &PreviewSnapshot, expected: &[u8]) {
    match &snapshot.preview {
        Some(Preview::Thumbnail(bytes)) => assert_eq!(&**bytes, expected),
        other => panic!("{other:?}, {:?}", snapshot.state),
    }
}

#[track_caller]
fn assert_file(snapshot: &PreviewSnapshot, expected: &[u8]) {
    match &snapshot.preview {
        Some(Preview::File(file)) => assert!(fs::read(file.path()).unwrap() == expected),
        other => panic!("{other:?}, {:?}", snapshot.state),
    }
    assert_eq!(snapshot.state, PreviewState::Ready);
}

fn failed(error: Error) -> PreviewState {
    PreviewState::Failed(PreviewError::Device(error))
}

#[test]
fn moving_through_300_photos_asks_the_phone_for_two() {
    let setup = setup();
    let sources: Vec<_> = (100..400).map(|id| setup.put_photo(id)).collect();
    setup.list();
    setup.phone.state().stuck = true;
    let mut selected = setup.ask(&sources[0], Wanted::Best);
    until(|| setup.asked() == 1);
    for source in &sources[1..] {
        // The old one is dropped, as when the selection changes.
        selected = setup.ask(source, Wanted::Best);
    }
    setup.phone.state().stuck = false;

    assert_file(&last(&selected), &bytes(1000));
    let state = setup.phone.state();
    // The one that was running, and the one that is still wanted.
    assert_eq!(state.thumbnails_asked, [100, 399]);
    assert_eq!(state.parts, [(399, 0, 1000)]);
}

fn job(setup: &Setup, id: u64, wanted: Wanted, stage: Stage, due: Instant) -> Job {
    let source = source(&format!("{id}.jpg"), 1000);
    let slot = Arc::new(Slot {
        session: Arc::clone(&setup.session),
        source: source.clone(),
        wanted,
        asked: due,
        is_cancelled: AtomicBool::new(false),
        news: Mutex::new(News {
            revision: 1,
            preview: None,
            state: None,
            readers: Vec::new(),
        }),
    });
    Job {
        key: Key::new(&setup.session, &source),
        slot,
        stage,
        due,
        waits_since: None,
    }
}

#[test]
fn a_selection_that_moves_on_quickly_costs_nothing() {
    let setup = setup();
    let settle = Settings::default().settle;
    let mut board = Board::new(Pace::default());
    let mut now = Instant::now();
    let mut asked = 0;
    let mut selected: Option<Arc<Slot>> = None;
    // As fast as a held key repeats at most.
    for id in 0..300 {
        if let Some(old) = selected.take() {
            old.cancel();
        }
        let new = job(&setup, id, Wanted::Best, Stage::Thumbnail, now + settle);
        selected = Some(Arc::clone(&new.slot));
        board.add(new);
        for _ in 0..30 {
            now += Duration::from_millis(1);
            asked += usize::from(matches!(board.next(now, false, false), Next::Run(_)));
        }
    }
    assert_eq!(asked, 0);
    assert!(matches!(
        board.next(now + settle, false, false),
        Next::Run(_)
    ));
}

#[test]
fn the_default_waits_before_it_asks() {
    let setup = setup_with(Settings {
        settle: Duration::from_hours(1),
        ..quick()
    });
    let source = setup.put_photo(5);
    let request = setup.ask(&source, Wanted::Thumbnail);
    until(|| {
        let mut state = setup.previews.0.state();
        !state.is_looking && state.device(&setup.session).is_some()
    });
    let due = {
        let mut state = setup.previews.0.state();
        state.device(&setup.session).unwrap().board.due()
    };
    // Nothing on the board runs before it is due.
    let wait = due.unwrap().saturating_duration_since(Instant::now());
    assert!(wait > Duration::from_mins(59), "{wait:?}");
    assert_eq!(setup.asked(), 0);
    drop(request);
    // The thread has nothing left to do.
    until(|| setup.previews.0.state().threads == 0);
    assert!(Settings::default().settle >= Duration::from_millis(100));
}

#[test]
fn the_selected_file_comes_first_and_whole_files_last() {
    let setup = setup();
    let now = Instant::now();
    let mut board = Board::new(Pace::default());
    let jobs = [
        (1, Wanted::Best, Stage::File(None)),
        (2, Wanted::Thumbnail, Stage::Thumbnail),
        (3, Wanted::Thumbnail, Stage::Start),
        (4, Wanted::Best, Stage::Thumbnail),
    ];
    for (id, wanted, stage) in jobs {
        board.add(job(&setup, id, wanted, stage, now));
    }
    let mut order = Vec::new();
    while let Next::Run(job) = board.next(now, false, false) {
        order.push(job.slot.source.path.to_string());
    }
    let expected = ["/DCIM/4.jpg", "/DCIM/2.jpg", "/DCIM/3.jpg", "/DCIM/1.jpg"];
    assert_eq!(order, expected);
}

#[test]
fn other_requests_go_first_but_not_for_ever() {
    let setup = setup();
    let source = setup.put_photo(5);
    let start = Instant::now();
    // As if a listing never came to an end.
    let _listing = crate::session::Running::new(&setup.session.requests);
    assert_thumbnail(&setup.get(&source, Wanted::Thumbnail), &picture(5));
    assert!(start.elapsed() >= Duration::from_millis(500));
}

/// A copy that lets others in every two seconds, and more thumbnails than anyone can look at.
#[test]
fn previews_take_less_than_a_tenth_of_a_copy() {
    let setup = setup();
    let ms = Duration::from_millis;
    let mut board = Board::new(Pace::default());
    let start = Instant::now();
    for id in 0..200 {
        board.add(job(&setup, id, Wanted::Thumbnail, Stage::Thumbnail, start));
    }
    let (window, thumbnail) = (ms(2000), ms(40));
    let mut now = start;
    let mut used = Duration::ZERO;
    let mut served = 0;
    for _ in 0..30 {
        let end = now + window;
        // Whoever has asked by the end of the window gets a turn then.
        while let Next::Run(_) = board.next(now.max(end), true, false) {
            let last = now.max(end) + thumbnail;
            board.ran(now.max(end), now.max(end) + ms(5), last, false);
            used += thumbnail;
            served += 1;
            now = last;
        }
        now = now.max(end);
    }
    let copied = window * 30;
    assert!(used * 10 < copied, "{used:?} of {copied:?}");
    // At least one after every window.
    assert!(served >= 30, "{served}");
}

/// A turn must not begin again and again, however long it takes to find a file.
#[test]
fn a_turn_ends_whatever_a_request_consists_of() {
    let setup = setup();
    let ms = Duration::from_millis;
    for (find, rest) in [
        (1, 5),
        (5, 35),
        (10, 30),
        (15, 25),
        (20, 20),
        (25, 15),
        (10, 15),
        (100, 5),
    ] {
        let (find, rest) = (ms(find), ms(rest));
        let mut board = Board::new(Pace::default());
        let start = Instant::now();
        for id in 0..400 {
            board.add(job(&setup, id, Wanted::Thumbnail, Stage::Thumbnail, start));
        }
        let mut now = start;
        for pause in 0..5 {
            let begin = now;
            let wait = loop {
                match board.next(now, true, false) {
                    Next::Run(_) => {}
                    Next::Wait(time) => break time,
                    Next::Sleep | Next::End => panic!("{find:?} {rest:?}"),
                }
                // The first one waits for the pause.
                let wait = if now == begin { ms(400 * pause) } else { ms(0) };
                let first = now + wait + find;
                board.ran(now, first, first + rest, false);
                now = first + rest;
            };
            assert_eq!(wait, Pace::default().rest);
            // The last one may begin at the very end of the turn.
            let most = ms(400 * pause) + Pace::default().turn + (find + rest) * 2;
            assert!(now <= begin + most, "{find:?} {rest:?}");
            now += wait;
        }
    }
}

#[test]
fn a_request_that_waited_for_the_next_pause_begins_a_new_turn() {
    let setup = setup();
    let ms = Duration::from_millis;
    let mut board = Board::new(Pace::default());
    let now = Instant::now();
    board.add(job(&setup, 1, Wanted::Thumbnail, Stage::Thumbnail, now));
    board.ran(now, now, now + ms(40), false);
    board.ran(now + ms(40), now + ms(2040), now + ms(2050), false);
    assert!(matches!(
        board.next(now + ms(2060), true, false),
        Next::Run(_)
    ));
}

#[test]
fn too_few_bytes_say_nothing_about_the_speed() {
    let mut board = Board::new(Pace::default());
    let now = Instant::now();
    board.learn(40_000_000, Duration::from_secs(1));
    board.learn(1, Duration::from_millis(1));
    assert_eq!(board.part(now, true, false), 3_000_000);
}

#[test]
fn parts_grow_until_their_speed_is_known() {
    let mut board = Board::new(Pace::default());
    let now = Instant::now();
    let first = board.part(now, true, true);
    board.could_not_learn(first.into());
    assert_eq!(board.part(now, true, true), first * 2);
    // The end of a file is no reason to begin again.
    board.could_not_learn(10);
    assert_eq!(board.part(now, true, true), first * 2);
    for _ in 0..20 {
        board.could_not_learn(board.part(now, true, true).into());
    }
    assert_eq!(board.part(now, true, true), 2 * 1024 * 1024);
    // A slow network makes them short again, but not for ever.
    board.learn(1024 * 1024, Duration::from_secs(1));
    assert_eq!(board.part(now, true, true), 262_144);
    board.could_not_learn(262_144);
    assert_eq!(board.part(now, true, true), 524_288);
    board.learn(524_288, Duration::from_millis(20));
    assert!(board.part(now, true, true) > 2_000_000);
}

#[test]
fn a_part_of_a_file_is_never_long() {
    let mut board = Board::new(Pace::default());
    let now = Instant::now();
    // Without knowing the speed, and then with 40 MB a second.
    assert!(board.part(now, true, false) <= 256 * 1024);
    board.learn(40_000_000, Duration::from_secs(1));
    assert_eq!(board.part(now, false, false), 8 * 1024 * 1024);
    assert_eq!(board.part(now, true, false), 3_000_000);
    board.ran(now, now, now, false);
    assert_eq!(
        board.part(now + Duration::from_millis(50), true, false),
        1_000_000
    );
}

#[test]
fn a_file_on_its_way_to_the_phone_in_one_piece_makes_previews_wait_and_say_so() {
    let setup = setup();
    let source = setup.put_photo(5);
    setup.phone.state().free = Some(1 << 30);
    setup.phone.state().sending.in_one_piece = true;
    let mac = tempfile::tempdir().unwrap();
    fs::write(mac.path().join("big"), bytes(3_000_000)).unwrap();

    let (asked, is_asked) = mpsc::channel();
    let (go_on, wait) = mpsc::channel::<()>();
    let mut calls = 0;
    setup.phone.state().sending.on_send = Some(Box::new(move |_, _| {
        calls += 1;
        // The phone holds the first piece now, and is in the middle of the file.
        if calls == 2 {
            asked.send(()).unwrap();
        }
        if calls == 3 {
            wait.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    }));
    let session = Arc::clone(&setup.session);
    let from = mac.path().to_owned();
    let push = std::thread::spawn(move || {
        let request = PushRequest {
            from: &MacFolder::open(&from).unwrap(),
            name: "big",
            storage: STORAGE,
            into: &DevicePath::new("/DCIM").unwrap(),
            on_conflict: OnConflict::Skip,
        };
        let mut progress = |_: Progress| {};
        block_on(session.push(request, &Stop::new(), &mut progress)).unwrap()
    });
    is_asked.recv_timeout(Duration::from_secs(20)).unwrap();
    let request = setup.ask(&source, Wanted::Thumbnail);
    let waiting = request.snapshot();
    let waits = PreviewState::Loading {
        waits_for_copy: true,
    };
    assert_eq!(waiting.state, waits);
    // The scripted phone panics if it is asked now, and the copy would fail.
    go_on.send(()).unwrap();

    let next = wait_for(request.next(waiting.revision)).unwrap();
    assert_ne!(next.state, waits);
    assert_thumbnail(&last(&request), &picture(5));
    let report = push.join().unwrap();
    assert!(report.is_complete());
    let mut state = setup.phone.state();
    state.sending.on_send = None;
    let mut contents = state.contents.values();
    assert!(contents.any(|contents| *contents == bytes(3_000_000)));
}

#[test]
fn a_better_preview_replaces_the_first_one() {
    let setup = setup();
    let source = setup.put_photo(5);
    let (go_on, wait) = mpsc::channel::<()>();
    let mut calls = 0;
    setup.phone.state().on_look = Some(Box::new(move |_| {
        calls += 1;
        if calls == 2 {
            wait.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    }));
    let request = setup.ask(&source, Wanted::Best);
    let mut snapshot = request.snapshot();
    let loading = PreviewState::Loading {
        waits_for_copy: false,
    };
    assert_eq!(snapshot.state, loading);
    while snapshot.preview.is_none() {
        snapshot = wait_for(request.next(snapshot.revision)).unwrap();
    }
    assert_thumbnail(&snapshot, &picture(5));
    assert_eq!(snapshot.state, loading);
    go_on.send(()).unwrap();
    let snapshot = last(&request);
    assert_file(&snapshot, &bytes(1000));
    let Some(Preview::File(file)) = &snapshot.preview else {
        unreachable!()
    };
    // macOS chooses the preview by the extension.
    assert_eq!(file.path().extension().unwrap(), "jpg");
}

#[test]
fn a_photo_without_a_thumbnail_gives_its_start() {
    let setup = setup();
    let photo = bytes(1_000_000);
    let source = setup.put(5, "a.JPG", &photo);
    let snapshot = setup.get(&source, Wanted::Thumbnail);
    let Some(Preview::Start { bytes, is_whole }) = snapshot.preview else {
        panic!("{snapshot:?}");
    };
    assert!(*bytes == photo[..START as usize]);
    assert!(!is_whole);
    assert_eq!(snapshot.state, PreviewState::Ready);

    // A small one completely, and in a format without a picture near the start only then.
    let small = setup.put(6, "b.png", &photo[..500]);
    let snapshot = setup.get(&small, Wanted::Thumbnail);
    let is_whole = |preview| matches!(preview, Some(Preview::Start { is_whole: true, .. }));
    assert!(is_whole(snapshot.preview));
    let large = setup.put(7, "c.png", &photo);
    let nothing = PreviewState::Unavailable(PreviewLack::Nothing);
    for source in [
        large,
        setup.put(8, "d.apk", &photo),
        setup.put(9, "e.jpg", b""),
    ] {
        let snapshot = setup.get(&source, Wanted::Thumbnail);
        assert!(snapshot.preview.is_none());
        assert_eq!(snapshot.state, nothing);
    }
}

#[test]
fn only_small_files_are_loaded_without_being_asked_for() {
    let setup = setup_with(Settings {
        automatic: (999, 1000),
        ..quick()
    });
    let source = setup.put_photo(5);
    let too_large = PreviewState::Unavailable(PreviewLack::TooLarge { limit: 999 });
    for _ in 0..2 {
        let snapshot = setup.get(&source, Wanted::Best);
        assert_thumbnail(&snapshot, &picture(5));
        assert_eq!(snapshot.state, too_large);
    }
    // The second time, everything was known already.
    assert_eq!(setup.asked(), 1);
    assert_file(&setup.get(&source, Wanted::File), &bytes(1000));

    let other = setup.put_photo(6);
    setup.phone.state().is_fast = true;
    assert_file(&setup.get(&other, Wanted::Best), &bytes(1000));
}

#[test]
fn a_file_that_does_not_fit_into_the_cache_is_not_loaded() {
    let setup = setup_with(Settings {
        limits: (1000, 1000),
        ..quick()
    });
    let source = setup.put_photo(5);
    let snapshot = setup.get(&source, Wanted::File);
    let lack = PreviewLack::TooLarge { limit: 900 };
    assert_eq!(snapshot.state, PreviewState::Unavailable(lack));
    assert_eq!(setup.phone.state().parts.len(), 0);
}

#[test]
fn a_large_file_arrives_in_parts_and_is_kept() {
    let setup = setup();
    let video = bytes(5_000_000);
    let source = setup.put(5, "a.mp4", &video);
    assert_file(&setup.get(&source, Wanted::Best), &video);
    let parts = setup.phone.state().parts.clone();
    assert!(parts.len() > 1, "{parts:?}");
    assert_eq!(parts[0], (5, 0, 1024 * 1024));

    // Also by the next start of the app, and after connecting the phone again.
    let asked = setup.asked();
    let previews = Previews::with_settings(setup.mac.path(), quick());
    let session = connect_again(&setup.phone);
    let request = previews.request(&session, source, Wanted::Best);
    assert_file(&last(&request), &video);
    assert_eq!(setup.asked(), asked);
}

#[test]
fn a_file_that_two_places_show_is_loaded_once() {
    let setup = setup();
    let video = bytes(5_000_000);
    let source = setup.put(5, "a.mp4", &video);
    setup.list();
    setup.phone.state().stuck = true;
    let first = setup.ask(&source, Wanted::Best);
    until(|| setup.asked() == 1);
    let second = setup.ask(&source, Wanted::Best);
    until(|| !setup.previews.0.state().is_looking);
    setup.phone.state().stuck = false;
    assert_file(&last(&first), &video);
    assert_file(&last(&second), &video);
    let parts = setup.phone.state().parts.clone();
    let read: u64 = parts.iter().map(|part| u64::from(part.2)).sum();
    assert_eq!(read, 5_000_000, "{parts:?}");
}

fn connect_again(phone: &FakePhone) -> Arc<Session> {
    phone.state().connected = 0;
    connect(phone)
}

#[test]
fn cancelling_in_the_middle_stops_after_the_part_and_leaves_nothing() {
    let setup = setup();
    let source = setup.put(5, "a.mp4", &bytes(20_000_000));
    let other = setup.put_photo(6);
    let (sender, is_running) = mpsc::channel();
    let (go_on, wait) = mpsc::channel::<()>();
    let mut looks = 0;
    setup.phone.state().on_look = Some(Box::new(move |_| {
        looks += 1;
        // The thumbnail is the first.
        if looks == 3 {
            sender.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    }));
    let request = setup.ask(&source, Wanted::File);
    is_running.recv_timeout(Duration::from_secs(20)).unwrap();
    request.cancel();
    assert!(wait_for(request.next(0)).is_none());
    go_on.send(()).unwrap();
    setup.phone.state().on_look = None;

    // The phone is as good as before.
    assert_thumbnail(&setup.get(&other, Wanted::Thumbnail), &picture(6));
    assert_eq!(setup.phone.state().parts.len(), 2);
    assert!(block_on(setup.session.storages()).is_ok());
    until(|| setup.previews.0.state().threads == 0);
    // Only the thumbnail.
    assert_eq!(setup.files().len(), 1);
}

#[test]
fn a_file_that_changes_while_it_is_read_is_not_shown() {
    let setup = setup();
    let source = setup.put(5, "a.mp4", &bytes(5_000_000));
    let mut looks = 0;
    setup.phone.state().on_look = Some(Box::new(move |state| {
        looks += 1;
        if looks == 3 {
            state.put(DCIM, 5, "a.mp4", Some(DATE), &bytes(4_000_000));
        }
    }));
    let snapshot = setup.get(&source, Wanted::File);
    assert!(snapshot.preview.is_none());
    assert_eq!(snapshot.state, failed(Error::Changed));
    assert_eq!(setup.files().len(), 0);
}

#[test]
fn bytes_that_belong_to_another_version_are_not_shown() {
    let setup = setup();
    let source = setup.put(5, "a.jpg", &bytes(1000));
    // Only the answer with the bytes says it. Before and after, everything is as listed.
    setup.phone.state().date_when_read = Some(DateTime { second: 6, ..DATE });
    for wanted in [Wanted::Thumbnail, Wanted::File] {
        let snapshot = setup.get(&source, wanted);
        assert!(snapshot.preview.is_none());
        assert_eq!(snapshot.state, failed(Error::Changed));
    }
    assert_eq!(setup.files().len(), 0);
}

#[test]
fn an_id_that_the_phone_gives_to_another_file_never_shows_that_one() {
    let setup = setup();
    let first = setup.put_photo(5);
    let second = setup.put_photo(6);
    assert_thumbnail(&setup.get(&first, Wanted::Thumbnail), &picture(5));

    // Between finding the file and its thumbnail, the phone gives everything new IDs.
    setup.phone.state().on_look = Some(Box::new(|state| {
        let items = state.folders.get_mut(&DCIM).unwrap();
        for item in items.iter_mut() {
            if let Item::Known(ObjectId(id), _) = item {
                *id = 11 - *id;
            }
        }
    }));
    let snapshot = setup.get(&second, Wanted::Thumbnail);
    assert!(snapshot.preview.is_none(), "{snapshot:?}");
    assert_eq!(snapshot.state, failed(Error::Changed));
    setup.phone.state().on_look = None;

    // The IDs are the other way round now. The cache doesn't care, and nothing wrong is in it.
    assert_thumbnail(&setup.get(&first, Wanted::Thumbnail), &picture(5));
    // What the phone gives for the ID that this photo has now.
    assert_thumbnail(&setup.get(&second, Wanted::Thumbnail), &picture(5));
}

#[test]
fn a_folder_with_thousands_of_files_is_not_read_for_nobody() {
    let setup = setup();
    let items = (100..5000).map(|id| crate::fake::file(id, &id.to_string()));
    setup.phone.state().folders.insert(DCIM, items.collect());
    // The app hasn't read the folder completely, and this item doesn't arrive yet.
    setup.phone.state().stuck_after = Some(150);
    let request = setup.ask(&source("4999", 1), Wanted::Thumbnail);
    until(|| setup.phone.state().lists == 2);
    drop(request);
    setup.phone.state().stuck_after = Some(450);
    until(|| setup.previews.0.state().threads == 0);
    assert_eq!(setup.asked(), 0);
}

#[test]
fn a_changed_file_gets_a_new_preview() {
    let setup = setup();
    let old = setup.put_photo(5);
    setup.get(&old, Wanted::Best);
    let later = DateTime { second: 6, ..DATE };
    {
        let mut state = setup.phone.state();
        state.put(DCIM, 5, "5.jpg", Some(later), &[7; 1000]);
        state.thumbnails.insert(5, picture(55));
    }
    let new = PreviewSource {
        modified: Some(later),
        ..old.clone()
    };
    assert_file(&setup.get(&new, Wanted::Best), &[7; 1000]);
    assert_thumbnail(&setup.get(&new, Wanted::Thumbnail), &picture(55));
    // A listing that is out of date.
    setup.previews.clear().unwrap();
    let snapshot = setup.get(&old, Wanted::Best);
    assert_eq!(snapshot.state, failed(Error::Changed));
}

#[test]
fn another_phone_or_storage_never_gets_a_preview_of_the_first() {
    let get = |setup: &Setup, session: &Arc<Session>, source: &PreviewSource| {
        let request = setup
            .previews
            .request(session, source.clone(), Wanted::Thumbnail);
        last(&request)
    };
    // Whether the preview is still good after connecting again.
    for (first, second, is_kept) in [
        ("serial-1", "serial-1", true),
        ("serial-1", "serial-2", false),
        // Without a serial number, another phone can be at the same port next time.
        ("port:1", "port:1", false),
    ] {
        let setup = setup();
        let source = setup.put_photo(5);
        setup.phone.state().connected = 0;
        setup.phone.state().id = Some(DeviceId::new(first.into()));
        let session = connect_again(&setup.phone);
        get(&setup, &session, &source);
        get(&setup, &session, &source);
        assert_eq!(setup.asked(), 1, "{first}");

        setup.phone.state().id = Some(DeviceId::new(second.into()));
        setup.phone.state().thumbnails.insert(5, picture(99));
        let session = connect_again(&setup.phone);
        let expected = picture(if is_kept { 5 } else { 99 });
        assert_thumbnail(&get(&setup, &session, &source), &expected);
    }
}

#[test]
fn a_file_without_a_date_is_not_kept() {
    let setup = setup();
    setup.put_photo(5);
    setup
        .phone
        .state()
        .put(DCIM, 5, "5.jpg", None, &bytes(1000));
    let source = PreviewSource {
        modified: None,
        ..source("5.jpg", 1000)
    };
    assert_thumbnail(&setup.get(&source, Wanted::Thumbnail), &picture(5));
    assert_eq!(setup.files().len(), 0);
    let shown = setup.get(&source, Wanted::File);
    assert_file(&shown, &bytes(1000));
    // The same size, but nobody could tell.
    setup.phone.state().put(DCIM, 5, "5.jpg", None, &[1; 1000]);
    let other = setup.get(&source, Wanted::File);
    assert_file(&other, &[1; 1000]);
    assert_file(&shown, &bytes(1000));
    until(|| setup.files().len() == 2);
    drop((shown, other));
    // The thread may hold it a moment longer.
    until(|| setup.files().is_empty());
}

#[test]
fn what_a_crash_has_left_is_removed_by_the_first_request() {
    let setup = setup();
    let folder = setup.mac.path().join("Previews.noindex/files");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("0123.file.jpg"), "left").unwrap();
    let source = setup.put_photo(5);
    setup.get(&source, Wanted::Thumbnail);
    assert!(!folder.join("0123.file.jpg").exists());
}

#[test]
fn a_thumbnail_that_makes_no_sense_is_not_passed_on() {
    let setup = setup();
    let huge = [PICTURE, &vec![0; MAX_THUMBNAIL]].concat();
    for (id, nonsense) in [
        (5, &b"not a picture"[..]),
        (6, b""),
        (7, &huge),
        (8, b"\xff"),
    ] {
        let source = setup.put_photo(id);
        setup.phone.state().thumbnails.insert(id, nonsense.to_vec());
        let snapshot = setup.get(&source, Wanted::Thumbnail);
        assert!(
            matches!(snapshot.preview, Some(Preview::Start { .. })),
            "{id}"
        );
    }
}

#[test]
fn a_phone_that_sends_too_little_does_not_keep_us_waiting() {
    let setup = setup();
    let source = setup.put(5, "a.mp4", &bytes(3_000_000));
    setup.phone.state().contents.insert(5, bytes(2_000_000));
    let snapshot = setup.get(&source, Wanted::File);
    let is_expected = matches!(
        snapshot.state,
        PreviewState::Failed(PreviewError::Device(Error::Device { .. }))
    );
    assert!(is_expected, "{:?}", snapshot.state);
    assert_eq!(setup.files().len(), 0);
}

#[test]
fn problems_of_the_phone_are_reported_and_leave_it_usable() {
    let setup = setup();
    let source = setup.put_photo(5);
    let folders = std::mem::take(&mut setup.phone.state().folders);
    setup.phone.state().locked = true;
    let snapshot = setup.get(&source, Wanted::Best);
    assert_eq!(snapshot.state, failed(Error::NotReady));
    setup.phone.state().locked = false;
    setup.phone.state().folders = folders;

    setup.phone.state().whole_files_only = true;
    let snapshot = setup.get(&source, Wanted::Best);
    assert_thumbnail(&snapshot, &picture(5));
    let lack = PreviewState::Unavailable(PreviewLack::WholeFilesOnly);
    assert_eq!(snapshot.state, lack);
    setup.phone.state().whole_files_only = false;

    assert_eq!(setup.get(&source, Wanted::Best).state, PreviewState::Ready);
    setup.previews.clear().unwrap();
    setup.phone.state().broken = true;
    for _ in 0..2 {
        let snapshot = setup.get(&source, Wanted::Best);
        assert_eq!(snapshot.state, failed(Error::Disconnected));
    }
    assert_eq!(setup.phone.state().connected, 0);
}

#[test]
fn a_phone_that_hangs_is_not_asked_for_more() {
    let setup = setup();
    let source = setup.put_photo(5);
    setup.phone.state().on_look = Some(Box::new(|state| state.hangs = true));
    let snapshot = setup.get(&source, Wanted::Best);
    assert!(matches!(snapshot.state, PreviewState::Failed(_)));
    // The thumbnail, and whether there is an answer to anything.
    assert_eq!(setup.phone.state().timeouts, 2);
    assert_eq!(setup.phone.state().parts.len(), 0);
}

#[test]
fn quitting_waits_for_the_running_request_and_no_longer() {
    let setup = setup();
    let sources: Vec<_> = (5..50).map(|id| setup.put_photo(id)).collect();
    setup.list();
    setup.phone.state().stuck = true;
    let ask = |source| setup.ask(source, Wanted::Best);
    let requests: Vec<_> = sources.iter().map(ask).collect();
    until(|| setup.asked() == 1);
    setup.previews.stop();
    let mut stopped = Box::pin(setup.previews.stopped());
    let mut context = Context::from_waker(Waker::noop());
    assert!(stopped.as_mut().poll(&mut context).is_pending());
    setup.phone.state().stuck = false;
    wait_for(stopped);
    for request in requests {
        assert!(wait_for(request.next(0)).is_none());
    }
    // Nothing begins any more.
    let late = setup.ask(&sources[0], Wanted::Best);
    assert!(wait_for(late.next(0)).is_none());
    assert_eq!(setup.asked(), 1);
    assert_eq!(setup.phone.state().abandoned_reads, 0);
}

#[test]
fn quitting_ends_a_listing_that_only_a_preview_needs() {
    let setup = setup();
    let items = (100..5000).map(|id| crate::fake::file(id, &id.to_string()));
    setup.phone.state().folders.insert(DCIM, items.collect());
    setup.phone.state().stuck_after = Some(150);
    let request = setup.ask(&source("4999", 1), Wanted::Best);
    until(|| setup.phone.state().lists == 2);
    setup.previews.stop();
    assert!(wait_for(request.next(0)).is_none());
    // The page that is on its way still arrives, and then nothing more.
    setup.phone.state().stuck_after = Some(450);
    wait_for(setup.previews.stopped());
    assert_eq!(setup.asked(), 0);
}

#[test]
fn a_request_that_is_canceled_while_others_go_first_never_reaches_the_phone() {
    for is_quitting in [false, true] {
        let setup = setup();
        let source = setup.put_photo(5);
        setup.list();
        let _listing = crate::session::Running::new(&setup.session.requests);
        let looks = Arc::new(Mutex::new(0));
        let seen = Arc::clone(&looks);
        setup.phone.state().on_look = Some(Box::new(move |_| *lock(&seen) += 1));
        let request = setup.ask(&source, Wanted::Best);
        // It has left the board, and waits for the listing.
        until(|| {
            let mut state = setup.previews.0.state();
            let device = state.device(&setup.session);
            device.is_some_and(|device| device.current.is_some())
        });
        let start = Instant::now();
        if is_quitting {
            setup.previews.stop();
        } else {
            request.cancel();
        }
        wait_for(setup.previews.stopped());
        assert!(start.elapsed() < Duration::from_millis(400));
        let requests = setup.phone.state().children;
        assert_eq!((*lock(&looks), setup.asked(), requests), (0, 0, 0));
    }
}

#[test]
fn nothing_is_left_of_whoever_has_waited() {
    let setup = setup();
    let source = setup.put_photo(5);
    for _ in 0..50 {
        setup.get(&source, Wanted::Thumbnail);
    }
    setup.phone.state().stuck = true;
    let other = setup.put_photo(6);
    let request = setup.ask(&other, Wanted::Thumbnail);
    let revision = request.snapshot().revision;
    for _ in 0..50 {
        let mut next = Box::pin(request.next(revision));
        let mut context = Context::from_waker(Waker::noop());
        assert!(next.as_mut().poll(&mut context).is_pending());
    }
    setup.phone.state().stuck = false;
    last(&request);
    until(|| setup.previews.0.state().threads == 0);
    assert_eq!(setup.session.traffic.listeners(), 0);
}

#[test]
fn ejecting_ends_a_large_preview_after_the_running_part() {
    let setup = setup();
    let source = setup.put(5, "a.mp4", &bytes(20_000_000));
    let (sender, is_running) = mpsc::channel();
    let (go_on, wait) = mpsc::channel::<()>();
    let mut looks = 0;
    setup.phone.state().on_look = Some(Box::new(move |_| {
        looks += 1;
        if looks == 2 {
            sender.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    }));
    let request = setup.ask(&source, Wanted::File);
    is_running.recv_timeout(Duration::from_secs(20)).unwrap();
    let session = Arc::clone(&setup.session);
    let close = std::thread::spawn(move || block_on(session.close()));
    until(|| !setup.session.is_open());
    go_on.send(()).unwrap();
    close.join().unwrap();
    assert_eq!(last(&request).state, failed(Error::Disconnected));
    assert_eq!(setup.phone.state().parts.len(), 1);
}

#[test]
fn thumbnails_are_shown_even_if_nothing_can_be_kept() {
    let mut setup = setup();
    let file = setup.mac.path().join("a file");
    fs::write(&file, "").unwrap();
    setup.previews = Previews::with_settings(&file, quick());
    let source = setup.put_photo(5);
    assert_thumbnail(&setup.get(&source, Wanted::Thumbnail), &picture(5));
    let snapshot = setup.get(&source, Wanted::Best);
    assert_thumbnail(&snapshot, &picture(5));
    let error = matches!(
        snapshot.state,
        PreviewState::Failed(PreviewError::Disk { .. })
    );
    assert!(error, "{:?}", snapshot.state);
}

#[test]
fn a_full_disk_is_reported() {
    let setup = setup_with(Settings {
        reserve: u64::MAX,
        ..quick()
    });
    let source = setup.put_photo(5);
    let snapshot = setup.get(&source, Wanted::Best);
    assert_thumbnail(&snapshot, &picture(5));
    assert_eq!(snapshot.state, PreviewState::Failed(PreviewError::NoSpace));
    assert_eq!(setup.phone.state().parts.len(), 0);
}

#[test]
fn printing_shows_nothing_private() {
    let setup = setup();
    let source = setup.put_photo(5);
    let request = setup.ask(&source, Wanted::Best);
    let snapshot = last(&request);
    let text = format!("{source:?} {request:?} {snapshot:?} {:?}", setup.previews);
    for private in ["DCIM", ".jpg", "Previews.noindex", "255"] {
        assert!(!text.contains(private), "{text}");
    }
}

/// The checksum is wrong, so an entry that is left shows that not all of it was read.
#[test]
fn quitting_does_not_wait_for_the_check_of_a_large_cached_file() {
    let setup = setup();
    let source = source("a.mp4", 4_000_000_000);
    let key = Key::new(&setup.session, &source);
    setup.previews.0.cache.put_damaged(&key, "mp4");
    assert_eq!(setup.files().len(), 2);
    let request = setup.ask(&source, Wanted::File);
    until(|| setup.previews.0.state().looking_for.is_some());
    setup.previews.stop();
    wait_for(setup.previews.stopped());
    assert!(wait_for(request.next(0)).is_none());
    assert_eq!(setup.files().len(), 2);
}

mod measure;
// The side of the Mac doesn't exist on Android.
#[cfg(not(target_os = "android"))]
mod wifi;

fn start_of(stream: &MediaStream) -> Result<Vec<u8>, StreamError> {
    wait_for(stream.read(0, 100))
}

#[test]
fn a_video_is_read_in_any_order_and_only_once() {
    let setup = setup();
    let video = bytes(9_000_000);
    let source = setup.put(5, "a.mp4", &video);
    let stream = setup.previews.stream(&setup.session, source);
    let read = |from: usize, len: usize| {
        let mut found = Vec::new();
        while found.len() < len {
            let at = (from + found.len()) as u64;
            let missing = u32::try_from(len - found.len()).unwrap();
            let more = wait_for(stream.read(at, missing)).unwrap();
            assert!(!more.is_empty() && more.len() <= missing as usize);
            found.extend(more);
        }
        assert_eq!(found, video[from..from + len], "{from}");
    };
    // A player reads the start, then the end, and then jumps.
    read(0, 300_000);
    read(8_999_000, 1000);
    read(4_000_001, 3_000_000);
    let asked = setup.asked();
    read(4_500_000, 2_000_000);
    read(8_999_990, 10);
    assert_eq!(setup.asked(), asked);
    // Nothing behind the end, and nothing of it is left on the disk.
    assert_eq!(wait_for(stream.read(9_000_000, 10)), Ok(Vec::new()));
    assert_eq!(setup.files(), Vec::<String>::new());
    let root = setup.mac.path().join("Previews.noindex");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    stream.close();
    assert_eq!(start_of(&stream), Err(StreamError::Closed));
}

#[test]
fn closing_the_player_ends_what_it_waits_for() {
    let setup = setup();
    let source = setup.put(5, "a.mp4", &bytes(1000));
    setup.list();
    setup.phone.state().stuck = true;
    let stream = setup.previews.stream(&setup.session, source.clone());
    assert_eq!(setup.phone.state().players, 1);
    thread::scope(|scope| {
        let reader = scope.spawn(|| start_of(&stream));
        until(|| setup.asked() == 1);
        stream.close();
        assert_eq!(reader.join().unwrap(), Err(StreamError::Closed));
    });
    assert_eq!(setup.phone.state().players, 0);
    drop(stream);
    assert_eq!(setup.phone.state().players, 0);
    setup.phone.state().stuck = false;

    // Whoever gives up doesn't ask the phone.
    let stream = setup.previews.stream(&setup.session, source);
    let asked = setup.asked();
    drop(stream.read(0, 1));
    assert_eq!(setup.asked(), asked);
    // Quitting ends it too.
    setup.previews.stop();
    assert_eq!(start_of(&stream), Err(StreamError::Closed));
}

#[test]
fn problems_while_playing_are_told_apart() {
    let setup = setup();
    let failed = |error| Err(StreamError::Failed(PreviewError::Device(error)));
    let source = setup.put(5, "a.mp4", &bytes(1000));
    let stream = setup.previews.stream(&setup.session, source.clone());
    setup.phone.state().read_error = Some(Error::NotReady);
    assert_eq!(start_of(&stream), failed(Error::NotReady));
    setup.phone.state().read_error = None;
    // The same stream goes on afterwards.
    assert_eq!(start_of(&stream), Ok(bytes(1000)[..100].to_vec()));

    let old = PreviewSource {
        size: 999,
        ..source.clone()
    };
    let changed = setup.previews.stream(&setup.session, old);
    assert_eq!(start_of(&changed), failed(Error::Changed));

    let stream = setup.previews.stream(&setup.session, source.clone());
    setup.phone.state().whole_files_only = true;
    assert_eq!(start_of(&stream), Err(StreamError::WholeFilesOnly));
    setup.phone.state().whole_files_only = false;
    block_on(setup.session.close());
    assert_eq!(start_of(&stream), failed(Error::Disconnected));
}

/// A copy that lets others in twice a second, and a player that is never satisfied.
#[test]
fn a_video_gets_much_of_a_copy_but_never_all_of_it() {
    let setup = setup();
    let ms = Duration::from_millis;
    let mut board = Board::new(Pace::default());
    let start = Instant::now();
    let parts = Arc::new(stream::Parts::new(1 << 30, 0, 0));
    let part = || Stage::Part(Arc::clone(&parts), 0);
    board.add(job(&setup, 1, Wanted::Best, Stage::Thumbnail, start));
    board.add(job(&setup, 2, Wanted::File, part(), start));
    let mut now = start;
    let (mut played, mut copied) = (Duration::ZERO, Duration::ZERO);
    while copied + played < Duration::from_secs(30) {
        match board.next(now, true, false) {
            Next::Run(job) => {
                assert!(job.is_part(), "a video goes first");
                board.ran(now, now, now + ms(100), true);
                now += ms(100);
                played += ms(100);
                board.add(*job);
            }
            // The copy takes the device in this time, and keeps it for a window.
            Next::Wait(time) => {
                assert!(time >= ms(50));
                now += time.max(ms(500));
                copied += time.max(ms(500));
            }
            Next::Sleep | Next::End => panic!("there is always something to do"),
        }
    }
    assert!(played * 3 >= copied, "{played:?} and {copied:?}");
    assert!(copied * 2 >= played, "{played:?} and {copied:?}");
}

/// The board must not forget the speed between two parts.
#[test]
fn parts_get_longer_for_a_player_that_asks_one_after_another() {
    let setup = setup();
    let source = setup.put(5, "a.mp4", &bytes(30_000_000));
    setup.phone.state().part_time = Some(Duration::from_millis(1));
    let stream = setup.previews.stream(&setup.session, source);
    let mut position = 0;
    while position < stream.size() {
        position += wait_for(stream.read(position, 1 << 20)).unwrap().len() as u64;
        // The player shows it before it asks for more.
        thread::sleep(Duration::from_millis(3));
    }
    let parts = setup.phone.state().parts.clone();
    assert_eq!(parts[0].2, 1024 * 1024);
    assert!(parts.len() < 8, "{parts:?}");
    assert_eq!(setup.previews.0.state().threads, 1);
    stream.close();
    until(|| setup.previews.0.state().threads == 0);
}
