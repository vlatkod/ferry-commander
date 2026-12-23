// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copies files and folders from the Mac to a device.
//!
//! A file is sent under a temporary name. Once the device confirms its size, it is
//! renamed. MTP can't replace a file in one step, so to replace one:
//!
//! 1. The old file gets another name, such as `photo.tether-old.jpg`.
//! 2. The new file gets the final name, and the device is asked about it again.
//! 3. The old file is deleted.
//!
//! So wherever this is interrupted, the old or the new file is there and complete,
//! and an incomplete file only ever has the temporary name.
//!
//! [`Session::changing`] is held while a name is chosen and until the device has
//! created the file, and again for the renaming, but not while the contents are
//! sent. In between, the unfinished file needs no protection: its temporary name is
//! random, and whether the final name is free is only decided at the end.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use rustix::io::Errno;

use crate::mac_folder::{Copied, MacItem, Original, is_same_date, numbered, with_suffix};
use crate::name::{fold, is_same_name, is_taken};
use crate::pull::{MAX_DEPTH, Meter, Space};
use crate::session::{Folder, Names, Seen, lock};
use crate::transport::{ObjectId, SendError, SendFailure, Upload};
use crate::{
    ChangeError, DateTime, DevicePath, Entry, EntryKind, Error, MacFolder, NameError, OnConflict,
    Progress, PullError, Session, Stop, StorageId, check_name,
};

/// Bytes that are read and sent at once.
const PIECE: u64 = 256 * 1024;

/// The longest name that is made here, in bytes. MTP allows 254 UTF-16 units, and a
/// name never has more of those than bytes.
const MAX_NAME: usize = 254;

/// What to copy to a device, and where to.
#[derive(Debug, Clone, Copy)]
pub struct PushRequest<'a> {
    /// The Mac folder that holds the file or folder to copy.
    pub from: &'a MacFolder,
    /// The name of the file or folder in [`from`](Self::from). A folder is copied
    /// with everything in it, and so is a package such as an app.
    pub name: &'a str,
    /// The storage to copy to.
    pub storage: StorageId,
    /// The folder on the device that will contain the copy. It must exist.
    pub into: &'a DevicePath,
    /// What to do about names that are taken. Names that differ only in upper and
    /// lower case or in how an accent is written count as the same. If a device could
    /// confuse two names in other ways, such as "ß" and "ss", nothing is replaced and
    /// the result is [`NameError::Taken`].
    pub on_conflict: OnConflict,
}

/// What became of a copy to a device.
///
/// Only a [`VerifiedUpload`] stands for a file that has arrived. To move something,
/// delete exactly the originals that have one.
#[derive(Debug, Default)]
#[must_use = "it says which files were not copied"]
pub struct PushReport {
    files: Vec<PushedFile>,
    incomplete_folders: Vec<IncompleteMacFolder>,
    earlier_leftovers: Vec<Leftover>,
}

impl PushReport {
    /// Everything that was found and isn't a folder, with its result.
    #[must_use]
    pub fn files(&self) -> &[PushedFile] {
        &self.files
    }

    /// Folders with contents that are missing from [`files`](Self::files), because
    /// the folder couldn't be read or created. Never delete such a folder, nor the
    /// folders around it.
    #[must_use]
    pub fn incomplete_folders(&self) -> &[IncompleteMacFolder] {
        &self.incomplete_folders
    }

    /// What earlier copies left in the same folders on the device, for example
    /// because it was unplugged. It is recognised by its name only, so it is never
    /// deleted here. That is up to the user.
    #[must_use]
    pub fn earlier_leftovers(&self) -> &[Leftover] {
        &self.earlier_leftovers
    }

    /// Whether everything was copied and checked, with nothing skipped or left out,
    /// not even a `.DS_Store`.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.incomplete_folders.is_empty()
            && self
                .files
                .iter()
                .all(|file| matches!(file.result, PushResult::Complete(_)))
    }
}

/// One item of a [`PushReport`].
#[derive(Debug)]
#[non_exhaustive]
pub struct PushedFile {
    /// Where the original is, seen from [`PushRequest::from`].
    pub original: PathBuf,
    /// What became of it.
    pub result: PushResult,
    /// What this copy left on the device besides the finished copy.
    pub leftovers: Vec<Leftover>,
}

/// What became of one file.
#[derive(Debug)]
#[non_exhaustive]
pub enum PushResult {
    /// The copy is complete and checked.
    Complete(VerifiedUpload),
    /// Not copied, because the device already had something with this name. That can be
    /// a different file. A folder is read before its first file is copied, so it may
    /// also be something that has been deleted since then.
    Skipped,
    /// Never copied, because of what it is.
    LeftOut(LeftOut),
    /// Not copied.
    NotCopied(PushError),
}

/// Why something on the Mac is never copied to a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LeftOut {
    /// A symbolic link. Devices have none, and following it could copy something
    /// from outside the chosen folder.
    Link,
    /// A socket, pipe or device, which has no contents to copy.
    Special,
    /// `.DS_Store`, or a file starting with `._`. macOS keeps window positions and
    /// extended attributes in them, which mean nothing to a device.
    MacOnly,
    /// An unfinished copy from a device to the Mac.
    Unfinished,
}

/// Proof that a file was copied to a device: neither side reported an error, the
/// original was still the same at the end, and the device confirms the final name,
/// the folder and the size.
///
/// This checks the size, not the contents. MTP has no checksum. USB itself detects
/// damaged data, but a fault of the device's storage would only show by reading the
/// file back, which takes about as long as the copy itself.
///
/// Only this crate can create one.
#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedUpload {
    /// What was read. Before the original is deleted, the file must still be this.
    original: Copied,
    storage: StorageId,
    object: ObjectId,
    path: DevicePath,
    date_kept: bool,
}

impl VerifiedUpload {
    /// The storage that the copy is on.
    #[must_use]
    pub fn storage(&self) -> StorageId {
        self.storage
    }

    /// The copy. Its name differs from the original's after
    /// [`OnConflict::KeepBoth`].
    #[must_use]
    pub fn path(&self) -> &DevicePath {
        &self.path
    }

    /// The size of the original and of the copy, in bytes.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.original.version.size()
    }

    /// Whether the original is still exactly what was copied. Ask right before
    /// deleting it. `from` and `original` are those of the [`PushRequest`] and the
    /// [`PushedFile`].
    #[cfg_attr(not(test), expect(dead_code, reason = "moving files needs it"))]
    pub(crate) fn has_original(
        &self,
        from: &MacFolder,
        original: &Path,
    ) -> Result<bool, PushError> {
        let mut names = Vec::new();
        for part in original.components() {
            match part {
                Component::Normal(name) => names.extend(name.to_str()),
                _ => return Ok(false),
            }
        }
        let Some((name, folders)) = names.split_last() else {
            return Ok(false);
        };
        let mut here = None;
        for folder in folders {
            here = match here.as_ref().unwrap_or(from).subfolder(folder) {
                Ok(Some(next)) => Some(next),
                Err(PullError::Disk { detail }) => return Err(PushError::Disk { detail }),
                Ok(None) | Err(_) => return Ok(false),
            };
        }
        Ok(self.original.is_at(here.as_ref().unwrap_or(from), name)?)
    }

    /// Whether the copy has the original's modification date. Many devices give it
    /// the time of the copy instead.
    #[must_use]
    pub fn date_kept(&self) -> bool {
        self.date_kept
    }
}

/// A folder on the Mac that wasn't copied with everything in it.
#[derive(Debug)]
#[non_exhaustive]
pub struct IncompleteMacFolder {
    /// The folder, seen from [`PushRequest::from`].
    pub folder: PathBuf,
    /// What went wrong.
    pub reason: PushError,
}

/// A file that a copy left on a device.
///
/// When the connection was lost, nobody could ask whether it is really there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Leftover {
    /// The file.
    pub path: DevicePath,
    /// What it is.
    pub kind: LeftoverKind,
}

/// What a [`Leftover`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LeftoverKind {
    /// A copy under a temporary name, usually cut off, or a tiny file that was only
    /// sent to try something out. Treat it as useless.
    Incomplete,
    /// The new copy. It is complete, but may still have its temporary name.
    Unnamed,
    /// The file that was to be replaced. It is complete, but may still have the
    /// name it had before.
    Replaced,
}

/// Why something wasn't copied to a device.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PushError {
    /// The device had a problem or refused.
    #[error("{0}")]
    Device(#[from] Error),
    /// [`Stop::stop`] was called.
    #[error("stopped")]
    Stopped,
    /// The device can't have an item with this name. After [`NameError::Taken`],
    /// something is in the way that isn't replaced, such as a folder.
    #[error(transparent)]
    Name(#[from] NameError),
    /// The storage is read-only.
    #[error("the storage is read-only")]
    ReadOnly,
    /// The device can't receive files, or can't rename them. Without renaming, an
    /// incomplete file would look like a complete one.
    #[error("the device doesn't support this")]
    Unsupported,
    /// The device has too little free space. Nothing was sent.
    #[error("not enough space: {needed} bytes needed, {available} available")]
    NotEnoughSpace {
        /// The most that is needed at any time. A file that is replaced makes room
        /// only for the files after it, because it stays until the new one is
        /// complete.
        needed: u64,
        /// Bytes that are free.
        available: u64,
    },
    /// The device's storage filled up during the copy.
    #[error("device full")]
    DeviceFull,
    /// The device couldn't describe every item in the target folder, so the name
    /// might be taken.
    #[error("the target folder can't be read completely")]
    IncompleteFolder,
    /// The original isn't there, or no longer.
    #[error("the original is gone")]
    OriginalMissing,
    /// The original changed while it was copied.
    #[error("the original changed")]
    OriginalChanged,
    /// The device reports another size than the original's.
    #[error("wrong size: {actual} bytes instead of {expected}")]
    WrongSize {
        /// The size of the original.
        expected: u64,
        /// The size of the copy.
        actual: u64,
    },
    /// Too many folders inside each other.
    #[error("too many nested folders")]
    TooDeep,
    /// The original can't be read, for example because permission is missing.
    #[error("disk error: {detail}")]
    Disk {
        /// Technical detail for logs.
        detail: String,
    },
}

impl From<Errno> for PushError {
    fn from(error: Errno) -> Self {
        Self::Disk {
            detail: error.to_string(),
        }
    }
}

impl From<ChangeError> for PushError {
    fn from(error: ChangeError) -> Self {
        match error {
            ChangeError::Name(error) => Self::Name(error),
            ChangeError::ReadOnly => Self::ReadOnly,
            ChangeError::IncompleteFolder => Self::IncompleteFolder,
            ChangeError::Failed(error)
            | ChangeError::Refused(error)
            | ChangeError::PartlyDeleted(error)
            | ChangeError::Unknown(error) => Self::Device(error),
            ChangeError::Unsupported | ChangeError::StorageRoot | ChangeError::IntoItself => {
                Self::Unsupported
            }
        }
    }
}

impl From<SendFailure> for PushError {
    fn from(failure: SendFailure) -> Self {
        match failure {
            SendFailure::Full => Self::DeviceFull,
            SendFailure::Device(error) => Self::Device(error),
        }
    }
}

impl Session {
    /// Copies a file or folder to the device.
    ///
    /// Each file is sent under a temporary name, checked, and only then given its
    /// name. Nothing that exists is replaced, except with [`OnConflict::Replace`].
    /// One failed file doesn't stop the others, so look at the report.
    ///
    /// An interrupted file starts again next time. What had arrived is removed. If
    /// that isn't possible, for example after unplugging, the report says what may be
    /// left, and a later copy to the same folder reports it again.
    ///
    /// `progress` is called at most five times a second, and once at the end.
    ///
    /// Reading from the disk blocks the thread, so use one that has nothing else to
    /// do. Keep polling the future: while it is paused, the device may be unable to
    /// answer anyone else. Other requests to the session get their turn about every
    /// two seconds, or only after the current file on phones that otherwise lose its
    /// modification date.
    ///
    /// Use `stop` to end it early. While a file is being replaced, it ends after
    /// that. After dropping the future instead, no incomplete file has its final name
    /// either, but something may be left on the device and nobody is told.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was copied because the original or the target
    /// folder can't be found or read, the space isn't enough, or it was stopped
    /// before the first file.
    pub async fn push(
        self: &Arc<Self>,
        request: PushRequest<'_>,
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<PushReport, PushError> {
        let _busy = self.busy();
        let plan = plan(request, stop)?;

        let abilities = self.abilities(request.storage).await;
        let abilities = match abilities {
            Err(Error::NotFound | Error::AccessDenied) => {
                // A phone that was locked in the meantime may answer like this too.
                self.storages().await?;
                abilities?
            }
            abilities => abilities?,
        };
        if abilities.read_only {
            return Err(PushError::ReadOnly);
        }
        // Files and folders are created in the same way.
        if !abilities.create_folder || !abilities.rename {
            return Err(PushError::Unsupported);
        }
        let needed = self
            .space_on_device(request, &plan, abilities.delete)
            .await?;
        self.check_space(request.storage, needed).await?;
        check_stop(stop)?;

        let files = || plan.iter().flat_map(|folder| &folder.files);
        let mut run = Run {
            job: Job {
                session: self,
                request,
                stop,
                can_delete: abilities.delete,
                written: HashSet::new(),
            },
            meter: Meter::new(progress, files().map(|file| file.size)),
            used: HashSet::new(),
            left: Vec::new(),
            found: Vec::new(),
            is_first: true,
            known: None,
            is_examined: false,
            ended: None,
        };
        let mut report = PushReport::default();
        // Where the copy of each folder is.
        let mut copies: Vec<Result<DevicePath, PushError>> = Vec::with_capacity(plan.len());
        for folder in plan {
            let copy = match (folder.names.split_last(), folder.parent) {
                (Some((name, _)), Some(parent)) => match copies[parent].clone() {
                    Ok(parent) => run.open_device_folder(&parent, name).await,
                    Err(error) => Err(error),
                },
                _ => Ok(request.into.clone()),
            };
            run.push_folder(folder, copy.as_ref(), &mut report).await;
            copies.push(copy);
        }
        run.meter.finish();
        Ok(report)
    }

    /// The most free space that is needed at any time. A file that is replaced stays
    /// until the new one is complete, and then makes room for the next.
    async fn space_on_device(
        self: &Arc<Self>,
        request: PushRequest<'_>,
        plan: &[PlannedFolder],
        can_delete: bool,
    ) -> Result<u64, PushError> {
        let into = self.looked_up(
            async { Ok(self.trace(request.storage, request.into).await?.0) },
            async { Ok(self.trace(request.storage, request.into).await?.0) },
        );
        let into = into.await?;
        let mut space = Space::default();
        let mut there: Vec<Option<Arc<Names>>> = Vec::with_capacity(plan.len());
        for folder in plan {
            let here = match (folder.names.last(), folder.parent) {
                (Some(name), Some(parent)) => there[parent].as_deref().and_then(|names| {
                    let (_, seen) = same_folder(names, name).ok()??;
                    Some((request.storage, Some(seen.object)))
                }),
                _ => Some(into),
            };
            let names = match here {
                // Both files are kept, so it doesn't matter what is there.
                Some(here) if request.on_conflict != OnConflict::KeepBoth => {
                    self.names(here).await?
                }
                _ => None,
            };
            let mut same: HashMap<String, Vec<(&str, Seen)>> = HashMap::new();
            for (name, seen) in names.iter().flat_map(|names| names.iter()) {
                same.entry(fold(name)).or_default().push((name, *seen));
            }
            let mut used = HashSet::new();
            for file in &folder.files {
                let name = fold(&file.name);
                let same = same.get(&name).map_or(&[][..], Vec::as_slice);
                // The second of two files with the same name isn't copied.
                if request.on_conflict != OnConflict::KeepBoth && !used.insert(name) {
                    continue;
                }
                let freed = match (request.on_conflict, same) {
                    (_, []) | (OnConflict::KeepBoth, _) => 0,
                    (OnConflict::Skip, _) => continue,
                    (OnConflict::Replace, same) => match file_to_replace(same, &file.name) {
                        Ok((_, seen)) if can_delete => seen.size,
                        Ok(_) => 0,
                        Err(_) => continue,
                    },
                };
                space.add(file.size, freed);
            }
            there.push(names);
        }
        Ok(space.needed())
    }

    /// Asks the device for its free space now.
    async fn check_space(&self, storage: StorageId, needed: u64) -> Result<(), PushError> {
        let storages = self.storages().await?;
        let storage = storages.iter().find(|found| found.id == storage);
        let available = storage.ok_or(Error::NotFound)?.free;
        if needed > available {
            return Err(PushError::NotEnoughSpace { needed, available });
        }
        Ok(())
    }

    /// Like [`request`](Self::request), for the parts of an [`Upload`].
    async fn send_request<T>(
        &self,
        request: impl Future<Output = Result<T, SendError>>,
    ) -> Result<T, SendError> {
        let request = async {
            match request.await {
                Err(SendError {
                    reason: SendFailure::Device(Error::Disconnected),
                    ..
                }) => Err(Error::Disconnected),
                result => Ok(result),
            }
        };
        self.request(request).await?
    }

    /// Asks the device about an object by its ID. Returns `None` unless it is a file
    /// with this name in this folder.
    async fn file(
        &self,
        folder: Folder,
        object: ObjectId,
        name: &str,
    ) -> Result<Option<(u64, Entry)>, Error> {
        let child = self.connection().child(folder.0, folder.1, object);
        Ok(self
            .request(child)
            .await?
            .and_then(|entry| match entry.kind {
                EntryKind::File { size } if entry.name == name => Some((size, entry)),
                _ => None,
            }))
    }

    /// Deletes a file that was created or renamed here, if the device says that this
    /// ID still means exactly this file. Returns whether it is gone.
    async fn remove(
        self: &Arc<Self>,
        folder: Folder,
        object: Option<ObjectId>,
        name: &str,
        is_size: impl Fn(u64) -> bool,
    ) -> bool {
        if let Some(object) = object {
            let deleted = async {
                match self.file(folder, object, name).await {
                    Ok(Some((size, _))) if is_size(size) => {
                        let delete = self.connection().delete(folder.0, object);
                        Ok(self.request(delete).await?.is_ok())
                    }
                    // Its ID may be invalid because the device removed it already.
                    Ok(_) | Err(Error::Changed) => Ok(false),
                    Err(error) => Err(error),
                }
            };
            match deleted.await {
                Ok(true) => return true,
                Ok(false) => {}
                // It wouldn't answer the next question either.
                Err(_) => return false,
            }
        }
        // Without an ID, nothing is deleted.
        let names = self.names(folder).await;
        matches!(names, Ok(Some(names)) if !names.contains_key(name))
    }

    /// Renames a file and asks the device what became of it, whatever it answered.
    async fn rename_file(
        &self,
        folder: Folder,
        object: ObjectId,
        size: u64,
        from: &str,
        to: &str,
    ) -> Renamed {
        let rename = self.connection().rename(folder.0, object, to);
        let error = match self.request(rename).await {
            Ok(Ok(())) => None,
            Ok(Err(error)) | Err(error) => Some(error),
        };
        let child = self.connection().child(folder.0, folder.1, object);
        match self.request(child).await {
            Ok(Some(entry)) if entry.kind == (EntryKind::File { size }) => {
                if entry.name == to {
                    return Renamed::Yes(entry);
                }
                if entry.name == from {
                    return Renamed::No(error.unwrap_or_else(|| Error::Device {
                        detail: "the device didn't rename a file".into(),
                    }));
                }
                Renamed::Unknown(error.unwrap_or(Error::Changed))
            }
            Ok(_) => Renamed::Unknown(error.unwrap_or(Error::Changed)),
            Err(newer) => Renamed::Unknown(error.unwrap_or(newer)),
        }
    }
}

enum Renamed {
    /// With what the device says about the file now.
    Yes(Entry),
    /// It still has its old name.
    No(Error),
    /// Nobody knows which of the two names it has.
    Unknown(Error),
}

/// A folder on the Mac and the files directly in it.
#[derive(Default)]
struct PlannedFolder {
    /// The names that lead to it from [`PushRequest::from`]. Empty for that folder
    /// itself.
    names: Vec<String>,
    /// The number of the folder it is in, which comes earlier in the plan.
    parent: Option<usize>,
    files: Vec<PlannedFile>,
    /// Items whose result is known already.
    decided: Vec<(PathBuf, PushResult)>,
    /// Why some of its contents are missing here.
    problems: Vec<PushError>,
}

struct PlannedFile {
    name: String,
    size: u64,
}

impl PlannedFolder {
    fn path(&self) -> PathBuf {
        self.names.iter().collect()
    }

    fn open(&self, from: &MacFolder) -> Result<Option<MacFolder>, PushError> {
        open_mac_folder(from, &self.names)
    }
}

/// Opens a folder inside `from`, step by step and without following links. `None`
/// is `from` itself.
fn open_mac_folder(from: &MacFolder, names: &[String]) -> Result<Option<MacFolder>, PushError> {
    let mut folder: Option<MacFolder> = None;
    for name in names {
        let next = folder.as_ref().unwrap_or(from).subfolder(name);
        let next = next.map_err(|error| match error {
            // A link or a file has taken its place.
            PullError::NameTaken => PushError::OriginalChanged,
            error => PushError::Disk {
                detail: error.to_string(),
            },
        });
        folder = Some(next?.ok_or(PushError::OriginalMissing)?);
    }
    Ok(folder)
}

/// Finds everything on the Mac that is to be copied.
fn plan(request: PushRequest<'_>, stop: &Stop) -> Result<Vec<PlannedFolder>, PushError> {
    let PushRequest { from, name, .. } = request;
    // Anything else would lead somewhere else.
    if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) {
        return Err(PushError::OriginalMissing);
    }
    let mut folders = vec![PlannedFolder::default()];
    plan_item(&mut folders, 0, from, name)?;
    let mut next = 1;
    while next < folders.len() {
        check_stop(stop)?;
        if let Err(error) = read_folder(&mut folders, next, from, stop) {
            // Without the top folder there is nothing to copy.
            if next == 1 || error == PushError::Stopped {
                return Err(error);
            }
            folders[next].problems.push(error);
        }
        next += 1;
    }
    Ok(folders)
}

fn read_folder(
    folders: &mut Vec<PlannedFolder>,
    index: usize,
    from: &MacFolder,
    stop: &Stop,
) -> Result<(), PushError> {
    let folder = &folders[index];
    if folder.names.len() > MAX_DEPTH {
        return Err(PushError::TooDeep);
    }
    let path = folder.path();
    let opened = folder.open(from)?;
    let here = opened.as_ref().unwrap_or(from);
    for name in here.names()? {
        check_stop(stop)?;
        let result = match name.to_str() {
            Some(name) => plan_item(folders, index, here, name),
            // Not text, which only some file systems allow.
            None => Err(NameError::Forbidden(char::REPLACEMENT_CHARACTER).into()),
        };
        if let Err(error) = result {
            let decided = (path.join(name), PushResult::NotCopied(error));
            folders[index].decided.push(decided);
        }
    }
    Ok(())
}

/// Adds an item of a folder to the plan.
fn plan_item(
    folders: &mut Vec<PlannedFolder>,
    index: usize,
    here: &MacFolder,
    name: &str,
) -> Result<(), PushError> {
    let item = here.item(name)?.ok_or(PushError::OriginalMissing)?;
    let folder = &mut folders[index];
    let reason = match item {
        MacItem::Link => LeftOut::Link,
        MacItem::Special => LeftOut::Special,
        MacItem::File { .. } if name == ".DS_Store" || name.starts_with("._") => LeftOut::MacOnly,
        MacItem::File { .. } if is_temporary(name) => LeftOut::Unfinished,
        MacItem::File { size } => {
            folder.files.push(PlannedFile {
                name: name.into(),
                size,
            });
            return Ok(());
        }
        MacItem::Folder => {
            let mut names = folder.names.clone();
            names.push(name.into());
            folders.push(PlannedFolder {
                names,
                parent: Some(index),
                ..PlannedFolder::default()
            });
            return Ok(());
        }
    };
    let decided = (folder.path().join(name), PushResult::LeftOut(reason));
    folder.decided.push(decided);
    Ok(())
}

fn check_stop(stop: &Stop) -> Result<(), PushError> {
    if stop.is_stopped() {
        return Err(PushError::Stopped);
    }
    Ok(())
}

/// A name that no other copy uses. Nobody can guess it, so a file on the device with
/// this name is the one that was sent.
fn temporary_name() -> String {
    // The standard library's only source of random numbers.
    let number = RandomState::new().hash_one(std::process::id());
    format!(".tether-{number:016x}.partial")
}

/// Whether a name is a temporary one, from a copy in either direction.
fn is_temporary(name: &str) -> bool {
    name.starts_with(".tether-") && name.ends_with(".partial")
}

/// What a replaced file is called until it is deleted. It keeps its extension, so
/// that it can still be opened, and isn't hidden, so that it can be found.
fn old_name(name: &str, number: u32) -> String {
    let suffix = match number {
        1 => ".tether-old".into(),
        number => format!(".tether-old-{number}"),
    };
    with_suffix(name, &suffix, MAX_NAME)
}

/// Recognises what an earlier copy has left.
fn recognise(name: &str) -> Option<LeftoverKind> {
    // `mtp-rs` creates and deletes such a file to try out whether dates are kept.
    let is_probe = name.starts_with(".mtp-rs-date-probe-");
    if is_temporary(name) || is_probe {
        return Some(LeftoverKind::Incomplete);
    }
    let is_old = name.split('.').skip(1).any(|part| {
        part.strip_prefix("tether-old").is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix('-')
                    .is_some_and(|n| n.parse::<u32>().is_ok())
        })
    });
    is_old.then_some(LeftoverKind::Replaced)
}

/// The items that a device could take for `name`.
fn same_names<'a>(names: &'a Names, name: &str) -> Vec<(&'a str, Seen)> {
    let name = fold(name);
    let same = names.iter().filter(|(other, _)| fold(other) == name);
    same.map(|(other, seen)| (other.as_str(), *seen)).collect()
}

/// The one file that `name` is to replace, out of the [`same_names`]. This is
/// stricter than whether a name is free: what is replaced is lost.
fn file_to_replace<'a>(same: &[(&'a str, Seen)], name: &str) -> Result<(&'a str, Seen), NameError> {
    match same {
        [(old, seen)] if !seen.is_folder && !seen.is_duplicate && is_same_name(old, name) => {
            Ok((*old, *seen))
        }
        _ => Err(NameError::Taken),
    }
}

/// The folder to use for `name`, under the name that the device has for it. Folders
/// that are only similar aren't mixed.
fn same_folder<'a>(names: &'a Names, name: &str) -> Result<Option<(&'a str, Seen)>, NameError> {
    let same = same_names(names, name);
    let exact = same.iter().find(|(other, _)| *other == name);
    match exact.or(same.first()).copied() {
        None => Ok(None),
        Some((other, seen))
            if seen.is_folder
                && !seen.is_duplicate
                && (exact.is_some() || (same.len() == 1 && is_same_name(other, name))) =>
        {
            Ok(Some((other, seen)))
        }
        Some(_) => Err(NameError::Taken),
    }
}

/// How a file gets its final name.
enum Target {
    Skip,
    /// The name is free.
    Name(String),
    /// A file has the name and has to go.
    Replace(Old),
}

/// A file on the device that is to be replaced.
struct Old {
    object: ObjectId,
    name: String,
    /// What it is called until it is deleted.
    aside: String,
}

/// Decides about a name with the items that are in the folder now.
fn target(
    names: &Names,
    name: &str,
    on_conflict: OnConflict,
    is_written: impl Fn(&str) -> bool,
) -> Result<Target, NameError> {
    let same = same_names(names, name);
    let free = |made: fn(&str, u32) -> String, first: u32, name: &str| {
        (first..10_000)
            .map(|number| made(name, number))
            .find(|made| !is_taken(made, names.keys().map(String::as_str)))
            .ok_or(NameError::Taken)
    };
    match (on_conflict, same.as_slice()) {
        (_, []) => Ok(Target::Name(name.into())),
        (OnConflict::Skip, _) => Ok(Target::Skip),
        (OnConflict::KeepBoth, _) => {
            let numbered = |name: &str, number| numbered(name, number, MAX_NAME);
            Ok(Target::Name(free(numbered, 2, name)?))
        }
        (OnConflict::Replace, same) => {
            let (old, seen) = file_to_replace(same, name)?;
            if is_written(old) {
                return Err(NameError::Taken);
            }
            Ok(Target::Replace(Old {
                object: seen.object,
                name: old.into(),
                aside: free(old_name, 1, old)?,
            }))
        }
    }
}

/// What a running copy works with, apart from what it reports.
struct Job<'a> {
    session: &'a Arc<Session>,
    request: PushRequest<'a>,
    stop: &'a Stop,
    can_delete: bool,
    /// The copies made so far, in the form that [`fold`] gives. Replacing one of them
    /// would lose a file.
    written: HashSet<String>,
}

/// A running copy.
struct Run<'a> {
    job: Job<'a>,
    meter: Meter<'a>,
    /// The folders on the device that a Mac folder was copied to, in the form that
    /// [`fold`] gives. Two Mac folders must not be mixed into one.
    used: HashSet<String>,
    /// What the current file leaves on the device.
    left: Vec<Leftover>,
    /// What earlier copies left in the current folder.
    found: Vec<Leftover>,
    /// Nobody has looked for that yet.
    is_first: bool,
    /// The names in the current folder as last read, with the copies made since.
    /// They only show early what is in the way. Reading a large folder can take
    /// minutes, so it is done once more per file, and only right before renaming.
    known: Option<(Folder, Arc<Names>)>,
    /// The device has been asked whether it still answers after the last error.
    is_examined: bool,
    /// Why nothing else can be copied.
    ended: Option<PushError>,
}

/// A file that the device may have, but that doesn't have its final name.
struct Unfinished<'a> {
    folder: Folder,
    /// The path of that folder.
    into: DevicePath,
    name: Sending<'a>,
    /// The size it is meant to have.
    size: u64,
    /// `None` as long as nobody knows the ID.
    object: Option<ObjectId>,
}

impl Unfinished<'_> {
    fn leftover(&self, kind: LeftoverKind) -> Option<Leftover> {
        leftover(&self.into, &self.name.1, kind)
    }
}

fn leftover(folder: &DevicePath, name: &str, kind: LeftoverKind) -> Option<Leftover> {
    let path = folder.child(name).ok()?;
    Some(Leftover { path, kind })
}

/// Marks a temporary name as being in use for as long as it is kept, so that another
/// copy to the same folder doesn't take the file for a leftover.
struct Sending<'a>(&'a Session, String);

impl<'a> Sending<'a> {
    fn new(session: &'a Session) -> Self {
        let name = temporary_name();
        lock(&session.sending).insert(name.clone());
        Self(session, name)
    }
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        lock(&self.0.sending).remove(&self.1);
    }
}

impl Job<'_> {
    /// The folder to send a file to, the names in it, and whether `name` is to be
    /// skipped. What stands in the way of the final name for good is noticed here,
    /// before anything is sent.
    async fn find_for_send(
        &self,
        into: &DevicePath,
        name: &str,
        temporary: &str,
        known: Option<&(Folder, Arc<Names>)>,
    ) -> Result<(Folder, Arc<Names>, bool), ChangeError> {
        let session = self.session;
        let (folder, path) = session.trace(self.request.storage, into).await?;
        let names = match known {
            Some((known, names)) if *known == folder => Arc::clone(names),
            _ => {
                let names = session.names(folder).await?;
                names.ok_or(ChangeError::IncompleteFolder)?
            }
        };
        let target = self.target(&names, into, name)?;
        if is_taken(temporary, names.keys().map(String::as_str)) {
            return Err(NameError::Taken.into());
        }
        session.confirm(&path).await?;
        Ok((folder, names, matches!(target, Target::Skip)))
    }

    fn target(&self, names: &Names, into: &DevicePath, name: &str) -> Result<Target, NameError> {
        target(names, name, self.request.on_conflict, |old| {
            let path = into.child(old).map(|path| fold(&path.to_string()));
            path.is_ok_and(|path| self.written.contains(&path))
        })
    }

    /// Stops sending because of `problem`.
    async fn cancel(
        &self,
        upload: Box<dyn Upload>,
        unfinished: &mut Unfinished<'_>,
        problem: PushError,
    ) -> PushError {
        let cancel = async { Ok(upload.cancel().await) };
        unfinished.object = self.session.request(cancel).await.ok().flatten();
        problem
    }

    /// Finds out how a file gets its final name, and the size of the file that it
    /// replaces. Makes sure of the ID of each file involved.
    async fn find_for_place(
        &self,
        new: &Unfinished<'_>,
        object: ObjectId,
        name: &str,
    ) -> Result<(Folder, Target, u64), ChangeError> {
        let session = self.session;
        let (folder, path) = session.trace(self.request.storage, &new.into).await?;
        let names = session.names(folder).await?;
        let names = names.ok_or(ChangeError::IncompleteFolder)?;
        let target = self.target(&names, &new.into, name)?;
        session.confirm(&path).await?;
        let mut old_size = 0;
        if let Target::Replace(old) = &target {
            let found = session.file(folder, old.object, &old.name).await?;
            old_size = found.ok_or(Error::Changed)?.0;
        }
        match session.file(folder, object, &new.name.1).await? {
            Some((size, _)) if size == new.size => Ok((folder, target, old_size)),
            _ => Err(Error::Changed.into()),
        }
    }

    /// Gives a file that was to be replaced its name back. Returns whether it has it.
    async fn put_back(&self, folder: Folder, old: &Old, size: u64) -> bool {
        // Something else could have taken the name by now.
        let Ok(Some(names)) = self.session.names(folder).await else {
            return false;
        };
        if !same_names(&names, &old.name).is_empty() {
            return false;
        }
        let renamed = self
            .session
            .rename_file(folder, old.object, size, &old.aside, &old.name)
            .await;
        matches!(renamed, Renamed::Yes(_))
    }

    /// Removes a file that didn't get its final name. Returns whether it is gone.
    async fn is_removed(&self, unfinished: &Unfinished<'_>) -> bool {
        let Unfinished {
            folder, name, size, ..
        } = unfinished;
        let _changing = self.session.changing.lock().await;
        let object = unfinished.object.filter(|_| self.can_delete);
        // Some devices already give the size that it was meant to have.
        let is_size = |found| found <= *size;
        self.session.remove(*folder, object, &name.1, is_size).await
    }
}

impl Run<'_> {
    async fn push_folder(
        &mut self,
        folder: PlannedFolder,
        into: Result<&DevicePath, &PushError>,
        report: &mut PushReport,
    ) {
        let path = folder.path();
        let from = folder.open(self.job.request.from);
        let mut into = into.map_err(Clone::clone);
        let is_new = |into: &&DevicePath| self.used.insert(fold(&into.to_string()));
        if !folder.names.is_empty() && !into.as_ref().map_or(true, is_new) {
            into = Err(NameError::Taken.into());
        }
        // Reported for the folder too, because it may have no files.
        let mut problems = folder.problems;
        problems.extend(from.as_ref().err().cloned());
        problems.extend(into.as_ref().err().cloned());
        for reason in problems {
            report.incomplete_folders.push(IncompleteMacFolder {
                folder: path.clone(),
                reason,
            });
        }
        for (original, result) in folder.decided {
            report.files.push(PushedFile {
                original,
                result,
                leftovers: Vec::new(),
            });
        }

        self.is_first = true;
        self.known = None;
        for file in folder.files {
            self.meter.start_file(file.size);
            self.is_examined = false;
            let result = match (&from, &into, &self.ended) {
                (_, _, Some(error)) | (Err(error), _, None) | (_, Err(error), None) => {
                    Err(error.clone())
                }
                (Ok(from), Ok(into), None) => {
                    let from = from.as_ref().unwrap_or(self.job.request.from);
                    self.push_file(from, &file, into).await
                }
            };
            let result = match result {
                Ok(Some(copy)) => {
                    self.job.written.insert(fold(&copy.path.to_string()));
                    PushResult::Complete(copy)
                }
                Ok(None) => PushResult::Skipped,
                Err(error) => {
                    self.known = None;
                    PushResult::NotCopied(self.examine(error, 0).await)
                }
            };
            self.meter.end_file();
            report.files.push(PushedFile {
                original: path.join(file.name),
                result,
                leftovers: std::mem::take(&mut self.left),
            });
        }
        report.earlier_leftovers.append(&mut self.found);
    }

    /// Finds the folder for the copies, or creates it.
    async fn open_device_folder(
        &mut self,
        parent: &DevicePath,
        name: &str,
    ) -> Result<DevicePath, PushError> {
        if let Some(error) = &self.ended {
            return Err(error.clone());
        }
        self.is_examined = false;
        let folder = async {
            check_stop(self.job.stop)?;
            check_name(name, [])?;
            let folder = self
                .job
                .session
                .find_folder(self.job.request.storage, parent)
                .await?;
            let names = self.job.session.names(folder).await?;
            let names = names.ok_or(PushError::IncompleteFolder)?;
            if let Some((name, _)) = same_folder(&names, name)? {
                return Ok(parent.child(name)?);
            }
            // Looks again whether the name is free.
            self.job
                .session
                .create_folder(self.job.request.storage, parent, name)
                .await?;
            Ok(parent.child(name)?)
        };
        match folder.await {
            Ok(folder) => Ok(folder),
            Err(error) => Err(self.examine(error, 0).await),
        }
    }

    /// After an error, finds out once whether the device still answers. If not,
    /// nothing else is tried: every other file would only wait for a timeout.
    ///
    /// `missing` is the number of bytes that the device was still to receive. If they
    /// don't fit, that was the reason, whatever the device calls it.
    async fn examine(&mut self, error: PushError, missing: u64) -> PushError {
        if std::mem::replace(&mut self.is_examined, true) || self.ended.is_some() {
            return error;
        }
        let ends_everything = matches!(
            error,
            PushError::Stopped | PushError::Device(Error::Disconnected | Error::NotReady)
        );
        if ends_everything {
            self.ended = Some(error.clone());
        } else if let PushError::Device(_) = error {
            match self
                .job
                .session
                .check_space(self.job.request.storage, missing)
                .await
            {
                Err(PushError::NotEnoughSpace { .. }) => return PushError::DeviceFull,
                Err(reason) => {
                    self.ended = Some(reason.clone());
                    return reason;
                }
                Ok(()) => {}
            }
        }
        error
    }

    /// Copies one file. `None` means that it was skipped.
    async fn push_file(
        &mut self,
        from: &MacFolder,
        file: &PlannedFile,
        into: &DevicePath,
    ) -> Result<Option<VerifiedUpload>, PushError> {
        check_stop(self.job.stop)?;
        check_name(&file.name, [])?;
        let original = from.original(&file.name)?;
        let mut original = original.ok_or(PushError::OriginalMissing)?;

        let session = self.job.session;
        let mut unfinished = None;
        let result = async {
            let is_sent = self
                .send(from, file, &mut original, into, session, &mut unfinished)
                .await?;
            if !is_sent {
                return Ok(None);
            }
            self.place(file, original.copied(), &mut unfinished).await
        };
        let result = result.await;
        let result = match result {
            Err((error, missing)) => Err(self.examine(error, missing).await),
            Ok(result) => Ok(result),
        };
        if let Some(unfinished) = unfinished {
            self.clean_up(&unfinished).await;
        }
        result
    }

    /// Sends a file under a temporary name and checks what has arrived. Returns
    /// `false` if the file is to be skipped.
    ///
    /// `unfinished` is set as soon as the device may have something. An error comes
    /// with the number of bytes that weren't sent.
    async fn send<'a>(
        &mut self,
        from: &MacFolder,
        file: &PlannedFile,
        original: &mut Original,
        into: &DevicePath,
        session: &'a Arc<Session>,
        unfinished: &mut Option<Unfinished<'a>>,
    ) -> Result<bool, (PushError, u64)> {
        let nothing_sent = |error: PushError| (error, 0);
        let storage = self.job.request.storage;
        let size = original.version().size();
        // Read before the device starts to wait for it.
        let mut piece = original
            .read(size.min(PIECE))
            .map_err(|e| nothing_sent(e.into()))?;
        let space = session.check_space(storage, size).await;
        if !matches!(space, Ok(()) | Err(PushError::NotEnoughSpace { .. })) {
            space.clone().map_err(nothing_sent)?;
        }

        let temporary = Sending::new(session);
        let name = &temporary.1.clone();
        let changing = session.changing.lock().await;
        let known = self.known.as_ref();
        let lookup = || self.job.find_for_send(into, &file.name, name, known);
        let (folder, names, is_skipped) = session
            .looked_up(lookup(), lookup())
            .await
            .map_err(|error| nothing_sent(error.into()))?;
        if std::mem::take(&mut self.is_first) {
            let sending = lock(&session.sending);
            let others = names.keys().filter(|name| !sending.contains(*name));
            self.found
                .extend(others.filter_map(|name| leftover(into, name, recognise(name)?)));
        }
        self.known = Some((folder, names));
        if is_skipped {
            return Ok(false);
        }
        space.map_err(nothing_sent)?;

        let unfinished = unfinished.insert(Unfinished {
            folder,
            into: into.clone(),
            name: temporary,
            size,
            object: None,
        });
        let upload =
            session
                .connection()
                .send(storage, folder.1, name, size, original.version().date());
        let mut upload = session
            .send_request(upload)
            .await
            .map_err(|error| failed(error, unfinished, size))?;
        // Until the device has created the file, no other change may take the name.
        let mut changing = Some(changing);
        let mut sent = 0;
        while sent < size {
            let len = piece.len() as u64;
            let problem = if len == 0 {
                // The file is shorter than it was.
                Some(PushError::OriginalChanged)
            } else {
                check_stop(self.job.stop).err()
            };
            if let Some(problem) = problem {
                return Err((self.job.cancel(upload, unfinished, problem).await, 0));
            }
            session
                .send_request(upload.write(std::mem::take(&mut piece)))
                .await
                .map_err(|error| failed(error, unfinished, size - sent))?;
            changing = None;
            sent += len;
            self.meter.advance(sent);
            match original.read((size - sent).min(PIECE)) {
                Ok(next) => piece = next,
                Err(error) => {
                    return Err((self.job.cancel(upload, unfinished, error.into()).await, 0));
                }
            }
        }
        // Checked before the end, so that a mixed file is never called complete.
        let problem = match original.is_unchanged(from, &file.name) {
            Ok(true) => check_stop(self.job.stop).err(),
            Ok(false) => Some(PushError::OriginalChanged),
            Err(error) => Some(error.into()),
        };
        if let Some(problem) = problem {
            return Err((self.job.cancel(upload, unfinished, problem).await, 0));
        }
        let object = session
            .send_request(upload.finish())
            .await
            .map_err(|error| failed(error, unfinished, 0))?;
        drop(changing);
        unfinished.object = Some(object);

        match session.file(folder, object, name).await {
            Ok(Some((actual, _))) if actual == size => Ok(true),
            Ok(Some((actual, _))) => Err(nothing_sent(PushError::WrongSize {
                expected: size,
                actual,
            })),
            Ok(None) => Err(nothing_sent(Error::Changed.into())),
            Err(error) => Err(nothing_sent(error.into())),
        }
    }

    /// Gives a complete file its final name. Returns `None` if that name has been
    /// taken in the meantime and the file is to be skipped.
    ///
    /// Leaves `unfinished` in place if the file has to be removed, which is only the
    /// case as long as the old file is where it was.
    async fn place(
        &mut self,
        file: &PlannedFile,
        original: Copied,
        unfinished: &mut Option<Unfinished<'_>>,
    ) -> Result<Option<VerifiedUpload>, (PushError, u64)> {
        let no_space_missing = |error: PushError| (error, 0);
        let session = self.job.session;
        let Some(new) = &*unfinished else {
            return Ok(None);
        };
        let Some(object) = new.object else {
            return Ok(None);
        };
        check_stop(self.job.stop).map_err(no_space_missing)?;
        let _changing = session.changing.lock().await;
        let lookup = || self.job.find_for_place(new, object, &file.name);
        let (folder, target, old_size) = session
            .looked_up(lookup(), lookup())
            .await
            .map_err(|error| no_space_missing(error.into()))?;
        let (name, old) = match target {
            Target::Skip => return Ok(None),
            Target::Name(name) => (name, None),
            Target::Replace(old) => (file.name.clone(), Some(old)),
        };
        let path = new.into.child(&name);
        let path = path.map_err(|error| no_space_missing(error.into()))?;
        let old_left = old
            .as_ref()
            .and_then(|old| leftover(&new.into, &old.aside, LeftoverKind::Replaced));

        if let Some(old) = &old {
            let renamed = session
                .rename_file(folder, old.object, old_size, &old.name, &old.aside)
                .await;
            match renamed {
                Renamed::Yes(_) => {}
                Renamed::No(error) => return Err(no_space_missing(error.into())),
                Renamed::Unknown(error) => {
                    self.left.extend(old_left);
                    self.left.extend(new.leftover(LeftoverKind::Unnamed));
                    *unfinished = None;
                    return Err(no_space_missing(error.into()));
                }
            }
        }
        let renamed = session
            .rename_file(folder, object, new.size, &new.name.1, &name)
            .await;
        let entry = match renamed {
            Renamed::Yes(entry) => entry,
            Renamed::No(error) => {
                if let Some(old) = &old
                    && !self.job.put_back(folder, old, old_size).await
                {
                    self.left.extend(old_left);
                    self.left.extend(new.leftover(LeftoverKind::Unnamed));
                    *unfinished = None;
                }
                return Err(no_space_missing(error.into()));
            }
            Renamed::Unknown(error) => {
                self.left.extend(old_left);
                self.left.extend(new.leftover(LeftoverKind::Unnamed));
                *unfinished = None;
                return Err(no_space_missing(error.into()));
            }
        };
        let new_size = new.size;
        *unfinished = None;

        if let Some(old) = &old {
            let object = self.job.can_delete.then_some(old.object);
            let is_size = |size| size == old_size;
            let is_gone = session.remove(folder, object, &old.aside, is_size).await;
            if !is_gone {
                self.left.extend(old_left);
            }
        }
        self.note_copy(&name, object, new_size, old.as_ref());
        let is_kept = |sent: DateTime| entry.modified.is_some_and(|now| is_same_date(sent, now));
        let date = original.version.date();
        Ok(Some(VerifiedUpload {
            date_kept: date.is_some_and(is_kept),
            original,
            storage: folder.0,
            object,
            path,
        }))
    }

    /// Adds a copy to the names that are known. A replaced file that couldn't be
    /// deleted needs no mention, because its name is only looked up when renaming.
    fn note_copy(&mut self, name: &str, object: ObjectId, size: u64, old: Option<&Old>) {
        if let Some((_, names)) = &mut self.known {
            let names = Arc::make_mut(names);
            if let Some(old) = old {
                names.remove(&old.name);
            }
            let seen = Seen {
                object,
                is_folder: false,
                size,
                is_duplicate: false,
            };
            names.insert(name.into(), seen);
        }
    }

    /// Removes a file that didn't get its final name, or notes that it is left.
    async fn clean_up(&mut self, unfinished: &Unfinished<'_>) {
        // Without a device that answers, there is nothing to try.
        let is_lost = matches!(self.ended, Some(PushError::Device(_)));
        if is_lost || !self.job.is_removed(unfinished).await {
            self.left
                .extend(unfinished.leftover(LeftoverKind::Incomplete));
        }
    }
}

/// Notes what a failed upload has left.
fn failed(error: SendError, unfinished: &mut Unfinished<'_>, missing: u64) -> (PushError, u64) {
    unfinished.object = error.left;
    (error.reason.into(), missing)
}

#[cfg(test)]
mod tests;
