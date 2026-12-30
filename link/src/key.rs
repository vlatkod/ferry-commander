// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The key that an installation has for itself, and how others recognise it.

use std::fmt;
use std::io;
use std::sync::Arc;

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair,
    UnparsedPublicKey,
};
use zeroize::Zeroizing;

/// What comes before the 64 bytes of every public key of this kind: ECDSA with P-256, not
/// compressed.
const START: [u8; 27] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04,
];

/// A public key of an installation. Only one kind is possible: ECDSA with P-256.
#[derive(Clone, PartialEq, Eq)]
pub struct PublicKey([u8; Self::LENGTH]);

impl PublicKey {
    const LENGTH: usize = 91;

    /// Reads a key in the form in which TLS sends it, as `SubjectPublicKeyInfo`. Android's
    /// `PublicKey.getEncoded()` has the same form. Returns `None` for all other kinds of keys.
    #[must_use]
    pub fn from_info(info: &[u8]) -> Option<Self> {
        let info: [u8; Self::LENGTH] = info.try_into().ok()?;
        info.starts_with(&START).then_some(Self(info))
    }

    /// The key in the form in which TLS sends it.
    #[must_use]
    pub fn as_info(&self) -> &[u8] {
        &self.0
    }

    /// How others recognise this key.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let hash = digest(&SHA256, &self.0);
        let mut fingerprint = [0; Fingerprint::LENGTH];
        fingerprint.copy_from_slice(hash.as_ref());
        Fingerprint(fingerprint)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({:?})", self.fingerprint())
    }
}

/// The SHA-256 of a [`PublicKey`]. It isn't a secret, but it always means the same device, so it
/// doesn't belong into a log. That is why it isn't shown by [`Debug`](fmt::Debug).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint([u8; Self::LENGTH]);

impl Fingerprint {
    /// The number of bytes.
    pub const LENGTH: usize = 32;

    /// A fingerprint that was stored before.
    #[must_use]
    pub fn new(bytes: [u8; Self::LENGTH]) -> Self {
        Self(bytes)
    }

    /// The bytes, to store them.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; Self::LENGTH] {
        &self.0
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fingerprint(…)")
    }
}

/// The private key of this installation. On Android it never leaves the Keystore, so this only
/// asks it for signatures.
pub trait PrivateKey: Send + Sync {
    /// The public key that belongs to it.
    fn public_key(&self) -> PublicKey;

    /// Signs the message with ECDSA and SHA-256. The message isn't hashed yet. Returns the
    /// signature in ASN.1, as Android's `SHA256withECDSA` does.
    ///
    /// # Errors
    ///
    /// Returns an error if the key can't be used now.
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError>;
}

/// Signs something once and checks the signature. The Secure Enclave of a Mac opens a damaged key
/// without a word and refuses only to use it. So call this before the key is relied on, for
/// example when the app starts to look for phones.
///
/// # Errors
///
/// Returns [`KeyError::Damaged`] if the signature doesn't belong to the public key, or the error
/// of the key itself.
pub fn check_key(key: &dyn PrivateKey) -> Result<(), KeyError> {
    let message = b"Freight Commander, check of the own key";
    let signature = key.sign(message)?;
    let public = key.public_key();
    // The point is what follows the kind of the key. It begins with the last byte of `START`.
    let point = &public.as_info()[START.len() - 1..];
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
        .verify(message, &signature)
        .map_err(|_| KeyError::Damaged)
}

/// Why the own key can't be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// Others can read the file, or it belongs to somebody else. The key may not be secret any
    /// more.
    #[error("other users of this computer can read the key of this app")]
    NotSecret,
    /// There is something, but it isn't a key of this app.
    #[error("the key of this app is damaged")]
    Damaged,
    /// The system doesn't give the key away, or can't store it.
    #[error("the key of this app can't be read or stored: {0}")]
    Unavailable(String),
}

impl From<io::Error> for KeyError {
    fn from(error: io::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

/// Where a [`SoftwareKey`] is kept, for example in the Keychain.
pub trait KeyStore {
    /// Returns the stored key, or `None` if there never was one. If it can't be read now, that
    /// has to be an error. Otherwise a new key would take its place, and no phone would know
    /// this installation any more.
    ///
    /// # Errors
    ///
    /// See [`KeyError`].
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError>;

    /// Stores the first key. Never replaces one: returns `false` if there is one already.
    ///
    /// # Errors
    ///
    /// See [`KeyError`].
    fn store_first(&self, key: &[u8]) -> Result<bool, KeyError>;
}

/// A key that is in the memory of this app while it is used.
pub struct SoftwareKey {
    pair: EcdsaKeyPair,
    random: SystemRandom,
}

impl SoftwareKey {
    /// Loads the key of this installation. Makes one if there never was any.
    ///
    /// # Errors
    ///
    /// Returns an error if the stored key can't be used. It stays as it is then.
    pub fn load_or_make(store: &dyn KeyStore) -> Result<Arc<Self>, KeyError> {
        if let Some(key) = store.load()? {
            return Self::read(&key).map(Arc::new);
        }
        let random = SystemRandom::new();
        let made = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random)
            .map_err(|_| KeyError::Unavailable("no random numbers".into()))?;
        store.store_first(made.as_ref())?;
        // Another program of this app may have been faster. And a key that can't be read again
        // would be gone with the next start.
        let stored = store.load()?.ok_or(KeyError::Damaged)?;
        Self::read(&stored).map(Arc::new)
    }

    /// Reads a key in the form that [`KeyStore::store_first`] gets, PKCS #8.
    ///
    /// # Errors
    ///
    /// Returns [`KeyError::Damaged`] if it isn't one.
    pub fn read(key: &[u8]) -> Result<Self, KeyError> {
        let random = SystemRandom::new();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, key);
        let pair = pair.map_err(|_| KeyError::Damaged)?;
        Ok(Self { pair, random })
    }
}

impl PrivateKey for SoftwareKey {
    fn public_key(&self) -> PublicKey {
        let mut info = [0; PublicKey::LENGTH];
        let (start, point) = info.split_at_mut(START.len() - 1);
        start.copy_from_slice(&START[..START.len() - 1]);
        // It begins with the 4 that is the last byte of `START`.
        point.copy_from_slice(self.pair.public_key().as_ref());
        PublicKey(info)
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        let signature = self.pair.sign(&self.random, message);
        let signature = signature.map_err(|_| KeyError::Unavailable("no signature".into()))?;
        Ok(signature.as_ref().to_vec())
    }
}

impl fmt::Debug for SoftwareKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SoftwareKey(…)")
    }
}
