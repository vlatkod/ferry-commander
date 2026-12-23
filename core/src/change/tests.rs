// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Changes on the scripted phone: new IDs, lost connections and other things
//! that the virtual phone can't be made to do.

use futures_executor::block_on;
use futures_util::future;

use super::*;
use crate::DeviceManager;
use crate::fake::{FakePhone, STORAGE, file, folder};
use crate::transport::Item;

type Folders<'a> = &'a [(Option<u64>, &'a [Item])];

fn set(phone: &FakePhone, folders: Folders) {
    phone.state().folders = folders
        .iter()
        .map(|(id, items)| (*id, items.to_vec()))
        .collect();
}

fn phone(folders: Folders) -> (FakePhone, Arc<Session>) {
    let phone = FakePhone::default();
    set(&phone, folders);
    let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
    let session = block_on(manager.open(&FakePhone::id())).unwrap();
    (phone, session)
}

fn path(text: &str) -> DevicePath {
    DevicePath::new(text).unwrap()
}

/// `/A` holds `a.jpg`, and `/B` is empty.
fn two_folders() -> (FakePhone, Arc<Session>) {
    phone(&[
        (None, &[folder(1, "A"), folder(2, "B")]),
        (Some(1), &[file(3, "a.jpg")]),
        (Some(2), &[]),
    ])
}

/// Looks every path up once, so that IDs are remembered.
fn remember(session: &Arc<Session>) {
    block_on(async {
        for folder in ["/", "/A", "/B"] {
            let mut listing = session.list(STORAGE, &path(folder)).await.unwrap();
            while listing.next_page().await.unwrap().is_some() {}
        }
    });
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Create,
    Rename,
    Move,
    Delete,
}

const KINDS: [Kind; 4] = [Kind::Create, Kind::Rename, Kind::Move, Kind::Delete];

async fn make(session: &Arc<Session>, kind: Kind) -> Result<(), ChangeError> {
    let file = path("/A/a.jpg");
    match kind {
        Kind::Create => session.create_folder(STORAGE, &path("/A"), "new").await,
        Kind::Rename => session.rename(STORAGE, &file, "b.jpg").await,
        Kind::Move => session.move_item(STORAGE, &file, &path("/B")).await,
        Kind::Delete => session.delete(STORAGE, &file).await,
    }
}

#[test]
fn a_renumbered_item_is_changed_by_its_new_id() {
    let expected = [
        "create Some(11) new",
        "rename 13 b.jpg",
        "move 13 Some(12)",
        "delete 13",
    ];
    for (kind, expected) in KINDS.into_iter().zip(expected) {
        let (phone, session) = two_folders();
        remember(&session);
        // The old IDs now belong to other items.
        set(
            &phone,
            &[
                (None, &[folder(11, "A"), folder(12, "B"), folder(1, "C")]),
                (Some(11), &[file(13, "a.jpg"), file(3, "keep.jpg")]),
                (Some(12), &[]),
                (Some(1), &[file(2, "a.jpg")]),
            ],
        );
        assert_eq!(block_on(make(&session, kind)), Ok(()), "{kind:?}");
        assert_eq!(phone.state().changes, [expected]);
    }
}

#[test]
fn a_folder_renumbered_while_it_is_read_is_looked_up_again() {
    let (phone, session) = two_folders();
    remember(&session);
    // Applies after the next folder is read, which is the target of the move.
    phone.state().folders_later = Some(
        [
            (None, vec![folder(11, "A"), folder(12, "B")]),
            (Some(11), vec![file(13, "a.jpg")]),
            (Some(12), vec![]),
        ]
        .into(),
    );
    assert_eq!(block_on(make(&session, Kind::Move)), Ok(()));
    assert_eq!(phone.state().changes, ["move 13 Some(12)"]);
}

#[test]
fn ids_that_change_while_the_item_is_looked_up_are_not_used() {
    // `a.jpg` gets a new ID, and its old one goes to another file.
    let renumbered = [
        (None, vec![folder(1, "A"), folder(2, "B")]),
        (Some(1), vec![file(13, "a.jpg"), file(3, "keep.jpg")]),
        (Some(2), vec![]),
    ];
    // The same happens to the folder that the move goes to.
    let destination = [
        (None, vec![folder(1, "A"), folder(12, "B"), folder(2, "C")]),
        (Some(1), vec![file(3, "a.jpg")]),
        (Some(12), vec![]),
        (Some(2), vec![]),
    ];
    for (kind, later, reads_before, expected) in [
        (Kind::Delete, &renumbered[..], 0, "delete 13"),
        (Kind::Rename, &renumbered[..], 0, "rename 13 b.jpg"),
        (Kind::Move, &renumbered[..], 1, "move 13 Some(2)"),
        (Kind::Move, &destination[..], 1, "move 3 Some(12)"),
    ] {
        let (phone, session) = two_folders();
        // Only the top folder is remembered, so `/A` has to be read.
        block_on(async {
            let mut listing = session.list(STORAGE, &path("/")).await.unwrap();
            while listing.next_page().await.unwrap().is_some() {}
        });
        phone.state().reads_before_later = reads_before;
        phone.state().folders_later = Some(later.iter().cloned().collect());
        assert_eq!(block_on(make(&session, kind)), Ok(()), "{kind:?}");
        assert_eq!(phone.state().changes, [expected]);
    }
}

#[test]
fn a_lost_connection_leaves_the_result_unknown_and_nothing_is_repeated() {
    for kind in KINDS {
        let (phone, session) = two_folders();
        phone.state().answer = Some(Err(Error::Disconnected));
        let result = block_on(make(&session, kind));
        assert_eq!(
            result,
            Err(ChangeError::Unknown(Error::Disconnected)),
            "{kind:?}"
        );
        assert_eq!(phone.state().changes.len(), 1);
        assert!(!session.is_open());
        assert_eq!(phone.state().connected, 0);
    }
}

#[test]
fn a_connection_lost_before_the_change_is_a_plain_failure() {
    for kind in KINDS {
        let (phone, session) = two_folders();
        phone.state().broken = true;
        let result = block_on(make(&session, kind));
        assert_eq!(result, Err(Error::Disconnected.into()), "{kind:?}");
        assert!(!session.is_open());
    }
}

#[test]
fn a_change_that_the_phone_refuses_is_not_repeated() {
    for kind in KINDS {
        let (phone, session) = two_folders();
        phone.state().answer = Some(Ok(Err(Error::Changed)));
        let result = block_on(make(&session, kind));
        assert_eq!(
            result,
            Err(ChangeError::Refused(Error::Changed)),
            "{kind:?}"
        );
        assert_eq!(phone.state().changes.len(), 1);
    }
}

#[test]
fn an_error_while_deleting_a_folder_may_have_deleted_part_of_it() {
    let failed = Error::Device {
        detail: "partial deletion".into(),
    };
    let (phone, session) = two_folders();
    let delete = |target: &str, error: &Error| {
        phone.state().answer = Some(Ok(Err(error.clone())));
        block_on(session.delete(STORAGE, &path(target)))
    };
    assert_eq!(
        delete("/A", &failed),
        Err(ChangeError::PartlyDeleted(failed.clone()))
    );
    assert_eq!(
        delete("/A/a.jpg", &failed),
        Err(ChangeError::Refused(failed.clone()))
    );
    assert_eq!(
        delete("/A", &Error::AccessDenied),
        Err(ChangeError::Refused(Error::AccessDenied))
    );
}

#[test]
fn an_incomplete_target_folder_is_refused() {
    for hidden in [vec![file(4, "x"), Item::Unreadable], vec![Item::Unreadable]] {
        for (kind, target) in [(Kind::Create, 1), (Kind::Move, 2)] {
            let (phone, session) = two_folders();
            let mut items = hidden.clone();
            if target == 1 {
                items.push(file(3, "a.jpg"));
            }
            phone.state().folders.insert(Some(target), items);
            let result = block_on(make(&session, kind));
            assert_eq!(result, Err(ChangeError::IncompleteFolder), "{kind:?}");
            assert_eq!(phone.state().changes, Vec::<String>::new());
        }
    }

    let (phone, session) = two_folders();
    let items = vec![file(3, "a.jpg"), Item::Unreadable];
    phone.state().folders.insert(Some(1), items);
    let result = block_on(make(&session, Kind::Rename));
    assert_eq!(result, Err(ChangeError::IncompleteFolder));
    assert_eq!(phone.state().changes, Vec::<String>::new());
}

#[test]
fn a_name_shared_by_two_items_is_never_guessed() {
    for kind in [Kind::Rename, Kind::Move, Kind::Delete] {
        let (phone, session) = two_folders();
        let twins = vec![file(3, "a.jpg"), file(4, "a.jpg")];
        phone.state().folders.insert(Some(1), twins);
        let result = block_on(make(&session, kind));
        assert_eq!(result, Err(Error::DuplicateName.into()), "{kind:?}");
        assert_eq!(phone.state().changes, Vec::<String>::new());
    }
}

#[test]
fn what_the_phone_cannot_do_is_refused_before_it_is_tried() {
    let all = Abilities {
        read_only: false,
        create_folder: true,
        rename: true,
        move_items: true,
        delete: true,
    };
    let without = [
        Abilities {
            create_folder: false,
            ..all
        },
        Abilities {
            rename: false,
            ..all
        },
        Abilities {
            move_items: false,
            ..all
        },
        Abilities {
            delete: false,
            ..all
        },
    ];
    for (kind, abilities) in KINDS.into_iter().zip(without) {
        let (phone, session) = two_folders();
        phone.state().abilities = Some(abilities);
        assert_eq!(block_on(session.abilities(STORAGE)), Ok(abilities));
        let result = block_on(make(&session, kind));
        assert_eq!(result, Err(ChangeError::Unsupported), "{kind:?}");
        assert_eq!(phone.state().lists, 0);
        assert_eq!(phone.state().changes, Vec::<String>::new());
    }
}

#[test]
fn a_locked_phone_is_not_reported_as_a_missing_item() {
    let (phone, session) = two_folders();
    phone.state().locked = true;
    let result = block_on(make(&session, Kind::Delete));
    assert_eq!(result, Err(Error::NotReady.into()));
}

#[test]
fn two_changes_at_once_cannot_both_take_a_name() {
    let (phone, session) = two_folders();
    let folder = path("/B");
    let both = future::join(
        session.create_folder(STORAGE, &folder, "new"),
        session.create_folder(STORAGE, &folder, "new"),
    );
    assert_eq!(
        block_on(both),
        (Ok(()), Err(ChangeError::Name(NameError::Taken)))
    );
    assert_eq!(phone.state().changes, ["create Some(2) new"]);
}

#[test]
fn changes_can_move_between_threads() {
    fn send(_: &impl Send) {}

    let (_, session) = two_folders();
    let top = path("/");
    send(&session.create_folder(STORAGE, &top, "new"));
    send(&session.rename(STORAGE, &top, "new"));
    send(&session.move_item(STORAGE, &top, &top));
    send(&session.delete(STORAGE, &top));
}
