// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Runs requests to devices, independently of who waits for them.

use std::collections::VecDeque;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
use std::thread;

use futures_channel::oneshot;
use futures_executor::block_on;
use futures_util::stream::{AbortHandle, AbortRegistration, Abortable};

/// Why a request has no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    /// It never began, because the app is quitting.
    Quitting,
    /// It never began, because nobody waits for it any more.
    Cancelled,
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
/// nothing else. [`Turns`] keeps the number of threads small.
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
                // An error means that nobody waits any more.
                let _ = sender.send(result);
                // Only now, so that the result is there when `finish` returns. Also
                // dropped by a panic.
                drop(running);
            })
            .map_err(|_| Lost::NoThread)?;
        // The sender is only dropped without a result if the thread panicked.
        result.await.map_err(|_| Lost::Panicked)
    }

    /// Like [`run`](Self::run) for something that only reads. It waits for its turn
    /// without a thread, and never begins if it is cancelled until then.
    pub(crate) async fn read<T: Send + 'static>(
        self: &Arc<Self>,
        turns: &Arc<Turns>,
        cancellation: &Cancellation,
        request: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, Lost> {
        let turn = Abortable::new(turns.queue(), cancellation.registration())
            .await
            .map_err(|_| Lost::Cancelled)?;
        self.run(async move {
            let _turn = turn;
            request.await
        })
        .await
    }

    /// Like [`run`](Self::run) for a change. It begins even if nobody waits for it
    /// any more when its turn comes, and [`finish`](Self::finish) waits for it.
    pub(crate) async fn change<T: Send + 'static>(
        self: &Arc<Self>,
        turns: &Arc<Turns>,
        request: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, Lost> {
        // Joins the queue here and not on the thread, so that changes keep their order.
        let turn = turns.queue();
        self.run(async move {
            let _turn = turn.await;
            request.await
        })
        .await
    }

    /// Lets no more requests begin and waits until all of them have ended. There is no
    /// limit, but dropping the future is safe, and this can be called again.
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

    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        self.state().running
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

/// The requests to one device, one after another in the order they were made.
///
/// The device does only one thing at a time anyway. But the lock in `mtp-rs` isn't
/// fair, so a change could wait behind a long read for as long as that goes on, and
/// each waiting request would need a thread.
#[derive(Default)]
pub(crate) struct Turns(Mutex<Queue>);

#[derive(Default)]
struct Queue {
    is_taken: bool,
    waiting: VecDeque<oneshot::Sender<Turn>>,
}

impl Turns {
    /// Joins the queue at once. Dropping the future leaves it again.
    ///
    /// The future never fails: whoever has the turn keeps the queue alive.
    fn queue(self: &Arc<Self>) -> oneshot::Receiver<Turn> {
        let (sender, turn) = oneshot::channel();
        let mut queue = self.lock();
        queue.waiting.retain(|waiting| !waiting.is_canceled());
        if queue.is_taken {
            queue.waiting.push_back(sender);
        } else {
            queue.is_taken = true;
            drop(queue);
            let _ = sender.send(Turn(Some(Arc::clone(self))));
        }
        turn
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The right to use the device. Goes to the next in the queue when it is dropped.
struct Turn(Option<Arc<Turns>>);

impl Drop for Turn {
    fn drop(&mut self) {
        let Some(turns) = self.0.take() else { return };
        loop {
            let mut queue = turns.lock();
            let Some(next) = queue.waiting.pop_front() else {
                queue.is_taken = false;
                return;
            };
            drop(queue);
            match next.send(Turn(Some(Arc::clone(&turns)))) {
                Ok(()) => return,
                // Has left the queue. Emptied, so that dropping it does nothing.
                Err(mut turn) => turn.0 = None,
            }
        }
    }
}

/// Tells a read that nobody waits for it any more. If it has begun already, it goes
/// on. Use a new one for each request.
pub(crate) struct Cancellation {
    handle: AbortHandle,
    registration: Mutex<Option<AbortRegistration>>,
}

impl Cancellation {
    pub(crate) fn new() -> Self {
        let (handle, registration) = AbortHandle::new_pair();
        Self {
            handle,
            registration: Mutex::new(Some(registration)),
        }
    }

    pub(crate) fn cancel(&self) {
        self.handle.abort();
    }

    pub(crate) fn registration(&self) -> AbortRegistration {
        let mut registration = self
            .registration
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        registration
            .take()
            .unwrap_or_else(|| AbortHandle::new_pair().1)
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
    use std::pin::pin;
    use std::sync::mpsc;
    use std::task::{Context, Wake};
    use std::time::Duration;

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

    /// Like `block_on`, but fails instead of hanging if nothing wakes the future.
    fn wait_for<T>(future: impl Future<Output = T>) -> T {
        struct Signal(mpsc::Sender<()>);
        impl Wake for Signal {
            fn wake(self: Arc<Self>) {
                // Nobody listens any more once the future is done.
                let _ = self.0.send(());
            }
        }
        let (sender, woken) = mpsc::channel();
        let waker = Waker::from(Arc::new(Signal(sender)));
        let mut future = pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
                return value;
            }
            let woken = woken.recv_timeout(Duration::from_secs(10));
            woken.expect("nothing woke the future");
        }
    }

    #[test]
    fn requests_take_turns_in_their_order() {
        let requests = Arc::<Requests>::default();
        let turns = Arc::<Turns>::default();
        let order = Arc::<Mutex<Vec<&str>>>::default();
        let note = |name| {
            let order = Arc::clone(&order);
            async move { order.lock().unwrap().push(name) }
        };
        let cancellations = [(); 4].map(|()| Cancellation::new());
        let [first, second, cancelled, last] = &cancellations;
        let holder = turns.queue().now_or_never().unwrap();

        let mut read_1 = Box::pin(requests.read(&turns, first, note("read 1")));
        assert_eq!((&mut read_1).now_or_never(), None);
        let change = requests.change(&turns, note("change"));
        assert_eq!(change.now_or_never(), None);
        let mut never = Box::pin(requests.read(&turns, cancelled, note("cancelled")));
        assert_eq!((&mut never).now_or_never(), None);
        let mut read_2 = Box::pin(requests.read(&turns, second, note("read 2")));
        assert_eq!((&mut read_2).now_or_never(), None);
        // Only the change has a thread.
        assert_eq!(requests.running(), 1);
        cancelled.cancel();
        assert_eq!(never.now_or_never(), Some(Err(Lost::Cancelled)));
        // Also if it was cancelled before it joined the queue.
        last.cancel();
        let never = requests.read(&turns, last, note("cancelled"));
        assert_eq!(never.now_or_never(), Some(Err(Lost::Cancelled)));

        drop(holder);
        let reads = wait_for(async { futures_util::join!(read_1, read_2) });
        assert_eq!(reads, (Ok(()), Ok(())));
        assert_eq!(*order.lock().unwrap(), ["read 1", "change", "read 2"]);
        assert!(turns.queue().now_or_never().is_some());
    }

    #[test]
    fn a_turn_is_passed_on_if_its_owner_is_gone() {
        let turns = Arc::<Turns>::default();
        let holder = turns.queue().now_or_never().unwrap();
        let (left, given, next) = (turns.queue(), turns.queue(), turns.queue());
        drop(left);
        drop(holder);
        // It has the turn now, but never looks.
        drop(given);
        assert!(next.now_or_never().is_some());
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
