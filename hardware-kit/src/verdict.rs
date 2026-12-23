// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws conclusions from measurements. Nothing here talks to a phone.

use std::time::Duration;

use crate::code::Code;
use crate::stats::{as_seconds, median, range, spread};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    Passed,
    Failed,
    /// It was measured, but the result doesn't answer the question.
    NotDecided,
    /// The phone said that it can't do this.
    NotSupported,
    /// Nothing was measured.
    NotTested,
}

impl Outcome {
    pub fn text(self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Failed => "Failed",
            Self::NotDecided => "Not decided",
            Self::NotSupported => "Not supported by the phone",
            Self::NotTested => "Not tested",
        }
    }
}

/// An outcome with its reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub outcome: Outcome,
    pub because: String,
}

impl Verdict {
    pub fn new(outcome: Outcome, because: impl Into<String>) -> Self {
        Self {
            outcome,
            because: because.into(),
        }
    }

    pub fn passed(because: impl Into<String>) -> Self {
        Self::new(Outcome::Passed, because)
    }

    pub fn failed(because: impl Into<String>) -> Self {
        Self::new(Outcome::Failed, because)
    }

    pub fn not_decided(because: impl Into<String>) -> Self {
        Self::new(Outcome::NotDecided, because)
    }

    pub fn not_tested(because: impl Into<String>) -> Self {
        Self::new(Outcome::NotTested, because)
    }

    /// Something that has to work every time. `planned` is how often it was to be tried.
    pub fn every_time(results: &[Result<(), Code>], planned: usize) -> Self {
        let failures: Vec<_> = results.iter().filter_map(|r| r.as_ref().err()).collect();
        match failures.first() {
            Some(_) if failures.iter().all(|code| **code == Code::Unsupported) => {
                Self::new(Outcome::NotSupported, "the phone says it can't do this")
            }
            Some(first) => Self::failed(format!(
                "{} of {} failed, the first with \"{first}\"",
                failures.len(),
                results.len()
            )),
            None if results.is_empty() => Self::not_tested("it was never tried"),
            None if results.len() < planned => Self::not_decided(format!(
                "it worked {} times, but {planned} were planned",
                results.len()
            )),
            None => Self::passed(format!(
                "it worked {} times out of {planned}",
                results.len()
            )),
        }
    }
}

/// The fewest measurements that a limit is applied to.
const ENOUGH: usize = 3;

/// Whether something is fast enough.
pub fn within(times: &[Duration], limit: Duration) -> Verdict {
    let seconds = as_seconds(times);
    let (Some(median), Some((_, slowest))) = (median(&seconds), range(&seconds)) else {
        return Verdict::not_tested("nothing was measured");
    };
    let limit = limit.as_secs_f64();
    if times.len() < ENOUGH {
        return Verdict::not_decided(format!("there are only {} measurements", times.len()));
    }
    if slowest <= limit {
        Verdict::passed(format!(
            "the slowest took {slowest:.2} s, the limit is {limit} s"
        ))
    } else if median > limit {
        Verdict::failed(format!(
            "the middle value is {median:.2} s, the limit is {limit} s"
        ))
    } else {
        Verdict::not_decided(format!(
            "the middle value of {median:.2} s is within the limit of {limit} s, but the slowest took {slowest:.2} s"
        ))
    }
}

/// Whether something that could go wrong by chance went well often enough.
pub fn mostly(good: usize, all: usize) -> Verdict {
    let because = format!("{good} of {all} rounds were good");
    match all {
        0 => Verdict::not_tested("nothing was measured"),
        _ if all < ENOUGH => Verdict::not_decided(because),
        _ if good == all => Verdict::passed(because),
        _ if good * 2 < all => Verdict::failed(because),
        _ => Verdict::not_decided(because),
    }
}

/// How much slower a copy may become, as a part of its speed.
const SLOWDOWN: f64 = 0.10;

/// Whether requests slow down a copy, from its speeds in alternating rounds.
pub fn slowdown(alone: &[f64], disturbed: &[f64]) -> Verdict {
    let (Some(before), Some(after)) = (median(alone), median(disturbed)) else {
        return Verdict::not_tested("nothing was measured");
    };
    if alone.len() < ENOUGH || disturbed.len() < ENOUGH || before <= 0.0 {
        return Verdict::not_decided("there are too few rounds");
    }
    let drop = 1.0 - after / before;
    let chance = spread(alone).unwrap_or(f64::INFINITY);
    let because = format!(
        "the middle speed was {:.1}% lower with requests, and the rounds without them differ by {:.1}%",
        drop * 100.0,
        chance * 100.0
    );
    if drop >= SLOWDOWN && drop > chance {
        Verdict::failed(because)
    } else if drop < SLOWDOWN && chance <= SLOWDOWN {
        Verdict::passed(because)
    } else {
        Verdict::not_decided(because)
    }
}

/// How long a player would have to wait in all, if it starts once `start` pieces have
/// arrived. `arrivals` says when each piece had arrived, and each holds `piece` of the
/// video.
pub fn waiting(arrivals: &[Duration], start: usize, piece: Duration) -> Duration {
    let Some(first) = start.checked_sub(1).and_then(|last| arrivals.get(last)) else {
        return Duration::ZERO;
    };
    // When the piece that is played next is needed.
    let mut needed = *first + piece * u32::try_from(start).unwrap_or(u32::MAX);
    let mut waited = Duration::ZERO;
    for arrival in &arrivals[start..] {
        let late = arrival.saturating_sub(needed);
        waited += late;
        needed += late + piece;
    }
    waited
}

/// What could be seen of the phone after it was locked or unplugged during a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sign {
    /// Why the copy ended. `None` if it went on.
    pub copy: Option<Code>,
    /// What the phone answers to the next request. `None` if that worked.
    pub next: Option<Code>,
    /// Whether macOS still lists the phone. `None` if it doesn't say.
    pub listed: Option<bool>,
}

impl Sign {
    /// Whether an app could take one for the other. An unknown value could be anything.
    fn looks_like(&self, other: &Self) -> bool {
        let same_place = match (self.listed, other.listed) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        self.copy == other.copy && self.next == other.next && same_place
    }
}

impl std::fmt::Display for Sign {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.copy {
            Some(code) => write!(f, "the copy ended with \"{code}\"")?,
            None => f.write_str("the copy went on")?,
        }
        match &self.next {
            Some(code) => write!(f, ", then the phone answered \"{code}\"")?,
            None => f.write_str(", then the phone answered normally")?,
        }
        f.write_str(match self.listed {
            Some(true) => ", macOS still listed it",
            Some(false) => ", macOS no longer listed it",
            None => ", unknown whether macOS listed it",
        })
    }
}

/// Whether locking and unplugging can be told apart. Not verified on hardware: that the
/// three signs are what differs.
pub fn told_apart(locked: &[Sign], unplugged: &[Sign]) -> Verdict {
    if locked.is_empty() || unplugged.is_empty() {
        let missing = if locked.is_empty() {
            "locking"
        } else {
            "unplugging"
        };
        return Verdict::not_decided(format!("nothing was seen of {missing}"));
    }
    let same = locked
        .iter()
        .filter(|sign| unplugged.iter().any(|other| sign.looks_like(other)))
        .count();
    if same > 0 {
        return Verdict::failed(format!(
            "{same} of {} times, locking looked like unplugging",
            locked.len()
        ));
    }
    if locked
        .iter()
        .all(|sign| sign.copy.is_none() && sign.next.is_none())
    {
        return Verdict::passed("locking didn't disturb the copy at all");
    }
    Verdict::passed(format!("different each of {} times", locked.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(times: &[f64]) -> Vec<Duration> {
        times.iter().copied().map(Duration::from_secs_f64).collect()
    }

    #[test]
    fn a_limit_needs_enough_values_on_one_side() {
        let limit = Duration::from_secs(2);
        let cases: [(&[f64], Outcome); 6] = [
            (&[], Outcome::NotTested),
            (&[0.1, 0.1], Outcome::NotDecided),
            (&[0.1, 1.9, 2.0], Outcome::Passed),
            (&[0.1, 0.2, 2.1], Outcome::NotDecided),
            (&[0.1, 2.1, 2.2], Outcome::Failed),
            (&[9.0, 9.0], Outcome::NotDecided),
        ];
        for (times, outcome) in cases {
            assert_eq!(within(&seconds(times), limit).outcome, outcome, "{times:?}");
        }
    }

    #[test]
    fn a_slower_copy_is_only_blamed_on_requests_if_it_is_not_chance() {
        let cases: [(&[f64], &[f64], Outcome); 6] = [
            (&[40.0, 41.0, 40.0], &[39.0, 38.0, 39.0], Outcome::Passed),
            (&[40.0, 41.0, 40.0], &[30.0, 31.0, 30.0], Outcome::Failed),
            // The speed changes by itself as much as this.
            (
                &[40.0, 20.0, 42.0],
                &[30.0, 31.0, 30.0],
                Outcome::NotDecided,
            ),
            (
                &[40.0, 30.0, 42.0],
                &[40.0, 40.0, 40.0],
                Outcome::NotDecided,
            ),
            (&[40.0, 41.0], &[39.0, 38.0], Outcome::NotDecided),
            (&[], &[], Outcome::NotTested),
        ];
        for (alone, disturbed, outcome) in cases {
            assert_eq!(
                slowdown(alone, disturbed).outcome,
                outcome,
                "{alone:?} {disturbed:?}"
            );
        }
    }

    #[test]
    fn a_player_waits_only_for_pieces_that_come_too_late() {
        let second = Duration::from_secs(1);
        // Starts at 2 s with two pieces, so the third is needed at 4 s.
        let wait = |times: &[f64]| waiting(&seconds(times), 2, second).as_secs_f64();
        assert!(wait(&[1.0, 2.0, 4.0, 5.0]) < 1e-9);
        assert!((wait(&[1.0, 2.0, 4.5, 5.5]) - 0.5).abs() < 1e-9);
        assert!((wait(&[1.0, 2.0, 4.5, 6.5]) - 1.5).abs() < 1e-9);
        assert!(wait(&[1.0]) < 1e-9);
    }

    #[test]
    fn success_needs_every_planned_try() {
        let outcome = |results: &[Result<(), Code>]| Verdict::every_time(results, 3).outcome;
        assert_eq!(outcome(&[]), Outcome::NotTested);
        assert_eq!(outcome(&[Ok(()), Ok(())]), Outcome::NotDecided);
        assert_eq!(outcome(&[Ok(()), Ok(()), Ok(())]), Outcome::Passed);
        assert_eq!(outcome(&[Ok(()), Err(Code::Gone), Ok(())]), Outcome::Failed);
        assert_eq!(outcome(&[Err(Code::Unsupported)]), Outcome::NotSupported);
        let mixed = [Err(Code::Unsupported), Err(Code::Gone)];
        assert_eq!(outcome(&mixed), Outcome::Failed);
    }

    #[test]
    fn locking_must_never_look_like_unplugging() {
        let sign = |copy, next, listed| Sign { copy, next, listed };
        let unplugged = [sign(Some(Code::Gone), Some(Code::Gone), Some(false))];
        let outcome = |locked: Sign| told_apart(&[locked], &unplugged).outcome;
        assert_eq!(outcome(sign(None, None, Some(true))), Outcome::Passed);
        let listed = sign(Some(Code::Gone), Some(Code::Gone), Some(true));
        assert_eq!(outcome(listed), Outcome::Passed);
        let unknown = sign(Some(Code::Gone), Some(Code::Gone), None);
        assert_eq!(outcome(unknown), Outcome::Failed);
        assert_eq!(outcome(unplugged[0].clone()), Outcome::Failed);
        assert_eq!(told_apart(&[], &unplugged).outcome, Outcome::NotDecided);
    }

    #[test]
    fn a_few_bad_rounds_decide_nothing() {
        use Outcome::{Failed, NotDecided, NotTested, Passed};
        let outcomes = [(0, 0), (2, 2), (3, 3), (2, 3), (1, 3)].map(|(g, a)| mostly(g, a).outcome);
        assert_eq!(
            outcomes,
            [NotTested, NotDecided, Passed, NotDecided, Failed]
        );
    }
}
