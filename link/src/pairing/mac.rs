// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Mac's side: it shows the code or the address, and decides who may try.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use aws_lc_rs::constant_time::verify_slices_are_equal;
use zeroize::Zeroizing;

use super::code::is_useful;
use super::words::{Side, Word};
use super::{
    Answers, Attempt, Clock, Code, Kind, LONGEST, MAX_FAILURES, PairingError, Question, Referee,
    Refusal, SOON, Said, exchange_on_mac, hear, lock, no, random,
};
use crate::clock::now;
use crate::{Devices, Fingerprint, Sender, Stranger};

/// How long a code or address can be used.
const OPEN: Duration = Duration::from_mins(2);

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
    device: Fingerprint,
    connection: Sender,
    until: Duration,
    /// Both persons have confirmed, and the phone is being stored.
    is_decided: bool,
    /// The person has removed the phone meanwhile.
    is_removed: bool,
    /// Why this Mac has ended the attempt. The attempt knows it too.
    why: Arc<OnceLock<PairingError>>,
}

/// What the Mac shows now.
#[derive(Debug, Clone)]
pub struct Offer {
    /// The code, or `None` if the address is shown.
    pub code: Option<Code>,
    /// How long it can be used.
    pub time: Duration,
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
        self.offer(code, |state| {
            state.failures = 0;
            Ok(())
        })
    }

    /// Shows something new after a failed attempt or when the time is over, without the person
    /// doing anything.
    ///
    /// # Errors
    ///
    /// Returns [`PairingError::Running`] if somebody is pairing right now. Nothing changes then,
    /// so call it again after the attempt has ended. Returns [`PairingError::TooMany`] if the
    /// person has to do something first.
    pub fn renew(&self, code: Option<(&[IpAddr], u16)>) -> Result<Offer, PairingError> {
        self.offer(code, |state| {
            if state.active.is_some() {
                return Err(PairingError::Running);
            }
            if state.failures >= MAX_FAILURES {
                return Err(PairingError::TooMany);
            }
            Ok(())
        })
    }

    fn offer(
        &self,
        code: Option<(&[IpAddr], u16)>,
        check: impl FnOnce(&mut State) -> Result<(), PairingError>,
    ) -> Result<Offer, PairingError> {
        let key = random()?;
        let code = code.filter(|(addresses, _)| addresses.iter().any(is_useful));
        let mut state = lock(&self.0.state);
        check(&mut state)?;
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
        self.0.devices.let_strangers_in(OPEN);
        let mut mac = [0; 16];
        mac.copy_from_slice(&self.0.mac.as_bytes()[..16]);
        Ok(Offer {
            code: code.map(|(addresses, port)| Code::new(addresses, port, key, mac)),
            time: OPEN,
        })
    }

    /// The screen was closed, or the Mac goes to sleep. Ends an attempt that is running, and
    /// tells the phone.
    pub fn close(&self) {
        let ended = {
            let mut state = lock(&self.0.state);
            self.0.shut(&mut state);
            state.end(PairingError::Declined(Refusal::Declined))
        };
        tell(ended, Refusal::Declined);
    }

    /// Removes a phone, also if it is pairing again right now. Delete it from the storage first.
    pub fn remove(&self, phone: &Fingerprint) {
        let ended = {
            let mut state = lock(&self.0.state);
            let active = state.active.as_mut().filter(|one| one.device == *phone);
            let is_this = active.is_some();
            if let Some(active) = active {
                active.is_removed = true;
            }
            let why = PairingError::Declined(Refusal::Declined);
            let ended = is_this.then(|| state.end(why)).flatten();
            self.0.devices.remove(phone);
            ended
        };
        tell(ended, Refusal::Declined);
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
        let running = self.0.admit(kind, key.as_ref(), stranger)?;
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

impl State {
    /// Ends the attempt that is running, if there is one. It has failed, and from now on it has no
    /// influence any more, even if its thread notices that much later.
    ///
    /// Call [`tell`] with the result, after the lock is free.
    #[must_use]
    fn end(&mut self, why: PairingError) -> Option<Sender> {
        let active = self.active.take_if(|active| !active.is_decided)?;
        let _ = active.why.set(why);
        self.failures = self.failures.saturating_add(1);
        Some(active.connection)
    }
}

/// Says to the phone why its attempt has ended, and ends the connection.
fn tell(ended: Option<Sender>, why: Refusal) {
    if let Some(connection) = ended {
        no(&connection, Side::Mac, why);
    }
}

impl Desk {
    /// Nobody can begin any more.
    fn shut(&self, state: &mut State) {
        state.screen = None;
        self.devices.keep_strangers_out();
    }

    /// Decides whether this phone may try, and takes the key away from everybody else.
    fn admit(
        self: &Arc<Self>,
        kind: Kind,
        key: Option<&[u8; 16]>,
        stranger: &Stranger,
    ) -> Result<Running, PairingError> {
        let refused = |why| Err(PairingError::Declined(why));
        let mut guard = lock(&self.state);
        let state = &mut *guard;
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
            let device = state.active.as_ref().map(|active| active.device);
            if device == Some(stranger.device) {
                // The same phone tries again, because it has lost its first connection.
                return refused(Refusal::Busy);
            }
            // Two devices have seen the code, and nobody knows which one is the right one.
            self.shut(state);
            let ended = state.end(PairingError::CodeSeen);
            drop(guard);
            tell(ended, Refusal::WrongKey);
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
        let why = Arc::default();
        state.active = Some(Active {
            number: state.count,
            device: stranger.device,
            connection: stranger.sender(),
            until: (self.clock)() + LONGEST,
            is_decided: false,
            is_removed: false,
            why: Arc::clone(&why),
        });
        Ok(Running {
            desk: Arc::clone(self),
            number: state.count,
            why,
        })
    }
}

/// The one attempt that is running.
struct Running {
    desk: Arc<Desk>,
    number: u64,
    why: Arc<OnceLock<PairingError>>,
}

impl Running {
    /// This attempt, if it still counts. It doesn't any more after this.
    fn take(&self, state: &mut State) -> Option<Active> {
        state.active.take_if(|active| active.number == self.number)
    }
}

impl Referee for Running {
    fn decide(&mut self) -> Result<(), PairingError> {
        let mut state = lock(&self.desk.state);
        let active = state.active.as_ref();
        let active = active.filter(|active| active.number == self.number);
        if active.is_some_and(|active| (self.desk.clock)() >= active.until) {
            // The Mac has slept meanwhile. Dropping this counts the attempt.
            return Err(PairingError::Declined(Refusal::NotOpen));
        }
        let is_this = |active: &&mut Active| active.number == self.number;
        let Some(active) = state.active.as_mut().filter(is_this) else {
            let ended = PairingError::Declined(Refusal::Declined);
            return Err(self.why(ended));
        };
        active.is_decided = true;
        state.failures = 0;
        self.desk.shut(&mut state);
        Ok(())
    }

    fn add(&mut self, phone: Fingerprint) -> bool {
        let mut state = lock(&self.desk.state);
        let active = self.take(&mut state);
        let is_known = active.is_some_and(|active| !active.is_removed);
        if is_known {
            // Under the same lock as removing it.
            self.desk.devices.add(phone);
        }
        is_known
    }

    fn why(&self, error: PairingError) -> PairingError {
        self.why.get().cloned().unwrap_or(error)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut state = lock(&self.desk.state);
        if self
            .take(&mut state)
            .is_some_and(|active| !active.is_decided)
        {
            state.failures = state.failures.saturating_add(1);
            // The key was used, and an address needs a new start by the screen too.
            self.desk.shut(&mut state);
        }
    }
}
