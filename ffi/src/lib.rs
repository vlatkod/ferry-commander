// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The interface between the core and the Mac app, turned into Swift by UniFFI.
//!
//! This crate only translates. Everything it does is done by [`ferry_core`], which
//! knows nothing about Swift or UniFFI. The app doesn't use the objects called
//! `Core…` directly but through the types in `macos/Ferry/Core/`.
//!
//! To add an operation, follow [`CoreSession::storages`] if it only reads, or
//! [`CoreSession::rename`] if it changes something:
//!
//! - It runs through [`Requests`](requests::Requests), so it is finished whatever
//!   happens in Swift. UniFFI alone would run it only while Swift asks for it.
//! - It waits for its turn on the device. Only something that takes minutes and lets
//!   others in by itself, such as a copy, must not: that belongs into the [`CoreQueue`].
//! - Each enum of the core is translated without a `_` arm, so a new case can't be
//!   forgotten.
//! - Text that must not end up in a log is wrapped in [`Detail`], and so is
//!   everything that identifies a device in an object of its own. Swift can print
//!   every field of a record, but not what is inside an object.

#[cfg(panic = "abort")]
compile_error!("a panic must not end the app, so this crate needs panic = \"unwind\"");

#[cfg(all(feature = "virtual-phone", not(debug_assertions)))]
compile_error!("the virtual phone is for tests only and must not be in a release build");

mod convert;
mod devices;
mod error;
mod import;
mod key;
mod preview;
mod queue;
mod requests;
mod session;
#[cfg(test)]
mod tests;
mod transfer;
mod types;
mod usage;
#[cfg(any(test, feature = "virtual-phone"))]
mod virtual_phone;
mod wifi;

pub use devices::{CoreDevices, CoreUpdates};
pub use error::{ChangeError, Detail, DeviceError, NameError, check_name};
pub use import::{
    CoreImportPlan, CoreImportStop, ImportFindError, ImportSpace, ImportSummary, KnownPhone,
    SamePhone, SamePhoneAnswer,
};
pub use key::{CoreKey, KeyProblem, MacKey};
pub use preview::{
    CoreMediaStream, CorePreviewRequest, CorePreviews, PreviewContent, PreviewError, PreviewFile,
    PreviewLack, PreviewSnapshot, PreviewSource, PreviewState, PreviewWanted, StreamError,
};
pub use queue::{CoreQueue, CoreQueueUpdates, MacFolders, TransferQuestion};
pub use session::{CoreCancellation, CoreListing, CoreSession, CoreStop};
pub use transfer::{
    Answer, FailedItem, KeptOriginal, KeptReason, LeftoverFile, LeftoverKind, NewTransfer,
    NewTransfers, QueueAddError, QueueChange, QueueOpenError, Transfer, TransferDetails,
    TransferError, TransferState,
};
pub use types::{
    Abilities, Device, DeviceDate, DeviceId, DevicePath, DeviceSnapshot, DeviceStatus,
    DeviceStorage, EntryKind, FolderEntry, FolderPage, StorageId,
};
pub use usage::{
    CoreUsage, FileType, UsageAmount, UsageFile, UsageFiles, UsageFilter, UsagePlace,
    UsageSnapshot, UsageState,
};
#[cfg(any(test, feature = "virtual-phone"))]
pub use virtual_phone::VirtualPhone;
pub use wifi::{
    CoreWifi, PairedPhone, PairingCode, PairingFailure, PairingNews, PairingOffer,
    WifiAnnouncement, WifiApp, WifiProblem, paired_id,
};

uniffi::setup_scaffolding!();
