//! [`NsReader::entity_reader`]: what the document says applies in an external parsed entity.

use oxixml_xml::errors::{Error, WellFormedError};
use oxixml_xml::events::Event;
use oxixml_xml::name::{Namespace, ResolveResult};
use oxixml_xml::reader::NsReader;

/// Reads `document`, with the well-formedness checks on, up to its first reference in content.
fn at_reference(document: &[u8]) -> Result<NsReader<&[u8]>, Error> {
    let mut reader = NsReader::from_reader(document);
    reader.config_mut().check_well_formedness = true;
    loop {
        match reader.read_event_into(&mut Vec::new())? {
            Event::GeneralRef(_) => return Ok(reader),
            Event::Eof => panic!("the document refers to no entity"),
            _ => {}
        }
    }
}

/// Reads all of `reader`, and returns the namespace name of each element.
fn namespaces(mut reader: NsReader<&[u8]>) -> Result<Vec<String>, Error> {
    let mut found = Vec::new();
    loop {
        match reader.read_resolved_event()? {
            (_, Event::Eof) => return Ok(found),
            (ResolveResult::Bound(Namespace(name)), Event::Start(_) | Event::Empty(_)) => {
                found.push(String::from_utf8_lossy(name).into_owned());
            }
            (_, Event::Start(_) | Event::Empty(_)) => found.push(String::new()),
            _ => {}
        }
    }
}

#[test]
fn the_innermost_bindings_and_the_defaults_hold() -> Result<(), Error> {
    let document = r#"<!DOCTYPE r [<!ENTITY e SYSTEM "e"><!ATTLIST q:d xmlns:q CDATA "urn:q">]>
        <r xmlns="urn:outer" xmlns:p="urn:p"><s xmlns="">&e;</s></r>"#;
    let reader = at_reference(document.as_bytes())?;
    assert_eq!(
        namespaces(reader.entity_reader("<a/><p:b/><q:d><q:e/></q:d>")?)?,
        ["", "urn:p", "urn:q", "urn:q"]
    );
    let unknown = namespaces(reader.entity_reader("<q:e/>")?);
    assert!(matches!(unknown, Err(Error::Namespace(_))), "{unknown:?}");
    Ok(())
}

#[test]
fn the_text_is_checked_as_content() -> Result<(), Error> {
    let reader = at_reference(b"<!DOCTYPE r [<!ENTITY e SYSTEM 'e'>]><r>&e;</r>")?;
    for content in ["", "text", "<a/> and <b/>", "\u{FEFF}<a/>"] {
        assert!(
            namespaces(reader.entity_reader(content)?).is_ok(),
            "{content}"
        );
    }
    for other in ["<a>", "</r>", "<a></b>", "<!DOCTYPE a>", "<a/>&nope;"] {
        assert!(namespaces(reader.entity_reader(other)?).is_err(), "{other}");
    }
    Ok(())
}

#[test]
fn what_entities_expand_counts_towards_the_limits_of_the_document() -> Result<(), Error> {
    let document = b"<!DOCTYPE r [<!ENTITY i 'x'><!ENTITY e SYSTEM 'e'>]><r>&e;</r>";
    let mut reader = at_reference(document)?;
    reader.config_mut().max_entity_expansions = 10;
    // Six expansions in each: the limit is passed in the second entity, not in the first.
    let text = "&i;".repeat(6);
    assert!(namespaces(reader.entity_reader(&text)?).is_ok());
    let second = namespaces(reader.entity_reader(&text)?);
    assert!(
        matches!(
            second,
            Err(Error::NotWellFormed(
                WellFormedError::EntityExpansionLimit { .. }
            ))
        ),
        "{second:?}"
    );
    Ok(())
}

#[test]
#[cfg(feature = "encoding")]
fn the_names_of_a_document_in_another_encoding_are_those_of_the_text() -> Result<(), Error> {
    // `é` is the byte E9 in ISO-8859-1; the entity is text, in UTF-8.
    let document = b"<?xml version='1.0' encoding='ISO-8859-1'?><!DOCTYPE r [\
        <!ENTITY e SYSTEM 'e'><!ATTLIST \xE9:d xmlns:\xE9 CDATA 'urn:d\xE9'>]>\
        <r xmlns:p\xE9='urn:\xE9'>&e;</r>";
    let reader = at_reference(document)?;
    assert_eq!(
        namespaces(reader.entity_reader("<pé:a/><é:d/>")?)?,
        ["urn:é", "urn:dé"]
    );
    Ok(())
}
