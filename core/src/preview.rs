// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a copy would do, without doing it.
//!
//! [`Session::preview_pull`](crate::Session::preview_pull) and
//! [`Session::preview_push`](crate::Session::preview_push) decide with the same functions
//! as the copies themselves.

use std::path::PathBuf;

use crate::follow::Space;
use crate::{DevicePath, IncompleteFolder, IncompleteMacFolder, LeftOut, PullError, PushError};

/// What a copy to the Mac would do right now.
#[derive(Debug)]
#[non_exhaustive]
pub struct PullPreview {
    /// Every file that was found.
    pub files: Vec<PreviewedPull>,
    /// Like [`PullReport::incomplete_folders`](crate::PullReport::incomplete_folders).
    pub incomplete_folders: Vec<IncompleteFolder>,
    /// Like [`PullReport::not_shared`](crate::PullReport::not_shared).
    pub not_shared: Vec<DevicePath>,
    /// The space on the Mac.
    pub space: SpaceNeeded,
}

/// One file of a [`PullPreview`].
#[derive(Debug)]
#[non_exhaustive]
pub struct PreviewedPull {
    /// The folder on the device that the file is in.
    pub folder: DevicePath,
    /// The file's name on the device. This is untrusted text, see
    /// [`Entry::name`](crate::Entry::name).
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// What would become of it.
    pub plan: Planned<PullError>,
}

/// What a copy to a device would do right now.
#[derive(Debug)]
#[non_exhaustive]
pub struct PushPreview {
    /// Everything that was found and isn't a folder.
    pub files: Vec<PreviewedPush>,
    /// Like [`PushReport::incomplete_folders`](crate::PushReport::incomplete_folders).
    pub incomplete_folders: Vec<IncompleteMacFolder>,
    /// The space on the storage of the device.
    pub space: SpaceNeeded,
}

/// One item of a [`PushPreview`].
#[derive(Debug)]
#[non_exhaustive]
pub struct PreviewedPush {
    /// Where the original is, seen from [`PushRequest::from`](crate::PushRequest::from).
    pub original: PathBuf,
    /// Its size in bytes. `None` if nobody looked, because it wouldn't be copied.
    pub size: Option<u64>,
    /// What would become of it.
    pub plan: Planned<PushError>,
}

/// What would become of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Planned<Error> {
    /// It would be copied. Its name is free.
    Copy,
    /// It would be copied and get a number, because its name is taken.
    KeepBoth,
    /// It would be copied and take the place of the file that is there.
    Replace,
    /// It wouldn't be copied, because its name is taken.
    Skip,
    /// It is never copied, because of what it is.
    LeftOut(LeftOut),
    /// It couldn't be copied.
    Fail(Error),
}

/// The space that one or several copies need, and what is free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceNeeded {
    pub(crate) space: Space,
    pub(crate) available: u64,
}

impl SpaceNeeded {
    /// The most bytes that are needed at any time. A file that is replaced makes room
    /// only for the files after it.
    #[must_use]
    pub fn needed(&self) -> u64 {
        self.space.needed()
    }

    /// Bytes that are free.
    #[must_use]
    pub fn available(&self) -> u64 {
        self.available
    }

    /// Whether there is enough.
    #[must_use]
    pub fn is_enough(&self) -> bool {
        self.needed() <= self.available
    }

    /// What this and another copy to the same place need, one after the other.
    #[must_use]
    pub fn followed_by(mut self, next: Self) -> Self {
        self.space.follow_with(next.space);
        self.available = self.available.min(next.available);
        self
    }
}
