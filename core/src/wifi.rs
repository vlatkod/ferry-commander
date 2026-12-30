// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The connection between a Mac and a phone over Wi-Fi. The messages are in `ferry_messages`,
//! and who may connect at all is in `ferry_link`.

mod begun;
mod phone;
mod pictures;
mod pulse;
#[cfg(test)]
mod tests;

pub use ferry_messages::{Access, Direction, Farewell, Progress as MacProgress};
pub use phone::{PhoneApp, PhoneServer, ServeEnd};
