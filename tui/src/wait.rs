// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Waits for phones: `--wait` until one is connected or unlocked, and without it a moment for one
//! over Wi-Fi.

use std::cell::RefCell;
use std::pin::pin;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ferry_core::{
    DeviceId, DeviceManager, DeviceSnapshot, DeviceStatus, PhoneRecord, WatchedDevice,
};
use futures_channel::oneshot;
use futures_util::future::{Either, select};

use crate::Terminal;
use crate::failure::{FAILED, Failure, WRONG_USE};
use crate::phone::{explain, name};
use crate::phone_path::{self, Phone, Problem};
use crate::wifi::{Wifi, WifiError};

/// How long a paired phone may take to find this Mac. It asks every few seconds while its app is
/// open.
const REACH: Duration = Duration::from_secs(10);

/// The same for a list of all phones, which is useful without it too.
const REACH_ALL: Duration = Duration::from_secs(4);

/// How often to look whether another `freight` still uses Wi-Fi.
const AGAIN: Duration = Duration::from_secs(2);

/// After this, the person gets to know what takes so long.
const QUIET: Duration = Duration::from_secs(1);

/// All phones that a command can use.
pub struct Phones {
    pub manager: Arc<DeviceManager>,
    pub wifi: RefCell<Wifi>,
}

impl Phones {
    /// The paired phones as phone paths know them. One that is the same as a phone with a cable
    /// has the ID of that one.
    fn paired(&self) -> (Vec<PhoneRecord>, Vec<Phone>) {
        let known = self.wifi.borrow().known().to_vec();
        let phones = known.iter().map(|phone| Phone {
            id: self.manager.known_as(&phone.id()).short(),
            name: phone.name.clone(),
        });
        let phones = phones.collect();
        (known, phones)
    }

    /// The paired phone that these words mean, for a message about one that isn't connected.
    pub fn away(&self, meant: Meant<'_>) -> Option<String> {
        let (known, _) = self.paired();
        let id = self.wanted(meant, &[], false).ok()?.into_iter().next()?;
        let phone = known.iter().find(|phone| phone.id() == id)?;
        Some(name(phone.name.as_deref()))
    }

    /// The paired phones that a command needs, if they aren't among those that are `here`.
    /// With `waits`, one with a cable can still come.
    fn wanted(
        &self,
        meant: Meant<'_>,
        here: &[Phone],
        waits: bool,
    ) -> Result<Vec<DeviceId>, Failure> {
        let (known, paired) = self.paired();
        let mut wanted = Vec::new();
        let mut add = |place: Result<usize, Problem>| match place {
            Ok(place) => {
                wanted.push(known[place].id());
                Ok(())
            }
            // Whichever connects first would be a guess.
            Err(problem @ (Problem::SharedName(_) | Problem::SharedId(_))) => {
                Err(explain(&problem))
            }
            // The command says so itself.
            Err(Problem::NoSuchPhone(_) | Problem::Invalid) => Ok(()),
        };
        match meant {
            Meant::Only if !here.is_empty() => {}
            Meant::Only if known.len() > 1 && waits => {}
            Meant::Only if known.len() > 1 => {
                return Err(Failure::new(
                    WRONG_USE,
                    "no phone is connected with a cable, and more than one was added over Wi-Fi. Add --phone with the name or ID from `freight devices`.",
                ));
            }
            Meant::All | Meant::Only => wanted.extend(known.iter().map(PhoneRecord::id)),
            Meant::Paths(paths) => {
                for path in paths {
                    if is_missing(&phone_path::resolve(path, here)) {
                        add(phone_path::resolve(path, &paired).map(|target| target.phone))?;
                    }
                }
            }
            Meant::Phone(text) => {
                if is_missing(&phone_path::phone(text, here)) {
                    add(phone_path::phone(text, &paired))?;
                }
            }
        }
        wanted.dedup();
        Ok(wanted)
    }

    /// Lets the paired phones connect that a command needs, and gives them a moment for that.
    async fn reach(
        &self,
        meant: Meant<'_>,
        waits: bool,
        terminal: &mut Terminal<'_>,
    ) -> Result<(), Failure> {
        let problem = self.wifi.borrow().problem.as_ref().map(WifiError::failure);
        if self.wifi.borrow().known().is_empty() && problem.is_none() {
            return Ok(());
        }
        // Without a list, nobody is here, and the command says what is wrong.
        let here = self.manager.discover().await.unwrap_or_default();
        let here: Vec<_> = here.iter().map(Phone::from).collect();
        if let Some(problem) = problem {
            // Nobody knows whether the phone was added. Without this, it would just seem to be away.
            let is_here = match meant {
                Meant::All => {
                    terminal.note(&format!("note: {}", problem.message));
                    true
                }
                Meant::Only => !here.is_empty(),
                Meant::Paths(paths) => {
                    let mut paths = paths.iter();
                    paths.all(|path| !is_missing(&phone_path::resolve(path, &here)))
                }
                Meant::Phone(text) => !is_missing(&phone_path::phone(text, &here)),
            };
            return if is_here { Ok(()) } else { Err(problem) };
        }
        let wanted = self.wanted(meant, &here, waits)?;
        if wanted.is_empty() {
            return Ok(());
        }
        let started = self.wifi.borrow_mut().start();
        match (started, meant) {
            (Ok(()), _) => {}
            // The others can be listed all the same.
            (Err(WifiError::InUse), Meant::All) => return Ok(()),
            (Err(error), Meant::All) => {
                terminal.note(&format!("note: {}", error.text()));
                return Ok(());
            }
            (Err(error), _) => return Err(error.failure()),
        }
        let patience = if matches!(meant, Meant::All) {
            REACH_ALL
        } else {
            REACH
        };
        let start = Instant::now();
        let mut is_quiet = true;
        let is_missing = |id: &DeviceId| !self.wifi.borrow().is_connected(id);
        while start.elapsed() < patience && wanted.iter().any(is_missing) {
            terminal.interrupt.check()?;
            if is_quiet && start.elapsed() >= QUIET && terminal.shows_progress {
                is_quiet = false;
                terminal.note(LOOKING);
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

fn is_missing<T>(found: &Result<T, Problem>) -> bool {
    matches!(found, Err(Problem::NoSuchPhone(_)))
}

pub const LOOKING: &str = "Looking for the phone over Wi-Fi. Open Freight Commander on it.";

pub const WAITING: &str =
    "Waiting for a phone. Connect the cable, unlock the phone and choose File transfer.";

/// The same if a phone was added over Wi-Fi.
pub const WAITING_FOR_ANY: &str = "Waiting for a phone. Open Freight Commander on it to use Wi-Fi. Or connect the cable, unlock the phone and choose File transfer.";

/// The phones that a command is about.
#[derive(Debug, Clone, Copy)]
pub enum Meant<'a> {
    /// Every phone there is.
    All,
    /// The one that is connected.
    Only,
    /// Those in these phone paths.
    Paths(&'a [String]),
    /// The one with this name or ID.
    Phone(&'a str),
}

/// Tries something. With `wait`, tries again each time the phones change, as long as
/// waiting can help.
pub async fn repeat<T>(
    phones: &Phones,
    meant: Meant<'_>,
    wait: bool,
    terminal: &mut Terminal<'_>,
    mut attempt: impl AsyncFnMut() -> Result<T, Failure>,
) -> Result<T, Failure> {
    phones.reach(meant, wait, terminal).await?;
    let mut has_waited = false;
    loop {
        let result = attempt().await;
        terminal.interrupt.check()?;
        if !wait || !result.as_ref().is_err_and(Failure::can_wait) {
            return result;
        }
        if !has_waited {
            let is_alone = !phones.wifi.borrow().is_running();
            terminal.note(if is_alone { WAITING } else { WAITING_FOR_ANY });
            has_waited = true;
        }
        until_usable(phones, meant, terminal).await?;
    }
}

async fn after(time: Duration) {
    let (done, is_done) = oneshot::channel::<()>();
    let timer = thread::Builder::new().name("timer".into());
    let timer = timer.spawn(move || {
        thread::sleep(time);
        drop(done);
    });
    if timer.is_err() {
        // Without a thread, nothing else can go on meanwhile. But it must not be over at once.
        thread::sleep(time);
    }
    let _ = is_done.await;
}

/// Follows the phones until one can be used, or can't become usable by waiting.
///
/// Phones that aren't meant are never opened: another command may want to use them.
async fn until_usable(
    phones: &Phones,
    meant: Meant<'_>,
    terminal: &Terminal<'_>,
) -> Result<(), Failure> {
    let manager = &phones.manager;
    let watch = match meant {
        Meant::All | Meant::Only => manager.watch(),
        Meant::Paths(paths) => {
            let paths = paths.to_vec();
            manager.watch_only(move |found| {
                let phone = [Phone::from(found)];
                let is_meant = |path: &String| phone_path::resolve(path, &phone).is_ok();
                paths.iter().any(is_meant)
            })
        }
        Meant::Phone(text) => {
            let text = text.to_owned();
            manager.watch_only(move |found| phone_path::phone(&text, &[Phone::from(found)]).is_ok())
        }
    };
    let watch = watch.map_err(|error| Failure::from_core(&error, "the phone", None))?;
    let mut revision = 0;
    let result = loop {
        // Nobody says when another freight has ended.
        let is_busy = phones.wifi.borrow().is_busy();
        let next = async {
            let next = pin!(watch.next(revision));
            if !is_busy {
                return Some(next.await);
            }
            match select(next, pin!(after(AGAIN))).await {
                Either::Left((next, _)) => Some(next),
                Either::Right(_) => None,
            }
        };
        match terminal.interrupt.or(next).await {
            None => break Err(Failure::stopped()),
            Some(None) => {
                let _ = phones.wifi.borrow_mut().start();
            }
            Some(Some(None)) => break Err(Failure::new(FAILED, "could not wait for phones.")),
            Some(Some(Some(snapshot))) if is_over(&snapshot, meant) => break Ok(()),
            Some(Some(Some(snapshot))) => revision = snapshot.revision,
        }
    };
    // Its last request has to finish, because some phones stop answering otherwise.
    watch.stop();
    while watch.next(0).await.is_some() {}
    result
}

fn is_over(snapshot: &DeviceSnapshot, meant: Meant<'_>) -> bool {
    if snapshot.error.is_some() {
        return true;
    }
    let devices = &snapshot.devices;
    if matches!(meant, Meant::All | Meant::Only) {
        return !none_usable_yet(devices.iter().map(|found| &found.device.status));
    }
    // One that is here is meant before one that was only added, as in the commands.
    let is_here = |status: &DeviceStatus| {
        !matches!(
            status,
            DeviceStatus::Away
                | DeviceStatus::Reconnecting
                | DeviceStatus::NotPaired
                | DeviceStatus::NetworkBlocked
        )
    };
    let here = devices.iter().filter(|found| is_here(&found.device.status));
    let here: Vec<_> = here.collect();
    let is_over = is_over_among(&here, meant);
    is_over.unwrap_or_else(|| {
        is_over_among(&devices.iter().collect::<Vec<_>>(), meant).unwrap_or(false)
    })
}

/// `None` if none of the phones is meant.
fn is_over_among(devices: &[&WatchedDevice], meant: Meant<'_>) -> Option<bool> {
    let phones: Vec<_> = devices
        .iter()
        .map(|found| Phone::from(&found.device))
        .collect();
    let found: Vec<_> = match meant {
        Meant::All | Meant::Only => Vec::new(),
        Meant::Paths(paths) => {
            let resolve = |path| phone_path::resolve(path, &phones).map(|target| target.phone);
            paths.iter().map(|path| resolve(path)).collect()
        }
        Meant::Phone(text) => vec![phone_path::phone(text, &phones)],
    };
    if found.iter().any(is_missing) {
        return None;
    }
    let mut can_help = false;
    for phone in found {
        match phone {
            Ok(phone) => can_help |= can_become_ready(&devices[phone].device.status),
            Err(_) => return Some(true),
        }
    }
    Some(!can_help)
}

fn can_become_ready(status: &DeviceStatus) -> bool {
    matches!(
        status,
        DeviceStatus::NotReady
            | DeviceStatus::Connecting
            | DeviceStatus::Away
            | DeviceStatus::Reconnecting
            | DeviceStatus::NotAllowed
    )
}

/// Whether no phone can be used yet, but connecting or unlocking one would help.
pub fn none_usable_yet<'a>(statuses: impl IntoIterator<Item = &'a DeviceStatus>) -> bool {
    let mut is_empty = true;
    let mut can_help = false;
    for status in statuses {
        is_empty = false;
        if matches!(status, DeviceStatus::Ready { .. }) {
            return false;
        }
        can_help |= can_become_ready(status);
    }
    is_empty || can_help
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_stops_once_a_phone_is_ready_or_cannot_become_ready() {
        let ready = DeviceStatus::Ready {
            storages: Vec::new(),
        };
        let (locked, in_use) = (DeviceStatus::NotReady, DeviceStatus::InUse);
        assert!(none_usable_yet([]));
        assert!(none_usable_yet([&locked]));
        assert!(none_usable_yet([&DeviceStatus::Connecting]));
        assert!(none_usable_yet([&DeviceStatus::Away]));
        assert!(!none_usable_yet([&DeviceStatus::NotPaired]));
        assert!(none_usable_yet([&in_use, &locked]));
        assert!(!none_usable_yet([&in_use]));
        assert!(!none_usable_yet([&locked, &ready]));
    }

    #[test]
    fn with_several_phones_over_wi_fi_waiting_is_for_a_cable() {
        let support = tempfile::tempdir().unwrap();
        let folder = support.path().join(crate::wifi::FOLDER);
        std::fs::create_dir(&folder).unwrap();
        let phone = |number: &str| {
            let (number, fingerprint) = (number.repeat(16), number.repeat(32));
            serde_json::json!({ "number": number, "fingerprint": fingerprint, "name": "Pixel" })
        };
        let list = serde_json::json!({ "version": 1, "phones": [phone("01"), phone("02")] });
        let path = folder.join("paired-phones.json");
        std::fs::write(&path, list.to_string()).unwrap();
        let only_me = std::os::unix::fs::PermissionsExt::from_mode(0o600);
        std::fs::set_permissions(&path, only_me).unwrap();
        let phones = Phones {
            manager: DeviceManager::stand_in("Pixel", ferry_core::Error::InUse).into(),
            wifi: RefCell::new(Wifi::new(Some(support.path()), Arc::new(|_| {}))),
        };
        assert_eq!(phones.wifi.borrow().known().len(), 2);
        let wanted = |waits| phones.wanted(Meant::Only, &[], waits);
        assert_eq!(wanted(true).unwrap(), []);
        assert_eq!(wanted(false).unwrap_err().code, WRONG_USE);
    }
}
