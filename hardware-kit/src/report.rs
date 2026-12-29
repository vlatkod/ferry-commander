// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The report. It keeps what was measured apart from what was concluded.
//!
//! Reports are published, so nothing private may get in. They are only made of fixed
//! text, numbers, [`Code`](crate::code::Code)s and the few facts in [`Facts`]. As a
//! second protection, [`Report::text`] removes everything in [`Report::private`].

use std::collections::HashMap;
use std::fmt::Write;

use crate::catalogue::{Q, TESTS, Test};
use crate::verdict::{Outcome, Verdict};

/// Marks everything that didn't come from a real phone.
pub const VIRTUAL: &str = "VIRTUAL PHONE";

/// What is known about the phone, the cable and the Mac. `None` is unknown.
#[derive(Debug, Default)]
pub struct Facts {
    pub maker: Option<String>,
    pub model: Option<String>,
    pub android: Option<String>,
    pub cable: Option<String>,
    pub speed: Option<&'static str>,
    pub macos: Option<String>,
    pub chip: Option<String>,
    /// Whether the App Sandbox is on. `None` if that isn't clear.
    pub sandboxed: Option<bool>,
    /// The size of the large test file, which can be smaller than the tests describe.
    pub big_file: u64,
}

#[derive(Debug, Default)]
pub struct Report {
    pub facts: Facts,
    /// The phone is not a real one.
    pub is_virtual: bool,
    pub ended_early: bool,
    /// Texts that must not be in the report, such as the serial number.
    pub private: Vec<String>,
    measured: Vec<(u8, String, String)>,
    verdicts: HashMap<Q, Verdict>,
    /// Why the rest of a test has no results.
    reasons: HashMap<u8, Verdict>,
}

impl Report {
    pub fn new(facts: Facts, is_virtual: bool, private: Vec<String>) -> Self {
        Self {
            facts,
            is_virtual,
            private,
            ..Self::default()
        }
    }

    /// Notes a measurement.
    pub fn measure(&mut self, test: u8, what: impl Into<String>, value: impl Into<String>) {
        self.measured.push((test, what.into(), value.into()));
    }

    /// Answers a question. The first answer counts.
    pub fn conclude(&mut self, question: Q, verdict: Verdict) {
        self.verdicts.entry(question).or_insert(verdict);
    }

    /// The answer to a question, if there is one.
    pub fn answer(&self, question: Q) -> Option<Verdict> {
        self.verdicts.get(&question).cloned()
    }

    /// Says why the questions of a test that have no answer have none.
    pub fn explain(&mut self, test: u8, reason: Verdict) {
        self.reasons.entry(test).or_insert(reason);
    }

    pub fn verdict(&self, test: &Test, question: Q) -> Verdict {
        self.verdicts
            .get(&question)
            .or_else(|| self.reasons.get(&test.number))
            .cloned()
            .unwrap_or_else(|| Verdict::not_tested("the test wasn't run"))
    }

    /// The outcome of a question, for the tests of the kit.
    #[cfg(test)]
    pub fn outcome(&self, question: Q) -> Outcome {
        let test = TESTS
            .iter()
            .find(|test| test.questions.iter().any(|q| q.id == question))
            .unwrap();
        self.verdict(test, question).outcome
    }

    /// The whole report in Markdown.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mark = if self.is_virtual {
            format!(" ({VIRTUAL}, NOT A REAL RESULT)")
        } else {
            String::new()
        };
        let _ = writeln!(out, "# Freight Commander hardware test{mark}\n");
        if self.ended_early {
            out.push_str("This run was ended early, so parts are missing.\n\n");
        }
        self.write_facts(&mut out);
        self.write_results(&mut out, &mark);
        self.write_measurements(&mut out, &mark);
        if self.is_virtual {
            let _ = writeln!(
                out,
                "{VIRTUAL}: these results say nothing about real phones."
            );
        }
        remove(&out, &self.private)
    }

    fn write_facts(&self, out: &mut String) {
        let facts = &self.facts;
        let known = |fact: &Option<String>| cell(fact.as_deref().unwrap_or("unknown"));
        let phone = match (&facts.maker, &facts.model) {
            (Some(maker), Some(model)) => format!("{} {}", cell(maker), cell(model)),
            _ => known(&facts.model),
        };
        let phone = if self.is_virtual {
            format!("{VIRTUAL}: {phone}")
        } else {
            phone
        };
        let _ = write!(
            out,
            "| | |\n|---|---|\n| Phone | {phone} |\n| Android | {} |\n| Cable | {} |\n\
             | Connection speed | {} |\n| macOS | {} |\n| Chip | {} |\n| App Sandbox | {} |\n\
             | Large test file | {:.1} MB |\n| Kit version | {} |\n\n",
            known(&facts.android),
            known(&facts.cable),
            facts.speed.unwrap_or("unknown"),
            known(&facts.macos),
            known(&facts.chip),
            match facts.sandboxed {
                Some(true) => "on",
                Some(false) => "off",
                None => "not clear",
            },
            crate::stats::megabytes(facts.big_file),
            env!("CARGO_PKG_VERSION"),
        );
    }

    fn write_results(&self, out: &mut String, mark: &str) {
        let _ = write!(
            out,
            "## Conclusions{mark}\n\n| Test | Question | Result | Why |\n|---|---|---|---|\n"
        );
        for test in TESTS {
            for question in test.questions {
                let Verdict { outcome, because } = self.verdict(test, question.id);
                let _ = writeln!(
                    out,
                    "| {}. {} | {} | {}{} | {} |",
                    test.number,
                    test.title,
                    question.text,
                    outcome.text(),
                    if self.is_virtual {
                        " (virtual phone)"
                    } else {
                        ""
                    },
                    cell(&because)
                );
            }
        }
        out.push('\n');
    }

    fn write_measurements(&self, out: &mut String, mark: &str) {
        let _ = write!(
            out,
            "## Measurements{mark}\n\nValues are in the order in which they were measured.\n\n"
        );
        for test in TESTS {
            let mut measured = self
                .measured
                .iter()
                .filter(|m| m.0 == test.number)
                .peekable();
            if measured.peek().is_none() {
                continue;
            }
            let _ = writeln!(out, "### {}. {}{mark}\n", test.number, test.title);
            for (_, what, value) in measured {
                let _ = writeln!(out, "- {}: {}", cell(what), cell(value));
            }
            out.push('\n');
        }
    }

    /// The conclusions in a few lines, for the screen.
    pub fn summary(&self) -> String {
        let all = || {
            TESTS.iter().flat_map(|test| {
                let verdict = |q: &crate::catalogue::Question| self.verdict(test, q.id).outcome;
                test.questions.iter().map(verdict)
            })
        };
        [
            Outcome::Passed,
            Outcome::Failed,
            Outcome::NotDecided,
            Outcome::NotSupported,
            Outcome::NotTested,
        ]
        .map(|outcome| {
            let count = all().filter(|other| *other == outcome).count();
            format!("{}: {count}", outcome.text())
        })
        .join(", ")
    }
}

/// Text from the phone could contain anything. Only plain characters stay, so it can
/// neither end a table cell nor act as Markdown, a link or a command.
fn cell(text: &str) -> String {
    text.chars()
        .take(300)
        .map(|c| match c {
            '|' | '<' | '>' | '`' | '[' | ']' | '*' | '_' | '\\' | '@' | '#' => ' ',
            c if c.is_ascii_graphic() || c == ' ' => c,
            _ => '?',
        })
        .collect()
}

/// Replaces whole words. Very short ones would only make holes in ordinary text.
fn remove(text: &str, private: &[String]) -> String {
    let mut text = text.to_owned();
    for secret in private.iter().filter(|secret| secret.len() >= 3) {
        // As it looks after `cell`.
        for secret in [secret.clone(), cell(secret)] {
            let mut out = String::with_capacity(text.len());
            let mut rest = text.as_str();
            let lower = |text: &str| text.to_ascii_lowercase();
            while let Some(at) = lower(rest).find(&lower(&secret)) {
                let (before, found) = rest.split_at(at);
                let after = &found[secret.len()..];
                let is_word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                out.push_str(before);
                if is_word(before.chars().next_back()) || is_word(after.chars().next()) {
                    out.push_str(&found[..secret.len()]);
                } else {
                    out.push_str("(removed)");
                }
                rest = after;
            }
            out.push_str(rest);
            text = out;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_question_is_answered_even_if_nothing_was_done() {
        let mut report = Report::default();
        report.explain(3, Verdict::not_tested("you skipped it"));
        let text = report.text();
        let questions = TESTS.iter().map(|test| test.questions.len()).sum::<usize>();
        assert_eq!(text.matches("| Not tested |").count(), questions);
        assert_eq!(text.matches("you skipped it").count(), 2);
    }

    #[test]
    fn the_first_answer_counts() {
        let mut report = Report::default();
        report.conclude(Q::Lists, Verdict::failed("a"));
        report.conclude(Q::Lists, Verdict::passed("b"));
        report.explain(0, Verdict::not_tested("c"));
        assert_eq!(report.outcome(Q::Lists), Outcome::Failed);
        assert_eq!(report.outcome(Q::Copies), Outcome::NotTested);
    }

    #[test]
    fn a_virtual_phone_is_marked_in_every_part() {
        let mut report = Report {
            is_virtual: true,
            ..Report::default()
        };
        report.measure(0, "speed", "1 MB/s");
        report.conclude(Q::Lists, Verdict::passed("it worked"));
        for line in report.text().lines() {
            let is_mark = line.contains(VIRTUAL) || line.contains("(virtual phone)");
            let is_result = line.starts_with('#')
                || line.starts_with("| Phone")
                || Outcome::Passed.text() == line
                || (line.starts_with("| ") && line.contains(" | Passed"));
            assert!(is_mark || !is_result, "{line}");
        }
        report.is_virtual = false;
        assert!(!report.text().to_lowercase().contains("virtual"));
    }

    #[test]
    fn private_words_are_removed_wherever_they_are() {
        let private = ["R58N12".to_owned(), "anna_b".into(), "ab".into()];
        let mut report = Report {
            private: private.to_vec(),
            ..Report::default()
        };
        report.facts.model = Some("Pixel r58n12".into());
        report.measure(0, "for anna_b", "ab R58N12x");
        let text = report.text();
        assert!(text.contains("Pixel (removed)"));
        assert!(text.contains("for (removed): ab R58N12x"));
    }

    #[test]
    fn text_from_the_phone_stays_in_its_cell() {
        assert_eq!(cell("a|b\n[x](y)\u{1b}\u{202e}"), "a b? x (y)??");
    }
}
