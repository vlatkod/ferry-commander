// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Names that say nothing.

use aws_lc_rs::rand::{SecureRandom, SystemRandom};

use crate::LinkError;

/// A name of 16 letters and digits that is announced in the network. It has nothing to do with
/// this Mac or its owner, so use a new one whenever somebody could follow the old one.
///
/// # Errors
///
/// Returns an error if the system has no random numbers.
pub fn random_name() -> Result<String, LinkError> {
    let mut bytes = [0; 8];
    fill(&mut bytes)?;
    Ok(format!("{:016x}", u64::from_be_bytes(bytes)))
}

/// A number for a phone that was just paired. It is always another one.
///
/// # Errors
///
/// Returns an error if the system has no random numbers.
pub fn random_number() -> Result<[u8; 16], LinkError> {
    let mut bytes = [0; 16];
    fill(&mut bytes)?;
    Ok(bytes)
}

fn fill(bytes: &mut [u8]) -> Result<(), LinkError> {
    let filled = SystemRandom::new().fill(bytes);
    filled.map_err(|_| LinkError::Encryption("no random numbers".into()))
}
