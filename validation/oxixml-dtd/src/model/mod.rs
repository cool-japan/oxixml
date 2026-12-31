//! The compiled document type definition.
//!
//! [`Dtd`] is the whole DTD — internal subset, external subset and everything
//! reached through parameter entities — after parsing: element type
//! declarations with their content models already compiled into automata,
//! merged attribute lists, entities and notations.
//!
//! It is a plain data structure: build one with [`DtdParser`](crate::DtdParser)
//! or assemble one by hand, then hand it to
//! [`Validator`](crate::validate::Validator).

mod attribute;
mod element;
mod entity;

pub use attribute::{AttributeDecl, AttributeList, AttributeType, DefaultDecl};
pub use element::{ContentParticle, ContentSpec, ElementDecl, MixedContent, Occurrence};
pub use entity::{EntityDecl, EntityDefinition, EntityKind, ExternalId, NotationDecl};

use std::collections::{BTreeMap, HashSet};
use std::hash::Hash;

use oxixml_support::pos::TextPosition;
use oxixml_xml::XmlVersion;

use crate::automaton::CompiledContent;
use crate::error::{ValidityError, ValidityErrorKind};

/// Adds `item` to `seen`, answering whether it was not there yet.
///
/// Every duplicate check over a declaration's names goes through here, so that the tests can
/// count the probes: one per name keeps the check linear, where a scan of every earlier name per
/// name made a declaration listing many thousands of names take quadratic time.
fn first_occurrence<T: Hash + Eq>(seen: &mut HashSet<T>, item: T) -> bool {
    probes::tally(1);
    seen.insert(item)
}

/// Where a declaration begins, for the errors found once the whole DTD is read.
///
/// No part of what is declared: two declarations that differ only in it are equal.
#[derive(Debug, Clone, Copy, Default)]
struct DeclaredAt(TextPosition);

impl PartialEq for DeclaredAt {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for DeclaredAt {}

/// A list of declarations or names whose elements are read only through counted access: one
/// probe per element [`Self::iter`] yields, and one per element when [`Self::as_slice`] hands
/// them all out at once. A scan over the list is therefore counted element by element, and a
/// test can bound the work a check does on it, rather than only the number of checks.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ProbedList<T>(Vec<T>);

/// Formats as the plain list, so that the public types holding one print as they always did.
impl<T: std::fmt::Debug> std::fmt::Debug for ProbedList<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<T> Default for ProbedList<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> From<Vec<T>> for ProbedList<T> {
    fn from(elements: Vec<T>) -> Self {
        Self(elements)
    }
}

impl<T> ProbedList<T> {
    pub(crate) fn push(&mut self, element: T) {
        self.0.push(element);
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The elements, each counted as it is yielded.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.0.iter().inspect(|_| probes::tally(1))
    }

    /// The element at `index`, counted.
    pub(crate) fn get(&self, index: usize) -> Option<&T> {
        probes::tally(1);
        self.0.get(index)
    }

    /// The element at `index`, counted.
    pub(crate) fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        probes::tally(1);
        self.0.get_mut(index)
    }

    /// All the elements at once, counted as one probe each: whoever receives them may read every
    /// one.
    pub(crate) fn as_slice(&self) -> &[T] {
        probes::tally(self.0.len());
        &self.0
    }
}

/// A borrowed list read the same way as a [`ProbedList`], only through [`Self::iter`].
pub(crate) struct ProbedSlice<'a, T>(&'a [T]);

impl<'a, T> ProbedSlice<'a, T> {
    pub(crate) fn new(elements: &'a [T]) -> Self {
        Self(elements)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// The elements, each counted as it is yielded.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &'a T> {
        self.0.iter().inspect(|_| probes::tally(1))
    }
}

/// A count of the probes made by duplicate checks, kept only in test builds.
mod probes {
    #[cfg(test)]
    thread_local! {
        static PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Records `count` probes.
    #[cfg(test)]
    pub(super) fn tally(count: usize) {
        PROBES.with(|probes| probes.set(probes.get().saturating_add(count)));
    }

    /// Records nothing outside test builds.
    #[cfg(not(test))]
    #[inline(always)]
    pub(super) fn tally(_count: usize) {}

    /// The probes recorded on this thread since the last call, resetting the count.
    #[cfg(test)]
    pub(super) fn take() -> usize {
        PROBES.with(|probes| probes.replace(0))
    }
}

/// A parsed document type definition.
///
/// # Examples
///
/// ```
/// use oxixml_dtd::DtdParser;
///
/// let dtd = DtdParser::new().parse_internal_subset(
///     r#"<!ELEMENT list (item+)>
///        <!ELEMENT item (#PCDATA)>
///        <!ATTLIST item id ID #REQUIRED>
///        <!ENTITY ship "&#x1F6A2;">
///        <!NOTATION gif SYSTEM "image/gif">"#,
/// )?;
///
/// assert_eq!(dtd.elements().count(), 2);
/// assert!(dtd.attributes("item").and_then(|list| list.get("id")).is_some());
/// assert_eq!(dtd.general_entity("ship").and_then(|e| e.internal_text()), Some("\u{1F6A2}"));
/// assert!(dtd.notation("gif").is_some());
/// # Ok::<(), oxixml_dtd::DtdError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dtd {
    name: Option<String>,
    external_id: Option<ExternalId>,
    elements: BTreeMap<String, ElementDecl>,
    compiled: BTreeMap<String, CompiledContent>,
    attributes: BTreeMap<String, AttributeList>,
    general_entities: BTreeMap<String, EntityDecl>,
    parameter_entities: BTreeMap<String, EntityDecl>,
    notations: BTreeMap<String, NotationDecl>,
    declaration_errors: Vec<ValidityError>,
    has_external_subset: bool,
    saw_parameter_entity_reference: bool,
    external_subset_read: bool,
    left_out: bool,
    closed: bool,
    xml11: bool,
}

impl Dtd {
    /// Creates an empty DTD.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The element type name given in the document type declaration, when the
    /// DTD was read from one.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Sets the document element type name.
    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = Some(name.into());
    }

    /// The version of XML the DTD was read as (see
    /// [`DtdParser::with_xml_version`](crate::DtdParser::with_xml_version)), which decides what
    /// a character reference in an attribute value may stand for.
    #[must_use]
    pub fn xml_version(&self) -> XmlVersion {
        if self.xml11 {
            XmlVersion::Explicit1_1
        } else {
            XmlVersion::Implicit1_0
        }
    }

    /// Sets the version of XML.
    pub fn set_xml_version(&mut self, version: XmlVersion) {
        self.xml11 = crate::names::is_xml11(version);
    }

    /// The external identifier of the external subset, if the document type
    /// declaration named one.
    #[must_use]
    pub fn external_id(&self) -> Option<&ExternalId> {
        self.external_id.as_ref()
    }

    /// Records the external subset's identifier.
    pub fn set_external_id(&mut self, id: ExternalId) {
        self.external_id = Some(id);
        self.has_external_subset = true;
    }

    /// Whether the document type declaration named an external subset.
    #[must_use]
    pub fn has_external_subset(&self) -> bool {
        self.has_external_subset
    }

    /// Whether the external subset was actually read (as opposed to named but
    /// left unresolved).
    #[must_use]
    pub fn external_subset_read(&self) -> bool {
        self.external_subset_read
    }

    /// Records that the external subset was read.
    pub fn set_external_subset_read(&mut self, read: bool) {
        self.external_subset_read = read;
    }

    /// Whether any parameter-entity reference was expanded while reading. A
    /// `standalone="yes"` document may not depend on such markup (XML 1.0 §2.9).
    #[must_use]
    pub fn saw_parameter_entity_reference(&self) -> bool {
        self.saw_parameter_entity_reference
    }

    /// Records that a parameter-entity reference was expanded.
    pub fn note_parameter_entity_reference(&mut self) {
        self.saw_parameter_entity_reference = true;
    }

    /// Whether the external subset or an external parameter entity was left out, so that the
    /// DTD may declare more than is known here (see
    /// [`DtdParser::with_validation`](crate::DtdParser::with_validation)).
    #[must_use]
    pub fn has_left_out_entities(&self) -> bool {
        self.left_out
    }

    /// Records that an external entity with declarations was left out. Unless the document is
    /// `standalone`, the attribute-list and entity declarations that come after it are not used:
    /// it may have held others, which would bind instead (XML 1.0 §5.1).
    pub(crate) fn leave_out_entity(&mut self, standalone: bool) {
        self.left_out = true;
        self.closed |= !standalone;
    }

    /// Whether attribute-list and entity declarations are not used any more.
    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// Ends the reading of the DTD: what is added from now on is used.
    pub(crate) fn reopen(&mut self) {
        self.closed = false;
    }

    /// Looks up an element type declaration.
    #[must_use]
    pub fn element(&self, name: &str) -> Option<&ElementDecl> {
        self.elements.get(name)
    }

    /// Iterates over every element type declaration, in name order.
    pub fn elements(&self) -> impl Iterator<Item = &ElementDecl> {
        self.elements.values()
    }

    /// The compiled content model of an element type.
    #[must_use]
    pub fn compiled_content(&self, name: &str) -> Option<&CompiledContent> {
        self.compiled.get(name)
    }

    /// Adds an element type declaration.
    ///
    /// XML 1.0 §3 makes a second declaration of the same element type a
    /// validity error; the first declaration is kept and the violation is
    /// recorded in [`declaration_errors`](Self::declaration_errors).
    ///
    /// Returns `true` when the declaration was kept.
    pub fn add_element(&mut self, declaration: ElementDecl) -> bool {
        if self.elements.contains_key(declaration.name()) {
            self.declaration_errors.push(ValidityError::detached(
                ValidityErrorKind::DuplicateElementDeclaration {
                    element: declaration.name().to_owned(),
                },
            ));
            return false;
        }
        let compiled = CompiledContent::compile(declaration.content());
        if let ContentSpec::Mixed(mixed) = declaration.content()
            && let Some(duplicate) = mixed.first_duplicate()
        {
            self.declaration_errors.push(ValidityError::detached(
                ValidityErrorKind::DuplicateTypeInMixedContent {
                    element: declaration.name().to_owned(),
                    duplicate: duplicate.to_owned(),
                },
            ));
        }
        if !compiled.is_deterministic() {
            self.declaration_errors.push(ValidityError::detached(
                ValidityErrorKind::NonDeterministicContentModel {
                    element: declaration.name().to_owned(),
                },
            ));
        }
        self.compiled
            .insert(declaration.name().to_owned(), compiled);
        self.elements
            .insert(declaration.name().to_owned(), declaration);
        true
    }

    /// The attributes declared for an element type.
    #[must_use]
    pub fn attributes(&self, element: &str) -> Option<&AttributeList> {
        self.attributes.get(element)
    }

    /// Iterates over every attribute list, in element-name order.
    pub fn attribute_lists(&self) -> impl Iterator<Item = &AttributeList> {
        self.attributes.values()
    }

    /// Mutable access to an element type's attribute list.
    pub(crate) fn attributes_mut(&mut self, element: &str) -> Option<&mut AttributeList> {
        self.attributes.get_mut(element)
    }

    /// Adds one attribute definition to an element type's list, applying the
    /// first-declaration-wins rule of XML 1.0 §3.3.
    ///
    /// Returns `true` when the definition was kept.
    pub fn add_attribute(&mut self, element: &str, declaration: AttributeDecl) -> bool {
        if self.closed {
            return false;
        }
        self.attributes
            .entry(element.to_owned())
            .or_insert_with(|| AttributeList::new(element))
            .insert(declaration)
    }

    /// Looks up a general entity declaration.
    #[must_use]
    pub fn general_entity(&self, name: &str) -> Option<&EntityDecl> {
        self.general_entities.get(name)
    }

    /// Iterates over every general entity declaration, in name order.
    pub fn general_entities(&self) -> impl Iterator<Item = &EntityDecl> {
        self.general_entities.values()
    }

    /// Looks up a parameter entity declaration.
    #[must_use]
    pub fn parameter_entity(&self, name: &str) -> Option<&EntityDecl> {
        self.parameter_entities.get(name)
    }

    /// Iterates over every parameter entity declaration, in name order.
    pub fn parameter_entities(&self) -> impl Iterator<Item = &EntityDecl> {
        self.parameter_entities.values()
    }

    /// Adds an entity declaration.
    ///
    /// XML 1.0 §4.2 says that when an entity is declared more than once, the
    /// *first* declaration binds; the later ones are discarded without error.
    ///
    /// Returns `true` when the declaration was kept.
    pub fn add_entity(&mut self, declaration: EntityDecl) -> bool {
        let table = match declaration.kind() {
            EntityKind::General => &mut self.general_entities,
            EntityKind::Parameter => &mut self.parameter_entities,
        };
        if self.closed || table.contains_key(declaration.name()) {
            return false;
        }
        table.insert(declaration.name().to_owned(), declaration);
        true
    }

    /// Looks up a notation declaration.
    #[must_use]
    pub fn notation(&self, name: &str) -> Option<&NotationDecl> {
        self.notations.get(name)
    }

    /// Iterates over every notation declaration, in name order.
    pub fn notations(&self) -> impl Iterator<Item = &NotationDecl> {
        self.notations.values()
    }

    /// Adds a notation declaration. A repeated declaration of the same notation
    /// is discarded.
    ///
    /// Returns `true` when the declaration was kept.
    pub fn add_notation(&mut self, declaration: NotationDecl) -> bool {
        if self.notations.contains_key(declaration.name()) {
            return false;
        }
        self.notations
            .insert(declaration.name().to_owned(), declaration);
        true
    }

    /// Validity errors that are properties of the DTD itself rather than of any
    /// particular document — duplicate element declarations, duplicate tokens
    /// in an enumeration, `ID` attributes with defaults, non-deterministic
    /// content models, and so on.
    #[must_use]
    pub fn declaration_errors(&self) -> &[ValidityError] {
        &self.declaration_errors
    }

    /// Records a validity error found while reading the DTD.
    pub fn push_declaration_error(&mut self, error: ValidityError) {
        self.declaration_errors.push(error);
    }

    /// Locates the declaration errors from the one at index `first` on at `position`.
    pub(crate) fn locate_declaration_errors(&mut self, first: usize, position: TextPosition) {
        for error in self.declaration_errors.iter_mut().skip(first) {
            *error.position_mut() = position;
        }
    }

    /// The declaration errors, to be located elsewhere.
    pub(crate) fn declaration_errors_mut(&mut self) -> &mut [ValidityError] {
        &mut self.declaration_errors
    }

    /// Returns `true` when the DTD declares nothing at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
            && self.attributes.is_empty()
            && self.general_entities.is_empty()
            && self.parameter_entities.is_empty()
            && self.notations.is_empty()
    }

    /// Checks the validity constraints that apply to attribute declarations,
    /// appending any violations to [`declaration_errors`](Self::declaration_errors).
    ///
    /// This is run for you by [`DtdParser`](crate::DtdParser) once the whole DTD
    /// has been read, because several of the constraints — for instance
    /// "a `NOTATION` attribute may not be declared for an `EMPTY` element" —
    /// depend on declarations that may come later.
    pub fn check_attribute_declarations(&mut self) {
        let mut errors = Vec::new();
        for list in self.attributes.values() {
            let element = list.element();
            // Where the second attribute of each type is defined, the first one too many.
            let mut second_id = None;
            let mut second_notation = None;
            let mut id_attributes = 0_usize;
            let mut notation_attributes = 0_usize;
            for declaration in list.iter() {
                match declaration.att_type() {
                    AttributeType::Id => {
                        id_attributes += 1;
                        if id_attributes == 2 {
                            second_id = Some(declaration.position());
                        }
                        if declaration.default().value().is_some() {
                            errors.push(ValidityError::new(
                                ValidityErrorKind::IdAttributeHasDefault {
                                    element: element.to_owned(),
                                    attribute: declaration.name().to_owned(),
                                },
                                declaration.position(),
                            ));
                        }
                    }
                    AttributeType::Notation(names) => {
                        notation_attributes += 1;
                        if notation_attributes == 2 {
                            second_notation = Some(declaration.position());
                        }
                        if matches!(
                            self.elements.get(element).map(ElementDecl::content),
                            Some(ContentSpec::Empty)
                        ) {
                            errors.push(ValidityError::new(
                                ValidityErrorKind::NotationOnEmptyElement {
                                    element: element.to_owned(),
                                },
                                declaration.position(),
                            ));
                        }
                        for notation in names {
                            if !self.notations.contains_key(notation) {
                                errors.push(ValidityError::new(
                                    ValidityErrorKind::NotationNotDeclared {
                                        value: notation.clone(),
                                    },
                                    declaration.position(),
                                ));
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(duplicate) = declaration.att_type().first_duplicate_token() {
                    errors.push(ValidityError::new(
                        ValidityErrorKind::DuplicateEnumerationToken {
                            element: element.to_owned(),
                            attribute: declaration.name().to_owned(),
                            token: duplicate.to_owned(),
                        },
                        declaration.position(),
                    ));
                }
            }
            if let Some(position) = second_id {
                errors.push(ValidityError::new(
                    ValidityErrorKind::MultipleIdAttributes {
                        element: element.to_owned(),
                    },
                    position,
                ));
            }
            if let Some(position) = second_notation {
                errors.push(ValidityError::new(
                    ValidityErrorKind::MultipleNotationAttributes {
                        element: element.to_owned(),
                    },
                    position,
                ));
            }
        }
        for entity in self.general_entities.values() {
            if let Some(notation) = entity.notation()
                && !self.notations.contains_key(notation)
            {
                errors.push(ValidityError::new(
                    ValidityErrorKind::EntityNotationNotDeclared {
                        entity: entity.name().to_owned(),
                        notation: notation.to_owned(),
                    },
                    entity.position(),
                ));
            }
        }
        self.declaration_errors.append(&mut errors);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_element_declarations_keep_the_first_and_record_an_error() {
        let mut dtd = Dtd::new();
        assert!(dtd.add_element(ElementDecl::new("a", ContentSpec::Empty, false)));
        assert!(!dtd.add_element(ElementDecl::new("a", ContentSpec::Any, false)));
        assert_eq!(
            dtd.element("a").map(ElementDecl::content),
            Some(&ContentSpec::Empty)
        );
        assert!(matches!(
            dtd.declaration_errors().first().map(ValidityError::kind),
            Some(ValidityErrorKind::DuplicateElementDeclaration { .. })
        ));
    }

    #[test]
    fn duplicate_entity_declarations_keep_the_first_without_error() {
        let mut dtd = Dtd::new();
        assert!(dtd.add_entity(EntityDecl::new(
            "e",
            EntityKind::General,
            EntityDefinition::Internal("first".to_owned()),
            false,
        )));
        assert!(!dtd.add_entity(EntityDecl::new(
            "e",
            EntityKind::General,
            EntityDefinition::Internal("second".to_owned()),
            false,
        )));
        assert_eq!(
            dtd.general_entity("e").and_then(EntityDecl::internal_text),
            Some("first")
        );
        assert!(dtd.declaration_errors().is_empty());
    }

    #[test]
    fn attribute_checks_catch_two_id_attributes_and_an_id_default() {
        let mut dtd = Dtd::new();
        dtd.add_element(ElementDecl::new("a", ContentSpec::Any, false));
        dtd.add_attribute(
            "a",
            AttributeDecl::new("x", AttributeType::Id, DefaultDecl::Implied, false),
        );
        dtd.add_attribute(
            "a",
            AttributeDecl::new(
                "y",
                AttributeType::Id,
                DefaultDecl::Fixed("z".to_owned()),
                false,
            ),
        );
        dtd.check_attribute_declarations();
        let kinds: Vec<_> = dtd
            .declaration_errors()
            .iter()
            .map(ValidityError::kind)
            .collect();
        assert!(
            kinds
                .iter()
                .any(|kind| matches!(kind, ValidityErrorKind::IdAttributeHasDefault { .. }))
        );
        assert!(
            kinds
                .iter()
                .any(|kind| matches!(kind, ValidityErrorKind::MultipleIdAttributes { .. }))
        );
    }

    #[test]
    fn notation_attributes_on_empty_elements_are_rejected() {
        let mut dtd = Dtd::new();
        dtd.add_element(ElementDecl::new("a", ContentSpec::Empty, false));
        dtd.add_notation(NotationDecl::new("n", ExternalId::system("n"), false));
        dtd.add_attribute(
            "a",
            AttributeDecl::new(
                "x",
                AttributeType::Notation(vec!["n".to_owned()]),
                DefaultDecl::Implied,
                false,
            ),
        );
        dtd.check_attribute_declarations();
        assert!(dtd.declaration_errors().iter().any(|error| matches!(
            error.kind(),
            ValidityErrorKind::NotationOnEmptyElement { .. }
        )));
    }
}
