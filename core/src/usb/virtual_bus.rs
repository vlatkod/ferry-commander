// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Takes the place of USB in builds for tests, so that no test can touch a phone of whoever
//! runs it.
//!
//! `mtp-rs` has a list of virtual phones too, but only gives it out together with the
//! devices on USB. It also looks there for a phone that has just left that list. So the
//! virtual phones are kept here instead.

use std::sync::{Mutex, MutexGuard, PoisonError};

use futures_util::stream::Pending;
use mtp_rs::mtp::HotplugEvent;
use mtp_rs::virtual_device::{self, VirtualDeviceConfig};
use mtp_rs::{MtpDevice, MtpDeviceInfo};

static PHONES: Mutex<Vec<(MtpDeviceInfo, VirtualDeviceConfig)>> = Mutex::new(Vec::new());

fn phones() -> MutexGuard<'static, Vec<(MtpDeviceInfo, VirtualDeviceConfig)>> {
    PHONES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Connects a virtual phone. Use this and not the function of `mtp-rs` with the same name,
/// whose phones are not found.
#[must_use]
pub fn register_virtual_device(config: &VirtualDeviceConfig) -> MtpDeviceInfo {
    // Only `mtp-rs` can make this description.
    #[expect(clippy::disallowed_methods, reason = "this is the wrapper")]
    let info = virtual_device::register_virtual_device(config);
    #[expect(clippy::disallowed_methods, reason = "this is the wrapper")]
    virtual_device::unregister_virtual_device(info.location_id);
    phones().push((info.clone(), config.clone()));
    info
}

/// Unplugs a virtual phone. A connection that is open still works.
pub fn unregister_virtual_device(location: u64) {
    phones().retain(|(info, _)| info.location_id != location);
}

/// The virtual phones that are connected.
///
/// # Errors
///
/// Never. It returns the same as `MtpDevice::list_devices`, whose place it takes.
pub fn list_devices() -> Result<Vec<MtpDeviceInfo>, mtp_rs::Error> {
    Ok(phones().iter().map(|(info, _)| info.clone()).collect())
}

/// Opens a virtual phone.
///
/// # Errors
///
/// Returns `NoDevice` if there is no virtual phone at this location, whatever is on USB.
pub async fn open_device(location: u64) -> Result<MtpDevice, mtp_rs::Error> {
    let config = phones()
        .iter()
        .find(|(info, _)| info.location_id == location)
        .map(|(_, config)| config.clone());
    let config = config.ok_or(mtp_rs::Error::NoDevice)?;
    MtpDevice::builder().open_virtual(config).await
}

/// Nothing says when a virtual phone comes or goes.
pub(super) fn watch_devices() -> Option<Pending<HotplugEvent>> {
    None
}
