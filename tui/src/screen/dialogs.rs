// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the [`App`] does with the dialogs over the panes: names, deleting, the transfers,
//! names that are taken, and importing photos.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tether_core::{DeviceId, OnConflict, QuestionId, Route, TransferId, TransferState, check_name};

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
    /// The name of the first item with a problem, and the problem as text to show.
    pub problem: Option<(String, String)>,
}

/// A text that the user types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typing {
    pub what: Typed,
    pub line: Line,
    /// Why the text can't be used.
    pub problem: Option<String>,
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
pub struct Import {
    pub device: DeviceId,
    /// Tells answers to an older question apart.
    pub request: u64,
    pub search: Search,
    pub by_day: bool,
    /// Never remembered (IMP-4).
    pub deletes: bool,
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
}

/// A name that is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Question {
    pub job: TransferId,
    pub id: QuestionId,
    /// It comes by itself, so a key that was meant for something else could answer it.
    pub since: Instant,
}

impl App {
    // Names

    pub(super) fn type_new_folder(&mut self) {
        if self.is_changing() {
            return;
        }
        self.overlay = Some(Overlay::Typing(Typing {
            what: Typed::NewFolder(self.pane().place.clone()),
            line: Line::new(words::NEW_FOLDER),
            problem: None,
        }));
    }

    pub(super) fn type_new_name(&mut self) {
        if self.is_changing() {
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
        self.overlay = Some(Overlay::Typing(Typing {
            what: Typed::NewName(place, item),
            line,
            problem: None,
        }));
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
                } else {
                    typing.problem = Some(words::NO_SUCH_FOLDER.into());
                    self.overlay = Some(Overlay::Typing(typing));
                }
                return;
            }
            Typed::NewFolder(place) => (place, None),
            Typed::NewName(place, item) => (place, Some(item)),
        };
        if !self.is_unchanged(place, item.as_slice()) {
            self.say(Tone::Bad, words::CHANGED_MEANWHILE);
            return;
        }
        if item.is_some_and(|item| item.name == text) {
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

    fn start(&mut self, change: Change) {
        self.changing = true;
        self.say(Tone::Plain, words::changing(&change.what));
        self.effects.push(Effect::Change(change));
    }

    pub(super) fn changed(&mut self, changed: &Changed) {
        self.changing = false;
        let (tone, text) = words::changed(changed);
        self.say(tone, text);
        let place = &changed.change.place;
        for side in 0..2 {
            let pane = &mut self.panes[side];
            if pane.place.is_same(place) && changed.done > 0 {
                match &changed.change.what {
                    What::Create(name) | What::Rename(_, name) if side == self.active => {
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
        if self.is_changing() {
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
        if !is_unchanged || is_in_transfer {
            self.say(Tone::Bad, words::CHANGED_MEANWHILE);
            return;
        }
        self.pane_mut().clear_marks();
        let what = What::Delete(items);
        self.start(Change { place, what });
    }

    /// Whether an unfinished transfer copies the item, or something in it, or into it.
    fn is_in_transfer(&self, place: &Place, item: &Item) -> bool {
        let Some(item) = place.child(&item.name) else {
            return false;
        };
        let unfinished = self.jobs.iter().filter(|job| !job.state.is_finished());
        unfinished.into_iter().any(|job| match (&item, &job.route) {
            (
                Place::Mac(item),
                Route::ToMac { into: path, .. } | Route::ToDevice { original: path, .. },
            ) => path.starts_with(item),
            // Whatever the storage: rather once too often.
            (
                Place::Phone {
                    device, path: item, ..
                },
                Route::ToMac { original: path, .. },
            )
            | (
                Place::Phone {
                    device, path: item, ..
                },
                Route::ToDevice { into: path, .. },
            ) => {
                let mut names = path.components();
                job.device == *device && item.components().all(|name| names.next() == Some(name))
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
                self.effects.push(Effect::Retry(vec![job.id]));
            }
            // One that has failed leaves the list. There is nothing else to cancel.
            KeyCode::Char('x') if job.state.is_finished() => {
                self.effects.push(Effect::Clear(vec![job.id]));
            }
            KeyCode::Char('x') => self.effects.push(Effect::Cancel(vec![job.id])),
            KeyCode::Enter => self.ask_about(job),
            _ => {}
        }
    }

    // Names that are taken

    fn ask_about(&mut self, job: &Job) {
        if let Some(question) = job.question {
            self.overlay = Some(Overlay::Question(Question {
                job: job.id,
                id: question,
                since: Instant::now(),
            }));
        }
    }

    /// Asks the next question that the user hasn't seen, unless they are doing something else.
    pub(super) fn ask_next(&mut self) {
        if let Some(Overlay::Question(question)) = &self.overlay
            && self.asked_job(question).is_none()
        {
            self.overlay = None;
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

    /// Transfers with a question besides this one.
    pub fn other_questions(&self, question: &Question) -> usize {
        let is_other = |job: &&Job| job.question.is_some_and(|id| id != question.id);
        self.jobs.iter().filter(is_other).count()
    }

    pub(super) fn question_key(&mut self, code: KeyCode) {
        let Some(Overlay::Question(question)) = self.overlay else {
            return;
        };
        if question.since.elapsed() < self.reading_time {
            return;
        }
        let Some(job) = self.asked_job(&question).cloned() else {
            self.overlay = None;
            return;
        };
        let (answer, is_for_all) = match code {
            KeyCode::Char('r') => (OnConflict::Replace, false),
            KeyCode::Char('R') => (OnConflict::Replace, true),
            KeyCode::Char('s') => (OnConflict::Skip, false),
            KeyCode::Char('S') => (OnConflict::Skip, true),
            KeyCode::Char('k') => (OnConflict::KeepBoth, false),
            KeyCode::Char('K') => (OnConflict::KeepBoth, true),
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
        let allows = |job: &Job| {
            answer != OnConflict::Replace || job.state != TransferState::EarlierCopyMissing
        };
        if !allows(&job) {
            return;
        }
        let answered: Vec<_> = (self.jobs.iter())
            .filter(|other| (is_for_all || other.id == job.id) && allows(other))
            .filter_map(|job| Some((job.id, job.question?)))
            .collect();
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

    fn search(&mut self, device: DeviceId, by_day: bool) {
        self.searches += 1;
        let request = self.searches;
        let model = self.phone(&device).and_then(|phone| phone.model.clone());
        self.effects.push(Effect::Search {
            request,
            device: device.clone(),
            model,
        });
        self.overlay = Some(Overlay::Import(Import {
            device,
            request,
            search: Search::Running,
            by_day,
            deletes: false,
        }));
    }

    /// The import that is open, also behind the text for its folder.
    fn import_mut(&mut self) -> Option<&mut Import> {
        match &mut self.overlay {
            Some(Overlay::Import(import)) => Some(import),
            Some(Overlay::Typing(Typing {
                what: Typed::ImportFolder(import),
                ..
            })) => Some(import),
            _ => None,
        }
    }

    pub(super) fn found(&mut self, request: u64, result: Result<Found, String>) {
        if let Some(import) = self.import_mut()
            && import.request == request
        {
            import.search = result.map_or_else(Search::Failed, Search::Found);
        }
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
        let Some(Overlay::Import(import)) = &mut self.overlay else {
            return;
        };
        match code {
            KeyCode::Char('f') => import.by_day = !import.by_day,
            KeyCode::Char('x') => import.deletes = !import.deletes,
            KeyCode::Char('o') => {
                let typing = Typing {
                    what: Typed::ImportFolder(Box::new(import.clone())),
                    line: Line::new(&words::mac_path(&self.import_folder, &self.home)),
                    problem: None,
                };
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
                if found.items == 0 {
                    return;
                }
                let importing = Importing {
                    request: import.request,
                    creates_folder: self.import_folder == import_folder(&self.home),
                    into: self.import_folder.clone(),
                    by_day: import.by_day,
                    deletes: import.deletes,
                };
                self.effects.push(Effect::Import(importing));
                self.overlay = None;
            }
            _ => {}
        }
    }
}

/// Where photos go unless the user chooses another folder.
pub fn import_folder(home: &Path) -> PathBuf {
    home.join("Pictures/Tether Imports")
}

#[cfg(test)]
#[path = "dialogs_tests.rs"]
mod tests;
