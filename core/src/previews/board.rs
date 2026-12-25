// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Decides which request comes next, and when. It doesn't know the time and asks nobody, so
//! tests can go through hours of it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::cache::{Incoming, Key};
use super::{MIB, Slot, Wanted};

/// One request on its way.
pub(super) struct Job {
    pub(super) slot: Arc<Slot>,
    pub(super) key: Key,
    pub(super) stage: Stage,
    /// The device isn't asked before this.
    pub(super) due: Instant,
}

/// What to try next.
pub(super) enum Stage {
    Thumbnail,
    Start,
    /// With what has arrived so far.
    File(Option<Box<Incoming>>),
}

/// How to share the device.
///
/// `pull` and `push` let others in every two seconds or so, for as long as somebody asks
/// without a break. So during a copy, previews ask for a short `turn` and are quiet for a
/// `rest` after it, which ends before the next such moment.
#[derive(Clone)]
pub(super) struct Pace {
    pub(super) turn: Duration,
    pub(super) rest: Duration,
    /// How long one part of a file may take without a copy. Nobody else gets the device in
    /// that time, and neither quitting nor ejecting can cut it short.
    pub(super) part: Duration,
}

// Together at most 5 to 8% of a copy's time, if thumbnails take less than 50 ms.
impl Default for Pace {
    fn default() -> Self {
        Self {
            turn: Duration::from_millis(75),
            rest: Duration::from_millis(1500),
            part: Duration::from_millis(250),
        }
    }
}

const FIRST_PART: u64 = MIB;
const LEAST_PART: u64 = MIB / 4;
const MOST_PART: u64 = 8 * MIB;

pub(super) struct Board {
    /// In the order they were made.
    jobs: Vec<Job>,
    pace: Pace,
    /// When the device answered first in this turn, and when it answered last.
    turn: Option<(Instant, Instant)>,
    /// Bytes a second.
    speed: Option<u64>,
}

pub(super) enum Next {
    Run(Box<Job>),
    Wait(Duration),
    /// Until something changes.
    Sleep,
    /// There is nothing to do.
    End,
}

impl Board {
    pub(super) fn new(pace: Pace) -> Self {
        Self {
            jobs: Vec::new(),
            pace,
            turn: None,
            speed: None,
        }
    }

    pub(super) fn add(&mut self, job: Job) {
        self.jobs.retain(|job| !job.slot.is_cancelled());
        self.jobs.push(job);
    }

    /// Whoever waits for these, now that nobody works on them any more.
    pub(super) fn take(&mut self) -> Vec<Arc<Slot>> {
        self.jobs.drain(..).map(|job| job.slot).collect()
    }

    /// Hands out the next job. It comes back with [`add`](Self::add) if it isn't done.
    pub(super) fn next(&mut self, now: Instant, is_copying: bool, is_held: bool) -> Next {
        self.jobs.retain(|job| !job.slot.is_cancelled());
        let Some(due) = self.due() else {
            return Next::End;
        };
        if is_held {
            return Next::Sleep;
        }
        let mut begin = due;
        if is_copying
            && let Some((first, last)) = self.turn
            && now >= first + self.pace.turn
        {
            begin = begin.max(last + self.pace.rest);
        }
        if let Some(wait) = begin.checked_duration_since(now).filter(|w| !w.is_zero()) {
            return Next::Wait(wait);
        }
        let ready = self
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, job)| job.due <= now && !self.is_on_its_way(job));
        // The first of those that are equally urgent.
        match ready.min_by_key(|(_, job)| job.urgency()) {
            Some((index, _)) => Next::Run(Box::new(self.jobs.remove(index))),
            None => Next::Sleep,
        }
    }

    /// Whether somebody else has begun to load the same file. It will be in the cache then.
    fn is_on_its_way(&self, job: &Job) -> bool {
        matches!(job.stage, Stage::File(None))
            && self
                .jobs
                .iter()
                .any(|other| matches!(other.stage, Stage::File(Some(_))) && other.key == job.key)
    }

    /// When the first job may begin.
    pub(super) fn due(&self) -> Option<Instant> {
        self.jobs.iter().map(|job| job.due).min()
    }

    /// Notes when a job began, and when the device answered it for the first and for the last
    /// time.
    pub(super) fn ran(&mut self, began: Instant, first: Instant, last: Instant) {
        let waited = first.saturating_duration_since(began);
        self.turn = match self.turn {
            // Also if finding the file took longer than the rest of the turn.
            Some((start, _)) if began < start + self.pace.turn && waited < self.pace.rest => {
                Some((start, last))
            }
            // It had to wait for the next pause, or it is the first one.
            _ => Some((first, last)),
        };
    }

    /// Notes how long some bytes took. Too few of them say nothing.
    pub(super) fn learn(&mut self, bytes: u64, time: Duration) {
        if bytes < LEAST_PART / 2 {
            return;
        }
        let millis = u64::try_from(time.as_millis()).unwrap_or(u64::MAX).max(1);
        let speed = bytes.saturating_mul(1000) / millis;
        self.speed = Some(self.speed.map_or(speed, |old| u64::midpoint(old, speed)));
    }

    /// How many bytes to read at once.
    pub(super) fn part(&self, now: Instant, is_copying: bool) -> u32 {
        let time = if is_copying {
            let passed = self
                .turn
                .map(|(first, _)| now.saturating_duration_since(first));
            // A turn that is over means that this is the first request of the next one.
            let left = passed.and_then(|passed| self.pace.turn.checked_sub(passed));
            left.unwrap_or(self.pace.turn)
        } else {
            self.pace.part
        };
        let millis = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
        let first = if is_copying { LEAST_PART } else { FIRST_PART };
        let bytes = self
            .speed
            .map_or(first, |speed| speed.saturating_mul(millis) / 1000);
        u32::try_from(bytes.clamp(LEAST_PART, MOST_PART)).unwrap_or(u32::MAX)
    }
}

impl Job {
    /// Less is more urgent: the first picture of what is selected, then those of a list, and
    /// then better ones.
    fn urgency(&self) -> u8 {
        match (&self.stage, self.slot.wanted) {
            (Stage::File(_), _) => 2,
            (_, Wanted::Thumbnail) => 1,
            (_, Wanted::Best | Wanted::File) => 0,
        }
    }
}
