// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Marks every moment at which something was just written, renamed or deleted, so that a
//! test can see what a crash at that moment would leave behind. Does nothing in the apps.

#[cfg(not(test))]
pub(crate) fn step(_: &'static str) {}

/// Fails if a test wants the disk with the queue to be full.
#[cfg(not(test))]
#[expect(clippy::unnecessary_wraps, reason = "only a test can make it fail")]
pub(crate) fn queue_disk() -> Result<(), rustix::io::Errno> {
    Ok(())
}

#[cfg(test)]
pub(crate) use hooks::{Hooks, drive, queue_disk, step};

#[cfg(test)]
mod hooks {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, SystemTime};

    use rustix::io::Errno;

    use crate::mac_folder::faults;

    /// What a test wants. The queue passes it on to its threads.
    #[derive(Clone, Default)]
    pub(crate) struct Hooks {
        pub(crate) on_step: Option<Arc<dyn Fn(&'static str) + Send + Sync>>,
        pub(crate) is_full: Arc<AtomicBool>,
        /// See [`faults::CLOCK_AHEAD`].
        pub(crate) clock_ahead: Duration,
        /// The clock stands still at this moment.
        pub(crate) clock: Option<SystemTime>,
        /// Added to the numbers of the drives on the Mac, as if they had been connected
        /// again.
        pub(crate) drives: Arc<AtomicU64>,
    }

    thread_local! {
        static HOOKS: RefCell<Hooks> = RefCell::default();
    }

    impl Hooks {
        pub(crate) fn install(self) {
            faults::CLOCK_AHEAD.set(self.clock_ahead);
            faults::CLOCK.set(self.clock);
            HOOKS.set(self);
        }
    }

    pub(crate) fn step(name: &'static str) {
        let on_step = HOOKS.with_borrow(|hooks| hooks.on_step.clone());
        if let Some(on_step) = on_step {
            on_step(name);
        }
    }

    /// The number that a drive has now.
    pub(crate) fn drive(number: u64) -> u64 {
        number + HOOKS.with_borrow(|hooks| hooks.drives.load(Ordering::Acquire))
    }

    pub(crate) fn queue_disk() -> Result<(), Errno> {
        let is_full = HOOKS.with_borrow(|hooks| hooks.is_full.load(Ordering::Acquire));
        if is_full { Err(Errno::NOSPC) } else { Ok(()) }
    }
}
