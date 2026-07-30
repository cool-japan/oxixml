//! A minimal DER reader, just enough to get an RSA key out of the encodings
//! that turn up inside a `<ds:KeyInfo>`.
//!
//! Four shapes are recognised, all of them
//! [X.690](https://www.itu.int/rec/T-REC-X.690) Distinguished Encoding Rules:
//!
//! | shape | where it appears |
//! |---|---|
//! | `SubjectPublicKeyInfo` ([RFC 5280 §4.1](https://www.rfc-editor.org/rfc/rfc5280#section-4.1)) | `<dsig11:DEREncodedKeyValue>` |
//! | `Certificate` ([RFC 5280 §4.1](https://www.rfc-editor.org/rfc/rfc5280#section-4.1)) | `<ds:X509Certificate>` |
//! | `RSAPublicKey` ([RFC 8017 App. A.1.1](https://www.rfc-editor.org/rfc/rfc8017#appendix-A.1.1)) | inside both of the above |
//! | `RSAPrivateKey` / PKCS#8 `PrivateKeyInfo` | keys handed to [`crate::sign`] |
//!
//! Nothing here validates a certificate: no signature chain, no validity dates,
//! no name constraints. The certificate is treated purely as a *container* for a
//! public key, which is exactly what XML Signature core validation needs —
//! deciding whether that key is *trusted* is the caller's job, done in the
//! [`KeySelector`](crate::KeySelector).
//!
//! The reader is strict in the ways that matter for security: lengths must be
//! minimally encoded, an INTEGER must not have a redundant leading octet, and
//! every structure must be consumed exactly.

/// A cursor over DER octets.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Der<'a> {
    input: &'a [u8],
    position: usize,
}

/// A DER tag byte.
pub(crate) mod tag {
    /// `INTEGER`.
    pub(crate) const INTEGER: u8 = 0x02;
    /// `BIT STRING`.
    pub(crate) const BIT_STRING: u8 = 0x03;
    /// `OCTET STRING`.
    pub(crate) const OCTET_STRING: u8 = 0x04;
    /// `NULL`.
    pub(crate) const NULL: u8 = 0x05;
    /// `OBJECT IDENTIFIER`.
    pub(crate) const OID: u8 = 0x06;
    /// `SEQUENCE` (constructed).
    pub(crate) const SEQUENCE: u8 = 0x30;
    /// `[0]` constructed, context-specific — the X.509 `version` wrapper.
    pub(crate) const CONTEXT_0: u8 = 0xa0;
}

/// The OID `1.2.840.113549.1.1.1` (`rsaEncryption`), DER-encoded contents.
pub(crate) const RSA_ENCRYPTION_OID: &[u8] =
    &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

/// What went wrong while reading DER.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DerError {
    /// The input ended in the middle of a value.
    Truncated,
    /// A tag other than the one the grammar requires.
    UnexpectedTag {
        /// The tag the grammar wanted.
        expected: u8,
        /// The tag that was there.
        found: u8,
    },
    /// A length that is not the shortest encoding, or one that does not fit in
    /// a `usize`.
    BadLength,
    /// An INTEGER with a redundant leading `0x00`/`0xff`, or a negative one
    /// where the grammar requires an unsigned value.
    BadInteger,
    /// A BIT STRING whose unused-bit count is not zero.
    UnalignedBitString,
    /// Octets left over after the outermost structure.
    TrailingData,
    /// The key is not RSA.
    NotRsa,
}

impl std::fmt::Display for DerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("the DER encoding ends in the middle of a value"),
            Self::UnexpectedTag { expected, found } => {
                write!(f, "expected DER tag {expected:#04x}, found {found:#04x}")
            }
            Self::BadLength => f.write_str("a DER length is not minimally encoded"),
            Self::BadInteger => f.write_str("a DER INTEGER is negative or not minimally encoded"),
            Self::UnalignedBitString => {
                f.write_str("a DER BIT STRING has a non-zero unused-bit count")
            }
            Self::TrailingData => f.write_str("octets remain after the DER structure"),
            Self::NotRsa => f.write_str("the key is not an RSA key"),
        }
    }
}

type DerResult<T> = Result<T, DerError>;

impl<'a> Der<'a> {
    /// Wraps a slice.
    pub(crate) const fn new(input: &'a [u8]) -> Self {
        Self { input, position: 0 }
    }

    /// Whether every octet has been consumed.
    pub(crate) const fn is_empty(&self) -> bool {
        self.position >= self.input.len()
    }

    /// Fails unless every octet has been consumed.
    pub(crate) fn finish(&self) -> DerResult<()> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(DerError::TrailingData)
        }
    }

    fn take(&mut self, len: usize) -> DerResult<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or(DerError::BadLength)?;
        let slice = self
            .input
            .get(self.position..end)
            .ok_or(DerError::Truncated)?;
        self.position = end;
        Ok(slice)
    }

    fn peek_tag(&self) -> DerResult<u8> {
        self.input
            .get(self.position)
            .copied()
            .ok_or(DerError::Truncated)
    }

    /// Reads one TLV with the given tag and returns its contents.
    pub(crate) fn read(&mut self, expected: u8) -> DerResult<&'a [u8]> {
        let found = self.peek_tag()?;
        if found != expected {
            return Err(DerError::UnexpectedTag { expected, found });
        }
        self.position += 1;
        let len = self.read_length()?;
        self.take(len)
    }

    /// Reads one TLV with the given tag, returning [`None`] (and consuming
    /// nothing) if the next tag is different.
    pub(crate) fn read_optional(&mut self, expected: u8) -> DerResult<Option<&'a [u8]>> {
        if self.is_empty() || self.peek_tag()? != expected {
            return Ok(None);
        }
        self.read(expected).map(Some)
    }

    /// Reads a `SEQUENCE` and returns a reader over its contents.
    pub(crate) fn read_sequence(&mut self) -> DerResult<Der<'a>> {
        self.read(tag::SEQUENCE).map(Der::new)
    }

    fn read_length(&mut self) -> DerResult<usize> {
        let first = *self.input.get(self.position).ok_or(DerError::Truncated)?;
        self.position += 1;
        if first < 0x80 {
            return Ok(usize::from(first));
        }
        if first == 0x80 || first == 0xff {
            // Indefinite length and the reserved form are both illegal in DER.
            return Err(DerError::BadLength);
        }
        let count = usize::from(first & 0x7f);
        if count > core::mem::size_of::<usize>() {
            return Err(DerError::BadLength);
        }
        let octets = self.take(count)?;
        if octets.first().copied() == Some(0) {
            // A leading zero means the length was not minimally encoded.
            return Err(DerError::BadLength);
        }
        let mut value = 0_usize;
        for byte in octets {
            value = value.checked_shl(8).ok_or(DerError::BadLength)? | usize::from(*byte);
        }
        if value < 0x80 {
            return Err(DerError::BadLength);
        }
        Ok(value)
    }

    /// Reads an `INTEGER` and returns its magnitude, big-endian, with the DER
    /// sign octet removed.
    pub(crate) fn read_unsigned_integer(&mut self) -> DerResult<&'a [u8]> {
        let contents = self.read(tag::INTEGER)?;
        let first = contents.first().copied().ok_or(DerError::BadInteger)?;
        if first & 0x80 != 0 {
            // Negative: not an unsigned value.
            return Err(DerError::BadInteger);
        }
        if contents.len() > 1 {
            let second = contents.get(1).copied().ok_or(DerError::BadInteger)?;
            if first == 0x00 && second & 0x80 == 0 {
                return Err(DerError::BadInteger);
            }
        }
        Ok(if first == 0x00 && contents.len() > 1 {
            contents.get(1..).unwrap_or_default()
        } else {
            contents
        })
    }

    /// Reads a `BIT STRING` whose unused-bit count must be zero.
    pub(crate) fn read_bit_string(&mut self) -> DerResult<&'a [u8]> {
        let contents = self.read(tag::BIT_STRING)?;
        match contents.split_first() {
            Some((0, rest)) => Ok(rest),
            Some(_) => Err(DerError::UnalignedBitString),
            None => Err(DerError::Truncated),
        }
    }

    /// Skips one TLV of any tag.
    pub(crate) fn skip_any(&mut self) -> DerResult<()> {
        let _tag = self.peek_tag()?;
        self.position += 1;
        let len = self.read_length()?;
        self.take(len)?;
        Ok(())
    }
}

/// An RSA public key recovered from DER: `(modulus, exponent)`, big-endian.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RsaPublicComponents {
    /// The modulus `n`.
    pub(crate) modulus: Vec<u8>,
    /// The public exponent `e`.
    pub(crate) exponent: Vec<u8>,
}

/// An RSA private key recovered from DER.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RsaPrivateComponents {
    /// The modulus `n`.
    pub(crate) modulus: Vec<u8>,
    /// The public exponent `e`.
    pub(crate) public_exponent: Vec<u8>,
    /// The private exponent `d`.
    pub(crate) private_exponent: Vec<u8>,
}

/// Parses a PKCS#1 `RSAPublicKey ::= SEQUENCE { modulus INTEGER, publicExponent INTEGER }`.
pub(crate) fn parse_rsa_public_key(input: &[u8]) -> DerResult<RsaPublicComponents> {
    let mut outer = Der::new(input);
    let mut sequence = outer.read_sequence()?;
    outer.finish()?;
    let modulus = sequence.read_unsigned_integer()?.to_vec();
    let exponent = sequence.read_unsigned_integer()?.to_vec();
    sequence.finish()?;
    Ok(RsaPublicComponents { modulus, exponent })
}

/// Parses a `SubjectPublicKeyInfo` and returns the RSA key inside it.
pub(crate) fn parse_subject_public_key_info(input: &[u8]) -> DerResult<RsaPublicComponents> {
    let mut outer = Der::new(input);
    let mut spki = outer.read_sequence()?;
    outer.finish()?;
    expect_rsa_algorithm(&mut spki)?;
    let key = spki.read_bit_string()?;
    spki.finish()?;
    parse_rsa_public_key(key)
}

/// Parses an X.509 `Certificate` and returns the RSA `subjectPublicKey`.
///
/// Only the path down to `tbsCertificate.subjectPublicKeyInfo` is walked; the
/// signature and every extension are skipped. See the module documentation for
/// why that is the right amount of parsing here.
pub(crate) fn parse_certificate_public_key(input: &[u8]) -> DerResult<RsaPublicComponents> {
    let mut outer = Der::new(input);
    let mut certificate = outer.read_sequence()?;
    outer.finish()?;
    let tbs = certificate.read(tag::SEQUENCE)?;
    let mut tbs = Der::new(tbs);
    // version [0] EXPLICIT Version DEFAULT v1
    tbs.read_optional(tag::CONTEXT_0)?;
    tbs.read_unsigned_integer()?; // serialNumber
    tbs.skip_any()?; // signature (AlgorithmIdentifier)
    tbs.skip_any()?; // issuer
    tbs.skip_any()?; // validity
    tbs.skip_any()?; // subject
    let mut spki = tbs.read_sequence()?;
    expect_rsa_algorithm(&mut spki)?;
    let key = spki.read_bit_string()?;
    spki.finish()?;
    parse_rsa_public_key(key)
}

/// Parses a PKCS#1 `RSAPrivateKey`, or a PKCS#8 `PrivateKeyInfo` wrapping one.
pub(crate) fn parse_rsa_private_key(input: &[u8]) -> DerResult<RsaPrivateComponents> {
    let mut outer = Der::new(input);
    let mut sequence = outer.read_sequence()?;
    outer.finish()?;
    let version = sequence.read_unsigned_integer()?;
    // PKCS#8 has an AlgorithmIdentifier where PKCS#1 has the modulus.
    if sequence.peek_tag() == Ok(tag::SEQUENCE) {
        if version != [0] {
            return Err(DerError::BadInteger);
        }
        let mut algorithm = sequence.read_sequence()?;
        expect_rsa_oid(&mut algorithm)?;
        let inner = sequence.read(tag::OCTET_STRING)?;
        return parse_rsa_private_key(inner);
    }
    let modulus = sequence.read_unsigned_integer()?.to_vec();
    let public_exponent = sequence.read_unsigned_integer()?.to_vec();
    let private_exponent = sequence.read_unsigned_integer()?.to_vec();
    // primes, exponents and the coefficient follow; the plain (non-CRT)
    // exponentiation this crate performs does not need them.
    Ok(RsaPrivateComponents {
        modulus,
        public_exponent,
        private_exponent,
    })
}

/// Consumes an `AlgorithmIdentifier` and fails unless it is `rsaEncryption`.
fn expect_rsa_algorithm(reader: &mut Der<'_>) -> DerResult<()> {
    let mut algorithm = reader.read_sequence()?;
    expect_rsa_oid(&mut algorithm)
}

fn expect_rsa_oid(algorithm: &mut Der<'_>) -> DerResult<()> {
    let oid = algorithm.read(tag::OID)?;
    if oid != RSA_ENCRYPTION_OID {
        return Err(DerError::NotRsa);
    }
    // parameters: NULL for rsaEncryption, absent in some encoders.
    algorithm.read_optional(tag::NULL)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkey;

    #[test]
    fn spki_and_bare_public_key_agree() -> Result<(), DerError> {
        let from_spki = parse_subject_public_key_info(&testkey::bytes(testkey::SPKI_BASE64))?;
        let bare = parse_rsa_public_key(&testkey::bytes(testkey::RSA_PUBLIC_KEY_BASE64))?;
        assert_eq!(from_spki, bare);
        assert_eq!(from_spki.modulus, testkey::bytes(testkey::MODULUS_BASE64));
        assert_eq!(from_spki.exponent, [0x01, 0x00, 0x01]);
        Ok(())
    }

    #[test]
    fn a_certificate_yields_the_same_key() -> Result<(), DerError> {
        let from_certificate =
            parse_certificate_public_key(&testkey::bytes(testkey::CERTIFICATE_BASE64))?;
        assert_eq!(
            from_certificate.modulus,
            testkey::bytes(testkey::MODULUS_BASE64)
        );
        assert_eq!(from_certificate.exponent, [0x01, 0x00, 0x01]);
        Ok(())
    }

    #[test]
    fn pkcs1_and_pkcs8_private_keys_agree() -> Result<(), DerError> {
        let pkcs1 = parse_rsa_private_key(&testkey::bytes(testkey::RSA_PRIVATE_KEY_BASE64))?;
        let pkcs8 = parse_rsa_private_key(&testkey::bytes(testkey::PKCS8_PRIVATE_KEY_BASE64))?;
        assert_eq!(pkcs1, pkcs8);
        assert_eq!(
            pkcs1.private_exponent,
            testkey::bytes(testkey::PRIVATE_EXPONENT_BASE64)
        );
        Ok(())
    }

    #[test]
    fn a_non_minimal_length_is_rejected() {
        // 0x81 0x01 encodes the length 1 in the long form, which DER forbids.
        let input = [tag::SEQUENCE, 0x81, 0x01, 0x05];
        assert_eq!(
            Der::new(&input).read_sequence().err(),
            Some(DerError::BadLength)
        );
    }

    #[test]
    fn a_non_minimal_integer_is_rejected() {
        let input = [tag::INTEGER, 0x02, 0x00, 0x01];
        assert_eq!(
            Der::new(&input).read_unsigned_integer(),
            Err(DerError::BadInteger)
        );
    }

    #[test]
    fn a_negative_integer_is_rejected() {
        let input = [tag::INTEGER, 0x01, 0xff];
        assert_eq!(
            Der::new(&input).read_unsigned_integer(),
            Err(DerError::BadInteger)
        );
    }

    #[test]
    fn a_truncated_value_is_rejected() {
        let input = [tag::SEQUENCE, 0x05, 0x00];
        assert_eq!(
            Der::new(&input).read_sequence().err(),
            Some(DerError::Truncated)
        );
    }

    #[test]
    fn a_non_rsa_algorithm_is_rejected() {
        // id-ecPublicKey (1.2.840.10045.2.1) instead of rsaEncryption.
        let spki = [
            0x30, 0x0d, 0x30, 0x0b, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x05,
            0x00,
        ];
        assert_eq!(parse_subject_public_key_info(&spki), Err(DerError::NotRsa));
    }

    #[test]
    fn trailing_data_after_the_structure_is_rejected() {
        let mut input = testkey::bytes(testkey::SPKI_BASE64);
        input.push(0x00);
        assert_eq!(
            parse_subject_public_key_info(&input),
            Err(DerError::TrailingData)
        );
    }
}
