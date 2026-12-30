// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The states of a transfer and every change between them.

/// What a transfer in the [`Queue`](crate::Queue) is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransferState {
    /// Waiting for its turn.
    Queued,
    /// Names at its target are taken. It waits for
    /// [`Queue::decide`](crate::Queue::decide), and so does the rest of its operation if
    /// that hasn't begun.
    Asking,
    /// The user has said "Replace", but a file in the way could be one that this queue has
    /// copied before. The drive or folder with that copy isn't there, so nobody can tell.
    ///
    /// Once it is back, [`Queue::retry`](crate::Queue::retry) continues with the same
    /// answer. [`Queue::decide`](crate::Queue::decide) takes "keep both" and "skip" at
    /// any time, but not "Replace". The rest of its operation waits like for `Asking`.
    EarlierCopyMissing,
    /// Bytes are moving.
    Running,
    /// All bytes are there. The copy is being checked and named, and after a move the
    /// original is deleted.
    Verifying,
    /// Stopped by the user, or offered again after a restart of the terminal app.
    /// Continues with [`Queue::resume`](crate::Queue::resume).
    Paused,
    /// The device isn't there or can't be used. Continues by itself. The
    /// [`DeviceSnapshot`](crate::DeviceSnapshot) says more, for example that another app
    /// has the device.
    Interrupted,
    /// The device is locked. Continues by itself.
    Locked,
    /// The person shares less with the Mac than this needs, for example only photos. Continues by
    /// itself once they share more, or over the cable.
    NotShared,
    /// Something wasn't copied. [`Queue::retry`](crate::Queue::retry) tries only that
    /// again.
    Failed,
    /// Ended by the user. The originals of everything that wasn't moved yet are there.
    Canceled,
    /// Everything was copied or skipped. Look at
    /// [`TransferOutcome`](crate::TransferOutcome) for originals that stayed.
    Done,
}

impl TransferState {
    /// Every state.
    #[cfg(test)]
    pub(super) const ALL: [Self; 12] = [
        Self::Queued,
        Self::Asking,
        Self::EarlierCopyMissing,
        Self::Running,
        Self::Verifying,
        Self::Paused,
        Self::Interrupted,
        Self::Locked,
        Self::NotShared,
        Self::Failed,
        Self::Canceled,
        Self::Done,
    ];

    /// Whether it waits for the user to say what to do about names that are taken.
    #[must_use]
    pub fn wants_answer(self) -> bool {
        matches!(self, Self::Asking | Self::EarlierCopyMissing)
    }

    /// Whether the transfer is using its device now.
    #[must_use]
    pub fn is_running(self) -> bool {
        matches!(self, Self::Running | Self::Verifying)
    }

    /// Whether nothing will happen to it any more, unless a failed one is tried again.
    #[must_use]
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Failed | Self::Canceled | Self::Done)
    }
}

/// Something that changes a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Event {
    /// It has its turn.
    Start,
    /// All bytes are there.
    Arrive,
    Finish,
    Fail,
    /// A name is taken, and nobody has decided about it.
    Conflict,
    /// An earlier copy can't be looked up.
    Miss,
    Decide,
    Pause,
    Resume,
    Cancel,
    Retry,
    /// The device can't be used.
    Unplug,
    Lock,
    /// The person shares too little.
    Withhold,
    /// The device can be used again.
    Return,
    /// The app is quitting.
    Quit,
}

/// Every change that is allowed. Anything else is ignored.
pub(super) const CHANGES: &[(TransferState, Event, TransferState)] = {
    use Event as E;
    use TransferState as S;
    &[
        (S::Queued, E::Start, S::Running),
        (S::Queued, E::Conflict, S::Asking),
        (S::Queued, E::Miss, S::EarlierCopyMissing),
        (S::Queued, E::Fail, S::Failed),
        (S::Queued, E::Pause, S::Paused),
        (S::Queued, E::Cancel, S::Canceled),
        (S::Queued, E::Unplug, S::Interrupted),
        (S::Queued, E::Lock, S::Locked),
        (S::Queued, E::Withhold, S::NotShared),
        (S::Asking, E::Decide, S::Queued),
        (S::Asking, E::Cancel, S::Canceled),
        (S::EarlierCopyMissing, E::Decide, S::Queued),
        (S::EarlierCopyMissing, E::Retry, S::Queued),
        (S::EarlierCopyMissing, E::Cancel, S::Canceled),
        (S::Running, E::Arrive, S::Verifying),
        (S::Running, E::Finish, S::Done),
        (S::Running, E::Fail, S::Failed),
        (S::Running, E::Conflict, S::Asking),
        (S::Running, E::Miss, S::EarlierCopyMissing),
        (S::Running, E::Pause, S::Paused),
        (S::Running, E::Cancel, S::Canceled),
        (S::Running, E::Unplug, S::Interrupted),
        (S::Running, E::Lock, S::Locked),
        (S::Running, E::Withhold, S::NotShared),
        (S::Running, E::Quit, S::Queued),
        (S::Verifying, E::Finish, S::Done),
        (S::Verifying, E::Fail, S::Failed),
        (S::Verifying, E::Conflict, S::Asking),
        (S::Verifying, E::Miss, S::EarlierCopyMissing),
        (S::Verifying, E::Pause, S::Paused),
        (S::Verifying, E::Cancel, S::Canceled),
        (S::Verifying, E::Unplug, S::Interrupted),
        (S::Verifying, E::Lock, S::Locked),
        (S::Verifying, E::Withhold, S::NotShared),
        (S::Verifying, E::Quit, S::Queued),
        (S::Paused, E::Resume, S::Queued),
        (S::Paused, E::Cancel, S::Canceled),
        (S::Interrupted, E::Return, S::Queued),
        (S::Interrupted, E::Pause, S::Paused),
        (S::Interrupted, E::Cancel, S::Canceled),
        (S::Interrupted, E::Lock, S::Locked),
        (S::Interrupted, E::Withhold, S::NotShared),
        (S::Locked, E::Return, S::Queued),
        (S::Locked, E::Pause, S::Paused),
        (S::Locked, E::Cancel, S::Canceled),
        (S::Locked, E::Unplug, S::Interrupted),
        (S::Locked, E::Withhold, S::NotShared),
        (S::NotShared, E::Return, S::Queued),
        (S::NotShared, E::Pause, S::Paused),
        (S::NotShared, E::Cancel, S::Canceled),
        (S::NotShared, E::Unplug, S::Interrupted),
        (S::Failed, E::Retry, S::Queued),
        (S::Failed, E::Cancel, S::Canceled),
    ]
};

/// The state after an event, or `None` if it changes nothing.
pub(super) fn after(state: TransferState, event: Event) -> Option<TransferState> {
    let change = CHANGES
        .iter()
        .find(|(from, on, _)| (*from, *on) == (state, event));
    change.map(|(_, _, to)| *to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_change_has_one_result() {
        for (index, (from, event, _)) in CHANGES.iter().enumerate() {
            let others = &CHANGES[index + 1..];
            assert!(!others.iter().any(|(f, e, _)| (f, e) == (from, event)));
        }
    }

    #[test]
    fn nothing_leaves_the_final_states_and_everything_else_can_be_canceled() {
        for state in TransferState::ALL {
            let is_final = matches!(state, TransferState::Done | TransferState::Canceled);
            assert_eq!(CHANGES.iter().any(|(from, ..)| *from == state), !is_final);
            let canceled = after(state, Event::Cancel);
            assert_eq!(canceled.is_some(), !is_final, "{state:?}");
        }
    }

    #[test]
    fn a_paused_transfer_only_continues_when_the_user_says_so() {
        let events: Vec<_> = CHANGES
            .iter()
            .filter(|(from, ..)| *from == TransferState::Paused)
            .map(|(_, event, _)| *event)
            .collect();
        assert_eq!(events, [Event::Resume, Event::Cancel]);
        assert_eq!(after(TransferState::Failed, Event::Return), None);
    }

    /// The table in the documentation is this one.
    #[test]
    fn the_documentation_shows_every_change() {
        let document = include_str!("../../../docs/architecture.md");
        for state in TransferState::ALL {
            let changes = CHANGES.iter().filter(|(from, ..)| *from == state);
            let changes: Vec<_> = changes
                .map(|(_, event, to)| format!("{event:?}: {to:?}"))
                .collect();
            let changes = if changes.is_empty() {
                "None".into()
            } else {
                changes.join(", ")
            };
            let row = format!("| {state:?} | {changes} |");
            assert!(document.contains(&row), "missing: {row}");
        }
    }
}
