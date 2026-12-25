// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use tether_core::{DevicePath, EntryKind};

use super::super::tests::{
    answer, app, control, file, folder, job, jobs, outcome, phone, phones, press, reads, ready,
};
use super::super::{Event, TransferState};
use super::*;

fn write(app: &mut App, text: &str) {
    text.chars().for_each(|c| press(app, KeyCode::Char(c)));
}

/// Takes the place of the text that is there.
fn retype(app: &mut App, text: &str) {
    control(app, 'u');
    write(app, text);
}

fn problem(app: &App) -> &str {
    match &app.overlay {
        Some(Overlay::Typing(typing)) => typing.problem.as_deref().unwrap_or(""),
        other => panic!("{other:?}"),
    }
}

fn the_change(app: &mut App) -> Change {
    match &app.effects()[..] {
        [Effect::Change(change)] => change.clone(),
        other => panic!("{other:?}"),
    }
}

/// A job with a question that can be answered at once.
fn asking(number: u64, state: TransferState) -> Job {
    Job {
        question: Some(QuestionId::stand_in(number)),
        ..job(number, state)
    }
}

fn quick() -> App {
    let mut app = app();
    app.reading_time = std::time::Duration::ZERO;
    app
}

#[test]
fn a_new_folder_gets_a_free_name_and_is_selected() {
    let mut app = app();
    press(&mut app, KeyCode::Char('n'));
    retype(&mut app, "SUB");
    press(&mut app, KeyCode::Enter);
    assert!(problem(&app).contains("has this name already"));
    retype(&mut app, "  zz ");
    assert_eq!(problem(&app), "");
    press(&mut app, KeyCode::Enter);
    let change = the_change(&mut app);
    assert_eq!(change.what, What::Create("zz".into()));

    // One at a time.
    for key in ['n', 'r', 'D'] {
        press(&mut app, KeyCode::Char(key));
        assert_eq!(
            (&app.overlay, &*app.message.text),
            (&None, words::STILL_CHANGING)
        );
    }
    app.handle(Event::Changed(Changed {
        change,
        done: 1,
        problem: None,
    }));
    assert_eq!(app.message.text, "Created “zz”.");
    assert_eq!(reads(&mut app), [(0, "~/here".into())]);
    answer(&mut app, 0, vec![folder("sub"), folder("zz")]);
    assert_eq!(app.pane().current().unwrap().name, "zz");
}

#[test]
fn names_on_a_phone_follow_stricter_rules() {
    let mut app = app();
    for (side, is_allowed) in [(0, true), (1, false)] {
        app.active = side;
        press(&mut app, KeyCode::Char('n'));
        retype(&mut app, "what?");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.overlay.is_none(), is_allowed);
        app.changing = false;
    }
}

#[test]
fn renaming_starts_before_the_extension_and_does_nothing_without_a_new_name() {
    let mut app = app();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('r'));
    press(&mut app, KeyCode::Enter);
    assert!(app.overlay.is_none() && app.effects().is_empty());
    press(&mut app, KeyCode::Char('r'));
    write(&mut app, "2");
    press(&mut app, KeyCode::Enter);
    let change = the_change(&mut app);
    assert_eq!(change.what, What::Rename(file("a.txt"), "a2.txt".into()));
}

#[test]
fn only_a_clear_answer_deletes_and_only_what_was_shown() {
    let mut app = app();
    press(&mut app, KeyCode::Char('D'));
    assert_eq!(app.message.text, words::NOTHING_CHOSEN);
    press(&mut app, KeyCode::Char('*'));
    for no in [KeyCode::Char('n'), KeyCode::Esc] {
        press(&mut app, KeyCode::Char('D'));
        for other in [KeyCode::Enter, KeyCode::Char('d'), KeyCode::Char(' ')] {
            press(&mut app, other);
            assert!(matches!(app.overlay, Some(Overlay::Delete { .. })));
        }
        press(&mut app, no);
        assert!(app.overlay.is_none() && app.effects().is_empty());
    }

    // Another program has changed a file while the question was open.
    press(&mut app, KeyCode::Char('D'));
    app.panes[0].refresh();
    let mut larger = file("a.txt");
    larger.kind = EntryKind::File { size: 1 };
    answer(
        &mut app,
        0,
        vec![folder("sub"), larger.clone(), file("b.txt")],
    );
    app.effects();
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(app.message.text, words::CHANGED_MEANWHILE);
    assert!(app.effects().is_empty());

    press(&mut app, KeyCode::Char('D'));
    press(&mut app, KeyCode::Char('y'));
    let What::Delete(items) = the_change(&mut app).what else {
        panic!("nothing is deleted");
    };
    assert_eq!(items, [folder("sub"), larger, file("b.txt")]);
}

#[test]
fn nothing_that_is_being_copied_is_renamed_or_deleted() {
    let mut app = app();
    press(&mut app, KeyCode::Down);
    let to_mac = |into: &str, original: &str| Route::ToMac {
        original: DevicePath::new(original).unwrap(),
        kind: EntryKind::File { size: 1 },
        modified: None,
        into: into.into(),
    };
    let mut copy = job(1, TransferState::Paused);
    copy.route = to_mac("/home/here/sub/deeper", "/DCIM/Camera/1.jpg");
    jobs(&mut app, vec![copy.clone()]);
    for (side, name) in [(0, "sub"), (1, "DCIM")] {
        app.active = side;
        for key in ['r', 'D'] {
            press(&mut app, KeyCode::Char(key));
            assert!(app.overlay.is_none());
            assert_eq!(app.message.text, words::in_transfer(name));
        }
    }
    // The start of a name isn't a folder, and a finished transfer doesn't matter.
    let mut other = copy.clone();
    other.route = to_mac("/home/here/subway", "/DCIM2/1.jpg");
    copy.state = TransferState::Done;
    jobs(&mut app, vec![other, copy]);
    for side in 0..2 {
        app.active = side;
        press(&mut app, KeyCode::Char('D'));
        assert!(matches!(app.overlay.take(), Some(Overlay::Delete { .. })));
    }
}

#[test]
fn a_question_comes_by_itself_and_ignores_keys_that_were_meant_for_the_panes() {
    let mut app = app();
    press(&mut app, KeyCode::Char('/'));
    jobs(&mut app, vec![asking(1, TransferState::Asking)]);
    // Not while the user types.
    assert_eq!(app.overlay, None);
    press(&mut app, KeyCode::Esc);
    app.tick();
    assert!(matches!(app.overlay, Some(Overlay::Question(_))));
    press(&mut app, KeyCode::Char('r'));
    assert!(app.effects().is_empty());
    app.reading_time = std::time::Duration::ZERO;
    press(&mut app, KeyCode::Char('r'));
    let expected = vec![(TransferId::stand_in(1), QuestionId::stand_in(1))];
    let effects = app.effects();
    assert!(
        matches!(&effects[..], [Effect::Decide(all, OnConflict::Replace)] if *all == expected),
        "{effects:?}"
    );
    // The answer needs a moment. The same question doesn't come again.
    jobs(&mut app, vec![asking(1, TransferState::Asking)]);
    assert_eq!(app.overlay, None);
}

#[test]
fn an_answer_can_be_for_all_but_never_replaces_what_may_be_an_own_copy() {
    let mut app = quick();
    let all = vec![
        asking(1, TransferState::Asking),
        asking(2, TransferState::EarlierCopyMissing),
        asking(3, TransferState::Asking),
    ];
    jobs(&mut app, all.clone());
    press(&mut app, KeyCode::Char('R'));
    let effects = app.effects();
    let [Effect::Decide(answered, OnConflict::Replace)] = &effects[..] else {
        panic!("{effects:?}");
    };
    let numbers = [1, 3].map(|n| (TransferId::stand_in(n), QuestionId::stand_in(n)));
    assert_eq!(answered[..], numbers);
    // The one that is left asks for itself.
    assert!(matches!(&app.overlay, Some(Overlay::Question(q)) if q.id == QuestionId::stand_in(2)));
    press(&mut app, KeyCode::Char('r'));
    assert!(app.effects().is_empty());
    press(&mut app, KeyCode::Char('k'));
    let effects = app.effects();
    assert!(matches!(&effects[..], [Effect::Decide(all, OnConflict::KeepBoth)] if all.len() == 1));
}

#[test]
fn a_question_can_wait_and_goes_when_it_is_over() {
    let mut app = quick();
    jobs(&mut app, vec![asking(1, TransferState::Asking)]);
    press(&mut app, KeyCode::Esc);
    app.tick();
    assert_eq!(app.overlay, None);
    // The list of transfers leads back to it.
    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.overlay, Some(Overlay::Question(_))));
    jobs(&mut app, vec![job(1, TransferState::Failed)]);
    assert_eq!(app.overlay, None);
}

#[test]
fn single_transfers_are_retried_canceled_and_cleared() {
    let mut app = quick();
    let all = |failed| {
        let states = [
            TransferState::Done,
            failed,
            TransferState::Queued,
            TransferState::Canceled,
        ];
        let numbered = states.into_iter().zip(1..);
        numbered
            .map(|(state, number)| job(number, state))
            .collect::<Vec<_>>()
    };
    jobs(&mut app, all(TransferState::Failed));
    app.effects();
    // The one that needs the user is selected.
    press(&mut app, KeyCode::Char('t'));
    let id = TransferId::stand_in;
    press(&mut app, KeyCode::Char('r'));
    assert!(matches!(&app.effects()[..], [Effect::Retry(ids)] if *ids == [id(2)]));
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(&app.effects()[..], [Effect::Clear(ids)] if *ids == [id(2)]));
    press(&mut app, KeyCode::Char('c'));
    // Failed ones stay until the user has seen to them.
    assert!(matches!(&app.effects()[..], [Effect::Clear(ids)] if *ids == [id(1), id(4)]));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('r'));
    assert!(app.effects().is_empty());
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(&app.effects()[..], [Effect::Cancel(ids)] if *ids == [id(3)]));
    press(&mut app, KeyCode::Char('p'));
    assert!(matches!(&app.effects()[..], [Effect::Pause(ids)] if *ids == [id(3)]));

    // The next one is selected when one has gone, and nothing happens in an empty list.
    let mut fewer = all(TransferState::Failed);
    fewer.remove(2);
    jobs(&mut app, fewer);
    assert_eq!(app.overlay, Some(Overlay::Transfers(Some(id(4)))));
    jobs(&mut app, vec![]);
    for key in [
        KeyCode::Down,
        KeyCode::End,
        KeyCode::Char('x'),
        KeyCode::Char('r'),
    ] {
        press(&mut app, key);
    }
    assert_eq!(app.overlay, Some(Overlay::Transfers(None)));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.overlay, None);
}

fn search(app: &mut App) -> u64 {
    match &app.effects()[..] {
        [Effect::Search { request, .. }] => *request,
        other => panic!("{other:?}"),
    }
}

fn found(app: &mut App, request: u64, items: usize) {
    app.handle(Event::Found {
        request,
        result: Ok(Found {
            items,
            photos: items,
            ..Found::default()
        }),
    });
}

#[test]
fn an_import_begins_only_once_its_size_is_known() {
    let mut app = app();
    press(&mut app, KeyCode::Char('i'));
    let old = search(&mut app);
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty());
    press(&mut app, KeyCode::Char('s'));
    let request = search(&mut app);
    found(&mut app, old, 5);
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty(), "an old answer counts");
    found(&mut app, request, 0);
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty(), "nothing is imported");
    found(&mut app, request, 5);
    press(&mut app, KeyCode::Char('f'));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    let expected = Importing {
        request,
        into: "/home/Pictures/Tether Imports".into(),
        creates_folder: true,
        by_day: true,
        deletes: true,
    };
    assert!(matches!(&app.effects()[..], [Effect::Import(import)] if *import == expected));

    // Deleting is off again (IMP-4).
    press(&mut app, KeyCode::Char('i'));
    assert!(matches!(&app.overlay, Some(Overlay::Import(import)) if !import.deletes));
}

#[test]
fn the_folder_for_photos_must_be_there() {
    let mut app = app();
    press(&mut app, KeyCode::Char('i'));
    let request = search(&mut app);
    press(&mut app, KeyCode::Char('o'));
    for wrong in ["", "relative", "/not/here", "~x"] {
        retype(&mut app, wrong);
        press(&mut app, KeyCode::Enter);
        assert_eq!(problem(&app), words::NO_SUCH_FOLDER, "{wrong}");
    }
    // The answer comes while the user types.
    found(&mut app, request, 1);
    let folder = tempfile::tempdir().unwrap();
    retype(&mut app, folder.path().to_str().unwrap());
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    let effects = app.effects();
    let [Effect::Import(import)] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(
        (&*import.into, import.creates_folder),
        (folder.path(), false)
    );
}

#[test]
fn an_import_ends_with_the_connection_it_was_counted_on() {
    let mut app = app();
    press(&mut app, KeyCode::Char('i'));
    let request = search(&mut app);
    found(&mut app, request, 5);
    // Another connection, so another phone could answer now.
    let mut again = phone("a", ready());
    again.connections = 2;
    phones(&mut app, vec![again]);
    app.effects();
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty());
    phones(&mut app, vec![]);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('i'));
    assert_eq!(
        (&app.overlay, &*app.message.text),
        (&None, words::NO_READY_PHONE)
    );
}

#[test]
fn a_transfer_tells_everything_that_went_wrong() {
    let mut failed = job(1, TransferState::Failed);
    failed.error = Some("the phone was disconnected.".into());
    failed.outcome = outcome(|outcome| {
        outcome.kept = 2;
        outcome.skipped = 1;
        outcome.leftovers = vec![tether_core::QueueLeftover::OnMac {
            path: "/home/left".into(),
        }];
    });
    let text = words::transfer_details(&failed, "Pixel:/").join("\n");
    for part in [
        "To Pixel:/",
        "! The phone was disc",
        "1 file was skipped",
        "2 originals",
        "/home/left",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
}
