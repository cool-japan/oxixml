//! Keys, and the policy that chooses one.
//!
//! Verifying an XML signature needs a key, and the signature itself is not
//! allowed to decide which one. `<ds:KeyInfo>` is, in the words of
//! [XML Signature §4.5](https://www.w3.org/TR/xmldsig-core1/#sec-KeyInfo), "an
//! optional element that enables the recipient(s) to obtain the key" — a hint
//! from the signer, carried inside the very document whose authenticity is in
//! question. Believing it uncritically is the single most common way to build
//! a verifier that validates every forgery handed to it.
//!
//! This crate therefore never picks a key on its own. Every verification runs
//! through a [`KeySelector`], which is where an application puts its trust
//! decision: a certificate store, a pinned public key, a shared HMAC secret, a
//! lookup by `<ds:KeyName>`. Four implementations are provided:
//!
//! * [`FixedKey`] — always the same key, ignoring `KeyInfo`. The safe default
//!   for a pinned peer.
//! * [`SharedSecret`] — an HMAC secret; refuses public-key methods.
//! * [`TrustedCertificates`] — accepts an embedded certificate only if its DER
//!   is byte-identical to one the caller listed.
//! * [`UntrustedKeyInfo`] — takes whatever public key the signature carries.
//!   Deliberately awkward to name, because it proves only that *whoever wrote
//!   the document* had the private key, which is what "self-signed" means.
//!
//! Any `Fn(&KeyContext<'_>) -> DsigResult<VerificationKey>` is also a
//! `KeySelector`, so a closure works where none of the four fit.
//!
//! # Example
//!
//! ```
//! use oxixml_dsig::{KeyContext, KeySelector, SharedSecret, VerificationKey};
//! use oxixml_dsig::SignatureAlgorithm;
//!
//! let selector = SharedSecret::new(b"secret".to_vec());
//! let context = KeyContext::new(SignatureAlgorithm::HmacSha256, None);
//! assert!(matches!(
//!     selector.select(&context)?,
//!     VerificationKey::Hmac(secret) if secret == b"secret",
//! ));
//!
//! // …but it will not pretend to have an RSA key.
//! let rsa = KeyContext::new(SignatureAlgorithm::RsaSha256, None);
//! assert!(selector.select(&rsa).is_err());
//! # Ok::<(), oxixml_dsig::DsigError>(())
//! ```

mod keyinfo;
mod rsa;

pub use keyinfo::{IssuerSerial, KeyInfo, KeyInfoItem, X509Data};
pub use rsa::{MINIMUM_RSA_MODULUS_BITS, RsaPrivateKey, RsaPublicKey};

use crate::algorithm::{SignatureAlgorithm, SignatureFamily};
use crate::error::{DsigError, DsigResult};

/// A key that can *check* a signature.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VerificationKey {
    /// A shared secret for an HMAC method. Whoever can verify with it can also
    /// forge with it.
    Hmac(Vec<u8>),
    /// An RSA public key for an RSASSA-PKCS1-v1_5 method.
    Rsa(RsaPublicKey),
}

impl VerificationKey {
    /// Whether this key can be used with `algorithm`.
    #[must_use]
    pub const fn matches(&self, algorithm: SignatureAlgorithm) -> bool {
        match self {
            Self::Hmac(_) => matches!(algorithm.family(), SignatureFamily::Hmac),
            Self::Rsa(_) => matches!(algorithm.family(), SignatureFamily::RsaPkcs1V15),
        }
    }
}

/// A key that can *produce* a signature.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SigningKey {
    /// A shared secret for an HMAC method.
    Hmac(Vec<u8>),
    /// An RSA private key for an RSASSA-PKCS1-v1_5 method.
    Rsa(Box<RsaPrivateKey>),
}

impl SigningKey {
    /// Wraps an RSA private key.
    #[must_use]
    pub fn rsa(key: RsaPrivateKey) -> Self {
        Self::Rsa(Box::new(key))
    }

    /// Wraps an HMAC secret.
    #[must_use]
    pub fn hmac(secret: impl Into<Vec<u8>>) -> Self {
        Self::Hmac(secret.into())
    }

    /// Whether this key can be used with `algorithm`.
    #[must_use]
    pub const fn matches(&self, algorithm: SignatureAlgorithm) -> bool {
        match self {
            Self::Hmac(_) => matches!(algorithm.family(), SignatureFamily::Hmac),
            Self::Rsa(_) => matches!(algorithm.family(), SignatureFamily::RsaPkcs1V15),
        }
    }

    /// The verification key that matches this signing key, when one can be
    /// derived — always for HMAC, and for RSA from the public half.
    #[must_use]
    pub fn verification_key(&self) -> VerificationKey {
        match self {
            Self::Hmac(secret) => VerificationKey::Hmac(secret.clone()),
            Self::Rsa(key) => VerificationKey::Rsa(key.public_key()),
        }
    }
}

/// Everything a [`KeySelector`] gets to look at.
#[derive(Debug, Clone, Copy)]
pub struct KeyContext<'a> {
    algorithm: SignatureAlgorithm,
    key_info: Option<&'a KeyInfo>,
}

impl<'a> KeyContext<'a> {
    /// Builds a context.
    #[must_use]
    pub const fn new(algorithm: SignatureAlgorithm, key_info: Option<&'a KeyInfo>) -> Self {
        Self {
            algorithm,
            key_info,
        }
    }

    /// The `<ds:SignatureMethod>` the signature declares.
    #[must_use]
    pub const fn algorithm(&self) -> SignatureAlgorithm {
        self.algorithm
    }

    /// The signature's `<ds:KeyInfo>`, if it has one.
    ///
    /// Any same-document `<dsig11:KeyInfoReference>` has already been followed,
    /// so this is the *effective* `KeyInfo`.
    #[must_use]
    pub const fn key_info(&self) -> Option<&'a KeyInfo> {
        self.key_info
    }
}

/// Chooses the key a signature is checked against.
///
/// This is a trait, rather than something the crate decides for you, because
/// choosing a key *is* the trust decision — see
/// [the security notes](crate#security).
pub trait KeySelector {
    /// Returns the key to verify with.
    ///
    /// # Errors
    ///
    /// [`DsigError::NoKey`] when the selector declines — which is what a
    /// rejected `KeyInfo` looks like, and is *not* the same as a signature that
    /// fails to verify.
    fn select(&self, context: &KeyContext<'_>) -> DsigResult<VerificationKey>;
}

impl<F> KeySelector for F
where
    F: Fn(&KeyContext<'_>) -> DsigResult<VerificationKey>,
{
    fn select(&self, context: &KeyContext<'_>) -> DsigResult<VerificationKey> {
        self(context)
    }
}

/// Always returns the same key, whatever the `KeyInfo` claims.
///
/// This is the right selector whenever the peer's key is already known — which
/// is most of the time, and is the only configuration in which a successful
/// verification says anything about *who* signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedKey {
    key: VerificationKey,
}

impl FixedKey {
    /// Pins `key`.
    #[must_use]
    pub fn new(key: VerificationKey) -> Self {
        Self { key }
    }

    /// Pins an RSA public key.
    #[must_use]
    pub fn rsa(key: RsaPublicKey) -> Self {
        Self {
            key: VerificationKey::Rsa(key),
        }
    }
}

impl KeySelector for FixedKey {
    fn select(&self, context: &KeyContext<'_>) -> DsigResult<VerificationKey> {
        if self.key.matches(context.algorithm()) {
            Ok(self.key.clone())
        } else {
            Err(DsigError::NoKey(format!(
                "the pinned key cannot be used with {}",
                context.algorithm()
            )))
        }
    }
}

/// A shared secret for the HMAC methods.
///
/// Declines every public-key method, because an HMAC secret is not a
/// verification key for one and silently succeeding would be worse than
/// failing.
#[derive(Clone, PartialEq, Eq)]
pub struct SharedSecret {
    secret: Vec<u8>,
}

impl SharedSecret {
    /// Wraps a secret.
    #[must_use]
    pub fn new(secret: Vec<u8>) -> Self {
        Self { secret }
    }
}

impl std::fmt::Debug for SharedSecret {
    /// Prints the length and nothing else.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedSecret")
            .field("len", &self.secret.len())
            .finish()
    }
}

impl KeySelector for SharedSecret {
    fn select(&self, context: &KeyContext<'_>) -> DsigResult<VerificationKey> {
        if context.algorithm().is_hmac() {
            Ok(VerificationKey::Hmac(self.secret.clone()))
        } else {
            Err(DsigError::NoKey(format!(
                "a shared secret cannot verify {}",
                context.algorithm()
            )))
        }
    }
}

/// Accepts an embedded `<ds:X509Certificate>` only when its DER encoding is
/// byte-for-byte one the caller supplied.
///
/// This is the cheapest honest way to use `KeyInfo`: the signature may say
/// *which* of several known certificates it used, but it cannot introduce a new
/// one. It is not a substitute for path validation against a certificate
/// authority, which this crate does not implement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedCertificates {
    certificates: Vec<Vec<u8>>,
}

impl TrustedCertificates {
    /// An empty store, which accepts nothing.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            certificates: Vec::new(),
        }
    }

    /// Adds a DER certificate to the trusted set.
    #[must_use]
    pub fn with_certificate(mut self, der: impl Into<Vec<u8>>) -> Self {
        self.certificates.push(der.into());
        self
    }
}

impl KeySelector for TrustedCertificates {
    fn select(&self, context: &KeyContext<'_>) -> DsigResult<VerificationKey> {
        if !context.algorithm().is_rsa() {
            return Err(DsigError::NoKey(format!(
                "a certificate store cannot verify {}",
                context.algorithm()
            )));
        }
        let key_info = context
            .key_info()
            .ok_or_else(|| DsigError::NoKey("the signature carries no KeyInfo".to_owned()))?;
        for der in key_info.certificates() {
            if self.certificates.iter().any(|trusted| trusted == der) {
                return RsaPublicKey::from_x509_certificate(der).map(VerificationKey::Rsa);
            }
        }
        Err(DsigError::NoKey(
            "no certificate in the KeyInfo is in the trusted set".to_owned(),
        ))
    }
}

/// Takes whatever public key the signature carries, with no trust decision at
/// all.
///
/// A signature verified this way proves only *internal consistency*: the
/// document was signed by whoever holds the private half of the key printed
/// inside the same document. An attacker who can rewrite the document can
/// replace the key and the signature together, and this selector will happily
/// say "valid".
///
/// It is exactly right for two jobs — testing against published interop
/// vectors, and checking a signature whose key you then compare against a
/// trusted one yourself — and wrong for everything else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UntrustedKeyInfo;

impl KeySelector for UntrustedKeyInfo {
    fn select(&self, context: &KeyContext<'_>) -> DsigResult<VerificationKey> {
        if !context.algorithm().is_rsa() {
            return Err(DsigError::NoKey(format!(
                "{} needs a key that KeyInfo cannot carry in the clear",
                context.algorithm()
            )));
        }
        context
            .key_info()
            .and_then(KeyInfo::rsa_public_key)
            .map(VerificationKey::Rsa)
            .ok_or_else(|| {
                DsigError::NoKey("the KeyInfo carries no usable RSA public key".to_owned())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkey;

    fn public_key() -> DsigResult<RsaPublicKey> {
        RsaPublicKey::from_components(
            &testkey::bytes(testkey::MODULUS_BASE64),
            &testkey::bytes(testkey::PUBLIC_EXPONENT_BASE64),
        )
    }

    #[test]
    fn a_shared_secret_refuses_public_key_methods() -> DsigResult<()> {
        let selector = SharedSecret::new(b"secret".to_vec());
        let hmac = KeyContext::new(SignatureAlgorithm::HmacSha1, None);
        assert_eq!(
            selector.select(&hmac)?,
            VerificationKey::Hmac(b"secret".to_vec())
        );
        let rsa = KeyContext::new(SignatureAlgorithm::RsaSha1, None);
        assert!(matches!(selector.select(&rsa), Err(DsigError::NoKey(_))));
        Ok(())
    }

    #[test]
    fn a_pinned_key_refuses_the_wrong_family() -> DsigResult<()> {
        let selector = FixedKey::rsa(public_key()?);
        assert!(
            selector
                .select(&KeyContext::new(SignatureAlgorithm::RsaSha256, None))
                .is_ok()
        );
        assert!(
            selector
                .select(&KeyContext::new(SignatureAlgorithm::HmacSha256, None))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn an_untrusted_selector_reads_the_embedded_key() -> DsigResult<()> {
        let key_info = KeyInfo {
            id: None,
            items: vec![KeyInfoItem::RsaKeyValue {
                modulus: testkey::bytes(testkey::MODULUS_BASE64),
                exponent: testkey::bytes(testkey::PUBLIC_EXPONENT_BASE64),
            }],
        };
        let context = KeyContext::new(SignatureAlgorithm::RsaSha256, Some(&key_info));
        assert_eq!(
            UntrustedKeyInfo.select(&context)?,
            VerificationKey::Rsa(public_key()?)
        );
        Ok(())
    }

    #[test]
    fn a_certificate_store_rejects_an_unknown_certificate() -> DsigResult<()> {
        let key_info = KeyInfo {
            id: None,
            items: vec![KeyInfoItem::X509Data(X509Data {
                certificates: vec![testkey::bytes(testkey::CERTIFICATE_BASE64)],
                ..X509Data::default()
            })],
        };
        let context = KeyContext::new(SignatureAlgorithm::RsaSha256, Some(&key_info));

        let empty = TrustedCertificates::new();
        assert!(matches!(empty.select(&context), Err(DsigError::NoKey(_))));

        let trusting = TrustedCertificates::new()
            .with_certificate(testkey::bytes(testkey::CERTIFICATE_BASE64));
        assert_eq!(
            trusting.select(&context)?,
            VerificationKey::Rsa(public_key()?)
        );
        Ok(())
    }

    #[test]
    fn a_closure_is_a_selector() -> DsigResult<()> {
        let selector = |context: &KeyContext<'_>| {
            if context.algorithm().is_hmac() {
                Ok(VerificationKey::Hmac(b"k".to_vec()))
            } else {
                Err(DsigError::NoKey("only HMAC here".to_owned()))
            }
        };
        let context = KeyContext::new(SignatureAlgorithm::HmacSha512, None);
        assert_eq!(
            KeySelector::select(&selector, &context)?,
            VerificationKey::Hmac(b"k".to_vec())
        );
        Ok(())
    }

    #[test]
    fn a_signing_key_hands_back_its_verification_half() -> DsigResult<()> {
        let key = RsaPrivateKey::from_der(&testkey::bytes(testkey::RSA_PRIVATE_KEY_BASE64))?;
        let signing = SigningKey::rsa(key);
        assert_eq!(
            signing.verification_key(),
            VerificationKey::Rsa(public_key()?)
        );
        assert!(signing.matches(SignatureAlgorithm::RsaSha384));
        assert!(!signing.matches(SignatureAlgorithm::HmacSha384));
        Ok(())
    }

    #[test]
    fn a_shared_secret_does_not_print_itself() {
        let rendered = format!("{:?}", SharedSecret::new(b"hunter2".to_vec()));
        assert!(!rendered.contains("hunter2"), "{rendered}");
        assert!(rendered.contains('7'), "{rendered}");
    }
}
