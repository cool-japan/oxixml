//! Validating a whole XML document, end to end, and writing it out as one that needs no DTD.
//!
//! [`DocumentValidator`] wires the three pieces of this crate together with the
//! pull parser of [`oxixml_xml`]:
//!
//! 1. read the document type declaration and build a [`Dtd`] from it (internal
//!    subset first, then — only if a resolver allows it — the external subset);
//! 2. replay the document through a [`Validator`], checking that it is well
//!    formed: one that is not is never valid, but an [`Error::Xml`];
//! 3. expand general-entity references *as content*, however deep they nest, so that
//!    markup inside an entity is validated exactly as if it had been written
//!    out. Every expansion is charged against the same
//!    [`Budget`], which is what stops an expansion bomb here as
//!    well as in the DTD.
//!
//! The well-formedness check follows each reference to an entity the internal
//! subset declares within the [`ExpansionLimits`] the validator was given, so that
//! one set of limits governs every expansion, and a limit that is reached is
//! reported as that limit.
//!
//! [`DocumentExpander`] reads a document the same way, and writes it out instead: with the
//! text of its entities in it, its default attributes, and its attribute values normalized.
//!
//! # Examples
//!
//! ```
//! use oxixml_dtd::validate_str;
//!
//! let report = validate_str(
//!     r#"<?xml version="1.0"?>
//!        <!DOCTYPE list [
//!          <!ELEMENT list (item+)>
//!          <!ELEMENT item (#PCDATA)>
//!          <!ATTLIST item id ID #REQUIRED>
//!        ]>
//!        <list><item id="a">one</item><item id="b">two</item></list>"#,
//! )?;
//! assert!(report.is_valid());
//!
//! let report = validate_str(
//!     r#"<!DOCTYPE list [<!ELEMENT list (item+)><!ELEMENT item EMPTY>]>
//!        <list><other/></list>"#,
//! )?;
//! assert!(!report.is_valid());
//! # Ok::<(), oxixml_dtd::Error>(())
//! ```

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::HashMap;

use oxixml_xml::XmlVersion;
use oxixml_xml::events::{BytesRef, BytesStart, Event};
use oxixml_xml::reader::Reader;

use crate::entity::builtin_entity;
use crate::error::{DtdError, DtdErrorKind, Error, ValidityError, ValidityErrorKind};
use crate::limits::{Budget, ExpansionLimits};
use crate::model::{Dtd, EntityDecl, EntityDefinition, ExternalId};
use crate::names::normalize_line_ends;
use crate::open_entities::OpenEntities;
use crate::parser::{DtdParser, resolve};
use crate::resolver::{EntityResolver, ExternalKind, ResolveRequest};
use crate::validate::{ValidationOptions, Validator};

mod expand;
mod locate;
mod receiver;
mod well_formed;

pub use expand::{DocumentExpander, ExpandedDocument};
use locate::{DocumentOffsets, body_offset, document_offset, locate_offsets};
use receiver::Receiver;

/// The outcome of validating a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationReport {
    dtd: Dtd,
    errors: Vec<ValidityError>,
    standalone: Option<bool>,
}

impl ValidationReport {
    /// Whether the document satisfied every validity constraint.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// Every violation found, in document order.
    #[must_use]
    pub fn errors(&self) -> &[ValidityError] {
        &self.errors
    }

    /// The DTD the document was checked against.
    #[must_use]
    pub fn dtd(&self) -> &Dtd {
        &self.dtd
    }

    /// The value of the document's `standalone` pseudo-attribute.
    #[must_use]
    pub fn standalone(&self) -> Option<bool> {
        self.standalone
    }

    /// Splits the report into its DTD and its errors.
    #[must_use]
    pub fn into_parts(self) -> (Dtd, Vec<ValidityError>) {
        (self.dtd, self.errors)
    }
}

/// Reads a document, its DTD, and checks one against the other.
///
/// Like [`DtdParser`], it fetches nothing external unless a resolver is
/// installed.
pub struct DocumentValidator {
    parser: DtdParser,
    options: ValidationOptions,
    limits: ExpansionLimits,
}

impl Default for DocumentValidator {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for DocumentValidator {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DocumentValidator")
            .field("options", &self.options)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl DocumentValidator {
    /// Creates a validator with the default options and no external access.
    #[must_use]
    pub fn new() -> Self {
        Self {
            parser: DtdParser::new(),
            options: ValidationOptions::default(),
            limits: ExpansionLimits::DEFAULT,
        }
    }

    /// Installs an [`EntityResolver`], enabling the external subset and
    /// external entities.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Box<dyn EntityResolver>) -> Self {
        self.parser = self.parser.with_resolver(resolver);
        self
    }

    /// Sets the entity-expansion budget, for both the DTD and the document.
    #[must_use]
    pub fn with_limits(mut self, limits: ExpansionLimits) -> Self {
        self.limits = limits;
        self.parser = self.parser.with_limits(limits);
        self
    }

    /// Sets the validation options. A `standalone` set here is overridden by
    /// the document's own XML declaration when it has one.
    #[must_use]
    pub fn with_options(mut self, options: ValidationOptions) -> Self {
        self.options = options;
        self
    }

    /// How much of the expansion budget the last call to
    /// [`validate_str`](Self::validate_str) (or a `_with_base` variant) consumed, across *both*
    /// the DTD and the document's content — the same combined total
    /// [`DtdParser::budget`](crate::DtdParser::budget) reports for the parser this validator
    /// drives internally. A call that failed, an expansion bomb refused by
    /// [`crate::DtdErrorKind::EntityExpansionLimit`] included,
    /// leaves here what it had consumed when it stopped.
    #[must_use]
    pub fn budget(&self) -> Budget {
        self.parser.budget()
    }

    /// Validates `xml`.
    ///
    /// # Errors
    ///
    /// [`Error::Xml`] when the document is not well formed, or [`Error::Dtd`]
    /// when the DTD cannot be read — including
    /// [`DtdErrorKind::EntityExpansionLimit`] when the document is an expansion
    /// bomb. Validity *errors* are returned in the report rather than as an
    /// `Err`.
    pub fn validate_str(&mut self, xml: &str) -> Result<ValidationReport, Error> {
        self.validate_str_with_base(xml, None)
    }

    /// [`validate_str`](Self::validate_str), with the document's base URI so
    /// that relative system identifiers resolve.
    ///
    /// # Errors
    ///
    /// As [`validate_str`](Self::validate_str).
    pub fn validate_str_with_base(
        &mut self,
        xml: &str,
        base: Option<&str>,
    ) -> Result<ValidationReport, Error> {
        let (dtd, standalone) = read_prolog(&mut self.parser, xml, base)?;
        let mut options = self.options;
        if standalone.is_some() {
            options.standalone = standalone;
        }
        // The content phase continues spending the *same* budget the DTD phase already
        // charged against, rather than starting over with a fresh full allowance — otherwise
        // the two phases would each silently get their own complete budget, doubling (or, with
        // more phases, multiplying) the total an attacker could spend before either one ever
        // reports `EntityExpansionLimit`.
        let external_texts = KeptTexts::default();
        let (outcome, spent) = {
            let validator = Validator::new(&dtd, options);
            // The errors in the DTD come first, and are located already.
            let located = validator.errors().len();
            let mut run = Run::new(
                validator,
                &dtd,
                options.standalone,
                &mut self.parser,
                &external_texts,
            );
            let fed = run.feed_document(xml);
            let spent = run.budget;
            let finished = fed.map(|()| {
                let mut errors = run.receiver.finish();
                let found = errors.iter_mut().skip(located);
                locate_offsets(xml, found.map(ValidityError::position_mut).collect());
                errors
            });
            (finished, spent)
        };
        // Written back so that `self.parser.budget()` — and so
        // [`DtdParser::budget`](crate::DtdParser::budget) for anyone driving this validator and
        // then inspecting the parser directly — reports the combined DTD-and-content total,
        // matching what it already claims to track. Written back before an error is returned
        // too, so that after a refused document the budget shows the work done up to the refusal.
        self.parser.set_budget(spent);
        let errors = outcome?;
        Ok(ValidationReport {
            dtd,
            errors,
            standalone,
        })
    }
}

/// Reads the XML declaration and the document type declaration of `xml` with `parser`: the DTD, and
/// the value of the `standalone` pseudo-attribute.
fn read_prolog(
    parser: &mut DtdParser,
    xml: &str,
    base: Option<&str>,
) -> Result<(Dtd, Option<bool>), Error> {
    let mut reader = Reader::from_str(xml);
    let mut standalone = None;
    let mut version = XmlVersion::Implicit1_0;
    loop {
        // Well-formedness is checked up to the document type declaration, which goes to the
        // DTD parser first: its caps turn a hostile internal subset into a clean error. The
        // document pass checks the declaration too, once the DTD parser has accepted it.
        let offset = reader.buffer_position();
        reader.config_mut().check_well_formedness = !well_formed::is_doctype_at(xml, offset);
        match reader
            .read_event()
            .map_err(|error| well_formed::located(xml, offset, &error))?
        {
            Event::Decl(declaration) => {
                // A later version than 1.1 is read as XML 1.0, as the reader does.
                if matches!(declaration.version(), Ok(ref number) if **number == *b"1.1") {
                    version = XmlVersion::Explicit1_1;
                }
                if let Some(value) = declaration.standalone() {
                    let value = value.map_err(|error| Error::Xml(error.to_string()))?;
                    standalone = match value.as_ref() {
                        b"yes" => Some(true),
                        b"no" => Some(false),
                        _ => None,
                    };
                }
            }
            Event::DocType(text) => {
                let body = text
                    .decode()
                    .map_err(|error| Error::Xml(error.to_string()))?;
                let start = body_offset(xml, offset, &body);
                let to_document = DocumentOffsets::new(start, &body, version);
                parser.set_document(version, standalone == Some(true));
                let mut dtd = parser
                    .parse_doctype_with_base(&body, base)
                    .map_err(|error| {
                        if !error.entity_stack().is_empty() {
                            return error;
                        }
                        let mut position = to_document.of(error.position());
                        locate_offsets(xml, vec![&mut position]);
                        DtdError::new(error.into_kind(), position, Vec::new())
                    })?;
                let positions = dtd
                    .declaration_errors_mut()
                    .iter_mut()
                    .map(|error| {
                        let position = error.position_mut();
                        *position = to_document.of(*position);
                        position
                    })
                    .collect();
                locate_offsets(xml, positions);
                return Ok((dtd, standalone));
            }
            Event::Start(_) | Event::Empty(_) | Event::Eof => {
                // A document with no document type declaration never calls
                // `parse_doctype_with_base`, which is otherwise what resets the budget of
                // `parser` for this call. Reset it here instead, so that a
                // `DocumentValidator` reused across several documents never lets a
                // doctype-less document silently inherit — and validate its own content
                // against — whatever budget an *earlier* call happened to leave behind.
                parser.set_budget(parser.limits().budget());
                let mut dtd = Dtd::new();
                dtd.set_xml_version(version);
                return Ok((dtd, standalone));
            }
            _ => {}
        }
    }
}

/// Validates `xml` with the default options: no external access, default
/// expansion limits.
///
/// # Errors
///
/// As [`DocumentValidator::validate_str`].
pub fn validate_str(xml: &str) -> Result<ValidationReport, Error> {
    DocumentValidator::new().validate_str(xml)
}

/// One pass of a document through a receiver, the validator for one.
struct Run<'a, R> {
    receiver: R,
    dtd: &'a Dtd,
    budget: Budget,
    /// The entities being expanded.
    open_entities: OpenEntities<'a>,
    standalone: Option<bool>,
    resolver: &'a mut dyn EntityResolver,
    external_texts: ExternalTexts<'a>,
    /// The replacement text of each entity found to match `content`, by the name of the entity.
    checked_entity_texts: HashMap<&'a str, &'a str>,
}

/// A text being read: the document, or the replacement text of an entity referred to in the
/// text around it.
struct Level<'a> {
    reader: Reader<&'a [u8]>,
    /// Whether the reader of the document checks the content of this text for well-formedness
    /// (see [`well_formed`]): it does for the document and, below it, for the entities the
    /// internal subset declares.
    checked_by_reader: bool,
}

impl<'a> Level<'a> {
    fn document(text: &'a str, limits: ExpansionLimits) -> Self {
        let mut reader = Reader::from_str(text);
        reader.config_mut().expand_empty_elements = true;
        reader.config_mut().check_well_formedness = true;
        well_formed::expand_within(reader.config_mut(), limits);
        Self {
            reader,
            checked_by_reader: true,
        }
    }

    /// Replacement text is no document (it may hold several elements, or text alone): it is
    /// checked as content where it is referred to, see [`well_formed`].
    fn replacement(text: &'a str, checked_by_reader: bool) -> Self {
        let mut reader = Reader::from_str(text);
        reader.config_mut().expand_empty_elements = true;
        Self {
            reader,
            checked_by_reader,
        }
    }
}

impl<'a, R: Receiver> Run<'a, R> {
    /// A pass of a document with the DTD `dtd`, which `parser` has read, through `receiver`.
    /// `texts` keeps the external entities, and what the DTD has spent of the budget is spent.
    fn new(
        receiver: R,
        dtd: &'a Dtd,
        standalone: Option<bool>,
        parser: &'a mut DtdParser,
        texts: &'a KeptTexts,
    ) -> Self {
        Self {
            receiver,
            dtd,
            budget: parser.budget(),
            open_entities: OpenEntities::default(),
            standalone,
            resolver: parser.resolver_mut(),
            external_texts: ExternalTexts::new(texts),
            checked_entity_texts: HashMap::new(),
        }
    }

    /// Replays `text`, the document, through the receiver.
    fn feed_document(&mut self, text: &'a str) -> Result<(), Error> {
        let mut document = Level::document(text, self.budget.limits());
        loop {
            let offset = document.reader.buffer_position();
            let event = match document.reader.read_event() {
                Ok(event) => event,
                Err(error) => return Err(self.not_well_formed(text, offset, &error)),
            };
            if matches!(event, Event::Eof) {
                return Ok(());
            }
            // The offset alone, which costs nothing: only the errors found are located by line
            // and column, once the document is read.
            self.receiver.set_position(document_offset(text, offset));
            let fed = match self.feed_event(event, document.checked_by_reader) {
                Ok(Some(level)) => self.feed_replacement(level),
                Ok(None) => Ok(()),
                Err(error) => Err(error),
            };
            fed.map_err(|error| well_formed::reference_error(text, offset, error))?;
        }
    }

    /// Replays the replacement text `level` of the entity opened last, and those of the entities
    /// it refers to in turn, through the receiver.
    ///
    /// The texts around the innermost are kept on a list: the nesting of entities, which
    /// [`ExpansionLimits::max_depth`] bounds, does not grow the stack.
    fn feed_replacement(&mut self, level: Level<'a>) -> Result<(), Error> {
        let mut around: Vec<Level<'a>> = Vec::new();
        let mut current = level;
        loop {
            let event = current
                .reader
                .read_event()
                .map_err(|error| Error::Xml(error.to_string()))?;
            if matches!(event, Event::Eof) {
                self.open_entities.close();
                match around.pop() {
                    Some(outer) => current = outer,
                    None => return Ok(()),
                }
            } else if let Some(inner) = self.feed_event(event, current.checked_by_reader)? {
                around.push(std::mem::replace(&mut current, inner));
            }
        }
    }

    /// Feeds one event to the receiver. A reference to an entity opens the entity, whose
    /// replacement text is returned for the caller to feed.
    fn feed_event(
        &mut self,
        event: Event<'_>,
        checked_by_reader: bool,
    ) -> Result<Option<Level<'a>>, Error> {
        match event {
            Event::Start(start) => self.start_element(&start)?,
            Event::End(end) => {
                let name = decode(end.name().as_ref())?;
                self.receiver.end_element(&name);
            }
            Event::Text(chunk) => {
                let text = chunk
                    .decode()
                    .map_err(|error| Error::Xml(error.to_string()))?;
                let text = self.normalize_line_ends(&text);
                self.receiver.characters(&text);
            }
            Event::CData(chunk) => {
                // A CDATA section is character data even when it is empty,
                // and its white space is never ignorable (erratum E15).
                let text = chunk
                    .decode()
                    .map_err(|error| Error::Xml(error.to_string()))?;
                let text = self.normalize_line_ends(&text);
                self.receiver.markup();
                self.receiver.reference_data(&text);
            }
            Event::Comment(comment) => {
                let text = decode(&comment)?;
                let text = self.normalize_line_ends(&text);
                self.receiver.comment(&text)?;
            }
            Event::PI(instruction) => {
                let text = decode(&instruction)?;
                let text = self.normalize_line_ends(&text);
                self.receiver.processing_instruction(&text)?;
            }
            Event::GeneralRef(reference) => {
                return self.general_reference(&reference, checked_by_reader);
            }
            // A `Decl` in replacement text is the text declaration of an external entity.
            _ => {}
        }
        Ok(None)
    }

    /// `text`, read at the current level, with its line ends normalized (§2.11). Those of an
    /// entity are already: an internal one's in its declaration, an external one's as a whole.
    fn normalize_line_ends<'t>(&self, text: &'t str) -> Cow<'t, str> {
        if self.open_entities.is_empty() {
            normalize_line_ends(text, self.dtd.xml_version())
        } else {
            Cow::Borrowed(text)
        }
    }

    /// Feeds one start tag, after normalizing its attribute values.
    fn start_element(&mut self, start: &BytesStart<'_>) -> Result<(), Error> {
        let name = decode(start.name().as_ref())?;
        let mut attributes: Vec<(String, String)> = Vec::new();
        for attribute in start.attributes() {
            let attribute = attribute.map_err(|error| Error::Xml(error.to_string()))?;
            let key = decode(attribute.key.as_ref())?;
            let raw = decode(&attribute.value)?;
            let raw = self.normalize_line_ends(&raw).into_owned();
            let tokenized = self.receiver.is_tokenized(&name, &key);
            let value = match self
                .dtd
                .normalize_attribute_value(&raw, tokenized, &mut self.budget)
            {
                Ok(value) => value,
                Err(error) => match error.kind() {
                    DtdErrorKind::UndeclaredGeneralEntity(entity) => {
                        let entity = entity.clone();
                        self.receiver
                            .violation(ValidityErrorKind::EntityNotDeclared { name: entity })?;
                        raw
                    }
                    _ => return Err(Error::from(error)),
                },
            };
            attributes.push((key, value));
        }
        let borrowed: Vec<(&str, &str)> = attributes
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        self.receiver
            .start_element(&name, &borrowed, &mut self.budget)
    }

    /// Feeds a character reference found in content, or opens the general entity referred to and
    /// returns its replacement text.
    fn general_reference(
        &mut self,
        reference: &BytesRef<'_>,
        checked_by_reader: bool,
    ) -> Result<Option<Level<'a>>, Error> {
        if reference.is_char_ref() {
            let resolved = reference
                .resolve_char_ref()
                .map_err(|error| Error::Xml(error.to_string()))?;
            if let Some(c) = resolved {
                // Erratum E15: a character reference is never ignorable white
                // space, even when it denotes one.
                self.receiver.reference_data(c.encode_utf8(&mut [0_u8; 4]));
            }
            return Ok(None);
        }
        let name = decode(reference.as_ref())?;
        // Erratum E15: the reference itself makes an `EMPTY` element non-empty,
        // whatever it expands to.
        self.receiver.markup();
        if let Some(builtin) = builtin_entity(&name) {
            self.receiver.reference_data(builtin);
            return Ok(None);
        }
        let Some(entity) = self.dtd.general_entity(&name) else {
            self.receiver
                .violation(ValidityErrorKind::EntityNotDeclared { name })?;
            return Ok(None);
        };
        if entity.is_unparsed() {
            return Err(Error::from(DtdError::detached(
                DtdErrorKind::UnparsedEntityReference(name),
            )));
        }
        if self.standalone == Some(true) && entity.is_declared_externally() {
            self.receiver
                .violation(ValidityErrorKind::StandaloneViolation {
                    detail: format!("entity `{name}` is declared in the external subset"),
                })?;
        }
        if self.open_entities.contains(&name) {
            return Err(Error::from(DtdError::detached(
                DtdErrorKind::RecursiveEntity {
                    chain: self.open_entities.chain(),
                    name,
                },
            )));
        }

        let text = match entity.definition() {
            EntityDefinition::Internal(text) => text.as_str(),
            EntityDefinition::External { id, .. } => self.external_text(entity, id)?,
        };

        self.budget
            .check_depth(self.open_entities.len() + 1)
            .map_err(Error::from)?;
        self.budget
            .charge_expansion(text.chars().count())
            .map_err(Error::from)?;
        let checked_by_reader = checked_by_reader && well_formed::checked_by_reader(entity);
        // A text matches `content`, or does not, wherever the entity is referred to: it is
        // checked once. The text of an external entity is read again at each reference; when it
        // is still the same, `external_text` returns the one that was checked.
        let name = entity.name();
        let known = self.checked_entity_texts.get(name);
        if !known.is_some_and(|known| std::ptr::eq(*known, text)) {
            if !checked_by_reader {
                well_formed::check_content_of(entity, text, self.dtd.xml_version())?;
            }
            self.checked_entity_texts.insert(name, text);
        }
        self.open_entities.open(name);
        Ok(Some(Level::replacement(text, checked_by_reader)))
    }

    /// Asks the resolver for the text of the external entity `entity`, identified by `id`.
    fn external_text(&mut self, entity: &'a EntityDecl, id: &ExternalId) -> Result<&'a str, Error> {
        let system_id = id.system_id().unwrap_or_default();
        let request = ResolveRequest {
            kind: ExternalKind::GeneralEntity,
            name: Some(entity.name()),
            public_id: id.public_id(),
            system_id,
            base: entity.base(),
        };
        let text = resolve(self.resolver, &request)
            .map_err(DtdError::detached)?
            .text;
        let text = match normalize_line_ends(&text, self.dtd.xml_version()) {
            Cow::Borrowed(_) => text,
            Cow::Owned(normalized) => normalized,
        };
        Ok(match self.checked_entity_texts.get(entity.name()) {
            Some(&known) if known == text => known,
            _ => self.external_texts.keep(text),
        })
    }
}

/// The texts of the external entities a document refers to, kept while it is read, as the
/// texts being read borrow them: a list each of whose nodes holds the next, so that keeping one
/// more text moves none of those kept before.
#[derive(Default)]
struct KeptTexts {
    first: OnceCell<Box<KeptText>>,
}

struct KeptText {
    text: String,
    next: OnceCell<Box<KeptText>>,
}

/// Frees the nodes one after another rather than each from within the one before it, which takes
/// stack for every one of them.
impl Drop for KeptTexts {
    fn drop(&mut self) {
        let mut node = self.first.take();
        while let Some(mut kept) = node {
            node = kept.next.take();
        }
    }
}

/// Where the next text goes in [`KeptTexts`].
struct ExternalTexts<'a> {
    free: &'a OnceCell<Box<KeptText>>,
}

impl<'a> ExternalTexts<'a> {
    fn new(texts: &'a KeptTexts) -> Self {
        Self { free: &texts.first }
    }

    fn keep(&mut self, text: String) -> &'a str {
        let kept = self.free.get_or_init(|| {
            Box::new(KeptText {
                text,
                next: OnceCell::new(),
            })
        });
        self.free = &kept.next;
        &kept.text
    }
}

/// Decodes UTF-8 bytes coming out of the reader.
fn decode(bytes: &[u8]) -> Result<String, Error> {
    core::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|error| Error::Xml(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::MemoryResolver;

    #[test]
    fn a_valid_document_reports_no_errors() -> Result<(), Error> {
        let report = validate_str(
            r#"<!DOCTYPE a [<!ELEMENT a (b)><!ELEMENT b (#PCDATA)>]><a><b>x</b></a>"#,
        )?;
        assert!(report.is_valid());
        assert_eq!(report.dtd().name(), Some("a"));
        Ok(())
    }

    #[test]
    fn budget_reports_the_dtd_and_content_expansion_combined() -> Result<(), Error> {
        let mut validator = DocumentValidator::new();
        validator.validate_str(
            r#"<!DOCTYPE a [
                 <!ELEMENT a (#PCDATA)>
                 <!ENTITY default_bomb "aaaa">
                 <!ATTLIST a attr CDATA "&default_bomb;">
                 <!ENTITY content_bomb "bbbbbb">
               ]><a>&content_bomb;</a>"#,
        )?;
        let budget = validator.budget();
        // One expansion while normalizing the `<!ATTLIST>` default (4 characters) and one while
        // validating the document's content (6 characters): both phases' cost must show up in
        // the same total.
        assert_eq!(budget.expansions(), 2);
        assert_eq!(budget.expanded_size(), 10);
        Ok(())
    }

    #[test]
    fn a_doctype_less_document_does_not_inherit_a_reused_validators_earlier_budget()
    -> Result<(), Error> {
        // `read_prolog` only resets `self.parser`'s budget by way of
        // `parse_doctype_with_base`, which a document with no `<!DOCTYPE …>` never calls. A
        // `DocumentValidator` is explicitly reusable across several `validate_str` calls
        // (`&mut self`, not `self`), so the second, doctype-less call here must still see a
        // fresh budget rather than silently continuing to spend the first call's.
        let mut validator = DocumentValidator::new();
        validator.validate_str(
            r#"<!DOCTYPE a [
                 <!ELEMENT a (#PCDATA)>
                 <!ENTITY bomb "aaaaaaaaaa">
               ]><a>&bomb;</a>"#,
        )?;
        assert_eq!(validator.budget().expanded_size(), 10);

        // No document type declaration at all, and no entity references, so this call's own
        // expansion cost is genuinely zero — `budget()` must reflect exactly that, not the
        // ten characters the previous call already spent.
        validator.validate_str("<a>plain text, no entities</a>")?;
        assert_eq!(validator.budget().expansions(), 0);
        assert_eq!(validator.budget().expanded_size(), 0);
        Ok(())
    }

    #[test]
    fn the_document_element_must_match_the_doctype_name() -> Result<(), Error> {
        let report = validate_str(r#"<!DOCTYPE a [<!ELEMENT b EMPTY>]><b/>"#)?;
        assert!(
            report
                .errors()
                .iter()
                .any(|error| matches!(error.kind(), ValidityErrorKind::RootElementType { .. }))
        );
        Ok(())
    }

    #[test]
    fn internal_entities_are_expanded_as_content() -> Result<(), Error> {
        let report = validate_str(
            r#"<!DOCTYPE a [
                 <!ELEMENT a (b)>
                 <!ELEMENT b (#PCDATA)>
                 <!ENTITY inner "<b>text</b>">
               ]><a>&inner;</a>"#,
        )?;
        assert!(report.is_valid(), "{:?}", report.errors());
        Ok(())
    }

    #[test]
    fn entity_content_is_validated_too() -> Result<(), Error> {
        let report = validate_str(
            r#"<!DOCTYPE a [
                 <!ELEMENT a (b)>
                 <!ELEMENT b EMPTY>
                 <!ENTITY inner "<c/>">
                 <!ELEMENT c EMPTY>
               ]><a>&inner;</a>"#,
        )?;
        assert!(!report.is_valid());
        Ok(())
    }

    #[test]
    fn character_references_become_character_data() -> Result<(), Error> {
        let report =
            validate_str(r#"<!DOCTYPE a [<!ELEMENT a (#PCDATA)>]><a>&#65;&#x42;&amp;</a>"#)?;
        assert!(report.is_valid());
        Ok(())
    }

    #[test]
    fn attribute_defaults_from_the_external_subset_break_standalone() -> Result<(), Error> {
        let resolver =
            MemoryResolver::new().with("ext.dtd", r#"<!ELEMENT a EMPTY><!ATTLIST a d CDATA "v">"#);
        let report = DocumentValidator::new()
            .with_resolver(Box::new(resolver))
            .validate_str(
                r#"<?xml version="1.0" standalone="yes"?><!DOCTYPE a SYSTEM "ext.dtd"><a/>"#,
            )?;
        assert_eq!(report.standalone(), Some(true));
        assert!(
            report
                .errors()
                .iter()
                .any(|error| matches!(error.kind(), ValidityErrorKind::StandaloneViolation { .. }))
        );
        Ok(())
    }

    #[test]
    fn documents_without_a_doctype_validate_vacuously() -> Result<(), Error> {
        let report = validate_str("<a><b/></a>")?;
        assert!(
            report
                .errors()
                .iter()
                .all(|error| matches!(error.kind(), ValidityErrorKind::ElementNotDeclared(_)))
        );
        Ok(())
    }
}
