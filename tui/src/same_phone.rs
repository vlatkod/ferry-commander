// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether a phone over Wi-Fi is one that photos were imported from with a cable (SAME-1 to
//! SAME-9). Only its owner knows.

use std::fmt::Write;
use std::time::SystemTime;

use ferry_core::{DateTime, HistoryError, ImportHistory, KnownPhone, SamePhone, Session};

use crate::ask::{self, Person, Typed};
use crate::failure::{Failure, WRONG_USE};
use crate::{Terminal, name};

/// The value of `--same-phone`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Yes,
    No,
    /// The short ID of the phone with the cable.
    Id(String),
}

impl std::str::FromStr for Choice {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "yes" => Ok(Self::Yes),
            "no" => Ok(Self::No),
            id if id.len() == 4 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
                Ok(Self::Id(id.to_lowercase()))
            }
            _ => Err("write yes, no, or the ID of the phone"),
        }
    }
}

/// What was said about a phone.
pub enum Said {
    /// Save this.
    Answer(SamePhone),
    /// Nothing changes.
    Nothing,
}

/// What an option means. `yes` is enough if there is only one phone that it could be.
pub fn chosen(
    choice: &Choice,
    session: &Session,
    model: Option<&str>,
    history: &ImportHistory,
) -> Result<Result<Said, Failure>, HistoryError> {
    let Some(paired) = session.paired_id() else {
        return Ok(Ok(Said::Nothing));
    };
    if *choice == Choice::No {
        return Ok(Ok(Said::Answer(SamePhone::No)));
    }
    let known = history.known_phones(model)?;
    let answers = history.same_phones()?;
    let before = answers.iter().find(|(id, _)| id == paired);
    let phone = match choice {
        Choice::Id(id) => {
            let mut found = known.iter().filter(|phone| phone.id.short() == *id);
            let phone = found.next().filter(|_| found.next().is_none());
            let Some(phone) = phone else {
                return Ok(Err(which(
                    &known,
                    "No phone that this could be has that ID.",
                )));
            };
            phone
        }
        _ => match (&before, known.as_slice()) {
            // The same command can run again and again.
            (Some((_, SamePhone::Yes { .. })), _) | (_, []) => return Ok(Ok(Said::Nothing)),
            (_, [phone]) => phone,
            _ => return Ok(Err(which(&known, "It could be more than one phone."))),
        },
    };
    Ok(Ok(Said::Answer(yes(phone))))
}

fn yes(phone: &KnownPhone) -> SamePhone {
    SamePhone::Yes {
        cable: phone.id.clone(),
        model: phone.model.clone(),
    }
}

fn which(known: &[KnownPhone], what: &str) -> Failure {
    let mut text = format!("{what} Add --same-phone with one of these IDs, or --same-phone no:");
    for phone in known {
        // Writing to a string can't fail.
        let _ = write!(text, "\n  {}  {}", phone.id.short(), describe(phone));
    }
    text.push_str("\nNothing was copied.");
    // Every message begins with a small letter after "error: ".
    let start = text[..1].to_lowercase();
    text.replace_range(..1, &start);
    Failure::new(WRONG_USE, text)
}

/// For a script, which is never asked.
pub fn unanswered(known: &[KnownPhone]) -> Failure {
    match known {
        [phone] => Failure::new(
            WRONG_USE,
            format!(
                "you have imported photos from a {} with a cable. Is this the same phone? Add --same-phone yes or --same-phone no. The answer is remembered. Nothing was copied.",
                name(phone.model.as_deref())
            ),
        ),
        _ => which(
            known,
            "You have imported photos from phones like this one with a cable. Is it one of them?",
        ),
    }
}

/// Asks in the terminal. Nobody has to know the answer.
pub fn ask(
    person: &mut dyn Person,
    phone: &str,
    known: &[KnownPhone],
    terminal: &mut Terminal<'_>,
) -> Result<Said, Failure> {
    let keys = if let [one] = known {
        terminal.note(&format!(
            "You have imported photos with a cable from {}.\nIs “{phone}” the same phone? Then the photos that you already have aren't copied again.",
            describe(one)
        ));
        "[y] the same   [n] another phone   [Enter] not sure: "
    } else {
        terminal.note("You have imported photos with a cable from these phones:");
        for (index, one) in known.iter().enumerate() {
            terminal.note(&format!("  {}  {}", index + 1, describe(one)));
        }
        terminal.note(&format!(
            "Is “{phone}” one of them? Then the photos that you already have aren't copied again."
        ));
        "Type its number, or [n] none of them   [Enter] not sure: "
    };
    person.forget();
    loop {
        terminal.ask(keys);
        let line = match ask::line(person, &terminal.interrupt)? {
            Typed::Line(line) => line.to_lowercase(),
            Typed::Nothing | Typed::End => String::new(),
        };
        let number = line.parse::<usize>().ok();
        let numbered = number.and_then(|number| known.get(number.checked_sub(1)?));
        match (line.as_str(), known) {
            ("", _) => return Ok(Said::Nothing),
            ("n" | "no", _) => return Ok(Said::Answer(SamePhone::No)),
            ("y" | "yes", [one]) => return Ok(Said::Answer(yes(one))),
            (_, [_, _, ..]) if let Some(phone) = numbered => {
                return Ok(Said::Answer(yes(phone)));
            }
            _ => {}
        }
    }
}

/// The phone and when it was last used, to tell it from others.
pub fn describe(phone: &KnownPhone) -> String {
    let name = name(phone.model.as_deref());
    match (phone.last_import, &phone.newest_photo) {
        (Some(last), _) => format!("{name}, last on {}", day_of(last)),
        (None, Some(newest)) => format!("{name}, the newest photo is from {}", day(newest)),
        (None, None) => name,
    }
}

fn day_of(time: SystemTime) -> String {
    let time = jiff::Timestamp::try_from(time).unwrap_or_default();
    let day = jiff::tz::TimeZone::system().to_datetime(time);
    day.strftime("%b %-d, %Y").to_string()
}

fn day(date: &DateTime) -> String {
    let day = jiff::civil::Date::new(
        i16::try_from(date.year).unwrap_or_default(),
        i8::try_from(date.month).unwrap_or_default(),
        i8::try_from(date.day).unwrap_or_default(),
    );
    day.map_or_else(|_| "-".into(), |day| day.strftime("%b %-d, %Y").to_string())
}
