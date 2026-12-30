// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sending a file to a phone.

use std::sync::Arc;
use std::time::Instant;

use ferry_messages::{Answer, Problem, Request};
use futures_util::lock::OwnedMutexGuard;

use super::connection::{Pace, from_problem};
use super::line::{Line, Reply, unexpected};
use crate::transport::{BoxFuture, ObjectId, SendError, SendFailure, Upload};

/// The caller has small pieces, and waiting for an answer after each of them would be slow. So
/// they are collected, and while the phone writes one part, the next one is read.
pub(super) struct WifiUpload {
    line: Arc<Line>,
    pace: Arc<Pace>,
    collected: Vec<u8>,
    /// The part that the phone is writing.
    running: Option<BoxFuture<'static, Result<(), SendError>>>,
    /// Nobody has completed or cancelled it yet.
    is_open: bool,
    /// Only one file at a time.
    _turn: OwnedMutexGuard<()>,
}

impl WifiUpload {
    /// For a file that the phone was asked to begin.
    pub(super) fn new(line: Arc<Line>, pace: Arc<Pace>, turn: OwnedMutexGuard<()>) -> Self {
        Self {
            line,
            pace,
            collected: Vec::new(),
            running: None,
            is_open: true,
            _turn: turn,
        }
    }

    /// Waits for the last part.
    async fn wait(&mut self) -> Result<(), SendError> {
        if let Some(running) = &mut self.running {
            let result = running.await;
            self.running = None;
            result?;
        }
        Ok(())
    }

    async fn send_part(&mut self, length: usize) -> Result<(), SendError> {
        self.wait().await?;
        let rest = self.collected.split_off(length.min(self.collected.len()));
        let part = std::mem::replace(&mut self.collected, rest);
        let Some(length) = u32::try_from(part.len())
            .ok()
            .and_then(ferry_messages::Part::new)
        else {
            return Ok(());
        };
        let pace = Arc::clone(&self.pace);
        let asked = Instant::now();
        let answer = self.line.ask_with(Request::Write { length }, part);
        self.running = Some(Box::pin(async move {
            let done = pace.measure(length.get(), asked, answer).await?;
            check(done).map(drop)
        }));
        Ok(())
    }
}

/// Turns the last answer into the ID of a file that is complete.
pub(super) fn check(reply: Reply) -> Result<Option<ObjectId>, SendError> {
    match reply.last()? {
        Answer::Done => Ok(None),
        Answer::Created { object } => Ok(Some(ObjectId(object))),
        Answer::NotSent { problem, left } => Err(SendError {
            reason: match problem {
                Problem::Full => SendFailure::Full,
                other => SendFailure::Device(from_problem(other)),
            },
            left: left.map(ObjectId),
        }),
        _ => Err(unexpected().into()),
    }
}

impl Upload for WifiUpload {
    fn holds_device(&self) -> bool {
        false
    }

    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), SendError>> {
        Box::pin(async move {
            self.collected.extend(bytes);
            let length = self.pace.length() as usize;
            while self.collected.len() >= length {
                self.send_part(length).await?;
            }
            Ok(())
        })
    }

    fn finish(mut self: Box<Self>) -> BoxFuture<'static, Result<ObjectId, SendError>> {
        Box::pin(async move {
            let length = self.pace.length() as usize;
            while !self.collected.is_empty() {
                self.send_part(length).await?;
            }
            self.wait().await?;
            // From here on, dropping this doesn't cancel anything. The phone gets the request,
            // and the file is complete.
            self.is_open = false;
            let answer = self.line.ask(Request::Finish);
            let object = check(answer.await?)?;
            object.ok_or_else(|| unexpected().into())
        })
    }

    fn cancel(mut self: Box<Self>) -> BoxFuture<'static, Option<ObjectId>> {
        Box::pin(async move {
            if let Err(error) = self.wait().await {
                return error.left;
            }
            self.is_open = false;
            let answer = self.line.ask(Request::Cancel { keep: false });
            match answer.await.and_then(Reply::last) {
                Ok(Answer::Canceled { left } | Answer::NotSent { left, .. }) => left.map(ObjectId),
                _ => None,
            }
        })
    }

    fn pause(mut self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            // After a problem, the sending is over already, and what has arrived stays.
            if self.wait().await.is_ok() {
                self.is_open = false;
                let _ = self.line.ask(Request::Cancel { keep: true }).await;
            }
        })
    }
}

impl Drop for WifiUpload {
    fn drop(&mut self) {
        if self.is_open {
            // After what may still be running. If the phone has ended the file by itself, this is
            // left out.
            self.line.tell(Request::Cancel { keep: false });
        }
    }
}
