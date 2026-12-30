// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Small pictures are made on a thread of their own, so that a copy doesn't have to wait for
//! them.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Which picture: the storage, the file, its revision and the wanted size.
type Key = (u64, u64, u64, u16);

/// Makes one picture at a time, and keeps it until somebody asks for another one.
#[derive(Clone, Default)]
pub(super) struct Pictures(Arc<(Mutex<Option<Job>>, Condvar)>);

struct Job {
    key: Key,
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
    result: Option<Vec<u8>>,
}

impl Drop for Finish {
    fn drop(&mut self) {
        if let Some(job) = &mut *self.pictures.job() {
            job.state = State::Done(self.result.take());
        }
        self.pictures.0.1.notify_all();
    }
}

impl Pictures {
    fn job(&self) -> MutexGuard<'_, Option<Job>> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the picture, but not longer than `patience`.
    pub(super) fn get(
        &self,
        key: Key,
        patience: Duration,
        make: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
    ) -> Made {
        let end = Instant::now() + patience;
        let mut make = Some(make);
        let mut job = self.job();
        loop {
            match &mut *job {
                Some(Job {
                    key: other,
                    state: State::Done(picture),
                }) if *other == key => return Made::Ready(picture.clone()),
                Some(Job {
                    state: State::Running,
                    ..
                }) => {
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Made::NotYet;
                    }
                    let waited = self.0.1.wait_timeout(job, left);
                    job = waited.unwrap_or_else(PoisonError::into_inner).0;
                }
                _ => {
                    // It was made, and is another one already. That can't happen with one
                    // thread that asks.
                    let Some(make) = make.take() else {
                        return Made::NotYet;
                    };
                    *job = Some(Job {
                        key,
                        state: State::Running,
                    });
                    // If no thread can be started, dropping this ends the job.
                    let finish = Finish {
                        pictures: self.clone(),
                        result: None,
                    };
                    drop(job);
                    let _ = thread::Builder::new().spawn(move || {
                        let mut finish = finish;
                        finish.result = make();
                    });
                    job = self.job();
                }
            }
        }
    }
}
