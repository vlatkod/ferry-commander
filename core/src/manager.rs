// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as SyncMutex, MutexGuard, PoisonError};

use futures_util::future::join_all;
use futures_util::lock::Mutex;

use crate::session::InUse;
use crate::transport::{Address, Changes, Discovered, Transport};
use crate::{
    ConnectedBy, Device, DeviceId, DeviceStatus, DeviceWatch, Error, FoundDevice, Session, Storage,
};

/// One device.
#[derive(Default)]
struct Slot {
    /// Held while the device is opened, so that this can't happen twice.
    opening: Arc<Mutex<()>>,
    state: SyncMutex<State>,
}

/// Never locked during a request, so it can always be read.
#[derive(Default)]
struct State {
    /// The open session, if there is one.
    session: Option<Arc<Session>>,
    /// How the device is connected. Something that is missing only for a moment is kept.
    ways: HashSet<ConnectedBy>,
    /// The app closed the device, and it was neither opened nor plugged in again. These are the
    /// connections that it had then, without those that have ended since.
    closed: Option<HashSet<ConnectedBy>>,
    /// The app doesn't want to use this device.
    is_unwanted: bool,
    /// How often the device was opened to stay open, or could be used again after its session
    /// was about to end.
    opens: u64,
}

impl Slot {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn open_session(&self) -> Option<&Arc<Session>> {
        self.session.as_ref().filter(|session| session.is_open())
    }

    /// The open session over this connection.
    fn session_at(&self, address: Address) -> Option<&Arc<Session>> {
        let session = self.open_session();
        session.filter(|session| session.address() == Some(address))
    }

    fn set_leaving(&mut self, is_leaving: bool) {
        let Some(session) = &self.session else { return };
        if session.is_leaving() && !is_leaving {
            // Copies that wait for the next connection go on with this one.
            self.opens += 1;
        }
        session.set_leaving(is_leaving);
    }

    fn is_closed(&self) -> bool {
        self.is_unwanted || self.closed.is_some()
    }
}

/// What was found over the cable and over Wi-Fi.
#[derive(Default)]
pub(crate) struct Look {
    /// Every ID is there once.
    pub(crate) devices: Vec<Discovered>,
    /// Every connection of these devices, even if another one is used.
    pub(crate) ways: HashSet<(DeviceId, ConnectedBy)>,
    /// The ways that couldn't be looked at. This says nothing about their devices.
    pub(crate) failed: Vec<(ConnectedBy, Error)>,
}

impl Look {
    /// An error counts only if nothing was found.
    fn into_devices(mut self) -> Result<Vec<Discovered>, Error> {
        match self.failed.pop() {
            Some((_, error)) if self.devices.is_empty() => Err(error),
            _ => Ok(self.devices),
        }
    }
}

/// Finds devices and keeps one session open for each, over the cable and over Wi-Fi.
///
/// Create one for the whole app. A device can be opened only once, so a second
/// manager would report the first one's devices as in use.
pub struct DeviceManager {
    transports: Vec<Box<dyn Transport>>,
    slots: SyncMutex<HashMap<DeviceId, Arc<Slot>>>,
    /// The IDs over Wi-Fi of phones that are known by their ID with a cable.
    same: SyncMutex<HashMap<DeviceId, DeviceId>>,
}

impl DeviceManager {
    /// Creates a manager for devices connected over USB. Android doesn't have this: the app
    /// there works with the phone's own files.
    ///
    /// # Panics
    ///
    /// Always in a build for tests, with the feature `stand-ins`, because tests must never
    /// touch a real phone. They use `for_virtual_phones` instead.
    #[cfg(not(target_os = "android"))]
    #[must_use]
    #[cfg_attr(feature = "stand-ins", track_caller)]
    pub fn new() -> Self {
        #[cfg(feature = "stand-ins")]
        panic!(
            "this build is for tests and never looks at USB. In a test, use \
             DeviceManager::for_virtual_phones(). To use a real phone, build the program without \
             the tests, for example with `cargo run -p ferry-cli`"
        );
        #[cfg(not(feature = "stand-ins"))]
        Self::with_transports(vec![Box::new(crate::usb::Usb::default())])
    }

    #[cfg_attr(
        target_os = "android",
        expect(dead_code, reason = "only USB uses it so far")
    )]
    pub(crate) fn with_transports(transports: Vec<Box<dyn Transport>>) -> Self {
        Self {
            transports,
            slots: SyncMutex::default(),
            same: SyncMutex::default(),
        }
    }

    /// Finds paired phones over Wi-Fi as well.
    #[cfg(not(target_os = "android"))]
    #[must_use]
    pub fn with_wifi(mut self, phones: crate::WifiPhones) -> Self {
        self.transports.push(Box::new(phones));
        self
    }

    /// As if the device were being opened, for as long as the result is kept.
    #[cfg(test)]
    pub(crate) fn hold_opening(&self, id: &DeviceId) -> impl Sized + use<> {
        let slot = self.slot(id);
        let opening = Arc::clone(&slot.opening).try_lock_owned();
        opening.expect("nobody else opens it")
    }

    /// As if a look had found a better connection, or had missed it again.
    #[cfg(test)]
    pub(crate) fn set_leaving(&self, id: &DeviceId, is_leaving: bool) {
        self.slot(id).state().set_leaving(is_leaving);
    }

    #[cfg(test)]
    pub(crate) fn with_transport(transport: Box<dyn Transport>) -> Self {
        Self::with_transports(vec![transport])
    }

    /// Treats a phone that was paired over Wi-Fi as the one with this ID over the cable. From
    /// then on, both connections appear as one device with the ID of the cable, and the cable
    /// is used while it is plugged in. Something that is being copied over Wi-Fi is finished
    /// there.
    ///
    /// Only the owner of the phone can say that it is the same one, because a phone doesn't
    /// say so over Wi-Fi. A [`DeviceWatch`] shows this with its next look, so call
    /// [`check_now`](DeviceWatch::check_now).
    ///
    /// Returns `false` and changes nothing if the first ID isn't from pairing, or if the second
    /// one is, or belongs to a USB port instead of a phone.
    pub fn treat_as_one(&self, paired: &DeviceId, cable: &DeviceId) -> bool {
        let is_possible = paired.is_paired() && cable.is_lasting() && !cable.is_paired();
        if is_possible {
            self.same().insert(paired.clone(), cable.clone());
        }
        is_possible
    }

    /// Takes [`treat_as_one`](Self::treat_as_one) back.
    pub fn treat_as_two(&self, paired: &DeviceId) {
        self.same().remove(paired);
    }

    /// The ID under which a paired phone is listed: that of the cable if it is
    /// [the same phone](Self::treat_as_one), and otherwise its own.
    #[must_use]
    pub fn known_as(&self, paired: &DeviceId) -> DeviceId {
        self.same().get(paired).unwrap_or(paired).clone()
    }

    /// The ID of the connection that is open to a device, which differs from that of the device if
    /// it is a paired phone that is known by its cable.
    pub(crate) fn own_id(&self, id: &DeviceId) -> Option<DeviceId> {
        let slot = Arc::clone(self.slots().get(id)?);
        let state = slot.state();
        let session = state.session.as_ref().filter(|session| session.is_open());
        session.map(|session| session.own_id().clone())
    }

    /// Whether a paired phone counts as this one.
    pub(crate) fn has_two_ways(&self, cable: &DeviceId) -> bool {
        self.same().values().any(|known| known == cable)
    }

    fn same(&self) -> MutexGuard<'_, HashMap<DeviceId, DeviceId>> {
        self.same.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Follows the devices from now on. See [`DeviceWatch`]. One watch is enough
    /// for the whole app.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Discovery`] if the system can't start a thread for it.
    pub fn watch(self: &Arc<Self>) -> Result<DeviceWatch, Error> {
        DeviceWatch::start(Arc::clone(self), Box::new(|_| true))
    }

    /// Like [`watch`](Self::watch), but opens only the devices that `wants` accepts, so
    /// that other apps can use the rest. Those are reported as
    /// [`Closed`](DeviceStatus::Closed).
    ///
    /// # Errors
    ///
    /// See [`watch`](Self::watch).
    pub fn watch_only(
        self: &Arc<Self>,
        wants: impl Fn(&FoundDevice) -> bool + Send + 'static,
    ) -> Result<DeviceWatch, Error> {
        DeviceWatch::start(Arc::clone(self), Box::new(wants))
    }

    /// Lists the connected devices without connecting to them, so their status isn't
    /// known.
    ///
    /// Don't call this again and again: USB devices that don't say what they are get
    /// opened briefly to find out. Use [`watch`](Self::watch) instead.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Discovery`] if USB devices can't be listed and no phone was found
    /// over Wi-Fi.
    pub async fn discover(&self) -> Result<Vec<FoundDevice>, Error> {
        let found = self.locate().await.into_devices()?;
        let here = found.into_iter().filter(|found| found.absent.is_none());
        Ok(here.map(|found| found.device).collect())
    }

    /// Looks for devices in every way, and says where each of them is.
    pub(crate) async fn locate(&self) -> Look {
        let looks = self.transports.iter().map(async |transport| {
            let found = transport.discover().await;
            (transport.way(), found)
        });
        let mut look = Look::default();
        let mut found = Vec::new();
        for (way, result) in join_all(looks).await {
            match result {
                Ok(devices) => found.extend(devices),
                Err(error) => look.failed.push((way, error)),
            }
        }
        look.devices = self.join(found, &mut look.ways);
        for (id, way) in &look.ways {
            self.slot(id).state().ways.insert(*way);
        }
        look
    }

    /// Makes one device of those that are known to be the same.
    fn join(
        &self,
        found: Vec<Discovered>,
        ways: &mut HashSet<(DeviceId, ConnectedBy)>,
    ) -> Vec<Discovered> {
        let mut same: HashMap<DeviceId, (Vec<Discovered>, bool)> = HashMap::new();
        let mut order = Vec::new();
        for mut found in found {
            let known = self.same().get(&found.device.id).cloned();
            let id = known.unwrap_or_else(|| found.device.id.clone());
            let used_by = self.used_by_another(&found, &id);
            let must_leave = used_by.is_some();
            found.device.id = used_by.unwrap_or(id);
            let id = &found.device.id;
            if found.absent.is_none() {
                ways.insert((id.clone(), found.address.way()));
            }
            if !same.contains_key(id) {
                order.push(id.clone());
            }
            let (all, must_all_leave) = same.entry(id.clone()).or_default();
            all.push(found);
            *must_all_leave |= must_leave;
        }
        let choose = |id| {
            let (found, must_leave) = same.remove(&id)?;
            self.choose(found, must_leave)
        };
        order.into_iter().filter_map(choose).collect()
    }

    /// Whether this connection was opened for a device with another ID, before somebody said
    /// that they are the same or that they aren't. While it is used, it keeps that ID. Otherwise
    /// it ends here.
    fn used_by_another(&self, found: &Discovered, id: &DeviceId) -> Option<DeviceId> {
        if found.absent.is_some() || found.address.way() != ConnectedBy::Wifi {
            return None;
        }
        let slots: Vec<_> = {
            let slots = self.slots();
            let others = slots.iter().filter(|(other, _)| *other != id);
            let others = others.map(|(id, slot)| (id.clone(), Arc::clone(slot)));
            others.collect()
        };
        slots.into_iter().find_map(|(other, slot)| {
            let mut state = slot.state();
            let session = Arc::clone(state.session_at(found.address)?);
            state.set_leaving(true);
            if session.end_if_unused() {
                state.session = None;
                return None;
            }
            Some(other)
        })
    }

    /// Picks the connection to use for one device. With `must_leave`, the one over Wi-Fi
    /// belongs to another device as soon as it isn't used any more.
    fn choose(&self, mut found: Vec<Discovered>, must_leave: bool) -> Option<Discovered> {
        let is_here = |found: &Discovered| found.absent.is_none();
        let by_cable = |found: &Discovered| is_here(found) && found.address.port().is_some();
        let slot = self.slot(&found.first()?.device.id);
        let mut state = slot.state();
        // What is being copied keeps its connection. No other copy starts there.
        let is_wifi = |f: &&Discovered| is_here(f) && f.address.way() == ConnectedBy::Wifi;
        let mut wifi = found.iter().filter(is_wifi).map(|found| found.address);
        let used = wifi.find_map(|address| state.session_at(address).cloned());
        let is_leaving = used.is_some() && (must_leave || found.iter().any(by_cable));
        state.set_leaving(is_leaving);
        let stays = used.filter(|session| is_leaving && session.is_in_use());
        let stays = stays.and_then(|session| session.address());
        drop(state);

        let best = found.iter().position(|f| Some(f.address) == stays);
        let best = best.or_else(|| found.iter().position(by_cable));
        let best = best.or_else(|| found.iter().position(is_here));
        let best = best.or_else(|| {
            let is_back_soon = |f: &Discovered| f.absent == Some(Error::Reconnecting);
            found.iter().position(is_back_soon)
        });
        Some(found.swap_remove(best.unwrap_or(0)))
    }

    /// Reports changes, one stream for each way. The second value says whether the system can
    /// report all of them.
    pub(crate) fn changes(&self) -> (Vec<Changes>, bool) {
        let changes: Vec<_> = self.transports.iter().map(|t| t.changes()).collect();
        let is_complete = changes.iter().all(Option::is_some);
        (changes.into_iter().flatten().collect(), is_complete)
    }

    /// Lists the connected devices with their status and storages.
    ///
    /// A device with an open session is asked through that session. While the
    /// session is busy, for example with a copy, its storages are returned as last
    /// read, so the free space can be out of date. Any other device is opened
    /// briefly, then released. A device that is unplugged in the meantime is left
    /// out.
    ///
    /// All devices are asked at the same time. The result is complete once each
    /// has answered or timed out.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Discovery`] if USB devices can't be listed and no phone is known
    /// over Wi-Fi. A problem with a single device is reported in its [`DeviceStatus`] instead.
    pub async fn devices(&self) -> Result<Vec<Device>, Error> {
        let found = self.locate().await.into_devices()?;
        let devices = found.into_iter().map(async |found| {
            let status = self.status(&found).await?;
            Some(Device {
                connected_by: found.absent.is_none().then(|| found.address.way()),
                id: found.device.id,
                name: found.device.name,
                status,
            })
        });
        Ok(join_all(devices).await.into_iter().flatten().collect())
    }

    async fn status(&self, found: &Discovered) -> Option<DeviceStatus> {
        if let Some(error) = &found.absent {
            return Some(Err(error.clone()).into());
        }
        let slot = self.slot(&found.device.id);
        loop {
            let opening = slot.opening.lock().await;
            let session = {
                let mut state = slot.state();
                state.session.take_if(|session| !session.is_open());
                state.session.clone()
            };
            let Some(session) = session else {
                // Still locked, so that nobody opens the device at the same time.
                return self.probe(found).await;
            };
            // The answer can take a while. Others may open or close the device.
            drop(opening);
            match session.storages_without_waiting().await {
                // The device was found just now, so only its old session is gone.
                Err(Error::Disconnected) => {}
                storages => return Some(storages.into()),
            }
        }
    }

    /// Opens a device only to read its storages.
    async fn probe(&self, found: &Discovered) -> Option<DeviceStatus> {
        let storages = match self.connect(found).await {
            Ok(session) => {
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

    async fn connect(&self, found: &Discovered) -> Result<Session, Error> {
        let way = found.address.way();
        let transport = self.transports.iter().find(|t| t.way() == way);
        let transport = transport.ok_or(Error::Disconnected)?;
        let connection = transport.connect(found.address).await;
        connection
            .map(|connection| {
                Session::new(found.device.id.clone(), Some(found.address), connection)
                    .with_own_id(found.own.clone())
            })
            .map_err(Error::or_not_ready)
    }

    /// Returns the device's session, opening the device first if necessary.
    ///
    /// The session stays open until [`close`](Self::close) is called, the device
    /// is unplugged or the manager is dropped. Until then, no other app can use
    /// the device. After [`Error::Disconnected`] from a session, call this again
    /// for a new one. An app with a [`DeviceWatch`] should wait until that reports a
    /// higher [`connections`](crate::WatchedDevice::connections) instead, because
    /// some phones need a pause first.
    ///
    /// A locked phone can usually be opened. Its session then answers with
    /// [`Error::NotReady`] until it is unlocked.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Disconnected`] if the device isn't there,
    /// [`Error::InUse`] if another app has it, [`Error::NotReady`] if it refuses
    /// to be opened, [`Error::Away`] or similar if it is a paired phone that isn't
    /// connected, or another error if it can't be opened.
    pub async fn open(&self, id: &DeviceId) -> Result<Arc<Session>, Error> {
        let slot = self.slot(id);
        let _opening = slot.opening.lock().await;
        {
            let mut state = slot.state();
            state.closed = None;
            state.is_unwanted = false;
            if let Some(session) = state.open_session() {
                return Ok(Arc::clone(session));
            }
            state.session = None;
        }

        let look = self.locate().await;
        let Some(found) = look.devices.iter().find(|found| found.device.id == *id) else {
            let mut failed = look.failed.into_iter().map(|(_, error)| error);
            return Err(failed.next().unwrap_or(Error::Disconnected));
        };
        if let Some(error) = &found.absent {
            return Err(error.clone());
        }
        let session = Arc::new(self.connect(found).await?);
        let mut state = slot.state();
        state.opens += 1;
        state.session = Some(Arc::clone(&session));
        Ok(session)
    }

    /// The device's session, if there is one that works. Unlike [`open`](Self::open), this
    /// never connects. So it can't disturb a phone whose connection has just broken, which a
    /// [`DeviceWatch`] opens again after a pause.
    pub async fn open_session(&self, id: &DeviceId) -> Option<Arc<Session>> {
        self.opened(id).await.0
    }

    /// Ends the device's session, if there is one, so other apps can use the
    /// device. Anything still using that session gets [`Error::Disconnected`]. The
    /// device is free once running requests have ended and listings are dropped.
    ///
    /// Every [`DeviceWatch`] leaves the device alone from then on, until it is
    /// plugged in again or [`open`](Self::open) is called.
    pub async fn close(&self, id: &DeviceId) {
        let slot = self.slot(id);
        let opening = slot.opening.lock().await;
        let session = {
            let mut state = slot.state();
            let mut ways = state.ways.clone();
            if ways.is_empty() {
                // Nobody has looked yet, or it is gone. A look finds that out.
                ways.insert(if id.is_paired() {
                    ConnectedBy::Wifi
                } else {
                    ConnectedBy::Cable
                });
            }
            state.closed = Some(ways);
            state.session.take()
        };
        drop(opening);
        if let Some(session) = session {
            session.close().await;
        }
    }

    /// The device's session for a new copy, and how often the device had been opened by then.
    /// Until the copy lets go of it, the session isn't ended for a better connection. There is
    /// none if a better one is about to replace it. Unlike [`open`](Self::open), this never
    /// opens a device, so it can't take back one that the user has just ejected.
    pub(crate) async fn for_copy(&self, id: &DeviceId) -> (Option<InUse>, u64) {
        let slot = self.slot(id);
        let _opening = slot.opening.lock().await;
        let state = slot.state();
        let session = state.open_session().filter(|session| !session.is_leaving());
        let session = session.and_then(|session| InUse::new(session).ok());
        (session, state.opens)
    }

    /// The device's session if it is open, and how often the device had been opened by then.
    pub(crate) async fn opened(&self, id: &DeviceId) -> (Option<Arc<Session>>, u64) {
        let slot = self.slot(id);
        let _opening = slot.opening.lock().await;
        let state = slot.state();
        (state.open_session().cloned(), state.opens)
    }

    pub(crate) fn is_closed(&self, id: &DeviceId) -> bool {
        self.slot(id).state().is_closed()
    }

    /// Whether the app wants to use this device. If not, only [`open`](Self::open) opens it.
    pub(crate) fn set_wanted(&self, id: &DeviceId, is_wanted: bool) {
        self.slot(id).state().is_unwanted = !is_wanted;
    }

    /// How often the device was opened to stay open.
    pub(crate) fn opens(&self, id: &DeviceId) -> u64 {
        self.slot(id).state().opens
    }

    /// The connections of all devices that haven't really ended, as far as anybody knows.
    pub(crate) fn ways(&self) -> Vec<(DeviceId, ConnectedBy)> {
        let mut all = Vec::new();
        for (id, slot) in &*self.slots() {
            let state = slot.state();
            let ways = state.ways.iter().chain(state.closed.iter().flatten());
            all.extend(ways.map(|way| (id.clone(), *way)));
        }
        all
    }

    /// The device was plugged in. If the app had closed it without a cable, it can be used.
    pub(crate) fn plugged_in(&self, id: &DeviceId) {
        let slot = self.slot(id);
        let mut state = slot.state();
        state
            .closed
            .take_if(|ways| !ways.contains(&ConnectedBy::Cable));
    }

    /// Call this after [`close`](Self::close) once the connection over Wi-Fi was ended too. Nobody
    /// unplugs a phone without a cable, so it can be used as soon as it connects again.
    pub fn has_disconnected(&self, id: &DeviceId) {
        self.disconnected(id, ConnectedBy::Wifi);
    }

    /// This connection has really ended. If the app had closed the device, unplugging the cable
    /// or the end of its last connection means that it can be used again.
    pub(crate) fn disconnected(&self, id: &DeviceId, way: ConnectedBy) {
        let slot = self.slot(id);
        let mut state = slot.state();
        state.ways.remove(&way);
        state.closed.take_if(|ways| {
            let had_it = ways.remove(&way);
            ways.is_empty() || (had_it && way == ConnectedBy::Cable)
        });
    }

    /// Reads the storages for a [`DeviceWatch`], without waiting behind other
    /// requests. Opens the device if necessary and keeps it open. Also returns how
    /// often it has been opened.
    ///
    /// Returns `None` if the app closed the device.
    pub(crate) async fn check(
        &self,
        found: &Discovered,
    ) -> Option<(u64, Result<Vec<Storage>, Error>)> {
        let slot = self.slot(&found.device.id);
        loop {
            let opening = slot.opening.lock().await;
            let current = {
                let mut state = slot.state();
                let opens = state.opens;
                match state.session.clone() {
                    // Reported now, so the next check starts afresh.
                    Some(session) if !session.is_open() || Self::end_old(&session, found) => {
                        state.session = None;
                        return Some((opens, Err(Error::Disconnected)));
                    }
                    None if state.is_closed() => return None,
                    current => current,
                }
            };
            let session = match current {
                Some(session) => session,
                None => match self.connect_again(found).await {
                    Ok(session) => {
                        let mut state = slot.state();
                        state.opens += 1;
                        state.session = Some(Arc::clone(&session));
                        session
                    }
                    Err(error) => return Some((slot.state().opens, Err(error))),
                },
            };
            // The answer can take a while. Others may open or close the device.
            drop(opening);
            let storages = session.storages_without_waiting().await;
            let _opening = slot.opening.lock().await;
            let mut state = slot.state();
            if storages == Err(Error::Disconnected) {
                state.session.take_if(|session| !session.is_open());
                if state.session.is_some() {
                    // Someone else has opened it again, so there is a new session to ask.
                    continue;
                }
            }
            return Some((state.opens, storages));
        }
    }

    /// Ends a session if there is a better connection and nobody uses it any more. Returns
    /// whether it did.
    fn end_old(session: &Session, found: &Discovered) -> bool {
        let is_old = session.is_leaving() || session.address() != Some(found.address);
        is_old && session.end_if_unused()
    }

    /// Connects to a device where it was found earlier. If that fails, no device had
    /// to be looked for.
    async fn connect_again(&self, found: &Discovered) -> Result<Arc<Session>, Error> {
        let session = self.connect(found).await?;
        // Another phone can be there by now. It must not get this one's ID.
        let way = found.address.way();
        let look = self.locate().await;
        let is_same = look.devices.iter().any(|now| {
            now.absent.is_none() && now.address == found.address && now.device.id == found.device.id
        });
        if !is_same {
            session.close().await;
            let mut failed = look.failed.into_iter().filter(|(failed, _)| *failed == way);
            return Err(failed
                .next()
                .map_or(Error::Disconnected, |(_, error)| error));
        }
        Ok(Arc::new(session))
    }

    /// Lets go of a connection that has ended or is to be replaced, so that its session isn't
    /// used when the device comes back. If the device is still there in another way, what uses
    /// the session is finished first.
    pub(crate) fn forget(&self, id: &DeviceId, is_still_there: bool) {
        let slot = self.slot(id);
        let mut state = slot.state();
        state.session.take_if(|session| {
            let is_kept = is_still_there && session.is_leaving() && !session.end_if_unused();
            if !is_kept {
                session.abandon();
            }
            !is_kept
        });
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<DeviceId, Arc<Slot>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slot(&self, id: &DeviceId) -> Arc<Slot> {
        let mut slots = self.slots();
        Arc::clone(slots.entry(id.clone()).or_default())
    }
}

#[cfg(not(target_os = "android"))]
impl Default for DeviceManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use futures_executor::block_on;
    use futures_util::FutureExt;

    use super::*;
    use crate::DevicePath;
    use crate::fake::{FakePhone, STORAGE};

    fn manager() -> (FakePhone, DeviceManager) {
        let phone = FakePhone::default();
        let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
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

    #[test]
    fn a_device_that_refuses_everything_is_not_ready() {
        let (phone, manager) = manager();
        phone.state().refuses = true;
        assert_eq!(status(&manager), DeviceStatus::NotReady);
        let opened = block_on(manager.open(&FakePhone::id()));
        assert_eq!(opened.err(), Some(Error::NotReady));

        phone.state().refuses = false;
        let session = block_on(manager.open(&FakePhone::id())).unwrap();
        phone.state().refuses = true;
        assert_eq!(block_on(session.storages()), Err(Error::NotReady));
    }

    #[test]
    fn waiting_for_an_answer_does_not_block_opening_and_closing() {
        let (phone, manager) = manager();
        let id = FakePhone::id();
        block_on(manager.open(&id)).unwrap();
        phone.state().stuck = true;
        let mut devices = Box::pin(manager.devices());
        assert_eq!((&mut devices).now_or_never(), None);
        assert!(manager.open(&id).now_or_never().is_some());
        assert!(manager.close(&id).now_or_never().is_some());
    }

    #[test]
    fn a_slow_phone_does_not_keep_others_from_being_asked() {
        let phones = vec![FakePhone::default(), FakePhone::default()];
        phones[0].state().stuck = true;
        let manager = DeviceManager::with_transport(Box::new(phones.clone()));
        let mut devices = Box::pin(manager.devices());
        assert_eq!((&mut devices).now_or_never(), None);
        assert_eq!(phones[1].state().connects, 1);
        phones[0].state().stuck = false;
        assert_eq!(block_on(devices).unwrap().len(), 2);
    }

    #[test]
    fn a_busy_phone_is_listed_with_its_last_known_storages() {
        let (phone, manager) = manager();
        let session = block_on(manager.open(&FakePhone::id())).unwrap();
        block_on(session.storages()).unwrap();
        phone.state().folders.insert(None, Vec::new());
        let root = DevicePath::new("/").unwrap();
        let mut listing = block_on(session.list(STORAGE, &root)).unwrap();

        phone.state().stuck = true;
        let mut page = Box::pin(listing.next_page());
        assert_eq!((&mut page).now_or_never(), None);
        let devices = manager.devices().now_or_never().unwrap().unwrap();
        assert!(matches!(devices[0].status, DeviceStatus::Ready { .. }));
    }
}
