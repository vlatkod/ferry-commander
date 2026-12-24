// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a device is busy with, for whoever has to stay out of the way.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Waker;

#[derive(Default)]
pub(crate) struct Traffic(Mutex<State>);

#[derive(Default)]
struct State {
    copies: usize,
    held: usize,
    /// Woken at the next change of either.
    waiting: Vec<Waker>,
}

impl Traffic {
    /// Something is being copied for as long as the result is kept.
    pub(crate) fn copy(&self) -> impl Drop + use<'_> {
        Entry::new(self, |state| &mut state.copies)
    }

    /// A file is being sent in one piece for as long as the result is kept. The device
    /// answers nobody else during that time.
    pub(crate) fn hold(&self) -> impl Drop + use<'_> {
        Entry::new(self, |state| &mut state.held)
    }

    pub(crate) fn is_copying(&self) -> bool {
        self.state().copies > 0
    }

    pub(crate) fn is_held(&self) -> bool {
        self.state().held > 0
    }

    /// Wakes once when something changes. Ask what is the case after this and not before,
    /// or a change can be missed.
    pub(crate) fn wake_later(&self, waker: &Waker) {
        let mut state = self.state();
        if !state.waiting.iter().any(|known| known.will_wake(waker)) {
            state.waiting.push(waker.clone());
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Count = fn(&mut State) -> &mut usize;

struct Entry<'a>(&'a Traffic, Count);

impl<'a> Entry<'a> {
    fn new(traffic: &'a Traffic, count: Count) -> Self {
        change(traffic, |state| *count(state) += 1);
        Self(traffic, count)
    }
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        change(self.0, |state| *(self.1)(state) -= 1);
    }
}

fn change(traffic: &Traffic, change: impl FnOnce(&mut State)) {
    let waiting = {
        let mut state = traffic.state();
        let before = (state.copies > 0, state.held > 0);
        change(&mut state);
        if before == (state.copies > 0, state.held > 0) {
            return;
        }
        std::mem::take(&mut state.waiting)
    };
    waiting.into_iter().for_each(Waker::wake);
}
