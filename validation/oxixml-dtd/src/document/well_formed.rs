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
//! [`check_entity_text`] applies the same checks when the validator expands the reference.
//!
//! An error is located where the event the reader was reading begins, which is where the
//! well-formedness check of `oxixml_dom` and of `oxixml_sax` locate it.

use std::collections::HashMap;

use oxixml_support::pos::{LineColTracker, TextPosition};
use oxixml_xml::errors::{IllFormedError, WellFormedError};
use oxixml_xml::events::Event;
use oxixml_xml::reader::{Config, Reader};

use super::Run;
use crate::error::Error;
use crate::limits::ExpansionLimits;
use crate::model::{Dtd, EntityDecl};

/// The byte order mark that may start a document. The reader skips it without counting it in
/// its offsets.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// The length of the byte order mark `text` starts with: 3, or 0 without a mark.
fn mark_len(text: &str) -> usize {
    if text.starts_with(BYTE_ORDER_MARK) {
        BYTE_ORDER_MARK.len_utf8()
    } else {
        0
    }
}

/// The part of `text` from `offset` on, an offset the reader reports.
fn text_from(text: &str, offset: u64) -> &str {
    usize::try_from(offset)
        .ok()
        .and_then(|offset| offset.checked_add(mark_len(text)))
        .and_then(|start| text.get(start..))
        .unwrap_or_default()
}

/// Where in `text` the reader offset `offset` is. As everywhere in this workspace, a byte order
/// mark at the start is left out of line and column.
fn position(text: &str, offset: u64) -> TextPosition {
    let end = usize::try_from(offset)
        .ok()
        .and_then(|offset| offset.checked_add(mark_len(text)))
        .map_or(text.len(), |end| end.min(text.len()));
    let mut tracker = LineColTracker::skipping_byte_order_mark();
    tracker.advance(text.as_bytes().get(..end).unwrap_or_default());
    tracker.position()
}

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
///
/// Kept out of line, as the other paths to an error are, so that the frames of the functions that
/// expand entities one inside another stay small (see [`ExpansionLimits::max_depth`]).
#[cold]
#[inline(never)]
pub(super) fn located(text: &str, offset: u64, error: &oxixml_xml::Error) -> Error {
    Error::Xml(format!("{error} (at {})", position(text, offset)))
}

/// `error`, met expanding the reference that starts at reader offset `offset` of `text`, the
/// document or (when `document` is `false`) the replacement text of an entity: located in the
/// document when it is a message of its own, which does not say where.
#[cold]
#[inline(never)]
pub(super) fn reference_error(text: &str, offset: u64, document: bool, error: Error) -> Error {
    match error {
        Error::Xml(message) if document => {
            Error::Xml(format!("{message} (at {})", position(text, offset)))
        }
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
/// internal subset declares.
fn checked_by_reader(entity: &EntityDecl) -> bool {
    !entity.is_declared_externally() && !entity.definition().is_external()
}

/// Checks `text`, the replacement text of `entity` referenced in content while the entities
/// `stack` (outermost first) are being expanded, unless the reader has checked it already: the
/// reader checks an internal entity of the internal subset and, within it, the ones it refers
/// to, but none reached through an entity declared elsewhere.
///
/// The text must match `content` (XML 1.0 §4.3.2); the text of an external entity may start with
/// a text declaration (§4.3.1). A text that does once does wherever the entity is referred to:
/// `checked` keeps the entities found so, by name, with the text of an external one, which is
/// read again at each reference, so that a text is checked once however often it is referred to.
#[inline(never)]
pub(super) fn check_entity_text(
    dtd: &Dtd,
    stack: &[String],
    entity: &EntityDecl,
    text: &str,
    checked: &mut HashMap<String, Option<String>>,
) -> Result<(), Error> {
    let external = entity.definition().is_external();
    match checked.get(entity.name()) {
        Some(None) if !external => return Ok(()),
        Some(Some(known)) if external && known == text => return Ok(()),
        _ => {}
    }
    let checked_by_the_reader = checked_by_reader(entity)
        && stack
            .iter()
            .all(|name| dtd.general_entity(name).is_some_and(checked_by_reader));
    if !checked_by_the_reader {
        check_content_of(entity, text)?;
    }
    checked.insert(entity.name().to_owned(), external.then(|| text.to_owned()));
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// How many texts [`check_content_of`] has checked on this thread.
    static CONTENT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Checks that `text`, the replacement text of `entity`, matches `content`, after a text
/// declaration for an external entity.
fn check_content_of(entity: &EntityDecl, text: &str) -> Result<(), Error> {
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
        without_text_declaration(text).map_err(ill_formed)?
    } else {
        text
    };
    // XML 1.1 allows character references XML 1.0 does not, and fewer characters written as
    // themselves. The version of the document is not known here, so text that either version
    // allows passes: the characters are the only difference between the two checks.
    check_as_content(content, "")
        .or_else(|error| check_as_content(content, "<?xml version=\"1.1\"?>").map_err(|_| error))
        .map_err(|error| ill_formed(in_entity(error).to_string()))
}

/// Checks `content` as the content of [`ENTITY_ELEMENT`], in a document that starts with
/// `declaration`.
///
/// Out of line: its reader would otherwise take room in the frame of every entity expanded.
#[inline(never)]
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

/// `text`, the text of an external parsed entity, without the text declaration it starts with,
/// if any, once that has been checked against `TextDecl` (XML 1.0 §4.3.1).
///
/// A byte order mark before it is skipped. Only a declaration at the very start is one: one
/// anywhere else is left in the text, where the check of its content rejects it.
fn without_text_declaration(text: &str) -> Result<&str, String> {
    let text = text.strip_prefix(BYTE_ORDER_MARK).unwrap_or(text);
    let Some(rest) = text.strip_prefix("<?xml") else {
        return Ok(text);
    };
    // `<?xml-stylesheet …?>` is an ordinary processing instruction.
    if !rest.starts_with(is_space) {
        return Ok(text);
    }
    let Some(end) = rest.find("?>") else {
        return Err("the text declaration is not closed".to_owned());
    };
    let (declaration, after) = rest.split_at(end);
    check_text_declaration(declaration)?;
    Ok(after.get(2..).unwrap_or_default())
}

/// Checks `declaration`, what lies between the `<?xml` and the `?>` of a text declaration:
///
/// ```text
/// TextDecl     ::= '<?xml' VersionInfo? EncodingDecl S? '?>'
/// VersionInfo  ::= S 'version' Eq ("'" VersionNum "'" | '"' VersionNum '"')
/// EncodingDecl ::= S 'encoding' Eq ('"' EncName '"' | "'" EncName "'" )
/// ```
fn check_text_declaration(declaration: &str) -> Result<(), String> {
    let mut rest = declaration;
    if let Some(version) = pseudo_attribute(&mut rest, "version") {
        let digits = version.strip_prefix("1.").unwrap_or_default();
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!(
                "malformed text declaration: `{version}` does not match the `VersionNum` production"
            ));
        }
    }
    let Some(encoding) = pseudo_attribute(&mut rest, "encoding") else {
        return Err("malformed text declaration: the encoding declaration is missing".to_owned());
    };
    let mut characters = encoding.chars();
    if !characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        || !characters.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(format!(
            "malformed text declaration: `{encoding}` does not match the `EncName` production"
        ));
    }
    if rest.trim_start_matches(is_space).is_empty() {
        Ok(())
    } else {
        Err(format!(
            "malformed text declaration: `{}` is not allowed in it",
            rest.trim()
        ))
    }
}

/// Reads `S name Eq AttValue` off the front of `rest`, returning the value without its quotes,
/// or `None`, leaving `rest` alone, when `rest` does not start that way.
fn pseudo_attribute<'a>(rest: &mut &'a str, name: &str) -> Option<&'a str> {
    let after_space = rest.trim_start_matches(is_space);
    if after_space.len() == rest.len() {
        return None;
    }
    let value = after_space
        .strip_prefix(name)?
        .trim_start_matches(is_space)
        .strip_prefix('=')?
        .trim_start_matches(is_space);
    let quote = value.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let value = value.get(1..)?;
    let end = value.find(quote)?;
    *rest = value.get(end + 1..)?;
    value.get(..end)
}

/// The `S` production of XML 1.0.
fn is_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n')
}

impl Run<'_> {
    /// The error for `error`, met reading the event that starts at reader offset `offset` of
    /// `text`, the document or (when `document` is `false`) the replacement text of an entity,
    /// whose reader does not check it (see [`Self::not_well_formed`]).
    #[cold]
    #[inline(never)]
    pub(super) fn read_error(
        &mut self,
        text: &str,
        offset: u64,
        document: bool,
        error: &oxixml_xml::Error,
    ) -> Error {
        if document {
            self.not_well_formed(text, offset, error)
        } else {
            Error::Xml(error.to_string())
        }
    }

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
    #[inline(never)]
    pub(super) fn not_well_formed(
        &mut self,
        text: &str,
        offset: u64,
        error: &oxixml_xml::Error,
    ) -> Error {
        let rest = text_from(text, offset);
        let mut reader = Reader::from_str(rest);
        let replayed = match reader.read_event() {
            Ok(Event::Start(start) | Event::Empty(start)) => self.start_element(&start),
            // Fed as replacement text of its own, the reference is expanded where every other
            // one is (see `Run::feed`).
            Ok(Event::GeneralRef(_)) => match rest.find(';') {
                Some(end) => self.feed(rest.get(..=end).unwrap_or_default(), false),
                None => Ok(()),
            },
            _ => Ok(()),
        };
        match replayed {
            Err(fatal @ Error::Dtd(_)) => fatal,
            _ => located(text, offset, error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_skip_a_leading_byte_order_mark() {
        let text = "\u{feff}<a>\n <b/></a>";
        assert_eq!(text_from(text, 0), "<a>\n <b/></a>");
        assert_eq!(text_from(text, 5), "<b/></a>");
        assert_eq!(position(text, 0), TextPosition::new(0, 0, 3));
        assert_eq!(position(text, 5), TextPosition::new(1, 1, 8));
        assert!(text_from(text, 99).is_empty());
        assert_eq!(position(text, 99), TextPosition::new(1, 9, 16));
    }

    #[test]
    fn a_second_byte_order_mark_is_a_character() {
        let text = "\u{feff}\u{feff}<a/>";
        assert_eq!(text_from(text, 0), "\u{feff}<a/>");
        assert_eq!(position(text, 3), TextPosition::new(0, 1, 6));
    }

    #[test]
    fn a_text_declaration_needs_an_encoding_after_an_optional_version() {
        assert_eq!(check_text_declaration(" encoding=\"UTF-8\""), Ok(()));
        assert_eq!(
            check_text_declaration(" version='1.0' encoding='x-1_a.b' "),
            Ok(())
        );
        for declaration in [
            " encoding=\"UTF8\" version=\"1.0\" ",
            " version=\"1.0\"",
            " version=\"1.0\" standalone=\"yes\"",
            " version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"",
            " version=\"2.0\" encoding=\"UTF-8\"",
            " version=\"1.\" encoding=\"UTF-8\"",
            " encoding=\"8bit\"",
            " encoding=\"UTF-8",
            "encoding=\"UTF-8\"",
            "",
        ] {
            assert!(
                check_text_declaration(declaration).is_err(),
                "{declaration:?}"
            );
        }
    }

    #[test]
    fn only_a_leading_text_declaration_is_taken_off() {
        assert_eq!(without_text_declaration("<?xml encoding='a'?>x"), Ok("x"));
        assert_eq!(
            without_text_declaration("\u{feff}<?xml version='1.0' encoding='a'?><b/>"),
            Ok("<b/>")
        );
        assert_eq!(
            without_text_declaration("<?xml-stylesheet href='s'?>x"),
            Ok("<?xml-stylesheet href='s'?>x")
        );
        assert_eq!(
            without_text_declaration("\n<?xml encoding='a'?>x"),
            Ok("\n<?xml encoding='a'?>x")
        );
        assert!(without_text_declaration("<?xml encoding='a'").is_err());
        assert!(without_text_declaration("<?xml version='1.0'?>x").is_err());
    }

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
