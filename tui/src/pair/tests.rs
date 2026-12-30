// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::*;

#[test]
fn the_drawing_is_the_code_with_its_border() {
    // Something without symmetry, of the smallest size that a code can have.
    let squares: Vec<Vec<bool>> = (0..21)
        .map(|row| {
            (0..21)
                .map(|column| (row * 7 + column * 3) % 5 < 2)
                .collect()
        })
        .collect();
    let lines = draw(&squares);
    assert_eq!(lines.len(), 15);
    let mut read = Vec::new();
    for line in &lines {
        assert_eq!(line.chars().count(), 29);
        read.push(
            line.chars()
                .map(|c| matches!(c, '█' | '▀'))
                .collect::<Vec<_>>(),
        );
        read.push(
            line.chars()
                .map(|c| matches!(c, '█' | '▄'))
                .collect::<Vec<_>>(),
        );
    }
    for (row, line) in read.iter().enumerate() {
        for (column, square) in line.iter().enumerate() {
            let inside = (4..25).contains(&row) && (4..25).contains(&column);
            assert_eq!(
                *square,
                inside && squares[row - 4][column - 4],
                "{row} {column}"
            );
        }
    }
}

#[test]
fn a_code_needs_a_window_that_shows_all_of_it() {
    let code = vec!["x".repeat(41); 21];
    assert!(fits(&code, Some((80, 24))));
    assert!(!fits(&code, Some((80, 23))));
    assert!(!fits(&code, Some((40, 60))));
    assert!(!fits(&code, None));
}
