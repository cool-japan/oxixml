//! Well-formedness of the document being validated.
//!
//! A validating processor must report every violation of well-formedness (XML 1.0 §5.1), so
//! [`DocumentValidator`](super::DocumentValidator) reads the document with the reader's
//! [`check_well_formedness`](oxixml_xml::reader::Config::check_well_formedness) on: it never
//! calls a document valid that is not well formed. The checks are those of XML 1.0, without the
//! constraints of Namespaces in XML: validity against a DTD is defined for XML 1.0 documents, in
//! which `a:b:c` is an ordinary name.
//!
//! The reader checks the replacement text of each internal entity the internal subset declares
//! where the document refers to it in content, as XML 1.0 §4.3.2 requires: the text must match
//! `content`, so it may hold any number of elements and character data around them, but every
//! element it opens must close in it. A declaration in the external subset or in a parameter
//! entity, and the text of an external entity, are beyond what the reader sees; for those,
//! [`check_content_of`] applies the same checks when the validator expands the reference.
//!
//! An error is located where the event the reader was reading begins, which is where the
//! well-formedness check of `oxixml_dom` and of `oxixml_sax` locate it.

use std::borrow::Cow;

use oxixml_xml::XmlVersion;
use oxixml_xml::errors::{IllFormedError, WellFormedError};
use oxixml_xml::events::Event;
use oxixml_xml::reader::{Config, Reader};

use super::Run;
use super::locate::{position, text_from};
use super::receiver::Receiver;
use crate::error::Error;
use crate::limits::ExpansionLimits;
use crate::model::EntityDecl;
use crate::names::{find_restricted_char, is_literal_char, is_xml11};
use crate::text_declaration::without_text_declaration;

/// Has the well-formedness check of `config` follow references to entities within `limits`, the
/// limits of the validator, which expands the same references itself: the check opens no more
/// entities at once and performs no more expansions than the validator may, so that wherever it
/// reaches one of its limits the validator reaches its own, whose error then wins (see
/// [`Run::not_well_formed`]). The check counts the bytes of the replacement text it expands,
/// the validator its characters, of which UTF-8 spends at most four apiece.
pub(super) fn expand_within(config: &mut Config, limits: ExpansionLimits) {
    config.max_entity_depth = limits.max_depth;
    config.max_entity_expansions = limits.max_expansions;
    config.max_expanded_entity_bytes = limits.max_expanded_size.saturating_mul(4);
}

/// Whether the markup that starts at reader offset `offset` of `text` is a document type
/// declaration.
pub(super) fn is_doctype_at(text: &str, offset: u64) -> bool {
    text_from(text, offset).starts_with("<!DOCTYPE")
}

/// `error`, met reading the event of `text` that starts at reader offset `offset`, located there.
#[cold]
pub(super) fn located(text: &str, offset: u64, error: &oxixml_xml::Error) -> Error {
    Error::Xml(format!("{error} (at {})", position(text, offset)))
}

/// `error`, met feeding the event of the document `text` that starts at reader offset `offset`,
/// or the replacement text of the entity it refers to: located there when it is a message of its
/// own, or an error of the DTD's, which does not say where.
#[cold]
pub(super) fn reference_error(text: &str, offset: u64, error: Error) -> Error {
    match error {
        Error::Xml(message) => Error::Xml(format!("{message} (at {})", position(text, offset))),
        Error::Dtd(error) => Error::from(error.or_at(position(text, offset))),
        other => other,
    }
}

/// The element the replacement text of an entity is checked as the content of, in a document
/// whose external subset the reader does not read, so that a reference to an entity it does not
/// know is no error there: the validator checks that entity when it expands the reference.
const ENTITY_ELEMENT: &str = "oxixml-entity-text";

/// `error`, met checking replacement text as the content of [`ENTITY_ELEMENT`], told as it
/// applies to the text itself: an end tag of that element meeting an element the text opened
/// is a start tag the text does not close, and an end tag in the text meeting the element's own
/// start tag matches nothing in the text.
fn in_entity(error: oxixml_xml::Error) -> oxixml_xml::Error {
    match error {
        oxixml_xml::Error::IllFormed(IllFormedError::MismatchedEndTag { expected, found })
            if found == ENTITY_ELEMENT =>
        {
            oxixml_xml::Error::IllFormed(IllFormedError::MissingEndTag(expected))
        }
        oxixml_xml::Error::IllFormed(IllFormedError::MismatchedEndTag { expected, found })
            if expected == ENTITY_ELEMENT =>
        {
            oxixml_xml::Error::IllFormed(IllFormedError::UnmatchedEndTag(found))
        }
        other => other,
    }
}

/// Whether the reader checks the replacement text of `entity` itself: an internal entity the
/// internal subset declares. It reads the text only where it reads the reference, too: in the
/// document, and in the entities it checks.
pub(super) fn checked_by_reader(entity: &EntityDecl) -> bool {
    !entity.is_declared_externally() && !entity.definition().is_external()
}

#[cfg(test)]
thread_local! {
    /// How many texts [`check_content_of`] has checked on this thread.
    static CONTENT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Checks that `text`, the replacement text of `entity`, matches `content`, after a text
/// declaration (XML 1.0 §4.3.1) for an external entity.
///
/// `version` is that of the document, which holds for every entity it refers to (XML 1.1 §4.3.4).
/// For the texts the reader does not check: see [`checked_by_reader`].
pub(super) fn check_content_of(
    entity: &EntityDecl,
    text: &str,
    version: XmlVersion,
) -> Result<(), Error> {
    #[cfg(test)]
    CONTENT_CHECKS.with(|checks| checks.set(checks.get() + 1));
    let ill_formed = |reason: String| {
        Error::Xml(
            oxixml_xml::Error::NotWellFormed(WellFormedError::IllFormedEntity {
                entity: entity.name().to_owned(),
                reason,
            })
            .to_string(),
        )
    };
    let content = if entity.definition().is_external() {
        Cow::Borrowed(without_text_declaration(text, version).map_err(ill_formed)?)
    } else {
        without_restricted_characters(text, version)
    };
    let declaration = if is_xml11(version) {
        "<?xml version=\"1.1\"?>"
    } else {
        ""
    };
    check_as_content(&content, declaration)
        .map_err(|error| ill_formed(in_entity(error).to_string()))
}

/// `text`, the replacement text of an internal entity, with another character that is neither
/// white space nor part of a name in the place of each that may not be written as itself.
///
/// XML 1.1 allows a reference to such a character in the declaration of an entity, whose
/// replacement text then holds the character (XML 1.1 §4.5); that the declaration does not hold
/// it as itself is checked where the declaration is read.
fn without_restricted_characters(text: &str, version: XmlVersion) -> Cow<'_, str> {
    if find_restricted_char(text, version).is_none() {
        return Cow::Borrowed(text);
    }
    let stand_in = |c| {
        if is_literal_char(c, version) {
            c
        } else {
            '\u{D7}'
        }
    };
    Cow::Owned(text.chars().map(stand_in).collect())
}

/// Checks `content` as the content of [`ENTITY_ELEMENT`], in a document that starts with
/// `declaration`.
fn check_as_content(content: &str, declaration: &str) -> Result<(), oxixml_xml::Error> {
    let document = format!(
        "{declaration}<!DOCTYPE {ENTITY_ELEMENT} SYSTEM \"{ENTITY_ELEMENT}\">\
         <{ENTITY_ELEMENT}>{content}</{ENTITY_ELEMENT}>"
    );
    let mut reader = Reader::from_str(&document);
    reader.config_mut().check_well_formedness = true;
    loop {
        if matches!(reader.read_event()?, Event::Eof) {
            return Ok(());
        }
    }
}

impl<'a, R: Receiver> Run<'a, R> {
    /// The error for the document `text` failing a well-formedness check in the event that
    /// starts at reader offset `offset`.
    ///
    /// Some fatal errors the validator reports itself — an expansion bomb, a recursive entity, a
    /// `<` reaching an attribute value through an entity, a reference to an unparsed entity, or
    /// to an external one in an attribute value — break well-formedness too, and the reader's
    /// checks meet them first. The event is read again without those checks and fed to the
    /// validator, so that the [`DtdError`](crate::DtdError) it reports, whose kind tells which
    /// limit or constraint failed, wins over the reader's message.
    #[cold]
    pub(super) fn not_well_formed(
        &mut self,
        text: &'a str,
        offset: u64,
        error: &oxixml_xml::Error,
    ) -> Error {
        let rest = text_from(text, offset);
        let mut reader = Reader::from_str(rest);
        let replayed = match reader.read_event() {
            Ok(Event::Start(start) | Event::Empty(start)) => self.start_element(&start),
            Ok(Event::GeneralRef(reference)) => match self.general_reference(&reference, true) {
                Ok(Some(level)) => self.feed_replacement(level),
                Ok(None) => Ok(()),
                Err(error) => Err(error),
            },
            _ => Ok(()),
        };
        match replayed {
            Err(fatal @ Error::Dtd(_)) => reference_error(text, offset, fatal),
            _ => located(text, offset, error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_tags_meeting_the_surrounding_element_are_told_as_the_text_has_them() {
        let unclosed = in_entity(oxixml_xml::Error::IllFormed(
            IllFormedError::MismatchedEndTag {
                expected: "b".to_owned(),
                found: ENTITY_ELEMENT.to_owned(),
            },
        ));
        assert!(matches!(
            unclosed,
            oxixml_xml::Error::IllFormed(IllFormedError::MissingEndTag(ref name)) if name == "b"
        ));
        let unmatched = in_entity(oxixml_xml::Error::IllFormed(
            IllFormedError::MismatchedEndTag {
                expected: ENTITY_ELEMENT.to_owned(),
                found: "b".to_owned(),
            },
        ));
        assert!(matches!(
            unmatched,
            oxixml_xml::Error::IllFormed(IllFormedError::UnmatchedEndTag(ref name)) if name == "b"
        ));
    }

    #[test]
    fn a_text_the_reader_does_not_check_is_checked_once_however_often_it_is_referred_to() {
        use crate::{DocumentValidator, MemoryResolver};

        // `e` is declared in the external subset and `x` is an external entity: the reader
        // checks neither, so the validator does, at the first of their thousand references.
        let resolver = MemoryResolver::new()
            .with(
                "ext.dtd",
                "<!ELEMENT r (#PCDATA|b)*><!ELEMENT b EMPTY>\
                 <!ENTITY e '<b/>text'><!ENTITY x SYSTEM 'x.ent'>",
            )
            .with("x.ent", "<?xml encoding='UTF-8'?><b/>more");
        let document = format!(
            "<!DOCTYPE r SYSTEM 'ext.dtd'><r>{}</r>",
            "&e;&x;".repeat(1_000)
        );
        let before = CONTENT_CHECKS.with(std::cell::Cell::get);
        let report = DocumentValidator::new()
            .with_resolver(Box::new(resolver))
            .validate_str(&document);
        assert!(
            matches!(report, Ok(ref report) if report.is_valid()),
            "{report:?}"
        );
        assert_eq!(CONTENT_CHECKS.with(std::cell::Cell::get) - before, 2);
    }

    #[test]
    fn only_an_upper_case_doctype_is_a_document_type_declaration() {
        let text = "<?xml version='1.0'?>\n<!DOCTYPE a><a/>";
        assert!(is_doctype_at(text, 22));
        assert!(!is_doctype_at(text, 0));
        assert!(!is_doctype_at("<!doctype a><a/>", 0));
    }
}
