// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Everything that looks at USB. No build for tests contains it: see `virtual_bus`.

#![expect(
    clippy::disallowed_methods,
    reason = "this is the place that may look at USB"
)]

use mtp_rs::mtp::DeviceWatch;
use mtp_rs::{MtpDevice, MtpDeviceInfo};

pub(super) fn list_devices() -> Result<Vec<MtpDeviceInfo>, mtp_rs::Error> {
    MtpDevice::list_devices()
}

pub(super) async fn open_device(location: u64) -> Result<MtpDevice, mtp_rs::Error> {
    MtpDevice::open_by_location(location).await
}

pub(super) fn watch_devices() -> Option<DeviceWatch> {
    mtp_rs::mtp::watch_devices().ok()
}
