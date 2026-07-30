//! [`TreeBuilder`] — constructs a [`Tree`] node by node, and materializes it into an arena laid
//! out in document order.

use super::store::{NodeData, TreeStore};
use super::tree_impl::Tree;
use crate::error::{ErrorCode, XdmError};
use crate::node::NodeKind;
use crate::sequence::Sequence;
use oxixml_iri::{Iri, IriRef};
use oxixml_qname::{ExpandedName, XML_NAMESPACE, XMLNS_NAMESPACE};
use std::sync::Arc;

/// The schema-derived properties a builder can attach to an element or attribute.
///
/// A non-validating tree leaves every field at its default, which is what
/// [`TreeBuilder::start_element`] and [`TreeBuilder::attribute`] do. A schema-aware caller
/// supplies the annotations it computed, and [`XdmNode::typed_value`](crate::XdmNode::typed_value),
/// [`XdmNode::type_name`](crate::XdmNode::type_name), [`XdmNode::nilled`](crate::XdmNode::nilled),
/// [`XdmNode::is_id`](crate::XdmNode::is_id) and [`XdmNode::is_idref`](crate::XdmNode::is_idref)
/// report them.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::{AtomicValue, Annotation, ExpandedName, Sequence, TreeBuilder, XdmNode};
///
/// let mut builder = TreeBuilder::new();
/// builder.start_element(ExpandedName::new(None::<&str>, "n"))?;
/// builder.annotated_attribute(
///     ExpandedName::new(None::<&str>, "count"),
///     "42",
///     Annotation {
///         typed_value: Some(Sequence::from(AtomicValue::integer(42_i64))),
///         ..Annotation::default()
///     },
/// )?;
/// builder.end_element()?;
/// let tree = builder.build()?;
///
/// let attribute = tree
///     .document_element()
///     .and_then(|element| element.attributes().first().cloned())
///     .expect("one attribute");
/// assert_eq!(attribute.typed_value()?.len(), 1);
/// assert_eq!(attribute.string_value(), "42");
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct Annotation {
    /// The node's type annotation.
    pub type_name: Option<ExpandedName>,
    /// The node's typed value. `None` means "compute the untyped default".
    pub typed_value: Option<Sequence>,
    /// Whether the node is an ID.
    pub is_id: bool,
    /// Whether the node is an IDREF or IDREFS.
    pub is_idref: bool,
    /// Whether an element is nilled.
    pub nilled: Option<bool>,
}

#[derive(Debug, Clone)]
struct RawNode {
    kind: NodeKind,
    name: Option<ExpandedName>,
    value: String,
    children: Vec<usize>,
    attributes: Vec<usize>,
    /// `(prefix, namespace name)` pairs declared *on* this element. An empty namespace name
    /// undeclares the prefix, as Namespaces in XML 1.1 allows.
    declarations: Vec<(Option<String>, String)>,
    annotation: Annotation,
}

impl RawNode {
    fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            name: None,
            value: String::new(),
            children: Vec::new(),
            attributes: Vec::new(),
            declarations: Vec::new(),
            annotation: Annotation::default(),
        }
    }
}

/// One suspended element in [`TreeBuilder::materialize`]'s explicit work-list: everything needed to
/// resume emitting the element's attributes and children, and to write the resulting index lists
/// back into the element once they are all done.
struct ElementFrame {
    /// Index of the element in the output arena.
    self_index: usize,
    /// The namespace bindings in scope inside the element, shared with its descendants.
    scope: Arc<Vec<(Option<String>, String)>>,
    /// The element's base URI, inherited by everything it contains.
    base: Option<String>,
    namespace_ids: Vec<usize>,
    attributes: Vec<usize>,
    next_attribute: usize,
    attribute_ids: Vec<usize>,
    children: Vec<usize>,
    next_child: usize,
    child_ids: Vec<usize>,
}

/// Builds a [`Tree`].
///
/// The builder mirrors the shape of a SAX event stream: open an element, declare its namespaces
/// and attributes, emit its content, close it. Two data-model axioms are enforced as you go, so
/// a tree that comes out of `build` can never violate them:
///
/// * **no adjacent text nodes** — consecutive [`text`](TreeBuilder::text) calls merge into one
///   node, and empty text is dropped;
/// * **namespace and attribute nodes precede content** — declaring a namespace or adding an
///   attribute after the current element already has children is rejected.
///
/// In-scope namespace nodes are materialized by [`build`](TreeBuilder::build), not as you go:
/// every element ends up with a namespace node for each binding in scope on it, including
/// those inherited from its ancestors and the implicit `xml` binding, exactly as
/// [XDM 3.1 §6.2](https://www.w3.org/TR/xpath-datamodel-31/#NamespaceNode) requires.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::{ExpandedName, NodeKind, TreeBuilder, XdmNode};
///
/// let mut builder = TreeBuilder::with_document_uri("http://example.com/doc.xml");
/// builder.start_element(ExpandedName::new(Some("urn:example"), "root"))?;
/// builder.declare_namespace(Some("ex"), "urn:example")?;
/// builder.attribute(ExpandedName::new(None::<&str>, "id"), "r1")?;
/// builder.text("first ")?;
/// builder.text("and second")?; // merged with the previous call
/// builder.comment("a note")?;
/// builder.end_element()?;
/// let tree = builder.build()?;
///
/// let root = tree.document_element().expect("a document element");
/// assert_eq!(root.string_value(), "first and second");
/// assert_eq!(root.children().len(), 2, "one text node and one comment");
/// assert_eq!(root.base_uri().as_deref(), Some("http://example.com/doc.xml"));
///
/// // `ex` and the implicit `xml` binding are both namespace nodes.
/// let prefixes: Vec<_> = root
///     .namespaces()
///     .iter()
///     .map(|namespace| namespace.node_name().map(|name| name.local_name().to_owned()))
///     .collect();
/// assert_eq!(prefixes, [Some("ex".to_owned()), Some("xml".to_owned())]);
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[derive(Debug, Clone)]
pub struct TreeBuilder {
    raw: Vec<RawNode>,
    open: Vec<usize>,
    document_uri: Option<String>,
    saw_document_element: bool,
}

impl Default for TreeBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl TreeBuilder {
    /// A builder for a document with no document URI.
    #[must_use]
    pub fn new() -> Self {
        Self {
            raw: vec![RawNode::new(NodeKind::Document)],
            open: Vec::new(),
            document_uri: None,
            saw_document_element: false,
        }
    }

    /// A builder for a document with the given absolute document URI, which also seeds the
    /// base URI of the whole tree.
    #[must_use]
    pub fn with_document_uri(uri: impl Into<String>) -> Self {
        let mut builder = Self::new();
        builder.document_uri = Some(uri.into());
        builder
    }

    fn current(&self) -> usize {
        self.open.last().copied().unwrap_or(0)
    }

    fn push_child(&mut self, node: RawNode) -> usize {
        let index = self.raw.len();
        let parent = self.current();
        self.raw.push(node);
        if let Some(data) = self.raw.get_mut(parent) {
            data.children.push(index);
        }
        index
    }

    fn ensure_open_element(&self, what: &str) -> Result<usize, XdmError> {
        self.open.last().copied().ok_or_else(|| {
            XdmError::new(
                ErrorCode::Fodc0006,
                format!("{what} requires an open element"),
            )
        })
    }

    fn ensure_no_children_yet(&self, index: usize, what: &str) -> Result<(), XdmError> {
        let has_children = self
            .raw
            .get(index)
            .is_some_and(|data| !data.children.is_empty());
        if has_children {
            return Err(XdmError::new(
                ErrorCode::Fodc0006,
                format!("{what} must come before the element's content"),
            ));
        }
        Ok(())
    }

    /// Opens an element with the given expanded name.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if a second document element would be opened.
    pub fn start_element(&mut self, name: ExpandedName) -> Result<&mut Self, XdmError> {
        self.start_annotated_element(name, Annotation::default())
    }

    /// Opens an element carrying schema annotations.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if a second document element would be opened.
    pub fn start_annotated_element(
        &mut self,
        name: ExpandedName,
        annotation: Annotation,
    ) -> Result<&mut Self, XdmError> {
        if self.open.is_empty() {
            if self.saw_document_element {
                return Err(XdmError::new(
                    ErrorCode::Fodc0006,
                    "a document has exactly one document element",
                ));
            }
            self.saw_document_element = true;
        }
        let mut node = RawNode::new(NodeKind::Element);
        node.name = Some(name);
        node.annotation = annotation;
        let index = self.push_child(node);
        self.open.push(index);
        Ok(self)
    }

    /// Closes the innermost open element.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if no element is open.
    pub fn end_element(&mut self) -> Result<&mut Self, XdmError> {
        self.open.pop().ok_or_else(|| {
            XdmError::new(ErrorCode::Fodc0006, "there is no open element to close")
        })?;
        Ok(self)
    }

    /// Declares a namespace binding on the innermost open element.
    ///
    /// `prefix` is `None` for the default namespace. An empty `namespace` *undeclares* the
    /// prefix for the subtree, which Namespaces in XML 1.1 permits for a prefix and Namespaces
    /// in XML 1.0 permits for the default namespace.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if no element is open, if the element already has content, or if
    /// the declaration would rebind the reserved `xml` or `xmlns` prefix to the wrong namespace.
    pub fn declare_namespace(
        &mut self,
        prefix: Option<&str>,
        namespace: &str,
    ) -> Result<&mut Self, XdmError> {
        let index = self.ensure_open_element("a namespace declaration")?;
        self.ensure_no_children_yet(index, "a namespace declaration")?;
        match prefix {
            Some("xml") if namespace != XML_NAMESPACE => {
                return Err(XdmError::new(
                    ErrorCode::Fodc0006,
                    "the `xml` prefix may only be bound to the XML namespace",
                ));
            }
            Some("xmlns") => {
                return Err(XdmError::new(
                    ErrorCode::Fodc0006,
                    "the `xmlns` prefix may not be declared",
                ));
            }
            _ if namespace == XMLNS_NAMESPACE => {
                return Err(XdmError::new(
                    ErrorCode::Fodc0006,
                    "no prefix may be bound to the xmlns namespace",
                ));
            }
            _ => {}
        }
        if let Some(data) = self.raw.get_mut(index) {
            data.declarations
                .push((prefix.map(str::to_owned), namespace.to_owned()));
        }
        Ok(self)
    }

    /// Adds an attribute to the innermost open element.
    ///
    /// An attribute named `xml:id` is automatically marked as an ID.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if no element is open, if the element already has content, if the
    /// attribute name is in the `xmlns` namespace (namespace declarations are not attributes in
    /// the data model), or if the element already has an attribute with this name.
    pub fn attribute(
        &mut self,
        name: ExpandedName,
        value: impl Into<String>,
    ) -> Result<&mut Self, XdmError> {
        let is_id = name.namespace() == Some(XML_NAMESPACE) && name.local_name() == "id";
        self.annotated_attribute(
            name,
            value,
            Annotation {
                is_id,
                ..Annotation::default()
            },
        )
    }

    /// Adds an attribute carrying schema annotations.
    ///
    /// # Errors
    ///
    /// The same conditions as [`TreeBuilder::attribute`].
    pub fn annotated_attribute(
        &mut self,
        name: ExpandedName,
        value: impl Into<String>,
        annotation: Annotation,
    ) -> Result<&mut Self, XdmError> {
        let index = self.ensure_open_element("an attribute")?;
        self.ensure_no_children_yet(index, "an attribute")?;
        if name.namespace() == Some(XMLNS_NAMESPACE) {
            return Err(XdmError::new(
                ErrorCode::Fodc0006,
                "a namespace declaration is not an attribute; use declare_namespace",
            ));
        }
        let already_present = self.raw.get(index).is_some_and(|element| {
            element.attributes.iter().any(|attribute| {
                self.raw.get(*attribute).and_then(|data| data.name.as_ref()) == Some(&name)
            })
        });
        if already_present {
            return Err(XdmError::new(
                ErrorCode::Fodc0006,
                format!("the element already has an attribute named `{name}`"),
            ));
        }
        let mut node = RawNode::new(NodeKind::Attribute);
        node.name = Some(name);
        node.value = value.into();
        node.annotation = annotation;
        let attribute_index = self.raw.len();
        self.raw.push(node);
        if let Some(element) = self.raw.get_mut(index) {
            element.attributes.push(attribute_index);
        }
        Ok(self)
    }

    /// Appends character data to the innermost open element.
    ///
    /// Consecutive calls merge into a single text node, and empty content is ignored, so the
    /// "no adjacent text nodes" axiom holds by construction.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if no element is open — a document node has no text children.
    pub fn text(&mut self, content: impl AsRef<str>) -> Result<&mut Self, XdmError> {
        let content = content.as_ref();
        if content.is_empty() {
            return Ok(self);
        }
        let parent = self.ensure_open_element("character data")?;
        let last_child = self
            .raw
            .get(parent)
            .and_then(|data| data.children.last().copied());
        let merge_into = last_child.filter(|child| {
            self.raw
                .get(*child)
                .is_some_and(|data| data.kind == NodeKind::Text)
        });
        match merge_into {
            Some(child) => {
                if let Some(data) = self.raw.get_mut(child) {
                    data.value.push_str(content);
                }
            }
            None => {
                let mut node = RawNode::new(NodeKind::Text);
                node.value = content.to_owned();
                self.push_child(node);
            }
        }
        Ok(self)
    }

    /// Appends a comment.
    ///
    /// Comments are legal both inside the document element and beside it.
    ///
    /// # Errors
    ///
    /// Never fails; the fallible signature matches the other builder methods so that a chain
    /// of `?` reads uniformly.
    pub fn comment(&mut self, content: impl Into<String>) -> Result<&mut Self, XdmError> {
        let mut node = RawNode::new(NodeKind::Comment);
        node.value = content.into();
        self.push_child(node);
        Ok(self)
    }

    /// Appends a processing instruction with the given target and content.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if `target` is empty.
    pub fn processing_instruction(
        &mut self,
        target: impl AsRef<str>,
        content: impl Into<String>,
    ) -> Result<&mut Self, XdmError> {
        let target = target.as_ref();
        if target.is_empty() {
            return Err(XdmError::new(
                ErrorCode::Fodc0006,
                "a processing instruction must have a target",
            ));
        }
        let mut node = RawNode::new(NodeKind::ProcessingInstruction);
        node.name = Some(ExpandedName::new(None::<&str>, target));
        node.value = content.into();
        self.push_child(node);
        Ok(self)
    }

    /// Materializes the tree.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if an element is still open.
    pub fn build(self) -> Result<Tree, XdmError> {
        if !self.open.is_empty() {
            return Err(XdmError::new(
                ErrorCode::Fodc0006,
                format!("{} element(s) are still open", self.open.len()),
            ));
        }
        let mut out: Vec<NodeData> = Vec::with_capacity(self.raw.len());
        let mut document = NodeData::new(NodeKind::Document);
        document.base_uri = self.document_uri.clone();
        out.push(document);

        let in_scope = vec![(Some("xml".to_owned()), XML_NAMESPACE.to_owned())];
        let base = self.document_uri.clone();
        let mut children = Vec::new();
        let root_children = self.raw.first().map(|data| data.children.clone());
        for child in root_children.unwrap_or_default() {
            children.push(self.materialize(child, 0, &in_scope, base.as_deref(), &mut out));
        }
        if let Some(document) = out.first_mut() {
            document.children = children;
        }

        Ok(Tree::from_store(Arc::new(TreeStore::new(
            out,
            self.document_uri,
        ))))
    }

    /// Emits `index` and its subtree into `out`, in document order, returning the final index of
    /// the node itself.
    ///
    /// The walk is driven by an explicit work-list rather than by Rust's call stack: a source
    /// document is allowed to be arbitrarily deeply nested, and one native frame per level would
    /// overflow the stack — an *uncatchable* process abort, not a panic — on a document that is
    /// otherwise perfectly ordinary.
    fn materialize(
        &self,
        index: usize,
        parent: usize,
        in_scope: &[(Option<String>, String)],
        base: Option<&str>,
        out: &mut Vec<NodeData>,
    ) -> usize {
        let scope = Arc::new(in_scope.to_vec());
        let Some((root_index, root_frame)) = self.emit_node(index, parent, &scope, base, out)
        else {
            return parent;
        };

        let mut stack: Vec<ElementFrame> = Vec::new();
        if let Some(frame) = root_frame {
            stack.push(frame);
        }

        while let Some(top) = stack.len().checked_sub(1) {
            // An element's attribute nodes come first in document order, then
            // its children; both are emitted through the same work-list so that
            // no branch of the walk can recurse.
            let next = {
                let frame = &stack[top];
                if frame.next_attribute < frame.attributes.len() {
                    Some((frame.attributes[frame.next_attribute], true))
                } else if frame.next_child < frame.children.len() {
                    Some((frame.children[frame.next_child], false))
                } else {
                    None
                }
            };

            let Some((raw_index, is_attribute)) = next else {
                let Some(frame) = stack.pop() else { break };
                if let Some(element) = out.get_mut(frame.self_index) {
                    element.namespaces = frame.namespace_ids;
                    element.attributes = frame.attribute_ids;
                    element.children = frame.child_ids;
                }
                continue;
            };

            let (self_index, scope, element_base) = {
                let frame = &mut stack[top];
                if is_attribute {
                    frame.next_attribute += 1;
                } else {
                    frame.next_child += 1;
                }
                (
                    frame.self_index,
                    Arc::clone(&frame.scope),
                    frame.base.clone(),
                )
            };

            if let Some((emitted, frame)) =
                self.emit_node(raw_index, self_index, &scope, element_base.as_deref(), out)
            {
                let parent_frame = &mut stack[top];
                if is_attribute {
                    parent_frame.attribute_ids.push(emitted);
                } else {
                    parent_frame.child_ids.push(emitted);
                }
                if let Some(frame) = frame {
                    stack.push(frame);
                }
            }
        }

        root_index
    }

    /// Emits the node at `index` (and, for an element, its namespace nodes) into `out`.
    ///
    /// Returns the index the node was written to, together with the [`ElementFrame`] that the
    /// caller's work-list must process to emit the element's attributes and children — `None` for
    /// a node that has neither. Returns `None` altogether when `index` names no raw node.
    fn emit_node(
        &self,
        index: usize,
        parent: usize,
        in_scope: &Arc<Vec<(Option<String>, String)>>,
        base: Option<&str>,
        out: &mut Vec<NodeData>,
    ) -> Option<(usize, Option<ElementFrame>)> {
        let raw = self.raw.get(index)?;
        let self_index = out.len();
        let mut data = NodeData::new(raw.kind);
        data.parent = Some(parent);
        data.name = raw.name.clone();
        data.value = raw.value.clone();
        data.type_name = raw.annotation.type_name.clone();
        data.typed_value = raw.annotation.typed_value.clone();
        data.nilled = raw.annotation.nilled;
        data.is_id = raw.annotation.is_id;
        data.is_idref = raw.annotation.is_idref;
        data.base_uri = base.map(str::to_owned);

        if raw.kind != NodeKind::Element {
            out.push(data);
            return Some((self_index, None));
        }

        let scope = if raw.declarations.is_empty() {
            Arc::clone(in_scope)
        } else {
            Arc::new(apply_declarations(in_scope, &raw.declarations))
        };
        let element_base = self.element_base_uri(raw, base);
        data.base_uri = element_base.clone();
        out.push(data);

        let mut namespace_ids = Vec::with_capacity(scope.len());
        for (prefix, namespace) in scope.iter() {
            let namespace_index = out.len();
            let mut node = NodeData::new(NodeKind::Namespace);
            node.parent = Some(self_index);
            node.name = prefix
                .as_ref()
                .map(|prefix| ExpandedName::new(None::<&str>, prefix.clone()));
            node.value = namespace.clone();
            // XDM 3.1 §6.2: a namespace node has no base URI.
            out.push(node);
            namespace_ids.push(namespace_index);
        }

        let frame = ElementFrame {
            self_index,
            scope,
            base: element_base,
            namespace_ids,
            attributes: raw.attributes.clone(),
            next_attribute: 0,
            attribute_ids: Vec::with_capacity(raw.attributes.len()),
            children: raw.children.clone(),
            next_child: 0,
            child_ids: Vec::with_capacity(raw.children.len()),
        };
        Some((self_index, Some(frame)))
    }

    /// Resolves the element's `xml:base` attribute, if any, against the inherited base URI.
    fn element_base_uri(&self, raw: &RawNode, inherited: Option<&str>) -> Option<String> {
        let explicit = raw.attributes.iter().find_map(|attribute| {
            let data = self.raw.get(*attribute)?;
            let name = data.name.as_ref()?;
            (name.namespace() == Some(XML_NAMESPACE) && name.local_name() == "base")
                .then(|| data.value.clone())
        });
        match explicit {
            None => inherited.map(str::to_owned),
            Some(explicit) => resolve_base_uri(inherited, &explicit),
        }
    }
}

/// Applies an element's namespace declarations to the bindings inherited from its ancestors.
///
/// The result is sorted by prefix, with the default namespace (if bound) first, which fixes an
/// otherwise unspecified order for the resulting namespace nodes.
fn apply_declarations(
    in_scope: &[(Option<String>, String)],
    declarations: &[(Option<String>, String)],
) -> Vec<(Option<String>, String)> {
    let mut scope = in_scope.to_vec();
    for (prefix, namespace) in declarations {
        scope.retain(|(existing, _)| existing != prefix);
        if !namespace.is_empty() {
            scope.push((prefix.clone(), namespace.clone()));
        }
    }
    scope.sort_by(|left, right| left.0.cmp(&right.0));
    scope
}

/// Resolves an `xml:base` value against the base URI in force, per
/// [XML Base](https://www.w3.org/TR/xmlbase/).
fn resolve_base_uri(inherited: Option<&str>, explicit: &str) -> Option<String> {
    let Some(inherited) = inherited else {
        return Some(explicit.to_owned());
    };
    let (Ok(base), Ok(reference)) = (Iri::parse(inherited), IriRef::parse(explicit)) else {
        // An unparseable base or reference leaves the declared value as-is, which is the most
        // useful behaviour for the non-validating case.
        return Some(explicit.to_owned());
    };
    base.resolve(&reference)
        .map(Iri::into_inner)
        .ok()
        .or_else(|| Some(explicit.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::XdmNode;

    #[test]
    fn adjacent_text_is_merged_and_empty_text_dropped() -> Result<(), XdmError> {
        let mut builder = TreeBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "a"))?;
        builder.text("one ")?;
        builder.text("")?;
        builder.text("two")?;
        builder.end_element()?;
        let tree = builder.build()?;

        let root = tree.document_element().expect("a document element");
        assert_eq!(root.children().len(), 1);
        assert_eq!(root.string_value(), "one two");
        Ok(())
    }

    #[test]
    fn declarations_and_attributes_must_precede_content() -> Result<(), XdmError> {
        let mut builder = TreeBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "a"))?;
        builder.text("x")?;
        assert!(builder.declare_namespace(Some("p"), "urn:p").is_err());
        assert!(
            builder
                .attribute(ExpandedName::new(None::<&str>, "k"), "v")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn structural_errors_are_reported() {
        let mut builder = TreeBuilder::new();
        assert!(builder.text("x").is_err(), "no text at document level");
        assert!(builder.end_element().is_err(), "nothing is open");
        assert!(builder.processing_instruction("", "x").is_err());

        let mut builder = TreeBuilder::new();
        assert!(
            builder
                .start_element(ExpandedName::new(None::<&str>, "a"))
                .is_ok()
        );
        assert!(builder.end_element().is_ok());
        assert!(
            builder
                .start_element(ExpandedName::new(None::<&str>, "b"))
                .is_err(),
            "a second document element"
        );

        let mut builder = TreeBuilder::new();
        assert!(
            builder
                .start_element(ExpandedName::new(None::<&str>, "a"))
                .is_ok()
        );
        assert!(builder.clone().build().is_err(), "an element is still open");
    }

    #[test]
    fn duplicate_attributes_and_namespace_pseudo_attributes_are_rejected() -> Result<(), XdmError> {
        let mut builder = TreeBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "a"))?;
        builder.attribute(ExpandedName::new(None::<&str>, "k"), "1")?;
        assert!(
            builder
                .attribute(ExpandedName::new(None::<&str>, "k"), "2")
                .is_err()
        );
        assert!(
            builder
                .attribute(ExpandedName::new(Some(XMLNS_NAMESPACE), "p"), "urn:p")
                .is_err()
        );
        assert!(builder.declare_namespace(Some("xmlns"), "urn:x").is_err());
        assert!(builder.declare_namespace(Some("xml"), "urn:x").is_err());
        assert!(
            builder
                .declare_namespace(Some("xml"), XML_NAMESPACE)
                .is_ok()
        );
        Ok(())
    }

    #[test]
    fn xml_id_is_detected_automatically() -> Result<(), XdmError> {
        let mut builder = TreeBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "a"))?;
        builder.attribute(ExpandedName::new(Some(XML_NAMESPACE), "id"), "x1")?;
        builder.attribute(ExpandedName::new(None::<&str>, "id"), "x2")?;
        builder.end_element()?;
        let tree = builder.build()?;

        let attributes = tree
            .document_element()
            .expect("a document element")
            .attributes();
        assert!(attributes[0].is_id());
        assert!(!attributes[1].is_id());
        Ok(())
    }

    #[test]
    fn namespace_undeclaration_removes_the_binding() -> Result<(), XdmError> {
        let mut builder = TreeBuilder::new();
        builder.start_element(ExpandedName::new(Some("urn:outer"), "outer"))?;
        builder.declare_namespace(None, "urn:outer")?;
        builder.start_element(ExpandedName::new(None::<&str>, "inner"))?;
        builder.declare_namespace(None, "")?;
        builder.end_element()?;
        builder.end_element()?;
        let tree = builder.build()?;

        let outer = tree.document_element().expect("a document element");
        assert_eq!(outer.namespaces().len(), 2, "the default binding and `xml`");
        let inner = outer.children().first().cloned().expect("one child");
        assert_eq!(inner.namespaces().len(), 1, "only `xml` remains");
        Ok(())
    }

    #[test]
    fn xml_base_is_resolved_against_the_inherited_base() -> Result<(), XdmError> {
        let mut builder = TreeBuilder::with_document_uri("http://example.com/a/b.xml");
        builder.start_element(ExpandedName::new(None::<&str>, "root"))?;
        builder.attribute(ExpandedName::new(Some(XML_NAMESPACE), "base"), "../c/")?;
        builder.start_element(ExpandedName::new(None::<&str>, "child"))?;
        builder.attribute(ExpandedName::new(Some(XML_NAMESPACE), "base"), "d.xml")?;
        builder.end_element()?;
        builder.end_element()?;
        let tree = builder.build()?;

        let root = tree.document_element().expect("a document element");
        assert_eq!(root.base_uri().as_deref(), Some("http://example.com/c/"));
        let child = root.children().first().cloned().expect("one child");
        assert_eq!(
            child.base_uri().as_deref(),
            Some("http://example.com/c/d.xml")
        );
        // An attribute inherits its element's base URI; a namespace node has none.
        assert_eq!(
            child.attributes()[0].base_uri().as_deref(),
            Some("http://example.com/c/d.xml")
        );
        assert_eq!(child.namespaces()[0].base_uri(), None);
        Ok(())
    }
}
