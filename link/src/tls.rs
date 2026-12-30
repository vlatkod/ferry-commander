// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What both sides demand of the encryption: TLS 1.3, and keys instead of certificates.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, OnceLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{
    AlwaysResolvesClientRawPublicKeys, ResolvesClientCert, Resumption, WantsClientCert,
};
use rustls::crypto::{CryptoProvider, aws_lc_rs, verify_tls13_signature_with_raw_key};
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{AlwaysResolvesServerRawPublicKeys, NoServerSessionStorage};
use rustls::sign::{CertifiedKey, Signer, SigningKey};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, ConfigBuilder, DigitallySignedStruct,
    DistinguishedName, Error, OtherError, PeerIncompatible, ServerConfig, ServerConnection,
    SignatureAlgorithm, SignatureScheme,
};

use crate::{Devices, Fingerprint, PrivateKey, PublicKey};

const SCHEME: SignatureScheme = SignatureScheme::ECDSA_NISTP256_SHA256;

/// Which Mac the phone wants to reach. Anything else is refused before the phone shows its own
/// key.
#[derive(Clone)]
pub enum WhichMac {
    /// The one with the code: these are the first 128 bits of its fingerprint.
    FromCode([u8; 16]),
    /// Any, because the person has typed an address. Nothing is known about this Mac until the
    /// digits on both screens were compared.
    AnyWithComparison,
}

/// Who may finish the handshake.
#[derive(Clone)]
pub(crate) enum Expected {
    /// On the Mac: a phone that is known, or any while it lets strangers in.
    Phone(Devices),
    /// On the phone: a Mac that is known, and nobody else.
    KnownMac(Devices),
    Mac(WhichMac),
    /// On the phone: nobody, but a Mac that is known and proves it is noted here.
    OnlyLook(Devices, Arc<OnceLock<Fingerprint>>),
}

impl Expected {
    fn admits(&self, key: &Fingerprint) -> bool {
        match self {
            Self::Phone(devices) => devices.admits(key),
            Self::KnownMac(devices) | Self::OnlyLook(devices, _) => devices.is_known(key),
            // Not a secret, so the time that this takes doesn't matter.
            Self::Mac(WhichMac::FromCode(start)) => key.as_bytes().starts_with(start),
            Self::Mac(WhichMac::AnyWithComparison) => true,
        }
    }
}

/// Checks the key of the other side instead of a certificate.
struct Verifier {
    expected: Expected,
    provider: Arc<CryptoProvider>,
}

impl Verifier {
    fn verify(&self, key: &CertificateDer<'_>, more: &[CertificateDer<'_>]) -> Result<(), Error> {
        let key = PublicKey::from_info(key).filter(|_| more.is_empty());
        match key {
            Some(key) if self.expected.admits(&key.fingerprint()) => Ok(()),
            _ => Err(CertificateError::ApplicationVerificationFailure.into()),
        }
    }

    /// Proves that the other side has the private key too. Without this, a copy of the public
    /// key would be enough.
    fn verify_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        if signature.scheme != SCHEME {
            return Err(CertificateError::BadSignature.into());
        }
        let valid = verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(&**key),
            signature,
            &self.provider.signature_verification_algorithms,
        )?;
        if let Expected::OnlyLook(_, seen) = &self.expected {
            if let Some(key) = PublicKey::from_info(key) {
                let _ = seen.set(key.fingerprint());
            }
            // The handshake ends here, so the phone doesn't show its own key.
            return Err(CertificateError::ApplicationVerificationFailure.into());
        }
        Ok(valid)
    }
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Verifier")
    }
}

fn no_tls12<T>() -> Result<T, Error> {
    Err(PeerIncompatible::Tls13RequiredForQuic.into())
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        key: &CertificateDer<'_>,
        more: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.verify(key, more)
            .map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        no_tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.verify_signature(message, key, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SCHEME]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Verifier {
    // The defaults ask for a key and refuse a client without one. Written down here, so that no
    // update can change it unnoticed.
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        key: &CertificateDer<'_>,
        more: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.verify(key, more)
            .map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        no_tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.verify_signature(message, key, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SCHEME]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// Lets rustls sign with a [`PrivateKey`].
#[derive(Clone)]
struct OwnKey(Arc<dyn PrivateKey>);

impl fmt::Debug for OwnKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OwnKey(…)")
    }
}

impl SigningKey for OwnKey {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        offered
            .contains(&SCHEME)
            .then(|| Box::new(self.clone()) as _)
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ECDSA
    }
}

impl Signer for OwnKey {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let signature = self.0.sign(message);
        signature.map_err(|error| Error::Other(OtherError(Arc::new(error))))
    }

    fn scheme(&self) -> SignatureScheme {
        SCHEME
    }
}

fn certified(key: Arc<dyn PrivateKey>) -> Arc<CertifiedKey> {
    let public = CertificateDer::from(key.public_key().as_info().to_vec());
    Arc::new(CertifiedKey::new(vec![public], Arc::new(OwnKey(key))))
}

fn verifier(expected: Expected) -> (Arc<CryptoProvider>, Arc<Verifier>) {
    // Never the default of the process, which other code could change.
    let provider = Arc::new(aws_lc_rs::default_provider());
    let verifier = Verifier {
        expected,
        provider: Arc::clone(&provider),
    };
    (provider, Arc::new(verifier))
}

/// For the Mac, which waits for connections.
pub(crate) fn server(
    key: Arc<dyn PrivateKey>,
    devices: Devices,
) -> Result<Arc<ServerConfig>, Error> {
    let (provider, verifier) = verifier(Expected::Phone(devices));
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(certified(
            key,
        ))));
    // Nothing of an old connection can be used for a new one.
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    config.max_early_data_size = 0;
    config.send_half_rtt_data = false;
    Ok(Arc::new(config))
}

pub(crate) fn accept(config: Arc<ServerConfig>) -> Result<rustls::Connection, Error> {
    ServerConnection::new(config).map(Into::into)
}

/// For the phone, which connects.
pub(crate) fn client(
    key: Arc<dyn PrivateKey>,
    expected: Expected,
) -> Result<rustls::Connection, Error> {
    connection(client_config(key, expected)?)
}

fn connection(config: ClientConfig) -> Result<rustls::Connection, Error> {
    let config = Arc::new(config);
    // Needed by rustls, but it is neither sent nor checked.
    let nobody = ServerName::from(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    ClientConnection::new(config, nobody).map(Into::into)
}

pub(crate) fn client_config(
    key: Arc<dyn PrivateKey>,
    expected: Expected,
) -> Result<ClientConfig, Error> {
    let own = AlwaysResolvesClientRawPublicKeys::new(certified(key));
    Ok(prepared(
        client_builder(expected)?.with_client_cert_resolver(Arc::new(own)),
    ))
}

/// Speaks of keys like a phone that connects, or the Mac wouldn't answer, but has none.
#[derive(Debug)]
struct NoKey;

impl ResolvesClientCert for NoKey {
    fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        None
    }

    fn only_raw_public_keys(&self) -> bool {
        true
    }

    fn has_certs(&self) -> bool {
        true
    }
}

/// For the phone, which only wants to know who is there. It has no key that it could show.
pub(crate) fn look(
    macs: Devices,
    seen: Arc<OnceLock<Fingerprint>>,
) -> Result<rustls::Connection, Error> {
    let builder = client_builder(Expected::OnlyLook(macs, seen))?;
    connection(prepared(builder.with_client_cert_resolver(Arc::new(NoKey))))
}

fn client_builder(
    expected: Expected,
) -> Result<ConfigBuilder<ClientConfig, WantsClientCert>, Error> {
    let (provider, verifier) = verifier(expected);
    Ok(ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier))
}

fn prepared(mut config: ClientConfig) -> ClientConfig {
    config.resumption = Resumption::disabled();
    config.enable_early_data = false;
    config.enable_sni = false;
    config
}
