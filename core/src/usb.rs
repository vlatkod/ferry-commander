// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Devices connected over USB, through `mtp-rs`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use mtp_rs::mtp::HotplugEvent;
use mtp_rs::{
    ByteRange, DEFAULT_CANCEL_TIMEOUT, DownloadPacing, FileDownload, ListingItem, MtpDevice,
    MtpDeviceInfo, ObjectHandle, ObjectListing, StorageType, UsbSpeed,
};

use crate::transport::{
    Address, BoxFuture, Change, Changes, Connection, Contents, Discovered, Item, Items, ObjectId,
    Part, SendError, Transport, Upload,
};
use crate::{
    ConnectedBy, DateTime, DeviceId, Entry, EntryKind, Error, FoundDevice, Storage, StorageId,
};

mod change;
mod upload;

// `bus` is all that finds and opens devices. A build for tests gets the one that has no
// code for USB.
#[cfg(not(feature = "stand-ins"))]
mod bus;
#[cfg(feature = "stand-ins")]
pub(crate) mod virtual_bus;
#[cfg(feature = "stand-ins")]
use virtual_bus as bus;

/// Connects over USB.
#[derive(Default)]
pub(crate) struct Usb {
    last: Mutex<Last>,
    /// Listings started so far.
    listings: AtomicU64,
}

#[derive(Default)]
struct Last {
    /// The devices found last time, by address.
    devices: HashMap<u64, Identity>,
    /// The number of that listing.
    listing: u64,
}

#[derive(Clone)]
struct Identity {
    /// What the device says about itself, if it has a serial number.
    key: Option<String>,
    id: DeviceId,
    /// See [`Connection::is_fast`].
    is_fast: bool,
}

impl Transport for Usb {
    fn way(&self) -> ConnectedBy {
        ConnectedBy::Cable
    }

    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        Box::pin(async {
            let listing = self.listings.fetch_add(1, Ordering::Relaxed) + 1;
            // This also opens every USB device that doesn't say what it is, such as
            // some keyboards and hubs, so it must not be done all the time. It can
            // take a while, so nothing is locked yet.
            let found = bus::list_devices().map_err(|error| Error::Discovery {
                detail: error.to_string(),
            })?;
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(last.identify(listing, &found))
        })
    }

    fn changes(&self) -> Option<Changes> {
        let changes = bus::watch_devices()?.map(|event| match event {
            HotplugEvent::Arrived(_) => Change::Arrived,
            HotplugEvent::Left(info) => Change::Left(Address::Cable(info.location_id)),
        });
        Some(Box::pin(changes))
    }

    fn connect(&self, address: Address) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        Box::pin(async move {
            let address = address.port().ok_or(Error::Disconnected)?;
            let device = bus::open_device(address).await.map_err(from_mtp)?;
            let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            let is_fast = last.devices.get(&address).is_some_and(|last| last.is_fast);
            Ok(Box::new(UsbConnection::from(Opened {
                device,
                storages: HashMap::new(),
                is_fast,
            })) as Box<dyn Connection>)
        })
    }
}

impl Last {
    fn identify(&mut self, listing: u64, found: &[MtpDeviceInfo]) -> Vec<Discovered> {
        if listing > self.listing {
            self.listing = listing;
            identify(found, &mut self.devices)
        } else {
            // A newer listing was faster. This one must not overwrite it.
            identify(found, &mut self.devices.clone())
        }
    }
}

/// Gives each device its ID, and remembers them in `last` for the next time.
fn identify(found: &[MtpDeviceInfo], last: &mut HashMap<u64, Identity>) -> Vec<Discovered> {
    let keys: Vec<_> = found
        .iter()
        // The product ID is left out because phones change it with the USB mode.
        .map(|info| match info.serial_number.as_deref() {
            Some(serial) if !serial.is_empty() => Some(format!("{:04x}:{serial}", info.vendor_id)),
            _ => None,
        })
        .collect();
    let identify = |info: &MtpDeviceInfo, key: &Option<String>| {
        // Sessions and transfers know a device by its ID, so it must not change
        // while the device stays connected. The key makes sure it is the same one.
        if let Some(known) = last.get(&info.location_id)
            && known.key == *key
        {
            return known.id.clone();
        }
        // Some makers give every phone the same serial number. Two of those must
        // not be taken for one phone, so they are told apart by their USB ports.
        let is_unique = keys.iter().filter(|other| *other == key).count() == 1;
        match key {
            Some(key) if is_unique => DeviceId::new(key.clone()),
            _ => DeviceId::at_port(info.location_id),
        }
    };
    let identities: Vec<_> = std::iter::zip(found, &keys)
        .map(|(info, key)| Identity {
            key: key.clone(),
            id: identify(info, key),
            is_fast: matches!(info.speed, Some(UsbSpeed::Super | UsbSpeed::SuperPlus)),
        })
        .collect();

    let addresses = found.iter().map(|info| info.location_id);
    *last = addresses.zip(identities.iter().cloned()).collect();
    std::iter::zip(found, identities)
        .map(|(info, identity)| Discovered {
            device: FoundDevice {
                id: identity.id,
                name: info.product.clone().filter(|name| !name.trim().is_empty()),
            },
            address: Address::Cable(info.location_id),
            absent: None,
        })
        .collect()
}

/// Empty once the device has been released.
struct UsbConnection {
    opened: Mutex<Option<Opened>>,
    /// How many players read from the device.
    players: Arc<AtomicUsize>,
}

impl From<Opened> for UsbConnection {
    fn from(opened: Opened) -> Self {
        Self {
            opened: Mutex::new(Some(opened)),
            players: Arc::default(),
        }
    }
}

/// Measures how fast bytes arrive. The first ones only start the clock: before them, `mtp-rs`
/// waits until the device is free.
#[derive(Default)]
struct Stopwatch {
    start: Option<Instant>,
    timed: Option<(u64, Duration)>,
}

impl Stopwatch {
    fn arrived(&mut self, bytes: usize, now: Instant) {
        if let Some(start) = self.start {
            let before = self.timed.map_or(0, |(bytes, _)| bytes);
            self.timed = Some((before + bytes as u64, now.saturating_duration_since(start)));
        } else {
            self.start = Some(now);
        }
    }

    fn timed(&self) -> Option<(u64, Duration)> {
        self.timed
    }
}

struct Opened {
    device: MtpDevice,
    /// Kept because looking up a storage costs a request each time.
    storages: HashMap<StorageId, Arc<mtp_rs::Storage>>,
    is_fast: bool,
}

impl UsbConnection {
    fn opened(&self) -> MutexGuard<'_, Option<Opened>> {
        self.opened.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn device(&self) -> Result<MtpDevice, Error> {
        match &*self.opened() {
            Some(opened) => Ok(opened.device.clone()),
            None => Err(Error::Disconnected),
        }
    }

    async fn storage(&self, id: StorageId) -> Result<Arc<mtp_rs::Storage>, Error> {
        let known = self
            .opened()
            .as_ref()
            .and_then(|opened| opened.storages.get(&id).cloned());
        if let Some(storage) = known {
            return Ok(storage);
        }
        let storage = self.device()?.storage(mtp_rs::StorageId(id.0)).await;
        let storage = Arc::new(storage.map_err(from_mtp)?);
        if let Some(opened) = &mut *self.opened() {
            opened.storages.insert(id, Arc::clone(&storage));
        }
        Ok(storage)
    }
}

impl Connection for UsbConnection {
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>> {
        Box::pin(async {
            let found = self.device()?.storages().await.map_err(from_mtp)?;
            let storages = found.iter().map(storage).collect();
            if let Some(opened) = &mut *self.opened() {
                opened.storages = found
                    .into_iter()
                    .map(|storage| (StorageId(storage.id().0), Arc::new(storage)))
                    .collect();
            }
            Ok(storages)
        })
    }

    fn list(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>> {
        Box::pin(async move {
            let storage = self.storage(storage).await?;
            let listing = storage
                .list_objects_stream(folder.map(|folder| ObjectHandle(folder.0)))
                .await
                .map_err(from_mtp)?;
            Ok(Box::new(UsbItems {
                listing,
                is_empty: true,
            }) as Box<dyn Items>)
        })
    }

    fn child(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Entry>, Error>> {
        Box::pin(async move {
            let device_storage = self.storage(storage).await?;
            let info = device_storage
                .get_object_info(ObjectHandle(object.0))
                .await
                .map_err(from_mtp)?;
            let is_there = info.storage_id.0 == storage.0
                && match folder {
                    Some(folder) => info.parent.0 == folder.0,
                    // Some devices give the storage as the parent at the top.
                    None => {
                        [ObjectHandle::ROOT, ObjectHandle::ALL].contains(&info.parent)
                            || info.parent.0 == storage.0
                    }
                };
            Ok(is_there.then(|| entry(info)))
        })
    }

    fn read(
        &self,
        storage: StorageId,
        file: ObjectId,
        size: u64,
        from: u64,
    ) -> BoxFuture<'_, Result<Option<Box<dyn Contents>>, Error>> {
        Box::pin(async move {
            // A device without partial reads refuses. One with only the old kind
            // can't start past 4 GiB.
            let device = self.device()?;
            if from > 0 && !device.capabilities().supports_partial_download {
                return Ok(None);
            }
            let storage = self.storage(storage).await?;
            let file = ObjectHandle(file.0);
            // `mtp-rs` also returns this size when a larger file's real size can't
            // be read. The copy would then end too early and still look complete.
            if size == UNKNOWN_SIZE {
                let beyond = storage.read_range(file, UNKNOWN_SIZE, 1).await;
                if !beyond.is_ok_and(|bytes| bytes.is_empty()) {
                    return Err(Error::Device {
                        detail: "the device doesn't tell the size of this large file".into(),
                    });
                }
            }
            let download = match storage.download(file, ByteRange::From(from)).await {
                Err(mtp_rs::Error::Unsupported | mtp_rs::Error::InvalidData { .. }) if from > 0 => {
                    return Ok(None);
                }
                download => download.map_err(from_mtp)?,
            };
            Ok(Some(Box::new(UsbContents {
                download,
                storage,
                file,
                players: Arc::clone(&self.players),
                is_sharing: false,
            }) as Box<dyn Contents>))
        })
    }

    fn thumbnail(
        &self,
        storage: StorageId,
        file: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async move {
            if !self.device()?.capabilities().supports_thumbnails {
                return Ok(None);
            }
            let storage = self.storage(storage).await?;
            // `mtp-rs` keeps the whole answer in memory, however long the phone says it is.
            match storage.thumbnail(ObjectHandle(file.0)).await {
                Ok(bytes) => Ok(Some(bytes)),
                // Phones have no common way to say that there is no thumbnail. The second is
                // a code that `mtp-rs` has no name for, such as "no thumbnail" itself or the
                // "general error" of Android.
                Err(mtp_rs::Error::Unsupported | mtp_rs::Error::Other { .. }) => Ok(None),
                Err(error) => Err(from_mtp(error)),
            }
        })
    }

    fn read_part(
        &self,
        storage: StorageId,
        file: ObjectId,
        from: u64,
        len: u32,
    ) -> BoxFuture<'_, Result<Option<Part>, Error>> {
        Box::pin(async move {
            if !self.device()?.capabilities().supports_partial_download {
                return Ok(None);
            }
            let storage = self.storage(storage).await?;
            let range = ByteRange::Range {
                offset: from,
                len: u64::from(len),
            };
            // One window, so that it is one request. `mtp-rs` ends it if the phone sends more.
            let pacing = DownloadPacing::FixedWindow(len);
            let download = storage.download_with_pacing(ObjectHandle(file.0), range, pacing);
            let mut download = match download.await {
                Err(mtp_rs::Error::Unsupported) => return Ok(None),
                // It ends before `from` now.
                Err(mtp_rs::Error::InvalidData { .. }) => return Err(Error::Changed),
                download => download.map_err(from_mtp)?,
            };
            let mut bytes = Vec::new();
            let mut watch = Stopwatch::default();
            while let Some(chunk) = download.next_chunk().await {
                let chunk = chunk.map_err(from_mtp)?;
                watch.arrived(chunk.len(), Instant::now());
                bytes.extend_from_slice(&chunk);
            }
            Ok(Some(Part {
                bytes,
                size: download.size(),
                modified: download.modified().map(date),
                timed: watch.timed(),
            }))
        })
    }

    fn set_playing(&self, is_playing: bool) {
        if is_playing {
            self.players.fetch_add(1, Ordering::AcqRel);
        } else {
            self.players.fetch_sub(1, Ordering::AcqRel);
        }
    }

    fn is_fast(&self) -> bool {
        self.opened().as_ref().is_some_and(|opened| opened.is_fast)
    }

    fn send<'a>(
        &'a self,
        storage: StorageId,
        folder: Option<ObjectId>,
        name: &'a str,
        size: u64,
        modified: Option<DateTime>,
    ) -> BoxFuture<'a, Result<Box<dyn Upload>, SendError>> {
        Box::pin(async move {
            let storage = self.storage(storage).await?;
            upload::start(&storage, folder, name, size, modified).await
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            let opened = self.opened().take();
            if let Some(opened) = opened {
                // A courtesy to the phone. Dropping the device releases it anyway.
                let _ = opened.device.close().await;
            }
        })
    }

    fn release(&self) {
        self.opened().take();
    }
}

/// The largest size that the standard file description can hold.
const UNKNOWN_SIZE: u64 = u32::MAX as u64;

/// `mtp-rs` reads a file in parts of about two seconds each, and lets other
/// requests have their turn in between.
struct UsbContents {
    download: FileDownload,
    storage: Arc<mtp_rs::Storage>,
    file: ObjectHandle,
    players: Arc<AtomicUsize>,
    /// The parts are short, because a video plays.
    is_sharing: bool,
}

/// How long one part of a file takes while a video plays. Shorter ones would make the copy
/// slower than necessary: each costs about 20 ms.
const WHILE_PLAYING: Duration = Duration::from_millis(500);

impl UsbContents {
    /// Goes on with longer or shorter parts, after a player was opened or closed. The length
    /// can only be chosen at the start, so this starts again where it was.
    ///
    /// A copy must never fail because of a player. If there is any problem, the download goes
    /// on as it was, and reports what is really wrong.
    async fn change_pace(&mut self) {
        let is_sharing = self.players.load(Ordering::Acquire) > 0;
        let rest = self.download.offset();
        let is_between =
            !self.download.holds_session() && (1..self.download.size()).contains(&rest);
        if is_sharing == self.is_sharing || !is_between {
            return;
        }
        self.is_sharing = is_sharing;
        let pacing = if is_sharing {
            DownloadPacing::MaxCancelDelay(WHILE_PLAYING)
        } else {
            DownloadPacing::default()
        };
        let from = ByteRange::From(rest);
        let next = self.storage.download_with_pacing(self.file, from, pacing);
        if let Ok(next) = next.await
            && next.size() == self.download.size()
            && next.modified() == self.download.modified()
        {
            self.download = next;
        }
    }
}

impl Contents for UsbContents {
    fn size(&self) -> u64 {
        self.download.size()
    }

    fn modified(&self) -> Option<DateTime> {
        self.download.modified().map(date)
    }

    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, Error>>> {
        Box::pin(async {
            self.change_pace().await;
            let chunk = self.download.next_chunk().await?;
            Some(chunk.map(Into::into).map_err(from_mtp))
        })
    }

    fn stop(&mut self) -> BoxFuture<'_, Result<(), Error>> {
        // On Android this reads the current part to its end, because the usual way
        // to cancel makes some phones stop answering.
        Box::pin(async {
            self.download
                .cancel(DEFAULT_CANCEL_TIMEOUT)
                .await
                .map_err(from_mtp)
        })
    }
}

struct UsbItems {
    listing: ObjectListing,
    /// Whether nothing was returned yet, not even an unreadable item.
    is_empty: bool,
}

impl Items for UsbItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async {
            let Some(item) = self.listing.next().await else {
                return check_end(self.listing.total(), self.is_empty)
                    .err()
                    .map(Err);
            };
            self.is_empty = false;
            Some(match item {
                Ok(ListingItem::Object(object)) => {
                    Ok(Item::Known(ObjectId(object.handle.0), entry(object)))
                }
                // The second case is a file that was deleted, or got a new ID,
                // after the folder's IDs were read. The rest can still be read.
                Ok(ListingItem::Skipped(_)) | Err(mtp_rs::Error::StaleHandle) => {
                    Ok(Item::Unreadable)
                }
                Err(error) => Err(from_mtp(error)),
            })
        })
    }
}

/// `mtp-rs` leaves out objects that say they are in another folder. If that was
/// all of them, the folder isn't empty, the device just contradicts itself.
fn check_end(total: usize, is_empty: bool) -> Result<(), Error> {
    if is_empty && total > 0 {
        return Err(Error::Device {
            detail: format!("none of the {total} items in a folder say they are in it"),
        });
    }
    Ok(())
}

fn storage(storage: &mtp_rs::Storage) -> Storage {
    let info = storage.info();
    Storage {
        id: StorageId(storage.id().0),
        name: info.description.clone(),
        removable: is_removable(info.storage_type),
        capacity: info.total_capacity,
        free: info.free_space,
    }
}

fn is_removable(kind: StorageType) -> bool {
    matches!(kind, StorageType::RemovableRam | StorageType::RemovableRom)
}

fn entry(object: mtp_rs::ObjectInfo) -> Entry {
    Entry {
        kind: if object.is_folder() {
            EntryKind::Folder
        } else {
            EntryKind::File { size: object.size }
        },
        modified: object.modified.map(date),
        name: object.filename,
    }
}

fn date(date: mtp_rs::DateTime) -> DateTime {
    DateTime {
        year: date.year,
        month: date.month,
        day: date.day,
        hour: date.hour,
        minute: date.minute,
        second: date.second,
        utc_offset_minutes: date.offset.map(mtp_rs::mtp::UtcOffset::minutes),
    }
}

fn from_mtp(error: mtp_rs::Error) -> Error {
    use mtp_rs::Error as Mtp;

    match error {
        // After a reset the phone is still there, but its session is gone too.
        Mtp::Disconnected | Mtp::NoDevice | Mtp::DeviceReset => Error::Disconnected,
        Mtp::ExclusiveAccess => Error::InUse,
        Mtp::Busy => Error::NotReady,
        Mtp::AccessDenied => Error::AccessDenied,
        Mtp::NotFound => Error::NotFound,
        Mtp::StaleHandle => Error::Changed,
        other => Error::Device {
            detail: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use futures_executor::block_on;
    use futures_util::FutureExt;
    use mtp_rs::virtual_device::{
        VirtualDeviceConfig, VirtualStorageConfig, force_object_info_error,
    };

    use super::virtual_bus::{register_virtual_device, unregister_virtual_device};
    use super::*;
    use crate::{DevicePath, MacFolder, OnConflict, Progress, PullRequest, Session, Stop};

    #[test]
    fn waiting_for_others_does_not_count_as_slow() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut watch = Stopwatch::default();
        assert_eq!(watch.timed(), None);
        // Two seconds of a copy, which nobody can tell from a slow device.
        watch.arrived(1000, start + ms(2000));
        assert_eq!(watch.timed(), None);
        watch.arrived(2000, start + ms(2010));
        watch.arrived(3000, start + ms(2030));
        assert_eq!(watch.timed(), Some((5000, ms(30))));
    }

    #[test]
    fn device_problems_keep_their_meaning() {
        assert_eq!(from_mtp(mtp_rs::Error::ExclusiveAccess), Error::InUse);
        assert_eq!(from_mtp(mtp_rs::Error::Busy), Error::NotReady);
        assert_eq!(from_mtp(mtp_rs::Error::DeviceReset), Error::Disconnected);
    }

    #[test]
    fn an_sd_card_is_removable() {
        assert!(is_removable(StorageType::RemovableRam));
        assert!(!is_removable(StorageType::FixedRam));
    }

    #[test]
    fn a_folder_whose_items_were_all_left_out_is_not_empty() {
        assert_eq!(check_end(0, true), Ok(()));
        assert_eq!(check_end(3, false), Ok(()));
        assert!(check_end(3, true).is_err());
    }

    fn found(serial: &str) -> MtpDeviceInfo {
        let info = register_virtual_device(&VirtualDeviceConfig {
            serial: serial.into(),
            ..Default::default()
        });
        unregister_virtual_device(info.location_id);
        info
    }

    fn ids(found: &[MtpDeviceInfo], last: &mut HashMap<u64, Identity>) -> Vec<DeviceId> {
        let found = identify(found, last);
        found.into_iter().map(|found| found.device.id).collect()
    }

    #[test]
    fn phones_with_the_same_serial_number_are_told_apart() {
        let found = ["same", "other", "same", ""].map(found);
        let ids = ids(&found, &mut HashMap::new());
        assert_ne!(ids[0], ids[2]);
        assert_ne!(ids[0], ids[3]);
        assert_eq!(ids[1], DeviceId::new("ffff:other".into()));
    }

    #[test]
    fn a_phone_keeps_its_id_while_it_stays_connected() {
        let [first, second] = ["same", "same"].map(found);
        let mut last = HashMap::new();
        let alone = ids(std::slice::from_ref(&first), &mut last);
        let both = ids(&[first.clone(), second.clone()], &mut last);
        assert_eq!(both[0], alone[0]);
        assert_ne!(both[1], alone[0]);
        assert_eq!(ids(std::slice::from_ref(&second), &mut last), both[1..]);

        // Another phone in the same port is not the same phone.
        let mut other = found("other");
        other.location_id = second.location_id;
        assert_ne!(ids(&[other], &mut last), both[1..]);
    }

    #[test]
    fn a_listing_that_ends_late_does_not_change_any_id() {
        let [first, second] = ["same", "same"].map(found);
        let mut last = Last::default();
        let id = |found: &[Discovered]| found.last().unwrap().device.id.clone();
        let alone = id(&last.identify(1, std::slice::from_ref(&second)));
        last.identify(3, &[first.clone(), second.clone()]);
        last.identify(2, std::slice::from_ref(&first));
        assert_eq!(id(&last.identify(4, &[first, second])), alone);
    }

    fn two_files() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a"), "").unwrap();
        std::fs::write(folder.path().join("b"), "").unwrap();
        folder
    }

    fn phone(serial: &str, folder: &Path) -> MtpDeviceInfo {
        register_virtual_device(&VirtualDeviceConfig {
            serial: serial.into(),
            storages: vec![VirtualStorageConfig {
                description: "Internal".into(),
                capacity: 1,
                backing_dir: folder.into(),
                read_only: false,
            }],
            watch_backing_dirs: false,
            long_operation_answer_delay: Duration::from_millis(50),
            ..Default::default()
        })
    }

    #[test]
    fn a_dropped_page_does_not_block_the_phone() {
        let folder = two_files();
        let info = phone("usb-dropped", folder.path());
        let (done, answer) = std::sync::mpsc::channel();
        // On its own thread, so that a blocked phone fails the test instead of
        // stopping it for ever.
        std::thread::spawn(move || {
            block_on(async {
                let device = bus::open_device(info.location_id).await.unwrap();
                let direct = device.storages().await.unwrap().remove(0);
                let objects = direct.list_objects(None).await.unwrap();
                let session = Arc::new(Session::new(
                    DeviceId::new("usb-dropped".into()),
                    Some(Address::Cable(info.location_id)),
                    Box::new(UsbConnection::from(Opened {
                        device,
                        storages: HashMap::new(),
                        is_fast: false,
                    })),
                ));
                let storage = StorageId(direct.id().0);
                let root = DevicePath::new("/").unwrap();
                let mut listing = session.list(storage, &root).await.unwrap();

                // The phone still owes an answer to this, so the page has to wait.
                let delete = direct.delete(objects[1].handle);
                assert!(delete.now_or_never().is_none());
                assert_eq!(listing.next_page().now_or_never(), None);

                let storages = session.storages().await;
                let page = listing.next_page().await;
                done.send((storages.is_ok(), page)).unwrap();
            });
        });
        let answer = answer.recv_timeout(Duration::from_secs(10));
        assert_eq!(answer, Ok((true, Err(Error::Changed))));
        unregister_virtual_device(info.location_id);
    }

    #[test]
    fn a_build_for_tests_opens_nothing_but_virtual_phones() {
        let folder = two_files();
        let info = phone("usb-only-virtual", folder.path());
        let connect = |address| block_on(Usb::default().connect(Address::Cable(address))).map(drop);
        assert_eq!(connect(info.location_id), Ok(()));
        // Also not one that was unplugged since it was listed.
        unregister_virtual_device(info.location_id);
        for address in [info.location_id, 0x0100_0000] {
            assert_eq!(connect(address), Err(Error::Disconnected));
        }
        assert!(Usb::default().changes().is_none());
    }

    #[test]
    fn moved_and_vanished_files_are_noticed() {
        let folder = two_files();
        let info = phone("usb-vanish", folder.path());
        block_on(async {
            let connection = Usb::default()
                .connect(Address::Cable(info.location_id))
                .await
                .unwrap();
            let storages = connection.storages().await.unwrap();
            assert!(!storages[0].removable);
            let storage = storages[0].id;
            let mut items = connection.list(storage, None).await.unwrap();
            let Some(Ok(Item::Known(first, _))) = items.next().await else {
                panic!("expected a file");
            };

            let here = connection.child(storage, None, first).await.unwrap();
            assert!(here.is_some());
            let elsewhere = connection.child(storage, Some(ObjectId(12345)), first);
            assert_eq!(elsewhere.await, Ok(None));

            // 0x2009 is Invalid_ObjectHandle.
            let handle = ObjectHandle(first.0);
            assert!(force_object_info_error("usb-vanish", handle, Some(0x2009)));
            let mut items = connection.list(storage, None).await.unwrap();
            let mut results = Vec::new();
            while let Some(item) = items.next().await {
                results.push(item.unwrap());
            }
            let unreadable = |item: &&Item| matches!(item, Item::Unreadable);
            assert_eq!(results.len(), 2);
            assert_eq!(results.iter().filter(unreadable).count(), 1);

            let child = connection.child(storage, None, first).await;
            assert_eq!(child, Err(Error::Changed));
        });
        unregister_virtual_device(info.location_id);
    }

    #[test]
    fn the_phone_answers_after_a_stopped_and_after_a_dropped_read() {
        let folder = tempfile::tempdir().unwrap();
        let contents: Vec<u8> = (0..3_000_000_u32).flat_map(u32::to_le_bytes).collect();
        std::fs::write(folder.path().join("a"), &contents).unwrap();
        let info = phone("usb-read", folder.path());
        let (done, answer) = std::sync::mpsc::channel();
        // On its own thread, for the same reason as above.
        std::thread::spawn(move || {
            block_on(async {
                let connection = Usb::default()
                    .connect(Address::Cable(info.location_id))
                    .await
                    .unwrap();
                let storage = connection.storages().await.unwrap()[0].id;
                let mut items = connection.list(storage, None).await.unwrap();
                let Some(Ok(Item::Known(file, _))) = items.next().await else {
                    panic!("expected a file");
                };
                drop(items);
                let size = contents.len() as u64;
                for is_stopped in [true, false] {
                    let reader = connection.read(storage, file, size, 0).await.unwrap();
                    let mut reader = reader.unwrap();
                    let first = reader.next().await.unwrap().unwrap();
                    assert!(contents.starts_with(&first));
                    // The rest of the first part is still on its way.
                    if is_stopped {
                        reader.stop().await.unwrap();
                    } else {
                        drop(reader);
                    }
                    assert!(connection.storages().await.is_ok());

                    // Later bytes are not mixed up with the ones left over.
                    let from = first.len() as u64;
                    let reader = connection.read(storage, file, size, from).await.unwrap();
                    let mut reader = reader.unwrap();
                    let mut rest = Vec::new();
                    while let Some(chunk) = reader.next().await {
                        rest.extend(chunk.unwrap());
                    }
                    assert!(rest == contents[first.len()..]);
                }
                done.send(()).unwrap();
            });
        });
        assert_eq!(answer.recv_timeout(Duration::from_secs(20)), Ok(()));
        unregister_virtual_device(info.location_id);
    }

    #[test]
    fn a_dropped_copy_that_waits_for_the_phone_does_not_block_it() {
        let folder = two_files();
        let mac = tempfile::tempdir().unwrap();
        let info = phone("usb-dropped-copy", folder.path());
        let (done, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            block_on(async {
                let device = bus::open_device(info.location_id).await.unwrap();
                let direct = device.storages().await.unwrap().remove(0);
                let objects = direct.list_objects(None).await.unwrap();
                let kept = objects
                    .iter()
                    .find(|object| object.filename == "a")
                    .unwrap();
                let deleted = objects
                    .iter()
                    .find(|object| object.filename == "b")
                    .unwrap();
                let session = Arc::new(Session::new(
                    DeviceId::new("usb-dropped-copy".into()),
                    Some(Address::Cable(info.location_id)),
                    Box::new(UsbConnection::from(Opened {
                        device,
                        storages: HashMap::new(),
                        is_fast: false,
                    })),
                ));
                let path = DevicePath::new("/").unwrap().child(&kept.filename).unwrap();
                let destination = MacFolder::open(mac.path()).unwrap();
                let request = PullRequest {
                    storage: StorageId(direct.id().0),
                    path: &path,
                    into: &destination,
                    on_conflict: OnConflict::Skip,
                };
                let (stop, mut progress) = (Stop::new(), |_: Progress| {});

                // The phone still owes an answer to this, so the copy has to wait.
                assert!(direct.delete(deleted.handle).now_or_never().is_none());
                let pull = session.pull(request, &stop, &mut progress);
                assert!(pull.now_or_never().is_none());
                assert_eq!(std::fs::read_dir(mac.path()).unwrap().count(), 0);

                let report = session.pull(request, &stop, &mut progress).await;
                done.send(report.unwrap().is_complete()).unwrap();
            });
        });
        assert_eq!(answer.recv_timeout(Duration::from_secs(20)), Ok(true));
        unregister_virtual_device(info.location_id);
    }

    #[test]
    fn a_large_file_must_have_a_known_size() {
        let folder = tempfile::tempdir().unwrap();
        let create = |name: &str, size: u64| {
            let file = std::fs::File::create(folder.path().join(name)).unwrap();
            file.set_len(size).unwrap();
        };
        create("exact", UNKNOWN_SIZE);
        create("larger", UNKNOWN_SIZE + 1);
        let info = phone("usb-size", folder.path());
        block_on(async {
            let connection = Usb::default()
                .connect(Address::Cable(info.location_id))
                .await
                .unwrap();
            let storage = connection.storages().await.unwrap()[0].id;
            let mut items = connection.list(storage, None).await.unwrap();
            while let Some(item) = items.next().await {
                let Ok(Item::Known(file, entry)) = item else {
                    panic!("expected a file");
                };
                // As a phone would say that can't tell more than this.
                let reader = connection.read(storage, file, UNKNOWN_SIZE, 0).await;
                assert_eq!(reader.is_ok(), entry.name == "exact");
            }
        });
        unregister_virtual_device(info.location_id);
    }
}
