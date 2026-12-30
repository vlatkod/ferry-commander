// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Crashes at every moment at which something is written or deleted.
//!
//! One run records what is on the Mac, in the queue's file and on the phone at each of
//! these moments. Each of them is then what a new queue finds.

use std::collections::HashMap;

use std::os::unix::fs::MetadataExt;
use std::sync::atomic::AtomicBool;

use rustix::fs::XattrFlags;

use super::super::journal::Journal;
use super::super::record::{Record, Unfinished};
use super::*;
use crate::follow::Mark;
use crate::transport::SendFailure;

/// What a crash leaves behind.
struct Remains {
    step: &'static str,
    files: tempfile::TempDir,
    /// The number that each file and folder had.
    numbers: HashMap<u64, PathBuf>,
    folders: HashMap<Option<u64>, Vec<Item>>,
    contents: HashMap<u64, Vec<u8>>,
}

/// Copies with dates, permissions and extended attributes.
///
/// `cp` could do that too. But a program that is just being started holds all locks of
/// this one for a moment, so other tests would find their unfinished copies in use.
pub(super) fn copy_folder(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir_all(&to).unwrap();
            copy_folder(&from, &to);
        } else {
            fs::copy(&from, &to).unwrap();
            copy_attributes(&from, &to);
        }
        let metadata = fs::metadata(&from).unwrap();
        let copy = fs::File::open(&to).unwrap();
        copy.set_modified(metadata.modified().unwrap()).unwrap();
        copy.set_permissions(metadata.permissions()).unwrap();
    }
}

/// [`fs::copy`] does this only on the Mac.
fn copy_attributes(from: &Path, to: &Path) {
    let mut names = vec![0; 4096];
    let len = rustix::fs::listxattr(from, &mut names).unwrap();
    for name in names[..len].split(|byte| *byte == 0) {
        let name = std::str::from_utf8(name).unwrap();
        // Others belong to the system, which may refuse them.
        if name.contains("dev.ferry.") {
            let mut value = vec![0; 4096];
            let len = rustix::fs::getxattr(from, name, &mut value).unwrap();
            rustix::fs::setxattr(to, name, &value[..len], XattrFlags::empty()).unwrap();
        }
    }
}

/// The numbers of everything below a folder, with the paths from there.
pub(super) fn numbers(folder: &Path) -> HashMap<u64, PathBuf> {
    let mut found = HashMap::new();
    let mut waiting = vec![PathBuf::new()];
    while let Some(path) = waiting.pop() {
        let metadata = fs::symlink_metadata(folder.join(&path)).unwrap();
        if metadata.is_dir() {
            for entry in fs::read_dir(folder.join(&path)).unwrap() {
                waiting.push(path.join(entry.unwrap().file_name()));
            }
        }
        found.insert(metadata.ino(), path);
    }
    found
}

/// A crash changes no number, but putting the files back does. So the queue's file gets
/// the new ones.
pub(super) fn renumber(files: &Path, name: &str, numbers: &HashMap<u64, PathBuf>, step: &str) {
    let change = |number: u64| {
        let path = numbers.get(&number);
        path.map_or(number, |path| {
            fs::symlink_metadata(files.join(path)).unwrap().ino()
        })
    };
    let (mut journal, loaded) = Journal::open(&files.join("queue"), name).unwrap();
    assert_eq!(loaded.damaged, None, "{step}");
    let change_mark = |mark: &mut Mark| {
        if let Mark::Mac { folder, file } = mark {
            (*folder, *file) = (change(*folder), change(*file));
        }
    };
    let change_copy = |copy: &mut Unfinished| {
        copy.mark.as_mut().map(change_mark);
    };
    let records = loaded.records.into_iter().map(|record| match record {
        Record::Transfer(mut saved) => {
            saved.unfinished.iter_mut().for_each(change_copy);
            Record::Transfer(saved)
        }
        Record::Mark { id, path, mut mark } => {
            change_mark(&mut mark);
            Record::Mark { id, path, mark }
        }
        Record::Question { id, files } => {
            let mut files = Arc::unwrap_or_clone(files);
            for found in files.values_mut() {
                found.file.renumber(change);
                for stray in &mut found.strays {
                    stray.folder.1 = change(stray.folder.1);
                    stray.file.1 = change(stray.file.1);
                }
            }
            let files = Arc::new(files);
            Record::Question { id, files }
        }
        Record::File { id, mut file } => {
            if let Some(numbers) = &mut file.numbers {
                numbers.folder.1 = change(numbers.folder.1);
                numbers.file.1 = change(numbers.file.1);
            }
            Record::File { id, file }
        }
        record => record,
    });
    journal.rewrite(records).unwrap();
}

fn restore(world: &World, remains: &Remains) {
    let files = world.files.path();
    for folder in ["mac", "queue"] {
        fs::remove_dir_all(files.join(folder)).unwrap();
    }
    copy_folder(remains.files.path(), files);
    let name = world.app.file_name();
    renumber(files, name, &remains.numbers, remains.step);
    {
        let mut state = world.state();
        state.folders.clone_from(&remains.folders);
        state.contents.clone_from(&remains.contents);
        // The connection was lost with the app.
        state.broken = true;
    }
    let _ = block_on(async {
        let (session, _) = world.manager.opened(&id(0)).await;
        session.unwrap().storages().await
    });
    world.connect(0);
}

/// Takes a picture at each step.
fn take_pictures(
    world: &World,
    pictures: Arc<Mutex<Vec<Remains>>>,
) -> Arc<dyn Fn(&'static str) + Send + Sync> {
    let (files, phone) = (world.files.path().to_owned(), world.phones[0].clone());
    Arc::new(move |step| {
        let mut pictures = pictures.lock().unwrap();
        let copy = tempfile::tempdir().unwrap();
        copy_folder(&files, copy.path());
        let state = phone.state();
        pictures.push(Remains {
            step,
            files: copy,
            numbers: numbers(&files),
            folders: state.folders.clone(),
            contents: state.contents.clone(),
        });
    })
}

struct Case {
    to_device: bool,
    moves: bool,
    on_conflict: Option<OnConflict>,
}

/// The originals, which must never be lost.
const NAMES: [&str; 2] = ["a.jpg", "b.jpg"];

const OLD: &[u8] = b"the old file";

impl Case {
    fn new_world(&self) -> World {
        let world = World::new();
        for (number, name) in (1..).zip(NAMES) {
            if self.to_device {
                world.write(&format!("Out/{name}"), &contents(number));
            } else {
                world.put(9 + u64::from(number), name, &contents(number));
            }
        }
        if self.on_conflict == Some(OnConflict::Replace) {
            if self.to_device {
                let mut state = world.state();
                state
                    .folders
                    .get_mut(&CAMERA)
                    .unwrap()
                    .push(fake_folder(3, "Out"));
                state.put(Some(3), 30, "a.jpg", None, OLD);
            } else {
                world.write("Camera/a.jpg", OLD);
            }
        }
        world
    }

    fn operation(&self, world: &World) -> NewOperation {
        let item = if self.to_device {
            world.to_device("Out")
        } else {
            world.camera_to_mac()
        };
        NewOperation {
            moves: self.moves,
            on_conflict: self.on_conflict,
            ..copy_all(vec![item])
        }
    }

    /// The originals and the copies.
    fn files(&self, world: &World) -> [BTreeMap<String, Vec<u8>>; 2] {
        let below = |files: BTreeMap<String, Vec<u8>>, folder: &str| {
            let files = files.into_iter();
            let files = files.filter_map(|(path, contents)| {
                Some((path.strip_prefix(folder)?.to_owned(), contents))
            });
            files.collect::<BTreeMap<_, _>>()
        };
        if self.to_device {
            [
                below(world.mac_files(), "Out/"),
                below(world.phone_files(), "/DCIM/Camera/Out/"),
            ]
        } else {
            [
                below(world.phone_files(), "/DCIM/Camera/"),
                below(world.mac_files(), "Camera/"),
            ]
        }
    }

    /// Runs the whole transfer once and takes a picture at each step.
    fn record(&self, world: &mut World) -> Vec<Remains> {
        let remains = Arc::new(Mutex::new(Vec::new()));
        // Adding is over, so from now on nothing may be forgotten.
        let queue = world.open();
        world.source.remove(&id(0));
        queue.add(self.operation(world)).unwrap();
        queue.end();

        world.hooks.on_step = Some(take_pictures(world, Arc::clone(&remains)));
        world.report(0, true);
        let queue = world.open();
        let transfer = one(queue.wait_for_all(TransferState::Done));
        assert_eq!((transfer.outcome.copied, transfer.outcome.kept), (2, 0));
        queue.end();
        world.hooks.on_step = None;
        self.check(world, "the end");
        std::mem::take(&mut *remains.lock().unwrap())
    }

    /// Whether every original is there, or its complete copy is.
    fn check(&self, world: &World, step: &str) {
        let [originals, copies] = self.files(world);
        for (number, name) in (1..).zip(NAMES) {
            let expected = contents(number);
            let has = |files: &BTreeMap<String, Vec<u8>>| files.get(name) == Some(&expected);
            assert!(
                has(&originals) || has(&copies),
                "{name} is lost at '{step}'"
            );
            if !self.moves {
                assert!(has(&originals), "{name} was only to be copied, at '{step}'");
            }
        }
        if self.on_conflict == Some(OnConflict::Replace) {
            // The old file or the new one, under any name.
            let is_whole = |file: &Vec<u8>| *file == OLD || *file == contents(1);
            assert!(
                copies.values().any(is_whole),
                "the old file is lost at '{step}'"
            );
            if !self.to_device {
                assert!(is_whole(&copies["a.jpg"]), "a.jpg is broken at '{step}'");
            }
        }
    }

    /// The user cancels after the crash, before the phone is back.
    fn check_cancel(&self, world: &World, remains: &Remains) {
        let step = remains.step;
        restore(world, remains);
        world.source.remove(&id(0));
        let queue = world.open();
        queue.cancel(&queue.ids());
        queue.wait_for(|s| s.transfers[0].state.is_finished());
        world.report(0, true);
        queue.0.board().update_devices(world.devices().as_ref());
        queue.0.alarm.ring();
        queue.wait_until_idle();
        let transfer = one(queue.wait_for(|_| true).transfers.clone());
        queue.end();
        self.check(world, step);
        let context = format!("'{step}': {:?}", transfer.outcome);
        let [_, copies] = self.files(world);
        let others = copies.keys().filter(|name| !NAMES.contains(&&***name));
        assert_eq!(
            others.count(),
            transfer.outcome.leftovers.len(),
            "{context}"
        );
        if self.on_conflict == Some(OnConflict::Replace) {
            let first = copies.get("a.jpg");
            let is_whole = first.is_some_and(|file| *file == OLD || *file == contents(1));
            assert!(is_whole, "a.jpg is gone: {context}");
        }
    }

    fn check_all(&self) {
        let mut world = self.new_world();
        let all = self.record(&mut world);
        assert!(all.len() > 10, "only {} steps", all.len());
        for remains in all {
            self.check_cancel(&world, &remains);
            let step = remains.step;
            restore(&world, &remains);
            self.check(&world, step);

            // The file that was replaced, once the new one had its name.
            let is_old = |(name, file): (&String, &Vec<u8>)| name != "a.jpg" && file == OLD;
            let has_old = self.files(&world)[1].iter().any(is_old);

            let queue = world.open();
            assert_eq!(queue.damaged_file(), None, "{step}");
            queue.wait_for(|s| {
                let state = s.transfers[0].state;
                state.is_finished() || state == TransferState::Asking
            });
            queue.wait_until_idle();
            let transfer = one(queue.wait_for(|_| true).transfers.clone());
            let context = format!("'{step}': {:?}", transfer.outcome);
            assert_eq!(transfer.state, TransferState::Done, "{context}");
            assert_eq!(transfer.outcome.copied, 2, "{context}");
            queue.end();

            self.check(&world, step);
            let [originals, copies] = self.files(&world);
            for (number, name) in (1..).zip(NAMES) {
                assert_eq!(
                    copies.get(name),
                    Some(&contents(number)),
                    "{name}: {context}"
                );
            }
            if self.moves {
                // Every original that is still there is reported.
                let kept = transfer.outcome.kept_originals.iter();
                let kept: Vec<_> = kept
                    .filter(|kept| kept.reason != KeptReason::NotEmpty)
                    .collect();
                assert!(originals.len() <= kept.len(), "{originals:?} {context}");
                assert!(kept.iter().all(|k| k.reason == KeptReason::Interrupted));
            }
            if has_old {
                // On the phone it can get its name back, and is then replaced in full.
                let is_replaced = self.to_device && transfer.outcome.leftovers.is_empty();
                assert!(
                    copies.iter().any(is_old) || is_replaced,
                    "the old file is gone: {context}"
                );
            }
            // Nothing is left over that the user doesn't hear about.
            let others = copies.len() - NAMES.len();
            assert_eq!(
                others,
                transfer.outcome.leftovers.len(),
                "{:?} {context}",
                copies.keys()
            );
        }
    }
}

#[test]
fn a_crash_during_a_copy_to_the_mac_loses_nothing() {
    for on_conflict in [None, Some(OnConflict::Replace)] {
        Case {
            to_device: false,
            moves: false,
            on_conflict,
        }
        .check_all();
    }
}

#[test]
fn a_crash_during_a_move_to_the_mac_loses_nothing() {
    for on_conflict in [None, Some(OnConflict::Replace)] {
        Case {
            to_device: false,
            moves: true,
            on_conflict,
        }
        .check_all();
    }
}

#[test]
fn a_crash_during_a_copy_to_the_phone_loses_nothing() {
    for on_conflict in [None, Some(OnConflict::Replace)] {
        Case {
            to_device: true,
            moves: false,
            on_conflict,
        }
        .check_all();
    }
}

#[test]
fn a_crash_during_a_move_to_the_phone_loses_nothing() {
    for on_conflict in [None, Some(OnConflict::Replace)] {
        Case {
            to_device: true,
            moves: true,
            on_conflict,
        }
        .check_all();
    }
}

/// Two transfers copy files with the same name, size and date into one folder. The app is
/// killed during the second one, when the first one had begun but copied nothing. Each of them
/// may be `Done` only if its own file was copied, and nothing is copied twice.
struct Twins {
    to_device: bool,
    moves: bool,
    on_conflict: Option<OnConflict>,
}

impl Twins {
    /// Those of the first and of the second one.
    fn contents() -> [Vec<u8>; 2] {
        [vec![7; 9], vec![8; 9]]
    }

    fn new_world(&self) -> World {
        let world = World::new();
        let [first, second] = Self::contents();
        if self.to_device {
            for (path, contents) in [("1/a.jpg", first), ("2/a.jpg", second)] {
                world.write(path, &contents);
                let file = fs::File::options().write(true).open(world.mac(path));
                let date = std::time::UNIX_EPOCH + Duration::from_hours(400_000);
                file.unwrap().set_modified(date).unwrap();
            }
        } else {
            let mut state = world.state();
            state
                .folders
                .get_mut(&Some(1))
                .unwrap()
                .extend([fake_folder(3, "1"), fake_folder(4, "2")]);
            state.put(Some(3), 31, "a.jpg", Some(DATE), &first);
            state.put(Some(4), 41, "a.jpg", Some(DATE), &second);
        }
        world
    }

    fn operation(&self, world: &World, folder: &str) -> NewOperation {
        let item = if self.to_device {
            world.to_device(&format!("{folder}/a.jpg"))
        } else {
            Route::ToMac {
                original: device_path(&format!("/DCIM/{folder}/a.jpg")),
                kind: EntryKind::File {
                    size: Self::contents()[0].len() as u64,
                },
                modified: Some(DATE),
                into: world.mac("T"),
            }
        };
        NewOperation {
            moves: self.moves,
            on_conflict: self.on_conflict,
            ..copy_all(vec![item])
        }
    }

    /// The files in the target.
    fn copies(&self, world: &World) -> BTreeMap<String, Vec<u8>> {
        let (files, target) = if self.to_device {
            (world.phone_files(), "/DCIM/Camera/")
        } else {
            (world.mac_files(), "T/")
        };
        let files = files.into_iter();
        let files = files.filter(|(path, _)| path.starts_with(target));
        files
            .map(|(path, contents)| (path.replace(target, ""), contents))
            .collect()
    }

    /// The first one fails after its first note, and what it has sent can't be removed.
    fn begin_first(&self, world: &World, queue: &Queue) {
        let error = Error::Device {
            detail: "expected by the test".into(),
        };
        {
            let mut state = world.state();
            state.read_error = Some(error.clone());
            state.sending.error = Some(SendFailure::Device(error.clone()));
            state.abilities = Some(Abilities {
                read_only: false,
                create_folder: true,
                rename: true,
                move_items: true,
                delete: false,
            });
            state.sending.on_send = Some(Box::new(move |state, _| {
                state.list_error = Some(error.clone());
            }));
        }
        queue.add(self.operation(world, "1")).unwrap();
        queue.wait_for_all(TransferState::Failed);
        queue.wait_until_idle();
        let mut state = world.state();
        state.read_error = None;
        state.sending.error = None;
        state.sending.on_send = None;
        state.list_error = None;
        state.abilities = None;
        // Some phones do that themselves when they are connected again.
        state.folders.insert(CAMERA, Vec::new());
    }

    fn record(&self, world: &mut World) -> Vec<Remains> {
        fs::create_dir(world.mac("T")).unwrap();
        let remains = Arc::new(Mutex::new(Vec::new()));
        let take = take_pictures(world, Arc::clone(&remains));
        let is_second = Arc::new(AtomicBool::new(false));
        let starts = Arc::clone(&is_second);
        world.hooks.on_step = Some(Arc::new(move |step| {
            if starts.load(Ordering::SeqCst) {
                take(step);
            }
        }));
        let queue = world.open();
        self.begin_first(world, &queue);
        is_second.store(true, Ordering::SeqCst);
        queue.add(self.operation(world, "2")).unwrap();
        queue.wait_for(|s| s.transfers[1].state == TransferState::Done);
        is_second.store(false, Ordering::SeqCst);
        queue.end();
        world.hooks.on_step = None;
        std::mem::take(&mut *remains.lock().unwrap())
    }

    fn check_all(&self) {
        let mut world = self.new_world();
        let mut finished = 0;
        for remains in self.record(&mut world) {
            for turns in [[0, 1], [1, 0]] {
                finished += usize::from(self.check(&world, &remains, turns));
            }
        }
        assert!(finished >= 2, "no crash when the copy had its name");
    }

    /// Returns whether the second one had copied its file, but hadn't noted that.
    fn check(&self, world: &World, remains: &Remains, turns: [usize; 2]) -> bool {
        restore(world, remains);
        let saved = fs::read_to_string(world.queue_file()).unwrap();
        let is_noted = saved.contains(r#"{"File":{"id""#);
        let is_there = self.copies(world).contains_key("a.jpg");
        let requests = |state: &State| state.reads.len() + state.sending.started;
        let before = requests(&world.state());
        world.source.remove(&id(0));
        let queue = world.open();
        let ids = queue.ids();
        if ids.len() < 2 {
            queue.end();
            return false;
        }
        queue.pause(&ids);
        world.report(0, true);
        queue.0.board().update_devices(world.devices().as_ref());
        queue.0.alarm.ring();
        queue.wait_until_idle();
        for turn in turns {
            queue.resume(&ids[turn..=turn]);
            queue.retry(&ids[turn..=turn]);
            queue.wait_for_answer(ids[turn]);
        }
        queue.wait_until_idle();
        let transfers = queue.wait_for(|_| true).transfers.clone();
        let context = format!("'{}', {turns:?}: {transfers:?}", remains.step);
        let copies = self.copies(world);
        let mut done = 0;
        for (number, transfer) in transfers.iter().enumerate() {
            if transfer.state != TransferState::Done {
                assert_eq!(transfer.state, TransferState::Asking, "{context}");
                assert_eq!(transfer.outcome.copied, 0, "{context}");
                continue;
            }
            done += 1;
            let copy = one(queue.copies(transfer.id)).copy;
            let name = copy.rsplit('/').next().unwrap();
            let expected = &Self::contents()[number];
            assert_eq!(copies.get(name), Some(expected), "{number}: {context}");
        }
        let both = self.on_conflict == Some(OnConflict::KeepBoth);
        assert_eq!(done, if both { 2 } else { 1 }, "{context}");
        // A transfer that waits for an answer continues what has arrived on the Mac.
        let is_kept = |name: &&String| done == 2 || !name.starts_with(".ferry-");
        let names = copies.keys().filter(is_kept);
        assert_eq!(names.count(), done, "{:?} {context}", copies.keys());
        if is_there {
            // It isn't copied again, and nobody is asked about it.
            assert_eq!(transfers[1].state, TransferState::Done, "{context}");
            assert_eq!(requests(&world.state()) - before, done - 1, "{context}");
        }
        queue.end();
        for contents in Self::contents() {
            let all = [world.mac_files(), world.phone_files()];
            let mut all = all.iter().flat_map(BTreeMap::values);
            assert!(all.any(|file| *file == contents), "{context}");
        }
        is_there && !is_noted
    }
}

#[test]
fn after_a_crash_a_copy_to_the_mac_counts_only_for_its_transfer_in_a_move() {
    Twins {
        to_device: false,
        moves: true,
        on_conflict: None,
    }
    .check_all();
}

#[test]
fn after_a_crash_a_copy_to_the_mac_counts_only_for_its_transfer_with_keep_both() {
    Twins {
        to_device: false,
        moves: false,
        on_conflict: Some(OnConflict::KeepBoth),
    }
    .check_all();
}

#[test]
fn after_a_crash_a_copy_to_the_phone_counts_only_for_its_transfer_in_a_move() {
    Twins {
        to_device: true,
        moves: true,
        on_conflict: None,
    }
    .check_all();
}

#[test]
fn after_a_crash_a_copy_to_the_phone_counts_only_for_its_transfer_with_keep_both() {
    Twins {
        to_device: true,
        moves: false,
        on_conflict: Some(OnConflict::KeepBoth),
    }
    .check_all();
}
