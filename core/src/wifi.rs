// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The connection between a Mac and a phone over Wi-Fi. The messages are in `ferry_messages`,
//! and who may connect at all is in `ferry_link`.
//!
//! [`PhoneServer`] is the phone's side. On the Mac, [`WifiPhones`] is another way to reach
//! devices, next to USB, and everything above it stays the same.

mod begun;
#[cfg(not(target_os = "android"))]
mod desk;
#[cfg(target_os = "macos")]
mod dns_sd;
#[cfg(not(target_os = "android"))]
mod listen;
#[cfg(not(target_os = "android"))]
mod mac;
mod phone;
mod pictures;
mod pulse;
mod search;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(not(target_os = "android"))]
pub use desk::{
    DeskApp, PairingFailure, PairingNews, PairingOffer, PhoneDesk, PhoneRecord, WifiProblem,
};
#[cfg(target_os = "macos")]
pub use dns_sd::DnsSd;
pub use ferry_messages::{Access, Direction, Farewell, Progress as MacProgress};
#[cfg(not(target_os = "android"))]
pub use listen::{Announcement, Listener, Reception, SERVICE};
#[cfg(not(target_os = "android"))]
pub use mac::{PairedPhone, WifiPhones};
pub use phone::{PhoneApp, PhoneServer, ServeEnd};
pub use search::{Ending, MacSearch, MacState, SearchApp, Trouble, is_near};
