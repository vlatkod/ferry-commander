// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copies from virtual phones to the Mac, with the whole MTP exchange.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ferry_core::{
    DeviceManager, DevicePath, FileResult, MacFolder, OnConflict, Progress, PullError, PullReport,
    PullRequest, Session, Stop, StorageId, register_virtual_device, unregister_virtual_device,
};
use futures_executor::block_on;
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};

mod network;

const GIB: u64 = 1024 * 1024 * 1024;

fn phone(serial: &str, folder: &Path) -> VirtualDeviceConfig {
    VirtualDeviceConfig {
        model: serial.into(),
        serial: serial.into(),
        storages: vec![VirtualStorageConfig {
            description: "Internal storage".into(),
            capacity: 64 * GIB,
            backing_dir: folder.to_path_buf(),
            read_only: true,
        }],
        watch_backing_dirs: false,
        dates_include_offset: true,
        ..Default::default()
    }
}

/// The same phone with a cable and over Wi-Fi.
fn both(config: VirtualDeviceConfig) -> [(VirtualDeviceConfig, bool); 2] {
    [(config.clone(), false), (config, true)]
}

/// Connects a phone in one of these two ways.
fn with(
    (config, over_wifi): &(VirtualDeviceConfig, bool),
    test: impl AsyncFnOnce(Arc<Session>, StorageId),
) {
    if *over_wifi {
        network::with_wifi_phone(&config.storages[0].backing_dir, test);
    } else {
        with_phone(config, test);
    }
}

/// Connects a virtual phone, opens it and passes its session to `test`.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn with_phone(config: &VirtualDeviceConfig, test: impl AsyncFnOnce(Arc<Session>, StorageId)) {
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

async fn pull(
    session: &Arc<Session>,
    storage: StorageId,
    path: &str,
    into: &Path,
    stop_after: Option<u64>,
) -> Result<PullReport, PullError> {
    let stop = Stop::new();
    let mut progress = |progress: Progress| {
        if stop_after.is_some_and(|bytes| progress.bytes >= bytes) {
            stop.stop();
        }
    };
    let request = PullRequest {
        storage,
        path: &DevicePath::new(path)?,
        into: &MacFolder::open(into)?,
        on_conflict: OnConflict::Skip,
    };
    session.pull(request, &stop, &mut progress).await
}

fn write(path: &Path, contents: &[u8], modified: SystemTime) {
    let written = File::create(path).and_then(|mut file| {
        file.write_all(contents)?;
        file.set_modified(modified)
    });
    assert!(written.is_ok(), "{written:?}");
}

fn date() -> SystemTime {
    // 2026-12-19 08:20:05 UTC.
    UNIX_EPOCH + Duration::from_secs(1_797_668_405)
}

/// Names that are neither those of finished copies nor of folders.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn hidden(folder: &Path) -> usize {
    let entries = fs::read_dir(folder).unwrap();
    entries
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            // Also the attributes, which some disks keep in "._.ferry-…".
            name.to_string_lossy().contains(".ferry-")
        })
        .count()
}

#[test]
fn copies_folders_with_structure_contents_and_dates() {
    let folder = tempfile::tempdir().unwrap();
    let camera = folder.path().join("DCIM/Camera");
    fs::create_dir_all(camera.join("写真 😀/empty")).unwrap();
    // More than the first two parts that are read at once.
    let video: Vec<u8> = (0..5_000_000_u32).flat_map(u32::to_le_bytes).collect();
    write(&camera.join("video.mp4"), &video, date());
    write(&camera.join("写真 😀/a:b.jpg"), b"photo", date());
    write(&camera.join("写真 😀/nothing"), b"", date());

    let test = async |session: Arc<Session>, storage| {
        let mac = tempfile::tempdir().unwrap();
        let report = pull(&session, storage, "/DCIM/Camera", mac.path(), None).await;
        let report = report.unwrap();
        assert!(report.is_complete());
        assert_eq!(report.files().len(), 3);
        for file in report.files() {
            let FileResult::Complete(copy) = &file.result else {
                panic!("{file:?}");
            };
            assert!(copy.date_kept());
        }

        let copy = mac.path().join("Camera");
        assert!(fs::read(copy.join("video.mp4")).unwrap() == video);
        assert_eq!(fs::read(copy.join("写真 😀/a:b.jpg")).unwrap(), b"photo");
        assert_eq!(fs::read(copy.join("写真 😀/nothing")).unwrap(), b"");
        assert!(copy.join("写真 😀/empty").is_dir());
        for name in ["video.mp4", "写真 😀/a:b.jpg", "写真 😀/nothing"] {
            let modified = fs::metadata(copy.join(name)).unwrap().modified();
            assert_eq!(modified.unwrap(), date(), "{name}");
        }
        assert_eq!(hidden(&copy) + hidden(&copy.join("写真 😀")), 0);

        // The top of the storage has no name of its own.
        let top = tempfile::tempdir().unwrap();
        let report = pull(&session, storage, "/", top.path(), None).await;
        assert!(report.unwrap().is_complete());
        assert!(top.path().join("DCIM/Camera/video.mp4").exists());
    };
    for way in both(phone("freight-pull-folder", folder.path())) {
        with(&way, test);
    }
}

#[test]
fn a_stopped_copy_continues_and_the_phone_still_answers() {
    let (folder, mac) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let video: Vec<u8> = (0..5_000_000_u32).flat_map(u32::to_le_bytes).collect();
    write(&folder.path().join("video.mp4"), &video, date());
    let whole_files_only = VirtualDeviceConfig {
        supports_partial_object: false,
        supports_partial_object_64: false,
        ..phone("freight-pull-whole", folder.path())
    };
    let [cable, wifi] = both(phone("freight-pull-stop", folder.path()));
    for way in [cable, wifi, (whole_files_only, false)] {
        with(&way, async |session, storage| {
            let path = "/video.mp4";
            let report = pull(&session, storage, path, mac.path(), Some(1)).await;
            let report = report.unwrap();
            let result = &report.files()[0].result;
            assert!(matches!(result, FileResult::NotCopied(PullError::Stopped)));
            assert!(!mac.path().join("video.mp4").exists());
            assert_eq!(hidden(mac.path()), 1);
            assert!(session.storages().await.is_ok());

            let report = pull(&session, storage, path, mac.path(), None).await;
            assert!(report.unwrap().is_complete());
            assert!(fs::read(mac.path().join("video.mp4")).unwrap() == video);
            assert_eq!(hidden(mac.path()), 0);
        });
        fs::remove_file(mac.path().join("video.mp4")).unwrap();
        // The original is still there.
        assert!(fs::read(folder.path().join("video.mp4")).unwrap() == video);
    }
}

#[test]
fn a_file_over_4_gb_continues_after_4_gb() {
    const SIZE: u64 = 4 * GIB + 20 * 1024 * 1024;
    const THERE: u64 = 4 * GIB + 1024 * 1024;

    let (folder, mac) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // The holes take no space.
    let mut original = File::create(folder.path().join("film.mp4")).unwrap();
    original.set_len(SIZE).unwrap();
    original.seek(SeekFrom::Start(SIZE - 3)).unwrap();
    original.write_all(b"end").unwrap();
    original.set_modified(date()).unwrap();
    // Over Wi-Fi, a file that was changed right before is copied from the start.
    std::thread::sleep(std::time::Duration::from_millis(3_200));

    for way in both(phone("freight-pull-4gb", folder.path())) {
        with(&way, async |session, storage| {
            let stopped = pull(&session, storage, "/film.mp4", mac.path(), Some(1)).await;
            assert!(!stopped.unwrap().is_complete());

            // Copying 4 GB takes too long and too much space here. So the temporary
            // file grows by a hole, and its note says that much has arrived.
            let temporary = fs::read_dir(mac.path()).unwrap().next().unwrap();
            let temporary = temporary.unwrap().path();
            let file = File::options().write(true).open(&temporary).unwrap();
            file.set_len(THERE).unwrap();
            let mut note = [0; 256];
            let attribute = if cfg!(target_vendor = "apple") {
                "dev.ferry.unfinished-copy"
            } else {
                "user.dev.ferry.unfinished-copy"
            };
            let len = rustix::fs::fgetxattr(&file, attribute, &mut note).unwrap();
            let note = String::from_utf8(note[..len].to_vec()).unwrap();
            let mut parts: Vec<_> = note.split(' ').map(str::to_owned).collect();
            parts[2] = THERE.to_string();
            let note = parts.join(" ");
            let flags = rustix::fs::XattrFlags::REPLACE;
            rustix::fs::fsetxattr(&file, attribute, note.as_bytes(), flags).unwrap();
            drop(file);

            let mut first = None;
            let mut progress = |progress: Progress| {
                first.get_or_insert(progress.bytes);
            };
            let request = PullRequest {
                storage,
                path: &DevicePath::new("/film.mp4").unwrap(),
                into: &MacFolder::open(mac.path()).unwrap(),
                on_conflict: OnConflict::Skip,
            };
            let report = session.pull(request, &Stop::new(), &mut progress).await;
            assert!(report.unwrap().is_complete());
            assert!(first.is_some_and(|first| first >= THERE));

            let mut copy = File::open(mac.path().join("film.mp4")).unwrap();
            assert_eq!(copy.metadata().unwrap().len(), SIZE);
            copy.seek(SeekFrom::Start(SIZE - 3)).unwrap();
            let mut end = String::new();
            copy.read_to_string(&mut end).unwrap();
            assert_eq!(end, "end");
        });
        fs::remove_file(mac.path().join("film.mp4")).unwrap();
    }
}

const FILM: u64 = 3_000_000;

const TAGS: &str = "com.apple.metadata:_kMDItemUserTags";

#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn tag(path: &Path) {
    let flags = rustix::fs::XattrFlags::empty();
    rustix::fs::setxattr(path, TAGS, b"red", flags).unwrap();
}

fn is_tagged(path: &Path) -> bool {
    let mut tags = [0; 16];
    rustix::fs::getxattr(path, TAGS, &mut tags) == Ok(3)
}

/// Whether macOS will check the file before it is opened.
#[expect(
    clippy::unwrap_used,
    reason = "a mark that isn't text should fail the test"
)]
fn is_marked(path: &Path) -> bool {
    let mut mark = [0; 64];
    let len = rustix::fs::getxattr(path, "com.apple.quarantine", &mut mark).unwrap_or(0);
    let mark = std::str::from_utf8(&mark[..len]).unwrap();
    mark.starts_with("0081;") && mark.contains(";Freight Commander;")
}

#[expect(clippy::unwrap_used, reason = "a missing file should fail the test")]
fn assert_date_kept(path: &Path) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    let distance = modified.duration_since(date()).unwrap_or_default();
    // FAT32 only stores every second second.
    assert!(distance <= Duration::from_secs(2), "{distance:?}");
}

fn assert_marked(disk: &Path, names: &[&str]) {
    for name in names {
        assert!(is_marked(&disk.join(name)), "{name}");
    }
}

/// Copies files that are there already and replaces them.
#[expect(clippy::unwrap_used, reason = "a failed copy should fail the test")]
async fn replace(session: &Arc<Session>, storage: StorageId, disk: &Path, paths: &[&str]) {
    let into = MacFolder::open(disk).unwrap();
    for path in paths {
        let path = DevicePath::new(path).unwrap();
        let request = PullRequest {
            storage,
            path: &path,
            into: &into,
            on_conflict: OnConflict::Replace,
        };
        let (stop, mut progress) = (Stop::new(), |_: Progress| {});
        let report = session.pull(request, &stop, &mut progress).await.unwrap();
        assert!(report.is_complete(), "{report:?}");
    }
}

/// Deletes a file as Windows or a TV does, which leaves its attributes behind on exFAT and
/// FAT32. Then copies it again.
#[expect(clippy::unwrap_used, reason = "a failed copy should fail the test")]
async fn copy_after_leftovers(session: &Arc<Session>, storage: StorageId, disk: &Path) {
    let (file, companion) = (disk.join("pair"), disk.join("._pair"));
    let attributes = fs::read(&companion).unwrap();
    fs::remove_file(&file).unwrap();
    // HFS+ and APFS keep attributes with the file. This one belongs to the phone.
    fs::write(&companion, attributes).unwrap();
    let report = pull(session, storage, "/pair", disk, None).await.unwrap();
    assert!(report.is_complete(), "{report:?}");
    assert_eq!(fs::read(&file).unwrap(), b"pair");
    assert_marked(disk, &["pair"]);
    assert_eq!(hidden(disk), 0);
}

/// Leaves too little space for all three new films next to the old ones, then
/// replaces them. A small APFS disk is full long before it says so.
#[expect(clippy::unwrap_used, reason = "a failed copy should fail the test")]
async fn replace_films_on_a_full_disk(session: &Arc<Session>, storage: StorageId, disk: &Path) {
    let space = rustix::fs::statvfs(disk).unwrap();
    let size = space.f_bavail * space.f_frsize - 8 * FILM / 3;
    let path = disk.join("filler");
    fs::write(&path, vec![1; usize::try_from(size).unwrap()]).unwrap();
    replace(session, storage, disk, &["/films"]).await;
    fs::remove_file(path).unwrap();
}

/// Formats a disk image of 40 MB and passes the folder it is mounted in to `test`.
#[expect(clippy::unwrap_used, reason = "a failed setup should fail the test")]
fn with_disk(format: &str, test: impl FnOnce(&Path)) {
    let folder = tempfile::tempdir().unwrap();
    let (image, disk) = (folder.path().join("disk.dmg"), folder.path().join("disk"));
    fs::create_dir(&disk).unwrap();
    let hdiutil = |arguments: &[&str]| {
        let status = Command::new("hdiutil").args(arguments).status().unwrap();
        assert!(status.success(), "{arguments:?}");
    };
    let (image, mount) = (image.to_str().unwrap(), disk.to_str().unwrap());
    hdiutil(&[
        "create",
        "-quiet",
        "-size",
        "40m",
        "-fs",
        format,
        "-volname",
        "Freight Commander",
        image,
    ]);
    hdiutil(&["attach", "-quiet", "-nobrowse", "-mountpoint", mount, image]);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&disk)));
    hdiutil(&["detach", "-quiet", "-force", mount]);
    assert!(result.is_ok(), "failed on {format}");
}

#[test]
#[ignore = "mounts disk images, which takes a while. Run it after changing how files are written"]
fn copies_to_other_file_systems_and_to_a_disk_that_fills_up() {
    for format in ["ExFAT", "MS-DOS FAT32", "HFS+", "APFS"] {
        let folder = tempfile::tempdir().unwrap();
        let video: Vec<u8> = (0..3_000_000_u32).flat_map(u32::to_le_bytes).collect();
        write(&folder.path().join("video.mp4"), &video, date());
        write(&folder.path().join("Photo.jpg"), b"photo", date());
        write(&folder.path().join("nothing"), b"", date());
        fs::create_dir(folder.path().join("films")).unwrap();
        for name in ["1", "2", "3"] {
            let film = vec![1; usize::try_from(FILM).unwrap()];
            write(&folder.path().join("films").join(name), &film, date());
        }
        for name in ["pair", "._pair", "kept"] {
            write(&folder.path().join(name), name.as_bytes(), date());
        }
        // There, "._pair" is where macOS keeps the attributes of "pair".
        let has_companions = ["ExFAT", "MS-DOS FAT32"].contains(&format);
        with_disk(format, |disk| {
            let config = phone(&format!("freight-pull-{format}"), folder.path());
            with_phone(&config, async |session, storage| {
                let stopped = pull(&session, storage, "/video.mp4", disk, Some(1)).await;
                assert!(!stopped.unwrap().is_complete());
                assert_eq!(hidden(disk), if has_companions { 2 } else { 1 });

                fs::write(disk.join("photo.jpg"), "mine").unwrap();
                fs::write(disk.join("._kept"), "mine").unwrap();
                let report = pull(&session, storage, "/", disk, None).await.unwrap();
                for file in report.files() {
                    let is_expected = match (&*file.name, has_companions) {
                        ("Photo.jpg", _) | ("kept", true) => {
                            matches!(file.result, FileResult::Skipped)
                        }
                        ("._pair", true) => matches!(
                            file.result,
                            FileResult::NotCopied(PullError::NameNotAllowed)
                        ),
                        _ => matches!(file.result, FileResult::Complete(_)),
                    };
                    assert!(is_expected, "{format}: {file:?}");
                }
                assert_eq!(fs::read(disk.join("._kept")).unwrap(), b"mine");
                assert_eq!(fs::read(disk.join("pair")).unwrap(), b"pair");
                if !has_companions {
                    assert_eq!(fs::read(disk.join("._pair")).unwrap(), b"._pair");
                }
                assert!(fs::read(disk.join("video.mp4")).unwrap() == video);
                assert_eq!(fs::read(disk.join("photo.jpg")).unwrap(), b"mine");
                assert_marked(disk, &["video.mp4", "nothing", "pair", "films/1"]);
                assert!(!is_marked(&disk.join("photo.jpg")), "{format}");
                copy_after_leftovers(&session, storage, disk).await;
                assert_date_kept(&disk.join("video.mp4"));

                tag(&disk.join("photo.jpg"));
                let paths = ["/Photo.jpg", "/video.mp4", "/nothing"];
                replace(&session, storage, disk, &paths).await;
                assert!(is_tagged(&disk.join("photo.jpg")), "{format}");
                assert!(!is_tagged(&disk.join("video.mp4")), "{format}");
                assert_marked(disk, &["photo.jpg", "video.mp4", "nothing"]);
                replace_films_on_a_full_disk(&session, storage, disk).await;
                assert_eq!(fs::read(disk.join("photo.jpg")).unwrap(), b"photo");
                assert!(fs::read(disk.join("video.mp4")).unwrap() == video);
                assert_eq!(fs::read(disk.join("._kept")).unwrap(), b"mine");
                assert_eq!(hidden(disk), 0);

                // Another program takes the space once the copy has started.
                fs::remove_file(disk.join("video.mp4")).unwrap();
                let into = MacFolder::open(disk).unwrap();
                let path = DevicePath::new("/video.mp4").unwrap();
                let request = PullRequest {
                    storage,
                    path: &path,
                    into: &into,
                    on_conflict: OnConflict::Skip,
                };
                let mut hog = None;
                let mut progress = |_: Progress| {
                    hog.get_or_insert_with(|| {
                        let mut hog = File::create(disk.join("hog")).unwrap();
                        while hog.write_all(&video[..1 << 16]).is_ok() {}
                    });
                };
                let report = session.pull(request, &Stop::new(), &mut progress).await;
                let report = report.unwrap();
                let result = &report.files()[0].result;
                assert!(
                    matches!(result, FileResult::NotCopied(PullError::DiskFull)),
                    "{result:?}"
                );
                assert!(!disk.join("video.mp4").exists());
                assert_eq!(hidden(disk), 0);

                let report = pull(&session, storage, "/video.mp4", disk, None).await;
                assert!(matches!(report, Err(PullError::NotEnoughSpace { .. })));
                fs::remove_file(disk.join("hog")).unwrap();
                // FAT32 can take a moment to count the space as free.
                let start = Instant::now();
                let report = loop {
                    let report = pull(&session, storage, "/video.mp4", disk, None).await;
                    let is_full = matches!(report, Err(PullError::NotEnoughSpace { .. }));
                    if !is_full || start.elapsed() > Duration::from_secs(10) {
                        break report;
                    }
                    std::thread::yield_now();
                };
                assert!(report.unwrap().is_complete());
            });
        });
    }
}
