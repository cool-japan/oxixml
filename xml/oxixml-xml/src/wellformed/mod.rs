//! Optional, conformance-grade well-formedness checking.
//!
//! By default this crate parses exactly like `quick-xml` 0.41: the lexer is
//! permissive and only reports the handful of problems that `quick-xml` reports.
//! Setting [`Config::check_well_formedness`] activates the checks implemented
//! here, which together turn the [`Reader`] into a conforming **non-validating**
//! XML processor:
//!
//! * the [`Char`] production is enforced on every piece of character data,
//!   comment, processing instruction and attribute value;
//! * the [`Name`] production is enforced on element, attribute, entity and
//!   processing-instruction-target names;
//! * the document structure of [section 2.1] is enforced (a single root element,
//!   the XML declaration only at the very beginning, at most one document type
//!   declaration before the root element, and no character data outside the root
//!   element);
//! * the [`XMLDecl`] and [`doctypedecl`] productions — including the whole
//!   grammar of the internal subset — are enforced;
//! * the [Entity Declared], [Parsed Entity], [No Recursion] and
//!   [No `<` in Attribute Values] constraints are enforced.
//!
//! *Validity* constraints (content models, attribute types, ID uniqueness) are
//! deliberately **not** enforced: they require a validating processor.
//!
//! [`Config::check_well_formedness`]: crate::reader::Config::check_well_formedness
//! [`Reader`]: crate::reader::Reader
//! [`Char`]: https://www.w3.org/TR/xml/#NT-Char
//! [`Name`]: https://www.w3.org/TR/xml/#NT-Name
//! [`XMLDecl`]: https://www.w3.org/TR/xml/#NT-XMLDecl
//! [`doctypedecl`]: https://www.w3.org/TR/xml/#NT-doctypedecl
//! [section 2.1]: https://www.w3.org/TR/xml/#sec-well-formed
//! [Entity Declared]: https://www.w3.org/TR/xml/#wf-entdeclared
//! [Parsed Entity]: https://www.w3.org/TR/xml/#wf-parsedent
//! [No Recursion]: https://www.w3.org/TR/xml/#norecursion
//! [No `<` in Attribute Values]: https://www.w3.org/TR/xml/#CleanAttrVals

mod attribute_value;
pub(crate) mod chars;
pub(crate) mod decl;
pub(crate) mod dtd;
pub(crate) mod limits;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use crate::XmlVersion;
use crate::encoding::Decoder;
use crate::errors::{Error, Result, WellFormedError};
use crate::events::Event;
use crate::utils::SeenNames;
use crate::wellformed::attribute_value::ReplacementText;
use crate::wellformed::chars::{
    is_literal_char, is_name, is_name_char, is_name_start_char, is_ncname, is_qname, is_space,
};
pub(crate) use crate::wellformed::dtd::NamespaceDefault;
use crate::wellformed::dtd::{Dtd, Entity};
use crate::wellformed::limits::{Budget, Limits};

/// The five entities that XML predefines and that therefore never need to be
/// declared: <https://www.w3.org/TR/xml/#sec-predefined-ent>.
pub(crate) const PREDEFINED_ENTITIES: [&str; 5] = ["amp", "lt", "gt", "apos", "quot"];

/// Incremental well-formedness checker driven by the [`Reader`](crate::reader::Reader).
///
/// One instance follows one entity: the outer instance follows the document
/// entity, and [`Self::nested`] instances follow the replacement text of general
/// entities.
#[derive(Clone, Debug)]
pub(crate) struct WellFormed {
    /// Declarations gathered from the document type declaration.
    dtd: Arc<Dtd>,
    /// Names of the general entities currently being expanded, innermost last.
    stack: Vec<String>,
    /// Budget shared by every checker of this document, which bounds the total
    /// amount of entity expansion (see [`limits`]).
    budget: Arc<Budget>,
    /// The limits the budget and the depth of [`Self::stack`] are held to.
    limits: Limits,
    /// XML version of the document, taken from the XML declaration.
    version: XmlVersion,
    /// Number of open elements.
    depth: usize,
    /// Whether a root element has been seen.
    seen_root: bool,
    /// Whether the document declares `standalone="yes"`.
    standalone: bool,
    /// Whether a document type declaration has been seen.
    seen_doctype: bool,
    /// Whether any event at all has been seen, used to place the XML declaration.
    seen_event: bool,
    /// Whether this checker follows the replacement text of an entity rather
    /// than the document entity. Fragments have no root element and may contain
    /// character data at the top level.
    fragment: bool,
    /// Whether the document is processed by a namespace-aware reader, in which
    /// case the extra name constraints of [Namespaces in XML] apply.
    ///
    /// [Namespaces in XML]: https://www.w3.org/TR/xml-names/
    namespace_aware: bool,
    /// The internal entities whose replacement text has been checked as content,
    /// and what each took, kept by the checker of the document entity.
    checked: Option<Box<CheckedEntities>>,
    /// The internal entities that refer to others and whose replacement text has been checked as
    /// part of an attribute value, and what each took.
    checked_in_values: CheckedEntities,
    /// How many bytes of the event's content precede the part that is wrong, when the last error
    /// was found inside a declaration.
    error_offset: Option<usize>,
}

/// What checking the replacement text of an internal entity as content took, the
/// entities it refers to included, when the check found nothing wrong.
///
/// The check comes out the same wherever the entity is referred to: the text, the
/// declarations and the document's version are the same, and an entity that checked
/// out once refers to none of the entities open around a later reference to it, as
/// each of those refers to it in turn and the check would have found the recursion.
/// Only the depth and the budget depend on where the reference is: the entities open
/// around it add to the depth, and the budget is charged the same amounts again.
#[derive(Clone, Copy, Debug)]
struct CheckedEntity {
    /// The most entities open at once while it was checked, itself included.
    depth: usize,
    /// The expansions it was charged, its own included.
    expansions: usize,
    /// The bytes of replacement text it was charged, its own included.
    bytes: usize,
}

/// The internal entities whose replacement text has been checked, by name.
type CheckedEntities = HashMap<String, CheckedEntity>;

impl Default for WellFormed {
    fn default() -> Self {
        Self {
            dtd: Arc::new(Dtd::default()),
            stack: Vec::new(),
            budget: Budget::new(),
            limits: Limits::default(),
            version: XmlVersion::Implicit1_0,
            standalone: false,
            depth: 0,
            seen_root: false,
            seen_doctype: false,
            seen_event: false,
            fragment: false,
            namespace_aware: false,
            checked: None,
            checked_in_values: HashMap::new(),
            error_offset: None,
        }
    }
}

impl WellFormed {
    /// Number of currently open elements.
    #[inline]
    pub(crate) const fn depth(&self) -> usize {
        self.depth
    }

    /// Sets the limits on entity expansion, which the reader takes from its
    /// configuration before each check.
    #[inline]
    pub(crate) const fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// Creates a checker for the replacement text of an entity, sharing this
    /// checker's declarations and expansion budget.
    ///
    /// The names of the open entities are the caller's to hand over; between two
    /// events of the document, none are open.
    pub(crate) fn nested(&self) -> Self {
        Self {
            dtd: Arc::clone(&self.dtd),
            stack: Vec::new(),
            budget: Arc::clone(&self.budget),
            limits: self.limits,
            version: self.version,
            standalone: self.standalone,
            depth: 0,
            seen_root: false,
            seen_doctype: false,
            seen_event: true,
            fragment: true,
            namespace_aware: self.namespace_aware,
            checked: None,
            checked_in_values: HashMap::new(),
            error_offset: None,
        }
    }

    /// Returns the replacement text of an internal general entity declared by the
    /// document's internal subset, if any.
    #[inline]
    pub(crate) fn declared_entity(&self, name: &str) -> Option<&str> {
        match self.dtd.entities.get(name) {
            Some(Entity::Internal(replacement)) => Some(&replacement.text),
            _ => None,
        }
    }

    /// The namespace declarations that the internal subset supplies as attribute
    /// defaults, in the order they are declared.
    #[inline]
    pub(crate) fn namespace_defaults(&self) -> &[NamespaceDefault] {
        &self.dtd.namespace_defaults
    }

    /// Switches on the extra name constraints of Namespaces in XML.
    #[inline]
    pub(crate) const fn set_namespace_aware(&mut self) {
        self.namespace_aware = true;
    }

    /// How many bytes of the content of the XML or document type declaration checked last precede
    /// the part that its error is about; `None` for an error of the event as a whole. Asking
    /// takes the answer.
    pub(crate) const fn take_error_offset(&mut self) -> Option<usize> {
        self.error_offset.take()
    }

    /// Rejects a name that must be an `NCName` while namespace processing is on:
    /// an entity name or a processing instruction target, neither of which
    /// [Namespaces in XML 1.0 §7](https://www.w3.org/TR/xml-names/#Conformance)
    /// lets contain a colon.
    fn require_ncname(&self, name: &str) -> Result<()> {
        if !self.namespace_aware || is_ncname(name) {
            Ok(())
        } else {
            Err(WellFormedError::InvalidNcName(name.to_owned()).into())
        }
    }

    /// Rejects a name that must be a `QName` while namespace processing is on.
    fn require_qname(&self, name: &str) -> Result<()> {
        if !self.namespace_aware || is_qname(name) {
            Ok(())
        } else {
            Err(WellFormedError::InvalidQName(name.to_owned()).into())
        }
    }

    /// Validates one event. Called for every event the reader produces while
    /// [`Config::check_well_formedness`](crate::reader::Config::check_well_formedness)
    /// is enabled.
    pub(crate) fn check(&mut self, event: &Event<'_>, decoder: Decoder) -> Result<()> {
        let was_first = !self.seen_event;
        self.seen_event = true;
        match event {
            Event::Decl(declaration) => {
                if !was_first || self.fragment {
                    return Err(WellFormedError::MisplacedXmlDeclaration.into());
                }
                let text = decoder.decode(declaration)?;
                let declaration = decl::validate(&text).map_err(|(error, offset)| {
                    self.error_offset = Some(input_offset(&text, offset, declaration, decoder));
                    error
                })?;
                self.version = declaration.version;
                self.standalone = declaration.standalone;
                Ok(())
            }
            Event::DocType(doctype) => {
                if self.fragment || self.seen_doctype || self.seen_root || self.depth > 0 {
                    return Err(WellFormedError::MisplacedDoctype.into());
                }
                self.seen_doctype = true;
                self.checked = None;
                self.checked_in_values.clear();
                let text = decoder.decode(doctype)?;
                self.dtd = Arc::new(
                    dtd::validate_doctype(
                        &text,
                        self.version,
                        self.namespace_aware,
                        self.standalone,
                        self.limits,
                    )
                    .map_err(|(error, offset)| {
                        self.error_offset = Some(input_offset(&text, offset, doctype, decoder));
                        match text {
                            // Decoding changed nothing: the bytes of the text are those of the
                            // input.
                            Cow::Borrowed(_) => error,
                            Cow::Owned(_) => with_input_bytes(error, doctype, decoder),
                        }
                    })?,
                );
                Ok(())
            }
            Event::Start(start) => {
                self.enter_element()?;
                self.depth += 1;
                self.check_tag(start, decoder)
            }
            Event::Empty(start) => {
                self.enter_element()?;
                self.check_tag(start, decoder)
            }
            Event::End(end) => {
                self.depth = self.depth.saturating_sub(1);
                let end_name = end.name();
                let name = decoder.decode(end_name.as_ref())?;
                require_name(&name)?;
                self.require_qname(&name)
            }
            Event::Text(text) => {
                let decoded = decoder.decode(text)?;
                self.check_characters(&decoded)?;
                if decoded.contains("]]>") {
                    return Err(WellFormedError::CDataEndInContent.into());
                }
                if !self.fragment && self.depth == 0 && !decoded.chars().all(is_space) {
                    return Err(WellFormedError::ContentOutsideRoot.into());
                }
                Ok(())
            }
            Event::CData(cdata) => {
                if !self.fragment && self.depth == 0 {
                    return Err(WellFormedError::ContentOutsideRoot.into());
                }
                let decoded = decoder.decode(cdata)?;
                self.check_characters(&decoded)
            }
            Event::Comment(comment) => {
                let decoded = decoder.decode(comment)?;
                self.check_characters(&decoded)?;
                if decoded.contains("--") || decoded.ends_with('-') {
                    return Err(Error::IllFormed(
                        crate::errors::IllFormedError::DoubleHyphenInComment,
                    ));
                }
                Ok(())
            }
            Event::PI(instruction) => {
                let target = decoder.decode(instruction.target())?;
                require_name(&target)?;
                self.require_ncname(&target)?;
                if target.eq_ignore_ascii_case("xml") {
                    return Err(WellFormedError::ReservedPiTarget(target.into_owned()).into());
                }
                let content = decoder.decode(instruction.content())?;
                if !content.is_empty() && !content.starts_with(is_space) {
                    return Err(WellFormedError::InvalidName(target.into_owned()).into());
                }
                self.check_characters(&content)
            }
            Event::GeneralRef(reference) => {
                if !self.fragment && self.depth == 0 {
                    return Err(WellFormedError::ContentOutsideRoot.into());
                }
                let name = decoder.decode(reference)?;
                if !name.starts_with('#') {
                    // A reference that does not even name a `Name` is reported as
                    // such, as it is without namespace processing.
                    require_name(&name)?;
                    self.require_ncname(&name)?;
                }
                self.check_reference(&name)
            }
            Event::Eof => {
                if !self.fragment && !self.seen_root {
                    return Err(WellFormedError::MissingRootElement.into());
                }
                Ok(())
            }
        }
    }

    /// Records that a new element starts, rejecting a second root element.
    fn enter_element(&mut self) -> Result<()> {
        if self.depth == 0 && !self.fragment {
            if self.seen_root {
                return Err(WellFormedError::MultipleRootElements.into());
            }
            self.seen_root = true;
        }
        Ok(())
    }

    /// Validates a start or empty-element tag against the [`STag`] production.
    ///
    /// ```text
    /// STag      ::= '<' Name (S Attribute)* S? '>'
    /// Attribute ::= Name Eq AttValue
    /// ```
    ///
    /// The reader hands over the text between `<` and `>` (with a trailing `/`
    /// already removed for empty-element tags), so only the middle is scanned.
    ///
    /// [`STag`]: https://www.w3.org/TR/xml/#NT-STag
    fn check_tag(&mut self, start: &crate::events::BytesStart<'_>, decoder: Decoder) -> Result<()> {
        let content = decoder.decode(start)?;
        self.check_characters(&content)?;
        let mut cursor = TagCursor {
            input: &content,
            pos: 0,
        };
        let element = cursor.name()?;
        self.require_qname(element)?;
        let mut seen = SeenNames::new();
        while cursor.skip_space() && !cursor.is_empty() {
            let key = cursor.name()?;
            if !seen.insert(key) {
                return Err(WellFormedError::DuplicateAttribute(key.to_owned()).into());
            }
            self.require_qname(key)?;
            cursor.eq(key)?;
            let value = cursor.att_value(key)?;
            // Namespaces in XML 1.0 does not allow a prefix to be unbound, while
            // section 6.1 of Namespaces in XML 1.1 introduces exactly that:
            // `xmlns:p=""` undeclares the prefix `p`.
            if self.namespace_aware
                && !matches!(self.version, XmlVersion::Explicit1_1)
                && value.is_empty()
                && let Some(prefix) = key.strip_prefix("xmlns:")
            {
                return Err(WellFormedError::EmptyPrefixBinding(prefix.to_owned()).into());
            }
            self.check_value_references(value)?;
        }
        if cursor.is_empty() {
            Ok(())
        } else {
            Err(WellFormedError::MalformedTag(format!(
                "white space is required before the attribute `{}`",
                cursor.snippet()
            ))
            .into())
        }
    }

    /// Rejects characters that may not appear literally in the document:
    /// everything outside the `Char` production of the document version and, for
    /// XML 1.1, everything inside its [`RestrictedChar`] production.
    ///
    /// The same code points remain legal when they are written as a character
    /// reference, which [`dtd::check_character_reference`] validates instead.
    ///
    /// Replacement text of an entity (`self.fragment`) is exempt: character
    /// references inside an entity value have already been expanded when the
    /// declaration was read, so what is checked here is no longer literal text.
    ///
    /// [`RestrictedChar`]: https://www.w3.org/TR/xml11/#NT-RestrictedChar
    fn check_characters(&self, text: &str) -> Result<()> {
        let version = self.version;
        let invalid = if self.fragment {
            text.chars().find(|ch| !chars::is_char(*ch, version))
        } else {
            text.chars().find(|ch| !is_literal_char(*ch, version))
        };
        match invalid {
            Some(ch) => Err(WellFormedError::InvalidCharacter(ch).into()),
            None => Ok(()),
        }
    }

    /// Validates every `&...;` reference inside an attribute value.
    fn check_value_references(&mut self, value: &str) -> Result<()> {
        let dtd = Arc::clone(&self.dtd);
        attribute_value::ValueChecker {
            dtd: &dtd,
            version: self.version,
            namespace_aware: self.namespace_aware,
            budget: &self.budget,
            limits: &self.limits,
        }
        .check(value, &mut self.stack, &mut self.checked_in_values)?;
        Ok(())
    }

    /// Validates a reference found in element content, given the text between
    /// `&` and `;`: the reference itself and, when it refers to an internal
    /// entity, its replacement text and the entities that refers to in turn.
    ///
    /// The replacement text of each internal entity is checked once: a later
    /// reference to it charges the budget what the check took, at once, unless
    /// that would pass a limit, in which case the text is checked again, which
    /// finds where (see [`CheckedEntity`]).
    fn check_reference(&mut self, name: &str) -> Result<()> {
        let dtd = Arc::clone(&self.dtd);
        let mut checked = self.checked.take().unwrap_or_default();
        let outcome = match self.referred_text(&dtd, name, &checked) {
            Ok(Some(replacement)) => {
                self.check_replacement_content(&dtd, name, replacement, &mut checked)
            }
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        self.checked = Some(checked);
        outcome
    }

    /// Checks a reference to `name` made where this checker is, and returns the
    /// replacement text of `name` when it is an internal entity, whose text must
    /// be checked as content: its expansion is charged against the budget. An
    /// entity of `checked` is not returned, but charged what its check took, when
    /// the limits leave room for it.
    fn referred_text<'d>(
        &self,
        dtd: &'d Dtd,
        name: &str,
        checked: &CheckedEntities,
    ) -> Result<Option<&'d str>> {
        if name.starts_with('#') {
            dtd::check_character_reference(name, self.version)?;
            return Ok(None);
        }
        require_name(name)?;
        if PREDEFINED_ENTITIES.contains(&name) {
            return Ok(None);
        }
        match dtd.entities.get(name) {
            Some(Entity::Unparsed) => {
                Err(WellFormedError::UnparsedEntityReference(name.to_owned()).into())
            }
            // The replacement text of an external entity is never read, so no
            // further constraint can be checked.
            Some(Entity::External) => Ok(None),
            Some(Entity::Internal(ReplacementText {
                text: replacement, ..
            })) => {
                if self.stack.iter().any(|open| open == name) {
                    return Err(WellFormedError::RecursiveEntity(name.to_owned()).into());
                }
                let open = self.stack.len();
                if let Some(known) = checked.get(name)
                    && open.saturating_add(known.depth) <= self.limits.depth
                    && self
                        .budget
                        .charge_all(known.expansions, known.bytes, &self.limits)
                {
                    self.budget.reach(open + known.depth);
                    return Ok(None);
                }
                self.limits.check_depth(name, open)?;
                self.budget.charge(name, replacement.len(), &self.limits)?;
                Ok(Some(replacement))
            }
            None if dtd.incomplete => Ok(None),
            None => Err(WellFormedError::UndeclaredEntity(name.to_owned()).into()),
        }
    }

    /// Checks a reference that the replacement text of an entity holds, as
    /// [`Self::check`] checks one found in a fragment, and returns the name and
    /// the replacement text of the internal entity it refers to, if it does.
    fn referred_entity<'r, 'd>(
        &mut self,
        dtd: &'d Dtd,
        reference: &'r [u8],
        checked: &CheckedEntities,
    ) -> Result<Option<(Cow<'r, str>, &'d str)>> {
        self.seen_event = true;
        let name = Decoder::utf8().decode(reference)?;
        if !name.starts_with('#') {
            require_name(&name)?;
            self.require_ncname(&name)?;
        }
        Ok(self
            .referred_text(dtd, &name, checked)?
            .map(|replacement| (name, replacement)))
    }

    /// The frame in which the replacement text of the entity `name`, referred to
    /// where this checker is, is checked. The names of the open entities move to
    /// the checker of the frame, [`Frame::close`] gives them back: a copy for each
    /// entity would take memory in the square of the depth.
    fn frame<'d>(&mut self, name: &str, replacement: &'d str) -> Frame<'d> {
        let open = self.stack.len();
        let outer_deepest = self.budget.swap_deepest(open + 1);
        let charged = self.budget.totals();
        #[cfg(test)]
        self.budget
            .texts_read
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut checker = self.nested();
        checker.stack = std::mem::take(&mut self.stack);
        checker.stack.push(name.to_owned());
        Frame {
            name: name.to_owned(),
            reader: crate::reader::Reader::from_str(replacement),
            checker,
            open,
            outer_deepest,
            charged,
            len: replacement.len(),
        }
    }

    /// Checks that `replacement`, the replacement text of the entity `name`
    /// referred to where this checker is, matches the [`content`] production,
    /// and so on for the entities it refers to.
    ///
    /// Each entity being checked has a [`Frame`] of its own, those around the
    /// innermost on a list, rather than a call of its own on the stack: their
    /// nesting, which
    /// [`Config::max_entity_depth`](crate::reader::Config::max_entity_depth)
    /// bounds, does not grow the stack.
    ///
    /// [`content`]: https://www.w3.org/TR/xml/#NT-content
    fn check_replacement_content(
        &mut self,
        dtd: &Dtd,
        name: &str,
        replacement: &str,
        checked: &mut CheckedEntities,
    ) -> Result<()> {
        let mut around: Vec<Frame<'_>> = Vec::new();
        let mut frame = self.frame(name, replacement);
        loop {
            let event = match frame.reader.read_event() {
                Ok(event) => event,
                Err(error) => return Err(in_entities(&around, &frame, error)),
            };
            let outcome = match &event {
                Event::GeneralRef(reference) => {
                    frame.checker.referred_entity(dtd, reference, checked)
                }
                Event::Eof => frame
                    .checker
                    .check(&event, Decoder::utf8())
                    .and_then(|()| frame.checker.require_balanced())
                    .map(|()| None),
                _ => frame.checker.check(&event, Decoder::utf8()).map(|()| None),
            };
            match outcome {
                Err(error) => return Err(in_entities(&around, &frame, error)),
                Ok(Some((entity, text))) => {
                    let inner = frame.checker.frame(&entity, text);
                    around.push(std::mem::replace(&mut frame, inner));
                }
                Ok(None) if matches!(event, Event::Eof) => {
                    frame.record(checked);
                    let open = frame.close();
                    match around.pop() {
                        Some(outer) => {
                            frame = outer;
                            frame.checker.stack = open;
                        }
                        None => {
                            self.stack = open;
                            return Ok(());
                        }
                    }
                }
                Ok(None) => {}
            }
        }
    }

    /// Checks that every element the replacement text of an entity opens is
    /// closed in it.
    fn require_balanced(&self) -> Result<()> {
        if self.depth() == 0 {
            Ok(())
        } else {
            Err(
                WellFormedError::MalformedTag("an element is opened but not closed".to_owned())
                    .into(),
            )
        }
    }
}

/// The replacement text of an entity being checked as content, with the
/// checker that follows it.
struct Frame<'d> {
    /// The name of the entity.
    name: String,
    /// A reader over the replacement text.
    reader: crate::reader::Reader<&'d [u8]>,
    /// The checker of the replacement text, which knows the entities open
    /// around it, the entity itself last, unless one of those it refers to is
    /// being checked.
    checker: WellFormed,
    /// How many entities are open around the entity.
    open: usize,
    /// The most entities open at once before the entity was opened, which its
    /// completion restores (see [`Budget::swap_deepest`]).
    outer_deepest: usize,
    /// The expansions and bytes charged once the entity itself was.
    charged: (usize, usize),
    /// The length of the replacement text, in bytes.
    len: usize,
}

impl Frame<'_> {
    /// Records in `checked` what checking the entity took, now that its text has
    /// checked out.
    fn record(&self, checked: &mut CheckedEntities) {
        let budget = &self.checker.budget;
        let (expansions, bytes) = budget.totals();
        let deepest = budget.deepest();
        budget.swap_deepest(deepest.max(self.outer_deepest));
        checked.entry(self.name.clone()).or_insert(CheckedEntity {
            depth: deepest.saturating_sub(self.open),
            expansions: 1 + expansions.saturating_sub(self.charged.0),
            bytes: self.len + bytes.saturating_sub(self.charged.1),
        });
    }

    /// The names of the entities open around the entity, which is closed.
    fn close(self) -> Vec<String> {
        let mut open = self.checker.stack;
        open.pop();
        open
    }
}

/// `error`, met in the replacement text of the entity of `frame`, which those of
/// `around` are open around, told as a problem of each of them, the innermost
/// first; exhausting the expansion limits is a property of the document as a
/// whole, so it is reported as such instead.
fn in_entities(around: &[Frame<'_>], frame: &Frame<'_>, error: Error) -> Error {
    if matches!(
        error,
        Error::NotWellFormed(WellFormedError::EntityExpansionLimit { .. })
    ) {
        return error;
    }
    around
        .iter()
        .chain(std::iter::once(frame))
        .rev()
        .fold(error, |error, open| {
            Error::from(WellFormedError::IllFormedEntity {
                entity: open.name.clone(),
                reason: error.to_string(),
            })
        })
}

/// A cursor over the text of a start, end or empty-element tag.
struct TagCursor<'a> {
    /// The text between `<` and `>`, without any trailing `/`.
    input: &'a str,
    /// Byte offset of the cursor inside [`Self::input`].
    pos: usize,
}

impl<'a> TagCursor<'a> {
    /// Whether everything has been consumed.
    #[inline]
    fn is_empty(&self) -> bool {
        self.pos == self.input.len()
    }

    /// A short excerpt of the remaining text, for error messages.
    fn snippet(&self) -> String {
        self.input[self.pos..].chars().take(16).collect()
    }

    /// Consumes zero or more `S` characters, reporting whether any were found.
    fn skip_space(&mut self) -> bool {
        let start = self.pos;
        while matches!(self.input[self.pos..].chars().next(), Some(ch) if is_space(ch)) {
            self.pos += 1;
        }
        self.pos != start
    }

    /// Consumes a `Name` or fails.
    fn name(&mut self) -> Result<&'a str> {
        let start = self.pos;
        match self.input[self.pos..].chars().next() {
            Some(ch) if is_name_start_char(ch) => self.pos += ch.len_utf8(),
            _ => {
                return Err(WellFormedError::InvalidName(self.snippet()).into());
            }
        }
        while let Some(ch) = self.input[self.pos..].chars().next() {
            if is_name_char(ch) {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        Ok(&self.input[start..self.pos])
    }

    /// Consumes `Eq ::= S? '=' S?`.
    fn eq(&mut self, attribute: &str) -> Result<()> {
        self.skip_space();
        if self.input[self.pos..].starts_with('=') {
            self.pos += 1;
            self.skip_space();
            Ok(())
        } else {
            Err(WellFormedError::MalformedTag(format!(
                "`=` is expected after the attribute name `{}`",
                attribute
            ))
            .into())
        }
    }

    /// Consumes an `AttValue` and returns its content, without the quotes.
    fn att_value(&mut self, attribute: &str) -> Result<&'a str> {
        let quote = match self.input[self.pos..].chars().next() {
            Some(quote @ ('"' | '\'')) => {
                self.pos += 1;
                quote
            }
            _ => {
                return Err(WellFormedError::MalformedTag(format!(
                    "the value of the attribute `{}` must be quoted",
                    attribute
                ))
                .into());
            }
        };
        let body = &self.input[self.pos..];
        let Some(end) = body.find(quote) else {
            return Err(WellFormedError::MalformedTag(format!(
                "the value of the attribute `{}` is not closed",
                attribute
            ))
            .into());
        };
        self.pos += end + 1;
        let value = &body[..end];
        if value.contains('<') {
            return Err(WellFormedError::LessThanInAttributeValue(attribute.to_owned()).into());
        }
        Ok(value)
    }
}

/// Where in `input`, which `decoder` decodes to `decoded`, the byte `offset` of `decoded` stands: the
/// end of the shortest beginning of `input` that decodes to as much.
fn input_offset(decoded: &str, offset: usize, input: &[u8], decoder: Decoder) -> usize {
    if decoded.as_bytes() == input {
        return offset;
    }
    let decodes_to = |end: usize| {
        // A beginning that ends inside a character decodes to what precedes the character, which
        // takes four bytes at most.
        (0..4)
            .find_map(|cut| decoder.decode(input.get(..end.checked_sub(cut)?)?).ok())
            .map_or(0, |text| text.len())
    };
    let (mut low, mut high) = (0, input.len());
    while low < high {
        let middle = low + (high - low) / 2;
        if decodes_to(middle) < offset {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// `error`, met in `doctype`, the text of a document type declaration that `decoder` decodes, with
/// the bytes before the declaration it places counted in `doctype` instead of in the decoded text.
fn with_input_bytes(error: WellFormedError, doctype: &[u8], decoder: Decoder) -> WellFormedError {
    let WellFormedError::ContentModelTooDeep {
        element,
        limit,
        mut declaration,
    } = error
    else {
        return error;
    };
    // The declaration begins at one of the places where `<!ELEMENT` stands. The text before a
    // later one decodes to more, so that the one before which it decodes to as much as there was
    // before the declaration is found by halving.
    let keyword = b"<!ELEMENT";
    let starts: Vec<usize> = doctype
        .windows(keyword.len())
        .enumerate()
        .filter(|(_, bytes)| bytes == keyword)
        .map(|(start, _)| start)
        .collect();
    let decoded_before = |start: usize| {
        let before = doctype.get(..start).unwrap_or_default();
        decoder
            .decode(before)
            .map_or(0, |text| u64::try_from(text.len()).unwrap_or(u64::MAX))
    };
    let found = starts.partition_point(|&start| decoded_before(start) < declaration.bytes);
    if let Some(&start) = starts.get(found)
        && decoded_before(start) == declaration.bytes
    {
        declaration.bytes = u64::try_from(start).unwrap_or(u64::MAX);
    }
    WellFormedError::ContentModelTooDeep {
        element,
        limit,
        declaration,
    }
}

/// Validates a `Name` and produces the matching error when it is malformed.
fn require_name(name: &str) -> Result<()> {
    if is_name(name) {
        Ok(())
    } else {
        Err(WellFormedError::InvalidName(name.to_owned()).into())
    }
}

#[cfg(test)]
mod tests;
