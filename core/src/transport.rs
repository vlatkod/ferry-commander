// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a kind of connection must provide.
//!
//! A connection works with [`ObjectId`] values, the way devices do. Turning
//! paths into IDs, and coping when they go out of date, is the job of
//! [`Session`](crate::Session), so every kind of connection behaves the same.

use std::pin::Pin;
use std::time::Duration;

use futures_util::Stream;

use crate::change::Modify;
use crate::{
    ConnectedBy, DateTime, DeviceId, Entry, Error, FoundDevice, MacProgress, Storage, StorageId,
};

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The number a device gives a file or folder.
///
/// It is valid only within one connection, and a device may change it even then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ObjectId(pub(crate) u64);

/// Where a device is right now. Only the transport knows what the number means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Address {
    #[cfg_attr(
        target_os = "android",
        expect(dead_code, reason = "phones don't look for others over USB")
    )]
    Cable(u64),
    #[cfg_attr(
        all(target_os = "android", not(test)),
        expect(dead_code, reason = "phones don't look for others over Wi-Fi")
    )]
    Wifi(u64),
}

impl Address {
    pub(crate) fn way(self) -> ConnectedBy {
        match self {
            Self::Cable(_) => ConnectedBy::Cable,
            Self::Wifi(_) => ConnectedBy::Wifi,
        }
    }

    /// The number of a USB port.
    pub(crate) fn port(self) -> Option<u64> {
        match self {
            Self::Cable(port) => Some(port),
            Self::Wifi(_) => None,
        }
    }
}

/// Finds devices of one kind and connects to them.
pub(crate) trait Transport: Send + Sync {
    /// What the addresses of all its devices are.
    fn way(&self) -> ConnectedBy;

    /// Lists the connected devices without connecting to them. Every ID is different,
    /// and a device keeps its ID for as long as it stays connected. A transport can also
    /// list devices that it knows but that aren't there, see [`Discovered::absent`].
    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>>;

    /// Reports devices as they are plugged in and unplugged, or returns `None` if
    /// the system can't do that. Something may be missed, so look from time to time.
    fn changes(&self) -> Option<Changes>;

    /// Opens a device. The caller makes sure it isn't open already.
    fn connect(&self, address: Address) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>>;
}

pub(crate) type Changes = Pin<Box<dyn Stream<Item = Change> + Send>>;

/// Something that happened to a connected device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    target_os = "android",
    expect(dead_code, reason = "only USB uses it so far")
)]
pub(crate) enum Change {
    Arrived,
    /// The device at this address was unplugged. The same or another one can be
    /// there by now.
    Left(Address),
}

/// A device that can be connected to.
#[derive(Debug, Clone)]
pub(crate) struct Discovered {
    pub(crate) device: FoundDevice,
    /// The ID of this very connection. That of `device` can be another one, if two connections
    /// belong to one phone.
    pub(crate) own: DeviceId,
    pub(crate) address: Address,
    /// Why it can't be connected to now, for a device that the transport knows although it
    /// isn't there. Nobody tries to connect to it then.
    pub(crate) absent: Option<Error>,
}

/// What a device answers when it is asked for a small picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Small {
    Picture(Vec<u8>),
    /// There is none.
    Nothing,
    /// It is still being made. Asking again a little later can find it.
    #[cfg_attr(
        target_os = "android",
        expect(dead_code, reason = "phones don't ask others for pictures")
    )]
    NotYet,
}

impl From<Option<Vec<u8>>> for Small {
    fn from(picture: Option<Vec<u8>>) -> Self {
        picture.map_or(Self::Nothing, Self::Picture)
    }
}

/// An open connection to one device.
///
/// A device handles one request at a time. The connection queues requests made
/// at the same time, so callers don't need a lock.
pub(crate) trait Connection: Modify + Send + Sync {
    /// Tells the device how far the copies are, if it can show that. Never waits.
    fn report(&self, _: Option<MacProgress>) {}

    /// Reads the storages. A device that shares none returns an empty list.
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>>;

    /// Starts reading a folder, or the top of the storage.
    ///
    /// Returns [`Error::Changed`] if the folder's ID is no longer valid.
    fn list(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>>;

    /// Asks the device about one object. Returns `None` if the object is now
    /// somewhere else than in this folder, or [`Error::Changed`] if its ID is no
    /// longer valid.
    fn child(
        &self,
        storage: StorageId,
        folder: Option<ObjectId>,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Option<Entry>, Error>>;

    /// Starts reading a file at byte `from`. Returns `None` if the device can only
    /// read this file from the start.
    ///
    /// `size` is the file's size as the device last reported it, and `from` is at
    /// most that. The caller compares it with [`Contents::size`].
    ///
    /// Returns [`Error::Changed`] if the file's ID is no longer valid.
    fn read(
        &self,
        storage: StorageId,
        file: ObjectId,
        size: u64,
        from: u64,
    ) -> BoxFuture<'_, Result<Option<Box<dyn Contents>>, Error>>;

    /// Asks the device for the small picture that it has of a file. The bytes can be anything,
    /// and of any size.
    ///
    /// Returns [`Error::Changed`] if the file's ID is no longer valid.
    fn thumbnail(&self, storage: StorageId, file: ObjectId) -> BoxFuture<'_, Result<Small, Error>>;

    /// Reads `len` bytes of a file from byte `from` on, or up to its end. Keeps nobody
    /// waiting for longer than that takes. Returns `None` if the device can only read
    /// whole files. A transport may refuse more than a few megabytes at once.
    ///
    /// Returns [`Error::Changed`] if the file's ID is no longer valid.
    fn read_part(
        &self,
        storage: StorageId,
        file: ObjectId,
        from: u64,
        len: u32,
    ) -> BoxFuture<'_, Result<Option<Part>, Error>>;

    /// A player was opened or closed. While there is one, files that are read let others in
    /// more often than every two seconds.
    fn set_playing(&self, _is_playing: bool) {}

    /// Whether the link is faster than USB 2.
    fn is_fast(&self) -> bool;

    /// Starts sending a file to a folder. `None` as a folder is the top of the
    /// storage. `modified` is a wish: many devices ignore it.
    ///
    /// The device has created the file once the first [`Upload::write`] succeeds,
    /// or for an empty file [`Upload::finish`]. From here until then, the caller
    /// must make sure that nothing else takes the name.
    fn send<'a>(
        &'a self,
        storage: StorageId,
        folder: Option<ObjectId>,
        name: &'a str,
        size: u64,
        modified: Option<DateTime>,
    ) -> BoxFuture<'a, Result<Box<dyn Upload>, SendError>>;

    /// For devices that can go on with a file that was cut off.
    fn continues(&self) -> Option<&dyn Continues> {
        None
    }

    /// Tells the device that the connection ends, then releases it.
    fn close(&self) -> BoxFuture<'_, ()>;

    /// Lets go of the device without telling it, so it can be opened again. Later
    /// requests return [`Error::Disconnected`].
    fn release(&self);
}

/// What it takes to go on with a file that was only sent in part.
pub(crate) trait Continues: Send + Sync {
    /// Asks for the checksum of a file from byte `from` up to `to` at most, which is after it.
    ///
    /// Returns [`Error::Changed`] if the file's ID is no longer valid, or if the file ends before
    /// that.
    fn digest(
        &self,
        storage: StorageId,
        file: ObjectId,
        from: u64,
        to: u64,
    ) -> BoxFuture<'_, Result<Digest, Error>>;

    /// Like [`Connection::send`], for a file that this Mac has begun. Everything after byte `from`
    /// is cut off. Fails if the file has another revision than this by now.
    fn go_on(
        &self,
        storage: StorageId,
        file: ObjectId,
        revision: u64,
        from: u64,
        size: u64,
        modified: Option<DateTime>,
    ) -> BoxFuture<'_, Result<Box<dyn Upload>, SendError>>;
}

/// The checksum of a part of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Digest {
    /// As in [`Proof::Revision`].
    pub(crate) revision: u64,
    /// The byte after the last one that is in it.
    pub(crate) to: u64,
    pub(crate) sha256: [u8; 32],
}

/// The contents of one folder, read bit by bit.
pub(crate) trait Items: Send {
    /// Returns the next item, or `None` at the end. An error ends the reading.
    ///
    /// If the future is dropped before it finishes, drop the reader too. It can
    /// hold an unfinished request, which blocks every other request.
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>>;
}

/// The contents of one file, read bit by bit.
pub(crate) trait Contents: Send {
    /// The file's size in bytes when the reading started.
    fn size(&self) -> u64;

    /// The file's modification date when the reading started.
    fn modified(&self) -> Option<DateTime>;

    /// How the device can recognise this file when it is asked to delete it. Only known for
    /// sure once everything was read.
    fn proof(&self) -> Proof {
        Proof::Looks
    }

    /// Returns the next bytes, in small pieces, or `None` at the end. An error ends
    /// the reading. The end can come too early, so count the bytes.
    ///
    /// If the future is dropped before it finishes, drop the reader too, for the
    /// same reason as in [`Items::next`].
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, Error>>>;

    /// Ends the reading and leaves the device ready for the next request. Does
    /// nothing if the reading is over.
    fn stop(&mut self) -> BoxFuture<'_, Result<(), Error>>;
}

/// How well a device can tell whether a file is still the one that was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proof {
    /// Only by its size and its date, which has no more than seconds.
    Looks,
    /// By a number that is different after any change.
    Revision(u64),
    /// Not at all: it was changed right before it was read, and another change could go
    /// unnoticed.
    JustChanged,
}

/// Some bytes of a file, and what the device said about the file right before.
pub(crate) struct Part {
    pub(crate) bytes: Vec<u8>,
    /// The size of the whole file.
    pub(crate) size: u64,
    pub(crate) modified: Option<DateTime>,
    /// How many of the bytes were timed and how long they took, without waiting for others.
    /// `None` if there were too few to tell.
    pub(crate) timed: Option<(u64, Duration)>,
}

/// A file on its way to the device.
///
/// The device may be unable to answer anyone else until this has ended, so don't
/// make another request before that from the same task. After an error it is over.
/// If it is dropped before that, the transport makes sure that the device answers
/// again, and removes what has arrived if it can.
pub(crate) trait Upload: Send {
    /// Whether the file is sent in one piece, so that the device can't answer anyone else
    /// from the first byte to the end.
    fn holds_device(&self) -> bool;

    /// Sends the next bytes. Never pass more than the promised size in total.
    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), SendError>>;

    /// Ends the file after its last byte, and returns its ID.
    fn finish(self: Box<Self>) -> BoxFuture<'static, Result<ObjectId, SendError>>;

    /// Stops early and leaves the device ready for the next request. Returns what is
    /// left on the device, if anything is known to be.
    fn cancel(self: Box<Self>) -> BoxFuture<'static, Option<ObjectId>>;

    /// Stops early and leaves what has arrived, so that it can go on later. Only for
    /// connections that [continue](Connection::continues).
    fn pause(self: Box<Self>) -> BoxFuture<'static, ()>
    where
        Self: 'static,
    {
        Box::pin(async {
            self.cancel().await;
        })
    }
}

/// Why a file wasn't sent.
#[derive(Debug)]
pub(crate) struct SendError {
    pub(crate) reason: SendFailure,
    /// The incomplete file on the device, if it is known.
    pub(crate) left: Option<ObjectId>,
}

impl From<Error> for SendError {
    fn from(error: Error) -> Self {
        Self {
            reason: SendFailure::Device(error),
            left: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SendFailure {
    /// The storage is full.
    Full,
    Device(Error),
}

/// One item in a folder.
#[derive(Debug, Clone)]
pub(crate) enum Item {
    /// A file or folder.
    Known(ObjectId, Entry),
    /// Something the device listed but couldn't describe.
    Unreadable,
    /// The folder has more that the person doesn't share. At most once.
    #[cfg_attr(
        target_os = "android",
        expect(dead_code, reason = "only a phone over Wi-Fi says so")
    )]
    NotShared,
}
