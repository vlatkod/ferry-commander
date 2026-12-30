// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Writing and reading the parts of a message.

use std::num::NonZeroU16;

use crate::FormatError;
use crate::frames::{HEADER, MAX_BODY};

/// The bytes of a message that is being written.
#[derive(Default)]
pub(crate) struct Writer {
    bytes: Vec<u8>,
    error: Option<FormatError>,
}

impl Writer {
    pub(crate) fn message(kind: u8) -> Self {
        let mut bytes = vec![0; HEADER];
        bytes.push(kind);
        Self { bytes, error: None }
    }

    pub(crate) fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    pub(crate) fn fail(&mut self, error: FormatError) {
        self.error.get_or_insert(error);
    }

    /// The bytes as they are.
    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Fills in the length.
    pub(crate) fn finish(mut self) -> Result<Vec<u8>, FormatError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let length = self.bytes.len() - HEADER;
        if length > MAX_BODY {
            return Err(FormatError::TooLarge);
        }
        let length = u32::try_from(length).map_err(|_| FormatError::TooLarge)?;
        for (place, byte) in self.bytes.iter_mut().zip(length.to_be_bytes()) {
            *place = byte;
        }
        Ok(self.bytes)
    }
}

/// The bytes of a message that aren't read yet.
pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], FormatError> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(FormatError::Invalid)?;
        self.0 = rest;
        Ok(taken)
    }

    /// Takes everything that is left.
    pub(crate) fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    pub(crate) fn end(self) -> Result<(), FormatError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(FormatError::Invalid)
        }
    }
}

/// A part of a message. What is written can be read again, and there is no second way to
/// write the same.
pub(crate) trait Field: Sized {
    fn write(&self, to: &mut Writer);
    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError>;
}

macro_rules! numbers {
    ($($number:ty),*) => {$(
        impl Field for $number {
            fn write(&self, to: &mut Writer) {
                to.put(&self.to_be_bytes());
            }

            fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
                let bytes = from.take(size_of::<Self>())?;
                let bytes = bytes.try_into().map_err(|_| FormatError::Invalid)?;
                Ok(Self::from_be_bytes(bytes))
            }
        }
    )*};
}

numbers!(u8, u16, u32, u64, i16, i64);

impl<const LENGTH: usize> Field for [u8; LENGTH] {
    fn write(&self, to: &mut Writer) {
        to.put(self);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        let bytes = from.take(LENGTH)?;
        bytes.try_into().map_err(|_| FormatError::Invalid)
    }
}

impl Field for bool {
    fn write(&self, to: &mut Writer) {
        u8::from(*self).write(to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        match u8::read(from)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(FormatError::Invalid),
        }
    }
}

impl Field for NonZeroU16 {
    fn write(&self, to: &mut Writer) {
        self.get().write(to);
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        Self::new(u16::read(from)?).ok_or(FormatError::Invalid)
    }
}

impl<T: Field> Field for Option<T> {
    fn write(&self, to: &mut Writer) {
        self.is_some().write(to);
        if let Some(value) = self {
            value.write(to);
        }
    }

    fn read(from: &mut Reader<'_>) -> Result<Self, FormatError> {
        bool::read(from)?.then(|| T::read(from)).transpose()
    }
}

/// How many bytes a field takes.
pub(crate) fn size(field: &impl Field) -> usize {
    let mut to = Writer::default();
    field.write(&mut to);
    to.bytes.len()
}

/// Writes a list with its length.
pub(crate) fn write_list<T: Field>(list: &[T], most: usize, to: &mut Writer) {
    match u16::try_from(list.len()) {
        Ok(count) if list.len() <= most => {
            count.write(to);
            for item in list {
                item.write(to);
            }
        }
        _ => to.fail(FormatError::TooLarge),
    }
}

/// Reads a list. Takes memory only for items that are there.
pub(crate) fn read_list<T: Field>(
    most: usize,
    from: &mut Reader<'_>,
) -> Result<Vec<T>, FormatError> {
    let count = usize::from(u16::read(from)?);
    if count > most {
        return Err(FormatError::TooLarge);
    }
    let mut list = Vec::new();
    for _ in 0..count {
        list.push(T::read(from)?);
    }
    Ok(list)
}

/// Defines all messages of one direction: the number, the name and the fields of each.
macro_rules! messages {
    (
        $(#[$about:meta])*
        pub enum $direction:ident {
            $(
                $(#[$note:meta])*
                $kind:literal $name:ident $({ $($(#[$hint:meta])* $field:ident: $type:ty,)* })?,
            )*
        }
    ) => {
        $(#[$about])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum $direction {
            $($(#[$note])* $name $({ $($(#[$hint])* $field: $type,)* })?,)*
        }

        impl $direction {
            /// The numbers and names of all messages.
            #[cfg(test)]
            pub(crate) const KINDS: &[(u8, &str)] = &[$(($kind, stringify!($name)),)*];

            /// The bytes of this message, with its length in front.
            ///
            /// # Errors
            ///
            /// Returns [`FormatError::TooLarge`] if there is too much in it.
            pub fn encode(&self) -> Result<Vec<u8>, FormatError> {
                match self {
                    $(Self::$name $({ $($field,)* })? => {
                        #[allow(unused_mut, reason = "some have no fields")]
                        let mut to = $crate::wire::Writer::message($kind);
                        $($($crate::wire::Field::write($field, &mut to);)*)?
                        to.finish()
                    })*
                }
            }

            /// Reads a message from what [`Frames`](crate::Frames) returns.
            ///
            /// # Errors
            ///
            /// Returns an error if this isn't exactly one message that is allowed.
            pub fn decode(body: &[u8]) -> Result<Self, FormatError> {
                let mut from = $crate::wire::Reader::new(body);
                let message = match <u8 as $crate::wire::Field>::read(&mut from)? {
                    $($kind => Self::$name $({
                        $($field: $crate::wire::Field::read(&mut from)?,)*
                    })?,)*
                    _ => return Err(FormatError::Unknown),
                };
                from.end()?;
                Ok(message)
            }
        }
    };
}
pub(crate) use messages;

/// An enum without contents that is one byte.
macro_rules! choices {
    ($name:ident { $($kind:literal $choice:ident,)* }) => {
        #[cfg(test)]
        impl $name {
            /// For the test of the description.
            pub(crate) const CHOICES: &[(u8, &str)] = &[$(($kind, stringify!($choice)),)*];
        }

        impl $crate::wire::Field for $name {
            fn write(&self, to: &mut $crate::wire::Writer) {
                let kind: u8 = match self {
                    $(Self::$choice => $kind,)*
                };
                kind.write(to);
            }

            fn read(from: &mut $crate::wire::Reader<'_>) -> Result<Self, FormatError> {
                match u8::read(from)? {
                    $($kind => Ok(Self::$choice),)*
                    _ => Err(FormatError::Invalid),
                }
            }
        }
    };
}
pub(crate) use choices;

/// A struct whose fields follow each other.
macro_rules! fields {
    ($name:ident { $($field:ident),* $(,)? }) => {
        impl $crate::wire::Field for $name {
            fn write(&self, to: &mut $crate::wire::Writer) {
                $($crate::wire::Field::write(&self.$field, to);)*
            }

            fn read(from: &mut $crate::wire::Reader<'_>) -> Result<Self, FormatError> {
                Ok(Self { $($field: $crate::wire::Field::read(from)?,)* })
            }
        }
    };
}
pub(crate) use fields;
