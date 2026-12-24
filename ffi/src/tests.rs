// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Uses virtual phones the way the Mac app does, but polls and drops futures at
//! exact moments, which Swift can't. The Swift tests cover the rest.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use futures_executor::block_on;
use futures_util::{FutureExt, join};

use crate::requests::Lost;
use crate::{
    CoreCancellation, CoreDevices, CoreSession, CoreUpdates, Device, DeviceError, DeviceId,
    DevicePath, DeviceStatus, StorageId, VirtualPhone,
};

/// Every manager opens all phones, so there can be only one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Phone {
    devices: CoreDevices,
    device: Arc<DeviceId>,
    session: CoreSession,
    storage: Arc<StorageId>,
    /// What is on the phone.
    folder: PathBuf,
}

fn path(text: &str) -> Arc<DevicePath> {
    Arc::new(DevicePath::new(text.into()).unwrap())
}

/// For a request that isn't cancelled.
fn wanted() -> Arc<CoreCancellation> {
    Arc::new(CoreCancellation::new())
}

/// Connects a phone with these files, whose names must be unique among all tests.
fn with_phone(name: &str, files: &[&str], delay: u64, test: impl AsyncFnOnce(&Phone)) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let folder = tempfile::tempdir().unwrap();
    for file in files {
        std::fs::write(folder.path().join(file), "").unwrap();
    }
    let backing = folder.path().to_str().unwrap().to_owned();
    let _phone = VirtualPhone::new(name.into(), backing, false, delay);
    let devices = CoreDevices::new();
    block_on(async {
        let device = ready(&devices.updates().unwrap().unwrap(), name).await;
        let DeviceStatus::Ready { storages } = device.status else {
            unreachable!()
        };
        let session = devices.open(Arc::clone(&device.id)).await.unwrap();
        let phone = Phone {
            devices,
            device: device.id,
            session,
            storage: Arc::clone(&storages[0].id),
            folder: folder.path().into(),
        };
        test(&phone).await;
        phone.devices.shut_down().await;
    });
}

async fn ready(updates: &CoreUpdates, name: &str) -> Device {
    loop {
        let snapshot = updates.next().await.unwrap().unwrap();
        let found = snapshot.devices.into_iter().find(|device| {
            device.name.as_deref() == Some(name)
                && matches!(device.status, DeviceStatus::Ready { .. })
        });
        if let Some(device) = found {
            return device;
        }
    }
}

#[test]
fn a_change_is_finished_although_nobody_waits() {
    with_phone("dropped change", &["a", "b"], 200, async |phone| {
        let session = &phone.session;
        let mut delete = Box::pin(session.delete(Arc::clone(&phone.storage), path("/a")));
        assert_eq!((&mut delete).now_or_never(), None);
        let start = std::time::Instant::now();
        while phone.folder.join("a").exists() {
            assert!(start.elapsed().as_secs() < 10, "nothing was deleted");
            std::thread::yield_now();
        }
        // The phone is busy, so this has to wait. Then nobody is interested any more.
        let rename = session.rename(Arc::clone(&phone.storage), path("/b"), "c".into());
        assert_eq!(rename.now_or_never(), None);

        assert_eq!(delete.await, Ok(()));
        let listing = session
            .list(Arc::clone(&phone.storage), path("/"), wanted())
            .await;
        let page = listing.unwrap().next_page(wanted()).await.unwrap();
        assert_eq!(page.entries.len(), 1);
        phone.devices.shut_down().await;
        assert!(phone.folder.join("c").exists());
    });
}

#[test]
fn quitting_waits_for_a_change_and_refuses_new_ones() {
    with_phone("quitting", &["a"], 200, async |phone| {
        let session = &phone.session;
        let updates = phone.devices.updates().unwrap().unwrap();
        updates.next().await.unwrap();
        let mut delete = Box::pin(session.delete(Arc::clone(&phone.storage), path("/a")));
        assert_eq!((&mut delete).now_or_never(), None);

        phone.devices.shut_down().await;
        // Both the change and its result, without waiting any longer.
        assert!(!phone.folder.join("a").exists());
        assert_eq!(delete.now_or_never(), Some(Ok(())));
        assert_eq!(
            session.storages(wanted()).await,
            Err(DeviceError::Disconnected)
        );
        assert_eq!(updates.next().await, Ok(None));
        assert!(phone.devices.updates().unwrap().is_none());
    });
}

#[test]
fn quitting_waits_for_the_watch_also_after_giving_up() {
    with_phone("watch", &[], 0, async |phone| {
        let updates = phone.devices.updates().unwrap().unwrap();
        // Given up at once, as with "Quit Anyway".
        let _ = phone.devices.shut_down().now_or_never();
        phone.devices.shut_down().await;
        // This number would never be reached.
        assert_eq!(phone.devices.check_now(), 0);
        // Pending if the watch were still running.
        assert_eq!(updates.next().now_or_never(), Some(Ok(None)));
    });
}

#[test]
fn unwanted_reads_neither_begin_nor_delay_others() {
    with_phone("unwanted", &["a", "b"], 200, async |phone| {
        // Another window has a session object of its own for the same phone.
        let id = phone.device.clone();
        let other = phone.devices.open(id).await.unwrap();
        let mut delete = Box::pin(phone.session.delete(Arc::clone(&phone.storage), path("/a")));
        assert_eq!((&mut delete).now_or_never(), None);
        for session in [&phone.session, &other].repeat(50) {
            let cancellation = wanted();
            let mut read = Box::pin(session.storages(Arc::clone(&cancellation)));
            assert_eq!((&mut read).now_or_never(), None);
            // Only the change has a thread.
            assert_eq!(phone.devices.requests.running(), 1);
            cancellation.cancel();
            assert_eq!(read.now_or_never(), Some(Err(DeviceError::Internal)));
        }
        assert_eq!(delete.await, Ok(()));
    });
}

#[test]
fn an_unfinished_listing_does_not_block_others() {
    let names: Vec<_> = (0..450).map(|number| number.to_string()).collect();
    let files: Vec<_> = names.iter().map(String::as_str).collect();
    with_phone("unfinished", &files, 0, async |phone| {
        let listing = phone
            .session
            .list(Arc::clone(&phone.storage), path("/"), wanted());
        let listing = listing.await.unwrap();
        assert!(!listing.next_page(wanted()).await.unwrap().is_last);
        let delete = phone.session.delete(Arc::clone(&phone.storage), path("/0"));
        assert_eq!(delete.await, Ok(()));
        assert!(phone.session.storages(wanted()).await.is_ok());
        assert!(!listing.next_page(wanted()).await.unwrap().is_last);
    });
}

#[test]
fn two_callers_share_a_listing_without_losing_entries() {
    let names: Vec<_> = (0..450).map(|number| number.to_string()).collect();
    let files: Vec<_> = names.iter().map(String::as_str).collect();
    with_phone("two callers", &files, 0, async |phone| {
        let listing = phone
            .session
            .list(Arc::clone(&phone.storage), path("/"), wanted());
        let listing = listing.await.unwrap();
        let read = async || {
            let mut entries = Vec::new();
            loop {
                let page = listing.next_page(wanted()).await.unwrap();
                entries.extend(page.entries.into_iter().map(|entry| entry.name));
                if page.is_last {
                    return entries;
                }
            }
        };
        let (first, second) = join!(read(), read());
        assert_eq!(first.len() + second.len(), names.len());
        let all: HashSet<_> = first.into_iter().chain(second).collect();
        assert_eq!(all, names.iter().cloned().collect());
    });
}

#[test]
fn each_reader_can_stop_on_its_own() {
    with_phone("two readers", &[], 0, async |phone| {
        let [first, second] = [(); 2].map(|()| phone.devices.updates().unwrap().unwrap());
        // A second watch would ask every phone everything twice.
        assert!(Arc::ptr_eq(&first.watch, &second.watch));
        ready(&first, "two readers").await;
        let id = ready(&second, "two readers").await.id;
        let mut waiting = Box::pin(first.next());
        // Skips what is new, for example because the free space was read.
        while let Some(snapshot) = (&mut waiting).now_or_never() {
            assert!(snapshot.unwrap().is_some());
            waiting = Box::pin(first.next());
        }
        first.cancel();
        assert_eq!(waiting.await, Ok(None));
        assert_eq!(first.next().await, Ok(None));

        // The other one still hears of everything.
        phone.devices.close(id).await.unwrap();
        phone.devices.check_now();
        loop {
            let snapshot = second.next().await.unwrap().unwrap();
            let mut devices = snapshot.devices.into_iter();
            let device = devices.find(|device| device.name.as_deref() == Some("two readers"));
            if device.unwrap().status == DeviceStatus::Closed {
                break;
            }
        }
    });
}

#[test]
fn a_panic_blocks_neither_the_phone_nor_later_changes() {
    with_phone("panic", &["a", "b"], 200, async |phone| {
        let lost = phone.session.panic_during_a_change(path("/a")).await;
        assert_eq!(lost, Lost::Panicked);
        let delete = phone.session.delete(Arc::clone(&phone.storage), path("/b"));
        assert_eq!(delete.await, Ok(()));
    });
}
