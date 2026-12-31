// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Two devices get to know each other. The rules, and why they are safe, are in
//! `docs/connection-security.md`, and the messages in `docs/wifi-messages.md`.
//!
//! 1. The person opens the screen on the Mac: [`MacPairing::open`].
//! 2. The phone scans the code or gets the address, asks its person, and connects:
//!    [`PhonePairing::connect`].
//! 3. The Mac answers with [`MacPairing::meet`]. Both have a [`Question`] now and show its digits.
//! 4. Both persons press a button, which calls the [`Answerer`]. Meanwhile, [`Question::wait`]
//!    returns once it is decided.

mod code;
mod mac;
mod phone;
#[cfg(test)]
mod tests;
mod words;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::digest::{Context, SHA256};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};

pub use code::Code;
pub use mac::{MacPairing, Offer};
pub use phone::{PhonePairing, Way};
pub use words::{Refusal, clean as clean_name};
use words::{Side, Word};

use crate::{Devices, Fingerprint, LinkError, Sender, Stranger};

/// After so many failed attempts, a person has to start again.
const MAX_FAILURES: u8 = 3;
/// How long the next message can take if no person has to do anything for it.
const SOON: Duration = Duration::from_secs(10);
/// How long the two persons have for comparing.
const COMPARING: Duration = Duration::from_mins(2);
/// The longest time of an attempt, also if a device sleeps meanwhile.
const LONGEST: Duration = Duration::from_mins(3);

type Clock = Arc<dyn Fn() -> Duration + Send + Sync>;

/// Why the devices don't know each other now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairingError {
    /// The other side said no.
    #[error("the other device refused: {0:?}")]
    Refused(Refusal),
    /// This side said no.
    #[error("refused: {0:?}")]
    Declined(Refusal),
    /// Somebody else has used the same code, so nobody gets in with it.
    #[error("the code was used by two devices")]
    CodeSeen,
    /// An attempt is running, so nothing new is shown.
    #[error("an attempt is running")]
    Running,
    /// The random numbers don't fit together. Somebody may be in the middle.
    #[error("the connection may not be private")]
    NotPrivate,
    /// Too many attempts have failed. A person has to start again.
    #[error("too many attempts have failed")]
    TooMany,
    /// The system has no random numbers.
    #[error("no random numbers")]
    NoRandom,
    /// The connection has ended.
    #[error(transparent)]
    Link(#[from] LinkError),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn random() -> Result<[u8; 16], PairingError> {
    let mut bytes = [0; 16];
    let filled = SystemRandom::new().fill(&mut bytes);
    filled.map_err(|_| PairingError::NoRandom)?;
    Ok(bytes)
}

/// Six digits that both persons compare.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Digits(u32);

impl fmt::Display for Digits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:06}", self.0)
    }
}

impl fmt::Debug for Digits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Digits(…)")
    }
}

/// How both sides have found each other. A part of what is compared, so that nobody can turn one
/// into the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Code = 1,
    Address = 2,
}

/// What commitment and digits belong to. Every field has a fixed length, so that no two
/// different attempts can have the same bytes.
struct Attempt {
    version: u16,
    kind: Kind,
    mac: Fingerprint,
    phone: Fingerprint,
    binding: [u8; 32],
}

const COMMITMENT: &[u8; 32] = b"Freight Commander, commitment v1";
const DIGITS: &[u8; 32] = b"Freight Commander, six digits v1";

impl Attempt {
    fn hash(&self, label: &[u8; 32], numbers: &[&[u8; 16]]) -> [u8; 32] {
        let mut hash = Context::new(&SHA256);
        hash.update(label);
        hash.update(&self.version.to_be_bytes());
        hash.update(&[self.kind as u8]);
        hash.update(self.mac.as_bytes());
        hash.update(self.phone.as_bytes());
        hash.update(&self.binding);
        for number in numbers {
            hash.update(*number);
        }
        let mut result = [0; 32];
        result.copy_from_slice(hash.finish().as_ref());
        result
    }

    /// Binds the Mac to its number before it knows that of the phone. Without it, somebody in the
    /// middle could try numbers until the digits are equal.
    fn commitment(&self, mac: &[u8; 16]) -> [u8; 32] {
        self.hash(COMMITMENT, &[mac])
    }

    fn digits(&self, mac: &[u8; 16], phone: &[u8; 16]) -> Digits {
        let [a, b, c, d, ..] = self.hash(DIGITS, &[mac, phone]);
        Digits(u32::from_be_bytes([a, b, c, d]) % 1_000_000)
    }
}

/// Ends the connection and says why.
pub(crate) fn refuse(stranger: &Stranger, why: Refusal) {
    no(&stranger.sender(), Side::Mac, why);
}

fn no(sender: &Sender, side: Side, why: Refusal) {
    // The other side may be gone already.
    sender.end_with(&Word::No(why).encode(side));
}

fn hear(stranger: &mut Stranger, from: Side) -> Result<Word, PairingError> {
    let word = Word::decode(from, &stranger.receive()?).map_err(LinkError::Format)?;
    match word {
        Word::No(why) => Err(PairingError::Refused(why)),
        word => Ok(word),
    }
}

/// The other side broke the rules.
fn out_of_order() -> PairingError {
    LinkError::Format(ferry_messages::FormatError::OutOfOrder).into()
}

/// The Mac's half of the exchange of numbers, after the phone has said how it wants to pair.
fn exchange_on_mac(stranger: &mut Stranger, attempt: &Attempt) -> Result<Digits, PairingError> {
    let own = random()?;
    let commitment = attempt.commitment(&own);
    stranger.send(&Word::Commit(commitment).encode(Side::Mac))?;
    let Word::Number(other) = hear(stranger, Side::Phone)? else {
        return Err(out_of_order());
    };
    stranger.send(&Word::Number(own).encode(Side::Mac))?;
    Ok(attempt.digits(&own, &other))
}

/// Sets `has_begun` right before the phone gives its number away. From then on, the other side
/// could know whether the digits will be equal. So however it ends, the attempt counts.
fn exchange_on_phone(
    stranger: &mut Stranger,
    attempt: &Attempt,
    has_begun: &AtomicBool,
) -> Result<Digits, PairingError> {
    let Word::Commit(commitment) = hear(stranger, Side::Mac)? else {
        return Err(out_of_order());
    };
    let own = random()?;
    has_begun.store(true, Ordering::SeqCst);
    stranger.send(&Word::Number(own).encode(Side::Phone))?;
    let Word::Number(other) = hear(stranger, Side::Mac)? else {
        return Err(out_of_order());
    };
    verify_slices_are_equal(&attempt.commitment(&other), &commitment)
        .map_err(|_| PairingError::NotPrivate)?;
    Ok(attempt.digits(&other, &own))
}

/// Counts an attempt as failed unless it succeeds.
trait Referee: Send {
    /// Whether this attempt is still the one that counts. After that, only removing the device
    /// can stop it.
    fn decide(&mut self) -> Result<(), PairingError>;

    /// The device is stored, so it is known from now on. Returns `false` if the person has
    /// removed it since [`decide`](Self::decide).
    fn add(&mut self, device: Fingerprint) -> bool;

    /// If this side has ended the attempt itself, that is the reason, and not what came of it.
    /// Only before it is decided.
    fn why(&self, error: PairingError) -> PairingError;
}

/// Both sides have exchanged their numbers. Now the persons compare the digits.
///
/// If this is dropped, the attempt has failed.
pub struct Question {
    digits: Digits,
    stranger: Stranger,
    said: Arc<Said>,
    devices: Devices,
    referee: Box<dyn Referee>,
}

struct Said {
    sender: Sender,
    side: Side,
    name: String,
    answers: Mutex<Answers>,
}

#[derive(Default)]
struct Answers {
    own: Option<bool>,
    other: bool,
}

impl Said {
    fn say(&self, word: &Word) -> Result<(), LinkError> {
        self.sender.send(&word.encode(self.side))
    }

    /// Once both have confirmed, and not before, the other side may know the name.
    fn say_name(&self, answers: &Answers) -> Result<(), LinkError> {
        if answers.own == Some(true) && answers.other {
            self.say(&Word::Name(words::shorten(&self.name)))?;
        }
        Ok(())
    }
}

/// Another device that is known now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    /// How to recognise it.
    pub device: Fingerprint,
    /// How it calls itself, without characters that can't be seen. Empty if nothing is left. It
    /// can claim anything, so never use it to recognise a device.
    pub name: String,
    /// Whether the other side has said that it saved this one too. If not, the connection was
    /// lost at the last moment. Then the phone may have to pair again.
    pub is_confirmed: bool,
}

impl Question {
    /// What both screens show.
    #[must_use]
    pub fn digits(&self) -> Digits {
        self.digits
    }

    /// For the buttons.
    #[must_use]
    pub fn answerer(&self) -> Answerer {
        Answerer(Arc::clone(&self.said))
    }

    /// Waits until both persons have answered, for two minutes at most. If both have confirmed,
    /// `save` stores the other device for ever and returns whether that worked. After that it is
    /// known, and can connect.
    ///
    /// If the other side then says that it couldn't save this one, `undo` has to delete what
    /// `save` has stored. That doesn't happen to a device that was known before.
    ///
    /// # Errors
    ///
    /// Returns an error if one of them said no, or the connection has ended. Then the other
    /// device isn't known, unless it was before.
    pub fn wait(
        mut self,
        save: impl FnOnce(&Paired) -> bool,
        undo: impl FnOnce(&Paired),
    ) -> Result<Paired, PairingError> {
        let result = self.decided(save, undo);
        let has_declined = lock(&self.said.answers).own == Some(false);
        match result {
            Err(_) if has_declined => Err(PairingError::Declined(Refusal::Declined)),
            result => result,
        }
    }

    /// Returns the name of the other side after both persons have confirmed.
    fn confirmed(&mut self) -> Result<String, PairingError> {
        let other_side = self.said.side.other();
        self.stranger.limit(COMPARING);
        loop {
            match hear(&mut self.stranger, other_side)? {
                Word::Equal => {
                    let mut answers = lock(&self.said.answers);
                    if answers.other {
                        return Err(out_of_order());
                    }
                    answers.other = true;
                    self.said.say_name(&answers)?;
                }
                Word::Name(name) => {
                    let answers = lock(&self.said.answers);
                    if answers.own == Some(true) && answers.other {
                        return Ok(name);
                    }
                    return Err(out_of_order());
                }
                _ => return Err(out_of_order()),
            }
        }
    }

    fn decided(
        &mut self,
        save: impl FnOnce(&Paired) -> bool,
        undo: impl FnOnce(&Paired),
    ) -> Result<Paired, PairingError> {
        let name = self.confirmed().map_err(|error| self.referee.why(error))?;
        if let Err(error) = self.referee.decide() {
            if let PairingError::Declined(why) = &error {
                no(&self.said.sender, self.said.side, *why);
            }
            return Err(error);
        }
        let mut paired = Paired {
            device: self.stranger.device,
            name: words::clean(&name),
            is_confirmed: false,
        };
        let was_known = self.devices.is_known(&paired.device);
        if !save(&paired) {
            no(&self.said.sender, self.said.side, Refusal::NotSaved);
            return Err(PairingError::Declined(Refusal::NotSaved));
        }
        if !self.referee.add(paired.device) {
            undo(&paired);
            no(&self.said.sender, self.said.side, Refusal::Declined);
            return Err(PairingError::Declined(Refusal::Declined));
        }
        self.stranger.limit(SOON);
        let is_said = self.said.say(&Word::Saved);
        // Both persons have confirmed, so this side is done, even if the other one is gone now.
        // Only if it says that it hasn't saved this one, nothing should stay.
        match is_said.map(|()| hear(&mut self.stranger, self.said.side.other())) {
            Ok(Err(PairingError::Refused(why))) => {
                if !was_known {
                    self.devices.remove(&paired.device);
                    undo(&paired);
                }
                return Err(PairingError::Refused(why));
            }
            answer => paired.is_confirmed = answer == Ok(Ok(Word::Saved)),
        }
        self.said.sender.end();
        Ok(paired)
    }
}

impl fmt::Debug for Question {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Question")
    }
}

/// Answers a [`Question`], from any thread. Only the first answer counts.
#[derive(Clone)]
pub struct Answerer(Arc<Said>);

impl Answerer {
    /// The person says that both screens show the same digits.
    pub fn equal(&self) {
        let mut answers = lock(&self.0.answers);
        if answers.own.is_some() {
            return;
        }
        answers.own = Some(true);
        // If the connection is gone, `wait` finds out.
        let _ = self
            .0
            .say(&Word::Equal)
            .and_then(|()| self.0.say_name(&answers));
    }

    /// The person says that they are different, or doesn't want to pair.
    pub fn decline(&self) {
        let mut answers = lock(&self.0.answers);
        if answers.own.is_some() {
            return;
        }
        answers.own = Some(false);
        // `wait` returns once the other side has hung up.
        no(&self.0.sender, self.0.side, Refusal::Declined);
    }
}
