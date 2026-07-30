//! Known-answer tests that need no external suite.
//!
//! Two of the W3C XML Signature 1.1 interoperability documents are embedded
//! here verbatim, so that the cryptographic path has independent coverage even
//! when `OXIXML_XML_SUITES_DIR` is not configured. Both were produced by
//! Oracle's JSR-105 implementation for the
//! [XML Security 1.1 interop round](https://www.w3.org/TR/xmldsig-core1/); they
//! are reproduced for testing only.
//!
//! Together they pin down every step of verification against an implementation
//! that shares no code with this one:
//!
//! * Canonical XML 1.0 over a `<ds:SignedInfo>` subset, including the namespace
//!   declaration inherited from the enclosing `<ds:Signature>` and the
//!   attribute reordering (`Type` before `URI`);
//! * shortname-XPointer dereferencing of `URI="#DSig.Object_…"` against an `Id`
//!   attribute that no DTD declares;
//! * SHA-1 and SHA-256 digests over the canonical form of that subtree;
//! * HMAC-SHA-256, and RSASSA-PKCS1-v1_5 with its `DigestInfo` prefix and
//!   `0x00 0x01 ff… 0x00` padding, against a 1024-bit key given as
//!   `<ds:Modulus>`/`<ds:Exponent>`.

mod common;

use oxixml_dsig::{
    DigestAlgorithm, SharedSecret, Signature, SignatureAlgorithm, UntrustedKeyInfo, Verifier,
};

use common::{INTEROP_HMAC_SECRET, parse, tamper_text};

/// `signature-enveloping-hmac-sha256.xml` from the Oracle interop set.
const HMAC_SHA256: &str = concat!(
    r##"<dsig:Signature xmlns:dsig="http://www.w3.org/2000/09/xmldsig#">"##,
    r##"<dsig:SignedInfo>"##,
    r##"<dsig:CanonicalizationMethod Algorithm="http://www.w3.org/TR/2001/REC-xml-c14n-20010315"/>"##,
    r##"<dsig:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#hmac-sha256"/>"##,
    r##"<dsig:Reference URI="#DSig.Object_I08V3cMJvHneFuSSVRb87A22" Type="http://www.w3.org/2000/09/xmldsig#Object">"##,
    r##"<dsig:DigestMethod Algorithm="http://www.w3.org/2000/09/xmldsig#sha1"/>"##,
    r##"<dsig:DigestValue>myrT5qEfA7Wemy2WONCZG66c5QE=</dsig:DigestValue>"##,
    r##"</dsig:Reference></dsig:SignedInfo>"##,
    r##"<dsig:SignatureValue>s8ntBS/35iYGZYg16NrU4vwxdUufDXw/YVN5E9AIUK0=</dsig:SignatureValue>"##,
    r##"<dsig:Object Id="DSig.Object_I08V3cMJvHneFuSSVRb87A22" MimeType="text/xml">"##,
    r##"<Web>up up and away</Web></dsig:Object></dsig:Signature>"##,
);

/// `signature-enveloping-rsa-sha256.xml` from the Oracle interop set.
const RSA_SHA256: &str = concat!(
    r##"<dsig:Signature xmlns:dsig="http://www.w3.org/2000/09/xmldsig#">"##,
    r##"<dsig:SignedInfo>"##,
    r##"<dsig:CanonicalizationMethod Algorithm="http://www.w3.org/TR/2001/REC-xml-c14n-20010315"/>"##,
    r##"<dsig:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#rsa-sha256"/>"##,
    r##"<dsig:Reference URI="#DSig.Object_gdHd5sa901sX14P1Fv8QJA22" Type="http://www.w3.org/2000/09/xmldsig#Object">"##,
    r##"<dsig:DigestMethod Algorithm="http://www.w3.org/2000/09/xmldsig#sha1"/>"##,
    r##"<dsig:DigestValue>a8uS43VzNNwzLOM6wHczXPq906w=</dsig:DigestValue>"##,
    r##"</dsig:Reference></dsig:SignedInfo>"##,
    r##"<dsig:SignatureValue>a1MU1N6mcju2/bp2sp7017z4fUumuz0cprBLhCL/aZDYnryDAX+ztBQjtPxky"##,
    r##"CsS92wgd3ractNxosoU3M0XljZqs1/x9B8bWOYwhh4+B0FOTwHSzLApsPqes8SJie1N71UyQN+QT"##,
    r##"vsW2SnLhDIF4J0ZQ0bSVsNKDpRLNg0tYCQ=</dsig:SignatureValue>"##,
    r##"<dsig:KeyInfo><dsig:KeyValue><dsig:RSAKeyValue><dsig:Modulus>"##,
    r##"gIb6nAB9oS/AI5jIj6WymvQhRxiMlE07G4abmMliYi5zWzvaFE2tnU+RZIBgtoXcgDEIU/vsLQut"##,
    r##"7nzCn9mHxC8JEaV4D4U91j64AyZakShqJw7qjJfqUxxPL0yJv2oFiouPDjGuJ9JPi0NrsZq+yfWf"##,
    r##"M54s4b9SNkcOIVMybZU=</dsig:Modulus><dsig:Exponent>AQAB</dsig:Exponent>"##,
    r##"</dsig:RSAKeyValue></dsig:KeyValue></dsig:KeyInfo>"##,
    r##"<dsig:Object Id="DSig.Object_gdHd5sa901sX14P1Fv8QJA22" MimeType="text/xml">"##,
    r##"<Web>up up and away</Web></dsig:Object></dsig:Signature>"##,
);

/// The canonical form of the HMAC document's `<ds:SignedInfo>`, which is what
/// the MAC is computed over. Pinning it makes a canonicalization regression
/// point at canonicalization instead of at the cryptography.
const HMAC_CANONICAL_SIGNED_INFO: &str = concat!(
    r##"<dsig:SignedInfo xmlns:dsig="http://www.w3.org/2000/09/xmldsig#">"##,
    r##"<dsig:CanonicalizationMethod Algorithm="http://www.w3.org/TR/2001/REC-xml-c14n-20010315">"##,
    r##"</dsig:CanonicalizationMethod>"##,
    r##"<dsig:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#hmac-sha256">"##,
    r##"</dsig:SignatureMethod>"##,
    r##"<dsig:Reference Type="http://www.w3.org/2000/09/xmldsig#Object" URI="#DSig.Object_I08V3cMJvHneFuSSVRb87A22">"##,
    r##"<dsig:DigestMethod Algorithm="http://www.w3.org/2000/09/xmldsig#sha1">"##,
    r##"</dsig:DigestMethod>"##,
    r##"<dsig:DigestValue>myrT5qEfA7Wemy2WONCZG66c5QE=</dsig:DigestValue>"##,
    r##"</dsig:Reference></dsig:SignedInfo>"##,
);

#[test]
fn the_hmac_sha256_interop_document_verifies() -> Result<(), Box<dyn std::error::Error>> {
    let document = parse(HMAC_SHA256);
    let signature = Signature::find(&document)?;
    assert_eq!(
        signature.signed_info().signature_method().algorithm(),
        SignatureAlgorithm::HmacSha256
    );
    assert_eq!(
        signature
            .signed_info()
            .references()
            .next()
            .map(|reference| reference.digest_algorithm()),
        Some(DigestAlgorithm::Sha1)
    );

    let result = Verifier::new().verify(
        &document,
        &signature,
        &SharedSecret::new(INTEROP_HMAC_SECRET.to_vec()),
    )?;
    assert!(result.core_valid());
    assert!(result.signature_valid());
    assert_eq!(result.references().len(), 1);

    // The canonical SignedInfo is byte-for-byte what the Recommendation asks
    // for: the inherited `xmlns:dsig`, expanded empty elements, and attributes
    // sorted so that `Type` precedes `URI`.
    assert_eq!(
        String::from_utf8(result.canonical_signed_info().to_vec())?,
        HMAC_CANONICAL_SIGNED_INFO
    );
    Ok(())
}

#[test]
fn the_rsa_sha256_interop_document_verifies() -> Result<(), Box<dyn std::error::Error>> {
    let document = parse(RSA_SHA256);
    let signature = Signature::find(&document)?;
    assert_eq!(
        signature.signed_info().signature_method().algorithm(),
        SignatureAlgorithm::RsaSha256
    );

    let key = signature
        .key_info()
        .and_then(oxixml_dsig::KeyInfo::rsa_public_key)
        .expect("the KeyInfo carries an RSAKeyValue");
    assert_eq!(key.modulus_bits(), 1024);
    assert_eq!(key.exponent(), [0x01, 0x00, 0x01]);

    let result = Verifier::new().verify(&document, &signature, &UntrustedKeyInfo)?;
    assert!(result.core_valid());
    Ok(())
}

#[test]
fn a_tampered_payload_breaks_the_reference_not_the_signature()
-> Result<(), Box<dyn std::error::Error>> {
    for (name, source) in [("hmac", HMAC_SHA256), ("rsa", RSA_SHA256)] {
        let mut document = parse(source);
        let web = common::element_named(&document, "Web");
        tamper_text(&mut document, web);

        let signature = Signature::find(&document)?;
        let result = if name == "hmac" {
            Verifier::new().verify(
                &document,
                &signature,
                &SharedSecret::new(INTEROP_HMAC_SECRET.to_vec()),
            )?
        } else {
            Verifier::new().verify(&document, &signature, &UntrustedKeyInfo)?
        };
        assert!(!result.core_valid(), "{name}");
        assert!(result.signature_valid(), "{name}: SignedInfo was untouched");
        assert!(
            result.references().all(|reference| !reference.valid()),
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn a_tampered_digest_value_breaks_the_signature_not_the_reference()
-> Result<(), Box<dyn std::error::Error>> {
    // Rewriting the DigestValue to match the tampered payload is the obvious
    // forgery, and it is exactly what the signature over SignedInfo prevents.
    let mut document = parse(HMAC_SHA256);
    let web = common::element_named(&document, "Web");
    tamper_text(&mut document, web);

    let digest_node = Signature::find(&document)?
        .signed_info()
        .references()
        .next()
        .map(oxixml_dsig::Reference::digest_value_node)
        .expect("a Reference");

    // Recompute what the DigestValue would have to be, by asking the verifier.
    let signature = Signature::find(&document)?;
    let result = Verifier::new().verify(
        &document,
        &signature,
        &SharedSecret::new(INTEROP_HMAC_SECRET.to_vec()),
    )?;
    let forged = result
        .references()
        .next()
        .and_then(|reference| reference.computed_digest())
        .expect("a computed digest")
        .to_vec();
    document.set_text_content(digest_node, oxixml_text::base64::base64_encode(&forged))?;

    let signature = Signature::find(&document)?;
    let result = Verifier::new().verify(
        &document,
        &signature,
        &SharedSecret::new(INTEROP_HMAC_SECRET.to_vec()),
    )?;
    assert!(
        result.references().all(|reference| reference.valid()),
        "the forged digest matches the tampered payload"
    );
    assert!(!result.signature_valid(), "but SignedInfo no longer MACs");
    assert!(!result.core_valid());
    Ok(())
}

#[test]
fn the_rsa_document_does_not_verify_under_a_different_key() -> Result<(), Box<dyn std::error::Error>>
{
    // The 1024-bit key of the interop document, with one bit of the modulus
    // flipped: still a plausible RSA key, but not the signer's.
    let document = parse(RSA_SHA256);
    let signature = Signature::find(&document)?;
    let genuine = signature
        .key_info()
        .and_then(oxixml_dsig::KeyInfo::rsa_public_key)
        .expect("an RSAKeyValue");
    let mut modulus = genuine.modulus().to_vec();
    if let Some(byte) = modulus.get_mut(1) {
        *byte ^= 0x01;
    }
    let impostor = oxixml_dsig::RsaPublicKey::from_components(&modulus, genuine.exponent())?;

    let result =
        Verifier::new().verify(&document, &signature, &oxixml_dsig::FixedKey::rsa(impostor))?;
    assert!(!result.signature_valid());
    assert!(result.references().all(|reference| reference.valid()));
    Ok(())
}
