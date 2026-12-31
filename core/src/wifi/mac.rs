// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Mac's side: phones that were paired, as devices like those with a cable.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use ferry_link::{Fingerprint, Link};
use ferry_messages::{BUSY_FOR, Farewell, LONGEST_ANSWER, LOST_AFTER, PING_EVERY};
use futures_channel::mpsc;

use crate::transport::{Address, BoxFuture, Change, Changes, Connection, Discovered, Transport};
use crate::{ConnectedBy, DeviceId, Error, FoundDevice};
use connection::WifiConnection;
use line::{End, Line};

mod connection;
mod line;
#[cfg(test)]
mod tests;
mod upload;

/// How long this side waits. Only tests have other times.
#[derive(Clone, Copy)]
struct Patience {
    /// Until a phone that was lost isn't expected back any more. Then its owner has to do
    /// something.
    back_soon: Duration,
    /// Until a phone that was busy is asked again.
    busy: Duration,
    /// Until a phone is asked for nothing, only so that both sides know they are there.
    ping: Duration,
    longest_answer: Duration,
    /// Until a phone has to hang up after a goodbye. It finishes its answer before that.
    hangs_up: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            back_soon: Duration::from_mins(1),
            busy: BUSY_FOR,
            ping: PING_EVERY,
            longest_answer: LONGEST_ANSWER,
            hangs_up: LOST_AFTER,
        }
    }
}

/// A phone that this Mac was paired with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedPhone {
    /// The random ID that it got when it was paired, see [`DeviceId::paired`].
    pub id: DeviceId,
    /// How it proves who it is.
    pub fingerprint: Fingerprint,
    /// Its name. This is untrusted text.
    pub name: Option<String>,
}

/// The paired phones and their connections. Give it to
/// [`DeviceManager::with_wifi`](crate::DeviceManager::with_wifi) as well.
///
/// The app accepts connections and hands them over with [`connected`](Self::connected). A
/// connection then lasts until one side ends it, also while no [`Session`](crate::Session)
/// uses it.
#[derive(Clone, Default)]
pub struct WifiPhones(Arc<Inside>);

#[derive(Default)]
struct Inside {
    patience: Patience,
    state: Mutex<State>,
    /// Saves a new name of a phone.
    named: OnceLock<Named>,
}

type Named = Box<dyn Fn(&DeviceId, &str) + Send + Sync>;

#[derive(Default)]
struct State {
    phones: Vec<Phone>,
    /// Every connection gets another number, so that an old one is never taken for the new one.
    connections: u64,
    listeners: Vec<mpsc::UnboundedSender<Change>>,
}

struct Phone {
    paired: PairedPhone,
    line: Option<Arc<Line>>,
    /// Of the last connection, or 0.
    address: u64,
    /// Why it isn't there.
    absent: Error,
}

impl State {
    fn tell(&mut self, change: Change) {
        self.listeners
            .retain(|listener| listener.unbounded_send(change).is_ok());
    }

    fn phone(&mut self, id: &DeviceId) -> Option<&mut Phone> {
        self.phones.iter_mut().find(|phone| phone.paired.id == *id)
    }

    /// Returns the connections that end with this.
    fn add(&mut self, paired: PairedPhone) -> Vec<Arc<Line>> {
        let known = self.phone(&paired.id);
        if let Some(phone) = known.filter(|old| old.paired.fingerprint == paired.fingerprint) {
            phone.paired.name = paired.name;
            if phone.absent == Error::NotPaired {
                phone.absent = Error::Away;
            }
            return Vec::new();
        }
        let is_old =
            |old: &PairedPhone| old.id == paired.id || old.fingerprint == paired.fingerprint;
        let all = std::mem::take(&mut self.phones).into_iter();
        let (old, others) = all.partition(|phone| is_old(&phone.paired));
        self.phones = others;
        self.phones.push(Phone {
            paired,
            line: None,
            address: 0,
            absent: Error::Away,
        });
        let mut lines = Vec::new();
        for Phone { line, address, .. } in old {
            if let Some(line) = line {
                self.tell(Change::Left(Address::Wifi(address)));
                lines.push(line);
            }
        }
        lines
    }

    /// Takes the connection away and says why the phone isn't there now.
    fn take_line(&mut self, id: &DeviceId, absent: Error) -> Option<Arc<Line>> {
        let phone = self.phone(id)?;
        let line = phone.line.take();
        if line.is_some() {
            phone.absent = absent;
            let address = Address::Wifi(phone.address);
            self.tell(Change::Left(address));
        } else if phone.absent == Error::Reconnecting && absent != Error::Reconnecting {
            // Nobody waits for it any more. One that isn't paired stays like that.
            phone.absent = absent;
            self.tell(Change::Arrived);
        }
        line
    }
}

impl WifiPhones {
    /// The phones that this Mac was paired with before.
    #[must_use]
    pub fn new(phones: impl IntoIterator<Item = PairedPhone>) -> Self {
        Self::with_patience(phones, Patience::default())
    }

    fn with_patience(phones: impl IntoIterator<Item = PairedPhone>, patience: Patience) -> Self {
        let this = Self(Arc::new(Inside {
            patience,
            state: Mutex::default(),
            named: OnceLock::new(),
        }));
        for phone in phones {
            this.add(phone);
        }
        this
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state()
    }

    /// A phone was paired. It takes the place of an entry with the same ID or the same key,
    /// whose connection ends: a phone that was paired once more has another ID, but still its key.
    ///
    /// If both are the same, only the name can change.
    pub fn add(&self, paired: PairedPhone) {
        let mut state = self.state();
        let lines = state.add(paired);
        state.tell(Change::Arrived);
        drop(state);
        for line in lines {
            line.cut();
        }
    }

    /// `named` gets every new name that a connected phone tells, on a thread of that phone. Only
    /// the first call counts.
    pub(crate) fn when_named(&self, named: impl Fn(&DeviceId, &str) + Send + Sync + 'static) {
        let _ = self.0.named.set(Box::new(named));
    }

    /// Forgets a phone, and tells it so if it is connected. Can take two seconds.
    ///
    /// First delete it where the pairing is saved, then call this, and then remove its key from
    /// [`Devices`](ferry_link::Devices). That cuts the connection, so the other way round the
    /// phone wouldn't get to know why. One that connects in between is refused by
    /// [`connected`](Self::connected).
    pub fn remove(&self, id: &DeviceId) {
        let line = {
            let mut state = self.state();
            let line = state.take_line(id, Error::NotPaired);
            state.phones.retain(|phone| phone.paired.id != *id);
            state.tell(Change::Arrived);
            line
        };
        if let Some(line) = line {
            line.say_goodbye(Farewell::Removed);
        }
    }

    /// Ends the connection of a phone and says why. Can take two seconds.
    pub fn disconnect(&self, id: &DeviceId, why: Farewell) {
        let line = self.state().take_line(id, Error::Away);
        if let Some(line) = line {
            line.say_goodbye(why);
        }
    }

    /// Ends all connections and says why, for example before the app quits or the Mac sleeps.
    /// Can take two seconds.
    pub fn disconnect_all(&self, why: Farewell) {
        let lines = {
            let mut state = self.state();
            let ids: Vec<_> = state.phones.iter().map(|p| p.paired.id.clone()).collect();
            let take = |id| state.take_line(id, Error::Away);
            ids.iter().filter_map(take).collect::<Vec<_>>()
        };
        thread::scope(|scope| {
            for line in &lines {
                scope.spawn(|| line.say_goodbye(why));
            }
        });
    }

    /// Whether this phone is connected now.
    #[must_use]
    pub fn is_connected(&self, id: &DeviceId) -> bool {
        self.state()
            .phone(id)
            .is_some_and(|phone| phone.line.is_some())
    }

    /// Takes over the connection of a phone that has just proved who it is. If it had another
    /// one, that ends. Returns `false` if it isn't one of the phones, or if the phone already has a
    /// newer connection. This one is cut then.
    #[expect(
        clippy::must_use_candidate,
        reason = "the connection is over then anyway"
    )]
    pub fn connected(&self, link: Link) -> bool {
        let fingerprint = link.device;
        let sender = link.sender.clone();
        let old = {
            let mut state = self.state();
            // The phone has connected once more, and that connection was faster here.
            if sender.is_closed() {
                return false;
            }
            let is_it = |phone: &Phone| phone.paired.fingerprint == fingerprint;
            let Some(place) = state.phones.iter().position(is_it) else {
                drop(state);
                sender.close();
                return false;
            };
            let id = state.phones[place].paired.id.clone();
            let old = match state.phones[place].line {
                Some(_) => state.take_line(&id, Error::Reconnecting),
                None => None,
            };
            state.connections += 1;
            let number = state.connections;
            let inside = Arc::downgrade(&self.0);
            // It can't end before it is noted here, because that needs the lock.
            let (telling, own) = (Weak::clone(&inside), id.clone());
            let called = move |name: &str| Inside::called(&telling, &own, number, name);
            let started = Line::start(link, self.0.patience, called, move |end| {
                Inside::ended(&inside, &id, number, end);
            });
            let phone = &mut state.phones[place];
            phone.address = number;
            phone.line = started;
            if phone.line.is_none() {
                // Nobody would end the waiting for it.
                phone.absent = Error::Away;
                sender.close();
            }
            state.tell(Change::Arrived);
            old
        };
        if let Some(old) = old {
            old.cut();
        }
        true
    }
}

impl Inside {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The phone tells its name. Runs on a thread of the connection.
    fn called(this: &Weak<Self>, id: &DeviceId, number: u64, name: &str) {
        let Some(this) = this.upgrade() else { return };
        {
            let mut state = this.state();
            // An old connection doesn't count any more.
            let is_this_one = |phone: &&mut Phone| phone.address == number;
            let Some(phone) = state.phone(id).filter(is_this_one) else {
                return;
            };
            if phone.paired.name.as_deref() == Some(name) {
                return;
            }
            phone.paired.name = Some(name.to_owned());
            state.tell(Change::Arrived);
        }
        if let Some(named) = this.named.get() {
            named(id, name);
        }
    }

    /// A connection is over. Runs on its own thread, which has nothing else to do any more.
    fn ended(this: &Weak<Self>, id: &DeviceId, number: u64, end: End) {
        let absent = match end {
            End::Lost | End::Goodbye(Farewell::Ended) => Error::Reconnecting,
            End::Goodbye(Farewell::Stopped) => Error::Away,
            End::Goodbye(Farewell::Removed) => Error::NotPaired,
        };
        let is_this_one = |phone: &&mut Phone| phone.address == number;
        let back_soon;
        {
            let Some(this) = this.upgrade() else { return };
            back_soon = this.patience.back_soon;
            let mut state = this.state();
            let phone = state.phone(id).filter(is_this_one);
            // Otherwise it was ended here, or the phone has a newer one.
            if phone.is_none_or(|phone| phone.line.is_none()) {
                return;
            }
            state.take_line(id, absent.clone());
        }
        if absent != Error::Reconnecting {
            return;
        }
        thread::sleep(back_soon);
        let Some(this) = this.upgrade() else { return };
        let mut state = this.state();
        let phone = state.phone(id).filter(is_this_one);
        if let Some(phone) = phone.filter(|phone| phone.absent == Error::Reconnecting) {
            phone.absent = Error::Away;
            state.tell(Change::Arrived);
        }
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        // Whoever wants to say goodbye has done so before.
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        for line in state.phones.iter().filter_map(|phone| phone.line.as_ref()) {
            line.cut();
        }
    }
}

impl Transport for WifiPhones {
    fn way(&self) -> ConnectedBy {
        ConnectedBy::Wifi
    }

    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        let state = self.state();
        let found = state.phones.iter().map(|phone| Discovered {
            own: phone.paired.id.clone(),
            device: FoundDevice {
                id: phone.paired.id.clone(),
                name: phone.paired.name.clone(),
            },
            address: Address::Wifi(phone.address),
            absent: phone.line.is_none().then(|| phone.absent.clone()),
        });
        let found = found.collect();
        Box::pin(async { Ok(found) })
    }

    fn changes(&self) -> Option<Changes> {
        let (listener, changes) = mpsc::unbounded();
        self.state().listeners.push(listener);
        Some(Box::pin(changes))
    }

    fn connect(&self, address: Address) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        let state = self.state();
        let line = state.phones.iter().find_map(|phone| {
            let is_it = Address::Wifi(phone.address) == address;
            phone.line.clone().filter(|_| is_it)
        });
        Box::pin(async {
            let line = line.ok_or(Error::Disconnected)?;
            Ok(Box::new(WifiConnection::new(line)) as Box<dyn Connection>)
        })
    }
}
