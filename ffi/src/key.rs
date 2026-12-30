// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The key of this Mac, which the app keeps where only macOS can read it.

use std::sync::Arc;

use ferry_link::{KeyError, PrivateKey, PublicKey};

use crate::Detail;

/// Why the key of this Mac can't be used.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error, uniffi::Error)]
#[uniffi::export(Eq, Hash)]
#[error("{self:?}")]
pub enum KeyProblem {
    /// There is one, but it can't sign, or it isn't a key of this app.
    Damaged,
    /// macOS doesn't give it away or can't store it, at least not now.
    Unavailable {
        /// What macOS said.
        detail: Arc<Detail>,
    },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for KeyProblem {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        let detail = Arc::new(Detail(error.reason));
        Self::Unavailable { detail }
    }
}

/// The key of this Mac. The app implements this, because the private part doesn't leave the
/// Secure Enclave if there is one.
#[uniffi::export(with_foreign)]
pub trait MacKey: Send + Sync {
    /// The public key as `SubjectPublicKeyInfo`. It is always the same one.
    fn public_info(&self) -> Vec<u8>;

    /// Signs with ECDSA and SHA-256, and returns the signature in ASN.1. The message isn't hashed
    /// yet. Called on any thread, also several at once. The Secure Enclave can keep it waiting for
    /// as long as it wants, so nothing that has to go on may wait for it, such as the main thread
    /// or whoever accepts other connections.
    ///
    /// # Errors
    ///
    /// See [`KeyProblem`].
    fn sign(&self, message: Vec<u8>) -> Result<Vec<u8>, KeyProblem>;
}

/// A [`MacKey`] that has proved that it works.
#[derive(uniffi::Object)]
pub struct CoreKey {
    pub(crate) key: Arc<dyn PrivateKey>,
}

#[uniffi::export]
impl CoreKey {
    /// Signs something once and checks it, so that a damaged key is noticed before a phone
    /// refuses it. Can block, see [`MacKey::sign`].
    ///
    /// # Errors
    ///
    /// See [`KeyProblem`].
    #[uniffi::constructor]
    pub fn new(key: Arc<dyn MacKey>) -> Result<Self, KeyProblem> {
        let public = PublicKey::from_info(&key.public_info()).ok_or(KeyProblem::Damaged)?;
        let key = Adapter { key, public };
        ferry_link::check_key(&key).map_err(|error| problem(&error))?;
        Ok(Self { key: Arc::new(key) })
    }
}

struct Adapter {
    key: Arc<dyn MacKey>,
    public: PublicKey,
}

impl PrivateKey for Adapter {
    fn public_key(&self) -> PublicKey {
        self.public.clone()
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        self.key
            .sign(message.to_vec())
            .map_err(|problem| match problem {
                KeyProblem::Damaged => KeyError::Damaged,
                KeyProblem::Unavailable { detail } => KeyError::Unavailable(detail.text()),
            })
    }
}

fn problem(error: &KeyError) -> KeyProblem {
    match error {
        KeyError::Damaged => KeyProblem::Damaged,
        // Only a key in a file has the first one.
        KeyError::NotSecret | KeyError::Unavailable(_) => KeyProblem::Unavailable {
            detail: Arc::new(Detail(error.to_string())),
        },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use ferry_link::{KeyStore, SoftwareKey};

    use super::*;

    /// Keeps a key in the memory.
    #[derive(Default)]
    struct Store(Mutex<Option<Vec<u8>>>);

    impl KeyStore for Store {
        fn load(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, KeyError> {
            Ok(self.0.lock().unwrap().clone().map(Into::into))
        }

        fn store_first(&self, key: &[u8]) -> Result<bool, KeyError> {
            *self.0.lock().unwrap() = Some(key.to_vec());
            Ok(true)
        }
    }

    struct Key {
        shown: Arc<SoftwareKey>,
        used: Result<Arc<SoftwareKey>, KeyProblem>,
    }

    impl MacKey for Key {
        fn public_info(&self) -> Vec<u8> {
            self.shown.public_key().as_info().to_vec()
        }

        fn sign(&self, message: Vec<u8>) -> Result<Vec<u8>, KeyProblem> {
            self.used
                .clone()?
                .sign(&message)
                .map_err(|error| problem(&error))
        }
    }

    pub(crate) fn make() -> Arc<SoftwareKey> {
        SoftwareKey::load_or_make(&Store::default()).unwrap()
    }

    pub(crate) fn core_key() -> CoreKey {
        let shown = make();
        let used = Ok(Arc::clone(&shown));
        CoreKey::new(Arc::new(Key { shown, used })).unwrap()
    }

    #[test]
    fn only_a_key_that_works_is_used() {
        let shown = make();
        let check = |used| {
            let shown = Arc::clone(&shown);
            CoreKey::new(Arc::new(Key { shown, used })).map(drop)
        };
        assert_eq!(check(Ok(Arc::clone(&shown))), Ok(()));
        assert_eq!(check(Ok(make())), Err(KeyProblem::Damaged));
        assert_eq!(check(Err(KeyProblem::Damaged)), Err(KeyProblem::Damaged));
        let detail = Arc::new(Detail("locked".into()));
        let refused = check(Err(KeyProblem::Unavailable { detail }));
        assert!(matches!(refused, Err(KeyProblem::Unavailable { .. })));
    }

    #[test]
    fn other_kinds_of_keys_are_refused() {
        struct Other;
        impl MacKey for Other {
            fn public_info(&self) -> Vec<u8> {
                vec![1; 91]
            }
            fn sign(&self, _: Vec<u8>) -> Result<Vec<u8>, KeyProblem> {
                unreachable!()
            }
        }
        let refused = CoreKey::new(Arc::new(Other)).map(drop);
        assert_eq!(refused, Err(KeyProblem::Damaged));
    }
}
