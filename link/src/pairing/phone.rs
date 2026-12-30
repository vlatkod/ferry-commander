// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The phone's side: it connects, after its person agreed.

use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::words::{Side, Word};
use super::{
    Answers, Attempt, Code, Kind, MAX_FAILURES, PairingError, Question, Referee, Refusal, SOON,
    Said, exchange_on_phone, lock, no,
};
use crate::{Devices, PrivateKey, Sender, WhichMac, connect_to_pair};

/// Pairing on the phone. Keep one of these for the whole app.
#[derive(Clone)]
pub struct PhonePairing(Arc<Desk>);

struct Desk {
    macs: Devices,
    name: String,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    failures: u8,
    count: u64,
    /// The attempt that is running, and its connection once there is one.
    active: Option<(u64, Option<Sender>)>,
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
        Self(Arc::new(Desk {
            macs,
            name: name.to_owned(),
            state: Mutex::default(),
        }))
    }

    /// The person has opened the screen for pairing. Never call this by itself after a failure.
    pub fn open(&self) {
        self.close();
        lock(&self.0.state).failures = 0;
    }

    /// The person has closed the screen. Ends an attempt that is running.
    pub fn close(&self) {
        let mut state = lock(&self.0.state);
        if let Some((_, Some(connection))) = state.active.take() {
            connection.close();
        }
    }

    /// Asks the Mac at the other end of `socket` to pair. **Call this only after the person has
    /// agreed to give a Mac access.** A code can come from anybody.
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
        running.has_connected(stranger.sender())?;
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
            return Err(PairingError::Declined(Refusal::Busy));
        }
        state.count += 1;
        state.active = Some((state.count, None));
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
        matches!(state.active, Some((number, _)) if number == self.number)
    }

    fn has_connected(&self, connection: Sender) -> Result<(), PairingError> {
        let mut state = lock(&self.desk.state);
        if !self.is_active(&state) {
            return Err(PairingError::Declined(Refusal::Declined));
        }
        state.active = Some((self.number, Some(connection)));
        Ok(())
    }
}

impl Referee for Running {
    fn decide(&mut self) -> Result<(), PairingError> {
        let mut state = lock(&self.desk.state);
        if !self.is_active(&state) {
            return Err(PairingError::Declined(Refusal::Declined));
        }
        state.active = None;
        state.failures = 0;
        self.counts = false;
        Ok(())
    }

    fn why(&mut self, error: PairingError) -> PairingError {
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
        if self.is_active(&state) {
            state.active = None;
        }
        if self.counts {
            state.failures = state.failures.saturating_add(1);
        }
    }
}
