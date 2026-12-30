// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `freight pair`: adds a phone over Wi-Fi.

use std::fmt::Write;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use ferry_core::{PairingFailure, PairingNews, PairingOffer, WifiProblem};

use ferry_link::Code;

use crate::ask::{Person, Typed};
use crate::failure::{FAILED, Failure, NOT_PAIRED, WRONG_USE};
use crate::wifi::{Sleep, Wifi, mac_name};
use crate::{Terminal, name};

/// The code is drawn with these lines around it, and all of it has to be visible.
const LINES_AROUND: usize = 4;

/// The white border that every reader needs.
const BORDER: usize = 4;

/// Black on white, whatever the colours of the terminal are. These two are the same in every theme.
const COLORS: &str = "\x1b[38;5;16;48;5;231m";
const NO_COLORS: &str = "\x1b[0m";

type News = Receiver<(u64, PairingNews)>;

/// `size` is that of the window, in characters.
pub fn run(
    wifi: &mut Wifi,
    wants_address: bool,
    size: Option<(u16, u16)>,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    // Only a person can decide this, so nothing may answer in their place.
    let Some(mut person) = terminal.person.take() else {
        return Err(Failure::new(
            WRONG_USE,
            "`freight pair` needs a terminal, because only a person can allow a phone to connect.",
        ));
    };
    let result = pair(wifi, wants_address, size, &mut *person, terminal);
    if let Some(desk) = wifi.desk() {
        desk.close();
    }
    result
}

fn pair(
    wifi: &mut Wifi,
    wants_address: bool,
    size: Option<(u16, u16)>,
    person: &mut dyn Person,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    wifi.start().map_err(|error| error.failure())?;
    let (listener, news) = mpsc::channel();
    wifi.tell(listener);
    let desk = wifi.desk().ok_or_else(system)?;
    let mut with_code = !wants_address;
    loop {
        let mut offer = desk.open(with_code).map_err(explain)?;
        let code = offer.code.as_ref().and_then(Code::squares);
        let code = code.map(|squares| draw(&squares));
        if with_code && !code.as_ref().is_some_and(|code| fits(code, size)) {
            // The phone needs another kind of connection for an address.
            with_code = false;
            offer = desk.open(false).map_err(explain)?;
        }
        terminal.print(&introduction(&offer, code.filter(|_| with_code).as_deref()))?;
        let is_moved = follow(&offer, &news, desk, person, terminal)?;
        if !is_moved {
            return Ok(());
        }
        terminal.note("This Mac is in another network now, so the old code is of no use.");
    }
}

/// Returns `true` if everything has to begin again.
fn follow(
    offer: &PairingOffer,
    news: &News,
    desk: &ferry_core::PhoneDesk,
    person: &mut dyn Person,
    terminal: &mut Terminal<'_>,
) -> Result<bool, Failure> {
    let start = Instant::now();
    let sleep = Sleep::begin();
    let mut is_asking = false;
    loop {
        terminal.interrupt.check()?;
        match news.try_recv() {
            Ok((attempt, _)) if attempt != offer.attempt => continue,
            Ok((_, PairingNews::Question(digits))) => {
                is_asking = true;
                // Whatever was typed before can't be about this phone.
                person.forget();
                terminal.ask(&format!(
                    "A phone wants to connect. Does it show {digits}? [y/N] "
                ));
                continue;
            }
            Ok((_, PairingNews::Added(phone))) => {
                let name = name(phone.name.as_deref());
                terminal.print(&format!(
                    "{name} was added.\nTo use it over Wi-Fi, open Freight Commander on it and choose “{}”.\n",
                    crate::text::printable(&mac_name())
                ))?;
                return Ok(false);
            }
            Ok((_, PairingNews::Moved)) => return Ok(true),
            Ok((_, PairingNews::Failed(reason))) => {
                if is_asking {
                    terminal.note("");
                }
                return Err(Failure::new(NOT_PAIRED, why(reason)));
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Err(system()),
        }
        if (!is_asking && start.elapsed() >= offer.time) || sleep.has_been() {
            return Err(Failure::new(NOT_PAIRED, why(PairingFailure::TooLate)));
        }
        match person.typed(Duration::from_millis(100)) {
            Typed::Line(line) if is_asking => {
                let is_allowed = matches!(line.to_lowercase().as_str(), "y" | "yes");
                desk.answer(offer.attempt, is_allowed);
            }
            Typed::End => {
                desk.answer(offer.attempt, false);
                return Err(Failure::new(NOT_PAIRED, why(PairingFailure::Declined)));
            }
            Typed::Line(_) | Typed::Nothing => {}
        }
    }
}

fn introduction(offer: &PairingOffer, code: Option<&[String]>) -> String {
    let minutes = offer.time.as_secs() / 60;
    let address = offer.addresses.first().map_or("", String::as_str);
    let Some(code) = code else {
        return format!(
            "In Freight Commander on your phone, choose Scan a Mac, then Can’t scan?\nThen type this address: {address}\nIt works for {minutes} minutes. The phone has to be in the same network.\n"
        );
    };
    let mut text = "Scan this code with Freight Commander on your phone:\n".to_owned();
    for line in code {
        // Writing to a string can't fail.
        let _ = writeln!(text, "{COLORS}{line}{NO_COLORS}");
    }
    let _ = writeln!(
        text,
        "It works for {minutes} minutes. Can’t scan? Type {address} on the phone."
    );
    text
}

fn fits(code: &[String], size: Option<(u16, u16)>) -> bool {
    let Some((width, height)) = size else {
        return false;
    };
    let needed = code.first().map_or(0, |line| line.chars().count());
    usize::from(width) >= needed && usize::from(height) >= code.len() + LINES_AROUND - 1
}

/// Two squares in each character, one above the other. The border is part of it.
pub fn draw(squares: &[Vec<bool>]) -> Vec<String> {
    let size = squares.len() + 2 * BORDER;
    let is_black = |row: usize, column: usize| {
        let row = row.checked_sub(BORDER).and_then(|row| squares.get(row));
        let square = row.zip(column.checked_sub(BORDER));
        square.and_then(|(row, column)| row.get(column)) == Some(&true)
    };
    let line = |row: usize| {
        let characters =
            (0..size).map(
                |column| match (is_black(row, column), is_black(row + 1, column)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                },
            );
        characters.collect()
    };
    (0..size).step_by(2).map(line).collect()
}

fn system() -> Failure {
    explain(WifiProblem::System)
}

fn explain(reason: WifiProblem) -> Failure {
    let code = match reason {
        WifiProblem::NoNetwork => NOT_PAIRED,
        WifiProblem::System => FAILED,
    };
    Failure::new(code, problem(reason))
}

/// Why no phone can be added, as a sentence or two.
pub fn problem(problem: WifiProblem) -> &'static str {
    match problem {
        WifiProblem::NoNetwork => {
            "this Mac isn't in a network that a phone could be in too. Connect it to Wi-Fi, or use a cable."
        }
        WifiProblem::System => {
            "macOS doesn't let freight listen for phones. Close some apps and try again."
        }
    }
}

/// Why a phone wasn't added, as a sentence or two.
pub fn why(reason: PairingFailure) -> &'static str {
    match reason {
        PairingFailure::Declined => "the phone wasn't added.",
        PairingFailure::DeclinedOnPhone => "the phone wasn't added, because someone said no on it.",
        PairingFailure::CodeSeen => {
            "the phone wasn't added, because two devices have used the same code. Try again, and let nobody else see the code."
        }
        PairingFailure::NotPrivate => {
            "the phone wasn't added, because another device could be listening in. Use another network, or a cable."
        }
        PairingFailure::TooLate => {
            "the time is over. Try again. If the phone couldn't find this Mac, the network may keep devices apart. Use another one, or a cable."
        }
        PairingFailure::NotSaved => {
            "the phone wasn't added, because it couldn't be saved on both sides. Is there free space?"
        }
        PairingFailure::Lost => "the phone wasn't added, because the connection broke. Try again.",
    }
}

#[cfg(test)]
mod tests;
