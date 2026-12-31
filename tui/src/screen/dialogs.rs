// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the [`App`] does with the dialogs over the panes: names, deleting, the transfers,
//! names that are taken, and importing photos.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ferry_core::{
    DeviceId, DevicePath, KnownPhone, OnConflict, QuestionId, Route, Shares, TransferId,
    TransferState, check_name,
};

use super::{App, Effect, Ending, Job, Overlay, Status, Tone};
use crate::screen::change::check_mac_name;
use crate::screen::line::Line;
use crate::screen::pane::{Item, Place};
use crate::screen::words;

/// How far a page goes in the list of transfers.
const PAGE: usize = 10;

/// A change of files that the user has confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The folder.
    pub place: Place,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Create(String),
    Rename(Item, String),
    Delete(Vec<Item>),
}

/// What became of a [`Change`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub change: Change,
    /// How many items were changed.
    pub done: usize,
    pub problem: Option<Problem>,
}

/// Why an item wasn't changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Its name.
    pub name: String,
    /// Text to show.
    pub reason: String,
    /// It may have been changed, or a part of it.
    pub is_uncertain: bool,
}

/// A text that the user types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typing {
    pub what: Typed,
    pub line: Line,
    /// The text at first. Invisible characters of a name are missing in it, so leaving it as it
    /// is must not rename anything.
    pub before: String,
    /// Why the text can't be used.
    pub problem: Option<String>,
}

impl Typing {
    fn new(what: Typed, line: Line) -> Self {
        Self {
            what,
            before: line.text().to_owned(),
            line,
            problem: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    NewFolder(Place),
    NewName(Place, Item),
    /// The folder for photos. The import goes on afterwards.
    ImportFolder(Box<Import>),
}

/// Importing photos, before it begins.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "they have nothing to do with each other"
)]
pub struct Import {
    pub device: DeviceId,
    /// Tells answers to an older question apart.
    pub request: u64,
    pub search: Search,
    /// When the number of photos came. Nobody has read it at once.
    pub since: Option<Instant>,
    pub by_day: bool,
    /// Never remembered (IMP-4).
    pub deletes: bool,
    /// The user doesn't know whether this phone was used with a cable before (SAME-4).
    pub is_unsure: bool,
    /// The user has said it about this ID, and that is being saved.
    pub compared: Option<DeviceId>,
    /// It was saved, and the search goes on when the phone is there under its ID.
    pub is_awaited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Search {
    Running,
    Found(Found),
    /// The reason, as text to show.
    Failed(String),
}

/// What there is to import.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub items: usize,
    pub photos: usize,
    pub videos: usize,
    pub bytes: u64,
    /// Imported before.
    pub imported: usize,
    /// In the list of transfers already.
    pub waiting: usize,
    /// In the camera folder, but nothing shows that they are photos or videos. Someone may
    /// wipe the phone after an import, so they are never left unsaid.
    pub other_files: usize,
    /// Folders that couldn't be read.
    pub unreadable: usize,
    pub is_history_damaged: bool,
    /// Phones with a cable that this one could be. Not empty while nobody has said it.
    pub could_be: Vec<KnownPhone>,
}

/// An import that the user has confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Importing {
    pub request: u64,
    pub into: PathBuf,
    /// Make the folder if it isn't there.
    pub creates_folder: bool,
    pub by_day: bool,
    pub deletes: bool,
    /// What is still to be copied to the Mac: the folders, and the bytes.
    pub to_come: Vec<(PathBuf, u64)>,
}

/// A name that is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub job: TransferId,
    pub id: QuestionId,
    /// It comes by itself, so a key that was meant for something else could answer it.
    pub since: Instant,
    /// Others of the same operation with the same question, as they were shown.
    pub others: Vec<(TransferId, QuestionId)>,
    /// The answer is for the others too.
    pub is_for_all: bool,
}

impl App {
    // Names

    pub(super) fn type_new_folder(&mut self) {
        if self.is_changing() {
            return;
        }
        self.overlay = Some(Overlay::Typing(Typing::new(
            Typed::NewFolder(self.pane().place.clone()),
            Line::new(words::NEW_FOLDER),
        )));
    }

    pub(super) fn type_new_name(&mut self) {
        if self.is_changing() || self.is_too_early() {
            return;
        }
        let pane = self.pane();
        let Some(item) = pane.current().cloned() else {
            self.say(Tone::Bad, words::NOTHING_TO_RENAME);
            return;
        };
        let place = pane.place.clone();
        if self.is_in_transfer(&place, &item) {
            self.say(Tone::Bad, words::in_transfer(&item.name));
            return;
        }
        let line = if item.is_folder() {
            Line::new(&item.name)
        } else {
            Line::for_file_name(&item.name)
        };
        self.overlay = Some(Overlay::Typing(Typing::new(
            Typed::NewName(place, item),
            line,
        )));
    }

    pub(super) fn typing_key(&mut self, key: KeyEvent) {
        let Some(Overlay::Typing(typing)) = &mut self.overlay else {
            return;
        };
        let has_control = key.modifiers.contains(KeyModifiers::CONTROL);
        let line = &mut typing.line;
        match key.code {
            KeyCode::Enter => {
                self.typed();
                return;
            }
            KeyCode::Esc => {
                self.overlay = match self.overlay.take() {
                    Some(Overlay::Typing(Typing {
                        what: Typed::ImportFolder(import),
                        ..
                    })) => Some(Overlay::Import(*import)),
                    _ => None,
                };
                self.ask_before_import();
                return;
            }
            KeyCode::Left => line.left(),
            KeyCode::Right => line.right(),
            KeyCode::Home => line.home(),
            KeyCode::End => line.end(),
            KeyCode::Backspace => line.backspace(),
            KeyCode::Delete => line.delete(),
            KeyCode::Char('u') if has_control => line.clear(),
            KeyCode::Char(c) if !has_control => line.insert(c.encode_utf8(&mut [0; 4])),
            _ => return,
        }
        typing.problem = None;
    }

    fn typed(&mut self) {
        let Some(Overlay::Typing(mut typing)) = self.overlay.take() else {
            return;
        };
        let text = typing.line.text().trim().to_owned();
        let (place, item) = match &typing.what {
            Typed::ImportFolder(import) => {
                let path = words::typed_path(&text, &self.home).filter(|path| {
                    // This one is made when it is needed.
                    path.is_dir() || *path == import_folder(&self.home)
                });
                if let Some(path) = path {
                    self.import_folder = path;
                    self.overlay = Some(Overlay::Import((**import).clone()));
                    self.ask_before_import();
                } else {
                    typing.problem = Some(words::NO_SUCH_FOLDER.into());
                    self.overlay = Some(Overlay::Typing(typing));
                }
                return;
            }
            Typed::NewFolder(place) => (place, None),
            Typed::NewName(place, item) => (place, Some(item)),
        };
        let is_same = typing.line.text() == typing.before;
        if item.is_some_and(|item| is_same || item.name == text) {
            return;
        }
        let is_copied = item.is_some_and(|item| self.is_in_transfer(place, item));
        if !self.is_unchanged(place, item.as_slice()) || is_copied {
            self.say(Tone::Bad, words::CHANGED_MEANWHILE);
            return;
        }
        if item.is_some() && self.is_too_early() {
            return;
        }
        let own = item.map(|item| item.name.as_str());
        let others = self.pane().names().filter(|name| Some(*name) != own);
        let checked = match place {
            Place::Mac(_) => check_mac_name(&text, others),
            _ => check_name(&text, others),
        };
        if let Err(error) = checked {
            typing.problem = Some(words::name_problem(error));
            self.overlay = Some(Overlay::Typing(typing));
            return;
        }
        let what = match item {
            Some(item) => What::Rename(item.clone(), text),
            None => What::Create(text),
        };
        let place = place.clone();
        self.start(Change { place, what });
    }

    /// Whether the active pane still shows this folder and lists these items as the user saw
    /// them.
    fn is_unchanged(&self, place: &Place, items: &[&Item]) -> bool {
        let pane = self.pane();
        self.is_usable(self.active)
            && pane.place.is_same(place)
            && items.iter().all(|item| pane.lists(item))
    }

    // Changing

    fn is_changing(&mut self) -> bool {
        if self.changing {
            self.say(Tone::Bad, words::STILL_CHANGING);
        }
        self.changing
    }

    /// Whether it isn't known yet what is going to be copied.
    fn is_too_early(&mut self) -> bool {
        let is_adding = self.is_adding();
        if is_adding {
            self.say(Tone::Bad, words::STILL_ADDING);
        }
        is_adding
    }

    fn start(&mut self, change: Change) {
        self.changing = true;
        let is_delete = matches!(change.what, What::Delete(_));
        self.can_stop = is_delete;
        self.new_item_in = (!is_delete).then_some(self.active);
        self.say(Tone::Plain, words::changing(&change.what));
        self.effects.push(Effect::Change(change));
    }

    pub(super) fn changed(&mut self, changed: &Changed) {
        self.changing = false;
        self.can_stop = false;
        let new_item_in = self.new_item_in.take();
        let (tone, text) = words::changed(changed);
        self.say(tone, text);
        let place = &changed.change.place;
        if let Some(device) = place.device() {
            self.usage_changed(device);
        }
        for side in 0..2 {
            let pane = &mut self.panes[side];
            if pane.place.is_same(place) && changed.done > 0 {
                match &changed.change.what {
                    What::Create(name) | What::Rename(_, name) if new_item_in == Some(side) => {
                        // Or nobody would see it.
                        pane.set_filter(String::new());
                        pane.want(name.clone());
                    }
                    _ => {}
                }
            }
            // The other pane can show a folder inside of what is gone.
            if self.panes[side].place.device() == place.device() && self.is_usable(side) {
                self.read(side);
            }
        }
    }

    pub(super) fn ask_to_delete(&mut self) {
        if self.is_changing() || self.is_too_early() {
            return;
        }
        let pane = self.pane();
        let items: Vec<Item> = pane.chosen().into_iter().cloned().collect();
        let place = pane.place.clone();
        if items.is_empty() {
            self.say(Tone::Bad, words::NOTHING_CHOSEN);
        } else if let Some(item) = items.iter().find(|item| self.is_in_transfer(&place, item)) {
            let text = words::in_transfer(&item.name);
            self.say(Tone::Bad, text);
        } else {
            self.overlay = Some(Overlay::Delete { place, items });
        }
    }

    pub(super) fn delete_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('y' | 'Y') => {}
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                self.overlay = None;
                return;
            }
            // Only a clear answer counts.
            _ => return,
        }
        let Some(Overlay::Delete { place, items }) = self.overlay.take() else {
            return;
        };
        let is_unchanged = self.is_unchanged(&place, &items.iter().collect::<Vec<_>>());
        let is_in_transfer = items.iter().any(|item| self.is_in_transfer(&place, item));
        if self.is_too_early() {
            return;
        }
        if !is_unchanged || is_in_transfer {
            self.say(Tone::Bad, words::CHANGED_MEANWHILE);
            return;
        }
        self.pane_mut().clear_marks();
        let what = What::Delete(items);
        self.start(Change { place, what });
    }

    /// Whether an unfinished transfer copies the item, or something in it, or into it. The item can
    /// also be in a folder that is being copied.
    pub(super) fn is_in_transfer(&self, place: &Place, item: &Item) -> bool {
        let Some(item) = place.child(&item.name) else {
            return false;
        };
        // Whether the first one is the second one, or in it.
        let is_in = |inner: &DevicePath, outer: &DevicePath| {
            let mut names = inner.components();
            outer.components().all(|name| names.next() == Some(name))
        };
        let unfinished = self.jobs.iter().filter(|job| !job.state.is_finished());
        unfinished.into_iter().any(|job| match (&item, &job.route) {
            (Place::Mac(item), Route::ToMac { into, .. }) => into.starts_with(item),
            (Place::Mac(item), Route::ToDevice { original, .. }) => {
                original.starts_with(item) || item.starts_with(original)
            }
            // Whatever the storage: rather once too often.
            (Place::Phone { device, path, .. }, Route::ToMac { original, .. }) => {
                job.device == *device && (is_in(original, path) || is_in(path, original))
            }
            (Place::Phone { device, path, .. }, Route::ToDevice { into, .. }) => {
                job.device == *device && is_in(into, path)
            }
            (Place::AnyPhone, _) => false,
        })
    }

    // Transfers

    pub(super) fn show_transfers(&mut self) {
        let state = |wanted: fn(&Job) -> bool| self.jobs.iter().find(|job| wanted(job));
        // What needs the user comes first, then what is running.
        let first = state(|job| job.state.wants_answer())
            .or_else(|| state(|job| job.state == TransferState::Failed))
            .or_else(|| state(|job| job.state.is_running()))
            .or_else(|| state(|job| !job.state.is_finished()))
            .or(self.jobs.last());
        self.overlay = Some(Overlay::Transfers(first.map(|job| job.id)));
    }

    pub(super) fn transfers_key(&mut self, code: KeyCode) {
        let Some(Overlay::Transfers(selected)) = self.overlay else {
            return;
        };
        let row = self.jobs.iter().position(|job| Some(job.id) == selected);
        let row = row.unwrap_or(0);
        let go = |row: usize| {
            let last = self.jobs.len().checked_sub(1)?;
            Some(self.jobs[row.min(last)].id)
        };
        let to = match code {
            KeyCode::Up => go(row.saturating_sub(1)),
            KeyCode::Down => go(row + 1),
            KeyCode::PageUp => go(row.saturating_sub(PAGE)),
            KeyCode::PageDown => go(row + PAGE),
            KeyCode::Home => go(0),
            KeyCode::End => go(usize::MAX),
            KeyCode::Esc | KeyCode::Char('t' | 'q') => {
                self.overlay = None;
                return;
            }
            KeyCode::Char('p') => {
                self.pause_or_resume();
                return;
            }
            KeyCode::Char('c') => {
                let is_over =
                    |job: &&Job| matches!(job.state, TransferState::Done | TransferState::Canceled);
                let over: Vec<_> = self.jobs.iter().filter(is_over).map(|job| job.id).collect();
                if !over.is_empty() {
                    self.effects.push(Effect::Clear(over));
                }
                return;
            }
            _ => {
                if let Some(job) = self.jobs.get(row).cloned() {
                    self.transfer_key(code, &job);
                }
                return;
            }
        };
        self.overlay = Some(Overlay::Transfers(to));
    }

    /// The next one takes the place of a transfer that has left the list, or a key would do
    /// something to the first one.
    pub(super) fn keep_row(&mut self, old: &[TransferId]) {
        if let Some(Overlay::Transfers(selected)) = &mut self.overlay
            && !self.jobs.iter().any(|job| Some(job.id) == *selected)
        {
            let row = old
                .iter()
                .position(|id| Some(*id) == *selected)
                .unwrap_or(0);
            let next = self.jobs.get(row).or(self.jobs.last());
            *selected = next.map(|job| job.id);
        }
    }

    fn transfer_key(&mut self, code: KeyCode, job: &Job) {
        match code {
            KeyCode::Char('r')
                if matches!(
                    job.state,
                    TransferState::Failed | TransferState::EarlierCopyMissing
                ) =>
            {
                // What it copies into could be about to be deleted.
                if self.is_changing() {
                    return;
                }
                for other in &mut self.jobs {
                    if other.id == job.id {
                        other.state = TransferState::Queued;
                    }
                }
                self.effects.push(Effect::Retry(vec![job.id]));
            }
            KeyCode::Char('x') => {
                let last = self.canceled_at.replace(Instant::now());
                if last.is_some_and(|last| last.elapsed() < self.reading_time) {
                    return;
                }
                // One that has failed leaves the list. There is nothing else to cancel.
                if job.state.is_finished() {
                    self.effects.push(Effect::Clear(vec![job.id]));
                } else {
                    self.effects.push(Effect::Cancel(vec![job.id]));
                }
            }
            KeyCode::Enter => self.ask_about(job),
            _ => {}
        }
    }

    // Names that are taken

    fn ask_about(&mut self, job: &Job) {
        if let Some(question) = job.question {
            let others = self.others_like(job);
            self.overlay = Some(Overlay::Question(Question {
                job: job.id,
                id: question,
                since: Instant::now(),
                others,
                is_for_all: false,
            }));
        }
    }

    /// Other transfers that one answer can be for. Not those of another operation: the user
    /// may have started it for another reason, and with another phone.
    fn others_like(&self, job: &Job) -> Vec<(TransferId, QuestionId)> {
        let others = self.jobs.iter().filter(|other| {
            other.id != job.id && other.operation == job.operation && other.state == job.state
        });
        others
            .filter_map(|other| Some((other.id, other.question?)))
            .collect()
    }

    /// Asks the next question that the user hasn't seen, unless they are doing something else.
    pub(super) fn ask_next(&mut self) {
        if let Some(Overlay::Question(mut question)) = self.overlay.clone() {
            let others = self.asked_job(&question).map(|job| self.others_like(job));
            self.overlay = others.map(|others| {
                if others != question.others {
                    // What the user has read isn't true any more.
                    question.others = others;
                    question.is_for_all = false;
                    question.since = Instant::now();
                }
                Overlay::Question(question)
            });
        }
        let is_free = self.overlay.is_none() && !self.is_filtering && self.is_visible;
        if !is_free || self.ending != Ending::No {
            return;
        }
        let is_new = |job: &&Job| job.question.is_some_and(|id| !self.seen.contains(&id));
        if let Some(job) = self.jobs.iter().find(is_new).cloned() {
            self.ask_about(&job);
        }
    }

    /// The transfer, if this is still its question.
    pub fn asked_job(&self, question: &Question) -> Option<&Job> {
        let is_asked = |job: &&Job| job.id == question.job && job.question == Some(question.id);
        self.jobs.iter().find(is_asked)
    }

    /// How many names are taken in the others that an answer can be for.
    pub fn other_names(&self, question: &Question) -> usize {
        let is_other = |job: &&Job| question.others.iter().any(|(id, _)| *id == job.id);
        let others = self.jobs.iter().filter(is_other);
        others.map(|job| job.outcome.conflicts.max(1)).sum()
    }

    pub(super) fn question_key(&mut self, code: KeyCode) {
        let Some(Overlay::Question(question)) = self.overlay.clone() else {
            return;
        };
        if question.since.elapsed() < self.reading_time {
            return;
        }
        let Some(job) = self.asked_job(&question).cloned() else {
            self.overlay = None;
            return;
        };
        let answer = match code {
            // Large letters too, because Caps Lock may be on.
            KeyCode::Char('r' | 'R') => OnConflict::Replace,
            KeyCode::Char('s' | 'S') => OnConflict::Skip,
            KeyCode::Char('k' | 'K') => OnConflict::KeepBoth,
            KeyCode::Char('a' | 'A') => {
                if let Some(Overlay::Question(question)) = &mut self.overlay
                    && !question.others.is_empty()
                {
                    question.is_for_all = !question.is_for_all;
                }
                return;
            }
            KeyCode::Esc => {
                // `t` leads back to it.
                self.seen.insert(question.id);
                self.overlay = None;
                self.say(Tone::Plain, words::ASKED_LATER);
                return;
            }
            KeyCode::Char('x') => {
                self.seen.insert(question.id);
                self.overlay = None;
                self.effects.push(Effect::Cancel(vec![job.id]));
                self.ask_next();
                return;
            }
            _ => return,
        };
        // Nobody can tell whether it would replace a copy that this program has made.
        if answer == OnConflict::Replace && job.state == TransferState::EarlierCopyMissing {
            return;
        }
        let mut answered = vec![(question.job, question.id)];
        if question.is_for_all {
            answered.extend(&question.others);
        }
        self.seen
            .extend(answered.iter().map(|(_, question)| *question));
        self.effects.push(Effect::Decide(answered, answer));
        self.overlay = None;
        self.ask_next();
    }

    // Importing

    /// The phones that photos can come from.
    fn ready_phones(&self) -> Vec<DeviceId> {
        let phones = self.phones.iter();
        let ready = phones.filter(|phone| matches!(phone.status, Status::Ready(_)));
        ready.map(|phone| phone.id.clone()).collect()
    }

    pub(super) fn show_import(&mut self) {
        if let Some(reason) = self.no_queue.clone() {
            self.say(Tone::Bad, reason);
            return;
        }
        let ready = self.ready_phones();
        // The one that the user looks at.
        let sides = [self.active, 1 - self.active];
        let mut shown = sides
            .iter()
            .filter_map(|side| self.panes[*side].place.device());
        let device = shown.find(|id| ready.contains(id)).or(ready.first());
        match device.cloned() {
            Some(device) => self.search(device, false),
            None => self.say(Tone::Bad, words::NO_READY_PHONE),
        }
    }

    pub(super) fn search(&mut self, device: DeviceId, by_day: bool) {
        self.searches += 1;
        let request = self.searches;
        let model = self.phone(&device).and_then(|phone| phone.model.clone());
        self.effects.push(Effect::Search {
            request,
            device: device.clone(),
            model,
        });
        let import = Import {
            device,
            request,
            search: Search::Running,
            since: None,
            by_day,
            deletes: false,
            is_unsure: false,
            compared: None,
            is_awaited: false,
        };
        // The keys of whoever is typing the folder must not reach the import.
        if let Some(Overlay::Typing(typing)) = &mut self.overlay
            && let Typed::ImportFolder(old) = &mut typing.what
        {
            **old = import;
        } else {
            self.overlay = Some(Overlay::Import(import));
        }
    }

    /// Nothing can be deleted if the phone shares only photos (SHR-4).
    pub fn can_delete_after_import(&self, device: &DeviceId) -> bool {
        self.phone(device).is_some_and(|phone| match &phone.status {
            Status::Ready(storages) => storages.iter().all(|s| s.shares == Shares::AllFiles),
            _ => true,
        })
    }

    /// The import that is open, also behind the text for its folder.
    pub(super) fn import_mut(&mut self) -> Option<&mut Import> {
        match &mut self.overlay {
            Some(Overlay::Import(import)) => Some(import),
            Some(Overlay::Typing(Typing {
                what: Typed::ImportFolder(import),
                ..
            })) => Some(import),
            Some(Overlay::Same(same)) => same.import.as_deref_mut(),
            _ => None,
        }
    }

    pub(super) fn found(&mut self, request: u64, result: Result<Found, String>) {
        if let Some(import) = self.import_mut()
            && import.request == request
        {
            import.search = result.map_or_else(Search::Failed, Search::Found);
            import.since = Some(Instant::now());
        }
        self.ask_before_import();
    }

    /// What was found belongs to a connection that is over.
    pub(super) fn end_import_of(&mut self, is_gone: &dyn Fn(&DeviceId) -> bool) {
        if let Some(import) = self.import_mut()
            && is_gone(&import.device)
        {
            import.search = Search::Failed(words::IMPORT_PHONE_GONE.into());
            import.deletes = false;
            // Its answer isn't wanted any more.
            import.request = 0;
        }
    }

    pub(super) fn import_key(&mut self, code: KeyCode) {
        let Some(Overlay::Import(import)) = &self.overlay else {
            return;
        };
        let can_delete = self.can_delete_after_import(&import.device);
        let Some(Overlay::Import(import)) = &mut self.overlay else {
            return;
        };
        match code {
            KeyCode::Char('f') => import.by_day = !import.by_day,
            KeyCode::Char('x') => import.deletes = can_delete && !import.deletes,
            KeyCode::Char('o') => {
                let typing = Typing::new(
                    Typed::ImportFolder(Box::new(import.clone())),
                    Line::new(&words::mac_path(&self.import_folder, &self.home)),
                );
                self.overlay = Some(Overlay::Typing(typing));
            }
            KeyCode::Char('s') => {
                let (device, by_day) = (import.device.clone(), import.by_day);
                let ready = self.ready_phones();
                let next = ready
                    .iter()
                    .position(|id| *id == device)
                    .map_or(0, |row| row + 1);
                if let Some(next) = ready.get(next).or(ready.first()).cloned() {
                    self.search(next, by_day);
                }
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                self.effects.push(Effect::EndSearch);
                self.overlay = None;
            }
            KeyCode::Enter => {
                let Search::Found(found) = &import.search else {
                    return;
                };
                let is_read = (import.since).is_some_and(|at| at.elapsed() >= self.reading_time);
                if found.items == 0 || !is_read {
                    return;
                }
                if self.changing {
                    // The folder could be about to be deleted.
                    self.say(Tone::Bad, words::STILL_CHANGING);
                    return;
                }
                let to_mac = self.jobs.iter().filter(|job| !job.state.is_finished());
                let to_come = to_mac.filter_map(|job| match &job.route {
                    Route::ToMac { into, .. } => {
                        Some((into.clone(), job.total_bytes.saturating_sub(job.bytes)))
                    }
                    Route::ToDevice { .. } => None,
                });
                let importing = Importing {
                    request: import.request,
                    creates_folder: self.import_folder == import_folder(&self.home),
                    into: self.import_folder.clone(),
                    by_day: import.by_day,
                    deletes: import.deletes && can_delete,
                    to_come: to_come.collect(),
                };
                self.is_importing = true;
                self.effects.push(Effect::Import(importing));
                self.overlay = None;
            }
            _ => {}
        }
    }
}

/// Where photos go unless the user chooses another folder.
pub fn import_folder(home: &Path) -> PathBuf {
    // The suggestion until 1.0.0. Whoever has used it goes on with it.
    let old = home.join("Pictures/Ferry Imports");
    if old.is_dir() {
        return old;
    }
    home.join("Pictures/Freight Commander")
}

#[cfg(test)]
#[path = "dialogs_tests.rs"]
mod tests;
