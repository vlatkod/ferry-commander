// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Previews from virtual phones, with the whole MTP exchange. A virtual phone never has
//! thumbnails, so these start with the start of the file.

use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use futures_executor::block_on;
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig, virtual_device_wedged};
use tether_core::{
    DeviceId, DeviceManager, DevicePath, EntryKind, Error, MacFolder, OnConflict, Preview,
    PreviewError, PreviewLack, PreviewRequest, PreviewSnapshot, PreviewSource, PreviewState,
    Previews, Progress, PullRequest, Session, Stop, StorageId, Wanted, register_virtual_device,
    unregister_virtual_device,
};

struct Phone {
    manager: DeviceManager,
    id: DeviceId,
    session: Arc<Session>,
    storage: StorageId,
    previews: Previews,
}

fn config(serial: &str, folder: &Path) -> VirtualDeviceConfig {
    VirtualDeviceConfig {
        model: serial.into(),
        serial: serial.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal storage".into(),
            capacity: 1 << 36,
            backing_dir: folder.to_path_buf(),
            read_only: true,
        }],
        watch_backing_dirs: false,
        ..Default::default()
    }
}

/// Runs a test with a virtual phone, on its own thread, so that a phone that doesn't answer
/// any more fails the test instead of stopping it for ever.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn with_phone(config: VirtualDeviceConfig, test: impl FnOnce(&Phone) + Send + 'static) {
    let (done, is_done) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let info = register_virtual_device(&config);
        let manager = DeviceManager::for_virtual_phones();
        let found = block_on(manager.discover()).unwrap();
        let named = |name: &Option<String>| name.as_deref() == Some(&*config.model);
        let id = found
            .into_iter()
            .find(|found| named(&found.name))
            .unwrap()
            .id;
        let session = block_on(manager.open(&id)).unwrap();
        let storage = block_on(session.storages()).unwrap()[0].id;
        let cache = tempfile::tempdir().unwrap();
        let phone = Phone {
            manager,
            id,
            session,
            storage,
            previews: Previews::new(cache.path()),
        };
        test(&phone);
        assert_eq!(virtual_device_wedged(&config.serial), Some(false));
        phone.previews.stop();
        block_on(phone.previews.stopped());
        unregister_virtual_device(info.location_id);
        done.send(()).unwrap();
    });
    let result = is_done.recv_timeout(Duration::from_mins(1));
    if let Err(mpsc::RecvTimeoutError::Timeout) = result {
        panic!("the phone doesn't answer any more");
    }
    thread.join().unwrap();
}

impl Phone {
    /// What a listing says about the files.
    #[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
    fn sources(&self) -> Vec<PreviewSource> {
        block_on(async {
            let top = DevicePath::new("/").unwrap();
            let mut listing = self.session.list(self.storage, &top).await.unwrap();
            let mut sources = Vec::new();
            while let Some(page) = listing.next_page().await.unwrap() {
                sources.extend(page.into_iter().filter_map(|entry| {
                    let EntryKind::File { size } = entry.kind else {
                        return None;
                    };
                    Some(PreviewSource {
                        storage: self.storage,
                        path: top.child(&entry.name).unwrap(),
                        size,
                        modified: entry.modified,
                    })
                }));
            }
            sources.sort_by_key(|source| source.path.to_string());
            sources
        })
    }

    fn ask(&self, source: &PreviewSource, wanted: Wanted) -> PreviewRequest {
        self.previews.request(&self.session, source.clone(), wanted)
    }

    fn get(&self, source: &PreviewSource, wanted: Wanted) -> PreviewSnapshot {
        last(&self.ask(source, wanted))
    }
}

fn last(request: &PreviewRequest) -> PreviewSnapshot {
    block_on(async {
        let mut snapshot = request.snapshot();
        while let Some(next) = request.next(snapshot.revision).await {
            snapshot = next;
        }
        snapshot
    })
}

fn bytes(seed: u32, len: usize) -> Vec<u8> {
    // Its length makes sure that no two parts of a file are equal.
    let block: Vec<_> = (0..25_013)
        .flat_map(|n| (n * 7 + seed).to_le_bytes())
        .collect();
    let mut bytes = block.repeat(len / block.len() + 1);
    bytes.truncate(len);
    bytes
}

#[track_caller]
#[expect(clippy::unwrap_used, reason = "a missing file should fail the test")]
fn assert_file(snapshot: &PreviewSnapshot, expected: &[u8]) {
    let Some(Preview::File(file)) = &snapshot.preview else {
        panic!("{snapshot:?}");
    };
    assert!(fs::read(file.path()).unwrap() == expected);
}

#[test]
fn starts_and_whole_files_arrive_as_they_are() {
    let folder = tempfile::tempdir().unwrap();
    let photo = bytes(1, 5_000_000);
    fs::write(folder.path().join("a.jpg"), &photo).unwrap();
    fs::write(folder.path().join("b.txt"), "small").unwrap();
    File::create(folder.path().join("c.mp4"))
        .unwrap()
        .set_len(5_000_000_000)
        .unwrap();
    with_phone(config("previews", folder.path()), move |phone| {
        let [a, b, c] = &phone.sources()[..] else {
            panic!("expected three files");
        };
        let snapshot = phone.get(a, Wanted::Thumbnail);
        let Some(Preview::Start { bytes, is_whole }) = &snapshot.preview else {
            panic!("{snapshot:?}");
        };
        assert!(!is_whole && photo.starts_with(bytes) && bytes.len() == 256 * 1024);
        assert_file(&phone.get(a, Wanted::Best), &photo);
        assert_file(&phone.get(b, Wanted::Best), b"small");

        // Whatever its size, a video can be asked about.
        let nothing = PreviewState::Unavailable(PreviewLack::Nothing);
        assert_eq!(phone.get(c, Wanted::Thumbnail).state, nothing);
        for wanted in [Wanted::Best, Wanted::File] {
            let state = phone.get(c, wanted).state;
            let is_too_large = matches!(
                state,
                PreviewState::Unavailable(PreviewLack::TooLarge { .. })
            );
            assert!(is_too_large, "{state:?}");
        }
    });
}

#[test]
fn a_phone_that_only_reads_whole_files_is_not_kept_busy() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("a.jpg"), bytes(1, 1_000_000)).unwrap();
    let config = VirtualDeviceConfig {
        supports_partial_object: false,
        supports_partial_object_64: false,
        ..config("previews-whole", folder.path())
    };
    with_phone(config, |phone| {
        let source = &phone.sources()[0];
        let lack = PreviewState::Unavailable(PreviewLack::WholeFilesOnly);
        assert_eq!(phone.get(source, Wanted::Thumbnail).state, lack);
        assert_eq!(phone.get(source, Wanted::Best).state, lack);
    });
}

#[test]
fn a_copy_and_previews_do_not_damage_each_other() {
    let folder = tempfile::tempdir().unwrap();
    // Several files, because the virtual phone sends most of a large one in a single part.
    for number in 0..12 {
        let name = format!("{number:02}.jpg");
        fs::write(folder.path().join(name), bytes(number, 9_000_000)).unwrap();
    }
    with_phone(config("previews-copy", folder.path()), |phone| {
        let sources = phone.sources();
        let mac = tempfile::tempdir().unwrap();
        let session = Arc::clone(&phone.session);
        let (storage, into) = (phone.storage, mac.path().to_owned());
        let copy = std::thread::spawn(move || {
            let request = PullRequest {
                storage,
                path: &DevicePath::new("/").unwrap(),
                into: &MacFolder::open(&into).unwrap(),
                on_conflict: OnConflict::Skip,
            };
            let mut names = Vec::new();
            let mut progress = |progress: Progress| names.push(progress.bytes);
            let report = block_on(session.pull(request, &Stop::new(), &mut progress)).unwrap();
            assert!(report.is_complete());
            // Nothing went back.
            assert!(names.is_sorted());
        });
        // The user walks through the photos until the copy is over: most previews are given
        // up, some of them in the middle.
        let mut round = 0;
        while !copy.is_finished() {
            let source = &sources[round % sources.len()];
            let request = phone.ask(source, Wanted::Best);
            if round % 5 == 0 {
                assert!(block_on(request.next(request.snapshot().revision)).is_some());
            }
            if round % 20 == 0 {
                last(&request);
            }
            round += 1;
        }
        copy.join().unwrap();
        for number in 0..12 {
            let copied = fs::read(mac.path().join(format!("{number:02}.jpg"))).unwrap();
            assert!(copied == bytes(number, 9_000_000), "{number}");
        }
        let snapshot = phone.get(&sources[3], Wanted::Best);
        assert_file(&snapshot, &bytes(3, 9_000_000));
    });
}

#[test]
fn a_phone_can_be_ejected_in_the_middle_and_opened_again() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("a.mp4"), bytes(1, 20_000_000)).unwrap();
    with_phone(config("previews-eject", folder.path()), |phone| {
        let source = &phone.sources()[0];
        for _ in 0..5 {
            let session = block_on(phone.manager.open(&phone.id)).unwrap();
            block_on(session.storages()).unwrap();
            let request = phone
                .previews
                .request(&session, source.clone(), Wanted::File);
            // It has begun, and may be anywhere by now.
            std::thread::sleep(Duration::from_millis(155));
            block_on(phone.manager.close(&phone.id));
            match last(&request).state {
                PreviewState::Ready => phone.previews.clear().unwrap(),
                PreviewState::Failed(PreviewError::Device(Error::Disconnected)) => {}
                state => panic!("{state:?}"),
            }
        }
        let session = block_on(phone.manager.open(&phone.id)).unwrap();
        block_on(session.storages()).unwrap();
        let request = phone
            .previews
            .request(&session, source.clone(), Wanted::File);
        assert_file(&last(&request), &bytes(1, 20_000_000));
    });
}

#[test]
fn a_video_can_be_read_anywhere_while_files_are_copied() {
    let folder = tempfile::tempdir().unwrap();
    let video = bytes(7, 60_000_000);
    fs::write(folder.path().join("a.mp4"), &video).unwrap();
    fs::write(folder.path().join("b.mp4"), bytes(8, 90_000_000)).unwrap();
    with_phone(config("previews-stream", folder.path()), move |phone| {
        let sources = phone.sources();
        let mac = tempfile::tempdir().unwrap();
        let session = Arc::clone(&phone.session);
        let (storage, into) = (phone.storage, mac.path().to_owned());
        let copy = std::thread::spawn(move || {
            let request = PullRequest {
                storage,
                path: &DevicePath::new("/b.mp4").unwrap(),
                into: &MacFolder::open(&into).unwrap(),
                on_conflict: OnConflict::Skip,
            };
            block_on(session.pull(request, &Stop::new(), &mut |_| ())).unwrap()
        });
        let mut position = 0;
        let mut round = 0;
        // Players come and go, so the copy changes its pace again and again.
        while round < 4 || !copy.is_finished() {
            let stream = phone.previews.stream(&phone.session, sources[0].clone());
            for _ in 0..5 {
                let found = block_on(stream.read(position as u64, 700_000)).unwrap();
                assert!(!found.is_empty() && video[position..].starts_with(&found));
                position = (position + 23_456_789) % video.len();
            }
            round += 1;
        }
        assert!(copy.join().unwrap().is_complete());
        assert!(fs::read(mac.path().join("b.mp4")).unwrap() == bytes(8, 90_000_000));
    });
}
