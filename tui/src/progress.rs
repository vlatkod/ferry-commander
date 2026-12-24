// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How far a copy is, in one line that is written again and again.

use std::io::Write;
use std::time::Instant;

use tether_core::Progress;

use crate::text;

/// Goes to the start of the line and clears it.
const CLEAR: &str = "\r\x1b[K";

/// The progress of all copies of one command.
pub struct Meter {
    /// Nobody would see it, or it would end up in a file.
    is_hidden: bool,
    is_shown: bool,
    start: Instant,
    /// What all copies together have to do, if there are several.
    total: Option<Amount>,
    /// What the finished copies had to do.
    before: Amount,
    transferred: u64,
    last: Option<Progress>,
}

/// Some files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Amount {
    pub files: usize,
    pub bytes: u64,
}

impl Meter {
    pub fn new(is_hidden: bool, total: Option<Amount>) -> Self {
        Self {
            is_hidden,
            is_shown: false,
            start: Instant::now(),
            total,
            before: Amount::default(),
            transferred: 0,
            last: None,
        }
    }

    pub fn show(&mut self, progress: Progress, err: &mut dyn Write) {
        self.last = Some(progress);
        if self.is_hidden {
            return;
        }
        self.is_shown = true;
        let speed = speed(
            self.transferred + progress.transferred,
            self.start.elapsed().as_secs_f64(),
        );
        let total = self.total.unwrap_or(Amount {
            files: progress.total_files,
            bytes: progress.total_bytes,
        });
        let done = Amount {
            files: self.before.files + progress.files,
            bytes: self.before.bytes + progress.bytes,
        };
        // There is nowhere left to report a failure.
        let _ = write!(err, "{CLEAR}{}", line(done, total, speed));
        let _ = err.flush();
    }

    /// Removes the line, so that something else can be written.
    pub fn clear(&mut self, err: &mut dyn Write) {
        if std::mem::take(&mut self.is_shown) {
            let _ = write!(err, "{CLEAR}");
            let _ = err.flush();
        }
    }

    /// The next copy follows.
    pub fn finish_copy(&mut self) {
        if let Some(last) = self.last.take() {
            self.before.files += last.total_files;
            self.before.bytes += last.total_bytes;
            self.transferred += last.transferred;
        }
    }
}

fn line(done: Amount, total: Amount, speed: Option<u64>) -> String {
    let share = done.bytes.min(total.bytes).saturating_mul(100);
    let percent = share.checked_div(total.bytes).unwrap_or(100);
    let speed = speed.map_or_else(String::new, |speed| format!("  {}/s", text::size(speed)));
    format!(
        "{percent:>3}%  {} of {}  {} of {} files{speed}",
        text::size(done.bytes),
        text::size(total.bytes),
        done.files,
        total.files,
    )
}

/// Bytes per second. In the first moment it would be a guess.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "nobody needs it exactly"
)]
fn speed(bytes: u64, seconds: f64) -> Option<u64> {
    (seconds >= 1.0).then(|| (bytes as f64 / seconds) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_short_and_never_exceeds_100_percent() {
        let amount = |files, bytes| Amount { files, bytes };
        assert_eq!(
            line(
                amount(2, 1_500_000),
                amount(10, 6_000_000),
                Some(38_000_000)
            ),
            " 25%  1.5M of 6.0M  2 of 10 files  38M/s"
        );
        assert_eq!(
            line(amount(0, 0), amount(1, 0), None),
            "100%  0B of 0B  0 of 1 files"
        );
        assert!(line(amount(1, 9), amount(1, 3), None).starts_with("100%"));
    }

    #[test]
    fn a_speed_is_only_given_once_it_is_known() {
        assert_eq!(speed(1_000, 0.5), None);
        assert_eq!(speed(1_000, 2.0), Some(500));
    }
}
