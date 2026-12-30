// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! "Replace" only replaces what the user was asked about, and never a copy that the queue
//! has made. In most of these tests such a copy is the only one there is.

use std::os::unix::fs::MetadataExt;
use std::time::SystemTime;

use super::super::journal::Journal;
use super::super::record::{Record, Unfinished};
use super::*;
use crate::follow::{Mark, Temporary, Version};

/// Moves `items` with the user's answer given in advance.
fn move_all(items: Vec<Route>, on_conflict: Option<OnConflict>) -> NewOperation {
    NewOperation {
        moves: true,
        on_conflict,
        ..copy_all(items)
    }
}

/// Whether a file with these contents is anywhere, under any name.
#[track_caller]
fn assert_kept(world: &World, contents: &[u8]) {
    let is_there = |files: BTreeMap<String, Vec<u8>>| files.values().any(|file| file == contents);
    let phones = world.phones.iter();
    let mut phones = phones.map(|phone| phone_files(&phone.state()));
    assert!(
        is_there(world.mac_files()) || phones.any(is_there),
        "a file is lost"
    );
}

impl Queue {
    /// Waits until a transfer asks or is over.
    #[track_caller]
    pub(super) fn wait_for_answer(&self, id: TransferId) -> Transfer {
        let snapshot = self.wait_for(|snapshot| {
            let mut transfers = snapshot.transfers.iter();
            transfers.any(|t| t.id == id && (t.state.is_finished() || t.state.wants_answer()))
        });
        let mut transfers = snapshot.transfers.iter();
        transfers.find(|t| t.id == id).unwrap().clone()
    }

    /// Like [`wait_for_answer`](Self::wait_for_answer), and answers each time.
    #[track_caller]
    fn replace(&self, id: TransferId) -> Transfer {
        for _ in 0..3 {
            let transfer = self.wait_for_answer(id);
            if transfer.state != TransferState::Asking {
                return transfer;
            }
            self.answer(id, OnConflict::Replace);
        }
        self.wait_for_answer(id)
    }

    /// Answers the question that is open now.
    pub(super) fn answer(&self, id: TransferId, answer: OnConflict) {
        let question = self.question(id).unwrap();
        self.decide(&[(id, question)], answer);
    }

    fn question(&self, id: TransferId) -> Option<QuestionId> {
        self.0.board().question(id)
    }

    /// Adds a copy that doesn't begin.
    fn pause_new(&self, item: Route) {
        // At once, or it could be over before.
        self.0.change(|board| {
            board.add(copy_all(vec![item]), None).unwrap();
            board.pause(&[board.last()]);
        });
        self.wait_for(|s| {
            let state = s.transfers.last().map(|t| t.state);
            assert_ne!(state, Some(TransferState::Done));
            state == Some(TransferState::Paused)
        });
    }

    fn last(&self) -> TransferId {
        self.0.board().last()
    }
}

/// Moves a file and then, after `between`, another one with the same name to the same
/// place. The second one was added before the first one was over, and is to replace what
/// is there.
fn check_second(
    to_device: bool,
    between: impl FnOnce(&World, Queue, TransferId) -> Queue,
) -> World {
    let world = World::new();
    let (first, second) = if to_device {
        world.write("1/a.jpg", &contents(1));
        world.write("2/a.jpg", &contents(9));
        (world.to_device("1/a.jpg"), world.to_device("2/a.jpg"))
    } else {
        world.put(10, "a.jpg", &contents(1));
        (world.file_to_mac("a.jpg"), add_second_folder(&world))
    };
    world.source.remove(&id(0));
    let queue = world.open();
    queue.add(move_all(vec![first], None)).unwrap();
    let first = queue.last();
    let operation = move_all(vec![second], Some(OnConflict::Replace));
    queue.add(operation).unwrap();
    let second = queue.last();
    queue.pause(&[second]);
    world.report(0, true);
    queue.wait_for(|s| s.transfers[0].state == TransferState::Done);

    let queue = between(&world, queue, first);
    queue.resume(&[second]);
    let transfer = queue.replace(second);
    assert_ne!(transfer.state, TransferState::Done);
    queue.end();
    assert_kept(&world, &contents(9));
    world
}

fn restart(world: &World, queue: Queue) -> Queue {
    queue.end();
    world.open()
}

#[test]
fn a_cleared_transfer_still_protects_its_copies() {
    for to_device in [false, true] {
        let world = check_second(to_device, |world, queue, first| {
            queue.clear(&[first]);
            queue.wait_for(|s| s.transfers.len() == 1);
            restart(world, queue)
        });
        assert_kept(&world, &contents(1));
    }
}

#[test]
fn an_answer_does_not_cover_what_came_after_the_question() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    let other = add_second_folder(&world);
    world.write("a.jpg", b"old");
    let queue = world.open();
    queue.add(move_all(vec![other], None)).unwrap();
    let asking = queue.last();
    assert_eq!(queue.wait_for_answer(asking).state, TransferState::Asking);
    // Meanwhile the old file goes away, and another one is moved to its place.
    fs::remove_file(world.mac("a.jpg")).unwrap();
    let item = world.file_to_mac("a.jpg");
    queue.add(move_all(vec![item], None)).unwrap();
    let moved = queue.last();
    assert_eq!(queue.wait_for_answer(moved).state, TransferState::Done);

    let transfer = queue.replace(asking);
    let failure = &transfer.outcome.failures[0];
    assert_eq!(failure.error, TransferError::NameTaken);
    queue.end();
    assert_kept(&world, &contents(1));
    assert_kept(&world, &contents(9));
}

#[test]
fn an_answer_only_covers_the_file_that_the_user_saw() {
    for to_device in [false, true] {
        let world = World::new();
        let change = |contents: &[u8]| {
            if to_device {
                world.put(20, "a.jpg", contents);
            } else {
                world.write("a.jpg", contents);
            }
        };
        let item = if to_device {
            world.write("Out/a.jpg", &contents(1));
            world.to_device("Out/a.jpg")
        } else {
            add_second_folder(&world)
        };
        change(b"old");
        let queue = world.open();
        queue.add(copy_all(vec![item])).unwrap();
        let id = queue.last();
        assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
        change(b"newer");
        queue.answer(id, OnConflict::Replace);
        let transfer = queue.wait_for_answer(id);
        assert_eq!(transfer.state, TransferState::Asking);
        assert_eq!(transfer.outcome.conflicts, 1);
        assert_kept(&world, b"newer");
        // Now it is what the user was asked about, also after a restart.
        world.source.remove(&super::id(0));
        queue.answer(id, OnConflict::Replace);
        let queue = restart(&world, queue);
        world.report(0, true);
        assert_eq!(queue.wait_for_answer(id).state, TransferState::Done);
        queue.end();
    }
}

/// Asks about a file, changes it, and then says "Replace" twice.
fn check_changed(to_device: bool, old: impl FnOnce(&World), change: impl FnOnce(&World)) {
    let world = World::new();
    let item = if to_device {
        world.write("Out/a.jpg", &contents(1));
        world.to_device("Out/a.jpg")
    } else {
        add_second_folder(&world)
    };
    old(&world);
    let queue = world.open();
    queue.add(copy_all(vec![item])).unwrap();
    let id = queue.last();
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
    change(&world);
    queue.answer(id, OnConflict::Replace);
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
    assert_kept(&world, b"new");
    queue.answer(id, OnConflict::Replace);
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Done);
    queue.end();
}

/// Only one thing tells the two files apart each time.
#[test]
fn another_file_of_the_same_size_is_asked_about_again() {
    let set_date = |path: &Path, seconds| {
        let date = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(date).unwrap();
    };
    let old = |world: &World| {
        world.write("a.jpg", b"old");
        set_date(&world.mac("a.jpg"), 1_700_000_000);
    };
    // The date.
    check_changed(false, old, |world| {
        world.write("a.jpg", b"new");
        set_date(&world.mac("a.jpg"), 1_700_000_001);
    });
    // The number of the file.
    check_changed(false, old, |world| {
        world.write("other", b"new");
        set_date(&world.mac("other"), 1_700_000_000);
        fs::rename(world.mac("other"), world.mac("a.jpg")).unwrap();
    });
    // The same on the phone, where the number only counts without a date.
    let put = |world: &World, object, date, contents: &[u8]| {
        let mut state = world.state();
        state.put(CAMERA, object, "a.jpg", date, contents);
    };
    let later = DateTime { second: 6, ..DATE };
    check_changed(
        true,
        |world| put(world, 20, Some(DATE), b"old"),
        |world| put(world, 20, Some(later), b"new"),
    );
    check_changed(
        true,
        |world| put(world, 20, None, b"old"),
        |world| {
            world.state().folders.insert(CAMERA, Vec::new());
            put(world, 21, None, b"new");
        },
    );
}

/// The folder of the copy has another name now. So nobody can tell whether the file is
/// the copy.
#[test]
fn nothing_is_replaced_while_an_earlier_copy_can_not_be_found() {
    for has_other in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        let mut second = add_second_folder(&world);
        world.source.remove(&id(0));
        let [old, new] = ["Old", "New"].map(|name| world.mac(name));
        fs::create_dir(&old).unwrap();
        let mut first = world.file_to_mac("a.jpg");
        for (item, folder) in [(&mut first, &old), (&mut second, &new)] {
            let Route::ToMac { into, .. } = item else {
                panic!("a copy to the Mac")
            };
            into.clone_from(folder);
        }
        let queue = world.open();
        queue.add(move_all(vec![first], None)).unwrap();
        let operation = move_all(vec![second], Some(OnConflict::Replace));
        queue.add(operation).unwrap();
        let second = queue.last();
        queue.pause(&[second]);
        world.report(0, true);
        queue.wait_for(|s| s.transfers[0].state == TransferState::Done);

        fs::rename(&old, &new).unwrap();
        // The copy is edited, so its number doesn't help.
        world.write("New/other", b"edited");
        fs::rename(new.join("other"), new.join("a.jpg")).unwrap();
        if has_other {
            fs::create_dir(&old).unwrap();
        }
        queue.resume(&[second]);
        let transfer = queue.replace(second);
        assert_eq!(transfer.state, TransferState::EarlierCopyMissing);
        // "Replace" isn't an answer to this one.
        queue.answer(second, OnConflict::Replace);
        let state = queue.0.board().state(second.0);
        assert_eq!(state, Some(TransferState::EarlierCopyMissing));
        queue.answer(second, OnConflict::KeepBoth);
        let transfer = queue.wait_for_answer(second);
        assert_eq!(transfer.state, TransferState::Done);
        queue.end();
        assert_kept(&world, b"edited");
        assert_kept(&world, &contents(9));
    }
}

fn into(mut item: Route, folder: PathBuf) -> Route {
    let Route::ToMac { into, .. } = &mut item else {
        panic!("a copy to the Mac")
    };
    *into = folder;
    item
}

/// The app has moved such a copy on, and has removed its folder.
#[test]
fn a_copy_that_only_passed_through_is_in_nobodys_way() {
    for restarts in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        let second = into(add_second_folder(&world), world.mac("Target"));
        let queue = world.open();
        // As long as this one isn't over, the queue remembers its copies.
        world.write("Out/b.jpg", b"b");
        queue.pause_new(world.to_device("Out/b.jpg"));

        let passage = world.mac("passage/1");
        fs::create_dir_all(&passage).unwrap();
        let first = into(world.file_to_mac("a.jpg"), passage.clone());
        queue.add(copy_all(vec![first])).unwrap();
        let state = queue.wait_for_answer(queue.last()).state;
        assert_eq!(state, TransferState::Done);
        fs::create_dir(world.mac("Target")).unwrap();
        // The original is still there, so this copy may be replaced as well.
        fs::rename(passage.join("a.jpg"), world.mac("Target/a.jpg")).unwrap();
        fs::remove_dir(&passage).unwrap();

        let queue = if restarts {
            restart(&world, queue)
        } else {
            queue
        };
        queue.add(copy_all(vec![second])).unwrap();
        let second = queue.last();
        assert_eq!(queue.wait_for_answer(second).state, TransferState::Asking);
        queue.answer(second, OnConflict::Replace);
        let state = queue.wait_for_answer(second).state;
        assert_eq!(state, TransferState::Done);
        queue.end();
        assert_eq!(world.mac_files()["Target/a.jpg"], contents(9));
        assert_kept(&world, &contents(1));
    }
}

#[test]
fn nothing_is_moved_into_the_passage() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    let queue = world.open();
    for folder in ["passage", "passage/1"] {
        let item = into(world.file_to_mac("a.jpg"), world.mac(folder));
        let result = queue.add(move_all(vec![item], None));
        assert_eq!(result, Err(AddError::InvalidPath));
    }
    // This one only sounds like it.
    fs::create_dir(world.mac("passage 2")).unwrap();
    let item = into(world.file_to_mac("a.jpg"), world.mac("passage 2"));
    queue.add(move_all(vec![item], None)).unwrap();
    let state = queue.wait_for_answer(queue.last()).state;
    assert_eq!(state, TransferState::Done);
    queue.end();
}

/// Two names that are the same on the Mac.
#[test]
fn files_of_one_folder_do_not_replace_each_other_in_the_passage() {
    if !cfg!(target_vendor = "apple") {
        // CI also runs on Linux, where these names differ.
        return;
    }
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "A.jpg", &contents(2));
    let passage = world.mac("passage/1");
    fs::create_dir_all(&passage).unwrap();
    let queue = world.open();
    let mut operation = copy_all(vec![into(world.camera_to_mac(), passage)]);
    operation.on_conflict = Some(OnConflict::Replace);
    queue.add(operation).unwrap();
    let transfer = queue.wait_for_answer(queue.last());
    assert_eq!(transfer.outcome.failures[0].error, TransferError::NameTaken);
    queue.end();
    let files = world.mac_files();
    assert_eq!(files.len(), 1);
    assert_eq!(files.values().next(), Some(&contents(1)));
}

#[test]
fn an_answer_in_advance_only_covers_what_is_there_at_first() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "b.jpg", &contents(2));
    let target = world.mac("Camera/b.jpg");
    world.write("Camera/a.jpg", b"old");
    world.state().on_read = Some(Box::new(move |state, _| {
        if state.reads.len() == 1 {
            fs::write(&target, "new").unwrap();
        }
    }));
    let queue = world.open();
    let mut operation = copy_all(vec![world.camera_to_mac()]);
    operation.on_conflict = Some(OnConflict::Replace);
    queue.add(operation).unwrap();
    let transfer = queue.wait_for_answer(queue.last());
    assert_eq!(transfer.state, TransferState::Asking);
    assert_eq!(transfer.outcome.copied, 1);
    let expected = [
        ("Camera/a.jpg", contents(1)),
        ("Camera/b.jpg", b"new".into()),
    ];
    assert_eq!(world.mac_files(), map(expected));
    // One question is enough.
    queue.answer(transfer.id, OnConflict::Replace);
    let transfer = queue.wait_for_answer(transfer.id);
    assert_eq!(transfer.state, TransferState::Done);
    queue.end();
    assert_eq!(world.mac_files()["Camera/b.jpg"], contents(2));
}

/// The app is killed while the queue saves that it has to ask again.
#[test]
fn an_older_answer_never_meets_a_newer_question() {
    let mut world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "b.jpg", &contents(2));
    let target = world.mac("Camera/b.jpg");
    world.write("Camera/a.jpg", b"old");
    let new = target.clone();
    world.state().on_read = Some(Box::new(move |state, _| {
        if state.reads.len() == 1 {
            fs::write(&new, "new").unwrap();
        }
    }));
    let pictures = Arc::new(Mutex::new(Vec::new()));
    let (file, shared) = (world.queue_file(), Arc::clone(&pictures));
    world.hooks.on_step = Some(Arc::new(move |step| {
        if step == "appended" && target.exists() {
            shared.lock().unwrap().push(fs::read(&file).unwrap());
        }
    }));
    let queue = world.open();
    let mut operation = copy_all(vec![world.camera_to_mac()]);
    operation.on_conflict = Some(OnConflict::Replace);
    queue.add(operation).unwrap();
    let id = queue.last();
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
    queue.end();
    world.hooks.on_step = None;
    let pictures = std::mem::take(&mut *pictures.lock().unwrap());
    assert!(pictures.len() > 2);
    for picture in pictures {
        fs::write(world.queue_file(), picture).unwrap();
        let queue = world.open();
        assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
        queue.end();
        assert_kept(&world, b"new");
    }
}

/// The phone has new numbers for its files after a restart.
#[test]
fn an_answer_counts_although_the_phone_numbers_its_files_anew() {
    let world = World::new();
    world.write("a.jpg", &contents(1));
    world.put(20, "a.jpg", b"old");
    let queue = world.open();
    queue.add(copy_all(vec![world.to_device("a.jpg")])).unwrap();
    let id = queue.last();
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
    queue.pause(&[id]);
    world.source.remove(&super::id(0));
    queue.answer(id, OnConflict::Replace);
    let queue = restart(&world, queue);
    world.state().folders.insert(CAMERA, Vec::new());
    world.put(21, "a.jpg", b"old");
    world.report(0, true);
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Done);
    queue.end();
}

#[test]
fn names_that_differ_in_case_never_replace_each_other() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.put(11, "A.jpg", &contents(2));
    let queue = world.open();
    let operation = move_all(vec![world.camera_to_mac()], None);
    queue.add(operation).unwrap();
    queue.replace(queue.last());
    queue.end();
    assert_kept(&world, &contents(1));
    assert_kept(&world, &contents(2));
}

#[test]
fn a_second_phone_knows_all_copies_while_the_first_one_looks_for_them() {
    let mut world = World::with_phones(2);
    world.put(10, "a.jpg", &contents(1));
    let other = add_second_folder(&world);
    let same = contents(1).len();
    let second = &vec![2; same];
    world.phones[1]
        .state()
        .put(CAMERA, 10, "a.jpg", Some(DATE), second);
    for phone in 0..2 {
        world.source.remove(&id(phone));
    }
    let queue = world.open();
    let item = world.file_to_mac("a.jpg");
    queue.add(move_all(vec![item.clone()], None)).unwrap();
    let replacing = |phone, item| NewOperation {
        device: id(phone),
        ..move_all(vec![item], Some(OnConflict::Replace))
    };
    queue.add(replacing(0, other)).unwrap();
    queue.add(replacing(1, item)).unwrap();
    let ids: Vec<_> = (1..=3).map(TransferId).collect();
    queue.pause(&ids[1..]);
    world.report(0, true);
    queue.wait_for(|s| s.transfers[0].state == TransferState::Done);
    world.source.remove(&id(0));
    queue.end();

    // The first phone stops when it opens the folder for the second time, to look for
    // the copy.
    let (go, wait_for_go) = std::sync::mpsc::channel::<()>();
    let (held, is_held) = std::sync::mpsc::channel();
    let state = Mutex::new((None, 0, Some((held, wait_for_go))));
    world.on_access = Some(Arc::new(move || {
        let next = {
            let mut state = state.lock().unwrap();
            let first = *state.0.get_or_insert(thread::current().id());
            state.1 += usize::from(first == thread::current().id());
            if state.1 < 2 { None } else { state.2.take() }
        };
        if let Some((held, wait_for_go)) = next {
            held.send(()).unwrap();
            let _ = wait_for_go.recv_timeout(LIMIT);
        }
    }));
    let queue = world.open();
    queue.resume(&ids[1..]);
    world.report(0, true);
    is_held.recv_timeout(LIMIT).unwrap();
    world.report(1, true);
    queue.replace(ids[2]);
    drop(go);
    queue.wait_for_answer(ids[1]);
    queue.end();
    assert_kept(&world, &contents(1));
    assert_kept(&world, second);
    assert_kept(&world, &contents(9));
}

#[test]
fn a_copy_is_recognised_when_the_phone_numbers_its_storage_anew() {
    let world = check_second(true, |world, queue, _| {
        world.state().broken = true;
        world.source.remove(&id(0));
        world.state().storage = Some(crate::StorageId(7));
        let _ = block_on(async {
            let (session, _) = world.manager.opened(&id(0)).await;
            session.unwrap().storages().await
        });
        world.connect(0);
        queue
    });
    assert_kept(&world, &contents(1));
}

#[test]
fn a_copy_is_recognised_when_its_drive_was_connected_again() {
    for restarts in [false, true] {
        let world = check_second(false, |world, queue, _| {
            world.hooks.drives.fetch_add(1000, Ordering::Release);
            if restarts {
                restart(world, queue)
            } else {
                queue
            }
        });
        assert_kept(&world, &contents(1));
    }
}

#[test]
fn an_edited_copy_is_not_replaced() {
    for restarts in [false, true] {
        let world = check_second(false, |world, queue, _| {
            // Many apps save like this.
            world.write("a.jpg.new", b"edited");
            fs::rename(world.mac("a.jpg.new"), world.mac("a.jpg")).unwrap();
            if restarts {
                restart(world, queue)
            } else {
                queue
            }
        });
        assert_kept(&world, b"edited");
    }
}

#[test]
fn a_copy_is_recognised_under_another_name() {
    for restarts in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        world.put(11, "b.jpg", &contents(2));
        world.source.remove(&id(0));
        let queue = world.open();
        let items = [world.file_to_mac("a.jpg"), world.file_to_mac("b.jpg")];
        for item in items {
            let operation = move_all(vec![item], Some(OnConflict::Replace));
            queue.add(operation).unwrap();
        }
        let second = queue.last();
        queue.pause(&[second]);
        world.report(0, true);
        queue.wait_for(|s| s.transfers[0].state == TransferState::Done);
        fs::rename(world.mac("a.jpg"), world.mac("b.jpg")).unwrap();
        let queue = if restarts {
            restart(&world, queue)
        } else {
            queue
        };
        queue.resume(&[second]);
        queue.replace(second);
        queue.end();
        assert_kept(&world, &contents(1));
        assert_kept(&world, &contents(2));
    }
}

#[test]
fn a_damaged_file_takes_back_every_answer() {
    for to_device in [false, true] {
        let world = World::new();
        let (first, second) = if to_device {
            world.write("1/a.jpg", &contents(1));
            world.write("2/a.jpg", &contents(9));
            (world.to_device("1/a.jpg"), world.to_device("2/a.jpg"))
        } else {
            world.put(10, "a.jpg", &contents(1));
            (world.file_to_mac("a.jpg"), add_second_folder(&world))
        };
        world.source.remove(&id(0));
        let queue = world.open();
        queue.add(move_all(vec![first], None)).unwrap();
        let operation = move_all(vec![second], Some(OnConflict::Replace));
        queue.add(operation).unwrap();
        let second = queue.last();
        queue.pause(&[second]);
        world.report(0, true);
        queue.wait_for(|s| s.transfers[0].state == TransferState::Done);
        queue.end();

        damage(&world, |record| record.starts_with(r#"{"File":"#));
        let queue = world.open();
        assert!(queue.damaged_file().is_some());
        queue.resume(&[second]);
        let transfer = queue.wait_for_answer(second);
        assert_eq!(transfer.state, TransferState::Asking);
        queue.end();
        assert_kept(&world, &contents(1));
        assert_kept(&world, &contents(9));
    }
}

/// Damages some records in the queue's file, and adds one that is fine at the end.
pub(super) fn damage(world: &World, is_wanted: impl Fn(&str) -> bool) {
    let text = fs::read_to_string(world.queue_file()).unwrap();
    let mut lines: Vec<_> = text.lines().map(String::from).collect();
    let last = lines.last().unwrap().clone();
    let mut count = 0;
    for line in lines
        .iter_mut()
        .skip(1)
        .filter(|line| is_wanted(&line[17..]))
    {
        line.replace_range(..1, "x");
        count += 1;
    }
    assert!(count > 0);
    lines.push(last);
    fs::write(world.queue_file(), lines.join("\n") + "\n").unwrap();
}

/// The user clicks twice, and the second click comes when there is a new question.
#[test]
fn a_second_click_does_not_answer_the_next_question() {
    let world = World::new();
    let item = add_second_folder(&world);
    world.write("a.jpg", b"old");
    let queue = world.open();
    queue.add(copy_all(vec![item])).unwrap();
    let id = queue.last();
    let old = queue.wait_for_answer(id).question.unwrap();
    world.write("a.jpg", b"newer");
    queue.decide(&[(id, old)], OnConflict::Replace);
    let new = queue.wait_for_answer(id).question.unwrap();
    assert_ne!(new, old);
    let check = |queue: &Queue| {
        let answers = [OnConflict::Replace, OnConflict::Skip, OnConflict::KeepBoth];
        for answer in answers {
            queue.decide(&[(id, old), (id, old)], answer);
        }
        queue.wait_until_idle();
        assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
        assert_kept(&world, b"newer");
    };
    check(&queue);
    // After a restart there is a new question, and none of the earlier ones counts.
    let queue = restart(&world, queue);
    let newest = queue.wait_for_answer(id).question.unwrap();
    assert!(newest != new && newest != old);
    queue.decide(&[(id, new)], OnConflict::Replace);
    check(&queue);
    queue.decide(&[(id, newest)], OnConflict::Replace);
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Done);
    assert_eq!(queue.question(id), None);
    queue.end();
}

/// Also not after a transfer was removed from the list, or its line can't be read.
#[test]
fn no_number_of_a_question_is_used_twice() {
    for is_damaged in [false, true] {
        let world = World::new();
        let item = add_second_folder(&world);
        world.write("a.jpg", b"old");
        let queue = world.open();
        world.source.remove(&id(0));
        queue.add(copy_all(vec![item.clone()])).unwrap();
        let first = queue.last();
        let mut other = copy_all(vec![item.clone()]);
        other.device = DeviceId::new("nobody".into());
        queue.add(other).unwrap();
        let other = queue.last();
        world.report(0, true);
        let old = queue.wait_for_answer(first).question.unwrap();
        // So the last line doesn't have the number of the question.
        queue.pause(&[other]);
        if is_damaged {
            queue.end();
            // Everything that holds the number.
            let number = format!(r#""asked":{}"#, old.0);
            damage(&world, |record| record.contains(&number));
        } else {
            queue.cancel(&[first, other]);
            queue.clear(&[first, other]);
            queue.wait_for(|s| s.transfers.is_empty());
            queue.end();
        }
        let queue = world.open();
        assert_eq!(queue.damaged_file().is_some(), is_damaged);
        queue.add(copy_all(vec![item])).unwrap();
        let second = queue.last();
        assert!(second.0 > old.0);
        let new = queue.wait_for_answer(second).question.unwrap();
        assert!(new.0 > old.0);
        queue.end();
    }
}

/// The folder of an earlier copy is away, like one on a drive that was unplugged.
#[test]
fn a_replace_counts_once_the_earlier_copy_can_be_found() {
    for (in_advance, goes_late) in [(true, false), (false, false), (true, true)] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        let mut second = add_second_folder(&world);
        world.source.remove(&id(0));
        let [old, new, away] = ["Old", "New", "Away"].map(|name| world.mac(name));
        fs::create_dir(&old).unwrap();
        world.write("New/a.jpg", b"old");
        let mut first = world.file_to_mac("a.jpg");
        for (item, folder) in [(&mut first, &old), (&mut second, &new)] {
            let Route::ToMac { into, .. } = item else {
                panic!("a copy to the Mac")
            };
            into.clone_from(folder);
        }
        let queue = world.open();
        queue.add(move_all(vec![first], None)).unwrap();
        let on_conflict = in_advance.then_some(OnConflict::Replace);
        queue.add(move_all(vec![second], on_conflict)).unwrap();
        let second = queue.last();
        queue.pause(&[second]);
        world.report(0, true);
        queue.wait_for(|s| s.transfers[0].state == TransferState::Done);

        if goes_late {
            // After the first look.
            let (old, away) = (old.clone(), away.clone());
            world.state().on_read = Some(Box::new(move |_, _| {
                let _ = fs::rename(&old, &away);
            }));
        } else {
            fs::rename(&old, &away).unwrap();
        }
        queue.resume(&[second]);
        if !in_advance {
            assert_eq!(queue.wait_for_answer(second).state, TransferState::Asking);
            queue.answer(second, OnConflict::Replace);
        }
        // Nobody is asked about something that can't be done.
        let transfer = queue.wait_for_answer(second);
        assert_eq!(transfer.state, TransferState::EarlierCopyMissing);
        assert_eq!(transfer.outcome.conflicts, 1);
        let conflict = transfer.outcome.first_conflict.as_deref();
        assert_eq!(conflict, Some("/DCIM/Other/a.jpg"));
        world.state().on_read = None;
        // Still away, also after a restart.
        queue.retry(&[second]);
        let state = TransferState::EarlierCopyMissing;
        assert_eq!(queue.wait_for_answer(second).state, state);
        let queue = restart(&world, queue);
        assert_eq!(queue.wait_for_answer(second).state, state);
        assert_kept(&world, b"old");

        fs::rename(&away, &old).unwrap();
        queue.retry(&[second]);
        assert_eq!(queue.wait_for_answer(second).state, TransferState::Done);
        queue.end();
        let files = [("New/a.jpg", contents(9)), ("Old/a.jpg", contents(1))];
        assert_eq!(world.mac_files(), map(files));
    }
}

/// What the user does with the copy of `a.jpg` before `b.jpg` is moved to its folder.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    /// It is moved to the place of `b.jpg`, in a way that nobody can follow.
    Moved,
    /// The same, and the phone gives no dates.
    MovedWithoutDate,
    /// The same, and then another file gets the name `a.jpg`.
    NameTaken { has_same_size: bool },
    /// The same, and that file also gets the copy's number, as on Linux.
    NumberTaken { has_same_size: bool },
    /// The copy was on a card, and is moved from there to the phone.
    MovedFromCard,
    /// It stays, and there was a file with the same contents in the place of `b.jpg`.
    HasTwin,
    /// The same, and the phone gives no dates.
    HasTwinWithoutDate,
}

impl Fate {
    fn stays(self) -> bool {
        matches!(self, Self::HasTwin | Self::HasTwinWithoutDate)
    }

    fn has_date(self) -> bool {
        !matches!(self, Self::MovedWithoutDate | Self::HasTwinWithoutDate)
    }
}

/// Changes what the queue has saved, while it doesn't run.
fn change_records(world: &World, change: impl Fn(&mut Record)) {
    let folder = world.files.path().join("queue");
    let (mut journal, mut loaded) = Journal::open(&folder, world.app.file_name()).unwrap();
    loaded.records.iter_mut().for_each(change);
    journal.rewrite(loaded.records.into_iter()).unwrap();
}

/// Returns how often the user was asked.
fn check_moved_copy(to_device: bool, fate: Fate) -> usize {
    let world = World::new();
    let items = if to_device {
        world.write("Out/a.jpg", &contents(1));
        world.write("Out/b.jpg", &contents(2));
        ["Out/a.jpg", "Out/b.jpg"].map(|path| world.to_device(path))
    } else {
        world.put(10, "a.jpg", &contents(1));
        world.put(11, "b.jpg", &contents(2));
        ["a.jpg", "b.jpg"].map(|name| world.file_to_mac(name))
    };
    world.source.remove(&id(0));
    let queue = world.open();
    for item in items {
        let operation = move_all(vec![item], Some(OnConflict::Replace));
        queue.add(operation).unwrap();
    }
    let second = queue.last();
    queue.pause(&[second]);
    world.report(0, true);
    queue.wait_for(|s| s.transfers[0].state == TransferState::Done);
    queue.end();
    let taken = match fate {
        Fate::NameTaken {
            has_same_size: true,
        }
        | Fate::NumberTaken {
            has_same_size: true,
        } => Some(vec![7; contents(1).len()]),
        Fate::NameTaken { .. } | Fate::NumberTaken { .. } => Some(contents(7)),
        _ => None,
    };
    if to_device {
        let mut state = world.state();
        let items = state.folders.get_mut(&CAMERA).unwrap();
        let mut given = None;
        for item in items.iter_mut() {
            if let Item::Known(_, entry) = item {
                entry.modified = entry.modified.filter(|_| fate.has_date());
                given = entry.modified;
            }
        }
        if !fate.stays() {
            items.clear();
        }
        state.put(CAMERA, 50, "b.jpg", given, &contents(1));
        if let Some(taken) = taken {
            state.put(CAMERA, 51, "a.jpg", Some(DATE), &taken);
        }
    } else {
        let [a, b] = ["a.jpg", "b.jpg"].map(|name| world.mac(name));
        let time = fs::metadata(&a).unwrap().modified().unwrap();
        fs::copy(&a, &b).unwrap();
        let file = fs::File::options().write(true).open(&b).unwrap();
        file.set_modified(time).unwrap();
        // Otherwise the next file is written into the same one.
        if !fate.stays() && !matches!(fate, Fate::NumberTaken { .. }) {
            fs::remove_file(&a).unwrap();
        }
        if let Some(taken) = taken {
            fs::write(&a, taken).unwrap();
        }
    }
    change_records(&world, |record| match record {
        Record::Transfer(saved) if saved.id != second.0 && fate == Fate::MovedFromCard => {
            saved.storage.name = "Card".into();
        }
        Record::File { file, .. } if !fate.has_date() => file.modified = None,
        _ => {}
    });
    let queue = world.open();
    queue.resume(&[second]);
    let mut count = 0;
    while queue.wait_for_answer(second).state == TransferState::Asking {
        assert_kept(&world, &contents(1));
        count += 1;
        assert!(count < 5, "the answer never counts");
        queue.answer(second, OnConflict::Replace);
    }
    assert_eq!(queue.wait_for_answer(second).state, TransferState::Done);
    queue.end();
    count
}

#[test]
fn a_file_that_looks_like_a_moved_copy_is_asked_about_once() {
    for to_device in [false, true] {
        assert_eq!(check_moved_copy(to_device, Fate::Moved), 1);
        // The copy is still where it was, so this is another file.
        assert_eq!(check_moved_copy(to_device, Fate::HasTwin), 0);
    }
    assert_eq!(check_moved_copy(true, Fate::MovedWithoutDate), 1);
    // The size alone doesn't prove that the copy is still there.
    assert_eq!(check_moved_copy(true, Fate::HasTwinWithoutDate), 1);
}

#[test]
fn a_moved_copy_is_asked_about_although_its_old_name_is_taken() {
    for has_same_size in [false, true] {
        let fate = Fate::NumberTaken { has_same_size };
        assert_eq!(check_moved_copy(false, fate), 1);
        for to_device in [false, true] {
            let fate = Fate::NameTaken { has_same_size };
            assert_eq!(check_moved_copy(to_device, fate), 1);
        }
    }
}

#[test]
fn a_copy_that_was_moved_from_a_card_is_asked_about() {
    assert_eq!(check_moved_copy(true, Fate::MovedFromCard), 1);
}

/// One was renamed on the phone, and then the next one got its old name. All have the same
/// size and date.
#[test]
fn a_file_is_not_taken_for_two_copies() {
    let world = World::new();
    let all = [1, 2, 3].map(|number| vec![number; 1600]);
    let time = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_780_000_000);
    let items = ["1/a.jpg", "2/a.jpg", "3/b.jpg"];
    for (path, contents) in items.iter().zip(&all) {
        world.write(path, contents);
        let file = fs::File::options().write(true).open(world.mac(path));
        file.unwrap().set_modified(time).unwrap();
    }
    world.source.remove(&id(0));
    let queue = world.open();
    let ids = items.map(|path| {
        let item = world.to_device(path);
        let operation = move_all(vec![item], Some(OnConflict::Replace));
        queue.add(operation).unwrap();
        queue.last()
    });
    queue.pause(&ids);
    world.report(0, true);
    let resume = |id| {
        queue.resume(&[id]);
        queue.wait_for_answer(id).state
    };
    assert_eq!(resume(ids[0]), TransferState::Done);
    for item in world.state().folders.get_mut(&CAMERA).unwrap() {
        if let Item::Known(_, entry) = item {
            entry.name = "b.jpg".into();
        }
    }
    assert_eq!(resume(ids[1]), TransferState::Done);
    assert_eq!(resume(ids[2]), TransferState::Asking);
    queue.end();
    for contents in &all {
        assert_kept(&world, contents);
    }
}

/// The user is asked about an older duplicate of a moved copy, and moves the copy over it before
/// answering. The file there keeps its number.
#[test]
fn an_answer_does_not_cover_a_copy_that_was_moved_there_since() {
    for is_gone_before in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        world.put(11, "b.jpg", &contents(2));
        let [a, b] = ["a.jpg", "b.jpg"].map(|name| world.mac(name));
        world.source.remove(&id(0));
        let queue = world.open();
        let [first, second] = ["a.jpg", "b.jpg"].map(|name| {
            let item = world.file_to_mac(name);
            queue.add(move_all(vec![item], None)).unwrap();
            queue.last()
        });
        queue.pause(&[second]);
        world.report(0, true);
        assert_eq!(queue.wait_for_answer(first).state, TransferState::Done);

        let time = modified(&a);
        // Like "cp -p".
        let copy_over = || {
            fs::write(&b, fs::read(&a).unwrap()).unwrap();
            let file = fs::File::options().write(true).open(&b).unwrap();
            file.set_modified(time).unwrap();
            fs::metadata(&b).unwrap().ino()
        };
        let number = copy_over();
        if is_gone_before {
            fs::remove_file(&a).unwrap();
        }
        queue.resume(&[second]);
        assert_eq!(queue.wait_for_answer(second).state, TransferState::Asking);
        if !is_gone_before {
            assert_eq!(copy_over(), number);
            fs::remove_file(&a).unwrap();
        }
        queue.answer(second, OnConflict::Replace);
        if !is_gone_before {
            assert_eq!(queue.wait_for_answer(second).state, TransferState::Asking);
            assert_kept(&world, &contents(1));
            queue.answer(second, OnConflict::Replace);
        }
        // Once the user has seen it, the answer counts.
        assert_eq!(queue.wait_for_answer(second).state, TransferState::Done);
        queue.end();
        assert_eq!(world.mac_files(), map([("b.jpg", contents(2))]));
    }
}

/// One of two files that a question was about has to be asked about again. The other one is
/// still covered.
#[test]
fn a_question_about_one_file_keeps_the_answer_about_another() {
    let world = World::new();
    let first = add_second_folder(&world);
    world.put(10, "x.jpg", &contents(1));
    world.put(11, "y.jpg", &contents(2));
    let (queue, second) = after_first(&world, first, world.camera_to_mac());
    fs::create_dir_all(world.mac("Camera")).unwrap();
    let date = modified(&world.mac("a.jpg"));
    write_dated(&world.mac("Camera/x.jpg"), &contents(9), date);
    world.write("Camera/y.jpg", b"old");
    queue.resume(&[second]);
    assert_eq!(queue.wait_for_answer(second).state, TransferState::Asking);
    fs::rename(world.mac("a.jpg"), world.mac("moved.jpg")).unwrap();
    queue.answer(second, OnConflict::Replace);
    let transfer = queue.wait_for_answer(second);
    assert_eq!(transfer.state, TransferState::Asking);
    assert_eq!(transfer.outcome.conflicts, 1);
    queue.answer(second, OnConflict::Replace);
    assert_eq!(queue.wait_for_answer(second).state, TransferState::Done);
    queue.end();
    let files = world.mac_files();
    assert_eq!(files["Camera/x.jpg"], contents(1));
    assert_eq!(files["Camera/y.jpg"], contents(2));
    assert_eq!(files["moved.jpg"], contents(9));
}

/// The copy was renamed before the question, and was moved over the file after it.
#[test]
fn an_answer_does_not_cover_a_copy_that_was_gone_already_and_moved_there_since() {
    let world = World::new();
    let first = add_second_folder(&world);
    world.put(10, "x.jpg", &contents(1));
    let (queue, second) = after_first(&world, first, world.file_to_mac("x.jpg"));
    let date = modified(&world.mac("a.jpg"));
    let x = world.mac("x.jpg");
    write_dated(&x, &contents(9), date);
    fs::rename(world.mac("a.jpg"), world.mac("moved.jpg")).unwrap();
    queue.resume(&[second]);
    assert_eq!(queue.wait_for_answer(second).state, TransferState::Asking);
    write_dated(&x, &contents(9), date);
    fs::remove_file(world.mac("moved.jpg")).unwrap();
    queue.answer(second, OnConflict::Replace);
    assert_eq!(queue.wait_for_answer(second).state, TransferState::Asking);
    assert_kept(&world, &contents(9));
    queue.answer(second, OnConflict::Replace);
    assert_eq!(queue.wait_for_answer(second).state, TransferState::Done);
    queue.end();
}

/// Moves the first item. The second one is to be copied, and is paused.
fn after_first(world: &World, first: Route, second: Route) -> (Queue, TransferId) {
    world.source.remove(&id(0));
    let queue = world.open();
    queue.add(move_all(vec![first], None)).unwrap();
    let first = queue.last();
    queue.add(copy_all(vec![second])).unwrap();
    let second = queue.last();
    queue.pause(&[second]);
    world.report(0, true);
    assert_eq!(queue.wait_for_answer(first).state, TransferState::Done);
    (queue, second)
}

/// The user has moved the only copy to another drive, and the drive where it was made is
/// away when the next file with this name comes.
#[test]
fn a_moved_copy_is_asked_about_although_its_drive_is_away() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    let mut second = add_second_folder(&world);
    let mut first = world.file_to_mac("a.jpg");
    let [old, new, away] = ["Old", "New", "Away"].map(|name| world.mac(name));
    for (item, folder) in [(&mut first, &old), (&mut second, &new)] {
        fs::create_dir(folder).unwrap();
        let Route::ToMac { into, .. } = item else {
            panic!("a copy to the Mac")
        };
        into.clone_from(folder);
    }
    world.source.remove(&id(0));
    let queue = world.open();
    queue.add(move_all(vec![first], None)).unwrap();
    let operation = move_all(vec![second], Some(OnConflict::Replace));
    queue.add(operation).unwrap();
    let second = queue.last();
    queue.pause(&[second]);
    world.report(0, true);
    queue.wait_for(|s| s.transfers[0].state == TransferState::Done);

    let time = fs::metadata(old.join("a.jpg")).unwrap().modified().unwrap();
    fs::copy(old.join("a.jpg"), new.join("a.jpg")).unwrap();
    let file = fs::File::options().write(true).open(new.join("a.jpg"));
    file.unwrap().set_modified(time).unwrap();
    fs::remove_file(old.join("a.jpg")).unwrap();
    fs::rename(&old, &away).unwrap();

    queue.resume(&[second]);
    let transfer = queue.wait_for_answer(second);
    if transfer.state == TransferState::EarlierCopyMissing {
        // Without a question, the answer in advance would count now.
        fs::rename(&away, &old).unwrap();
        queue.retry(&[second]);
        queue.wait_for_answer(second);
        assert_kept(&world, &contents(1));
    }
    assert_eq!(transfer.state, TransferState::Asking);
    // Once the user has seen it, the answer counts as soon as it can.
    queue.answer(second, OnConflict::Replace);
    let state = queue.wait_for_answer(second).state;
    assert_eq!(state, TransferState::EarlierCopyMissing);
    assert_kept(&world, &contents(1));
    fs::rename(&away, &old).unwrap();
    queue.retry(&[second]);
    assert_eq!(queue.wait_for_answer(second).state, TransferState::Done);
    queue.end();
    assert_eq!(world.mac_files(), map([("New/a.jpg", contents(9))]));
}

/// The app was killed after a copy had its name, before that was noted. Two transfers want
/// the same name there. `meanwhile` runs before the app starts again.
fn after_unnoted_copy(to_device: bool, meanwhile: impl Fn(&World)) -> (World, Queue) {
    let mut world = World::new();
    let (first, second) = if to_device {
        world.write("1/a.jpg", &contents(1));
        world.write("2/a.jpg", &contents(9));
        (world.to_device("1/a.jpg"), world.to_device("2/a.jpg"))
    } else {
        world.put(10, "a.jpg", &contents(1));
        (world.file_to_mac("a.jpg"), add_second_folder(&world))
    };
    world.source.remove(&id(0));
    let picture = Arc::new(Mutex::new(Vec::new()));
    let (file, shared) = (world.queue_file(), Arc::clone(&picture));
    world.hooks.on_step = Some(Arc::new(move |_| {
        let text = fs::read(&file).unwrap_or_default();
        if !String::from_utf8_lossy(&text).contains(r#"{"File":{"id""#) {
            *shared.lock().unwrap() = text;
        }
    }));
    let queue = world.open();
    queue.add(copy_all(vec![first])).unwrap();
    queue
        .add(move_all(vec![second], Some(OnConflict::Replace)))
        .unwrap();
    queue.pause(&[queue.last()]);
    world.report(0, true);
    queue.wait_for(|s| s.transfers[0].state == TransferState::Done);
    queue.end();
    world.hooks.on_step = None;
    let picture = std::mem::take(&mut *picture.lock().unwrap());
    assert!(String::from_utf8_lossy(&picture).contains(r#"{"Begin":"#));
    fs::write(world.queue_file(), picture).unwrap();
    meanwhile(&world);
    let queue = world.open();
    (world, queue)
}

/// What happens before the app starts again.
type Meanwhile<'a> = &'a dyn Fn(&World);

/// Something about the file isn't as it was when the copy got its name.
#[test]
fn a_file_that_only_looks_like_the_copy_does_not_count() {
    let other = || vec![7; contents(1).len()];
    // Its number says nothing on a phone, so the date has to be the same.
    let has_date_on_phone = |world: &World| {
        let date = Some(DateTime { second: 6, ..DATE });
        let mut state = world.state();
        state.folders.insert(CAMERA, Vec::new());
        state.put(CAMERA, 20, "a.jpg", date, &other());
    };
    let has_number = |world: &World| {
        let (old, new) = (world.mac("a.jpg"), world.mac("new"));
        write_dated(&new, &other(), modified(&old));
        fs::rename(new, old).unwrap();
    };
    // These two keep the number of the file.
    let has_size = |world: &World| {
        let path = world.mac("a.jpg");
        write_dated(&path, b"shorter", modified(&path));
    };
    let has_date = |world: &World| {
        let path = world.mac("a.jpg");
        let later = modified(&path) + Duration::from_mins(1);
        write_dated(&path, &other(), later);
    };
    // As if another drive was connected at the same path.
    let is_in_another_folder = |world: &World| {
        let (folder, away) = (world.mac(""), world.files.path().join("away"));
        fs::rename(&folder, &away).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::rename(away.join("a.jpg"), folder.join("a.jpg")).unwrap();
    };
    let cases: [(bool, Meanwhile); 5] = [
        (true, &has_date_on_phone),
        (false, &has_number),
        (false, &has_size),
        (false, &has_date),
        (false, &is_in_another_folder),
    ];
    for (number, (to_device, change)) in cases.into_iter().enumerate() {
        let (_world, queue) = after_unnoted_copy(to_device, change);
        let transfer = queue.wait_for_answer(queue.ids()[0]);
        assert_eq!(transfer.state, TransferState::Asking, "case {number}");
        assert_eq!(transfer.outcome.copied, 0, "case {number}");
        queue.end();
    }
}

fn modified(path: &Path) -> SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

/// Writes into the file that is there, if there is one.
fn write_dated(path: &Path, contents: &[u8], date: SystemTime) {
    fs::write(path, contents).unwrap();
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(date).unwrap();
}

#[test]
fn a_copy_that_is_recognised_after_a_crash_is_protected_too() {
    for to_device in [false, true] {
        let (world, queue) = after_unnoted_copy(to_device, |_| {});
        let ids = queue.ids();
        assert_eq!(queue.wait_for_answer(ids[0]).state, TransferState::Done);
        queue.resume(&ids[1..]);
        let transfer = queue.wait_for_answer(ids[1]);
        assert_eq!(transfer.state, TransferState::Failed);
        let failure = &transfer.outcome.failures[0];
        assert_eq!(failure.error, TransferError::NameTaken);
        queue.end();
        if to_device {
            assert_eq!(world.phone_files()["/DCIM/Camera/a.jpg"], contents(1));
        } else {
            assert_eq!(world.mac_files()["a.jpg"], contents(1));
        }
    }
}

/// After a crash, a file with the right name, size and date is there, but another transfer
/// has put it there.
#[test]
fn a_copy_of_another_transfer_does_not_count_as_ones_own() {
    let other = vec![7; contents(9).len()];
    for to_device in [false, true] {
        let world = World::new();
        let (first, second, original) = if to_device {
            world.write("1/a.jpg", &other);
            world.write("2/a.jpg", &contents(9));
            let path = world.mac("2/a.jpg");
            let modified = fs::metadata(path).unwrap();
            let stamp = Stamp::Mac(modified.mtime(), modified.mtime_nsec());
            let [first, second] = ["1/a.jpg", "2/a.jpg"].map(|path| world.to_device(path));
            (first, second, ("a.jpg", stamp))
        } else {
            world.put(10, "a.jpg", &other);
            let first = world.file_to_mac("a.jpg");
            let original = ("/DCIM/Other/a.jpg", Stamp::Device(DATE));
            (first, add_second_folder(&world), original)
        };
        world.source.remove(&id(0));
        let queue = world.open();
        queue.add(copy_all(vec![first])).unwrap();
        queue.add(copy_all(vec![second])).unwrap();
        let second = queue.last();
        queue.pause(&[second]);
        world.report(0, true);
        queue.wait_for(|s| s.transfers[0].state == TransferState::Done);
        queue.end();
        // The second one was being copied when the app was killed. Nothing is left of it.
        let copy = Unfinished {
            original: Version {
                path: original.0.into(),
                size: contents(9).len() as u64,
                stamp: original.1,
            },
            temporary: if to_device {
                Temporary::Device {
                    folder: "/DCIM/Camera".into(),
                    name: ".ferry-0123456789abcdef.partial".into(),
                }
            } else {
                Temporary::Mac { place: 1 }
            },
            is_repeated: false,
            mark: None,
            arrived: 0,
            is_doubted: false,
        };
        let folder = world.files.path().join("queue");
        let (mut journal, loaded) = Journal::open(&folder, world.app.file_name()).unwrap();
        let begin = Record::Begin { id: second.0, copy };
        let records = loaded.records.into_iter().chain([begin]);
        journal.rewrite(records).unwrap();
        drop(journal);

        let queue = world.open();
        queue.resume(&[second]);
        let transfer = queue.wait_for_answer(second);
        assert_eq!(transfer.state, TransferState::Asking);
        assert_eq!(transfer.outcome.copied, 0);
        queue.end();
    }
}

/// Two transfers have noted that their copy is about to get the same name on the phone. Only
/// the user can tell whose file is there. The same goes for a mark in a damaged file, which
/// may have lost the note about the copy of another transfer.
#[test]
fn a_mark_that_proves_nothing_does_not_count() {
    for is_damaged in [false, true] {
        let world = World::new();
        let count = if is_damaged { 1 } else { 2 };
        let mut begun = Vec::new();
        world.source.remove(&id(0));
        let queue = world.open();
        // Something that can be damaged.
        world.write("other.jpg", &contents(3));
        queue.pause_new(world.to_device("other.jpg"));
        for number in 1..=count {
            let path = format!("{number}/a.jpg");
            world.write(&path, &contents(9));
            queue.pause_new(world.to_device(&path));
            let modified = fs::metadata(world.mac(&path)).unwrap();
            let name = format!(".ferry-000000000000000{number}.partial");
            begun.push(Record::Begin {
                id: queue.last().0,
                copy: Unfinished {
                    original: Version {
                        path: "a.jpg".into(),
                        size: contents(9).len() as u64,
                        stamp: Stamp::Mac(modified.mtime(), modified.mtime_nsec()),
                    },
                    temporary: Temporary::Device {
                        folder: "/DCIM/Camera".into(),
                        name,
                    },
                    is_repeated: false,
                    mark: Some(Mark::Device {
                        path: "/DCIM/Camera/a.jpg".into(),
                        modified: Some(DATE),
                    }),
                    arrived: 0,
                    is_doubted: false,
                },
            });
        }
        let ids = queue.ids();
        queue.end();
        world.put(20, "a.jpg", &vec![7; contents(9).len()]);
        let folder = world.files.path().join("queue");
        let (mut journal, loaded) = Journal::open(&folder, world.app.file_name()).unwrap();
        let records = loaded.records.into_iter().chain(begun);
        journal.rewrite(records).unwrap();
        drop(journal);
        if is_damaged {
            damage(&world, |record| record.contains("other.jpg"));
        }

        world.report(0, true);
        let queue = world.open();
        assert_eq!(queue.damaged_file().is_some(), is_damaged);
        queue.resume(&ids[1..]);
        for id in &ids[1..] {
            let transfer = queue.wait_for_answer(*id);
            assert_eq!(transfer.state, TransferState::Asking);
            assert_eq!(transfer.outcome.copied, 0);
        }
        // Whoever looks again finds no mark either.
        for id in &ids[1..] {
            queue.answer(*id, OnConflict::KeepBoth);
            assert_eq!(queue.wait_for_answer(*id).state, TransferState::Done);
            let copy = one(queue.copies(*id)).copy;
            assert_ne!(copy, "/DCIM/Camera/a.jpg");
            assert_eq!(world.phone_files()[&copy], contents(9));
        }
        queue.end();
    }
}

/// Puts `/DCIM/Camera/a.jpg` and `/DCIM/Other/a.jpg` on the phone. Returns their transfers.
pub(super) fn put_equal_photos(world: &World) -> [Route; 2] {
    world.put(10, "a.jpg", &vec![7; contents(9).len()]);
    [world.file_to_mac("a.jpg"), add_second_folder(world)]
}

/// Transfers of [`put_equal_photos`] have noted the same number for their copies. exFAT gives
/// that of a deleted file to another one. The file on the Mac is the copy of the second one.
pub(super) fn add_equal_marks(world: &World, ids: [TransferId; 2]) {
    let date = jiff::civil::datetime(2026, 7, 1, 12, 30, 5, 0);
    let date = jiff::tz::TimeZone::system().to_timestamp(date).unwrap();
    let date = Duration::from_secs(date.as_second().unsigned_abs());
    let date = SystemTime::UNIX_EPOCH + date;
    write_dated(&world.mac("a.jpg"), &contents(9), date);
    let number = |path| fs::metadata(world.mac(path)).unwrap().ino();
    let mark = Mark::Mac {
        folder: number(""),
        file: number("a.jpg"),
    };
    let begun = ids.into_iter().zip(["Camera", "Other"]);
    let begun = begun.map(|(id, folder)| Record::Begin {
        id: id.0,
        copy: Unfinished {
            original: Version {
                path: format!("/DCIM/{folder}/a.jpg"),
                size: contents(9).len() as u64,
                stamp: Stamp::Device(DATE),
            },
            temporary: Temporary::Mac { place: id.0 },
            is_repeated: false,
            mark: Some(mark.clone()),
            arrived: 0,
            is_doubted: false,
        },
    });
    let folder = world.files.path().join("queue");
    let (mut journal, loaded) = Journal::open(&folder, world.app.file_name()).unwrap();
    let records = loaded.records.into_iter().chain(begun);
    journal.rewrite(records).unwrap();
}

/// Like [`a_mark_that_proves_nothing_does_not_count`]. Each transfer is looked at more than
/// once, also after a restart or together with the other one.
#[test]
fn equal_marks_on_the_mac_never_count() {
    for (restarts, together) in [(false, false), (true, false), (false, true)] {
        let world = World::new();
        let items = put_equal_photos(&world);
        world.source.remove(&id(0));
        let queue = world.open();
        for item in items {
            queue.pause_new(item);
        }
        let ids = [queue.ids()[0], queue.ids()[1]];
        queue.end();
        add_equal_marks(&world, ids);

        let mut queue = world.open();
        let first = if together { &ids[..] } else { &ids[..1] };
        queue.resume(first);
        world.report(0, true);
        for id in first {
            assert_eq!(queue.wait_for_answer(*id).state, TransferState::Asking);
        }
        if restarts {
            queue.end();
            queue = world.open();
            queue.wait_for_answer(ids[0]);
        }
        queue.answer(ids[0], OnConflict::KeepBoth);
        assert_eq!(queue.wait_for_answer(ids[0]).state, TransferState::Done);
        assert_eq!(one(queue.copies(ids[0])).copy, "a 2.jpg");
        queue.resume(&ids[1..]);
        assert_eq!(queue.wait_for_answer(ids[1]).state, TransferState::Asking);
        queue.end();
        let copy = vec![7; contents(9).len()];
        let expected = map([("a 2.jpg", copy), ("a.jpg", contents(9))]);
        assert_eq!(world.mac_files(), expected);
    }
}

/// The old file on the phone is another one than in the list that was read last, although
/// it still has the same size.
#[test]
fn a_file_that_changes_right_before_it_is_replaced_stays() {
    let mut world = World::new();
    world.write("a.jpg", &contents(1));
    world.put(20, "a.jpg", b"old");
    let phone = world.phones[0].clone();
    world.hooks.on_step = Some(Arc::new(move |step| {
        if step != "the phone has a whole file" {
            return;
        }
        let mut state = phone.state();
        let mut later = state.folders.clone();
        for item in later.get_mut(&CAMERA).unwrap() {
            if let Item::Known(id, entry) = item
                && id.0 == 20
            {
                entry.modified = Some(DateTime { second: 6, ..DATE });
            }
        }
        state.folders_later = Some(later);
    }));
    let queue = world.open();
    let item = world.to_device("a.jpg");
    let operation = NewOperation {
        on_conflict: Some(OnConflict::Replace),
        ..copy_all(vec![item])
    };
    queue.add(operation).unwrap();
    let transfer = queue.wait_for_answer(queue.last());
    assert_eq!(transfer.state, TransferState::Asking);
    queue.end();
    assert_eq!(
        world.phone_files(),
        map([("/DCIM/Camera/a.jpg", b"old".into())])
    );
}
