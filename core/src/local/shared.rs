// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a paired Mac needs of the phone's files, with the reasons that the messages have.
//!
//! Nothing here asks whether the Mac may do it. [`PhoneServer`](crate::PhoneServer) does.

use std::time::{Duration, Instant};

use ferry_messages::{Date, Folder, Item as Entry, ItemKind, Name, Object, Problem};

use super::{
    Arc, AtFlags, CString, Deleting, Errno, Error, File, FileExt, FileType, Item, Local,
    LocalItems, LocalUpload, Look, Mode, OFlags, ObjectId, OsStr, OwnedFd, PathBuf, Seek, SeekFrom,
    Stat, Stop, StorageId, SystemTime, TimeZone, Timestamp, TreeCheck, flush, from_errno, from_io,
    identity, is_settled, lasting_hash, offset, rename, revision, size, stat_at, zone,
};

/// Something in a folder.
pub(crate) enum Found {
    Item(Entry),
    /// It can't be read, or its name can't be sent.
    Unreadable,
}

/// A folder that is read bit by bit.
pub(crate) struct FolderItems {
    items: LocalItems,
    start: Mark,
}

/// To notice that something was added, removed or renamed in a folder.
struct Mark {
    /// `None` if the folder had been changed right before, so another change could go unnoticed.
    revision: Option<u64>,
    count: usize,
    /// Of all names, in any order.
    sum: u64,
}

impl Mark {
    fn new(stat: &Stat, names: &[CString]) -> Self {
        let hashes = names.iter().map(|name| lasting_hash(name.as_bytes()));
        Self {
            revision: is_settled(stat).then(|| revision(stat)),
            count: names.len(),
            sum: hashes.fold(0, u64::wrapping_add),
        }
    }
}

impl FolderItems {
    pub(crate) fn next(&mut self) -> Option<Result<Found, Problem>> {
        let item = match self.items.next_item()? {
            Ok(item) => item,
            Err(error) => return Some(Err(problem(&error))),
        };
        let (Item::Known(id, entry), Some(stat)) = item else {
            return Some(Ok(Found::Unreadable));
        };
        let found = found(id, entry.name, &stat, &self.items.zone);
        Some(Ok(found.map_or(Found::Unreadable, Found::Item)))
    }

    /// How many names were in the folder at the start.
    pub(crate) fn count(&self) -> usize {
        self.start.count
    }

    /// Whether other names are in the folder now than at the start.
    pub(crate) fn has_changed(&self) -> bool {
        let (storage, folder) = (self.items.storage, self.items.folder);
        let now = self.items.shared.open_folder(storage, folder);
        let now = now.ok().and_then(|open| rustix::fs::fstat(&open).ok());
        if now.is_some_and(|now| self.start.revision == Some(revision(&now))) {
            return false;
        }
        let Ok((stat, names)) = self.items.shared.names(storage, folder) else {
            return true;
        };
        let now = Mark::new(&stat, &names);
        (now.count, now.sum) != (self.start.count, self.start.sum)
    }
}

/// `None` if it is neither a file nor a folder, or has a name that can't be sent.
fn found(id: ObjectId, name: String, stat: &Stat, zone: &TimeZone) -> Option<Entry> {
    Some(Entry {
        object: id.0,
        name: Name::new(name)?,
        kind: match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile => ItemKind::File {
                size: size(stat),
                revision: revision(stat),
            },
            FileType::Directory => ItemKind::Folder,
            _ => return None,
        },
        modified: sent_date(stat, zone),
    })
}

#[allow(
    clippy::unnecessary_cast,
    clippy::cast_lossless,
    reason = "the types depend on the system"
)]
fn sent_date(stat: &Stat, zone: &TimeZone) -> Option<Date> {
    let time = Timestamp::from_second(stat.st_mtime as i64).ok()?;
    let minutes = i16::try_from(offset(time, zone) / 60).ok()?;
    Date::new(time.as_second(), minutes)
}

fn received_date(date: Date) -> Option<SystemTime> {
    let time = Timestamp::from_second(date.seconds()).ok()?;
    SystemTime::try_from(time).ok()
}

fn is_file(stat: &Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
}

/// Why a storage, a folder or an item can't be used.
fn problem(error: &Error) -> Problem {
    match error {
        // Only the top folder of a storage gives this.
        Error::NotFound => Problem::StorageGone,
        Error::AccessDenied => Problem::Denied,
        Error::NotAllowed => Problem::NotShared,
        Error::Changed => Problem::Changed,
        Error::InvalidPath => Problem::BadName,
        _ => Problem::Other,
    }
}

/// Why a change wasn't made.
fn refusal(error: Errno) -> Problem {
    match error {
        Errno::EXIST => Problem::Taken,
        Errno::NOTEMPTY => Problem::NotEmpty,
        Errno::NOSPC | Errno::DQUOT => Problem::Full,
        Errno::FBIG => Problem::FileTooLarge,
        // The names from the Mac are the only thing that could be wrong here.
        Errno::INVAL | Errno::NAMETOOLONG | Errno::ILSEQ => Problem::BadName,
        Errno::XDEV => Problem::Unsupported,
        Errno::NODEV | Errno::NXIO => Problem::StorageGone,
        error => problem(&from_errno(error)),
    }
}

/// Why a folder can't be deleted completely, so that all of it stays.
fn check_problem(error: Errno) -> Problem {
    match refusal(error) {
        Problem::Changed => Problem::Changed,
        _ => Problem::Denied,
    }
}

/// A file that is open for reading a part of it.
pub(crate) struct OpenFile {
    file: File,
    stat: Stat,
}

impl OpenFile {
    pub(crate) fn size(&self) -> u64 {
        size(&self.stat)
    }

    pub(crate) fn modified(&self) -> Option<Date> {
        sent_date(&self.stat, &zone())
    }

    pub(crate) fn revision(&self) -> u64 {
        revision(&self.stat)
    }

    pub(crate) fn just_changed(&self) -> bool {
        !is_settled(&self.stat)
    }

    /// Fills the buffer.
    pub(crate) fn read(&self, from: u64, buffer: &mut [u8]) -> Result<(), Problem> {
        self.file.read_exact_at(buffer, from).map_err(|error| {
            if error.kind() == std::io::ErrorKind::UnexpectedEof {
                Problem::Changed
            } else {
                problem(&from_io(&error))
            }
        })
    }

    /// Whether nobody has changed it since it was opened.
    pub(crate) fn is_same(&self) -> bool {
        rustix::fs::fstat(&self.file).is_ok_and(|now| revision(&now) == self.revision())
    }
}

/// A file that a Mac is sending. If this is dropped, what has arrived is deleted.
pub(crate) struct SharedUpload(LocalUpload);

impl SharedUpload {
    /// Never pass more than the promised size.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), Problem> {
        self.0.put(bytes).map_err(refusal)
    }

    /// Everything has arrived. Returns the ID of the file once it is safe.
    pub(crate) fn finish(&mut self) -> Result<u64, Problem> {
        self.0.complete().map(|id| id.0).map_err(refusal)
    }

    /// Which file it is, so that it is recognised after a restart.
    pub(crate) fn traits(&self) -> Option<Traits> {
        rustix::fs::fstat(&self.0.file)
            .ok()
            .map(|stat| traits(&stat))
    }

    /// Leaves on the phone what has arrived.
    pub(crate) fn keep(mut self) -> Left {
        self.0.is_kept = true;
        let _ = flush(&self.0.file);
        self.close()
    }

    /// Deletes what has arrived, if that is possible.
    pub(crate) fn delete(self) -> Left {
        let id = self.0.id();
        let shared = Arc::clone(&self.0.shared);
        let left = self.close();
        if matches!(left, Left::Nothing) {
            shared.known().forget(id);
        }
        left
    }

    /// Looks for the file again after it was closed, because some storages set the date only then.
    /// Never tells about another file that has its place by now.
    fn close(self) -> Left {
        let upload = self.0;
        let (shared, storage) = (Arc::clone(&upload.shared), upload.storage);
        let (folder, name) = (upload.folder, upload.name.clone());
        let ours = rustix::fs::fstat(&upload.file);
        let id = upload.id();
        drop(upload);
        let Ok(ours) = ours else {
            return Left::Unknown;
        };
        match shared.look(storage, folder, &name, &ours) {
            Look::There(stat) => Left::File(id.0, traits(&stat)),
            Look::Gone => Left::Nothing,
            Look::Unknown => Left::Unknown,
        }
    }
}

/// What is left on the phone of a file that wasn't sent completely.
pub(crate) enum Left {
    /// With its ID.
    File(u64, Traits),
    Nothing,
    /// The storage is gone for now, so nobody can tell.
    Unknown,
}

/// What tells a file from others, also after a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Traits {
    /// Its device and its number there. Some storages give out other ones after a restart.
    pub(crate) identity: (u64, u64),
    pub(crate) size: u64,
    pub(crate) revision: u64,
}

#[allow(
    clippy::unnecessary_cast,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    reason = "the types depend on the system"
)]
fn traits(stat: &Stat) -> Traits {
    Traits {
        identity: (stat.st_dev as u64, stat.st_ino as u64),
        size: size(stat),
        revision: revision(stat),
    }
}

fn place(folder: Folder) -> (StorageId, Option<ObjectId>) {
    (StorageId(folder.storage), folder.folder.map(ObjectId))
}

fn item(object: Object) -> (StorageId, ObjectId) {
    (StorageId(object.storage), ObjectId(object.object))
}

/// A folder that is being deleted, a bit at a time.
#[derive(Debug)]
pub(crate) struct Unfinished {
    object: Object,
    /// Which one it is on the disk.
    identity: (u64, u64),
    /// As long as this is here, nothing is deleted.
    check: Option<TreeCheck>,
    pub(crate) is_any_gone: bool,
}

impl Unfinished {
    /// Why it doesn't go on.
    fn problem(&self, problem: Problem) -> Problem {
        if self.is_any_gone {
            Problem::PartlyDeleted
        } else {
            problem
        }
    }
}

/// Requests of a paired Mac.
impl Local {
    pub(crate) fn items(&self, folder: Folder) -> Result<FolderItems, Problem> {
        let (storage, inside) = place(folder);
        let names = self.0.names(storage, inside).map_err(|error| {
            let is_folder = inside.is_none_or(|id| self.is_folder(storage, id));
            self.kind_problem(&error, is_folder)
        });
        let (stat, names) = names?;
        Ok(FolderItems {
            start: Mark::new(&stat, &names),
            items: LocalItems::new(&self.0, (storage, inside), names),
        })
    }

    /// Something that isn't a file is a folder here, or it is gone.
    fn is_folder(&self, storage: StorageId, id: ObjectId) -> bool {
        let stat = self.stat(storage, id);
        stat.is_ok_and(|(_, _, stat)| !is_file(&stat))
    }

    #[allow(clippy::unused_self, reason = "it belongs to the requests")]
    fn kind_problem(&self, error: &Error, is_right_kind: bool) -> Problem {
        match problem(error) {
            Problem::Changed if !is_right_kind => Problem::WrongKind,
            problem => problem,
        }
    }

    fn stat(&self, storage: StorageId, id: ObjectId) -> Result<(OwnedFd, String, Stat), Problem> {
        let parent = self.0.open_parent(storage, id);
        let (parent, name) = parent.map_err(|error| problem(&error))?;
        let stat = stat_at(&parent, OsStr::new(&name)).map_err(refusal)?;
        Ok((parent, name, stat.ok_or(Problem::Changed)?))
    }

    /// The item, only if it is a file with this revision, if there is one.
    fn checked(
        &self,
        object: Object,
        expected: Option<u64>,
    ) -> Result<(OwnedFd, String, Stat), Problem> {
        let (storage, id) = item(object);
        let found = self.stat(storage, id)?;
        let stat = &found.2;
        let is_same = expected.is_none_or(|expected| is_file(stat) && revision(stat) == expected);
        is_same.then_some(found).ok_or(Problem::Changed)
    }

    /// The item, or `None` if it is in another folder now.
    pub(crate) fn item_in(&self, folder: Folder, id: u64) -> Result<Option<Entry>, Problem> {
        let ((storage, inside), id) = (place(folder), ObjectId(id));
        let parent = self.0.known().get(id).map(|item| item.parent);
        if parent.ok_or(Problem::Changed)? != inside {
            return Ok(None);
        }
        let (_, name, stat) = self.stat(storage, id)?;
        found(id, name, &stat, &zone())
            .map(Some)
            .ok_or(Problem::Changed)
    }

    /// Its name, as far as it is known.
    pub(crate) fn name_of(&self, object: Object) -> Option<String> {
        let (storage, id) = item(object);
        let known = self.0.known();
        let item = known.get(id).filter(|item| item.storage == storage);
        item.map(|item| item.name.clone())
    }

    pub(crate) fn open_shared(&self, file: Object) -> Result<OpenFile, Problem> {
        let (storage, id) = item(file);
        let opened = self.0.open_file(storage, id);
        let (file, stat) = opened.map_err(|error| {
            let is_folder = self
                .stat(storage, id)
                .is_ok_and(|(_, _, stat)| !is_file(&stat));
            self.kind_problem(&error, !is_folder)
        })?;
        Ok(OpenFile { file, stat })
    }

    /// Where Android finds the file, for its own functions.
    pub(crate) fn real_path(&self, file: Object) -> Option<PathBuf> {
        let (storage, id) = item(file);
        let path = self.0.known().path(storage, id)?;
        let roots = self.0.roots();
        let root = roots.iter().find(|root| root.storage.id == storage.0)?;
        Some(
            path.iter()
                .fold(root.storage.path.clone(), |path, name| path.join(name)),
        )
    }

    /// The names on the way to something that has this name in a folder.
    pub(crate) fn way_to(&self, folder: Folder, name: &str) -> Option<String> {
        let (storage, inside) = place(folder);
        let path = inside.map_or(Some(Vec::new()), |id| self.0.known().path(storage, id));
        let mut path = path?;
        path.push(name.to_owned());
        Some(path.join("/"))
    }

    /// The names on the way to an item.
    pub(crate) fn way_of(&self, object: Object) -> Option<String> {
        let (storage, id) = item(object);
        Some(self.0.known().path(storage, id)?.join("/"))
    }

    /// Fails unless it is a file with this revision.
    pub(crate) fn traits_of(&self, object: Object, revision: u64) -> Result<Traits, Problem> {
        let (_, _, stat) = self.checked(object, Some(revision))?;
        Ok(traits(&stat))
    }

    /// The item, in whatever folder it is.
    pub(crate) fn item(&self, object: Object) -> Result<Entry, Problem> {
        let (storage, id) = item(object);
        let (_, name, stat) = self.stat(storage, id)?;
        found(id, name, &stat, &zone()).ok_or(Problem::Changed)
    }

    pub(crate) fn is_there(&self, object: Object) -> bool {
        self.checked(object, None).is_ok()
    }

    pub(crate) fn new_folder(&self, folder: Folder, name: &Name) -> Result<(), Problem> {
        let (storage, inside) = place(folder);
        let parent = self.0.open_folder(storage, inside);
        let parent = parent.map_err(|error| problem(&error))?;
        rustix::fs::mkdirat(&parent, name.as_str(), Mode::from_raw_mode(0o777)).map_err(refusal)
    }

    /// Returns the new revision of a file.
    pub(crate) fn rename_shared(
        &self,
        object: Object,
        name: &Name,
        expected: Option<u64>,
    ) -> Result<Option<u64>, Problem> {
        let (parent, old, _) = self.checked(object, expected)?;
        rename((&parent, &old), (&parent, name.as_str())).map_err(refusal)?;
        let id = item(object).1;
        let mut known = self.0.known();
        let folder = known.get(id).and_then(|item| item.parent);
        known.set(id, folder, name.as_str());
        Ok(new_revision(&parent, name.as_str()))
    }

    /// Returns the new revision of a file.
    pub(crate) fn move_shared(
        &self,
        object: Object,
        to: Option<u64>,
        expected: Option<u64>,
    ) -> Result<Option<u64>, Problem> {
        let ((storage, id), to) = (item(object), to.map(ObjectId));
        let (parent, name, _) = self.checked(object, expected)?;
        let target = self.0.open_folder(storage, to);
        let target = target.map_err(|error| problem(&error))?;
        rename((&parent, &name), (&target, &name)).map_err(|error| match error {
            // A folder can't go into itself.
            Errno::INVAL => Problem::Unsupported,
            error => refusal(error),
        })?;
        self.0.known().set(id, to, &name);
        Ok(new_revision(&target, &name))
    }

    /// Deletes a file, or without a revision also a folder with everything in it. If that takes
    /// longer than `time`, it isn't done, and this returns what
    /// [`go_on_deleting`](Self::go_on_deleting) needs.
    pub(crate) fn delete_shared(
        &self,
        object: Object,
        expected: Option<u64>,
        time: Duration,
    ) -> Result<Option<Unfinished>, Problem> {
        let until = Instant::now() + time;
        let (parent, name, stat) = self.checked(object, expected)?;
        let name = OsStr::new(&name);
        if expected.is_some() {
            // This never deletes a folder.
            rustix::fs::unlinkat(&parent, name, AtFlags::empty()).map_err(refusal)?;
            self.0.known().forget(item(object).1);
            return Ok(None);
        }
        let is_folder = FileType::from_raw_mode(stat.st_mode) == FileType::Directory;
        let check = is_folder.then(|| TreeCheck::new(&parent, name));
        let this = Unfinished {
            object,
            identity: identity(&stat),
            check: check.transpose().map_err(check_problem)?,
            is_any_gone: false,
        };
        self.delete_part(this, &parent, name, until)
    }

    /// Checks or deletes the next part of a folder. Another folder can have its name by now. Then
    /// nothing is deleted: nobody has asked for that.
    pub(crate) fn go_on_deleting(
        &self,
        object: Object,
        begun: Unfinished,
        time: Duration,
    ) -> Result<Option<Unfinished>, Problem> {
        let until = Instant::now() + time;
        let checked = self.checked(object, None);
        let (parent, name, stat) = checked.map_err(|problem| begun.problem(problem))?;
        if (begun.object, begun.identity) != (object, identity(&stat)) {
            return Err(begun.problem(Problem::Changed));
        }
        self.delete_part(begun, &parent, OsStr::new(&name), until)
    }

    fn delete_part(
        &self,
        mut this: Unfinished,
        parent: &OwnedFd,
        name: &OsStr,
        until: Instant,
    ) -> Result<Option<Unfinished>, Problem> {
        // The Mac stops it by not asking again.
        let stop = Stop::new();
        if let Some(check) = &mut this.check {
            let is_checked = check.go_on(parent, name, Some(until), &stop);
            if is_checked.map_err(check_problem)? {
                this.check = None;
            }
            // Before the first item goes, the person may have stopped it, on either side.
            if Instant::now() >= until || this.check.is_some() {
                return Ok(Some(this));
            }
        }
        let mut deleting = Deleting {
            expected: this.identity,
            stop: &stop,
            until: Some(until),
            has_begun: false,
        };
        let result = deleting.delete(parent, name, 0);
        this.is_any_gone |= deleting.has_begun;
        match result {
            Ok(()) => {
                self.0.known().forget(item(this.object).1);
                Ok(None)
            }
            Err(Errno::CANCELED) => Ok(Some(this)),
            Err(error) => Err(this.problem(refusal(error))),
        }
    }

    pub(crate) fn delete_empty_shared(&self, object: Object) -> Result<(), Problem> {
        let (parent, name, stat) = self.checked(object, None)?;
        if is_file(&stat) {
            return Err(Problem::WrongKind);
        }
        rustix::fs::unlinkat(&parent, &*name, AtFlags::REMOVEDIR).map_err(|error| match error {
            // Other systems say this instead.
            Errno::EXIST => Problem::NotEmpty,
            error => refusal(error),
        })?;
        self.0.known().forget(item(object).1);
        Ok(())
    }

    /// Creates a file. Never replaces anything.
    pub(crate) fn begin(
        &self,
        folder: Folder,
        name: &Name,
        modified: Option<Date>,
    ) -> Result<SharedUpload, Problem> {
        let (storage, inside) = place(folder);
        let parent = self.0.open_folder(storage, inside);
        let parent = parent.map_err(|error| problem(&error))?;
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = Mode::from_raw_mode(0o666);
        let file = rustix::fs::openat(&parent, name.as_str(), flags, mode).map_err(refusal)?;
        Ok(SharedUpload(LocalUpload {
            shared: Arc::clone(&self.0),
            storage,
            folder: inside,
            parent,
            name: name.as_str().to_owned(),
            file: File::from(file),
            // The order of the messages is checked elsewhere.
            size: u64::MAX,
            sent: 0,
            modified: modified.and_then(received_date),
            is_kept: false,
        }))
    }

    /// Goes on with a file that is still the one with this revision, from this byte.
    pub(crate) fn go_on(
        &self,
        object: Object,
        expected: u64,
        from: u64,
        modified: Option<Date>,
    ) -> Result<SharedUpload, Problem> {
        let (storage, id) = item(object);
        let (parent, name) = self
            .0
            .open_parent(storage, id)
            .map_err(|error| problem(&error))?;
        let flags = OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = rustix::fs::openat(&parent, &*name, flags, Mode::empty()).map_err(refusal)?;
        let stat = rustix::fs::fstat(&file).map_err(refusal)?;
        // A file with a second name is somebody else's too.
        let is_same = is_file(&stat) && stat.st_nlink == 1 && revision(&stat) == expected;
        if !is_same || super::size(&stat) < from {
            return Err(Problem::Changed);
        }
        let mut file = File::from(file);
        let is_cut = file
            .set_len(from)
            .and_then(|()| file.seek(SeekFrom::Start(from)));
        is_cut.map_err(|error| problem(&from_io(&error)))?;
        let folder = self.0.known().get(id).and_then(|item| item.parent);
        Ok(SharedUpload(LocalUpload {
            shared: Arc::clone(&self.0),
            storage,
            folder,
            parent,
            name,
            file,
            size: u64::MAX,
            sent: from,
            modified: modified.and_then(received_date),
            is_kept: false,
        }))
    }
}

fn new_revision(folder: &OwnedFd, name: &str) -> Option<u64> {
    let stat = stat_at(folder, OsStr::new(name)).ok().flatten()?;
    is_file(&stat).then(|| revision(&stat))
}
