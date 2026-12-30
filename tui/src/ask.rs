// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Questions that a command asks in a terminal. Scripts are never asked (CLI-6).

use std::io::{self, IsTerminal};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::termios::{QueueSelector, tcflush};

use crate::failure::Failure;
use crate::interrupt::Interrupt;

/// What the person has typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    Nothing,
    Line(String),
    /// The terminal is gone, or Control-D was pressed.
    End,
}

/// Whoever sits at the terminal.
pub trait Person {
    /// Forgets what was typed before a question was there.
    fn forget(&mut self);

    /// Waits this long for a line.
    fn typed(&mut self, patience: Duration) -> Typed;
}

/// The next line, unless Control-C comes first.
pub fn line(person: &mut dyn Person, interrupt: &Interrupt) -> Result<Typed, Failure> {
    loop {
        interrupt.check()?;
        match person.typed(Duration::from_millis(100)) {
            Typed::Nothing => {}
            typed => return Ok(typed),
        }
    }
}

/// The standard input, if it is a terminal and the person can see the question.
pub struct Keyboard(Vec<u8>);

impl Keyboard {
    pub fn new() -> Option<Self> {
        let is_there = io::stdin().is_terminal() && io::stderr().is_terminal();
        is_there.then(|| Self(Vec::new()))
    }
}

impl Person for Keyboard {
    fn forget(&mut self) {
        self.0.clear();
        let _ = tcflush(io::stdin(), QueueSelector::IFlush);
    }

    fn typed(&mut self, patience: Duration) -> Typed {
        // Not by reading at once, because Control-C couldn't end that.
        let input = io::stdin();
        let mut wanted = [PollFd::new(&input, PollFlags::IN)];
        let patience = Timespec {
            tv_sec: patience.as_secs().try_into().unwrap_or(0),
            tv_nsec: patience.subsec_nanos().into(),
        };
        match poll(&mut wanted, Some(&patience)) {
            Ok(0) | Err(Errno::INTR) => return Typed::Nothing,
            Ok(_) => {}
            Err(_) => return Typed::End,
        }
        let mut bytes = [0; 256];
        match rustix::io::read(&input, &mut bytes) {
            Ok(0) => return Typed::End,
            Ok(count) => self.0.extend_from_slice(&bytes[..count]),
            Err(Errno::INTR | Errno::AGAIN) => return Typed::Nothing,
            Err(_) => return Typed::End,
        }
        let Some(end) = self.0.iter().position(|byte| *byte == b'\n') else {
            return Typed::Nothing;
        };
        let line: Vec<u8> = self.0.drain(..=end).collect();
        Typed::Line(String::from_utf8_lossy(&line).trim().to_owned())
    }
}
