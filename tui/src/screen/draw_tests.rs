// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crossterm::event::KeyCode;
use ferry_core::{DateTime, Shares, TransferId, UsageState};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

use super::*;
use crate::screen::app::tests::{
    answer, app, file, folder, job, jobs, outcome, phone, phones, press,
};
use crate::screen::app::usage::tests::{file as usage_file, page, tell};
use crate::screen::app::wireless::tests::{known, offer, paired, wireless};
use crate::screen::app::{Event, Listed, Pairing, Same};
use crate::screen::release::{Holder, Service, Use};

const LOOK: Look = Look {
    has_colors: true,
    year: 2026,
};

fn buffer(app: &mut App, width: u16, height: u16, look: Look) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, app, look)).unwrap();
    terminal.backend().buffer().clone()
}

/// The rows as text, without the spaces at their ends.
fn rows(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let buffer = buffer(app, width, height, LOOK);
    let rows = buffer.content().chunks(width.max(1).into()).map(|row| {
        // The cell after a wide character is a filler.
        let mut skip = 0;
        let mut text = String::new();
        for cell in row {
            if skip == 0 {
                text.push_str(cell.symbol());
                skip = cell.symbol().width().saturating_sub(1);
            } else {
                skip -= 1;
            }
        }
        text.trim_end().to_owned()
    });
    rows.collect()
}

fn busy() -> App {
    let mut app = app();
    let mut photo = file("Urlaub 写真 with a very long name that has to be shortened.jpg");
    photo.modified = Some(DateTime::new((2026, 12, 19), (8, 20, 0), None));
    let mut old = file("old\x1b[2J.txt");
    old.modified = Some(DateTime::new((2019, 1, 2), (8, 20, 0), None));
    app.panes[0].refresh();
    answer(&mut app, 0, vec![folder("sub"), photo, old, file("👨‍👩‍👧.png")]);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(' '));
    let mut running = job(1, TransferState::Running);
    running.speed = Some(34_000_000);
    let more = (2..=6).map(|number| job(number, TransferState::Queued));
    jobs(&mut app, more.chain([running]).collect());
    app
}

#[test]
fn a_window_of_80_by_24_has_everything_but_dates() {
    let rows = rows(&mut busy(), 80, 24);
    let left = concat!("freight ", env!("CARGO_PKG_VERSION"), "   ● Pixel a ready");
    assert_eq!(rows[0], format!("{left:<74}? Help"));
    let expected = "\
┏ ~/here ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓┌ Pixel a:/ ───────────────────────────┐
┃  Name                            Size┃│  Name                            Size│
┃  ..                                UP┃│  DCIM/                            DIR│
┃  sub/                             DIR┃│  on phone.jpg                    2.5K│
┃* old␛[2J.txt                     2.5K┃│                                      │
┃  Urlaub 写真 with a …rtened.jpg  2.5K┃│                                      │
┃  👨‍👩‍👧.png                          2.5K┃│                                      │";
    assert_eq!(rows[1..8].join("\n"), expected);
    let expected = "\
┗ 4 items · 1 marked (2.5K) ━━━━━━━━━━━┛└ 2 items ─────────────────────────────┘
Transfers: 6 active
› clip 1.mp4                            50% of  1.0K  34M/s           and 5 more
✓ Pixel a is ready.
? Help  Tab Pane  Space Mark  c Copy  m Move  d Places  t Transfers  q Quit";
    assert_eq!(rows[19..].join("\n"), expected);
}

#[test]
fn a_large_window_has_dates_bars_and_more_transfers() {
    let rows = rows(&mut busy(), 160, 50);
    let has = |text: &str| assert!(rows.iter().any(|row| row.contains(text)), "{rows:#?}");
    has("Size  Changed");
    has("2.5K  Dec 19 08:20┃");
    has("2.5K  Jan 02  2019┃");
    has("[############------------]  50% of  1.0K  34M/s");
    has("and 3 more");
    has("v Info");
    has("Urlaub 写真 with a very long name tha…o be shortened.jpg");
}

#[test]
fn every_row_is_as_wide_as_the_window_at_every_size() {
    // Also with everything that can be above the panes. Drawing outside would panic.
    let overlays = ['?', 'd', 'v', 'q', '/', 'n', 'r', 'D', 't', 'i'];
    for (width, height) in [(80, 24), (81, 25), (109, 29), (110, 30), (300, 100)] {
        for key in overlays {
            let mut app = busy();
            press(&mut app, KeyCode::Char(key));
            let rows = rows(&mut app, width, height);
            let borders = rows[1..]
                .iter()
                .filter(|row| row.starts_with(['┏', '┃', '┗']));
            assert!(borders.clone().count() > 10);
            for row in borders {
                assert!(row.ends_with(['│', '┐', '┘']), "{row}");
                assert_eq!(row.width(), usize::from(width), "{row}");
            }
            assert_eq!(rows.len(), usize::from(height));
        }
    }
}

#[test]
fn a_window_that_is_too_small_says_so_and_never_panics() {
    let mut app = busy();
    for (width, height) in [(79, 24), (80, 23), (20, 5), (1, 1), (0, 0)] {
        let rows = rows(&mut app, width, height);
        assert!(!app.is_visible);
        if width > 60 {
            assert_eq!(rows[0], "This window is too small.");
            let size = format!("freight needs 80 x 24, and it has {width} x {height}.");
            assert_eq!(rows[1], size);
        }
    }
    rows(&mut app, 80, 24);
    assert!(app.is_visible);
}

/// The rows of the box above the panes, without what is beside it.
fn dialog(app: &mut App, height: u16) -> String {
    let rows = rows(app, 80, height);
    let top = rows[1..].iter().position(|row| row.contains('╔')).unwrap() + 1;
    let inside = rows[top..]
        .iter()
        .take_while(|row| row.contains(['╔', '║', '╚']));
    let inside = inside.map(|row| {
        let is_edge = |c| matches!(c, '╔' | '╗' | '║' | '╚' | '╝');
        let (start, end) = (row.find(is_edge).unwrap(), row.rfind(is_edge).unwrap());
        row[start..end].trim_matches(is_edge).trim().to_owned()
    });
    inside.collect::<Vec<_>>().join("\n")
}

#[test]
fn every_dialog_fits_into_the_smallest_window() {
    use crate::screen::app::Found;

    let mut app = app();
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('/'));
    press(&mut app, KeyCode::Enter);
    let text = dialog(&mut app, 24);
    assert!(text.contains("New folder/"), "{text}");
    assert!(text.contains("! The name can't contain “/”."), "{text}");
    press(&mut app, KeyCode::Esc);

    // A phone has no Trash (TUI-12).
    for (side, title, warning) in [
        (0, "Move to the Trash?", "put it back from the Trash"),
        (
            1,
            "Delete from the phone?",
            "! Files deleted from a phone can't be recovered.",
        ),
    ] {
        app.active = side;
        press(&mut app, KeyCode::Char('*'));
        press(&mut app, KeyCode::Char('D'));
        let text = dialog(&mut app, 24);
        for part in [title, warning, "[y] delete   [n] cancel"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        press(&mut app, KeyCode::Esc);
    }

    press(&mut app, KeyCode::Char('i'));
    press(&mut app, KeyCode::Char('x'));
    app.handle(Event::Found {
        request: 1,
        result: Ok(Found {
            items: 1204,
            photos: 1200,
            videos: 3,
            bytes: 5_400_000_000,
            imported: 7,
            waiting: 2,
            other_files: 4,
            unreadable: 1,
            is_history_damaged: true,
            could_be: vec![],
        }),
    });
    let text = dialog(&mut app, 24);
    for part in [
        "1200 photos, 3 videos, 1 related file (5.4G)",
        "(x) delete",
        "can't be",
        "[Enter] import   [Esc]",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    press(&mut app, KeyCode::Esc);

    let mut asks = job(1, TransferState::EarlierCopyMissing);
    asks.name = "a very long name of a folder ".repeat(50);
    asks.question = Some(ferry_core::QuestionId::stand_in(1));
    asks.outcome = outcome(|outcome| {
        outcome.conflicts = 7;
        outcome.first_conflict = Some("a very long name/".repeat(99));
    });
    let mut other = asks.clone();
    other.id = TransferId::stand_in(2);
    other.question = Some(ferry_core::QuestionId::stand_in(2));
    jobs(&mut app, vec![asks, other]);
    let text = dialog(&mut app, 24);
    for part in [
        "6 other names",
        "[Esc] later",
        "[a] ( ) the same answer for 7 other names",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("[r] replace"), "{text}");
}

#[test]
fn the_list_of_transfers_always_shows_the_selected_one() {
    let mut app = app();
    jobs(&mut app, vec![]);
    press(&mut app, KeyCode::Char('t'));
    assert!(dialog(&mut app, 24).contains(words::NO_TRANSFERS));
    press(&mut app, KeyCode::Esc);
    let mut all: Vec<_> = (1..=40)
        .map(|number| job(number, TransferState::Queued))
        .collect();
    all[39].state = TransferState::Failed;
    all[39].error = Some("the storage is full.".into());
    jobs(&mut app, all);
    press(&mut app, KeyCode::Char('t'));
    let text = dialog(&mut app, 24);
    for part in [
        "39 active · 1 failed · 0 done",
        "clip 40.mp4",
        "! The storage is full.",
        "[r] retry",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    press(&mut app, KeyCode::Home);
    let text = dialog(&mut app, 24);
    assert!(
        text.contains("clip 1.mp4") && !text.contains("clip 40"),
        "{text}"
    );
}

#[test]
fn the_whole_help_fits_into_the_smallest_window() {
    let mut app = busy();
    press(&mut app, KeyCode::Char('?'));
    let text = rows(&mut app, 80, 24).join("\n");
    for line in words::HELP.iter().flat_map(|(keys, text)| [keys, text]) {
        assert!(text.contains(line), "{line}: {text}");
    }
    for line in words::HELP_END {
        assert!(text.contains(line), "{line}: {text}");
    }
}

/// The text inside of the right pane, in one line.
fn right_pane(app: &mut App) -> String {
    let rows = rows(app, 80, 24);
    let inside = rows[2..19].iter().map(|row| {
        let row = row.rsplit('│').nth(1).unwrap_or_default();
        row.trim()
    });
    inside
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn a_pane_says_what_is_wrong_with_its_phone_and_what_to_do() {
    let mut app = busy();
    let check = |app: &mut App, expected: &[&str]| {
        let text = right_pane(app);
        for part in expected.iter().chain(&["[d] choose another place"]) {
            assert!(text.contains(part), "{part}: {text}");
        }
        // The other pane goes on.
        assert!(rows(app, 80, 24)[4].contains("sub/"));
    };
    phones(&mut app, vec![]);
    let steps = [
        "Pixel a is not connected",
        "1. Connect",
        "2. Unlock",
        "3. Choose",
        "by itself",
    ];
    check(&mut app, &steps);
    phones(&mut app, vec![phone("a", Status::Locked)]);
    check(&mut app, &["Unlock Pixel a to continue", "“File transfer”"]);
    phones(&mut app, vec![phone("a", Status::Broken("detail".into()))]);
    check(
        &mut app,
        &["can't be opened", "(detail)", "[Enter] try again"],
    );
    phones(&mut app, vec![phone("a", Status::InUse)]);
    check(&mut app, &["in use by another app", "[Enter] try again"]);

    let holder = |app: &mut App, holder, importers: &[&str], expected: &[&str]| {
        app.handle(Event::Looked {
            device: phone("a", Status::InUse).id,
            usage: Use {
                holder,
                importers: importers.iter().map(|&name| name.into()).collect(),
            },
        });
        check(app, expected);
    };
    let service = Holder::Service(Service::stand_in(1));
    let release = ["macOS is using Pixel a", "ptpcamerad", "[x] release"];
    holder(&mut app, service.clone(), &[], &release);
    holder(
        &mut app,
        service,
        &["Photos"],
        &["Photos is open", "quit it"],
    );
    assert!(!right_pane(&mut app).contains("[x]"));
    let mac = Holder::App("Freight Commander for Mac".into());
    holder(
        &mut app,
        mac,
        &[],
        &["Freight Commander for Mac is using Pixel a"],
    );
    holder(&mut app, Holder::Ferry, &[], &["in another window"]);
    holder(&mut app, Holder::Unknown, &[], &["adb kill-server"]);
}

#[test]
fn an_empty_pane_says_why() {
    let mut app = app();
    let read = |app: &mut App, items| {
        app.panes[1].refresh();
        answer(app, 1, items);
        right_pane(app)
    };
    assert!(read(&mut app, vec![]).contains(words::EMPTY));
    assert!(read(&mut app, vec![file(".x")]).contains("Only hidden files are here."));
    app.panes[1].set_filter("q".into());
    assert!(read(&mut app, vec![file("a")]).contains("No names contain “q”."));
    let request = app.panes[1].request;
    app.handle(Event::Listed {
        side: 1,
        request,
        listed: Listed::Failed("The reason.".into()),
    });
    assert!(right_pane(&mut app).contains("The reason. [Ctrl-L] try again"));
}

#[test]
fn without_colors_everything_is_still_told_apart() {
    let plain = Look {
        has_colors: false,
        ..LOOK
    };
    let mut app = busy();
    phones(&mut app, vec![phone("a", Status::InUse)]);
    for key in ['?', 'd', 'v', 'q'] {
        press(&mut app, KeyCode::Char(key));
        let buffer = buffer(&mut app, 120, 40, plain);
        let mut cells = buffer.content().iter();
        assert!(cells.all(|cell| (cell.fg, cell.bg) == (Color::Reset, Color::Reset)));
        press(&mut app, KeyCode::Esc);
    }
    // The row that the user is on, a marked item, and the kind of a message.
    let mut app = busy();
    let buffer = buffer(&mut app, 80, 24, plain);
    let reversed = |row: u16| buffer[(3, row)].modifier.contains(Modifier::REVERSED);
    let rows: Vec<_> = (0..24).filter(|row| reversed(*row)).collect();
    assert_eq!(rows, [6]);
    assert_eq!(buffer[(1, 5)].symbol(), "*");
    assert_eq!(buffer[(0, 22)].symbol(), "✓");
}

#[test]
fn only_colors_of_the_terminal_are_used() {
    let mut app = busy();
    let buffer = buffer(&mut app, 120, 40, LOOK);
    let is_own = |color: Color| matches!(color, Color::Rgb(..) | Color::Indexed(_));
    assert!(
        buffer
            .content()
            .iter()
            .all(|cell| !is_own(cell.fg) && !is_own(cell.bg))
    );
}

#[test]
fn text_is_shortened_by_the_width_it_has_on_the_screen() {
    let cases = [
        ("photo.jpg", 9, "photo.jpg"),
        ("a long name.jpg", 10, "a long…jpg"),
        ("写真写真写真.jpg", 10, "写真写…jpg"),
        // An accent and a family stay whole.
        ("e\u{301}e\u{301}e\u{301}e\u{301}", 3, "e\u{301}…e\u{301}"),
        ("👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧.x", 5, "👨‍👩‍👧…x"),
        ("abc", 0, ""),
        ("abc", 1, ""),
    ];
    for (text, width, expected) in cases {
        let fitted = fit(text, width);
        assert_eq!(fitted, expected, "{text}");
        assert!(fitted.width() <= width);
    }
    assert_eq!(end_of("~/a/very/long/path", 10), "…long/path");
    assert_eq!(wrap("one two three", 7), ["one two", "three"]);
    assert_eq!(wrap("写真写真写", 5), ["写真", "写真", "写"]);
}

#[test]
fn long_messages_take_more_lines() {
    let mut app = busy();
    app.not_added(&"word ".repeat(20));
    let rows = rows(&mut app, 80, 24);
    assert!(rows[21].starts_with("! word") && rows[22].starts_with("word"));
    app.not_added(&"word ".repeat(200));
    let rows = self::rows(&mut app, 80, 24);
    assert!(rows[22].ends_with('…') && rows[23].starts_with("? Help"));
}

/// Everything of a dialog is there in the smallest window.
fn whole(app: &mut App, overlay: Overlay, parts: &[&str]) -> String {
    app.overlay = Some(overlay);
    let text = dialog(app, 24);
    for part in parts {
        assert!(text.contains(part), "{part}: {text}");
    }
    text
}

#[test]
fn the_dialogs_for_wi_fi_fit() {
    let mut app = app();
    let long = "A phone with an extremely long name that nobody would choose for it".to_owned();
    let mut other = paired(2, "b");
    other.name.clone_from(&long);
    wireless(&mut app, vec![paired(1, "a"), other.clone()]);
    let list = Overlay::Wifi(Some([1; 16]));
    let parts = [
        "Pixel 1",
        "connected with a cable",
        "not connected",
        "[Esc] close",
    ];
    whole(&mut app, list.clone(), &parts);
    app.wireless.problem = Some("Another freight is using Wi-Fi.".into());
    whole(&mut app, list, &["! Another freight", "[Esc] close"]);

    let many = (1..60).map(|number| paired(number, "x")).collect();
    wireless(&mut app, many);
    app.wireless.problem = Some("The list is damaged. ".repeat(6));
    let text = whole(&mut app, Overlay::Wifi(Some([59; 16])), &["[Esc] close"]);
    assert!(text.contains("Pixel 59"), "{text}");

    whole(&mut app, Overlay::Unpair(other), &["[y] remove   [n] keep"]);
    let mut same = Same {
        device: paired(1, "a").device,
        paired: paired(1, "a").id,
        name: long.clone(),
        known: vec![known("one")],
        answer: None,
        since: std::time::Instant::now(),
        import: None,
    };
    let parts = [
        "Pixel 9",
        "[y] the same   [n] another phone   [Esc] not sure",
    ];
    whole(&mut app, Overlay::Same(same.clone()), &parts);
    same.known = (0..12).map(|number| known(&number.to_string())).collect();
    same.answer = Some(ferry_core::SamePhone::No);
    let text = whole(&mut app, Overlay::Same(same), &["[9]", "[n] another phone"]);
    assert!(!text.contains("[y]"));

    let asked = Pairing::Asked {
        attempt: 1,
        digits: "042517".into(),
        since: std::time::Instant::now(),
    };
    for (pairing, end) in [
        (Pairing::Starting { with_code: true }, "[Esc] close"),
        (Pairing::Offered(offer(1, false)), "[b] show the code"),
        (asked, "[y] yes, the same   [n] no"),
        (Pairing::Saving { attempt: 1 }, "[Esc] cancel"),
        (
            Pairing::Added {
                name: long.clone(),
                mac: long,
            },
            "[Enter] close",
        ),
        (Pairing::Failed("A reason. ".repeat(20)), "[n] try again"),
    ] {
        whole(&mut app, Overlay::Pairing(pairing), &[end]);
    }
}

#[test]
fn the_code_is_whole_and_black_on_white_without_colours_too() {
    let mut app = app();
    app.overlay = Some(Overlay::Pairing(Pairing::Offered(offer(1, true))));
    let look = Look {
        has_colors: false,
        ..LOOK
    };
    let buffer = buffer(&mut app, 80, 24, look);
    let is_ink = |cell: &&ratatui::buffer::Cell| {
        (cell.fg, cell.bg) == (Color::Indexed(16), Color::Indexed(231))
    };
    assert_eq!(buffer.content().iter().filter(is_ink).count(), 41 * 21);
    let shown = rows(&mut app, 80, 24);
    assert!(shown.iter().any(|row| row.contains(words::SCAN)));
    assert!(shown.iter().any(|row| row.contains("[c] can't scan")));

    let mut tall = offer(1, true);
    tall.code = Some(vec!["█".repeat(60); 30]);
    let text = whole(&mut app, Overlay::Pairing(Pairing::Offered(tall)), &["[c]"]);
    assert!(text.contains("too small"));
}

#[test]
fn a_phone_over_wi_fi_says_how_it_can_be_used() {
    for (status, words) in [
        (Status::Away, "Open Freight Commander"),
        (Status::Reconnecting, "was lost"),
        (Status::NotPaired, "Press w"),
        (Status::Blocked, "another network"),
        (Status::NotAllowed, "Allow photos"),
    ] {
        let mut app = app();
        let mut one = phone("a", status);
        one.is_wifi = true;
        phones(&mut app, vec![one]);
        let shown = rows(&mut app, 80, 24);
        let pane: Vec<&str> = (shown[1..].iter())
            .filter_map(|row| row.split('│').nth(1))
            .collect();
        let pane = pane
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(pane.contains(words), "{words}: {pane}");
        assert!(pane.contains("[d] choose another place"), "{pane}");
    }
}

#[test]
fn the_storage_page_fits_and_each_part_has_a_character_of_its_own() {
    let mut app = page();
    let shown = rows(&mut app, 80, 24);
    let text = shown.join("\n");
    println!("{text}");
    for part in [
        "What fills Pixel a: Internal",
        "[1] ██ Photos",
        "[5] ▞▞ Archives and installers",
        "== Apps and system",
        "·· Free",
        "[l] ( ) large",
        "[h] ( ) screenshots",
        "a.mp4",
        "/DCIM",
        "All files: 3 files",
        "Esc Close",
    ] {
        assert!(text.contains(part), "{part}");
    }
    // Everything is there without cutting a line off.
    assert!(shown.iter().all(|row| row.width() <= 80));
    assert_eq!(shown[3].width(), 80);

    press(&mut app, KeyCode::Char('D'));
    let text = dialog(&mut app, 24);
    assert!(text.contains("/DCIM/a.mp4") && text.contains("can't be recovered"));
    press(&mut app, KeyCode::Esc);

    // Long and strange names.
    let name = format!("/{}/{}.mp4", "写真".repeat(40), "\u{1b}[2J long".repeat(10));
    tell(
        &mut app,
        UsageState::Reading,
        vec![usage_file(&name, 5); 30],
    );
    for (width, height) in [(80, 24), (100, 30), (200, 60)] {
        let shown = rows(&mut app, width, height);
        assert!(shown.iter().all(|row| row.width() <= width.into()));
        assert!(shown.iter().any(|row| row.contains("?? Not read yet")));
    }
    app.overlay = Some(Overlay::Sharing(
        "A long name of a phone ".repeat(4),
        Shares::ChosenPhotos,
    ));
    assert!(dialog(&mut app, 24).contains("Press any key"));
}

#[test]
fn a_storage_page_without_its_phone_says_why() {
    let mut app = page();
    phones(&mut app, vec![phone("a", Status::Locked)]);
    let text = rows(&mut app, 80, 24).join("\n");
    assert!(text.contains("Unlock Pixel a"), "{text}");
    assert!(!text.contains("[d] choose"), "{text}");
}

#[test]
fn the_bar_shows_how_much_there_is_of_everything() {
    let mut app = page();
    let usage = app.usage.as_mut().unwrap();
    (usage.storage.capacity, usage.storage.free) = (800, 200);
    app.phones[0].status = Status::Ready(vec![usage.storage.clone()]);
    let found = usage.found.as_mut().unwrap();
    for (row, size) in [100, 50, 0, 0, 0, 1].into_iter().enumerate() {
        found.types[row].1 = ferry_core::Amount { count: 1, size };
    }
    assert_eq!(usage.rest(), 449);
    let shown = rows(&mut app, 80, 24);
    let bar = shown[3].clone();
    let count = |sign: char| bar.chars().filter(|c| *c == sign).count();
    // The smallest part can still be seen, and the largest one pays for it.
    let counts = ['█', '▓', '▒', '▚', '▞', '░', '=', '·'].map(count);
    assert_eq!(counts, [10, 5, 0, 0, 0, 1, 44, 20], "{bar}");
    assert!(shown.join("\n").contains("449B"));
}
