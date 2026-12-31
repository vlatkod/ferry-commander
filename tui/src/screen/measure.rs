// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The thread that finds out what fills a phone. The core reads the phone on a thread of its own,
//! and this one tells the screen about it now and then.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use ferry_core::{
    DeviceId, DevicePath, Error, StorageId, StorageUsage, UsageFilter, UsageSnapshot, UsageState,
};
use futures_executor::block_on;

use super::app::{Event, MOST};
use super::{Reading, Shared};

/// How often to look while something is read, so that the page doesn't change all the time.
const LOOK: Duration = Duration::from_millis(300);

pub enum Ask {
    Read,
    Pause,
    List {
        search: u64,
        filter: UsageFilter,
    },
    /// These were deleted.
    Forget(Vec<DevicePath>),
}

/// Runs until nobody can ask any more. Then the reading ends too.
pub fn run(
    shared: &Arc<Shared>,
    request: u64,
    device: &DeviceId,
    storage: StorageId,
    asked: &Receiver<Ask>,
) {
    // The phones are closed only after the last request.
    let _reading = Reading::new(shared);
    let usage = StorageUsage::new(storage);
    let (mut search, mut filter) = (0, UsageFilter::default());
    let mut told = 0;
    loop {
        let found = usage.snapshot();
        let is_running = matches!(found.state, UsageState::Reading | UsageState::GivesWay);
        // Nothing changes by itself while nothing is read.
        let ask = if is_running {
            asked.recv_timeout(LOOK)
        } else {
            asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let mut is_new = false;
        let mut has_no_session = false;
        match ask {
            Err(RecvTimeoutError::Disconnected) => {
                usage.pause();
                while !usage.is_idle() {
                    thread::sleep(Duration::from_millis(20));
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Ask::Read) => match block_on(shared.manager.open_session(device)) {
                Some(session) => usage.read(&session),
                None => has_no_session = true,
            },
            Ok(Ask::Pause) => usage.pause(),
            Ok(Ask::Forget(paths)) => usage.forget(&paths),
            Ok(Ask::List {
                search: number,
                filter: wanted,
            }) => {
                (search, filter) = (number, wanted);
                is_new = true;
            }
        }
        let found = usage.snapshot();
        if !is_new && !has_no_session && found.revision == told {
            continue;
        }
        told = found.revision;
        let found = if has_no_session {
            UsageSnapshot {
                state: UsageState::Failed(Error::Disconnected),
                ..found
            }
        } else {
            found
        };
        shared.send(Event::Measured {
            request,
            search,
            found,
            files: usage.files(&filter, MOST),
        });
    }
}
