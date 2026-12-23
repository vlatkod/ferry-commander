// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Changes on the scripted phone. They are recorded, so that a test can tell
//! which ID was used and how often. Only new folders appear in the listings.

use std::future::poll_fn;
use std::task::Poll;

use super::{FakeConnection, folder};
use crate::change::{Abilities, Answer, Modify};
use crate::transport::{BoxFuture, ObjectId};
use crate::{Error, StorageId};

async fn yield_once() {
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

impl FakeConnection {
    fn change(&self, change: String) -> Result<Answer, Error> {
        let mut state = self.state()?;
        state.changes.push(change);
        let answer = state.answer.take().unwrap_or(Ok(Ok(())));
        if answer == Err(Error::Disconnected) {
            state.broken = true;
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
            // Gives another change the chance to run in between.
            yield_once().await;
            let parent = parent.map(|parent| parent.0);
            let answer = self.change(format!("create {parent:?} {name}"));
            if answer == Ok(Ok(())) {
                let mut state = self.state()?;
                let items = state.folders.entry(parent).or_default();
                items.push(folder(1000, name));
            }
            answer
        })
    }

    fn rename<'a>(
        &'a self,
        _storage: StorageId,
        object: ObjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        Box::pin(async move { self.change(format!("rename {} {name}", object.0)) })
    }

    fn move_object(
        &self,
        _storage: StorageId,
        object: ObjectId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            let folder = folder.map(|folder| folder.0);
            self.change(format!("move {} {folder:?}", object.0))
        })
    }

    fn delete(
        &self,
        _storage: StorageId,
        object: ObjectId,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move { self.change(format!("delete {}", object.0)) })
    }
}
