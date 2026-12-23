// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Does what users do in random order, and then looks for the contents of every file.
//!
//! All originals have different contents but the same size and date, so nothing but the
//! guard tells them apart. Whatever a user has put into a target may be replaced, but no
//! original and no copy. The numbers are the same in each run of the tests. `RUNS` in the
//! environment asks for more than usual, and `FIRST` says where to begin.

use std::iter;
use std::sync::atomic::AtomicBool;

use super::*;

/// Few names, so that they are taken all the time.
const FILE_NAMES: [&str; 3] = ["a.jpg", "A.jpg", "b.jpg"];

/// Numbers that look random, by Steele and Vigna's `SplitMix64`.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, end: usize) -> usize {
        usize::try_from(self.next() % end as u64).unwrap()
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<T: Clone>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())].clone())
    }
}

/// Makes two phones work at the same time: one that wants to use a folder waits until the
/// other one has done some work, if there is any.
#[derive(Default)]
struct Overlap {
    is_wanted: AtomicBool,
    is_waiting: AtomicBool,
    count: AtomicUsize,
}

impl Overlap {
    fn meet(&self) {
        let count = self.count.fetch_add(1, Ordering::SeqCst);
        let is_wanted = || self.is_wanted.load(Ordering::SeqCst);
        if !is_wanted() || self.is_waiting.swap(true, Ordering::SeqCst) {
            return;
        }
        let start = Instant::now();
        while is_wanted()
            && self.count.load(Ordering::SeqCst) < count + 6
            && start.elapsed() < Duration::from_millis(20)
        {
            thread::yield_now();
        }
        self.is_waiting.store(false, Ordering::SeqCst);
    }
}

struct Run {
    world: World,
    overlap: Arc<Overlap>,
    queue: Option<Queue>,
    random: Random,
    /// Contents that have to be somewhere.
    expected: Vec<Vec<u8>>,
    /// Files, objects and folders made so far.
    count: u64,
    /// After this, a new "Replace" says that the user knows better than the queue.
    was_damaged: bool,
    log: Vec<String>,
}

impl Run {
    fn new(seed: u64) -> Self {
        let mut world = World::with_phones(2);
        let overlap = Arc::new(Overlap::default());
        let shared = Arc::clone(&overlap);
        world.on_access = Some(Arc::new(move || shared.meet()));
        let queue = world.open();
        // As long as this one waits, no copy may be forgotten.
        let waiting = Route::ToDevice {
            original: world.mac("none"),
            into: device_path("/"),
        };
        let device = DeviceId::new("nobody".into());
        let operation = NewOperation {
            device,
            ..copy_all(vec![waiting])
        };
        queue.add(operation).unwrap();
        fs::create_dir(world.mac("T")).unwrap();
        Self {
            world,
            overlap,
            queue: Some(queue),
            random: Random(seed),
            expected: Vec::new(),
            count: 100,
            was_damaged: false,
            log: Vec::new(),
        }
    }

    fn queue(&self) -> &Queue {
        self.queue.as_ref().unwrap()
    }

    fn new_contents(&mut self) -> Vec<u8> {
        self.count += 1;
        let number = self.count.to_le_bytes();
        number.iter().copied().cycle().take(1600).collect()
    }

    /// Waits until everything that can happen now is over.
    fn settle(&self) {
        let queue = self.queue();
        queue
            .0
            .board()
            .update_devices(self.world.devices().as_ref());
        queue.0.alarm.ring();
        queue.wait_until_idle();
    }

    fn transfers(&self, is_wanted: impl Fn(TransferState) -> bool) -> Vec<TransferId> {
        let snapshot = self.queue().wait_for(|_| true);
        let transfers = snapshot.transfers.iter().skip(1);
        let wanted = transfers.filter(|transfer| is_wanted(transfer.state));
        wanted.map(|transfer| transfer.id).collect()
    }

    fn check(&self, seed: u64) {
        let mut files: Vec<_> = self.world.mac_files().into_values().collect();
        for phone in &self.world.phones {
            files.extend(phone_files(&phone.state()).into_values());
        }
        for expected in &self.expected {
            assert!(
                files.contains(expected),
                "run {seed} lost file {} after {:#?}",
                expected[0],
                self.log
            );
        }
    }

    /// A new original on a phone or the Mac, and its transfer to a target that all share.
    fn new_item(&mut self, phone: usize, to_device: bool) -> Route {
        let contents = self.new_contents();
        self.expected.push(contents.clone());
        let name = self.random.pick(&FILE_NAMES).unwrap();
        let number = self.count;
        if to_device {
            self.world
                .write(&format!("from-{number}/{name}"), &contents);
            return self.world.to_device(&format!("from-{number}/{name}"));
        }
        let mut state = self.world.phones[phone].state();
        let folder = 1_000_000 + number;
        let item = fake_folder(folder, &format!("from-{number}"));
        state.folders.get_mut(&Some(1)).unwrap().push(item);
        state.put(
            Some(folder),
            2_000_000 + number,
            name,
            Some(DATE),
            &contents,
        );
        Route::ToMac {
            original: device_path(&format!("/DCIM/from-{number}/{name}")),
            kind: EntryKind::File { size: 1600 },
            modified: Some(DATE),
            into: self.world.mac("T"),
        }
    }

    fn add(&mut self) {
        let phone = self.random.below(2);
        let to_device = self.random.chance(40);
        let pauses = self.random.chance(40);
        self.add_to(phone, to_device, pauses);
    }

    /// Both phones continue at the same time after a restart.
    fn continue_both(&mut self) {
        self.settle();
        for phone in [0, 0, 1, 1] {
            self.add_to(phone, false, true);
        }
        self.restart(false);
        self.overlap.is_wanted.store(true, Ordering::SeqCst);
        self.resume();
        self.settle();
        self.overlap.is_wanted.store(false, Ordering::SeqCst);
    }

    fn resume(&mut self) {
        let ids = self.transfers(|state| state == TransferState::Paused);
        self.log.push("resume".into());
        self.queue().resume(&ids);
    }

    fn add_to(&mut self, phone: usize, to_device: bool, pauses: bool) {
        let count = 1 + self.random.below(2);
        let items = (0..count).map(|_| self.new_item(phone, to_device));
        let items = items.collect();
        let mut on_conflict = [None, Some(OnConflict::Replace)][self.random.below(2)];
        if self.was_damaged {
            on_conflict = None;
        }
        self.log
            .push(format!("add {phone} {on_conflict:?} {items:?}"));
        let operation = NewOperation {
            device: id(phone),
            moves: self.random.chance(80),
            on_conflict,
            ..copy_all(items)
        };
        self.queue().add(operation).unwrap();
        // Then it waits until something else has happened.
        if pauses {
            let ids = self.transfers(|_| true);
            self.queue().pause(&ids[ids.len() - count..]);
            self.log.push("which is paused".into());
        }
    }

    fn answer(&mut self) {
        for id in self.transfers(|state| state == TransferState::Asking) {
            let answer = match self.random.below(10) {
                0 => OnConflict::Skip,
                1 => OnConflict::KeepBoth,
                2 | 3 => continue,
                _ if self.was_damaged => OnConflict::Skip,
                _ => OnConflict::Replace,
            };
            self.log.push(format!("answer {id:?} {answer:?}"));
            self.queue().decide(&[id], answer);
        }
    }

    fn restart(&mut self, damages: bool) {
        self.log.push(format!("restart, damaged: {damages}"));
        // Some of them go on, others are paused.
        self.queue.take().unwrap().end();
        if damages {
            let text = fs::read_to_string(self.world.queue_file()).unwrap();
            let is_file = |line: &str| line.get(17..).is_some_and(|r| r.starts_with(r#"{"File":"#));
            if text.lines().any(is_file) {
                super::replace::damage(&self.world, |record| record.starts_with(r#"{"File":"#));
                self.was_damaged = true;
            }
        }
        self.queue = Some(self.world.open());
    }

    /// The phone is unplugged and comes back with new numbers.
    fn reconnect(&mut self, phone: usize) {
        self.log.push(format!("reconnect {phone}"));
        self.count += 1;
        let world = &self.world;
        let state = || world.phones[phone].state();
        state().broken = true;
        world.source.remove(&id(phone));
        block_on(async {
            if let (Some(session), _) = world.manager.opened(&id(phone)).await {
                let _ = session.storages().await;
            }
        });
        {
            let mut state = state();
            state.storage = Some(crate::StorageId(self.count));
            let state = &mut *state;
            for item in state.folders.values_mut().flatten() {
                if let Item::Known(id, entry) = item
                    && entry.kind != EntryKind::Folder
                {
                    self.count += 1;
                    let contents = state.contents.remove(&id.0).unwrap();
                    id.0 = 3_000_000 + self.count;
                    state.contents.insert(id.0, contents);
                }
            }
        }
        world.connect(phone);
    }

    /// Changes or adds something in the folder on the Mac that is a target.
    fn use_folder(&mut self) {
        let folder = self.world.mac("T");
        let mut files = BTreeMap::new();
        read_folder(&folder, "", &mut files);
        let files: Vec<_> = files.into_iter().collect();
        let contents = self.new_contents();
        if let Some((name, old)) = self.random.pick(&files) {
            let index = self.expected.iter().position(|expected| *expected == old);
            if self.random.chance(30) {
                self.log.push(format!("delete {name}"));
                fs::remove_file(folder.join(&name)).unwrap();
                index.map(|index| self.expected.swap_remove(index));
                return;
            }
            self.log.push(format!("edit {name}"));
            fs::write(folder.join("new"), &contents).unwrap();
            fs::rename(folder.join("new"), folder.join(&name)).unwrap();
            if let Some(index) = index {
                self.expected[index] = contents;
            }
        } else {
            let name = self.random.pick(&FILE_NAMES).unwrap();
            self.log.push(format!("create {name}"));
            fs::write(folder.join(name), &contents).unwrap();
        }
    }

    fn act(&mut self) {
        match self.random.below(100) {
            0..35 => self.add(),
            35..55 => self.answer(),
            55..60 => self.resume(),
            60..65 => self.continue_both(),
            65..73 => {
                let ids = self.transfers(TransferState::is_finished);
                self.log.push("clear".into());
                self.queue().clear(&ids);
            }
            73..80 => self.restart(false),
            80..82 => self.restart(true),
            action => {
                // The user doesn't touch what is just being copied.
                self.settle();
                match action {
                    82..87 => {
                        let phone = self.random.below(2);
                        self.reconnect(phone);
                    }
                    87..92 => {
                        self.log.push("reconnect the drive".into());
                        self.world.hooks.drives.fetch_add(1000, Ordering::Release);
                    }
                    _ => self.use_folder(),
                }
            }
        }
    }
}

/// Returns how many transfers were done.
fn run(seed: u64) -> usize {
    let mut run = Run::new(seed);
    for _ in 0..25 {
        run.act();
        if run.random.chance(50) {
            run.settle();
            run.check(seed);
        }
    }
    // Everything that waits gets its chance to do harm.
    for _ in 0..3 {
        run.resume();
        run.settle();
        run.answer();
        run.settle();
    }
    let done = run.transfers(|state| state == TransferState::Done);
    run.queue.take().unwrap().end();
    run.check(seed);
    done.len()
}

#[test]
fn no_file_is_lost_whatever_the_user_does() {
    let number = |name| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let first = number("FIRST").unwrap_or(0);
    let seeds = first..first + number("RUNS").unwrap_or(60);
    let next = Mutex::new(seeds);
    let take = || next.lock().unwrap().next();
    // The first loss ends its thread, and the others go on with the rest.
    let work = || iter::from_fn(take).map(run).sum::<usize>();
    let done: usize = thread::scope(|scope| {
        let threads = [(); 4].map(|()| scope.spawn(work));
        threads.map(|thread| thread.join().unwrap()).iter().sum()
    });
    assert!(done > 0, "nothing was copied");
}
