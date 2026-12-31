// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which message may come when. Anything else ends the connection.

use crate::{Answer, FormatError, Request};

/// On the phone: checks that the requests of the Mac follow each other as they should.
///
/// Give it each message right before it is handled, one after the other.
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
        if self.has_ended {
            return Err(FormatError::OutOfOrder);
        }
        if let Request::Goodbye { .. } = request {
            self.has_ended = true;
            return Ok(());
        }
        let is_data = matches!(request, Request::Data { .. });
        if is_data != self.waits_for_data() {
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
                let missing = self.missing.ok_or(FormatError::OutOfOrder)?;
                let missing = missing.checked_sub(length.get().into());
                self.missing = Some(missing.ok_or(FormatError::OutOfOrder)?);
                self.announced = length.get();
            }
            Request::Digest { from, to, .. } if from >= to => return Err(FormatError::Invalid),
            // Only a folder takes long, and with a revision, only a file is deleted.
            Request::Delete {
                revision: Some(_),
                goes_on: true,
                ..
            } => return Err(FormatError::Invalid),
            Request::Finish if self.missing == Some(0) => self.missing = None,
            Request::Cancel { .. } if self.missing.is_some() => self.missing = None,
            Request::Send { .. }
            | Request::Resume { .. }
            | Request::Finish
            | Request::Cancel { .. } => return Err(FormatError::OutOfOrder),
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
pub struct Answers {
    expected: Expected,
    has_ended: bool,
}

#[derive(Debug)]
enum Expected {
    Phone,
    Storages,
    Items,
    Child,
    /// From which byte, and how many at most.
    Reading(u64, u32),
    /// How many bytes are missing.
    Data(u64),
    Picture,
    /// After which byte it has to end, and where at the latest.
    Digest(u64, u64),
    Renamed,
    Done,
    /// `Done`, or that it takes longer.
    Deleted,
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
        let expected = match request {
            Request::Describe => Expected::Phone,
            Request::Storages => Expected::Storages,
            Request::List { .. } | Request::More { .. } => Expected::Items,
            Request::Child { .. } => Expected::Child,
            Request::Read { from, length, .. } => Expected::Reading(*from, length.get()),
            Request::Thumbnail { .. } => Expected::Picture,
            Request::Digest { from, to, .. } => Expected::Digest(*from, *to),
            Request::Rename { .. } | Request::Move { .. } => Expected::Renamed,
            Request::Delete { revision: None, .. } => Expected::Deleted,
            Request::CreateFolder { .. }
            | Request::Delete { .. }
            | Request::DeleteEmpty { .. }
            | Request::Ping => Expected::Done,
            Request::Send { .. } | Request::Resume { .. } | Request::Write { .. } => Expected::Sent,
            Request::Finish => Expected::Created,
            Request::Cancel { .. } => Expected::Canceled,
            Request::Data { .. }
            | Request::CloseList { .. }
            | Request::Progress { .. }
            | Request::Goodbye { .. } => Expected::Nothing,
        };
        Self {
            expected,
            has_ended: false,
        }
    }

    /// Checks the next message of the phone before it is used.
    ///
    /// # Errors
    ///
    /// Returns an error if it can't come now.
    pub fn accept(&mut self, answer: &Answer) -> Result<(), FormatError> {
        if self.has_ended {
            return Err(FormatError::OutOfOrder);
        }
        if answer.is_notice() {
            self.has_ended = matches!(answer, Answer::Goodbye { .. });
            return Ok(());
        }
        self.expected = match (&self.expected, answer) {
            (Expected::Phone, Answer::Phone { .. })
            | (Expected::Storages, Answer::Storages { .. })
            | (Expected::Items, Answer::Items { .. })
            | (Expected::Child, Answer::Child { .. })
            | (Expected::Renamed, Answer::Renamed { .. })
            | (Expected::Picture, Answer::Picture { .. } | Answer::NoPicture)
            | (
                Expected::Data(0) | Expected::Done | Expected::Deleted | Expected::Sent,
                Answer::Done,
            )
            | (Expected::Deleted, Answer::Deleting { .. })
            | (Expected::Sent | Expected::Created | Expected::Canceled, Answer::NotSent { .. })
            | (Expected::Created, Answer::Created { .. })
            | (Expected::Canceled, Answer::Canceled { .. })
            | (
                Expected::Phone
                | Expected::Storages
                | Expected::Items
                | Expected::Child
                | Expected::Reading(..)
                | Expected::Data(_)
                | Expected::Picture
                | Expected::Digest(..)
                | Expected::Renamed
                | Expected::Done
                | Expected::Deleted,
                Answer::Failed { .. },
            ) => Expected::Nothing,
            (Expected::Digest(from, most), Answer::Digest { to, .. })
                if from < to && to <= most =>
            {
                Expected::Nothing
            }
            (Expected::Reading(from, most), Answer::Reading { size, .. }) => {
                Expected::Data(size.saturating_sub(*from).min(u64::from(*most)))
            }
            (Expected::Data(missing), Answer::Data { bytes }) => {
                let missing = missing.checked_sub(bytes.as_slice().len() as u64);
                Expected::Data(missing.ok_or(FormatError::TooLarge)?)
            }
            _ => return Err(FormatError::OutOfOrder),
        };
        Ok(())
    }

    /// Whether the answer is complete, so that the next request can be sent.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        matches!(self.expected, Expected::Nothing)
    }
}
