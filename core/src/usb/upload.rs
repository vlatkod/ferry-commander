// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sending files over USB.
//!
//! MTP announces a file's name and size first and then sends the data, and Android
//! forgets the announcement if anything else is asked in between. `mtp-rs` does
//! both in one go. It then has two ways to send the data:
//!
//! - In parts of about two seconds. Others get their turn in between. When this
//!   stops halfway, the parts that arrived stay on the phone.
//! - In one piece, which keeps the phone busy until the end of the file. When this
//!   stops halfway, Android removes the file by itself. Other devices may keep it.
//!
//! On most phones, only the second way keeps a file's date. The default of `mtp-rs`,
//! which TRF-11 asks for, therefore sends a file with a date in one piece until it
//! has learned that this phone keeps the date in parts too, or never keeps it. To
//! learn that, it may create and delete a hidden file of one byte in the same folder.

use mtp_rs::{FileUpload, NewObjectInfo, ObjectHandle, UploadError, UploadPacing};

use super::from_mtp;
use crate::DateTime;
use crate::transport::{BoxFuture, ObjectId, SendError, SendFailure, Upload};

pub(super) async fn start(
    storage: &mtp_rs::Storage,
    folder: Option<ObjectId>,
    name: &str,
    size: u64,
    modified: Option<DateTime>,
) -> Result<Box<dyn Upload>, SendError> {
    let mut info = NewObjectInfo::file(name, size);
    info.modified = modified.and_then(date);
    let folder = folder.map(|folder| ObjectHandle(folder.0));
    let upload = storage
        .start_upload(folder, info, UploadPacing::default())
        .await?;
    Ok(Box::new(UsbUpload(upload)))
}

struct UsbUpload(FileUpload);

impl Upload for UsbUpload {
    fn holds_device(&self) -> bool {
        !self.0.is_windowed()
    }

    // `mtp-rs` creates the file before it takes the first bytes, whichever way it
    // sends them.
    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), SendError>> {
        Box::pin(async { Ok(self.0.write_chunk(bytes.into()).await?) })
    }

    fn finish(self: Box<Self>) -> BoxFuture<'static, Result<ObjectId, SendError>> {
        Box::pin(async { Ok(ObjectId(self.0.finish().await?.0)) })
    }

    fn cancel(self: Box<Self>) -> BoxFuture<'static, Option<ObjectId>> {
        Box::pin(async { self.0.cancel().await.map(|left| ObjectId(left.0)) })
    }
}

/// Without a time zone, because Android takes the clock time for its own local time
/// even if there is one.
fn date(date: DateTime) -> Option<mtp_rs::DateTime> {
    let DateTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        utc_offset_minutes: _,
    } = date;
    mtp_rs::DateTime::new(year, month, day, hour, minute, second)
}

impl From<UploadError> for SendError {
    fn from(error: UploadError) -> Self {
        Self {
            left: error.partial.map(|left| ObjectId(left.0)),
            reason: match error.source {
                mtp_rs::Error::StorageFull => SendFailure::Full,
                source => SendFailure::Device(from_mtp(source)),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use futures_executor::block_on;
    use mtp_rs::virtual_device::{
        VirtualDeviceConfig, VirtualStorageConfig, virtual_device_wedged, virtual_open_edits,
    };

    use crate::usb::virtual_bus::{register_virtual_device, unregister_virtual_device};

    use super::super::Usb;
    use super::*;
    use crate::transport::Address;
    use crate::transport::{Connection, Transport};
    use crate::{EntryKind, StorageId};

    const DATE: DateTime = DateTime {
        year: 2024,
        month: 7,
        day: 1,
        hour: 12,
        minute: 30,
        second: 6,
        utc_offset_minutes: None,
    };

    fn files(folder: &Path) -> Vec<u64> {
        let entries = std::fs::read_dir(folder).unwrap();
        let sizes = entries.map(|entry| entry.unwrap().metadata().unwrap().len());
        sizes.collect()
    }

    /// Runs a test with every way in which files are sent: in parts, in one piece to
    /// Android, and in one piece to a camera. It says whether it is in parts.
    fn for_each_way(
        name: &str,
        test: impl AsyncFn(&dyn Connection, StorageId, &Path, bool) + Send + Sync + 'static,
    ) {
        let name = name.to_owned();
        let (done, answer) = std::sync::mpsc::channel();
        // On its own thread, so that a blocked phone fails the test instead of
        // stopping it for ever.
        std::thread::spawn(move || {
            for (way, android, supports_edit_objects) in [
                ("parts", true, true),
                ("whole", true, false),
                ("camera", false, false),
            ] {
                let folder = tempfile::tempdir().unwrap();
                let serial = format!("{name}-{way}");
                let info = register_virtual_device(&VirtualDeviceConfig {
                    serial: serial.clone(),
                    storages: vec![VirtualStorageConfig {
                        description: "Internal".into(),
                        capacity: 1 << 30,
                        backing_dir: folder.path().into(),
                        read_only: false,
                    }],
                    watch_backing_dirs: false,
                    android,
                    supports_edit_objects,
                    ..Default::default()
                });
                block_on(async {
                    let connection = Usb::default()
                        .connect(Address::Cable(info.location_id))
                        .await
                        .unwrap();
                    let storage = connection.storages().await.unwrap()[0].id;
                    test(&*connection, storage, folder.path(), way == "parts").await;
                    // It still answers, and nothing is left half open.
                    assert!(connection.storages().await.is_ok());
                    assert_eq!(virtual_device_wedged(&serial), Some(false), "{serial}");
                    assert_eq!(virtual_open_edits(&serial), Some(0), "{serial}");
                });
                unregister_virtual_device(info.location_id);
            }
            done.send(()).unwrap();
        });
        assert_eq!(answer.recv_timeout(Duration::from_secs(20)), Ok(()));
    }

    const PIECE: usize = 1_000_000;

    #[test]
    fn a_file_exists_from_the_first_bytes_on() {
        // The caller stops protecting the name at that point.
        for_each_way("usb-send-first", async |connection, storage, folder, _| {
            let upload = connection.send(storage, None, "a", 2 * PIECE as u64, None);
            let mut upload = upload.await.unwrap();
            upload.write(vec![1; PIECE]).await.unwrap();
            assert_eq!(files(folder).len(), 1);
            upload.write(vec![2; PIECE]).await.unwrap();
            let object = upload.finish().await.unwrap();
            assert_eq!(files(folder), [2 * PIECE as u64]);
            let entry = connection.child(storage, None, object).await.unwrap();
            assert_eq!(entry.unwrap().name, "a");
        });
    }

    #[test]
    fn a_file_with_a_date_keeps_it() {
        for_each_way("usb-send-date", async |connection, storage, _, _| {
            for size in [PIECE, 0] {
                let name = size.to_string();
                let upload = connection.send(storage, None, &name, size as u64, Some(DATE));
                let mut upload = upload.await.unwrap();
                if size > 0 {
                    upload.write(vec![1; size]).await.unwrap();
                }
                let object = upload.finish().await.unwrap();
                let entry = connection.child(storage, None, object).await.unwrap();
                let entry = entry.unwrap();
                assert_eq!(entry.modified, Some(DATE));
                assert_eq!(entry.kind, EntryKind::File { size: size as u64 });
            }
        });
    }

    #[test]
    fn a_stopped_file_is_gone_or_its_id_is_known() {
        for_each_way(
            "usb-send-stop",
            async |connection, storage, folder, in_parts| {
                // Parts are 8 MB at first, so this stops in the first and in the second.
                for pieces in [0, 1, 9_u64] {
                    let upload = connection.send(storage, None, "a", 30 * PIECE as u64, None);
                    let mut upload = upload.await.unwrap();
                    for _ in 0..pieces {
                        upload.write(vec![1; PIECE]).await.unwrap();
                    }
                    let left = upload.cancel().await;
                    assert_eq!(files(folder).len(), usize::from(left.is_some()));
                    if in_parts {
                        // What is left is only what the phone has confirmed.
                        let sent = pieces / 9 * 8 * 1024 * 1024;
                        assert_eq!(files(folder), [sent]);
                    }
                    if let Some(left) = left {
                        connection.delete(storage, left).await.unwrap().unwrap();
                    }
                }
            },
        );
    }

    #[test]
    fn the_phone_answers_after_a_dropped_file() {
        for_each_way("usb-send-drop", async |connection, storage, folder, _| {
            for pieces in [0, 1, 9] {
                let upload = connection.send(storage, None, "a", 30 * PIECE as u64, None);
                let mut upload = upload.await.unwrap();
                for _ in 0..pieces {
                    upload.write(vec![1; PIECE]).await.unwrap();
                }
                drop(upload);
                assert!(connection.storages().await.is_ok());
                // Whatever a camera keeps is found by its name later.
                for entry in std::fs::read_dir(folder).unwrap() {
                    assert!(entry.unwrap().metadata().unwrap().len() < 30 * PIECE as u64);
                }
            }
        });
    }

    #[test]
    fn a_full_phone_is_recognised() {
        // In the other ways, a real phone refuses. The virtual one doesn't look.
        for_each_way(
            "usb-send-full",
            async |connection, storage, folder, in_parts| {
                if in_parts {
                    let upload = connection.send(storage, None, "a", 2 << 30, None).await;
                    let error = upload.err().unwrap();
                    assert_eq!((error.reason, error.left), (SendFailure::Full, None));
                    assert_eq!(files(folder), [0; 0]);
                }
            },
        );
    }
}
