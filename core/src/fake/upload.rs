// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Files on their way to the scripted phone.

use super::change::yield_once;
use super::{FakeConnection, FakePhone, State};
use crate::transport::{BoxFuture, Item, ObjectId, SendError, SendFailure, Upload};
use crate::{DateTime, Entry, EntryKind, Error};

/// Called with the number of bytes that have arrived.
type OnSend = Box<dyn FnMut(&mut State, u64) + Send>;

#[derive(Default)]
#[expect(clippy::struct_excessive_bools, reason = "independent test switches")]
pub(crate) struct Sending {
    /// Runs before each piece, and before the end of the file.
    pub(crate) on_send: Option<OnSend>,
    /// The next piece, or the end of the file, fails like this.
    pub(crate) error: Option<SendFailure>,
    /// Files come in one piece, which keeps the phone busy.
    pub(crate) in_one_piece: bool,
    /// Such a file stays when it is stopped, with the size it was meant to have.
    pub(crate) keeps_stopped: bool,
    /// The phone doesn't keep dates.
    pub(crate) drops_dates: bool,
    /// The phone loses this many bytes at the end without saying so.
    pub(crate) loses: u64,
    /// A stopped file gets this size instead.
    pub(crate) grows_to: Option<u64>,
    /// Only the size is kept, so that a test can send a huge file.
    pub(crate) forgets_contents: bool,
    /// The files sent so far.
    pub(crate) started: usize,
    /// The largest piece.
    pub(crate) largest_piece: usize,
    /// Files that keep the phone busy right now.
    pub(super) holding: usize,
    /// Dropped files, which the connection deletes before the next request.
    dropped: Vec<u64>,
}

impl Sending {
    pub(crate) fn holding(&self) -> usize {
        self.holding
    }
}

impl State {
    pub(super) fn remove_dropped(&mut self) {
        for id in std::mem::take(&mut self.sending.dropped) {
            self.take(ObjectId(id));
        }
    }

    fn set_size(&mut self, object: ObjectId, new: u64) {
        for item in self.folders.values_mut().flatten() {
            if let Item::Known(id, entry) = item
                && *id == object
            {
                entry.kind = EntryKind::File { size: new };
            }
        }
    }
}

impl FakeConnection {
    pub(super) async fn start_sending(
        &self,
        folder: Option<ObjectId>,
        name: &str,
        size: u64,
        modified: Option<DateTime>,
    ) -> Result<Box<dyn Upload>, SendError> {
        yield_once().await;
        let mut state = self.state()?;
        state.sending.started += 1;
        let mut upload = FakeUpload {
            phone: self.phone.clone(),
            object: ObjectId(1000 + state.sending.started as u64),
            folder: folder.map(|folder| folder.0),
            name: name.into(),
            size,
            modified: modified.filter(|_| !state.sending.drops_dates),
            sent: 0,
            in_one_piece: state.sending.in_one_piece || size == 0,
            is_created: false,
            is_over: false,
        };
        if !upload.in_one_piece {
            upload.create(&mut state);
        }
        Ok(Box::new(upload))
    }
}

struct FakeUpload {
    phone: FakePhone,
    object: ObjectId,
    folder: Option<u64>,
    name: String,
    size: u64,
    modified: Option<DateTime>,
    sent: u64,
    in_one_piece: bool,
    is_created: bool,
    is_over: bool,
}

impl FakeUpload {
    fn create(&mut self, state: &mut State) {
        self.is_created = true;
        state.sending.holding += usize::from(self.in_one_piece);
        let entry = Entry {
            name: self.name.clone(),
            kind: EntryKind::File { size: 0 },
            modified: self.modified,
        };
        let items = state.folders.entry(self.folder).or_default();
        items.push(Item::Known(self.object, entry));
        state.contents.insert(self.object.0, Vec::new());
    }

    fn end(&mut self, state: &mut State) {
        self.is_over = true;
        state.sending.holding -= usize::from(self.in_one_piece && self.is_created);
    }

    /// The part that a piece and the end have in common.
    async fn step(&mut self) -> Result<(), SendError> {
        yield_once().await;
        let phone = self.phone.clone();
        let on_send = phone.state().sending.on_send.take();
        if let Some(mut on_send) = on_send {
            on_send(&mut phone.state(), self.sent);
            phone.state().sending.on_send = Some(on_send);
        }
        phone.answer().await;
        let mut state = phone.state();
        if !self.is_created {
            self.create(&mut state);
        }
        let reason = if state.broken || state.unplugged {
            Some(SendFailure::Device(Error::Disconnected))
        } else if let Err(error) = state.check_hanging() {
            Some(SendFailure::Device(error))
        } else {
            state.sending.error.take()
        };
        if let Some(reason) = reason {
            self.end(&mut state);
            let left = Some(self.object);
            return Err(SendError { reason, left });
        }
        Ok(())
    }
}

impl Upload for FakeUpload {
    fn holds_device(&self) -> bool {
        self.in_one_piece
    }

    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), SendError>> {
        Box::pin(async move {
            self.step().await?;
            let phone = self.phone.clone();
            let mut state = phone.state();
            self.sent += bytes.len() as u64;
            assert!(self.sent <= self.size, "more than was promised");
            state.sending.largest_piece = state.sending.largest_piece.max(bytes.len());
            if !state.sending.forgets_contents {
                let contents = state.contents.get_mut(&self.object.0).unwrap();
                contents.extend(bytes);
            }
            state.set_size(self.object, self.sent);
            drop(state);
            crate::steps::step("the phone has received bytes");
            Ok(())
        })
    }

    fn finish(mut self: Box<Self>) -> BoxFuture<'static, Result<ObjectId, SendError>> {
        Box::pin(async move {
            self.step().await?;
            assert_eq!(self.sent, self.size);
            let phone = self.phone.clone();
            let mut state = phone.state();
            self.end(&mut state);
            let kept = self.size - state.sending.loses;
            state.set_size(self.object, kept);
            let contents = state.contents.get_mut(&self.object.0).unwrap();
            contents.truncate(usize::try_from(kept).unwrap());
            drop(state);
            crate::steps::step("the phone has a whole file");
            Ok(self.object)
        })
    }

    fn cancel(mut self: Box<Self>) -> BoxFuture<'static, Option<ObjectId>> {
        Box::pin(async move {
            yield_once().await;
            let phone = self.phone.clone();
            let mut state = phone.state();
            self.end(&mut state);
            if !self.is_created {
                return None;
            }
            if self.in_one_piece && !state.sending.keeps_stopped {
                state.take(self.object);
                return None;
            }
            if self.in_one_piece {
                let size = state.sending.grows_to.unwrap_or(self.size);
                state.set_size(self.object, size);
            }
            Some(self.object)
        })
    }
}

impl Drop for FakeUpload {
    fn drop(&mut self) {
        if self.is_over {
            return;
        }
        let phone = self.phone.clone();
        let mut state = phone.state();
        self.end(&mut state);
        if self.in_one_piece {
            state.take(self.object);
        } else {
            state.sending.dropped.push(self.object.0);
        }
    }
}
