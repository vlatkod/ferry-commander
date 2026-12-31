// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Adding phones on the Mac, letting them in, and removing them. The rules are in
//! `docs/connection-security.md`. Both apps on the Mac use this, so there is only one place that
//! decides who may connect.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use ferry_link::{
    Answerer, Code, Devices, Digits, Door, Fingerprint, Limits, LinkError, MacPairing, Paired,
    PairingError, PrivateKey, Refusal, Stranger, random_number,
};

use super::listen::{Announcement, Listener, Reception};
use super::mac::{PairedPhone, WifiPhones};
use crate::DeviceId;
use ferry_messages::Farewell;

/// A phone that may connect, as an app stores it. Printing it shows the name, so don't log it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneRecord {
    /// Random bytes from which its ID is made, see [`DeviceId::paired`].
    pub number: [u8; 16],
    /// How this Mac recognises it.
    pub fingerprint: Fingerprint,
    /// Its name. This is untrusted text.
    pub name: Option<String>,
}

impl PhoneRecord {
    /// Its ID in the list of devices.
    #[must_use]
    pub fn id(&self) -> DeviceId {
        DeviceId::paired(self.number)
    }

    /// For [`WifiPhones`].
    #[must_use]
    pub fn for_list(&self) -> PairedPhone {
        PairedPhone {
            id: self.id(),
            fingerprint: self.fingerprint,
            name: self.name.clone(),
        }
    }
}

/// What happens while a phone is being added.
#[derive(Debug, Clone)]
pub enum PairingNews {
    /// A phone has connected. Ask the person. [`PhoneDesk::answer`] takes the answer.
    Question(Digits),
    /// The phone was added.
    Added(PhoneRecord),
    /// This Mac is in another network now, so the code and the addresses are of no use any more.
    /// Open again.
    Moved,
    /// It didn't work. Nothing was added, and nobody can use the code any more.
    Failed(PairingFailure),
}

/// Why a phone wasn't added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// Why adding a phone, or listening, can't begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WifiProblem {
    /// This Mac isn't in a network that a phone could be in too.
    #[error("this Mac is in no network")]
    NoNetwork,
    /// The system has no port, no thread or no random numbers left, or the app quits.
    #[error("the system refuses to listen")]
    System,
}

/// What the app does for phones over Wi-Fi. All of this is called on threads that nobody else may
/// wait for. Don't call [`PhoneDesk`] from here.
pub trait DeskApp: Send + Sync + 'static {
    /// Announces exactly these from now on, and nothing from before.
    fn announce(&self, entries: &[Announcement]);

    /// Saves a phone for ever, in place of one with the same number. Returns whether that worked.
    fn save(&self, phone: &PhoneRecord) -> bool;

    /// Deletes the phone with this number for ever, if there is one. Returns whether it is really
    /// gone. Never called together with [`save`](Self::save).
    fn forget(&self, number: &[u8; 16]) -> bool;

    /// Something has happened since [`PhoneDesk::open`] was called. `attempt` is what that has
    /// returned.
    fn show(&self, attempt: u64, news: PairingNews);
}

/// What the screen for adding a phone shows.
pub struct PairingOffer {
    /// The number of this attempt, for [`DeskApp::show`].
    pub attempt: u64,
    /// The code, or `None` if the person has to type an address. It holds a key.
    pub code: Option<Code>,
    /// The addresses to type, with the port. The most likely one comes first.
    pub addresses: Vec<String>,
    /// For how long it can be used.
    pub time: Duration,
}

/// The person on the phone has two minutes to answer. If the connection ends then, that was why.
const PATIENCE: Duration = Duration::from_secs(119);

/// So many names of a phone are saved in this time.
const NAMES_SAVED: u32 = 5;
const NAMES_FOR: Duration = Duration::from_mins(1);

/// The phones over Wi-Fi. Create one for the whole app.
///
/// Every method can block for some seconds.
pub struct PhoneDesk(Arc<Inside>);

struct Inside {
    app: Arc<dyn DeskApp>,
    phones: WifiPhones,
    devices: Devices,
    known: Mutex<Vec<PhoneRecord>>,
    /// Since when, and how many. By the number of the phone.
    names_saved: Mutex<HashMap<[u8; 16], (Instant, u32)>>,
    desk: OnceLock<Desk>,
    screen: Mutex<Screen>,
    /// Never locked together with another one, except by [`Inside::listen`].
    listener: Mutex<Listening>,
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

impl PhoneDesk {
    /// Lists the phones that were paired before. They can't connect until [`start`](Self::start)
    /// was called.
    #[must_use]
    pub fn new(phones: WifiPhones, known: Vec<PhoneRecord>, app: Arc<dyn DeskApp>) -> Self {
        for phone in &known {
            phones.add(phone.for_list());
        }
        let inside = Arc::new(Inside {
            app,
            devices: Devices::new(known.iter().map(|phone| phone.fingerprint)),
            phones,
            known: Mutex::new(known),
            names_saved: Mutex::default(),
            desk: OnceLock::new(),
            screen: Mutex::default(),
            listener: Mutex::default(),
        });
        let desk = Arc::downgrade(&inside);
        inside.phones.when_named(move |id, name| {
            if let Some(desk) = desk.upgrade() {
                desk.rename(id, name);
            }
        });
        Self(inside)
    }

    /// Lets the paired phones connect from now on. Only the first call counts. `name` is what a
    /// phone calls this Mac. It gets to know that after both sides have agreed.
    ///
    /// # Errors
    ///
    /// Returns `System` if this Mac can't listen.
    pub fn start(&self, key: &Arc<dyn PrivateKey>, name: &str) -> Result<(), WifiProblem> {
        let inside = &self.0;
        if inside.desk.get().is_none() {
            let mac = key.public_key().fingerprint();
            let devices = inside.devices.clone();
            let door = Door::new(Arc::clone(key), devices.clone(), Limits::default());
            let desk = Desk {
                pairing: MacPairing::new(devices, mac, name),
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
            code: offer.code,
            addresses: to_type,
            time: offer.time,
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

    /// The port on which it listens. `None` while nobody could connect.
    #[must_use]
    pub fn port(&self) -> Option<u16> {
        lock(&self.0.listener).listener.as_ref().map(Listener::port)
    }

    /// Forgets a phone, and ends its connection at once. It can't connect any more, even if this
    /// returns `false`: then it couldn't be deleted from the storage.
    #[must_use]
    pub fn remove(&self, number: &[u8; 16]) -> bool {
        let (phone, is_gone) = {
            // The storage comes first, and under the lock that saving needs too.
            let mut known = lock(&self.0.known);
            let place = known.iter().position(|phone| phone.number == *number);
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
        self.0.phones.disconnect_all(Farewell::Ended);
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
        self.0.phones.disconnect_all(Farewell::Ended);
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
                    self.show(attempt, PairingNews::Failed(reason));
                }
                return;
            }
        };
        let attempt = {
            let mut screen = lock(&self.screen);
            screen.answerer = Some(question.answerer());
            screen.attempt
        };
        self.show(attempt, PairingNews::Question(question.digits()));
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
            (Ok(_), Some(phone)) => PairingNews::Added(phone),
            (Err(error), _) => PairingNews::Failed(reason_after(&error, began.elapsed())),
            (Ok(_), None) => PairingNews::Failed(PairingFailure::NotSaved),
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
    fn save(&self, paired: &Paired) -> Option<PhoneRecord> {
        let mut known = lock(&self.known);
        let old = known
            .iter()
            .position(|phone| phone.fingerprint == paired.device);
        // It keeps its number, and with that the history of its imports.
        let number = match old {
            Some(old) => known[old].number,
            None => random_number().ok()?,
        };
        let phone = PhoneRecord {
            number,
            fingerprint: paired.device,
            name: Some(paired.name.clone()).filter(|name| !name.is_empty()),
        };
        if !self.app.save(&phone) {
            return None;
        }
        self.phones.add(phone.for_list());
        match old {
            Some(old) => known[old] = phone.clone(),
            None => known.push(phone.clone()),
        }
        Some(phone)
    }

    /// A phone that is connected has another name now. If it can't be saved, the old one is back
    /// after the next start, until the phone connects.
    fn rename(&self, id: &DeviceId, name: &str) {
        let mut known = lock(&self.known);
        let Some(phone) = known.iter_mut().find(|phone| phone.id() == *id) else {
            return;
        };
        let new = PhoneRecord {
            name: Some(name.to_owned()),
            ..phone.clone()
        };
        if *phone == new {
            return;
        }
        // The lists show each one. But a phone mustn't make this Mac write to its disk all the time,
        // also not by connecting again. The next connection brings a name that wasn't saved.
        let mut saves = lock(&self.names_saved);
        let (since, count) = saves.entry(phone.number).or_insert((Instant::now(), 0));
        if since.elapsed() > NAMES_FOR {
            (*since, *count) = (Instant::now(), 0);
        }
        if *count < NAMES_SAVED {
            *count += 1;
            if self.app.save(&new) {
                *phone = new;
            }
        }
    }

    /// Returns whether it is gone for good.
    fn forget(&self, phone: &Fingerprint) -> bool {
        let (phone, is_gone) = {
            let mut known = lock(&self.known);
            let place = known.iter().position(|one| one.fingerprint == *phone);
            let Some(place) = place else { return true };
            let phone = known.remove(place);
            let is_gone = self.app.forget(&phone.number);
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
    fn announce(&self, entries: &[Announcement]) {
        let Some(inside) = self.0.upgrade() else {
            return;
        };
        let addresses: Vec<_> = entries.iter().map(|entry| *entry.address.ip()).collect();
        inside.app.announce(entries);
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
