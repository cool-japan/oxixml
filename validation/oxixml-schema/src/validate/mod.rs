//! Schema-validity assessment of an instance document.
//!
//! The entry points are [`Schema::validate_document`] and
//! [`Schema::validate_str`]. Assessment follows
//! [XML Schema Part 1 §3.3.4 and §3.4.4](https://www.w3.org/TR/xmlschema-1/):
//! an element is matched against a declaration (or, under a wildcard, against
//! whatever the `processContents` asks for), its type is chosen — possibly
//! overridden by `xsi:type` — its attributes are checked against the type's
//! attribute uses and wildcard, its children against the type's content model,
//! and finally its identity constraints are evaluated over the subtree.
//!
//! The result carries a light **PSVI**: every element and attribute node that
//! was assessed is annotated with the declaration and type that governed it,
//! with the `whiteSpace`-normalized value, and with the value that value
//! denotes.

mod assertions;
mod attrs;
mod content;
mod identity;

use std::collections::HashMap;

use oxixml_dom::{Document, NodeId, NodeKind};

use crate::components::{ContentType, ElementId, ProcessContents, TypeId, TypeKind};
use crate::error::ValidationError;
use crate::names::XSI_NS;
use crate::parse::node_path;
use crate::schema::Schema;
use crate::simple;
use crate::value::{NamespaceContext, Value};

/// How thoroughly a node was assessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validity {
    /// The node was assessed and is valid.
    Valid,
    /// The node was assessed and is not valid.
    Invalid,
    /// No declaration or type could be found (`processContents="lax"` or
    /// `"skip"`).
    NotKnown,
}

/// The post-schema-validation annotations of one element node.
#[derive(Debug, Clone)]
pub struct ElementPsvi {
    /// The declaration that governed the element, when one was found.
    pub declaration: Option<ElementId>,
    /// The type definition it was validated against.
    pub type_definition: Option<TypeId>,
    /// Whether it is valid.
    pub validity: Validity,
    /// Whether `xsi:nil="true"` applied.
    pub nil: bool,
    /// The `whiteSpace`-normalized character content, for simple content.
    pub normalized_value: Option<String>,
    /// The value the content denotes, for simple content.
    pub value: Option<Value>,
    /// Whether the value came from a `default` or `fixed` value constraint
    /// rather than from the document.
    pub from_default: bool,
}

/// The post-schema-validation annotations of one attribute node.
#[derive(Debug, Clone)]
pub struct AttributePsvi {
    /// The declaration that governed the attribute.
    pub declaration: Option<crate::components::AttributeId>,
    /// The simple type it was validated against.
    pub type_definition: Option<TypeId>,
    /// Whether it is valid.
    pub validity: Validity,
    /// The `whiteSpace`-normalized value.
    pub normalized_value: Option<String>,
    /// The value it denotes.
    pub value: Option<Value>,
    /// Whether *this occurrence* is `inheritable` (XSD 1.1 §3.2.2/§3.5.2):
    /// the attribute **use** that matched it, when one did and it carries an
    /// explicit `inheritable`, otherwise the governing attribute
    /// **declaration**'s own `{inheritable}`. A `ref`'d use's own
    /// `inheritable` wins over the referenced declaration's
    /// (`CTA/cta0011`'s schema states this outright: "inheritability differs
    /// between the attribute decl and the attribute use: the attribute use
    /// wins"), which is why this is captured per occurrence rather than
    /// re-derived from `declaration` alone.
    pub inheritable: bool,
}

/// The PSVI produced by an assessment.
#[derive(Debug, Clone, Default)]
pub struct Psvi {
    elements: HashMap<NodeId, ElementPsvi>,
    attributes: HashMap<NodeId, AttributePsvi>,
    defaulted_attributes: HashMap<NodeId, Vec<(String, String)>>,
}

impl Psvi {
    /// The annotations of an element node.
    #[must_use]
    pub fn element(&self, node: NodeId) -> Option<&ElementPsvi> {
        self.elements.get(&node)
    }

    /// The annotations of an attribute node.
    #[must_use]
    pub fn attribute(&self, node: NodeId) -> Option<&AttributePsvi> {
        self.attributes.get(&node)
    }

    /// The attributes that a `default` value would add to an element, as
    /// `(qualified name, normalized value)` pairs.
    #[must_use]
    pub fn defaulted_attributes(&self, node: NodeId) -> &[(String, String)] {
        self.defaulted_attributes
            .get(&node)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// The number of assessed element nodes.
    #[must_use]
    pub fn assessed_element_count(&self) -> usize {
        self.elements.len()
    }
}

/// The outcome of assessing a document.
#[derive(Debug, Clone)]
pub struct ValidationOutcome {
    /// Whether the document is schema-valid.
    pub valid: bool,
    /// Every rule that failed, in document order.
    pub errors: Vec<ValidationError>,
    /// The annotations produced along the way.
    pub psvi: Psvi,
}

impl ValidationOutcome {
    /// The first error, when the document is not valid.
    #[must_use]
    pub fn first_error(&self) -> Option<&ValidationError> {
        self.errors.first()
    }
}

pub(crate) struct Validator<'a> {
    pub schema: &'a Schema,
    pub doc: &'a Document,
    pub errors: Vec<ValidationError>,
    pub elements: HashMap<NodeId, ElementPsvi>,
    pub attributes: HashMap<NodeId, AttributePsvi>,
    pub defaulted: HashMap<NodeId, Vec<(String, String)>>,
    /// The *ID/IDREF table* of §3.17.5.2: for every string used as an `ID` or
    /// an `IDREF`, the set of elements which ·bind· it — that is, which carry
    /// it on an attribute of type `ID` or on a **child** of type `ID`.
    pub ids: HashMap<String, Vec<NodeId>>,
    pub idrefs: Vec<(String, String)>,
    /// `ID` values written on an element whose parent lies outside the
    /// validation root, so that the binding they would make is empty
    /// (§3.3.4.5 clause 1).
    pub unbound_ids: Vec<(String, String)>,
    pub idc_nodes: Vec<NodeId>,
    /// Elements ·attributed to· a `skip` wildcard. §3.10.4.1 makes an item
    /// *skipped* when it is attributed to such a wildcard **or one of its
    /// ancestor elements is**, so only the outermost node is recorded and
    /// [`Validator::is_skipped`] walks up.
    pub skipped: std::collections::HashSet<NodeId>,
    /// The names of the *unparsed entities* the instance's internal DTD subset
    /// declares, when it has one — what `xs:ENTITY` values must name
    /// (§3.3.4 / Datatypes §3.3.11). [`None`] when the document carries no
    /// internal subset at all, in which case the validator has no entity
    /// information to check against and does not try.
    pub unparsed_entities: Option<Vec<String>>,
}

/// The names declared by `<!ENTITY name … NDATA notation>` in an internal DTD
/// subset.
///
/// The DOM keeps the internal subset verbatim on the document-type node, so
/// the declarations are read back from there; an *external* subset is never
/// retrieved, which is why a document whose entities live in one cannot be
/// checked (`saxonData/Id/id018` … `id021` all use an internal subset).
fn unparsed_entities(document: &Document) -> Option<Vec<String>> {
    let Some(doctype) = document.doctype() else {
        // No `DOCTYPE` at all: the instance declares no entities, so *every*
        // `xs:ENTITY` value in it is invalid — the empty set is exactly the
        // right answer, not "unknown" (`saxonData/Id/id017`'s `n01`, whose
        // `entity` attribute takes an `xs:ENTITY` default in a document with
        // no declarations).
        return Some(Vec::new());
    };
    let data = document.doctype_data(doctype)?;
    // An *external* subset is never retrieved, so a document that has one may
    // declare entities this validator cannot see; the check is skipped rather
    // than guessed at.
    if data.system_id().is_some() || data.public_id().is_some() {
        return None;
    }
    let Some(subset) = data.internal_subset() else {
        return Some(Vec::new());
    };
    let mut names = Vec::new();
    let mut rest = subset;
    while let Some(start) = rest.find("<!ENTITY") {
        let after = &rest[start + "<!ENTITY".len()..];
        let end = after.find('>').unwrap_or(after.len());
        let declaration = &after[..end];
        rest = &after[end..];
        let mut tokens = declaration.split_whitespace();
        let Some(name) = tokens.next() else { continue };
        // `<!ENTITY % name …>` is a parameter entity, not a general one.
        if name == "%" || name.starts_with('%') {
            continue;
        }
        if declaration.split_whitespace().any(|token| token == "NDATA") {
            names.push(name.to_owned());
        }
    }
    Some(names)
}

impl Schema {
    /// Assesses `document` against this schema.
    #[must_use]
    pub fn validate_document(&self, document: &Document) -> ValidationOutcome {
        let mut validator = Validator {
            schema: self,
            doc: document,
            errors: Vec::new(),
            elements: HashMap::new(),
            attributes: HashMap::new(),
            defaulted: HashMap::new(),
            ids: HashMap::new(),
            idrefs: Vec::new(),
            unbound_ids: Vec::new(),
            idc_nodes: Vec::new(),
            skipped: std::collections::HashSet::new(),
            unparsed_entities: unparsed_entities(document),
        };
        match document.document_element() {
            Some(root) => validator.assess_root(root),
            None => validator.error("cvc-elt.1", "/", "the document has no element"),
        }
        validator.finish()
    }

    /// Parses `text` and assesses it.
    ///
    /// A parse failure is reported as a single `cvc-document` error rather than
    /// as a panic, so that this can be used directly on untrusted input.
    #[must_use]
    pub fn validate_str(&self, text: &str) -> ValidationOutcome {
        match oxixml_dom::build::parse_str(text) {
            Ok(document) => self.validate_document(&document),
            Err(error) => ValidationOutcome {
                valid: false,
                errors: vec![ValidationError::new(
                    "cvc-document",
                    "/",
                    format!("the instance is not well-formed: {error}"),
                )],
                psvi: Psvi::default(),
            },
        }
    }
}

impl<'a> Validator<'a> {
    pub(crate) fn error(&mut self, code: &str, path: &str, message: impl Into<String>) {
        self.errors
            .push(ValidationError::new(code, path, message.into()));
    }

    pub(crate) fn path(&self, node: NodeId) -> String {
        node_path(self.doc, node)
    }

    fn finish(mut self) -> ValidationOutcome {
        self.check_identity_constraints();
        self.check_id_references();
        let psvi = Psvi {
            elements: self.elements,
            attributes: self.attributes,
            defaulted_attributes: self.defaulted,
        };
        ValidationOutcome {
            valid: self.errors.is_empty(),
            errors: self.errors,
            psvi,
        }
    }

    fn assess_root(&mut self, root: NodeId) {
        let (namespace, local) = match self.doc.element(root) {
            Some(element) => (
                element.namespace_uri().map(str::to_owned),
                element.local_name().to_owned(),
            ),
            None => return,
        };
        match self.schema.find_element(namespace.as_deref(), &local) {
            Some(declaration) => self.assess_element(root, Some(declaration), None),
            None => {
                if self.xsi_type(root).is_some() {
                    self.assess_element(root, None, None);
                } else {
                    let path = self.path(root);
                    self.error(
                        "cvc-elt.1",
                        &path,
                        format!(
                            "there is no declaration for the element `{}`",
                            qualified(namespace.as_deref(), &local)
                        ),
                    );
                }
            }
        }
    }

    fn xsi_type(&self, node: NodeId) -> Option<String> {
        self.doc
            .get_attribute_ns(node, Some(XSI_NS), "type")
            .map(str::to_owned)
    }

    /// Validates one element against a declaration, or (under a wildcard)
    /// against a type alone.
    pub(crate) fn assess_element(
        &mut self,
        node: NodeId,
        declaration: Option<ElementId>,
        governing_type: Option<TypeId>,
    ) {
        let path = self.path(node);
        let mut type_id = match (declaration, governing_type) {
            (Some(id), _) => {
                let element = self.schema.element_declaration(id);
                if element.abstract_ {
                    self.error(
                        "cvc-elt.2",
                        &path,
                        format!("the element declaration `{}` is abstract", element.name),
                    );
                }
                element.type_id
            }
            (None, Some(id)) => id,
            (None, None) => self.schema.any_type(),
        };

        // XSD 1.1 §3.3.4 (cvc-type / cvc-assess-elt): when the declaration has
        // a {type table} and the instance does not override the type with
        // `xsi:type`, the *governing type* is the one the first satisfied
        // `xs:alternative` selects.
        if let Some(id) = declaration
            && !self.schema.element_declaration(id).alternatives.is_empty()
            && self.xsi_type(node).is_none()
        {
            type_id = self.conditional_type(node, id, type_id);
        }

        // `xsi:type` overrides the declared type (§3.3.4, cvc-elt.4).
        if let Some(text) = self.xsi_type(node) {
            let context = crate::parse::namespace_context(self.doc, node);
            match resolve_qname_value(&text, &context) {
                Some((namespace, local)) => {
                    match self.schema.find_type(namespace.as_deref(), &local) {
                        Some(override_type) => {
                            if !self.schema.is_derived_from(override_type, type_id) {
                                self.error(
                                    "cvc-elt.4.3",
                                    &path,
                                    format!(
                                        "`xsi:type=\"{text}\"` is not derived from the declared \
                                         type `{}`",
                                        self.schema.type_name(type_id)
                                    ),
                                );
                            } else if let Some(used) =
                                self.schema.derivation_path(override_type, type_id)
                            {
                                let blocked = self.blocking_set(declaration, type_id);
                                if (used.extension && blocked.extension)
                                    || (used.restriction && blocked.restriction)
                                {
                                    self.error(
                                        "cvc-elt.4.3",
                                        &path,
                                        format!("`xsi:type=\"{text}\"` is blocked"),
                                    );
                                }
                            }
                            type_id = override_type;
                        }
                        None => self.error(
                            "cvc-elt.4.2",
                            &path,
                            format!("`xsi:type=\"{text}\"` names no known type"),
                        ),
                    }
                }
                None => self.error(
                    "cvc-elt.4.1",
                    &path,
                    format!("`xsi:type=\"{text}\"` is not a QName"),
                ),
            }
        }

        if let Some(complex) = self.schema.complex_type(type_id)
            && complex.abstract_
        {
            self.error(
                "cvc-type.2",
                &path,
                format!(
                    "the type `{}` is abstract, so it cannot govern an element",
                    self.schema.type_name(type_id)
                ),
            );
        }

        // `xsi:nil` (§3.3.4, cvc-elt.3).
        let nillable = declaration.is_some_and(|id| self.schema.element_declaration(id).nillable);
        let nil_attribute = self.doc.get_attribute_ns(node, Some(XSI_NS), "nil");
        let mut nil = false;
        if let Some(text) = nil_attribute {
            let text = crate::value::collapse(text);
            if !nillable {
                self.error(
                    "cvc-elt.3.1",
                    &path,
                    "`xsi:nil` is only allowed on a nillable element",
                );
            } else if text == "true" || text == "1" {
                nil = true;
            }
        }

        self.assess_attributes(node, type_id);

        if nil {
            if self.doc.children(node).any(|child| {
                matches!(
                    self.doc.kind(child),
                    Some(NodeKind::Element | NodeKind::Text | NodeKind::CdataSection)
                ) && !self.is_ignorable(child)
            }) {
                self.error("cvc-elt.3.2.1", &path, "a nilled element must be empty");
            }
            if let Some(id) = declaration
                && let Some(constraint) = &self.schema.element_declaration(id).value_constraint
                && constraint.fixed
            {
                self.error(
                    "cvc-elt.3.2.2",
                    &path,
                    "a nilled element may not have a `fixed` value constraint",
                );
            }
            self.record_element(node, declaration, Some(type_id), true, None, None, false);
            return;
        }

        // §3.3.4 (cvc-elt.5.1): an element with no content at all takes the
        // `default` (or `fixed`) value of its declaration as its content.
        let substitute = declaration
            .and_then(|id| self.schema.element_declaration(id).value_constraint.clone())
            .filter(|_| self.is_content_empty(node))
            .map(|constraint| constraint.lexical);
        let from_default = substitute.is_some();
        let (normalized, value) = self.assess_content(node, type_id, &path, substitute.as_deref());
        if let Some(id) = declaration {
            self.check_value_constraint(node, id, type_id, &path, normalized.as_deref());
        }
        self.record_element(
            node,
            declaration,
            Some(type_id),
            false,
            normalized,
            value,
            from_default,
        );
        self.check_assertions(node, type_id, &path);
        if declaration.is_some_and(|id| {
            !self
                .schema
                .element_declaration(id)
                .identity_constraints
                .is_empty()
        }) {
            self.idc_nodes.push(node);
        }
    }

    fn blocking_set(
        &self,
        declaration: Option<ElementId>,
        type_id: TypeId,
    ) -> crate::components::DerivationSet {
        let from_type = self.schema.type_definition(type_id).block;
        match declaration {
            Some(id) => from_type.union_with(self.schema.element_declaration(id).block),
            None => from_type,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_element(
        &mut self,
        node: NodeId,
        declaration: Option<ElementId>,
        type_id: Option<TypeId>,
        nil: bool,
        normalized_value: Option<String>,
        value: Option<Value>,
        from_default: bool,
    ) {
        let validity = if type_id.is_some() {
            Validity::Valid
        } else {
            Validity::NotKnown
        };
        self.elements.insert(
            node,
            ElementPsvi {
                declaration,
                type_definition: type_id,
                validity,
                nil,
                normalized_value,
                value,
                from_default,
            },
        );
    }

    /// Whether a child node contributes no content (comments and processing
    /// instructions).
    pub(crate) fn is_ignorable(&self, node: NodeId) -> bool {
        matches!(
            self.doc.kind(node),
            Some(NodeKind::Comment | NodeKind::ProcessingInstruction)
        )
    }

    /// The concatenated character content of an element's direct children.
    pub(crate) fn character_content(&self, node: NodeId) -> String {
        let mut text = String::new();
        for child in self.doc.children(node) {
            if matches!(
                self.doc.kind(child),
                Some(NodeKind::Text | NodeKind::CdataSection)
            ) && let Some(data) = self.doc.character_data(child)
            {
                text.push_str(data);
            }
        }
        text
    }

    /// Whether the element has neither element children nor character data.
    pub(crate) fn is_content_empty(&self, node: NodeId) -> bool {
        !self.doc.children(node).any(|child| {
            matches!(
                self.doc.kind(child),
                Some(NodeKind::Element | NodeKind::Text | NodeKind::CdataSection)
            )
        })
    }

    fn assess_content(
        &mut self,
        node: NodeId,
        type_id: TypeId,
        path: &str,
        substitute: Option<&str>,
    ) -> (Option<String>, Option<Value>) {
        match &self.schema.type_definition(type_id).kind {
            TypeKind::Simple(_) => {
                self.reject_element_children(node, path, "cvc-type.3.1.2");
                let text = match substitute {
                    Some(text) => text.to_owned(),
                    None => self.character_content(node),
                };
                self.validate_simple_content(node, type_id, &text, path)
            }
            TypeKind::Complex(complex) => match complex.content.clone() {
                ContentType::Empty => {
                    // §3.4.4.2 clause 1.1: "If `T . {content type} . {variety}
                    // = empty`, then E has **no character** or element
                    // information item [children]." Unlike element-only
                    // content — clause 1.3, which does tolerate white space —
                    // empty content admits no character data whatever
                    // (`saxonData/Open/open012`).
                    if !self.character_content(node).is_empty() {
                        self.error(
                            "cvc-complex-type.2.1",
                            path,
                            "character content is not allowed by this type",
                        );
                    }
                    self.match_children(node, type_id, path);
                    (None, None)
                }
                ContentType::Simple(inner) => {
                    self.reject_element_children(node, path, "cvc-complex-type.2.2");
                    let text = match substitute {
                        Some(text) => text.to_owned(),
                        None => self.character_content(node),
                    };
                    self.validate_simple_content(node, inner, &text, path)
                }
                ContentType::ElementOnly(_) => {
                    let text = self.character_content(node);
                    if !text.trim_matches(is_xml_space).is_empty() {
                        self.error(
                            "cvc-complex-type.2.3",
                            path,
                            "character content is not allowed by an element-only content type",
                        );
                    }
                    self.match_children(node, type_id, path);
                    (None, None)
                }
                ContentType::Mixed(_) => {
                    self.match_children(node, type_id, path);
                    (None, None)
                }
            },
        }
    }

    fn reject_element_children(&mut self, node: NodeId, path: &str, code: &str) {
        let has_elements = self
            .doc
            .children(node)
            .any(|child| self.doc.kind(child) == Some(NodeKind::Element));
        if has_elements {
            self.error(code, path, "element children are not allowed by this type");
        }
    }

    pub(crate) fn validate_simple_content(
        &mut self,
        node: NodeId,
        type_id: TypeId,
        text: &str,
        path: &str,
    ) -> (Option<String>, Option<Value>) {
        let context = crate::parse::namespace_context(self.doc, node);
        match simple::validate(self.schema, type_id, text, &context) {
            Ok(result) => {
                // §3.17.5.2: an `ID` written as an element's content binds the
                // element's *parent*, not the element itself.
                let binding = self
                    .doc
                    .parent(node)
                    .filter(|parent| self.doc.kind(*parent) == Some(NodeKind::Element));
                self.note_identifier(type_id, &result.normalized, binding, path);
                (Some(result.normalized), Some(result.value))
            }
            Err(violation) => {
                self.error(violation.code, path, violation.message);
                (Some(text.to_owned()), None)
            }
        }
    }

    fn check_value_constraint(
        &mut self,
        node: NodeId,
        declaration: ElementId,
        type_id: TypeId,
        path: &str,
        normalized: Option<&str>,
    ) {
        let Some(constraint) = self
            .schema
            .element_declaration(declaration)
            .value_constraint
            .clone()
        else {
            return;
        };
        if self.is_content_empty(node) {
            // The default (or fixed) value already stood in for the missing
            // content in `assess_content`.
            return;
        }
        if constraint.fixed
            && let Some(actual) = normalized
        {
            let context = crate::parse::namespace_context(self.doc, node);
            let simple_id = self.simple_content_type(type_id);
            let matches = match simple_id {
                Some(simple_id) => {
                    match (
                        simple::validate(self.schema, simple_id, actual, &context),
                        simple::validate(
                            self.schema,
                            simple_id,
                            &constraint.lexical,
                            &constraint.namespaces,
                        ),
                    ) {
                        (Ok(left), Ok(right)) => left.value == right.value,
                        _ => false,
                    }
                }
                None => actual == constraint.lexical,
            };
            if !matches {
                self.error(
                    "cvc-elt.5.2.2.2.1",
                    path,
                    format!(
                        "the content must equal the fixed value `{}`",
                        constraint.lexical
                    ),
                );
            }
        }
    }

    pub(crate) fn simple_content_type(&self, type_id: TypeId) -> Option<TypeId> {
        match &self.schema.type_definition(type_id).kind {
            TypeKind::Simple(_) => Some(type_id),
            TypeKind::Complex(complex) => match &complex.content {
                ContentType::Simple(inner) => Some(*inner),
                _ => None,
            },
        }
    }

    /// Finds the declaration a wildcard match should use.
    pub(crate) fn wildcard_declaration(
        &mut self,
        node: NodeId,
        process: ProcessContents,
        path: &str,
    ) -> Option<(Option<ElementId>, bool)> {
        let (namespace, local) = match self.doc.element(node) {
            Some(element) => (
                element.namespace_uri().map(str::to_owned),
                element.local_name().to_owned(),
            ),
            None => return None,
        };
        match process {
            ProcessContents::Skip => None,
            ProcessContents::Lax => {
                Some((self.schema.find_element(namespace.as_deref(), &local), true))
            }
            ProcessContents::Strict => {
                match self.schema.find_element(namespace.as_deref(), &local) {
                    Some(id) => Some((Some(id), true)),
                    None => {
                        if self.xsi_type(node).is_some() {
                            Some((None, true))
                        } else {
                            self.error(
                                "cvc-complex-type.2.4.c",
                                path,
                                format!(
                                    "`{}` is matched by a strict wildcard but has no declaration",
                                    qualified(namespace.as_deref(), &local)
                                ),
                            );
                            None
                        }
                    }
                }
            }
        }
    }
}

pub(crate) fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

pub(crate) fn qualified(namespace: Option<&str>, local: &str) -> String {
    match namespace {
        Some(namespace) => format!("{{{namespace}}}{local}"),
        None => local.to_owned(),
    }
}

pub(crate) fn resolve_qname_value(
    text: &str,
    context: &NamespaceContext,
) -> Option<(Option<String>, String)> {
    let text = crate::value::collapse(text);
    match text.split_once(':') {
        Some((prefix, local)) => {
            if !crate::value::is_xml_ncname(prefix) || !crate::value::is_xml_ncname(local) {
                return None;
            }
            let namespace = context.lookup(Some(prefix))?;
            Some((Some(namespace.to_owned()), local.to_owned()))
        }
        None => {
            if !crate::value::is_xml_ncname(&text) {
                return None;
            }
            Some((context.lookup(None).map(str::to_owned), text))
        }
    }
}
