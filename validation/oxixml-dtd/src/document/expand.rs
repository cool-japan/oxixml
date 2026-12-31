//! Writing a document out as one that needs no document type declaration.

use std::collections::HashSet;

use oxixml_support::pos::TextPosition;
use oxixml_xml::XmlVersion;

use super::receiver::Receiver;
use super::{KeptTexts, Run, read_prolog};
use crate::error::{DtdError, DtdErrorKind, Error, ValidityErrorKind};
use crate::limits::{Budget, ExpansionLimits};
use crate::model::Dtd;
use crate::names::{find_restricted_char, is_literal_char, is_xml11};
use crate::parser::DtdParser;
use crate::resolver::EntityResolver;

/// Writes a document out as one that needs no document type declaration: every reference to a
/// general entity has given way to the text of the entity, every attribute that the DTD gives a
/// default is there, and the value of every attribute is normalized by its type (XML 1.0 §3.3.3).
///
/// That is what a processor that has read the DTD tells an application about a document, and so
/// what Canonical XML and the XPath data model are defined on. A parser that knows nothing of DTDs
/// reads the same from the text written here.
///
/// The DTD is read as by [`DtdParser::with_validation`]`(false)`: nothing external is fetched
/// unless a resolver is installed, and an external subset or parameter entity that the resolver
/// does not supply is left out, which [`Dtd::has_left_out_entities`] tells of the
/// [`ExpandedDocument::dtd`]. A document that cannot be expanded without it is an error.
///
/// # Examples
///
/// ```
/// use oxixml_dtd::DocumentExpander;
///
/// let expanded = DocumentExpander::new().expand_str(
///     r#"<!DOCTYPE list [
///          <!ATTLIST list xmlns CDATA #FIXED "urn:example:list" kind NMTOKENS "plain">
///          <!ENTITY item "<item>one &amp; only</item>">
///        ]>
///        <list kind=" long   ordered ">&item;</list>"#,
/// )?;
/// assert_eq!(
///     expanded.text().trim_start(),
///     r#"<list kind="long ordered" xmlns="urn:example:list"><item>one &amp; only</item></list>"#,
/// );
/// assert!(!expanded.dtd().has_left_out_entities());
/// # Ok::<(), oxixml_dtd::Error>(())
/// ```
#[derive(Debug)]
pub struct DocumentExpander {
    parser: DtdParser,
}

impl Default for DocumentExpander {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentExpander {
    /// Creates an expander with the default limits and no external access.
    #[must_use]
    pub fn new() -> Self {
        Self {
            parser: DtdParser::new().with_validation(false),
        }
    }

    /// Installs an [`EntityResolver`], enabling the external subset and external entities.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Box<dyn EntityResolver>) -> Self {
        self.parser = self.parser.with_resolver(resolver);
        self
    }

    /// Sets the entity-expansion budget, for the DTD and the document together. What the
    /// attributes that the document has from the DTD add to it counts as part of the size.
    #[must_use]
    pub fn with_limits(mut self, limits: ExpansionLimits) -> Self {
        self.parser = self.parser.with_limits(limits);
        self
    }

    /// How much of the expansion budget the last document consumed, or had when it was refused.
    #[must_use]
    pub fn budget(&self) -> Budget {
        self.parser.budget()
    }

    /// Expands `xml`.
    ///
    /// # Errors
    ///
    /// [`Error::Xml`] when the document is not well-formed, by the constraints of XML 1.0 and not
    /// those of Namespaces in XML, or holds what cannot be written without its DTD: a carriage
    /// return, for which an entity has a character reference, within a comment or a processing
    /// instruction.
    ///
    /// [`Error::Dtd`] when the DTD cannot be read, when what an attribute or a reference in the
    /// document stands for depends on an entity that is not declared or that the resolver does not
    /// supply, and when the document is an expansion bomb.
    pub fn expand_str(&mut self, xml: &str) -> Result<ExpandedDocument, Error> {
        self.expand_str_with_base(xml, None)
    }

    /// [`expand_str`](Self::expand_str), with the document's base URI so that relative system
    /// identifiers resolve.
    ///
    /// # Errors
    ///
    /// As [`expand_str`](Self::expand_str).
    pub fn expand_str_with_base(
        &mut self,
        xml: &str,
        base: Option<&str>,
    ) -> Result<ExpandedDocument, Error> {
        let (dtd, standalone) = read_prolog(&mut self.parser, xml, base)?;
        let external_texts = KeptTexts::default();
        let (written, spent) = {
            let mut run = Run::new(
                Writer::new(&dtd),
                &dtd,
                standalone,
                &mut self.parser,
                &external_texts,
            );
            let written = run.feed_document(xml);
            (written.map(|()| run.receiver.out), run.budget)
        };
        self.parser.set_budget(spent);
        Ok(ExpandedDocument {
            text: written?,
            dtd,
        })
    }
}

/// What a [`DocumentExpander`] makes of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedDocument {
    text: String,
    dtd: Dtd,
}

impl ExpandedDocument {
    /// The document without its document type declaration. It has an XML declaration if it is one
    /// of XML 1.1, and no reference to an entity but the five that need no declaration.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The DTD that was applied. It knows what the text no longer tells, such as which attributes
    /// are IDs. The element type declarations are not in it.
    #[must_use]
    pub fn dtd(&self) -> &Dtd {
        &self.dtd
    }

    /// The text and the DTD.
    #[must_use]
    pub fn into_parts(self) -> (String, Dtd) {
        (self.text, self.dtd)
    }
}

/// Writes what the pass through a document feeds it.
struct Writer<'a> {
    dtd: &'a Dtd,
    out: String,
}

impl<'a> Writer<'a> {
    fn new(dtd: &'a Dtd) -> Self {
        let declaration = if is_xml11(dtd.xml_version()) {
            "<?xml version=\"1.1\"?>"
        } else {
            ""
        };
        Self {
            dtd,
            out: declaration.to_owned(),
        }
    }

    /// Writes the attribute `name` with a `value` that is normalized.
    fn attribute(&mut self, name: &str, value: &str) {
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        self.escaped(value, |c| matches!(c, '"' | '\t' | '\n'));
        self.out.push('"');
    }

    /// Writes character data such that it is read as `text` again: with references to what would be
    /// markup, to what `more` tells, and to the characters that would be read as line ends or may
    /// not be written as themselves. Those of the document are normalized already: a carriage
    /// return is one that a reference stood for.
    fn escaped(&mut self, text: &str, more: impl Fn(char) -> bool) {
        let version = self.dtd.xml_version();
        let mut done = 0;
        for (start, c) in text.char_indices() {
            let reference = match c {
                '&' => "&amp;",
                '<' => "&lt;",
                // Not only behind a `]]`, which may have been written already.
                '>' => "&gt;",
                c if more(c) || !is_kept(c, version) => "",
                _ => continue,
            };
            self.out.push_str(text.get(done..start).unwrap_or_default());
            if reference.is_empty() {
                self.out.push_str(&format!("&#{};", u32::from(c)));
            } else {
                self.out.push_str(reference);
            }
            done = start + c.len_utf8();
        }
        self.out.push_str(text.get(done..).unwrap_or_default());
    }

    /// Writes `text`, which stands between `open` and `close`, where there are no references.
    fn verbatim(&mut self, open: &str, text: &str, close: &str) -> Result<(), Error> {
        let version = self.dtd.xml_version();
        if find_restricted_char(text, version).is_some() || text.contains(|c| !is_kept(c, version))
        {
            return Err(Error::Xml(format!(
                "`{open}{}{close}` cannot be written without the entity it is from, whose \
                 declaration has a character reference that is not possible there",
                text.escape_debug()
            )));
        }
        self.out.push_str(open);
        self.out.push_str(text);
        self.out.push_str(close);
        Ok(())
    }
}

/// Whether `c`, written as itself in a document of `version`, is read as `c`: line ends other than
/// a line feed are not (§2.11).
fn is_kept(c: char, version: XmlVersion) -> bool {
    match c {
        '\r' => false,
        '\u{85}' | '\u{2028}' => !is_xml11(version),
        c => is_literal_char(c, version),
    }
}

impl Receiver for Writer<'_> {
    fn set_position(&mut self, _position: TextPosition) {}

    fn is_tokenized(&self, element: &str, attribute: &str) -> bool {
        self.dtd
            .attributes(element)
            .and_then(|list| list.get(attribute))
            .is_some_and(|declaration| declaration.att_type().is_tokenized())
    }

    fn start_element(
        &mut self,
        name: &str,
        attributes: &[(&str, &str)],
        budget: &mut Budget,
    ) -> Result<(), Error> {
        self.out.push('<');
        self.out.push_str(name);
        for (attribute, value) in attributes {
            self.attribute(attribute, value);
        }
        let dtd = self.dtd;
        if let Some(list) = dtd.attributes(name) {
            let given: HashSet<&str> = attributes.iter().map(|(attribute, _)| *attribute).collect();
            for declaration in list.defaults() {
                let attribute = declaration.name();
                if given.contains(attribute) {
                    continue;
                }
                let value = declaration.default().value().unwrap_or_default();
                if declaration.has_unresolved_default() {
                    // Says which entity.
                    dtd.normalize_attribute_value(value, false, budget)?;
                }
                budget.charge_size(attribute.chars().count() + value.chars().count())?;
                self.attribute(attribute, value);
            }
        }
        self.out.push('>');
        Ok(())
    }

    fn end_element(&mut self, name: &str) {
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
    }

    fn characters(&mut self, text: &str) {
        self.escaped(text, |_| false);
    }

    fn reference_data(&mut self, text: &str) {
        self.characters(text);
    }

    fn markup(&mut self) {}

    fn comment(&mut self, text: &str) -> Result<(), Error> {
        self.verbatim("<!--", text, "-->")
    }

    fn processing_instruction(&mut self, text: &str) -> Result<(), Error> {
        self.verbatim("<?", text, "?>")
    }

    /// What the reference stands for is not known. That an entity is declared outside of a
    /// `standalone` document changes nothing about its text.
    fn violation(&mut self, kind: ValidityErrorKind) -> Result<(), Error> {
        match kind {
            ValidityErrorKind::EntityNotDeclared { name } => Err(Error::from(DtdError::detached(
                DtdErrorKind::UndeclaredGeneralEntity(name),
            ))),
            _ => Ok(()),
        }
    }
}
