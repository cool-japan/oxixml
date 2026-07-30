//! RSA key material.
//!
//! XML Signature can hand you an RSA key in four different spellings, and all
//! four end up here:
//!
//! * `<ds:RSAKeyValue>` with base64 `<ds:Modulus>` and `<ds:Exponent>` —
//!   [XML Signature §4.5.2.2](https://www.w3.org/TR/xmldsig-core1/#sec-RSAKeyValue);
//! * `<dsig11:DEREncodedKeyValue>`, a DER `SubjectPublicKeyInfo` —
//!   [§4.5.9](https://www.w3.org/TR/xmldsig-core1/#sec-DEREncodedKeyValue);
//! * `<ds:X509Certificate>`, from which only the `subjectPublicKey` is taken;
//! * PKCS#1 / PKCS#8 DER, for a private key handed to [`crate::sign`].
//!
//! # Example
//!
//! ```
//! use oxixml_dsig::RsaPublicKey;
//!
//! // The modulus and exponent exactly as they appear in a `<ds:RSAKeyValue>`.
//! let modulus = oxixml_text::base64::base64_decode(
//!     "gIb6nAB9oS/AI5jIj6WymvQhRxiMlE07G4abmMliYi5zWzvaFE2tnU+RZIBgtoXcgDEIU/vsLQut\
//!      7nzCn9mHxC8JEaV4D4U91j64AyZakShqJw7qjJfqUxxPL0yJv2oFiouPDjGuJ9JPi0NrsZq+yfWf\
//!      M54s4b9SNkcOIVMybZU=",
//! )?;
//! let key = RsaPublicKey::from_components(&modulus, &[0x01, 0x00, 0x01])?;
//! assert_eq!(key.modulus_bits(), 1024);
//! assert_eq!(key.exponent(), [0x01, 0x00, 0x01]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use oxixml_support::bigint::BigUint;

use crate::crypto::der;
use crate::error::{DsigError, DsigResult};

/// An RSA public key: the modulus `n` and the public exponent `e`.
///
/// Constructing one validates that `n` is odd and at least 512 bits and that
/// `e` is odd and at least 3 — the cheap structural checks that keep a
/// degenerate "key" (`n = 1`, `e = 1`) from making every signature verify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RsaPublicKey {
    modulus: Vec<u8>,
    exponent: Vec<u8>,
    n: BigUint,
    e: BigUint,
}

/// The smallest modulus this crate will accept, in bits.
///
/// 512 bits is already far below anything safe; it is the floor at which the
/// arithmetic still makes sense, not a recommendation. Callers that care should
/// check [`RsaPublicKey::modulus_bits`] themselves.
pub const MINIMUM_RSA_MODULUS_BITS: usize = 512;

impl RsaPublicKey {
    /// Builds a key from big-endian `modulus` and `exponent` octets, exactly as
    /// `<ds:Modulus>` and `<ds:Exponent>` carry them after base64 decoding.
    ///
    /// # Errors
    ///
    /// [`DsigError::Key`] if the modulus is even, shorter than
    /// [`MINIMUM_RSA_MODULUS_BITS`], or if the exponent is even or less than 3.
    pub fn from_components(modulus: &[u8], exponent: &[u8]) -> DsigResult<Self> {
        let n = BigUint::from_be_bytes(modulus);
        let e = BigUint::from_be_bytes(exponent);
        let bits = bit_length(&n);
        if bits < MINIMUM_RSA_MODULUS_BITS {
            return Err(DsigError::Key(format!(
                "RSA modulus is {bits} bits, below the {MINIMUM_RSA_MODULUS_BITS}-bit floor"
            )));
        }
        if !is_odd(modulus) {
            return Err(DsigError::Key("RSA modulus is even".to_owned()));
        }
        if !is_odd(exponent) || e < BigUint::from_u64(3) {
            return Err(DsigError::Key(
                "RSA public exponent must be an odd integer of at least 3".to_owned(),
            ));
        }
        Ok(Self {
            modulus: n.to_be_bytes(),
            exponent: e.to_be_bytes(),
            n,
            e,
        })
    }

    /// Parses a DER `SubjectPublicKeyInfo`, the payload of a
    /// `<dsig11:DEREncodedKeyValue>`.
    ///
    /// # Errors
    ///
    /// [`DsigError::Key`] if the DER is malformed or the key is not RSA.
    pub fn from_subject_public_key_info(input: &[u8]) -> DsigResult<Self> {
        let components = der::parse_subject_public_key_info(input)
            .map_err(|error| DsigError::Key(format!("SubjectPublicKeyInfo: {error}")))?;
        Self::from_components(&components.modulus, &components.exponent)
    }

    /// Parses a bare PKCS#1 `RSAPublicKey`.
    ///
    /// # Errors
    ///
    /// [`DsigError::Key`] if the DER is malformed.
    pub fn from_pkcs1(input: &[u8]) -> DsigResult<Self> {
        let components = der::parse_rsa_public_key(input)
            .map_err(|error| DsigError::Key(format!("RSAPublicKey: {error}")))?;
        Self::from_components(&components.modulus, &components.exponent)
    }

    /// Extracts the `subjectPublicKey` of a DER X.509 certificate — the payload
    /// of a `<ds:X509Certificate>`.
    ///
    /// **Nothing about the certificate is validated.** Its signature is not
    /// checked, its validity dates are ignored, no chain is built. The
    /// certificate is a container; deciding whether to trust the key inside it
    /// is the [`KeySelector`](crate::KeySelector)'s job.
    ///
    /// # Errors
    ///
    /// [`DsigError::Key`] if the DER is malformed or the certified key is not
    /// RSA.
    pub fn from_x509_certificate(input: &[u8]) -> DsigResult<Self> {
        let components = der::parse_certificate_public_key(input)
            .map_err(|error| DsigError::Key(format!("X509Certificate: {error}")))?;
        Self::from_components(&components.modulus, &components.exponent)
    }

    /// The modulus `n`, big-endian, without leading zero octets.
    #[must_use]
    pub fn modulus(&self) -> &[u8] {
        &self.modulus
    }

    /// The public exponent `e`, big-endian, without leading zero octets.
    #[must_use]
    pub fn exponent(&self) -> &[u8] {
        &self.exponent
    }

    /// The size of the modulus in bits.
    #[must_use]
    pub fn modulus_bits(&self) -> usize {
        bit_length(&self.n)
    }

    pub(crate) const fn n(&self) -> &BigUint {
        &self.n
    }

    pub(crate) const fn e(&self) -> &BigUint {
        &self.e
    }
}

/// An RSA private key: the modulus `n` and the private exponent `d`.
///
/// The CRT parameters are parsed but not kept: this crate performs the plain
/// `m^d mod n` exponentiation, which is slower but has no CRT fault-injection
/// surface and needs no blinding to be constant-time-ish for the modest key
/// sizes XML Signature uses.
#[derive(Clone, PartialEq, Eq)]
pub struct RsaPrivateKey {
    public: RsaPublicKey,
    private_exponent: BigUint,
}

impl RsaPrivateKey {
    /// Builds a private key from big-endian octets.
    ///
    /// `public_exponent` is kept only so that
    /// [`public_key`](RsaPrivateKey::public_key) can hand back a usable
    /// verification key; the signing operation never touches it.
    ///
    /// # Errors
    ///
    /// [`DsigError::Key`] if the modulus or public exponent fails the checks of
    /// [`RsaPublicKey::from_components`], or if `d` is zero or not less than
    /// `n`.
    pub fn from_components(
        modulus: &[u8],
        public_exponent: &[u8],
        private_exponent: &[u8],
    ) -> DsigResult<Self> {
        let public = RsaPublicKey::from_components(modulus, public_exponent)?;
        let d = BigUint::from_be_bytes(private_exponent);
        if d.is_zero() || d >= *public.n() {
            return Err(DsigError::Key(
                "RSA private exponent must lie in (0, n)".to_owned(),
            ));
        }
        Ok(Self {
            public,
            private_exponent: d,
        })
    }

    /// Parses a PKCS#1 `RSAPrivateKey` or a PKCS#8 `PrivateKeyInfo` wrapping
    /// one, both in DER.
    ///
    /// # Errors
    ///
    /// [`DsigError::Key`] if the DER is malformed or the key is not RSA.
    pub fn from_der(input: &[u8]) -> DsigResult<Self> {
        let components = der::parse_rsa_private_key(input)
            .map_err(|error| DsigError::Key(format!("RSAPrivateKey: {error}")))?;
        Self::from_components(
            &components.modulus,
            &components.public_exponent,
            &components.private_exponent,
        )
    }

    /// The matching public key.
    #[must_use]
    pub fn public_key(&self) -> RsaPublicKey {
        self.public.clone()
    }

    /// The size of the modulus in bits.
    #[must_use]
    pub fn modulus_bits(&self) -> usize {
        self.public.modulus_bits()
    }

    pub(crate) const fn n(&self) -> &BigUint {
        self.public.n()
    }

    pub(crate) const fn d(&self) -> &BigUint {
        &self.private_exponent
    }
}

impl std::fmt::Debug for RsaPrivateKey {
    /// Prints the modulus size and nothing else — a private exponent must never
    /// reach a log file through a stray `{:?}`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RsaPrivateKey")
            .field("modulus_bits", &self.modulus_bits())
            .field("private_exponent", &"<redacted>")
            .finish()
    }
}

/// The bit length of a big-endian magnitude.
fn bit_length(value: &BigUint) -> usize {
    let bytes = value.to_be_bytes();
    match bytes.split_first() {
        None => 0,
        Some((top, rest)) => {
            rest.len() * 8 + (8 - usize::try_from(top.leading_zeros()).unwrap_or(8))
        }
    }
}

/// Whether a big-endian magnitude is odd.
fn is_odd(bytes: &[u8]) -> bool {
    bytes.last().is_some_and(|byte| byte % 2 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkey;

    #[test]
    fn every_encoding_yields_the_same_public_key() -> DsigResult<()> {
        let from_components = RsaPublicKey::from_components(
            &testkey::bytes(testkey::MODULUS_BASE64),
            &testkey::bytes(testkey::PUBLIC_EXPONENT_BASE64),
        )?;
        assert_eq!(
            RsaPublicKey::from_subject_public_key_info(&testkey::bytes(testkey::SPKI_BASE64))?,
            from_components
        );
        assert_eq!(
            RsaPublicKey::from_pkcs1(&testkey::bytes(testkey::RSA_PUBLIC_KEY_BASE64))?,
            from_components
        );
        assert_eq!(
            RsaPublicKey::from_x509_certificate(&testkey::bytes(testkey::CERTIFICATE_BASE64))?,
            from_components
        );
        assert_eq!(from_components.modulus_bits(), 1024);
        Ok(())
    }

    #[test]
    fn private_keys_round_trip_to_their_public_half() -> DsigResult<()> {
        let key = RsaPrivateKey::from_der(&testkey::bytes(testkey::RSA_PRIVATE_KEY_BASE64))?;
        assert_eq!(
            key.public_key().modulus(),
            testkey::bytes(testkey::MODULUS_BASE64)
        );
        assert_eq!(key.modulus_bits(), 1024);
        Ok(())
    }

    #[test]
    fn a_degenerate_key_is_refused() {
        assert!(RsaPublicKey::from_components(&[0x03], &[0x03]).is_err());
        let modulus = testkey::bytes(testkey::MODULUS_BASE64);
        assert!(RsaPublicKey::from_components(&modulus, &[0x01]).is_err());
        assert!(RsaPublicKey::from_components(&modulus, &[0x02]).is_err());
    }

    #[test]
    fn an_even_modulus_is_refused() {
        let mut modulus = testkey::bytes(testkey::MODULUS_BASE64);
        if let Some(byte) = modulus.last_mut() {
            *byte &= 0xfe;
        }
        assert!(RsaPublicKey::from_components(&modulus, &[0x01, 0x00, 0x01]).is_err());
    }

    #[test]
    fn the_private_exponent_never_reaches_the_debug_output() -> DsigResult<()> {
        let key = RsaPrivateKey::from_der(&testkey::bytes(testkey::RSA_PRIVATE_KEY_BASE64))?;
        let rendered = format!("{key:?}");
        assert!(rendered.contains("redacted"), "{rendered}");
        assert!(rendered.contains("1024"), "{rendered}");
        // The private exponent's most significant limb must not be anywhere in it.
        assert!(!rendered.contains("2503"), "{rendered}");
        Ok(())
    }
}
