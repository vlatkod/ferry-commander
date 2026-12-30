// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where phones arrive on the Mac.

use std::collections::HashMap;
use std::net::{IpAddr, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ferry_messages::{Farewell, Hello, Request};
use rustls::ServerConfig;

use crate::link::{Greeted, Link, Stranger, greet};
use crate::pairing::{self, Refusal};
use crate::{Devices, LinkError, PrivateKey, tls};

/// Protects the Mac from too many and too slow connections.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How long a connection may take until both sides know each other.
    pub handshake: Duration,
    /// How many connections may be in the handshake at the same time.
    pub waiting: usize,
    /// How many of them may come from one address.
    pub waiting_from_one: usize,
    /// How many attempts of one address may fail within [`pause`](Self::pause).
    pub failures: u32,
    /// How long an address waits after too many failures.
    pub pause: Duration,
    /// How many devices can be connected that want to pair.
    pub strangers: usize,
    /// How many of them can come from one address.
    pub strangers_from_one: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(10),
            waiting: 16,
            waiting_from_one: 3,
            failures: 20,
            pause: Duration::from_mins(1),
            strangers: 4,
            strangers_from_one: 2,
        }
    }
}

/// More addresses aren't remembered.
const MAX_ADDRESSES: usize = 1_000;

/// Lets phones in on the Mac.
#[derive(Clone)]
pub struct Door(Arc<Inside>);

struct Inside {
    config: Arc<ServerConfig>,
    devices: Devices,
    limits: Limits,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    waiting: HashMap<IpAddr, usize>,
    /// How many attempts have failed since when.
    failures: HashMap<IpAddr, (u32, Instant)>,
    strangers: Vec<IpAddr>,
}

/// The place of a [`Stranger`]. It is free again once this is dropped.
pub(crate) struct Place(Door, IpAddr);

impl Place {
    fn take(door: &Door, address: IpAddr) -> Option<Self> {
        let mut state = door.0.state();
        let from_one = state.strangers.iter().filter(|other| **other == address);
        if from_one.count() >= door.0.limits.strangers_from_one
            || state.strangers.len() >= door.0.limits.strangers
        {
            return None;
        }
        state.strangers.push(address);
        Some(Self(door.clone(), address))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut state = self.0.0.state();
        if let Some(place) = state.strangers.iter().position(|other| *other == self.1) {
            state.strangers.swap_remove(place);
        }
    }
}

/// The connection was refused before anything was read from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("too many connections")]
pub struct TooMany;

/// Who has come in.
#[derive(Debug)]
pub enum Met {
    /// A phone that the Mac knows.
    Known(Link),
    /// A phone that wants to pair. Only possible while [`MacPairing`](crate::MacPairing) shows
    /// something.
    Stranger(Stranger),
}

impl Door {
    /// Uses the key of this Mac.
    ///
    /// # Errors
    ///
    /// Returns an error if the encryption can't be used.
    pub fn new(
        key: Arc<dyn PrivateKey>,
        devices: Devices,
        limits: Limits,
    ) -> Result<Self, LinkError> {
        let config = tls::server(key, devices.clone())?;
        Ok(Self(Arc::new(Inside {
            config,
            devices,
            limits,
            state: Mutex::default(),
        })))
    }

    /// Call this right after a connection was accepted, before a thread is started for it.
    ///
    /// # Errors
    ///
    /// Returns [`TooMany`] if there are too many at the moment. The connection is closed then.
    pub fn enter(&self, socket: TcpStream) -> Result<Visitor, TooMany> {
        let address = socket.peer_addr().map_err(|_| TooMany)?;
        // An IPv4 address can also come as a part of an IPv6 address.
        let address = address.ip().to_canonical();
        let limits = &self.0.limits;
        let mut state = self.0.state();
        state
            .failures
            .retain(|_, (_, since)| since.elapsed() < limits.pause);
        let all: usize = state.waiting.values().sum();
        let from_one = state.waiting.get(&address).copied().unwrap_or(0);
        let failures = state.failures.get(&address).map_or(0, |(count, _)| *count);
        if all >= limits.waiting
            || from_one >= limits.waiting_from_one
            || failures >= limits.failures
        {
            return Err(TooMany);
        }
        *state.waiting.entry(address).or_default() += 1;
        Ok(Visitor {
            door: self.clone(),
            address,
            socket: Some(socket),
            since: Instant::now(),
        })
    }
}

impl Inside {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Somebody who isn't recognised yet.
pub struct Visitor {
    door: Door,
    address: IpAddr,
    socket: Option<TcpStream>,
    since: Instant,
}

impl Visitor {
    /// Encrypts the connection and checks who it is. This takes a while, so give it a thread.
    ///
    /// # Errors
    ///
    /// See [`LinkError`].
    pub fn meet(mut self) -> Result<Met, LinkError> {
        let met = self.socket.take().ok_or(LinkError::Closed);
        let met = met.and_then(|socket| self.greet(socket));
        let mut state = self.door.0.state();
        if let Ok(Met::Known(_)) = met {
            state.failures.remove(&self.address);
        } else if let Err(error) = &met
            // That isn't the fault of the phone.
            && !matches!(error, LinkError::Key(_) | LinkError::TooMany)
        {
            if state.failures.len() >= MAX_ADDRESSES {
                // Somebody has a lot of addresses, so these numbers are of no use.
                state.failures.clear();
            }
            let failures = state.failures.entry(self.address);
            failures.or_insert((0, Instant::now())).0 += 1;
        }
        met
    }

    fn greet(&self, socket: TcpStream) -> Result<Met, LinkError> {
        let inside = &self.door.0;
        let connection = tls::accept(Arc::clone(&inside.config))?;
        let end = self.since + inside.limits.handshake;
        let greeted = greet(socket, connection, Hello::OURS, end)?;
        if greeted.wants_to_pair {
            return self.stranger(*greeted);
        }
        let link = Link::register(greeted, &inside.devices);
        link.map(Met::Known).map_err(|greeted| {
            // It was removed after the handshake, or the screen for pairing is open, but the
            // phone still thinks that it is known.
            let stranger = Stranger::new(*greeted, None);
            let removed = Request::Goodbye {
                reason: Farewell::Removed,
            };
            let _ = removed.encode().map(|bytes| stranger.send(&bytes));
            stranger.sender().end();
            LinkError::NotRecognised
        })
    }

    fn stranger(&self, greeted: Greeted) -> Result<Met, LinkError> {
        let place = Place::take(&self.door, self.address);
        let is_full = place.is_none();
        let stranger = Stranger::new(greeted, place);
        // A phone that the Mac knows gets this far, and the screen could have been closed since
        // the handshake.
        if let Err(error) = self.door.0.devices.check_stranger() {
            pairing::refuse(&stranger, Refusal::NotOpen);
            return Err(error);
        }
        if is_full {
            pairing::refuse(&stranger, Refusal::Busy);
            return Err(LinkError::TooMany);
        }
        Ok(Met::Stranger(stranger))
    }
}

impl Drop for Visitor {
    fn drop(&mut self) {
        let mut state = self.door.0.state();
        if let Some(count) = state.waiting.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                state.waiting.remove(&self.address);
            }
        }
    }
}
