// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Changes on the scripted phone. They are recorded, so that a test can tell
//! which ID was used and how often, and made, so that a later lookup sees them.

use std::future::poll_fn;
use std::task::Poll;

use super::{FakeConnection, State, folder};
use crate::change::{Abilities, Answer, Modify};
use crate::transport::{BoxFuture, Item, ObjectId};
use crate::{Error, StorageId};

/// How a single change goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The phone says no.
    Refused,
    /// The phone is unplugged before the change is made.
    LostBefore,
    /// The change is made, but the phone is unplugged before it answers.
    LostAfter,
    /// The change is made, but the phone says that it wasn't.
    MadeButRefused,
    /// The phone says that it made the change, but didn't.
    Pretended,
}

/// Gives another change the chance to run in between.
pub(super) async fn yield_once() {
    let mut yielded = false;
    poll_fn(|context| {
        if std::mem::replace(&mut yielded, true) {
            Poll::Ready(())
        } else {
            context.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

impl State {
    /// Removes an item from whichever folder holds it.
    pub(super) fn take(&mut self, object: ObjectId) -> Option<Item> {
        self.folders.values_mut().find_map(|items| {
            let is_it = |item: &Item| matches!(item, Item::Known(id, _) if *id == object);
            let index = items.iter().position(is_it)?;
            Some(items.remove(index))
        })
    }
}

impl FakeConnection {
    async fn change(
        &self,
        change: String,
        make: impl FnOnce(&mut State) + Send,
    ) -> Result<Answer, Error> {
        yield_once().await;
        crate::steps::step("about to change the phone");
        let answer = self.make(change, make)?;
        crate::steps::step("the phone was changed");
        // The change is made, but nobody has the answer yet.
        yield_once().await;
        Ok(answer)
    }

    fn make(&self, change: String, make: impl FnOnce(&mut State)) -> Result<Answer, Error> {
        let mut state = self.state()?;
        let fault = state.changes.len();
        let fault = state.faults.remove(&fault);
        state.changes.push(change);
        if let Some(fault) = fault {
            if matches!(fault, Fault::LostAfter | Fault::MadeButRefused) {
                make(&mut state);
            }
            state.broken |= matches!(fault, Fault::LostBefore | Fault::LostAfter);
            return match fault {
                Fault::LostBefore | Fault::LostAfter => Err(Error::Disconnected),
                Fault::Refused | Fault::MadeButRefused => Ok(Err(Error::AccessDenied)),
                Fault::Pretended => Ok(Ok(())),
            };
        }
        let answer = state.answer.take().unwrap_or(Ok(Ok(())));
        if answer == Err(Error::Disconnected) {
            state.broken = true;
        }
        if answer == Ok(Ok(())) {
            make(&mut state);
        }
        answer
    }
}

impl Modify for FakeConnection {
    fn abilities(&self, _storage: StorageId) -> BoxFuture<'_, Result<Abilities, Error>> {
        Box::pin(async {
            Ok(self.state()?.abilities.unwrap_or(Abilities {
                read_only: false,
                create_folder: true,
                rename: true,
                move_items: true,
                delete: true,
            }))
        })
    }

    fn create_folder<'a>(
        &'a self,
        _storage: StorageId,
        parent: Option<ObjectId>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        Box::pin(async move {
            let parent = parent.map(|parent| parent.0);
            let change = format!("create {parent:?} {name}");
            self.change(change, |state| {
                let id = 5000 + state.changes.len() as u64;
                let items = state.folders.entry(parent).or_default();
                items.push(folder(id, name));
                state.folders.insert(Some(id), Vec::new());
            })
            .await
        })
    }

    fn rename<'a>(
        &'a self,
        _storage: StorageId,
        object: ObjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        Box::pin(async move {
            let change = format!("rename {} {name}", object.0);
            self.change(change, |state| {
                for item in state.folders.values_mut().flatten() {
                    if let Item::Known(id, entry) = item
                        && *id == object
                    {
                        entry.name = name.into();
                    }
                }
            })
            .await
        })
    }

    fn move_object(
        &self,
        _storage: StorageId,
        object: ObjectId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            let folder = folder.map(|folder| folder.0);
            let change = format!("move {} {folder:?}", object.0);
            self.change(change, |state| {
                if let Some(item) = state.take(object) {
                    state.folders.entry(folder).or_default().push(item);
                }
            })
            .await
        })
    }

    fn delete(
        &self,
        _storage: StorageId,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            let change = format!("delete {}", object.0);
            self.change(change, |state| drop(state.take(object))).await
        })
    }
}
