// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Turns measured times and speeds into text that shows their spread.

use std::time::Duration;

/// The middle value, or the mean of the two in the middle. `None` without values.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    match sorted.len() {
        0 => None,
        count if count % 2 == 1 => Some(sorted[middle]),
        _ => Some(f64::midpoint(sorted[middle - 1], sorted[middle])),
    }
}

/// The smallest and the largest value.
pub fn range(values: &[f64]) -> Option<(f64, f64)> {
    let min = values.iter().copied().reduce(f64::min)?;
    let max = values.iter().copied().reduce(f64::max)?;
    Some((min, max))
}

/// How far the values are apart, as a part of the median: 0.1 means 10%.
pub fn spread(values: &[f64]) -> Option<f64> {
    let (min, max) = range(values)?;
    let median = median(values).filter(|median| *median > 0.0)?;
    Some((max - min) / median)
}

/// All values if there are few, and otherwise their range.
fn show(values: &[f64], unit: &str, digits: usize) -> String {
    let (Some(median), Some((min, max))) = (median(values), range(values)) else {
        return "no measurement".into();
    };
    if let [only] = values {
        return format!("{only:.digits$} {unit} (measured once)");
    }
    let values = if values.len() <= 6 {
        let each: Vec<_> = values.iter().map(|v| format!("{v:.digits$}")).collect();
        each.join(", ")
    } else {
        format!(
            "{} values from {min:.digits$} to {max:.digits$}",
            values.len()
        )
    };
    format!("{median:.digits$} {unit} in the middle ({values})")
}

/// Seconds, in the order in which they were measured.
pub fn seconds(times: &[Duration]) -> String {
    show(&as_seconds(times), "s", 2)
}

pub fn as_seconds(times: &[Duration]) -> Vec<f64> {
    times.iter().map(Duration::as_secs_f64).collect()
}

/// Megabytes per second, in the order in which they were measured.
pub fn speeds(values: &[f64]) -> String {
    show(values, "MB/s", 1)
}

/// Megabytes per second.
pub fn speed(bytes: u64, time: Duration) -> f64 {
    megabytes(bytes) / time.as_secs_f64().max(1e-9)
}

#[expect(clippy::cast_precision_loss, reason = "rounded to one digit anyway")]
pub fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1e6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_is_not_moved_by_one_extreme_value() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[3.0, 100.0, 1.0]), Some(3.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
    }

    #[test]
    fn the_spread_is_a_part_of_the_middle() {
        assert_eq!(spread(&[9.0, 10.0, 12.0]), Some(0.3));
        assert_eq!(spread(&[0.0, 0.0]), None);
    }

    #[test]
    fn text_shows_every_value_or_the_range() {
        let times = [3, 1, 2].map(Duration::from_secs);
        assert_eq!(seconds(&times), "2.00 s in the middle (3.00, 1.00, 2.00)");
        assert_eq!(seconds(&times[..1]), "3.00 s (measured once)");
        assert_eq!(seconds(&[]), "no measurement");
        assert_eq!(
            speeds(&[1.0; 7]),
            "1.0 MB/s in the middle (7 values from 1.0 to 1.0)"
        );
        assert!((speed(40_000_000, Duration::from_secs(2)) - 20.0).abs() < 1e-9);
    }
}
