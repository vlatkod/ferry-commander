// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What messages consist of.

use crate::wire::{Field, Reader, Writer, fields};
use crate::{FormatError, MAX_PART};

/// The name of one file or folder.
///
/// It is untrusted, but it is only ever a name: never empty, `.` or `..`, and without `/` and
/// the zero byte, which no phone and no Mac can have in one. Other control characters are
/// possible, so clean it before showing it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Name(String);

impl Name {
    /// The most bytes in UTF-8. Android allows 255 characters.
    pub const MAX: usize = 1_024;

    /// Returns `None` if it can't be a name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Option<Self> {
        let name = name.into();
        let is_name = !matches!(&*name, "" | "." | "..")
            && !name.contains(['/', '\0'])
            && name.len() <= Self::MAX;
        is_name.then_some(Self(name))
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl Field for Name {
    fn write(&self, to: &mut Writer) {
        write_text(&self.0, to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        Self::new(read_text(Self::MAX, from)?).ok_or(FormatError::Invalid)
    }
}

/// A short untrusted text, such as the model of a phone. Clean it before showing it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Text(String);

impl Text {
    /// The most bytes in UTF-8.
    pub const MAX: usize = 256;

    /// Leaves out the end of a text that is too long.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text[..text.floor_char_boundary(Self::MAX)].to_owned())
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Field for Text {
    fn write(&self, to: &mut Writer) {
        write_text(&self.0, to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        read_text(Self::MAX, from).map(Self)
    }
}

fn write_text(text: &str, to: &mut Writer) {
    match u16::try_from(text.len()) {
        Ok(length) => {
            length.write(to);
            to.put(text.as_bytes());
        }
        Err(_) => to.fail(FormatError::TooLarge),
    }
}

fn read_text(most: usize, from: &mut Reader<'_>) -> Result<String, FormatError> {
    let length = usize::from(u16::read(from)?);
    if length > most {
        return Err(FormatError::TooLarge);
    }
    let text = str::from_utf8(from.take(length)?).map_err(|_| FormatError::Invalid)?;
    Ok(text.to_owned())
}

/// Bytes up to the end of the message.
macro_rules! bytes {
    ($(#[$about:meta])* $name:ident, $most:expr) => {
        $(#[$about])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $name(Vec<u8>);

        impl $name {
            /// The most bytes.
            pub const MAX: usize = $most;

            /// Returns `None` if there are none or too many.
            #[must_use]
            pub fn new(bytes: Vec<u8>) -> Option<Self> {
                (1..=Self::MAX).contains(&bytes.len()).then_some(Self(bytes))
            }

            /// The bytes.
            #[must_use]
            pub fn as_slice(&self) -> &[u8] {
                &self.0
            }

            /// The bytes.
            #[must_use]
            pub fn into_vec(self) -> Vec<u8> {
                self.0
            }
        }

        impl Field for $name {
            fn write(&self, to: &mut Writer) {
                to.put(&self.0);
            }

            fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
                let bytes = from.rest();
                if bytes.len() > Self::MAX {
                    return Err(FormatError::TooLarge);
                }
                Self::new(bytes.to_vec()).ok_or(FormatError::Invalid)
            }
        }
    };
}

bytes!(
    /// Some bytes of a file.
    Piece,
    256 * 1024
);
bytes!(
    /// A small picture. The bytes can be anything, so only a decoder of the system may read it.
    Picture,
    500_000
);

/// The length of a part of a file in bytes, from 1 to [`MAX_PART`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part(u32);

impl Part {
    /// Returns `None` if it is zero or too many.
    #[must_use]
    pub fn new(length: u32) -> Option<Self> {
        (1..=MAX_PART).contains(&length).then_some(Self(length))
    }

    /// The number of bytes.
    #[must_use]
    pub fn get(self) -> u32 {
        self.0
    }
}

impl Field for Part {
    fn write(&self, to: &mut Writer) {
        self.0.write(to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        Self::new(u32::read(from)?).ok_or(FormatError::Invalid)
    }
}

/// A moment, with the difference to UTC that the phone's clock had or would have had then.
///
/// The phone works out the offset with the time zone that it has now. So compare only
/// [`seconds`](Self::seconds) to find out whether a file is still the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Date {
    seconds: i64,
    offset: i16,
}

impl Date {
    /// `seconds` since 1970 in UTC, and the `offset` east of UTC in minutes. Returns `None`
    /// outside of the years 1 to 9998, or for more than 18 hours, so that nobody has to think
    /// about dates that can't be shown.
    #[must_use]
    pub fn new(seconds: i64, offset: i16) -> Option<Self> {
        let is_date = (-62_135_596_800..253_370_764_800).contains(&seconds);
        (is_date && offset.unsigned_abs() <= 18 * 60).then_some(Self { seconds, offset })
    }

    /// Seconds since 1970 in UTC.
    #[must_use]
    pub fn seconds(self) -> i64 {
        self.seconds
    }

    /// Minutes east of UTC.
    #[must_use]
    pub fn offset(self) -> i16 {
        self.offset
    }
}

impl Field for Date {
    fn write(&self, to: &mut Writer) {
        self.seconds.write(to);
        self.offset.write(to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        Self::new(i64::read(from)?, i16::read(from)?).ok_or(FormatError::Invalid)
    }
}

/// A folder, or the top of a storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Folder {
    /// The number of the storage.
    pub storage: u64,
    /// The number of the folder. `None` is the top.
    pub folder: Option<u64>,
}

fields!(Folder { storage, folder });

/// A file or folder. Its number is valid only during one connection, also after renaming or
/// moving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Object {
    /// The number of the storage.
    pub storage: u64,
    /// The number of the item.
    pub object: u64,
}

fields!(Object { storage, object });

/// Something in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its number, for later requests.
    pub object: u64,
    /// Its name.
    pub name: Name,
    /// What it is.
    pub kind: ItemKind,
    /// When it was last changed.
    pub modified: Option<Date>,
}

fields!(Item {
    object,
    name,
    kind,
    modified,
});

/// What an [`Item`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// A folder.
    Folder,
    /// A file.
    File {
        /// Its size in bytes.
        size: u64,
        /// See [`Answer::Reading`](crate::Answer::Reading).
        revision: u64,
    },
}

impl Field for ItemKind {
    fn write(&self, to: &mut Writer) {
        match self {
            Self::Folder => 0_u8.write(to),
            Self::File { size, revision } => {
                1_u8.write(to);
                size.write(to);
                revision.write(to);
            }
        }
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        match u8::read(from)? {
            0 => Ok(Self::Folder),
            1 => Ok(Self::File {
                size: u64::read(from)?,
                revision: u64::read(from)?,
            }),
            _ => Err(FormatError::Invalid),
        }
    }
}

/// What the Mac may do on a storage. This only helps the Mac to show what works. The phone
/// checks every request again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "independent abilities")]
pub struct Abilities {
    /// Files can be copied to it.
    pub send: bool,
    /// Folders can be created.
    pub create_folder: bool,
    /// Items can be renamed.
    pub rename: bool,
    /// Items can be moved to another folder.
    pub move_items: bool,
    /// Items can be deleted.
    pub delete: bool,
}

fields!(Abilities {
    send,
    create_folder,
    rename,
    move_items,
    delete,
});
