// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the [`App`] does on the page that shows what fills a phone (STO-1 to STO-8).

use std::collections::HashSet;
use std::time::Duration;

use crossterm::event::KeyCode;
use ferry_core::{
    Amount, DateTime, DeviceId, DevicePath, EntryKind, FileType, NewOperation, Route, Shares,
    Storage, StorageId, UsageFile, UsageFiles, UsageFilter, UsagePlace, UsageSnapshot, UsageState,
};
use ferry_link::clock;
use jiff::ToSpan;

use super::{App, Effect, Overlay, Phone, Status, Tone, same_storage};
use crate::screen::pane::{Item, Place, Reading};
use crate::screen::words;

/// So many files are listed at most. The filters lead to the others.
pub const MOST: usize = 500;

/// From which size on a file is large.
const SIZES: [u64; 3] = [100_000_000, 500_000_000, 1_000_000_000];

/// After this, other apps may have changed much on the phone.
const LONG: Duration = Duration::from_mins(5);

/// A folder could break the connection each time. Then this would never end.
const MOST_LOSSES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    Large,
    Old,
    Downloads,
    Screenshots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Reading,
    /// Something is being copied.
    Waiting,
    Stopped,
    Complete,
}

/// What fills one storage. It keeps what was found while the user looks at something else.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "they have nothing to do with each other"
)]
pub struct Usage {
    pub device: DeviceId,
    /// As it was when the phone was ready last.
    pub storage: Storage,
    /// The connection that is read over.
    connections: u64,
    /// Tells answers about another storage, or from an earlier reading, apart.
    pub request: u64,
    /// Goes up when the phone or the card can be another one.
    age: u64,
    /// What the page shows. While everything is read again, that is still the last result.
    pub found: Option<UsageSnapshot>,
    /// How the reading goes, and how many files it has found.
    pub state: Option<UsageState>,
    read: u64,
    /// `found` and `files` are from the last reading.
    pub is_rereading: bool,
    /// The largest ones that fit, and the largest one first.
    pub files: Vec<UsageFile>,
    /// All that fit, also those that aren't in the list.
    pub all: Amount,
    pub file_type: Option<FileType>,
    pub quick: Option<Quick>,
    /// For [`Quick::Large`].
    pub least: u64,
    /// Tells answers for another filter apart.
    search: u64,
    /// The list is still the one of the last filter.
    pub is_filtering: bool,
    is_stopped: bool,
    /// Something was changed on the phone since it was read.
    is_outdated: bool,
    /// The phone couldn't be used meanwhile.
    was_away: bool,
    /// When that began, on a clock that goes on during sleep.
    away_since: Option<Duration>,
    /// How often the connection was lost since more was found, and what was found until then.
    losses: (u32, u64),
    pub cursor: usize,
    /// The first row that is seen, and how many there are. The view says so.
    pub top: usize,
    pub height: usize,
    marks: HashSet<DevicePath>,
}

/// Files that the user wants to delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doomed {
    age: u64,
    pub files: Vec<UsageFile>,
}

/// Files that are to be deleted on a phone, each with its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deletion {
    pub device: DeviceId,
    pub storage: StorageId,
    pub files: Vec<UsageFile>,
}

impl Usage {
    /// The phone is listed under another ID from now on.
    pub(super) fn now_is(&mut self, device: DeviceId) {
        self.device = device;
        self.age += 1;
        self.was_away = true;
        self.is_outdated = true;
    }

    fn new(phone: &Phone, storage: Storage, request: u64) -> Self {
        Self {
            device: phone.id.clone(),
            storage,
            connections: phone.connections,
            request,
            age: request,
            found: None,
            state: None,
            read: 0,
            is_rereading: false,
            files: Vec::new(),
            all: Amount::default(),
            file_type: None,
            quick: None,
            least: SIZES[0],
            search: 0,
            is_filtering: false,
            is_stopped: false,
            is_outdated: false,
            was_away: false,
            away_since: None,
            losses: (0, 0),
            cursor: 0,
            top: 0,
            height: 10,
            marks: HashSet::new(),
        }
    }

    pub fn has_only_photos(&self) -> bool {
        self.storage.shares != Shares::AllFiles
    }

    /// The types that anything is known about.
    pub fn types(&self) -> Vec<(FileType, Amount)> {
        let none = FileType::ALL.map(|file_type| (file_type, Amount::default()));
        let all = self.found.as_ref().map_or(none, |found| found.types);
        let known = if self.has_only_photos() { 2 } else { all.len() };
        all[..known].to_vec()
    }

    pub fn count(&self) -> u64 {
        self.types().iter().map(|(_, amount)| amount.count).sum()
    }

    /// What is used and in none of the files.
    pub fn rest(&self) -> u64 {
        let used = self.storage.capacity.saturating_sub(self.storage.free);
        let found = self.found.as_ref();
        found.map_or(used, |found| found.rest(&self.storage))
    }

    pub fn progress(&self) -> Progress {
        match &self.state {
            Some(UsageState::Complete) => Progress::Complete,
            Some(UsageState::Failed(_)) => Progress::Stopped,
            _ if self.is_stopped => Progress::Stopped,
            Some(UsageState::GivesWay) => Progress::Waiting,
            Some(UsageState::Reading | UsageState::Paused) | None => Progress::Reading,
        }
    }

    /// What the page shows is everything.
    pub fn is_whole(&self) -> bool {
        (self.found.as_ref()).is_some_and(|found| found.state == UsageState::Complete)
    }

    /// Reading goes on only if the user wants it.
    pub fn is_given_up(&self) -> bool {
        self.losses.0 > MOST_LOSSES
    }

    pub fn is_marked(&self, file: &UsageFile) -> bool {
        self.marks.contains(&file.path)
    }

    pub fn marked(&self) -> impl Iterator<Item = &UsageFile> {
        self.files.iter().filter(|file| self.is_marked(file))
    }

    /// The marked files, or else the one that the user is on.
    fn chosen(&self) -> Vec<UsageFile> {
        let mut chosen: Vec<_> = self.marked().cloned().collect();
        if chosen.is_empty() {
            chosen.extend(self.files.get(self.cursor).cloned());
        }
        chosen
    }

    fn filter(&self) -> UsageFilter {
        let mut filter = UsageFilter {
            file_type: self.file_type,
            ..UsageFilter::default()
        };
        match self.quick {
            Some(Quick::Large) => filter.at_least = self.least,
            Some(Quick::Old) => filter.unchanged_since = a_year_ago(),
            Some(Quick::Downloads) => filter.place = Some(UsagePlace::Downloads),
            Some(Quick::Screenshots) => filter.place = Some(UsagePlace::Screenshots),
            None => {}
        }
        filter
    }

    fn go_to(&mut self, row: usize) {
        self.cursor = row.min(self.files.len().saturating_sub(1));
    }

    /// Keeps the cursor in sight.
    pub fn scroll(&mut self) {
        let height = self.height.max(1);
        self.top = (self.top.min(self.cursor))
            .max((self.cursor + 1).saturating_sub(height))
            .min(self.files.len().saturating_sub(height));
    }

    fn show(&mut self, found: UsageFiles) {
        let same = |file: &&UsageFile, new: &UsageFile| {
            (&file.path, file.size, &file.modified) == (&new.path, new.size, &new.modified)
        };
        // Nothing ever happens to a file that nobody sees, or that is another one now.
        let marked: Vec<_> = self.marked().cloned().collect();
        self.marks = (found.files.iter())
            .filter(|new| marked.iter().any(|file| same(&file, new)))
            .map(|file| file.path.clone())
            .collect();
        // Who hasn't moved yet stays at the top while more files come.
        let here = self.files.get(self.cursor).filter(|_| self.cursor > 0);
        let here = here.and_then(|here| found.files.iter().position(|new| new.path == here.path));
        self.files = found.files;
        self.all = found.all;
        self.go_to(here.unwrap_or(self.cursor));
    }

    fn forget_files(&mut self) {
        self.found = None;
        self.state = None;
        self.is_rereading = false;
        self.files.clear();
        self.marks.clear();
        self.all = Amount::default();
        self.cursor = 0;
    }
}

/// The phone gives its local time. That is nearly always the one of the Mac.
fn a_year_ago() -> Option<DateTime> {
    let now = jiff::tz::TimeZone::system().to_datetime(jiff::Timestamp::now());
    let then = now.checked_sub(1.year()).ok()?;
    let part = |number: i8| u8::try_from(number).unwrap_or(1);
    Some(DateTime::new(
        (
            u16::try_from(then.year()).ok()?,
            part(then.month()),
            part(then.day()),
        ),
        (part(then.hour()), part(then.minute()), part(then.second())),
        None,
    ))
}

impl App {
    /// The page, if it is open.
    pub fn usage_page(&self) -> Option<&Usage> {
        self.usage.as_ref().filter(|_| self.is_usage_open)
    }

    /// Why the storage on the page can't be used. The first line is a title.
    pub fn usage_problem(&self, usage: &Usage) -> Option<Vec<String>> {
        let phone = self.phone(&usage.device);
        match phone.map(|phone| &phone.status) {
            Some(Status::Ready(all)) if same_storage(&usage.storage, all).is_some() => None,
            Some(Status::Ready(_)) => Some(vec![words::STORAGE_GONE.into()]),
            status => {
                let name = self.name(&usage.device);
                let mut lines = words::problem(&name, status, None);
                // What the keys of a pane do isn't what they do here.
                lines.retain(|line| !line.starts_with('['));
                Some(lines)
            }
        }
    }

    fn can_measure(&self) -> bool {
        self.is_usage_open
            && self
                .usage
                .as_ref()
                .is_some_and(|usage| self.usage_problem(usage).is_none())
    }

    pub(super) fn show_usage(&mut self) {
        // The storage that the user looks at.
        let sides = [self.active, 1 - self.active];
        let shown = sides
            .iter()
            .find_map(|&side| match &self.panes[side].place {
                Place::Phone {
                    device,
                    storage: Some(storage),
                    ..
                } if self.is_usable(side) => Some((device.clone(), storage.clone())),
                _ => None,
            });
        let Some((device, storage)) = shown.or_else(|| self.ready_storages().into_iter().next())
        else {
            self.say(Tone::Bad, words::NO_READY_PHONE);
            return;
        };
        self.open_usage(&device, storage);
    }

    fn open_usage(&mut self, device: &DeviceId, storage: Storage) {
        self.is_filtering = false;
        self.is_usage_open = true;
        let is_same = self.usage.as_ref().is_some_and(|usage| {
            let same = same_storage(&usage.storage, std::slice::from_ref(&storage));
            usage.device == *device && same.is_some()
        });
        if !is_same {
            let Some(phone) = self.phone(device) else {
                return;
            };
            let usage = Usage::new(phone, storage, self.usages + 1);
            self.usages += 1;
            self.usage = Some(usage);
            self.measure();
        } else if (self.usage.as_ref()).is_some_and(|usage| usage.is_outdated && !usage.is_stopped)
        {
            self.measure_again();
        } else {
            self.go_on();
        }
    }

    fn close_usage(&mut self) {
        self.is_usage_open = false;
        self.effects.push(Effect::StopMeasuring);
    }

    /// Storages of all phones that can be used.
    fn ready_storages(&self) -> Vec<(DeviceId, Storage)> {
        let storages = self.phones.iter().flat_map(|phone| {
            let storages = match &phone.status {
                Status::Ready(storages) => storages.as_slice(),
                _ => &[],
            };
            storages.iter().map(|s| (phone.id.clone(), s.clone()))
        });
        storages.collect()
    }

    // Reading

    /// Begins to read the storage.
    fn measure(&mut self) {
        if let Some(usage) = &mut self.usage {
            usage.search += 1;
            self.effects.push(Effect::Measure {
                request: usage.request,
                device: usage.device.clone(),
                storage: usage.storage.id,
                search: usage.search,
                filter: usage.filter(),
            });
        }
    }

    /// Reads everything again. What was found before stays until this is complete.
    fn measure_again(&mut self) {
        if !self.can_measure() {
            return;
        }
        self.usages += 1;
        if let Some(usage) = &mut self.usage {
            usage.request = self.usages;
            usage.is_rereading = usage.found.is_some();
            usage.state = None;
            usage.read = 0;
            usage.is_stopped = false;
            usage.is_outdated = false;
            self.measure();
        }
    }

    fn go_on(&mut self) {
        let is_wanted = (self.usage.as_ref())
            .is_some_and(|usage| !usage.is_stopped && usage.progress() != Progress::Complete);
        if is_wanted && self.can_measure() {
            self.effects.push(Effect::GoOnMeasuring);
        }
    }

    pub(super) fn measured(
        &mut self,
        request: u64,
        search: u64,
        found: UsageSnapshot,
        files: UsageFiles,
    ) {
        let Some(usage) = self.usage.as_mut().filter(|usage| usage.request == request) else {
            return;
        };
        let has_failed = |state: &UsageState| matches!(state, UsageState::Failed(_));
        if has_failed(&found.state) && !usage.state.as_ref().is_some_and(has_failed) {
            // The watch finds out what is wrong with the phone, and the page shows that.
            self.effects.push(Effect::Check);
        }
        usage.read = found.types.iter().map(|(_, amount)| amount.count).sum();
        usage.state = Some(found.state.clone());
        let is_complete = found.state == UsageState::Complete;
        if is_complete {
            usage.losses = (0, 0);
        }
        if usage.search != search {
            // Only the numbers are right, but they belong to the list.
            if !usage.is_rereading {
                usage.found = Some(found);
            }
            return;
        }
        // Only the new reading can answer to another filter.
        if usage.is_rereading && !is_complete && !usage.is_filtering {
            return;
        }
        usage.is_rereading = false;
        usage.is_filtering = false;
        usage.found = Some(found);
        usage.show(files);
    }

    /// Something was changed on this phone, but not by the page itself.
    pub(super) fn usage_changed(&mut self, device: &DeviceId) {
        if let Some(usage) = self.usage.as_mut().filter(|u| u.device == *device) {
            usage.is_outdated = true;
        }
    }

    /// Reads again once nothing else is going to change.
    pub(super) fn update_usage(&mut self) {
        // Whoever has stopped it wants to go on by themselves.
        let is_outdated =
            (self.usage.as_ref()).is_some_and(|usage| usage.is_outdated && !usage.is_stopped);
        if is_outdated && self.overlay.is_none() && !self.is_busy() && !self.changing {
            self.measure_again();
        }
    }

    /// Call this after every change of the phones.
    pub(super) fn usage_follows_phone(&mut self) {
        let is_open = self.is_usage_open;
        let Some(usage) = &mut self.usage else {
            return;
        };
        let phone = self.phones.iter().find(|phone| phone.id == usage.device);
        let ready = phone.and_then(|phone| match &phone.status {
            Status::Ready(storages) => Some((phone.connections, storages)),
            _ => None,
        });
        let Some((connections, storages)) = ready else {
            if phone.is_none_or(|phone| phone.status == Status::Away) {
                // It can be used with something else until it comes back.
                let since = *usage.away_since.get_or_insert_with(clock::now);
                let is_long = clock::now().saturating_sub(since) > LONG;
                usage.is_outdated |= is_long || usage.progress() == Progress::Complete;
            }
            usage.was_away = true;
            return;
        };
        let Some(now) = same_storage(&usage.storage, storages).cloned() else {
            // Another card can get the same number.
            usage.was_away = true;
            usage.age += 1;
            usage.is_outdated = true;
            usage.forget_files();
            self.effects.push(Effect::StopMeasuring);
            return;
        };
        let is_other = (now.id, now.shares) != (usage.storage.id, usage.storage.shares);
        let is_new = connections != usage.connections;
        let was_away = std::mem::take(&mut usage.was_away);
        let was_complete = usage.progress() == Progress::Complete;
        let since = usage.away_since.take();
        usage.is_outdated |= since.is_some_and(|since| clock::now().saturating_sub(since) > LONG);
        usage.storage = now;
        usage.connections = connections;
        if is_new {
            // It may be another phone that looks the same.
            usage.age += 1;
            usage.marks.clear();
        }
        if is_other {
            usage.age += 1;
            usage.is_outdated = true;
            usage.forget_files();
            if usage.has_only_photos()
                && !matches!(usage.file_type, Some(FileType::Photo | FileType::Video))
            {
                usage.file_type = None;
            }
        }
        if !is_open || !(is_new || is_other || was_away) {
            return;
        }
        // Also before everything is read again, or a folder that breaks the connection would do that
        // for ever.
        if !was_complete && !usage.is_stopped {
            let count = usage.read;
            usage.losses = if count > usage.losses.1 {
                (1, count)
            } else {
                (usage.losses.0 + 1, usage.losses.1)
            };
            usage.is_stopped = usage.is_given_up();
        }
        if usage.is_stopped {
            return;
        }
        if usage.is_outdated {
            self.measure_again();
        } else {
            self.go_on();
        }
    }

    // Keys

    pub(super) fn usage_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Char('s' | 'q') => self.close_usage(),
            KeyCode::Char('t') => self.show_transfers(),
            KeyCode::Char('p') => self.pause_or_resume(),
            KeyCode::Char('d') => self.next_storage(),
            KeyCode::Char('?') | KeyCode::F(1) => self.overlay = Some(Overlay::Help),
            KeyCode::F(10) => self.ask_to_quit(),
            _ if !self.can_measure() => {}
            // It is over in a moment. The list doesn't have what the user has just chosen.
            KeyCode::Char('c' | 'D' | '*' | ' ') | KeyCode::F(5 | 8) | KeyCode::Enter
                if self.usage.as_ref().is_some_and(|usage| usage.is_filtering) => {}
            KeyCode::Char('a') => self.show_sharing(),
            KeyCode::Char('x') => self.stop_or_go_on(),
            KeyCode::Char('c') | KeyCode::F(5) => self.copy_files(),
            KeyCode::Char('D') | KeyCode::F(8) => self.ask_to_delete_files(),
            KeyCode::Enter => self.show_in_folder(),
            _ => {
                if let Some(usage) = &mut self.usage
                    && usage_filter_key(usage, code)
                {
                    usage.search += 1;
                    usage.is_filtering = true;
                    self.effects.push(Effect::ListFiles {
                        search: usage.search,
                        filter: usage.filter(),
                    });
                }
            }
        }
    }

    fn next_storage(&mut self) {
        let all = self.ready_storages();
        let here = self.usage.as_ref().and_then(|usage| {
            all.iter().position(|(device, storage)| {
                *device == usage.device && storage.id == usage.storage.id
            })
        });
        let next = here.map_or(0, |row| (row + 1) % all.len());
        if let Some((device, storage)) = all.get(next).cloned() {
            self.open_usage(&device, storage);
        }
    }

    fn stop_or_go_on(&mut self) {
        let Some(usage) = &mut self.usage else {
            return;
        };
        match usage.progress() {
            Progress::Complete => self.measure_again(),
            Progress::Reading | Progress::Waiting => {
                usage.is_stopped = true;
                self.effects.push(Effect::StopMeasuring);
            }
            Progress::Stopped => {
                usage.is_stopped = false;
                usage.losses = (0, 0);
                if usage.is_outdated {
                    self.measure_again();
                } else {
                    self.go_on();
                }
            }
        }
    }

    fn show_in_folder(&mut self) {
        let Some((place, item)) = (self.usage.as_ref())
            .and_then(|usage| usage.files.get(usage.cursor))
            .and_then(|file| self.place_of(file))
        else {
            return;
        };
        let device = place.device().cloned();
        let is_there = |side: &usize| self.panes[*side].place.device() == device.as_ref();
        // Never in place of the folder on the Mac, if there is another pane.
        let is_phone = |side: &usize| !matches!(self.panes[*side].place, Place::Mac(_));
        let side = [0, 1].into_iter().find(is_there);
        let side = side.or_else(|| [0, 1].into_iter().find(is_phone));
        let side = side.unwrap_or(1);
        if item.name.starts_with('.') && !self.shows_hidden {
            self.toggle_hidden();
        }
        self.close_usage();
        self.active = side;
        self.open(side, place, Some(item.name));
    }

    /// The folder of a file, and the file as it is there.
    pub fn place_of(&self, file: &UsageFile) -> Option<(Place, Item)> {
        let usage = self.usage.as_ref()?;
        let place = Place::Phone {
            device: usage.device.clone(),
            storage: Some(usage.storage.clone()),
            path: file.path.clone(),
        };
        let (folder, name) = place.parent()?;
        let item = Item {
            name,
            kind: EntryKind::File { size: file.size },
            modified: file.modified,
            is_link: false,
        };
        Some((folder, item))
    }

    // Copying

    fn copy_files(&mut self) {
        if let Err(reason) = self.start_copying_files() {
            self.say(Tone::Bad, reason);
        }
    }

    fn start_copying_files(&mut self) -> Result<(), String> {
        if let Some(reason) = &self.no_queue {
            return Err(reason.clone());
        }
        if self.changing {
            return Err(words::STILL_CHANGING.into());
        }
        let usage = self.usage.as_ref().ok_or(words::NOTHING_CHOSEN)?;
        let sides = [self.active, 1 - self.active];
        let mut panes = sides.iter().map(|&side| &self.panes[side]);
        let mac = panes.find_map(|pane| match &pane.place {
            Place::Mac(folder) => Some((folder.clone(), &pane.reading)),
            _ => None,
        });
        let (into, reading) = mac.ok_or(words::NO_MAC_PANE)?;
        if matches!(reading, Reading::Failed(_)) {
            return Err(words::OTHER_PANE_UNREADABLE.into());
        }
        let files = usage.chosen();
        if files.is_empty() {
            return Err(words::NOTHING_CHOSEN.into());
        }
        let count = files.len();
        let items = files.into_iter().map(|file| Route::ToMac {
            original: file.path,
            kind: EntryKind::File { size: file.size },
            modified: file.modified,
            into: into.clone(),
        });
        let operation = NewOperation {
            device: usage.device.clone(),
            device_name: self
                .phone(&usage.device)
                .and_then(|phone| phone.model.clone()),
            storage: usage.storage.clone(),
            moves: false,
            on_conflict: None,
            items: items.collect(),
        };
        let text = words::added(count, false, &self.place_name(&Place::Mac(into)));
        self.effects.push(Effect::Add(operation));
        if let Some(usage) = &mut self.usage {
            usage.marks.clear();
        }
        self.say(Tone::Plain, text);
        Ok(())
    }

    // Deleting

    /// Says why these files can't be deleted now.
    fn why_not_delete(&self, files: &[UsageFile]) -> Option<String> {
        let usage = self.usage.as_ref()?;
        if usage.has_only_photos() {
            return Some(words::only_photos(&self.name(&usage.device)));
        }
        if self.changing {
            return Some(words::STILL_CHANGING.into());
        }
        if self.is_adding() {
            return Some(words::STILL_ADDING.into());
        }
        // There can be very many transfers, and very many files.
        let unfinished =
            (self.jobs.iter()).filter(|job| !job.state.is_finished() && job.device == usage.device);
        let copied: HashSet<String> = unfinished
            .map(|job| match &job.route {
                Route::ToMac { original, .. } => original.to_string(),
                Route::ToDevice { into, .. } => into.to_string(),
            })
            .collect();
        files.iter().find_map(|file| {
            // The file, or a folder that it is in.
            let mut path = String::new();
            let mut last = "";
            let is_copied = file.path.components().fold(false, |is_copied, name| {
                path.push('/');
                path.push_str(name);
                last = name;
                is_copied || copied.contains(&path)
            });
            is_copied.then(|| words::in_transfer(last))
        })
    }

    fn ask_to_delete_files(&mut self) {
        let Some(usage) = &self.usage else {
            return;
        };
        let (age, files) = (usage.age, usage.chosen());
        if files.is_empty() {
            self.say(Tone::Bad, words::NOTHING_CHOSEN);
        } else if let Some(reason) = self.why_not_delete(&files) {
            self.say(Tone::Bad, reason);
        } else {
            self.overlay = Some(Overlay::DeleteFiles(Doomed { age, files }));
        }
    }

    pub(super) fn delete_files_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('y' | 'Y') => {}
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                self.overlay = None;
                return;
            }
            // Only a clear answer counts.
            _ => return,
        }
        let Some(Overlay::DeleteFiles(doomed)) = self.overlay.take() else {
            return;
        };
        let is_same = self.usage.as_ref().is_some_and(|u| u.age == doomed.age);
        if !is_same || !self.can_measure() {
            self.say(Tone::Bad, words::CHANGED_MEANWHILE);
            return;
        }
        if let Some(reason) = self.why_not_delete(&doomed.files) {
            self.say(Tone::Bad, reason);
            return;
        }
        let Some(usage) = &mut self.usage else {
            return;
        };
        usage.marks.clear();
        let deletion = Deletion {
            device: usage.device.clone(),
            storage: usage.storage.id,
            files: doomed.files,
        };
        self.changing = true;
        self.can_stop = true;
        self.say(Tone::Plain, words::deleting_files(deletion.files.len()));
        self.effects.push(Effect::DeleteFiles(deletion));
    }

    /// The deletion is over.
    pub(super) fn files_deleted(
        &mut self,
        deletion: &Deletion,
        done: &[DevicePath],
        problem: Option<&super::Problem>,
    ) {
        self.changing = false;
        self.can_stop = false;
        let (tone, text) = words::files_deleted(done.len(), deletion.files.len(), problem);
        self.say(tone, text);
        if let Some(usage) = self
            .usage
            .as_mut()
            .filter(|usage| usage.device == deletion.device && usage.storage.id == deletion.storage)
        {
            for file in usage.files.extract_if(.., |file| done.contains(&file.path)) {
                usage.all.count = usage.all.count.saturating_sub(1);
                usage.all.size = usage.all.size.saturating_sub(file.size);
            }
            usage.go_to(usage.cursor);
            // What wasn't deleted may be gone, or another file now.
            usage.is_outdated |= problem.is_some();
            if !done.is_empty() {
                self.effects.push(Effect::Forget(done.to_vec()));
            }
        }
        if !done.is_empty() {
            // For the free space.
            self.effects.push(Effect::Check);
        }
        for side in 0..2 {
            if self.panes[side].place.device() == Some(&deletion.device) && self.is_usable(side) {
                self.read(side);
            }
        }
    }

    // All files

    /// Explains how to see all files of a phone that shares only photos (SHR-2).
    pub(super) fn show_sharing(&mut self) {
        let page = self.usage_page().map(|usage| usage.device.clone());
        let shown = [self.active, 1 - self.active].map(|side| self.panes[side].place.device());
        let device = page.or_else(|| shown.into_iter().flatten().next().cloned());
        let Some(phone) = device.and_then(|device| self.phone(&device)) else {
            self.say(Tone::Bad, words::NO_READY_PHONE);
            return;
        };
        let Status::Ready(storages) = &phone.status else {
            self.say(Tone::Bad, words::NO_READY_PHONE);
            return;
        };
        let name = phone.name.clone();
        let shares = storages.iter().map(|storage| storage.shares).max();
        if let Some(shares @ (Shares::Photos | Shares::ChosenPhotos)) = shares {
            self.overlay = Some(Overlay::Sharing(name, shares));
        } else {
            self.say(Tone::Plain, words::shares_all(&name));
        }
    }
}

/// Moves, marks, and changes the filters. Returns whether other files are wanted now.
fn usage_filter_key(usage: &mut Usage, code: KeyCode) -> bool {
    let page = usage.height.saturating_sub(1).max(1);
    let quick = match code {
        KeyCode::Up => {
            usage.go_to(usage.cursor.saturating_sub(1));
            return false;
        }
        KeyCode::Down => {
            usage.go_to(usage.cursor + 1);
            return false;
        }
        KeyCode::PageUp => {
            usage.go_to(usage.cursor.saturating_sub(page));
            return false;
        }
        KeyCode::PageDown => {
            usage.go_to(usage.cursor + page);
            return false;
        }
        KeyCode::Home => {
            usage.go_to(0);
            return false;
        }
        KeyCode::End => {
            usage.go_to(usize::MAX);
            return false;
        }
        KeyCode::Char(' ') => {
            if let Some(file) = usage.files.get(usage.cursor)
                && !usage.marks.remove(&file.path)
            {
                usage.marks.insert(file.path.clone());
            }
            usage.go_to(usage.cursor + 1);
            return false;
        }
        KeyCode::Char('*') => {
            if usage.marked().count() == usage.files.len() {
                usage.marks.clear();
            } else {
                usage.marks = usage.files.iter().map(|file| file.path.clone()).collect();
            }
            return false;
        }
        KeyCode::Char(digit @ '1'..='6') => {
            let index = digit.to_digit(10).unwrap_or(1) as usize - 1;
            let Some((file_type, _)) = usage.types().get(index).copied() else {
                return false;
            };
            usage.file_type = (usage.file_type != Some(file_type)).then_some(file_type);
            usage.cursor = 0;
            return true;
        }
        KeyCode::Char('z') if usage.quick == Some(Quick::Large) => {
            let row = SIZES.iter().position(|size| *size == usage.least);
            usage.least = SIZES[(row.unwrap_or(0) + 1) % SIZES.len()];
            usage.cursor = 0;
            return true;
        }
        KeyCode::Char('l') => Quick::Large,
        KeyCode::Char('o') => Quick::Old,
        KeyCode::Char('w') => Quick::Downloads,
        KeyCode::Char('h') => Quick::Screenshots,
        _ => return false,
    };
    usage.quick = (usage.quick != Some(quick)).then_some(quick);
    usage.cursor = 0;
    true
}

#[cfg(test)]
#[path = "usage_tests.rs"]
pub mod tests;
