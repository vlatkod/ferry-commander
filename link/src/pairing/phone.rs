// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The phone's side: it connects, after its person agreed.

use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::words::{Side, Word};
use super::{
    Answers, Attempt, Clock, Code, Kind, LONGEST, MAX_FAILURES, PairingError, Question, Referee,
    Refusal, SOON, Said, exchange_on_phone, lock, no,
};
use crate::clock::now;
use crate::{Devices, Fingerprint, PrivateKey, Sender, Stranger, WhichMac, connect_to_pair};

/// Pairing on the phone. Keep one of these for the whole app.
#[derive(Clone)]
pub struct PhonePairing(Arc<Desk>);

struct Desk {
    macs: Devices,
    name: String,
    clock: Clock,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    failures: u8,
    count: u64,
    active: Option<Active>,
}

/// The attempt that is running.
struct Active {
    number: u64,
    /// The Mac and the connection, once there is one.
    mac: Option<(Fingerprint, Sender)>,
    until: Duration,
}

/// How the person has found the Mac.
#[derive(Debug, Clone, Copy)]
pub enum Way<'a> {
    /// With the scanner of the app.
    Code(&'a Code),
    /// By typing the address that the Mac shows.
    Address,
}

impl PhonePairing {
    /// With the Macs that this phone knows, and the name that a Mac gets once it is paired.
    #[must_use]
    pub fn new(macs: Devices, name: &str) -> Self {
        Self::with_clock(macs, name, Arc::new(now))
    }

    pub(super) fn with_clock(macs: Devices, name: &str, clock: Clock) -> Self {
        Self(Arc::new(Desk {
            macs,
            name: name.to_owned(),
            clock,
            state: Mutex::default(),
        }))
    }

    /// The person has opened the screen for pairing. Never call this by itself after a failure.
    pub fn open(&self) {
        self.close();
        lock(&self.0.state).failures = 0;
    }

    /// The person has closed the screen. Ends an attempt that is running, and tells the Mac.
    pub fn close(&self) {
        // Not while the state is locked.
        let active = lock(&self.0.state).active.take();
        if let Some((_, connection)) = active.and_then(|active| active.mac) {
            no(&connection, Side::Phone, Refusal::Declined);
        }
    }

    /// Removes a Mac, also if this phone is pairing with it again right now. Delete it from the
    /// storage first.
    pub fn remove(&self, mac: &Fingerprint) {
        let is_this = |active: &Active| active.mac.as_ref().is_some_and(|(one, _)| one == mac);
        let is_pairing = lock(&self.0.state).active.as_ref().is_some_and(is_this);
        if is_pairing {
            self.close();
        }
        self.0.macs.remove(mac);
    }

    /// Asks the Mac at the other end of `socket` to pair. **Call this only after the person has
    /// agreed to give a Mac access.** A code can come from anybody.
    ///
    /// A code works once. So try its next address only after [`LinkError::NotRecognised`], which
    /// means that another device was there, or if no connection was possible at all. After any
    /// other error, the person scans a new one.
    ///
    /// [`LinkError::NotRecognised`]: crate::LinkError::NotRecognised
    ///
    /// # Errors
    ///
    /// Returns [`PairingError::TooMany`] after three failures, until the person starts again
    /// with [`open`](Self::open).
    pub fn connect(
        &self,
        socket: TcpStream,
        key: Arc<dyn PrivateKey>,
        way: Way<'_>,
        time: Duration,
    ) -> Result<Question, PairingError> {
        let mut running = self.begin()?;
        let phone = key.public_key().fingerprint();
        let (kind, which, start) = match way {
            Way::Code(code) => (
                Kind::Code,
                WhichMac::FromCode(code.mac),
                Word::StartWithCode(*code.key),
            ),
            Way::Address => (
                Kind::Address,
                WhichMac::AnyWithComparison,
                Word::StartWithAddress,
            ),
        };
        let mut stranger = connect_to_pair(socket, key, which, time)?;
        running.has_connected(&stranger)?;
        stranger.limit(SOON);
        stranger.send(&start.encode(Side::Phone))?;
        let attempt = Attempt {
            version: stranger.version,
            kind,
            mac: stranger.device,
            phone,
            binding: stranger.binding,
        };
        let digits = match exchange_on_phone(&mut stranger, &attempt, &mut running.counts) {
            Ok(digits) => digits,
            Err(error) => {
                if error == PairingError::NotPrivate {
                    no(&stranger.sender(), Side::Phone, Refusal::Declined);
                }
                return Err(running.why(error));
            }
        };
        Ok(Question {
            digits,
            said: Arc::new(Said {
                sender: stranger.sender(),
                side: Side::Phone,
                name: self.0.name.clone(),
                answers: Mutex::new(Answers::default()),
            }),
            stranger,
            devices: self.0.macs.clone(),
            referee: Box::new(running),
        })
    }

    /// How many attempts have failed since the person has opened the screen.
    #[must_use]
    pub fn failures(&self) -> u8 {
        lock(&self.0.state).failures
    }

    fn begin(&self) -> Result<Running, PairingError> {
        let mut state = lock(&self.0.state);
        if state.failures >= MAX_FAILURES {
            return Err(PairingError::TooMany);
        }
        if state.active.is_some() {
            return Err(PairingError::Running);
        }
        state.count += 1;
        state.active = Some(Active {
            number: state.count,
            mac: None,
            until: (self.0.clock)() + LONGEST,
        });
        Ok(Running {
            desk: Arc::clone(&self.0),
            number: state.count,
            counts: false,
        })
    }
}

/// The one attempt that is running.
struct Running {
    desk: Arc<Desk>,
    number: u64,
    /// Whether it counts as failed if it ends now.
    counts: bool,
}

impl Running {
    fn is_active(&self, state: &State) -> bool {
        let active = state.active.as_ref();
        active.is_some_and(|active| active.number == self.number)
    }

    fn has_connected(&self, mac: &Stranger) -> Result<(), PairingError> {
        let mut state = lock(&self.desk.state);
        let is_active = self.is_active(&state);
        match &mut state.active {
            Some(active) if is_active => active.mac = Some((mac.device, mac.sender())),
            _ => return Err(PairingError::Declined(Refusal::Declined)),
        }
        Ok(())
    }
}

impl Referee for Running {
    fn decide(&mut self) -> Result<(), PairingError> {
        let mut state = lock(&self.desk.state);
        if !self.is_active(&state) {
            return Err(PairingError::Declined(Refusal::Declined));
        }
        let until = state.active.as_ref().map(|active| active.until);
        if until.is_some_and(|until| (self.desk.clock)() >= until) {
            // The phone has slept meanwhile. Dropping this counts the attempt.
            return Err(PairingError::Declined(Refusal::NotOpen));
        }
        state.active = None;
        state.failures = 0;
        self.counts = false;
        Ok(())
    }

    fn why(&self, error: PairingError) -> PairingError {
        if self.is_active(&lock(&self.desk.state)) {
            error
        } else {
            PairingError::Declined(Refusal::Declined)
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut state = lock(&self.desk.state);
        // If the person has closed the screen, they start again themselves.
        if self.is_active(&state) {
            state.active = None;
            if self.counts {
                state.failures = state.failures.saturating_add(1);
            }
        }
    }
}
