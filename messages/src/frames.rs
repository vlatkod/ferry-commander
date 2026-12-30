// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Cutting a stream of bytes into messages.

use crate::FormatError;

/// The length in front of every message, in bytes.
pub const HEADER: usize = 4;
/// The most bytes of a message, without its length.
pub const MAX_BODY: usize = 512 * 1024;

/// Puts messages together from bytes that arrive in any portions.
///
/// It never has more than one message and one portion in memory, and never takes memory
/// because of a length that the other side only claims.
#[derive(Debug)]
pub struct Frames {
    bytes: Vec<u8>,
    /// Where the next message begins.
    start: usize,
    most: usize,
    has_failed: bool,
}

impl Frames {
    /// `most` is the largest message that is accepted, up to [`MAX_BODY`]. Accept only short
    /// ones for as long as the other side isn't known.
    #[must_use]
    pub fn new(most: usize) -> Self {
        Self {
            bytes: Vec::new(),
            start: 0,
            most: most.min(MAX_BODY),
            has_failed: false,
        }
    }

    /// From now on, accepts messages of this size.
    pub fn set_most(&mut self, most: usize) {
        self.most = most.min(MAX_BODY);
    }

    /// Adds bytes that have arrived. Take all messages out with [`next`](Self::next) before
    /// adding more.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.has_failed {
            return;
        }
        self.bytes.drain(..self.start);
        self.start = 0;
        self.bytes.extend_from_slice(bytes);
    }

    /// Returns the next message, or `None` if more bytes are needed.
    ///
    /// # Errors
    ///
    /// Returns an error if a message is empty or too large. After that there is nothing more
    /// to read, because nobody knows where the next message begins.
    #[expect(
        clippy::should_implement_trait,
        reason = "more can follow after `None`"
    )]
    pub fn next(&mut self) -> Result<Option<&[u8]>, FormatError> {
        if self.has_failed {
            return Err(FormatError::Invalid);
        }
        let bytes = &self.bytes[self.start..];
        let Some((length, bytes)) = bytes.split_first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let length = usize::try_from(u32::from_be_bytes(*length)).unwrap_or(usize::MAX);
        if length == 0 || length > self.most {
            self.has_failed = true;
            self.bytes = Vec::new();
            self.start = 0;
            return Err(if length == 0 {
                FormatError::Invalid
            } else {
                FormatError::TooLarge
            });
        }
        if bytes.len() < length {
            return Ok(None);
        }
        let start = self.start + HEADER;
        self.start = start + length;
        Ok(Some(&self.bytes[start..self.start]))
    }

    /// Whether a message has begun and isn't complete. If the connection ends now, it was cut
    /// off.
    #[must_use]
    pub fn is_inside(&self) -> bool {
        self.start < self.bytes.len()
    }
}
