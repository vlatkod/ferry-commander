// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finding out which version both sides understand.

use crate::FormatError;
use crate::wire::{Field, Reader, Writer};

/// The first version, from Freight Commander 1.1.
pub const VERSION_1: u16 = 1;
/// The oldest version that this side still understands.
pub const OLDEST: u16 = VERSION_1;
/// The newest version that this side understands.
pub const NEWEST: u16 = VERSION_1;

const MARK: [u8; 4] = *b"Frgt";

/// The first message of both sides. Each sends it without waiting for the other one, right after
/// the encryption is ready, even if the devices don't know each other yet.
///
/// Its beginning stays the same in all versions. Later ones may add something at the end, which
/// older ones ignore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    oldest: u16,
    newest: u16,
    wants_to_pair: bool,
}

/// What two [`Hello`] have in common.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agreement {
    /// Both sides use this version.
    Version(u16),
    /// This side is too old and needs an update.
    UpdateThis,
    /// The other side is too old and needs an update.
    UpdateOther,
}

impl Hello {
    /// The largest message that can be a hello.
    pub const MAX: usize = 64;

    /// What this side understands.
    pub const OURS: Self = Self {
        oldest: OLDEST,
        newest: NEWEST,
        wants_to_pair: false,
    };

    /// The same, from a phone that wants to pair.
    #[must_use]
    pub const fn to_pair(self) -> Self {
        Self {
            wants_to_pair: true,
            ..self
        }
    }

    /// Whether the phone wants to pair, even if both know each other already. A Mac never says
    /// so.
    #[must_use]
    pub const fn wants_to_pair(self) -> bool {
        self.wants_to_pair
    }

    /// Returns `None` if the oldest version is newer than the newest one, or 0.
    #[must_use]
    pub fn new(oldest: u16, newest: u16) -> Option<Self> {
        (1..=newest).contains(&oldest).then_some(Self {
            oldest,
            newest,
            wants_to_pair: false,
        })
    }

    /// The bytes of this message, with its length in front.
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        let mut to = Writer::default();
        let length: u32 = 9;
        length.write(&mut to);
        to.put(&MARK);
        self.oldest.write(&mut to);
        self.newest.write(&mut to);
        self.wants_to_pair.write(&mut to);
        to.into_bytes()
    }

    /// Reads it from what [`Frames`](crate::Frames) returns.
    ///
    /// # Errors
    ///
    /// Returns an error if the other side isn't Freight Commander.
    pub fn decode(body: &[u8]) -> Result<Self, FormatError> {
        if body.len() > Self::MAX {
            return Err(FormatError::TooLarge);
        }
        let mut from = Reader::new(body);
        if from.take(MARK.len())? != MARK {
            return Err(FormatError::Unknown);
        }
        let (oldest, newest) = (u16::read(&mut from)?, u16::read(&mut from)?);
        let wants_to_pair = bool::read(&mut from)?;
        let hello = Self::new(oldest, newest).ok_or(FormatError::Invalid)?;
        Ok(Self {
            wants_to_pair,
            ..hello
        })
    }

    /// Chooses the newest version that both understand. Both sides get the same result.
    #[must_use]
    pub fn agree(self, other: Self) -> Agreement {
        let version = self.newest.min(other.newest);
        if version >= self.oldest.max(other.oldest) {
            Agreement::Version(version)
        } else if self.newest < other.newest {
            Agreement::UpdateThis
        } else {
            Agreement::UpdateOther
        }
    }
}
