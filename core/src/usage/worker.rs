// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The thread that reads the folders.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use futures_executor::block_on;

use super::{Shared, State, Subfolders, UsageState, Waiting};
use crate::pull::MAX_DEPTH;
use crate::transport::{Item, ObjectId};
use crate::{DevicePath, Entry, EntryKind, Error, Session};

/// How often to look whether something is still copied.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// Others are let in first until nobody has asked for so long, but not for ever.
const QUIET: Duration = Duration::from_millis(20);
const OTHERS_FIRST: Duration = Duration::from_secs(2);
const LOOK_FOR_OTHERS: Duration = Duration::from_millis(5);

/// So many items are read before looking again whether somebody else needs the device.
const PAGE: usize = 200;

/// Why this thread ends early.
enum End {
    /// It was stopped, or another one goes on. The state isn't this thread's any more.
    Replaced,
    /// The device can't be used any more.
    Failed(Error),
}

pub(super) struct Worker {
    shared: Arc<Shared>,
    session: Arc<Session>,
    run: u64,
}

pub(super) fn start(shared: &Arc<Shared>, session: &Arc<Session>) {
    let run = shared.change(|state| {
        if state.progress == UsageState::Complete {
            return None;
        }
        if state.is_running() {
            let known = state.session.as_ref();
            if known.is_some_and(|known| Arc::ptr_eq(known, session)) {
                return None;
            }
            state.put_back();
        }
        state.session = Some(Arc::clone(session));
        state.progress = UsageState::Reading;
        state.run += 1;
        state.workers += 1;
        Some(state.run)
    });
    let Some(run) = run else {
        return;
    };
    let worker = Worker {
        shared: Arc::clone(shared),
        session: Arc::clone(session),
        run,
    };
    let fail = Arc::clone(shared);
    let busy = Busy(Arc::clone(shared));
    let work = move || {
        let _busy = busy;
        let read = catch_unwind(AssertUnwindSafe(|| block_on(worker.read())));
        let error = match read {
            Ok(Ok(()) | Err(End::Replaced)) => return,
            Ok(Err(End::Failed(error))) => error,
            Err(_) => internal(),
        };
        let _ = worker.change(|state| state.fail(error));
    };
    let spawned = thread::Builder::new()
        .name("ferry-usage".into())
        .spawn(work);
    if spawned.is_err() {
        fail.change(|state| (state.run == run).then(|| state.fail(internal())));
    }
}

/// Counts a thread until it has ended, or couldn't begin.
struct Busy(Arc<Shared>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.state().workers -= 1;
    }
}

/// Without a thread, so that a test can go step by step.
#[cfg(test)]
pub(super) fn by_hand(shared: &Arc<Shared>, session: &Arc<Session>) -> Worker {
    let run = shared.change(|state| {
        state.session = Some(Arc::clone(session));
        state.progress = UsageState::Reading;
        state.run += 1;
        Some(state.run)
    });
    Worker {
        shared: Arc::clone(shared),
        session: Arc::clone(session),
        run: run.unwrap_or(0),
    }
}

#[cfg(test)]
impl Worker {
    /// Takes the next folder.
    pub(super) fn begin(&self) -> Waiting {
        let next = self.change(|state| self.next_folder(state));
        next.ok().flatten().expect("a folder")
    }

    /// Reads so many folders.
    pub(super) fn read_some(&self, count: usize) {
        for _ in 0..count {
            let folder = self.begin();
            assert!(block_on(self.read_folder(&folder)).is_ok());
        }
    }
}

fn internal() -> Error {
    Error::Device {
        detail: "internal error".into(),
    }
}

impl State {
    fn fail(&mut self, error: Error) {
        self.put_back();
        self.progress = UsageState::Failed(error);
        self.session = None;
    }
}

impl Worker {
    async fn read(&self) -> Result<(), End> {
        self.give_way()?;
        self.check_storage().await?;
        while let Some(folder) = self.change(|state| self.next_folder(state))? {
            let Some((parent, _)) = folder.path.split() else {
                self.read_folder(&folder).await?;
                continue;
            };
            if folder.visit == self.session.visit {
                self.read_folder(&folder).await?;
                continue;
            }
            // Its number is from an earlier connection, and can belong to another folder now.
            self.change(State::put_back)?;
            self.look_again(&parent).await?;
            self.change(|state| state.skip_unknown(&folder.path, self.session.visit))?;
        }
        self.change(|state| {
            state.progress = UsageState::Complete;
            state.session = None;
        })
    }

    /// The top has no number, so it is the same in every session.
    fn next_folder(&self, state: &mut State) -> Option<Waiting> {
        if let Some(top) = state
            .waiting
            .last_mut()
            .filter(|next| next.object.is_none())
        {
            top.visit = self.session.visit;
        }
        state.next_folder()
    }

    /// A locked phone can look as if it were empty, and a card that was taken out as if all its
    /// folders had been deleted.
    async fn check_storage(&self) -> Result<(), End> {
        let storages = self.session.storages().await.map_err(End::Failed)?;
        let is_there = storages.iter().any(|one| one.id == self.shared.storage);
        is_there.then_some(()).ok_or(End::Failed(Error::NotFound))
    }

    /// Changes something, unless the state isn't this thread's any more.
    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> Result<T, End> {
        let is_mine = |state: &State| state.run == self.run && state.is_running();
        let changed = self
            .shared
            .change(|state| is_mine(state).then(|| change(state)));
        changed.ok_or(End::Replaced)
    }

    async fn read_folder(&self, folder: &Waiting) -> Result<(), End> {
        self.give_way()?;
        if folder.path.components().count() > MAX_DEPTH {
            return self.change(|state| {
                state.miss(1);
                state.current = None;
            });
        }
        let add = |page| self.change(|state| state.add(page));
        let read = match self
            .check_number(&folder.path, folder.object, folder.parent)
            .await
        {
            Ok(()) => self.read_items(folder.object, add).await?,
            Err(error) => Err(error),
        };
        let error = match read {
            Ok(0) => return self.change(|state| state.current = None),
            // Files that were deleted meanwhile look like this too.
            Ok(_) if !folder.is_retry => {
                return self.change(|state| {
                    state.put_back();
                    state.note_retry(&folder.path);
                });
            }
            Ok(unreadable) => {
                return self.change(|state| {
                    state.miss(unreadable);
                    state.current = None;
                });
            }
            Err(error) => error,
        };
        if error.ends_everything() {
            return Err(End::Failed(error));
        }
        // A phone that is locked, gone or hanging can answer like this too. Then every other
        // folder would fail, and the storage would seem to be full of apps.
        self.check_storage().await?;
        let is_lost = matches!(error, Error::Changed | Error::NotFound | Error::NotShared);
        if let Some((parent, _)) = folder.path.split()
            && is_lost
            && !folder.is_retry
        {
            // It was deleted, or the phone has given everything new numbers.
            self.change(State::put_back)?;
            self.look_again(&parent).await?;
            return self.change(|state| state.note_retry(&folder.path));
        }
        self.change(|state| {
            // Folders that belong to other apps are closed. They count as apps.
            if error != Error::AccessDenied {
                state.miss(1);
            }
            state.current = None;
        })
    }

    /// A phone can give everything new numbers at any time, so that this one belongs to another
    /// folder now. Only its name and the number of the folder that it is in are compared.
    async fn check_number(
        &self,
        path: &DevicePath,
        object: Option<ObjectId>,
        parent: Option<ObjectId>,
    ) -> Result<(), Error> {
        let (Some(object), Some((_, name))) = (object, path.split()) else {
            return Ok(());
        };
        let connection = self.session.connection();
        let child = connection.child(self.shared.storage, parent, object);
        let found = self.session.request_in_background(child).await?;
        let is_it = found.is_some_and(|now| now.kind == EntryKind::Folder && now.name == name);
        is_it.then_some(()).ok_or(Error::Changed)
    }

    /// Finds out the numbers of the folders in this folder, from the top on. Those that aren't
    /// found keep their old ones.
    async fn look_again(&self, wanted: &DevicePath) -> Result<(), End> {
        let mut names = wanted.components();
        let (mut path, mut object, mut parent) = (DevicePath::top(), None, None);
        loop {
            let mut folders: HashMap<String, Vec<ObjectId>> = HashMap::new();
            let add = |page: Vec<(ObjectId, Entry)>| {
                for (object, entry) in page {
                    if entry.kind == EntryKind::Folder {
                        folders.entry(entry.name).or_default().push(object);
                    }
                }
                Ok(())
            };
            // The numbers can have changed again since the last level.
            let read = match self.check_number(&path, object, parent).await {
                Ok(()) => self.read_items(object, add).await?,
                Err(error) => Err(error),
            };
            let is_complete = match read {
                Ok(unreadable) => unreadable == 0,
                Err(error) if error.ends_everything() => return Err(End::Failed(error)),
                Err(_) => return Ok(()),
            };
            let now = Subfolders {
                path: &path,
                object,
                visit: self.session.visit,
                folders: &folders,
                is_complete,
            };
            self.change(|state| state.renumber(&now))?;
            let Some(name) = names.next() else {
                return Ok(());
            };
            let Ok(next) = path.child(name) else {
                return Ok(());
            };
            path = next;
            parent = object;
            object = match folders.get(name).map(Vec::as_slice) {
                Some([one]) => Some(*one),
                None | Some([]) if is_complete => {
                    // It is gone with everything in it.
                    let is_gone = |one: &Waiting| super::is_in(&one.path, &path);
                    return self.change(|state| state.waiting.retain(|one| !is_gone(one)));
                }
                // Hidden, or nobody can say which one of several it was.
                _ => return Ok(()),
            };
        }
    }

    /// Passes on what is in a folder, page by page. Returns how many items the device couldn't
    /// describe, or why it couldn't be read to its end.
    ///
    /// Not a [`Listing`](crate::Listing), because that counts as somebody who is waiting, and
    /// replaces what the session remembers about the folders that are on the screen.
    async fn read_items(
        &self,
        folder: Option<ObjectId>,
        mut add: impl FnMut(Vec<(ObjectId, Entry)>) -> Result<(), End>,
    ) -> Result<Result<usize, Error>, End> {
        let session = &self.session;
        let list = session.connection().list(self.shared.storage, folder);
        let mut items = match session.request_in_background(list).await {
            Ok(items) => items,
            Err(error) => return Ok(Err(error)),
        };
        let mut unreadable = 0;
        loop {
            let mut page = Vec::new();
            let mut is_over = false;
            while page.len() < PAGE && !is_over {
                let item = async { items.next().await.transpose() };
                match session.request_in_background(item).await {
                    Ok(Some(Item::Known(object, entry))) => page.push((object, entry)),
                    Ok(Some(Item::Unreadable)) => unreadable += 1,
                    // The storage says that only some files are shared.
                    Ok(Some(Item::NotShared)) => {}
                    Ok(None) => is_over = true,
                    Err(error) => return Ok(Err(error)),
                }
            }
            add(page)?;
            if is_over {
                return Ok(Ok(unreadable));
            }
            self.give_way()?;
        }
    }

    /// Waits while something is copied or played, and lets others in first.
    fn give_way(&self) -> Result<(), End> {
        let session = &self.session;
        let is_busy = || session.traffic.is_copying() || session.is_playing();
        self.check_session()?;
        if is_busy() {
            self.change(|state| state.progress = UsageState::GivesWay)?;
            while is_busy() {
                self.pause_for(LOOK_AGAIN)?;
            }
            self.change(|state| state.progress = UsageState::Reading)?;
        }
        let start = Instant::now();
        let mut quiet = session.is_asked().then_some(None);
        while let Some(since) = &mut quiet
            && start.elapsed() < OTHERS_FIRST
        {
            if session.is_asked() {
                *since = None;
            } else if since.get_or_insert_with(Instant::now).elapsed() >= QUIET {
                break;
            }
            self.pause_for(LOOK_FOR_OTHERS)?;
        }
        Ok(())
    }

    /// If there is a better connection, it is used only after this one has ended. Copies wait for
    /// that too, so this mustn't keep it.
    fn check_session(&self) -> Result<(), End> {
        if self.session.is_leaving() || !self.session.is_open() {
            return Err(End::Failed(Error::Disconnected));
        }
        Ok(())
    }

    /// Ends early if the reading is stopped or the session ends.
    fn pause_for(&self, time: Duration) -> Result<(), End> {
        let end = Instant::now() + time;
        let mut state = self.shared.state();
        loop {
            if state.run != self.run || !state.is_running() {
                return Err(End::Replaced);
            }
            self.check_session()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            let waited = self.shared.wake.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}
