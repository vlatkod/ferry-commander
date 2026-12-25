// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Previews for Swift.
//!
//! They have a thread of their own in the core and stay out of everybody's way, so they never
//! wait in the [`Turns`](crate::requests) of a device.

use std::sync::Arc;

use futures_util::lock;
use futures_util::stream::Abortable;
use tether_core::Previews;

use crate::error::{Detail, DeviceError, detail};
use crate::requests::{DropElsewhere, Requests};
use crate::session::{CoreCancellation, CoreSession};
use crate::types::{DeviceDate, DevicePath, StorageId};

/// Loads previews of files on phones, and keeps them in a cache.
#[derive(uniffi::Object)]
pub struct CorePreviews {
    previews: Arc<Previews>,
    requests: Arc<Requests>,
}

impl CorePreviews {
    pub(crate) fn new(previews: Arc<Previews>, requests: Arc<Requests>) -> Self {
        Self { previews, requests }
    }
}

#[uniffi::export]
impl CorePreviews {
    /// Asks for a preview. This only leaves a note, so it can be called on the main thread.
    ///
    /// Cancel the result, or let go of it, as soon as nobody looks at it any more, for example
    /// when the selection changes. The phone is only asked for what is still wanted after a
    /// moment.
    #[must_use]
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn request(
        &self,
        session: Arc<CoreSession>,
        file: PreviewSource,
        wanted: PreviewWanted,
    ) -> CorePreviewRequest {
        let request = self
            .previews
            .request(session.session(), file.into(), wanted.into());
        CorePreviewRequest {
            request: DropElsewhere::new(request),
            last: lock::Mutex::new(0),
        }
    }

    /// Reads parts of a file for a player. A copy that is running lets others in more often
    /// for as long as the result is open, so close it together with the player.
    #[must_use]
    #[expect(clippy::needless_pass_by_value, reason = "Swift passes a copy anyway")]
    pub fn stream(&self, session: Arc<CoreSession>, file: PreviewSource) -> CoreMediaStream {
        let stream = self.previews.stream(session.session(), file.into());
        CoreMediaStream(DropElsewhere::new(stream))
    }

    /// Deletes everything in the cache, also files that are being shown.
    ///
    /// # Errors
    ///
    /// Returns `Disk` if something is left, or `Device` with `Disconnected` while the app
    /// quits.
    pub async fn clear(&self) -> Result<(), PreviewError> {
        let previews = Arc::clone(&self.previews);
        let cleared = self.requests.run(async move { previews.clear() }).await;
        let cleared = cleared.map_err(|lost| PreviewError::Device {
            reason: lost.into(),
        });
        Ok(cleared??)
    }
}

/// Somebody waits for a preview, until this is cancelled or released.
#[derive(uniffi::Object)]
pub struct CorePreviewRequest {
    request: DropElsewhere<tether_core::PreviewRequest>,
    /// The revision that was returned last. Locked while someone waits.
    last: lock::Mutex<u64>,
}

#[uniffi::export]
impl CorePreviewRequest {
    /// Waits for the next change. The first one is returned at once, and says `Loading` if
    /// there is nothing yet. Returns `None` after the last one, or after `cancel`.
    ///
    /// This only waits, so it needs no thread and can be cancelled at any time.
    pub async fn next(&self) -> Option<PreviewSnapshot> {
        let mut last = self.last.lock().await;
        let snapshot = self.request.next(*last).await?;
        *last = snapshot.revision;
        Some(snapshot.into())
    }

    /// Nobody waits for it any more. If the phone hasn't been asked yet, it never will.
    pub fn cancel(&self) {
        self.request.cancel();
    }
}

/// The file to show, as the listing described it. If it is another one by now, the preview
/// fails with `Changed`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PreviewSource {
    /// Where the file is.
    pub storage: Arc<StorageId>,
    /// Its path.
    pub path: Arc<DevicePath>,
    /// Its size in bytes.
    pub size: u64,
    /// Its date.
    pub modified: Option<DeviceDate>,
}

impl From<PreviewSource> for tether_core::PreviewSource {
    fn from(file: PreviewSource) -> Self {
        Self {
            storage: file.storage.0,
            path: file.path.0.clone(),
            size: file.size,
            modified: file.modified.map(Into::into),
        }
    }
}

/// A file on a phone that a player reads in any order. What was read is kept until it is
/// closed.
#[derive(uniffi::Object)]
pub struct CoreMediaStream(DropElsewhere<tether_core::MediaStream>);

#[uniffi::export]
impl CoreMediaStream {
    /// Returns bytes from `from` on: at least one, at most `most` and 1 MiB, and nothing only
    /// at the end of the file. Ask again for the rest.
    ///
    /// This waits without a thread, and reads at most 1 MiB from the disk of the Mac. If it is
    /// cancelled before the phone was asked, it never will be.
    ///
    /// # Errors
    ///
    /// Returns `WholeFilesOnly` if the phone can't do this, `Closed` after `close` or `cancel`, and
    /// `Failed` for all problems that can go away.
    pub async fn read(
        &self,
        from: u64,
        most: u32,
        cancellation: Arc<CoreCancellation>,
    ) -> Result<Vec<u8>, StreamError> {
        let read = Abortable::new(self.0.read(from, most), cancellation.0.registration());
        Ok(read.await.map_err(|_| StreamError::Closed)??)
    }

    /// Whether nothing can be read until a file has been sent to the phone, which can take
    /// minutes.
    #[must_use]
    pub fn waits_for_copy(&self) -> bool {
        self.0.waits_for_copy()
    }

    /// Stops reading from the phone.
    pub fn close(&self) {
        self.0.close();
    }
}

/// Why a part of a file can't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq)]
#[error("{self:?}")]
pub enum StreamError {
    /// The phone can only read whole files. The file has to be copied.
    WholeFilesOnly,
    /// The stream was closed, or the app quits.
    Closed,
    /// Something went wrong. Reading again can help.
    Failed {
        /// What it was.
        reason: PreviewError,
    },
}

impl From<tether_core::StreamError> for StreamError {
    fn from(error: tether_core::StreamError) -> Self {
        match error {
            tether_core::StreamError::WholeFilesOnly => Self::WholeFilesOnly,
            tether_core::StreamError::Closed => Self::Closed,
            tether_core::StreamError::Failed(reason) => Self::Failed {
                reason: reason.into(),
            },
        }
    }
}

/// How good a preview has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PreviewWanted {
    /// Something small, for a list. The whole file is never loaded.
    Thumbnail,
    /// The whole file if it is small enough, and something small until then. Only for files
    /// that macOS can show.
    Best,
    /// The whole file, whatever its size, because the user has asked for it.
    File,
}

/// What there is at one moment.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PreviewSnapshot {
    /// The best preview so far, also if a better one failed.
    pub preview: Option<PreviewContent>,
    /// Whether there will be more.
    pub state: PreviewState,
}

/// Something that can be shown. All of it comes from the phone and is untrusted.
///
/// It isn't called `Preview` because `SwiftUI` has one.
#[derive(Clone, uniffi::Enum)]
pub enum PreviewContent {
    /// A small picture that the phone has made.
    Thumbnail {
        /// At most 2 MiB. It begins like a picture, but the rest is not checked.
        bytes: Vec<u8>,
    },
    /// The start of a photo, which may have a small picture in it.
    Start {
        /// At most 256 KiB.
        bytes: Vec<u8>,
        /// These are all bytes of the file.
        is_whole: bool,
    },
    /// The whole file.
    File {
        /// Keep it for as long as the file is shown.
        file: Arc<PreviewFile>,
    },
}

impl std::fmt::Debug for PreviewContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Thumbnail { .. } => "Thumbnail",
            Self::Start { .. } => "Start",
            Self::File { .. } => "File",
        })
    }
}

/// A copy of a file in the cache. Once this is released, the copy can be removed at any time.
#[derive(uniffi::Object)]
pub struct PreviewFile(Arc<tether_core::PreviewFile>);

#[uniffi::export]
impl PreviewFile {
    /// Where it is. Its name isn't the original's, but the extension is the same. Don't change
    /// or log it. `None` if Swift can't use the path.
    #[must_use]
    pub fn path(&self) -> Option<String> {
        self.0.path().to_str().map(str::to_owned)
    }
}

/// How far a preview is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
#[uniffi::export(Eq)]
pub enum PreviewState {
    /// It is on its way, or a better one is.
    Loading {
        /// Nothing arrives until a file has been sent to the phone, which can take minutes.
        waits_for_copy: bool,
    },
    /// There won't be a better one.
    Ready,
    /// There is nothing as good as wanted.
    Unavailable {
        /// Why not.
        reason: PreviewLack,
    },
    /// Something went wrong.
    Failed {
        /// What it was.
        reason: PreviewError,
    },
}

/// Why there is no preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PreviewLack {
    /// The phone has no thumbnail, and nothing else would help, or the file is empty.
    Nothing,
    /// The file is larger than `limit` bytes. After `Best`, the user can still ask for the
    /// `File`. Otherwise it doesn't fit into the cache.
    TooLarge {
        /// The largest size.
        limit: u64,
    },
    /// The phone can only read whole files. The file has to be copied.
    WholeFilesOnly,
}

/// Why a preview failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq)]
#[error("{self:?}")]
pub enum PreviewError {
    /// The phone had a problem. After `Changed`, the file isn't the one from the listing any
    /// more.
    Device {
        /// What it was.
        reason: DeviceError,
    },
    /// The Mac has too little free space.
    NoSpace,
    /// Any other problem on the Mac.
    Disk {
        /// What the system said.
        detail: Arc<Detail>,
    },
    /// A mistake in Tether itself.
    Internal,
}

impl From<PreviewWanted> for tether_core::Wanted {
    fn from(wanted: PreviewWanted) -> Self {
        match wanted {
            PreviewWanted::Thumbnail => Self::Thumbnail,
            PreviewWanted::Best => Self::Best,
            PreviewWanted::File => Self::File,
        }
    }
}

impl From<tether_core::PreviewSnapshot> for PreviewSnapshot {
    fn from(snapshot: tether_core::PreviewSnapshot) -> Self {
        use tether_core::{Preview as Shown, PreviewLack as Lack, PreviewState as State};

        Self {
            preview: snapshot.preview.map(|preview| match preview {
                Shown::Thumbnail(bytes) => PreviewContent::Thumbnail {
                    bytes: bytes.to_vec(),
                },
                Shown::Start { bytes, is_whole } => PreviewContent::Start {
                    bytes: bytes.to_vec(),
                    is_whole,
                },
                Shown::File(file) => PreviewContent::File {
                    file: Arc::new(PreviewFile(file)),
                },
            }),
            state: match snapshot.state {
                State::Loading { waits_for_copy } => PreviewState::Loading { waits_for_copy },
                State::Ready => PreviewState::Ready,
                State::Unavailable(lack) => PreviewState::Unavailable {
                    reason: match lack {
                        Lack::Nothing => PreviewLack::Nothing,
                        Lack::TooLarge { limit } => PreviewLack::TooLarge { limit },
                        Lack::WholeFilesOnly => PreviewLack::WholeFilesOnly,
                    },
                },
                State::Failed(error) => PreviewState::Failed {
                    reason: error.into(),
                },
            },
        }
    }
}

impl From<tether_core::PreviewError> for PreviewError {
    fn from(error: tether_core::PreviewError) -> Self {
        use tether_core::PreviewError as Problem;

        match error {
            Problem::Device(reason) => Self::Device {
                reason: reason.into(),
            },
            Problem::NoSpace => Self::NoSpace,
            Problem::Disk { detail: text } => Self::Disk {
                detail: detail(text),
            },
            Problem::Internal => Self::Internal,
        }
    }
}
