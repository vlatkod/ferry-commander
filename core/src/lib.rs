// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The engine shared by Tether for Mac and the `tether` terminal app.
//!
//! This crate knows nothing about user interfaces. It returns typed states and
//! errors; each app supplies its own wording and translations. The `Display`
//! text of [`Error`] is for logs only.
//!
//! `mtp-rs` types stay inside this crate, so the library can be upgraded or
//! replaced without changing the apps.

mod device;
mod error;

pub use device::{Device, DeviceId, DeviceStatus, Storage, devices};
pub use error::Error;
