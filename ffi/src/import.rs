// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Smart Import: finds what is new on a phone, and adds it to the queue.
//!
//! What is new, and what may be remembered or deleted, is decided in the core. The plan
//! stays on this side, so Swift can only import exactly what was counted.

use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::UNIX_EPOCH;

use ferry_core::{
    DeviceStatus, HistoryError, ImportError, ImportPlan, ImportTarget, MacFolder, NewImport,
    PullError, Stop,
};
use futures_channel::oneshot;

use crate::error::{Detail, DeviceError, detail};
use crate::queue::{CoreQueue, lock};
use crate::requests::Lost;
use crate::transfer::QueueAddError;
use crate::types::{DeviceDate, DeviceId};

/// Ends a search for new photos. Use a new one for each.
#[derive(Default, uniffi::Object)]
pub struct CoreImportStop(Stop);

#[uniffi::export]
impl CoreImportStop {
    /// For one search.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The search ends with `Stopped`, at the latest when the phone has answered what it
    /// was asked last. Also before it began.
    pub fn stop(&self) {
        self.0.stop();
    }
}

/// The searches that are running, so that the queue can end them.
#[derive(Default)]
pub(crate) struct Searches(Mutex<Vec<Weak<CoreImportStop>>>);

impl Searches {
    fn add(&self, stop: &Arc<CoreImportStop>) {
        let mut searches = lock(&self.0);
        searches.retain(|search| search.strong_count() > 0);
        searches.push(Arc::downgrade(stop));
    }

    pub(crate) fn stop_all(&self) {
        for search in lock(&self.0).iter().filter_map(Weak::upgrade) {
            search.stop();
        }
    }
}

/// Photos and videos of one phone that weren't imported yet, as they were counted.
#[derive(uniffi::Object)]
pub struct CoreImportPlan(Arc<ImportPlan>);

/// A phone from which photos were imported over the cable.
#[derive(Debug, Clone, uniffi::Record)]
pub struct KnownPhone {
    /// Its ID over the cable.
    pub id: Arc<DeviceId>,
    /// Its model name. This is untrusted text.
    pub name: Option<String>,
    /// When the last photo was imported, in seconds since 1970. `None` if that was with version
    /// 1.0, which didn't note it.
    pub last_import: Option<i64>,
    /// The date of the newest photo of it, for when `last_import` isn't known.
    pub newest_photo: Option<DeviceDate>,
}

impl From<&ferry_core::KnownPhone> for KnownPhone {
    fn from(phone: &ferry_core::KnownPhone) -> Self {
        let since = |time: std::time::SystemTime| time.duration_since(UNIX_EPOCH).ok();
        let seconds = phone.last_import.and_then(since);
        Self {
            id: Arc::new(DeviceId(phone.id.clone())),
            name: phone.model.clone(),
            last_import: seconds.and_then(|seconds| seconds.as_secs().try_into().ok()),
            newest_photo: phone.newest_photo.map(Into::into),
        }
    }
}

/// What the owner of a phone says about its two connections.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum SamePhone {
    /// Over the cable, it is this one.
    Same {
        /// The ID over the cable.
        phone: Arc<DeviceId>,
        /// The model name over the cable.
        name: Option<String>,
    },
    /// It is none of the known ones. Nobody asks again.
    Different,
    /// Not answered, so the next import over Wi-Fi asks.
    Open,
}

impl From<SamePhone> for ferry_core::SamePhone {
    fn from(answer: SamePhone) -> Self {
        match answer {
            SamePhone::Same { phone, name } => Self::Yes {
                cable: phone.0.clone(),
                model: name,
            },
            SamePhone::Different => Self::No,
            SamePhone::Open => Self::Unknown,
        }
    }
}

impl From<ferry_core::SamePhone> for SamePhone {
    fn from(answer: ferry_core::SamePhone) -> Self {
        match answer {
            ferry_core::SamePhone::Yes { cable, model } => Self::Same {
                phone: Arc::new(DeviceId(cable)),
                name: model,
            },
            ferry_core::SamePhone::No => Self::Different,
            ferry_core::SamePhone::Unknown => Self::Open,
        }
    }
}

/// What was said about one paired phone.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SamePhoneAnswer {
    /// The ID from pairing.
    pub paired: Arc<DeviceId>,
    /// What was said.
    pub answer: SamePhone,
}

/// What an import would copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ImportSummary {
    /// All files, including related ones such as `IMG_1.xmp`.
    pub files: u64,
    /// The photos among them.
    pub photos: u64,
    /// The videos among them.
    pub videos: u64,
    /// The size of all files.
    pub bytes: u64,
    /// Folders that couldn't be read completely. If there are any, don't say that
    /// everything is or was imported.
    pub incomplete_folders: u64,
    /// New files that were left out because they are waiting in the queue.
    pub waiting: u64,
    /// Files that were found and are imported already.
    pub imported: u64,
    /// Files that were left out, because nothing shows that they are photos or videos.
    pub other_files: u64,
    /// Parts of the history couldn't be read, so photos may be imported again.
    pub is_history_damaged: bool,
}

#[uniffi::export]
impl CoreImportPlan {
    /// The numbers to show before starting.
    #[must_use]
    pub fn summary(&self) -> ImportSummary {
        let plan = &self.0;
        ImportSummary {
            files: plan.items().len() as u64,
            photos: plan.photos() as u64,
            videos: plan.videos() as u64,
            bytes: plan.bytes(),
            incomplete_folders: plan.incomplete_folders().len() as u64,
            waiting: plan.waiting() as u64,
            imported: plan.imported() as u64,
            other_files: plan.other_files() as u64,
            is_history_damaged: plan.is_history_damaged(),
        }
    }

    /// The phones with a cable that this one could be. If there are any, ask whether it is one of
    /// them, and pass the answer to `set_same_phone`. Until then, photos that were imported over
    /// the cable can be in this plan.
    #[must_use]
    pub fn could_be(&self) -> Vec<KnownPhone> {
        self.0.could_be().iter().map(Into::into).collect()
    }
}

/// The space that an import needs in a folder, without what is waiting in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ImportSpace {
    /// Bytes to write.
    pub needed: u64,
    /// Bytes that are free.
    pub available: u64,
}

/// Why new photos couldn't be counted, or the space for them not be found out.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq, Hash)]
#[error("{self:?}")]
pub enum ImportFindError {
    /// The search was stopped, or the app quits.
    Stopped,
    /// The phone can't be used.
    Device {
        /// Why.
        reason: DeviceError,
    },
    /// Another app holds the history for much too long.
    HistoryInUse,
    /// A newer version of Freight Commander has saved the history.
    HistoryNewer,
    /// The history can't be read or written.
    HistoryDisk {
        /// What the system said.
        detail: Arc<Detail>,
    },
    /// The folder on the Mac can't be used.
    Folder {
        /// What the system said.
        detail: Arc<Detail>,
    },
    /// A mistake in Freight Commander itself, or the system is out of threads.
    Internal,
}

impl From<ImportError> for ImportFindError {
    fn from(error: ImportError) -> Self {
        match error {
            ImportError::Copy(error) => error.into(),
            ImportError::History(error) => error.into(),
        }
    }
}

impl From<HistoryError> for ImportFindError {
    fn from(error: HistoryError) -> Self {
        match error {
            HistoryError::InUse => Self::HistoryInUse,
            HistoryError::Newer => Self::HistoryNewer,
            HistoryError::Disk { detail: text } => Self::HistoryDisk {
                detail: detail(text),
            },
        }
    }
}

impl From<PullError> for ImportFindError {
    fn from(error: PullError) -> Self {
        match error {
            PullError::Stopped => Self::Stopped,
            PullError::Device(error) => Self::Device {
                reason: error.into(),
            },
            error => Self::Folder {
                detail: detail(error.to_string()),
            },
        }
    }
}

impl From<ferry_core::Error> for ImportFindError {
    fn from(error: ferry_core::Error) -> Self {
        Self::Device {
            reason: error.into(),
        }
    }
}

impl From<Lost> for ImportFindError {
    fn from(lost: Lost) -> Self {
        match lost {
            Lost::Quitting | Lost::Cancelled => Self::Stopped,
            Lost::NoThread | Lost::Panicked => Self::Internal,
        }
    }
}

#[uniffi::export]
impl CoreQueue {
    /// Finds the photos and videos in the camera folder of a phone that weren't imported
    /// yet, without those that are waiting in this queue. Only reads, and lets other
    /// requests to the phone in meanwhile. This can take minutes.
    ///
    /// UniFFI doesn't tell Rust about a cancelled task, so call `stop` then.
    ///
    /// # Errors
    ///
    /// Returns why there is no result. Never a part of one.
    pub async fn find_new_photos(
        &self,
        device: Arc<DeviceId>,
        stop: Arc<CoreImportStop>,
    ) -> Result<CoreImportPlan, ImportFindError> {
        let inner = Arc::clone(self.inner());
        // Before it can begin, so that quitting can't miss it.
        inner.searches.add(&stop);
        // The current state is there at once.
        let devices = inner.watch.next(0).await;
        let devices = devices
            .as_ref()
            .map_or(&[][..], |snapshot| &snapshot.devices);
        let found = devices.iter().find(|d| d.device.id == device.0);
        let Some(found) = found else {
            return Err(ferry_core::Error::Disconnected.into());
        };
        // Opening a phone that was ejected would take it back.
        if !matches!(found.device.status, DeviceStatus::Ready { .. }) {
            return Err(ferry_core::Error::NotReady.into());
        }
        let name = found.device.name.clone();
        let requests = Arc::clone(&inner.requests);
        let plan = requests
            .run(async move {
                let session = inner.manager.open(&device.0).await?;
                let queue = &inner.queue;
                let plan = queue
                    .find_new_photos(&session, name.as_deref(), &stop.0)
                    .await?;
                Ok::<_, ImportFindError>(plan)
            })
            .await??;
        Ok(CoreImportPlan(Arc::new(plan)))
    }

    /// Remembers whether a paired phone is one that was connected with a cable. If it is, there is
    /// only one device from now on, with the ID of the cable, and both know what the other has
    /// imported. The list of devices and the transfers follow by themselves.
    ///
    /// # Errors
    ///
    /// Returns an error of the history. Nothing changes then.
    pub async fn set_same_phone(
        &self,
        paired: Arc<DeviceId>,
        answer: SamePhone,
    ) -> Result<(), ImportFindError> {
        let inner = Arc::clone(self.inner());
        let requests = Arc::clone(&inner.requests);
        requests
            .run(async move { inner.queue.set_same_phone(&paired.0, &answer.into()) })
            .await??;
        Ok(())
    }

    /// What was said about paired phones. Those that aren't in it are open.
    ///
    /// # Errors
    ///
    /// Returns an error of the history.
    pub async fn same_phones(&self) -> Result<Vec<SamePhoneAnswer>, ImportFindError> {
        let inner = Arc::clone(self.inner());
        let requests = Arc::clone(&inner.requests);
        let answers = requests
            .run(async move { inner.queue.history().same_phones() })
            .await??;
        let answers = answers.into_iter().map(|(paired, answer)| SamePhoneAnswer {
            paired: Arc::new(DeviceId(paired)),
            answer: answer.into(),
        });
        Ok(answers.collect())
    }

    /// The phones with a cable that a paired phone with this name could be, the one with the last
    /// import first.
    ///
    /// # Errors
    ///
    /// Returns an error of the history.
    pub async fn known_phones(&self, name: String) -> Result<Vec<KnownPhone>, ImportFindError> {
        let inner = Arc::clone(self.inner());
        let requests = Arc::clone(&inner.requests);
        let phones = requests
            .run(async move { inner.queue.history().known_phones(Some(&name)) })
            .await??;
        Ok(phones.iter().map(Into::into).collect())
    }

    /// How much space the plan needs in a folder on the Mac, which the app must have
    /// access to while this runs.
    ///
    /// # Errors
    ///
    /// Returns `Folder` if the folder can't be read.
    pub async fn import_space(
        &self,
        plan: Arc<CoreImportPlan>,
        into: String,
        by_day: bool,
    ) -> Result<ImportSpace, ImportFindError> {
        let requests = Arc::clone(&self.inner().requests);
        let space = requests
            .run(async move {
                let into = MacFolder::open(Path::new(&into))?;
                plan.0.space(ImportTarget {
                    into: &into,
                    by_day,
                })
            })
            .await??;
        Ok(ImportSpace {
            needed: space.needed(),
            available: space.available(),
        })
    }

    /// Adds a transfer for each file of the plan. They are saved when this returns.
    ///
    /// `delete_originals` deletes each one from the phone once its copy is checked. Never
    /// store that choice.
    ///
    /// # Errors
    ///
    /// Returns why nothing was added.
    pub async fn import_photos(
        &self,
        plan: Arc<CoreImportPlan>,
        into: String,
        by_day: bool,
        delete_originals: bool,
    ) -> Result<(), QueueAddError> {
        let import = NewImport {
            into: into.into(),
            by_day,
            delete_originals,
        };
        let (sender, result) = oneshot::channel();
        self.command(move |queue| {
            let _ = sender.send(queue.import(&plan.0, &import).map(drop));
        });
        result.await.map_err(|_| QueueAddError::Internal)??;
        Ok(())
    }
}
