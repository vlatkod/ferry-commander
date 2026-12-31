// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Previews and videos of a phone over Wi-Fi: the real messages, encrypted, and real files.

use std::sync::atomic::{AtomicBool, Ordering};

use ferry_messages::{Access, Farewell};

use super::*;
use crate::wifi::tests::{Phone, key};
use crate::{EntryKind, PairedPhone, PullRequest, WifiPhones};

struct Air {
    phone: Phone,
    phones: WifiPhones,
    manager: DeviceManager,
    mac: tempfile::TempDir,
    previews: Previews,
}

fn id() -> DeviceId {
    DeviceId::paired([7; 16])
}

impl Air {
    fn new() -> Self {
        Self::with(Phone::new(), quick())
    }

    fn with(phone: Phone, settings: Settings) -> Self {
        let phones = WifiPhones::new([PairedPhone {
            id: id(),
            fingerprint: phone.fingerprint(),
            name: None,
        }]);
        let mac = tempfile::tempdir().unwrap();
        let air = Self {
            manager: DeviceManager::with_transport(Box::new(phones.clone())),
            previews: Previews::with_settings(&mac.path().join("cache"), settings),
            phone,
            phones,
            mac,
        };
        air.connect();
        air
    }

    fn connect(&self) {
        let (link, _) = self.phone.links_to(key());
        assert!(self.phones.connected(link));
    }

    fn session(&self) -> Arc<Session> {
        let session = block_on(self.manager.open(&id())).unwrap();
        block_on(session.storages()).unwrap();
        session
    }

    fn put(&self, name: &str, contents: &[u8]) -> PreviewSource {
        self.phone.write(name, contents);
        self.find(name)
    }

    /// As the list shows it.
    fn find(&self, name: &str) -> PreviewSource {
        let session = self.session();
        let storage = block_on(session.storages()).unwrap()[0].id;
        let path = DevicePath::new("/").unwrap();
        let entries = block_on(async {
            let mut listing = session.list(storage, &path).await.unwrap();
            let mut entries = Vec::new();
            while let Some(page) = listing.next_page().await.unwrap() {
                entries.extend(page);
            }
            entries
        });
        let entry = entries.into_iter().find(|entry| entry.name == name);
        let entry = entry.unwrap();
        let EntryKind::File { size } = entry.kind else {
            panic!("a folder");
        };
        PreviewSource {
            storage,
            path: path.child(name).unwrap(),
            size,
            modified: entry.modified,
        }
    }

    fn get(&self, source: &PreviewSource, wanted: Wanted) -> PreviewSnapshot {
        last(
            &self
                .previews
                .request(&self.session(), source.clone(), wanted),
        )
    }
}

#[test]
fn a_thumbnail_comes_from_the_phone_and_is_kept() {
    let air = Air::new();
    let photo = air.put("a.jpg", &bytes(5000));
    air.phone.set_picture(PICTURE, Duration::ZERO);
    assert_thumbnail(&air.get(&photo, Wanted::Thumbnail), PICTURE);
    assert_thumbnail(&air.get(&photo, Wanted::Thumbnail), PICTURE);
    assert_eq!(air.phone.set_picture(PICTURE, Duration::ZERO), 1);
    // The better one is the whole file.
    assert_file(&air.get(&photo, Wanted::File), &bytes(5000));
}

/// The phone says that it isn't ready yet. Reading the start of the file instead would cost much
/// more, and for a video there would be nothing at all.
#[test]
fn a_thumbnail_that_takes_longer_still_arrives() {
    let air = Air::with(Phone::as_usual(), quick());
    let photo = air.put("a.jpg", &bytes(400_000));
    air.phone.set_picture(PICTURE, Duration::from_millis(2500));
    let request = air
        .previews
        .request(&air.session(), photo, Wanted::Thumbnail);
    // Others don't wait for it.
    until(|| air.phone.set_picture(PICTURE, Duration::from_millis(2500)) == 1);
    let start = Instant::now();
    block_on(air.session().storages()).unwrap();
    assert!(start.elapsed() < Duration::from_millis(1900));
    assert_thumbnail(&last(&request), PICTURE);
    assert_eq!(air.phone.set_picture(PICTURE, Duration::ZERO), 1);
}

/// The phone makes one after the other, so the last one waits for all of them.
#[test]
fn slow_thumbnails_do_not_make_others_give_up() {
    let air = Air::with(Phone::as_usual(), quick());
    air.phone.set_picture(PICTURE, Duration::from_millis(1200));
    let session = air.session();
    let videos = (0..4).map(|n| air.put(&format!("{n}.mp4"), &bytes(3000)));
    let requests: Vec<_> = videos
        .map(|video| air.previews.request(&session, video, Wanted::Thumbnail))
        .collect();
    for request in &requests {
        assert_thumbnail(&last(request), PICTURE);
    }
    assert_eq!(air.phone.set_picture(PICTURE, Duration::ZERO), 4);
}

/// Only a few are kept on the phone, and each pause of a copy is too short for one of them.
#[test]
fn a_long_list_gets_its_thumbnails_during_a_copy() {
    let mut settings = quick();
    settings.pace = Pace {
        rest: Duration::from_millis(100),
        ..Pace::default()
    };
    let phone = Phone::with_patience(Duration::from_millis(75));
    let air = Air::with(phone, settings);
    let photos: Vec<_> = (0..20)
        .map(|n| air.put(&format!("{n}.mp4"), &bytes(3000)))
        .collect();
    air.phone.set_picture(PICTURE, Duration::from_millis(120));
    let session = air.session();
    let _copy = session.traffic.copy();
    let requests: Vec<_> = photos
        .iter()
        .map(|photo| {
            air.previews
                .request(&session, photo.clone(), Wanted::Thumbnail)
        })
        .collect();
    for request in &requests {
        assert_thumbnail(&last(request), PICTURE);
    }
    // Not again and again. A busy computer can be late for one, and it is made once more.
    let made = air.phone.set_picture(PICTURE, Duration::ZERO);
    assert!((20..30).contains(&made), "{made}");
}

#[test]
fn a_thumbnail_is_not_sent_if_less_is_shared_meanwhile() {
    let air = Air::with(Phone::as_usual(), quick());
    let video = air.put("a.mp4", &bytes(3000));
    air.phone.set_picture(PICTURE, Duration::from_millis(600));
    let session = air.session();
    let folder = block_on(session.find_folder(video.storage, &DevicePath::top())).unwrap();
    let seen = block_on(session.locate(folder, "a.mp4")).unwrap();
    let connection = session.connection();
    let answer = std::thread::scope(|scope| {
        let answer = scope.spawn(|| block_on(connection.thumbnail(video.storage, seen.object)));
        until(|| air.phone.set_picture(PICTURE, Duration::from_millis(600)) == 1);
        air.phone.allow(Access::Nothing);
        answer.join().unwrap()
    });
    assert!(answer.is_err(), "{answer:?}");
}

#[test]
fn a_photo_without_a_thumbnail_gives_its_start() {
    let air = Air::new();
    let contents = bytes(400_000);
    let photo = air.put("b.jpg", &contents);
    let snapshot = air.get(&photo, Wanted::Thumbnail);
    let Some(Preview::Start { bytes, .. }) = &snapshot.preview else {
        panic!("{snapshot:?}");
    };
    assert_eq!(bytes[..], contents[..START as usize]);
    // Nothing that isn't a picture is passed on, whatever the phone sends.
    let other = air.put("a.jpg", b"too small to be a photo");
    air.phone.set_picture(b"<html>", Duration::ZERO);
    let snapshot = air.get(&other, Wanted::Thumbnail);
    assert!(!matches!(snapshot.preview, Some(Preview::Thumbnail(_))));
}

#[test]
fn a_large_file_arrives_in_parts() {
    let air = Air::new();
    let contents = bytes(9_000_000);
    let source = air.put("a.pdf", &contents);
    assert_file(&air.get(&source, Wanted::File), &contents);
}

#[test]
fn a_changed_file_never_shows_the_old_one() {
    let air = Air::new();
    let old = air.put("a.pdf", &bytes(3000));
    air.phone.write("a.pdf", bytes(2000));
    let snapshot = air.get(&old, Wanted::File);
    assert_eq!(snapshot.state, failed(Error::Changed));
    assert!(snapshot.preview.is_none());
    assert_file(&air.get(&air.find("a.pdf"), Wanted::File), &bytes(2000));
}

#[test]
fn what_is_not_shared_any_more_gives_no_preview() {
    let air = Air::new();
    let (photo, text) = (air.put("a.jpg", &bytes(3000)), air.put("a.pdf", b"private"));
    air.phone.set_picture(PICTURE, Duration::ZERO);
    air.phone.allow(Access::Photos);
    assert_thumbnail(&air.get(&photo, Wanted::Thumbnail), PICTURE);
    let snapshot = air.get(&text, Wanted::File);
    assert_eq!(snapshot.state, failed(Error::NotShared));
    let stream = air.previews.stream(&air.session(), text);
    let refused = StreamError::Failed(PreviewError::Device(Error::NotShared));
    assert_eq!(start_of(&stream), Err(refused));
}

#[test]
fn a_video_plays_from_anywhere_and_stops_with_the_connection() {
    let air = Air::new();
    let video = bytes(20_000_000);
    let source = air.put("a.mp4", &video);
    let stream = air.previews.stream(&air.session(), source.clone());
    let read = |stream: &MediaStream, from: usize, len: usize| {
        let mut found = Vec::new();
        while found.len() < len {
            let missing = u32::try_from(len - found.len()).unwrap();
            let at = (from + found.len()) as u64;
            let more = wait_for(stream.read(at, missing)).unwrap();
            assert_ne!(more, [] as [u8; 0]);
            found.extend(more);
        }
        assert!(found == video[from..from + len], "{from}");
    };
    // The start, the index at the end, a jump ahead, and one back.
    read(&stream, 0, 300_000);
    read(&stream, 19_999_000, 1000);
    read(&stream, 12_000_001, 3_000_000);
    read(&stream, 5, 100);
    air.phone.server.end_all(Farewell::Ended);
    // What is there already still plays.
    read(&stream, 12_500_000, 1000);
    let gone = StreamError::Failed(PreviewError::Device(Error::Disconnected));
    until(|| wait_for(stream.read(7_000_000, 10)) == Err(gone.clone()));

    air.connect();
    let stream = air.previews.stream(&air.session(), source);
    read(&stream, 7_000_000, 1000);
}

/// Prints how much longer a copy takes while previews load.
#[test]
#[ignore = "a measurement"]
fn what_previews_cost_a_copy_over_wifi() {
    /// Of good Wi-Fi.
    const SPEED: u32 = 60_000_000;
    let air = Air::with(
        Phone::as_usual(),
        Settings {
            reserve: 0,
            ..Settings::default()
        },
    );
    let video = air.phone.path("video.bin");
    let file = fs::File::create(&video).unwrap();
    file.set_len(u64::from(SPEED) * 10).unwrap();
    for number in 0..300 {
        let folder = format!("{number}");
        fs::create_dir(air.phone.path(&folder)).unwrap();
        air.phone.write(&format!("{folder}/a.jpg"), bytes(300_000));
    }
    air.phone
        .set_picture(&PICTURE.repeat(1500), Duration::from_millis(40));
    let first = air.put("a.jpg", &bytes(300_000));
    let movie = air.put("film.mp4", &bytes(60_000_000));
    block_on(air.session().close());
    let link = air.phone.slow_link_to(key(), SPEED);
    assert!(air.phones.connected(link));
    let session = air.session();
    let look = |what: usize, is_over: &AtomicBool| {
        let list = (0..300).map(|number| {
            let path = DevicePath::new(&format!("/{number}/a.jpg")).unwrap();
            let source = PreviewSource {
                path,
                ..first.clone()
            };
            air.previews.request(&session, source, Wanted::Thumbnail)
        });
        match what {
            0 => {}
            1 => {
                let list: Vec<_> = list.collect();
                while !is_over.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                let ready = list.iter().filter(|one| one.snapshot().preview.is_some());
                println!("  {} thumbnails", ready.count());
            }
            _ => {
                let stream = air.previews.stream(&session, movie.clone());
                let (mut at, start) = (0, Instant::now());
                // As fast as a video with 100 Mbit a second needs it.
                while !is_over.load(Ordering::SeqCst) {
                    at += wait_for(stream.read(at % movie.size, 1 << 20))
                        .unwrap()
                        .len() as u64;
                    let due = Duration::from_millis(at / 12_500);
                    thread::sleep(due.saturating_sub(start.elapsed()));
                }
                let seconds = start.elapsed().as_secs_f64();
                #[expect(clippy::cast_precision_loss, reason = "only printed")]
                let speed = at as f64 / 1e6 / seconds;
                println!("  a video with {speed:.0} MB in a second");
            }
        }
    };
    for what in ["alone", "with 300 photos in a list", "with a video"]
        .iter()
        .enumerate()
    {
        air.previews.clear().unwrap();
        let is_over = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| look(what.0, &is_over));
            let into = MacFolder::open(air.mac.path()).unwrap();
            let request = PullRequest {
                storage: first.storage,
                path: &DevicePath::new("/video.bin").unwrap(),
                into: &into,
                on_conflict: OnConflict::KeepBoth,
            };
            let start = Instant::now();
            let report = block_on(session.pull(request, &Stop::new(), &mut |_: Progress| {}));
            println!("{}: {:.2?}", what.1, start.elapsed());
            is_over.store(true, Ordering::SeqCst);
            assert!(report.unwrap().is_complete());
        });
    }
}
