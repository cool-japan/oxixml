//! A namespace name is the normalized value of its declaration in a document in
//! any encoding, characters that encoding cannot represent included: the
//! namespace-aware reader resolves the names of such a document to what it
//! resolves those of the document's UTF-8 form to, and finds the same pairs of
//! attributes sharing an expanded name.
#![cfg(feature = "encoding")]

use oxixml_xml::errors::{Error, WellFormedError};
use oxixml_xml::events::Event;
use oxixml_xml::name::ResolveResult;
use oxixml_xml::reader::NsReader;

/// `body` in `encoding`, after a declaration that names it. Every body here is
/// ASCII, so its bytes are the same in all the encodings used.
fn document(encoding: &str, body: &str) -> Vec<u8> {
    format!("<?xml version='1.0' encoding='{encoding}'?>{body}").into_bytes()
}

/// `{namespace}local` for every element and attribute of `document`, the
/// namespace name decoded as the resolver holds it.
fn expanded_names(document: &[u8], check: bool) -> Result<Vec<String>, Error> {
    let mut reader = NsReader::from_reader(document);
    reader.config_mut().check_well_formedness = check;
    let mut names = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let start = match reader.read_event_into(&mut buf)? {
            Event::Start(start) | Event::Empty(start) => start,
            Event::Eof => return Ok(names),
            _ => continue,
        };
        let mut resolved = vec![reader.resolve_element(start.name())];
        for attribute in start.attributes() {
            resolved.push(reader.resolve_attribute(attribute?.key));
        }
        for (namespace, local) in resolved {
            let namespace = match namespace {
                ResolveResult::Bound(namespace) => reader
                    .resolver()
                    .decode_namespace(namespace, reader.decoder())?
                    .into_owned(),
                ResolveResult::Unbound => String::new(),
                ResolveResult::Unknown(prefix) => format!("unknown {prefix:?}"),
            };
            names.push(format!(
                "{{{namespace}}}{}",
                String::from_utf8_lossy(local.as_ref())
            ));
        }
    }
}

/// What `body` resolves to in `encoding` and in UTF-8, which must agree, with
/// the checks on and off.
fn in_both_forms(encoding: &str, body: &str, check: bool) -> Result<Vec<String>, Error> {
    let encoded = expanded_names(&document(encoding, body), check);
    let utf8 = expanded_names(&document("UTF-8", body), check);
    assert_eq!(
        format!("{encoded:?}"),
        format!("{utf8:?}"),
        "{encoding}, check {check}: {body}"
    );
    encoded
}

#[test]
fn a_name_the_encoding_cannot_represent_resolves_as_in_utf8() -> Result<(), Error> {
    for check in [false, true] {
        let names = in_both_forms(
            "ISO-8859-1",
            "<r xmlns:p='urn:&#x4e2d;'><p:e p:a='1'/></r>",
            check,
        )?;
        assert_eq!(
            names,
            [
                "{}r",
                "{http://www.w3.org/2000/xmlns/}p",
                "{urn:\u{4e2d}}e",
                "{urn:\u{4e2d}}a"
            ]
        );
    }
    Ok(())
}

#[test]
fn one_name_spelled_two_ways_is_one_namespace_in_every_encoding() -> Result<(), Error> {
    let body = "<r xmlns:p='urn:&#x4e2d;' xmlns:q='urn:&#20013;' p:a='1' q:a='2'/>";
    for encoding in ["ISO-8859-1", "windows-1252", "Shift_JIS", "EUC-JP"] {
        let names = in_both_forms(encoding, body, false)?;
        assert_eq!(
            names[3..],
            ["{urn:\u{4e2d}}a", "{urn:\u{4e2d}}a"],
            "{encoding}"
        );
        let refused = expanded_names(&document(encoding, body), true);
        assert!(
            matches!(
                refused,
                Err(Error::NotWellFormed(WellFormedError::DuplicateAttribute(ref name))) if name == "q:a"
            ),
            "{encoding}: {refused:?}"
        );
    }
    Ok(())
}

/// The Shift_JIS and EUC-JP encoders write U+00A5 as the byte of `\`, and
/// U+2212 as U+FF0D: a namespace name holding either is not the name the
/// encoder's bytes would spell.
#[test]
fn a_name_an_encoder_would_change_resolves_as_in_utf8() -> Result<(), Error> {
    for encoding in ["Shift_JIS", "EUC-JP"] {
        for check in [false, true] {
            let names = in_both_forms(
                encoding,
                "<r xmlns:p='urn:&#xA5;' xmlns:q='urn:\\' xmlns:m='urn:&#x2212;' \
                 xmlns:w='urn:&#xFF0D;' p:a='1' q:a='2' m:a='3' w:a='4'/>",
                check,
            )?;
            assert_eq!(
                names[5..],
                [
                    "{urn:\u{a5}}a",
                    "{urn:\\}a",
                    "{urn:\u{2212}}a",
                    "{urn:\u{ff0d}}a"
                ],
                "{encoding}"
            );
        }
    }
    Ok(())
}

/// In ISO-8859-1 the UTF-8 bytes of `urn:中` spell `urn:ä¸­`: the two are
/// different namespaces, whether in scope together or one after the other.
#[test]
fn names_with_the_same_bytes_in_two_encodings_stay_apart() -> Result<(), Error> {
    for check in [false, true] {
        let names = in_both_forms(
            "ISO-8859-1",
            "<r xmlns:p='urn:&#x4e2d;' xmlns:q='urn:&#xE4;&#xB8;&#xAD;' p:a='1' q:a='2'>\
             <x xmlns:s='urn:&#x4e2d;'/><s:y xmlns:s='urn:&#xE4;&#xB8;&#xAD;'/></r>",
            check,
        )?;
        assert_eq!(
            names[3..],
            [
                "{urn:\u{4e2d}}a",
                "{urn:\u{e4}\u{b8}\u{ad}}a",
                "{}x",
                "{http://www.w3.org/2000/xmlns/}s",
                "{urn:\u{e4}\u{b8}\u{ad}}y",
                "{http://www.w3.org/2000/xmlns/}s"
            ]
        );
    }
    Ok(())
}
