// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The engine shared by Freight Commander for Mac and the `freight` terminal app.
//!
//! This crate knows nothing about user interfaces. It returns typed states and
//! errors; each app supplies its own wording and translations. The `Display`
//! text of [`Error`] is for logs only. Enums that are passed on to Swift
//! are not `#[non_exhaustive]`, so that a new case can't be overlooked there.
//!
//! Start with a [`DeviceManager`]. It finds devices and opens one [`Session`]
//! for each, which stays open between operations. Everything that reads or
//! changes files goes through that session. An app that stays open follows the
//! devices with a [`DeviceWatch`].
//!
//! Copying and moving goes through the [`Queue`]. It works through the transfers of each
//! device by itself, and survives quitting and crashes.
//!
//! New photos are found with an [`ImportHistory`], which remembers what was imported.
//!
//! `mtp-rs` types stay inside this crate, in the `usb` module, so the library
//! can be upgraded or replaced without changing the apps. The rest of the crate
//! talks to devices through the traits in the `transport` module.

#[cfg(all(feature = "stand-ins", not(debug_assertions)))]
compile_error!(
    "a build with stand-ins is only for tests: it can't use real phones. Run tests without --release"
);

mod change;
mod device;
mod entry;
mod error;
#[cfg(test)]
mod fake;
mod follow;
mod guard;
mod import;
mod local;
mod mac_folder;
mod manager;
mod moving;
mod name;
mod path;
mod phone_files;
mod preview;
mod previews;
mod pull;
mod push;
mod queue;
mod session;
#[cfg(all(feature = "stand-ins", not(target_os = "android")))]
mod stand_in;
mod steps;
#[cfg(not(target_os = "android"))]
mod stopwatch;
mod traffic;
mod transport;
mod usage;
#[cfg(not(target_os = "android"))]
mod usb;
mod watch;
mod wifi;

pub use change::{Abilities, ChangeError};
pub use device::{
    ConnectedBy, Device, DeviceId, DeviceStatus, FoundDevice, Shares, Storage, StorageId,
};
pub use entry::{DateTime, Entry, EntryKind};
pub use error::Error;
pub use import::{
    HistoryError, ImportError, ImportHistory, ImportItem, ImportKind, ImportPlan, ImportReport,
    ImportResult, ImportTarget, ImportedFile, KnownPhone, SamePhone,
};
pub use local::LocalStorage;
pub use mac_folder::MacFolder;
pub use manager::DeviceManager;
pub use moving::KeptReason;
pub use name::{NameError, check_name, device_name_key, mac_name_key};
pub use path::DevicePath;
pub use phone_files::{MoveReport, PhoneCopyError, PhoneFiles};
pub use preview::{Planned, PreviewedPull, PreviewedPush, PullPreview, PushPreview, SpaceNeeded};
pub use previews::{
    MediaStream, Preview, PreviewError, PreviewFile, PreviewLack, PreviewRequest, PreviewSnapshot,
    PreviewSource, PreviewState, Previews, StreamError, Wanted,
};
pub use pull::{
    FileResult, IncompleteFolder, OnConflict, Progress, PullError, PullReport, PullRequest,
    PulledFile, Stop, VerifiedCopy,
};
pub use push::{
    IncompleteMacFolder, LeftOut, Leftover, LeftoverKind, PushBatch, PushError, PushReport,
    PushRequest, PushResult, PushedFile, VerifiedUpload,
};
pub use queue::{
    AddError, CopiedFile, FailedFile, FolderAccess, KeptOriginal, NewImport, NewOperation,
    OperationId, OriginalDate, QuestionId, Queue, QueueApp, QueueError, QueueLeftover,
    QueueOptions, QueueSnapshot, Route, Transfer, TransferError, TransferId, TransferOutcome,
    TransferState,
};
pub use session::{Listing, Session};
pub use usage::{
    Amount, FileType, StorageUsage, UsageFile, UsageFiles, UsageFilter, UsagePlace, UsageSnapshot,
    UsageState,
};
#[cfg(all(feature = "stand-ins", not(target_os = "android")))]
pub use usb::virtual_bus::{
    list_devices as list_virtual_devices, open_device as open_virtual_device,
    register_virtual_device, unregister_virtual_device,
};
pub use watch::{DeviceSnapshot, DeviceWatch, WatchedDevice};
#[cfg(target_os = "macos")]
pub use wifi::DnsSd;
pub use wifi::{Access, Direction, Farewell, MacProgress, PhoneApp, PhoneServer, ServeEnd};
#[cfg(not(target_os = "android"))]
pub use wifi::{Announcement, Listener, Reception, SERVICE};
#[cfg(not(target_os = "android"))]
pub use wifi::{
    DeskApp, PairingFailure, PairingNews, PairingOffer, PhoneDesk, PhoneRecord, WifiProblem,
};
pub use wifi::{Ending, MacSearch, MacState, SearchApp, Trouble, is_near};
#[cfg(not(target_os = "android"))]
pub use wifi::{PairedPhone, WifiPhones};
