// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Safe, aligned text for the terminal.

use tether_core::DateTime;
use unicode_width::UnicodeWidthStr;

/// Makes control characters and invisible ones visible.
///
/// Names come from the phone. Printed as they are, they could move the cursor,
/// run terminal commands or reverse the text around them.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\0'..='\x1f' => char::from_u32(0x2400 + u32::from(c)).unwrap_or('\u{fffd}'),
            '\x7f' => '\u{2421}',
            _ if is_unsafe(c) => '\u{fffd}',
            _ => c,
        })
        .collect()
}

/// The same for text that has several lines on purpose.
pub fn printable_lines(text: &str) -> String {
    let lines: Vec<_> = text.split('\n').map(printable).collect();
    lines.join("\n")
}

/// Whether a terminal could act on the character instead of showing it, or nobody would
/// see that it is there. The joiners U+200C and U+200D are safe: Persian and some emoji
/// are written with them.
pub fn is_unsafe(c: char) -> bool {
    matches!(
        c,
        '\0'..='\x1f'
            | '\x7f'..='\u{9f}'
            | '\u{61c}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// Formats a size the way the terminal app shows it, such as `143G` or `2.4G`.
///
/// Rounds down, so free space is never overstated.
pub fn size(bytes: u64) -> String {
    const UNITS: [(u64, char); 4] = [
        (1_000_000_000_000, 'T'),
        (1_000_000_000, 'G'),
        (1_000_000, 'M'),
        (1_000, 'K'),
    ];
    for (unit, letter) in UNITS {
        if bytes >= unit {
            let whole = bytes / unit;
            return if whole < 10 {
                format!("{whole}.{}{letter}", bytes % unit / (unit / 10))
            } else {
                format!("{whole}{letter}")
            };
        }
    }
    format!("{bytes}B")
}

/// Formats a date in 12 columns, such as `Dec 19 08:20`. Another year than the
/// current one takes the place of the time.
pub fn date(date: &DateTime, current_year: u16) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS
        .get(usize::from(date.month).wrapping_sub(1))
        .unwrap_or(&"???");
    if date.year == current_year {
        format!(
            "{month} {:02} {:02}:{:02}",
            date.day, date.hour, date.minute
        )
    } else {
        format!("{month} {:02}  {:04}", date.day, date.year)
    }
}

/// Lines up columns by the width they take on screen, not by character count.
pub fn table<const N: usize>(rows: &[[String; N]]) -> String {
    let widths: [usize; N] =
        std::array::from_fn(|i| rows.iter().map(|row| row[i].width()).max().unwrap_or(0));
    let mut out = String::new();
    for row in rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(widths) {
            line.push_str(cell);
            line.push_str(&" ".repeat(width - cell.width() + 2));
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_commands_in_names_become_visible() {
        assert_eq!(printable("a\x1b[2Jb\n\x7f"), "a␛[2Jb␊␡");
        assert_eq!(printable("\u{9b}2J \u{202e}gpj"), "\u{fffd}2J \u{fffd}gpj");
    }

    #[test]
    fn invisible_characters_in_names_become_visible() {
        for c in [
            '\u{200b}', '\u{200e}', '\u{200f}', '\u{61c}', '\u{feff}', '\u{2060}',
        ] {
            assert_eq!(printable(&format!("a{c}b.txt")), "a\u{fffd}b.txt");
        }
    }

    #[test]
    fn ordinary_names_are_unchanged() {
        for name in ["Vienna–Munich.pdf", "写真", "صور", "👨‍👩‍👧", "می\u{200c}خواهم"]
        {
            assert_eq!(printable(name), name);
        }
    }

    #[test]
    fn sizes_use_decimal_units_and_round_down() {
        let cases = [
            (0, "0B"),
            (999, "999B"),
            (1_000, "1.0K"),
            (156_900, "156K"),
            (2_499_999_999, "2.4G"),
            (9_999_999_999, "9.9G"),
            (143_000_000_000, "143G"),
        ];
        for (bytes, expected) in cases {
            assert_eq!(size(bytes), expected);
        }
    }

    #[test]
    fn wide_characters_keep_columns_aligned() {
        let rows = [["写真", "x"], ["abc", "y"]].map(|row| row.map(String::from));
        assert_eq!(table(&rows), "写真  x\nabc   y\n");
    }
}
