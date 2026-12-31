// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The thread that phones over Wi-Fi connect through. Some of what it does waits for a phone, so
//! nothing else may wait for this.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use ferry_core::{PairingNews, PhoneRecord};
use ferry_link::Code;

use super::Shared;
use super::app::{Event, Offer, Paired, Wireless};
use super::words;
use crate::pair;
use crate::wifi::{Sleep, Wifi, WifiError, mac_name};

/// How often to look whether another `freight` still listens.
const AGAIN: Duration = Duration::from_secs(2);

pub enum Order {
    Pair {
        with_code: bool,
    },
    EndPairing,
    Answer(u64, bool),
    Remove(Paired),
    /// The list has changed, or what a phone is called.
    Reload,
    /// Say goodbye to the phones, and tell this.
    End(Sender<()>),
}

/// Runs until the program ends.
pub fn run(shared: &Arc<Shared>, mut wifi: Wifi, orders: &Receiver<Order>) {
    let (listener, news) = mpsc::channel::<(u64, PairingNews)>();
    shared.spawn(move |shared| {
        for (attempt, news) in news {
            shared.send(Event::Pairing { attempt, news });
        }
    });
    let telling = Arc::downgrade(shared);
    wifi.when_saved(move || {
        if let Some(shared) = telling.upgrade() {
            shared.order(Order::Reload);
        }
    });
    let mac = mac_name();
    shared.send(Event::Named(mac.clone()));
    let start = |wifi: &mut Wifi| {
        let was_running = wifi.is_running();
        let result = wifi.start();
        if result.is_ok() && !was_running {
            wifi.tell(listener.clone());
        }
        result
    };
    // Without a phone, nothing is opened in the network until the user adds one.
    let mut waits = !wifi.known().is_empty();
    let mut problem = wifi.problem.as_ref().map(WifiError::text);
    let mut sleep: Option<Sleep> = None;
    loop {
        if sleep.as_ref().is_some_and(Sleep::has_been) {
            sleep = None;
            if let Some(desk) = wifi.desk() {
                desk.close();
            }
            shared.send(Event::Slept);
        }
        if waits {
            let result = start(&mut wifi);
            // Anything else doesn't get better by itself.
            waits = result == Err(WifiError::InUse);
            problem = result.err().map(|error| error.text());
        }
        shared.send(Event::Wireless(Wireless {
            phones: wifi
                .known()
                .iter()
                .map(|record| paired(shared, record))
                .collect(),
            problem: problem.as_deref().map(words::sentence),
        }));
        let order = if waits || sleep.is_some() {
            orders.recv_timeout(AGAIN)
        } else {
            orders.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match order {
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
            Ok(Order::Pair { with_code }) => {
                let offer = match start(&mut wifi) {
                    Ok(()) => offer(&wifi, with_code, &mac),
                    Err(error) => Err(words::sentence(&error.text())),
                };
                if wifi.is_running() {
                    (waits, problem) = (false, None);
                }
                sleep = offer.is_ok().then(Sleep::begin);
                shared.send(Event::Offered(offer));
            }
            Ok(Order::EndPairing) => {
                sleep = None;
                if let Some(desk) = wifi.desk() {
                    desk.close();
                }
            }
            Ok(Order::Answer(attempt, is_allowed)) => {
                if let Some(desk) = wifi.desk() {
                    desk.answer(attempt, is_allowed);
                }
            }
            Ok(Order::Remove(phone)) => {
                // Another freight could write the list at the same time.
                let result = start(&mut wifi);
                let is_gone = result.is_ok() && wifi.remove(&phone.number);
                shared.send(Event::Unpaired {
                    paired: phone,
                    is_gone,
                });
            }
            Ok(Order::Reload) => wifi.reload(),
            Ok(Order::End(done)) => {
                drop(wifi);
                let _ = done.send(());
                return;
            }
        }
    }
}

fn offer(wifi: &Wifi, with_code: bool, mac: &str) -> Result<Offer, String> {
    let explain = |problem| words::sentence(pair::problem(problem));
    let desk = wifi
        .desk()
        .ok_or_else(|| words::sentence(&WifiError::System.text()))?;
    let mut offer = desk.open(with_code).map_err(explain)?;
    let code = offer.code.as_ref().and_then(Code::squares);
    if with_code && code.is_none() {
        // The phone needs another kind of connection for an address.
        offer = desk.open(false).map_err(explain)?;
    }
    Ok(Offer {
        attempt: offer.attempt,
        code: code.map(|squares| pair::draw(&squares)),
        address: offer.addresses.first().cloned().unwrap_or_default(),
        until: Instant::now() + offer.time,
        mac: mac.to_owned(),
    })
}

fn paired(shared: &Shared, record: &PhoneRecord) -> Paired {
    let id = record.id();
    Paired {
        number: record.number,
        device: shared.manager.known_as(&id),
        id,
        name: words::phone_name(record.name.as_deref()),
        model: record.name.clone(),
    }
}
