// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

#[cfg(target_vendor = "apple")]
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicUsize;

use futures_executor::block_on;
use futures_util::FutureExt;

use super::*;
use crate::DeviceManager;
use crate::Planned;
use crate::fake::{FakePhone, PIECE, STORAGE, State, folder as fake_folder};
use crate::mac_folder::faults::{self, Moment};
use crate::transport::Item;

const DATE: DateTime = DateTime {
    year: 2026,
    month: 12,
    day: 19,
    hour: 8,
    minute: 20,
    second: 5,
    utc_offset_minutes: Some(0),
};

/// A phone with one photo, `/DCIM/a.jpg`, and an empty folder on the Mac.
struct Setup {
    phone: FakePhone,
    session: Arc<Session>,
    mac: tempfile::TempDir,
    into: MacFolder,
    on_conflict: OnConflict,
}

const DCIM: Option<u64> = Some(1);
const PHOTO: u64 = 2;

fn photo() -> Vec<u8> {
    (0..10 * PIECE + 500)
        .map(|byte| u8::try_from(byte % 251).unwrap())
        .collect()
}

fn setup() -> Setup {
    let phone = FakePhone::default();
    {
        let mut state = phone.state();
        state.folders.insert(None, vec![fake_folder(1, "DCIM")]);
        state.put(DCIM, PHOTO, "a.jpg", Some(DATE), &photo());
    }
    let mac = tempfile::tempdir().unwrap();
    Setup {
        session: connect(&phone),
        phone,
        into: MacFolder::open(mac.path()).unwrap(),
        mac,
        on_conflict: OnConflict::Skip,
    }
}

fn connect(phone: &FakePhone) -> Arc<Session> {
    let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
    block_on(manager.open(&FakePhone::id())).unwrap()
}

impl Setup {
    fn pull(&self, path: &str) -> Result<PullReport, PullError> {
        self.pull_until(path, &Stop::new())
    }

    fn pull_until(&self, path: &str, stop: &Stop) -> Result<PullReport, PullError> {
        let path = DevicePath::new(path).unwrap();
        block_on(
            self.session
                .pull(self.request(&path), stop, &mut |_: Progress| {}),
        )
    }

    fn request<'a>(&'a self, path: &'a DevicePath) -> PullRequest<'a> {
        PullRequest {
            storage: STORAGE,
            path,
            into: &self.into,
            on_conflict: self.on_conflict,
        }
    }

    /// Copies the photo and returns its only result.
    fn pull_photo(&self) -> FileResult {
        only(self.pull("/DCIM/a.jpg").unwrap())
    }

    fn on_read(&self, on_read: impl FnMut(&mut State, usize) + Send + 'static) {
        self.phone.state().on_read = Some(Box::new(on_read));
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.mac.path().join(name)).unwrap()
    }

    /// The names on the Mac, with folders, without temporary files.
    fn names(&self) -> Vec<String> {
        let (_, finished) = all_names(self.mac.path());
        finished
    }

    fn temporary_files(&self) -> usize {
        all_names(self.mac.path()).0.len()
    }
}

fn all_names(folder: &Path) -> (Vec<String>, Vec<String>) {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if entry.file_type().unwrap().is_dir() {
            let (temporary, finished) = all_names(&entry.path());
            let inside = temporary.into_iter().chain(finished);
            names.extend(inside.map(|inside| format!("{name}/{inside}")));
        }
        names.push(name);
    }
    names.sort();
    names.into_iter().partition(|name| name.contains(".ferry-"))
}

fn only(mut report: PullReport) -> FileResult {
    assert_eq!(report.files.len(), 1);
    report.files.remove(0).result
}

fn copy(result: FileResult) -> VerifiedCopy {
    match result {
        FileResult::Complete(copy) => copy,
        other => panic!("not copied: {other:?}"),
    }
}

fn error(result: FileResult) -> PullError {
    match result {
        FileResult::NotCopied(error) => error,
        other => panic!("not an error: {other:?}"),
    }
}

/// The start, the middle, the last piece and after the last piece.
const MOMENTS: [usize; 4] = [0, 5 * PIECE, 10 * PIECE, 10 * PIECE + 500];

/// Checks that nothing looks complete and the phone still has everything. Then
/// copies again and checks the result.
fn check_after_interruption(mut setup: Setup, moment: usize) {
    assert_eq!(setup.names(), [""; 0], "at {moment}");
    {
        let mut state = setup.phone.state();
        assert_eq!(state.unfinished_reads, 0);
        state.on_read = None;
        state.stuck = false;
        state.broken = false;
        assert_eq!(state.contents[&PHOTO].len(), photo().len());
    }
    if !setup.session.is_open() {
        setup.session = connect(&setup.phone);
    }
    let original = setup.phone.state().contents[&PHOTO].clone();
    let copy = copy(setup.pull_photo());
    assert_eq!(copy.size(), original.len() as u64);
    assert_eq!(setup.read("a.jpg"), original, "at {moment}");
    assert_eq!(setup.temporary_files(), 0);
}

#[test]
fn unplugging_at_any_point_leaves_no_incomplete_file() {
    for moment in MOMENTS {
        let setup = setup();
        setup.on_read(move |state, position| state.broken |= position == moment);
        let error = error(setup.pull_photo());
        assert_eq!(error, Error::Disconnected.into());
        assert_eq!(setup.temporary_files(), usize::from(moment > 0));
        check_after_interruption(setup, moment);
    }
}

#[test]
fn stopping_at_any_point_leaves_no_incomplete_file_and_frees_the_phone() {
    // After the last piece, nothing is left to stop.
    for moment in &MOMENTS[..3] {
        let (setup, stop) = (setup(), Stop::new());
        let moment = *moment;
        setup.on_read({
            let stop = stop.clone();
            move |_, position| {
                if position == moment {
                    stop.stop();
                }
            }
        });
        let report = setup.pull_until("/DCIM/a.jpg", &stop).unwrap();
        assert!(!report.is_complete());
        assert_eq!(error(only(report)), PullError::Stopped);
        // The phone was told, not just left alone.
        assert_eq!(setup.phone.state().abandoned_reads, 0);
        assert!(block_on(setup.session.storages()).is_ok());
        check_after_interruption(setup, moment);
    }
}

#[test]
fn dropping_the_future_at_any_point_leaves_no_incomplete_file() {
    for moment in MOMENTS {
        let setup = setup();
        setup.on_read(move |state, position| state.stuck |= position == moment);
        let path = DevicePath::new("/DCIM/a.jpg").unwrap();
        let (stop, mut progress) = (Stop::new(), |_: Progress| {});
        let pull = setup
            .session
            .pull(setup.request(&path), &stop, &mut progress);
        assert!(pull.now_or_never().is_none());
        setup.phone.state().stuck = false;
        assert!(block_on(setup.session.storages()).is_ok());
        check_after_interruption(setup, moment);
    }
}

#[test]
fn a_disk_that_fills_up_leaves_nothing_behind() {
    for moment in &MOMENTS[..3] {
        let setup = setup();
        faults::FULL_AT.set(Some(*moment as u64));
        let error = error(setup.pull_photo());
        faults::FULL_AT.set(None);
        assert_eq!(error, PullError::DiskFull);
        assert_eq!(setup.temporary_files(), 0);
        assert_eq!(setup.phone.state().abandoned_reads, 0);
        check_after_interruption(setup, *moment);
    }
}

#[test]
fn a_file_that_changes_while_it_is_read_is_not_complete() {
    for moment in MOMENTS {
        let setup = setup();
        // The size stays the same.
        setup.on_read(move |state, position| {
            if position == moment {
                let later = DateTime { second: 6, ..DATE };
                state.put(DCIM, PHOTO, "a.jpg", Some(later), &vec![7; photo().len()]);
            }
        });
        let error = error(setup.pull_photo());
        assert_eq!(error, Error::Changed.into());
        assert_eq!(setup.temporary_files(), 0);
        check_after_interruption(setup, moment);
    }
}

#[test]
fn a_wrong_number_of_bytes_is_never_complete() {
    for actual in [0, photo().len() - 1, photo().len() + 1] {
        let setup = setup();
        let mut contents = photo();
        contents.resize(actual, 0);
        setup.phone.state().contents.insert(PHOTO, contents);
        let wrong_size = PullError::WrongSize {
            expected: photo().len() as u64,
            actual: actual as u64,
        };
        assert_eq!(error(setup.pull_photo()), wrong_size);
        assert_eq!(setup.names(), [""; 0]);
        assert_eq!(setup.temporary_files(), 0);
    }
}

#[test]
fn a_file_that_never_ends_does_not_fill_the_disk() {
    let setup = setup();
    let endless = vec![0; photo().len() * 100];
    setup.phone.state().contents.insert(PHOTO, endless);
    let furthest = Arc::new(AtomicUsize::new(0));
    setup.on_read({
        let furthest = Arc::clone(&furthest);
        move |_, position| furthest.store(position, Ordering::Relaxed)
    });
    let error = error(setup.pull_photo());
    assert!(matches!(error, PullError::WrongSize { .. }));
    assert!(furthest.load(Ordering::Relaxed) <= photo().len());
}

/// Unplugs in the middle and connects again.
fn interrupted() -> Setup {
    let mut setup = setup();
    setup.on_read(|state, position| state.broken = position == 5 * PIECE);
    error(setup.pull_photo());
    setup.phone.state().on_read = None;
    setup.phone.state().reads.clear();
    setup.session = connect(&setup.phone);
    setup
}

#[test]
fn only_the_end_of_a_long_interrupted_copy_is_read_again() {
    let mut setup = setup();
    let long: Vec<u8> = photo().repeat(20);
    setup
        .phone
        .state()
        .put(DCIM, PHOTO, "a.jpg", Some(DATE), &long);
    setup.on_read(|state, position| state.broken = position == 150 * PIECE);
    error(setup.pull_photo());
    setup.phone.state().on_read = None;
    setup.session = connect(&setup.phone);
    copy(setup.pull_photo());
    assert_eq!(setup.read("a.jpg"), long);
    let from = 150 * PIECE as u64 - OVERLAP;
    assert_eq!(setup.phone.state().reads, [0, from]);
}

#[test]
fn a_changed_original_starts_again() {
    let later = DateTime { minute: 21, ..DATE };
    let longer = [photo(), vec![1]].concat();
    let other = vec![7; photo().len()];
    // Even a change that neither the date nor the size shows is noticed.
    for (date, contents) in [(later, photo()), (DATE, longer), (DATE, other)] {
        let setup = interrupted();
        setup
            .phone
            .state()
            .put(DCIM, PHOTO, "a.jpg", Some(date), &contents);
        copy(setup.pull_photo());
        assert_eq!(setup.read("a.jpg"), contents);
        assert_eq!(setup.phone.state().reads.last(), Some(&0));
        assert_eq!(setup.temporary_files(), 0);
    }
}

/// The change is in the part that is here already, where nobody looks again.
#[test]
fn a_copy_only_goes_on_with_the_same_revision() {
    let long: Vec<u8> = photo().repeat(20);
    let mut changed = long.clone();
    changed[0] ^= 1;
    let first = Proof::Revision(1);
    let from = 150 * PIECE as u64 - OVERLAP;
    for (before, now, reads) in [
        (first, first, vec![0, from]),
        (first, Proof::Revision(2), vec![0, from, 0]),
        (first, Proof::JustChanged, vec![0, from, 0]),
        (Proof::JustChanged, first, vec![0, from, 0]),
    ] {
        let mut setup = setup();
        let put = |contents: &[u8], proof| {
            let mut state = setup.phone.state();
            state.put(DCIM, PHOTO, "a.jpg", Some(DATE), contents);
            state.proof = Some(proof);
        };
        put(&long, before);
        setup.on_read(|state, position| state.broken = position == 150 * PIECE);
        error(setup.pull_photo());
        setup.phone.state().on_read = None;
        let contents = if reads.len() == 2 { &long } else { &changed };
        put(contents, now);
        setup.session = connect(&setup.phone);
        assert_eq!(copy(setup.pull_photo()).proof, now);
        assert!(setup.read("a.jpg") == *contents);
        assert_eq!(setup.phone.state().reads, reads);
    }
}

#[test]
fn a_phone_that_only_sends_whole_files_starts_again() {
    let setup = setup();
    let long = photo().repeat(20);
    setup
        .phone
        .state()
        .put(DCIM, PHOTO, "a.jpg", Some(DATE), &long);
    let stop = Stop::new();
    setup.on_read({
        let stop = stop.clone();
        move |_, position| {
            if position == 150 * PIECE {
                stop.stop();
            }
        }
    });
    let _ = setup.pull_until("/DCIM/a.jpg", &stop).unwrap();
    setup.phone.state().on_read = None;
    setup.phone.state().whole_files_only = true;
    copy(setup.pull_photo());
    assert_eq!(setup.read("a.jpg"), long);
    assert_eq!(setup.phone.state().reads, [0, 0]);
}

#[test]
fn a_file_without_a_date_is_copied_but_never_continued() {
    let mut setup = setup();
    setup
        .phone
        .state()
        .put(DCIM, PHOTO, "a.jpg", None, &photo());
    setup.on_read(|state, position| state.broken = position == 5 * PIECE);
    error(setup.pull_photo());
    assert_eq!(setup.temporary_files(), 0);
    setup.phone.state().on_read = None;
    setup.session = connect(&setup.phone);
    assert!(!copy(setup.pull_photo()).date_kept());
    assert_eq!(setup.read("a.jpg"), photo());
}

#[test]
fn a_name_that_is_taken_at_the_last_moment_is_not_replaced() {
    // The same name on a Mac. CI also runs on Linux, where it isn't.
    const OTHER: &str = if cfg!(target_vendor = "apple") {
        "A.JPG"
    } else {
        "a.jpg"
    };

    for no_exclusive_rename in [false, true] {
        faults::NO_EXCLUSIVE_RENAME.set(no_exclusive_rename);
        for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth] {
            let setup = Setup {
                on_conflict,
                ..setup()
            };
            let path = setup.mac.path().join(OTHER);
            setup.on_read(move |_, position| {
                if position > 10 * PIECE {
                    fs::write(&path, "other").unwrap();
                }
            });
            let result = setup.pull_photo();
            assert_eq!(setup.read("a.jpg"), b"other");
            assert_eq!(setup.temporary_files(), 0);
            if on_conflict == OnConflict::Skip {
                assert!(matches!(result, FileResult::Skipped));
                assert_eq!(setup.names(), [OTHER]);
            } else {
                assert_eq!(copy(result).name(), "a 2.jpg");
                assert_eq!(setup.read("a 2.jpg"), photo());
            }
        }
        // Without a conflict.
        let setup = setup();
        copy(setup.pull_photo());
        assert_eq!(setup.read("a.jpg"), photo());
    }
    faults::NO_EXCLUSIVE_RENAME.set(false);
}

#[test]
fn a_failed_flush_removes_the_file_for_good() {
    for (error, reported) in [
        (Errno::IO, Errno::IO.into()),
        (Errno::NOSPC, PullError::DiskFull),
    ] {
        let setup = setup();
        faults::FAIL_FLUSH.set(Some((0, error)));
        assert_eq!(self::error(setup.pull_photo()), reported);
        assert_eq!(setup.names(), [""; 0]);
        assert_eq!(setup.temporary_files(), 0);
        copy(setup.pull_photo());
    }
}

#[test]
fn a_copy_is_not_complete_until_its_name_is_on_the_disk() {
    let setup = setup();
    // First the file is flushed, then the folder that has the new name.
    faults::FAIL_FLUSH.set(Some((1, Errno::IO)));
    assert_eq!(error(setup.pull_photo()), Errno::IO.into());
    // The file itself is whole, so it may stay.
    assert_eq!(setup.read("a.jpg"), photo());
}

#[test]
fn a_new_folder_must_be_on_the_disk_too() {
    let setup = setup();
    faults::FAIL_FLUSH.set(Some((0, Errno::IO)));
    let report = setup.pull("/DCIM").unwrap();
    assert_eq!(report.incomplete_folders()[0].reason, Errno::IO.into());
    assert_eq!(error(only(report)), Errno::IO.into());
}

#[test]
fn an_interrupted_copy_that_could_not_be_flushed_is_not_continued() {
    let setup = setup();
    setup.on_read(|state, position| state.broken = position == 5 * PIECE);
    faults::FAIL_FLUSH.set(Some((0, Errno::IO)));
    assert_eq!(error(setup.pull_photo()), Error::Disconnected.into());
    assert_eq!(setup.temporary_files(), 0);
}

#[test]
fn a_copy_that_is_replaced_right_after_its_rename_is_not_complete() {
    for contents in [&b"other"[..], &photo()] {
        let (setup, contents) = (setup(), contents.to_vec());
        let path = setup.mac.path().join("a.jpg");
        let action = move || {
            fs::remove_file(&path).unwrap();
            fs::write(&path, contents).unwrap();
        };
        faults::AT.set(Some((Moment::Renamed, Box::new(action))));
        assert!(matches!(error(setup.pull_photo()), PullError::Disk { .. }));
    }
    // Cut off in place.
    let setup = setup();
    let path = setup.mac.path().join("a.jpg");
    let action = move || fs::write(&path, "short").unwrap();
    faults::AT.set(Some((Moment::Renamed, Box::new(action))));
    assert!(matches!(error(setup.pull_photo()), PullError::Disk { .. }));
}

#[test]
fn a_reserved_name_that_others_use_is_left_to_them() {
    faults::NO_EXCLUSIVE_RENAME.set(true);
    // Another program writes into the empty file.
    let setup = setup();
    let path = setup.mac.path().join("a.jpg");
    let action = move || fs::write(&path, "other").unwrap();
    faults::AT.set(Some((Moment::Reserved, Box::new(action))));
    assert!(matches!(setup.pull_photo(), FileResult::Skipped));
    assert_eq!(setup.read("a.jpg"), b"other");
    assert_eq!(setup.temporary_files(), 0);

    // The rename fails. The empty file goes, unless it isn't empty any more.
    for is_used in [false, true] {
        let setup = self::setup();
        let folder = setup.mac.path().to_owned();
        let action = move || {
            let (temporary, _) = all_names(&folder);
            fs::remove_file(folder.join(&temporary[0])).unwrap();
            if is_used {
                fs::write(folder.join("a.jpg"), "other").unwrap();
            }
        };
        faults::AT.set(Some((Moment::Checked, Box::new(action))));
        assert!(matches!(error(setup.pull_photo()), PullError::Disk { .. }));
        assert_eq!(setup.mac.path().join("a.jpg").exists(), is_used);
    }
    faults::NO_EXCLUSIVE_RENAME.set(false);
}

#[test]
fn files_that_belong_to_another_name_are_not_replaced_with_it() {
    // On exFAT, "._a.jpg" holds the attributes of "a.jpg". FAT32 is the same, but
    // has the exclusive rename. A disk that stores no note could be like that too.
    for fault in [&faults::NO_EXCLUSIVE_RENAME, &faults::NO_NOTES] {
        fault.set(true);
        check_names_of_companions();
        fault.set(false);
    }
}

fn check_names_of_companions() {
    let mut setup = setup();
    fs::write(setup.mac.path().join("._a.jpg"), "mine").unwrap();
    setup
        .phone
        .state()
        .put(DCIM, 10, "._b.jpg", Some(DATE), b"b");
    assert!(matches!(setup.pull_photo(), FileResult::Skipped));
    let result = only(setup.pull("/DCIM/._b.jpg").unwrap());
    assert_eq!(error(result), PullError::NameNotAllowed);
    setup.on_conflict = OnConflict::KeepBoth;
    assert_eq!(copy(setup.pull_photo()).name(), "a 2.jpg");
    assert_eq!(setup.read("._a.jpg"), b"mine");

    // Those of a file that is gone are in nobody's way. If it is there, its name is taken.
    let attributes = [0, 5, 22, 7, 0, 2, 0, 0];
    setup.on_conflict = OnConflict::Skip;
    fs::write(setup.mac.path().join("._a.jpg"), attributes).unwrap();
    fs::write(setup.mac.path().join("a.jpg"), "mine").unwrap();
    assert!(matches!(setup.pull_photo(), FileResult::Skipped));
    fs::remove_file(setup.mac.path().join("a.jpg")).unwrap();
    assert_eq!(copy(setup.pull_photo()).name(), "a.jpg");
}

#[test]
fn another_file_with_the_same_size_and_date_is_noticed_by_its_id() {
    let setup = setup();
    setup.on_read(|state, position| {
        if position == 5 * PIECE {
            // The old contents can still be read.
            state.folders.get_mut(&DCIM).unwrap().clear();
            state.put(DCIM, 3, "a.jpg", Some(DATE), &vec![7; photo().len()]);
        }
    });
    assert_eq!(error(setup.pull_photo()), Error::Changed.into());
    assert_eq!(setup.names(), [""; 0]);
    setup.phone.state().on_read = None;
    assert_eq!(copy(setup.pull_photo()).object, ObjectId(3));
    assert_eq!(setup.read("a.jpg"), vec![7; photo().len()]);
}

#[test]
fn a_date_that_differs_only_while_reading_is_noticed() {
    let setup = setup();
    setup.phone.state().date_when_read = Some(DateTime { second: 6, ..DATE });
    assert_eq!(error(setup.pull_photo()), Error::Changed.into());
    assert_eq!(setup.names(), [""; 0]);
}

#[test]
fn existing_files_are_skipped_without_reading_them() {
    let mut setup = setup();
    fs::write(setup.mac.path().join("a.jpg"), "mine").unwrap();
    let report = setup.pull("/DCIM/a.jpg").unwrap();
    assert!(!report.is_complete());
    assert!(matches!(only(report), FileResult::Skipped));
    assert_eq!(setup.phone.state().reads, [0; 0]);

    setup.on_conflict = OnConflict::KeepBoth;
    assert_eq!(copy(setup.pull_photo()).name(), "a 2.jpg");
    assert_eq!(copy(setup.pull_photo()).name(), "a 3.jpg");
    assert_eq!(setup.read("a.jpg"), b"mine");
}

#[test]
fn names_from_the_phone_cannot_leave_the_folder() {
    let setup = setup();
    let outside = tempfile::tempdir().unwrap();
    // Links that are already there, to a folder, to a file, and to nothing.
    let camera = setup.mac.path().join("DCIM");
    fs::create_dir(&camera).unwrap();
    let link = |to: &str, name: &str| {
        std::os::unix::fs::symlink(outside.path().join(to), camera.join(name)).unwrap();
    };
    link("", "linked");
    link("file", "file-link.jpg");
    link("missing", "broken-link.jpg");
    fs::write(outside.path().join("file"), "outside").unwrap();
    {
        let mut state = setup.phone.state();
        let bad = [
            "",
            ".",
            "..",
            "/",
            "../b.jpg",
            "/tmp/b.jpg",
            "x/../../b",
            "b\0c",
        ];
        for (id, name) in (10..).zip(bad) {
            state.put(DCIM, id, name, Some(DATE), b"bad");
        }
        state.put(DCIM, 30, "file-link.jpg", Some(DATE), b"bad");
        state.put(DCIM, 31, "broken-link.jpg", Some(DATE), b"bad");
        let folders = [(40, "linked"), (41, ".."), (42, "../up"), (43, "ok")];
        for (id, name) in folders {
            let items = state.folders.get_mut(&DCIM).unwrap();
            items.push(fake_folder(id, name));
            state.put(Some(id), id + 10, "c.jpg", Some(DATE), b"c");
        }
    }
    let report = setup.pull("/DCIM").unwrap();
    assert_eq!(fs::read(outside.path().join("file")).unwrap(), b"outside");
    assert_eq!(all_names(outside.path()), (vec![], vec!["file".into()]));
    let complete: Vec<_> = report
        .files()
        .iter()
        .filter(|file| matches!(file.result, FileResult::Complete(_)))
        .map(|file| format!("{}/{}", file.folder, file.name))
        .collect();
    assert_eq!(complete, ["/DCIM/a.jpg", "/DCIM/ok/c.jpg"]);
    let mut reasons: Vec<_> = report
        .incomplete_folders()
        .iter()
        .map(|folder| (folder.folder.to_string(), folder.reason.clone()))
        .collect();
    reasons.sort_by(|a, b| a.0.cmp(&b.0));
    let not_allowed = ("/DCIM".to_owned(), PullError::NameNotAllowed);
    let taken = ("/DCIM/linked".to_owned(), PullError::NameTaken);
    assert_eq!(reasons, [not_allowed.clone(), not_allowed, taken]);
    assert!(!report.is_complete());
    let parent = setup.mac.path().parent().unwrap();
    assert!(!parent.join("b.jpg").exists() && !parent.join("up").exists());
}

// CI also runs on Linux, where these names differ.
#[cfg(target_vendor = "apple")]
#[test]
fn names_that_are_equal_on_the_mac_never_replace_each_other() {
    for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth, OnConflict::Replace] {
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        {
            let mut state = setup.phone.state();
            state.put(DCIM, 10, "A.jpg", Some(DATE), b"upper");
            // é as one character and as two.
            state.put(DCIM, 11, "\u{e9}", Some(DATE), b"one");
            state.put(DCIM, 12, "e\u{301}", Some(DATE), b"two");
            for (id, name) in [(20, "Trip"), (21, "TRIP")] {
                let items = state.folders.get_mut(&DCIM).unwrap();
                items.push(fake_folder(id, name));
                let contents = name.as_bytes();
                state.put(Some(id), id + 10, "c.jpg", Some(DATE), contents);
            }
        }
        let report = setup.pull("/DCIM").unwrap();
        // Every copy that counts as complete is there with the right contents.
        let mut complete = HashSet::new();
        for file in report.files() {
            if let FileResult::Complete(copy) = &file.result {
                let folder = &file.folder.to_string()[1..];
                let path = format!("{folder}/{}", copy.name());
                let size = setup.read(&path).len() as u64;
                assert_eq!(size, copy.size(), "{path}");
                assert!(complete.insert(path.to_lowercase()));
            }
        }
        let expected = if on_conflict == OnConflict::KeepBoth {
            5
        } else {
            3
        };
        assert_eq!(complete.len(), expected);
        // The second folder isn't mixed into the first.
        assert_eq!(report.incomplete_folders().len(), 1);
        assert_eq!(report.incomplete_folders()[0].reason, PullError::NameTaken);
        assert!(!report.is_complete());
    }
}

#[test]
fn one_failed_file_does_not_stop_the_folder() {
    let setup = setup();
    {
        let mut state = setup.phone.state();
        state.put(DCIM, 10, "b.jpg", Some(DATE), b"b");
        state.contents.insert(10, b"too long".to_vec());
        state.put(DCIM, 11, "c.jpg", Some(DATE), b"c");
        // Two files with one name: nobody can tell which one a path means.
        state.put(DCIM, 12, "same.jpg", Some(DATE), b"1");
        state.put(DCIM, 13, "same.jpg", Some(DATE), b"2");
    }
    let report = setup.pull("/DCIM").unwrap();
    assert_eq!(setup.names(), ["DCIM", "DCIM/a.jpg", "DCIM/c.jpg"]);
    assert!(!report.is_complete());
    let failed = report
        .files()
        .iter()
        .filter(|file| matches!(file.result, FileResult::NotCopied(_)));
    assert_eq!(failed.count(), 3);
}

#[test]
fn after_unplugging_all_other_files_are_reported_too() {
    let setup = setup();
    for id in 10..15 {
        let name = format!("{id}.jpg");
        setup
            .phone
            .state()
            .put(DCIM, id, &name, Some(DATE), b"more");
    }
    setup.on_read(|state, position| state.broken = position == 5 * PIECE);
    let report = setup.pull("/DCIM").unwrap();
    assert_eq!(report.files().len(), 6);
    for file in report.files() {
        let FileResult::NotCopied(error) = &file.result else {
            panic!("{file:?}");
        };
        assert_eq!(*error, Error::Disconnected.into());
    }
}

#[test]
fn a_phone_that_locks_during_a_read_is_reported_as_locked() {
    for refusal in [
        Error::AccessDenied,
        Error::Device {
            detail: "general error".into(),
        },
    ] {
        let setup = setup();
        setup.phone.state().put(DCIM, 10, "b.jpg", Some(DATE), b"b");
        setup.on_read(move |state, position| {
            if position == 5 * PIECE {
                state.read_error = Some(refusal.clone());
                state.locked = true;
            }
        });
        let report = setup.pull("/DCIM").unwrap();
        for file in report.files {
            assert_eq!(error(file.result), Error::NotReady.into());
        }
        // The rest can be copied later.
        assert_eq!(setup.temporary_files(), 1);
    }
}

#[test]
fn a_phone_that_hangs_does_not_delay_every_file() {
    let setup = setup();
    for id in 10..30 {
        let name = format!("{id}.jpg");
        setup
            .phone
            .state()
            .put(DCIM, id, &name, Some(DATE), b"more");
    }
    setup.on_read(|state, position| state.hangs = position == 5 * PIECE);
    let report = setup.pull("/DCIM").unwrap();
    assert_eq!(report.files().len(), 21);
    assert!(!report.is_complete());
    // The read, and the question whether the phone still answers.
    assert_eq!(setup.phone.state().timeouts, 2);
}

#[test]
fn one_protected_file_does_not_stop_the_others() {
    let setup = setup();
    setup.phone.state().put(DCIM, 10, "b.jpg", Some(DATE), b"b");
    let mut reads = 0;
    setup.on_read(move |state, _| {
        reads += 1;
        state.read_error = (reads == 1).then_some(Error::AccessDenied);
    });
    let mut files = setup.pull("/DCIM").unwrap().files;
    copy(files.pop().unwrap().result);
    let refused = error(files.pop().unwrap().result);
    assert_eq!(refused, Error::AccessDenied.into());
}

#[test]
fn a_folder_with_unreadable_items_is_incomplete() {
    let setup = setup();
    let mut state = setup.phone.state();
    state.folders.get_mut(&DCIM).unwrap().push(Item::Unreadable);
    drop(state);
    let report = setup.pull("/DCIM").unwrap();
    assert_eq!(setup.read("DCIM/a.jpg"), photo());
    assert!(!report.is_complete());
    let reason = &report.incomplete_folders()[0].reason;
    assert_eq!(*reason, PullError::Unreadable { count: 1 });
}

#[test]
fn endless_folders_end() {
    let setup = setup();
    // The folder contains itself.
    let mut state = setup.phone.state();
    state
        .folders
        .get_mut(&DCIM)
        .unwrap()
        .push(fake_folder(1, "again"));
    drop(state);
    let stop = Stop::new();
    let report = setup.pull_until("/DCIM", &stop);
    // The phone contradicts itself, so either answer is fine, but not "complete".
    assert!(!report.is_ok_and(|report| report.is_complete()));
}

#[test]
fn too_little_space_is_noticed_before_anything_is_written() {
    let setup = setup();
    setup
        .phone
        .state()
        .put(DCIM, 10, "b.jpg", Some(DATE), &photo());
    let needed = 2 * photo().len() as u64;
    faults::FREE.set(Some(needed - 1));
    let error = setup.pull("/DCIM").unwrap_err();
    let available = needed - 1;
    assert_eq!(error, PullError::NotEnoughSpace { needed, available });
    assert_eq!(setup.names(), [""; 0]);
    assert_eq!(setup.phone.state().reads, [0; 0]);

    faults::FREE.set(Some(needed));
    assert!(setup.pull("/DCIM").unwrap().is_complete());
    // Everything is there, so no space is needed.
    faults::FREE.set(Some(0));
    assert!(setup.pull("/DCIM").is_ok());

    faults::FREE.set(None);

    // An unfinished copy needs only the rest.
    let setup = interrupted();
    let rest = (photo().len() - 5 * PIECE) as u64;
    faults::FREE.set(Some(rest - 1));
    assert!(setup.pull("/DCIM/a.jpg").is_err());
    faults::FREE.set(Some(rest));
    copy(setup.pull_photo());
    faults::FREE.set(None);
}

#[test]
fn space_that_others_take_is_noticed_before_the_next_file() {
    let setup = setup();
    setup.phone.state().put(DCIM, 10, "b.jpg", Some(DATE), b"b");
    setup.on_read(|_, _| faults::FREE.set(Some(0)));
    let mut files = setup.pull("/DCIM").unwrap().files;
    faults::FREE.set(None);
    let no_space = PullError::NotEnoughSpace {
        needed: 1,
        available: 0,
    };
    assert_eq!(error(files.pop().unwrap().result), no_space);
    copy(files.pop().unwrap().result);
    assert_eq!(setup.phone.state().reads, [0]);
}

#[test]
fn progress_never_passes_the_total_and_the_phone_counts_as_busy() {
    let setup = setup();
    setup
        .phone
        .state()
        .put(DCIM, PHOTO, "a.jpg", Some(DATE), b"short");
    let known = block_on(setup.session.storages());
    let path = DevicePath::new("/DCIM/a.jpg").unwrap();
    let listed = Arc::new(AtomicUsize::new(0));
    let mut progress = |progress: Progress| {
        assert!(progress.bytes <= progress.total_bytes, "{progress:?}");
        // A question to the phone would have to wait for the read.
        let storages = setup.session.storages_without_waiting().now_or_never();
        assert_eq!(storages.as_ref(), Some(&known));
        // The first report comes after the listing, before the end of the file.
        listed.fetch_add(1, Ordering::Relaxed);
    };
    // It grows between the listing and the reading.
    let longer = photo().repeat(3);
    setup.phone.state().after_child = Some(Box::new(move |state| {
        state.put(DCIM, PHOTO, "a.jpg", Some(DATE), &longer);
    }));
    let stop = Stop::new();
    let pull = setup
        .session
        .pull(setup.request(&path), &stop, &mut progress);
    assert_eq!(copy(only(block_on(pull).unwrap())).size(), 31_500);
    assert!(listed.load(Ordering::Relaxed) >= 2);
}

#[test]
fn a_copy_can_run_on_any_thread() {
    fn check(_: impl Send) {}
    let (setup, stop) = (setup(), Stop::new());
    let path = DevicePath::new("/DCIM").unwrap();
    let mut progress = |_: Progress| {};
    check(
        setup
            .session
            .pull(setup.request(&path), &stop, &mut progress),
    );
}

#[test]
fn a_locked_phone_is_reported_as_locked() {
    let setup = setup();
    setup.phone.state().locked = true;
    let error = setup.pull("/DCIM/a.jpg").unwrap_err();
    assert_eq!(error, Error::NotReady.into());
}

#[test]
fn stopping_before_the_first_file_copies_nothing() {
    let (setup, stop) = (setup(), Stop::new());
    stop.stop();
    let error = setup.pull_until("/DCIM", &stop).unwrap_err();
    assert_eq!(error, PullError::Stopped);
    assert_eq!(setup.names(), [""; 0]);
}

#[test]
fn progress_is_complete_but_not_reported_for_every_piece() {
    let setup = setup();
    let long = vec![1; 2000 * PIECE];
    setup
        .phone
        .state()
        .put(DCIM, PHOTO, "a.jpg", Some(DATE), &long);
    let path = DevicePath::new("/DCIM").unwrap();
    let mut reports = Vec::new();
    let start = Instant::now();
    let mut progress = |progress| reports.push(progress);
    let stop = Stop::new();
    let pull = setup
        .session
        .pull(setup.request(&path), &stop, &mut progress);
    assert!(block_on(pull).unwrap().is_complete());
    let allowed = 2 + start.elapsed().as_millis() / PROGRESS_INTERVAL.as_millis();
    assert!(reports.len() as u128 <= allowed);
    let total_bytes = long.len() as u64;
    let end = Progress {
        bytes: total_bytes,
        total_bytes,
        files: 1,
        total_files: 1,
        transferred: total_bytes,
    };
    assert_eq!(reports.last(), Some(&end));
}

/// The Mac already has another `a.jpg`, which is to be replaced.
fn setup_replace() -> Setup {
    let setup = Setup {
        on_conflict: OnConflict::Replace,
        ..setup()
    };
    fs::write(setup.mac.path().join("a.jpg"), "old").unwrap();
    setup
}

/// Runs a test as on most disks, as on exFAT, which can't exchange two files, and as
/// on FAT32, which replaces one of them instead.
fn for_each_disk(test: impl Fn()) {
    for (is_exfat, is_fat32) in [(false, false), (true, false), (false, true)] {
        faults::NO_EXCHANGE.set(is_exfat);
        faults::NO_EXCLUSIVE_RENAME.set(is_exfat);
        faults::ONLY_CLAIMS_EXCHANGE.set(is_fat32);
        test();
    }
    faults::NO_EXCHANGE.set(false);
    faults::ONLY_CLAIMS_EXCHANGE.set(false);
    faults::NO_EXCLUSIVE_RENAME.set(false);
}

#[test]
fn an_interrupted_replacement_keeps_the_old_file() {
    for_each_disk(|| {
        for moment in MOMENTS {
            for way in 0..4 {
                let (mut setup, stop) = (setup_replace(), Stop::new());
                setup.on_read({
                    let stop = stop.clone();
                    let path = setup.mac.path().join("a.jpg");
                    move |state, position| {
                        assert_eq!(fs::read(&path).unwrap(), b"old");
                        if position == moment {
                            match way {
                                0 => state.broken = true,
                                1 => stop.stop(),
                                2 => state.stuck = true,
                                _ => faults::FULL_AT.set(Some(moment as u64)),
                            }
                        }
                    }
                });
                let path = DevicePath::new("/DCIM/a.jpg").unwrap();
                let mut progress = |_: Progress| {};
                let request = setup.request(&path);
                let report = setup
                    .session
                    .pull(request, &stop, &mut progress)
                    .now_or_never();
                faults::FULL_AT.set(None);
                // After the last piece, there is nothing to stop or to write.
                let is_over = moment == photo().len() && [1, 3].contains(&way);
                assert_eq!(report.is_none(), way == 2);
                if is_over {
                    assert_eq!(setup.read("a.jpg"), photo());
                } else {
                    assert_eq!(setup.read("a.jpg"), b"old", "{way} at {moment}");
                }
                setup.phone.state().stuck = false;
                setup.phone.state().on_read = None;
                if !setup.session.is_open() {
                    setup.session = connect(&setup.phone);
                }
                assert_eq!(copy(setup.pull_photo()).name(), "a.jpg");
                assert_eq!(setup.read("a.jpg"), photo());
                assert_eq!(setup.names(), ["a.jpg"]);
                assert_eq!(setup.temporary_files(), 0);
            }
        }
    });
}

#[test]
fn both_files_are_complete_while_one_replaces_the_other() {
    let setup = setup_replace();
    let folder = setup.mac.path().to_owned();
    let seen = Arc::new(AtomicUsize::new(0));
    let action = {
        let seen = Arc::clone(&seen);
        move || {
            assert_eq!(fs::read(folder.join("a.jpg")).unwrap(), photo());
            let (temporary, _) = all_names(&folder);
            assert_eq!(fs::read(folder.join(&temporary[0])).unwrap(), b"old");
            seen.store(1, Ordering::Relaxed);
        }
    };
    faults::AT.set(Some((Moment::Exchanged, Box::new(action))));
    copy(setup.pull_photo());
    assert_eq!(seen.load(Ordering::Relaxed), 1);
    assert_eq!(setup.temporary_files(), 0);
}

#[test]
fn a_file_that_appears_in_the_place_of_the_old_one_is_not_replaced() {
    for_each_disk(|| {
        for is_folder in [false, true] {
            let setup = setup_replace();
            let folder = setup.mac.path().to_owned();
            let action = move || {
                fs::rename(folder.join("a.jpg"), folder.join("moved")).unwrap();
                if is_folder {
                    fs::create_dir(folder.join("a.jpg")).unwrap();
                } else {
                    fs::write(folder.join("a.jpg"), "new").unwrap();
                }
            };
            faults::AT.set(Some((Moment::Replacing, Box::new(action))));
            assert_eq!(error(setup.pull_photo()), PullError::NameTaken);
            assert_eq!(setup.read("moved"), b"old");
            if !is_folder {
                assert_eq!(setup.read("a.jpg"), b"new");
            }
            assert_eq!(setup.names(), ["a.jpg", "moved"]);
            assert_eq!(setup.temporary_files(), 0);
        }
    });
}

#[test]
fn a_replacement_that_is_not_on_the_disk_is_undone() {
    let setup = setup_replace();
    // First the file is flushed, then the folder in which the names were traded.
    faults::FAIL_FLUSH.set(Some((1, Errno::IO)));
    assert_eq!(error(setup.pull_photo()), Errno::IO.into());
    assert_eq!(setup.read("a.jpg"), b"old");
    assert_eq!(setup.temporary_files(), 0);
}

#[test]
fn the_old_file_is_not_deleted_if_the_new_one_was_damaged() {
    let setup = setup_replace();
    let path = setup.mac.path().join("a.jpg");
    let action = move || fs::write(&path, "short").unwrap();
    faults::AT.set(Some((Moment::Exchanged, Box::new(action))));
    let PullError::Disk { detail } = error(setup.pull_photo()) else {
        panic!("expected a disk error");
    };
    let (temporary, _) = all_names(setup.mac.path());
    assert!(detail.contains(&temporary[0]));
    assert_eq!(setup.read(&temporary[0]), b"old");
}

#[test]
fn only_files_are_replaced() {
    for is_folder in [true, false] {
        let setup = Setup {
            on_conflict: OnConflict::Replace,
            ..setup()
        };
        let path = setup.mac.path().join("a.jpg");
        if is_folder {
            fs::create_dir(&path).unwrap();
        } else {
            std::os::unix::fs::symlink("elsewhere", &path).unwrap();
        }
        assert_eq!(error(setup.pull_photo()), PullError::NameTaken);
        assert_eq!(setup.phone.state().reads, [0; 0]);
        assert!(fs::symlink_metadata(&path).is_ok());

        // A file where a folder is needed.
        fs::write(setup.mac.path().join("DCIM"), "mine").unwrap();
        let report = setup.pull("/DCIM").unwrap();
        assert_eq!(report.incomplete_folders()[0].reason, PullError::NameTaken);
        assert_eq!(setup.read("DCIM"), b"mine");
    }
}

#[test]
fn a_file_that_appears_at_the_last_moment_gets_its_name_back() {
    let setup = setup_replace();
    let path = setup.mac.path().join("a.jpg");
    faults::AT.set(Some((
        Moment::Exchanging,
        Box::new(move || {
            fs::remove_file(&path).unwrap();
            fs::write(&path, "new").unwrap();
        }),
    )));
    assert_eq!(error(setup.pull_photo()), PullError::NameTaken);
    assert_eq!(setup.read("a.jpg"), b"new");
    assert_eq!(setup.temporary_files(), 0);
}

#[test]
fn the_disk_decides_which_file_is_replaced() {
    // Some devices could take these for the same name, but a Mac doesn't.
    for (new, old) in [("k\u{131}z.jpg", "kiz.jpg"), ("kiz.jpg", "k\u{131}z.jpg")] {
        let setup = Setup {
            on_conflict: OnConflict::Replace,
            ..setup()
        };
        {
            let mut state = setup.phone.state();
            state.folders.insert(DCIM, Vec::new());
            state.put(DCIM, 10, new, Some(DATE), b"new");
        }
        fs::create_dir(setup.mac.path().join("DCIM")).unwrap();
        let path = |name: &str| setup.mac.path().join("DCIM").join(name);
        fs::write(path(old), "old").unwrap();
        assert!(setup.pull("/DCIM").unwrap().is_complete());
        assert_eq!(fs::read(path(old)).unwrap(), b"old");
        assert_eq!(fs::read(path(new)).unwrap(), b"new");

        // Both are there and both are replaced.
        setup.phone.state().put(DCIM, 11, old, Some(DATE), b"newer");
        assert!(setup.pull("/DCIM").unwrap().is_complete());
        assert_eq!(fs::read(path(old)).unwrap(), b"newer");
        assert_eq!(fs::read(path(new)).unwrap(), b"new");
    }
}

#[cfg(target_vendor = "apple")]
#[test]
fn an_empty_copy_is_recognised_even_if_its_number_changes() {
    for renumbers in [false, true] {
        faults::RENUMBERS_EMPTY.set(renumbers);
        let setup = Setup {
            on_conflict: OnConflict::Replace,
            ..setup()
        };
        {
            let mut state = setup.phone.state();
            state.folders.insert(DCIM, Vec::new());
            state.put(DCIM, 10, "empty", Some(DATE), b"");
            state.put(DCIM, 11, "EMPTY", Some(DATE), b"not empty");
            state.put(DCIM, 12, "other", Some(DATE), b"new");
        }
        fs::create_dir(setup.mac.path().join("DCIM")).unwrap();
        // An empty file of the user can still be replaced.
        fs::write(setup.mac.path().join("DCIM/other"), "").unwrap();
        let report = setup.pull("/DCIM").unwrap();
        faults::RENUMBERS_EMPTY.set(false);
        let mut results = report.files.into_iter().map(|file| file.result);
        copy(results.next().unwrap());
        assert_eq!(error(results.next().unwrap()), PullError::NameTaken);
        copy(results.next().unwrap());
        assert_eq!(setup.read("DCIM/empty"), b"");
        assert_eq!(setup.read("DCIM/other"), b"new");
    }
}

#[test]
fn a_replacement_keeps_the_permissions_and_tags() {
    use std::os::unix::fs::PermissionsExt;

    for_each_disk(|| {
        for mode in [0o600, 0o644, 0o640, 0o400, 0o664] {
            let setup = setup_replace();
            let path = setup.mac.path().join("a.jpg");
            let file = fs::File::open(&path).unwrap();
            crate::mac_folder::set_tags(&file, b"red").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o4000 | mode)).unwrap();
            let modes = Arc::new(std::sync::Mutex::new(Vec::new()));
            setup.on_read({
                let (modes, folder) = (Arc::clone(&modes), setup.mac.path().to_owned());
                move |_, _| {
                    let (temporary, _) = all_names(&folder);
                    let file = fs::metadata(folder.join(&temporary[0])).unwrap();
                    modes
                        .lock()
                        .unwrap()
                        .push(file.permissions().mode() & 0o777);
                }
            });
            copy(setup.pull_photo());
            assert_eq!(setup.read("a.jpg"), photo());
            let now = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(now & 0o7777, mode, "{mode:o}");
            let file = fs::File::open(&path).unwrap();
            assert_eq!(
                crate::mac_folder::tags(&file).as_deref(),
                Ok(&b"red"[..]),
                "{mode:o}"
            );
            // Also if nobody may write to it.
            let mark = crate::mac_folder::quarantine(&file);
            assert!(mark.is_some_and(|mark| mark.starts_with("0081;")));
            assert_eq!(crate::mac_folder::read_note(&file), None);
            // Nor could anyone else read it before it was complete.
            let modes = modes.lock().unwrap();
            assert!(!modes.is_empty());
            for during in &*modes {
                assert_eq!(during & 0o077 & !mode, 0, "{during:o} for {mode:o}");
            }
        }
    });
}

#[test]
fn an_unfinished_copy_becomes_as_private_as_the_file_it_replaces() {
    use std::os::unix::fs::PermissionsExt;

    for can_change in [true, false] {
        // Nothing was to be replaced yet, so others may read what has arrived.
        let mut setup = interrupted();
        setup.on_conflict = OnConflict::Replace;
        let (temporary, _) = all_names(setup.mac.path());
        let temporary = setup.mac.path().join(&temporary[0]);
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644)).unwrap();
        let path = setup.mac.path().join("a.jpg");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        let reads = setup.phone.state().reads.len();
        let seen = Arc::new(AtomicUsize::new(0));
        setup.on_read({
            let seen = Arc::clone(&seen);
            move |_, _| {
                seen.fetch_or(mode(&temporary) as usize, Ordering::Relaxed);
            }
        });
        faults::NO_MODES.set(!can_change);
        let result = setup.pull_photo();
        faults::NO_MODES.set(false);
        assert_eq!(mode(&path), 0o600);
        if can_change {
            copy(result);
            assert_eq!(setup.read("a.jpg"), photo());
            assert_eq!(seen.load(Ordering::Relaxed), 0o600);
        } else {
            assert!(matches!(error(result), PullError::Disk { .. }));
            assert_eq!(setup.read("a.jpg"), b"old");
            assert_eq!(setup.phone.state().reads.len(), reads);
        }
    }
}

#[test]
fn space_for_replacements_is_counted_file_by_file() {
    let size = photo().len() as u64;
    // Which files are there, and what is needed for two of the same size.
    for (there, on_conflict, needed) in [
        (&["a.jpg", "b.jpg"][..], OnConflict::Replace, size),
        (&["a.jpg"], OnConflict::Replace, size),
        (&["b.jpg"], OnConflict::Replace, 2 * size),
        (&["a.jpg", "b.jpg"], OnConflict::KeepBoth, 2 * size),
    ] {
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        setup
            .phone
            .state()
            .put(DCIM, 10, "b.jpg", Some(DATE), &photo());
        let folder = setup.mac.path().join("DCIM");
        fs::create_dir(&folder).unwrap();
        for name in there {
            fs::write(folder.join(name), photo()).unwrap();
        }
        let available = needed - 1;
        faults::FREE.set(Some(available));
        let error = setup.pull("/DCIM").unwrap_err();
        assert_eq!(error, PullError::NotEnoughSpace { needed, available });
        faults::FREE.set(Some(needed));
        assert!(setup.pull("/DCIM").unwrap().is_complete());
        faults::FREE.set(None);
    }

    // Deleting one of two names of a file frees nothing.
    let setup = setup_replace();
    setup
        .phone
        .state()
        .put(DCIM, 10, "b.jpg", Some(DATE), &photo());
    let folder = setup.mac.path().join("DCIM");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.jpg"), photo()).unwrap();
    fs::hard_link(folder.join("a.jpg"), setup.mac.path().join("link")).unwrap();
    let needed = 2 * size;
    let no_space = PullError::NotEnoughSpace {
        needed,
        available: needed - 1,
    };
    faults::FREE.set(Some(needed - 1));
    assert_eq!(setup.pull("/DCIM").unwrap_err(), no_space);
    // Not even if both names are replaced.
    fs::hard_link(folder.join("a.jpg"), folder.join("b.jpg")).unwrap();
    assert_eq!(setup.pull("/DCIM").unwrap_err(), no_space);
    faults::FREE.set(Some(needed));
    assert!(setup.pull("/DCIM").unwrap().is_complete());
    faults::FREE.set(None);
}

#[test]
fn a_replacement_is_private_from_the_moment_it_is_created() {
    use std::os::unix::fs::PermissionsExt;

    let setup = setup_replace();
    let folder = setup.mac.path().to_owned();
    let seen = Arc::new(AtomicUsize::new(0));
    let action = {
        let seen = Arc::clone(&seen);
        move || {
            let (temporary, _) = all_names(&folder);
            let file = fs::metadata(folder.join(&temporary[0])).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, 0o600);
            seen.store(1, Ordering::Relaxed);
        }
    };
    faults::AT.set(Some((Moment::Created, Box::new(action))));
    copy(setup.pull_photo());
    assert_eq!(seen.load(Ordering::Relaxed), 1);
}

/// What a preview says, in the words of the copy itself.
fn foretold(plan: &Planned<PullError>, name: &str) -> String {
    match plan {
        Planned::Copy | Planned::Replace => format!("complete {name}"),
        Planned::KeepBoth => "complete with a number".into(),
        Planned::Skip => "skipped".into(),
        Planned::Fail(error) => format!("{error:?}"),
        Planned::LeftOut(_) => unreachable!(),
    }
}

#[test]
fn a_preview_says_what_the_copy_then_does() {
    if !cfg!(target_vendor = "apple") {
        // It expects a usual Mac disk. CI also runs on Linux, which takes more names for
        // different ones.
        return;
    }
    for on_conflict in [OnConflict::Skip, OnConflict::KeepBoth, OnConflict::Replace] {
        let setup = Setup {
            on_conflict,
            ..setup()
        };
        {
            let mut state = setup.phone.state();
            let folders = [
                "Sub", "sub", "taken", "b.JPG", "bad/name", "twins", "deep", "link",
            ];
            let folders = (100..).zip(folders).map(|(id, name)| fake_folder(id, name));
            state.folders.get_mut(&DCIM).unwrap().extend(folders);
            for (folder, id, name) in [
                (1, 10, "new.jpg"),
                (1, 11, "NEW.jpg"),
                (1, 12, "folder.jpg"),
                (1, 13, "b.jpg"),
                (1, 14, "twin.jpg"),
                (1, 15, "twin.jpg"),
                (1, 16, ".."),
                (1, 17, "link.jpg"),
                // One file for a Mac.
                (1, 18, "straße.jpg"),
                (1, 19, "STRASSE.jpg"),
                // Two files for a Mac.
                (1, 30, "kız.jpg"),
                (1, 31, "kiz.jpg"),
                (100, 20, "in Sub.jpg"),
                (101, 21, "in sub.jpg"),
                (102, 22, "in taken.jpg"),
                (103, 23, "in b.jpg"),
                (106, 24, "a.jpg"),
                (107, 25, "behind the link.jpg"),
            ] {
                state.put(Some(folder), id, name, Some(DATE), b"new");
            }
            for id in 100..108 {
                state.folders.entry(Some(id)).or_default();
            }
        }
        let elsewhere = tempfile::tempdir().unwrap();
        let mac = setup.mac.path().join("DCIM");
        fs::create_dir_all(mac.join("deep")).unwrap();
        fs::create_dir(mac.join("folder.jpg")).unwrap();
        for file in ["a.jpg", "taken", "deep/a.jpg", "twin.jpg"] {
            fs::write(mac.join(file), "old").unwrap();
        }
        for link in ["link", "link.jpg"] {
            std::os::unix::fs::symlink(elsewhere.path(), mac.join(link)).unwrap();
        }

        let before = all_names(setup.mac.path());
        let path = DevicePath::new("/DCIM").unwrap();
        let request = setup.request(&path);
        let preview = block_on(setup.session.preview_pull(request, &Stop::new())).unwrap();
        assert_eq!(all_names(setup.mac.path()), before);
        assert_eq!(setup.phone.state().reads, [] as [u64; 0]);
        assert!(preview.space.is_enough());

        let report = setup.pull("/DCIM").unwrap();
        assert_eq!(preview.files.len(), report.files.len());
        for (preview, file) in preview.files.iter().zip(&report.files) {
            assert_eq!((&preview.folder, &preview.name), (&file.folder, &file.name));
            let result = match &file.result {
                FileResult::Complete(copy) if copy.name() != file.name => {
                    "complete with a number".into()
                }
                FileResult::Complete(copy) => format!("complete {}", copy.name()),
                FileResult::Skipped => "skipped".into(),
                FileResult::NotCopied(error) => format!("{error:?}"),
            };
            let plan = foretold(&preview.plan, &file.name);
            assert_eq!(
                plan, result,
                "{on_conflict:?} {}/{}",
                file.folder, file.name
            );
        }
        let folders = |folders: &[IncompleteFolder]| {
            let folders = folders.iter();
            let folders = folders.map(|folder| format!("{} {:?}", folder.folder, folder.reason));
            folders.collect::<Vec<_>>()
        };
        assert_eq!(
            folders(&preview.incomplete_folders),
            folders(&report.incomplete_folders)
        );
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }
}

#[test]
fn a_preview_adds_up_the_space_of_several_copies() {
    let setup = setup();
    let size = photo().len() as u64;
    let path = DevicePath::new("/DCIM/a.jpg").unwrap();
    let preview = |on_conflict| {
        let request = PullRequest {
            on_conflict,
            ..setup.request(&path)
        };
        block_on(setup.session.preview_pull(request, &Stop::new()))
            .unwrap()
            .space
    };
    faults::FREE.set(Some(2 * size - 1));
    let first = preview(OnConflict::Skip);
    assert_eq!((first.needed(), first.is_enough()), (size, true));
    let both = first.followed_by(first);
    assert_eq!((both.needed(), both.is_enough()), (2 * size, false));
    // A replaced file makes room for the next one.
    fs::write(setup.mac.path().join("a.jpg"), photo()).unwrap();
    let first = preview(OnConflict::Replace);
    assert!(first.followed_by(first).is_enough());
    faults::FREE.set(None);
}
