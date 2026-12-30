// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `--wait`: waits until a phone is connected or unlocked.

use std::sync::Arc;

use ferry_core::{DeviceManager, DeviceSnapshot, DeviceStatus};

use crate::Terminal;
use crate::failure::{FAILED, Failure};
use crate::phone_path::{self, Phone, Problem};

pub const WAITING: &str =
    "Waiting for a phone. Connect the cable, unlock the phone and choose File transfer.";

/// The phones that a command is about.
#[derive(Debug, Clone, Copy)]
pub enum Meant<'a> {
    Any,
    /// Those in these phone paths.
    Paths(&'a [String]),
    /// The one with this name or ID.
    Phone(&'a str),
}

/// Tries something. With `wait`, tries again each time the phones change, as long as
/// waiting can help.
pub async fn repeat<T>(
    manager: &Arc<DeviceManager>,
    meant: Meant<'_>,
    wait: bool,
    terminal: &mut Terminal<'_>,
    mut attempt: impl AsyncFnMut() -> Result<T, Failure>,
) -> Result<T, Failure> {
    let mut has_waited = false;
    loop {
        let result = attempt().await;
        terminal.interrupt.check()?;
        if !wait || !result.as_ref().is_err_and(Failure::can_wait) {
            return result;
        }
        if !has_waited {
            terminal.note(WAITING);
            has_waited = true;
        }
        until_usable(manager, meant, terminal).await?;
    }
}

/// Follows the phones until one can be used, or can't become usable by waiting.
///
/// Phones that aren't meant are never opened: another command may want to use them.
async fn until_usable(
    manager: &Arc<DeviceManager>,
    meant: Meant<'_>,
    terminal: &Terminal<'_>,
) -> Result<(), Failure> {
    let watch = match meant {
        Meant::Any => manager.watch(),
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
        match terminal.interrupt.or(watch.next(revision)).await {
            None => break Err(Failure::stopped()),
            Some(None) => break Err(Failure::new(FAILED, "could not wait for phones.")),
            Some(Some(snapshot)) if is_over(&snapshot, meant) => break Ok(()),
            Some(Some(snapshot)) => revision = snapshot.revision,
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
    if matches!(meant, Meant::Any) {
        return !none_usable_yet(devices.iter().map(|found| &found.device.status));
    }
    let phones: Vec<_> = devices
        .iter()
        .map(|found| Phone::from(&found.device))
        .collect();
    let found: Vec<_> = match meant {
        Meant::Any => Vec::new(),
        Meant::Paths(paths) => {
            let resolve = |path| phone_path::resolve(path, &phones).map(|target| target.phone);
            paths.iter().map(|path| resolve(path)).collect()
        }
        Meant::Phone(text) => vec![phone_path::phone(text, &phones)],
    };
    let mut can_help = false;
    for phone in found {
        match phone {
            Ok(phone) => can_help |= can_become_ready(&devices[phone].device.status),
            Err(Problem::NoSuchPhone(_)) => can_help = true,
            Err(_) => return true,
        }
    }
    !can_help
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
}
