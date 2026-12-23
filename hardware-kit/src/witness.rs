// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finds out whether the sandbox is the reason that the sandboxed build couldn't use the
//! phone.
//!
//! The sandbox could hide the phone, or make it look locked or in use. The sandboxed
//! build can't tell that from a phone that is locked. So the build without the sandbox
//! tries too, then the sandboxed one again, and then this one again. Only if the same
//! phone works outside before and after it didn't work inside, that is a failure.

use std::time::Duration;

use tether_core::DeviceManager;

use crate::catalogue::{Q, TESTS};
use crate::code::Code;
use crate::phone::{Identity, NotOne, Which, find, try_to_use};
use crate::report::{Facts, Report};
use crate::verdict::Verdict;

/// How often each build tries, because a phone may need a moment after another app has let
/// go of it.
const TRIES: usize = 5;

const CONNECTED: &str = "connected";
const NOT_LISTED: &str = "macOS lists no phone";
const SEVERAL: &str = "several phones are connected";

/// Whether the phone can be used, or why not in words that are safe to publish.
type Usable = Result<(), String>;

/// Tries to connect and to read the storages. A locked phone allows only the first.
fn try_phone(which: &Which, wait: Duration) -> (Option<Identity>, Usable) {
    let mut last = (None, Err(NOT_LISTED.to_owned()));
    for _ in 0..TRIES {
        std::thread::sleep(wait);
        // A new one each time, as if the app were opened again.
        let manager = DeviceManager::new();
        last = match find(&manager, which) {
            Ok(phone) => {
                let result = try_to_use(&manager, &phone.id);
                futures_executor::block_on(manager.close(&phone.id));
                (
                    Some(phone),
                    result.map(drop).map_err(|code| code.to_string()),
                )
            }
            Err(NotOne::None) => (None, Err(NOT_LISTED.into())),
            Err(NotOne::Several) => (None, Err(SEVERAL.into())),
            Err(NotOne::Problem(code)) => (None, Err(code.to_string())),
        };
        if last.1.is_ok() {
            break;
        }
    }
    last
}

/// What the sandboxed build found out.
#[derive(Debug, PartialEq, Eq)]
struct Answer {
    /// Whether it really was in the sandbox.
    sandboxed: bool,
    usable: Usable,
}

/// The line that one build prints for the other.
pub fn answer(which: &Which, wait: Duration, sandboxed: Option<bool>) -> String {
    let (_, usable) = try_phone(which, wait);
    let sandbox = if sandboxed == Some(true) { "on" } else { "off" };
    let usable = usable.err().unwrap_or_else(|| CONNECTED.into());
    format!("sandbox {sandbox}: {usable}")
}

/// Reads that line. Its text gets into a report, so only known words are accepted.
fn read_answer(output: &str) -> Option<Answer> {
    let line = output.lines().last()?.strip_prefix("sandbox ")?;
    let (sandbox, text) = line.split_once(": ")?;
    let usable = match text {
        CONNECTED => Ok(()),
        NOT_LISTED | SEVERAL => Err(text.into()),
        text if Code::is_text_of_one(text) => Err(text.into()),
        _ => return None,
    };
    Some(Answer {
        sandboxed: sandbox == "on",
        usable,
    })
}

/// `inside` is `None` if the sandboxed build wasn't tried, and has `None` in it if that gave
/// no clear answer. `after` is the second try without the sandbox.
fn judge(before: &Usable, inside: Option<&Option<Answer>>, after: Option<&Usable>) -> Verdict {
    if let Err(reason) = before {
        return Verdict::not_decided(format!(
            "a build without the sandbox couldn't use the phone either: {reason}"
        ));
    }
    let reason = match inside {
        Some(Some(Answer {
            sandboxed: false, ..
        })) => return Verdict::not_decided("it isn't clear whether the sandbox was on"),
        Some(Some(Answer { usable: Ok(()), .. })) => {
            return Verdict::not_decided(
                "the sandboxed build could use the phone when it was tried again, so the tests have to \
                 be run again",
            );
        }
        Some(Some(Answer {
            usable: Err(reason),
            ..
        })) => reason,
        Some(None) | None => {
            return Verdict::not_decided("the sandboxed build gave no clear answer");
        }
    };
    match after {
        Some(Ok(())) => Verdict::failed(format!(
            "a build without the sandbox could use the phone, this one couldn't: {reason}"
        )),
        Some(Err(after)) => Verdict::not_decided(format!(
            "the sandboxed build couldn't use the phone ({reason}), but then the build without the \
             sandbox couldn't either: {after}"
        )),
        None => Verdict::not_decided("the build without the sandbox wasn't tried again"),
    }
}

/// Tries both builds and reports about test 1. `ask_sandboxed` returns what the sandboxed
/// build prints, and `say` tells the person what happens.
pub fn check(
    which: &Which,
    wait: Duration,
    facts: Facts,
    mut private: Vec<String>,
    ask_sandboxed: impl FnOnce() -> Option<String>,
    mut say: impl FnMut(&str),
) -> Report {
    say("Trying the phone without the sandbox. Leave it connected and unlocked.");
    let (phone, before) = try_phone(which, wait);
    let (inside, after) = if before.is_ok() {
        say("That works. Trying it with the sandbox again.");
        let inside = ask_sandboxed().as_deref().and_then(read_answer);
        let after = if matches!(&inside, Some(Answer { usable: Err(_), .. })) {
            say("That doesn't work. Trying it without the sandbox again, to be sure.");
            Some(try_phone(which, wait).1)
        } else {
            None
        };
        (Some(inside), after)
    } else {
        (None, None)
    };
    let verdict = judge(&before, inside.as_ref(), after.as_ref());
    say(&format!(
        "Can a sandboxed app use the phone? {}: {}.",
        verdict.outcome.text(),
        verdict.because
    ));

    let facts = Facts {
        model: phone.as_ref().map(|phone| phone.name.clone()),
        speed: phone.as_ref().and_then(|phone| phone.speed),
        // This is about the other build.
        sandboxed: inside
            .as_ref()
            .and_then(Option::as_ref)
            .map(|a| a.sandboxed),
        ..facts
    };
    private.extend(phone.and_then(|phone| phone.serial));
    // A build that knows virtual phones is never used for real results.
    let is_virtual = cfg!(feature = "virtual-phone") || *which != Which::Real;
    let mut report = Report::new(facts, is_virtual, private);
    let text = |usable: &Usable| usable.clone().err().unwrap_or_else(|| CONNECTED.into());
    report.measure(1, "Without the sandbox", text(&before));
    if let Some(inside) = &inside {
        let inside = inside.as_ref().map(|answer| text(&answer.usable));
        let inside = inside.unwrap_or_else(|| "no clear answer".into());
        report.measure(1, "In the sandbox, tried again", inside);
    }
    if let Some(after) = &after {
        report.measure(1, "Without the sandbox, tried again", text(after));
    }
    let copies = Verdict::not_decided("the sandboxed build never got to copy anything");
    report.conclude(Q::SandboxLists, verdict);
    report.conclude(Q::SandboxCopies, copies);
    for test in TESTS {
        let reason = Verdict::not_tested("this check only tries to connect");
        report.explain(test.number, reason);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verdict::Outcome;
    use crate::virtual_phone::VirtualWorld;

    const DENIED: &str = "sandbox on: not ready";

    /// Runs the check with a virtual phone. `inside` is what the sandboxed build prints.
    fn report(world: &mut VirtualWorld, inside: Option<&str>, unplugs: bool) -> Report {
        let which = world.which();
        let ask = || {
            if unplugs {
                world.unplug();
            }
            inside.map(Into::into)
        };
        let private = vec!["erika".into()];
        check(
            &which,
            Duration::ZERO,
            Facts::default(),
            private,
            ask,
            |_| {},
        )
    }

    #[test]
    fn only_a_phone_that_works_outside_before_and_after_blames_the_sandbox() {
        for (is_plugged_in, inside, unplugs, outcome, reason) in [
            (
                true,
                Some(DENIED),
                false,
                Outcome::Failed,
                "this one couldn't: not ready",
            ),
            (
                true,
                Some("sandbox on: macOS lists no phone"),
                false,
                Outcome::Failed,
                "this one couldn't: macOS lists no phone",
            ),
            // The phone was locked or missing all the time, or something happened to it.
            (
                false,
                Some(DENIED),
                false,
                Outcome::NotDecided,
                "couldn't use the phone either",
            ),
            (
                true,
                Some(DENIED),
                true,
                Outcome::NotDecided,
                "couldn't either",
            ),
            (
                true,
                Some("sandbox on: connected"),
                false,
                Outcome::NotDecided,
                "run again",
            ),
            (
                true,
                Some("sandbox off: not ready"),
                false,
                Outcome::NotDecided,
                "sandbox was on",
            ),
            (
                true,
                Some("Segmentation fault"),
                false,
                Outcome::NotDecided,
                "no clear answer",
            ),
            (true, None, false, Outcome::NotDecided, "no clear answer"),
        ] {
            let mut world = VirtualWorld::new().unwrap();
            if is_plugged_in {
                world.plug_in();
            }
            let report = report(&mut world, inside, unplugs);
            assert_eq!(report.outcome(Q::SandboxLists), outcome, "{reason}");
            assert_ne!(report.outcome(Q::SandboxCopies), Outcome::Passed);
            assert_eq!(report.outcome(Q::Lists), Outcome::NotTested);
            assert!(report.text().contains(reason), "{reason}");
        }
    }

    #[test]
    fn the_report_of_the_check_is_marked_and_has_nothing_private() {
        let mut world = VirtualWorld::new().unwrap();
        let serial = world.config.serial.clone();
        world.config.model = format!("{} erika {serial}", world.config.model);
        world.plug_in();
        let text = report(&mut world, Some(DENIED), false).text();
        assert!(text.contains("Virtual Kit Phone"));
        assert!(!text.contains("erika") && !text.contains(&serial));
        assert!(
            text.lines()
                .next()
                .unwrap()
                .contains(crate::report::VIRTUAL)
        );
        assert!(text.contains("| Failed (virtual phone) |"));
    }

    #[test]
    fn an_answer_with_unknown_words_is_not_used() {
        let answer = |text| read_answer(text).map(|answer| answer.usable);
        assert_eq!(answer("sandbox on: connected\n"), Some(Ok(())));
        let detail = Code::Other("the phone answered GeneralError".into()).to_string();
        let line = format!("sandbox on: {detail}");
        assert_eq!(answer(&line), Some(Err(detail)));
        for text in [
            "",
            "connected",
            "sandbox on: Erika",
            "sandbox on: other error (/Users/erika)",
        ] {
            assert_eq!(answer(text), None, "{text}");
        }
    }

    #[test]
    fn the_builds_understand_each_other() {
        let mut world = VirtualWorld::new().unwrap();
        let line = |world: &VirtualWorld| answer(&world.which(), Duration::ZERO, Some(true));
        let read = |line: &str| read_answer(line).unwrap().usable;
        assert_eq!(read(&line(&world)), Err(NOT_LISTED.into()));
        world.plug_in();
        assert_eq!(read(&line(&world)), Ok(()));
    }
}
