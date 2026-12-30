// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where phones arrive on the Mac, and how they get to know where that is.

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use ferry_link::{Door, Met, Stranger, Visitor, random_name};
use nix::ifaddrs::getifaddrs;
use nix::net::if_::{InterfaceFlags, if_nametoindex};

use super::WifiPhones;

/// What the Mac announces with Bonjour, and what phones look for.
pub const SERVICE: &str = "_freightcmdr._tcp";

/// One entry in the network. Its names are random, and it has nothing else that could tell whose
/// Mac this is. Don't add the name of the Mac, a text or anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// The name of the service.
    pub name: String,
    /// The host name for the address, without `.local`. Announce the address under this name,
    /// because the usual one is the name of the Mac.
    pub host: String,
    /// Where the Mac listens.
    pub address: SocketAddrV4,
    /// The number of the network interface with this address. Announce it only there.
    pub interface: u32,
}

/// What the listener needs of the app.
pub trait Reception: Send + Sync + 'static {
    /// Announces exactly this from now on, and nothing from before. Called at the start, when the
    /// network changes, after the Mac slept, and with nothing at the end. Never twice at the same
    /// time.
    fn announce(&self, entries: &[Announcement]);

    /// A phone wants to pair. Called on a thread of its own, so it can take long.
    fn stranger(&self, stranger: Stranger);
}

/// An address of this Mac and the number of its interface.
type Local = (Ipv4Addr, u32);

/// How the listener finds out about the network. Only tests have another one.
struct Watch {
    addresses: Box<dyn Fn() -> Vec<Local> + Send>,
    every: Duration,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            addresses: Box::new(addresses),
            every: Duration::from_secs(2),
        }
    }
}

/// Lets paired phones connect to this Mac, as long as it exists. Have one only while phones are
/// being added, or while at least one is paired.
pub struct Listener {
    port: u16,
    end: Arc<End>,
    watching: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct End {
    has_ended: AtomicBool,
    lock: Mutex<()>,
    signal: Condvar,
}

impl Listener {
    /// Listens on a port that the system chooses, and announces it.
    ///
    /// # Errors
    ///
    /// Returns an error if the system has no port or no thread left.
    pub fn start(door: Door, phones: WifiPhones, app: Arc<dyn Reception>) -> io::Result<Self> {
        Self::with(door, phones, app, Watch::default())
    }

    fn with(
        door: Door,
        phones: WifiPhones,
        app: Arc<dyn Reception>,
        watch: Watch,
    ) -> io::Result<Self> {
        // Only IPv4, like the code for pairing. Every home network has it.
        let socket = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        let port = socket.local_addr()?.port();
        let end = Arc::<End>::default();
        let mut this = Self {
            port,
            end: Arc::clone(&end),
            watching: None,
        };
        let for_visitors = Arc::clone(&app);
        thread::Builder::new()
            .name("phones".into())
            .spawn(move || accept(&socket, &door, &phones, &for_visitors, &end))?;
        let end = Arc::clone(&this.end);
        // From here on, dropping `this` ends the other thread if this one can't start.
        let watching = thread::Builder::new()
            .name("network".into())
            .spawn(move || announce(port, &*app, &watch, &end))?;
        this.watching = Some(watching);
        Ok(this)
    }

    /// Where it listens, for the code and for typing the address.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The addresses at which phones can reach this Mac now. The best guess comes first.
    #[must_use]
    pub fn addresses(&self) -> Vec<Ipv4Addr> {
        addresses()
            .into_iter()
            .map(|(address, _)| address)
            .collect()
    }
}

impl Drop for Listener {
    /// Waits until nothing is announced any more. Connections that are open stay.
    fn drop(&mut self) {
        {
            let lock = self.end.lock.lock();
            let _lock = lock.unwrap_or_else(PoisonError::into_inner);
            self.end.has_ended.store(true, Ordering::Release);
            self.end.signal.notify_all();
        }
        // Nothing else wakes the thread that waits for connections.
        let here = SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port);
        let _ = TcpStream::connect_timeout(&here.into(), Duration::from_secs(1));
        if let Some(watching) = self.watching.take() {
            let _ = watching.join();
        }
    }
}

fn accept(
    socket: &TcpListener,
    door: &Door,
    phones: &WifiPhones,
    app: &Arc<dyn Reception>,
    end: &Arc<End>,
) {
    loop {
        let accepted = socket.accept();
        if end.has_ended.load(Ordering::Acquire) {
            return;
        }
        let Ok((visitor, _)) = accepted else {
            // For example too many open files. Trying again at once would only heat the Mac.
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        let Ok(visitor) = door.enter(visitor) else {
            continue;
        };
        let (phones, app, end) = (phones.clone(), Arc::clone(app), Arc::clone(end));
        // Without a thread, the connection is closed, and the phone tries again.
        let _ = thread::Builder::new()
            .name("phone arrives".into())
            .spawn(move || meet(visitor, &phones, &*app, &end));
    }
}

fn meet(visitor: Visitor, phones: &WifiPhones, app: &dyn Reception, end: &End) {
    let Ok(met) = visitor.meet() else { return };
    if end.has_ended.load(Ordering::Acquire) {
        return;
    }
    match met {
        Met::Known(link) => {
            phones.connected(link);
        }
        Met::Stranger(stranger) => app.stranger(stranger),
    }
}

/// Announces new names with every start, in every other network and after every sleep, so nobody
/// can follow this Mac by them.
fn announce(port: u16, app: &dyn Reception, watch: &Watch, end: &End) {
    let mut announced = None;
    let mut last = (SystemTime::now(), Instant::now());
    loop {
        let addresses = (watch.addresses)();
        let now = (SystemTime::now(), Instant::now());
        let has_slept = has_slept(last, now);
        last = now;
        if has_slept || announced.as_ref() != Some(&addresses) {
            app.announce(&entries(port, &addresses));
            announced = Some(addresses);
        }
        let lock = end.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let goes_on = |(): &mut ()| !end.has_ended.load(Ordering::Acquire);
        let waited = end.signal.wait_timeout_while(lock, watch.every, goes_on);
        drop(waited);
        if end.has_ended.load(Ordering::Acquire) {
            app.announce(&[]);
            return;
        }
    }
}

/// The second clock stands still while the Mac sleeps. It can wake up in another network with the
/// same address.
fn has_slept(last: (SystemTime, Instant), now: (SystemTime, Instant)) -> bool {
    let passed = now.0.duration_since(last.0).unwrap_or_default();
    passed.saturating_sub(now.1.saturating_duration_since(last.1)) > Duration::from_secs(5)
}

fn entries(port: u16, addresses: &[Local]) -> Vec<Announcement> {
    let entry = |&(address, interface): &Local| {
        Some(Announcement {
            name: random_name().ok()?,
            host: random_name().ok()?,
            address: SocketAddrV4::new(address, port),
            interface,
        })
    };
    addresses.iter().filter_map(entry).collect()
}

/// Where phones could reach this Mac: not a VPN, and at most four.
fn addresses() -> Vec<Local> {
    let needed = InterfaceFlags::IFF_UP | InterfaceFlags::IFF_RUNNING;
    let useless = InterfaceFlags::IFF_LOOPBACK | InterfaceFlags::IFF_POINTOPOINT;
    let mut found = Vec::new();
    for one in getifaddrs().into_iter().flatten() {
        let address = one.address.as_ref().and_then(|a| a.as_sockaddr_in());
        let Some(address) = address.map(nix::sys::socket::SockaddrIn::ip) else {
            continue;
        };
        if !one.flags.contains(needed) || one.flags.intersects(useless) {
            continue;
        }
        let Ok(interface) = if_nametoindex(one.interface_name.as_str()) else {
            continue;
        };
        // Wi-Fi and Ethernet are `en`. Others can be virtual computers, or the Wi-Fi that this Mac
        // shares. An address that starts with 169.254 was made up because nobody gave one.
        let is_last = (
            address.is_link_local(),
            !one.interface_name.starts_with("en"),
            interface,
        );
        found.push((is_last, (address, interface)));
    }
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, local)| local).take(4).collect()
}

#[cfg(test)]
mod tests;
