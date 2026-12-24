// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Stopping with Control-C.
//!
//! Some phones stop answering when a request is abandoned. So the first Control-C only
//! asks: the current request is finished, and what is unfinished is cleaned up. The second
//! one leaves at once. Even then no incomplete file has its final name.

use std::future::poll_fn;
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
use std::thread;

use tether_core::Stop;

use crate::failure::{Failure, STOPPED};

#[derive(Clone, Default)]
pub struct Interrupt(Arc<Inner>);

#[derive(Default)]
struct Inner {
    /// Stops a running copy.
    stop: Stop,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    is_set: bool,
    /// Whoever waits for something else and wants to know about it.
    waiting: Option<Waker>,
}

impl Interrupt {
    /// Listens to Control-C from now on. Without this, or if it fails, Control-C ends the
    /// program at once, as usual.
    pub fn listen(&self) -> io::Result<()> {
        let (mut presses, signal) = UnixStream::pair()?;
        let interrupt = self.clone();
        // It is there before the first signal can come.
        thread::Builder::new()
            .name("control-c".into())
            .spawn(move || {
                let mut press = [0];
                while presses.read_exact(&mut press).is_ok() {
                    if !interrupt.press() {
                        say(
                            "Left at once. An unfinished copy may stay behind, with a name that starts with “.tether-”.",
                        );
                        std::process::exit(STOPPED.into());
                    }
                    say(
                        "Stopping, as soon as the phone has finished its current request. Press Control-C again to leave at once.",
                    );
                }
            })?;
        signal_hook::low_level::pipe::register(signal_hook::consts::SIGINT, signal)?;
        Ok(())
    }

    /// Returns whether this was the first time.
    pub fn press(&self) -> bool {
        self.0.stop.stop();
        let mut state = self.state();
        let is_first = !std::mem::replace(&mut state.is_set, true);
        if let Some(waiting) = state.waiting.take() {
            waiting.wake();
        }
        is_first
    }

    pub fn is_set(&self) -> bool {
        self.state().is_set
    }

    /// Ends a command between two requests.
    pub fn check(&self) -> Result<(), Failure> {
        if self.is_set() {
            return Err(Failure::stopped());
        }
        Ok(())
    }

    /// Ends the copy that it is given to.
    pub fn stop(&self) -> &Stop {
        &self.0.stop
    }

    /// Waits for something that can be dropped at any time. `None` after Control-C.
    pub async fn or<T>(&self, future: impl Future<Output = T>) -> Option<T> {
        let mut future = pin!(future);
        poll_fn(|context| {
            {
                let mut state = self.state();
                if state.is_set {
                    return Poll::Ready(None);
                }
                state.waiting = Some(context.waker().clone());
            }
            future.as_mut().poll(context).map(Some)
        })
        .await
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn say(text: &str) {
    let mut err = io::stderr();
    // Takes the place of the progress.
    let start = if err.is_terminal() { "\r\x1b[K" } else { "" };
    let _ = writeln!(err, "{start}{text}");
}
