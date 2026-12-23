// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whole runs, from the first question to the saved report.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::time::SystemTime;

use super::*;
use crate::catalogue::{Q, TESTS};
use crate::kit::{Finished, Plan, run};
use crate::report::VIRTUAL;
use crate::store::{BIG, FOLDER, Store};
use crate::verdict::Outcome;

/// Everything in a folder, with its size and date.
type Contents = BTreeMap<PathBuf, (u64, SystemTime)>;

fn contents(folder: &Path) -> Contents {
    let mut found = Contents::new();
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let entry = entry.unwrap();
            let metadata = entry.metadata().unwrap();
            if metadata.is_dir() {
                waiting.push(entry.path());
                found.insert(entry.path(), (0, SystemTime::UNIX_EPOCH));
            } else {
                let state = (metadata.len(), metadata.modified().unwrap());
                found.insert(entry.path(), state);
            }
        }
    }
    found
}

/// Names that must not be in a report.
const PRIVATE: [&str; 6] = [
    "Aunt Mary",
    "wedding",
    "beach.jpg",
    "clip",
    "taxes",
    "erika",
];

/// A phone with files of a person, and the Mac's folder of the kit.
struct Setup {
    world: VirtualWorld,
    home: TempDir,
    before: [Contents; 2],
}

impl Setup {
    fn new() -> Self {
        let mut world = VirtualWorld::new().unwrap();
        let phone = world.internal.path().to_path_buf();
        for folder in ["DCIM/Camera", "Download/Aunt Mary", "Pictures"] {
            fs::create_dir_all(phone.join(folder)).unwrap();
        }
        for file in [
            "DCIM/Camera/beach.jpg",
            "DCIM/Camera/clip.mp4",
            "Download/Aunt Mary/wedding.zip",
            "taxes 2025.pdf",
        ] {
            fs::write(phone.join(file), "private").unwrap();
        }
        let card = world.config.storages[1].backing_dir.clone();
        fs::write(card.join("wedding.mp4"), "private").unwrap();
        world.plug_in();
        let before = [contents(&phone), contents(&card)];
        Self {
            world,
            home: tempfile::tempdir().unwrap(),
            before,
        }
    }

    fn run(&mut self, only: &[u8]) -> Finished {
        self.world.interrupt.clear();
        let which = self.world.which();
        let interrupt = self.world.interrupt.clone();
        let plan = Plan::virtual_phone();
        let home = self.home.path().to_path_buf();
        run(&mut self.world, plan, &which, only, &home, interrupt).unwrap()
    }

    fn storages(&self) -> [PathBuf; 2] {
        [0, 1].map(|index| self.world.config.storages[index].backing_dir.clone())
    }

    /// Whether the phone is exactly as before.
    fn is_untouched(&self) -> bool {
        self.storages().map(|folder| contents(&folder)) == self.before
    }

    /// The kit's folder on the internal storage, if there is one.
    fn folder(&self) -> Option<PathBuf> {
        let entries = fs::read_dir(self.world.internal.path()).unwrap();
        entries.map(|entry| entry.unwrap().path()).find(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with(FOLDER)
        })
    }

    fn unfinished(&self) -> usize {
        let store = Store::open(self.home.path()).unwrap();
        store.unfinished().unwrap().len()
    }

    /// Nothing is left on the phone or the Mac except for reports.
    fn assert_clean(&self, when: &str) {
        assert!(self.is_untouched(), "{when}");
        assert_eq!(self.unfinished(), 0, "{when}");
        for entry in fs::read_dir(self.home.path()).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(!name.starts_with("copies"), "{when}: {name}");
        }
    }
}

fn assert_outcomes(finished: &Finished, expected: &[(Q, Outcome)]) {
    for (question, outcome) in expected {
        let actual = finished.report.outcome(*question);
        assert_eq!(actual, *outcome, "{question:?}\n{}", finished.report.text());
    }
}

#[test]
fn everything_runs_and_leaves_no_trace() {
    let mut setup = Setup::new();
    let finished = setup.run(&[]);
    assert_outcomes(
        &finished,
        &[
            (Q::Lists, Outcome::Passed),
            (Q::Copies, Outcome::Passed),
            // Not sandboxed, too small, and nothing a virtual phone has.
            (Q::SandboxLists, Outcome::NotTested),
            (Q::HeldRecognised, Outcome::NotDecided),
            (Q::StepsWork, Outcome::NotDecided),
            (Q::FixConnection, Outcome::NotTested),
            (Q::BigToPhone, Outcome::NotDecided),
            (Q::BigToMac, Outcome::NotDecided),
            (Q::ThumbJpeg, Outcome::NotSupported),
            (Q::ThumbMp4, Outcome::NotSupported),
            (Q::PreviewTime, Outcome::NotSupported),
            (Q::Continues, Outcome::Passed),
            (Q::ContinuedIntact, Outcome::Passed),
            (Q::RestartsCleanly, Outcome::Passed),
            (Q::BrowseTime, Outcome::Passed),
            (Q::ChangeInternal, Outcome::Passed),
            (Q::SeenInternal, Outcome::Passed),
            (Q::ChangeCard, Outcome::Passed),
            (Q::SeenCard, Outcome::Passed),
            (Q::LockApart, Outcome::Passed),
            (Q::PlayStart, Outcome::Passed),
            (Q::PlayForReal, Outcome::NotTested),
            (Q::SecondStops, Outcome::Passed),
            (Q::FirstUndisturbed, Outcome::Passed),
            (Q::SecondNamesFirst, Outcome::Passed),
        ],
    );
    assert!(finished.is_clean && !finished.report.ended_early);
    setup.assert_clean("after a whole run");
}

#[test]
fn the_report_is_marked_and_has_nothing_private() {
    let mut setup = Setup::new();
    // Phones can put anything into the texts that they send.
    let serial = setup.world.config.serial.clone();
    setup.world.config.manufacturer = format!("Maker {serial}");
    setup.world.script.replies = vec![
        (Ask::Android, Reply::Text("erika's phone".into())),
        (Ask::Cable, Reply::Text("erika's cable".into())),
    ];
    setup.world.unplug();
    setup.world.plug_in();
    let finished = setup.run(&[]);
    let saved = fs::read_to_string(&finished.path).unwrap();
    assert_eq!(saved, finished.report.text());
    assert!(saved.contains(&setup.world.config.model));
    let lower = saved.to_lowercase();
    let folder = setup.home.path().to_str().unwrap();
    for private in PRIVATE.iter().copied().chain([serial.as_str(), folder]) {
        assert!(!lower.contains(&private.to_lowercase()), "{private}");
    }
    let name = finished.path.file_name().unwrap().to_str().unwrap();
    assert!(name.contains("VIRTUAL-PHONE"));
    assert!(saved.lines().next().unwrap().contains(VIRTUAL));
    assert!(saved.lines().last().unwrap().contains(VIRTUAL));
    let results = saved
        .lines()
        .filter(|line| line.contains(" (virtual phone) |"));
    let questions = TESTS.iter().map(|test| test.questions.len()).sum::<usize>();
    assert_eq!(results.count(), questions);
}

#[test]
fn wrong_bytes_are_never_a_success() {
    let mut setup = Setup::new();
    // Same size and date, so that only comparing the bytes can notice it.
    setup.world.script.on_plug_in = Some(Box::new(|phone| {
        for entry in fs::read_dir(phone).unwrap() {
            let path = entry.unwrap().path().join(BIG);
            if let Ok(file) = fs::File::options().read(true).write(true).open(path) {
                let date = file.metadata().unwrap().modified().unwrap();
                let end = file.metadata().unwrap().len() - 1;
                let mut byte = [0];
                file.read_exact_at(&mut byte, end).unwrap();
                file.write_all_at(&[byte[0].wrapping_add(1)], end).unwrap();
                file.set_modified(date).unwrap();
            }
        }
    }));
    let finished = setup.run(&[4, 11]);
    assert_outcomes(
        &finished,
        &[
            (Q::Continues, Outcome::Passed),
            (Q::ContinuedIntact, Outcome::Failed),
            (Q::Lists, Outcome::NotTested),
        ],
    );
    setup.assert_clean("after wrong bytes");
}

#[test]
fn a_second_app_that_gets_in_is_a_failure() {
    let mut setup = Setup::new();
    setup.world.script.rival = Some("1y2n3n".into());
    let finished = setup.run(&[11]);
    assert_outcomes(
        &finished,
        &[
            (Q::SecondStops, Outcome::Failed),
            (Q::FirstUndisturbed, Outcome::Passed),
        ],
    );
    setup.world.script.rival = Some("Segmentation fault".into());
    let finished = setup.run(&[11]);
    assert_outcomes(
        &finished,
        &[
            (Q::SecondStops, Outcome::NotDecided),
            (Q::FirstUndisturbed, Outcome::NotDecided),
        ],
    );
}

#[test]
fn what_a_phone_cannot_do_is_not_a_failure() {
    let mut setup = Setup::new();
    setup.world.config.supports_partial_object = false;
    setup.world.config.supports_partial_object_64 = false;
    setup.world.unplug();
    setup.world.plug_in();
    let finished = setup.run(&[4, 10]);
    assert_outcomes(
        &finished,
        &[
            (Q::PlayStart, Outcome::NotSupported),
            (Q::PlayDuringCopy, Outcome::NotSupported),
        ],
    );
    assert_ne!(finished.report.outcome(Q::Continues), Outcome::Failed);
    setup.assert_clean("without partial reads");

    // Without renaming, the core refuses to send anything.
    setup.world.config.supports_rename = false;
    setup.world.unplug();
    setup.world.plug_in();
    let finished = setup.run(&[0, 3, 8]);
    assert_outcomes(
        &finished,
        &[
            (Q::Lists, Outcome::Passed),
            (Q::Copies, Outcome::NotSupported),
            (Q::BigToPhone, Outcome::NotSupported),
            (Q::BigToMac, Outcome::NotDecided),
            (Q::ChangeInternal, Outcome::NotSupported),
        ],
    );
    setup.assert_clean("without renaming");
}

#[test]
fn a_full_phone_gets_no_large_file() {
    let mut setup = Setup::new();
    setup.world.config.storages[0].capacity = 15_000_000;
    setup.world.unplug();
    setup.world.plug_in();
    let finished = setup.run(&[0, 3]);
    let copies = (Q::Copies, Outcome::Passed);
    assert_outcomes(&finished, &[copies, (Q::BigToPhone, Outcome::NotTested)]);
    assert!(finished.report.text().contains("too little free space"));
    setup.assert_clean("on a full phone");
}

#[test]
fn without_permission_nothing_is_written() {
    let mut setup = Setup::new();
    setup.world.script.replies = vec![(Ask::MayWrite, Reply::No)];
    let finished = setup.run(&[]);
    assert_outcomes(
        &finished,
        &[
            (Q::Lists, Outcome::Passed),
            (Q::Copies, Outcome::NotTested),
            (Q::BigToPhone, Outcome::NotTested),
            (Q::SecondStops, Outcome::NotTested),
        ],
    );
    let folder = |text: &&String| text.contains(FOLDER);
    // It asked once, and not again for every test.
    assert_eq!(setup.world.said.iter().filter(folder).count(), 1);
    setup.assert_clean("without permission");
}

#[test]
fn every_step_can_be_skipped() {
    let mut setup = Setup::new();
    for action in [
        Action::Unplug,
        Action::PlugIn,
        Action::Lock,
        Action::OpenPhotos,
        Action::OpenImageCapture,
    ] {
        setup.world.script.refuses = vec![action];
        setup.world.script.on_plug_in = None;
        // Something has to be on the phone when it is left unplugged.
        let is_left_out = action == Action::PlugIn;
        let finished = setup.run(if is_left_out { &[4] } else { &[2, 4, 5, 9] });
        assert!(!finished.report.ended_early);
        // What is still unplugged can't be cleaned up now.
        if is_left_out {
            assert!(!finished.is_clean);
            assert_eq!(setup.unfinished(), 1);
            setup.world.script.refuses.clear();
            setup.world.plug_in();
            setup.run(&[0]);
        } else {
            assert!(finished.is_clean, "{action:?}");
        }
        setup.assert_clean(&format!("after skipping {action:?}"));
    }
}

#[test]
fn ctrl_c_at_any_moment_leaves_nothing_behind() {
    let moments: [(&str, &[u8]); 14] = [
        ("May the tool count", &[0]),
        ("The next tests write", &[0]),
        ("Sending a large file", &[3]),
        ("Copying it back", &[3]),
        ("Plug the phone in again", &[2]),
        ("NOW unplug", &[4]),
        ("NOW unplug", &[5]),
        ("NOW lock", &[9]),
        ("look on the internal storage", &[8]),
        ("The phone has an SD card or another", &[8]),
        ("Reading the large file several", &[6]),
        ("The same during a copy", &[10]),
        ("Trying this tool", &[11]),
        // Also while cleaning up, which is then left for the next time.
        ("Removing the test files", &[0, 8]),
    ];
    for (moment, only) in moments {
        let mut setup = Setup::new();
        setup.world.script.interrupts_at = Some(moment);
        let finished = setup.run(only);
        assert!(
            setup.world.script.interrupts_at.is_none(),
            "never at {moment}"
        );
        assert!(finished.report.ended_early, "{moment}");
        assert!(finished.report.text().contains("ended early"));
        if !finished.is_clean {
            setup.world.plug_in();
            setup.run(&[0]);
        }
        setup.assert_clean(moment);
    }
}

#[test]
fn leftovers_are_removed_later_but_never_a_persons_files() {
    let mut setup = Setup::new();
    setup.world.script.interrupts_at = Some("Copying it back");
    setup.world.script.replies = vec![(Ask::Remove, Reply::No)];
    let finished = setup.run(&[3, 8]);
    assert!(!finished.is_clean);
    assert_eq!(setup.unfinished(), 1);
    let folder = setup.folder().unwrap();
    assert!(folder.join(BIG).exists());
    let name = folder.file_name().unwrap().to_str().unwrap().to_owned();
    let is_named = |text: &String| text.contains(&name) && text.contains("still on the phone");
    assert!(setup.world.said.iter().any(is_named));

    // The person has put something there, and has a folder with a similar name.
    fs::write(folder.join("holiday.jpg"), "mine").unwrap();
    let similar = setup
        .world
        .internal
        .path()
        .join(format!("{FOLDER}0123456789abcdef"));
    fs::create_dir(&similar).unwrap();
    fs::write(similar.join(BIG), "mine").unwrap();
    setup.world.unplug();
    setup.world.plug_in();
    setup.world.script.replies.clear();
    let finished = setup.run(&[0]);
    assert_outcomes(&finished, &[(Q::Copies, Outcome::Passed)]);
    let left: Vec<_> = contents(&folder).into_keys().collect();
    assert_eq!(left, [folder.join("holiday.jpg")]);
    assert_eq!(fs::read(similar.join(BIG)).unwrap(), b"mine");
    // It is still in the list, so it is offered again.
    assert_eq!(setup.unfinished(), 1);

    fs::remove_file(folder.join("holiday.jpg")).unwrap();
    setup.world.unplug();
    setup.world.plug_in();
    setup.run(&[0]);
    assert!(!folder.exists());
    assert!(similar.join(BIG).exists());
    assert_eq!(setup.unfinished(), 0);
}
