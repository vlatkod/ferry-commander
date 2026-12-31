// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the phone says.

use std::collections::VecDeque;

use crate::fields::{Abilities, Date, Item, Picture, Piece, Text};
use crate::wire::{Field, Reader, Writer, choices, fields, messages, read_list, size, write_list};
use crate::{FormatError, MAX_BODY, MAX_ITEMS, MAX_STORAGES};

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
        /// Some items of a folder. The phone sends what it has found within a short time, so
        /// that other requests get their turn.
        0x92 Items {
            /// The items. There can be none, for example if none of many files is shared.
            items: Vec<Item>,
            /// How to ask for the rest with [`Request::More`](crate::Request::More). `None` if
            /// this is the end of the folder. A folder keeps its number until the end, and no
            /// other one gets it as long as the connection lasts.
            more: Option<u32>,
            /// On the last page: something was added, removed or renamed in the folder since the
            /// first page, so items can be missing.
            has_changed: bool,
            /// So many items of this message can't be read, or have a name that can't be sent.
            unreadable: u32,
            /// The person doesn't share all files, so there can be more items than these. The
            /// phone doesn't know whether there are.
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
            /// equal. Two parts belong together only if this is equal. It stays the same when
            /// the devices connect again or the app is updated.
            revision: u64,
            /// It had been changed right before, so another change could go unnoticed. If any
            /// part of a file says so, the Mac never deletes that original.
            just_changed: bool,
        },
        /// A small picture.
        0x96 Picture {
            /// The bytes of the picture.
            bytes: Picture,
        },
        /// There is no small picture of this file.
        0x97 NoPicture,
        /// The checksum of a part of a file, for [`Request::Digest`](crate::Request::Digest).
        0x98 Digest {
            /// The revision of the file, as in [`Answer::Reading`].
            revision: u64,
            /// The byte after the last one that is in the checksum.
            to: u64,
            /// Its SHA-256.
            sha256: [u8; 32],
        },
        /// It was done. After [`Answer::Data`], it means that these were all the bytes, and that
        /// the file still has the same revision.
        0xa0 Done,
        /// It wasn't done, or the reading ends here.
        0xa1 Failed {
            /// Why.
            problem: Problem,
        },
        /// The item has its new name or place, for [`Request::Rename`](crate::Request::Rename) and
        /// [`Request::Move`](crate::Request::Move).
        0xa2 Renamed {
            /// The revision of a file, because it can be another one now. `None` for a folder.
            revision: Option<u64>,
        },
        /// The folder isn't deleted yet, for [`Request::Delete`](crate::Request::Delete) without a
        /// revision. The phone goes on when the Mac sends that again with `goes_on`, and never by
        /// itself.
        0xa3 Deleting {
            /// Whether something in it is deleted. Before that, the phone looks at all of it.
            is_any_gone: bool,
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
        /// How the person calls the phone. Comes when a Mac connects, and whenever it has changed.
        /// Never recognise a phone by it.
        0xc3 Called {
            /// The name. At most [`MAX_CALLED`](crate::MAX_CALLED) characters are shown.
            name: Text,
        },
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
        matches!(
            self,
            Self::Working | Self::Changed | Self::Called { .. } | Self::Goodbye { .. }
        )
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

/// Why one side ends the connection. If there was no farewell, it was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Farewell {
    /// The person has disconnected, so the phone doesn't connect again by itself.
    Stopped,
    /// The person has removed the other device.
    Removed,
    /// The app ends, or the computer sleeps. The phone may try again.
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
    /// The folder couldn't be deleted completely, and something in it is gone.
    PartlyDeleted,
    /// Not now, because a copy is running. Ask again later.
    Busy,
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
    12 PartlyDeleted,
    13 Busy,
    14 Other,
});

/// A storage of the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageInfo {
    /// Its number. It stays the same for ever, so that an interrupted copy finds it again.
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

/// Takes as many items from the front as fit into one [`Answer::Items`].
#[must_use]
pub fn take_page(items: &mut VecDeque<Item>) -> Vec<Item> {
    // More than the other fields need.
    let mut left = MAX_BODY - 64;
    let mut page = Vec::new();
    while page.len() < MAX_ITEMS
        && let Some(rest) = items.front().and_then(|item| left.checked_sub(size(item)))
        && let Some(item) = items.pop_front()
    {
        left = rest;
        page.push(item);
    }
    page
}
