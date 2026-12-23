// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Copies files and folders from a device to the Mac.
//!
//! A copy has a temporary name until it is complete and checked, so the final
//! name never shows anything else. The device is only read.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustix::io::Errno;

use crate::mac_folder::{Partial, Placed, Replaceable, Source};
use crate::transport::{Contents, ObjectId};
use crate::{DateTime, DevicePath, Entry, EntryKind, Error, MacFolder, Session, StorageId};

/// Progress is reported at most this often.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// Before a copy is continued, this many bytes are read again and compared.
const OVERLAP: u64 = 64 * 1024;

/// More folders inside each other than this are taken for a mistake of the device.
pub(crate) const MAX_DEPTH: usize = 100;

/// What to copy, and where to.
#[derive(Debug, Clone, Copy)]
pub struct PullRequest<'a> {
    /// The storage to copy from.
    pub storage: StorageId,
    /// The file or folder to copy. A folder is copied with everything in it. For
    /// `/`, the contents of the storage go straight into [`into`](Self::into).
    pub path: &'a DevicePath,
    /// The Mac folder that will contain the copy.
    pub into: &'a MacFolder,
    /// What to do about names that are taken.
    pub on_conflict: OnConflict,
}

/// What to do when the target folder already has something with a file's name, on
/// the Mac or on the device.
///
/// Folders are merged: a file goes into the folder that is already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OnConflict {
    /// Leave the file out.
    Skip,
    /// Give the copy a number, such as `photo 2.jpg`.
    KeepBoth,
    /// Put the copy in the place of the file that is there. That file stays until
    /// the copy is complete and checked. It can't be recovered afterwards.
    ///
    /// Only a file replaces a file. If a folder or a link is in the way, or a file
    /// that the same operation has just copied, nothing is replaced and the name
    /// counts as taken.
    Replace,
}

/// Stops a running copy, from any thread. Clones stop the same copy.
///
/// The copy ends within about two seconds and leaves the device ready for other
/// requests. Prefer this to dropping the future of [`Session::pull`] or
/// [`Session::push`].
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    /// Creates one that hasn't been used.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the copy to stop. This can't be taken back.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    fn check(&self) -> Result<(), PullError> {
        if self.is_stopped() {
            return Err(PullError::Stopped);
        }
        Ok(())
    }
}

/// How far a copy has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Progress {
    /// Bytes that are done, including those of files that were skipped, failed or
    /// partly copied before. It can go down if a file has to start again.
    pub bytes: u64,
    /// Bytes of all files.
    pub total_bytes: u64,
    /// Files that are done, whatever became of them.
    pub files: usize,
    /// All files.
    pub total_files: usize,
}

/// What became of a copy.
///
/// Only a [`VerifiedCopy`] stands for a file that has arrived. To move something,
/// delete exactly the originals that have one.
#[derive(Debug)]
#[must_use = "it says which files were not copied"]
pub struct PullReport {
    files: Vec<PulledFile>,
    incomplete_folders: Vec<IncompleteFolder>,
}

impl PullReport {
    /// Every file that was found, with its result.
    #[must_use]
    pub fn files(&self) -> &[PulledFile] {
        &self.files
    }

    /// Folders with contents that are missing from [`files`](Self::files), because
    /// the device couldn't describe them or the folder couldn't be read or
    /// created. Never delete such a folder, nor the folders around it.
    #[must_use]
    pub fn incomplete_folders(&self) -> &[IncompleteFolder] {
        &self.incomplete_folders
    }

    /// Whether everything was copied and checked, with nothing skipped.
    ///
    /// Something can still have been added to a folder on the device since. So look
    /// again before you delete a whole folder.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.incomplete_folders.is_empty()
            && self
                .files
                .iter()
                .all(|file| matches!(file.result, FileResult::Complete(_)))
    }
}

/// One file of a [`PullReport`].
#[derive(Debug)]
#[non_exhaustive]
pub struct PulledFile {
    /// The folder on the device that the file is in.
    pub folder: DevicePath,
    /// The file's name on the device. This is untrusted text, see [`Entry::name`].
    pub name: String,
    /// What became of it.
    pub result: FileResult,
}

/// What became of one file.
#[derive(Debug)]
#[non_exhaustive]
pub enum FileResult {
    /// The copy is complete and checked.
    Complete(VerifiedCopy),
    /// Not copied, because the Mac already has something with this name. That can
    /// be a different file. On a disk without extended attributes, such as exFAT,
    /// `._photo.jpg` is in the way of `photo.jpg` too.
    Skipped,
    /// Not copied.
    NotCopied(PullError),
}

/// Proof that a file was copied completely: the device reported no error, the size
/// matches, the original was still the same at the end, and the copy is on the
/// disk under its final name.
///
/// Only this crate can create one.
#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedCopy {
    storage: StorageId,
    /// What was read. Before the original is deleted, the device must still have the
    /// same object with the same size and date at this path.
    object: ObjectId,
    path: DevicePath,
    size: u64,
    modified: Option<DateTime>,
    copy: Placed,
}

impl VerifiedCopy {
    /// The storage that the original is on.
    #[must_use]
    pub fn storage(&self) -> StorageId {
        self.storage
    }

    /// The original.
    #[must_use]
    pub fn path(&self) -> &DevicePath {
        &self.path
    }

    /// The size of the original and of the copy, in bytes.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The date of the original. If it or the size is different later, the original
    /// is no longer what was copied.
    #[must_use]
    pub fn modified(&self) -> Option<DateTime> {
        self.modified
    }

    /// The name of the copy. It differs from the original's after
    /// [`OnConflict::KeepBoth`].
    #[must_use]
    pub fn name(&self) -> &str {
        &self.copy.name
    }

    /// Whether the copy has the original's modification date. If not, the device
    /// didn't tell a usable one, or the Mac couldn't store it.
    #[must_use]
    pub fn date_kept(&self) -> bool {
        self.copy.date_kept
    }
}

/// A folder that wasn't copied with everything in it.
#[derive(Debug)]
#[non_exhaustive]
pub struct IncompleteFolder {
    /// The folder on the device.
    pub folder: DevicePath,
    /// What went wrong.
    pub reason: PullError,
}

/// Why something wasn't copied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PullError {
    /// The device had a problem. After [`Error::Changed`], the file changed while
    /// it was read.
    #[error("{0}")]
    Device(#[from] Error),
    /// [`Stop::stop`] was called.
    #[error("stopped")]
    Stopped,
    /// The Mac has too little free space. Nothing was written.
    #[error("not enough space: {needed} bytes needed, {available} available")]
    NotEnoughSpace {
        /// Bytes still to be copied.
        needed: u64,
        /// Bytes that are free.
        available: u64,
    },
    /// The Mac's disk filled up during the copy.
    #[error("disk full")]
    DiskFull,
    /// The Mac can't store a file or folder with this name, or the name would lead
    /// somewhere else. On a disk without extended attributes, such as exFAT, macOS
    /// uses names that start with `._` itself, and could replace the file later.
    #[error("name not allowed")]
    NameNotAllowed,
    /// Something is in the way: a file or link where a folder is needed, a folder
    /// that differs only in upper and lower case and is already used for another
    /// folder, or something that [`OnConflict::Replace`] doesn't replace.
    #[error("name taken")]
    NameTaken,
    /// The number of bytes that arrived isn't the size of the original.
    #[error("wrong size: {actual} bytes instead of {expected}")]
    WrongSize {
        /// The size that the device reports.
        expected: u64,
        /// The bytes that arrived.
        actual: u64,
    },
    /// The device listed items in a folder but couldn't describe them.
    #[error("{count} items could not be read")]
    Unreadable {
        /// How many.
        count: usize,
    },
    /// Too many folders inside each other.
    #[error("too many nested folders")]
    TooDeep,
    /// Any other problem on the Mac, such as missing permission.
    #[error("disk error: {detail}")]
    Disk {
        /// Technical detail for logs.
        detail: String,
    },
}

impl From<Errno> for PullError {
    fn from(error: Errno) -> Self {
        match error {
            Errno::NOSPC | Errno::DQUOT => Self::DiskFull,
            Errno::EXIST => Self::NameTaken,
            error => Self::Disk {
                detail: error.to_string(),
            },
        }
    }
}

impl From<std::io::Error> for PullError {
    fn from(error: std::io::Error) -> Self {
        Errno::from_io_error(&error).map_or_else(
            || Self::Disk {
                detail: error.to_string(),
            },
            Self::from,
        )
    }
}

impl PullError {
    /// Whether every other file would fail in the same way.
    fn ends_everything(&self) -> bool {
        matches!(
            self,
            Self::Stopped | Self::Device(Error::Disconnected | Error::NotReady)
        )
    }

    /// Whether what has arrived is useless, or in the way on a full disk.
    fn spoils_partial(&self) -> bool {
        matches!(
            self,
            Self::DiskFull | Self::WrongSize { .. } | Self::Device(Error::Changed)
        )
    }
}

impl Session {
    /// Copies a file or folder to the Mac.
    ///
    /// Each file is copied under a temporary name, checked, and only then given its
    /// name. Nothing that exists is replaced, except with [`OnConflict::Replace`].
    /// One failed file doesn't stop the others, so look at the report.
    ///
    /// An interrupted file leaves a hidden temporary file. The next copy of the
    /// same file to the same folder continues it, if the original is unchanged.
    ///
    /// `progress` is called at most five times a second, and once at the end.
    ///
    /// Writing to the disk blocks the thread, so use one that has nothing else to
    /// do. Other requests to the session, such as a listing, get their turn about
    /// every two seconds. Keep polling the future: while it is paused, the device
    /// may be unable to answer anyone else.
    ///
    /// Use `stop` to end it early. After dropping the future instead, no incomplete
    /// file has its final name either, but some phones stop answering.
    ///
    /// # Errors
    ///
    /// Returns an error if nothing was copied because the source can't be found or
    /// read, the space isn't enough, or it was stopped before the first file.
    pub async fn pull(
        self: &Arc<Self>,
        request: PullRequest<'_>,
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<PullReport, PullError> {
        let _busy = self.busy();
        let folders = self.plan(request, stop).await?;

        let mut space = Space::default();
        let mut replaced = HashSet::new();
        for folder in &folders {
            self.add_space(request, folder, &mut space, &mut replaced)?;
        }
        check_space(request.into, space.needed())?;

        let files = || folders.iter().flat_map(|folder| &folder.files);
        let mut run = Run {
            session: self,
            request,
            stop,
            meter: Meter::new(progress, files().map(|file| file.size)),
            used: HashMap::new(),
            written: HashSet::new(),
            written_empty: Vec::new(),
            ended: None,
        };
        let mut report = PullReport {
            files: Vec::with_capacity(files().count()),
            incomplete_folders: Vec::new(),
        };
        for folder in folders {
            run.pull_folder(folder, &mut report).await;
        }
        run.meter.finish();
        Ok(report)
    }

    /// Finds everything that is to be copied.
    async fn plan(
        self: &Arc<Self>,
        request: PullRequest<'_>,
        stop: &Stop,
    ) -> Result<Vec<PlannedFolder>, PullError> {
        let names: Vec<_> = request.path.components().collect();
        let mut top = PlannedFolder::default();
        if let Some((name, parents)) = names.split_last() {
            stop.check()?;
            let parent = parents
                .iter()
                .try_fold(DevicePath::top(), |path, name| path.child(name))?;
            let (_, entry) = self.find(request.storage, &parent, name).await?;
            if let EntryKind::File { size } = entry.kind {
                return Ok(vec![PlannedFolder {
                    path: parent,
                    files: vec![PlannedFile {
                        name: entry.name,
                        size,
                        modified: entry.modified,
                    }],
                    ..PlannedFolder::default()
                }]);
            }
            top.path = request.path.clone();
            top.on_mac = vec![(*name).to_owned()];
        }

        let mut done = Vec::new();
        let mut waiting = vec![top];
        while let Some(mut folder) = waiting.pop() {
            stop.check()?;
            let result = self
                .read_folder(request.storage, &mut folder, &mut waiting, stop)
                .await;
            match result {
                Ok(()) => {}
                // Without the top folder there is nothing to copy.
                Err(error) => {
                    self.check_answers(&error).await?;
                    if done.is_empty() {
                        return Err(error);
                    }
                    folder.problems.push(error);
                }
            }
            done.push(folder);
        }
        Ok(done)
    }

    async fn read_folder(
        self: &Arc<Self>,
        storage: StorageId,
        folder: &mut PlannedFolder,
        waiting: &mut Vec<PlannedFolder>,
        stop: &Stop,
    ) -> Result<(), PullError> {
        if folder.on_mac.len() > MAX_DEPTH {
            return Err(PullError::TooDeep);
        }
        let mut listing = self.list(storage, &folder.path).await?;
        while let Some(page) = listing.next_page().await? {
            stop.check()?;
            for Entry {
                name,
                kind,
                modified,
            } in page
            {
                match kind {
                    EntryKind::File { size } => folder.files.push(PlannedFile {
                        name,
                        size,
                        modified,
                    }),
                    EntryKind::Folder => match folder.path.child(&name) {
                        Ok(path) => {
                            let mut on_mac = folder.on_mac.clone();
                            on_mac.push(name);
                            waiting.push(PlannedFolder {
                                path,
                                on_mac,
                                ..PlannedFolder::default()
                            });
                        }
                        Err(_) => folder.problems.push(PullError::NameNotAllowed),
                    },
                }
            }
        }
        if listing.unreadable() > 0 {
            folder.problems.push(PullError::Unreadable {
                count: listing.unreadable(),
            });
        }
        Ok(())
    }

    /// Adds what this folder will need on the disk. Changes nothing there.
    /// `replaced` collects the files that will make room.
    fn add_space(
        &self,
        request: PullRequest<'_>,
        folder: &PlannedFolder,
        space: &mut Space,
        replaced: &mut HashSet<(u64, u64)>,
    ) -> Result<(), PullError> {
        let mut here = None;
        for name in &folder.on_mac {
            match here.as_ref().unwrap_or(request.into).subfolder(name) {
                Ok(Some(next)) => here = Some(next),
                Ok(None) => {
                    for file in &folder.files {
                        space.add(file.size, 0);
                    }
                    return Ok(());
                }
                // Nothing will be copied. The reason is reported later.
                Err(_) => return Ok(()),
            }
        }
        let here = here.as_ref().unwrap_or(request.into);
        for file in &folder.files {
            let Ok(path) = folder.path.child(&file.name) else {
                continue;
            };
            if request.on_conflict == OnConflict::Skip && here.has(&file.name).unwrap_or(true) {
                continue;
            }
            let mut freed = 0;
            if request.on_conflict == OnConflict::Replace {
                match here.replaceable(&file.name) {
                    // The second of two files with the same name is refused. If the
                    // old file has several names, these can be two of them, and then
                    // both are replaced.
                    Ok(Some(old)) if !replaced.insert(old.identity()) && !old.has_links() => {
                        continue;
                    }
                    Ok(Some(old)) => freed = old.space(),
                    Ok(None) => {}
                    Err(_) => continue,
                }
            }
            let source = Source::new(
                self.device(),
                request.storage,
                &path,
                file.size,
                file.modified,
            );
            let missing = file.size.saturating_sub(here.unfinished(&source)?);
            space.add(missing, freed);
        }
        Ok(())
    }

    /// After an error, returns why nothing else can be read, if that is the case.
    ///
    /// A locked phone may just refuse access to a file. One that hangs would make
    /// every other file wait for a timeout. So after any device error the phone has
    /// to show once that it still answers.
    async fn check_answers(&self, error: &PullError) -> Result<(), PullError> {
        if error.ends_everything() {
            return Err(error.clone());
        }
        if matches!(error, PullError::Device(_)) {
            self.storages().await?;
        }
        Ok(())
    }

    /// Finds an item and asks the device what it is right now.
    async fn find(
        self: &Arc<Self>,
        storage: StorageId,
        folder: &DevicePath,
        name: &str,
    ) -> Result<(ObjectId, Entry), PullError> {
        let found = async {
            let folder = self.find_folder(storage, folder).await?;
            let object = self.locate(folder, name).await?.object;
            let entry = self.connection().child(storage, folder.1, object);
            match self.request(entry).await? {
                Some(entry) if entry.name == name => Ok((object, entry)),
                _ => Err(Error::Changed),
            }
        };
        let found = found.await;
        if matches!(found, Err(Error::NotFound | Error::AccessDenied)) {
            // A phone that was locked in the meantime may answer like this too.
            self.storages().await?;
        }
        Ok(found?)
    }
}

/// A folder on the device and the files directly in it.
struct PlannedFolder {
    path: DevicePath,
    /// The names that lead to its copy.
    on_mac: Vec<String>,
    files: Vec<PlannedFile>,
    /// Why some of its contents are missing here.
    problems: Vec<PullError>,
}

impl Default for PlannedFolder {
    fn default() -> Self {
        Self {
            path: DevicePath::top(),
            on_mac: Vec::new(),
            files: Vec::new(),
            problems: Vec::new(),
        }
    }
}

struct PlannedFile {
    name: String,
    size: u64,
    modified: Option<DateTime>,
}

/// A running copy.
struct Run<'a> {
    session: &'a Arc<Session>,
    request: PullRequest<'a>,
    stop: &'a Stop,
    meter: Meter<'a>,
    /// Which folder on the device each folder on the Mac was used for.
    used: HashMap<(u64, u64), DevicePath>,
    /// The copies made so far. Replacing one of them would lose a file. The disk
    /// decides which names mean the same file, because every one does it differently.
    written: HashSet<(u64, u64)>,
    /// The empty ones with their folders. exFAT and FAT32 number an empty file anew
    /// each time.
    written_empty: Vec<((u64, u64), String)>,
    /// Why nothing else can be copied.
    ended: Option<PullError>,
}

impl Run<'_> {
    async fn pull_folder(&mut self, folder: PlannedFolder, report: &mut PullReport) {
        let PlannedFolder {
            path,
            on_mac,
            files,
            mut problems,
        } = folder;
        let into = match self.ended.clone() {
            Some(error) => Err(error),
            None => self.open_mac_folder(&path, &on_mac),
        };
        // Reported for the folder too, because it may have no files.
        problems.extend(into.as_ref().err().cloned());
        for reason in problems {
            report.incomplete_folders.push(IncompleteFolder {
                folder: path.clone(),
                reason,
            });
        }

        for file in files {
            self.meter.start_file(file.size);
            let mut result = match (&into, &self.ended) {
                (_, Some(error)) | (Err(error), None) => Err(error.clone()),
                (Ok(into), None) => {
                    let into = into.as_ref().unwrap_or(self.request.into);
                    self.pull_file(into, &path, &file).await
                }
            };
            if self.ended.is_none()
                && let Err(error) = &result
                && let Err(reason) = self.session.check_answers(error).await
            {
                self.ended = Some(reason.clone());
                result = Err(reason);
            }
            self.meter.end_file();
            report.files.push(PulledFile {
                folder: path.clone(),
                name: file.name,
                result: match result {
                    Ok(Some(copy)) => FileResult::Complete(copy),
                    Ok(None) => FileResult::Skipped,
                    Err(error) => FileResult::NotCopied(error),
                },
            });
        }
    }

    /// Opens the folder for the copies, and creates it if necessary. `None` is the
    /// folder of the request itself.
    fn open_mac_folder(
        &mut self,
        path: &DevicePath,
        names: &[String],
    ) -> Result<Option<MacFolder>, PullError> {
        let mut folder: Option<MacFolder> = None;
        for name in names {
            let parent = folder.as_ref().unwrap_or(self.request.into);
            folder = Some(parent.make_subfolder(name)?);
        }
        // To a Mac, "Photos" and "photos" are usually the same folder.
        let identity = folder.as_ref().unwrap_or(self.request.into).identity()?;
        if self.used.entry(identity).or_insert_with(|| path.clone()) != path {
            return Err(PullError::NameTaken);
        }
        Ok(folder)
    }

    /// Copies one file. `None` means that it was skipped.
    async fn pull_file(
        &mut self,
        into: &MacFolder,
        folder: &DevicePath,
        planned: &PlannedFile,
    ) -> Result<Option<VerifiedCopy>, PullError> {
        self.stop.check()?;
        let PullRequest {
            storage,
            on_conflict,
            ..
        } = self.request;
        let name = &planned.name;
        let path = folder.child(name).map_err(|_| PullError::NameNotAllowed)?;
        let mut old = None;
        match on_conflict {
            OnConflict::Skip if into.has(name)? => return Ok(None),
            OnConflict::Replace => {
                old = into.replaceable(name)?;
                if old.is_some_and(|old| self.is_ours(into, name, &old)) {
                    return Err(PullError::NameTaken);
                }
            }
            _ => {}
        }

        let (object, entry) = self.session.find(storage, folder, name).await?;
        let EntryKind::File { size } = entry.kind else {
            return Err(Error::Changed.into());
        };
        let modified = entry.modified;
        let source = Source::new(self.session.device(), storage, &path, size, modified);
        let mut partial = into.partial(source, old.as_ref())?;
        check_space(into, size.saturating_sub(partial.len()))?;

        let received = self.receive(object, size, modified, &mut partial).await;
        let received = match received {
            Ok(()) => self.check_unchanged(folder, name, object, &entry).await,
            error => error,
        };
        if let Err(error) = received {
            if error.spoils_partial() {
                partial.remove();
            }
            return Err(error);
        }
        let copy = partial.finish(name, size, modified, on_conflict)?;
        if let Some(copy) = &copy {
            self.written.insert(copy.identity);
            if size == 0 {
                let name = copy.name.clone();
                self.written_empty.push((into.identity()?, name));
            }
        }
        Ok(copy.map(|copy| VerifiedCopy {
            storage,
            object,
            path,
            size,
            modified,
            copy,
        }))
    }

    /// Whether the file that `name` stands for was copied just now.
    fn is_ours(&self, into: &MacFolder, name: &str, old: &Replaceable) -> bool {
        if self.written.contains(&old.identity()) {
            return true;
        }
        let Ok(folder) = into.identity() else {
            return true;
        };
        let mut empty = self.written_empty.iter().filter(|_| old.is_empty());
        empty.any(|(parent, copy)| {
            // In doubt, nothing is replaced.
            *parent == folder && into.is_same(name, copy).unwrap_or(true)
        })
    }

    /// Reads what is missing from `partial`.
    async fn receive(
        &mut self,
        object: ObjectId,
        size: u64,
        modified: Option<DateTime>,
        partial: &mut Partial<'_>,
    ) -> Result<(), PullError> {
        // The last bytes are read again and compared. A date tells only seconds, and
        // two phones can have the same serial number.
        let expected = partial.tail(OVERLAP)?;
        if !expected.is_empty() {
            let from = partial.len() - expected.len() as u64;
            if let Some(mut contents) = self.open(object, size, modified, from).await? {
                let received = self
                    .receive_from(&mut *contents, size, partial, &expected)
                    .await;
                let ended = self.end(&mut *contents, received).await?;
                if ended == Received::All {
                    return Ok(());
                }
            }
            partial.restart()?;
        }
        let contents = self.open(object, size, modified, 0).await?;
        let mut contents = contents.ok_or_else(|| Error::Device {
            detail: "the device can't read this file".into(),
        })?;
        let received = self.receive_from(&mut *contents, size, partial, &[]).await;
        self.end(&mut *contents, received).await?;
        Ok(())
    }

    async fn open(
        &mut self,
        object: ObjectId,
        size: u64,
        modified: Option<DateTime>,
        from: u64,
    ) -> Result<Option<Box<dyn Contents>>, PullError> {
        let connection = self.session.connection();
        let contents = connection.read(self.request.storage, object, size, from);
        let mut contents = self.session.request(contents).await?;
        if let Some(contents) = &mut contents
            && (contents.size() != size || contents.modified() != modified)
        {
            return self
                .end(&mut **contents, Err(Error::Changed.into()))
                .await
                .map(|_| None);
        }
        Ok(contents)
    }

    /// Frees the device if the reading ended early.
    async fn end(
        &mut self,
        contents: &mut dyn Contents,
        received: Result<Received, PullError>,
    ) -> Result<Received, PullError> {
        let stopped = self.session.request(contents.stop()).await;
        let received = received?;
        // An unfinished comparison has to continue with another request.
        stopped?;
        Ok(received)
    }

    /// Writes everything that `contents` returns. The first bytes have to be the
    /// `expected` ones, which are there already.
    async fn receive_from(
        &mut self,
        contents: &mut dyn Contents,
        size: u64,
        partial: &mut Partial<'_>,
        mut expected: &[u8],
    ) -> Result<Received, PullError> {
        loop {
            self.stop.check()?;
            let chunk = async { contents.next().await.transpose() };
            let Some(chunk) = self.session.request(chunk).await? else {
                break;
            };
            let (known, new) = chunk.split_at(chunk.len().min(expected.len()));
            let (compared, rest) = expected.split_at(known.len());
            if known != compared {
                return Ok(Received::SomethingElse);
            }
            expected = rest;
            if partial.len() + new.len() as u64 > size {
                return Err(PullError::WrongSize {
                    expected: size,
                    actual: partial.len() + new.len() as u64,
                });
            }
            partial.write(new)?;
            self.meter.advance(partial.len());
        }
        if !expected.is_empty() {
            return Ok(Received::SomethingElse);
        }
        if partial.len() != size {
            return Err(PullError::WrongSize {
                expected: size,
                actual: partial.len(),
            });
        }
        Ok(Received::All)
    }

    /// Makes sure that the file wasn't changed or replaced while it was read.
    async fn check_unchanged(
        &mut self,
        folder: &DevicePath,
        name: &str,
        object: ObjectId,
        before: &Entry,
    ) -> Result<(), PullError> {
        let now = self
            .session
            .find(self.request.storage, folder, name)
            .await?;
        if now != (object, before.clone()) {
            return Err(Error::Changed.into());
        }
        Ok(())
    }
}

/// Works out how much free space a copy needs. Files are copied one after the other,
/// so one that is replaced makes room for the next.
#[derive(Default)]
pub(crate) struct Space {
    /// Bytes added so far. Less than 0 if more were freed.
    used: i128,
    peak: i128,
}

impl Space {
    /// Counts a file of `new` bytes, after which `freed` bytes are deleted.
    pub(crate) fn add(&mut self, new: u64, freed: u64) {
        self.used += i128::from(new);
        self.peak = self.peak.max(self.used);
        self.used -= i128::from(freed);
    }

    /// The most that is needed at any time.
    pub(crate) fn needed(&self) -> u64 {
        u64::try_from(self.peak).unwrap_or(u64::MAX)
    }
}

/// Adds up what is done, and reports it from time to time.
pub(crate) struct Meter<'a> {
    report: &'a mut (dyn FnMut(Progress) + Send),
    /// When progress was last reported.
    reported: Option<Instant>,
    state: Progress,
    /// What `state.bytes` was before the current file.
    file_start: u64,
    /// What `state.bytes` will be after the current file.
    file_end: u64,
}

impl<'a> Meter<'a> {
    /// `sizes` are those of all files.
    pub(crate) fn new(
        report: &'a mut (dyn FnMut(Progress) + Send),
        sizes: impl Iterator<Item = u64>,
    ) -> Self {
        let (total_files, total_bytes) = sizes.fold((0, 0_u64), |(files, bytes), size| {
            (files + 1, bytes.saturating_add(size))
        });
        Self {
            report,
            reported: None,
            state: Progress {
                bytes: 0,
                total_bytes,
                files: 0,
                total_files,
            },
            file_start: 0,
            file_end: 0,
        }
    }

    /// Starts a file that was counted with this size.
    pub(crate) fn start_file(&mut self, size: u64) {
        self.file_start = self.state.bytes;
        self.file_end = self.file_start.saturating_add(size);
    }

    /// Notes how many bytes of the current file are done.
    pub(crate) fn advance(&mut self, done: u64) {
        // The file may have grown since the total was added up.
        self.state.bytes = self.file_start.saturating_add(done).min(self.file_end);
        self.report_if_due();
    }

    /// Ends the current file, whatever became of it.
    pub(crate) fn end_file(&mut self) {
        self.state.files += 1;
        self.state.bytes = self.file_end;
        self.report_if_due();
    }

    pub(crate) fn finish(&mut self) {
        (self.report)(self.state);
    }

    fn report_if_due(&mut self) {
        let is_due = self
            .reported
            .is_none_or(|last| last.elapsed() >= PROGRESS_INTERVAL);
        if is_due {
            self.reported = Some(Instant::now());
            (self.report)(self.state);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Received {
    All,
    /// The bytes that are here already aren't the file's.
    SomethingElse,
}

fn check_space(folder: &MacFolder, needed: u64) -> Result<(), PullError> {
    let available = folder.free()?;
    if needed > available {
        return Err(PullError::NotEnoughSpace { needed, available });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
