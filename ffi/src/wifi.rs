// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phones over Wi-Fi: adding them, letting them in, and removing them. The core decides
//! everything, see `ferry_core::PhoneDesk`.

use std::sync::Arc;

use ferry_core::{DeskApp, PhoneDesk, PhoneRecord};
use ferry_link::{Code, Fingerprint};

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

impl PairedPhone {
    fn for_core(self) -> Option<PhoneRecord> {
        let fingerprint: [u8; Fingerprint::LENGTH] = self.fingerprint.try_into().ok()?;
        Some(PhoneRecord {
            number: self.number.try_into().ok()?,
            fingerprint: Fingerprint::new(fingerprint),
            name: self.name,
        })
    }
}

impl From<&PhoneRecord> for PairedPhone {
    fn from(phone: &PhoneRecord) -> Self {
        Self {
            number: phone.number.to_vec(),
            fingerprint: phone.fingerprint.as_bytes().to_vec(),
            name: phone.name.clone(),
        }
    }
}

impl From<ferry_core::PairingNews> for PairingNews {
    fn from(news: ferry_core::PairingNews) -> Self {
        match news {
            ferry_core::PairingNews::Question(digits) => Self::Question {
                digits: digits.to_string(),
            },
            ferry_core::PairingNews::Added(phone) => Self::Added {
                phone: (&phone).into(),
            },
            ferry_core::PairingNews::Moved => Self::Moved,
            ferry_core::PairingNews::Failed(reason) => Self::Failed {
                reason: reason.into(),
            },
        }
    }
}

impl From<ferry_core::PairingFailure> for PairingFailure {
    fn from(reason: ferry_core::PairingFailure) -> Self {
        match reason {
            ferry_core::PairingFailure::Declined => Self::Declined,
            ferry_core::PairingFailure::DeclinedOnPhone => Self::DeclinedOnPhone,
            ferry_core::PairingFailure::CodeSeen => Self::CodeSeen,
            ferry_core::PairingFailure::NotPrivate => Self::NotPrivate,
            ferry_core::PairingFailure::TooLate => Self::TooLate,
            ferry_core::PairingFailure::NotSaved => Self::NotSaved,
            ferry_core::PairingFailure::Lost => Self::Lost,
        }
    }
}

impl From<ferry_core::WifiProblem> for WifiProblem {
    fn from(problem: ferry_core::WifiProblem) -> Self {
        match problem {
            ferry_core::WifiProblem::NoNetwork => Self::NoNetwork,
            ferry_core::WifiProblem::System => Self::System,
        }
    }
}

/// The app as the core sees it.
struct Told(Arc<dyn WifiApp>);

impl DeskApp for Told {
    fn announce(&self, entries: &[ferry_core::Announcement]) {
        let entries = entries.iter().map(|entry| WifiAnnouncement {
            name: entry.name.clone(),
            service: ferry_core::SERVICE.into(),
            host: entry.host.clone(),
            address: entry.address.ip().octets().to_vec(),
            port: entry.address.port(),
            interface: entry.interface,
        });
        self.0.announce(entries.collect());
    }

    fn save(&self, phone: &PhoneRecord) -> bool {
        self.0.save(phone.into())
    }

    fn forget(&self, number: &[u8; 16]) -> bool {
        self.0.forget(number.to_vec())
    }

    fn show(&self, attempt: u64, news: ferry_core::PairingNews) {
        self.0.show(attempt, news.into());
    }
}

/// The phones over Wi-Fi. Create one for the whole app.
///
/// Every method can block for some seconds, so never call one on the main thread.
#[derive(uniffi::Object)]
pub struct CoreWifi(PhoneDesk);

#[uniffi::export]
impl CoreWifi {
    /// Lists the phones that were paired before. They can't connect until [`start`](Self::start)
    /// was called. One with a wrong number or fingerprint is left out.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(devices: &CoreDevices, phones: Vec<PairedPhone>, app: Arc<dyn WifiApp>) -> Self {
        let phones = phones.into_iter().filter_map(PairedPhone::for_core);
        let app = Arc::new(Told(app));
        Self(PhoneDesk::new(devices.wifi.clone(), phones.collect(), app))
    }

    /// Lets the paired phones connect from now on. Only the first call counts. `name` is what a
    /// phone calls this Mac. It gets to know that after both sides have agreed.
    ///
    /// # Errors
    ///
    /// Returns `System` if this Mac can't listen.
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn start(&self, key: &CoreKey, name: String) -> Result<(), WifiProblem> {
        Ok(self.0.start(&key.key, &name)?)
    }

    /// The person wants to add a phone, or wants another code. Whatever ran before is over.
    ///
    /// # Errors
    ///
    /// Returns an error if no phone could reach this Mac. Call [`close`](Self::close) also then.
    pub fn open(&self, with_code: bool) -> Result<PairingOffer, WifiProblem> {
        let offer = self.0.open(with_code)?;
        Ok(PairingOffer {
            attempt: offer.attempt,
            code: offer.code.map(|code| Arc::new(PairingCode(code))),
            addresses: offer.addresses,
            seconds: offer.time.as_secs().try_into().unwrap_or(u32::MAX),
        })
    }

    /// The person has closed the screen. Nobody can be added any more.
    pub fn close(&self) {
        self.0.close();
    }

    /// The answer to [`PairingNews::Question`]. Only the first one counts.
    pub fn answer(&self, attempt: u64, is_allowed: bool) {
        self.0.answer(attempt, is_allowed);
    }

    /// Forgets a phone, and ends its connection at once. It can't connect any more, even if this
    /// returns `false`: then it couldn't be deleted from the storage.
    #[must_use]
    pub fn remove(&self, number: Vec<u8>) -> bool {
        // Another length can't be saved either.
        let number: Result<[u8; 16], _> = number.try_into();
        number.is_ok_and(|number| self.0.remove(&number))
    }

    /// Says goodbye to all phones before this Mac sleeps, and ends adding one. They connect again
    /// by themselves.
    pub fn rest(&self) {
        self.0.rest();
    }

    /// Says goodbye to all phones. For quitting, after everything else has ended. Nothing works
    /// any more after this.
    pub fn shut_down(&self) {
        self.0.shut_down();
    }
}

#[cfg(test)]
mod tests;
