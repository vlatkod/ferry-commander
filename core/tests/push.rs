// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copies from the Mac to virtual phones, with the whole MTP exchange.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferry_core::{
    DeviceManager, DevicePath, LeftoverKind, MacFolder, OnConflict, Progress, PushError,
    PushReport, PushRequest, PushResult, Session, Stop, StorageId, register_virtual_device,
    unregister_virtual_device,
};
use futures_executor::block_on;
use futures_util::FutureExt;
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};

mod network;

const MIB: u64 = 1024 * 1024;

fn phone(serial: &str, folder: &Path) -> VirtualDeviceConfig {
    VirtualDeviceConfig {
        model: serial.into(),
        serial: serial.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal storage".into(),
            capacity: 1024 * MIB,
            backing_dir: folder.to_path_buf(),
            read_only: false,
        }],
        watch_backing_dirs: false,
        ..Default::default()
    }
}

/// The kinds of devices that receive files in different ways.
fn phones(name: &str, folder: &Path) -> Vec<VirtualDeviceConfig> {
    vec![
        phone(&format!("{name}-android"), folder),
        // Large files go in parts, date or not.
        VirtualDeviceConfig {
            windowed_uploads_keep_dates: true,
            ..phone(&format!("{name}-dates"), folder)
        },
        VirtualDeviceConfig {
            supports_edit_objects: false,
            ..phone(&format!("{name}-old"), folder)
        },
        VirtualDeviceConfig {
            android: false,
            ..phone(&format!("{name}-camera"), folder)
        },
        // This one is connected over Wi-Fi.
        phone(&format!("{name}{WIFI}"), folder),
    ]
}

/// How the serial numbers of phones end that aren't connected with a cable.
const WIFI: &str = "-wifi";

/// Connects a virtual phone, opens it and passes its session to `test`.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn with_phone(config: &VirtualDeviceConfig, test: impl AsyncFnOnce(Arc<Session>, StorageId)) {
    if config.serial.ends_with(WIFI) {
        return network::with_wifi_phone(&config.storages[0].backing_dir, test);
    }
    let info = register_virtual_device(config);
    block_on(async {
        let manager = DeviceManager::for_virtual_phones();
        let found = manager.discover().await.unwrap();
        let phone = found
            .into_iter()
            .find(|device| device.name.as_deref() == Some(config.model.as_str()))
            .unwrap();
        let session = manager.open(&phone.id).await.unwrap();
        let storage = session.storages().await.unwrap()[0].id;
        test(session, storage).await;
        manager.close(&phone.id).await;
    });
    unregister_virtual_device(info.location_id);
}

async fn push(
    session: &Arc<Session>,
    storage: StorageId,
    path: &Path,
    on_conflict: OnConflict,
    stop_after: Option<u64>,
) -> Result<PushReport, PushError> {
    let stop = Stop::new();
    let mut progress = |progress: Progress| {
        if stop_after.is_some_and(|bytes| progress.bytes >= bytes) {
            stop.stop();
        }
    };
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(PushError::OriginalMissing);
    };
    let Ok(from) = MacFolder::open(folder) else {
        return Err(PushError::OriginalMissing);
    };
    let request = PushRequest {
        from: &from,
        name: name.to_str().unwrap_or_default(),
        storage,
        into: &DevicePath::new("/")?,
        on_conflict,
    };
    session.push(request, &stop, &mut progress).await
}

/// Long ago, so that it can't be mistaken for the time of the copy.
fn date() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_600_000_000)
}

fn write(path: &Path, contents: &[u8]) {
    let written = File::create(path).and_then(|mut file| {
        file.write_all(contents)?;
        file.set_modified(date())
    });
    assert!(written.is_ok(), "{written:?}");
}

/// Large enough for more than one part.
fn video() -> Vec<u8> {
    (0..10_000_000_u32).flat_map(u32::to_le_bytes).collect()
}

#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

#[test]
fn copies_folders_with_structure_contents_and_dates() {
    let mac = tempfile::tempdir().unwrap();
    let trip = mac.path().join("Trip");
    fs::create_dir_all(trip.join("写真 😀/empty")).unwrap();
    let video = video();
    write(&trip.join("video.mp4"), &video);
    write(&trip.join("写真 😀/é.jpg"), b"photo");
    write(&trip.join("写真 😀/nothing"), b"");

    let folder = tempfile::tempdir().unwrap();
    for config in phones("freight-push-folder", folder.path()) {
        with_phone(&config, async |session, storage| {
            let report = push(&session, storage, &trip, OnConflict::Skip, None).await;
            let report = report.unwrap();
            assert!(report.is_complete(), "{}: {report:?}", config.serial);
            assert_eq!(report.files().len(), 3);
            for file in report.files() {
                let PushResult::Complete(copy) = &file.result else {
                    panic!("{file:?}");
                };
                assert!(copy.date_kept(), "{}: {file:?}", config.serial);
                assert_eq!(file.leftovers, []);
            }

            // Everything is there, so nothing is sent.
            let report = push(&session, storage, &trip, OnConflict::Skip, None).await;
            for file in report.unwrap().files() {
                assert!(matches!(file.result, PushResult::Skipped));
            }
        });
        let copy = folder.path().join("Trip");
        assert!(fs::read(copy.join("video.mp4")).unwrap() == video);
        assert_eq!(names(&copy), ["video.mp4", "写真 😀"]);
        assert_eq!(names(&copy.join("写真 😀")).len(), 3);
        assert_eq!(fs::read(copy.join("写真 😀/é.jpg")).unwrap(), b"photo");
        assert_eq!(fs::read(copy.join("写真 😀/nothing")).unwrap(), b"");
        assert!(copy.join("写真 😀/empty").is_dir());
        assert_eq!(names(folder.path()), ["Trip"]);
        fs::remove_dir_all(copy).unwrap();
    }
}

#[test]
fn a_stopped_or_dropped_copy_leaves_only_the_old_file() {
    let mac = tempfile::tempdir().unwrap();
    let path = mac.path().join("video.mp4");
    let video = video();
    write(&path, &video);
    let folder = tempfile::tempdir().unwrap();
    let old = folder.path().join("video.mp4");
    for config in phones("freight-push-stop", folder.path()) {
        // Without a date the file goes in parts, wherever that is possible.
        for is_dated in [true, false] {
            fs::write(&old, "old").unwrap();
            if !is_dated {
                let file = File::options().write(true).open(&path).unwrap();
                file.set_modified(UNIX_EPOCH - Duration::from_secs(1 << 40))
                    .unwrap();
            }
            with_phone(&config, async |session, storage| {
                let on_conflict = OnConflict::Replace;
                let stopped = push(&session, storage, &path, on_conflict, Some(1)).await;
                let stopped = stopped.unwrap();
                let file = &stopped.files()[0];
                let result = &file.result;
                assert!(
                    matches!(result, PushResult::NotCopied(PushError::Stopped)),
                    "{}: {result:?}",
                    config.serial
                );
                assert!(file.leftovers.is_empty(), "{}: {file:?}", config.serial);
                assert_eq!(fs::read(&old).unwrap(), b"old");
                assert_eq!(names(folder.path()), ["video.mp4"], "{}", config.serial);

                let _ = push(&session, storage, &path, on_conflict, None).now_or_never();
                assert!(session.storages().await.is_ok());

                let report = push(&session, storage, &path, on_conflict, None).await;
                let report = report.unwrap();
                assert!(report.is_complete(), "{}", config.serial);
                assert!(fs::read(&old).unwrap() == video);
                // A camera keeps what had arrived when the copy was dropped.
                let left = report.earlier_leftovers();
                assert_eq!(left.len(), usize::from(!config.android));
                for left in left {
                    assert_eq!(left.kind, LeftoverKind::Incomplete);
                    let path = left.path.to_string();
                    fs::remove_file(folder.path().join(&path[1..])).unwrap();
                }
                assert_eq!(names(folder.path()), ["video.mp4"], "{}", config.serial);
            });
            write(&path, &video);
        }
    }
}

#[test]
fn a_phone_without_enough_space_gets_nothing() {
    let (folder, mac) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let path = mac.path().join("video.mp4");
    File::create(&path).unwrap().set_len(1025 * MIB).unwrap();
    with_phone(
        &phone("freight-push-full", folder.path()),
        async |session, storage| {
            let result = push(&session, storage, &path, OnConflict::Skip, None).await;
            assert!(matches!(result, Err(PushError::NotEnoughSpace { .. })));
            assert_eq!(names(folder.path()), [""; 0]);
        },
    );
}

#[test]
fn a_pipe_that_takes_the_place_of_a_file_is_not_opened() {
    // Not a unit test: a child process holds on to the locks of tests that run at
    // the same moment.
    let (folder, mac) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let trip = mac.path().join("trip");
    fs::create_dir(&trip).unwrap();
    write(&trip.join("a.jpg"), b"a");
    write(&trip.join("z.jpg"), b"z");
    with_phone(
        &phone("freight-push-pipe", folder.path()),
        async |session, storage| {
            let pipe = trip.join("z.jpg");
            let mut progress = |_: Progress| {
                if fs::metadata(&pipe).unwrap().is_file() {
                    fs::remove_file(&pipe).unwrap();
                    let made = Command::new("mkfifo").arg(&pipe).status();
                    assert!(made.unwrap().success());
                }
            };
            let request = PushRequest {
                from: &MacFolder::open(mac.path()).unwrap(),
                name: "trip",
                storage,
                into: &DevicePath::new("/").unwrap(),
                on_conflict: OnConflict::Skip,
            };
            let report = session.push(request, &Stop::new(), &mut progress).await;
            let report = report.unwrap();
            assert!(matches!(report.files()[0].result, PushResult::Complete(_)));
            assert!(matches!(
                report.files()[1].result,
                PushResult::NotCopied(PushError::OriginalMissing)
            ));
            assert_eq!(names(&folder.path().join("trip")), ["a.jpg"]);
        },
    );
}
