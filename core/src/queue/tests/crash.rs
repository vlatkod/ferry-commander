// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Crashes at every moment at which something is written or deleted.
//!
//! One run records what is on the Mac, in the queue's file and on the phone at each of
//! these moments. Each of them is then what a new queue finds.

use std::collections::HashMap;

use rustix::fs::XattrFlags;

use super::*;

/// What a crash leaves behind.
struct Remains {
    step: &'static str,
    files: tempfile::TempDir,
    folders: HashMap<Option<u64>, Vec<Item>>,
    contents: HashMap<u64, Vec<u8>>,
}

/// Copies with dates, permissions and extended attributes.
///
/// `cp` could do that too. But a program that is just being started holds all locks of
/// this one for a moment, so other tests would find their unfinished copies in use.
fn copy_folder(from: &Path, to: &Path) {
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
        if name.contains("dev.tether.") {
            let mut value = vec![0; 4096];
            let len = rustix::fs::getxattr(from, name, &mut value).unwrap();
            rustix::fs::setxattr(to, name, &value[..len], XattrFlags::empty()).unwrap();
        }
    }
}

fn restore(world: &World, remains: &Remains) {
    let files = world.files.path();
    for folder in ["mac", "queue"] {
        fs::remove_dir_all(files.join(folder)).unwrap();
    }
    copy_folder(remains.files.path(), files);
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

        let (files, phone) = (world.files.path().to_owned(), world.phones[0].clone());
        let pictures = Arc::clone(&remains);
        world.hooks.on_step = Some(Arc::new(move |step| {
            let mut pictures = pictures.lock().unwrap();
            let copy = tempfile::tempdir().unwrap();
            copy_folder(&files, copy.path());
            let state = phone.state();
            pictures.push(Remains {
                step,
                files: copy,
                folders: state.folders.clone(),
                contents: state.contents.clone(),
            });
        }));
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

    fn check_all(&self) {
        let mut world = self.new_world();
        let all = self.record(&mut world);
        assert!(all.len() > 10, "only {} steps", all.len());
        for remains in all {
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
                assert!(copies.iter().any(is_old), "the old file is gone: {context}");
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
