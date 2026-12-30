// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Importing photos through the queue. A photo may only count as imported if its copy is on
//! the Mac.

use std::collections::BTreeSet;

use super::super::journal::Journal;
use super::super::record::Record;
use super::random::Random;
use super::*;
use crate::follow::{Stamp, Temporary};
use crate::import::{ImportResult, ImportTarget, Photo, Place};
use crate::{KeptReason, MacFolder, Stop};

fn day(number: u8) -> DateTime {
    DateTime {
        day: number,
        ..DATE
    }
}

impl World {
    fn history(&self) -> ImportHistory {
        ImportHistory::new(self.files.path())
    }

    /// Puts photos with these numbers on the phone.
    fn put_photos(&self, numbers: std::ops::RangeInclusive<u8>) {
        for number in numbers {
            let (id, name) = (100 + u64::from(number), format!("{number:02}.jpg"));
            let date = Some(day(number));
            self.state().put(CAMERA, id, &name, date, &contents(number));
        }
    }

    fn find(&self, queue: &Queue) -> ImportPlan {
        let session = block_on(self.manager.open(&id(0))).unwrap();
        let stop = Stop::new();
        let plan = queue.find_new_photos(&session, Some("Fake"), &stop);
        block_on(plan).unwrap()
    }

    /// The phone goes away for a moment.
    fn reconnect(&self) {
        self.state().broken = true;
        self.source.remove(&id(0));
        block_on(async {
            if let (Some(session), _) = self.manager.opened(&id(0)).await {
                let _ = session.storages().await;
            }
        });
        self.connect(0);
    }

    fn options(&self) -> NewImport {
        NewImport {
            into: self.mac(""),
            by_day: false,
            delete_originals: false,
        }
    }

    /// Imports with the `freight` command, which has the phone for itself meanwhile.
    fn import_in_terminal(&self) -> Vec<ImportResult> {
        let session = block_on(self.manager.open(&id(0))).unwrap();
        let (history, stop) = (self.history(), Stop::new());
        let into = MacFolder::open(&self.mac("")).unwrap();
        let import = async {
            let plan = history.find_new(&session, Some("Fake"), &stop).await?;
            let target = ImportTarget {
                into: &into,
                by_day: false,
            };
            let mut progress = |_: crate::Progress| {};
            session
                .import(&plan, target, &history, &stop, &mut progress)
                .await
        };
        let files = block_on(import).map_or_else(|_| Vec::new(), |report| report.files);
        files.into_iter().map(|file| file.result).collect()
    }
}

fn names(plan: &ImportPlan) -> Vec<String> {
    let names = plan.items().iter();
    names
        .map(|item| item.path.split().unwrap().1.to_owned())
        .collect()
}

const NONE: [&str; 0] = [];

/// Imports ten photos. The fifth one fails.
fn import_ten(world: &World, queue: &Queue) {
    world.put_photos(1..=10);
    // Something else has the place of its folder, so it can't be copied.
    fs::write(world.mac("2026-07-05"), "in the way").unwrap();
    let import = NewImport {
        by_day: true,
        ..world.options()
    };
    let plan = world.find(queue);
    assert_eq!(plan.photos(), 10);
    queue.import(&plan, &import).unwrap();
    queue.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
    queue.wait_until_remembered();
}

#[test]
fn only_the_photo_that_failed_is_offered_again() {
    let world = World::new();
    let queue = world.open();
    import_ten(&world, &queue);
    let snapshot = queue.wait_for(|_| true);
    let is_failed = |t: &&Transfer| t.state == TransferState::Failed;
    let failed: Vec<_> = snapshot.transfers.iter().filter(is_failed).collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].outcome.error, Some(TransferError::NameTaken));
    let plan = world.find(&queue);
    assert_eq!((names(&plan), plan.imported()), (vec!["05.jpg".into()], 9));

    fs::remove_file(world.mac("2026-07-05")).unwrap();
    let import = NewImport {
        by_day: true,
        ..world.options()
    };
    queue.import(&plan, &import).unwrap();
    queue.wait_for(|s| s.transfers.last().unwrap().state == TransferState::Done);
    assert_eq!(names(&world.find(&queue)), NONE);
    // The user tries the old one again too. It is there already.
    queue.retry(&[failed[0].id]);
    queue.wait_for_all(TransferState::Done);
    assert_eq!(world.mac_files().len(), 10);
    assert_eq!(world.mac_files()["2026-07-05/05.jpg"], contents(5));
    queue.end();
}

#[test]
fn a_cleared_list_or_a_restart_changes_nothing() {
    let world = World::new();
    let queue = world.open();
    import_ten(&world, &queue);
    queue.clear(&queue.ids());
    assert_eq!(names(&world.find(&queue)), ["05.jpg"]);
    queue.end();
    let queue = world.open();
    assert_eq!(queue.wait_for(|_| true).transfers, []);
    assert_eq!(names(&world.find(&queue)), ["05.jpg"]);
    // The terminal app has the same history.
    fs::remove_file(world.mac("2026-07-05")).unwrap();
    assert_eq!(world.import_in_terminal().len(), 1);
    assert_eq!(names(&world.find(&queue)), NONE);
    queue.end();
}

/// The list is cleared while the history can't be written, and then the app is killed.
#[test]
fn a_photo_is_remembered_later_if_that_does_not_work_at_once() {
    let world = World::new();
    world.put_photos(1..=5);
    let queue = world.open();
    // A folder can't be opened as the file.
    let path = world.history().path();
    fs::create_dir_all(&path).unwrap();
    assert!(world.history().check_writable().is_err());
    // Without the history nobody can find out what is new, so this was planned before.
    fs::rename(&path, world.mac("blocker")).unwrap();
    let plan = world.find(&queue);
    fs::rename(world.mac("blocker"), &path).unwrap();
    let options = world.options();
    queue.import(&plan, &options).unwrap();
    queue.wait_for_all(TransferState::Done);
    queue.clear(&queue.ids());
    assert_eq!(queue.wait_for(|_| true).transfers, []);
    assert_eq!(queue.0.board().all_unremembered(10).len(), 5);

    fs::remove_dir(&path).unwrap();
    // The queue knows those that the history doesn't know yet. From here on, it may add them.
    assert_eq!(names(&world.find(&queue)), NONE);
    queue.end();
    let queue = world.open();
    let place = Place::new(&id(0), Some(&"Fake".into()), &storage());
    let photos = [1, 2, 3, 4, 5].map(|number| {
        let path = format!("/DCIM/Camera/{number:02}.jpg");
        Photo::new(path, contents(number).len() as u64, Some(day(number)))
    });
    let photos = photos.map(|photo| (&place, photo));
    let start = Instant::now();
    while world.history().contains(&photos).unwrap().0 != [true; 5] {
        assert!(start.elapsed() < LIMIT);
        thread::yield_now();
    }
    queue.end();
    // Only then the queue has forgotten them.
    world.open().end();
    let file = fs::read_to_string(world.queue_file()).unwrap();
    assert!(!file.contains(".jpg"), "{file}");
}

#[test]
fn an_import_that_is_too_large_for_the_file_is_refused() {
    let world = World::new();
    world.put_photos(1..=9);
    let queue = world.open();
    world.source.remove(&id(0));
    let plan = world.find(&queue);
    let import = world.options();
    // The second time they fit, but not what has to be noted about them later.
    for size in [5_000, 12_000] {
        queue.0.board().limit_file(size);
        assert_eq!(queue.import(&plan, &import), Err(AddError::NotSaved));
        let file = fs::metadata(world.queue_file()).unwrap();
        assert!(file.len() < 1_000, "{file:?}");
    }
    assert_eq!(names(&world.find(&queue)).len(), 9);
    queue.end();
    let queue = world.open();
    assert_eq!(queue.damaged_file(), None);
    assert_eq!(world.find(&queue).waiting(), 0);
    queue.import(&plan, &import).unwrap();
    queue.end();
}

/// The card can have a photo with the same path, size and date as the phone.
#[test]
fn a_photo_on_another_storage_is_not_waiting() {
    let world = World::new();
    world.put_photos(1..=1);
    let queue = world.open();
    world.source.remove(&id(0));
    let plan = world.find(&queue);
    queue.import(&plan, &world.options()).unwrap();
    let waiting = queue.0.board().waiting_imports(&id(0));
    let item = &plan.items()[0];
    assert!(waiting.contains(&storage(), item));
    let name = "SD card".into();
    let others = [
        Storage { name, ..storage() },
        Storage {
            removable: true,
            ..storage()
        },
        Storage {
            capacity: 3,
            ..storage()
        },
    ];
    for other in others {
        assert!(!waiting.contains(&other, item), "{other:?}");
    }
    queue.end();
}

#[test]
fn what_is_waiting_is_not_offered_and_never_added_twice() {
    let world = World::new();
    world.put_photos(1..=3);
    let queue = world.open();
    world.source.remove(&id(0));
    let plan = world.find(&queue);
    let import = world.options();
    assert_eq!(queue.import(&plan, &import).unwrap().len(), 1);
    assert_eq!(queue.import(&plan, &import), Ok(vec![]));
    let ids = queue.wait_for(|s| s.transfers.len() == 3);
    let ids: Vec<_> = ids.transfers.iter().map(|t| t.id).collect();
    queue.pause(&ids[..1]);
    let again = world.find(&queue);
    assert_eq!((again.items().len(), again.waiting()), (0, 3));
    // Nobody will copy a canceled one.
    queue.cancel(&ids[2..]);
    assert_eq!(names(&world.find(&queue)), ["03.jpg"]);

    // Meanwhile the terminal app imports everything.
    assert_eq!(world.import_in_terminal().len(), 3);
    world.report(0, true);
    queue.resume(&ids);
    let snapshot = queue.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
    let outcome = &snapshot.transfers[0].outcome;
    assert_eq!((outcome.copied, outcome.skipped), (0, 1));
    assert_eq!(world.mac_files().len(), 3);
    queue.end();
}

#[test]
fn an_original_is_only_deleted_after_its_copy_was_checked() {
    let world = World::new();
    world.put_photos(1..=3);
    let queue = world.open();
    let import = NewImport {
        delete_originals: true,
        ..world.options()
    };
    // The second one changes while it is read, and the third is edited right after that.
    world.state().on_read = Some(Box::new(|state, _| {
        if state.reads.len() == 2 {
            state.put(CAMERA, 102, "02.jpg", Some(day(12)), &contents(22));
        }
    }));
    queue.import(&world.find(&queue), &import).unwrap();
    let snapshot = queue.wait_for(|s| s.transfers.iter().all(|t| t.state.is_finished()));
    let states: Vec<_> = snapshot.transfers.iter().map(|t| t.state).collect();
    let (done, failed) = (TransferState::Done, TransferState::Failed);
    assert_eq!(states, [done, failed, done]);
    assert_eq!(
        world.phone_files(),
        map([("/DCIM/Camera/02.jpg", contents(22))])
    );
    assert_eq!(names(&world.find(&queue)), ["02.jpg"]);
    queue.end();
}

/// It goes through the same checks as every other move.
#[test]
fn an_original_that_changed_after_the_copy_stays_and_is_offered() {
    let mut world = World::new();
    world.put_photos(1..=1);
    let phone = world.phones[0].clone();
    world.hooks.on_step = Some(Arc::new(move |step| {
        if step == "the copy has its name" {
            let mut state = phone.state();
            state.put(CAMERA, 101, "01.jpg", Some(day(2)), &contents(2));
        }
    }));
    let queue = world.open();
    let import = NewImport {
        delete_originals: true,
        ..world.options()
    };
    queue.import(&world.find(&queue), &import).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Done));
    assert_eq!(
        transfer.outcome.kept_originals[0].reason,
        KeptReason::Changed
    );
    assert_eq!(world.phone_files().into_values().next(), Some(contents(2)));
    assert_eq!(names(&world.find(&queue)), ["01.jpg"]);
    queue.end();
}

#[test]
fn a_folder_for_a_day_is_never_made_in_another_place() {
    let world = World::new();
    world.put_photos(1..=1);
    let queue = world.open();
    let import = NewImport {
        into: world.mac("drive"),
        by_day: true,
        delete_originals: true,
    };
    queue.import(&world.find(&queue), &import).unwrap();
    let transfer = one(queue.wait_for_all(TransferState::Failed));
    assert_eq!(transfer.outcome.error, Some(TransferError::TargetMissing));
    assert!(!world.mac("drive").exists());

    fs::create_dir(world.mac("drive")).unwrap();
    queue.retry(&[transfer.id]);
    queue.wait_for_all(TransferState::Done);
    assert_eq!(
        world.mac_files(),
        map([("drive/2026-07-01/01.jpg", contents(1))])
    );
    assert!(
        world.phone_files().is_empty(),
        "{:?}",
        world.phone_files().keys()
    );
    queue.end();
}

#[test]
fn a_target_that_is_not_a_full_path_is_refused() {
    let world = World::new();
    world.put_photos(1..=1);
    let queue = world.open();
    let plan = world.find(&queue);
    for (into, delete_originals) in [("Pictures".into(), false), (world.mac("passage"), true)] {
        let import = NewImport {
            into,
            by_day: true,
            delete_originals,
        };
        assert_eq!(queue.import(&plan, &import), Err(AddError::InvalidPath));
    }
    assert_eq!(names(&world.find(&queue)), ["01.jpg"]);
    queue.end();
}

/// The app was killed when the copy had its name. Whatever has that name after the restart is
/// only taken for the copy if it is that.
#[test]
fn a_photo_is_not_remembered_because_of_another_file() {
    for is_other in [false, true] {
        let mut world = World::new();
        world.put_photos(1..=1);
        let picture = Arc::new(Mutex::new(Vec::new()));
        let (file, shared) = (world.queue_file(), Arc::clone(&picture));
        world.hooks.on_step = Some(Arc::new(move |step| {
            if step == "the copy has its name" {
                *shared.lock().unwrap() = fs::read(&file).unwrap();
            }
        }));
        let queue = world.open();
        queue.import(&world.find(&queue), &world.options()).unwrap();
        queue.wait_for_all(TransferState::Done);
        queue.end();
        world.hooks.on_step = None;
        fs::write(world.queue_file(), &*picture.lock().unwrap()).unwrap();
        fs::remove_file(world.history().path()).unwrap();
        let other = vec![7; contents(1).len()];
        if is_other {
            let path = world.mac("01.jpg");
            let date = fs::metadata(&path).unwrap().modified().unwrap();
            fs::write(world.mac("new"), &other).unwrap();
            let file = fs::File::options().write(true).open(world.mac("new"));
            file.unwrap().set_modified(date).unwrap();
            fs::rename(world.mac("new"), path).unwrap();
        }

        let queue = world.open();
        queue.wait_for_all(TransferState::Done);
        let expected = if is_other {
            map([("01 2.jpg", contents(1)), ("01.jpg", other)])
        } else {
            map([("01.jpg", contents(1))])
        };
        assert_eq!(world.mac_files(), expected);
        queue.wait_until_idle();
        assert_eq!(names(&world.find(&queue)), NONE);
        queue.end();
    }
}

/// Two photos have the same mark, and the phone goes away between the first look at one of
/// them and its copy. So the queue looks at it again.
#[test]
fn a_photo_is_not_remembered_because_of_an_equal_mark() {
    let world = World::new();
    super::replace::put_equal_photos(&world);
    let queue = world.open();
    let plan = world.find(&queue);
    queue.end();
    world.source.remove(&id(0));
    let queue = world.open();
    queue.import(&plan, &world.options()).unwrap();
    queue.wait_for(|snapshot| snapshot.transfers.len() == 2);
    queue.pause(&queue.ids());
    let find = |folder: &str| {
        let original = device_path(&format!("/DCIM/{folder}/a.jpg"));
        let snapshot = queue.wait_for_all(TransferState::Paused);
        let mut transfers = snapshot.iter();
        let is_it =
            |t: &&Transfer| matches!(&*t.route, Route::ToMac { original: o, .. } if *o == original);
        transfers.find(is_it).unwrap().id
    };
    let ids = [find("Camera"), find("Other")];
    queue.end();
    super::replace::add_equal_marks(&world, ids);

    // The first look at a single photo reads no folder. A new session knows none yet.
    world.reconnect();
    world.source.remove(&id(0));
    world.state().list_error = Some(Error::Disconnected);
    let queue = world.open();
    queue.resume(&ids[..1]);
    world.report(0, true);
    let start = Instant::now();
    while !world.state().broken {
        assert!(start.elapsed() < LIMIT, "nothing was copied");
        thread::yield_now();
    }
    world.source.remove(&id(0));
    queue.wait_until_idle();
    world.state().list_error = None;
    world.reconnect();
    let transfer = queue.wait_for_answer(ids[0]);
    assert_eq!(transfer.state, TransferState::Done);
    assert_eq!(one(queue.copies(ids[0])).copy, "a 2.jpg");
    assert_eq!(world.mac_files()["a 2.jpg"], vec![7; contents(9).len()]);
    queue.end();
}

/// Queues saved before there were imports, and before complete copies had marks.
#[test]
fn older_versions_of_the_file_are_still_read() {
    (1..=4).for_each(read_older_version);
}

fn read_older_version(version: u32) {
    let world = World::new();
    world.put_photos(1..=1);
    let queue = world.open();
    world.source.remove(&id(0));
    let Route::ToMac { into, .. } = world.camera_to_mac() else {
        panic!("not to the Mac");
    };
    assert_eq!(into, world.mac(""));
    queue.add(copy_all(vec![world.camera_to_mac()])).unwrap();
    queue.end();
    let file = fs::read_to_string(world.queue_file()).unwrap();
    let old = file.lines().map(|line| {
        let Some((_, json)) = line.split_once(' ').filter(|_| !line.starts_with('{')) else {
            return line.replace("\"version\":5", &format!("\"version\":{version}")) + "\n";
        };
        let mut json = json.to_owned();
        if version == 1 {
            json = json.replace(",\"import\":null", "");
        }
        // They came with version 5.
        for (new, count) in [(",\"shares\":\"AllFiles\"", 1), (",\"not_shared\":0", 1)] {
            if json.contains("\"route\"") {
                assert_eq!(json.matches(new).count(), count, "{json}");
            }
            json = json.replace(new, "");
        }
        let hash = crate::device::stable_hash(&json);
        format!("{hash:016x} {json}\n")
    });
    let old: String = old.collect();
    assert!(old.contains(&format!("\"version\":{version}")));
    assert_eq!(old.contains("import"), version >= 2);
    fs::write(world.queue_file(), old).unwrap();
    let queue = world.open();
    assert_eq!(queue.damaged_file(), None);
    world.report(0, true);
    queue.wait_for_all(TransferState::Done);
    assert_eq!(world.mac_files()["Camera/01.jpg"], contents(1));
    queue.end();
}

/// Names that a camera uses again after a reset.
const NAMES: [&str; 4] = ["IMG_1.jpg", "IMG_1.dng", "IMG_2.jpg", "VID_1.mp4"];

/// `/DCIM/Camera` and `/DCIM/100ANDRO`.
const FOLDERS: [u64; 2] = [2, 3];

struct Run {
    world: World,
    queue: Option<Queue>,
    random: Random,
    /// The crash happens after so many steps. 0 is never.
    steps_left: Arc<AtomicUsize>,
    /// Everything that was on the phone and that the user hasn't deleted there.
    expected: BTreeSet<Vec<u8>>,
    count: u32,
    /// Where photos with the same size and date have been.
    twins: BTreeSet<(u64, &'static str)>,
    /// A photo can be there twice after a crash, but not otherwise.
    may_have_twins: bool,
    log: Vec<String>,
}

impl Run {
    fn new(seed: u64) -> Self {
        let mut world = World::new();
        {
            let mut state = world.state();
            let folders = vec![fake_folder(2, "Camera"), fake_folder(3, "100ANDRO")];
            state.folders.insert(Some(1), folders);
            state.folders.insert(Some(3), Vec::new());
        }
        let steps_left = Arc::new(AtomicUsize::new(0));
        let (left, is_dead) = (Arc::clone(&steps_left), Arc::clone(&world.hooks.is_full));
        let phone = world.phones[0].clone();
        world.hooks.on_step = Some(Arc::new(move |_| {
            let less = |left: usize| left.checked_sub(1);
            if left.try_update(Ordering::SeqCst, Ordering::SeqCst, less) == Ok(1) {
                // From now on, nothing is noted and the phone does nothing.
                is_dead.store(true, Ordering::SeqCst);
                phone.state().broken = true;
            }
        }));
        let queue = Some(world.open());
        Self {
            world,
            queue,
            random: Random(seed),
            steps_left,
            expected: BTreeSet::new(),
            count: 0,
            twins: BTreeSet::new(),
            may_have_twins: false,
            log: Vec::new(),
        }
    }

    fn queue(&self) -> &Queue {
        self.queue.as_ref().unwrap()
    }

    fn settle(&self) {
        let queue = self.queue();
        let devices = self.world.devices();
        queue.0.board().update_devices(devices.as_ref());
        queue.0.alarm.ring();
        queue.wait_until_idle();
    }

    /// The user takes a photo. It can get the name of an earlier one, and with that its size
    /// or its date. It gets both only if the earlier one was in the other folder.
    fn take_photo(&mut self) {
        self.count += 1;
        let folder = self.random.pick(&FOLDERS).unwrap();
        let name = self.random.pick(&NAMES).unwrap();
        let is_twin = self.random.chance(30) && self.twins.insert((folder, name));
        let has_same_date = is_twin || self.random.chance(30);
        let size = 1600
            + if has_same_date && !is_twin {
                self.count as usize
            } else {
                0
            };
        let number = self.count.to_le_bytes();
        let contents: Vec<_> = number.iter().copied().cycle().take(size).collect();
        let date = DateTime {
            minute: u8::try_from(self.count / 60).unwrap(),
            second: u8::try_from(self.count % 60).unwrap(),
            ..DATE
        };
        let date = if has_same_date { DATE } else { date };
        let folder_name = if folder == 2 { "Camera" } else { "100ANDRO" };
        let path = format!("/DCIM/{folder_name}/{name}");
        self.log.push(format!("photo {} is {path}", self.count));
        // It is the user who deletes the one that had this name.
        let old = self.world.phone_files().remove(&path);
        if old.is_some() {
            // Otherwise a copy could be complete just after they have looked.
            self.settle();
        }
        let mut state = self.world.state();
        let items = state.folders.get_mut(&Some(folder)).unwrap();
        items.retain(|item| !matches!(item, Item::Known(_, entry) if entry.name == name));
        let object = 1000 + u64::from(self.count);
        state.put(Some(folder), object, name, Some(date), &contents);
        drop(state);
        let copies = self.world.mac_files();
        if let Some(old) = old
            && !copies
                .iter()
                .any(|(path, copy)| !path.contains(".ferry-") && *copy == old)
        {
            self.expected.remove(&old);
        }
        self.expected.insert(contents);
    }

    /// The stand-in for the phone can't be asked anything while it copies. A real session
    /// waits.
    fn find(&self) -> ImportPlan {
        self.settle();
        self.world.find(self.queue())
    }

    fn import(&mut self, plan: &ImportPlan) {
        let import = NewImport {
            by_day: self.random.chance(50),
            delete_originals: self.random.chance(30),
            ..self.world.options()
        };
        self.log
            .push(format!("import {:?} {import:?}", names(plan)));
        let added = self.queue().import(plan, &import);
        if self.random.chance(20) {
            // A second click.
            let _ = self.queue().import(plan, &import);
        }
        assert!(added.is_ok() || self.steps_left.load(Ordering::SeqCst) == 0);
    }

    fn restart(&mut self) {
        self.queue.take().unwrap().end();
        self.steps_left.store(0, Ordering::SeqCst);
        self.world.hooks.is_full.store(false, Ordering::SeqCst);
        if self.world.state().broken {
            self.world.reconnect();
        }
        self.queue = Some(self.world.open());
    }

    fn crash(&mut self) {
        let steps = 1 + self.random.below(40);
        self.log.push(format!("crash after {steps} steps"));
        self.may_have_twins = true;
        self.take_photo();
        let plan = self.find();
        self.steps_left.store(steps, Ordering::SeqCst);
        self.import(&plan);
        if self.random.chance(50) {
            self.settle();
        }
        if self.random.chance(30) {
            self.queue().clear(&self.queue().ids());
        }
        self.restart();
    }

    fn act(&mut self) {
        match self.random.below(100) {
            0..30 => self.take_photo(),
            30..50 => {
                let plan = self.find();
                self.import(&plan);
            }
            50..60 => self.crash(),
            60..65 => {
                self.log.push("restart".into());
                self.restart();
            }
            65..70 => {
                self.log.push("clear".into());
                self.queue().clear(&self.queue().ids());
            }
            action => {
                let ids = self.queue().ids();
                let some: Vec<_> = self.random.pick(&ids).into_iter().collect();
                self.log.push(format!("{action} {some:?}"));
                match action {
                    70..75 => self.queue().pause(&some),
                    75..80 => self.queue().resume(&ids),
                    80..84 => self.queue().cancel(&some),
                    84..88 => self.queue().retry(&ids),
                    88..92 => {
                        // Copies that are cut off leave a part.
                        self.world.reconnect();
                    }
                    92..96 => {
                        // Meanwhile nothing else uses the phone.
                        self.settle();
                        self.queue.take().unwrap().end();
                        let done = self.world.import_in_terminal().len();
                        self.log.push(format!("{done} in the terminal"));
                        self.queue = Some(self.world.open());
                    }
                    _ => {
                        self.settle();
                        self.damage_history();
                    }
                }
            }
        }
    }

    fn damage_history(&mut self) {
        let path = self.world.history().path();
        let Ok(mut bytes) = fs::read(&path) else {
            return;
        };
        if bytes.is_empty() {
            return;
        }
        self.may_have_twins = true;
        let at = self.random.below(bytes.len());
        bytes[at] ^= 1;
        fs::write(path, bytes).unwrap();
    }

    /// Every photo is on the phone or on the Mac, and those that aren't offered any more are
    /// on the Mac.
    fn check(&self, seed: u64) {
        let context = || format!("run {seed}: {:#?}", self.log);
        let phone = self.world.phone_files();
        let mac = self.world.mac_files();
        let copies = mac.iter().filter(|(path, _)| !path.contains(".ferry-"));
        let copies: Vec<_> = copies.map(|(_, contents)| contents).collect();
        for expected in &self.expected {
            let count = copies.iter().filter(|copy| **copy == expected).count();
            let is_there = count > 0 || phone.values().any(|file| file == expected);
            assert!(is_there, "a photo is lost. {}", context());
            assert!(count < 2 || self.may_have_twins, "a twin. {}", context());
        }
        let plan = self.world.find(self.queue());
        let offered: BTreeSet<_> = plan.items().iter().map(|i| i.path.to_string()).collect();
        // The rest is waiting in the queue.
        let waiting = self.queue().0.board().waiting_imports(&id(0));
        let session = block_on(self.world.manager.open(&id(0))).unwrap();
        let (folder, stop) = (tempfile::tempdir().unwrap(), Stop::new());
        let empty = ImportHistory::new(folder.path());
        let all = block_on(empty.find_new(&session, Some("Fake"), &stop)).unwrap();
        for item in all.items() {
            let path = item.path.to_string();
            let is_safe = offered.contains(&path)
                || copies.contains(&&phone[&path])
                || waiting.contains(&storage(), item);
            assert!(is_safe, "{path} is skipped for good. {}", context());
        }
    }
}

fn run(seed: u64) -> usize {
    let mut run = Run::new(seed);
    for _ in 0..30 {
        run.act();
        if run.random.chance(50) {
            run.settle();
            run.check(seed);
        }
    }
    // In the end, every photo gets to the Mac, and nothing is offered any more.
    run.queue().resume(&run.queue().ids());
    let plan = run.find();
    run.import(&plan);
    run.settle();
    run.check(seed);
    run.queue().wait_until_remembered();
    let plan = run.world.find(run.queue());
    let left = (names(&plan), plan.waiting());
    assert_eq!(left, (vec![], 0), "run {seed}: {:#?}", run.log);
    run.queue.take().unwrap().end();
    run.world.mac_files().len()
}

#[test]
fn no_photo_is_skipped_for_good_whatever_happens() {
    let number = |name| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let first = number("FIRST").unwrap_or(0);
    let seeds = Mutex::new(first..first + number("RUNS").unwrap_or(20));
    let take = || seeds.lock().unwrap().next();
    let work = || std::iter::from_fn(take).map(run).sum::<usize>();
    let copies: usize = thread::scope(|scope| {
        let threads = [(); 4].map(|()| scope.spawn(work));
        threads.map(|thread| thread.join().unwrap()).iter().sum()
    });
    assert!(copies > 0, "nothing was copied");
}

/// Files that the released versions 1.0.0 and 1.0.1 have written: nine imported photos, one
/// that failed, and a copy to the phone that waits. See `core/tests/files/README.md`.
#[test]
fn the_queue_and_history_of_1_0_can_be_read() {
    for version in ["1.0.0", "1.0.1"] {
        let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        let files = files.join(version);
        let world = World::new();
        fs::copy(files.join("queue.jsonl"), world.queue_file()).unwrap();
        let history = world.history().path();
        fs::create_dir_all(history.parent().unwrap()).unwrap();
        fs::copy(files.join("imported.jsonl"), history).unwrap();

        // So that the copy that waits doesn't start.
        world.report(0, false);
        let queue = world.open();
        let is_known = |t: &Transfer| t.state != TransferState::Interrupted;
        let snapshot = queue.wait_for(|snapshot| snapshot.transfers.iter().all(is_known));
        assert_eq!(snapshot.transfers.len(), 11, "{version}");
        let states: Vec<_> = snapshot.transfers.iter().map(|t| t.state).collect();
        let count = |state| states.iter().filter(|found| **found == state).count();
        let counts = [
            TransferState::Done,
            TransferState::Failed,
            TransferState::Locked,
        ];
        assert_eq!(counts.map(count), [9, 1, 1], "{version}");
        assert!(snapshot.transfers.iter().all(|t| t.device == id(0)));

        world.put_photos(1..=10);
        assert_eq!(names(&world.find(&queue)), ["05.jpg"], "{version}");
    }
}

/// The app was updated while a file was being moved.
#[test]
fn a_move_that_1_0_has_begun_is_finished() {
    for (version, to_device) in [
        ("1.0.0", false),
        ("1.0.0", true),
        ("1.0.1", false),
        ("1.0.1", true),
    ] {
        let world = World::new();
        let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        let name = if to_device {
            "move-to-phone.jsonl"
        } else {
            "move-to-mac.jsonl"
        };
        fs::copy(files.join(version).join(name), world.queue_file()).unwrap();
        let (mut temporary, mut stamp) = (None, None);
        // The folder on the Mac was a temporary one of that version's test.
        let folder = world.files.path().join("queue");
        let (mut journal, loaded) = Journal::open(&folder, world.app.file_name()).unwrap();
        assert_eq!(loaded.damaged, None);
        let records = loaded.records.into_iter().map(|record| match record {
            Record::Transfer(mut saved) => {
                assert!(saved.moves);
                match Arc::make_mut(&mut saved.route) {
                    Route::ToMac { into, .. } => *into = world.mac(""),
                    Route::ToDevice { original, .. } => *original = world.mac("a.jpg"),
                }
                Record::Transfer(saved)
            }
            Record::Begin { id, copy } => {
                temporary = Some(copy.temporary.clone());
                stamp = Some(copy.original.stamp);
                Record::Begin { id, copy }
            }
            record => record,
        });
        let records: Vec<_> = records.collect();
        journal.rewrite(records.into_iter()).unwrap();
        drop(journal);
        let temporary = temporary.expect("an unfinished copy");

        if to_device {
            world.write("a.jpg", &contents(1));
            let Some(Stamp::Mac(seconds, nanoseconds)) = stamp else {
                panic!("the original is on the Mac")
            };
            let since = Duration::new(seconds.try_into().unwrap(), nanoseconds.try_into().unwrap());
            let original = fs::File::options().write(true).open(world.mac("a.jpg"));
            let date = std::time::UNIX_EPOCH + since;
            original.unwrap().set_modified(date).unwrap();
            let Temporary::Device { name, .. } = temporary else {
                panic!("it is on the phone")
            };
            world.put(1001, &name, &contents(1)[..1000]);
        } else {
            world.put(10, "a.jpg", &contents(1));
        }
        let queue = world.open();
        queue.wait_for_all(TransferState::Done);
        let on_mac = [("a.jpg".to_owned(), contents(1))].into();
        let on_phone = [("/DCIM/Camera/a.jpg".to_owned(), contents(1))].into();
        let none = BTreeMap::new();
        let expected = if to_device {
            (none, on_phone)
        } else {
            (on_mac, none)
        };
        // The original and the unfinished copy are gone.
        assert_eq!((world.mac_files(), world.phone_files()), expected);
        queue.end();
    }
}
