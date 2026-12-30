// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs::{self, File};
use std::os::unix::fs::{MetadataExt, symlink};
use std::pin::pin;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_executor::block_on;
use futures_util::FutureExt;
use futures_util::future::maybe_done;

use super::*;
use crate::fake::{FakePhone, Fault, STORAGE, State, folder as fake_folder};
use crate::mac_folder::faults;
use crate::transport::Item;
use crate::{Abilities, DeviceManager, Planned};

const DCIM: Option<u64> = Some(1);
const OLD: u64 = 2;
const OLD_PHOTO: &[u8] = b"the old photo";
const GIB: u64 = 1 << 30;

/// A phone with the folder `/DCIM`, and a Mac folder with the file `a.jpg`.
struct Setup {
    phone: FakePhone,
    session: Arc<Session>,
    mac: tempfile::TempDir,
    from: MacFolder,
    on_conflict: OnConflict,
}

/// Three whole pieces and a bit.
fn photo() -> Vec<u8> {
    static PHOTO: LazyLock<Vec<u8>> = LazyLock::new(|| {
        (0..3 * PIECE + 500)
            .map(|byte| u8::try_from(byte % 251).unwrap())
            .collect()
    });
    PHOTO.clone()
}

/// When something can happen: before each piece, and before the end.
const MOMENTS: [u64; 5] = [0, PIECE, 2 * PIECE, 3 * PIECE, 3 * PIECE + 500];

fn setup() -> Setup {
    let phone = FakePhone::default();
    {
        let mut state = phone.state();
        state.folders.insert(None, vec![fake_folder(1, "DCIM")]);
        state.folders.insert(DCIM, Vec::new());
        state.free = Some(GIB);
    }
    let mac = tempfile::tempdir().unwrap();
    fs::write(mac.path().join("a.jpg"), photo()).unwrap();
    Setup {
        session: connect(&phone),
        phone,
        from: MacFolder::open(mac.path()).unwrap(),
        mac,
        on_conflict: OnConflict::Skip,
    }
}

/// The phone already has another `a.jpg`, which is to be replaced.
fn setup_replace() -> Setup {
    let setup = Setup {
        on_conflict: OnConflict::Replace,
        ..setup()
    };
    setup.phone.state().put(DCIM, OLD, "a.jpg", None, OLD_PHOTO);
    setup
}

fn connect(phone: &FakePhone) -> Arc<Session> {
    let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
    block_on(manager.open(&FakePhone::id())).unwrap()
}

impl Setup {
    fn push(&self, name: &str) -> Result<PushReport, PushError> {
        self.push_until(name, &Stop::new())
    }

    fn push_until(&self, name: &str, stop: &Stop) -> Result<PushReport, PushError> {
        let into = DevicePath::new("/DCIM").unwrap();
        block_on(
            self.session
                .push(self.request(name, &into), stop, &mut |_: Progress| {}),
        )
    }

    fn request<'a>(&'a self, name: &'a str, into: &'a DevicePath) -> PushRequest<'a> {
        PushRequest {
            from: &self.from,
            name,
            storage: STORAGE,
            into,
            on_conflict: self.on_conflict,
        }
    }

    fn push_photo(&self) -> PushedFile {
        only(self.push("a.jpg").unwrap())
    }

    fn on_send(&self, on_send: impl FnMut(&mut State, u64) + Send + 'static) {
        self.phone.state().sending.on_send = Some(Box::new(on_send));
    }

    fn write(&self, name: &str, contents: &[u8]) {
        fs::write(self.mac.path().join(name), contents).unwrap();
    }

    /// The files in a folder of the phone.
    fn files_in(&self, folder: Option<u64>) -> Vec<(String, Vec<u8>)> {
        let state = self.phone.state();
        let mut files: Vec<_> = state.folders[&folder]
            .iter()
            .filter_map(|item| match item {
                Item::Known(id, entry) if entry.kind != EntryKind::Folder => {
                    Some((entry.name.clone(), state.contents[&id.0].clone()))
                }
                _ => None,
            })
            .collect();
        files.sort();
        files
    }

    fn files(&self) -> Vec<(String, Vec<u8>)> {
        self.files_in(DCIM)
    }

    fn names(&self) -> Vec<String> {
        self.files().into_iter().map(|(name, _)| name).collect()
    }

    /// Checks what must be true at every moment: nothing incomplete looks complete,
    /// no two names are the same, and the user has a complete file.
    fn check_safe(&self, is_replacing: bool, when: &str) {
        let files = self.files();
        let mut names = HashSet::new();
        let mut complete = 0;
        for (name, contents) in &files {
            assert!(names.insert(fold(name)), "{when}: {name} is there twice");
            if is_temporary(name) {
                continue;
            }
            let is_old = contents == OLD_PHOTO;
            assert!(is_old || *contents == photo(), "{when}: {name} is cut off");
            if name.contains("ferry-old") {
                assert!(is_old, "{when}: {name} isn't the old file");
            }
            complete += 1;
        }
        assert!(!is_replacing || complete > 0, "{when}: nothing complete");
    }

    /// Checks that the report names everything that was left on the phone.
    fn check_leftovers(&self, file: &PushedFile, when: &str) {
        let reported: Vec<_> = file
            .leftovers
            .iter()
            .map(|left| left.path.to_string())
            .collect();
        let left: Vec<_> = self
            .names()
            .into_iter()
            .filter(|name| recognise(name).is_some())
            .map(|name| format!("/DCIM/{name}"))
            .collect();
        for path in &left {
            assert!(reported.contains(path), "{when}: {path} isn't reported");
        }
        if self.session.is_open() {
            let actual = reported.iter().filter(|path| left.contains(path)).count();
            assert_eq!(actual, reported.len(), "{when}: {reported:?} but {left:?}");
        }
        if let PushResult::Complete(copy) = &file.result {
            let name = copy.path.split().unwrap().1.to_owned();
            assert!(self.files().contains(&(name, photo())), "{when}");
        }
    }

    /// Repairs the phone and copies again.
    fn check_next_copy(mut self, when: &str) {
        {
            let mut state = self.phone.state();
            state.sending.on_send = None;
            state.stuck = false;
            state.broken = false;
            state.hangs = false;
            state.faults.clear();
            state.free = Some(GIB);
            assert_eq!(state.sending.holding(), 0, "{when}");
        }
        fs::write(self.mac.path().join("a.jpg"), photo()).unwrap();
        if !self.session.is_open() {
            self.session = connect(&self.phone);
        }
        let earlier: Vec<_> = self
            .names()
            .into_iter()
            .filter(|name| recognise(name).is_some())
            .collect();
        self.on_conflict = OnConflict::Replace;
        let mut report = self.push("a.jpg").unwrap();
        let mut found: Vec<_> = std::mem::take(&mut report.earlier_leftovers)
            .into_iter()
            .map(|left| left.path.split().unwrap().1.to_owned())
            .collect();
        found.sort();
        assert_eq!(found, earlier, "{when}");
        let file = only(report);
        assert!(file.leftovers.is_empty(), "{when}: {file:?}");
        copy(file);
        assert!(self.files().contains(&("a.jpg".into(), photo())), "{when}");
        // What was left before is never touched.
        for name in earlier {
            assert!(self.names().contains(&name), "{when}");
        }
    }
}

fn only(mut report: PushReport) -> PushedFile {
    assert_eq!(report.files.len(), 1);
    report.files.remove(0)
}

fn copy(file: PushedFile) -> VerifiedUpload {
    match file.result {
        PushResult::Complete(copy) => copy,
        other => panic!("not copied: {other:?}"),
    }
}

fn error(file: &PushedFile) -> PushError {
    match &file.result {
        PushResult::NotCopied(error) => error.clone(),
        other => panic!("not an error: {other:?}"),
    }
}

/// Runs a test with a new and with a replaced file, sent in parts and in one piece.
fn for_each_way(test: impl Fn(Setup, bool, &str)) {
    for is_replacing in [false, true] {
        for in_one_piece in [false, true] {
            for keeps_stopped in [false, true] {
                let setup = if is_replacing {
                    setup_replace()
                } else {
                    setup()
                };
                {
                    let mut state = setup.phone.state();
                    state.sending.in_one_piece = in_one_piece;
                    state.sending.keeps_stopped = keeps_stopped;
                }
                let way = format!("{is_replacing} {in_one_piece} {keeps_stopped}");
                test(setup, is_replacing, &way);
            }
        }
    }
}

#[test]
fn a_file_is_sent_under_a_temporary_name_and_then_renamed() {
    for_each_way(|setup, is_replacing, way| {
        setup.on_send(|state, _| {
            let names = state.folders[&DCIM].iter().filter_map(|item| match item {
                Item::Known(ObjectId(id), entry) => (*id != OLD).then(|| entry.name.clone()),
                Item::Unreadable | Item::NotShared => None,
            });
            assert!(names.into_iter().all(|name| is_temporary(&name)));
        });
        let report = setup.push("a.jpg").unwrap();
        assert!(report.is_complete());
        let copy = copy(only(report));
        assert_eq!(copy.path().to_string(), "/DCIM/a.jpg");
        assert_eq!(copy.size(), photo().len() as u64);
        assert!(copy.date_kept());
        assert_eq!(setup.files(), [("a.jpg".into(), photo())], "{way}");
        let changes = setup.phone.state().changes.len();
        assert_eq!(changes, if is_replacing { 3 } else { 1 });
    });
}

#[test]
fn unplugging_at_any_point_leaves_nothing_that_looks_complete() {
    for moment in MOMENTS {
        for_each_way(|setup, is_replacing, way| {
            let when = format!("{way} {moment}");
            setup.on_send(move |state, sent| state.broken |= sent == moment);
            let file = setup.push_photo();
            assert_eq!(error(&file), Error::Disconnected.into());
            assert_eq!(file.leftovers.len(), 1);
            assert_eq!(file.leftovers[0].kind, LeftoverKind::Incomplete);
            // Nothing is deleted without asking the phone.
            assert_eq!(setup.phone.state().changes, [""; 0]);
            setup.check_leftovers(&file, &when);
            setup.check_safe(is_replacing, &when);
            setup.check_next_copy(&when);
        });
    }
}

#[test]
fn stopping_at_any_point_removes_the_incomplete_file() {
    for moment in MOMENTS {
        for_each_way(|setup, is_replacing, way| {
            let when = format!("{way} {moment}");
            let stop = Stop::new();
            setup.on_send({
                let stop = stop.clone();
                move |_, sent| {
                    assert!(sent <= moment, "still sending");
                    if sent == moment {
                        stop.stop();
                    }
                }
            });
            let file = only(setup.push_until("a.jpg", &stop).unwrap());
            assert_eq!(error(&file), PushError::Stopped, "{when}");
            assert_eq!(file.leftovers, [], "{when}");
            assert!(block_on(setup.session.storages()).is_ok());
            assert_eq!(setup.files().len(), usize::from(is_replacing), "{when}");
            setup.check_safe(is_replacing, &when);
            setup.check_next_copy(&when);
        });
    }
}

#[test]
fn dropping_the_future_at_any_point_is_safe() {
    let into = DevicePath::new("/DCIM").unwrap();
    for_each_way(|_, is_replacing, way| {
        let (_, rest) = way.split_once(' ').unwrap();
        for polls in 1.. {
            let when = format!("{way} after {polls}");
            let setup = if is_replacing {
                setup_replace()
            } else {
                setup()
            };
            setup.phone.state().sending.in_one_piece = rest.starts_with("true");
            let (stop, mut progress) = (Stop::new(), |_: Progress| {});
            let mut context = Context::from_waker(Waker::noop());
            let is_done = {
                let request = setup.request("a.jpg", &into);
                let mut push = pin!(setup.session.push(request, &stop, &mut progress));
                (0..polls).any(|_| push.as_mut().poll(&mut context).is_ready())
            };
            setup.check_safe(is_replacing, &when);
            assert!(setup.session.sending.lock().unwrap().is_empty());
            assert!(setup.session.changing.try_lock().is_some());
            // The phone answers, and by then a file that was cut off is gone.
            assert!(block_on(setup.session.storages()).is_ok(), "{when}");
            for (name, contents) in setup.files() {
                assert!(!is_temporary(&name) || contents == photo(), "{when}");
            }
            setup.check_safe(is_replacing, &when);
            setup.check_next_copy(&when);
            if is_done {
                // Each piece, the end and each change take at least one.
                assert!(polls > 6, "{polls}");
                break;
            }
        }
    });
}

#[test]
fn a_replacement_that_goes_wrong_at_any_step_keeps_a_complete_file() {
    let faults = [
        Fault::Refused,
        Fault::LostBefore,
        Fault::LostAfter,
        Fault::MadeButRefused,
        Fault::Pretended,
    ];
    for fault in faults {
        for second in [None, Some(Fault::Refused), Some(Fault::LostAfter)] {
            for step in 0..3 {
                let when = format!("{fault:?} at {step}, then {second:?}");
                let setup = setup_replace();
                setup.phone.state().faults.insert(step, fault);
                if let Some(second) = second {
                    setup.phone.state().faults.insert(step + 1, second);
                }
                let file = setup.push_photo();
                setup.check_safe(true, &when);
                // A phone that lies about a deletion is found out by the next copy.
                if (fault, step) != (Fault::Pretended, 2) {
                    setup.check_leftovers(&file, &when);
                }
                // The proof is only for a file that has its name.
                let has_name = setup.files().contains(&("a.jpg".into(), photo()));
                let is_complete = matches!(file.result, PushResult::Complete(_));
                assert!(!is_complete || has_name, "{when}");
                if step == 2 {
                    assert!(is_complete, "{when}");
                }
                setup.check_next_copy(&when);
            }
        }
    }
}

#[test]
fn a_refused_replacement_puts_everything_back() {
    for step in [0, 1] {
        let setup = setup_replace();
        setup.phone.state().faults.insert(step, Fault::Refused);
        let file = setup.push_photo();
        assert_eq!(error(&file), Error::AccessDenied.into());
        assert_eq!(file.leftovers, []);
        assert_eq!(setup.files(), [("a.jpg".into(), OLD_PHOTO.to_vec())]);
    }
}

#[test]
fn an_old_file_that_cannot_be_deleted_is_kept_and_reported() {
    for can_try in [true, false] {
        let setup = setup_replace();
        if can_try {
            setup.phone.state().faults.insert(2, Fault::Refused);
        } else {
            setup.phone.state().abilities = Some(Abilities {
                read_only: false,
                create_folder: true,
                rename: true,
                move_items: false,
                delete: false,
            });
        }
        let file = setup.push_photo();
        let left = Leftover {
            path: DevicePath::new("/DCIM/a.ferry-old.jpg").unwrap(),
            kind: LeftoverKind::Replaced,
        };
        assert_eq!(file.leftovers, [left]);
        copy(file);
        let old = ("a.ferry-old.jpg".into(), OLD_PHOTO.to_vec());
        assert_eq!(setup.files(), [old, ("a.jpg".into(), photo())]);
    }
}

#[test]
fn a_replaced_file_that_changed_its_id_or_contents_is_not_deleted() {
    // After the old file is set aside, something else gets its ID.
    let setup = setup_replace();
    setup.on_send(|state, sent| {
        if sent == photo().len() as u64 {
            on_child(state, move |state| {
                if state.changes.len() == 2 {
                    state.put(DCIM, OLD, "holiday.jpg", None, OLD_PHOTO);
                    return true;
                }
                false
            });
        }
    });
    let file = setup.push_photo();
    copy(file);
    assert!(setup.names().contains(&"holiday.jpg".into()));
}

/// Runs `action` after every question about an object, until it returns `true`.
fn on_child(state: &mut State, mut action: impl FnMut(&mut State) -> bool + Send + 'static) {
    state.after_child = Some(Box::new(move |state: &mut State| {
        if !action(state) {
            on_child(state, action);
        }
    }));
}

#[test]
fn an_incomplete_file_is_only_deleted_if_it_is_certainly_ours() {
    // The ID now means a file with another name, in another folder, or that is larger.
    for change in 0..3 {
        let (setup, stop) = (setup(), Stop::new());
        setup.on_send({
            let stop = stop.clone();
            move |state, sent| {
                if sent == PIECE {
                    stop.stop();
                }
                if sent != PIECE {
                    return;
                }
                let items = state.folders.get_mut(&DCIM).unwrap();
                let index = items.len() - 1;
                let Item::Known(_, entry) = &mut items[index] else {
                    panic!("expected a file");
                };
                match change {
                    0 => entry.name = "mine.jpg".into(),
                    1 => {
                        let item = items.remove(index);
                        state.folders.get_mut(&None).unwrap().push(item);
                    }
                    _ => {}
                }
            }
        });
        if change == 2 {
            setup.phone.state().sending.keeps_stopped = true;
            setup.phone.state().sending.in_one_piece = true;
            grow_after_stop(&setup, &stop);
            continue;
        }
        let file = only(setup.push_until("a.jpg", &stop).unwrap());
        assert_eq!(error(&file), PushError::Stopped);
        assert_eq!(setup.phone.state().changes, [""; 0], "{change}");
    }
}

fn grow_after_stop(setup: &Setup, stop: &Stop) {
    // The size is asked again right before the deletion.
    let file = {
        let phone = setup.phone.clone();
        let mut progress = move |_: Progress| {
            let mut state = phone.state();
            let longer = photo().len() + 1;
            state.sending.grows_to = Some(longer as u64);
        };
        let into = DevicePath::new("/DCIM").unwrap();
        let request = setup.request("a.jpg", &into);
        only(block_on(setup.session.push(request, stop, &mut progress)).unwrap())
    };
    assert_eq!(error(&file), PushError::Stopped);
    assert_eq!(file.leftovers.len(), 1);
    assert_eq!(setup.phone.state().changes, [""; 0]);
}

#[test]
fn a_phone_that_fills_up_keeps_nothing_incomplete() {
    let vague = SendFailure::Device(Error::Device {
        detail: "general error".into(),
    });
    for failure in [SendFailure::Full, vague] {
        for moment in MOMENTS {
            for_each_way(|setup, is_replacing, way| {
                let when = format!("{way} {moment} {failure:?}");
                let failure = failure.clone();
                setup.on_send(move |state, sent| {
                    if sent == moment {
                        state.sending.error = Some(failure.clone());
                        state.free = Some(0);
                    }
                });
                let file = setup.push_photo();
                // At the very end nothing is missing, so space wasn't the reason.
                if failure_is_clear(&error(&file), moment) {
                    assert_eq!(error(&file), PushError::DeviceFull, "{when}");
                }
                assert_eq!(file.leftovers, [], "{when}");
                assert_eq!(setup.files().len(), usize::from(is_replacing), "{when}");
                setup.check_safe(is_replacing, &when);
                setup.check_next_copy(&when);
            });
        }
    }
}

fn failure_is_clear(error: &PushError, moment: u64) -> bool {
    moment < photo().len() as u64 || !matches!(error, PushError::Device(_))
}

#[test]
fn an_original_that_changes_is_never_complete() {
    type Change = fn(&std::path::Path);
    let changes: [Change; 5] = [
        // Another date.
        |path| {
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(UNIX_EPOCH).unwrap();
        },
        |path| {
            let file = File::options().write(true).open(path).unwrap();
            file.set_len(photo().len() as u64 - 1).unwrap();
        },
        |path| {
            let file = File::options().write(true).open(path).unwrap();
            file.set_len(photo().len() as u64 + 1).unwrap();
        },
        |path| fs::remove_file(path).unwrap(),
        // Another file with the same size and date.
        |path| {
            let date = fs::metadata(path).unwrap().modified().unwrap();
            fs::rename(path, path.with_extension("moved")).unwrap();
            fs::write(path, photo()).unwrap();
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(date).unwrap();
        },
    ];
    for (number, change) in changes.into_iter().enumerate() {
        for moment in &MOMENTS[..4] {
            for_each_way(|setup, is_replacing, way| {
                let when = format!("{way} {moment} change {number}");
                let (path, moment) = (setup.mac.path().join("a.jpg"), *moment);
                setup.on_send(move |_, sent| {
                    if sent == moment {
                        change(&path);
                    }
                });
                let file = setup.push_photo();
                assert_eq!(error(&file), PushError::OriginalChanged, "{when}");
                assert_eq!(file.leftovers, [], "{when}");
                assert_eq!(setup.files().len(), usize::from(is_replacing), "{when}");
                setup.check_safe(is_replacing, &when);
                setup.check_next_copy(&when);
            });
        }
    }
}

#[test]
fn a_phone_that_reports_another_size_has_no_complete_copy() {
    for_each_way(|setup, is_replacing, way| {
        setup.phone.state().sending.loses = 1;
        let file = setup.push_photo();
        let expected = photo().len() as u64;
        let actual = expected - 1;
        assert_eq!(error(&file), PushError::WrongSize { expected, actual });
        assert_eq!(setup.files().len(), usize::from(is_replacing), "{way}");
        setup.check_safe(is_replacing, way);
    });
}

#[test]
fn a_file_that_disappears_from_the_phone_is_not_complete() {
    // Someone deletes it on the phone, or moves it, before it gets its name.
    for is_moved in [false, true] {
        let setup = setup_replace();
        setup.on_send(move |state, sent| {
            if sent != photo().len() as u64 {
                return;
            }
            on_child(state, move |state| {
                let items = state.folders.get_mut(&DCIM).unwrap();
                let is_new = |item: &Item| matches!(item, Item::Known(id, _) if id.0 > 1000);
                let index = items.iter().position(is_new).unwrap();
                let item = items.remove(index);
                if is_moved {
                    state.folders.get_mut(&None).unwrap().push(item);
                }
                true
            });
        });
        let file = setup.push_photo();
        assert_eq!(error(&file), Error::Changed.into());
        assert_eq!(setup.files(), [("a.jpg".into(), OLD_PHOTO.to_vec())]);
    }
}

#[test]
fn existing_files_are_skipped_or_kept_next_to_the_copy() {
    let mut setup = setup();
    // The same name to a phone.
    setup.phone.state().put(DCIM, OLD, "A.JPG", None, OLD_PHOTO);
    let report = setup.push("a.jpg").unwrap();
    assert!(!report.is_complete());
    assert!(matches!(only(report).result, PushResult::Skipped));
    assert_eq!(setup.phone.state().sending.started, 0);

    setup.on_conflict = OnConflict::KeepBoth;
    let path = |file| copy(file).path().to_string();
    assert_eq!(path(setup.push_photo()), "/DCIM/a 2.jpg");
    assert_eq!(path(setup.push_photo()), "/DCIM/a 3.jpg");

    setup.on_conflict = OnConflict::Replace;
    assert_eq!(path(setup.push_photo()), "/DCIM/a.jpg");
    assert_eq!(setup.names(), ["a 2.jpg", "a 3.jpg", "a.jpg"]);
}

#[test]
fn a_name_that_is_taken_while_the_file_is_sent_is_respected() {
    for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth, OnConflict::Replace] {
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        setup.on_send(|state, sent| {
            if sent == PIECE {
                state.put(DCIM, OLD, "A.jpg", None, OLD_PHOTO);
            }
        });
        let file = setup.push_photo();
        assert_eq!(file.leftovers, []);
        let old = ("A.jpg".to_owned(), OLD_PHOTO.to_vec());
        let expected = match on_conflict {
            OnConflict::Skip => {
                assert!(matches!(file.result, PushResult::Skipped));
                vec![old]
            }
            OnConflict::KeepBoth => vec![old, ("a 2.jpg".into(), photo())],
            OnConflict::Replace => vec![("a.jpg".into(), photo())],
        };
        assert_eq!(setup.files(), expected);
    }
}

#[test]
fn a_file_and_a_folder_never_replace_each_other() {
    let mut setup = setup();
    setup.on_conflict = OnConflict::Replace;
    {
        let mut state = setup.phone.state();
        let items = state.folders.get_mut(&DCIM).unwrap();
        items.push(fake_folder(10, "A.jpg"));
        state.put(Some(10), 11, "inside.jpg", None, b"inside");
        state.put(DCIM, 12, "Trip", None, b"a file");
    }
    assert_eq!(error(&setup.push_photo()), NameError::Taken.into());
    assert_eq!(setup.phone.state().sending.started, 0);

    fs::create_dir(setup.mac.path().join("trip")).unwrap();
    setup.write("trip/b.jpg", b"b");
    let report = setup.push("trip").unwrap();
    assert_eq!(
        report.incomplete_folders()[0].reason,
        NameError::Taken.into()
    );
    assert_eq!(error(&only(report)), NameError::Taken.into());
    assert_eq!(setup.phone.state().changes, [""; 0]);
}

#[test]
fn two_items_that_a_name_could_mean_are_not_replaced() {
    let setup = setup_replace();
    setup.phone.state().put(DCIM, 10, "A.JPG", None, OLD_PHOTO);
    assert_eq!(error(&setup.push_photo()), NameError::Taken.into());
    assert_eq!(setup.names(), ["A.JPG", "a.jpg"]);
}

#[test]
fn names_that_are_equal_on_the_phone_never_replace_each_other() {
    for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth, OnConflict::Replace] {
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        let trip = setup.mac.path().join("Trip");
        fs::create_dir_all(trip.join("Day")).unwrap();
        // Most Macs can't have two such names, but they take these for different.
        for (name, contents) in [("caf\u{e9}", "one"), ("cafe\u{301}\u{200b}", "two")] {
            fs::write(trip.join(name), contents).unwrap();
        }
        fs::create_dir(trip.join("Day\u{200b}")).unwrap();
        fs::write(trip.join("Day/x"), "x").unwrap();
        fs::write(trip.join("Day\u{200b}/x"), "y").unwrap();

        let report = setup.push("Trip").unwrap();
        assert!(!report.is_complete());
        let copies: Vec<_> = report
            .files()
            .iter()
            .filter_map(|file| match &file.result {
                PushResult::Complete(copy) => Some(copy.path.to_string()),
                _ => None,
            })
            .collect();
        let expected = if on_conflict == OnConflict::KeepBoth {
            3
        } else {
            2
        };
        assert_eq!(copies.len(), expected, "{on_conflict:?} {report:?}");
        // The second folder isn't mixed into the first.
        assert_eq!(report.incomplete_folders().len(), 1);
        let reason = &report.incomplete_folders()[0].reason;
        assert_eq!(*reason, NameError::Taken.into());
        // Every proof still has its file.
        let state = setup.phone.state();
        let files = state.folders.values().flatten();
        let files = files.filter(
            |item| matches!(item, Item::Known(_, entry) if entry.kind != EntryKind::Folder),
        );
        assert_eq!(files.count(), expected);
    }
}

#[test]
fn a_folder_is_merged_and_everything_in_it_is_reported() {
    let setup = setup();
    let trip = setup.mac.path().join("trip");
    fs::create_dir_all(trip.join("Day 1/empty")).unwrap();
    fs::create_dir(trip.join("App.app")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret"), "secret").unwrap();
    for (name, contents) in [
        ("b.jpg", "b"),
        ("Day 1/c.jpg", "c"),
        ("App.app/binary", "app"),
        ("nothing", ""),
        (".DS_Store", "x"),
        ("._b.jpg", "x"),
        (".ferry-0123456789abcdef-0.partial", "x"),
        ("a:b.jpg", "x"),
        ("dot.", "x"),
    ] {
        fs::write(trip.join(name), contents).unwrap();
    }
    symlink(outside.path(), trip.join("link")).unwrap();
    symlink(outside.path().join("secret"), trip.join("link.jpg")).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(trip.join("socket")).unwrap();
    // The phone has the folder with other capitals.
    {
        let mut state = setup.phone.state();
        let items = state.folders.get_mut(&DCIM).unwrap();
        items.push(fake_folder(10, "Trip"));
        state.put(Some(10), 11, "there.jpg", None, b"there");
    }

    let report = setup.push("trip").unwrap();
    assert!(!report.is_complete());
    let mut results: Vec<_> = report
        .files()
        .iter()
        .map(|file| {
            let name = file.original.to_str().unwrap().to_owned();
            let result = match &file.result {
                PushResult::Complete(copy) => copy.path().to_string(),
                PushResult::Skipped => "skipped".into(),
                PushResult::LeftOut(reason) => format!("{reason:?}"),
                PushResult::NotCopied(error) => error.to_string(),
            };
            (name, result)
        })
        .collect();
    results.sort();
    let expected = [
        (".DS_Store", "MacOnly"),
        ("._b.jpg", "MacOnly"),
        (".ferry-0123456789abcdef-0.partial", "Unfinished"),
        ("App.app/binary", "/DCIM/Trip/App.app/binary"),
        ("Day 1/c.jpg", "/DCIM/Trip/Day 1/c.jpg"),
        ("a:b.jpg", "the name contains ':'"),
        ("b.jpg", "/DCIM/Trip/b.jpg"),
        ("dot.", "the name ends with a dot or a space"),
        ("link", "Link"),
        ("link.jpg", "Link"),
        ("nothing", "/DCIM/Trip/nothing"),
        ("socket", "Special"),
    ];
    let expected = expected.map(|(name, result)| (format!("trip/{name}"), result.to_owned()));
    assert_eq!(results, expected);
    assert!(report.incomplete_folders().is_empty());
    let state = setup.phone.state();
    let has = |name: &str| {
        let mut items = state.folders.values().flatten();
        items.any(|item| matches!(item, Item::Known(_, entry) if entry.name == name))
    };
    assert!(has("empty") && has("there.jpg"));
    assert!(
        !state
            .contents
            .values()
            .any(|contents| contents == b"secret")
    );
}

#[test]
fn a_link_that_takes_the_place_of_a_folder_or_file_is_not_followed() {
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("z.jpg"), "secret").unwrap();
    for is_folder in [true, false] {
        let setup = setup();
        let trip = setup.mac.path().join("trip");
        fs::create_dir_all(trip.join("z")).unwrap();
        fs::write(trip.join("a.jpg"), "a").unwrap();
        fs::write(trip.join("z/z.jpg"), "z").unwrap();
        let target = outside.path().to_owned();
        setup.on_send(move |_, sent| {
            if sent > 0 {
                return;
            }
            let (place, target) = if is_folder {
                (trip.join("z"), target.clone())
            } else {
                (trip.join("z/z.jpg"), target.join("z.jpg"))
            };
            if fs::symlink_metadata(&place).unwrap().is_symlink() {
                return;
            }
            fs::rename(&place, trip.join("moved")).unwrap();
            symlink(target, place).unwrap();
        });
        let report = setup.push("trip").unwrap();
        let last = report.files().last().unwrap();
        let expected = if is_folder {
            PushError::OriginalChanged
        } else {
            PushError::OriginalMissing
        };
        assert_eq!(error(last), expected);
        let contents = &setup.phone.state().contents;
        assert!(!contents.values().any(|contents| contents == b"secret"));
    }
}

#[test]
fn what_cannot_be_read_is_reported() {
    use std::os::unix::fs::PermissionsExt;

    let setup = setup();
    let trip = setup.mac.path().join("trip");
    fs::create_dir_all(trip.join("closed")).unwrap();
    fs::write(trip.join("a.jpg"), "a").unwrap();
    fs::write(trip.join("b.jpg"), "b").unwrap();
    let permit = |name: &str, mode| {
        fs::set_permissions(trip.join(name), fs::Permissions::from_mode(mode)).unwrap();
    };
    permit("a.jpg", 0);
    permit("closed", 0);
    // The administrator can read everything.
    if File::open(trip.join("a.jpg")).is_err() {
        let report = setup.push("trip").unwrap();
        assert!(matches!(error(&report.files()[0]), PushError::Disk { .. }));
        assert!(matches!(report.files()[1].result, PushResult::Complete(_)));
        let folder = &report.incomplete_folders()[0];
        assert_eq!(folder.folder, PathBuf::from("trip/closed"));
        assert!(matches!(folder.reason, PushError::Disk { .. }));
        assert!(!report.is_complete());
    }
    permit("closed", 0o755);

    for name in [
        "missing.jpg",
        "",
        ".",
        "..",
        "../a.jpg",
        "trip/b.jpg",
        "a\0b",
    ] {
        let error = setup.push(name).unwrap_err();
        assert_eq!(error, PushError::OriginalMissing, "{name:?}");
    }
}

fn trip_with_two_photos(setup: &Setup) {
    let trip = setup.mac.path().join("trip");
    fs::create_dir(&trip).unwrap();
    fs::write(trip.join("a.jpg"), photo()).unwrap();
    fs::write(trip.join("b.jpg"), photo()).unwrap();
}

#[test]
fn space_is_counted_file_by_file() {
    let size = photo().len() as u64;
    // Which files the phone has, what to do about them, and what is needed.
    for (there, on_conflict, can_delete, needed) in [
        (&[][..], OnConflict::Replace, true, 2 * size),
        (&["a.jpg"][..], OnConflict::Skip, true, size),
        (&["a.jpg"], OnConflict::KeepBoth, true, 2 * size),
        // The old and the new file are there at the same time, but only one pair.
        (&["a.jpg", "b.jpg"], OnConflict::Replace, true, size),
        (&["a.jpg"], OnConflict::Replace, true, size),
        // The space comes too late for the first file.
        (&["b.jpg"], OnConflict::Replace, true, 2 * size),
        (&["a.jpg", "b.jpg"], OnConflict::Replace, false, 2 * size),
    ] {
        let when = format!("{there:?} {on_conflict:?} {can_delete}");
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        trip_with_two_photos(&setup);
        {
            let mut state = setup.phone.state();
            let items = state.folders.get_mut(&DCIM).unwrap();
            items.push(fake_folder(10, "trip"));
            state.folders.insert(Some(10), Vec::new());
            for (id, name) in (11..).zip(there) {
                state.put(Some(10), id, name, None, &photo());
            }
            state.free = Some(needed - 1);
            state.abilities = Some(Abilities {
                read_only: false,
                create_folder: true,
                rename: true,
                move_items: true,
                delete: can_delete,
            });
        }
        let available = needed - 1;
        let no_space = PushError::NotEnoughSpace { needed, available };
        assert_eq!(setup.push("trip").unwrap_err(), no_space, "{when}");
        assert_eq!(setup.phone.state().sending.started, 0);
        assert_eq!(setup.phone.state().changes, [""; 0]);
        setup.phone.state().free = Some(needed);
        let _ = setup.push("trip").unwrap();
        assert!(setup.phone.state().sending.started > 0);
    }
}

#[test]
fn space_that_others_take_is_noticed_before_the_next_file() {
    // Others take the space after the first file.
    let setup = setup();
    trip_with_two_photos(&setup);
    setup.on_send(|state, _| state.free = Some(0));
    let report = setup.push("trip").unwrap();
    let no_space = PushError::NotEnoughSpace {
        needed: photo().len() as u64,
        available: 0,
    };
    assert!(matches!(report.files()[0].result, PushResult::Complete(_)));
    assert_eq!(error(&report.files()[1]), no_space);
    assert_eq!(setup.phone.state().sending.started, 1);
}

#[test]
fn a_phone_that_cannot_rename_or_be_written_gets_nothing() {
    let able = Abilities {
        read_only: false,
        create_folder: true,
        rename: true,
        move_items: true,
        delete: true,
    };
    for (abilities, expected) in [
        (
            Abilities {
                read_only: true,
                ..able
            },
            PushError::ReadOnly,
        ),
        (
            Abilities {
                rename: false,
                ..able
            },
            PushError::Unsupported,
        ),
        (
            Abilities {
                create_folder: false,
                ..able
            },
            PushError::Unsupported,
        ),
    ] {
        let setup = setup();
        setup.phone.state().abilities = Some(abilities);
        assert_eq!(setup.push("a.jpg").unwrap_err(), expected);
        assert_eq!(setup.phone.state().sending.started, 0);
    }
}

#[test]
fn a_folder_that_cannot_be_read_completely_gets_nothing() {
    let setup = setup();
    let mut state = setup.phone.state();
    state.folders.get_mut(&DCIM).unwrap().push(Item::Unreadable);
    state.put(DCIM, OLD, "other.jpg", None, OLD_PHOTO);
    drop(state);
    assert_eq!(error(&setup.push_photo()), PushError::IncompleteFolder);
    assert_eq!(setup.phone.state().sending.started, 0);
}

#[test]
fn a_date_that_is_lost_does_not_fail_the_copy() {
    let setup = setup();
    setup.phone.state().sending.drops_dates = true;
    assert!(!copy(setup.push_photo()).date_kept());

    let date = DateTime {
        year: 2026,
        month: 12,
        day: 19,
        hour: 8,
        minute: 20,
        second: 5,
        utc_offset_minutes: None,
    };
    let other = |minute, second| DateTime {
        minute,
        second,
        utc_offset_minutes: Some(60),
        ..date
    };
    assert!(is_same_date(date, other(20, 4)));
    assert!(is_same_date(date, other(20, 7)));
    assert!(!is_same_date(date, other(21, 5)));
}

#[test]
fn one_failed_file_does_not_stop_the_folder_but_a_lost_phone_does() {
    let create = |setup: &Setup| {
        let trip = setup.mac.path().join("trip");
        fs::create_dir(&trip).unwrap();
        for number in 0..20 {
            fs::write(trip.join(format!("{number:02}")), "more").unwrap();
        }
    };
    let setup = setup();
    create(&setup);
    setup.phone.state().sending.error = Some(SendFailure::Device(Error::AccessDenied));
    let report = setup.push("trip").unwrap();
    assert_eq!(error(&report.files()[0]), Error::AccessDenied.into());
    let is_complete = |file: &PushedFile| matches!(file.result, PushResult::Complete(_));
    assert!(report.files()[1..].iter().all(is_complete));

    let setup = self::setup();
    create(&setup);
    setup.on_send(|state, _| state.broken = true);
    let report = setup.push("trip").unwrap();
    assert_eq!(report.files().len(), 20);
    for file in report.files() {
        assert_eq!(error(file), Error::Disconnected.into());
    }
    let left: Vec<_> = report.files().iter().map(|f| f.leftovers.len()).collect();
    assert_eq!(left.iter().sum::<usize>(), 1);

    // The upload, and the question whether the phone still answers.
    let setup = self::setup();
    create(&setup);
    setup.on_send(|state, _| state.hangs = true);
    let report = setup.push("trip").unwrap();
    assert!(!report.is_complete());
    assert_eq!(setup.phone.state().timeouts, 2);

    // A phone that locks often says something else first.
    let setup = self::setup();
    create(&setup);
    setup.on_send(|state, _| {
        state.sending.error = Some(SendFailure::Device(Error::AccessDenied));
        state.locked = true;
    });
    let report = setup.push("trip").unwrap();
    for file in report.files() {
        assert_eq!(error(file), Error::NotReady.into());
    }
}

#[test]
fn other_changes_wait_only_until_the_phone_has_created_the_file() {
    for in_one_piece in [false, true] {
        let setup = setup();
        setup.phone.state().sending.in_one_piece = in_one_piece;
        let session = Arc::clone(&setup.session);
        let seen = Arc::new(AtomicUsize::new(0));
        setup.on_send({
            let seen = Arc::clone(&seen);
            move |_, sent| {
                let is_free = session.changing.try_lock().is_some();
                assert_eq!(is_free, sent > 0, "at {sent}");
                seen.fetch_add(1, Ordering::Relaxed);
            }
        });
        copy(setup.push_photo());
        assert_eq!(seen.load(Ordering::Relaxed), MOMENTS.len());
    }

    // An empty file is only created at its end.
    let setup = setup();
    setup.write("empty", b"");
    let session = Arc::clone(&setup.session);
    setup.on_send(move |_, _| assert!(session.changing.try_lock().is_none()));
    copy(only(setup.push("empty").unwrap()));
}

#[test]
fn a_rename_and_a_copy_never_get_the_same_name() {
    let setup = setup();
    setup.phone.state().put(DCIM, OLD, "b.jpg", None, OLD_PHOTO);
    let into = DevicePath::new("/DCIM").unwrap();
    let old = DevicePath::new("/DCIM/b.jpg").unwrap();
    // The rename starts after any number of steps of the copy.
    for polls in 0.. {
        let (stop, mut progress) = (Stop::new(), |_: Progress| {});
        let mut context = Context::from_waker(Waker::noop());
        let request = setup.request("a.jpg", &into);
        let mut push = pin!(setup.session.push(request, &stop, &mut progress));
        let mut early = None;
        for _ in 0..polls {
            if let Poll::Ready(report) = push.as_mut().poll(&mut context) {
                early = Some(report);
                break;
            }
        }
        let is_done = early.is_some();
        let rename = setup.session.rename(STORAGE, &old, "A.JPG");
        let (report, renamed) = if let Some(report) = early {
            (report, block_on(rename))
        } else {
            block_on(async { futures_util::join!(push, rename) })
        };
        let is_copied = report.unwrap().is_complete();
        assert_ne!(is_copied, renamed.is_ok(), "after {polls}");
        let expected = if is_copied {
            vec!["a.jpg", "b.jpg"]
        } else {
            vec!["A.JPG"]
        };
        assert_eq!(setup.names(), expected);
        let mut state = setup.phone.state();
        state.folders.insert(DCIM, Vec::new());
        state.put(DCIM, OLD, "b.jpg", None, OLD_PHOTO);
        if is_done {
            break;
        }
    }
}

#[test]
fn a_copy_that_is_running_is_not_reported_as_a_leftover() {
    let setup = setup();
    setup.write("b.jpg", b"b");
    let into = DevicePath::new("/DCIM").unwrap();
    let (stop, mut progress) = (Stop::new(), |_: Progress| {});
    let mut first = Box::pin(setup.session.push(
        setup.request("a.jpg", &into),
        &stop,
        &mut progress,
    ));
    let mut context = Context::from_waker(Waker::noop());
    while setup.names().is_empty() {
        assert!(first.as_mut().poll(&mut context).is_pending());
    }
    assert!(first.as_mut().poll(&mut context).is_pending());
    assert!(first.as_mut().poll(&mut context).is_pending());
    let report = setup.push("b.jpg").unwrap();
    assert!(report.is_complete());
    assert_eq!(report.earlier_leftovers(), []);
    assert!(block_on(first).unwrap().is_complete());
    assert_eq!(setup.names(), ["a.jpg", "b.jpg"]);
}

#[test]
fn leftovers_are_recognised_by_their_names() {
    let name = temporary_name();
    assert_ne!(name, temporary_name());
    assert_eq!(check_name(&name, []), Ok(()));
    assert_eq!(recognise(&name), Some(LeftoverKind::Incomplete));
    for (name, number, expected) in [
        ("a.jpg", 1, "a.ferry-old.jpg"),
        ("a.jpg", 2, "a.ferry-old-2.jpg"),
        ("README", 1, "README.ferry-old"),
        (".nomedia", 3, ".nomedia.ferry-old-3"),
    ] {
        let old = old_name(name, number);
        assert_eq!(old, expected);
        assert_eq!(recognise(&old), Some(LeftoverKind::Replaced));
        assert_eq!(recognise(name), None);
    }
    for name in ["ferry-old", "a.ferry-older.jpg", ".ferry-a", "x.partial"] {
        assert_eq!(recognise(name), None, "{name}");
    }
    let long = format!("{}.jpg", "a".repeat(250));
    assert_eq!(check_name(&long, []), Ok(()));
    assert_eq!(check_name(&old_name(&long, 1), []), Ok(()));
    assert_eq!(check_name(&numbered(&long, 2, MAX_NAME), []), Ok(()));
}

#[test]
fn progress_never_passes_the_total_and_the_phone_counts_as_busy() {
    let setup = setup();
    let trip = setup.mac.path().join("trip");
    fs::create_dir(&trip).unwrap();
    fs::write(trip.join("a.jpg"), b"short").unwrap();
    fs::write(trip.join("b.jpg"), photo()).unwrap();
    let longer = trip.join("a.jpg");
    let mut reports = Vec::new();
    let phone = setup.phone.clone();
    // The first file grows after its size was added up.
    setup.phone.state().after_child = Some(Box::new(move |_| fs::write(longer, photo()).unwrap()));
    let mut progress = |progress: Progress| {
        // A question to the phone would have to wait, so the answer is an older one.
        let free = GIB + progress.bytes + 1;
        phone.state().free = Some(free);
        let storages = setup.session.storages_without_waiting().now_or_never();
        assert_ne!(storages.unwrap().unwrap()[0].free, free);
        reports.push(progress);
    };
    let into = DevicePath::new("/DCIM").unwrap();
    let stop = Stop::new();
    let push = setup
        .session
        .push(setup.request("trip", &into), &stop, &mut progress);
    let _ = block_on(push).unwrap();
    let total_bytes = photo().len() as u64 + 5;
    assert!(reports.is_sorted_by_key(|progress| progress.bytes));
    for progress in &reports {
        assert_eq!(progress.total_bytes, total_bytes);
        assert!(progress.bytes <= total_bytes);
    }
    let last = reports.last().unwrap();
    assert_eq!((last.bytes, last.files), (total_bytes, 2));
}

#[test]
fn a_file_over_4_gb_is_sent_in_small_pieces() {
    const SIZE: u64 = 4 * GIB + 3;
    let setup = setup();
    // The hole takes no space.
    let film = File::create(setup.mac.path().join("film.mp4")).unwrap();
    film.set_len(SIZE).unwrap();
    {
        let mut state = setup.phone.state();
        state.sending.forgets_contents = true;
        state.free = Some(SIZE - 1);
    }
    let error = setup.push("film.mp4").unwrap_err();
    assert!(matches!(
        error,
        PushError::NotEnoughSpace { needed: SIZE, .. }
    ));
    setup.phone.state().free = Some(SIZE);
    let copy = copy(only(setup.push("film.mp4").unwrap()));
    assert_eq!(copy.size(), SIZE);
    let largest = setup.phone.state().sending.largest_piece;
    assert_eq!(largest as u64, PIECE);
}

#[test]
fn a_date_is_sent_as_the_macs_local_time() {
    let setup = setup();
    let date = SystemTime::now() - Duration::from_hours(9600);
    let file = File::options()
        .write(true)
        .open(setup.mac.path().join("a.jpg"));
    file.unwrap().set_modified(date).unwrap();
    assert!(copy(setup.push_photo()).date_kept());
    let state = setup.phone.state();
    let Item::Known(_, entry) = &state.folders[&DCIM][0] else {
        panic!("expected a file");
    };
    let zone = jiff::tz::TimeZone::system();
    let expected = zone.to_datetime(jiff::Timestamp::try_from(date).unwrap());
    let sent = entry.modified.unwrap();
    assert_eq!(i16::try_from(sent.year).unwrap(), expected.year());
    assert_eq!(i8::try_from(sent.hour).unwrap(), expected.hour());
    assert_eq!(sent.utc_offset_minutes, None);
}

#[test]
fn a_copy_can_run_on_any_thread() {
    fn check(_: impl Send) {}
    let (setup, stop) = (setup(), Stop::new());
    let into = DevicePath::new("/DCIM").unwrap();
    let mut progress = |_: Progress| {};
    let request = setup.request("a.jpg", &into);
    check(setup.session.push(request, &stop, &mut progress));
}

/// Runs `action` once, after the given number of further questions about single
/// objects was answered.
fn after_questions(
    state: &mut State,
    count: usize,
    action: impl FnOnce(&mut State) + Send + 'static,
) {
    let (mut count, mut action) = (count, Some(action));
    on_child(state, move |state| {
        count -= 1;
        if count == 0
            && let Some(action) = action.take()
        {
            action(state);
        }
        count == 0
    });
}

fn entry_of(state: &mut State, object: u64) -> &mut Entry {
    let mut items = state.folders.values_mut().flatten();
    items
        .find_map(|item| match item {
            Item::Known(id, entry) if id.0 == object => Some(entry),
            _ => None,
        })
        .unwrap()
}

/// Names that some devices take for the same, but people don't.
const SIMILAR: [(&str, &str); 4] = [
    ("k\u{131}z.jpg", "kiz.jpg"),
    ("Ma\u{df}e.jpg", "Masse.jpg"),
    ("a\u{200b}.jpg", "a.jpg"),
    ("a.jpg", "a\u{fe0f}.jpg"),
];

#[test]
fn a_file_with_a_similar_name_is_never_replaced() {
    for (new, old) in SIMILAR {
        let setup = Setup {
            on_conflict: OnConflict::Replace,
            ..setup()
        };
        setup.write(new, b"new");
        setup.phone.state().put(DCIM, OLD, old, None, OLD_PHOTO);
        let file = only(setup.push(new).unwrap());
        assert_eq!(error(&file), NameError::Taken.into(), "{new}");
        assert_eq!(setup.files(), [(old.into(), OLD_PHOTO.to_vec())]);
        assert_eq!(setup.phone.state().changes, [""; 0]);

        // It only appears while the file is sent.
        setup.phone.state().folders.insert(DCIM, Vec::new());
        setup.on_send(move |state, _| state.put(DCIM, OLD, old, None, OLD_PHOTO));
        let file = only(setup.push(new).unwrap());
        assert_eq!(error(&file), NameError::Taken.into(), "{new}");
        assert_eq!(setup.files(), [(old.into(), OLD_PHOTO.to_vec())]);
    }
    // The same name for people too.
    for (new, old) in [("caf\u{e9}.jpg", "CAFE\u{301}.JPG"), ("A.JPG", "a.jpg")] {
        let setup = Setup {
            on_conflict: OnConflict::Replace,
            ..setup()
        };
        fs::rename(setup.mac.path().join("a.jpg"), setup.mac.path().join(new)).unwrap();
        setup.phone.state().put(DCIM, OLD, old, None, OLD_PHOTO);
        copy(only(setup.push(new).unwrap()));
        assert_eq!(setup.files(), [(new.into(), photo())]);
    }
}

#[test]
fn a_folder_with_a_similar_name_is_never_mixed() {
    for (new, old) in SIMILAR {
        for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth, OnConflict::Replace] {
            let setup = Setup {
                on_conflict,
                ..setup()
            };
            let folder = setup.mac.path().join("folders").join(new);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("new"), "new").unwrap();
            {
                let mut state = setup.phone.state();
                let items = state.folders.get_mut(&DCIM).unwrap();
                items.push(fake_folder(9, "folders"));
                state.folders.insert(Some(9), vec![fake_folder(10, old)]);
                state.put(Some(10), 11, "old", None, OLD_PHOTO);
            }
            let report = setup.push("folders").unwrap();
            assert_eq!(report.incomplete_folders().len(), 1);
            let reason = &report.incomplete_folders()[0].reason;
            assert_eq!(*reason, NameError::Taken.into(), "{new}");
            assert_eq!(setup.files_in(Some(10)).len(), 1);
            assert_eq!(setup.phone.state().changes, [""; 0]);
        }
    }
}

#[test]
fn a_large_folder_is_read_once_per_file_and_once_before() {
    for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth, OnConflict::Replace] {
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        let trip = setup.mac.path().join("trip");
        fs::create_dir(&trip).unwrap();
        for number in 0..50 {
            fs::write(trip.join(format!("{number:02}")), "x").unwrap();
        }
        // Everything is new, then everything is there.
        for is_new in [true, false] {
            setup.phone.state().lists = 0;
            let report = setup.push("trip").unwrap();
            let is_sent = is_new || on_conflict != OnConflict::Skip;
            assert_eq!(report.is_complete(), is_sent);
            let lists = setup.phone.state().lists;
            let per_file = if is_sent { 50 } else { 0 };
            // For the space, for creating "trip", and before its first file.
            assert!(lists <= per_file + 6, "{on_conflict:?}: {lists}");
        }
    }
}

#[test]
fn an_old_file_that_changed_meanwhile_is_not_deleted() {
    let setup = setup_replace();
    setup.on_send(|state, sent| {
        if sent == photo().len() as u64 {
            on_child(state, |state| {
                // The new file has its name, and the old one is still to go.
                let is_due = state.changes.len() == 2;
                if is_due {
                    entry_of(state, OLD).kind = EntryKind::File { size: 1 };
                }
                is_due
            });
        }
    });
    let file = setup.push_photo();
    assert_eq!(setup.phone.state().changes.len(), 2);
    assert_eq!(file.leftovers.len(), 1);
    assert_eq!(file.leftovers[0].kind, LeftoverKind::Replaced);
    copy(file);
    assert_eq!(setup.names(), ["a.ferry-old.jpg", "a.jpg"]);
}

#[test]
fn one_of_two_files_with_exactly_the_same_name_is_not_replaced() {
    let setup = setup_replace();
    setup.phone.state().put(DCIM, 10, "a.jpg", None, OLD_PHOTO);
    assert_eq!(error(&setup.push_photo()), NameError::Taken.into());
    assert_eq!(setup.names(), ["a.jpg", "a.jpg"]);
    assert_eq!(setup.phone.state().sending.started, 0);
}

#[test]
fn a_size_that_changes_while_renaming_is_noticed() {
    let setup = setup();
    setup.on_send(|state, sent| {
        if sent == photo().len() as u64 {
            // After sending: the file, twice the folder, and the file again.
            after_questions(state, 4, |state| {
                assert_eq!(state.changes, [""; 0]);
                entry_of(state, 1001).kind = EntryKind::File { size: 1 };
            });
        }
    });
    let file = setup.push_photo();
    assert_eq!(setup.phone.state().changes.len(), 1);
    assert_eq!(error(&file), Error::Changed.into());
    assert_eq!(file.leftovers.len(), 1);
}

#[test]
fn a_folder_that_is_renamed_meanwhile_gets_nothing() {
    // While its names are read, before sending and before renaming.
    for is_sent in [false, true] {
        let setup = setup();
        let rename = |state: &mut State| entry_of(state, 1).name = "Private".into();
        if is_sent {
            setup.on_send(move |state, sent| {
                if sent == photo().len() as u64 {
                    after_questions(state, 2, rename);
                }
            });
        } else {
            // The folder is found for the space first.
            after_questions(&mut setup.phone.state(), 1, rename);
        }
        let file = setup.push_photo();
        assert_eq!(error(&file), Error::NotFound.into(), "{is_sent}");
        let state = setup.phone.state();
        assert_eq!(state.sending.started, usize::from(is_sent));
        // Only the deletion of what was sent.
        assert_eq!(state.changes.len(), usize::from(is_sent));
        assert_eq!(state.folders[&DCIM].len(), 0);
    }
}

#[test]
fn a_running_copy_is_never_reported_as_a_leftover() {
    for polls in 0.. {
        // This way, the second copy reads the folder only while nothing can change.
        let setup = Setup {
            on_conflict: OnConflict::KeepBoth,
            ..setup()
        };
        setup.write("b.jpg", b"b");
        let into = DevicePath::new("/DCIM").unwrap();
        let (stop, mut progress) = (Stop::new(), |_: Progress| {});
        let mut other_progress = |_: Progress| {};
        let first = setup.request("a.jpg", &into);
        let mut first = pin!(setup.session.push(first, &stop, &mut progress));
        let mut context = Context::from_waker(Waker::noop());
        if (0..polls).any(|_| first.as_mut().poll(&mut context).is_ready()) {
            assert!(polls > 6);
            break;
        }
        let second = setup.request("b.jpg", &into);
        let second = setup.session.push(second, &stop, &mut other_progress);
        let mut first = pin!(maybe_done(first));
        let mut second = pin!(maybe_done(second));
        // The first goes as far as it can while the second reads the folder.
        setup.phone.state().stuck_after = Some(0);
        let _ = second.as_mut().poll(&mut context);
        for _ in 0..20 {
            let _ = first.as_mut().poll(&mut context);
        }
        setup.phone.state().stuck_after = None;
        block_on(async { futures_util::join!(first.as_mut(), second.as_mut()) });
        let first = first.take_output().unwrap().unwrap();
        let second = second.take_output().unwrap().unwrap();
        assert!(first.is_complete() && second.is_complete());
        assert_eq!(first.earlier_leftovers(), []);
        assert_eq!(second.earlier_leftovers(), [], "after {polls}");
    }
}

#[test]
fn a_file_that_the_library_left_is_reported() {
    let setup = setup();
    let probe = ".mtp-rs-date-probe-123-0abcdef0.tmp";
    setup.phone.state().put(DCIM, OLD, probe, None, b"x");
    let report = setup.push("a.jpg").unwrap();
    assert_eq!(
        report.earlier_leftovers(),
        [Leftover {
            path: DevicePath::new(&format!("/DCIM/{probe}")).unwrap(),
            kind: LeftoverKind::Incomplete,
        }]
    );
    assert_eq!(setup.names(), [probe, "a.jpg"]);
}

#[test]
fn an_original_is_compared_again_before_it_is_deleted() {
    let setup = setup();
    fs::create_dir(setup.mac.path().join("trip")).unwrap();
    setup.write("trip/a.jpg", b"original");
    let path = setup.mac.path().join("trip/a.jpg");
    let ahead = |seconds| faults::CLOCK_AHEAD.set(Duration::from_secs(seconds));
    ahead(60);
    let file = only(setup.push("trip").unwrap());
    let original = file.original.clone();
    let copy = copy(file);
    let is_there = || copy.has_original(&setup.from, &original).unwrap();
    assert!(is_there());
    ahead(0);
    assert!(is_there());

    // The same size and date, which only the change time tells apart.
    let date = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, "tampered").unwrap();
    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(date).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), date);
    assert!(!is_there());

    fs::remove_file(&path).unwrap();
    assert!(!is_there());
    symlink("../a.jpg", &path).unwrap();
    assert!(!is_there());
    for path in ["../trip/a.jpg", "/a.jpg", ""] {
        assert_eq!(copy.has_original(&setup.from, path.as_ref()), Ok(false));
    }
}

#[test]
fn an_original_that_was_just_changed_is_never_deleted() {
    // On HFS+, another change in the same second would leave the same dates.
    for (clock_ahead, date_ahead, is_settled) in [
        // Changed just now, whatever its date says.
        (0, 0, false),
        (0, -1000, false),
        // Its date is new, although it was put there earlier.
        (60, 60, false),
        (60, 61, false),
        (60, 0, true),
        (60, 1000, true),
    ] {
        let setup = Setup {
            on_conflict: OnConflict::KeepBoth,
            ..setup()
        };
        let path = setup.mac.path().join("a.jpg");
        let file = File::options().write(true).open(path).unwrap();
        // The clock stands still at the moment of the change, however long all this takes.
        let mut now = SystemTime::now();
        loop {
            let distance = Duration::from_secs(i64::unsigned_abs(date_ahead));
            let date = if date_ahead < 0 {
                now - distance
            } else {
                now + distance
            };
            file.set_modified(date).unwrap();
            let changed = file.metadata().unwrap().ctime();
            let changed = SystemTime::UNIX_EPOCH + Duration::from_secs(changed.unsigned_abs());
            if changed <= now + Duration::from_secs(1) {
                break;
            }
            now = changed;
        }
        faults::CLOCK.set(Some(now));
        faults::CLOCK_AHEAD.set(Duration::from_secs(clock_ahead));
        let copy = copy(setup.push_photo());
        faults::CLOCK_AHEAD.set(Duration::ZERO);
        faults::CLOCK.set(None);
        let is_there = copy.has_original(&setup.from, "a.jpg".as_ref());
        assert_eq!(is_there, Ok(is_settled), "{clock_ahead} {date_ahead}");
    }
}

fn folders(folders: &[IncompleteMacFolder]) -> Vec<String> {
    let folders = folders.iter();
    let folders = folders.map(|folder| format!("{:?} {:?}", folder.folder, folder.reason));
    folders.collect()
}

#[test]
fn a_preview_says_what_the_copy_then_does() {
    for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth, OnConflict::Replace] {
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        let mac = setup.mac.path().join("All");
        fs::create_dir_all(mac.join("deep")).unwrap();
        for folder in ["taken", "a:b", "new folder", "strasse"] {
            fs::create_dir(mac.join(folder)).unwrap();
            fs::write(mac.join(folder).join("inside.jpg"), "new").unwrap();
        }
        for file in [
            "a.jpg",
            "new.jpg",
            "B.JPG",
            "folder.jpg",
            "a?.jpg",
            ".DS_Store",
            "strasse.jpg",
            "kiz.jpg",
            // A device could take this one for the other.
            "kız.jpg",
            "deep/a.jpg",
            "deep/new.jpg",
        ] {
            fs::write(mac.join(file), "new").unwrap();
        }
        symlink("a.jpg", mac.join("link")).unwrap();
        {
            let mut state = setup.phone.state();
            let all = vec![
                fake_folder(20, "folder.jpg"),
                fake_folder(21, "DEEP"),
                fake_folder(22, "straße"),
            ];
            state
                .folders
                .get_mut(&DCIM)
                .unwrap()
                .push(fake_folder(10, "All"));
            state.folders.insert(Some(10), all);
            for id in 20..23 {
                state.folders.insert(Some(id), Vec::new());
            }
            for (folder, id, name) in [
                (10, 30, "a.jpg"),
                (10, 31, "b.jpg"),
                (10, 32, "taken"),
                (10, 33, "straße.jpg"),
                (21, 34, "a.jpg"),
            ] {
                state.put(Some(folder), id, name, None, OLD_PHOTO);
            }
        }

        let into = DevicePath::new("/DCIM").unwrap();
        let request = setup.request("All", &into);
        let (mut batch, stop) = (PushBatch::default(), Stop::new());
        let preview = setup.session.preview_push(&mut batch, request, &stop);
        let preview = block_on(preview).unwrap();
        assert_eq!(setup.phone.state().changes, [""; 0]);
        assert_eq!(setup.files_in(Some(10)).len(), 4);
        // The same as the copy itself works out.
        let plan = PushPlan::new(&setup.from, "All", &Stop::new()).unwrap();
        let ledger = Ledger::default();
        let guard = Guard::alone(&ledger);
        let survey = setup
            .session
            .survey_push(request, &plan, (&|_| false, &|_| 0), &guard, None);
        let (survey, _) = block_on(survey).unwrap();
        assert_eq!(preview.space.space, survey.space);

        let report = setup.push("All").unwrap();
        assert_eq!(preview.files.len(), report.files.len());
        for (preview, file) in preview.files.iter().zip(&report.files) {
            assert_eq!(preview.original, file.original);
            let name = file.original.file_name().unwrap().to_str().unwrap();
            let plan = match &preview.plan {
                Planned::Copy | Planned::Replace => format!("complete {name}"),
                Planned::KeepBoth => "complete with a number".into(),
                Planned::Skip => "skipped".into(),
                Planned::LeftOut(reason) => format!("{reason:?}"),
                Planned::Fail(error) => format!("{error:?}"),
            };
            let result = match &file.result {
                PushResult::Complete(copy) => match copy.path.split().unwrap().1 {
                    copy if copy == name => format!("complete {name}"),
                    _ => "complete with a number".into(),
                },
                PushResult::Skipped => "skipped".into(),
                PushResult::LeftOut(reason) => format!("{reason:?}"),
                PushResult::NotCopied(error) => format!("{error:?}"),
            };
            assert_eq!(plan, result, "{on_conflict:?} {}", file.original.display());
        }
        assert_eq!(
            folders(&preview.incomplete_folders),
            folders(&report.incomplete_folders)
        );
    }
}

#[test]
fn a_batch_reads_the_folder_less_often_and_replaces_none_of_its_own_copies() {
    let setup = setup_replace();
    let into = DevicePath::new("/DCIM").unwrap();
    for name in ["b.jpg", "c.jpg"] {
        setup.write(name, &photo());
    }
    let mut batch = PushBatch::default();
    let mut push = |setup: &Setup, name: &str| {
        let request = setup.request(name, &into);
        let stop = Stop::new();
        let mut progress = |_: Progress| {};
        let push = setup
            .session
            .push_next(&mut batch, request, &stop, &mut progress);
        only(block_on(push).unwrap()).result
    };
    assert!(matches!(push(&setup, "a.jpg"), PushResult::Complete(_)));
    let mut lists = Vec::new();
    for name in ["b.jpg", "c.jpg"] {
        let before = setup.phone.state().lists;
        assert!(matches!(push(&setup, name), PushResult::Complete(_)));
        lists.push(setup.phone.state().lists - before);
    }
    // Only right before the name changes.
    assert_eq!(lists, [1, 1]);

    let taken = PushError::Name(NameError::Taken);
    match push(&setup, "a.jpg") {
        PushResult::NotCopied(error) => assert_eq!(error, taken),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_batch_reports_each_leftover_once() {
    let setup = setup();
    let left = ".ferry-0123456789abcdef.partial";
    setup.phone.state().put(Some(1), 60, left, None, b"half");
    for name in ["b.jpg", "Album/c.jpg", "d.jpg"] {
        fs::create_dir_all(setup.mac.path().join("Album")).unwrap();
        setup.write(name, &photo());
    }
    let into = DevicePath::new("/DCIM").unwrap();
    let mut batch = PushBatch::default();
    // The folder in between makes the batch forget the names in the target folder.
    let found = ["a.jpg", "b.jpg", "Album", "d.jpg"].map(|name| {
        let (stop, request) = (Stop::new(), setup.request(name, &into));
        let mut progress = |_: Progress| {};
        let push = setup
            .session
            .push_next(&mut batch, request, &stop, &mut progress);
        let report = block_on(push).unwrap();
        let found = report.earlier_leftovers().iter();
        found.map(|left| left.path.to_string()).collect::<Vec<_>>()
    });
    let once = vec![format!("/DCIM/{left}")];
    assert_eq!(found, [once, vec![], vec![], vec![]]);
}

#[test]
fn a_preview_of_a_large_folder_does_not_take_minutes() {
    const COUNT: u64 = 3000;
    let setup = setup();
    let mac = setup.mac.path().join("All");
    fs::create_dir(&mac).unwrap();
    {
        let mut state = setup.phone.state();
        let folder = fake_folder(1000, "All");
        state.folders.get_mut(&DCIM).unwrap().push(folder);
        state.folders.insert(Some(1000), Vec::new());
        for number in 0..COUNT {
            fs::write(mac.join(format!("new {number}")), "").unwrap();
            let name = format!("old {number}");
            state.put(Some(1000), 2000 + number, &name, None, b"");
        }
    }
    let into = DevicePath::new("/DCIM").unwrap();
    let request = setup.request("All", &into);
    let (mut batch, stop) = (PushBatch::default(), Stop::new());
    let start = std::time::Instant::now();
    let preview = setup.session.preview_push(&mut batch, request, &stop);
    let preview = block_on(preview).unwrap();
    assert_eq!(preview.files.len(), 3000);
    // It takes far less than a second, and took minutes when each file was compared with
    // each name.
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_batch_works_out_the_names_in_the_target_folder_once() {
    let setup = setup();
    setup.write("b.jpg", &photo());
    let into = DevicePath::new("/DCIM").unwrap();
    let (mut batch, stop) = (PushBatch::default(), Stop::new());
    let indexes = ["a.jpg", "b.jpg"].map(|name| {
        let request = setup.request(name, &into);
        block_on(setup.session.preview_push(&mut batch, request, &stop)).unwrap();
        Arc::clone(&batch.index.as_ref().unwrap().1)
    });
    assert!(Arc::ptr_eq(&indexes[0], &indexes[1]));
}
