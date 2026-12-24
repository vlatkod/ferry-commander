// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::VecDeque;
use std::time::Duration;

/// The speed is the average of this time. Phones pause every two seconds or so.
const WINDOW: Duration = Duration::from_secs(10);

/// Nothing is said before this much time has passed.
const PATIENCE: Duration = Duration::from_secs(2);

/// How long it takes until a new speed shows completely in the time that remains.
const CALM: f64 = 8.0;

/// Works out how fast a transfer is and how long it will take.
#[derive(Default)]
pub(super) struct Pace {
    /// The bytes that had been transferred at each moment.
    samples: VecDeque<(Duration, u64)>,
    /// When the remaining time was last worked out, and what it was in seconds.
    left: Option<(Duration, f64)>,
}

impl Pace {
    /// Takes the number of bytes that have been transferred by `now`, and returns the
    /// bytes per second and the time that `missing` bytes will take.
    pub(super) fn update(
        &mut self,
        now: Duration,
        transferred: u64,
        missing: u64,
    ) -> Option<(u64, Duration)> {
        self.samples.push_back((now, transferred));
        // One sample from before the window stays, so that it is covered completely.
        while self
            .samples
            .get(1)
            .is_some_and(|(at, _)| now.saturating_sub(*at) >= WINDOW)
        {
            self.samples.pop_front();
        }
        let (start, first) = *self.samples.front()?;
        let time = now.saturating_sub(start);
        let bytes = transferred.saturating_sub(first);
        if time < PATIENCE || bytes == 0 {
            self.left = None;
            return None;
        }
        let speed = to_float(bytes) / time.as_secs_f64();
        let direct = to_float(missing) / speed;
        let left = match self.left {
            Some((at, left)) => {
                let passed = now.saturating_sub(at).as_secs_f64();
                let expected = (left - passed).max(0.0);
                expected + (direct - expected) * (passed / CALM).min(1.0)
            }
            None => direct,
        };
        self.left = Some((now, left));
        // A hundred years are enough for anyone.
        let left = Duration::try_from_secs_f64(left.min(3e9)).ok()?;
        let time = u64::try_from(time.as_millis()).ok()?.max(1);
        Some((bytes.saturating_mul(1000) / time, left))
    }
}

#[expect(clippy::cast_precision_loss, reason = "an estimate")]
fn to_float(bytes: u64) -> f64 {
    bytes as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    #[test]
    fn a_steady_copy_counts_down() {
        let mut pace = Pace::default();
        for tenths in 0..200_u32 {
            let done = u64::from(tenths) * MB;
            let now = Duration::from_millis(100) * tenths;
            let update = pace.update(now, done, 1000 * MB - done);
            if now < PATIENCE {
                assert_eq!(update, None);
                continue;
            }
            let (speed, left) = update.unwrap();
            assert_eq!(speed, 10 * MB);
            let expected = 100.0 - now.as_secs_f64();
            assert!((left.as_secs_f64() - expected).abs() < 0.1);
        }
    }

    #[test]
    fn pauses_and_bursts_do_not_make_the_time_jump() {
        let mut pace = Pace::default();
        let mut done = 0;
        let mut last: Option<f64> = None;
        for step in 0..500_u32 {
            // Two seconds at full speed, then one at a tenth of it.
            done += if step % 15 < 10 { 4 * MB } else { MB / 5 };
            let now = Duration::from_millis(200) * step;
            let Some((_, left)) = pace.update(now, done, 10_000 * MB - done) else {
                continue;
            };
            let left = left.as_secs_f64();
            if let Some(last) = last {
                assert!((left - last).abs() < 0.05 * last + 1.0, "{last} {left}");
            }
            last = Some(left);
        }
        // About 13.7 MB a second.
        assert!((last.unwrap() - 630.0).abs() < 60.0, "{last:?}");
    }

    #[test]
    fn a_copy_that_stands_still_has_no_end() {
        let mut pace = Pace::default();
        pace.update(Duration::ZERO, 0, 100);
        assert!(pace.update(Duration::from_secs(3), 50, 50).is_some());
        assert_eq!(pace.update(Duration::from_secs(20), 50, 50), None);
        // The time before the first byte isn't an end either.
        assert_eq!(Pace::default().update(Duration::ZERO, 0, 1), None);
    }
}
