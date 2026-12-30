// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The thread that reads the folders.

use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use futures_executor::block_on;

use super::{Shared, State, UsageState, Waiting};
use crate::pull::MAX_DEPTH;
use crate::{Error, Session};

/// How often to look whether something is still copied.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// Others are let in first until nobody has asked for so long, but not for ever.
const QUIET: Duration = Duration::from_millis(20);
const OTHERS_FIRST: Duration = Duration::from_secs(2);
const LOOK_FOR_OTHERS: Duration = Duration::from_millis(5);

/// Ends this thread's work. Somebody else has changed the state already.
struct Replaced;

struct Worker {
    shared: Arc<Shared>,
    session: Arc<Session>,
    run: u64,
}

pub(super) fn start(shared: &Arc<Shared>, session: &Arc<Session>) {
    let run = shared.change(|state| {
        if state.progress == UsageState::Complete {
            return None;
        }
        if matches!(state.progress, UsageState::Reading | UsageState::GivesWay) {
            if state
                .session
                .as_ref()
                .is_some_and(|known| Arc::ptr_eq(known, session))
            {
                return None;
            }
            state.put_back();
        }
        state.session = Some(Arc::clone(session));
        state.progress = UsageState::Reading;
        state.run += 1;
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
    let work = move || {
        let read = catch_unwind(AssertUnwindSafe(|| block_on(worker.read())));
        if read.is_err() {
            worker.fail(internal());
        }
    };
    let spawned = thread::Builder::new()
        .name("ferry-usage".into())
        .spawn(work);
    if spawned.is_err() {
        fail.change(|state| state.fail(internal()));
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
    async fn read(&self) {
        // A locked phone can look as if it were empty.
        if let Err(error) = self.session.storages().await {
            self.fail(error);
            return;
        }
        while let Ok(Some(folder)) = self.change(State::next_folder) {
            match self.read_folder(&folder).await {
                Ok(ControlFlow::Continue(())) => {}
                Ok(ControlFlow::Break(error)) => {
                    self.fail(error);
                    return;
                }
                Err(Replaced) => return,
            }
        }
        let _ = self.change(|state| {
            state.progress = UsageState::Complete;
            state.session = None;
        });
    }

    /// Changes something, unless another thread has taken over or the reading was stopped.
    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> Result<T, Replaced> {
        let is_mine = |state: &State| {
            let is_running = matches!(state.progress, UsageState::Reading | UsageState::GivesWay);
            state.run == self.run && is_running
        };
        if !is_mine(&self.shared.state()) {
            return Err(Replaced);
        }
        self.shared
            .change(|state| is_mine(state).then(|| change(state)))
            .ok_or(Replaced)
    }

    fn fail(&self, error: Error) {
        let _ = self.change(|state| state.fail(error));
    }

    /// Reads one folder. Breaks with the reason if the device can't be used any more.
    async fn read_folder(&self, folder: &Waiting) -> Result<ControlFlow<Error>, Replaced> {
        self.give_way()?;
        if folder.path.components().count() > MAX_DEPTH {
            self.change(|state| state.miss(1))?;
            return Ok(ControlFlow::Continue(()));
        }
        let result = self.read_pages(folder).await?;
        let Err(error) = result else {
            self.change(|state| state.current = None)?;
            return Ok(ControlFlow::Continue(()));
        };
        if error.ends_everything() {
            return Ok(ControlFlow::Break(error));
        }
        // A phone that is locked, gone or hanging can answer like this too. Then every other
        // folder would fail, and the storage would seem to be full of apps.
        if let Err(error) = self.session.storages().await {
            return Ok(ControlFlow::Break(error));
        }
        self.change(|state| match error {
            // Somebody has deleted it meanwhile.
            Error::NotFound | Error::NotAFolder => state.drop_current(),
            Error::Changed if !folder.is_retry => {
                state.put_back();
                if let Some(folder) = state.waiting.last_mut() {
                    folder.is_retry = true;
                }
            }
            // Folders that belong to other apps. They count as apps.
            Error::AccessDenied => state.current = None,
            _ => {
                state.miss(1);
                state.current = None;
            }
        })?;
        Ok(ControlFlow::Continue(()))
    }

    async fn read_pages(&self, folder: &Waiting) -> Result<Result<(), Error>, Replaced> {
        let mut listing = match self.session.list(self.shared.storage, &folder.path).await {
            Ok(listing) => listing,
            Err(error) => return Ok(Err(error)),
        };
        loop {
            match listing.next_page().await {
                Ok(Some(page)) => self.change(|state| state.add(page))?,
                Ok(None) => break,
                Err(error) => return Ok(Err(error)),
            }
            self.give_way()?;
        }
        let unreadable = listing.unreadable();
        if unreadable > 0 {
            self.change(|state| state.miss(unreadable))?;
        }
        Ok(Ok(()))
    }

    /// Waits while something is copied, and lets others in first.
    fn give_way(&self) -> Result<(), Replaced> {
        let traffic = &self.session.traffic;
        if traffic.is_copying() || self.session.is_playing() {
            self.change(|state| state.progress = UsageState::GivesWay)?;
            while traffic.is_copying() || self.session.is_playing() {
                self.pause_for(LOOK_AGAIN)?;
            }
            self.change(|state| state.progress = UsageState::Reading)?;
        }
        let start = Instant::now();
        let mut quiet = self.session.is_asked().then_some(None);
        while let Some(since) = &mut quiet
            && start.elapsed() < OTHERS_FIRST
        {
            if self.session.is_asked() {
                *since = None;
            } else if since.get_or_insert_with(Instant::now).elapsed() >= QUIET {
                break;
            }
            self.pause_for(LOOK_FOR_OTHERS)?;
        }
        Ok(())
    }

    /// Ends early if the reading is stopped.
    fn pause_for(&self, time: Duration) -> Result<(), Replaced> {
        let end = Instant::now() + time;
        let mut state = self.shared.state();
        loop {
            let is_stopped = state.progress == UsageState::Paused || state.run != self.run;
            if is_stopped {
                return Err(Replaced);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            let waited = self.shared.wake.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}
