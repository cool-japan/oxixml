//! Reading a document type definition into a [`Dtd`].
//!
//! [`DtdParser`] is the entry point. It carries the two policy knobs that make
//! DTD processing safe on untrusted input — the
//! [`EntityResolver`] (which is [`DenyExternalEntities`]
//! by default, so nothing external is fetched) and the
//! [`ExpansionLimits`] — and offers three ways in:
//!
//! * [`parse_doctype`](DtdParser::parse_doctype) — the whole document type
//!   declaration, `name ExternalID? ('[' … ']')?`, exactly the payload of the
//!   [`Event::DocType`](oxixml_xml::events::Event::DocType) event; the internal
//!   subset is read first and the external subset (when the resolver supplies
//!   it) second, so that internal declarations take precedence as XML 1.0 §2.8
//!   requires.
//! * [`parse_internal_subset`](DtdParser::parse_internal_subset) — just the
//!   declarations between the square brackets.
//! * [`parse_external_subset`](DtdParser::parse_external_subset) — a standalone
//!   `.dtd` file, where conditional sections and parameter entities inside
//!   declarations are permitted.

mod content;

pub use content::{MAX_CONTENT_MODEL_DEPTH, MAX_CONTENT_MODEL_POSITIONS};
mod scanner;
mod subset;

use oxixml_support::pos::LineColTracker;
use oxixml_xml::XmlVersion;

use crate::error::{DtdError, DtdErrorKind, ValidityError, ValidityErrorKind};
use crate::limits::{Budget, ExpansionLimits};
use crate::model::{DefaultDecl, Dtd};
use crate::names::{find_restricted_char, normalize_line_ends};
use crate::resolver::{
    DenyExternalEntities, EntityResolver, ExternalKind, ResolveRequest, ResolvedEntity,
    ResolverError,
};
use crate::text_declaration::without_text_declaration;
use scanner::{Scanner, Source};
use subset::{Stop, SubsetParser};

/// What an error in the external subset of a document type declaration names as the entity it is
/// in: that subset has no name of its own. SAX calls it so, too.
const EXTERNAL_SUBSET: &str = "[dtd]";

/// Reads DTD text into a [`Dtd`].
///
/// # Examples
///
/// ```
/// use oxixml_dtd::{DtdParser, ExpansionLimits};
///
/// let dtd = DtdParser::new()
///     .with_limits(ExpansionLimits::STRICT)
///     .parse_doctype(r#"greeting SYSTEM "unused.dtd" [ <!ELEMENT greeting (#PCDATA)> ]"#);
///
/// // The external subset was named but the default resolver refuses it, so the
/// // parse fails rather than silently fetching `unused.dtd`.
/// assert!(dtd.is_err());
///
/// let dtd = DtdParser::new().parse_doctype("greeting [ <!ELEMENT greeting (#PCDATA)> ]")?;
/// assert_eq!(dtd.name(), Some("greeting"));
/// # Ok::<(), oxixml_dtd::DtdError>(())
/// ```
pub struct DtdParser {
    resolver: Box<dyn EntityResolver>,
    limits: ExpansionLimits,
    budget: Budget,
    version: XmlVersion,
    /// Whether the document is `standalone="yes"`.
    standalone: bool,
    /// Whether the DTD is read for a processor that validates.
    validating: bool,
}

impl Default for DtdParser {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for DtdParser {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DtdParser")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl DtdParser {
    /// Creates a parser that refuses every external entity and uses
    /// [`ExpansionLimits::DEFAULT`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            resolver: Box::new(DenyExternalEntities),
            limits: ExpansionLimits::DEFAULT,
            budget: ExpansionLimits::DEFAULT.budget(),
            version: XmlVersion::Implicit1_0,
            standalone: false,
            validating: true,
        }
    }

    /// Installs an [`EntityResolver`], enabling external entities.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Box<dyn EntityResolver>) -> Self {
        self.resolver = resolver;
        self
    }

    /// Sets the entity-expansion budget.
    #[must_use]
    pub fn with_limits(mut self, limits: ExpansionLimits) -> Self {
        self.limits = limits;
        self.budget = limits.budget();
        self
    }

    /// Reads the DTD as part of a document of `version` of XML, which holds for every entity the
    /// DTD is made of (XML 1.1 §4.3.4): XML 1.1 knows further line ends, allows a character
    /// reference to more characters, and fewer characters written as themselves. XML 1.0 by
    /// default. [`DocumentValidator`](crate::DocumentValidator) takes the version from the
    /// document.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_dtd::DtdParser;
    /// use oxixml_xml::XmlVersion;
    ///
    /// let subset = r#"<!ENTITY bell "&#7;">"#;
    /// assert!(DtdParser::new().parse_internal_subset(subset).is_err());
    ///
    /// let dtd = DtdParser::new()
    ///     .with_xml_version(XmlVersion::Explicit1_1)
    ///     .parse_internal_subset(subset)?;
    /// assert_eq!(dtd.general_entity("bell").and_then(|e| e.internal_text()), Some("\u{7}"));
    /// # Ok::<(), oxixml_dtd::DtdError>(())
    /// ```
    #[must_use]
    pub fn with_xml_version(mut self, version: XmlVersion) -> Self {
        self.version = version;
        self
    }

    /// Reads the DTD as part of a document that is `standalone="yes"`, or not, as by default.
    /// [`DocumentValidator`](crate::DocumentValidator) takes this from the document.
    #[must_use]
    pub fn with_standalone(mut self, standalone: bool) -> Self {
        self.standalone = standalone;
        self
    }

    /// Reads the DTD for a processor that validates, as by default, or for one that does not (XML
    /// 1.0 §5.1), which needs the entities and attributes declared, and nothing else:
    ///
    /// * The external subset or an external parameter entity that the resolver does not supply is
    ///   left out, where it is an error by default. The attribute-list and entity declarations
    ///   after the reference to it are not used, since it may have declared the same names, and the
    ///   first declaration binds; with [`with_standalone`](Self::with_standalone) they are.
    ///   [`Dtd::has_left_out_entities`] tells whether anything was left out.
    /// * Element type declarations are checked, and not kept: their content models may name any
    ///   number of element types.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_dtd::DtdParser;
    ///
    /// let declaration = r#"a SYSTEM "a.dtd" [<!ATTLIST a b CDATA "c">]"#;
    /// assert!(DtdParser::new().parse_doctype(declaration).is_err());
    ///
    /// let dtd = DtdParser::new()
    ///     .with_validation(false)
    ///     .parse_doctype(declaration)?;
    /// assert!(dtd.has_left_out_entities());
    /// let default = dtd.attributes("a").and_then(|list| list.get("b")?.default().value());
    /// assert_eq!(default, Some("c"));
    /// # Ok::<(), oxixml_dtd::DtdError>(())
    /// ```
    #[must_use]
    pub fn with_validation(mut self, validate: bool) -> Self {
        self.validating = validate;
        self
    }

    /// Sets the version of XML of the document whose declaration is read next, and whether it is
    /// `standalone="yes"`.
    pub(crate) fn set_document(&mut self, version: XmlVersion, standalone: bool) {
        self.version = version;
        self.standalone = standalone;
    }

    /// An empty DTD of the version of XML to be read, for a parse that starts with a fresh
    /// budget.
    fn start(&mut self) -> Dtd {
        self.budget = self.limits.budget();
        let mut dtd = Dtd::new();
        dtd.set_xml_version(self.version);
        dtd
    }

    /// The configured limits.
    #[must_use]
    pub fn limits(&self) -> ExpansionLimits {
        self.limits
    }

    /// How much of the expansion budget the last parse consumed.
    ///
    /// [`DocumentValidator`](crate::DocumentValidator) shares this same running total with the
    /// content it validates after the DTD is read — it seeds its own expansion budget from this
    /// value and writes the further cost of validating a document's content back into it once
    /// finished — so a parser driven through [`DocumentValidator`](crate::DocumentValidator)
    /// reports the combined DTD-and-content total here, not just the DTD-phase share.
    #[must_use]
    pub fn budget(&self) -> Budget {
        self.budget
    }

    /// Overwrites the expansion budget, keeping the configured [`limits`](Self::limits).
    ///
    /// Used by [`DocumentValidator`](crate::DocumentValidator) to write the cost of validating a
    /// document's content back into this parser's own running total, so that the two phases
    /// share one genuinely combined budget rather than each silently getting its own full
    /// allowance.
    pub(crate) fn set_budget(&mut self, budget: Budget) {
        self.budget = budget;
    }

    /// The installed resolver, for callers that must fetch external entities
    /// themselves — the document driver of [`crate::document`] does this to
    /// expand external parsed general entities in element content.
    pub fn resolver_mut(&mut self) -> &mut dyn EntityResolver {
        &mut *self.resolver
    }

    /// Parses the body of a document type declaration — everything between
    /// `<!DOCTYPE` and the matching `>`.
    ///
    /// # Errors
    ///
    /// Any [`DtdError`]: a syntax error, an undeclared parameter entity, a
    /// denied external entity, or an exhausted expansion budget. The
    /// [entity stack](DtdError::entity_stack) of an error in the external subset
    /// begins with `[dtd]`, and its position is one in that subset.
    pub fn parse_doctype(&mut self, declaration: &str) -> Result<Dtd, DtdError> {
        self.parse_doctype_with_base(declaration, None)
    }

    /// [`parse_doctype`](Self::parse_doctype), with the document's base URI so
    /// that relative system identifiers can be resolved.
    ///
    /// # Errors
    ///
    /// As [`parse_doctype`](Self::parse_doctype).
    pub fn parse_doctype_with_base(
        &mut self,
        declaration: &str,
        base: Option<&str>,
    ) -> Result<Dtd, DtdError> {
        let mut dtd = self.start();
        let declaration = source(declaration, base.map(str::to_owned), self.version, false)?;
        let mut external_id = None;

        {
            let mut parser = SubsetParser::new(
                Scanner::new(declaration),
                &mut dtd,
                &mut *self.resolver,
                &mut self.budget,
                true,
            );
            parser.standalone = self.standalone;
            parser.validating = self.validating;
            parser.skip_whitespace(false)?;
            let name = parser.read_name()?;
            parser.dtd.set_name(name);
            parser.skip_whitespace(false)?;
            if matches!(parser.scanner.peek(), Some('S' | 'P')) {
                let id = parser.read_external_id(false)?;
                parser.dtd.set_external_id(id.clone());
                external_id = Some(id);
                parser.skip_whitespace(false)?;
            }
            if parser.scanner.peek() == Some('[') {
                parser.scanner.next_char();
                parser.run(Stop::CloseBracket)?;
                parser.expect_char(']')?;
            }
            parser.skip_whitespace(false)?;
            if !parser.scanner.is_eof() {
                let found = parser.describe_next();
                return Err(parser.error(DtdErrorKind::Unexpected {
                    expected: "the end of the document type declaration".to_owned(),
                    found,
                }));
            }
        }

        if let Some(id) = external_id {
            let request = ResolveRequest {
                kind: ExternalKind::Subset,
                name: None,
                public_id: id.public_id(),
                system_id: id.system_id().unwrap_or_default(),
                base,
            };
            match resolve(&mut *self.resolver, &request) {
                Err(_) if !self.validating => dtd.leave_out_entity(self.standalone),
                Err(kind) => return Err(DtdError::detached(kind)),
                Ok(resolved) => {
                    let subset = source(&resolved.text, resolved.base, self.version, true)
                        .map_err(|error| error.within(EXTERNAL_SUBSET))?;
                    self.subset_parser(&mut dtd, subset, false)
                        .of_declaration()
                        .run(Stop::Eof)
                        .map_err(|error| error.within(EXTERNAL_SUBSET))?;
                    dtd.set_external_subset_read(true);
                }
            }
        }

        self.finish(&mut dtd)?;
        Ok(dtd)
    }

    /// Parses the declarations of an internal subset — the text between the
    /// square brackets of a document type declaration.
    ///
    /// # Errors
    ///
    /// As [`parse_doctype`](Self::parse_doctype).
    pub fn parse_internal_subset(&mut self, text: &str) -> Result<Dtd, DtdError> {
        let mut dtd = self.start();
        let subset = source(text, None, self.version, false)?;
        self.subset_parser(&mut dtd, subset, true).run(Stop::Eof)?;
        self.finish(&mut dtd)?;
        Ok(dtd)
    }

    /// Parses an external subset: a standalone DTD, where conditional sections
    /// and parameter entities inside markup declarations are permitted.
    ///
    /// # Errors
    ///
    /// As [`parse_doctype`](Self::parse_doctype).
    pub fn parse_external_subset(&mut self, text: &str) -> Result<Dtd, DtdError> {
        self.parse_external_subset_with_base(text, None)
    }

    /// [`parse_external_subset`](Self::parse_external_subset), with a base URI
    /// for relative system identifiers.
    ///
    /// # Errors
    ///
    /// As [`parse_doctype`](Self::parse_doctype).
    pub fn parse_external_subset_with_base(
        &mut self,
        text: &str,
        base: Option<&str>,
    ) -> Result<Dtd, DtdError> {
        let mut dtd = self.start();
        let subset = source(text, base.map(str::to_owned), self.version, true)?;
        self.subset_parser(&mut dtd, subset, false).run(Stop::Eof)?;
        dtd.set_external_subset_read(true);
        self.finish(&mut dtd)?;
        Ok(dtd)
    }

    /// A parser of the declarations of a subset, which adds them to an existing [`Dtd`].
    fn subset_parser<'a>(
        &'a mut self,
        dtd: &'a mut Dtd,
        subset: Source,
        internal: bool,
    ) -> SubsetParser<'a> {
        let (standalone, validating) = (self.standalone, self.validating);
        let mut parser = SubsetParser::new(
            Scanner::new(subset),
            dtd,
            &mut *self.resolver,
            &mut self.budget,
            internal,
        );
        parser.standalone = standalone;
        parser.validating = validating;
        parser
    }

    /// Normalizes attribute defaults and runs the DTD-level validity checks.
    fn finish(&mut self, dtd: &mut Dtd) -> Result<(), DtdError> {
        dtd.reopen();
        normalize_attribute_defaults(dtd, &mut self.budget)?;
        dtd.check_attribute_declarations();
        check_default_values(dtd);
        Ok(())
    }
}

/// Rewrites every attribute default into its normalized form (XML 1.0 §3.3.3),
/// now that every entity declaration is known.
///
/// A default that references an entity the DTD does not declare is left as written and marked
/// ([`AttributeDecl::has_unresolved_default`](crate::AttributeDecl::has_unresolved_default)), and
/// the violation of VC: Entity Declared (§4.1) recorded, if it was not where the default is read:
/// when it is the replacement text of an entity that holds the reference. Every other failure is
/// fatal: recursion, a spent budget, and what no attribute value may refer to, an external entity
/// (§3.1, WFC: No External Entity References) or an unparsed one.
fn normalize_attribute_defaults(dtd: &mut Dtd, budget: &mut Budget) -> Result<(), DtdError> {
    // Each default normalized, or `None` for one that is left as written.
    let mut updates: Vec<(String, String, Option<DefaultDecl>)> = Vec::new();
    let mut undeclared = Vec::new();
    for list in dtd.attribute_lists() {
        for declaration in list.iter() {
            let tokenized = declaration.att_type().is_tokenized();
            let raw = match declaration.default() {
                DefaultDecl::Fixed(value) | DefaultDecl::Default(value) => value,
                DefaultDecl::Required | DefaultDecl::Implied => continue,
            };
            let normalized = match dtd.normalize_attribute_value(raw, tokenized, budget) {
                Ok(value) => value,
                Err(error) => match error.kind() {
                    DtdErrorKind::UndeclaredGeneralEntity(name) => {
                        if !raw.contains(&format!("&{name};")) {
                            undeclared.push(ValidityError::new(
                                ValidityErrorKind::EntityNotDeclared { name: name.clone() },
                                declaration.position(),
                            ));
                        }
                        updates.push((
                            list.element().to_owned(),
                            declaration.name().to_owned(),
                            None,
                        ));
                        continue;
                    }
                    _ => {
                        let position = declaration.position();
                        return Err(DtdError::new(error.into_kind(), position, Vec::new()));
                    }
                },
            };
            let replacement = match declaration.default() {
                DefaultDecl::Fixed(_) => DefaultDecl::Fixed(normalized),
                _ => DefaultDecl::Default(normalized),
            };
            updates.push((
                list.element().to_owned(),
                declaration.name().to_owned(),
                Some(replacement),
            ));
        }
    }
    for (element, attribute, default) in updates {
        if let Some(list) = dtd.attributes_mut(&element)
            && let Some(declaration) = list.get_mut(&attribute)
        {
            match default {
                Some(default) => declaration.set_default(default),
                None => declaration.leave_default_unresolved(),
            }
        }
    }
    for error in undeclared {
        dtd.push_declaration_error(error);
    }
    Ok(())
}

/// VC: Attribute Default Value Syntactically Correct (XML 1.0 §3.3.2).
fn check_default_values(dtd: &mut Dtd) {
    let mut errors = Vec::new();
    for list in dtd.attribute_lists() {
        for declaration in list.iter() {
            let Some(value) = declaration.default().value() else {
                continue;
            };
            if let Some(reason) =
                crate::validate::attributes::syntactic_error(declaration.att_type(), value)
            {
                errors.push(ValidityError::new(
                    ValidityErrorKind::DefaultValueInvalid {
                        element: list.element().to_owned(),
                        attribute: declaration.name().to_owned(),
                        value: value.to_owned(),
                        reason,
                    },
                    declaration.position(),
                ));
            }
        }
    }
    for error in errors {
        dtd.push_declaration_error(error);
    }
}

/// Asks `resolver` for the entity `request` describes.
pub(crate) fn resolve(
    resolver: &mut dyn EntityResolver,
    request: &ResolveRequest<'_>,
) -> Result<ResolvedEntity, DtdErrorKind> {
    let system_id = request.system_id.to_owned();
    resolver.resolve(request).map_err(|error| match error {
        ResolverError::Denied => DtdErrorKind::ExternalEntityDenied { system_id },
        ResolverError::Unavailable(reason) => {
            DtdErrorKind::ExternalEntityUnavailable { system_id, reason }
        }
    })
}

/// `text`, the text of a subset or of an external parsed entity whose base URI is `base`, as the
/// scanner reads it: checked for characters that may not be written as themselves, with its line
/// ends normalized and, when it is `external`, without its text declaration.
///
/// # Errors
///
/// What is wrong with the text, and where in it.
fn source(
    text: &str,
    base: Option<String>,
    version: XmlVersion,
    external: bool,
) -> Result<Source, DtdError> {
    // As every position the scanner tells: one in the text with its line ends normalized.
    let position = |offset: usize| {
        let before = normalize_line_ends(text.get(..offset).unwrap_or_default(), version);
        let mut tracker = LineColTracker::skipping_byte_order_mark();
        tracker.advance(before.as_bytes());
        tracker.position()
    };
    if let Some((offset, c)) = find_restricted_char(text, version) {
        return Err(DtdError::new(
            DtdErrorKind::InvalidCharacter(c),
            position(offset),
            Vec::new(),
        ));
    }
    let body = if external {
        without_text_declaration(text, version).map_err(|reason| {
            DtdError::new(
                DtdErrorKind::InvalidTextDeclaration { reason },
                position(0),
                Vec::new(),
            )
        })?
    } else {
        text
    };
    Ok(Source {
        text: normalize_line_ends(body, version).into_owned(),
        start: position(text.len() - body.len()),
        base,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AttributeType, EntityDecl};
    use crate::resolver::MemoryResolver;
    use oxixml_support::pos::TextPosition;

    #[test]
    fn a_source_begins_after_its_text_declaration() -> Result<(), crate::DtdError> {
        let declaration = "<?xml version='1.0'\r\n encoding='UTF-8'?>";
        for (text, external, body, start) in [
            (
                format!("{declaration}a\r\nb"),
                true,
                "a\nb",
                TextPosition::new(1, 19, 39),
            ),
            (
                format!("\u{feff}{declaration}a"),
                true,
                "a",
                TextPosition::new(1, 19, 42),
            ),
            (
                "<?xml-stylesheet?>rest".to_owned(),
                true,
                "<?xml-stylesheet?>rest",
                TextPosition::start(),
            ),
            ("rest".to_owned(), true, "rest", TextPosition::start()),
            ("rest\r".to_owned(), false, "rest\n", TextPosition::start()),
        ] {
            let source = source(&text, None, XmlVersion::Implicit1_0, external)?;
            assert_eq!((source.text.as_str(), source.start), (body, start));
        }
        Ok(())
    }

    #[test]
    fn doctype_declarations_yield_the_root_name_and_internal_subset() -> Result<(), crate::DtdError>
    {
        let dtd = DtdParser::new().parse_doctype("root [ <!ELEMENT root EMPTY> ]")?;
        assert_eq!(dtd.name(), Some("root"));
        assert!(dtd.element("root").is_some());
        assert!(!dtd.has_external_subset());
        Ok(())
    }

    #[test]
    fn the_internal_subset_wins_over_the_external_one() -> Result<(), crate::DtdError> {
        let resolver = MemoryResolver::new().with("ext.dtd", r#"<!ENTITY who "external">"#);
        let dtd = DtdParser::new()
            .with_resolver(Box::new(resolver))
            .parse_doctype(r#"root SYSTEM "ext.dtd" [ <!ENTITY who "internal"> ]"#)?;
        assert_eq!(
            dtd.general_entity("who")
                .and_then(EntityDecl::internal_text),
            Some("internal")
        );
        assert!(dtd.external_subset_read());
        Ok(())
    }

    #[test]
    fn attribute_defaults_are_normalized_after_the_whole_dtd_is_read() -> Result<(), crate::DtdError>
    {
        let dtd = DtdParser::new().parse_internal_subset(
            r#"<!ATTLIST a x NMTOKENS " &later;  b "><!ENTITY later "z">"#,
        )?;
        let value = dtd
            .attributes("a")
            .and_then(|list| list.get("x"))
            .and_then(|declaration| declaration.default().value())
            .map(str::to_owned);
        assert_eq!(value.as_deref(), Some("z b"));
        Ok(())
    }

    #[test]
    fn notation_attribute_types_parse() -> Result<(), crate::DtdError> {
        let dtd = DtdParser::new().parse_internal_subset(
            r#"<!NOTATION gif SYSTEM "g"><!ATTLIST a t NOTATION (gif) #IMPLIED>"#,
        )?;
        let att_type = dtd
            .attributes("a")
            .and_then(|list| list.get("t"))
            .map(|declaration| declaration.att_type().clone());
        assert_eq!(
            att_type,
            Some(AttributeType::Notation(vec!["gif".to_owned()]))
        );
        Ok(())
    }
}
