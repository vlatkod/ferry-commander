// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A clock that also goes on while the computer sleeps.

use std::time::Duration;

/// Only differences mean something.
#[must_use]
pub fn now() -> Duration {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    let clock = rustix::time::ClockId::Boottime;
    // On a Mac, this one goes on during sleep. `Instant` doesn't.
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    let clock = rustix::time::ClockId::Monotonic;
    let time = rustix::time::clock_gettime(clock);
    Duration::new(
        time.tv_sec.try_into().unwrap_or(0),
        time.tv_nsec.try_into().unwrap_or(0),
    )
}
