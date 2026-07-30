//! The cryptography XML Signature needs, built from `oxixml-support` primitives.
//!
//! Nothing in here is exported: the crate's public surface talks about
//! [`DigestAlgorithm`](crate::DigestAlgorithm) and
//! [`VerificationKey`](crate::VerificationKey), never about padding schemes.
//! The submodules are:
//!
//! * [`digest`] — SHA-1/224/256/384/512 and HMAC dispatch, plus the
//!   constant-time comparison every digest check goes through;
//! * [`pkcs1`] — EMSA-PKCS1-v1_5 and the RSA signature primitives;
//! * [`der`] — the small DER reader that pulls an RSA key out of a
//!   `SubjectPublicKeyInfo`, an X.509 certificate or a PKCS#1/PKCS#8 private key.

pub(crate) mod der;
pub(crate) mod digest;
pub(crate) mod pkcs1;
