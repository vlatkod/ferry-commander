// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Small pictures are made on a thread of their own, so that a copy doesn't have to wait for
//! them.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Which picture: the file, its revision and the wanted size. Not the number of the file, because
/// every connection has its own numbers.
type Key = (PathBuf, u64, u16);

/// So many pictures are kept until somebody asks for them again. With only one, two Macs that take
/// turns would throw away each other's.
const KEPT: usize = 8;

/// A picture that takes longer is probably never ready, and no reason to make none any more.
const STUCK: Duration = Duration::from_mins(1);

/// So many may be stuck. Each of them has a thread.
const MOST_STUCK: usize = 3;

/// Makes one picture at a time, for all Macs together.
#[derive(Clone)]
pub(super) struct Pictures(Arc<Inside>);

struct Inside {
    /// The newest one is the last.
    jobs: Mutex<Vec<Job>>,
    wake: Condvar,
    stuck: Duration,
}

struct Job {
    key: Key,
    since: Instant,
    state: State,
}

enum State {
    Running,
    /// With the picture, if there is one.
    Done(Option<Vec<u8>>),
}

pub(super) enum Made {
    /// With the picture, if there is one.
    Ready(Option<Vec<u8>>),
    /// Asking again later can find it.
    NotYet,
}

/// Sets the result, also after a panic.
struct Finish {
    pictures: Pictures,
    key: Key,
    result: Option<Vec<u8>>,
}

impl Drop for Finish {
    fn drop(&mut self) {
        let mut jobs = self.pictures.jobs();
        if let Some(place) = jobs.iter().position(|job| job.key == self.key) {
            jobs[place].state = State::Done(self.result.take());
        }
        while jobs.iter().filter(|job| !job.is_running()).count() > KEPT
            && let Some(oldest) = jobs.iter().position(|job| !job.is_running())
        {
            jobs.remove(oldest);
        }
        self.pictures.0.wake.notify_all();
    }
}

impl Job {
    fn is_running(&self) -> bool {
        matches!(self.state, State::Running)
    }
}

impl Default for Pictures {
    fn default() -> Self {
        Self::new(STUCK)
    }
}

impl Pictures {
    fn new(stuck: Duration) -> Self {
        Self(Arc::new(Inside {
            jobs: Mutex::default(),
            wake: Condvar::new(),
            stuck,
        }))
    }

    fn jobs(&self) -> MutexGuard<'_, Vec<Job>> {
        self.0.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the picture, but not longer than `patience`, and not for one that has taken
    /// that long already. So one that is never ready costs this time only once.
    pub(super) fn get(
        &self,
        key: &Key,
        patience: Duration,
        make: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
    ) -> Made {
        let end = Instant::now() + patience;
        let mut make = Some(make);
        let mut jobs = self.jobs();
        loop {
            let place = jobs.iter().position(|job| job.key == *key);
            // The one to wait for: this one, or the one that has to be ready before it.
            let since = if let Some(place) = place {
                if let State::Done(picture) = &jobs[place].state {
                    return Made::Ready(picture.clone());
                }
                jobs[place].since
            } else {
                let running = jobs.iter().filter(|job| job.is_running());
                let is_stuck = |job: &Job| job.since.elapsed() >= self.0.stuck;
                let (stuck, busy): (Vec<_>, Vec<_>) = running.partition(|job| is_stuck(job));
                match busy.first() {
                    Some(job) => job.since,
                    None if stuck.len() >= MOST_STUCK => return Made::NotYet,
                    None => {
                        // It was made, but so many others were made since that it is gone.
                        let Some(make) = make.take() else {
                            return Made::NotYet;
                        };
                        jobs.push(Job {
                            key: key.clone(),
                            since: Instant::now(),
                            state: State::Running,
                        });
                        drop(jobs);
                        self.start(key.clone(), make);
                        jobs = self.jobs();
                        continue;
                    }
                }
            };
            let left = end.min(since + patience);
            let left = left.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Made::NotYet;
            }
            let waited = self.0.wake.wait_timeout(jobs, left);
            jobs = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn start(&self, key: Key, make: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) {
        // If no thread can be started, dropping this ends the job.
        let finish = Finish {
            pictures: self.clone(),
            key,
            result: None,
        };
        let _ = thread::Builder::new().spawn(move || {
            let mut finish = finish;
            finish.result = make();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATIENCE: Duration = Duration::from_millis(20);

    fn key(name: &str) -> Key {
        (name.into(), 1, 1)
    }

    fn slow() -> Vec<u8> {
        thread::sleep(Duration::from_millis(60));
        vec![1]
    }

    #[test]
    fn two_macs_do_not_throw_away_the_pictures_of_each_other() {
        let pictures = Pictures::default();
        let mut missing = vec![key("a"), key("b")];
        let start = Instant::now();
        while !missing.is_empty() {
            missing
                .retain(|key| matches!(pictures.get(key, PATIENCE, || Some(slow())), Made::NotYet));
            assert!(start.elapsed() < Duration::from_secs(5));
        }
        // They are still there.
        for key in [key("a"), key("b")] {
            let made = pictures.get(&key, PATIENCE, || panic!("it was made already"));
            assert!(matches!(made, Made::Ready(Some(_))));
        }
    }

    #[test]
    fn pictures_that_are_never_ready_do_not_stop_the_others() {
        let pictures = Pictures::new(PATIENCE);
        for number in 0..MOST_STUCK {
            let ready = pictures.get(&key(&format!("good {number}")), PATIENCE * 50, || None);
            assert!(matches!(ready, Made::Ready(None)));
            let stuck = pictures.get(&key(&format!("stuck {number}")), PATIENCE, || {
                thread::park();
                None
            });
            assert!(matches!(stuck, Made::NotYet));
            thread::sleep(PATIENCE);
        }
        // But there is an end to it.
        let made = pictures.get(&key("another"), PATIENCE, || Some(vec![1]));
        assert!(matches!(made, Made::NotYet));
        let made = pictures.get(&key("good 1"), PATIENCE, || panic!("it was made already"));
        assert!(matches!(made, Made::Ready(None)));
    }

    #[test]
    fn only_some_pictures_are_kept() {
        let pictures = Pictures::default();
        for number in 0..KEPT * 3 {
            pictures.get(&key(&number.to_string()), PATIENCE * 50, || None);
        }
        assert_eq!(pictures.jobs().len(), KEPT);
    }
}
