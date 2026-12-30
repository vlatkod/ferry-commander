// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What Freight Commander on a Mac and on a phone say to each other over Wi-Fi.
//!
//! Both sides use this crate, so they can't drift apart. It only turns messages into bytes and
//! back, and checks their order. It never sends anything, and knows nothing about files.
//!
//! The format is described in `docs/wifi-messages.md`. Once a version of it is released, it
//! must never change. A new version is added instead.
//!
//! Everything that is read here comes from another device, so every length is checked before
//! memory is taken for it, and there is exactly one way to write each message. The first error
//! has to end the connection.

use std::time::Duration;

mod answer;
mod fields;
mod frames;
mod hello;
mod order;
mod request;
#[cfg(test)]
mod tests;
mod wire;

pub use answer::{Access, Answer, Farewell, Problem, StorageInfo, take_page};
pub use fields::{
    Abilities, Date, Folder, Item, ItemKind, Name, Object, Part, Picture, Piece, Text,
};
pub use frames::{Frames, HEADER, MAX_BODY};
pub use hello::{Agreement, Hello, NEWEST, OLDEST, VERSION_1};
pub use order::{Answers, Requests};
pub use request::{Direction, Progress, Request};

/// The most bytes that one [`Request::Read`] or [`Request::Write`] may ask for. In between,
/// other requests get their turn.
pub const MAX_PART: u32 = 4 * 1024 * 1024;
/// The most items in one [`Answer::Items`].
pub const MAX_ITEMS: usize = 1_000;
/// The most items in one folder. Whoever reads a folder with more stops there and says so.
pub const MAX_FOLDER: usize = 1_000_000;
/// So many folders can be read at the same time.
pub const MAX_LISTS: usize = 8;
/// The most storages of one phone.
pub const MAX_STORAGES: usize = 32;

/// If an answer takes longer, the phone sends [`Answer::Working`] this often.
pub const WORKING_EVERY: Duration = Duration::from_secs(5);
/// If the Mac has nothing to ask, it sends [`Request::Ping`] this often.
pub const PING_EVERY: Duration = Duration::from_secs(10);
/// The connection is lost if nothing has arrived for so long, on both sides.
pub const LOST_AFTER: Duration = Duration::from_secs(30);
/// The Mac gives up a request after so long, even if the phone is still working on it.
pub const LONGEST_ANSWER: Duration = Duration::from_mins(30);

/// Why bytes aren't a message, or a message can't be sent. The connection has to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FormatError {
    /// Something is larger than allowed.
    #[error("a message is too large")]
    TooLarge,
    /// The bytes don't have the form of a message.
    #[error("a message can't be read")]
    Invalid,
    /// This version doesn't have such a message.
    #[error("a message is unknown")]
    Unknown,
    /// The message is fine, but nobody has asked for it.
    #[error("a message came at the wrong time")]
    OutOfOrder,
}
