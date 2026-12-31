// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One connection to a phone, and whose turn it is.
//!
//! Two threads work for it. One sends a request, and waits until its answer is complete before
//! it sends the next one. The other one receives. So nobody who asks ever blocks, and a future
//! that is dropped can't leave a request half done.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{Link, LinkError, Receiver, Sender, clean_name};
use ferry_messages::{Answer, Answers, Farewell, FormatError, MAX_CALLED, Piece, Problem, Request};
use futures_channel::oneshot;

use super::Patience;
use crate::Error;
use crate::stopwatch::Stopwatch;

/// So often, somebody who gets [`Problem::Busy`] asks again.
const TRIES: u32 = 5;

/// Why a connection is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// It was cut off, or one side broke the rules.
    Lost,
    Goodbye(Farewell),
}

/// A new name is taken over only so often. Each one is saved, and the phone could go on for ever.
const NAMES_EVERY: Duration = Duration::from_secs(1);

pub(super) struct Line {
    /// Held while a file is being sent, because the phone takes one at a time.
    pub(super) sending: Arc<futures_util::lock::Mutex<()>>,
    sender: Sender,
    patience: Patience,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Job>,
    /// The request that the phone is working on.
    current: Option<Current>,
    /// Nothing can be asked any more.
    is_over: bool,
    /// The phone has to have hung up by then, because this side has said goodbye.
    hangs_up_by: Option<Instant>,
    /// The phone has a file that is neither complete nor cancelled. It ends the connection if it
    /// is asked to go on with a file after that.
    is_sending: bool,
}

struct Job {
    request: Request,
    /// What follows a [`Request::Write`].
    bytes: Vec<u8>,
    /// `None` if nobody wants to know.
    reply: Option<oneshot::Sender<Result<Reply, Error>>>,
    /// Not before this moment, because the phone was busy.
    not_before: Option<Instant>,
    tries: u32,
}

struct Current {
    job: Job,
    order: Answers,
    answers: Vec<Answer>,
    watch: Stopwatch,
}

/// A message, if it could be written.
type Encoded = Result<Vec<u8>, FormatError>;

/// A complete answer.
pub(super) struct Reply {
    /// In their order. Never empty, and without notices.
    pub(super) answers: Vec<Answer>,
    /// How fast the bytes came, see [`Part::timed`](crate::transport::Part::timed).
    pub(super) timed: Option<(u64, Duration)>,
}

impl Reply {
    /// The last answer, which says how it ended. For requests that have only one.
    pub(super) fn last(mut self) -> Result<Answer, Error> {
        self.answers.pop().ok_or_else(unexpected)
    }
}

/// The order was checked already, so this never happens.
pub(super) fn unexpected() -> Error {
    Error::Device {
        detail: "the phone gave another answer than expected".into(),
    }
}

impl Line {
    /// Starts both threads. `ended` is called once, on one of them, after everybody who waits
    /// has got an error. `called` gets every new name of the phone, on the same thread, never an
    /// empty one. Returns `None` if the system has no more threads.
    pub(super) fn start(
        link: Link,
        patience: Patience,
        called: impl Fn(&str) + Send + 'static,
        ended: impl FnOnce(End) + Send + 'static,
    ) -> Option<Arc<Self>> {
        let Link {
            sender,
            mut receiver,
            ..
        } = link;
        let this = Arc::new(Self {
            sending: Arc::default(),
            sender,
            patience,
            state: Mutex::default(),
            wake: Condvar::new(),
        });
        let (asking, hearing) = (Arc::clone(&this), Arc::clone(&this));
        let name = |name: &str| thread::Builder::new().name(name.into());
        name("ferry-wifi-ask")
            .spawn(move || asking.ask_all())
            .ok()?;
        let heard = name("ferry-wifi-hear").spawn(move || {
            let end = hearing.hear_all(&mut receiver, &called);
            hearing.stop();
            drop(receiver);
            drop(hearing);
            ended(end);
        });
        if heard.is_err() {
            this.stop();
            return None;
        }
        Some(this)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the phone, after everybody who has asked before. The request counts from this call
    /// on, whether anybody waits for the result or not.
    pub(super) fn ask(
        &self,
        request: Request,
    ) -> impl Future<Output = Result<Reply, Error>> + Send + use<> {
        self.ask_with(request, Vec::new())
    }

    /// With the bytes that follow a [`Request::Write`].
    pub(super) fn ask_with(
        &self,
        request: Request,
        bytes: Vec<u8>,
    ) -> impl Future<Output = Result<Reply, Error>> + Send + use<> {
        let (reply, answer) = oneshot::channel();
        self.add(request, bytes, Some(reply));
        async { answer.await.unwrap_or(Err(Error::Disconnected)) }
    }

    /// Without waiting for an answer.
    pub(super) fn tell(&self, request: Request) {
        self.add(request, Vec::new(), None);
    }

    fn add(
        &self,
        request: Request,
        bytes: Vec<u8>,
        reply: Option<oneshot::Sender<Result<Reply, Error>>>,
    ) {
        let mut state = self.state();
        // Dropping the reply says that the phone is gone.
        if !state.is_over {
            // Only the latest counts, however long the phone needs for something else.
            if let Request::Progress { .. } = request {
                let is_old = |job: &&mut Job| matches!(job.request, Request::Progress { .. });
                if let Some(old) = state.waiting.iter_mut().find(is_old) {
                    old.request = request;
                    return;
                }
            }
            state.waiting.push_back(Job {
                request,
                bytes,
                reply,
                not_before: None,
                tries: 1,
            });
            self.wake.notify_all();
        }
    }

    /// Nobody gets an answer any more.
    fn stop(&self) {
        let left = {
            let mut state = self.state();
            state.is_over = true;
            self.wake.notify_all();
            (state.current.take(), std::mem::take(&mut state.waiting))
        };
        // Wakes those who wait, which may ask again at once.
        drop(left);
    }

    /// Ends the connection at once.
    pub(super) fn cut(&self) {
        self.stop();
        self.sender.close();
    }

    /// Ends the connection and says why. Can take two seconds. The phone reads it only after the
    /// answer that it is working on, so the socket stays open until it hangs up.
    pub(super) fn say_goodbye(&self, why: Farewell) {
        self.stop();
        match (Request::Goodbye { reason: why }).encode() {
            Ok(goodbye) => {
                self.state().hangs_up_by = Some(Instant::now() + self.patience.hangs_up);
                self.sender.end_with(&goodbye);
            }
            Err(_) => self.sender.close(),
        }
    }

    fn ask_all(&self) {
        while let Some((message, bytes)) = self.next() {
            let sent = message.map_err(LinkError::Format).and_then(|message| {
                self.sender.send(&message)?;
                for piece in bytes.chunks(Piece::MAX) {
                    let Some(bytes) = Piece::new(piece.to_vec()) else {
                        break;
                    };
                    let data = Request::Data { bytes }.encode();
                    self.sender.send(&data.map_err(LinkError::Format)?)?;
                }
                Ok(())
            });
            let has_failed = sent.is_err() || !self.wait_for_answer();
            // If somebody has ended it, the phone still gets to know why.
            if has_failed && !self.state().is_over {
                self.cut();
            }
        }
    }

    /// Waits for the next request, and notes that its answer is expected. `None` if the
    /// connection is over.
    fn next(&self) -> Option<(Encoded, Vec<u8>)> {
        let quiet = Instant::now();
        let mut state = self.state();
        loop {
            if state.is_over {
                return None;
            }
            let now = Instant::now();
            let is_due = |job: &Job| job.not_before.is_none_or(|time| time <= now);
            let place = state.waiting.iter().position(is_due);
            let mut job = place.and_then(|place| state.waiting.remove(place));
            if job.is_none() && quiet.elapsed() >= self.patience.ping {
                job = Some(Job {
                    request: Request::Ping,
                    bytes: Vec::new(),
                    reply: None,
                    not_before: None,
                    tries: 1,
                });
            }
            let Some(mut job) = job else {
                let times = state.waiting.iter().filter_map(|job| job.not_before);
                let times = times.map(|time| time.saturating_duration_since(now));
                let ping = self.patience.ping.saturating_sub(quiet.elapsed());
                let wait = times.min().unwrap_or(ping).min(ping);
                let waited = self.wake.wait_timeout(state, wait);
                state = waited.unwrap_or_else(PoisonError::into_inner).0;
                continue;
            };
            // Nobody wants the answer any more, and the phone doesn't know of it yet.
            if job.reply.as_ref().is_some_and(oneshot::Sender::is_canceled) {
                match job.request {
                    Request::More { list } => job.request = Request::CloseList { list },
                    Request::List { .. } => continue,
                    _ if only_looks(&job.request) => continue,
                    _ => {}
                }
            }
            match job.request {
                Request::Send { .. } | Request::Resume { .. } => state.is_sending = true,
                Request::Write { .. } | Request::Finish | Request::Cancel { .. }
                    if !state.is_sending =>
                {
                    continue;
                }
                _ => {}
            }
            let message = job.request.encode();
            let bytes = std::mem::take(&mut job.bytes);
            let order = Answers::to(&job.request);
            if !order.is_complete() {
                state.current = Some(Current {
                    job,
                    order,
                    answers: Vec::new(),
                    watch: Stopwatch::default(),
                });
            }
            return Some((message, bytes));
        }
    }

    /// Returns `false` if it takes too long.
    fn wait_for_answer(&self) -> bool {
        let is_missing = |state: &mut State| state.current.is_some() && !state.is_over;
        let time = self.patience.longest_answer;
        let waited = self.wake.wait_timeout_while(self.state(), time, is_missing);
        !waited.unwrap_or_else(PoisonError::into_inner).1.timed_out()
    }

    fn hear_all(&self, receiver: &mut Receiver, called: &impl Fn(&str)) -> End {
        let mut last: Option<(String, Instant)> = None;
        loop {
            let heard = receiver
                .receive()
                .and_then(|body| Answer::decode(&body).map_err(LinkError::Format));
            // It mustn't keep the connection by going on. If it says nothing at all, the
            // receiver gives up.
            let hangs_up_by = self.state().hangs_up_by;
            if hangs_up_by.is_some_and(|time| time <= Instant::now()) {
                self.sender.close();
                return End::Lost;
            }
            match heard {
                // The caller drops the receiver, which hangs up. The phone waits for that.
                Ok(Answer::Goodbye { reason }) => return End::Goodbye(reason),
                // The phone is asked for its storages every few seconds anyway.
                Ok(Answer::Working | Answer::Changed) => {}
                Ok(Answer::Called { name }) => {
                    let name = clean_name(name.as_str());
                    let name: String = name.chars().take(MAX_CALLED).collect();
                    let is_old = last.as_ref().is_some_and(|(old, _)| *old == name);
                    if name.is_empty() || is_old {
                        continue;
                    }
                    if let Some((_, time)) = last {
                        thread::sleep(NAMES_EVERY.saturating_sub(time.elapsed()));
                    }
                    called(&name);
                    last = Some((name, Instant::now()));
                }
                Ok(answer) => {
                    if !self.hear(answer) {
                        self.sender.close();
                        return End::Lost;
                    }
                }
                Err(_) => {
                    self.sender.close();
                    return End::Lost;
                }
            }
        }
    }

    /// Takes one answer. Returns `false` if it can't come now.
    fn hear(&self, answer: Answer) -> bool {
        let mut state = self.state();
        let Some(current) = &mut state.current else {
            // After the connection was ended here, answers can still be on their way.
            return state.is_over;
        };
        if current.order.accept(&answer).is_err() {
            return false;
        }
        let has_ended_file = matches!(
            answer,
            Answer::NotSent { .. } | Answer::Created { .. } | Answer::Canceled { .. }
        );
        if let Answer::Data { bytes } = &answer {
            current
                .watch
                .arrived(bytes.as_slice().len(), Instant::now());
        }
        current.answers.push(answer);
        if !current.order.is_complete() {
            return true;
        }
        if has_ended_file {
            state.is_sending = false;
        }
        let Some(current) = state.current.take() else {
            return false;
        };
        let Current {
            mut job,
            answers,
            watch,
            ..
        } = current;
        let is_busy = matches!(
            answers.last(),
            Some(Answer::Failed {
                problem: Problem::Busy
            })
        );
        // Whoever wants a small picture does something else until it is ready.
        let is_picture = matches!(job.request, Request::Thumbnail { .. });
        if is_busy && job.tries < TRIES && only_looks(&job.request) && !is_picture {
            job.tries += 1;
            job.not_before = Some(Instant::now() + self.patience.busy);
            state.waiting.push_back(job);
        } else if let Some(reply) = job.reply {
            drop(state);
            let timed = watch.timed();
            if let Err(Ok(reply)) = reply.send(Ok(Reply { answers, timed }))
                && let Some(Answer::Items {
                    more: Some(list), ..
                }) = reply.answers.last()
            {
                // Nobody wants the rest of this folder any more.
                self.tell(Request::CloseList { list: *list });
            }
        }
        self.wake.notify_all();
        true
    }
}

/// Whether nothing is missing if this is never asked, or asked again.
fn only_looks(request: &Request) -> bool {
    matches!(
        request,
        Request::Describe
            | Request::Storages
            | Request::Child { .. }
            | Request::Read { .. }
            | Request::Digest { .. }
            | Request::Thumbnail { .. }
    )
}
