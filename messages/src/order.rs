// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which message may come when. Anything else ends the connection.

use crate::{Answer, FormatError, MAX_FOLDER, Request};

/// On the phone: checks that the requests of the Mac follow each other as they should.
#[derive(Debug, Default)]
pub struct Requests {
    /// How many bytes are missing in the file that is being sent.
    missing: Option<u64>,
    /// How many bytes were announced for the current part.
    announced: u32,
    has_ended: bool,
}

impl Requests {
    /// Checks the next request before anything is done with it.
    ///
    /// # Errors
    ///
    /// Returns an error if it can't come now.
    pub fn accept(&mut self, request: &Request) -> Result<(), FormatError> {
        let is_data = matches!(request, Request::Data { .. });
        if self.has_ended || is_data != (self.announced > 0) {
            return Err(FormatError::OutOfOrder);
        }
        match request {
            Request::Data { bytes } => {
                let length = u32::try_from(bytes.as_slice().len());
                let length = length.map_err(|_| FormatError::TooLarge)?;
                let announced = self.announced.checked_sub(length);
                self.announced = announced.ok_or(FormatError::OutOfOrder)?;
            }
            Request::Send { size, .. } if self.missing.is_none() => self.missing = Some(*size),
            Request::Resume { from, size, .. } if self.missing.is_none() => {
                let missing = size.checked_sub(*from).ok_or(FormatError::Invalid)?;
                self.missing = Some(missing);
            }
            Request::Write { length } => {
                let missing = self
                    .missing
                    .and_then(|missing| missing.checked_sub(length.get().into()));
                self.missing = Some(missing.ok_or(FormatError::OutOfOrder)?);
                self.announced = length.get();
            }
            Request::Finish if self.missing == Some(0) => self.missing = None,
            Request::Cancel if self.missing.is_some() => self.missing = None,
            Request::Send { .. } | Request::Resume { .. } | Request::Finish | Request::Cancel => {
                return Err(FormatError::OutOfOrder);
            }
            Request::Goodbye => self.has_ended = true,
            _ => {}
        }
        Ok(())
    }

    /// Whether the bytes of a part are still missing. The phone answers only after them, even
    /// if it knows before that they are of no use.
    #[must_use]
    pub fn waits_for_data(&self) -> bool {
        self.announced > 0
    }

    /// The phone has answered with [`Answer::NotSent`], so no file is being sent any more.
    pub fn not_sent(&mut self) {
        self.missing = None;
    }
}

/// On the Mac: checks that the answers fit the request.
#[derive(Debug)]
pub struct Answers(Expected);

#[derive(Debug)]
enum Expected {
    Phone,
    Storages,
    Items {
        most: u32,
    },
    Child,
    Reading {
        most: u32,
    },
    Data {
        most: u32,
    },
    Picture,
    Done,
    /// `Done`, or that the sending has ended.
    Sent,
    Created,
    Canceled,
    Nothing,
}

impl Answers {
    /// What can follow after this request.
    #[must_use]
    pub fn to(request: &Request) -> Self {
        Self(match request {
            Request::Describe => Expected::Phone,
            Request::Storages => Expected::Storages,
            Request::List { .. } => Expected::Items { most: MAX_FOLDER },
            Request::Child { .. } => Expected::Child,
            Request::Read { length, .. } => Expected::Reading { most: length.get() },
            Request::Thumbnail { .. } => Expected::Picture,
            Request::CreateFolder { .. }
            | Request::Rename { .. }
            | Request::Move { .. }
            | Request::Delete { .. }
            | Request::DeleteCopied { .. }
            | Request::DeleteEmpty { .. }
            | Request::Ping => Expected::Done,
            Request::Send { .. } | Request::Resume { .. } | Request::Write { .. } => Expected::Sent,
            Request::Finish => Expected::Created,
            Request::Cancel => Expected::Canceled,
            Request::Data { .. } | Request::Progress { .. } | Request::Goodbye => Expected::Nothing,
        })
    }

    /// Checks the next message of the phone before it is used.
    ///
    /// # Errors
    ///
    /// Returns an error if it can't come now.
    pub fn accept(&mut self, answer: &Answer) -> Result<(), FormatError> {
        if answer.is_notice() {
            return Ok(());
        }
        self.0 = match (&self.0, answer) {
            (Expected::Phone, Answer::Phone { .. })
            | (Expected::Storages, Answer::Storages { .. })
            | (Expected::Items { .. }, Answer::End { .. })
            | (Expected::Child, Answer::Child { .. })
            | (Expected::Picture, Answer::Picture { .. } | Answer::NoPicture)
            | (Expected::Data { .. } | Expected::Done | Expected::Sent, Answer::Done)
            | (Expected::Sent | Expected::Created | Expected::Canceled, Answer::NotSent { .. })
            | (Expected::Created, Answer::Created { .. })
            | (Expected::Canceled, Answer::Canceled { .. })
            | (
                Expected::Phone
                | Expected::Storages
                | Expected::Items { .. }
                | Expected::Child
                | Expected::Reading { .. }
                | Expected::Data { .. }
                | Expected::Picture
                | Expected::Done,
                Answer::Failed { .. },
            ) => Expected::Nothing,
            (Expected::Reading { most }, Answer::Reading { .. }) => Expected::Data { most: *most },
            // An empty one would allow answering for ever.
            (Expected::Items { most }, Answer::Items { items }) if !items.is_empty() => {
                Expected::Items {
                    most: less(*most, items.len())?,
                }
            }
            (Expected::Data { most }, Answer::Data { bytes }) => Expected::Data {
                most: less(*most, bytes.as_slice().len())?,
            },
            _ => return Err(FormatError::OutOfOrder),
        };
        Ok(())
    }

    /// Whether the answer is complete, so that the next request can be sent.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        matches!(self.0, Expected::Nothing)
    }
}

fn less(most: u32, count: usize) -> Result<u32, FormatError> {
    let count = u32::try_from(count).ok();
    let left = count.and_then(|count| most.checked_sub(count));
    left.ok_or(FormatError::TooLarge)
}
