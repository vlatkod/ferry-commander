// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! All transfers, what has become of them, and what comes next. Nothing here waits,
//! except for the disk when something is saved.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::error::End;
use super::journal::{Journal, Loaded};
use super::pace::Pace;
use super::record::{OriginalIs, Record, Saved, SavedFile, SavedImport, SavedState, Unfinished};
use super::state::{Event, after};
use super::{
    AddError, CopiedFile, FailedFile, KeptOriginal, MAX_DETAILS, NewImport, NewOperation,
    OperationId, QuestionId, QueueApp, QueueLeftover, QueueSnapshot, Route, Transfer,
    TransferError, TransferId, TransferOutcome, TransferState,
};
use crate::follow::{Mark, Space, Survey, Temporary, Version};
use crate::guard::{Answer, DeviceCopy, Findings, Ledger, MacCopy, StorageKey};
use crate::import::{Photo, Place};
use crate::name::fold;
use crate::{
    DateTime, DeviceId, DevicePath, DeviceSnapshot, DeviceStatus, Direction, EntryKind, ImportItem,
    ImportPlan, KeptReason, LeftoverKind, MacProgress, OnConflict, Progress, Shares, Stop, Storage,
    StorageId,
};

/// So many transfers are prepared at once.
const BATCH: usize = 256;

/// After so many attempts in a row that achieved nothing, a transfer fails instead of
/// starting again whenever the device is back.
const MAX_ATTEMPTS: u32 = 5;

pub(super) struct Board {
    /// `None` once the queue has ended.
    journal: Option<Journal>,
    pub(super) ledger: Arc<Ledger>,
    /// See [`QueueOptions::passage`](super::QueueOptions::passage).
    passage: Option<PathBuf>,
    /// By ID, which is also the order. Those of one operation follow each other.
    entries: BTreeMap<u64, Entry>,
    next_id: u64,
    /// The devices of all entries.
    devices: HashSet<DeviceId>,
    links: HashMap<DeviceId, Link>,
    /// The devices that have a thread now.
    workers: HashSet<DeviceId>,
    running: BTreeSet<u64>,
    /// Those with transfers that belong to another one as soon as their thread is done.
    leaving: HashSet<DeviceId>,
    /// The paired phones that count as one with a cable.
    same: HashMap<DeviceId, DeviceId>,
    /// Operations that have copied something since the start. A new question doesn't
    /// hold up the rest of these.
    begun: HashSet<u64>,
    /// That of the latest snapshot.
    revision: u64,
    is_changed: bool,
    is_unsaved: bool,
    is_quitting: bool,
    /// How long a device is left alone after its first problem.
    rest: Duration,
}

struct Entry {
    saved: Saved,
    /// The finished files by [`Version::path`].
    files: HashMap<String, SavedFile>,
    /// The files that the latest question was about.
    question: Option<Arc<Answer>>,
    state: TransferState,
    revision: u64,
    /// Set while a worker looks at it, before it has its turn.
    preparing: Option<Stop>,
    /// What it will need. Known before it has its turn.
    prepared: Option<(Space, Target)>,
    run: Option<Running>,
    bytes: u64,
    files_done: usize,
    speed: Option<(u64, Duration)>,
    /// Its unfinished copies should be removed. Not tried again and again.
    is_cleaning_due: bool,
    /// Attempts in a row that achieved nothing.
    attempts: u32,
}

struct Running {
    stop: Stop,
    wish: Option<Wish>,
    cell: Cell,
    pace: Pace,
    /// The bytes transferred so far.
    transferred: u64,
    files_before: usize,
}

/// How a running copy reports its progress, without waiting for anything.
pub(super) type Cell = Arc<Mutex<Option<Progress>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wish {
    Pause,
    Cancel,
}

/// Where the space is needed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Target {
    /// The number of the file system.
    Mac(u64),
    Device(DeviceId, StorageId),
}

/// What the queue knows about a device.
#[derive(Default)]
struct Link {
    name: Option<String>,
    status: LinkStatus,
    connections: u64,
    checks: u64,
    block: Option<Block>,
    /// Until when the device is left alone, and what its transfers were told.
    rest: Option<(Instant, Event)>,
    /// What was shared when it could be used the last time, if that is still so.
    was_ready: Option<Shares>,
    shares: Shares,
    /// A paired phone counts as this one.
    has_two_ways: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum LinkStatus {
    #[default]
    Away,
    Locked,
    Ready,
}

/// A copy has found out about a problem before the watch. Until that knows it too, its
/// status is out of date.
#[derive(Clone, Copy)]
pub(super) enum Block {
    /// The connection with this number is broken.
    Connection(u64),
    /// Locked until this check says otherwise.
    Locked(u64),
}

pub(super) enum Task {
    /// Removes unfinished copies.
    Clean(Job),
    /// Finds out what these need and whether names are taken.
    Prepare(Vec<Job>),
    Run(Job),
}

/// What a worker has to know about a transfer.
#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
#[derive(Clone)]
pub(super) struct Job {
    pub(super) id: u64,
    pub(super) device_name: Option<String>,
    pub(super) storage: Storage,
    pub(super) route: Arc<Route>,
    /// The chosen folder, if this imports a photo.
    pub(super) import: Option<PathBuf>,
    /// The ID of the connection that this was added for.
    pub(super) own: DeviceId,
    pub(super) moves: bool,
    pub(super) decision: Option<OnConflict>,
    /// The files that the decision is about.
    pub(super) answer: Arc<Answer>,
    /// The user said "Replace" before there was a question, and nobody has looked yet.
    pub(super) is_first_look: bool,
    pub(super) unfinished: Vec<Unfinished>,
    pub(super) is_emptied: bool,
    /// Nothing will continue its unfinished copies.
    pub(super) is_over: bool,
    /// The finished files by [`Version::path`].
    pub(super) files: HashMap<String, Version>,
    pub(super) stop: Stop,
    pub(super) cell: Cell,
}

/// What a worker has found out in advance.
pub(super) struct Prepared {
    pub(super) survey: Survey,
    pub(super) total: (usize, u64),
    pub(super) target: Target,
    /// Free bytes there.
    pub(super) free: u64,
    pub(super) findings: Findings,
}

impl Entry {
    fn new(saved: Saved, state: TransferState) -> Self {
        Self {
            files: HashMap::new(),
            question: None,
            state,
            revision: 0,
            preparing: None,
            prepared: None,
            run: None,
            bytes: 0,
            files_done: 0,
            speed: None,
            is_cleaning_due: !saved.unfinished.is_empty(),
            attempts: 0,
            saved,
        }
    }

    fn outcome(&mut self) -> &mut TransferOutcome {
        Arc::make_mut(&mut self.saved.outcome)
    }

    fn record(&self) -> Record {
        let wish = self.run.as_ref().and_then(|run| run.wish);
        Record::Transfer(Box::new(Saved {
            state: match wish {
                Some(Wish::Pause) => SavedState::Paused,
                Some(Wish::Cancel) => SavedState::Canceled,
                None => self.state.into(),
            },
            ..self.saved.clone()
        }))
    }

    /// Notes a file that was copied, or what became of its original.
    fn add_file(&mut self, file: SavedFile) {
        let path = file.original.path.clone();
        // After a crash, even the file that was replaced can be left.
        let unfinished = &mut self.saved.unfinished;
        unfinished.retain(|copy| copy.original.path != path || copy.is_repeated);
        let kept = match file.original_is {
            OriginalIs::Kept(reason) => Some(reason),
            _ => None,
        };
        let old = self.files.insert(path.clone(), file);
        let outcome = self.outcome();
        match old.map(|old| old.original_is) {
            None => outcome.copied += 1,
            Some(OriginalIs::Kept(_)) => {
                outcome.kept = outcome.kept.saturating_sub(1);
                outcome.kept_originals.retain(|kept| kept.path != path);
            }
            Some(_) => {}
        }
        if let Some(reason) = kept {
            outcome.add_kept(path, reason);
        }
    }

    /// Forgets what the last attempt has reported, but not what it has done.
    fn start_outcome_again(&mut self) {
        let mut outcome = TransferOutcome {
            copied: self.files.len(),
            leftovers: std::mem::take(&mut self.outcome().leftovers),
            ..TransferOutcome::default()
        };
        for (path, file) in &self.files {
            if let OriginalIs::Kept(reason) = file.original_is {
                outcome.add_kept(path.clone(), reason);
            }
        }
        *self.outcome() = outcome;
    }

    /// Whether unfinished copies should be removed now.
    fn wants_cleaning(&self, is_usable: bool) -> bool {
        let is_over = self.is_over();
        self.is_cleaning_due
            && self.run.is_none()
            && self
                .saved
                .unfinished
                .iter()
                .any(|copy| match copy.temporary {
                    // On the Mac, the next attempt continues them.
                    Temporary::Mac { .. } => is_over,
                    Temporary::Device { .. } => is_usable,
                })
    }

    /// What is noted already does no harm.
    fn remember_files(&self, ledger: &Ledger) {
        if !self.saved.is_forgotten {
            for file in self.files.values() {
                remember(ledger, &self.saved, file);
            }
        }
    }

    fn job(&self) -> Job {
        let files = self.files.iter();
        Job {
            id: self.saved.id,
            device_name: self.saved.device_name.clone(),
            storage: self.saved.storage.clone(),
            import: self.saved.import.as_ref().map(|i| i.chosen.clone()),
            own: self.saved.own().clone(),
            route: Arc::clone(&self.saved.route),
            moves: self.saved.moves,
            decision: self.saved.decision,
            answer: self.question.clone().unwrap_or_default(),
            is_first_look: self.is_first_look(),
            unfinished: self.saved.unfinished.clone(),
            is_emptied: self.saved.is_emptied,
            is_over: self.is_over(),
            files: files
                .map(|(path, file)| (path.clone(), file.original.clone()))
                .collect(),
            stop: Stop::new(),
            cell: Cell::default(),
        }
    }

    /// The next answer has to be about the files that are in the way then. "Replace" is asked
    /// about even if it was said in advance.
    fn forget_answer(&mut self) {
        self.question = None;
        self.saved.asks |= self.saved.decision == Some(OnConflict::Replace);
        if self.saved.asks {
            self.saved.decision = None;
        }
    }

    fn is_first_look(&self) -> bool {
        let saved = &self.saved;
        saved.decision == Some(OnConflict::Replace) && !saved.asks && self.question.is_none()
    }

    fn is_waiting(&self) -> bool {
        matches!(
            self.state,
            TransferState::Queued
                | TransferState::Interrupted
                | TransferState::Locked
                | TransferState::NotShared
        )
    }

    /// Whether it will never continue. Otherwise the files that it has copied matter.
    fn is_over(&self) -> bool {
        self.saved.is_cleared || matches!(self.state, TransferState::Canceled | TransferState::Done)
    }

    /// Whether it has copied a photo that isn't in the import history yet.
    fn is_unremembered(&self) -> bool {
        let import = self.saved.import.as_ref();
        import.is_some_and(|import| !import.is_remembered) && !self.files.is_empty()
    }

    fn unremembered(&self) -> Option<Unremembered> {
        if !self.is_unremembered() {
            return None;
        }
        let Saved {
            id,
            device_name,
            storage,
            route,
            ..
        } = &self.saved;
        let planned = planned_photo(route);
        // What was copied counts, not what was there when it was added.
        let photos = self.files.values().filter_map(|file| {
            let file = &file.original;
            let mut date = file.stamp.device();
            // It can have come over the other connection, which says the date in another way. It
            // is remembered as the connection says it that the storage and the ID are from.
            if let Some((date, (path, size, planned))) = date.as_mut().zip(planned)
                && (&*file.path, file.size) == (&*path.to_string(), size)
                && date.can_be(planned, storage.removable)
            {
                *date = planned;
            }
            Photo::new(file.path.clone(), file.size, date)
        });
        Some(Unremembered {
            id: *id,
            place: Place::new(self.saved.own(), device_name.as_ref(), storage),
            photos: photos.collect(),
        })
    }

    /// The photo that it is about to import, by its path, size and date.
    fn waiting_import(&self) -> Option<(String, u64, Option<DateTime>)> {
        self.saved.import.as_ref()?;
        if self.is_unremembered() {
            // Without a date, it would never be offered again.
            let file = &self.files.values().next()?.original;
            let date = file.stamp.device()?;
            return Some((file.path.clone(), file.size, Some(date)));
        }
        match &*self.saved.route {
            Route::ToMac {
                original,
                kind: EntryKind::File { size },
                modified,
                ..
            } if !self.state.is_finished() && !self.saved.is_cleared => {
                Some((original.to_string(), *size, *modified))
            }
            _ => None,
        }
    }

    fn transfer(&self) -> Transfer {
        Transfer {
            id: TransferId(self.saved.id),
            operation: OperationId(self.saved.operation),
            revision: self.revision,
            device: self.saved.device.clone(),
            device_name: self.saved.device_name.clone(),
            storage: self.saved.storage.clone(),
            route: Arc::clone(&self.saved.route),
            moves: self.saved.moves,
            state: self.state,
            question: (self.state.wants_answer()).then_some(QuestionId(self.saved.asked)),
            is_stopping: self.run.as_ref().is_some_and(|run| run.wish.is_some()),
            bytes: self.bytes.min(self.saved.total_bytes),
            total_bytes: self.saved.total_bytes,
            files: self.files_done.min(self.saved.total_files),
            total_files: self.saved.total_files,
            speed: self.speed.map(|(speed, _)| speed),
            time_left: self.speed.map(|(_, left)| left),
            outcome: Arc::clone(&self.saved.outcome),
        }
    }
}

impl TransferOutcome {
    pub(super) fn add_kept(&mut self, path: String, reason: KeptReason) {
        self.kept += 1;
        if self.kept_originals.len() < MAX_DETAILS {
            self.kept_originals.push(KeptOriginal { path, reason });
        }
    }

    pub(super) fn add_failure(&mut self, path: String, error: TransferError) {
        self.failed += 1;
        if self.failures.len() < MAX_DETAILS {
            self.failures.push(FailedFile { path, error });
        }
    }

    pub(super) fn add_leftover(&mut self, leftover: QueueLeftover) {
        // The next attempt can find the same file again, and know more about it.
        let known = self
            .leftovers
            .iter_mut()
            .find(|known| match (known, &leftover) {
                (
                    QueueLeftover::OnDevice { path: known, .. },
                    QueueLeftover::OnDevice { path, .. },
                ) => known == path,
                (known, leftover) => *known == leftover,
            });
        if let Some(known) = known {
            // From its name alone, nobody can tell that a file is complete.
            let is_guess = matches!(
                leftover,
                QueueLeftover::OnDevice {
                    kind: LeftoverKind::Incomplete,
                    ..
                }
            );
            if !is_guess {
                *known = leftover;
            }
        } else if self.leftovers.len() < MAX_DETAILS {
            self.leftovers.push(leftover);
        }
    }
}

impl Link {
    /// Ends the block if the watch knows more than whoever set it.
    fn check_block(&mut self) {
        let is_over = match self.block {
            Some(Block::Connection(broken)) => self.connections > broken,
            Some(Block::Locked(check)) => self.checks >= check || self.status == LinkStatus::Away,
            None => false,
        };
        if is_over {
            self.block = None;
        }
    }

    /// The event that this transfer gets while it waits.
    fn event(&self, saved: &Saved) -> Event {
        let device_name = saved.device_name.as_ref();
        // A device with the same ID can still be another one. See `DeviceId`.
        let is_other = self
            .name
            .as_ref()
            .zip(device_name)
            .is_some_and(|(a, b)| a != b);
        // Over the cable, a phone can have another name than over Wi-Fi.
        let is_other = is_other && !self.has_two_ways;
        match (self.status, self.block) {
            (LinkStatus::Away, _) => Event::Unplug,
            _ if is_other => Event::Unplug,
            (_, Some(Block::Connection(_))) => Event::Unplug,
            (LinkStatus::Locked, _) | (_, Some(Block::Locked(_))) => Event::Lock,
            // It isn't tried: a folder would arrive with less in it than the person has seen.
            _ if self.shares > saved.needs() => Event::Withhold,
            (LinkStatus::Ready, None) => self.rest.map_or(Event::Return, |(_, event)| event),
        }
    }
}

impl Board {
    /// Continues what was saved. If the file was `damaged` or the app wants to ask first,
    /// that begins with everything paused.
    pub(super) fn new(
        journal: Journal,
        loaded: Loaded,
        app: QueueApp,
        rest: Duration,
        passage: Option<PathBuf>,
    ) -> Self {
        let mut board = Self {
            journal: Some(journal),
            ledger: Arc::new(Ledger::new(passage.clone())),
            passage,
            entries: BTreeMap::new(),
            next_id: 1,
            devices: HashSet::new(),
            links: HashMap::new(),
            workers: HashSet::new(),
            running: BTreeSet::new(),
            leaving: HashSet::new(),
            same: HashMap::new(),
            begun: HashSet::new(),
            revision: 0,
            is_changed: true,
            is_unsaved: false,
            is_quitting: false,
            rest,
        };
        let is_paused = app == QueueApp::Terminal || loaded.damaged.is_some();
        board.load(loaded.records, is_paused);
        if loaded.damaged.is_some() {
            // What is unreadable may have used some of the next numbers.
            board.next_id = board.next_id.saturating_add(1 << 32);
            board.ask_again();
        }
        board.forget_if_over();
        board.save(&[], true);
        board
    }

    fn load(&mut self, records: Vec<Record>, is_paused: bool) {
        // They come before their transfer if the file was written anew.
        let mut files: HashMap<u64, HashMap<String, SavedFile>> = HashMap::new();
        for record in records {
            match record {
                Record::Next { id } => self.next_id = self.next_id.max(id),
                Record::Transfer(saved) => {
                    let id = saved.id;
                    // Even if it is removed later: no number is used twice.
                    let used = id.max(saved.operation).max(saved.asked);
                    self.next_id = self.next_id.max(used.saturating_add(1));
                    let known = self.entries.remove(&id);
                    let question = known.as_ref().and_then(|entry| entry.question.clone());
                    let known = known.map(|entry| entry.files);
                    let known = known.or_else(|| files.remove(&id)).unwrap_or_default();
                    let state = match saved.state {
                        SavedState::Waiting if is_paused => TransferState::Paused,
                        SavedState::Waiting => TransferState::Interrupted,
                        SavedState::Paused => TransferState::Paused,
                        SavedState::Failed => TransferState::Failed,
                        SavedState::Canceled => TransferState::Canceled,
                        SavedState::Done => TransferState::Done,
                    };
                    let mut entry = Entry::new(*saved, state);
                    entry.files = known;
                    entry.question = question;
                    self.entries.insert(id, entry);
                }
                Record::Begin { id, copy } => {
                    if let Some(entry) = self.entries.get_mut(&id) {
                        entry.begin(copy);
                    }
                }
                Record::Mark { id, path, mark } => {
                    if let Some(entry) = self.entries.get_mut(&id) {
                        entry.mark(&path, mark);
                    }
                }
                Record::File { id, file } => {
                    if let Some(entry) = self.entries.get_mut(&id) {
                        entry.add_file(file);
                    } else {
                        let files = files.entry(id).or_default();
                        files.insert(file.original.path.clone(), file);
                    }
                }
                Record::Question { id, files } => {
                    if let Some(entry) = self.entries.get_mut(&id) {
                        entry.question = Some(files);
                    }
                }
                Record::Remove { ids } => {
                    for id in ids {
                        self.entries.remove(&id);
                    }
                }
            }
        }

        for entry in self.entries.values_mut() {
            self.devices.insert(entry.saved.device.clone());

            // The proof was only in memory, so the original stays if it is still there.
            let left = entry.files.values();
            let left = left.filter(|file| file.original_is == OriginalIs::Leaving);
            for file in left.cloned().collect::<Vec<_>>() {
                entry.add_file(SavedFile {
                    original_is: OriginalIs::Kept(KeptReason::Interrupted),
                    ..file
                });
            }

            if !entry.saved.is_forgotten {
                for file in entry.files.values() {
                    remember(&self.ledger, &entry.saved, file);
                }
            }
            // Only the last note was missing.
            if !entry.is_over()
                && is_complete(&entry.saved.route, |path| entry.files.contains_key(path))
            {
                entry.state = TransferState::Done;
            }
            if entry.state == TransferState::Done {
                entry.bytes = entry.saved.total_bytes;
                entry.files_done = entry.saved.total_files;
            } else {
                let sizes = entry.files.values().map(|file| file.original.size);
                entry.bytes = sizes.fold(0, u64::saturating_add);
                entry.files_done = entry.files.len();
            }
            entry.revision = 1;
        }
    }

    /// Everything that has to be in the file.
    fn records(&self) -> impl Iterator<Item = Record> + '_ {
        let next = Record::Next { id: self.next_id };
        let entries = self.entries.iter().flat_map(|(id, entry)| {
            let files = entry.files.values().map(|file| Record::File {
                id: *id,
                file: file.clone(),
            });
            let question = entry.question.as_ref().map(|files| Record::Question {
                id: *id,
                files: Arc::clone(files),
            });
            files
                .chain(std::iter::once_with(|| entry.record()))
                .chain(question)
        });
        std::iter::once(next).chain(entries)
    }

    /// Saves changes that were already made here. Returns whether everything is saved.
    fn save(&mut self, records: &[Record], is_flushed: bool) -> bool {
        let Some(mut journal) = self.journal.take() else {
            return false;
        };
        let is_added = !journal.wants_rewrite() && journal.append(records, is_flushed).is_ok();
        self.journal = Some(journal);
        if !is_added {
            return self.rewrite();
        }
        self.set_saved(true);
        true
    }

    /// Writes the file anew. Returns whether that worked.
    fn rewrite(&mut self) -> bool {
        let Some(mut journal) = self.journal.take() else {
            return false;
        };
        let is_saved = journal.rewrite(self.records()).is_ok();
        self.journal = Some(journal);
        self.set_saved(is_saved);
        is_saved
    }

    fn set_saved(&mut self, is_saved: bool) {
        self.is_changed |= self.is_unsaved == is_saved;
        self.is_unsaved = !is_saved;
    }

    #[cfg(test)]
    pub(super) fn limit_file(&mut self, size: u64) {
        if let Some(journal) = &mut self.journal {
            journal.max_size = size;
        }
    }

    /// Whether the file has room for what will be noted about all transfers.
    fn has_room(&mut self) -> bool {
        let has_room = |board: &Self| board.journal.as_ref().is_some_and(Journal::has_room);
        // Written anew, it can be much smaller.
        has_room(self) || self.rewrite() && has_room(self)
    }

    fn save_entries(&mut self, ids: &[u64]) {
        let entries = ids.iter().filter_map(|id| self.entries.get(id));
        let records: Vec<_> = entries.map(Entry::record).collect();
        if !records.is_empty() {
            self.save(&records, true);
        }
    }

    fn entry(&mut self, id: u64) -> Option<&mut Entry> {
        self.is_changed = true;
        let revision = self.revision + 1;
        let entry = self.entries.get_mut(&id)?;
        entry.revision = revision;
        Some(entry)
    }

    /// Changes a state if that is allowed.
    fn apply(&mut self, id: u64, event: Event) -> bool {
        let state = self.entries.get(&id).map(|entry| entry.state);
        let Some(next) = state.and_then(|state| after(state, event)) else {
            return false;
        };
        let Some(entry) = self.entry(id) else {
            return false;
        };
        entry.state = next;
        if next != TransferState::Queued
            && let Some(stop) = entry.preparing.take()
        {
            stop.stop();
        }
        if !next.is_running() {
            entry.speed = None;
        }
        if !matches!(next, TransferState::Queued | TransferState::Running) {
            entry.prepared = None;
        }
        if next.is_finished() || next == TransferState::Paused {
            entry.is_cleaning_due = true;
        }
        if next == TransferState::Done {
            entry.bytes = entry.saved.total_bytes;
            entry.files_done = entry.saved.total_files;
        }
        true
    }

    /// Lets a waiting transfer know how its device is.
    fn follow_link(&mut self, id: u64) {
        let Some(entry) = self.entries.get(&id).filter(|entry| entry.is_waiting()) else {
            return;
        };
        let link = self.links.get(&entry.saved.device);
        let event = link.map_or(Event::Unplug, |link| link.event(&entry.saved));
        self.apply(id, event);
    }

    fn is_usable(&self, entry: &Entry) -> bool {
        let link = self.links.get(&entry.saved.device);
        link.is_some_and(|link| link.event(&entry.saved) == Event::Return)
    }

    /// Takes over what the watch says.
    pub(super) fn update_devices(&mut self, devices: Option<&DeviceSnapshot>) {
        for link in self.links.values_mut() {
            link.status = LinkStatus::Away;
        }
        for watched in devices.into_iter().flat_map(|devices| &devices.devices) {
            let link = self.links.entry(watched.device.id.clone()).or_default();
            link.name.clone_from(&watched.device.name);
            link.status = match watched.device.status {
                DeviceStatus::Ready { .. } => LinkStatus::Ready,
                DeviceStatus::NotReady | DeviceStatus::NotAllowed => LinkStatus::Locked,
                _ => LinkStatus::Away,
            };
            if let DeviceStatus::Ready { storages } = &watched.device.status {
                let shares = storages.iter().map(|storage| storage.shares);
                link.shares = shares.max().unwrap_or_default();
            }
            link.connections = watched.connections;
            link.checks = watched.checks;
            link.check_block();
        }
        self.follow_links();
    }

    fn follow_links(&mut self) {
        let mut is_back = HashSet::new();
        for (device, link) in &mut self.links {
            let is_ready =
                link.status == LinkStatus::Ready && link.block.is_none() && link.rest.is_none();
            let now = is_ready.then_some(link.shares);
            if now.is_some() && link.was_ready != now {
                is_back.insert(device.clone());
            }
            link.was_ready = now;
        }
        for id in self.entries.keys().copied().collect::<Vec<_>>() {
            self.follow_link(id);
            if let Some(entry) = self.entries.get_mut(&id)
                && !entry.saved.unfinished.is_empty()
                && is_back.contains(&entry.saved.device)
            {
                entry.is_cleaning_due = true;
            }
        }
    }

    /// A worker has found out that a device can't be used.
    ///
    /// Nothing is tried with it for a while, longer after each attempt of this transfer
    /// that has failed. Otherwise a device that is busy would be asked all the time.
    pub(super) fn block(&mut self, id: u64, device: &DeviceId, block: Block) {
        let attempts = self.entries.get(&id).map_or(0, |entry| entry.attempts);
        let rest = self.rest * 2_u32.pow(attempts.min(MAX_ATTEMPTS));
        let link = self.links.entry(device.clone()).or_default();
        link.block = Some(block);
        let event = match block {
            Block::Connection(_) => Event::Unplug,
            Block::Locked(_) => Event::Lock,
        };
        link.rest = (!rest.is_zero()).then(|| (Instant::now() + rest, event));
        // The watch may have been faster.
        link.check_block();
        self.follow_links();
    }

    /// A paired phone is the one with this ID from now on, see [`belongs_to`](Self::belongs_to).
    pub(super) fn treat_as_one(&mut self, paired: &DeviceId, cable: &DeviceId) {
        self.same.insert(paired.clone(), cable.clone());
        // Also for the copies of transfers that are running.
        self.ledger.join(paired, cable);
        self.links.entry(cable.clone()).or_default();
        let mut changed = Vec::new();
        for (id, entry) in &mut self.entries {
            let is_one = entry.saved.device == *cable || entry.saved.own() == paired;
            if is_one && entry.saved.know_as([paired, cable]) {
                entry.remember_files(&self.ledger);
                changed.push(*id);
            }
        }
        self.save_entries(&changed);
        self.answers_changed();
    }

    pub(super) fn same_as(&self, paired: &DeviceId) -> Option<&DeviceId> {
        self.same.get(paired)
    }

    pub(super) fn paired_as_one(&self) -> Vec<DeviceId> {
        self.same.keys().cloned().collect()
    }

    /// Takes [`treat_as_one`](Self::treat_as_one) back.
    pub(super) fn treat_as_two(&mut self, paired: &DeviceId) {
        self.same.remove(paired);
        self.answers_changed();
    }

    /// Whether a paired phone counts as this one.
    fn has_two_ways(&self, device: &DeviceId) -> bool {
        self.same.values().any(|cable| cable == device)
    }

    /// Call this after every change of what the owners of phones have said, and once at the start.
    pub(super) fn answers_changed(&mut self) {
        for (device, link) in &mut self.links {
            link.has_two_ways = self.same.values().any(|cable| cable == device);
        }
        self.move_transfers();
        let all: Vec<_> = self.entries.keys().copied().collect();
        let doubtful: Vec<_> = all
            .into_iter()
            .filter(|id| self.pause_doubtful(*id))
            .collect();
        self.save_entries(&doubtful);
    }

    fn is_doubtful(&self, id: u64) -> bool {
        self.entries.get(&id).is_some_and(|entry| {
            entry.saved.is_own_unknown && !self.has_two_ways(&entry.saved.device)
        })
    }

    /// Pauses a transfer if nobody knows for which of two phones it was meant, so that the user
    /// decides. Returns whether something has changed.
    ///
    /// One that asks something or has failed can't be paused. So call this whenever it could go on.
    fn pause_doubtful(&mut self, id: u64) -> bool {
        // If it is running, `finish` comes here again.
        if !self.is_doubtful(id) || self.wish(id, Wish::Pause) {
            return false;
        }
        self.apply(id, Event::Pause);
        let Some(entry) = self.entry(id).filter(|e| e.state == TransferState::Paused) else {
            return false;
        };
        entry.saved.is_own_unknown = false;
        // The user has seen the files of the other phone.
        entry.forget_answer();
        true
    }

    /// The device that a transfer for this one belongs to now.
    fn belongs_to<'a>(&'a self, own: &'a DeviceId) -> &'a DeviceId {
        self.same.get(own).unwrap_or(own)
    }

    /// Gives each transfer to the device that it belongs to, as soon as nothing works on that
    /// any more. A transfer that is running keeps its connection until it ends.
    fn move_transfers(&mut self) {
        self.leaving.clear();
        let mut moved = Vec::new();
        for (id, entry) in &self.entries {
            let to = self.belongs_to(entry.saved.own());
            let from = &entry.saved.device;
            if to == from {
                continue;
            }
            if self.workers.contains(from) {
                self.leaving.insert(from.clone());
            } else {
                moved.push((*id, to.clone()));
            }
        }
        for (id, to) in &moved {
            if let Some(entry) = self.entries.get_mut(id) {
                let from = std::mem::replace(&mut entry.saved.device, to.clone());
                entry.saved.own.get_or_insert(from.clone());
                entry.saved.know_as([&from, to]);
                entry.remember_files(&self.ledger);
            }
            self.devices.insert(to.clone());
        }
        // Without this, they would only wait for the earlier ID after a restart, and get the new
        // one again.
        let moved: Vec<_> = moved.into_iter().map(|(id, _)| id).collect();
        self.save_entries(&moved);
        for id in moved {
            self.entry(id);
            self.follow_link(id);
        }
    }

    /// Ends the rests that are over, and returns how long the next one still takes.
    pub(super) fn wake(&mut self, now: Instant) -> Option<Duration> {
        let mut has_ended = false;
        for link in self.links.values_mut() {
            if link.rest.is_some_and(|(until, _)| until <= now) {
                link.rest = None;
                has_ended = true;
            }
        }
        if has_ended {
            self.follow_links();
        }
        let rests = self.links.values().filter_map(|link| link.rest);
        rests.map(|(until, _)| until - now).min()
    }

    /// `own` is the ID of the connection that the device is used with now, if there is one.
    pub(super) fn add(
        &mut self,
        operation: NewOperation,
        own: Option<&DeviceId>,
    ) -> Result<OperationId, AddError> {
        let first = OperationId(self.next_id);
        self.add_all(vec![operation], None, own).map(|()| first)
    }

    /// The photos of a device that this queue will import, or has imported although the
    /// history doesn't know it yet.
    pub(super) fn waiting_imports(&self, device: &DeviceId) -> WaitingImports {
        let entries = self.entries.values();
        let entries = entries.filter(|entry| entry.saved.device == *device);
        let photos = entries.filter_map(|entry| {
            let photo = entry.waiting_import()?;
            Some((photo, entry.saved.storage.clone()))
        });
        let mut waiting = WaitingImports::default();
        for ((path, size, date), storage) in photos {
            waiting
                .0
                .entry((path, size))
                .or_default()
                .push((date, storage));
        }
        waiting
    }

    /// Adds a transfer for each photo.
    pub(super) fn import(
        &mut self,
        plan: &ImportPlan,
        import: &NewImport,
    ) -> Result<Vec<OperationId>, AddError> {
        // Somebody may have clicked twice.
        let waiting = self.waiting_imports(plan.device());
        let mut operations = Vec::new();
        let mut ids = Vec::new();
        let mut next = self.next_id;
        for (storage, items) in plan.by_storage() {
            let items = items
                .into_iter()
                .filter(|item| !waiting.contains(storage, item));
            let items = items.map(|item| {
                let day = item.day.as_ref().filter(|_| import.by_day);
                Route::ToMac {
                    original: item.path.clone(),
                    kind: EntryKind::File { size: item.size },
                    modified: item.modified,
                    into: day.map_or_else(|| import.into.clone(), |day| import.into.join(day)),
                }
            });
            let items: Vec<_> = items.collect();
            if items.is_empty() {
                continue;
            }
            ids.push(OperationId(next));
            next += items.len() as u64;
            operations.push(NewOperation {
                device: plan.device().clone(),
                device_name: plan.model().cloned(),
                storage: storage.clone(),
                moves: import.delete_originals,
                // Nothing is replaced, and nothing counts as imported because of its name.
                on_conflict: Some(OnConflict::KeepBoth),
                items,
            });
        }
        if operations.is_empty() {
            return Ok(ids);
        }
        let own = Some(plan.own());
        self.add_all(operations, Some(&import.into), own)
            .map(|()| ids)
    }

    /// What has to be added to the import history for a transfer.
    pub(super) fn unremembered(&self, id: u64) -> Option<Unremembered> {
        self.entries.get(&id)?.unremembered()
    }

    /// The first ones for which something has to be added to the import history.
    pub(super) fn all_unremembered(&self, limit: usize) -> Vec<Unremembered> {
        let entries = self.entries.values();
        entries
            .filter_map(Entry::unremembered)
            .take(limit)
            .collect()
    }

    pub(super) fn set_remembered(&mut self, ids: &[u64]) {
        for id in ids {
            let entry = self.entries.get_mut(id);
            if let Some(import) = entry.and_then(|entry| entry.saved.import.as_mut()) {
                import.is_remembered = true;
            }
        }
        let entries = ids.iter().filter_map(|id| self.entries.get(id));
        let records: Vec<_> = entries.map(Entry::record).collect();
        // Not worth waiting for the disk: if this is lost, the photos are found in the
        // history the next time.
        self.save(&records, false);
        self.forget_if_over();
    }

    /// Adds all of these or none. `import` is the folder that the user has chosen, if they
    /// import photos.
    fn add_all(
        &mut self,
        operations: Vec<NewOperation>,
        import: Option<&PathBuf>,
        own: Option<&DeviceId>,
    ) -> Result<(), AddError> {
        if self.is_quitting {
            return Err(AddError::Stopped);
        }
        let is_valid = |operation: &NewOperation| {
            !operation.items.is_empty() && operation.items.iter().all(Route::is_valid)
        };
        if !operations.iter().all(is_valid) {
            return Err(AddError::InvalidPath);
        }
        // The queue loses sight of such a copy, so the original has to stay.
        let passes = |route: &Route| match (route, &self.passage) {
            (Route::ToMac { into, .. }, Some(passage)) => into.starts_with(passage),
            _ => false,
        };
        let passes =
            |operation: &NewOperation| operation.moves && operation.items.iter().any(passes);
        if operations.iter().any(passes) {
            return Err(AddError::InvalidPath);
        }
        let first = self.next_id;
        for operation in operations {
            self.insert(operation, import, own);
        }
        let ids = first..self.next_id;
        let entries = self.entries.range(ids.clone());
        let records: Vec<_> = entries.map(|(_, entry)| entry.record()).collect();
        let is_saved = self.save(&records, true);
        if !is_saved || !self.has_room() {
            self.entries.retain(|id, _| !ids.contains(id));
            if is_saved {
                self.rewrite();
            }
            return Err(AddError::NotSaved);
        }
        for id in ids {
            // For its revision.
            self.entry(id);
            self.follow_link(id);
        }
        Ok(())
    }

    fn insert(
        &mut self,
        operation: NewOperation,
        import: Option<&PathBuf>,
        own: Option<&DeviceId>,
    ) {
        let first = self.next_id;
        let is_paired = self.same.contains_key(&operation.device);
        // Whoever adds it may not know yet that the device has another ID now.
        let own = own.filter(|_| !is_paired);
        let is_own_unknown = own.is_none() && self.has_two_ways(&operation.device);
        let own = own.unwrap_or(&operation.device).clone();
        let device = self.belongs_to(&own).clone();
        let others = self.same.iter().filter(|(_, cable)| **cable == device);
        let others: Vec<_> = others.map(|(paired, _)| paired.clone()).collect();
        for route in operation.items {
            let (total_files, total_bytes) = match route {
                Route::ToMac {
                    kind: EntryKind::File { size },
                    ..
                } => (1, size),
                _ => (0, 0),
            };
            let id = self.next_id;
            self.next_id += 1;
            let mut saved = Saved {
                id,
                operation: first,
                device: device.clone(),
                device_name: operation.device_name.clone(),
                storage: operation.storage.clone(),
                route: Arc::new(route),
                moves: operation.moves,
                asks: operation.on_conflict.is_none(),
                decision: operation.on_conflict,
                asked: 0,
                state: SavedState::Waiting,
                unfinished: Vec::new(),
                outcome: Arc::default(),
                total_files,
                total_bytes,
                is_emptied: false,
                is_cleared: false,
                is_forgotten: false,
                import: import.map(|chosen| SavedImport {
                    chosen: chosen.clone(),
                    is_remembered: false,
                }),
                own: (own != device).then(|| own.clone()),
                is_own_unknown,
                known_as: Vec::new(),
            };
            saved.know_as(&others);
            self.entries
                .insert(id, Entry::new(saved, TransferState::Queued));
        }
        self.devices.insert(device);
    }

    /// Changes each of the transfers that the user sees, then saves those for which
    /// `change` returned `true`.
    fn change_each(&mut self, ids: &[TransferId], change: impl Fn(&mut Self, u64) -> bool) {
        let mut changed = Vec::new();
        for TransferId(id) in ids {
            let entry = self.entries.get(id);
            if entry.is_some_and(|entry| !entry.saved.is_cleared) && change(self, *id) {
                changed.push(*id);
            }
        }
        self.save_entries(&changed);
        self.forget_if_over();
    }

    /// Tells a running transfer to end. Returns whether it is running.
    fn wish(&mut self, id: u64, wish: Wish) -> bool {
        let Some(run) = self.entry(id).and_then(|entry| entry.run.as_mut()) else {
            return false;
        };
        if run.wish != Some(Wish::Cancel) {
            run.wish = Some(wish);
        }
        run.stop.stop();
        true
    }

    pub(super) fn pause(&mut self, ids: &[TransferId]) {
        self.change_each(ids, |board, id| {
            board.wish(id, Wish::Pause) || board.apply(id, Event::Pause)
        });
    }

    pub(super) fn cancel(&mut self, ids: &[TransferId]) {
        self.change_each(ids, |board, id| {
            board.wish(id, Wish::Cancel) || board.apply(id, Event::Cancel)
        });
    }

    pub(super) fn resume(&mut self, ids: &[TransferId]) {
        self.change_each(ids, |board, id| {
            let is_doubtful = board.is_doubtful(id);
            if let Some(entry) = board.entries.get_mut(&id) {
                entry.attempts = 0;
                // It ends all the same, but then it waits for its turn.
                if let Some(run) = &mut entry.run
                    && run.wish == Some(Wish::Pause)
                {
                    run.wish = None;
                    // The user has seen that it was going to pause because of this.
                    entry.saved.is_own_unknown &= !is_doubtful;
                    board.entry(id);
                    return true;
                }
            }
            let is_changed = board.apply(id, Event::Resume);
            board.follow_link(id);
            is_changed
        });
    }

    pub(super) fn retry(&mut self, ids: &[TransferId]) {
        self.change_each(ids, |board, id| {
            // The user has answered this one, but it couldn't be done.
            let is_answered = |entry: &Entry| entry.state == TransferState::EarlierCopyMissing;
            let is_answered = board.entries.get(&id).is_some_and(is_answered);
            if !board.apply(id, Event::Retry) {
                return false;
            }
            if let Some(entry) = board.entry(id) {
                entry.attempts = 0;
                entry.start_outcome_again();
                if entry.saved.asks && !is_answered {
                    entry.saved.decision = None;
                }
            }
            board.pause_doubtful(id);
            board.follow_link(id);
            true
        });
    }

    /// An answer only counts for the question that the user has seen, not for a later one.
    pub(super) fn decide(&mut self, questions: &[(TransferId, QuestionId)], answer: OnConflict) {
        let is_open = |(id, question): &&(TransferId, QuestionId)| {
            self.entries.get(&id.0).is_some_and(|entry| {
                let is_possible = entry.state == TransferState::Asking
                    || entry.state == TransferState::EarlierCopyMissing
                        && answer != OnConflict::Replace;
                entry.saved.asked == question.0 && is_possible
            })
        };
        let ids: Vec<_> = questions
            .iter()
            .filter(is_open)
            .map(|(id, _)| *id)
            .collect();
        self.change_each(&ids, |board, id| {
            if !board.apply(id, Event::Decide) {
                return false;
            }
            if let Some(entry) = board.entry(id) {
                entry.saved.decision = Some(answer);
                entry.start_outcome_again();
            }
            board.pause_doubtful(id);
            board.follow_link(id);
            true
        });
    }

    /// Hides finished transfers. They are only forgotten once everything is over: until
    /// then, another one could replace what they have copied.
    pub(super) fn clear(&mut self, ids: &[TransferId]) {
        let mut hidden = Vec::new();
        for TransferId(id) in ids {
            let Some(entry) = self.entries.get_mut(id) else {
                continue;
            };
            if !entry.state.is_finished() || entry.saved.is_cleared {
                continue;
            }
            entry.saved.is_cleared = true;
            entry.is_cleaning_due = true;
            hidden.push(*id);
            self.is_changed = true;
        }
        self.save_entries(&hidden);
        self.forget_if_over();
    }

    /// Once nothing can continue, no copy has to be protected from the others.
    fn forget_if_over(&mut self) {
        if !self.entries.values().all(Entry::is_over) {
            return;
        }
        self.ledger.forget();
        let mut removed = Vec::new();
        let mut forgotten = Vec::new();
        for (id, entry) in &mut self.entries {
            if entry.saved.is_cleared
                && entry.saved.unfinished.is_empty()
                && !entry.is_unremembered()
            {
                removed.push(*id);
            } else if !std::mem::replace(&mut entry.saved.is_forgotten, true) {
                forgotten.push(*id);
            }
            // Until then, it shows which file is the one that was to be replaced.
            if entry.saved.unfinished.is_empty() {
                entry.question = None;
            }
        }
        self.save_entries(&forgotten);
        if !removed.is_empty() {
            self.entries.retain(|id, _| !removed.contains(id));
            self.save(&[Record::Remove { ids: removed }], true);
        }
    }

    /// The file was damaged, so nobody knows any more which copies there are. No answer
    /// from before counts, and whoever gives the next one sees what it is about. A path on a
    /// device could have been used again since it was noted.
    fn ask_again(&mut self) {
        for entry in self.entries.values_mut() {
            for copy in &mut entry.saved.unfinished {
                copy.mark
                    .take_if(|mark| matches!(mark, Mark::Device { .. }));
            }
            entry.question = None;
            if entry.saved.decision == Some(OnConflict::Replace) {
                entry.forget_answer();
            }
        }
    }

    /// The files that a transfer has copied.
    pub(super) fn copies(&self, id: TransferId) -> Vec<CopiedFile> {
        let entry = self.entries.get(&id.0);
        let files = entry.into_iter().flat_map(|entry| entry.files.values());
        let mut files: Vec<_> = files.map(CopiedFile::from).collect();
        files.sort_by(|a, b| a.original.cmp(&b.original));
        files
    }

    pub(super) fn is_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// Ends everything for now.
    pub(super) fn quit(&mut self) {
        self.is_quitting = true;
        for entry in self.entries.values() {
            let run = entry.run.as_ref().map(|run| &run.stop);
            for stop in entry.preparing.iter().chain(run) {
                stop.stop();
            }
        }
    }

    /// Whether [`quit`](Self::quit) was called and all threads are done.
    pub(super) fn has_quit(&self) -> bool {
        self.is_quitting && self.workers.is_empty()
    }

    /// Saves what couldn't be saved before, and lets another queue open the file.
    pub(super) fn end(&mut self) {
        if self.is_unsaved {
            self.save(&[], true);
        }
        self.is_quitting = true;
        self.journal = None;
    }

    /// Finds the next thing to do for a device.
    fn find_task(&self, device: &DeviceId) -> Option<Next> {
        // Some of its transfers belong to another ID now. They move as soon as its thread ends.
        if self.leaving.contains(device) {
            return None;
        }
        if self.is_quitting {
            return None;
        }
        let mut run = None;
        let mut unprepared = Vec::new();
        // Of the operation that the loop is at.
        let mut operation = 0;
        let mut first = None;
        let mut is_asking = false;
        let can_run =
            |operation: u64, is_asking: bool| !is_asking || self.begun.contains(&operation);
        for (id, entry) in &self.entries {
            if entry.saved.device != *device {
                continue;
            }
            if !entry.saved.unfinished.is_empty() && entry.wants_cleaning(self.is_usable(entry)) {
                return Some(Next::Clean(*id));
            }
            if entry.saved.operation != operation {
                if can_run(operation, is_asking) {
                    run = run.or(first);
                }
                (operation, first, is_asking) = (entry.saved.operation, None, false);
            }
            match entry.state {
                state if state.wants_answer() => is_asking = true,
                TransferState::Queued if entry.prepared.is_some() => first = first.or(Some(*id)),
                TransferState::Queued if unprepared.len() < BATCH => unprepared.push(*id),
                _ => {}
            }
        }
        if can_run(operation, is_asking) {
            run = run.or(first);
        }
        if !unprepared.is_empty() {
            return Some(Next::Prepare(unprepared));
        }
        run.map(Next::Run)
    }

    /// The devices that need a thread. They count as having one from now on.
    pub(super) fn take_wanted(&mut self) -> Vec<DeviceId> {
        let idle = self.devices.iter().filter(|id| !self.workers.contains(*id));
        let wanted = idle.filter(|id| self.find_task(id).is_some());
        let wanted: Vec<_> = wanted.cloned().collect();
        self.workers.extend(wanted.iter().cloned());
        wanted
    }

    /// The thread of a device is done, or couldn't be started.
    pub(super) fn release(&mut self, device: &DeviceId) {
        self.workers.remove(device);
        self.move_transfers();
    }

    /// The next thing to do. Without one, the thread of the device has to end.
    pub(super) fn next_task(&mut self, device: &DeviceId) -> Option<Task> {
        let Some(next) = self.find_task(device) else {
            self.release(device);
            return None;
        };
        match next {
            Next::Clean(id) => {
                let entry = self.entries.get_mut(&id)?;
                entry.is_cleaning_due = false;
                Some(Task::Clean(entry.job()))
            }
            Next::Prepare(ids) => {
                let stop = Stop::new();
                let jobs = ids.iter().filter_map(|id| {
                    let entry = self.entries.get_mut(id)?;
                    entry.preparing = Some(stop.clone());
                    Some(Job {
                        stop: stop.clone(),
                        ..entry.job()
                    })
                });
                Some(Task::Prepare(jobs.collect()))
            }
            Next::Run(id) => {
                self.apply(id, Event::Start);
                self.running.insert(id);
                let entry = self.entry(id)?;
                entry.start_outcome_again();
                let job = entry.job();
                entry.run = Some(Running {
                    stop: job.stop.clone(),
                    wish: None,
                    cell: Arc::clone(&job.cell),
                    pace: Pace::default(),
                    transferred: 0,
                    files_before: entry.files.len(),
                });
                let operation = entry.saved.operation;
                self.begun.insert(operation);
                Some(Task::Run(job))
            }
        }
    }

    /// Takes over what was found out about transfers that are to run.
    pub(super) fn finish_preparing(&mut self, results: Vec<(u64, Result<Prepared, End>)>) {
        let mut results: HashMap<_, _> = results.into_iter().collect();
        let mut reserved: HashMap<Target, Space> = HashMap::new();
        let mut changed = Vec::new();
        for id in self.entries.keys().copied().collect::<Vec<_>>() {
            if let Some(result) = results.remove(&id)
                && self.take_prepared(id, result, &reserved)
            {
                changed.push(id);
            }
            let Some(entry) = self.entries.get(&id) else {
                continue;
            };
            if let Some((space, target)) = &entry.prepared {
                let space = match &entry.run {
                    Some(run) => space.after(run.written()),
                    None => *space,
                };
                reserved
                    .entry(target.clone())
                    .or_default()
                    .follow_with(space);
            }
        }
        self.save_entries(&changed);
    }

    /// Returns whether something has to be saved.
    fn take_prepared(
        &mut self,
        id: u64,
        result: Result<Prepared, End>,
        reserved: &HashMap<Target, Space>,
    ) -> bool {
        // If it isn't there, the user has changed something in the meantime.
        let is_current = |entry: &mut Entry| entry.preparing.take().is_some();
        if !self.entries.get_mut(&id).is_some_and(is_current) {
            return false;
        }
        let Prepared {
            survey,
            total,
            target,
            free,
            findings,
        } = match result {
            Ok(prepared) => prepared,
            Err(End::Failed(error)) => return self.fail(id, error),
            // It has another turn once the device can be used.
            Err(End::Stopped) => return false,
            Err(End::Unplugged | End::Locked | End::NotShared) => {
                let attempts = self.entries.get_mut(&id).map_or(0, |entry| {
                    entry.attempts += 1;
                    entry.attempts
                });
                return attempts >= MAX_ATTEMPTS && self.fail(id, TransferError::ConnectionEnds);
            }
        };
        let Some(entry) = self.entry(id) else {
            return false;
        };
        (entry.saved.total_files, entry.saved.total_bytes) = total;
        let is_open = matches!(entry.saved.decision, None | Some(OnConflict::Replace));
        // Whoever answered before there was a question means what is there now, except what
        // could be a copy.
        let is_first_look = entry.is_first_look();
        let missing = findings.missing.len();
        let is_missing = missing > 0
            && if is_first_look {
                findings.twins.is_empty()
            } else {
                missing == survey.conflicts
            };
        if is_open && is_missing {
            let outcome = entry.outcome();
            outcome.conflicts = missing;
            outcome.first_conflict = findings.missing.into_iter().min();
            return self.miss(id, is_first_look.then_some(findings.files));
        }
        if is_open && survey.conflicts > 0 && !(is_first_look && findings.twins.is_empty()) {
            let outcome = entry.outcome();
            outcome.conflicts = survey.conflicts;
            outcome.first_conflict = survey.first_conflict;
            return self.ask(id, findings.files);
        }
        // From now on, nothing else is covered.
        if entry.saved.decision == Some(OnConflict::Replace) && entry.question.is_none() {
            self.set_question(id, findings.files);
        }
        let mut all = reserved.get(&target).copied().unwrap_or_default();
        all.follow_with(survey.space);
        if survey.space.needed() > 0 && all.needed() > free {
            return self.fail(
                id,
                TransferError::NotEnoughSpace {
                    needed: all.needed(),
                    available: free,
                },
            );
        }
        if let Some(entry) = self.entry(id) {
            entry.prepared = Some((survey.space, target));
        }
        false
    }

    fn set_question(&mut self, id: u64, files: Answer) {
        let files = Arc::new(files);
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.question = Some(Arc::clone(&files));
            self.save(&[Record::Question { id, files }], false);
        }
    }

    /// Asks the user about these files. An older answer doesn't count any more. Returns
    /// whether something has to be saved.
    fn ask(&mut self, id: u64, mut files: Answer) -> bool {
        if !self.apply(id, Event::Conflict) {
            return false;
        }
        if let Some(entry) = self.entries.get_mut(&id) {
            // These are only the files that an older "Replace" didn't cover. The next one is
            // also about the others. Otherwise the user could be asked about them in turn,
            // without an end.
            if entry.saved.decision == Some(OnConflict::Replace)
                && let Some(older) = &entry.question
            {
                for (original, asked) in older.iter() {
                    files
                        .entry(original.clone())
                        .or_insert_with(|| asked.clone());
                }
            }
            entry.saved.decision = None;
        }
        self.number_question(id);
        // Before the question, so that a crash can't leave it with the older answer.
        self.save_entries(&[id]);
        self.set_question(id, files);
        true
    }

    /// Waits until an earlier copy can be looked up. The answer still counts, and is about
    /// `files` if nobody has looked before. Returns whether something has to be saved.
    fn miss(&mut self, id: u64, files: Option<Answer>) -> bool {
        if !self.apply(id, Event::Miss) {
            return false;
        }
        if let Some(files) = files {
            self.set_question(id, files);
        }
        self.number_question(id);
        true
    }

    fn number_question(&mut self, id: u64) {
        let number = self.next_id;
        if let Some(entry) = self.entry(id) {
            entry.saved.asked = number;
            self.next_id += 1;
        }
    }

    fn fail(&mut self, id: u64, error: TransferError) -> bool {
        if !self.apply(id, Event::Fail) {
            return false;
        }
        if let Some(entry) = self.entry(id) {
            entry.outcome().error = Some(error);
        }
        true
    }

    /// Notes an unfinished copy that is about to be created.
    pub(super) fn begin(&mut self, id: u64, copy: Unfinished) {
        if let Some(entry) = self.entry(id) {
            entry.begin(copy.clone());
            self.save(&[Record::Begin { id, copy }], false);
        }
    }

    /// Notes what recognises a complete copy that is about to get its final name. That isn't
    /// flushed: if a power failure takes it, the user is asked about the file.
    pub(super) fn mark(&mut self, id: u64, path: String, mark: Mark) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.mark(&path, mark.clone());
            self.save(&[Record::Mark { id, path, mark }], false);
        }
    }

    /// Whether a file that has the mark of this copy can only be this copy. If another one
    /// has the same mark, nobody can tell, and none of them counts from now on.
    ///
    /// That is rare. A device lets a transfer use a name only if it is free, so the earlier
    /// one of two marks is out of date. On the Mac, some disks use a number again.
    pub(super) fn is_only_mark(&mut self, id: u64, copy: &Unfinished) -> bool {
        let place = |saved: &Saved| StorageKey::new(&saved.device, &saved.storage);
        let Some(entry) = self.entries.get(&id) else {
            return false;
        };
        // The worker's copy of it can be older than a clash that another transfer has found.
        let mut known = entry.saved.unfinished.iter();
        let has_mark = |known: &Unfinished| {
            known.original.path == copy.original.path
                && known.mark.is_some()
                && known.mark == copy.mark
        };
        if !known.any(has_mark) {
            return false;
        }
        let storage = place(&entry.saved);
        let is_same = |other: &Unfinished, saved_at: &StorageKey| match (&other.mark, &copy.mark) {
            (Some(Mark::Device { path: other, .. }), Some(Mark::Device { path, .. })) => {
                fold(other) == fold(path) && *saved_at == storage
            }
            (Some(other), Some(mark)) => other == mark,
            _ => false,
        };
        let mut is_only = true;
        let mut same = Vec::new();
        for (other, entry) in &self.entries {
            if entry.saved.unfinished.is_empty() {
                continue;
            }
            let saved_at = place(&entry.saved);
            for (index, unfinished) in entry.saved.unfinished.iter().enumerate() {
                if is_same(unfinished, &saved_at) {
                    let is_own = *other == id && unfinished.original.path == copy.original.path;
                    is_only &= is_own;
                    same.push((*other, index));
                }
            }
        }
        if is_only {
            return true;
        }
        // Also the own one: a transfer can be looked at more than once.
        for (id, index) in &same {
            if let Some(entry) = self.entries.get_mut(id) {
                entry.saved.unfinished[*index].mark = None;
            }
        }
        let ids: Vec<_> = same.into_iter().map(|(id, _)| id).collect();
        self.save_entries(&ids);
        false
    }

    /// Notes a copied file. Returns whether that is saved.
    pub(super) fn add_file(&mut self, id: u64, file: SavedFile) -> bool {
        // This one is the note without which nothing is deleted. Losing the others in a
        // power failure costs time, but no file.
        let is_flushed = file.original_is == OriginalIs::Leaving;
        let Some(entry) = self.entry(id) else {
            return false;
        };
        entry.add_file(file.clone());
        self.save(&[Record::File { id, file }], is_flushed)
    }

    /// Notes that the last thing left to delete is the folder itself.
    pub(super) fn set_emptied(&mut self, id: u64) -> bool {
        let Some(entry) = self.entry(id) else {
            return false;
        };
        entry.saved.is_emptied = true;
        let record = entry.record();
        self.save(&[record], true)
    }

    /// Notes something else about a transfer, which is saved with its next state.
    pub(super) fn note(&mut self, id: u64, note: impl FnOnce(&mut TransferOutcome)) {
        if let Some(entry) = self.entry(id) {
            note(entry.outcome());
        }
    }

    /// An unfinished copy is gone, or has to stay as it is.
    pub(super) fn forget_unfinished(&mut self, id: u64, copies: &[Unfinished]) {
        if let Some(entry) = self.entry(id) {
            // The mark can be gone in the meantime.
            let is_it = |gone: &Unfinished, copy: &Unfinished| {
                (&gone.original, &gone.temporary) == (&copy.original, &copy.temporary)
            };
            let unfinished = &mut entry.saved.unfinished;
            unfinished.retain(|copy| !copies.iter().any(|gone| is_it(gone, copy)));
        }
    }

    /// Keeps only some of the unfinished copies.
    pub(super) fn retain_unfinished(&mut self, id: u64, keep: impl Fn(&Unfinished) -> bool) {
        if let Some(entry) = self.entry(id) {
            entry.saved.unfinished.retain(keep);
        }
    }

    /// Whether something of this original can still be unfinished.
    pub(super) fn has_unfinished(&self, id: u64, path: &str) -> bool {
        let entry = self.entries.get(&id);
        entry.is_some_and(|entry| {
            let mut copies = entry.saved.unfinished.iter();
            copies.any(|copy| copy.original.path == path)
        })
    }

    /// Whether a transfer goes on with the file that has this temporary name in this folder, or
    /// removes it.
    pub(super) fn is_noted(&self, wanted: &DevicePath, file: &str) -> bool {
        let wanted = wanted.to_string();
        let mut copies = self
            .entries
            .values()
            .flat_map(|entry| &entry.saved.unfinished);
        copies.any(|copy| {
            matches!(&copy.temporary, Temporary::Device { folder, name }
                if name == file && *folder == wanted)
        })
    }

    /// A device goes on with a file after so many bytes. Only if that is more than the last time
    /// has the attempt before this one achieved something.
    pub(super) fn went_on(&mut self, id: u64, wanted: &str, arrived: u64) {
        let Some(entry) = self.entry(id) else { return };
        let unfinished = &mut entry.saved.unfinished;
        let place = unfinished.iter().position(
            |copy| matches!(&copy.temporary, Temporary::Device { name, .. } if name == wanted),
        );
        let Some(place) = place else { return };
        // The last one is what is being copied now.
        unfinished[place..].rotate_left(1);
        let Some(copy) = unfinished.last_mut() else {
            return;
        };
        let was_doubted = std::mem::take(&mut copy.is_doubted);
        let has_more = arrived > copy.arrived;
        if has_more {
            copy.arrived = arrived;
            entry.attempts = 0;
        }
        if has_more || was_doubted {
            self.save_entries(&[id]);
        }
    }

    /// Notes that a device can't go on with a file. Returns whether that was noted already.
    pub(super) fn doubt(&mut self, id: u64, wanted: &str) -> bool {
        let entry = self.entry(id);
        let copy = entry.and_then(|entry| {
            let mut copies = entry.saved.unfinished.iter_mut();
            copies.find(
                |copy| matches!(&copy.temporary, Temporary::Device { name, .. } if name == wanted),
            )
        });
        let Some(copy) = copy else { return true };
        let was_doubted = std::mem::replace(&mut copy.is_doubted, true);
        self.save_entries(&[id]);
        was_doubted
    }

    /// None of the unfinished copies of this original has got its final name. A mark that
    /// stayed could match a file of the user, because some disks use a number again.
    pub(super) fn forget_marks(&mut self, id: u64, path: &str) {
        if let Some(entry) = self.entry(id) {
            let copies = entry.saved.unfinished.iter_mut();
            for copy in copies.filter(|copy| copy.original.path == path) {
                copy.mark = None;
            }
            self.save_entries(&[id]);
        }
    }

    /// There can be another unfinished copy of this original, with the replaced file in it.
    pub(super) fn keep_unfinished(&mut self, id: u64, path: &str) {
        if let Some(entry) = self.entry(id) {
            for copy in &mut entry.saved.unfinished {
                copy.is_repeated |= copy.original.path == path;
            }
            self.save_entries(&[id]);
        }
    }

    /// The original isn't what it was when it was added. The next attempt takes it as it
    /// is.
    pub(super) fn set_original(&mut self, id: u64, route: Route) {
        if let Some(entry) = self.entry(id) {
            entry.saved.route = Arc::new(route);
        }
    }

    pub(super) fn finish_cleaning(&mut self, id: u64) {
        self.save_entries(&[id]);
        self.forget_if_over();
    }

    /// A transfer that had its turn is over, for now or for good.
    /// `goes_on` is whether the next attempt certainly continues in the middle of a file.
    /// Returns how far the whole operation is now.
    pub(super) fn finish(
        &mut self,
        id: u64,
        end: Result<(), End>,
        findings: Findings,
        goes_on: bool,
    ) -> Option<MacProgress> {
        self.read_progress(id, None);
        self.running.remove(&id);
        let entry = self.entry(id)?;
        let run = entry.run.take()?;
        entry.prepared = None;
        let has_advanced = entry.files.len() > run.files_before || goes_on && run.transferred > 0;
        entry.attempts = if has_advanced { 0 } else { entry.attempts + 1 };
        // With "Replace", only what the answer doesn't cover is skipped.
        let is_open = matches!(entry.saved.decision, None | Some(OnConflict::Replace));
        let attempts = entry.attempts;
        let outcome = entry.outcome();
        let event = match end {
            Ok(()) if is_open && outcome.skipped > 0 => {
                outcome.conflicts = std::mem::take(&mut outcome.skipped);
                if findings.missing.len() == outcome.conflicts {
                    Event::Miss
                } else {
                    Event::Conflict
                }
            }
            Ok(()) if outcome.failed > 0 => Event::Fail,
            Ok(()) => Event::Finish,
            Err(End::Failed(error)) => {
                outcome.error = Some(error);
                Event::Fail
            }
            Err(End::Stopped) => Event::Quit,
            Err(End::Unplugged | End::Locked | End::NotShared) if attempts >= MAX_ATTEMPTS => {
                outcome.error = Some(TransferError::ConnectionEnds);
                Event::Fail
            }
            Err(End::Unplugged) => Event::Unplug,
            Err(End::Locked) => Event::Lock,
            Err(End::NotShared) => Event::Withhold,
        };
        // What the user wanted comes first, unless everything is done anyway.
        let event = match (run.wish, event) {
            (_, Event::Finish) => Event::Finish,
            (Some(Wish::Cancel), _) => Event::Cancel,
            (Some(Wish::Pause), Event::Quit | Event::Unplug | Event::Lock | Event::Withhold) => {
                Event::Pause
            }
            (_, event) => event,
        };
        match event {
            Event::Conflict => self.ask(id, findings.files),
            Event::Miss => self.miss(id, None),
            event => self.apply(id, event),
        };
        self.pause_doubtful(id);
        self.follow_link(id);
        self.save_entries(&[id]);
        // Afterwards, nobody knows any more about what failed and was cleared from the list.
        let report = self.report(id);
        self.forget_if_over();
        report
    }

    /// Something went wrong that never should. The transfers of this task fail, so that
    /// it doesn't happen again and again.
    pub(super) fn fail_task(&mut self, ids: &[u64]) {
        for id in ids {
            if self.running.contains(id) {
                self.finish(
                    *id,
                    Err(End::Failed(TransferError::Internal)),
                    Findings::default(),
                    false,
                );
                continue;
            }
            let is_preparing = |entry: &mut Entry| entry.preparing.take().is_some();
            if self.entries.get_mut(id).is_some_and(is_preparing) {
                self.fail(*id, TransferError::Internal);
            }
        }
        self.save_entries(ids);
    }

    /// Takes over the progress of a running transfer. `now` counts from any moment.
    fn read_progress(&mut self, id: u64, now: Option<Duration>) {
        let run = self.entries.get(&id).and_then(|entry| entry.run.as_ref());
        let Some(progress) = run.and_then(Running::progress) else {
            return;
        };
        let Some(entry) = self.entry(id) else {
            return;
        };
        (entry.saved.total_files, entry.saved.total_bytes) =
            (progress.total_files, progress.total_bytes);
        (entry.files_done, entry.bytes) = (progress.files, progress.bytes);
        if let Some(run) = &mut entry.run {
            run.transferred = progress.transferred;
            if let Some(now) = now {
                let missing = progress.total_bytes.saturating_sub(progress.bytes);
                entry.speed = run.pace.update(now, progress.transferred, missing);
            }
        }
        if progress.bytes >= progress.total_bytes {
            self.apply(id, Event::Arrive);
        }
    }

    /// What a phone can show about the operation that this transfer belongs to.
    pub(super) fn report(&self, id: u64) -> Option<MacProgress> {
        let this = self.entries.get(&id)?;
        let direction = match &*this.saved.route {
            Route::ToMac { .. } => Direction::ToMac,
            Route::ToDevice { .. } => Direction::ToPhone,
        };
        // The newest is the one that is copied now.
        let path = this.saved.unfinished.last();
        let name = path.and_then(|copy| copy.original.path.rsplit('/').next());
        let mut report = MacProgress {
            direction,
            name: name.and_then(ferry_messages::Name::new),
            files_done: 0,
            files: 0,
            bytes_done: 0,
            bytes: 0,
            speed: this.speed.map(|(speed, _)| speed),
            is_complete: true,
        };
        for entry in self.entries.values() {
            if entry.saved.operation != this.saved.operation {
                continue;
            }
            let outcome = &entry.saved.outcome;
            report.is_complete &= entry.state == TransferState::Done
                && outcome.failed + outcome.skipped + outcome.left_out == 0;
            if matches!(entry.state, TransferState::Canceled | TransferState::Paused) {
                continue;
            }
            let (files_done, files, bytes_done, bytes) =
                match entry.run.as_ref().and_then(Running::progress) {
                    Some(now) => (now.files, now.total_files, now.bytes, now.total_bytes),
                    None => (
                        entry.files_done,
                        entry.saved.total_files,
                        entry.bytes,
                        entry.saved.total_bytes,
                    ),
                };
            report.files_done += u64::try_from(files_done).unwrap_or(u64::MAX);
            report.files += u64::try_from(files).unwrap_or(u64::MAX);
            report.bytes_done = report.bytes_done.saturating_add(bytes_done);
            report.bytes = report.bytes.saturating_add(bytes);
        }
        Some(report)
    }

    /// The first snapshot that shows everything that has happened.
    #[cfg(test)]
    pub(super) fn next_revision(&self) -> u64 {
        self.revision + u64::from(self.is_changed)
    }

    #[cfg(test)]
    pub(super) fn question(&self, id: TransferId) -> Option<QuestionId> {
        self.entries.get(&id.0)?.transfer().question
    }

    #[cfg(test)]
    pub(super) fn state(&self, id: u64) -> Option<TransferState> {
        self.entries.get(&id).map(|entry| entry.state)
    }

    #[cfg(test)]
    pub(super) fn last(&self) -> TransferId {
        TransferId(*self.entries.keys().last().unwrap())
    }

    /// Whether nothing happens until something changes.
    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        let has_task = |device| self.find_task(device).is_some();
        self.workers.is_empty() && !self.devices.iter().any(has_task)
    }

    /// Whether [`snapshot`](Self::snapshot) could have something new.
    pub(super) fn has_news(&self) -> bool {
        self.is_changed || self.is_running()
    }

    /// The state to tell the app, if there is something new.
    pub(super) fn snapshot(&mut self, now: Duration) -> Option<QueueSnapshot> {
        for id in self.running.iter().copied().collect::<Vec<_>>() {
            self.read_progress(id, Some(now));
        }
        if !std::mem::take(&mut self.is_changed) {
            return None;
        }
        self.revision += 1;
        let entries = self.entries.values();
        Some(QueueSnapshot {
            revision: self.revision,
            transfers: entries
                .filter(|entry| !entry.saved.is_cleared)
                .map(Entry::transfer)
                .collect(),
            is_unsaved: self.is_unsaved,
        })
    }
}

/// Lets nothing replace a copy that was made before a restart.
fn remember(ledger: &Ledger, saved: &Saved, file: &SavedFile) {
    match &*saved.route {
        Route::ToMac { into, .. } => {
            let mut folders: Vec<_> = file.copy.split('/').map(String::from).collect();
            if let Some((name, numbers)) = folders.pop().zip(file.numbers) {
                let copy = MacCopy {
                    into: Path::new(into).into(),
                    folders,
                    name,
                    numbers,
                };
                ledger.add_on_mac(copy);
            }
        }
        Route::ToDevice { .. } => {
            let copy = DeviceCopy {
                path: file.copy.clone(),
                size: file.original.size,
                modified: file.modified,
            };
            // The guard mustn't miss it if somebody says that this is another phone after all.
            let others = saved
                .known_as
                .iter()
                .filter(|id| **id != saved.device.key());
            for id in others.map(|id| DeviceId::new(id.clone())) {
                let storage = StorageKey::new(&id, &saved.storage);
                ledger.add_on_device(&storage, &copy);
            }
            ledger.add_on_device(&StorageKey::new(&saved.device, &saved.storage), &copy);
        }
    }
}

/// Whether a transfer is about a single file, and that was copied.
fn is_complete(route: &Route, has_copied: impl Fn(&str) -> bool) -> bool {
    match route {
        Route::ToMac { original, kind, .. } => {
            matches!(kind, EntryKind::File { .. }) && has_copied(&original.to_string())
        }
        // A file in a folder has the folder's name before its own.
        Route::ToDevice { original, .. } => {
            let name = original.file_name().and_then(|name| name.to_str());
            name.is_some_and(has_copied)
        }
    }
}

/// The path, the size and the date of the photo that a transfer was added for.
fn planned_photo(route: &Route) -> Option<(&DevicePath, u64, DateTime)> {
    match route {
        Route::ToMac {
            original,
            kind: EntryKind::File { size },
            modified,
            ..
        } => Some((original, *size, (*modified)?)),
        _ => None,
    }
}

/// A transfer that has imported something that isn't in the history yet.
pub(super) struct Unremembered {
    pub(super) id: u64,
    pub(super) place: Place,
    /// Empty if the phone gives no date.
    pub(super) photos: Vec<Photo>,
}

/// Photos by path and size, with their dates and the storages that they are on.
#[derive(Default)]
pub(super) struct WaitingImports(HashMap<(String, u64), Vec<WaitingImport>>);

/// When it was taken, and where it is.
type WaitingImport = (Option<DateTime>, Storage);

impl WaitingImports {
    pub(super) fn contains(&self, storage: &Storage, item: &ImportItem) -> bool {
        let photo = (item.path.to_string(), item.size);
        let mut waiting = self.0.get(&photo).into_iter().flatten();
        let key = |storage: &Storage| (storage.name.clone(), storage.removable, storage.capacity);
        waiting.any(|(date, other)| {
            if *date == item.modified && key(other) == key(storage) {
                return true;
            }
            // Added for the other connection of the phone.
            let has_zone = |date: DateTime| date.utc_offset_minutes.is_some();
            date.zip(item.modified).is_some_and(|(a, b)| {
                has_zone(a) != has_zone(b)
                    && other.removable == storage.removable
                    && a.can_be(b, storage.removable)
            })
        })
    }
}

enum Next {
    Clean(u64),
    Prepare(Vec<u64>),
    Run(u64),
}

impl Job {
    /// The photo that this imports, as it was when it was added.
    pub(super) fn photo(&self) -> Option<Photo> {
        match &*self.route {
            Route::ToMac {
                original,
                kind: EntryKind::File { size },
                modified,
                ..
            } => Photo::new(original.to_string(), *size, *modified),
            _ => None,
        }
    }

    /// Whether there is nothing left to do, although nobody has noted that.
    pub(super) fn is_complete(&self) -> bool {
        is_complete(&self.route, |path| self.files.contains_key(path))
    }
}

impl Entry {
    fn begin(&mut self, copy: Unfinished) {
        let mut copy = copy;
        // On the Mac, the name of the unfinished copy is the same each time, unless the device
        // has given its storage another number. Then the earlier one has to be removed too.
        let unfinished = &mut self.saved.unfinished;
        if let Temporary::Device { .. } = copy.temporary {
            // It goes on under the same name.
            unfinished.retain(|other| {
                (&other.original.path, &other.temporary) != (&copy.original.path, &copy.temporary)
            });
        }
        if let Temporary::Mac { .. } = copy.temporary {
            unfinished.retain_mut(|other| {
                if other.original.path != copy.original.path {
                    return true;
                }
                let is_same = other.temporary == copy.temporary;
                copy.is_repeated |= is_same;
                other.is_repeated = true;
                !is_same
            });
        }
        self.saved.unfinished.push(copy);
    }

    fn mark(&mut self, path: &str, mark: Mark) {
        let mut copies = self.saved.unfinished.iter_mut().rev();
        if let Some(copy) = copies.find(|copy| copy.original.path == path) {
            copy.mark = Some(mark);
        }
    }
}

impl Running {
    fn progress(&self) -> Option<Progress> {
        *self.cell.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn written(&self) -> u64 {
        self.progress().map_or(0, |progress| progress.transferred)
    }
}
