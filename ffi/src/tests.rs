// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Uses virtual phones the way the Mac app does, but polls and drops futures at
//! exact moments, which Swift can't. The Swift tests cover the rest.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use futures_executor::block_on;
use futures_util::{FutureExt, join};

use crate::requests::Lost;
use crate::{
    Answer, CoreCancellation, CoreDevices, CoreImportPlan, CoreImportStop, CorePreviews, CoreQueue,
    CoreQueueUpdates, CoreSession, CoreUpdates, CoreUsage, Device, DeviceError, DeviceId,
    DevicePath, DeviceStatus, EntryKind, FileType, ImportFindError, MacFolders, NewTransfer,
    NewTransfers, PreviewContent, PreviewSource, PreviewState, PreviewWanted, QueueAddError,
    QueueOpenError, SamePhone, StorageId, Transfer, TransferError, TransferState, UsageFilter,
    UsageState, VirtualPhone,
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
        let file = folder.path().join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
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
        // A thread gives its result away shortly before it ends.
        let start = std::time::Instant::now();
        while phone.devices.requests.running() > 0 {
            assert!(start.elapsed().as_secs() < 10, "opening never ends");
            std::thread::yield_now();
        }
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

/// Lends every folder on the Mac, and counts.
#[derive(Default)]
struct Folders {
    started: AtomicU64,
    ended: AtomicU64,
    refuses: bool,
    /// Tells that a folder is wanted, and waits for a message.
    gate: Option<(mpsc::Sender<()>, Mutex<mpsc::Receiver<()>>)>,
}

impl MacFolders for Folders {
    fn start(&self, _path: String) -> Option<u64> {
        if let Some((arrived, go_on)) = &self.gate {
            let _ = arrived.send(());
            // An error means that the wait is over.
            let _ = go_on.lock().unwrap().recv();
        }
        (!self.refuses).then(|| self.started.fetch_add(1, Ordering::SeqCst))
    }

    fn end(&self, _access: u64) {
        self.ended.fetch_add(1, Ordering::SeqCst);
    }
}

impl Phone {
    async fn queue(&self, folder: &Path, folders: &Arc<Folders>) -> CoreQueue {
        let folders: Arc<dyn MacFolders> = Arc::<Folders>::clone(folders);
        let passage = folder.join("passage").to_str().unwrap().to_owned();
        let folder = folder.to_str().unwrap().to_owned();
        let queue = self.devices.open_queue(folder, folders, passage);
        queue.await.unwrap()
    }

    /// Copies empty files from the top folder.
    fn to_mac(&self, names: &[&str], folder: &Path) -> NewTransfers {
        let items = names.iter().map(|name| NewTransfer::ToMac {
            original: path(&format!("/{name}")),
            kind: EntryKind::File { size: 0 },
            modified: None,
            folder: folder.to_str().unwrap().into(),
        });
        NewTransfers {
            device: Arc::clone(&self.device),
            storage: Arc::clone(&self.storage),
            moves: false,
            on_conflict: None,
            items: items.collect(),
        }
    }
}

/// Reads changes until one has a transfer that fits.
async fn until(updates: &CoreQueueUpdates, fits: impl Fn(&Transfer) -> bool) -> Transfer {
    loop {
        let change = updates.next().await.unwrap().unwrap();
        if let Some(transfer) = change.transfers.into_iter().find(&fits) {
            return transfer;
        }
    }
}

#[test]
fn only_what_has_changed_reaches_swift() {
    with_phone("changes", &["a", "b", "c"], 0, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let folders = Arc::default();
        let queue = phone.queue(&mac.path().join("queue"), &folders).await;
        let updates = queue.updates();
        assert_eq!(updates.next().await.unwrap().unwrap().transfers.len(), 0);

        queue
            .add(phone.to_mac(&["a", "b"], mac.path()))
            .await
            .unwrap();
        until(&updates, |t| {
            t.name == "b" && t.state == TransferState::Done
        })
        .await;
        assert!(mac.path().join("a").exists() && mac.path().join("b").exists());
        queue.add(phone.to_mac(&["c"], mac.path())).await.unwrap();
        loop {
            let change = updates.next().await.unwrap().unwrap();
            assert!(change.transfers.iter().all(|t| t.name == "c"));
            assert_eq!(change.removed.len(), 0);
            if change
                .transfers
                .iter()
                .any(|t| t.state == TransferState::Done)
            {
                break;
            }
        }

        // A second reader begins with everything, under the same numbers.
        let all = queue.updates().next().await.unwrap().unwrap().transfers;
        let all: Vec<_> = all.iter().map(|t| (t.id, t.operation, &*t.name)).collect();
        assert_eq!(all, [(0, 0, "a"), (1, 0, "b"), (2, 2, "c")]);

        queue.clear(vec![1, 77]);
        let change = updates.next().await.unwrap().unwrap();
        assert_eq!((change.transfers.len(), change.removed), (0, vec![1]));
        // Each access has ended, once.
        phone.devices.shut_down().await;
        let started = folders.started.load(Ordering::SeqCst);
        assert!(started > 0);
        assert_eq!(folders.ended.load(Ordering::SeqCst), started);
        assert!(updates.next().await.unwrap().is_none());
        let add = queue.add(phone.to_mac(&["a"], mac.path())).await;
        assert!(matches!(
            add,
            Err(QueueAddError::Stopped | QueueAddError::NotConnected)
        ));
    });
}

#[test]
fn an_answer_counts_only_for_its_own_question() {
    with_phone("questions", &["a"], 0, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let there = mac.path().join("a");
        std::fs::write(&there, "precious").unwrap();
        let queue = phone
            .queue(&mac.path().join("queue"), &Arc::default())
            .await;
        let updates = queue.updates();
        queue.add(phone.to_mac(&["a"], mac.path())).await.unwrap();
        let asking = until(&updates, |t| t.state == TransferState::Asking).await;
        assert_eq!(
            (asking.conflicts, asking.first_conflict.as_deref()),
            (1, Some("a"))
        );
        let first = asking.question.unwrap();

        // The file in the way changes, so the answer isn't about it any more.
        std::fs::write(&there, "even more precious").unwrap();
        queue.decide(vec![Arc::clone(&first)], Answer::Replace);
        let again = until(&updates, |t| {
            t.state == TransferState::Asking && t.question.as_ref() != Some(&first)
        })
        .await;
        // A second click on the first dialog.
        queue.decide(vec![first], Answer::Replace);
        queue.decide(vec![again.question.unwrap()], Answer::KeepBoth);
        until(&updates, |t| t.state == TransferState::Done).await;
        assert_eq!(
            std::fs::read_to_string(&there).unwrap(),
            "even more precious"
        );
        let copies = std::fs::read_dir(mac.path()).unwrap().flatten();
        assert_eq!(copies.filter(|file| file.path().is_file()).count(), 2);
    });
}

#[test]
fn quitting_waits_for_a_copy_and_the_next_start_continues() {
    with_phone("quitting copy", &["a"], 0, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let (arrived, is_wanted) = mpsc::channel();
        let (go_on, wait) = mpsc::channel();
        let gate = Some((arrived, Mutex::new(wait)));
        let folders = Arc::new(Folders {
            gate,
            ..Folders::default()
        });
        let store = mac.path().join("queue");
        let queue = phone.queue(&store, &folders).await;
        queue.add(phone.to_mac(&["a"], mac.path())).await.unwrap();
        is_wanted.recv().unwrap();

        // The queue is in the middle of something, so the phone mustn't be closed yet.
        let mut quitting = Box::pin(phone.devices.shut_down());
        assert_eq!((&mut quitting).now_or_never(), None);
        assert_eq!((&mut quitting).now_or_never(), None);
        drop(go_on);
        quitting.await;
        assert!(!mac.path().join("a").exists());

        let next = CoreDevices::new();
        let store = store.to_str().unwrap().to_owned();
        let queue = next
            .open_queue(store, Arc::<Folders>::default(), String::new())
            .await
            .unwrap();
        let done = until(&queue.updates(), |t| t.state == TransferState::Done).await;
        assert!(done.device_name.is_some());
        assert!(mac.path().join("a").exists());
        next.shut_down().await;
    });
}

#[test]
fn a_queue_is_used_by_one_app_and_can_be_opened_again() {
    with_phone("two apps", &["a"], 0, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let store = mac.path().join("queue");
        let refusing = Arc::new(Folders {
            refuses: true,
            ..Folders::default()
        });
        let queue = phone.queue(&store, &refusing).await;
        queue.add(phone.to_mac(&["a"], mac.path())).await.unwrap();
        let failed = until(&queue.updates(), |t| t.state == TransferState::Failed).await;
        assert_eq!(failed.error, Some(TransferError::NoAccess));

        let other = CoreDevices::new();
        let text = store.to_str().unwrap().to_owned();
        let opened = other
            .open_queue(text, Arc::<Folders>::default(), String::new())
            .await;
        assert_eq!(opened.err(), Some(QueueOpenError::InUse));
        other.shut_down().await;

        // As after a mistake in the queue. The first one ends.
        let updates = queue.updates();
        let again = phone.queue(&store, &Arc::default()).await;
        while updates.next().await.unwrap().is_some() {}
        let shown = again.updates();
        let failed = until(&shown, |t| t.state == TransferState::Failed).await;
        again.retry(vec![failed.id]);
        until(&shown, |t| t.state == TransferState::Done).await;
    });
}

/// The Mac only passes this on. The core has the tests about photos.
#[test]
fn an_answer_about_the_same_phone_is_remembered_and_taken_back() {
    with_phone("same", &["DCIM/Camera/a.jpg"], 0, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let queue = phone
            .queue(&mac.path().join("queue"), &Arc::default())
            .await;
        let paired = crate::paired_id(vec![7; 16]).unwrap();
        let answer = async || {
            let answers = queue.same_phones().await.unwrap();
            assert!(answers.iter().all(|answer| answer.paired == paired));
            answers.into_iter().next().map(|answer| answer.answer)
        };
        let say = async |answer| {
            let said = queue.set_same_phone(Arc::clone(&paired), answer);
            said.await.unwrap();
        };
        assert!(answer().await.is_none());
        say(SamePhone::Same {
            phone: Arc::clone(&phone.device),
            name: Some("Pixel".into()),
        })
        .await;
        let Some(SamePhone::Same { phone: same, name }) = answer().await else {
            panic!("it isn't remembered");
        };
        assert_eq!(
            (same, name.as_deref()),
            (Arc::clone(&phone.device), Some("Pixel"))
        );
        say(SamePhone::Different).await;
        assert!(matches!(answer().await, Some(SamePhone::Different)));
        say(SamePhone::Open).await;
        assert!(answer().await.is_none());

        // Nobody asks about a phone with a cable, and one that was never imported isn't known.
        let device = Arc::clone(&phone.device);
        let plan = queue.find_new_photos(device, Arc::new(CoreImportStop::new()));
        assert_eq!(plan.await.unwrap().could_be().len(), 0);
        let name = "same".to_owned();
        assert_eq!(queue.known_phones(name.clone()).await.unwrap().len(), 0);
        let device = Arc::clone(&phone.device);
        let plan = queue.find_new_photos(device, Arc::new(CoreImportStop::new()));
        let plan = Arc::new(plan.await.unwrap());
        let into = mac.path().to_str().unwrap().to_owned();
        let updates = queue.updates();
        let import = queue.import_photos(plan, into, false, false);
        import.await.unwrap();
        until(&updates, |t| t.state == TransferState::Done).await;
        // It is remembered a moment after the copy.
        let device = Arc::clone(&phone.device);
        let plan = queue.find_new_photos(device, Arc::new(CoreImportStop::new()));
        assert_eq!(plan.await.unwrap().summary().imported, 1);
        let known = queue.known_phones(name).await.unwrap();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].id, phone.device);
        assert!(
            known[0]
                .last_import
                .is_some_and(|time| time > 1_700_000_000)
        );
        assert!(known[0].newest_photo.is_some());
    });
}

#[test]
fn an_import_copies_what_was_counted_and_remembers_it() {
    let files = ["DCIM/Camera/a.jpg", "DCIM/Camera/b.mp4", "outside.jpg"];
    with_phone("import", &files, 0, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let photos = mac.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        let into = photos.to_str().unwrap().to_owned();
        // The history is next to the folder of the queue.
        let queue = phone
            .queue(&mac.path().join("queue"), &Arc::default())
            .await;
        let find = || {
            let device = Arc::clone(&phone.device);
            queue.find_new_photos(device, Arc::new(CoreImportStop::new()))
        };
        let plan = Arc::new(find().await.unwrap());
        let summary = plan.summary();
        assert_eq!((summary.files, summary.photos, summary.videos), (2, 1, 1));
        assert_eq!((summary.waiting, summary.incomplete_folders), (0, 0));
        assert_eq!((summary.imported, summary.other_files), (0, 0));
        let space = queue.import_space(Arc::clone(&plan), into.clone(), false);
        assert!(space.await.unwrap().available > 0);

        // What arrives after counting is neither copied nor deleted.
        let late = phone.folder.join("DCIM/Camera/late.jpg");
        std::fs::write(&late, "").unwrap();
        let updates = queue.updates();
        queue
            .import_photos(Arc::clone(&plan), into, false, true)
            .await
            .unwrap();
        let mut done = HashSet::new();
        while done.len() < 2 {
            let change = updates.next().await.unwrap().unwrap();
            let finished = change.transfers.into_iter();
            let finished = finished.filter(|t| t.state == TransferState::Done);
            done.extend(finished.map(|t| t.name));
        }
        assert!(photos.join("a.jpg").exists() && photos.join("b.mp4").exists());
        assert!(!phone.folder.join("DCIM/Camera/a.jpg").exists());
        assert!(late.exists() && !photos.join("late.jpg").exists());
        assert!(phone.folder.join("outside.jpg").exists());
        assert!(
            mac.path()
                .join("cc.alwayscompile.ferrycommander-import-history")
                .exists()
        );
        let left = find().await.unwrap().summary();
        assert_eq!((left.files, left.imported), (1, 0));
    });
}

/// The app must not say that everything is imported when nothing ever was.
#[test]
fn a_search_tells_nothing_found_from_nothing_new() {
    with_phone("nothing", &["outside.jpg"], 0, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let into = mac.path().to_str().unwrap().to_owned();
        let queue = phone
            .queue(&mac.path().join("queue"), &Arc::default())
            .await;
        let find = async || {
            let device = Arc::clone(&phone.device);
            let stop = Arc::new(CoreImportStop::new());
            queue.find_new_photos(device, stop).await.unwrap()
        };
        let counts = |plan: CoreImportPlan| {
            let summary = plan.summary();
            (summary.files, summary.imported, summary.other_files)
        };
        // No camera folder, then an empty one.
        assert_eq!(counts(find().await), (0, 0, 0));
        std::fs::create_dir(phone.folder.join("DCIM")).unwrap();
        assert_eq!(counts(find().await), (0, 0, 0));
        std::fs::write(phone.folder.join("DCIM/notes.abc"), "").unwrap();
        assert_eq!(counts(find().await), (0, 0, 1));

        std::fs::write(phone.folder.join("DCIM/a.jpg"), "").unwrap();
        let plan = Arc::new(find().await);
        let updates = queue.updates();
        queue.import_photos(plan, into, false, false).await.unwrap();
        until(&updates, |t| t.state == TransferState::Done).await;
        // Once the queue has remembered it.
        while counts(find().await) != (0, 1, 1) {
            std::thread::yield_now();
        }
    });
}

#[test]
fn a_search_for_new_photos_can_be_stopped_and_ends_when_the_app_quits() {
    with_phone("search", &["DCIM/a.jpg", "b"], 1000, async |phone| {
        let mac = tempfile::tempdir().unwrap();
        let queue = phone
            .queue(&mac.path().join("queue"), &Arc::default())
            .await;
        let stop = Arc::new(CoreImportStop::new());
        stop.stop();
        let stopped = queue.find_new_photos(Arc::clone(&phone.device), stop);
        assert_eq!(stopped.await.err(), Some(ImportFindError::Stopped));

        // The phone does nothing else while it deletes, so the search is still running
        // when the app quits.
        let mut deletion = Box::pin(phone.session.delete(Arc::clone(&phone.storage), path("/b")));
        assert!((&mut deletion).now_or_never().is_none());
        while phone.folder.join("b").exists() {
            std::thread::yield_now();
        }
        let stop = Arc::new(CoreImportStop::new());
        let mut search = Box::pin(queue.find_new_photos(Arc::clone(&phone.device), stop));
        assert!((&mut search).now_or_never().is_none());
        let (found, deleted, ()) = join!(search, deletion, phone.devices.shut_down());
        assert_eq!(found.err(), Some(ImportFindError::Stopped));
        deleted.unwrap();
    });
}

/// Whoever runs the tests may be using a phone with this Mac.
#[test]
fn tests_never_look_at_usb() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let devices = CoreDevices::new();
    let updates = devices.updates().unwrap().unwrap();
    let snapshot = block_on(updates.next()).unwrap().unwrap();
    assert_eq!(snapshot.devices.len(), 0);
    block_on(devices.shut_down());
}

fn source(phone: &Phone, name: &str) -> PreviewSource {
    PreviewSource {
        storage: Arc::clone(&phone.storage),
        path: path(name),
        size: std::fs::metadata(phone.folder.join(&name[1..]))
            .unwrap()
            .len(),
        modified: None,
    }
}

/// With the date that the phone says, as an app passes it on.
async fn listed(phone: &Phone, name: &str) -> PreviewSource {
    let storage = Arc::clone(&phone.storage);
    let listing = phone.session.list(storage, path("/"), wanted()).await;
    let page = listing.unwrap().next_page(wanted()).await.unwrap();
    let mut entries = page.entries.into_iter();
    let entry = entries.find(|entry| entry.name == name[1..]).unwrap();
    PreviewSource {
        modified: entry.modified,
        ..source(phone, name)
    }
}

#[test]
fn a_preview_arrives_and_is_kept_until_the_cache_is_cleared() {
    with_phone("preview", &["a.txt"], 0, async |phone| {
        std::fs::write(phone.folder.join("a.txt"), "hello").unwrap();
        let cache = tempfile::tempdir().unwrap();
        let previews = phone
            .devices
            .previews(cache.path().to_str().unwrap().into());
        let source = listed(phone, "/a.txt").await;
        let session = phone.devices.open(Arc::clone(&phone.device)).await.unwrap();
        let request = previews.request(Arc::new(session), source, PreviewWanted::Best);
        // How many changes are seen depends on who is faster.
        let mut last = request.next().await.unwrap();
        while let Some(next) = request.next().await {
            last = next;
        }
        assert_eq!(last.state, PreviewState::Ready);
        let Some(PreviewContent::File { file }) = last.preview else {
            panic!("{last:?}");
        };
        let shown = file.path().unwrap();
        assert_eq!(std::fs::read(&shown).unwrap(), b"hello");
        previews.clear().await.unwrap();
        assert!(!Path::new(&shown).exists());
    });
}

#[test]
fn quitting_ends_previews() {
    with_phone("preview quitting", &["a", "b.jpg"], 200, async |phone| {
        std::fs::write(phone.folder.join("b.jpg"), "hello").unwrap();
        let cache = tempfile::tempdir().unwrap();
        let folder = cache.path().to_str().unwrap().to_owned();
        let previews = phone.devices.previews(folder.clone());
        let source = listed(phone, "/b.jpg").await;
        let id = Arc::clone(&phone.device);
        let session = Arc::new(phone.devices.open(id).await.unwrap());
        // The phone is busy with this.
        let mut delete = Box::pin(phone.session.delete(Arc::clone(&phone.storage), path("/a")));
        assert_eq!((&mut delete).now_or_never(), None);
        let request = |previews: &CorePreviews| {
            previews.request(Arc::clone(&session), source.clone(), PreviewWanted::Best)
        };
        let waiting = request(&previews);
        waiting.next().await.unwrap();
        phone.devices.shut_down().await;
        assert!(waiting.next().await.is_none());
        assert!(
            request(&phone.devices.previews(folder))
                .next()
                .await
                .is_none()
        );
        assert!(previews.clear().await.is_err());
        assert_eq!(delete.now_or_never(), Some(Ok(())));
    });
}

#[test]
fn a_storage_is_read_and_can_be_let_go_at_any_time() {
    let files = ["DCIM/a.jpg", "Download/b.pdf", "Download/c.apk"];
    with_phone("usage", &files, 0, async |phone| {
        std::fs::write(phone.folder.join("Download/b.pdf"), [0; 500]).unwrap();
        let usage = CoreUsage::new(Arc::clone(&phone.storage));
        // The first one comes at once.
        let first = usage.next().now_or_never().flatten().unwrap();
        assert_eq!((first.state, first.size), (UsageState::Paused, 0));
        assert!(usage.next().now_or_never().is_none());

        let session = phone.devices.open(Arc::clone(&phone.device)).await;
        usage.read(Arc::new(session.unwrap()));
        let read = loop {
            let snapshot = usage.next().await.unwrap();
            if snapshot.state == UsageState::Complete {
                break snapshot;
            }
        };
        assert_eq!((read.size, read.unreadable), (500, 0));
        let filter = |file_type| UsageFilter {
            file_type,
            at_least: 0,
            unchanged_since: None,
            place: None,
            name: String::new(),
        };
        let documents = usage.files(filter(Some(FileType::Document)), 10);
        assert_eq!((documents.count, documents.size), (1, 500));
        assert_eq!(documents.files[0].path, path("/Download/b.pdf"));
        let largest = usage.files(filter(None), 1);
        assert_eq!((largest.files.len(), largest.count), (1, 3));

        usage.forget(vec![path("/Download/b.pdf")]);
        assert_eq!(usage.next().await.unwrap().size, 0);
        // Whoever waits is let go.
        let (end, ()) = join!(usage.next(), async { usage.cancel() });
        assert_eq!(end, None);
        assert_eq!(usage.next().await, None);
    });
}
