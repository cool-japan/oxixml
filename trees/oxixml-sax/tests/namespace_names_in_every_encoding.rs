//! The namespace names reported for a document's elements and attributes are
//! those of its UTF-8 form in every encoding, characters that encoding cannot
//! represent included, with the well-formedness checks on and off.
#![cfg(feature = "encoding")]

use std::fmt::Write as _;

use oxixml_sax::{Attributes, ContentHandler, Handlers, SaxError, XMLReader};

/// `body` after a declaration that names `encoding`. Every body here is ASCII,
/// so its bytes are the same in all the encodings used.
fn document(encoding: &str, body: &str) -> Vec<u8> {
    format!("<?xml version='1.0' encoding='{encoding}'?>{body}").into_bytes()
}

/// The namespace name and local name of every element and attribute reported.
#[derive(Default)]
struct Names(String);

impl ContentHandler for Names {
    fn start_element(
        &mut self,
        uri: Option<&str>,
        local_name: &str,
        _qname: &str,
        attributes: &Attributes,
    ) -> Result<(), SaxError> {
        let _ = write!(self.0, "<{{{}}}{local_name}", uri.unwrap_or_default());
        for attribute in attributes.iter() {
            let _ = write!(
                self.0,
                " {{{}}}{}",
                attribute.uri.as_deref().unwrap_or_default(),
                attribute.local_name
            );
        }
        self.0.push('>');
        Ok(())
    }
}

fn read(bytes: &[u8], check: bool) -> String {
    let mut reader = XMLReader::new();
    reader.xml_config_mut().check_well_formedness = check;
    let mut names = Names::default();
    let result = {
        let mut handlers = Handlers::default().with_content(&mut names);
        reader.parse(bytes, &mut handlers)
    };
    match result {
        Ok(()) => names.0,
        Err(error) => format!("{} error: {error}", names.0),
    }
}

/// What `body` reports in `encoding` and in UTF-8, which must agree.
fn in_both_forms(encoding: &str, body: &str, check: bool) -> String {
    let encoded = read(&document(encoding, body), check);
    assert_eq!(
        encoded,
        read(&document("UTF-8", body), check),
        "{encoding}, check {check}: {body}"
    );
    encoded
}

#[test]
fn a_name_the_encoding_cannot_represent_is_the_name_of_the_utf8_form() {
    for check in [false, true] {
        assert_eq!(
            in_both_forms(
                "ISO-8859-1",
                "<r xmlns:p='urn:&#x4e2d;'><p:e p:a='1'/></r>",
                check
            ),
            "<{}r><{urn:\u{4e2d}}e {urn:\u{4e2d}}a>"
        );
    }
}

#[test]
fn one_name_spelled_two_ways_is_one_namespace_in_every_encoding() {
    let body = "<r xmlns:p='urn:&#x4e2d;' xmlns:q='urn:&#20013;' p:a='1' q:a='2'/>";
    for encoding in ["ISO-8859-1", "windows-1252", "Shift_JIS", "EUC-JP"] {
        assert_eq!(
            in_both_forms(encoding, body, false),
            "<{}r {urn:\u{4e2d}}a {urn:\u{4e2d}}a>"
        );
        assert!(
            in_both_forms(encoding, body, true).contains("`q:a` is specified more than once"),
            "{encoding}"
        );
    }
}

/// The Shift_JIS and EUC-JP encoders write U+00A5 as the byte of `\` and U+2212
/// as U+FF0D; in ISO-8859-1 the UTF-8 bytes of `urn:中` spell `urn:ä¸­`.
#[test]
fn names_an_encoding_would_change_or_confuse_are_those_of_the_utf8_form() {
    for encoding in ["Shift_JIS", "EUC-JP"] {
        for check in [false, true] {
            assert_eq!(
                in_both_forms(
                    encoding,
                    "<r xmlns:p='urn:&#xA5;' xmlns:q='urn:\\' xmlns:m='urn:&#x2212;' \
                     p:a='1' q:a='2' m:a='3'/>",
                    check
                ),
                "<{}r {urn:\u{a5}}a {urn:\\}a {urn:\u{2212}}a>"
            );
        }
    }
    for check in [false, true] {
        assert_eq!(
            in_both_forms(
                "ISO-8859-1",
                "<r xmlns:p='urn:&#x4e2d;' xmlns:q='urn:&#xE4;&#xB8;&#xAD;' p:a='1' q:a='2'>\
                 <x xmlns:s='urn:&#x4e2d;'/><s:y xmlns:s='urn:&#xE4;&#xB8;&#xAD;'/></r>",
                check
            ),
            "<{}r {urn:\u{4e2d}}a {urn:\u{e4}\u{b8}\u{ad}}a><{}x><{urn:\u{e4}\u{b8}\u{ad}}y>"
        );
    }
}
