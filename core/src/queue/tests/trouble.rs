// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Devices that fail again and again, and decisions that come at a bad moment.

use super::*;
use crate::queue::board::Block;

#[test]
fn a_phone_that_fails_whenever_a_folder_is_read_is_not_asked_for_ever() {
    // It breaks off, or is busy.
    for error in [Error::Disconnected, Error::NotReady] {
        let world = World::new();
        world.put(10, "a.jpg", &contents(1));
        world.state().list_error = Some(error);
        let queue = world.open();
        queue.add(copy_all(vec![world.camera_to_mac()])).unwrap();
        reconnect_until_over(&world, &queue);
        let transfer = one(queue.wait_for_all(TransferState::Failed));
        assert_eq!(transfer.outcome.error, Some(TransferError::ConnectionEnds));
        assert_eq!(world.state().lists, 5);

        world.state().list_error = None;
        world.connect_again();
        queue.retry(&[transfer.id]);
        queue.wait_for_all(TransferState::Done);
        queue.end();
    }
}

impl World {
    /// Closes the connection if there is one, and opens a new one.
    pub(super) fn connect_again(&self) {
        self.state().broken = true;
        block_on(async {
            if let (Some(session), _) = self.manager.opened(&id(0)).await {
                let _ = session.storages().await;
            }
        });
        self.connect(0);
    }

    pub(super) fn devices(&self) -> Option<DeviceSnapshot> {
        let mut context = Context::from_waker(Waker::noop());
        match self.source.poll_next(0, &mut context) {
            Poll::Ready(devices) => devices,
            Poll::Pending => None,
        }
    }
}

#[test]
fn a_busy_phone_is_left_alone_for_a_while() {
    let mut world = World::new();
    world.rest = Duration::from_hours(1);
    world.put(10, "a.jpg", &contents(1));
    world.state().list_error = Some(Error::NotReady);
    let queue = world.open();
    queue.add(copy_all(vec![world.camera_to_mac()])).unwrap();
    queue.wait_for_all(TransferState::Locked);
    world.state().list_error = None;
    world.report(0, true);
    {
        let mut board = queue.0.board();
        // The watch says that the phone is ready.
        board.update_devices(world.devices().as_ref());
        assert_eq!(board.state(1), Some(TransferState::Locked));
        let rest = board.wake(Instant::now()).unwrap();
        // Twice as long after each failure.
        assert!(rest > Duration::from_hours(1) && rest <= Duration::from_hours(2));
        assert_eq!(board.state(1), Some(TransferState::Locked));
        assert_eq!(board.wake(Instant::now() + rest), None);
    }
    queue.0.alarm.ring();
    queue.wait_for_all(TransferState::Done);
    queue.end();
}

#[test]
fn a_phone_that_is_only_unplugged_is_no_failure() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.source.remove(&id(0));
    let queue = world.open();
    queue.add(copy_all(vec![world.camera_to_mac()])).unwrap();
    // The watch is late: it says that a phone is ready that the user has ejected.
    block_on(world.manager.close(&id(0)));
    for _ in 0..10 {
        world.report(0, true);
        queue.0.board().update_devices(world.devices().as_ref());
        queue.0.alarm.ring();
        queue.wait_for_all(TransferState::Interrupted);
        queue.0.board().block(1, &id(0), Block::Connection(0));
    }
    world.connect(0);
    queue.wait_for_all(TransferState::Done);
    queue.end();
}

/// A copy to the phone that is to replace `old`, and is paused or canceled at once when
/// it runs.
fn replace_on_phone(world: &World) -> Queue {
    world.write("Out/a.jpg", &contents(1));
    world.put(20, "a.jpg", b"old");
    let queue = world.open();
    let mut operation = copy_all(vec![world.to_device("Out/a.jpg")]);
    operation.moves = true;
    operation.on_conflict = Some(OnConflict::Replace);
    queue.add(operation).unwrap();
    queue
}

#[test]
fn a_cancel_stays_a_cancel_when_a_pause_follows() {
    let world = World::new();
    world.put(10, "a.jpg", &long());
    let (go, is_held) = hold(&world, 1000);
    let queue = world.open();
    queue
        .add(copy_all(vec![world.file_to_mac("a.jpg")]))
        .unwrap();
    is_held.recv_timeout(LIMIT).unwrap();
    queue.cancel(&queue.ids());
    queue.pause(&queue.ids());
    drop(go);
    queue.wait_for(|s| !s.transfers[0].state.is_running());
    queue.wait_for_all(TransferState::Canceled);
    queue.end();
}

/// The app is killed while a copy is still stopping.
#[test]
fn what_the_user_wanted_is_saved_before_the_copy_has_stopped() {
    type Action = fn(&Queue, &[TransferId]);
    let actions: [(Action, TransferState); 2] = [
        (Queue::pause, TransferState::Paused),
        (Queue::cancel, TransferState::Canceled),
    ];
    for (action, state) in actions {
        let world = World::new();
        world.put(10, "a.jpg", &long());
        let (go, is_held) = hold(&world, 1000);
        let queue = world.open();
        queue
            .add(copy_all(vec![world.file_to_mac("a.jpg")]))
            .unwrap();
        is_held.recv_timeout(LIMIT).unwrap();
        action(&queue, &queue.ids());
        let saved = fs::read(world.queue_file()).unwrap();
        drop(go);
        queue.end();
        fs::write(world.queue_file(), saved).unwrap();
        let queue = world.open();
        queue.wait_for_all(state);
        queue.end();
    }
}

#[test]
fn a_replaced_file_gets_its_name_back() {
    // The phone is unplugged right after it has renamed the old file, and the app is
    // killed. So nobody has noted anything.
    // Its name can be taken by then, and the file can be another one.
    for (is_free, is_ours) in [(true, true), (false, true), (true, false)] {
        let mut world = World::new();
        let changes = AtomicUsize::new(0);
        let saved = Arc::new(Mutex::new(None));
        let (file, picture, phone) = (
            world.queue_file(),
            Arc::clone(&saved),
            world.phones[0].clone(),
        );
        world.hooks.on_step = Some(Arc::new(move |step| {
            if step == "the phone was changed" && changes.fetch_add(1, Ordering::SeqCst) == 0 {
                *picture.lock().unwrap() = Some(fs::read(&file).unwrap());
                phone.state().broken = true;
            }
        }));
        let queue = replace_on_phone(&world);
        queue.wait_for_all(TransferState::Interrupted);
        queue.end();
        world.hooks.on_step = None;
        fs::write(world.queue_file(), saved.lock().unwrap().take().unwrap()).unwrap();
        let files = world.phone_files();
        assert_eq!(files["/DCIM/Camera/a.ferry-old.jpg"], b"old");
        assert_eq!(files.len(), 2);
        world.source.remove(&id(0));
        let queue = world.open();
        queue.cancel(&queue.ids());
        queue.wait_for_all(TransferState::Canceled);
        let mut old = b"old".to_vec();
        if !is_ours {
            old = b"foreign".to_vec();
            let mut state = world.state();
            let items = state.folders.get_mut(&CAMERA).unwrap();
            items.retain(|item| !matches!(item, Item::Known(id, _) if id.0 == 20));
            drop(state);
            world.put(21, "a.ferry-old.jpg", &old);
        }
        if !is_free {
            world.put(30, "a.jpg", b"new");
        }
        world.connect(0);
        let is_clean = |s: &QueueSnapshot| {
            !world
                .phone_files()
                .keys()
                .any(|name| name.contains(".partial"))
                && s.revision > 0
        };
        while !is_clean(&queue.wait_for(|_| true)) {
            thread::yield_now();
        }
        queue.wait_until_idle();
        let transfer = one(queue.wait_for(|_| true).transfers.clone());
        let aside = "/DCIM/Camera/a.ferry-old.jpg";
        let mut expected = BTreeMap::new();
        if is_free && is_ours {
            expected.insert("/DCIM/Camera/a.jpg".into(), old);
            assert_eq!(transfer.outcome.leftovers, []);
        } else {
            expected.insert(aside.into(), old);
            let left = QueueLeftover::OnDevice {
                path: device_path(aside),
                kind: LeftoverKind::Replaced,
            };
            assert_eq!(transfer.outcome.leftovers, [left]);
        }
        if !is_free {
            expected.insert("/DCIM/Camera/a.jpg".into(), b"new".into());
        }
        assert_eq!(world.phone_files(), expected);
        assert!(world.mac("Out/a.jpg").exists());
        queue.end();
    }
}

/// The original on the phone gets another date, or another name, right before it is to
/// be deleted. Both show that it isn't what was copied.
#[test]
fn a_phone_original_with_another_date_or_name_stays() {
    let later = DateTime { second: 6, ..DATE };
    for (name, date) in [("a.jpg", later), ("b.jpg", DATE)] {
        let mut world = World::new();
        world.put(10, "a.jpg", &contents(1));
        let phone = world.phones[0].clone();
        let is_named = AtomicUsize::new(0);
        world.hooks.on_step = Some(Arc::new(move |step| match step {
            "the copy has its name" => is_named.store(1, Ordering::SeqCst),
            // The note that the original is about to go.
            "appended" if is_named.swap(0, Ordering::SeqCst) == 1 => {
                let mut state = phone.state();
                state.put(CAMERA, 10, name, Some(date), &contents(1));
            }
            _ => {}
        }));
        let queue = world.open();
        let mut operation = copy_all(vec![world.file_to_mac("a.jpg")]);
        operation.moves = true;
        queue.add(operation).unwrap();
        let transfer = one(queue.wait_for_all(TransferState::Done));
        let kept = one(transfer.outcome.kept_originals.clone());
        assert_eq!(kept.reason, KeptReason::Changed);
        let path = format!("/DCIM/Camera/{name}");
        assert_eq!(world.phone_files(), map([(path.as_str(), contents(1))]));
        queue.end();
    }
}

/// A file with the final name that isn't the whole copy, after a crash.
#[test]
fn an_upload_with_another_size_does_not_count_as_complete() {
    let world = World::new();
    world.write("a.jpg", &contents(1));
    let mut saved = None;
    let (go, is_held) = hold(&world, 1000);
    let queue = world.open();
    queue.add(copy_all(vec![world.to_device("a.jpg")])).unwrap();
    is_held.recv_timeout(LIMIT).unwrap();
    // The upload is noted by now.
    saved.replace(fs::read(world.queue_file()).unwrap());
    queue.stop();
    drop(go);
    queue.end();
    world.state().sending.on_send = None;
    fs::write(world.queue_file(), saved.unwrap()).unwrap();
    world.state().folders.insert(CAMERA, Vec::new());
    world.put(40, "a.jpg", b"short");
    let queue = world.open();
    let transfer = one(queue.wait_for_all(TransferState::Asking));
    assert_eq!(transfer.outcome.copied, 0);
    queue.end();
}

/// The phone or drive is gone between emptying the folder and deleting it.
#[test]
fn a_folder_that_was_emptied_counts_as_moved_after_a_restart() {
    for to_device in [false, true] {
        let mut world = World::new();
        world.put(10, "a.jpg", &contents(1));
        world.write("Out/b.jpg", &contents(2));
        let saved = Arc::new(Mutex::new(None));
        let (file, picture) = (world.queue_file(), Arc::clone(&saved));
        world.hooks.on_step = Some(Arc::new(move |step| {
            // The last picture before the folder goes. Its note is the last one before.
            let is_last = if to_device {
                step == "a folder was deleted"
            } else {
                step == "about to change the phone"
            };
            if is_last {
                *picture.lock().unwrap() = Some(fs::read(&file).unwrap());
            }
        }));
        let queue = world.open();
        let item = if to_device {
            world.to_device("Out")
        } else {
            world.camera_to_mac()
        };
        let mut operation = copy_all(vec![item]);
        operation.moves = true;
        queue.add(operation).unwrap();
        queue.wait_for_all(TransferState::Done);
        queue.end();
        world.hooks.on_step = None;
        fs::write(world.queue_file(), saved.lock().unwrap().take().unwrap()).unwrap();
        // The folder is gone. Without the note, that would be an error.
        let queue = world.open();
        let transfer = one(queue.wait_for_all(TransferState::Done));
        assert_eq!(transfer.outcome.copied, 1);
        queue.end();
    }
}

#[test]
fn the_files_that_were_copied_are_known_until_they_are_cleared() {
    let world = World::new();
    world.put(10, "a.jpg", &contents(1));
    world.write("b.jpg", &contents(2));
    let queue = world.open();
    let items = vec![world.camera_to_mac(), world.to_device("b.jpg")];
    queue.add(copy_all(items)).unwrap();
    queue.wait_for_all(TransferState::Done);
    queue.end();
    let queue = world.open();
    let ids = queue.ids();
    let copy = one(queue.copies(ids[0]));
    assert_eq!(copy.original, "/DCIM/Camera/a.jpg");
    assert_eq!(copy.copy, "Camera/a.jpg");
    assert_eq!(copy.size, contents(1).len() as u64);
    assert_eq!(copy.modified, OriginalDate::OnDevice(DATE));
    let copy = one(queue.copies(ids[1]));
    assert_eq!(
        (&*copy.original, &*copy.copy),
        ("b.jpg", "/DCIM/Camera/b.jpg")
    );
    assert!(matches!(copy.modified, OriginalDate::OnMac { .. }));
    queue.clear(&ids);
    assert_eq!(queue.copies(ids[0]), []);
    queue.end();
}

/// A device may give its storage another number each time it is connected.
#[test]
fn nothing_is_left_of_a_copy_that_went_on_from_a_storage_with_another_number() {
    for restarts in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &long());
        world.state().on_read = Some(Box::new(|state, position| {
            state.broken |= position == 30 * PIECE;
        }));
        let mut queue = world.open();
        queue
            .add(copy_all(vec![world.file_to_mac("a.jpg")]))
            .unwrap();
        queue.wait_for_all(TransferState::Interrupted);
        let is_unfinished = |name: &String| name.starts_with(".ferry-");
        assert_eq!(
            world
                .mac_files()
                .keys()
                .filter(|n| is_unfinished(n))
                .count(),
            1
        );
        if restarts {
            queue.end();
            queue = world.open();
        }
        world.state().on_read = None;
        world.state().storage = Some(crate::StorageId(77));
        world.connect(0);
        queue.wait_for_all(TransferState::Done);
        queue.wait_until_idle();
        let names: Vec<_> = world.mac_files().into_keys().collect();
        assert_eq!(names, ["a.jpg"]);
        queue.end();
    }
}

#[test]
fn nothing_is_left_of_a_copy_that_was_cut_off_and_then_skipped() {
    for new_number in [false, true] {
        let world = World::new();
        world.put(10, "a.jpg", &long());
        world.state().on_read = Some(Box::new(|state, position| {
            state.broken |= position == 30 * PIECE;
        }));
        let queue = world.open();
        queue
            .add(copy_all(vec![world.file_to_mac("a.jpg")]))
            .unwrap();
        queue.wait_for_all(TransferState::Interrupted);
        assert_eq!(world.mac_files().len(), 1);
        world.write("a.jpg", b"another one");
        world.state().on_read = None;
        if new_number {
            world.state().storage = Some(crate::StorageId(77));
        }
        world.connect(0);
        let transfer = queue.wait_for_answer(queue.wait_for(|_| true).transfers[0].id);
        assert_eq!(transfer.state, TransferState::Asking);
        queue.answer(transfer.id, OnConflict::Skip);
        queue.wait_for(|s| s.transfers[0].state.is_finished());
        queue.wait_until_idle();
        let files: Vec<_> = world.mac_files().into_iter().collect();
        assert_eq!(files, [("a.jpg".to_owned(), b"another one".to_vec())]);
        queue.end();
    }
}

#[test]
fn copies_that_wait_for_a_better_connection_go_on_without_it() {
    let world = World::new();
    let queue = world.open();
    world.manager.set_leaving(&id(0), true);
    queue.add(copy_all(vec![world.camera_to_mac()])).unwrap();
    // The watch still says that the phone is ready.
    queue.wait_for_all(TransferState::Interrupted);
    world.report(0, true);
    queue.wait_for_all(TransferState::Interrupted);
    world.manager.set_leaving(&id(0), false);
    world.report(0, true);
    queue.wait_for_all(TransferState::Done);
    queue.end();
}
