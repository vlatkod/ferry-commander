// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::time::Duration;

use ferry_core::{PairingFailure, PhoneRecord, Shares, StorageId};
use ferry_link::Fingerprint;

use super::*;
use crate::screen::app::tests::{
    answer, app, file, job, jobs, phone, phones, press, ready, storage,
};
use crate::screen::app::{Event, Found, TransferState};

pub fn paired(number: u8, device: &str) -> Paired {
    Paired {
        number: [number; 16],
        id: DeviceId::stand_in(&format!("wifi {number}")),
        device: DeviceId::stand_in(device),
        name: format!("Pixel {number}"),
        model: Some(format!("Pixel {number}")),
    }
}

pub fn wireless(app: &mut App, phones: Vec<Paired>) {
    let problem = None;
    app.handle(Event::Wireless(Wireless { phones, problem }));
}

pub fn offer(attempt: u64, with_code: bool) -> Offer {
    Offer {
        attempt,
        code: with_code.then(|| vec!["█".repeat(41); 21]),
        address: "192.168.1.23:52011".into(),
        until: Instant::now() + Duration::from_secs(120),
        mac: "Test Mac (Terminal)".into(),
    }
}

pub fn known(key: &str) -> KnownPhone {
    KnownPhone::stand_in(DeviceId::stand_in(key), "Pixel 9", 1204)
}

fn quick() -> App {
    let mut app = app();
    app.reading_time = Duration::ZERO;
    app
}

fn pairing(app: &App) -> &Pairing {
    match &app.overlay {
        Some(Overlay::Pairing(pairing)) => pairing,
        other => panic!("{other:?}"),
    }
}

fn said(app: &mut App, paired: &str, result: Result<DeviceId, String>) {
    let paired = DeviceId::stand_in(paired);
    app.handle(Event::SaidSame { paired, result });
}

fn news(app: &mut App, attempt: u64, news: PairingNews) {
    app.handle(Event::Pairing { attempt, news });
}

fn asked(attempt: u64, since: Instant) -> Overlay {
    let digits = "042517".into();
    Overlay::Pairing(Pairing::Asked {
        attempt,
        digits,
        since,
    })
}

#[test]
fn without_a_phone_the_code_comes_at_once_and_otherwise_the_list() {
    let mut app = quick();
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(pairing(&app), &Pairing::Starting { with_code: true });
    assert!(matches!(
        app.effects()[..],
        [Effect::Pair { with_code: true }]
    ));
    app.handle(Event::Offered(Ok(offer(1, true))));
    for (key, with_code) in [('c', false), ('n', false), ('b', true), ('n', true)] {
        press(&mut app, KeyCode::Char(key));
        assert!(
            matches!(app.effects()[..], [Effect::Pair { with_code: code }] if code == with_code),
            "{key}"
        );
        app.handle(Event::Offered(Ok(offer(1, with_code))));
    }
    press(&mut app, KeyCode::Esc);
    assert!(matches!(app.effects()[..], [Effect::EndPairing]));
    assert_eq!(app.overlay, None);
    // An answer that comes too late opens nothing.
    app.handle(Event::Offered(Ok(offer(2, true))));
    assert_eq!(app.overlay, None);

    wireless(&mut app, vec![paired(1, "a"), paired(2, "b")]);
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(app.overlay, Some(Overlay::Wifi(Some([1; 16]))));
    assert!(app.effects().is_empty());
}

#[test]
fn a_phone_is_only_let_in_by_a_clear_yes_that_could_be_read() {
    let mut app = quick();
    app.reading_time = Duration::from_secs(60);
    app.overlay = Some(asked(7, Instant::now()));
    press(&mut app, KeyCode::Char('y'));
    assert!(app.effects().is_empty(), "nobody has read it yet");
    app.reading_time = Duration::ZERO;
    for code in [KeyCode::Enter, KeyCode::Char(' '), KeyCode::Tab] {
        press(&mut app, code);
        assert!(app.effects().is_empty(), "{code:?}");
    }
    press(&mut app, KeyCode::Char('y'));
    assert!(matches!(
        app.effects()[..],
        [Effect::AnswerPairing(7, true)]
    ));
    assert_eq!(pairing(&app), &Pairing::Saving { attempt: 7 });

    for code in [KeyCode::Char('n'), KeyCode::Esc] {
        app.overlay = Some(asked(8, Instant::now()));
        press(&mut app, code);
        let effects = app.effects();
        assert!(matches!(
            effects[..],
            [Effect::AnswerPairing(8, false), Effect::EndPairing]
        ));
        assert_eq!(app.overlay, None);
    }
}

#[test]
fn news_about_an_older_try_changes_nothing() {
    let mut app = quick();
    app.handle(Event::Named("Test Mac (Terminal)".into()));
    app.overlay = Some(Overlay::Pairing(Pairing::Offered(offer(3, true))));
    news(&mut app, 2, PairingNews::Failed(PairingFailure::Lost));
    assert!(matches!(pairing(&app), Pairing::Offered(_)));
    news(&mut app, 3, PairingNews::Moved);
    assert!(matches!(
        app.effects()[..],
        [Effect::Pair { with_code: true }]
    ));

    app.overlay = Some(Overlay::Pairing(Pairing::Saving { attempt: 4 }));
    let record = PhoneRecord {
        number: [1; 16],
        fingerprint: Fingerprint::new([2; 32]),
        name: Some("Pixel \u{1b}[2J9".into()),
    };
    news(&mut app, 4, PairingNews::Added(record));
    let Pairing::Added { name, mac } = pairing(&app) else {
        panic!("{:?}", app.overlay);
    };
    assert!(!name.contains('\u{1b}'));
    assert_eq!(mac, "Test Mac (Terminal)");
    // The phone goes away now, and that doesn't make it a failure.
    news(&mut app, 4, PairingNews::Failed(PairingFailure::Lost));
    assert!(matches!(pairing(&app), Pairing::Added { .. }));
}

#[test]
fn an_old_code_does_not_stay_on_the_screen() {
    let mut app = quick();
    let mut old = offer(3, true);
    old.until = Instant::now();
    app.overlay = Some(Overlay::Pairing(Pairing::Offered(old)));
    app.tick();
    assert!(matches!(pairing(&app), Pairing::Failed(_)));
    assert!(matches!(app.effects()[..], [Effect::EndPairing]));
}

#[test]
fn removing_a_phone_asks_and_ends_only_what_waits_for_it() {
    let mut app = quick();
    // The first one is known by its cable, so its transfers can go on.
    wireless(&mut app, vec![paired(1, "a"), paired(2, "wifi 2")]);
    let mut waits = job(2, TransferState::Interrupted);
    waits.device = DeviceId::stand_in("wifi 2");
    let mut done = job(3, TransferState::Done);
    done.device = waits.device.clone();
    let list = vec![job(1, TransferState::Paused), waits, done];
    jobs(&mut app, list);
    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.overlay, Some(Overlay::Wifi(Some([1; 16]))));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty());
    press(&mut app, KeyCode::Char('y'));
    assert!(matches!(&app.effects()[..], [Effect::Unpair(phone)] if phone.number == [1; 16]));
    let gone = |app: &mut App, paired: Paired, is_gone| {
        app.handle(Event::Unpaired { paired, is_gone });
        app.effects()
    };
    assert_eq!(gone(&mut app, paired(1, "a"), true).len(), 0);

    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('y'));
    assert!(matches!(&app.effects()[..], [Effect::Unpair(phone)] if phone.number == [2; 16]));
    // As long as the phone is there, they can still go on.
    assert_eq!(gone(&mut app, paired(2, "wifi 2"), false).len(), 0);
    assert_eq!(app.message.tone, Tone::Bad);
    let effects = gone(&mut app, paired(2, "wifi 2"), true);
    let [Effect::Cancel(canceled)] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(canceled, &[TransferId::stand_in(2)]);

    // The next one takes its place in the list, so no key means another one by surprise.
    app.overlay = Some(Overlay::Wifi(Some([2; 16])));
    wireless(&mut app, vec![paired(1, "a")]);
    assert_eq!(app.overlay, Some(Overlay::Wifi(Some([1; 16]))));
    wireless(&mut app, vec![]);
    assert_eq!(app.overlay, Some(Overlay::Wifi(None)));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty());
}

/// It disconnects because of that, which can be seen before or after.
#[test]
fn removing_a_phone_does_not_say_that_it_was_disconnected() {
    for is_gone_first in [true, false] {
        let mut app = quick();
        wireless(&mut app, vec![paired(1, "a")]);
        phones(&mut app, vec![phone("a", ready())]);
        press(&mut app, KeyCode::Char('w'));
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Char('y'));
        let removed = || Event::Unpaired {
            paired: paired(1, "a"),
            is_gone: true,
        };
        if is_gone_first {
            app.handle(removed());
        }
        phones(&mut app, vec![phone("a", Status::Away)]);
        phones(&mut app, vec![]);
        if !is_gone_first {
            app.handle(removed());
        }
        assert_eq!(app.message.text, words::unpaired("Pixel 1", true));
        // Another time, it is news again.
        phones(&mut app, vec![phone("a", ready())]);
        phones(&mut app, vec![]);
        assert_eq!(app.message.text, words::gone("Pixel a"));
    }
}

#[test]
fn enter_shows_the_files_of_a_phone() {
    let mut app = quick();
    wireless(&mut app, vec![paired(1, "a")]);
    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.overlay, None);
    assert_eq!(app.panes[0].place.device(), Some(&DeviceId::stand_in("a")));
    assert!(matches!(app.effects()[..], [Effect::Read { side: 0, .. }]));
}

fn import(app: &mut App) -> u64 {
    press(app, KeyCode::Char('i'));
    request(app)
}

fn request(app: &mut App) -> u64 {
    match &app.effects()[..] {
        [Effect::Search { request, .. }] => *request,
        other => panic!("{other:?}"),
    }
}

fn found(app: &mut App, request: u64, could_be: Vec<KnownPhone>) {
    let found = Found {
        items: 5,
        photos: 5,
        could_be,
        ..Found::default()
    };
    app.handle(Event::Found {
        request,
        result: Ok(found),
    });
}

#[test]
fn an_import_asks_first_and_searches_again_under_the_id_of_the_cable() {
    let mut app = quick();
    let first = import(&mut app);
    found(&mut app, first, vec![known("cable")]);
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty(), "Enter isn't an answer");
    press(&mut app, KeyCode::Char('y'));
    let effects = app.effects();
    let [Effect::SaySame { paired, answer }] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(*paired, DeviceId::stand_in("a"));
    assert!(
        matches!(answer, SamePhone::Yes { cable, .. } if *cable == DeviceId::stand_in("cable"))
    );
    // Until the answer is saved, nothing can be imported with the old list.
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty());

    said(&mut app, "a", Ok(DeviceId::stand_in("cable")));
    assert!(app.effects().is_empty(), "the phone has its old ID still");
    phones(&mut app, vec![phone("cable", ready())]);
    let again: Vec<_> = (app.effects().into_iter())
        .filter_map(|effect| match effect {
            Effect::Search {
                request, device, ..
            } => Some((request, device)),
            _ => None,
        })
        .collect();
    let [(again, device)] = &again[..] else {
        panic!("{again:?}");
    };
    assert_eq!(*device, DeviceId::stand_in("cable"));
    found(&mut app, *again, vec![]);
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.effects()[..], [Effect::Import(_)]));
}

#[test]
fn an_answer_that_is_not_saved_imports_nothing() {
    let mut app = quick();
    let first = import(&mut app);
    found(&mut app, first, vec![known("cable")]);
    press(&mut app, KeyCode::Char('n'));
    let effects = app.effects();
    assert!(matches!(
        &effects[..],
        [Effect::SaySame {
            answer: SamePhone::No,
            ..
        }]
    ));
    said(&mut app, "a", Err("The disk is full.".into()));
    press(&mut app, KeyCode::Enter);
    assert!(app.effects().is_empty());
    assert!(matches!(
        &app.overlay,
        Some(Overlay::Import(import)) if import.search == Search::Failed("The disk is full.".into())
    ));
}

#[test]
fn not_sure_goes_on_and_says_so_and_nothing_is_saved() {
    let mut app = quick();
    let first = import(&mut app);
    found(&mut app, first, vec![known("cable")]);
    press(&mut app, KeyCode::Esc);
    assert!(app.effects().is_empty());
    assert!(matches!(&app.overlay, Some(Overlay::Import(import)) if import.is_unsure));
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.effects()[..], [Effect::Import(_)]));

    // The next import asks again.
    app.handle(Event::Imported(Ok(vec![])));
    let next = import(&mut app);
    found(&mut app, next, vec![known("cable")]);
    assert!(matches!(app.overlay, Some(Overlay::Same(_))));
}

#[test]
fn of_several_phones_only_a_number_means_one() {
    let mut app = quick();
    let first = import(&mut app);
    found(&mut app, first, vec![known("one"), known("two")]);
    for key in ['y', '3', '0'] {
        press(&mut app, KeyCode::Char(key));
        assert!(app.effects().is_empty(), "{key}");
    }
    press(&mut app, KeyCode::Char('2'));
    let effects = app.effects();
    let [Effect::SaySame { answer, .. }] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert!(matches!(answer, SamePhone::Yes { cable, .. } if *cable == DeviceId::stand_in("two")));
}

#[test]
fn a_connection_that_ends_during_the_question_ends_the_import() {
    let mut app = quick();
    let first = import(&mut app);
    found(&mut app, first, vec![known("cable")]);
    phones(&mut app, vec![]);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Enter);
    let imports = app.effects();
    assert!(!imports.iter().any(|e| matches!(e, Effect::Import(_))));
}

#[test]
fn the_question_can_be_asked_from_the_list() {
    let mut app = quick();
    let one = paired(1, "a");
    wireless(&mut app, vec![one.clone()]);
    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Char('s'));
    assert!(matches!(&app.effects()[..], [Effect::AskSame(phone)] if *phone == one));
    app.handle(Event::Known {
        paired: one.clone(),
        result: Ok((vec![], None)),
    });
    assert!(app.message.text.contains("Pixel 1"));
    app.handle(Event::Known {
        paired: one,
        result: Ok((vec![known("a")], Some(SamePhone::No))),
    });
    press(&mut app, KeyCode::Char('y'));
    let effects = app.effects();
    let [Effect::SaySame { paired, .. }] = &effects[..] else {
        panic!("{effects:?}");
    };
    // The ID over Wi-Fi, whatever the phone is called now.
    assert_eq!(*paired, DeviceId::stand_in("wifi 1"));
    said(&mut app, "wifi 1", Ok(DeviceId::stand_in("a")));
    assert_eq!(app.overlay, None);
    assert_eq!(app.message.tone, Tone::Good);
}

#[test]
fn a_phone_that_shares_only_photos_cannot_be_changed_but_copied_from() {
    let mut app = quick();
    let mut internal = storage(1, "Internal", false);
    assert_eq!(internal.id, StorageId::stand_in(1));
    internal.shares = Shares::Photos;
    phones(&mut app, vec![phone("a", Status::Ready(vec![internal]))]);
    answer(&mut app, 1, vec![file("on phone.jpg")]);
    app.effects();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('c'));
    assert!(app.effects().is_empty(), "nothing goes to the phone");
    assert_eq!(app.message.tone, Tone::Bad);

    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Down);
    for key in ['m', 'n', 'r', 'D'] {
        app.say(Tone::Plain, "");
        press(&mut app, KeyCode::Char(key));
        assert!(app.effects().is_empty(), "{key}");
        assert_eq!(app.overlay, None, "{key}");
        assert_eq!(app.message.tone, Tone::Bad, "{key}");
    }
    press(&mut app, KeyCode::Char('c'));
    assert!(matches!(app.effects()[..], [Effect::Add(_)]));
}

#[test]
fn a_phone_that_is_away_does_not_take_the_pane() {
    let mut app = App::new("/home/here".into(), "/home".into(), None);
    phones(&mut app, vec![phone("away", Status::Away)]);
    assert_eq!(app.panes[1].place, Place::AnyPhone);
    phones(
        &mut app,
        vec![phone("away", Status::Away), phone("a", Status::Locked)],
    );
    assert_eq!(app.panes[1].place.device(), Some(&DeviceId::stand_in("a")));
}

#[test]
fn a_search_after_the_answer_never_takes_the_keys_of_the_folder() {
    let mut app = quick();
    let first = import(&mut app);
    found(&mut app, first, vec![known("cable")]);
    press(&mut app, KeyCode::Char('y'));
    press(&mut app, KeyCode::Char('o'));
    for c in "/tmp/ex".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    said(&mut app, "a", Ok(DeviceId::stand_in("cable")));
    phones(&mut app, vec![phone("cable", ready())]);
    let effects = app.effects();
    let is_search = |effect: &Effect| matches!(effect, Effect::Search { .. });
    assert!(effects.iter().any(is_search));
    press(&mut app, KeyCode::Char('x'));
    let Some(Overlay::Typing(typing)) = &app.overlay else {
        panic!("{:?}", app.overlay);
    };
    assert!(typing.line.text().ends_with("/tmp/exx"));
    press(&mut app, KeyCode::Esc);
    assert!(matches!(
        &app.overlay,
        Some(Overlay::Import(import)) if !import.deletes && import.device == DeviceId::stand_in("cable")
    ));
}

#[test]
fn nothing_is_deleted_after_an_import_from_a_phone_that_shares_only_photos() {
    let mut app = quick();
    let mut internal = storage(1, "Internal", false);
    internal.shares = Shares::Photos;
    phones(&mut app, vec![phone("a", Status::Ready(vec![internal]))]);
    app.effects();
    let request = import(&mut app);
    found(&mut app, request, vec![]);
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    assert!(matches!(&app.effects()[..], [Effect::Import(import)] if !import.deletes));

    // The same if it shares less while the dialog is open.
    phones(&mut app, vec![phone("a", ready())]);
    app.effects();
    let request = import(&mut app);
    found(&mut app, request, vec![]);
    press(&mut app, KeyCode::Char('x'));
    let mut internal = storage(1, "Internal", false);
    internal.shares = Shares::Photos;
    phones(&mut app, vec![phone("a", Status::Ready(vec![internal]))]);
    press(&mut app, KeyCode::Enter);
    let effects = app.effects();
    let is_import = |effect: &Effect| matches!(effect, Effect::Import(_));
    assert!(!effects.iter().any(is_import));
}

#[test]
fn a_pane_goes_on_with_a_phone_that_has_another_id_now() {
    let mut app = quick();
    let first = import(&mut app);
    found(&mut app, first, vec![known("cable")]);
    press(&mut app, KeyCode::Char('y'));
    // The list can come before the answer is known to be saved.
    phones(&mut app, vec![phone("cable", ready())]);
    said(&mut app, "a", Ok(DeviceId::stand_in("cable")));
    assert!(app.is_usable(1));
    let shown = app.panes[1].place.device();
    assert_eq!(shown, Some(&DeviceId::stand_in("cable")));
    assert!(!app.message.text.contains("disconnected"));

    // The answer is taken back, and both are there.
    let mut one = paired(1, "cable");
    one.id = DeviceId::stand_in("a");
    wireless(&mut app, vec![one.clone()]);
    app.overlay = Some(Overlay::Wifi(Some(one.number)));
    let result = Ok((vec![known("cable")], None));
    app.handle(Event::Known {
        paired: one,
        result,
    });
    press(&mut app, KeyCode::Char('n'));
    said(&mut app, "a", Ok(DeviceId::stand_in("a")));
    let both = vec![phone("cable", ready()), phone("a", ready())];
    phones(&mut app, both);
    // They are two phones now, so the pane must not go from one to the other.
    phones(&mut app, vec![phone("a", ready())]);
    let shown = app.panes[1].place.device();
    assert_eq!(shown, Some(&DeviceId::stand_in("cable")));
}

#[test]
fn an_answer_about_one_phone_is_not_taken_for_another_one() {
    let mut app = quick();
    let one = paired(1, "b");
    wireless(&mut app, vec![one.clone()]);
    app.overlay = Some(Overlay::Wifi(Some(one.number)));
    app.handle(Event::Known {
        paired: one,
        result: Ok((vec![known("other")], None)),
    });
    press(&mut app, KeyCode::Char('n'));
    app.effects();
    let first = import(&mut app);
    found(&mut app, first, vec![known("cable")]);
    press(&mut app, KeyCode::Char('y'));
    assert!(app.effects().is_empty(), "the first answer is being saved");
    assert!(matches!(app.overlay, Some(Overlay::Same(_))));
    said(&mut app, "wifi 1", Ok(DeviceId::stand_in("wifi 1")));
    assert!(matches!(app.overlay, Some(Overlay::Same(_))));
    press(&mut app, KeyCode::Char('y'));
    assert!(matches!(app.effects()[..], [Effect::SaySame { .. }]));
}

#[test]
fn pairing_can_be_canceled_until_the_end_and_sleep_ends_it() {
    let mut app = quick();
    app.overlay = Some(Overlay::Pairing(Pairing::Saving { attempt: 1 }));
    press(&mut app, KeyCode::Esc);
    assert!(matches!(app.effects()[..], [Effect::EndPairing]));
    app.overlay = Some(asked(1, Instant::now()));
    news(&mut app, 1, PairingNews::Failed(PairingFailure::Lost));
    assert!(matches!(app.effects()[..], [Effect::EndPairing]));
    app.overlay = Some(asked(1, Instant::now()));
    app.handle(Event::Slept);
    assert!(matches!(pairing(&app), Pairing::Failed(_)));
}
