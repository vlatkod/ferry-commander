// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::time::{Duration, Instant};

/// Measures how fast bytes arrive. The first ones only start the clock: before them, others
/// may have their turn.
#[derive(Default)]
pub(crate) struct Stopwatch {
    start: Option<Instant>,
    timed: Option<(u64, Duration)>,
}

impl Stopwatch {
    pub(crate) fn arrived(&mut self, bytes: usize, now: Instant) {
        if let Some(start) = self.start {
            let before = self.timed.map_or(0, |(bytes, _)| bytes);
            self.timed = Some((before + bytes as u64, now.saturating_duration_since(start)));
        } else {
            self.start = Some(now);
        }
    }

    pub(crate) fn timed(&self) -> Option<(u64, Duration)> {
        self.timed
    }
}
