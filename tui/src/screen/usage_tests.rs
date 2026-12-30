// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use ferry_core::{Error, TransferState};

use super::*;
use crate::screen::app::tests::{
    answer, app, file as item, job, jobs, phone, phones, press, ready, storage,
};
use crate::screen::app::{Event, Overlay, Problem, TransferOutcome};

pub fn file(path: &str, size: u64) -> UsageFile {
    UsageFile {
        path: DevicePath::new(path).unwrap(),
        size,
        modified: None,
        file_type: FileType::of(path),
    }
}

/// What was found, with `count` photos of 1 GB and nothing else.
pub fn found(state: UsageState, count: u64) -> UsageSnapshot {
    let mut types = FileType::ALL.map(|file_type| (file_type, Amount::default()));
    types[0].1 = Amount {
        count,
        size: count * 1_000_000_000,
    };
    UsageSnapshot {
        revision: 1,
        state,
        types,
        unreadable: 0,
    }
}

pub fn list(files: Vec<UsageFile>) -> UsageFiles {
    let all = Amount {
        count: files.len() as u64,
        size: files.iter().map(|file| file.size).sum(),
    };
    UsageFiles { files, all }
}

/// Answers the last question about files.
pub fn tell(app: &mut App, state: UsageState, files: Vec<UsageFile>) {
    let usage = app.usage.as_ref().unwrap();
    app.handle(Event::Measured {
        request: usage.request,
        search: usage.search,
        found: found(state, files.len() as u64),
        files: list(files),
    });
}

fn three() -> Vec<UsageFile> {
    vec![
        file("/DCIM/a.mp4", 3_000),
        file("/Download/b.zip", 2_000),
        file("/c.jpg", 1_000),
    ]
}

/// The page is open, and everything was read.
pub fn page() -> App {
    let mut app = app();
    press(&mut app, KeyCode::Char('s'));
    let effects = app.effects();
    assert!(
        matches!(effects[..], [Effect::Measure { .. }]),
        "{effects:?}"
    );
    tell(&mut app, UsageState::Complete, three());
    app
}

fn usage(app: &App) -> &Usage {
    app.usage.as_ref().unwrap()
}

fn paths(files: &[UsageFile]) -> Vec<String> {
    files.iter().map(|file| file.path.to_string()).collect()
}

fn doomed(app: &App) -> Vec<String> {
    match &app.overlay {
        Some(Overlay::DeleteFiles(doomed)) => paths(&doomed.files),
        other => panic!("{other:?}: {:?}", app.message),
    }
}

#[test]
fn what_was_found_is_kept_while_the_page_is_closed() {
    let mut app = page();
    press(&mut app, KeyCode::Esc);
    assert!(app.usage_page().is_none());
    assert!(matches!(app.effects()[..], [Effect::StopMeasuring]));
    press(&mut app, KeyCode::Char('s'));
    assert!(app.effects().is_empty(), "everything was read already");
    assert_eq!(usage(&app).files.len(), 3);

    // Unless something was changed on the phone meanwhile.
    press(&mut app, KeyCode::Esc);
    jobs(&mut app, vec![job(1, TransferState::Running)]);
    jobs(&mut app, vec![job(1, TransferState::Done)]);
    app.effects();
    press(&mut app, KeyCode::Char('s'));
    assert!(matches!(app.effects()[..], [Effect::Measure { .. }]));
}

#[test]
fn an_open_page_reads_again_after_the_last_copy() {
    let mut app = page();
    app.effects();
    let mut two = vec![job(1, TransferState::Done), job(2, TransferState::Running)];
    jobs(&mut app, two.clone());
    app.tick();
    let is_measure = |effects: &[Effect]| {
        let mut effects = effects.iter();
        effects.any(|effect| matches!(effect, Effect::Measure { .. }))
    };
    assert!(!is_measure(&app.effects()));
    two[1].state = TransferState::Done;
    jobs(&mut app, two);
    app.tick();
    assert!(is_measure(&app.effects()));
    assert_eq!(usage(&app).files.len(), 3, "the list stays until then");
}

#[test]
fn answers_about_something_else_are_not_shown() {
    let mut app = page();
    let (request, search) = (usage(&app).request, usage(&app).search);
    press(&mut app, KeyCode::Char('l'));
    let effects = app.effects();
    let [Effect::ListFiles { filter, .. }] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(filter.at_least, 100_000_000);
    let old = |request, search| Event::Measured {
        request,
        search,
        found: found(UsageState::Complete, 1),
        files: list(vec![file("/old", 1)]),
    };
    app.handle(old(request, search));
    assert_eq!(usage(&app).files.len(), 3);
    app.handle(old(request + 1, search + 1));
    assert_eq!(usage(&app).files.len(), 3);
    app.handle(old(request, search + 1));
    assert_eq!(usage(&app).files.len(), 1);
}

#[test]
fn nothing_happens_to_the_files_of_the_last_filter() {
    let mut app = page();
    press(&mut app, KeyCode::Char('3'));
    app.effects();
    for key in [KeyCode::Char('*'), KeyCode::Char('c'), KeyCode::Char('D')] {
        press(&mut app, key);
    }
    assert_eq!(app.overlay, None);
    assert!(app.effects().is_empty());
    tell(&mut app, UsageState::Complete, vec![file("/a.mp3", 5)]);
    press(&mut app, KeyCode::Char('D'));
    assert_eq!(doomed(&app), ["/a.mp3"]);
}

#[test]
fn the_filters_can_be_combined_and_turned_off() {
    let mut app = page();
    let mut filter = |code| {
        press(&mut app, code);
        match app.effects().pop() {
            Some(Effect::ListFiles { filter, .. }) => filter,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(filter(KeyCode::Char('2')).file_type, Some(FileType::Video));
    let both = filter(KeyCode::Char('l'));
    assert_eq!(
        (both.file_type, both.at_least),
        (Some(FileType::Video), 100_000_000)
    );
    assert_eq!(filter(KeyCode::Char('z')).at_least, 500_000_000);
    assert_eq!(filter(KeyCode::Char('z')).at_least, 1_000_000_000);
    let old = filter(KeyCode::Char('o'));
    assert_eq!(old.at_least, 0);
    assert!(old.unchanged_since.is_some());
    let place = |filter: UsageFilter| filter.place;
    assert_eq!(
        place(filter(KeyCode::Char('w'))),
        Some(UsagePlace::Downloads)
    );
    assert_eq!(
        place(filter(KeyCode::Char('h'))),
        Some(UsagePlace::Screenshots)
    );
    assert_eq!(filter(KeyCode::Char('h')).place, None);
    assert_eq!(filter(KeyCode::Char('2')), UsageFilter::default());
}

#[test]
fn only_what_is_in_the_list_can_be_deleted_and_only_after_a_clear_yes() {
    let mut app = page();
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char(' '));
    // The first one doesn't fit any more, and the second one is another file now.
    let changed = vec![file("/Download/b.zip", 2_001), file("/c.jpg", 1_000)];
    tell(&mut app, UsageState::Complete, changed);
    assert_eq!(usage(&app).marked().count(), 0);

    press(&mut app, KeyCode::Char('*'));
    app.effects();
    press(&mut app, KeyCode::Char('D'));
    assert_eq!(doomed(&app), ["/Download/b.zip", "/c.jpg"]);
    for code in [KeyCode::Enter, KeyCode::Char('D'), KeyCode::Char(' ')] {
        press(&mut app, code);
        assert_eq!(doomed(&app).len(), 2);
    }
    press(&mut app, KeyCode::Char('y'));
    let effects = app.effects();
    let [Effect::DeleteFiles(deletion)] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(paths(&deletion.files), ["/Download/b.zip", "/c.jpg"]);

    // Nothing else is changed meanwhile.
    press(&mut app, KeyCode::Char('D'));
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.overlay, None);
    assert!(app.effects().is_empty());

    let done = vec![deletion.files[0].path.clone()];
    app.handle(Event::FilesDeleted {
        deletion: deletion.clone(),
        done,
        problem: Some(Problem {
            name: "c.jpg".into(),
            reason: "it was changed.".into(),
            is_uncertain: false,
        }),
    });
    assert_eq!(paths(&usage(&app).files), ["/c.jpg"]);
    assert_eq!(app.message.tone, Tone::Bad);
    let effects = app.effects();
    assert!(matches!(&effects[0], Effect::Forget(gone) if gone.len() == 1));
    // The pane that shows the phone is read again.
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Read { side: 1, .. }))
    );
}

#[test]
fn a_question_about_another_phone_or_card_deletes_nothing() {
    for change in ["connection", "card", "sharing", "gone"] {
        let mut app = page();
        press(&mut app, KeyCode::Char('D'));
        assert_eq!(doomed(&app).len(), 1);
        let mut other = phone("a", ready());
        match change {
            "connection" => other.connections = 2,
            "card" => {
                let mut card = storage(1, "Internal", false);
                card.capacity += 1;
                other.status = Status::Ready(vec![card]);
            }
            "sharing" => {
                let mut photos = storage(1, "Internal", false);
                photos.shares = Shares::Photos;
                other.status = Status::Ready(vec![photos]);
            }
            _ => other.status = Status::Locked,
        }
        phones(&mut app, vec![other]);
        press(&mut app, KeyCode::Char('y'));
        let effects = app.effects();
        let is_delete = |effect: &Effect| matches!(effect, Effect::DeleteFiles(_));
        assert!(!effects.iter().any(is_delete), "{change}");
        assert_eq!(app.message.tone, Tone::Bad, "{change}");
    }
}

#[test]
fn a_file_that_is_being_copied_is_not_deleted() {
    let mut app = page();
    let mut copy = job(1, TransferState::Paused);
    copy.route = Route::ToMac {
        original: DevicePath::new("/DCIM").unwrap(),
        kind: EntryKind::Folder,
        modified: None,
        into: "/home".into(),
    };
    jobs(&mut app, vec![copy]);
    app.effects();
    press(&mut app, KeyCode::Char('D'));
    assert_eq!(app.overlay, None);
    assert!(app.message.text.contains("a.mp4"), "{:?}", app.message);
}

#[test]
fn files_of_different_folders_are_copied_to_the_folder_on_the_mac() {
    let mut app = page();
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('c'));
    let effects = app.effects();
    let [Effect::Add(operation)] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert!(!operation.moves);
    assert_eq!(operation.on_conflict, None);
    let copies: Vec<_> = (operation.items.iter())
        .map(|route| match route {
            Route::ToMac { original, into, .. } => (original.to_string(), into.clone()),
            Route::ToDevice { .. } => panic!("{route:?}"),
        })
        .collect();
    let here = std::path::PathBuf::from("/home/here");
    assert_eq!(
        copies,
        [
            ("/DCIM/a.mp4".into(), here.clone()),
            ("/Download/b.zip".into(), here)
        ]
    );
}

#[test]
fn enter_goes_to_the_file_in_its_folder() {
    let mut app = page();
    press(&mut app, KeyCode::Enter);
    assert!(app.usage_page().is_none());
    assert_eq!(app.active, 1);
    let folder = vec![item("0.mp4"), item("a.mp4")];
    answer(&mut app, 1, folder);
    assert_eq!(app.pane().current().unwrap().name, "a.mp4");
    let Place::Phone { path, .. } = &app.pane().place else {
        panic!("{:?}", app.pane().place);
    };
    assert_eq!(path.to_string(), "/DCIM");
}

#[test]
fn a_lost_connection_goes_on_but_not_forever() {
    let mut app = app();
    press(&mut app, KeyCode::Char('s'));
    app.effects();
    for connection in 2..10 {
        tell(&mut app, UsageState::Failed(Error::Disconnected), three());
        phones(&mut app, vec![]);
        app.effects();
        let mut back = phone("a", ready());
        back.connections = connection;
        phones(&mut app, vec![back]);
        let goes_on = app
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::GoOnMeasuring));
        // The first time, there was something new.
        assert_eq!(goes_on, connection <= 4, "{connection}");
    }
    assert_eq!(usage(&app).progress(), Progress::Stopped);
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(app.effects()[..], [Effect::GoOnMeasuring]));
}

#[test]
fn x_stops_goes_on_and_reads_again() {
    let mut app = app();
    press(&mut app, KeyCode::Char('s'));
    app.effects();
    tell(&mut app, UsageState::Reading, three());
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(app.effects()[..], [Effect::StopMeasuring]));
    tell(&mut app, UsageState::Paused, three());
    assert_eq!(usage(&app).progress(), Progress::Stopped);
    // A stop by the user is still one after the page was closed.
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('s'));
    let effects = app.effects();
    assert!(!effects.iter().any(|e| matches!(e, Effect::GoOnMeasuring)));
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(app.effects()[..], [Effect::GoOnMeasuring]));
    tell(&mut app, UsageState::Complete, three());
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(app.effects()[..], [Effect::Measure { .. }]));
}

#[test]
fn a_phone_with_only_photos_explains_how_to_share_more() {
    let mut app = app();
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.overlay, None);
    let mut internal = storage(1, "Internal", false);
    internal.shares = Shares::Photos;
    phones(&mut app, vec![phone("a", Status::Ready(vec![internal]))]);
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.overlay, Some(Overlay::Sharing("Pixel a".into())));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('s'));
    tell(&mut app, UsageState::Complete, three());
    app.effects();
    press(&mut app, KeyCode::Char('3'));
    press(&mut app, KeyCode::Char('D'));
    assert!(app.effects().is_empty(), "the others aren't known");
    assert_eq!(app.overlay, None);
    press(&mut app, KeyCode::Char('a'));
    assert!(matches!(app.overlay, Some(Overlay::Sharing(_))));
}

#[test]
fn d_goes_through_all_storages() {
    let mut app = page();
    press(&mut app, KeyCode::Char('d'));
    let effects = app.effects();
    assert!(
        matches!(&effects[..], [Effect::Measure { storage, .. }] if *storage == StorageId::stand_in(2))
    );
    assert_eq!(usage(&app).files.len(), 0);
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(usage(&app).storage.name, "Internal");
}

#[test]
fn a_question_about_a_name_comes_over_the_page() {
    let mut app = page();
    let mut asks = job(1, TransferState::Asking);
    asks.question = Some(ferry_core::QuestionId::stand_in(1));
    asks.outcome = std::sync::Arc::new(TransferOutcome::default());
    jobs(&mut app, vec![asks]);
    assert!(matches!(app.overlay, Some(Overlay::Question(_))));
}

#[test]
fn the_page_goes_on_with_a_phone_that_has_another_id_now() {
    let mut app = page();
    app.effects();
    app.usage
        .as_mut()
        .unwrap()
        .now_is(DeviceId::stand_in("cable"));
    phones(&mut app, vec![phone("cable", ready())]);
    assert!(app.usage_problem(usage(&app)).is_none());
    let effects = app.effects();
    let cable = DeviceId::stand_in("cable");
    let reads =
        |effect: &Effect| matches!(effect, Effect::Measure { device, .. } if *device == cable);
    assert!(effects.iter().any(reads), "{effects:?}");
}
