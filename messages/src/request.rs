// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the Mac says.

use crate::FormatError;
use std::num::NonZeroU16;

use crate::answer::Farewell;
use crate::fields::{Date, Folder, Name, Object, Part, Piece};
use crate::wire::{choices, fields, messages};

messages! {
    /// What the Mac asks for, and what it tells the phone.
    ///
    /// The phone answers one request after the other. It decides for each one whether it is
    /// allowed, whatever it has said before.
    pub enum Request {
        /// Which phone is this? Answered with [`Answer::Phone`](crate::Answer::Phone).
        0x10 Describe,
        /// Which storages are there? Answered with
        /// [`Answer::Storages`](crate::Answer::Storages).
        0x11 Storages,
        /// What is in a folder? Answered with the first
        /// [`Answer::Items`](crate::Answer::Items).
        0x12 List {
            /// The folder.
            folder: Folder,
        },
        /// Is this item still in this folder? Answered with
        /// [`Answer::Child`](crate::Answer::Child).
        0x13 Child {
            /// The folder.
            folder: Folder,
            /// The number of the item.
            object: u64,
        },
        /// Reads a part of a file. Answered with
        /// [`Answer::Reading`](crate::Answer::Reading), any number of
        /// [`Answer::Data`](crate::Answer::Data) and [`Answer::Done`](crate::Answer::Done).
        0x14 Read {
            /// The file.
            file: Object,
            /// The first byte.
            from: u64,
            /// How many bytes, at most [`MAX_PART`](crate::MAX_PART). There are fewer at the
            /// end of the file.
            length: Part,
        },
        /// Asks for a small picture of a file. Answered with
        /// [`Answer::Picture`](crate::Answer::Picture) or
        /// [`Answer::NoPicture`](crate::Answer::NoPicture).
        0x15 Thumbnail {
            /// The file.
            file: Object,
            /// The wanted length of the longer edge in pixels. The phone may send another one.
            edge: NonZeroU16,
        },
        /// The next items of a folder. Answered with [`Answer::Items`](crate::Answer::Items).
        /// Fails with [`Problem::Changed`](crate::Problem::Changed) if the phone has closed the
        /// list, because it keeps only the [`MAX_LISTS`](crate::MAX_LISTS) that were used last.
        0x16 More {
            /// From the last [`Answer::Items`](crate::Answer::Items).
            list: u32,
        },
        /// Nobody wants the rest of a folder any more. Not answered, and ignored if the phone
        /// has closed the list already.
        0x17 CloseList {
            /// From the last [`Answer::Items`](crate::Answer::Items).
            list: u32,
        },
        /// Asks for a checksum of a part of a file, so that the Mac can compare it with its own
        /// bytes without reading it. Answered with [`Answer::Digest`](crate::Answer::Digest).
        0x18 Digest {
            /// The file.
            file: Object,
            /// The first byte.
            from: u64,
            /// The byte after the last one. The phone can stop earlier, so that other requests
            /// get their turn.
            to: u64,
        },
        /// Creates a folder. Never replaces anything.
        0x20 CreateFolder {
            /// Where.
            folder: Folder,
            /// Its name.
            name: Name,
        },
        /// Renames an item. Never replaces anything. Answered with
        /// [`Answer::Renamed`](crate::Answer::Renamed).
        0x21 Rename {
            /// The item.
            item: Object,
            /// Its new name.
            name: Name,
            /// For a file: only if it still has this revision, otherwise it fails with
            /// [`Problem::Changed`](crate::Problem::Changed).
            revision: Option<u64>,
        },
        /// Moves an item to another folder of its storage. Never replaces anything. Answered
        /// with [`Answer::Renamed`](crate::Answer::Renamed).
        0x22 Move {
            /// The item.
            item: Object,
            /// The number of the folder. `None` is the top of the storage.
            to: Option<u64>,
            /// For a file: only if it still has this revision, otherwise it fails with
            /// [`Problem::Changed`](crate::Problem::Changed).
            revision: Option<u64>,
        },
        /// Deletes a file, or a folder with everything in it. If that takes longer than
        /// [`PAGE_AFTER`](crate::PAGE_AFTER), the phone answers with
        /// [`Answer::Deleting`](crate::Answer::Deleting), and the Mac asks it to go on or stops there.
        0x23 Delete {
            /// The item.
            item: Object,
            /// For a file: only if it still has this revision, otherwise it fails with
            /// [`Problem::Changed`](crate::Problem::Changed). Always given when the original of
            /// a move is deleted.
            revision: Option<u64>,
            /// Only the rest of the folder with which the last `Delete` has begun, and never with a
            /// revision. If it isn't that one any more, nothing else is deleted, and this fails
            /// with [`Problem::Changed`](crate::Problem::Changed), or if something is gone, with
            /// [`Problem::PartlyDeleted`](crate::Problem::PartlyDeleted).
            goes_on: bool,
        },
        /// Deletes a folder if nothing is in it. The phone checks that in the same step.
        0x24 DeleteEmpty {
            /// The folder.
            item: Object,
        },
        /// Begins to send a new file. Never replaces anything. Only one file is on its way at a
        /// time, but other requests can come between its parts.
        0x30 Send {
            /// Where.
            folder: Folder,
            /// Its name.
            name: Name,
            /// Its size when it is complete.
            size: u64,
            /// The date that it gets when it is complete.
            modified: Option<Date>,
        },
        /// Continues a file that was cut off. The phone allows that only for a file that this
        /// Mac has begun to send and hasn't finished.
        0x31 Resume {
            /// The incomplete file.
            file: Object,
            /// What the Mac has compared with its original. If it is another one by now, this
            /// fails with [`Problem::Changed`](crate::Problem::Changed).
            revision: u64,
            /// Where to go on. Whatever the file has after it is cut off. If the file is
            /// shorter, this fails with [`Problem::Changed`](crate::Problem::Changed).
            from: u64,
            /// Its size when it is complete.
            size: u64,
            /// The date that it gets when it is complete.
            modified: Option<Date>,
        },
        /// The next part of the file that is being sent. So many bytes follow in
        /// [`Request::Data`], and then the phone answers.
        0x32 Write {
            /// How many bytes, at most [`MAX_PART`](crate::MAX_PART).
            length: Part,
        },
        /// Everything was sent. Answered with [`Answer::Created`](crate::Answer::Created) once
        /// the file is safe.
        0x33 Finish,
        /// Stops sending the file. Answered with
        /// [`Answer::Canceled`](crate::Answer::Canceled).
        0x34 Cancel {
            /// Keep what has arrived, to continue it later with [`Request::Resume`].
            keep: bool,
        },
        /// Bytes that [`Request::Write`] has announced.
        0x3f Data {
            /// The bytes.
            bytes: Piece,
        },
        /// Are you still there?
        0x40 Ping,
        /// What the phone can show about the copies. Not answered.
        0x41 Progress {
            /// `None` if nothing is being copied.
            progress: Option<Progress>,
        },
        /// The Mac ends the connection. Not answered. Can come at any time, even instead of
        /// [`Request::Data`].
        0x42 Goodbye {
            /// Why.
            reason: Farewell,
        },
    }
}

impl Request {
    /// Whether the phone answers it. [`Request::Data`] is answered together with
    /// [`Request::Write`].
    #[must_use]
    pub fn is_answered(&self) -> bool {
        !matches!(
            self,
            Self::Data { .. }
                | Self::CloseList { .. }
                | Self::Progress { .. }
                | Self::Goodbye { .. }
        )
    }
}

/// How far the copies are, for the screen of the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// Where they go.
    pub direction: Direction,
    /// The file that is being copied now.
    pub name: Option<Name>,
    /// How many files are done.
    pub files_done: u64,
    /// How many there are.
    pub files: u64,
    /// How many bytes are done.
    pub bytes_done: u64,
    /// How many there are.
    pub bytes: u64,
    /// How many bytes arrive in a second, once that is known.
    pub speed: Option<u64>,
    /// Every single file was copied and checked, and nothing was left out.
    pub is_complete: bool,
}

fields!(Progress {
    direction,
    name,
    files_done,
    files,
    bytes_done,
    bytes,
    speed,
    is_complete,
});

/// Where files go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// From the phone to the Mac.
    ToMac,
    /// From the Mac to the phone.
    ToPhone,
}

choices!(Direction { 0 ToMac, 1 ToPhone, });
