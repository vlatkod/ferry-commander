// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::Arc;

use super::super::record::{Saved, SavedImport, SavedState};
use super::super::{Route, TransferOutcome};
use super::*;
use crate::follow::Mark;
use crate::{DeviceId, DevicePath, Storage, StorageId};

const NAME: &str = "queue.jsonl";

fn transfer(id: u64, original: &str) -> Record {
    Record::Transfer(Box::new(Saved {
        id,
        operation: 1,
        device: DeviceId::new("serial-number".into()),
        own: None,
        is_own_unknown: false,
        known_as: Vec::new(),
        device_name: None,
        storage: Storage {
            id: StorageId(1),
            name: "Internal".into(),
            removable: false,
            capacity: 1,
            free: 1,
            shares: crate::Shares::AllFiles,
        },
        route: Arc::new(Route::ToDevice {
            original: original.into(),
            into: DevicePath::new("/").unwrap(),
        }),
        moves: false,
        asks: true,
        decision: None,
        asked: 0,
        state: SavedState::Waiting,
        unfinished: Vec::new(),
        outcome: Arc::<TransferOutcome>::default(),
        total_files: 0,
        total_bytes: 0,
        is_emptied: false,
        is_cleared: false,
        is_forgotten: false,
        import: None,
    }))
}

fn ids(records: &[Record]) -> Vec<u64> {
    let ids = records.iter().map(|record| match record {
        Record::Transfer(saved) => saved.id,
        _ => 0,
    });
    ids.collect()
}

/// Another test may have started a program that has the lock for a moment.
fn open(folder: &Path) -> Result<(Journal, Loaded), QueueError> {
    loop {
        match Journal::open(folder, NAME) {
            Err(QueueError::InUse) => std::thread::yield_now(),
            result => return result,
        }
    }
}

/// A file with one transfer from the start and two that were added.
fn create(folder: &Path) -> Vec<u8> {
    let (mut journal, _) = open(folder).unwrap();
    journal.rewrite([transfer(1, "/a")].into_iter()).unwrap();
    for id in 2..=3 {
        journal.append(&[transfer(id, "/a")], true).unwrap();
    }
    fs::read(folder.join(NAME)).unwrap()
}

#[test]
fn a_cut_off_end_only_loses_what_was_being_added() {
    let folder = tempfile::tempdir().unwrap();
    let all = create(folder.path());
    let ends: Vec<_> = (0..all.len()).filter(|at| all[*at] == b'\n').collect();
    // The header and the first transfer were written in one step.
    for len in ends[1] + 1..=all.len() {
        fs::write(folder.path().join(NAME), &all[..len]).unwrap();
        let (_, loaded) = open(folder.path()).unwrap();
        let complete = ends.iter().filter(|end| **end < len).count() - 1;
        assert_eq!(loaded.damaged, None);
        assert_eq!(ids(&loaded.records), [1, 2, 3][..complete], "{len} bytes");
    }
}

#[test]
fn a_damaged_file_is_kept_and_what_can_be_read_is_used() {
    let folder = tempfile::tempdir().unwrap();
    let all = create(folder.path());
    let mut lines: Vec<_> = all
        .split(|byte| *byte == b'\n')
        .map(<[u8]>::to_vec)
        .collect();
    // A changed letter in the second transfer.
    let place = lines[2].len() / 2;
    lines[2][place] ^= 1;
    let damaged = lines.join(&b'\n');
    for number in 1..=2 {
        fs::write(folder.path().join(NAME), &damaged).unwrap();
        let (mut journal, loaded) = open(folder.path()).unwrap();
        assert_eq!(ids(&loaded.records), [1, 3]);
        let aside = folder.path().join(format!("{NAME}.damaged-{number}"));
        assert_eq!(loaded.damaged.as_ref(), Some(&aside));
        assert_eq!(fs::read(aside).unwrap(), damaged);
        journal.rewrite(loaded.records.into_iter()).unwrap();
        drop(journal);
        assert_eq!(open(folder.path()).unwrap().1.damaged, None);
    }
}

#[test]
fn anything_else_is_damaged_too() {
    let folder = tempfile::tempdir().unwrap();
    for contents in [
        &b""[..],
        b"\0\0\0\0",
        b"{}\n",
        b"{\"format\":\"other\",\"version\":1}\n",
    ] {
        fs::write(folder.path().join(NAME), contents).unwrap();
        let (_, loaded) = open(folder.path()).unwrap();
        assert!(loaded.damaged.is_some());
        assert!(loaded.records.is_empty());
    }
    let file = File::create(folder.path().join(NAME)).unwrap();
    file.set_len(MAX_SIZE + 1).unwrap();
    assert!(open(folder.path()).unwrap().1.damaged.is_some());
}

#[test]
fn paths_that_lead_elsewhere_are_not_used() {
    let folder = tempfile::tempdir().unwrap();
    for original in ["a", "/a/../b", "/"] {
        let (mut journal, _) = open(folder.path()).unwrap();
        let records = [transfer(1, original), transfer(2, "/a")];
        journal.rewrite(records.into_iter()).unwrap();
        drop(journal);
        let (_, loaded) = open(folder.path()).unwrap();
        assert_eq!(ids(&loaded.records), [2], "{original}");
        assert!(loaded.damaged.is_some());
    }
}

#[test]
fn a_newer_file_is_not_touched() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(NAME);
    let contents = b"{\"format\":\"ferry-queue\",\"version\":6,\"new\":[]}\nsomething new\n";
    fs::write(&path, contents).unwrap();
    assert_eq!(open(folder.path()).err(), Some(QueueError::Newer));
    assert_eq!(fs::read(&path).unwrap(), contents);
    let files = fs::read_dir(folder.path()).unwrap();
    assert_eq!(files.count(), 2, "only the file and the lock");
}

#[test]
fn only_the_user_can_read_the_file() {
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("new/folder");
    create(&folder);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&folder.join(NAME)), 0o600);
    assert_eq!(mode(&folder.join(format!("{NAME}.lock"))), 0o600);

    // Someone else could have put a link there.
    let other = parent.path().join("other");
    fs::rename(folder.join(NAME), &other).unwrap();
    symlink(&other, folder.join(NAME)).unwrap();
    assert!(matches!(open(&folder).err(), Some(QueueError::Disk { .. })));
}

#[test]
fn only_one_can_use_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let first = open(folder.path()).unwrap();
    let second = Journal::open(folder.path(), NAME);
    assert_eq!(second.err(), Some(QueueError::InUse));
    drop(first);
    open(folder.path()).unwrap();
}

/// Before version 3, a copy that was begun had no mark. Nobody knows what became of it.
#[test]
fn copies_that_were_begun_by_an_older_version_have_no_mark() {
    let old = concat!(
        r#"{"Begin":{"id":1,"copy":{"original":{"path":"/a","size":1,"stamp":"Unknown"},"#,
        r#""temporary":{"Mac":{"place":1}},"is_repeated":false}}}"#
    );
    let line = format!("{:016x} {old}", stable_hash(old));
    let Some(record) = read_line(&line) else {
        panic!("it can't be read");
    };
    let Record::Begin { copy, .. } = &record else {
        panic!("it is something else");
    };
    assert_eq!(copy.mark, None);
    let new = serde_json::to_string(&record).unwrap();
    assert_eq!(new, old.replace("false}", r#"false,"mark":null}"#));
    let marks = [
        Mark::Mac { folder: 1, file: 2 },
        Mark::Device {
            path: "/a".into(),
            modified: None,
        },
    ];
    assert_eq!(
        serde_json::to_string(&marks).unwrap(),
        r#"[{"Mac":{"folder":1,"file":2}},{"Device":{"path":"/a","modified":null}}]"#
    );
}

/// Before version 4, a question didn't say which earlier copies were gone.
#[test]
fn a_question_says_which_copies_were_gone() {
    let old = r#"{"Question":{"id":1,"files":{"/a":{"number":1,"size":2,"stamp":{"Mac":[3,4]}}}}}"#;
    let new = |added| old.replace("[3,4]}", &format!("[3,4]}}{added}"));
    let none = new(r#","changed":null"#);
    let one = new(concat!(
        r#","strays":[{"folder":[1,2],"file":[1,3],"size":2,"modified":3}],"#,
        r#""changed":[5,6]"#
    ));
    for (json, count, saved) in [(old, 0, &none), (&none, 0, &none), (&one, 1, &one)] {
        let Some(record) = read_line(&format!("{:016x} {json}", stable_hash(json))) else {
            panic!("it can't be read: {json}");
        };
        let Record::Question { files, .. } = &record else {
            panic!("it is something else");
        };
        assert_eq!(files["/a"].strays.len(), count);
        assert_eq!(&serde_json::to_string(&record).unwrap(), saved);
    }
}

/// A change to a saved type changes this text, and then needs a new version.
#[test]
fn the_format_stays_the_same() {
    let folder = tempfile::tempdir().unwrap();
    let all = String::from_utf8(create(folder.path())).unwrap();
    let mut lines = all.lines();
    assert_eq!(
        lines.next(),
        Some(r#"{"format":"ferry-queue","version":5}"#)
    );
    let expected = concat!(
        r#"{"Transfer":{"id":1,"operation":1,"device":"serial-number","device_name":null,"#,
        r#""storage":{"id":1,"name":"Internal","removable":false,"capacity":1,"free":1,"shares":"AllFiles"},"#,
        r#""route":{"ToDevice":{"original":"/a","into":"/"}},"moves":false,"asks":true,"#,
        r#""decision":null,"asked":0,"state":"Waiting","unfinished":[],"outcome":"#,
        r#"{"copied":0,"skipped":0,"failed":0,"left_out":0,"not_shared":0,"kept":0,"conflicts":0,"#,
        r#""first_conflict":null,"error":null,"failures":[],"kept_originals":[],"#,
        r#""leftovers":[]},"total_files":0,"total_bytes":0,"is_emptied":false,"#,
        r#""is_cleared":false,"is_forgotten":false,"import":null}}"#
    );
    let (_, json) = lines.next().unwrap().split_once(' ').unwrap();
    assert_eq!(json, expected);
    let import = SavedImport {
        chosen: "/a".into(),
        is_remembered: false,
    };
    assert_eq!(
        serde_json::to_string(&import).unwrap(),
        r#"{"chosen":"/a","is_remembered":false}"#
    );
}

#[test]
fn nothing_is_written_that_could_not_be_read_again() {
    let folder = tempfile::tempdir().unwrap();
    let (mut journal, _) = open(folder.path()).unwrap();
    journal.rewrite([transfer(1, "/a")].into_iter()).unwrap();
    let size = fs::metadata(folder.path().join(NAME)).unwrap().len();
    assert!(journal.has_room());
    journal.max_size = 2 * size - 1;
    assert!(!journal.has_room());
    let too_large = Some(Errno::FBIG);
    let two = [transfer(2, "/a"), transfer(3, "/a")];
    assert_eq!(journal.append(&two, true).err(), too_large);
    let all = (1..=3).map(|id| transfer(id, "/a"));
    assert_eq!(journal.rewrite(all).err(), too_large);
    drop(journal);
    let (_, loaded) = open(folder.path()).unwrap();
    assert_eq!((ids(&loaded.records), loaded.damaged), (vec![1], None));
}

#[test]
fn a_file_that_has_grown_is_written_anew() {
    let folder = tempfile::tempdir().unwrap();
    let (mut journal, _) = open(folder.path()).unwrap();
    assert!(journal.wants_rewrite());
    let all = || (1..=100).map(|id| transfer(id, "/a"));
    journal.rewrite(all()).unwrap();
    let first = fs::metadata(folder.path().join(NAME)).unwrap().len();
    let mut added = 0;
    while !journal.wants_rewrite() {
        journal.append(&[transfer(1, "/a")], false).unwrap();
        added += 1;
        assert!(added < 10_000, "it only grows");
    }
    // Not all the time either.
    let size = fs::metadata(folder.path().join(NAME)).unwrap().len();
    assert!(size > 2 * first + REWRITE_AFTER);
    journal.rewrite(all()).unwrap();
    assert!(!journal.wants_rewrite());
    let size = fs::metadata(folder.path().join(NAME)).unwrap().len();
    assert_eq!(size, first);
}

#[test]
fn nothing_is_added_to_a_file_that_was_deleted_or_replaced() {
    for is_replaced in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let (mut journal, _) = open(folder.path()).unwrap();
        journal.rewrite([transfer(1, "/a")].into_iter()).unwrap();
        fs::remove_file(folder.path().join(NAME)).unwrap();
        if is_replaced {
            fs::write(folder.path().join(NAME), "other").unwrap();
        }
        assert!(journal.append(&[transfer(2, "/a")], true).is_err());
        assert!(journal.wants_rewrite());
        let all = [transfer(1, "/a"), transfer(2, "/a")];
        journal.rewrite(all.into_iter()).unwrap();
        drop(journal);
        assert_eq!(ids(&open(folder.path()).unwrap().1.records), [1, 2]);
    }
}
