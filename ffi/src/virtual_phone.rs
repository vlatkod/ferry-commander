// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ferry_core::{register_virtual_device, unregister_virtual_device};
use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};

use crate::error::{Detail, detail};
use crate::queue::TransferQuestion;
use crate::types::{DeviceId, StorageId};

/// The ID of a phone that doesn't exist, for tests without the core. The same key
/// always gives the same ID.
#[uniffi::export]
#[must_use]
#[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
pub fn stand_in_device(key: String) -> Arc<DeviceId> {
    Arc::new(DeviceId(ferry_core::DeviceId::stand_in(&key)))
}

/// The ID of a storage that doesn't exist.
#[uniffi::export]
#[must_use]
pub fn stand_in_storage(number: u64) -> Arc<StorageId> {
    Arc::new(StorageId(ferry_core::StorageId::stand_in(number)))
}

/// A question about a transfer. Two with the same numbers are equal.
#[uniffi::export]
#[must_use]
pub fn stand_in_question(transfer: u64, number: u64) -> Arc<TransferQuestion> {
    let transfer = ferry_core::TransferId::stand_in(transfer);
    let question = ferry_core::QuestionId::stand_in(number);
    Arc::new(TransferQuestion(transfer, question))
}

/// A code as the window for adding a phone shows it. Nobody listens at its address.
#[uniffi::export]
#[must_use]
pub fn stand_in_code() -> Option<Arc<crate::PairingCode>> {
    let mac = ferry_link::Fingerprint::new([7; 32]);
    let pairing = ferry_link::MacPairing::new(ferry_link::Devices::default(), mac, "");
    let address = std::net::Ipv4Addr::new(192, 168, 1, 20).into();
    let offer = pairing.open(Some((&[address], 50_123))).ok()?;
    Some(Arc::new(crate::PairingCode(offer.code?)))
}

/// What a phone says about a problem.
#[uniffi::export]
#[must_use]
pub fn stand_in_detail(text: String) -> Arc<Detail> {
    detail(text)
}

/// A phone made of a folder on the Mac, for tests only. It stays connected for as
/// long as this object exists.
#[derive(uniffi::Object)]
pub struct VirtualPhone(u64);

#[uniffi::export]
impl VirtualPhone {
    /// Connects a phone. It takes `answer_delay_ms` until it answers that something
    /// was moved or deleted, and does nothing else meanwhile, like a real one with a
    /// lot to do. The change itself is made at once.
    #[uniffi::constructor(default(is_read_only = false, answer_delay_ms = 0))]
    #[must_use]
    pub fn new(name: String, folder: String, is_read_only: bool, answer_delay_ms: u64) -> Self {
        let info = register_virtual_device(&VirtualDeviceConfig {
            serial: format!("serial of {name}"),
            model: name,
            storages: vec![VirtualStorageConfig {
                description: "Internal storage".into(),
                capacity: 1_000_000_000,
                backing_dir: PathBuf::from(folder),
                read_only: is_read_only,
            }],
            watch_backing_dirs: false,
            long_operation_answer_delay: Duration::from_millis(answer_delay_ms),
            ..Default::default()
        });
        Self(info.location_id)
    }

    /// Unplugs the phone.
    pub fn unplug(&self) {
        unregister_virtual_device(self.0);
    }
}

impl Drop for VirtualPhone {
    fn drop(&mut self) {
        self.unplug();
    }
}
