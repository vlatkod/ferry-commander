// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phones over Wi-Fi: adding them, letting them in, and removing them. The rules are in
//! `docs/connection-security.md`.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use ferry_core::{Listener, Reception, WifiPhones};
use ferry_link::{
    Answerer, Code, Devices, Door, Fingerprint, Limits, LinkError, MacPairing, Paired,
    PairingError, Refusal, Stranger, random_number,
};

use crate::{CoreDevices, CoreKey, DeviceId};

/// A phone that was paired with this Mac. Printing it shows the name, so don't log it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Eq)]
pub struct PairedPhone {
    /// 16 random bytes from which its ID is made, see [`paired_id`].
    pub number: Vec<u8>,
    /// The 32 bytes by which this Mac recognises it.
    pub fingerprint: Vec<u8>,
    /// Its name. This is untrusted text.
    pub name: Option<String>,
}

/// The ID of a paired phone in the list of devices. `None` if the number doesn't have 16 bytes.
#[uniffi::export]
#[must_use]
pub fn paired_id(number: Vec<u8>) -> Option<Arc<DeviceId>> {
    let number = number.try_into().ok()?;
    Some(Arc::new(DeviceId(ferry_core::DeviceId::paired(number))))
}

/// One entry for Bonjour. Announce exactly this, only on this interface, and nothing else: the
/// names are random, so that nobody can tell whose Mac this is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WifiAnnouncement {
    /// The name of the service.
    pub name: String,
    /// The type of the service.
    pub service: String,
    /// The name of the host for this address, without `.local`.
    pub host: String,
    /// The four bytes of the address.
    pub address: Vec<u8>,
    /// The port.
    pub port: u16,
    /// The number of the network interface.
    pub interface: u32,
}

/// What happens while a phone is being added.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum PairingNews {
    /// A phone has connected. Ask the person. [`CoreWifi::answer`] takes the answer.
    Question {
        /// The six digits that the phone has to show too.
        digits: String,
    },
    /// The phone was added.
    Added {
        /// The phone.
        phone: PairedPhone,
    },
    /// This Mac is in another network now, so the code and the addresses are of no use any more.
    /// Open again.
    Moved,
    /// It didn't work. Nothing was added, and nobody can use the code any more.
    Failed {
        /// Why.
        reason: PairingFailure,
    },
}

/// Why a phone wasn't added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PairingFailure {
    /// The person has said no on this Mac.
    Declined,
    /// The person has said no on the phone.
    DeclinedOnPhone,
    /// Another device has used the same code.
    CodeSeen,
    /// Somebody could be in the middle.
    NotPrivate,
    /// It took too long.
    TooLate,
    /// One of the two couldn't save the other.
    NotSaved,
    /// The connection broke.
    Lost,
}

/// Why adding a phone can't begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[error("{self:?}")]
pub enum WifiProblem {
    /// This Mac isn't in a network that a phone could be in too.
    NoNetwork,
    /// The system has no port, no thread or no random numbers left, or the app quits.
    System,
}

/// What the app does for phones over Wi-Fi. All of this is called on other threads than the main
/// one, and never waits for it: another thread can be waiting for the answer. Don't call
/// [`CoreWifi`] from here.
#[uniffi::export(with_foreign)]
pub trait WifiApp: Send + Sync {
    /// Announces exactly these from now on, and nothing from before.
    fn announce(&self, entries: Vec<WifiAnnouncement>);

    /// Saves a phone for ever, in place of one with the same number. Returns whether that worked.
    fn save(&self, phone: PairedPhone) -> bool;

    /// Deletes the phone with this number for ever, if there is one. Returns whether it is really
    /// gone. Never called together with [`save`](Self::save).
    fn forget(&self, number: Vec<u8>) -> bool;

    /// Something has happened since [`CoreWifi::open`] was called. `attempt` is what that has
    /// returned.
    fn show(&self, attempt: u64, news: PairingNews);
}

/// What the screen for adding a phone shows.
#[derive(Clone, uniffi::Record)]
pub struct PairingOffer {
    /// The number of this attempt, for [`WifiApp::show`].
    pub attempt: u64,
    /// The code, or `None` if the person has to type an address.
    pub code: Option<Arc<PairingCode>>,
    /// The addresses to type, with the port. The most likely one comes first.
    pub addresses: Vec<String>,
    /// For how many seconds it can be used.
    pub seconds: u32,
}

/// The QR code. It holds a key, so it is an object that shows nothing when it is printed.
#[derive(uniffi::Object)]
pub struct PairingCode(pub(crate) Code);

#[uniffi::export]
impl PairingCode {
    /// The squares, line by line. Black ones are `true`. The white border of four squares isn't
    /// part of it.
    #[must_use]
    pub fn squares(&self) -> Vec<Vec<bool>> {
        self.0.squares().unwrap_or_default()
    }
}

/// The person on the phone has two minutes to answer. If the connection ends then, that was why.
const PATIENCE: Duration = Duration::from_secs(119);

/// The phones over Wi-Fi. Create one for the whole app.
///
/// Every method can block for some seconds, so never call one on the main thread.
#[derive(uniffi::Object)]
pub struct CoreWifi(Arc<Inside>);

struct Inside {
    app: Arc<dyn WifiApp>,
    phones: WifiPhones,
    devices: Devices,
    known: Mutex<Vec<Known>>,
    desk: OnceLock<Desk>,
    screen: Mutex<Screen>,
    /// Never locked together with another one, except by [`Inside::listen`].
    listener: Mutex<Listening>,
}

/// A phone that may connect.
#[derive(Clone)]
struct Known {
    number: [u8; 16],
    fingerprint: Fingerprint,
    name: Option<String>,
}

impl Known {
    fn read(phone: PairedPhone) -> Option<Self> {
        let fingerprint: [u8; Fingerprint::LENGTH] = phone.fingerprint.try_into().ok()?;
        Some(Self {
            number: phone.number.try_into().ok()?,
            fingerprint: Fingerprint::new(fingerprint),
            name: phone.name,
        })
    }

    fn id(&self) -> ferry_core::DeviceId {
        ferry_core::DeviceId::paired(self.number)
    }

    fn for_core(&self) -> ferry_core::PairedPhone {
        ferry_core::PairedPhone {
            id: self.id(),
            fingerprint: self.fingerprint,
            name: self.name.clone(),
        }
    }

    fn for_app(&self) -> PairedPhone {
        PairedPhone {
            number: self.number.to_vec(),
            fingerprint: self.fingerprint.as_bytes().to_vec(),
            name: self.name.clone(),
        }
    }
}

/// Needs the key of this Mac.
struct Desk {
    pairing: MacPairing,
    door: Door,
}

#[derive(Default)]
struct Screen {
    attempt: u64,
    is_open: bool,
    answerer: Option<Answerer>,
    /// The addresses that are shown.
    offered: Vec<Ipv4Addr>,
}

#[derive(Default)]
struct Listening {
    listener: Option<Listener>,
    has_ended: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[uniffi::export]
impl CoreWifi {
    /// Lists the phones that were paired before. They can't connect until [`start`](Self::start)
    /// was called. One with a wrong number or fingerprint is left out.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(devices: &CoreDevices, phones: Vec<PairedPhone>, app: Arc<dyn WifiApp>) -> Self {
        let known: Vec<_> = phones.into_iter().filter_map(Known::read).collect();
        for phone in &known {
            devices.wifi.add(phone.for_core());
        }
        Self(Arc::new(Inside {
            app,
            phones: devices.wifi.clone(),
            devices: Devices::new(known.iter().map(|phone| phone.fingerprint)),
            known: Mutex::new(known),
            desk: OnceLock::new(),
            screen: Mutex::default(),
            listener: Mutex::default(),
        }))
    }

    /// Lets the paired phones connect from now on. Only the first call counts. `name` is what a
    /// phone calls this Mac. It gets to know that after both sides have agreed.
    ///
    /// # Errors
    ///
    /// Returns `System` if this Mac can't listen.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn start(&self, key: &CoreKey, name: String) -> Result<(), WifiProblem> {
        let inside = &self.0;
        if inside.desk.get().is_none() {
            let mac = key.key.public_key().fingerprint();
            let devices = inside.devices.clone();
            let door = Door::new(Arc::clone(&key.key), devices.clone(), Limits::default());
            let desk = Desk {
                pairing: MacPairing::new(devices, mac, &name),
                door: door.map_err(|_| WifiProblem::System)?,
            };
            // Another call can have been faster, with the same key.
            let _ = inside.desk.set(desk);
        }
        inside.listen()
    }

    /// The person wants to add a phone, or wants another code. Whatever ran before is over.
    ///
    /// # Errors
    ///
    /// Returns an error if no phone could reach this Mac. Call [`close`](Self::close) also then.
    pub fn open(&self, with_code: bool) -> Result<PairingOffer, WifiProblem> {
        let inside = &self.0;
        let desk = inside.desk.get().ok_or(WifiProblem::System)?;
        let attempt = inside.turn(true);
        inside.listen()?;
        let (addresses, port) = {
            let listening = lock(&inside.listener);
            let listener = listening.listener.as_ref().ok_or(WifiProblem::System)?;
            (listener.addresses(), listener.port())
        };
        if addresses.is_empty() {
            desk.pairing.close();
            return Err(WifiProblem::NoNetwork);
        }
        lock(&inside.screen).offered.clone_from(&addresses);
        let to_type = addresses.iter().map(|address| format!("{address}:{port}"));
        let to_type = to_type.collect();
        let addresses: Vec<_> = addresses.into_iter().map(IpAddr::from).collect();
        let offer = desk
            .pairing
            .open(with_code.then_some((&addresses[..], port)));
        let offer = offer.map_err(|_| WifiProblem::System)?;
        Ok(PairingOffer {
            attempt,
            code: offer.code.map(|code| Arc::new(PairingCode(code))),
            addresses: to_type,
            seconds: offer.time.as_secs().try_into().unwrap_or(u32::MAX),
        })
    }

    /// The person has closed the screen. Nobody can be added any more.
    pub fn close(&self) {
        self.0.turn(false);
        if let Some(desk) = self.0.desk.get() {
            desk.pairing.close();
        }
        // It only ends something, so nothing can go wrong.
        let _ = self.0.listen();
    }

    /// The answer to [`PairingNews::Question`]. Only the first one counts.
    pub fn answer(&self, attempt: u64, is_allowed: bool) {
        let screen = lock(&self.0.screen);
        let answerer = screen.answerer.clone();
        let answerer = answerer.filter(|_| screen.attempt == attempt && screen.is_open);
        drop(screen);
        match answerer {
            Some(answerer) if is_allowed => answerer.equal(),
            Some(answerer) => answerer.decline(),
            None => {}
        }
    }

    /// Forgets a phone, and ends its connection at once. It can't connect any more, even if this
    /// returns `false`: then it couldn't be deleted from the storage.
    #[must_use]
    pub fn remove(&self, number: Vec<u8>) -> bool {
        let (phone, is_gone) = {
            // The storage comes first, and under the lock that saving needs too.
            let mut known = lock(&self.0.known);
            let place = known.iter().position(|phone| phone.number[..] == number);
            let phone = place.map(|place| known.remove(place));
            (phone, self.0.app.forget(number))
        };
        let Some(phone) = phone else { return is_gone };
        // In this order, so that the phone gets to know why.
        self.0.phones.remove(&phone.id());
        match self.0.desk.get() {
            Some(desk) => desk.pairing.remove(&phone.fingerprint),
            None => self.0.devices.remove(&phone.fingerprint),
        }
        // It may have been added again right in between, with another number.
        let is_gone = self.0.forget(&phone.fingerprint) && is_gone;
        let _ = self.0.listen();
        is_gone
    }

    /// Says goodbye to all phones before this Mac sleeps, and ends adding one. They connect again
    /// by themselves.
    pub fn rest(&self) {
        self.close();
        self.0.phones.disconnect_all(ferry_core::Farewell::Ended);
    }

    /// Says goodbye to all phones. For quitting, after everything else has ended. Nothing works
    /// any more after this.
    pub fn shut_down(&self) {
        self.close();
        let listener = {
            let mut listening = lock(&self.0.listener);
            listening.has_ended = true;
            listening.listener.take()
        };
        drop(listener);
        self.0.phones.disconnect_all(ferry_core::Farewell::Ended);
    }
}

impl Inside {
    /// Begins the next attempt, or ends the last one. What still comes from it isn't shown.
    fn turn(&self, is_open: bool) -> u64 {
        let mut screen = lock(&self.screen);
        screen.attempt += 1;
        screen.is_open = is_open;
        screen.answerer = None;
        screen.offered.clear();
        screen.attempt
    }

    /// Listens if a phone is being added or could connect, and only then.
    fn listen(self: &Arc<Self>) -> Result<(), WifiProblem> {
        let mut listening = lock(&self.listener);
        let is_needed = lock(&self.screen).is_open || !lock(&self.known).is_empty();
        if !is_needed || listening.has_ended {
            // Waits until nothing is announced any more.
            listening.listener = None;
            return if listening.has_ended {
                Err(WifiProblem::System)
            } else {
                Ok(())
            };
        }
        let Some(desk) = self.desk.get() else {
            return Ok(());
        };
        if listening.listener.is_none() {
            let app = Arc::new(Arriving(Arc::downgrade(self)));
            let listener = Listener::start(desk.door.clone(), self.phones.clone(), app);
            listening.listener = Some(listener.map_err(|_| WifiProblem::System)?);
        }
        Ok(())
    }

    /// Shows this if the screen is still about the same attempt.
    fn show(&self, attempt: u64, news: PairingNews) {
        let is_shown = {
            let screen = lock(&self.screen);
            screen.is_open && screen.attempt == attempt
        };
        if is_shown {
            self.app.show(attempt, news);
        }
    }

    fn pair(self: &Arc<Self>, stranger: Stranger) {
        let Some(desk) = self.desk.get() else { return };
        let began = Instant::now();
        let failures = desk.pairing.failures();
        let question = desk.pairing.meet(stranger);
        let question = match question {
            Ok(question) => question,
            Err(error) => {
                // Others were refused without any harm, and the right phone can still come. If one of
                // them has ended a running attempt, that one says so itself.
                let is_other = matches!(
                    error,
                    PairingError::Declined(
                        Refusal::WrongKey | Refusal::OtherWay | Refusal::Busy | Refusal::NotOpen
                    )
                );
                if !is_other && desk.pairing.failures() > failures {
                    let attempt = lock(&self.screen).attempt;
                    let reason = reason(&error);
                    self.show(attempt, PairingNews::Failed { reason });
                }
                return;
            }
        };
        let attempt = {
            let mut screen = lock(&self.screen);
            screen.answerer = Some(question.answerer());
            screen.attempt
        };
        let digits = question.digits().to_string();
        self.show(attempt, PairingNews::Question { digits });
        let mut added = None;
        let result = question.wait(
            |paired| {
                added = self.save(paired);
                added.is_some()
            },
            |paired| {
                self.forget(&paired.device);
            },
        );
        let news = match (result, added) {
            (Ok(_), Some(phone)) => PairingNews::Added { phone },
            (Err(error), _) => PairingNews::Failed {
                reason: reason_after(&error, began.elapsed()),
            },
            (Ok(_), None) => PairingNews::Failed {
                reason: PairingFailure::NotSaved,
            },
        };
        self.show(attempt, news);
        // The screen can have been closed meanwhile. Whether a phone is known is certain only now.
        let _ = self.listen();
    }

    /// The addresses that are shown don't lead here any more. Whoever compares digits already is
    /// connected.
    fn check_offer(&self, addresses: &[Ipv4Addr]) {
        let attempt = {
            let screen = lock(&self.screen);
            let is_shown = screen.is_open && screen.answerer.is_none();
            let is_same = screen.offered.iter().all(|one| addresses.contains(one))
                && addresses.iter().all(|one| screen.offered.contains(one));
            if !is_shown || screen.offered.is_empty() || is_same {
                return;
            }
            screen.attempt
        };
        self.show(attempt, PairingNews::Moved);
    }

    /// The phone connects right after this, so it has to be in both lists by then.
    fn save(&self, paired: &Paired) -> Option<PairedPhone> {
        let mut known = lock(&self.known);
        let old = known
            .iter()
            .position(|phone| phone.fingerprint == paired.device);
        // It keeps its number, and with that the history of its imports.
        let number = match old {
            Some(old) => known[old].number,
            None => random_number().ok()?,
        };
        let phone = Known {
            number,
            fingerprint: paired.device,
            name: Some(paired.name.clone()).filter(|name| !name.is_empty()),
        };
        let for_app = phone.for_app();
        if !self.app.save(for_app.clone()) {
            return None;
        }
        self.phones.add(phone.for_core());
        match old {
            Some(old) => known[old] = phone,
            None => known.push(phone),
        }
        Some(for_app)
    }

    /// Returns whether it is gone for good.
    fn forget(&self, phone: &Fingerprint) -> bool {
        let (phone, is_gone) = {
            let mut known = lock(&self.known);
            let place = known.iter().position(|one| one.fingerprint == *phone);
            let Some(place) = place else { return true };
            let phone = known.remove(place);
            let is_gone = self.app.forget(phone.number.to_vec());
            (phone, is_gone)
        };
        self.phones.remove(&phone.id());
        is_gone
    }
}

fn reason_after(error: &PairingError, time: Duration) -> PairingFailure {
    match error {
        // Nobody has answered on the phone. For the connection, that is the same.
        PairingError::Link(LinkError::Lost) if time >= PATIENCE => PairingFailure::TooLate,
        error => reason(error),
    }
}

fn reason(error: &PairingError) -> PairingFailure {
    match error {
        PairingError::Declined(Refusal::Declined) => PairingFailure::Declined,
        PairingError::Refused(Refusal::Declined) => PairingFailure::DeclinedOnPhone,
        PairingError::Declined(Refusal::NotSaved) | PairingError::Refused(Refusal::NotSaved) => {
            PairingFailure::NotSaved
        }
        PairingError::Declined(Refusal::NotOpen) => PairingFailure::TooLate,
        PairingError::CodeSeen => PairingFailure::CodeSeen,
        PairingError::NotPrivate => PairingFailure::NotPrivate,
        PairingError::Declined(_)
        | PairingError::Refused(_)
        | PairingError::Running
        | PairingError::TooMany
        | PairingError::NoRandom
        | PairingError::Link(_) => PairingFailure::Lost,
    }
}

/// What the listener tells. It must not keep the listener alive.
struct Arriving(Weak<Inside>);

impl Reception for Arriving {
    fn announce(&self, entries: &[ferry_core::Announcement]) {
        let Some(inside) = self.0.upgrade() else {
            return;
        };
        let addresses: Vec<_> = entries.iter().map(|entry| *entry.address.ip()).collect();
        let entries = entries.iter().map(|entry| WifiAnnouncement {
            name: entry.name.clone(),
            service: ferry_core::SERVICE.into(),
            host: entry.host.clone(),
            address: entry.address.ip().octets().to_vec(),
            port: entry.address.port(),
            interface: entry.interface,
        });
        inside.app.announce(entries.collect());
        inside.check_offer(&addresses);
    }

    fn stranger(&self, stranger: Stranger) {
        if let Some(inside) = self.0.upgrade() {
            inside.pair(stranger);
        }
    }
}

#[cfg(test)]
mod tests;
