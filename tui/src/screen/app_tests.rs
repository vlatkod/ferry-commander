// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ferry_core::{EntryKind, OperationId, TransferId};

use super::*;

pub fn storage(number: u64, name: &str, removable: bool) -> Storage {
    serde_json::from_value(serde_json::json!({
        "id": number, "name": name, "removable": removable,
        "capacity": 128_000_000_000_u64, "free": 143_000_000_u64,
    }))
    .unwrap()
}

pub fn phone(key: &str, status: Status) -> Phone {
    Phone {
        id: DeviceId::stand_in(key),
        name: format!("Pixel {key}"),
        model: Some(format!("Pixel {key}")),
        status,
        connections: 1,
        location: Some(7),
        is_wifi: false,
    }
}

pub fn ready() -> Status {
    Status::Ready(vec![
        storage(1, "Internal", false),
        storage(2, "Card", true),
    ])
}

pub fn file(name: &str) -> Item {
    Item {
        name: name.into(),
        kind: EntryKind::File { size: 2_500 },
        modified: None,
        is_link: false,
    }
}

pub fn folder(name: &str) -> Item {
    Item {
        kind: EntryKind::Folder,
        ..file(name)
    }
}

pub fn phones(app: &mut App, phones: Vec<Phone>) {
    app.handle(Event::Phones {
        phones,
        has_problem: false,
    });
}

/// Answers the last question of a pane.
pub fn answer(app: &mut App, side: usize, items: Vec<Item>) {
    let request = app.panes[side].request;
    let end = Listed::End {
        unreadable: 0,
        free: None,
    };
    for listed in [Listed::Some(items), end] {
        app.handle(Event::Listed {
            side,
            request,
            listed,
        });
    }
}

pub fn press(app: &mut App, code: KeyCode) {
    app.handle(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

pub fn control(app: &mut App, c: char) {
    let key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    app.handle(Event::Key(key));
}

pub fn job(number: u64, state: TransferState) -> Job {
    Job {
        id: TransferId::stand_in(number),
        operation: OperationId::stand_in(1),
        device: DeviceId::stand_in("a"),
        storage: storage(1, "Internal", false),
        name: format!("clip {number}.mp4"),
        route: Route::ToDevice {
            original: format!("/home/clip {number}.mp4").into(),
            into: top(),
        },
        moves: false,
        state,
        is_stopping: false,
        bytes: 500,
        total_bytes: 1_000,
        speed: None,
        question: None,
        outcome: Arc::default(),
        error: None,
    }
}

pub fn outcome(change: impl FnOnce(&mut TransferOutcome)) -> Arc<TransferOutcome> {
    let mut outcome = TransferOutcome::default();
    change(&mut outcome);
    Arc::new(outcome)
}

pub fn jobs(app: &mut App, jobs: Vec<Job>) {
    app.handle(Event::Jobs {
        jobs,
        is_unsaved: false,
    });
}

/// The Mac on the left, a phone on the right, both with files, and no effects left.
pub fn app() -> App {
    let mut app = App::new("/home/here".into(), "/home".into(), None);
    jobs(&mut app, vec![]);
    answer(
        &mut app,
        0,
        vec![folder("sub"), file("a.txt"), file("b.txt")],
    );
    phones(&mut app, vec![phone("a", ready())]);
    answer(&mut app, 1, vec![folder("DCIM"), file("on phone.jpg")]);
    app.effects();
    app
}

/// The folders that are to be read.
pub fn reads(app: &mut App) -> Vec<(usize, String)> {
    let effects = app.effects();
    let reads = effects.into_iter().filter_map(|effect| match effect {
        Effect::Read { side, place, .. } => Some((side, app.place_name(&place))),
        _ => None,
    });
    reads.collect()
}

#[test]
fn every_f_key_also_has_a_letter() {
    // TUI-2: not every terminal passes the F-keys on.
    for (number, letter) in [
        (1, '?'),
        (2, 'r'),
        (3, 'v'),
        (5, 'c'),
        (6, 'm'),
        (7, 'n'),
        (8, 'D'),
        (10, 'q'),
    ] {
        let [with_f, with_letter] = [KeyCode::F(number), KeyCode::Char(letter)].map(|code| {
            let mut app = app();
            press(&mut app, KeyCode::Down);
            press(&mut app, code);
            let effects = format!("{:?}", app.effects());
            (app.overlay, effects, app.message.text)
        });
        assert_eq!(with_f, with_letter, "F{number}");
        let has_done_something = with_f.0.is_some() || with_f.1 != "[]";
        assert!(has_done_something, "F{number}");
    }
}

#[test]
fn opening_a_folder_and_going_back_returns_to_it() {
    let mut app = app();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(reads(&mut app), [(0, "~/here/sub".into())]);
    answer(&mut app, 0, vec![]);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(reads(&mut app), [(0, "~/here".into())]);
    answer(&mut app, 0, vec![file("0"), folder("a"), folder("sub")]);
    assert_eq!(app.pane().current().unwrap().name, "sub");
}

#[test]
fn an_answer_to_an_older_question_is_ignored() {
    let mut app = app();
    let old = app.panes[0].request;
    control(&mut app, 'l');
    app.handle(Event::Listed {
        side: 0,
        request: old,
        listed: Listed::Failed("old".into()),
    });
    assert_eq!(app.panes[0].count(), 3);
}

#[test]
fn a_pane_returns_to_the_same_folder_when_its_phone_is_back() {
    let mut app = app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Enter);
    answer(&mut app, 1, vec![]);
    app.effects();
    assert_eq!(app.place_name(&app.pane().place), "Pixel a:/DCIM");

    phones(&mut app, vec![]);
    assert!(!app.is_usable(1) && app.is_usable(0));
    phones(&mut app, vec![phone("a", Status::Locked)]);
    assert!(!app.is_usable(1));
    assert_eq!(reads(&mut app), []);
    // Its storages have other numbers now.
    let mut back = phone("a", Status::Ready(vec![storage(8, "Internal", false)]));
    back.connections = 2;
    phones(&mut app, vec![back.clone()]);
    assert_eq!(reads(&mut app), [(1, "Pixel a:/DCIM".into())]);
    let place = &app.pane().place;
    assert!(
        matches!(place, Place::Phone { storage: Some(s), .. } if *s == storage(8, "Internal", false))
    );

    // Nothing is read again for another amount of free space, but it is after a new connection.
    phones(&mut app, vec![back.clone()]);
    assert_eq!(reads(&mut app), []);
    back.connections = 3;
    phones(&mut app, vec![back]);
    assert_eq!(reads(&mut app).len(), 1);
}

#[test]
fn a_storage_that_was_taken_out_is_not_replaced_by_another() {
    let mut app = app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('d'));
    // The Mac twice, then the storages of the phone.
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(reads(&mut app), [(1, "Pixel a/Card:/".into())]);
    let internal = storage(1, "Internal", false);
    phones(&mut app, vec![phone("a", Status::Ready(vec![internal]))]);
    assert_eq!(
        app.pane().reading,
        Reading::Failed(words::STORAGE_GONE.into())
    );
    assert_eq!(reads(&mut app), []);
}

#[test]
fn only_marked_items_that_are_shown_are_copied() {
    let mut app = app();
    press(&mut app, KeyCode::Char('*'));
    press(&mut app, KeyCode::Char('/'));
    for c in "b.t".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('c'));
    let effects = app.effects();
    let [Effect::Add(operation)] = &effects[..] else {
        panic!("{effects:?}");
    };
    let expected = Route::ToDevice {
        original: "/home/here/b.txt".into(),
        into: top(),
    };
    assert_eq!(operation.items, [expected]);
    // Nothing is ever replaced without a question.
    assert_eq!(operation.on_conflict, None);
    assert!(!operation.moves);
}

#[test]
fn copying_says_why_it_is_not_possible() {
    let expect = |app: &mut App, reason: &str| {
        press(app, KeyCode::Char('c'));
        assert_eq!(app.message.text, reason);
        assert_eq!(app.message.tone, Tone::Bad);
        assert!(app.effects().is_empty());
    };
    // On the row that leads up.
    expect(&mut app(), words::NOTHING_CHOSEN);

    let mut links = app();
    let link = Item {
        is_link: true,
        ..file("link")
    };
    answer_again(&mut links, vec![link]);
    press(&mut links, KeyCode::Down);
    expect(&mut links, words::NO_LINKS);

    let mut locked = app();
    press(&mut locked, KeyCode::Down);
    phones(&mut locked, vec![phone("a", Status::Locked)]);
    locked.effects();
    expect(&mut locked, words::OTHER_PANE_UNUSABLE);

    let mut two_macs = app();
    two_macs.panes[1].place = Place::Mac("/".into());
    press(&mut two_macs, KeyCode::Down);
    expect(&mut two_macs, words::ONE_PHONE_ONE_MAC);

    let mut second = app();
    second.no_queue = Some("why".into());
    press(&mut second, KeyCode::Down);
    expect(&mut second, "why");
}

fn answer_again(app: &mut App, items: Vec<Item>) {
    control(app, 'l');
    app.effects();
    answer(app, 0, items);
}

#[test]
fn a_folder_is_read_again_when_a_copy_into_it_is_done() {
    let mut app = app();
    jobs(&mut app, vec![job(1, TransferState::Running)]);
    assert_eq!(reads(&mut app), []);
    let mut done = job(1, TransferState::Done);
    done.outcome = outcome(|outcome| outcome.copied = 1);
    jobs(&mut app, vec![done.clone()]);
    assert_eq!(reads(&mut app), [(1, "Pixel a:/".into())]);
    assert_eq!(app.message.text, "1 item copied.");
    // Only once.
    jobs(&mut app, vec![done]);
    assert_eq!(reads(&mut app), []);
}

#[test]
fn the_end_of_an_operation_tells_what_was_not_copied() {
    let done = |copied, skipped, kept| Job {
        outcome: outcome(|outcome| {
            (outcome.copied, outcome.skipped, outcome.kept) = (copied, skipped, kept);
        }),
        moves: kept > 0,
        ..job(1, TransferState::Done)
    };
    let failed = Job {
        error: Some("the original is gone.".into()),
        ..job(2, TransferState::Failed)
    };
    let cases = [
        (vec![done(3, 0, 0)], Tone::Good, "1 item copied."),
        (
            vec![done(0, 2, 0)],
            Tone::Plain,
            "2 files were skipped, because the name is taken there.",
        ),
        (
            vec![done(1, 0, 1)],
            Tone::Plain,
            "1 item copied. 1 original stayed where it was.",
        ),
        (
            vec![done(1, 0, 0), failed],
            Tone::Bad,
            "“clip 2.mp4” wasn't copied completely: the original is gone. Press t.",
        ),
    ];
    for (jobs, tone, text) in cases {
        let jobs: Vec<_> = jobs.iter().collect();
        assert_eq!(words::over(&jobs), Some((tone, text.into())));
    }
    // Moving a folder with a link in it leaves the folder and the link where they were.
    for moves in [false, true] {
        let partly = Job {
            outcome: outcome(|outcome| (outcome.copied, outcome.left_out) = (1, 1)),
            moves,
            ..done(1, 0, 0)
        };
        let text = "1 item copied. 1 link or special file was left out.";
        assert_eq!(words::over(&[&partly]), Some((Tone::Plain, text.into())));
    }
    let moved = Job {
        moves: true,
        ..done(1, 0, 0)
    };
    let text = "1 item moved.";
    assert_eq!(words::over(&[&moved]), Some((Tone::Good, text.into())));
    let canceled = job(1, TransferState::Canceled);
    assert_eq!(words::over(&[&canceled]), None);
}

#[test]
fn unfinished_transfers_are_offered_at_the_start() {
    let mut app = App::new("/home".into(), "/home".into(), None);
    app.effects();
    jobs(
        &mut app,
        vec![job(1, TransferState::Paused), job(2, TransferState::Paused)],
    );
    assert!(app.message.text.starts_with("2 transfers from last time"));
    press(&mut app, KeyCode::Char('p'));
    let effects = app.effects();
    assert!(
        matches!(&effects[..], [Effect::Resume(ids)] if ids.len() == 2),
        "{effects:?}"
    );
}

#[test]
fn quitting_asks_only_while_something_is_copied() {
    let mut idle = app();
    press(&mut idle, KeyCode::Char('q'));
    assert!(matches!(idle.effects()[..], [Effect::Quit]));

    let mut paused = app();
    jobs(&mut paused, vec![job(1, TransferState::Paused)]);
    press(&mut paused, KeyCode::Char('q'));
    assert!(matches!(paused.effects()[..], [Effect::Quit]));

    let mut busy = app();
    jobs(&mut busy, vec![job(1, TransferState::Running)]);
    press(&mut busy, KeyCode::Char('q'));
    assert_eq!(busy.overlay, Some(Overlay::Quit(1)));
    // Only a clear answer counts.
    press(&mut busy, KeyCode::Enter);
    assert!(busy.effects().is_empty());
    press(&mut busy, KeyCode::Char('n'));
    assert_eq!((busy.ending, busy.overlay.clone()), (Ending::No, None));

    // What waits for its phone or an answer goes on by itself later, so it is asked about too.
    for state in [TransferState::Interrupted, TransferState::Asking] {
        let mut waiting = app();
        jobs(&mut waiting, vec![job(1, state)]);
        press(&mut waiting, KeyCode::Char('q'));
        assert_eq!(waiting.overlay, Some(Overlay::Quit(1)));
    }

    // Control-C asks too, then ends gently, then at once.
    control(&mut busy, 'c');
    assert_eq!(busy.overlay, Some(Overlay::Quit(1)));
    control(&mut busy, 'c');
    assert!(matches!(busy.effects()[..], [Effect::Quit]));
    assert_eq!(busy.ending, Ending::Soon);
    control(&mut busy, 'c');
    assert!(matches!(busy.effects()[..], [Effect::Leave]));
}

#[test]
fn nothing_is_read_or_copied_while_ending() {
    let mut app = app();
    app.handle(Event::Signal);
    app.effects();
    phones(&mut app, vec![]);
    phones(&mut app, vec![phone("a", ready())]);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('c'));
    assert!(app.effects().is_empty());
    app.handle(Event::Finished);
    assert_eq!(app.ending, Ending::Now);
}

#[test]
fn keys_do_nothing_that_nobody_can_see() {
    let mut app = app();
    app.is_visible = false;
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('m'));
    assert_eq!((app.pane().cursor, app.effects().len()), (0, 0));
    press(&mut app, KeyCode::Char('q'));
    assert!(matches!(app.effects()[..], [Effect::Quit]));
}

#[test]
fn a_phone_is_only_released_when_macos_has_it() {
    let mut app = app();
    press(&mut app, KeyCode::Tab);
    phones(&mut app, vec![phone("a", Status::InUse)]);
    // Who has it is asked at once, and again and again.
    assert!(matches!(
        app.effects()[..],
        [Effect::Look { location: 7, .. }]
    ));
    app.tick();
    assert!(matches!(app.effects()[..], [Effect::Look { .. }]));

    let device = DeviceId::stand_in("a");
    let look = |app: &mut App, holder, importers| {
        let usage = Use { holder, importers };
        app.handle(Event::Looked {
            device: device.clone(),
            usage,
        });
        press(app, KeyCode::Char('x'));
        app.effects().len()
    };
    let service = Service::stand_in(1);
    assert_eq!(look(&mut app, Holder::App("Photos".into()), vec![]), 0);
    assert_eq!(look(&mut app, Holder::Unknown, vec![]), 0);
    let photos = vec!["Photos".to_owned()];
    assert_eq!(look(&mut app, Holder::Service(service), photos), 0);
    assert_eq!(look(&mut app, Holder::Service(service), vec![]), 1);
    // Once at a time.
    assert_eq!(look(&mut app, Holder::Service(service), vec![]), 0);
    let released = |has_worked| Event::Released {
        device: DeviceId::stand_in("a"),
        has_worked,
    };
    app.handle(released(false));
    assert!(app.message.text.contains("still in use"));
    assert_eq!(look(&mut app, Holder::Service(service), vec![]), 1);
    app.handle(released(true));

    phones(&mut app, vec![phone("a", ready())]);
    assert!(app.uses.is_empty() && app.is_usable(1));
}

#[test]
fn unsafe_characters_cannot_be_pasted_into_the_filter() {
    let mut app = app();
    app.handle(Event::Paste("no filter".into()));
    press(&mut app, KeyCode::Char('/'));
    app.handle(Event::Paste("a\x1b[2J\n.t".into()));
    assert_eq!(app.pane().filter, "a[2J.t");
    press(&mut app, KeyCode::Esc);
    assert_eq!((app.pane().count(), app.is_filtering), (3, false));
}

#[test]
fn typing_a_filter_ends_when_the_phone_is_gone() {
    let mut app = app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('/'));
    phones(&mut app, vec![]);
    press(&mut app, KeyCode::Char('d'));
    assert!(matches!(app.overlay, Some(Overlay::Places { .. })));
}

#[test]
fn the_list_of_places_has_every_storage_and_every_phone() {
    let mut app = app();
    phones(
        &mut app,
        vec![phone("a", ready()), phone("b", Status::Locked)],
    );
    press(&mut app, KeyCode::Char('d'));
    let Some(Overlay::Places { places, selected }) = &app.overlay else {
        panic!();
    };
    let labels: Vec<_> = places.iter().map(|spot| spot.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            words::HOME,
            words::WHOLE_MAC,
            "Pixel a: Internal (143M free)",
            "Pixel a: Card (143M free)",
            "Pixel b (locked)",
        ]
    );
    assert_eq!(*selected, 0);
    // A locked phone can be chosen, and opens once it is unlocked.
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);
    app.effects();
    assert!(!app.is_usable(0));
    phones(&mut app, vec![phone("a", ready()), phone("b", ready())]);
    assert_eq!(reads(&mut app), [(0, "Pixel b:/".into())]);
}

#[test]
fn only_a_second_signal_leaves_at_once() {
    // Closing the window: first nothing can be drawn, then the signal comes.
    let mut app = app();
    app.handle(Event::Broken);
    app.handle(Event::Signal);
    assert!(matches!(app.effects()[..], [Effect::Quit]));
    app.handle(Event::Signal);
    assert!(matches!(app.effects()[..], [Effect::Leave]));
}

#[test]
fn finished_files_do_not_start_a_reading_folder_again() {
    let mut app = app();
    control(&mut app, 'l');
    app.effects();
    let request = app.panes[1].request;
    // Two transfers of one operation, and the first is done.
    let running = job(2, TransferState::Running);
    jobs(
        &mut app,
        vec![job(1, TransferState::Running), running.clone()],
    );
    jobs(&mut app, vec![job(1, TransferState::Done), running]);
    for _ in 0..BUSY_TICKS {
        app.tick();
    }
    assert_eq!(app.panes[1].request, request);
    answer(&mut app, 1, vec![]);

    // While more is copied, only now and then.
    let mut count = 0;
    for _ in 0..BUSY_TICKS {
        app.tick();
        count += reads(&mut app).len();
    }
    assert_eq!(count, 1);
    // At the end at once, or as soon as the last reading is over.
    let done = [1, 2].map(|number| job(number, TransferState::Done));
    jobs(&mut app, done.to_vec());
    assert_eq!(reads(&mut app), []);
    answer(&mut app, 1, vec![]);
    app.tick();
    assert_eq!(reads(&mut app), [(1, "Pixel a:/".into())]);
}

#[test]
fn a_phone_that_is_unlocked_while_the_list_is_open_can_be_chosen() {
    let mut app = app();
    let locked = vec![phone("a", ready()), phone("b", Status::Locked)];
    phones(&mut app, locked);
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Up);
    phones(&mut app, vec![phone("a", ready()), phone("b", ready())]);
    press(&mut app, KeyCode::Enter);
    assert_eq!(reads(&mut app), [(0, "Pixel b:/".into())]);
}

#[test]
fn another_card_with_the_same_number_is_not_shown_as_the_old_one() {
    let mut app = app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('4'));
    app.effects();
    let internal = storage(1, "Internal", false);
    let other = Status::Ready(vec![internal, storage(2, "Other card", true)]);
    phones(&mut app, vec![phone("a", other)]);
    control(&mut app, 'l');
    let gone = Reading::Failed(words::STORAGE_GONE.into());
    assert_eq!(app.pane().reading, gone);
    assert_eq!(reads(&mut app), [(0, "~/here".into())]);
    // The old one is back.
    phones(&mut app, vec![phone("a", ready())]);
    assert_eq!(reads(&mut app), [(1, "Pixel a/Card:/".into())]);
}

#[test]
fn after_a_new_connection_nothing_old_can_be_copied() {
    // Without a serial number, it can be another phone.
    let mut app = app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('*'));
    let mut back = phone("a", ready());
    back.connections = 2;
    phones(&mut app, vec![back]);
    app.effects();
    press(&mut app, KeyCode::Char('m'));
    assert_eq!(app.message.text, words::NOTHING_CHOSEN);
    answer(&mut app, 1, vec![folder("DCIM"), file("on phone.jpg")]);
    assert_eq!(app.pane().marked().len(), 0);
}
