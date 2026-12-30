// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The encrypted connection between Freight Commander on a Mac and on a phone. Which rules it
//! follows, and why, is in `docs/connection-security.md`.
//!
//! The Mac opens a [`Door`], and the phone calls [`connect`] or [`connect_to_pair`]. Both get a
//! [`Link`] only if both sides know each other. Whoever isn't known is a [`Stranger`], which can
//! exchange nothing but the short messages for pairing.

mod devices;
mod door;
mod key;
// Android keeps the key in its Keystore, where not even the app can read it.
#[cfg(not(target_os = "android"))]
mod key_file;
mod link;
#[cfg(test)]
mod tests;
mod tls;

use std::io;

use ferry_messages::FormatError;

pub use devices::Devices;
pub use door::{Door, Limits, Met, TooMany, Visitor};
pub use key::{Fingerprint, KeyError, KeyStore, PrivateKey, PublicKey, SoftwareKey};
#[cfg(not(target_os = "android"))]
pub use key_file::KeyFile;
pub use link::{Link, Receiver, Sender, Stranger, connect, connect_to_pair};
pub use tls::WhichMac;

/// Why there is no connection any more, or none at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    /// One side doesn't know the other one, or the other side couldn't prove its key. Never try
    /// again without asking the person.
    #[error("the devices don't know each other")]
    NotRecognised,
    /// This side is too old for the other one.
    #[error("this app needs an update")]
    UpdateThis,
    /// The other side is too old for this one.
    #[error("the app on the other device needs an update")]
    UpdateOther,
    /// The other side has ended the connection properly.
    #[error("the other device has ended the connection")]
    Ended,
    /// This side has ended the connection, or the device was removed.
    #[error("the connection was closed")]
    Closed,
    /// It was cut off, or nothing came for too long.
    #[error("the connection was lost")]
    Lost,
    /// The other side sent something that isn't allowed.
    #[error("the other device doesn't follow the rules: {0}")]
    Format(#[from] FormatError),
    /// The encryption failed. The text is only for the developers.
    #[error("the encryption failed: {0}")]
    Encryption(String),
    /// The own key can't be used.
    #[error(transparent)]
    Key(#[from] KeyError),
}

impl From<rustls::Error> for LinkError {
    fn from(error: rustls::Error) -> Self {
        use rustls::{AlertDescription, CertificateError, Error};
        match error {
            Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure | CertificateError::BadSignature,
            )
            | Error::NoCertificatesPresented
            | Error::AlertReceived(
                AlertDescription::AccessDenied
                | AlertDescription::DecryptError
                | AlertDescription::CertificateRequired,
            ) => Self::NotRecognised,
            other => Self::Encryption(other.to_string()),
        }
    }
}

impl From<io::Error> for LinkError {
    fn from(error: io::Error) -> Self {
        // rustls hides its own errors in these.
        match error.downcast::<rustls::Error>() {
            Ok(error) => error.into(),
            Err(_) => Self::Lost,
        }
    }
}
