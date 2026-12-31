// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sends what the phone says, and shows the Mac that the phone is still there while an answer
//! takes longer.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ferry_link::{LinkError, Sender};
use ferry_messages::{Answer, Text};

pub(super) struct Pulse {
    sender: Sender,
    every: Duration,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    /// When something was sent, if the Mac is waiting for an answer.
    last: Option<Instant>,
    has_changed: bool,
    /// The new name of the phone, if the Mac doesn't know it yet.
    called: Option<Text>,
    is_over: bool,
}

/// Ends the thread of the pulse, also after a panic.
pub(super) struct Beating<'a>(&'a Pulse);

impl Drop for Beating<'_> {
    fn drop(&mut self) {
        self.0.state().is_over = true;
        self.0.wake.notify_all();
    }
}

impl Pulse {
    pub(super) fn new(sender: Sender, every: Duration) -> Self {
        Self {
            sender,
            every,
            state: Mutex::default(),
            wake: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn until_dropped(&self) -> Beating<'_> {
        Beating(self)
    }

    /// Runs on a thread of its own, until [`Beating`] is dropped.
    pub(super) fn run(&self) {
        let mut state = self.state();
        while !state.is_over {
            let quiet = state.last.map(|last| last.elapsed());
            let notice = if let Some(name) = state.called.take() {
                Answer::Called { name }
            } else if state.has_changed {
                state.has_changed = false;
                Answer::Changed
            } else if quiet.is_some_and(|quiet| quiet >= self.every) {
                Answer::Working
            } else {
                let wait = self.every.saturating_sub(quiet.unwrap_or_default());
                let waited = self.wake.wait_timeout(state, wait);
                state = waited.unwrap_or_else(PoisonError::into_inner).0;
                continue;
            };
            drop(state);
            if self.send(&notice).is_err() {
                // The other thread notices it too, and ends the connection.
                return;
            }
            state = self.state();
        }
    }

    /// A request has arrived. From now on, the Mac waits. The bytes that follow a request don't
    /// change when it has heard something last.
    pub(super) fn begin(&self) {
        self.state().last.get_or_insert_with(Instant::now);
        self.wake.notify_all();
    }

    /// The answer is complete.
    pub(super) fn rest(&self) {
        self.state().last = None;
    }

    /// Tells the Mac that it should ask for the storages again.
    pub(super) fn tell_change(&self) {
        self.state().has_changed = true;
        self.wake.notify_all();
    }

    /// Tells the Mac how the person calls this phone.
    pub(super) fn tell_name(&self, name: Text) {
        self.state().called = Some(name);
        self.wake.notify_all();
    }

    pub(super) fn send(&self, answer: &Answer) -> Result<(), LinkError> {
        self.sender
            .send(&answer.encode().map_err(LinkError::Format)?)?;
        if let Some(last) = &mut self.state().last {
            *last = Instant::now();
        }
        Ok(())
    }
}
