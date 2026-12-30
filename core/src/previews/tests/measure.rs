// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Measures what previews cost a copy. It takes a minute, so it only runs when asked:
//!
//! ```sh
//! cargo test -p ferry-core --lib measure -- --ignored --nocapture
//! ```
//!
//! The phone here is one that answers as fast as a real one over USB 2, by rough numbers from
//! the notes of `mtp-rs`, and that lets others in during a copy the way `mtp-rs` does. A real
//! phone can differ.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::change::{Abilities, Answer, Modify};
use crate::session::lock;
use crate::transport::{BoxFuture, Connection, Contents, Items, Part, SendError, Upload};
use crate::{Entry, EntryKind, PullRequest, Storage};

const MS: Duration = Duration::from_millis(1);
/// Bytes a second. Less than USB 2 can do, so that the test needs less space. What counts is
/// how long things take, and a part of a file takes as long as it may at any speed.
const SPEED: u64 = 10_000_000;
const PHOTO: u64 = 5_000_000;
/// See `look` and `picture` of [`Slow`].
const USUAL: (Duration, Duration) = (Duration::from_millis(5), Duration::from_millis(30));
const SLUGGISH: (Duration, Duration) = (Duration::from_millis(20), Duration::from_millis(40));

#[derive(Default)]
struct Slow {
    /// Like the lock in `mtp-rs`: whoever holds it has the phone.
    phone: Arc<futures_util::lock::Mutex<()>>,
    waiting: AtomicUsize,
    thumbnails: AtomicUsize,
    video: u64,
    /// How long it takes to say what is known about a file, and to send its thumbnail.
    look: Duration,
    picture: Duration,
}

/// macOS sleeps longer than asked to, by a different amount each time.
fn sleep_until(end: Instant) {
    std::thread::sleep(
        end.saturating_duration_since(Instant::now())
            .saturating_sub(5 * MS),
    );
    while Instant::now() < end {
        std::hint::spin_loop();
    }
}

struct SlowPhone(Arc<Slow>);

impl Slow {
    async fn work(&self, time: Duration) {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let phone = self.phone.lock().await;
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        sleep_until(Instant::now() + time);
        drop(phone);
    }

    /// `OperationLock::let_waiting_calls_in` of `mtp-rs`.
    fn let_others_in(&self) {
        let is_quiet =
            || self.waiting.load(Ordering::SeqCst) == 0 && self.phone.try_lock().is_some();
        let start = Instant::now();
        let mut quiet = None;
        while start.elapsed() < 500 * MS {
            if !is_quiet() {
                quiet = None;
            } else if quiet.get_or_insert_with(Instant::now).elapsed() >= 3 * MS {
                return;
            }
            std::thread::sleep(MS);
        }
    }

    fn entry(&self, file: ObjectId) -> Entry {
        let (name, size) = match file.0 {
            0 => ("video".into(), self.video),
            id => (format!("{id}.jpg"), PHOTO),
        };
        Entry {
            name,
            kind: EntryKind::File { size },
            modified: Some(DATE),
        }
    }
}

struct SlowItems(Vec<Item>);

impl Items for SlowItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async { self.0.pop().map(Ok) })
    }
}

struct SlowCopy {
    phone: Arc<Slow>,
    position: u64,
    window: Option<(futures_util::lock::OwnedMutexGuard<()>, Instant, u32)>,
}

impl Contents for SlowCopy {
    fn size(&self) -> u64 {
        self.phone.video
    }

    fn modified(&self) -> Option<DateTime> {
        Some(DATE)
    }

    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, Error>>> {
        Box::pin(async {
            let len = (self.phone.video - self.position).min(SPEED / 100);
            if len == 0 {
                self.window = None;
                return None;
            }
            if self.window.is_none() {
                self.phone.let_others_in();
                let lock = Arc::clone(&self.phone.phone).lock_owned().await;
                // What each window costs.
                sleep_until(Instant::now() + 15 * MS);
                self.window = Some((lock, Instant::now(), 0));
            }
            self.position += len;
            self.window.take_if(|(_, start, pieces)| {
                // Counted from the start of the window, so that errors don't add up.
                *pieces += 1;
                sleep_until(*start + 10 * MS * *pieces);
                *pieces == 200
            });
            Some(Ok(vec![7; usize::try_from(len).unwrap()]))
        })
    }

    fn stop(&mut self) -> BoxFuture<'_, Result<(), Error>> {
        self.window = None;
        Box::pin(async { Ok(()) })
    }
}

impl Connection for SlowPhone {
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>> {
        Box::pin(async {
            Ok(vec![Storage {
                id: STORAGE,
                name: "Internal storage".into(),
                removable: false,
                capacity: 1 << 40,
                free: 1,
            }])
        })
    }

    fn list(
        &self,
        _: StorageId,
        _: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>> {
        Box::pin(async {
            // One request for each property.
            for _ in 0..6 {
                self.0.work(20 * MS).await;
            }
            let ids = (0..=300).map(ObjectId);
            let items = ids.map(|id| Item::Known(id, self.0.entry(id)));
            Ok(Box::new(SlowItems(items.collect())) as Box<dyn Items>)
        })
    }

    fn child(
        &self,
        _: StorageId,
        _: Option<ObjectId>,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Entry>, Error>> {
        Box::pin(async move {
            self.0.work(self.0.look).await;
            Ok(Some(self.0.entry(object)))
        })
    }

    fn read(
        &self,
        _: StorageId,
        _: ObjectId,
        _: u64,
        from: u64,
    ) -> BoxFuture<'_, Result<Option<Box<dyn Contents>>, Error>> {
        Box::pin(async move {
            Ok(Some(Box::new(SlowCopy {
                phone: Arc::clone(&self.0),
                position: from,
                window: None,
            }) as Box<dyn Contents>))
        })
    }

    fn thumbnail(
        &self,
        _: StorageId,
        file: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async move {
            self.0.work(self.0.picture).await;
            self.0.thumbnails.fetch_add(1, Ordering::SeqCst);
            Ok(Some(picture(file.0)))
        })
    }

    fn read_part(
        &self,
        _: StorageId,
        _: ObjectId,
        from: u64,
        len: u32,
    ) -> BoxFuture<'_, Result<Option<Part>, Error>> {
        Box::pin(async move {
            self.0.work(5 * MS).await;
            let len = u64::from(len).min(PHOTO - from);
            let time = Duration::from_secs(1) * u32::try_from(len / 1000).unwrap()
                / u32::try_from(SPEED / 1000).unwrap();
            self.0.work(15 * MS + time).await;
            Ok(Some(Part {
                bytes: vec![1; usize::try_from(len).unwrap()],
                size: PHOTO,
                modified: Some(DATE),
                timed: Some((len, time)),
            }))
        })
    }

    fn is_fast(&self) -> bool {
        false
    }

    fn send<'a>(
        &'a self,
        _: StorageId,
        _: Option<ObjectId>,
        _: &'a str,
        _: u64,
        _: Option<DateTime>,
    ) -> BoxFuture<'a, Result<Box<dyn Upload>, SendError>> {
        unreachable!()
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn release(&self) {}
}

impl Modify for SlowPhone {
    fn abilities(&self, _: StorageId) -> BoxFuture<'_, Result<Abilities, Error>> {
        unreachable!()
    }

    fn create_folder<'a>(
        &'a self,
        _: StorageId,
        _: Option<ObjectId>,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        unreachable!()
    }

    fn rename<'a>(
        &'a self,
        _: StorageId,
        _: ObjectId,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        unreachable!()
    }

    fn move_object(
        &self,
        _: StorageId,
        _: ObjectId,
        _: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        unreachable!()
    }

    fn delete(&self, _: StorageId, _: ObjectId) -> BoxFuture<'_, Result<Answer, Error>> {
        unreachable!()
    }
}

fn slow_phone(video: u64, (look, picture): (Duration, Duration)) -> (Arc<Slow>, Arc<Session>) {
    let slow = Arc::new(Slow {
        video,
        look,
        picture,
        ..Slow::default()
    });
    let phone = SlowPhone(Arc::clone(&slow));
    let session = Session::new(
        DeviceId::new("slow".into()),
        crate::transport::Address::Cable(0),
        Box::new(phone),
    );
    let session = Arc::new(session);
    block_on(async {
        session.storages().await.unwrap();
        let top = DevicePath::new("/").unwrap();
        let mut listing = session.list(STORAGE, &top).await.unwrap();
        while listing.next_page().await.unwrap().is_some() {}
    });
    (slow, session)
}

fn photo(id: u64) -> PreviewSource {
    PreviewSource {
        path: DevicePath::new(&format!("/{id}.jpg")).unwrap(),
        ..source("", PHOTO)
    }
}

type Look<'a> = dyn Fn(&Arc<Session>, &AtomicBool) + Sync + 'a;

/// Copies the video while `look` runs again and again, and returns how long the copy took.
fn copy(times: (Duration, Duration), look: Option<&Look<'_>>) -> (Duration, usize) {
    let (slow, session) = slow_phone(SPEED * 20, times);
    let mac = tempfile::tempdir().unwrap();
    let is_over = AtomicBool::new(false);
    let time = std::thread::scope(|scope| {
        if let Some(look) = look {
            scope.spawn(|| look(&session, &is_over));
        }
        let into = MacFolder::open(mac.path()).unwrap();
        let request = PullRequest {
            storage: STORAGE,
            path: &DevicePath::new("/video").unwrap(),
            into: &into,
            on_conflict: OnConflict::Skip,
        };
        let start = Instant::now();
        let report = block_on(session.pull(request, &Stop::new(), &mut |_: Progress| {}));
        let time = start.elapsed();
        is_over.store(true, Ordering::SeqCst);
        assert!(report.unwrap().is_complete());
        time
    });
    let copy = fs::read(mac.path().join("video")).unwrap();
    assert!(copy.len() as u64 == slow.video && copy.iter().all(|byte| *byte == 7));
    (time, slow.thumbnails.load(Ordering::SeqCst))
}

#[test]
#[ignore = "a measurement that takes more than a minute"]
fn what_previews_cost_a_copy() {
    let new = |folder: &Path| {
        Previews::with_settings(
            folder,
            Settings {
                reserve: 0,
                ..Settings::default()
            },
        )
    };
    let (alone, _) = copy(USUAL, None);
    println!("alone: {alone:.2?}");
    let report = |name: &str, (time, thumbnails): (Duration, usize), first: &[Duration]| {
        let share = 100.0 * (time.as_secs_f64() / alone.as_secs_f64() - 1.0);
        println!("{name}: {time:.2?}, {share:.1}% longer, {thumbnails} thumbnails");
        let longest = first.iter().max();
        println!("  longest wait for one: {longest:.2?}");
        share
    };

    // A list with 300 photos on the screen.
    let list: &Look<'_> = &|session, is_over| {
        let cache = tempfile::tempdir().unwrap();
        let previews = new(cache.path());
        let requests: Vec<_> = (1..=300)
            .map(|id| previews.request(session, photo(id), Wanted::Thumbnail))
            .collect();
        while !is_over.load(Ordering::SeqCst) {
            std::thread::sleep(10 * MS);
        }
        drop(requests);
    };
    let share = report("300 photos in a list", copy(USUAL, Some(list)), &[]);
    let sluggish = copy(SLUGGISH, Some(list));
    let slow = report("the same with a phone that takes longer", sluggish, &[]);
    assert!(share < 10.0 && slow < 10.0);

    // The user stops at one photo after another until it is there, thumbnail and whole file.
    let waits = Mutex::new(Vec::new());
    let one = copy(
        USUAL,
        Some(&|session, is_over| {
            let cache = tempfile::tempdir().unwrap();
            let previews = new(cache.path());
            for id in 1.. {
                let start = Instant::now();
                let request = previews.request(session, photo(id), Wanted::Best);
                while !is_over.load(Ordering::SeqCst) && request.snapshot().preview.is_none() {
                    std::thread::sleep(MS);
                }
                if is_over.load(Ordering::SeqCst) {
                    return;
                }
                lock(&waits).push(start.elapsed());
                while !is_over.load(Ordering::SeqCst) && !request.snapshot().state.is_final() {
                    std::thread::sleep(MS);
                }
            }
        }),
    );
    assert!(report("one photo after another", one, &lock(&waits)) < 10.0);

    // Without a copy: a folder that is opened while a large preview is loaded.
    let (_, session) = slow_phone(1, USUAL);
    let cache = tempfile::tempdir().unwrap();
    let previews = new(cache.path());
    let list = || {
        let start = Instant::now();
        let top = DevicePath::new("/").unwrap();
        block_on(session.list(STORAGE, &top)).unwrap();
        start.elapsed()
    };
    let alone = list();
    let _requests: Vec<_> = (1..=20)
        .map(|id| previews.request(&session, photo(id), Wanted::Best))
        .collect();
    std::thread::sleep(400 * MS);
    let times: Vec<_> = (0..5).map(|_| list()).collect();
    println!("a folder alone: {alone:.2?}, during previews: {times:.2?}");
}
