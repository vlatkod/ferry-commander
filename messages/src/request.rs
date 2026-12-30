// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the Mac says.

use crate::FormatError;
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
        /// What is in a folder? Answered with any number of
        /// [`Answer::Items`](crate::Answer::Items) and one
        /// [`Answer::End`](crate::Answer::End).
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
            edge: u16,
        },
        /// Creates a folder. Never replaces anything.
        0x20 CreateFolder {
            /// Where.
            folder: Folder,
            /// Its name.
            name: Name,
        },
        /// Renames an item. Never replaces anything.
        0x21 Rename {
            /// The item.
            item: Object,
            /// Its new name.
            name: Name,
        },
        /// Moves an item to another folder of its storage. Never replaces anything.
        0x22 Move {
            /// The item.
            item: Object,
            /// The number of the folder. `None` is the top of the storage.
            to: Option<u64>,
        },
        /// Deletes a file, or a folder with everything in it. Only for a delete that the person
        /// asked for.
        0x23 Delete {
            /// The item.
            item: Object,
        },
        /// Deletes a file that was moved to the Mac, if nothing about it has changed since. It
        /// fails with [`Problem::Changed`](crate::Problem::Changed) if it isn't this file any
        /// more, or if it had been changed right before it was read.
        0x24 DeleteCopied {
            /// The file.
            file: Object,
            /// From [`Answer::Reading`](crate::Answer::Reading).
            revision: u64,
        },
        /// Deletes a folder if nothing is in it. The phone checks that in the same step.
        0x25 DeleteEmpty {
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
            /// Where to go on. Whatever the file has after it is cut off.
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
        /// The file isn't wanted any more. Answered with
        /// [`Answer::Canceled`](crate::Answer::Canceled).
        0x34 Cancel,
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
        /// The Mac ends the connection. Not answered.
        0x42 Goodbye,
    }
}

impl Request {
    /// Whether the phone answers it. [`Request::Data`] is answered together with
    /// [`Request::Write`].
    #[must_use]
    pub fn is_answered(&self) -> bool {
        !matches!(
            self,
            Self::Data { .. } | Self::Progress { .. } | Self::Goodbye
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
}

fields!(Progress {
    direction,
    name,
    files_done,
    files,
    bytes_done,
    bytes,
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
