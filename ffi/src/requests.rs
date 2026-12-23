// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Runs requests to devices, independently of who waits for them.

use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
use std::thread;

use futures_channel::oneshot;
use futures_executor::block_on;

/// Why a request has no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    /// It never began, because the app is quitting.
    Quitting,
    /// It never began, because the system can't start another thread.
    NoThread,
    /// It began and then panicked, so nobody knows how far it got.
    Panicked,
}

/// Everything that is running on devices.
///
/// A phone can stop answering when a request is abandoned, so a request that has
/// begun always runs to its end. Each has a thread of its own: some requests block
/// theirs, two phones have to work at the same time, and a panic then affects
/// nothing else. There are few threads, because the interface is coarse and one
/// phone does one thing at a time.
#[derive(Default)]
pub(crate) struct Requests(Mutex<State>);

#[derive(Default)]
struct State {
    running: usize,
    is_quitting: bool,
    /// Whoever waits for the last request to end.
    waiting: Vec<Waker>,
}

impl Requests {
    /// Runs a request to its end and returns its result. If the returned future is
    /// dropped after it was polled once, the request still goes on.
    pub(crate) async fn run<T: Send + 'static>(
        self: &Arc<Self>,
        request: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, Lost> {
        let running = Running::begin(self)?;
        let (sender, result) = oneshot::channel();
        thread::Builder::new()
            .name("tether-request".into())
            .spawn(move || {
                let result = block_on(request);
                // It has ended before anyone hears of it. Also dropped by a panic.
                drop(running);
                // An error means that nobody waits any more.
                let _ = sender.send(result);
            })
            .map_err(|_| Lost::NoThread)?;
        // The sender is only dropped without a result if the thread panicked.
        result.await.map_err(|_| Lost::Panicked)
    }

    /// Lets no more requests begin and waits until all of them have ended.
    pub(crate) async fn finish(&self) {
        self.state().is_quitting = true;
        std::future::poll_fn(|context| {
            let mut state = self.state();
            if state.running == 0 {
                return Poll::Ready(());
            }
            state.waiting.push(context.waker().clone());
            Poll::Pending
        })
        .await;
    }

    pub(crate) fn is_quitting(&self) -> bool {
        self.state().is_quitting
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Counts one request for as long as it runs, even if it panics.
struct Running(Arc<Requests>);

impl Running {
    fn begin(requests: &Arc<Requests>) -> Result<Self, Lost> {
        let mut state = requests.state();
        if state.is_quitting {
            return Err(Lost::Quitting);
        }
        state.running += 1;
        Ok(Self(Arc::clone(requests)))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let waiting = {
            let mut state = self.0.state();
            state.running -= 1;
            if state.running > 0 {
                return;
            }
            std::mem::take(&mut state.waiting)
        };
        waiting.into_iter().for_each(Waker::wake);
    }
}

/// Something that may let go of a device when it is dropped.
///
/// Swift drops its objects wherever it last used them, often on the main thread.
/// Talking to the USB system there could make the app stutter.
pub(crate) struct DropElsewhere<T: Send + 'static>(Option<T>);

impl<T: Send + 'static> DropElsewhere<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(Some(value))
    }
}

impl<T: Send + 'static> Deref for DropElsewhere<T> {
    type Target = T;

    #[expect(clippy::expect_used, reason = "only `drop` takes the value out")]
    fn deref(&self) -> &T {
        self.0.as_ref().expect("in use after it was dropped")
    }
}

impl<T: Send + 'static> Drop for DropElsewhere<T> {
    fn drop(&mut self) {
        let value = self.0.take();
        // If there is no thread, the value is dropped here, with the closure.
        let _ = thread::Builder::new()
            .name("tether-drop".into())
            .spawn(move || drop(value));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use futures_util::FutureExt;

    use super::*;

    #[test]
    fn a_request_goes_on_when_nobody_waits_for_it() {
        let requests = Arc::<Requests>::default();
        let (go_on, wait) = mpsc::channel();
        let (done, is_done) = mpsc::channel();
        let request = requests.run(async move {
            wait.recv().unwrap();
            done.send(()).unwrap();
        });
        // Polled once, then dropped.
        assert_eq!(request.now_or_never(), None);
        let mut finish = Box::pin(requests.finish());
        assert_eq!((&mut finish).now_or_never(), None);

        go_on.send(()).unwrap();
        block_on(finish);
        // `finish` waited for it, so the result must already be there.
        assert_eq!(is_done.try_recv(), Ok(()));
    }

    #[test]
    fn a_panic_leaves_nothing_locked() {
        let requests = Arc::<Requests>::default();
        let lock = Arc::new(futures_util::lock::Mutex::new(()));
        let held = Arc::clone(&lock);
        let panicking = requests.run(async move {
            let _held = held.lock().await;
            panic!("this panic is part of the test");
        });
        assert_eq!(block_on(panicking), Err::<(), _>(Lost::Panicked));
        let next = requests.run(async move { *lock.lock().await });
        assert_eq!(block_on(next), Ok(()));
        block_on(requests.finish());
    }

    #[test]
    fn nothing_begins_once_the_app_quits() {
        let requests = Arc::<Requests>::default();
        block_on(requests.finish());
        assert_eq!(block_on(requests.run(async {})), Err(Lost::Quitting));
    }

    #[test]
    fn values_are_dropped_on_another_thread() {
        struct Tell(mpsc::Sender<thread::ThreadId>);
        impl Drop for Tell {
            fn drop(&mut self) {
                self.0.send(thread::current().id()).unwrap();
            }
        }
        let (sender, dropped) = mpsc::channel();
        drop(DropElsewhere::new(Tell(sender)));
        assert_ne!(dropped.recv().unwrap(), thread::current().id());
    }
}
