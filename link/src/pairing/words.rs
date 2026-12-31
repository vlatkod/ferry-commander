// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The messages for pairing.

use ferry_messages::FormatError;

/// A name has at most so many bytes, because no message has more than 64.
const MAX_NAME: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Mac,
    Phone,
}

impl Side {
    pub(crate) fn other(self) -> Self {
        match self {
            Self::Mac => Self::Phone,
            Self::Phone => Self::Mac,
        }
    }
}

/// Why a device didn't want to pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The Mac doesn't show the screen for pairing, or its time is over.
    NotOpen,
    /// The Mac shows an address and not a code, or the other way round.
    OtherWay,
    /// The key of the code is wrong or was used before.
    WrongKey,
    /// The Mac is pairing with another phone.
    Busy,
    /// The person said that the digits are different, or cancelled.
    Declined,
    /// The device couldn't save the other one.
    NotSaved,
}

impl Refusal {
    pub(crate) const ALL: [Self; 6] = [
        Self::NotOpen,
        Self::OtherWay,
        Self::WrongKey,
        Self::Busy,
        Self::Declined,
        Self::NotSaved,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Word {
    StartWithCode([u8; 16]),
    StartWithAddress,
    Commit([u8; 32]),
    Number([u8; 16]),
    Equal,
    Name(String),
    Saved,
    No(Refusal),
}

impl Word {
    /// The bytes of the message, with the length in front.
    pub(crate) fn encode(&self, from: Side) -> Vec<u8> {
        let (mac, phone, fields): (u8, u8, &[u8]) = match self {
            Self::StartWithCode(key) => (0, 0xe0, key),
            Self::StartWithAddress => (0, 0xe1, &[]),
            Self::Commit(commitment) => (0x60, 0, commitment),
            Self::Number(number) => (0x61, 0xe2, number),
            Self::Equal => (0x62, 0xe3, &[]),
            Self::Name(name) => (0x63, 0xe4, name.as_bytes()),
            Self::Saved => (0x64, 0xe5, &[]),
            Self::No(why) => (0x6f, 0xef, &[*why as u8]),
        };
        let kind = match from {
            Side::Mac => mac,
            Side::Phone => phone,
        };
        debug_assert!(kind != 0, "the other side says this");
        // Never more than 64.
        let length = u32::try_from(1 + fields.len()).unwrap_or(0);
        [&length.to_be_bytes()[..], &[kind], fields].concat()
    }

    /// Reads a message without its length.
    pub(crate) fn decode(from: Side, body: &[u8]) -> Result<Self, FormatError> {
        let (&kind, fields) = body.split_first().ok_or(FormatError::Invalid)?;
        let word = match (from, kind) {
            (Side::Phone, 0xe0) => Self::StartWithCode(exactly(fields)?),
            (Side::Phone, 0xe1) => Self::StartWithAddress,
            (Side::Mac, 0x60) => Self::Commit(exactly(fields)?),
            (Side::Mac, 0x61) | (Side::Phone, 0xe2) => Self::Number(exactly(fields)?),
            (Side::Mac, 0x62) | (Side::Phone, 0xe3) => Self::Equal,
            (Side::Mac, 0x63) | (Side::Phone, 0xe4) => {
                let name = str::from_utf8(fields).map_err(|_| FormatError::Invalid)?;
                if name.len() > MAX_NAME {
                    return Err(FormatError::TooLarge);
                }
                Self::Name(name.to_owned())
            }
            (Side::Mac, 0x64) | (Side::Phone, 0xe5) => Self::Saved,
            (Side::Mac, 0x6f) | (Side::Phone, 0xef) => {
                let [why] = exactly(fields)?;
                let why = Refusal::ALL.get(usize::from(why));
                Self::No(*why.ok_or(FormatError::Invalid)?)
            }
            _ => return Err(FormatError::Unknown),
        };
        let has_no_fields = matches!(word, Self::StartWithAddress | Self::Equal | Self::Saved);
        if has_no_fields && !fields.is_empty() {
            return Err(FormatError::Invalid);
        }
        Ok(word)
    }
}

fn exactly<const N: usize>(fields: &[u8]) -> Result<[u8; N], FormatError> {
    fields.try_into().map_err(|_| FormatError::Invalid)
}

pub(crate) fn shorten(name: &str) -> String {
    name[..name.floor_char_boundary(MAX_NAME)].to_owned()
}

/// Leaves out what can't be seen or would change the direction of the text around it.
#[must_use]
pub fn clean(name: &str) -> String {
    let is_shown = |character: &char| {
        !character.is_control()
            && !matches!(character,
                '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
                | '\u{ffa0}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let name: String = name.chars().filter(is_shown).collect();
    name.trim().to_owned()
}
