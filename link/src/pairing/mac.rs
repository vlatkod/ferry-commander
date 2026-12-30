// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Mac's side: it shows the code or the address, and decides who may try.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::constant_time::verify_slices_are_equal;
use zeroize::Zeroizing;

use super::words::{Side, Word};
use super::{
    Answers, Attempt, Code, Kind, MAX_FAILURES, PairingError, Question, Referee, Refusal, SOON,
    Said, exchange_on_mac, hear, lock, no, random,
};
use crate::{Devices, Fingerprint, Sender, Stranger};

/// How long a code or address can be used.
const OPEN: Duration = Duration::from_mins(2);

type Clock = Arc<dyn Fn() -> Duration + Send + Sync>;

/// Pairing on the Mac. Keep one of these for the whole app.
#[derive(Clone)]
pub struct MacPairing(Arc<Desk>);

struct Desk {
    devices: Devices,
    mac: Fingerprint,
    name: String,
    clock: Clock,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    screen: Option<Screen>,
    failures: u8,
    active: Option<Active>,
    /// Counts the attempts, to tell them apart.
    count: u64,
}

struct Screen {
    /// With the key, if a code is shown.
    key: Option<Zeroizing<[u8; 16]>>,
    kind: Kind,
    until: Duration,
    is_used: bool,
}

struct Active {
    number: u64,
    connection: Sender,
    has_ended: Option<PairingError>,
}

/// What the Mac shows now.
#[derive(Debug, Clone)]
pub struct Offer {
    /// The code, or `None` if the address is shown.
    pub code: Option<Code>,
    /// How long it can be used.
    pub time: Duration,
}

/// A clock that also goes on while the computer sleeps.
fn now() -> Duration {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    let clock = rustix::time::ClockId::Boottime;
    // On a Mac, this one goes on during sleep. `Instant` doesn't.
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    let clock = rustix::time::ClockId::Monotonic;
    let time = rustix::time::clock_gettime(clock);
    Duration::new(
        time.tv_sec.try_into().unwrap_or(0),
        time.tv_nsec.try_into().unwrap_or(0),
    )
}

impl MacPairing {
    /// With the fingerprint of this Mac, and the name that a phone gets once it is paired.
    #[must_use]
    pub fn new(devices: Devices, mac: Fingerprint, name: &str) -> Self {
        Self::with_clock(devices, mac, name, Arc::new(now))
    }

    pub(super) fn with_clock(devices: Devices, mac: Fingerprint, name: &str, clock: Clock) -> Self {
        Self(Arc::new(Desk {
            devices,
            mac,
            name: name.to_owned(),
            clock,
            state: Mutex::default(),
        }))
    }

    /// The person opens the screen, or asks for a new code. Ends an attempt that is running.
    ///
    /// Shows a code if there are addresses for it. Otherwise the screen shows the address, which
    /// the person types on the phone.
    ///
    /// # Errors
    ///
    /// Returns an error if there are no random numbers.
    pub fn open(&self, code: Option<(&[IpAddr], u16)>) -> Result<Offer, PairingError> {
        self.close();
        lock(&self.0.state).failures = 0;
        self.offer(code)
    }

    /// Shows something new after a failed attempt or when the time is over, without the person
    /// doing anything.
    ///
    /// # Errors
    ///
    /// Returns [`PairingError::TooMany`] if the person has to do something first.
    pub fn renew(&self, code: Option<(&[IpAddr], u16)>) -> Result<Offer, PairingError> {
        self.close();
        if lock(&self.0.state).failures >= MAX_FAILURES {
            return Err(PairingError::TooMany);
        }
        self.offer(code)
    }

    fn offer(&self, code: Option<(&[IpAddr], u16)>) -> Result<Offer, PairingError> {
        let key = random()?;
        let mut state = lock(&self.0.state);
        state.screen = Some(Screen {
            key: code.map(|_| Zeroizing::new(key)),
            kind: if code.is_some() {
                Kind::Code
            } else {
                Kind::Address
            },
            until: (self.0.clock)() + OPEN,
            is_used: false,
        });
        self.0.devices.let_strangers_in(true);
        let mut mac = [0; 16];
        mac.copy_from_slice(&self.0.mac.as_bytes()[..16]);
        Ok(Offer {
            code: code.map(|(addresses, port)| Code::new(addresses, port, key, mac)),
            time: OPEN,
        })
    }

    /// The screen was closed, or the Mac goes to sleep. Ends an attempt that is running.
    pub fn close(&self) {
        let mut state = lock(&self.0.state);
        self.0.shut(&mut state);
        if let Some(active) = &mut state.active {
            active.end(PairingError::Declined(Refusal::Declined));
        }
    }

    /// Talks to a phone that wants to pair. Give it a thread.
    ///
    /// # Errors
    ///
    /// Returns an error if this phone can't pair now. Has [`failures`](Self::failures) changed,
    /// then an attempt has failed, and the screen should say so.
    pub fn meet(&self, mut stranger: Stranger) -> Result<Question, PairingError> {
        let result = self.exchange(&mut stranger);
        match result {
            Ok((digits, referee)) => Ok(Question {
                digits,
                said: Arc::new(Said {
                    sender: stranger.sender(),
                    side: Side::Mac,
                    name: self.0.name.clone(),
                    answers: Mutex::new(Answers::default()),
                }),
                stranger,
                devices: self.0.devices.clone(),
                referee: Box::new(referee),
            }),
            Err(error) => {
                if let PairingError::Declined(why) = &error {
                    no(&stranger.sender(), Side::Mac, *why);
                }
                Err(error)
            }
        }
    }

    #[cfg(test)]
    pub(super) fn time(&self) -> Duration {
        (self.0.clock)()
    }

    /// How many attempts have failed since the person has opened the screen.
    #[must_use]
    pub fn failures(&self) -> u8 {
        lock(&self.0.state).failures
    }

    fn exchange(&self, stranger: &mut Stranger) -> Result<(super::Digits, Running), PairingError> {
        stranger.limit(SOON);
        let (kind, key) = match hear(stranger, Side::Phone)? {
            Word::StartWithCode(key) => (Kind::Code, Some(key)),
            Word::StartWithAddress => (Kind::Address, None),
            _ => return Err(super::out_of_order()),
        };
        let mut running = self.0.admit(kind, key.as_ref(), &stranger.sender())?;
        let attempt = Attempt {
            version: stranger.version,
            kind,
            mac: self.0.mac,
            phone: stranger.device,
            binding: stranger.binding,
        };
        let digits = exchange_on_mac(stranger, &attempt).map_err(|error| running.why(error))?;
        Ok((digits, running))
    }
}

impl Active {
    fn end(&mut self, why: PairingError) {
        self.has_ended.get_or_insert(why);
        self.connection.close();
    }
}

impl Desk {
    /// Nobody can begin any more.
    fn shut(&self, state: &mut State) {
        state.screen = None;
        self.devices.let_strangers_in(false);
    }

    /// Decides whether this phone may try, and takes the key away from everybody else.
    fn admit(
        self: &Arc<Self>,
        kind: Kind,
        key: Option<&[u8; 16]>,
        connection: &Sender,
    ) -> Result<Running, PairingError> {
        let refused = |why| Err(PairingError::Declined(why));
        let mut state = lock(&self.state);
        let state = &mut *state;
        let Some(screen) = &mut state.screen else {
            return refused(Refusal::NotOpen);
        };
        if screen.kind != kind {
            return refused(Refusal::OtherWay);
        }
        let is_right = match (&screen.key, key) {
            (Some(own), Some(key)) => verify_slices_are_equal(&own[..], key).is_ok(),
            (None, None) => true,
            _ => false,
        };
        if !is_right {
            return refused(Refusal::WrongKey);
        }
        if screen.is_used && kind == Kind::Code {
            // Two devices have seen the code, and nobody knows which one is the right one.
            if let Some(active) = &mut state.active {
                active.end(PairingError::CodeSeen);
            }
            return refused(Refusal::WrongKey);
        }
        if (self.clock)() >= screen.until {
            self.shut(state);
            return refused(Refusal::NotOpen);
        }
        if state.active.is_some() {
            return refused(Refusal::Busy);
        }
        screen.is_used = true;
        state.count += 1;
        state.active = Some(Active {
            number: state.count,
            connection: connection.clone(),
            has_ended: None,
        });
        Ok(Running {
            desk: Arc::clone(self),
            number: state.count,
            has_succeeded: false,
        })
    }
}

/// The one attempt that is running.
struct Running {
    desk: Arc<Desk>,
    number: u64,
    has_succeeded: bool,
}

impl Running {
    /// If this Mac has ended the attempt itself, that is the reason.
    fn why(&mut self, error: PairingError) -> PairingError {
        let state = lock(&self.desk.state);
        let active = state.active.as_ref();
        let active = active.filter(|active| active.number == self.number);
        active
            .and_then(|active| active.has_ended.clone())
            .unwrap_or(error)
    }
}

impl Referee for Running {
    fn decide(&mut self) -> Result<(), PairingError> {
        let mut state = lock(&self.desk.state);
        if let Some(why) = state.active.as_ref().and_then(|one| one.has_ended.clone()) {
            return Err(why);
        }
        state.active = None;
        state.failures = 0;
        self.has_succeeded = true;
        self.desk.shut(&mut state);
        Ok(())
    }

    fn why(&mut self, error: PairingError) -> PairingError {
        Self::why(self, error)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.has_succeeded {
            return;
        }
        let mut state = lock(&self.desk.state);
        state.active = None;
        state.failures = state.failures.saturating_add(1);
        // The key was used, and an address needs a new start by the screen too.
        self.desk.shut(&mut state);
    }
}
