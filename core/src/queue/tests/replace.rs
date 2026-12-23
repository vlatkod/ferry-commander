// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! "Replace" only replaces what the user was asked about, and never a copy that the queue
//! has made. In most of these tests such a copy is the only one there is.

use std::time::SystemTime;

use super::*;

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
    fn wait_for_answer(&self, id: TransferId) -> Transfer {
        let snapshot = self.wait_for(|snapshot| {
            let mut transfers = snapshot.transfers.iter();
            transfers
                .any(|t| t.id == id && (t.state.is_finished() || t.state == TransferState::Asking))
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
            self.decide(&[id], OnConflict::Replace);
        }
        self.wait_for_answer(id)
    }

    fn last(&self) -> TransferId {
        TransferId(self.0.board().next_id() - 1)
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
        queue.decide(&[id], OnConflict::Replace);
        let transfer = queue.wait_for_answer(id);
        assert_eq!(transfer.state, TransferState::Asking);
        assert_eq!(transfer.outcome.conflicts, 1);
        assert_kept(&world, b"newer");
        // Now it is what the user was asked about, also after a restart.
        world.source.remove(&super::id(0));
        queue.decide(&[id], OnConflict::Replace);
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
    queue.decide(&[id], OnConflict::Replace);
    assert_eq!(queue.wait_for_answer(id).state, TransferState::Asking);
    assert_kept(&world, b"new");
    queue.decide(&[id], OnConflict::Replace);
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
        assert_eq!(queue.replace(second).state, TransferState::Asking);
        queue.decide(&[second], OnConflict::KeepBoth);
        let transfer = queue.wait_for_answer(second);
        assert_eq!(transfer.state, TransferState::Done);
        queue.end();
        assert_kept(&world, b"edited");
        assert_kept(&world, &contents(9));
    }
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
    queue.decide(&[transfer.id], OnConflict::Replace);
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
    queue.decide(&[id], OnConflict::Replace);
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
