// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which devices are known, and their open connections.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use std::time::Duration;

use crate::clock::now;
use crate::link::Wire;
use crate::{Fingerprint, LinkError};

/// The devices that this one knows, and the connections that they have open.
///
/// Checking a device, noting its connection and removing it happen under one lock. So once
/// [`remove`](Self::remove) has returned, the device has no connection and gets no new one.
///
/// It is only in memory. The app stores the list, and it does so before it calls
/// [`add`](Self::add) or [`remove`](Self::remove).
#[derive(Clone, Default)]
pub struct Devices(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    known: HashSet<Fingerprint>,
    open: HashMap<Fingerprint, Arc<Wire>>,
    /// Until when strangers are let in, by [`now`].
    strangers_until: Option<Duration>,
}

impl State {
    fn lets_strangers_in(&self) -> bool {
        self.strangers_until.is_some_and(|until| now() < until)
    }
}

impl Devices {
    /// Starts with the devices that the app has stored.
    #[must_use]
    pub fn new(known: impl IntoIterator<Item = Fingerprint>) -> Self {
        let state = State {
            known: known.into_iter().collect(),
            ..State::default()
        };
        Self(Arc::new(Mutex::new(state)))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the device is known.
    #[must_use]
    pub fn is_known(&self, device: &Fingerprint) -> bool {
        self.state().known.contains(device)
    }

    /// Whether the device has a connection.
    #[must_use]
    pub fn is_connected(&self, device: &Fingerprint) -> bool {
        self.state().open.contains_key(device)
    }

    /// Adds a device. Only after both persons have confirmed it.
    pub fn add(&self, device: Fingerprint) {
        self.state().known.insert(device);
    }

    /// Removes a device and closes its connection at once. While pairing is possible, use
    /// [`MacPairing::remove`](crate::MacPairing::remove) or
    /// [`PhonePairing::remove`](crate::PhonePairing::remove) instead, which also cancel an attempt
    /// of this device.
    pub fn remove(&self, device: &Fingerprint) {
        let mut state = self.state();
        state.known.remove(device);
        if let Some(wire) = state.open.remove(device) {
            wire.close(LinkError::Removed);
        }
    }

    /// For so long, the Mac lets devices in that it doesn't know. Only [`MacPairing`] needs this,
    /// while the screen for pairing is open. It changes nothing for connections that a phone
    /// makes.
    ///
    /// [`MacPairing`]: crate::MacPairing
    pub(crate) fn let_strangers_in(&self, time: Duration) {
        self.state().strangers_until = Some(now() + time);
    }

    pub(crate) fn keep_strangers_out(&self) {
        self.state().strangers_until = None;
    }

    /// Whether the handshake with this device may go on.
    pub(crate) fn admits(&self, device: &Fingerprint) -> bool {
        let state = self.state();
        state.lets_strangers_in() || state.known.contains(device)
    }

    /// Notes the connection of a device. Returns `false` if the device isn't known.
    ///
    /// A device has only one connection. A phone that lost the old one connects again long
    /// before the Mac notices, so the new one wins.
    pub(crate) fn register(&self, device: Fingerprint, wire: &Arc<Wire>) -> bool {
        let mut state = self.state();
        if !state.known.contains(&device) {
            return false;
        }
        if let Some(old) = state.open.insert(device, Arc::clone(wire)) {
            old.close(LinkError::Replaced);
        }
        true
    }

    /// The connection of a stranger is only possible while strangers are let in.
    pub(crate) fn check_stranger(&self) -> Result<(), LinkError> {
        let is_possible = self.state().lets_strangers_in();
        is_possible.then_some(()).ok_or(LinkError::NotRecognised)
    }

    pub(crate) fn unregister(&self, device: &Fingerprint, wire: &Arc<Wire>) {
        let mut state = self.state();
        // A newer connection stays.
        let is_this = |open: &Arc<Wire>| Arc::ptr_eq(open, wire);
        if state.open.get(device).is_some_and(is_this) {
            state.open.remove(device);
        }
    }
}
