// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Stopping with Ctrl+C.
//!
//! Some phones stop answering when a request is abandoned. So Ctrl+C first only asks:
//! the current request is finished, and then the tool cleans up. The third time, it
//! leaves at once.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tether_core::Stop;

#[derive(Clone, Default)]
pub struct Interrupt(Arc<Inner>);

#[derive(Default)]
struct Inner {
    presses: AtomicU8,
    /// Stops the copy that is running.
    copy: Mutex<Option<Stop>>,
}

impl Interrupt {
    /// Counts one Ctrl+C and returns how many there were since the last
    /// [`clear`](Self::clear).
    pub fn press(&self) -> u8 {
        let before = self.0.presses.fetch_add(1, Ordering::AcqRel);
        if let Some(copy) = &*self.0.copy.lock().unwrap_or_else(PoisonError::into_inner) {
            copy.stop();
        }
        before.saturating_add(1)
    }

    pub fn is_set(&self) -> bool {
        self.0.presses.load(Ordering::Acquire) > 0
    }

    /// Lets the next Ctrl+C count as the first one again.
    pub fn clear(&self) {
        self.0.presses.store(0, Ordering::Release);
    }

    /// A stop for a copy that is about to begin. Use only one at a time.
    pub fn for_copy(&self) -> Stop {
        let stop = Stop::new();
        *self.0.copy.lock().unwrap_or_else(PoisonError::into_inner) = Some(stop.clone());
        // It may have been pressed just before.
        if self.is_set() {
            stop.stop();
        }
        stop
    }
}
