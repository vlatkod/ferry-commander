// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

use super::*;
use crate::StoragePlace;

/// Two storages, "phone" with the number 1 and "card" with the number 2.
fn phone() -> (TempDir, Files) {
    let folder = tempfile::tempdir().unwrap();
    let place = |id, name: &str| {
        let path = folder.path().join(name);
        fs::create_dir(&path).unwrap();
        StoragePlace {
            id,
            name: name.into(),
            removable: id == 2,
            path: path.to_str().unwrap().into(),
        }
    };
    let files = Files::new(vec![place(1, "phone"), place(2, "card")]);
    (folder, files)
}

fn at(storage: u64, path: &str) -> FilePlace {
    FilePlace {
        storage,
        path: path.into(),
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// What a list says about it now.
fn listed(top: &Path, storage: u64, path: &str) -> ListedFile {
    let about = fs::metadata(top.join(&path[1..])).unwrap();
    let modified = about.modified().unwrap().duration_since(UNIX_EPOCH);
    ListedFile {
        place: at(storage, path),
        size: about.is_file().then_some(about.len()),
        modified: Some(modified.unwrap().as_secs().try_into().unwrap()),
    }
}

/// Everything below a folder, also what the app hides.
fn all(top: &Path) -> Vec<String> {
    fn add(folder: &Path, top: &Path, names: &mut Vec<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path: PathBuf = entry.unwrap().path();
            names.push(path.strip_prefix(top).unwrap().display().to_string());
            if path.is_dir() {
                add(&path, top, names);
            }
        }
    }
    let mut names = Vec::new();
    add(top, top, &mut names);
    names.sort();
    names
}

fn finished(count: u32, arrived: &[&str]) -> JobReport {
    JobReport {
        finished: count,
        arrived: arrived.iter().map(ToString::to_string).collect(),
        ..JobReport::default()
    }
}

#[test]
fn an_item_gets_another_name() {
    let (folder, files) = phone();
    let top = folder.path().join("phone");
    write(&top.join("a.txt"), "a");
    write(&top.join("b.txt"), "b");
    files.rename(at(1, "/a.txt"), "c.txt".into()).unwrap();
    let taken = files.rename(at(1, "/c.txt"), "B.txt".into()).err();
    let problem = NameProblem::Taken;
    assert_eq!(taken, Some(ChangeProblem::Name { problem }));
    let gone = files.rename(at(1, "/a.txt"), "d.txt".into()).err();
    assert_eq!(gone, Some(FileProblem::Gone.into()));
    files.create_folder(at(1, "/"), "New".into()).unwrap();
    assert!(files.create_folder(at(1, "/"), "new".into()).is_err());
    assert_eq!(all(&top), ["New", "b.txt", "c.txt"]);
}

#[test]
fn several_items_are_copied_and_nothing_is_replaced() {
    let (folder, files) = phone();
    let (top, card) = (folder.path().join("phone"), folder.path().join("card"));
    write(&top.join("a.txt"), "new");
    write(&top.join("Trip/one.jpg"), "one");
    write(&card.join("a.txt"), "old");
    write(&card.join("Trip/two.jpg"), "two");
    let into = at(2, "/");
    let job = files.job(
        FileTask::Copy { into },
        vec![at(1, "/a.txt"), at(1, "/Trip")],
    );
    assert_eq!(job.progress().total, 0);
    assert_eq!(job.run(), Ok(finished(2, &["a 2.txt", "Trip 2"])));
    assert_eq!(job.progress(), JobProgress { done: 6, total: 6 });
    assert_eq!(fs::read(card.join("a.txt")).unwrap(), b"old");
    assert_eq!(fs::read(card.join("a 2.txt")).unwrap(), b"new");
    let expected = [
        "Trip",
        "Trip 2",
        "Trip 2/one.jpg",
        "Trip/two.jpg",
        "a 2.txt",
        "a.txt",
    ];
    assert_eq!(all(&card), expected);
    assert_eq!(all(&top), ["Trip", "Trip/one.jpg", "a.txt"]);
}

#[test]
fn moving_leaves_nothing_behind() {
    let (folder, files) = phone();
    let (top, card) = (folder.path().join("phone"), folder.path().join("card"));
    write(&top.join("a.txt"), "a");
    write(&top.join("Trip/one.jpg"), "one");
    write(&top.join("Trip/In/two.jpg"), "two");
    // Within a storage.
    fs::create_dir(top.join("Target")).unwrap();
    let into = at(1, "/Target");
    let items = vec![at(1, "/a.txt"), at(1, "/Trip")];
    let job = files.job(FileTask::Move { into }, items);
    assert_eq!(job.run(), Ok(finished(2, &[])));
    assert_eq!(job.progress(), JobProgress { done: 2, total: 2 });
    // To the other one. An original that was touched just now would stay.
    std::thread::sleep(Duration::from_millis(3_200));
    let into = at(2, "/");
    let job = files.job(FileTask::Move { into }, vec![at(1, "/Target")]);
    assert_eq!(job.run(), Ok(finished(1, &["Target"])));
    assert_eq!(all(&top), Vec::<String>::new());
    let moved = [
        "Target",
        "Target/Trip",
        "Target/Trip/In",
        "Target/Trip/In/two.jpg",
        "Target/Trip/one.jpg",
        "Target/a.txt",
    ];
    assert_eq!(all(&card), moved);
}

#[test]
fn a_folder_does_not_go_into_itself() {
    let (folder, files) = phone();
    let top = folder.path().join("phone");
    write(&top.join("a.txt"), "a");
    fs::create_dir_all(top.join("Trip/In")).unwrap();
    for task in [
        FileTask::Copy {
            into: at(1, "/Trip/In"),
        },
        FileTask::Move {
            into: at(1, "/Trip"),
        },
    ] {
        // Said before the first one is touched.
        let job = files.job(task, vec![at(1, "/a.txt"), at(1, "/Trip")]);
        assert_eq!(job.run(), Err(ChangeProblem::IntoItself));
    }
    assert_eq!(all(&top), ["Trip", "Trip/In", "a.txt"]);
}

#[test]
fn a_problem_with_one_does_not_stop_the_others() {
    let (folder, files) = phone();
    let top = folder.path().join("phone");
    write(&top.join("a.txt"), "a");
    write(&top.join("Trip/one.jpg"), "one");
    write(&top.join("stays.txt"), "s");
    let (a, trip) = (listed(&top, 1, "/a.txt"), listed(&top, 1, "/Trip"));
    let mut gone = a.clone();
    gone.place = at(1, "/gone");
    let copy = files.job(
        FileTask::Copy { into: at(2, "/") },
        vec![at(1, "/gone"), at(3, "/a.txt"), at(1, "/a.txt")],
    );
    let report = copy.run().unwrap();
    assert_eq!((report.finished, report.failed), (1, 2));
    assert_eq!(report.problem, Some(FileProblem::Gone.into()));
    assert_eq!(all(&folder.path().join("card")), ["a.txt"]);
    assert_eq!(copy.progress(), JobProgress { done: 3, total: 3 });

    let job = files.deletion(vec![gone, a, trip]);
    let report = job.run().unwrap();
    assert_eq!(job.progress(), JobProgress { done: 3, total: 3 });
    assert_eq!((report.finished, report.failed), (2, 1));
    assert_eq!(report.problem, Some(FileProblem::Gone.into()));
    assert_eq!(all(&top), ["stays.txt"]);
}

#[test]
fn a_whole_storage_is_never_changed() {
    let (folder, files) = phone();
    let top = folder.path().join("phone");
    write(&top.join("a.txt"), "a");
    let report = files.deletion(vec![listed(&top, 1, "/")]).run().unwrap();
    assert_eq!((report.finished, report.failed), (0, 1));
    assert!(files.rename(at(1, "/"), "x".into()).is_err());
    let into = at(2, "/");
    let job = files.job(FileTask::Move { into }, vec![at(1, "/")]);
    assert_eq!(job.run(), Err(FileProblem::Denied.into()));
    assert_eq!(all(&top), ["a.txt"]);
}

#[test]
fn a_stopped_job_changes_nothing_more() {
    let (folder, files) = phone();
    let top = folder.path().join("phone");
    write(&top.join("a.txt"), "a");
    write(&top.join("b.txt"), "b");
    let items = || vec![at(1, "/a.txt"), at(1, "/b.txt")];
    let seen = ["/a.txt", "/b.txt"].map(|path| listed(&top, 1, path));
    let job = files.deletion(seen.into());
    job.stop();
    let report = job.run().unwrap();
    assert_eq!((report.finished, report.failed), (0, 2));
    assert_eq!(report.problem, Some(ChangeProblem::Stopped));
    let into = at(2, "/");
    let job = files.job(FileTask::Move { into }, items());
    job.stop();
    assert_eq!(job.run(), Err(ChangeProblem::Stopped));
    assert_eq!(all(&top), ["a.txt", "b.txt"]);
    assert_eq!(all(&folder.path().join("card")), Vec::<String>::new());
}

/// The original stays if its copy can't be proven to be the same.
#[test]
fn a_file_that_was_just_changed_is_copied_and_kept() {
    let (folder, files) = phone();
    let (top, card) = (folder.path().join("phone"), folder.path().join("card"));
    fs::create_dir(top.join("Trip")).unwrap();
    fs::write(top.join("Trip/new.txt"), "new").unwrap();
    let into = at(2, "/");
    let job = files.job(FileTask::Move { into }, vec![at(1, "/Trip")]);
    let report = job.run().unwrap();
    // The folder is there only because of the file.
    let numbers = (report.finished, report.failed, report.kept);
    assert_eq!(numbers, (0, 0, 1));
    assert_eq!(all(&top), ["Trip", "Trip/new.txt"]);
    assert_eq!(all(&card), ["Trip", "Trip/new.txt"]);
}

/// Four files that each fit, but not together. Nothing is copied then.
#[test]
fn the_space_is_checked_for_everything_together() {
    let (folder, files) = phone();
    let top = folder.path().join("phone");
    let free = files.spaces().unwrap()[1].free;
    let mut items = Vec::new();
    for number in 0..4 {
        // It has this size, but no bytes on the disk.
        let name = format!("{number}.bin");
        let file = fs::File::create(top.join(&name)).unwrap();
        file.set_len(free / 3).unwrap();
        items.push(at(1, &format!("/{name}")));
    }
    let into = at(2, "/");
    let result = files.job(FileTask::Copy { into }, items).run();
    assert!(matches!(result, Err(ChangeProblem::NoSpace { needed, free }) if needed > free));
    assert_eq!(all(&folder.path().join("card")), Vec::<String>::new());
}

#[test]
fn deleting_stops_in_the_middle_of_a_folder() {
    const COUNT: usize = 5_000;
    let (folder, files) = phone();
    let trip = folder.path().join("phone/Trip");
    fs::create_dir(&trip).unwrap();
    for number in 0..COUNT {
        fs::write(trip.join(number.to_string()), "").unwrap();
    }
    fs::write(folder.path().join("phone/a.txt"), "").unwrap();
    let seen = ["/Trip", "/a.txt"].map(|path| listed(&folder.path().join("phone"), 1, path));
    let job = files.deletion(seen.into());
    let left = || fs::read_dir(&trip).unwrap().count();
    let report = std::thread::scope(|scope| {
        let work = scope.spawn(|| job.run());
        let end = Instant::now() + Duration::from_secs(10);
        while left() == COUNT && Instant::now() < end {}
        job.stop();
        work.join().unwrap().unwrap()
    });
    assert!((1..COUNT).contains(&left()));
    assert_eq!((report.finished, report.failed), (0, 2));
    assert_eq!(report.problem, Some(ChangeProblem::Stopped));
    assert!(folder.path().join("phone/a.txt").exists());
}

/// Another app can replace it while the person reads the question.
#[test]
fn only_what_the_person_has_seen_is_deleted() {
    let (folder, files) = phone();
    let top = folder.path().join("phone");
    let old = SystemTime::now() - Duration::from_hours(1);
    let set = |path: &str, date| {
        let file = fs::File::open(top.join(path)).unwrap();
        file.set_modified(date).unwrap();
    };
    for name in ["date.txt", "size.txt", "same.txt", "kind"] {
        write(&top.join(name), "old");
        set(name, old);
    }
    write(&top.join("Trip/a.txt"), "a");
    set("Trip", old);
    let names = ["/date.txt", "/size.txt", "/same.txt", "/kind", "/Trip"];
    let seen = names.map(|path| listed(&top, 1, path));
    write(&top.join("date.txt"), "new");
    write(&top.join("size.txt"), "newer");
    set("size.txt", old);
    fs::remove_file(top.join("kind")).unwrap();
    fs::create_dir(top.join("kind")).unwrap();
    set("kind", old);
    // A folder has another date after every change in it.
    write(&top.join("Trip/b.txt"), "b");
    let report = files.deletion(seen.into()).run().unwrap();
    assert_eq!((report.finished, report.failed), (2, 3));
    assert_eq!(report.problem, Some(FileProblem::Changed.into()));
    assert_eq!(all(&top), ["date.txt", "kind", "size.txt"]);
}

/// A file and a folder that can't be read. Nothing may look complete then.
#[test]
fn what_is_missing_in_a_folder_is_counted() {
    for hidden in ["Trip/hidden.txt", "Trip/Hidden"] {
        for is_move in [false, true] {
            let (folder, files) = phone();
            let (top, card) = (folder.path().join("phone"), folder.path().join("card"));
            write(&top.join("Trip/one.txt"), "one");
            write(&top.join("Trip/Hidden/two.txt"), "two");
            write(&top.join("Trip/hidden.txt"), "three");
            std::thread::sleep(Duration::from_millis(3_200));
            write(&top.join("Trip/new.txt"), "new");
            let allow = |mode| {
                let mode = fs::Permissions::from_mode(mode);
                fs::set_permissions(top.join(hidden), mode).unwrap();
            };
            allow(0o000);
            let into = at(2, "/");
            let task = if is_move {
                FileTask::Move { into }
            } else {
                FileTask::Copy { into }
            };
            let report = files.job(task, vec![at(1, "/Trip")]).run().unwrap();
            allow(0o755);
            // The one that was just changed is at both places.
            let numbers = (report.finished, report.failed, report.kept);
            assert_eq!(numbers, (0, 1, u32::from(is_move)), "{hidden}");
            assert!(report.problem.is_some());
            assert_eq!(report.arrived, ["Trip"]);
            assert!(top.join(hidden).exists());
            assert_eq!(top.join("Trip/one.txt").exists(), !is_move);
            assert!(card.join("Trip/one.txt").exists());
        }
    }
}

/// Those that had no turn aren't errors.
#[test]
fn a_stopped_folder_is_one_stop() {
    const COUNT: usize = 3_000;
    let (folder, files) = phone();
    let trip = folder.path().join("phone/Trip");
    for number in 0..COUNT {
        write(&trip.join(number.to_string()), "x");
    }
    let into = at(2, "/");
    let job = files.job(FileTask::Copy { into }, vec![at(1, "/Trip")]);
    let report = std::thread::scope(|scope| {
        let work = scope.spawn(|| job.run());
        let end = Instant::now() + Duration::from_secs(10);
        while job.progress().done == 0 && Instant::now() < end {}
        job.stop();
        work.join().unwrap().unwrap()
    });
    assert_eq!((report.finished, report.failed), (0, 1));
    assert_eq!(report.problem, Some(ChangeProblem::Stopped));
}
