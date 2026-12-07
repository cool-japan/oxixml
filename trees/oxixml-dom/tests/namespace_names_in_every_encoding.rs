//! The namespace names of a document's elements and attributes are those of
//! its UTF-8 form in every encoding, characters that encoding cannot represent
//! included, and so are the attributes refused for sharing an expanded name,
//! with the well-formedness checks on and off.
#![cfg(feature = "encoding")]

use oxixml_dom::build::{self, BuilderOptions};
use oxixml_dom::external::{ExternalEntity, ExternalEntityError, ExternalEntityResolver};
use oxixml_dom::{BuildError, Document};

/// `body` after a declaration that names `encoding`. Every body here is ASCII,
/// so its bytes are the same in all the encodings used.
fn document(encoding: &str, body: &str) -> Vec<u8> {
    format!("<?xml version='1.0' encoding='{encoding}'?>{body}").into_bytes()
}

/// Every element and attribute: qualified name, namespace name and value.
fn names(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    for id in doc.nodes_in_document_order() {
        if let Some(element) = doc.element(id) {
            out.push(format!(
                "<{} {:?}",
                element.qualified_name(),
                element.namespace_uri()
            ));
            for attribute in doc.attributes(id) {
                if let Some(data) = doc.attr(attribute) {
                    out.push(format!(
                        "@{} {:?} {:?}",
                        data.qualified_name(),
                        data.namespace_uri(),
                        data.value()
                    ));
                }
            }
        }
    }
    out
}

fn build(bytes: &[u8], check: bool) -> Result<Vec<String>, BuildError> {
    let options = BuilderOptions::new().with_well_formedness_checks(check);
    build::parse_reader_with(bytes, &options).map(|doc| names(&doc))
}

/// What `body` builds in `encoding` and in UTF-8, which must agree.
fn in_both_forms(encoding: &str, body: &str, check: bool) -> Result<Vec<String>, BuildError> {
    let encoded = build(&document(encoding, body), check);
    let utf8 = build(&document("UTF-8", body), check);
    assert_eq!(
        format!("{encoded:?}"),
        format!("{utf8:?}"),
        "{encoding}, check {check}: {body}"
    );
    encoded
}

#[test]
fn a_name_the_encoding_cannot_represent_is_the_name_of_the_utf8_form() -> Result<(), BuildError> {
    for check in [false, true] {
        let names = in_both_forms(
            "ISO-8859-1",
            "<r xmlns:p='urn:&#x4e2d;'><p:e p:a='1'/></r>",
            check,
        )?;
        assert_eq!(
            names,
            [
                "<r None",
                "@xmlns:p Some(\"http://www.w3.org/2000/xmlns/\") \"urn:\u{4e2d}\"",
                "<p:e Some(\"urn:\u{4e2d}\")",
                "@p:a Some(\"urn:\u{4e2d}\") \"1\""
            ]
        );
    }
    Ok(())
}

#[test]
fn one_name_spelled_two_ways_is_one_namespace_in_every_encoding() {
    let body = "<r xmlns:p='urn:&#x4e2d;' xmlns:q='urn:&#20013;' p:a='1' q:a='2'/>";
    for encoding in ["ISO-8859-1", "windows-1252", "Shift_JIS", "EUC-JP", "UTF-8"] {
        let refused = build(&document(encoding, body), false);
        assert!(
            matches!(
                refused,
                Err(BuildError::DuplicateAttribute { ref qualified_name }) if qualified_name == "q:a"
            ),
            "{encoding}: {refused:?}"
        );
        // With the checks on the reader refuses the document first.
        let refused = build(&document(encoding, body), true);
        assert!(
            refused.as_ref().is_err_and(|error| error
                .to_string()
                .contains("`q:a` is specified more than once")),
            "{encoding}: {refused:?}"
        );
    }
}

/// The Shift_JIS and EUC-JP encoders write U+00A5 as the byte of `\` and U+2212
/// as U+FF0D; in ISO-8859-1 the UTF-8 bytes of `urn:中` spell `urn:ä¸­`.
#[test]
fn names_an_encoding_would_change_or_confuse_are_those_of_the_utf8_form() -> Result<(), BuildError>
{
    let cases = [
        (
            "Shift_JIS",
            "<r xmlns:p='urn:&#xA5;' xmlns:q='urn:\\' xmlns:m='urn:&#x2212;' p:a='1' q:a='2' m:a='3'/>",
        ),
        (
            "EUC-JP",
            "<r xmlns:p='urn:&#xA5;' xmlns:q='urn:\\' xmlns:m='urn:&#x2212;' p:a='1' q:a='2' m:a='3'/>",
        ),
        (
            "ISO-8859-1",
            "<r xmlns:p='urn:&#x4e2d;' xmlns:q='urn:&#xE4;&#xB8;&#xAD;' p:a='1' q:a='2'>\
             <x xmlns:s='urn:&#x4e2d;'/><s:y xmlns:s='urn:&#xE4;&#xB8;&#xAD;'/></r>",
        ),
    ];
    for (encoding, body) in cases {
        for check in [false, true] {
            let names = in_both_forms(encoding, body, check)?;
            assert!(names.iter().all(|name| !name.contains("&#")), "{names:?}");
        }
    }
    let names = in_both_forms("Shift_JIS", cases[0].1, false)?;
    assert_eq!(
        names[4..],
        [
            "@p:a Some(\"urn:\u{a5}\") \"1\"",
            "@q:a Some(\"urn:\\\\\") \"2\"",
            "@m:a Some(\"urn:\u{2212}\") \"3\""
        ]
    );
    Ok(())
}

/// An external entity's content is read with the namespace names in force
/// where it is referred to.
#[test]
fn external_entity_content_takes_the_names_in_force() -> Result<(), BuildError> {
    struct Table;
    impl ExternalEntityResolver for Table {
        fn resolve(
            &mut self,
            entity: &ExternalEntity<'_>,
        ) -> Result<Option<String>, ExternalEntityError> {
            Ok((entity.system_id == "e.ent").then(|| "<p:x p:a='1'/>".to_owned()))
        }
    }
    let body = "<!DOCTYPE r [<!ENTITY e SYSTEM 'e.ent'>]><r xmlns:p='urn:&#x4e2d;'>&e;</r>";
    let mut results = Vec::new();
    for encoding in ["ISO-8859-1", "UTF-8"] {
        let doc = build::parse_reader_with_resolver(
            document(encoding, body).as_slice(),
            &BuilderOptions::new(),
            &mut Table,
        )?;
        results.push(names(&doc));
    }
    assert_eq!(results[0], results[1]);
    assert!(results[0].contains(&"<p:x Some(\"urn:\u{4e2d}\")".to_owned()));
    Ok(())
}
