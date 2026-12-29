// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finds the phone, and reads from it what the core can't read yet.
//!
//! [`Reader`] uses `mtp-rs` directly, in the same way as the core does. It never changes
//! anything on the phone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ferry_core::{DeviceId, DeviceManager, Session};
#[cfg(any(test, feature = "virtual-phone"))]
use ferry_core::{list_virtual_devices as list_devices, open_virtual_device as open_device};
use futures_executor::block_on;
use mtp_rs::{ByteRange, DEFAULT_CANCEL_TIMEOUT, MtpDevice, MtpDeviceInfo, ObjectHandle, UsbSpeed};

use crate::code::Code;
use crate::interrupt::Interrupt;
use crate::pattern;

/// The vendor number of the virtual phone. No real device can have it.
const VIRTUAL_VENDOR: u16 = 0xffff;

/// What tells the phone apart from others. Contains the serial number, so it can't be
/// printed.
#[derive(Clone)]
pub struct Identity {
    pub vendor: u16,
    pub serial: Option<String>,
    /// The name in the USB description.
    pub name: String,
    pub id: DeviceId,
    pub speed: Option<&'static str>,
}

impl Identity {
    pub fn is_virtual(&self) -> bool {
        self.vendor == VIRTUAL_VENDOR
    }

    fn is(&self, info: &MtpDeviceInfo) -> bool {
        self.vendor == info.vendor_id
            && match serial(info) {
                None => self.serial.is_none() && Some(&self.name) == info.product.as_ref(),
                serial => self.serial == serial,
            }
    }
}

#[cfg(test)]
impl Identity {
    pub fn for_tests(vendor: u16, serial: Option<&str>, name: &str) -> Self {
        use ferry_core::{register_virtual_device, unregister_virtual_device};
        use mtp_rs::virtual_device::VirtualDeviceConfig;
        // Only the core can make an ID.
        let info = register_virtual_device(&VirtualDeviceConfig {
            model: "For An Identity".into(),
            serial: format!("identity-{name}"),
            ..Default::default()
        });
        let found = block_on(DeviceManager::for_virtual_phones().discover()).unwrap();
        unregister_virtual_device(info.location_id);
        let found = found
            .into_iter()
            .find(|found| found.name.as_deref() == Some("For An Identity"));
        Self {
            vendor,
            serial: serial.map(Into::into),
            name: name.into(),
            id: found.unwrap().id,
            speed: None,
        }
    }
}

fn serial(info: &MtpDeviceInfo) -> Option<String> {
    info.serial_number
        .clone()
        .filter(|serial| !serial.is_empty())
}

/// Which phones may be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    Real,
    /// Only the virtual phone with this name.
    #[cfg(any(test, feature = "virtual-phone"))]
    Virtual(String),
}

impl Which {
    fn allows(&self, info: &MtpDeviceInfo) -> bool {
        match self {
            Self::Real => info.vendor_id != VIRTUAL_VENDOR,
            #[cfg(any(test, feature = "virtual-phone"))]
            Self::Virtual(name) => {
                info.vendor_id == VIRTUAL_VENDOR && info.product.as_ref() == Some(name)
            }
        }
    }
}

/// Finds and opens phones in the core. For a real phone, this panics in a build with the
/// virtual one: that never looks at USB.
pub fn manager(which: &Which) -> DeviceManager {
    match which {
        Which::Real => DeviceManager::new(),
        #[cfg(any(test, feature = "virtual-phone"))]
        Which::Virtual(_) => DeviceManager::for_virtual_phones(),
    }
}

/// With [`open_device`] all that looks at USB, apart from the core. A build with the virtual
/// phone has two functions of the core instead that only know virtual phones.
#[cfg(not(any(test, feature = "virtual-phone")))]
#[expect(clippy::disallowed_methods, reason = "this may look at USB")]
fn list_devices() -> Result<Vec<MtpDeviceInfo>, mtp_rs::Error> {
    MtpDevice::list_devices()
}

#[cfg(not(any(test, feature = "virtual-phone")))]
#[expect(clippy::disallowed_methods, reason = "this may look at USB")]
async fn open_device(location: u64) -> Result<MtpDevice, mtp_rs::Error> {
    MtpDevice::open_by_location(location).await
}

/// How many phones there are, if it isn't exactly one.
#[derive(Debug, PartialEq, Eq)]
pub enum NotOne {
    None,
    Several,
    Problem(Code),
}

/// Finds the phone without connecting to it.
pub fn find(manager: &DeviceManager, which: &Which) -> Result<Identity, NotOne> {
    let infos = list_devices().map_err(|error| NotOne::Problem(error.into()))?;
    let mut infos = infos.into_iter().filter(|info| which.allows(info));
    let info = infos.next().ok_or(NotOne::None)?;
    if infos.next().is_some() {
        return Err(NotOne::Several);
    }
    let found = block_on(manager.discover()).map_err(|error| NotOne::Problem(error.into()))?;
    // The core shows no serial number, so the name has to do.
    let name = info.product.clone().filter(|name| !name.trim().is_empty());
    let mut same = found.into_iter().filter(|found| found.name == name);
    let id = same.next().ok_or(NotOne::None)?.id;
    if same.next().is_some() {
        return Err(NotOne::Several);
    }
    Ok(Identity {
        vendor: info.vendor_id,
        serial: serial(&info),
        name: name.unwrap_or_default(),
        id,
        speed: info.speed.and_then(speed),
    })
}

/// Tries once to open the phone and to read its storages. A locked phone can be opened, but
/// shows none.
pub fn try_to_use(manager: &DeviceManager, id: &DeviceId) -> Result<Arc<Session>, Code> {
    try_to_use_with(manager, id, || {})
}

/// `opened` is called in between, for the tests.
fn try_to_use_with(
    manager: &DeviceManager,
    id: &DeviceId,
    opened: impl FnOnce(),
) -> Result<Arc<Session>, Code> {
    block_on(async {
        let session = manager.open(id).await?;
        opened();
        session.storages().await?;
        Ok(session)
    })
}

fn speed(speed: UsbSpeed) -> Option<&'static str> {
    Some(match speed {
        UsbSpeed::Low => "1.5 Mbit/s (USB 1)",
        UsbSpeed::Full => "12 Mbit/s (USB 1)",
        UsbSpeed::High => "480 Mbit/s (USB 2)",
        UsbSpeed::Super => "5 Gbit/s (USB 3)",
        UsbSpeed::SuperPlus => "10 Gbit/s or more (USB 3)",
        _ => return None,
    })
}

/// A connection for reading only. The core must have let go of the phone before.
pub struct Reader {
    device: MtpDevice,
    storages: Vec<mtp_rs::Storage>,
}

/// A file on the phone.
#[derive(Debug, Clone, Copy)]
pub struct Found {
    storage: usize,
    handle: ObjectHandle,
    pub size: u64,
}

/// What became of reading a test file while something else happened.
#[derive(Debug)]
pub struct Copying {
    pub bytes: u64,
    pub time: Duration,
    pub error: Option<Code>,
    /// Whether every byte was right.
    pub is_intact: bool,
}

impl Reader {
    pub fn open(phone: &Identity) -> Result<Self, Code> {
        let info = list_devices()?
            .into_iter()
            .find(|info| phone.is(info))
            .ok_or(Code::Gone)?;
        block_on(async {
            let device = open_device(info.location_id).await?;
            let storages = device.storages().await?;
            if storages.is_empty() {
                return Err(Code::NotReady);
            }
            Ok(Self { device, storages })
        })
    }

    pub fn close(self) {
        drop(self.storages);
        // Dropping it frees the phone anyway.
        let _ = block_on(self.device.close());
    }

    /// The maker and the model as the phone gives them.
    pub fn model(&self) -> (String, String) {
        let info = self.device.device_info();
        (info.manufacturer.clone(), info.model.clone())
    }

    pub fn has_partial_reads(&self) -> bool {
        self.device.capabilities().supports_partial_download
    }

    pub fn has_thumbnails(&self) -> bool {
        self.device.capabilities().supports_thumbnails
    }

    /// The files in a folder that is at the top of one of the storages, or inside such
    /// a folder.
    pub fn files(&self, folders: &[&str]) -> Result<Vec<(String, Found)>, Code> {
        block_on(async {
            for (index, storage) in self.storages.iter().enumerate() {
                let mut parent = None;
                for name in folders {
                    let objects = storage.list_objects(parent).await?;
                    let found = objects
                        .into_iter()
                        .find(|object| object.is_folder() && object.filename == *name);
                    parent = found.map(|object| object.handle);
                    if parent.is_none() {
                        break;
                    }
                }
                if parent.is_some() {
                    let files = storage.list_objects(parent).await?.into_iter();
                    let files = files.filter(|object| !object.is_folder()).map(|object| {
                        let found = Found {
                            storage: index,
                            handle: object.handle,
                            size: object.size,
                        };
                        let date = object.modified.map_or(0, |date| {
                            date.to_unix_seconds_with_fallback(mtp_rs::UtcOffset::UTC)
                                .unwrap_or(0)
                        });
                        (date, object.filename, found)
                    });
                    let mut files: Vec<_> = files.collect();
                    files.sort_by_key(|(date, _, _)| std::cmp::Reverse(*date));
                    let files = files.into_iter().map(|(_, name, found)| (name, found));
                    return Ok(files.collect());
                }
            }
            Err(Code::NotFound)
        })
    }

    /// Asks the phone for a preview. `Ok(None)` if it has none for this file.
    pub fn thumbnail(&self, file: Found) -> Result<Option<Vec<u8>>, Code> {
        match block_on(self.storages[file.storage].thumbnail(file.handle)) {
            Ok(bytes) if bytes.is_empty() => Ok(None),
            Ok(bytes) => Ok(Some(bytes)),
            Err(mtp_rs::Error::Other { detail }) if detail == "NoThumbnailPresent" => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Reads a part of a test file. Returns whether every byte was right.
    pub fn read(&self, file: Found, from: u64, length: u64) -> Result<bool, Code> {
        let length = length.min(file.size.saturating_sub(from));
        let count = u32::try_from(length).unwrap_or(u32::MAX);
        let range = self.storages[file.storage].read_range(file.handle, from, count);
        let bytes = block_on(range)?;
        Ok(bytes.len() as u64 == length && pattern::is_intact(from, &bytes))
    }

    /// Reads a whole test file. Returns whether every byte was right. Ends early after
    /// Ctrl+C.
    pub fn is_test_file(&self, file: Found, interrupt: &Interrupt) -> Result<bool, Code> {
        let (begun, _begins) = mpsc::sync_channel(1);
        let copy = self.copy_until(file, begun, true, |_| interrupt.is_set());
        copy.error.map_or(Ok(copy.is_intact), Err)
    }

    /// Reads a test file, again and again if necessary, for at least `at_least` and
    /// until `meanwhile` has finished. That starts as soon as the first bytes are here.
    /// The bytes are compared but not stored.
    ///
    /// Not verified on hardware: that a phone answers other requests between the parts
    /// of a file.
    pub fn copy_while<T>(
        &self,
        file: Found,
        at_least: Duration,
        interrupt: &Interrupt,
        meanwhile: impl FnOnce() -> T,
    ) -> (Copying, T) {
        let is_over = AtomicBool::new(false);
        let (begun, begins) = mpsc::sync_channel(1);
        std::thread::scope(|scope| {
            let copy = scope.spawn(|| {
                self.copy_until(file, begun, false, |time| {
                    interrupt.is_set() || (is_over.load(Ordering::Acquire) && time >= at_least)
                })
            });
            // An error means that the copy failed at once.
            let _ = begins.recv();
            let result = meanwhile();
            is_over.store(true, Ordering::Release);
            let copy = copy.join().unwrap_or(Copying {
                bytes: 0,
                time: Duration::ZERO,
                error: Some(Code::Other("a mistake in this tool".into())),
                is_intact: false,
            });
            (copy, result)
        })
    }

    fn copy_until(
        &self,
        file: Found,
        begun: mpsc::SyncSender<()>,
        only_once: bool,
        is_over: impl Fn(Duration) -> bool,
    ) -> Copying {
        let mut copying = Copying {
            bytes: 0,
            time: Duration::ZERO,
            error: None,
            is_intact: true,
        };
        let start = Instant::now();
        let result: Result<(), Code> = block_on(async {
            loop {
                let storage = &self.storages[file.storage];
                let mut download = storage.download(file.handle, ByteRange::Full).await?;
                let mut position = 0;
                while let Some(chunk) = download.next_chunk().await {
                    let chunk = chunk?;
                    copying.is_intact &= pattern::is_intact(position, &chunk);
                    position += chunk.len() as u64;
                    copying.bytes += chunk.len() as u64;
                    copying.time = start.elapsed();
                    let _ = begun.try_send(());
                    if is_over(copying.time) {
                        // Reads the current part to its end, as Freight Commander does.
                        download.cancel(DEFAULT_CANCEL_TIMEOUT).await?;
                        return Ok(());
                    }
                }
                if position != file.size {
                    return Err(Code::WrongSize);
                }
                if only_once {
                    return Ok(());
                }
            }
        });
        // Whoever waits for the beginning may go on, also after an error at once.
        drop(begun);
        copying.error = result.err();
        copying
    }
}

#[cfg(test)]
mod tests {
    use mtp_rs::virtual_device::force_operation_wedge;

    use super::*;
    use crate::virtual_phone::VirtualWorld;

    #[test]
    #[should_panic(expected = "this build is for tests")]
    fn a_test_cannot_use_a_real_phone() {
        manager(&Which::Real);
    }

    /// Like a locked phone, which can be opened but shares nothing. The core tests that
    /// this is "not ready". The virtual phone can't be locked, only broken.
    #[test]
    fn a_phone_that_only_opens_cannot_be_used() {
        let mut world = VirtualWorld::new().unwrap();
        world.plug_in();
        let manager = manager(&world.which());
        let phone = find(&manager, &world.which()).ok().unwrap();
        let breaks = || assert!(force_operation_wedge(&world.config.serial));
        assert!(try_to_use_with(&manager, &phone.id, breaks).is_err());
    }
}
