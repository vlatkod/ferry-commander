// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as SyncMutex, PoisonError};

use futures_util::lock::Mutex;

use crate::transport::{Discovered, Transport};
use crate::usb::Usb;
use crate::{Device, DeviceId, DeviceStatus, Error, FoundDevice, Session};

/// The open session of one device, if there is one. The lock is held while the
/// device is opened, so it can't be opened twice.
type Slot = Arc<Mutex<Option<Arc<Session>>>>;

/// Finds devices and keeps one session open for each.
///
/// Create one for the whole app. A device can be opened only once, so a second
/// manager would report the first one's devices as in use.
pub struct DeviceManager {
    transport: Box<dyn Transport>,
    slots: SyncMutex<HashMap<DeviceId, Slot>>,
}

impl DeviceManager {
    /// Creates a manager for devices connected over USB.
    #[must_use]
    pub fn new() -> Self {
        Self::with_transport(Box::new(Usb))
    }

    pub(crate) fn with_transport(transport: Box<dyn Transport>) -> Self {
        Self {
            transport,
            slots: SyncMutex::default(),
        }
    }

    /// Lists the connected devices without opening them, so it is quick and
    /// disturbs nothing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Discovery`] if USB devices can't be listed.
    pub async fn discover(&self) -> Result<Vec<FoundDevice>, Error> {
        let found = self.transport.discover().await?;
        Ok(found.into_iter().map(|found| found.device).collect())
    }

    /// Lists the connected devices with their status and storages.
    ///
    /// A device with an open session is asked through that session. Any other is
    /// opened briefly, then released. A device that is unplugged in the meantime
    /// is left out.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Discovery`] if USB devices can't be listed. A problem
    /// with a single device is reported in its [`DeviceStatus`] instead.
    pub async fn devices(&self) -> Result<Vec<Device>, Error> {
        let mut devices = Vec::new();
        for found in self.transport.discover().await? {
            if let Some(status) = self.status(&found).await {
                devices.push(Device {
                    id: found.device.id,
                    name: found.device.name,
                    status,
                });
            }
        }
        Ok(devices)
    }

    async fn status(&self, found: &Discovered) -> Option<DeviceStatus> {
        let slot = self.slot(&found.device.id);
        let mut slot = slot.lock().await;
        if let Some(session) = &*slot {
            match session.storages().await {
                // The phone was found just now, so only the old session is gone.
                Err(Error::Disconnected) => *slot = None,
                storages => return Some(storages.into()),
            }
        }
        let storages = match self.transport.connect(found.address).await {
            Ok(connection) => {
                let session = Session::new(connection);
                let storages = session.storages().await;
                session.close().await;
                storages
            }
            Err(error) => Err(error),
        };
        match storages {
            Err(Error::Disconnected) => None,
            storages => Some(storages.into()),
        }
    }

    /// Returns the device's session, opening the device first if necessary.
    ///
    /// The session stays open until [`close`](Self::close) is called, the device
    /// is unplugged or the manager is dropped. Until then, no other app can use
    /// the device. After [`Error::Disconnected`] from a session, call this again
    /// for a new one.
    ///
    /// A locked phone can usually be opened. Its session then answers with
    /// [`Error::NotReady`] until it is unlocked.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Disconnected`] if the device isn't there,
    /// [`Error::InUse`] if another app has it, or another error if it can't be
    /// opened.
    pub async fn open(&self, id: &DeviceId) -> Result<Arc<Session>, Error> {
        let slot = self.slot(id);
        let mut slot = slot.lock().await;
        if let Some(session) = slot.as_ref().filter(|session| session.is_open()) {
            return Ok(Arc::clone(session));
        }
        *slot = None;

        let found = self.transport.discover().await?;
        let found = found
            .iter()
            .find(|found| found.device.id == *id)
            .ok_or(Error::Disconnected)?;
        let connection = self.transport.connect(found.address).await?;
        let session = Arc::new(Session::new(connection));
        *slot = Some(Arc::clone(&session));
        Ok(session)
    }

    /// Ends the device's session, if there is one, so other apps can use the
    /// device. Anything still using that session gets [`Error::Disconnected`]. The
    /// device is free once running requests have ended and listings are dropped.
    pub async fn close(&self, id: &DeviceId) {
        let slot = self.slot(id);
        let session = slot.lock().await.take();
        if let Some(session) = session {
            session.close().await;
        }
    }

    fn slot(&self, id: &DeviceId) -> Slot {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(slots.entry(id.clone()).or_default())
    }
}

impl Default for DeviceManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use futures_executor::block_on;

    use super::*;
    use crate::fake::FakePhone;

    fn manager() -> (FakePhone, DeviceManager) {
        let phone = FakePhone::default();
        let manager = DeviceManager::with_transport(Box::new(phone.clone()));
        (phone, manager)
    }

    fn status(manager: &DeviceManager) -> DeviceStatus {
        block_on(manager.devices()).unwrap().remove(0).status
    }

    #[test]
    fn a_device_has_one_session_that_stays_open() {
        let (phone, manager) = manager();
        let id = FakePhone::id();
        let first = block_on(manager.open(&id)).unwrap();
        let second = block_on(manager.open(&id)).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        // Our own session must not make the phone look in use.
        assert!(matches!(status(&manager), DeviceStatus::Ready { .. }));
        assert_eq!(phone.state().connects, 1);

        block_on(manager.close(&id));
        assert_eq!(phone.state().connected, 0);
        assert_eq!(block_on(first.storages()), Err(Error::Disconnected));
    }

    #[test]
    fn listing_devices_releases_the_ones_it_opened() {
        let (phone, manager) = manager();
        status(&manager);
        assert_eq!(phone.state().connected, 0);
    }

    #[test]
    fn a_reconnected_device_gets_a_new_session() {
        let (phone, manager) = manager();
        let old = block_on(manager.open(&FakePhone::id())).unwrap();
        phone.state().broken = true;
        assert!(matches!(status(&manager), DeviceStatus::Ready { .. }));

        let new = block_on(manager.open(&FakePhone::id())).unwrap();
        assert!(!Arc::ptr_eq(&old, &new));
        assert!(block_on(new.storages()).is_ok());
    }

    #[test]
    fn a_device_that_shares_no_storage_is_not_ready() {
        let (phone, manager) = manager();
        phone.state().locked = true;
        assert_eq!(status(&manager), DeviceStatus::NotReady);
    }
}
