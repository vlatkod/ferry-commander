// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the phone says.

use crate::fields::{Abilities, Date, Item, Picture, Piece, Text};
use crate::wire::{Field, Reader, Writer, choices, fields, messages, read_list, write_list};
use crate::{FormatError, MAX_ITEMS, MAX_STORAGES};

messages! {
    /// What the phone answers, and what it tells the Mac.
    pub enum Answer {
        /// The phone, for [`Request::Describe`](crate::Request::Describe).
        0x90 Phone {
            /// Who made it.
            manufacturer: Text,
            /// Its model, as over the cable.
            model: Text,
        },
        /// The storages, for [`Request::Storages`](crate::Request::Storages).
        0x91 Storages {
            /// What the person shares.
            access: Access,
            /// Internal storage, SD cards and so on.
            storages: Vec<StorageInfo>,
        },
        /// Some items of a folder.
        0x92 Items {
            /// The items.
            items: Vec<Item>,
        },
        /// That was everything in the folder.
        0x93 End {
            /// There are items that couldn't be read, or have a name that can't be sent.
            has_unreadable: bool,
            /// There are items that the person doesn't share.
            has_hidden: bool,
        },
        /// The item, for [`Request::Child`](crate::Request::Child).
        0x94 Child {
            /// `None` if it is somewhere else now.
            item: Option<Item>,
        },
        /// The file is open, and its bytes follow.
        0x95 Reading {
            /// Its size now.
            size: u64,
            /// When it was last changed.
            modified: Option<Date>,
            /// Another number means that it isn't the same any more, even if size and date are
            /// equal. Two parts belong together only if this is equal.
            revision: u64,
            /// It had been changed right before, so another change could go unnoticed. The Mac
            /// doesn't delete such an original.
            just_changed: bool,
        },
        /// A small picture.
        0x96 Picture {
            /// The bytes of the picture.
            bytes: Picture,
        },
        /// There is no small picture of this file.
        0x97 NoPicture,
        /// It was done, or everything was sent.
        0xa0 Done,
        /// It wasn't done, or the reading ends here.
        0xa1 Failed {
            /// Why.
            problem: Problem,
        },
        /// The file is complete and safe, for [`Request::Finish`](crate::Request::Finish).
        0xb0 Created {
            /// Its number.
            object: u64,
        },
        /// The sending has ended, for [`Request::Cancel`](crate::Request::Cancel).
        0xb1 Canceled {
            /// The number of the incomplete file, if it is still there.
            left: Option<u64>,
        },
        /// The sending has ended with a problem, for all requests that send a file.
        0xb2 NotSent {
            /// Why.
            problem: Problem,
            /// The number of the incomplete file, if it is still there.
            left: Option<u64>,
        },
        /// Bytes of a file.
        0xbf Data {
            /// The bytes.
            bytes: Piece,
        },
        /// The answer takes longer, but the phone is still there. Can come at any time.
        0xc0 Working,
        /// Storages, free space or permissions have changed, so ask again. Can come at any
        /// time.
        0xc1 Changed,
        /// The phone ends the connection. Can come at any time.
        0xc2 Goodbye {
            /// Why.
            reason: Farewell,
        },
    }
}

impl Answer {
    /// Whether it can come at any time, and answers nothing.
    #[must_use]
    pub fn is_notice(&self) -> bool {
        matches!(self, Self::Working | Self::Changed | Self::Goodbye { .. })
    }
}

/// What the person shares with the Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Nothing.
    Nothing,
    /// All files.
    AllFiles,
    /// All photos and videos.
    Photos,
    /// The photos and videos that the person has chosen.
    ChosenPhotos,
}

choices!(Access { 0 Nothing, 1 AllFiles, 2 Photos, 3 ChosenPhotos, });

/// Why the phone ends the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Farewell {
    /// The person has disconnected.
    Stopped,
    /// The person has removed this Mac.
    Removed,
    /// Android ends the app.
    Ended,
}

choices!(Farewell { 0 Stopped, 1 Removed, 2 Ended, });

/// Why the phone didn't do something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// The storage or the item isn't there.
    NotFound,
    /// It is a file, and a folder is needed, or the other way round.
    WrongKind,
    /// The person doesn't share this.
    NotShared,
    /// Android or the storage doesn't allow it.
    Denied,
    /// The item has changed, or its number isn't valid any more.
    Changed,
    /// The name is taken.
    Taken,
    /// The storage can't have this name.
    BadName,
    /// The storage is full.
    Full,
    /// The file is too large for this storage.
    FileTooLarge,
    /// The card was taken out, or the storage doesn't answer.
    StorageGone,
    /// The phone can't do this.
    Unsupported,
    /// Something is in the folder.
    NotEmpty,
    /// Anything else.
    Other,
}

choices!(Problem {
    0 NotFound,
    1 WrongKind,
    2 NotShared,
    3 Denied,
    4 Changed,
    5 Taken,
    6 BadName,
    7 Full,
    8 FileTooLarge,
    9 StorageGone,
    10 Unsupported,
    11 NotEmpty,
    12 Other,
});

/// A storage of the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageInfo {
    /// Its number, valid only during one connection.
    pub id: u64,
    /// What Android calls it.
    pub name: Text,
    /// Whether it can be taken out.
    pub removable: bool,
    /// Its size in bytes.
    pub capacity: u64,
    /// The free space in bytes.
    pub free: u64,
    /// What the Mac may do there.
    pub abilities: Abilities,
}

fields!(StorageInfo {
    id,
    name,
    removable,
    capacity,
    free,
    abilities,
});

impl Field for Vec<StorageInfo> {
    fn write(&self, to: &mut Writer) {
        write_list(self, MAX_STORAGES, to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        read_list(MAX_STORAGES, from)
    }
}

impl Field for Vec<Item> {
    fn write(&self, to: &mut Writer) {
        write_list(self, MAX_ITEMS, to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        read_list(MAX_ITEMS, from)
    }
}
