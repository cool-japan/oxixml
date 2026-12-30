//! [`ResultBuilder`] — the receiver a sequence constructor pushes nodes into.
//!
//! The builder mirrors the shape of the *result tree* an XSLT instruction writes: open an
//! element, add its namespaces and attributes, emit its content, close it. Two things happen
//! when the tree is materialized that the caller never has to think about:
//!
//! * **namespace fixup** ([XSLT 3.0 §5.7.3](https://www.w3.org/TR/xslt-30/#namespace-fixup)) —
//!   every element and attribute name is guaranteed a namespace binding, and a prefix that
//!   would collide is replaced by a generated one;
//! * **document order** — the arena is laid out so that an element precedes its namespace
//!   nodes, which precede its attributes, which precede its children.

use super::budget::{Account, too_large};
use super::intern::{Binding, EMPTY, Id, NONE, Name, Names, Scopes, Strings, XML_PREFIX, XML_URI};
use super::store::{
    ABSENT, Declarations, Flags, IDREF, IS_ID, Node, ResultStore, ResultTree, UNESCAPED,
};
use crate::error::{XsltError, XsltResult};
use crate::origin::{NodeOrigin, Origins};
use oxixml_fn::function::CallLimits;
use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, SourcePosition, XdmNode};
use oxixml_qname::XMLNS_NAMESPACE;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// What the element nodes built inside an element's content see of that element's namespaces.
///
/// [XSLT 3.0 §5.7.1](https://www.w3.org/TR/xslt-30/#constructing-complex-content) makes namespace
/// inheritance a property of the *instruction* that constructs an element, not of the result
/// tree's parent-child relation, which is why there are three cases and not two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inheritance {
    /// The element's whole in-scope set, which `inherit-namespaces="yes"` — the default of
    /// `xsl:element`, `xsl:copy` and a literal result element — prescribes.
    Scope,
    /// Whatever the element itself inherited, without the namespace nodes it added:
    /// `inherit-namespaces="no"`.
    ///
    /// [XSLT 3.0 §11.2.3](https://www.w3.org/TR/xslt-30/#xsl-element-properties) is precise about
    /// which nodes stop here — "the namespace nodes created *for the newly constructed element*
    /// (whether these were copied from those of the source node, or generated as a result of
    /// namespace fixup) … are not automatically copied to the children" — and the ones the
    /// element merely inherited from *its* parent are not among them. `element-0306` measures
    /// exactly that distinction: two `xsl:element` instructions under an
    /// `inherit-namespaces="no"` parent, each expected to keep the two bindings the stylesheet's
    /// outermost element declared and to lose only the parent's own.
    ///
    /// A chain of blocked elements therefore still starves: nothing was inherited at the top, so
    /// nothing is passed on (`copy-0613`, `copy-0615`, `copy-0617`…).
    Blocked,
    /// Whatever the element itself inherited. A deep copy has no `inherit-namespaces` attribute
    /// of its own: every element of the copied subtree sees the namespaces in scope *where the
    /// copy was written*, and none of them acquires a namespace merely because its copied parent
    /// needed one. `copy-1221` turns on exactly that — the copy of `<a a:att="A"><aa/></a>`
    /// under `copy-namespaces="no"` gives `a` the binding its attribute needs and `aa` only the
    /// one its own name needs.
    Copied,
}

/// How many attributes an element has before they are looked up in a map.
const MANY_ATTRIBUTES: usize = 32;

/// The attributes of an element that has many.
#[derive(Debug, Default)]
struct Attributes {
    /// The element, 0 for none.
    of: usize,
    /// The first node that is not in the map yet.
    seen: usize,
    slots: HashMap<ExpandedName, usize>,
}

/// An element that is open.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// Its position in the arena.
    index: usize,
    /// How many namespace declarations there were before its own.
    declarations: usize,
}

/// Builds a [`ResultTree`].
///
/// The nodes go into the arena in the order they arrive, which is document order: an element,
/// its attributes, its children. What is left for [`ResultBuilder::build`] is one pass over them
/// that settles their namespaces and base URIs, neither of which is known before the content of
/// an element is complete.
#[derive(Debug)]
pub(crate) struct ResultBuilder {
    nodes: Vec<Node>,
    /// The values of the nodes, one after the other.
    text: String,
    strings: Strings,
    names: Names,
    /// The namespace declarations of all elements, those of one element after those of the
    /// element before it. [`Node::scope`] says where those of an element end.
    declarations: Vec<Binding>,
    attributes: Attributes,
    /// For each element that was not made with [`Inheritance::Scope`], what it is.
    inheritance: Vec<(usize, Inheritance)>,
    /// The base URIs of the nodes that copied top-level elements are copies of.
    ///
    /// [XSLT 3.0 §11.9.1](https://www.w3.org/TR/xslt-30/#element-copy) says that "when a node is
    /// copied, its base URI is copied", and [§11.9.2](https://www.w3.org/TR/xslt-30/#element-copy-of)
    /// completes the rule from the other side: "if the copied node is subsequently attached as a
    /// child to a new element or document node, the final copy of the node inherits its base URI
    /// from its parent node". So it is only kept for an element that no other one encloses, and
    /// used where that element is a top-level item of a sequence. `base-uri-024` asks for the
    /// parentless half and `base-uri-035` for the attached one, over almost the same stylesheet.
    copied_base_uris: Vec<(usize, Id)>,
    positions: Vec<Option<SourcePosition>>,
    node_origins: Vec<Option<Arc<NodeOrigin>>>,
    open: Vec<Open>,
    top_level: usize,
    document_uri: Option<String>,
    base_uri: Option<String>,
    dtd: Declarations,
    merge_root_text: bool,
    /// What tells the origin of a node, when the transformation running keeps origins.
    origins: Option<Rc<Origins>>,
    account: Account,
    /// What of the tables of names and namespaces the account has been charged for, in bytes.
    charged: usize,
}

impl ResultBuilder {
    /// A builder whose top-level text nodes merge, which is what a result tree fragment wants.
    pub(crate) fn new() -> Self {
        Self {
            nodes: vec![Node::new(NodeKind::Document)],
            text: String::new(),
            strings: Strings::default(),
            names: Names::default(),
            declarations: Vec::new(),
            attributes: Attributes::default(),
            inheritance: Vec::new(),
            copied_base_uris: Vec::new(),
            positions: Vec::new(),
            node_origins: Vec::new(),
            open: Vec::new(),
            top_level: 0,
            document_uri: None,
            base_uri: None,
            dtd: Declarations::default(),
            merge_root_text: true,
            origins: crate::run::current_origins(),
            account: Account::new(super::budget::current()),
            charged: 0,
        }
    }

    /// A builder whose top-level text nodes stay separate, which is what a sequence wants.
    pub(crate) fn for_sequence() -> Self {
        let mut builder = Self::new();
        builder.merge_root_text = false;
        builder
    }

    /// Sets the document URI — what `fn:document-uri` answers for the document node.
    ///
    /// A tree a stylesheet constructs has none: only a document the processor *retrieved* is
    /// identified by a URI. The base URI is a separate property, set through
    /// [`Self::set_base_uri`].
    pub(crate) fn set_document_uri(&mut self, uri: Option<String>) {
        self.document_uri = uri;
    }

    /// Sets the base URI the tree is built under.
    ///
    /// [XSLT 3.0 §9.4](https://www.w3.org/TR/xslt-30/#temporary-trees): the nodes of a temporary
    /// tree take their base URI "as if all the nodes in the temporary tree came from a single
    /// entity whose URI was the base URI of the variable-binding element", so this is the static
    /// base URI of the instruction that builds the tree — the one an `xml:base` in the
    /// stylesheet has already been applied to — and not the URI of any document.
    pub(crate) fn set_base_uri(&mut self, uri: Option<String>) {
        self.base_uri = uri;
    }

    /// Carries the DTD declarations of `source` onto the document node being built.
    ///
    /// Only a copy that *is* the same document has any business doing this — the stripped
    /// counterpart `xsl:strip-space` builds. [XDM 3.1 §6.1](https://www.w3.org/TR/xpath-datamodel-31/#DocumentNode)
    /// makes `[unparsed entities]` and `[notations]` properties of the document node, and space
    /// stripping changes none of them, so `fn:unparsed-entity-uri` must answer the same for the
    /// stripped tree as for the one it was made from.
    pub(crate) fn carry_declarations(&mut self, source: &NodeRef) {
        for name in source.unparsed_entity_names() {
            if let Some(entity) = source.unparsed_entity(&name) {
                self.dtd.unparsed_entities.insert(name, entity);
            }
        }
        for name in source.notation_names() {
            if let Some(notation) = source.notation(&name) {
                self.dtd.notations.insert(name, notation);
            }
        }
    }

    /// Whether an element is currently open.
    pub(crate) fn in_element(&self) -> bool {
        !self.open.is_empty()
    }

    /// The number of nodes the document node has collected so far.
    pub(crate) fn root_child_count(&self) -> usize {
        self.top_level
    }

    /// A builder for a tree that is not made by an instruction.
    pub(crate) fn without_origins() -> Self {
        Self {
            origins: None,
            ..Self::new()
        }
    }

    /// Records where the node added last is written: the element or attribute, or the text,
    /// comment or processing instruction, a stripped source document is being copied from.
    pub(crate) fn note_position(&mut self, position: Option<SourcePosition>) {
        if position.is_some()
            && let Some(last) = self.nodes.len().checked_sub(1)
        {
            set_aside(&mut self.positions, last, position);
        }
    }

    /// Gives the node at `index` the origin of what is made now.
    fn note_origin(&mut self, index: usize) {
        if let Some(origins) = &self.origins {
            set_aside(&mut self.node_origins, index, origins.current());
        }
    }

    /// Gives the nodes added from index `start` on, which are a copy of `node` without its
    /// content, the origin of that copy.
    fn note_copy(&mut self, start: usize, node: &NodeRef) {
        if let Some(origins) = &self.origins
            && start < self.nodes.len()
        {
            set_aside(&mut self.node_origins, start, origins.of_copy(node));
        }
    }

    fn current(&self) -> usize {
        self.open.last().map_or(0, |open| open.index)
    }

    /// Adds `value` to the text of the tree and says where it is.
    fn store_value(&mut self, value: &str) -> XsltResult<(u32, u32)> {
        self.account.take_text(value.len())?;
        let start = u32::try_from(self.text.len()).map_err(|_| too_large())?;
        self.text.push_str(value);
        // The end has to have a number as well.
        u32::try_from(self.text.len()).map_err(|_| too_large())?;
        let length = u32::try_from(value.len()).map_err(|_| too_large())?;
        Ok((start, length))
    }

    /// Adds a node below the one that is open. The arena stays as it was if this fails.
    fn push(&mut self, kind: NodeKind, name: Id, flags: Flags, value: &str) -> XsltResult<usize> {
        self.account.take_node()?;
        let index = self.nodes.len();
        let end = u32::try_from(index + 1)
            .ok()
            .filter(|end| *end != ABSENT)
            .ok_or_else(too_large)?;
        let parent = u32::try_from(self.current()).map_err(|_| too_large())?;
        let mut node = Node::new(kind);
        (node.start, node.length) = self.store_value(value)?;
        node.name = name;
        node.flags = flags;
        node.parent = parent;
        node.end = end;
        self.nodes.push(node);
        self.note_origin(index);
        Ok(index)
    }

    /// Adds a node to the content of the element, or of the document, that is open.
    fn push_child(
        &mut self,
        kind: NodeKind,
        name: Id,
        flags: Flags,
        value: &str,
    ) -> XsltResult<usize> {
        let index = self.push(kind, name, flags, value)?;
        if self.open.is_empty() {
            self.top_level += 1;
        }
        Ok(index)
    }

    fn intern(&mut self, name: ExpandedName, prefix: Option<&str>) -> Id {
        self.names.intern(&mut self.strings, name, prefix)
    }

    /// Opens an element whose content inherits its namespaces, which is the default.
    ///
    /// # Errors
    ///
    /// `OXIXML0003` when the tree becomes too large, as for every other method that adds nodes.
    pub(crate) fn start_element(
        &mut self,
        name: ExpandedName,
        prefix: Option<String>,
    ) -> XsltResult<()> {
        self.open_element(name, prefix.as_deref(), Inheritance::Scope)
    }

    /// Opens an element, saying whether the elements built inside its content inherit its
    /// namespaces — the `inherit-namespaces` attribute of
    /// [XSLT 3.0 §5.7.1](https://www.w3.org/TR/xslt-30/#constructing-complex-content).
    pub(crate) fn start_element_with(
        &mut self,
        name: ExpandedName,
        prefix: Option<String>,
        inherit: bool,
    ) -> XsltResult<()> {
        let inheritance = if inherit {
            Inheritance::Scope
        } else {
            Inheritance::Blocked
        };
        self.open_element(name, prefix.as_deref(), inheritance)
    }

    /// Records, on the element that is open, the base URI of the node it is a copy of.
    ///
    /// A no-op when nothing is open, which is where a caller copying a node that is not an
    /// element ends up: only an element and a document node carry a base URI of their own, and a
    /// document node's is set through [`ResultBuilder::set_base_uri`] on a builder of its own.
    /// See [`ResultBuilder::copied_base_uris`].
    pub(crate) fn note_copied_base_uri(&mut self, uri: Option<String>) {
        // A child of the document node takes the base URI of that.
        if let ([open], false, Some(uri)) = (self.open.as_slice(), self.merge_root_text, uri) {
            let uri = self.strings.intern(&uri);
            self.copied_base_uris.push((open.index, uri));
        }
    }

    fn open_element(
        &mut self,
        name: ExpandedName,
        prefix: Option<&str>,
        inherit: Inheritance,
    ) -> XsltResult<()> {
        let name = self.intern(name, prefix);
        let index = self.push_child(NodeKind::Element, name, 0, "")?;
        if inherit != Inheritance::Scope {
            self.inheritance.push((index, inherit));
        }
        let open = Open {
            index,
            declarations: self.declarations.len(),
        };
        self.open.push(open);
        self.note_declarations(open)?;
        self.charge_tables(0)
    }

    /// Takes room for what names, namespaces and base URIs have come to take, `scopes` bytes of
    /// it for the sets of namespaces in scope. A stylesheet can make those as large as any text,
    /// but one name that a million elements have is held once.
    fn charge_tables(&mut self, scopes: usize) -> XsltResult<()> {
        let held = self.strings.size()
            + self.names.size()
            + std::mem::size_of_val(self.declarations.as_slice())
            + scopes;
        if held > self.charged {
            self.account.take_text(held - self.charged)?;
            self.charged = held;
        }
        Ok(())
    }

    /// Records where the declarations of an open element end.
    fn note_declarations(&mut self, open: Open) -> XsltResult<()> {
        let end = u32::try_from(self.declarations.len()).map_err(|_| too_large())?;
        if let Some(node) = self.nodes.get_mut(open.index) {
            node.scope = end;
        }
        Ok(())
    }

    /// Closes the innermost open element.
    ///
    /// # Errors
    ///
    /// `XTDE0001` if no element is open.
    pub(crate) fn end_element(&mut self) -> XsltResult<()> {
        let Some(open) = self.open.pop() else {
            return Err(XsltError::dynamic(
                "XTDE0001",
                "there is no open element to close",
            ));
        };
        let end = u32::try_from(self.nodes.len()).map_err(|_| too_large())?;
        if let Some(node) = self.nodes.get_mut(open.index) {
            node.end = end;
        }
        Ok(())
    }

    fn attributes_still_allowed(&self, what: &str) -> XsltResult<Open> {
        let Some(open) = self.open.last().copied() else {
            // Nothing is open, so the node is being added to the content of the *document*
            // node the builder is filling. XSLT 3.0 §5.7.1 gives that its own code: `XTDE0410`
            // is an attribute misplaced within an element's content, `XTDE0420` an attribute in
            // the content of a document node.
            return Err(XsltError::dynamic(
                "XTDE0420",
                format!("{what} may not appear in the content of a document node"),
            ));
        };
        let has_content = self
            .nodes
            .get(open.index)
            .is_some_and(|node| self.nodes.len() > node.content(open.index));
        if has_content {
            return Err(XsltError::dynamic(
                "XTDE0410",
                format!("{what} must be added before the element has content"),
            ));
        }
        Ok(open)
    }

    /// Adds an attribute to the innermost open element, replacing any attribute of the same
    /// name, as [XSLT 3.0 §5.7.1](https://www.w3.org/TR/xslt-30/#constructing-complex-content)
    /// requires.
    ///
    /// # Errors
    ///
    /// `XTDE0410` when no element is open or the element already has content.
    pub(crate) fn attribute(
        &mut self,
        name: ExpandedName,
        prefix: Option<String>,
        value: impl Into<String>,
    ) -> XsltResult<()> {
        self.typed_attribute(name, prefix, value, false, false)
    }

    /// Adds an attribute that carries the ID typing of the source attribute it copies.
    ///
    /// Only the re-materialization of a *source* document uses this — a whitespace-stripped tree
    /// is the same document under [XSLT 3.0 §4.4.2](https://www.w3.org/TR/xslt-30/#strip), so
    /// the `[is-id]` and `[is-idrefs]` properties a DTD gave its attributes survive it. An
    /// attribute a stylesheet *constructs* is untyped whatever it is copied from, which is what
    /// [`Self::attribute`] builds.
    ///
    /// # Errors
    ///
    /// `XTDE0410` when no element is open or the element already has content.
    pub(crate) fn typed_attribute(
        &mut self,
        name: ExpandedName,
        prefix: Option<String>,
        value: impl Into<String>,
        is_id: bool,
        is_idref: bool,
    ) -> XsltResult<()> {
        let element = self.attributes_still_allowed("an attribute")?.index;
        if name.namespace() == Some(XMLNS_NAMESPACE) {
            return Err(XsltError::dynamic(
                "XTDE0865",
                "a namespace declaration is not an attribute",
            ));
        }
        let mut flags = 0;
        if is_id {
            flags |= IS_ID;
        }
        if is_idref {
            flags |= IDREF;
        }
        let value = value.into();
        let existing = self.attribute_of(element, &name);
        let name = self.intern(name, prefix.as_deref());
        if let Some(slot) = existing {
            let (start, length) = self.store_value(&value)?;
            if let Some(node) = self.nodes.get_mut(slot) {
                node.start = start;
                node.length = length;
                node.name = name;
                node.flags = flags;
            }
            self.note_origin(slot);
            return Ok(());
        }
        self.push(NodeKind::Attribute, name, flags, &value)?;
        self.charge_tables(0)?;
        if let Some(node) = self.nodes.get_mut(element) {
            node.attributes += 1;
        }
        Ok(())
    }

    /// Where the attribute `name` of the element at `element`, which is open and has no content
    /// yet, is.
    ///
    /// The attributes of an element that has many are looked up in a map, which is made when it
    /// has [`MANY_ATTRIBUTES`] and then kept up to date here.
    fn attribute_of(&mut self, element: usize, name: &ExpandedName) -> Option<usize> {
        let first = element + 1;
        if self.nodes.len() - first < MANY_ATTRIBUTES {
            return (first..self.nodes.len()).find(|slot| {
                self.nodes
                    .get(*slot)
                    .and_then(|node| self.names.get(node.name))
                    .is_some_and(|entry| entry.name == *name)
            });
        }
        if self.attributes.of != element {
            self.attributes = Attributes {
                of: element,
                seen: first,
                slots: HashMap::new(),
            };
        }
        for slot in self.attributes.seen..self.nodes.len() {
            if let Some(entry) = self
                .nodes
                .get(slot)
                .and_then(|node| self.names.get(node.name))
            {
                self.attributes.slots.insert(entry.name.clone(), slot);
            }
        }
        self.attributes.seen = self.nodes.len();
        self.attributes.slots.get(name).copied()
    }

    /// Adds a parentless attribute node, which a sequence constructor with `as="attribute()"`
    /// produces.
    pub(crate) fn detached_attribute(
        &mut self,
        name: ExpandedName,
        prefix: Option<String>,
        value: impl Into<String>,
    ) -> XsltResult<()> {
        let name = self.intern(name, prefix.as_deref());
        self.push_child(NodeKind::Attribute, name, 0, &value.into())?;
        self.charge_tables(0)
    }

    /// Adds a parentless namespace node, which a sequence constructor with `as="node()*"`
    /// produces from an `xsl:namespace` instruction that no element encloses.
    ///
    /// [XSLT 3.0 §11.7](https://www.w3.org/TR/xslt-30/#creating-namespace-nodes) constructs a
    /// namespace node whatever surrounds the instruction; it is only *attaching* one to the
    /// content of a document node that §5.7.1 forbids. `snapshot-0103` collects one in a
    /// `node()*` variable beside an element, an attribute, a text node, a comment and a
    /// processing instruction, and takes `fn:snapshot` of each.
    pub(crate) fn detached_namespace(
        &mut self,
        prefix: Option<String>,
        uri: &str,
    ) -> XsltResult<()> {
        let name = prefix.map_or(NONE, |prefix| {
            self.intern(ExpandedName::new(None::<&str>, prefix), None)
        });
        self.push_child(NodeKind::Namespace, name, 0, uri)?;
        self.charge_tables(0)
    }

    /// Adds a zero-length text node at the top level of a sequence.
    ///
    /// [XSLT 3.0 §11.4](https://www.w3.org/TR/xslt-30/#creating-text-nodes) makes `xsl:value-of`
    /// and `xsl:text` construct a text node even when the string is empty; such a node is ignored
    /// only when it goes on to form the content of another node.
    pub(crate) fn empty_text(&mut self) -> XsltResult<()> {
        self.push_child(NodeKind::Text, NONE, 0, "")?;
        Ok(())
    }

    /// Declares a namespace on the innermost open element.
    ///
    /// # Errors
    ///
    /// `XTDE0410` when the element already has content, `XTDE0420` when no element is open at
    /// all, `XTDE0430` when the same prefix is already bound here to another namespace, and
    /// `XTDE0440` when a default namespace is declared on an element that is in no namespace.
    pub(crate) fn namespace(&mut self, prefix: Option<String>, uri: &str) -> XsltResult<()> {
        let open = self.attributes_still_allowed("a namespace node")?;
        let prefix = self.strings.intern_prefix(prefix.as_deref());
        // XSLT 3.0 §5.7.1: "it is a non-recoverable dynamic error if the result sequence
        // contains a namespace node with no name and the element node being constructed has a
        // null namespace URI" — declaring a default namespace on an element in no namespace
        // would change what the element's own name means (`error-0440a`, `error-0440b`).
        if prefix == NONE
            && !uri.is_empty()
            && self
                .nodes
                .get(open.index)
                .and_then(|node| self.names.get(node.name))
                .is_none_or(|name| name.namespace == NONE)
        {
            return Err(XsltError::dynamic(
                "XTDE0440",
                "a default namespace may not be declared on an element that is in no namespace",
            ));
        }
        let uri = self.strings.intern(uri);
        let own = self
            .declarations
            .get(open.declarations..)
            .unwrap_or_default();
        match own.iter().find(|declared| declared.prefix == prefix) {
            // Two namespace nodes mapping one prefix to two namespaces cannot both be in
            // scope on the element, which XSLT 3.0 §5.7.1 makes `XTDE0430` (`error-0430a`).
            // Declaring the same binding twice is not a conflict and is simply absorbed.
            Some(declared) if declared.uri != uri => Err(XsltError::dynamic(
                "XTDE0430",
                format!(
                    "the prefix `{}` is bound to both `{}` and `{}` on one element",
                    self.strings.get(prefix).unwrap_or_default(),
                    self.strings.get(declared.uri).unwrap_or_default(),
                    self.strings.get(uri).unwrap_or_default(),
                ),
            )),
            Some(_) => Ok(()),
            None => {
                self.declarations.push(Binding { prefix, uri });
                self.note_declarations(open)?;
                self.charge_tables(0)
            }
        }
    }

    /// Appends character data.
    pub(crate) fn text(&mut self, content: &str, unescaped: bool) -> XsltResult<()> {
        if content.is_empty() {
            return Ok(());
        }
        let flags = if unescaped { UNESCAPED } else { 0 };
        let parent = self.current();
        // A text node has no content, so one that is the last child of the open element is the
        // last node altogether, and its value the end of the text.
        let last = self
            .nodes
            .last()
            .filter(|_| parent != 0 || self.merge_root_text)
            .is_some_and(|node| {
                node.kind == NodeKind::Text
                    && node.flags == flags
                    && usize::try_from(node.parent) == Ok(parent)
            });
        if !last {
            self.push_child(NodeKind::Text, NONE, flags, content)?;
            return Ok(());
        }
        self.store_value(content)?;
        if let Some(node) = self.nodes.last_mut() {
            node.length = u32::try_from(self.text.len())
                .ok()
                .and_then(|end| end.checked_sub(node.start))
                .ok_or_else(too_large)?;
        }
        Ok(())
    }

    /// Appends a comment.
    pub(crate) fn comment(&mut self, content: &str) -> XsltResult<()> {
        self.push_child(NodeKind::Comment, NONE, 0, content)?;
        Ok(())
    }

    /// Appends a processing instruction.
    ///
    /// # Errors
    ///
    /// `XTDE0890` when the target is not an `NCName`.
    pub(crate) fn processing_instruction(&mut self, target: &str, content: &str) -> XsltResult<()> {
        if !oxixml_qname::is_ncname(target) {
            return Err(XsltError::dynamic(
                "XTDE0890",
                format!("`{target}` is not a valid processing-instruction target"),
            ));
        }
        let name = self.intern(ExpandedName::new(None::<&str>, target), None);
        self.push_child(NodeKind::ProcessingInstruction, name, 0, content)?;
        self.charge_tables(0)
    }

    /// Deep-copies `node` and everything below it, as `xsl:copy-of` does, optionally without its
    /// namespace nodes.
    ///
    /// The tree is as deep as whoever wrote it made it, so what is still to be copied is kept
    /// here and not on the stack.
    ///
    /// # Errors
    ///
    /// Whatever the underlying primitive raises — an attribute copied where no element is open,
    /// for instance.
    pub(crate) fn copy_of_with(&mut self, node: &NodeRef, copy_namespaces: bool) -> XsltResult<()> {
        // The nodes left at each level, and whether an element is to be closed after them.
        let mut levels: Vec<(std::vec::IntoIter<NodeRef>, bool)> = Vec::new();
        let mut next = Some(node.clone());
        loop {
            let Some(node) = next.take() else {
                let Some((rest, closes)) = levels.last_mut() else {
                    return Ok(());
                };
                next = rest.next();
                if next.is_none() {
                    if *closes {
                        self.end_element()?;
                    }
                    levels.pop();
                }
                continue;
            };
            match node.node_kind() {
                NodeKind::Document => levels.push((node.children().into_iter(), false)),
                NodeKind::Element => {
                    CallLimits::check_deadline()?;
                    self.copy_start_tag(&node, copy_namespaces)?;
                    levels.push((node.children().into_iter(), true));
                }
                _ => self.copy_leaf(&node)?,
            }
        }
    }

    /// Opens a copy of an element, with its attributes and, if asked for, its namespaces.
    fn copy_start_tag(&mut self, node: &NodeRef, copy_namespaces: bool) -> XsltResult<()> {
        let start = self.nodes.len();
        let name = node
            .node_name()
            .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
        let namespaces = node.namespaces();
        let prefix = copied_element_prefix(&namespaces, &name);
        self.open_element(name, prefix.as_deref(), Inheritance::Copied)?;
        if self.open.len() == 1 {
            self.note_copied_base_uri(node.base_uri());
        }
        self.note_copy(start, node);
        if copy_namespaces {
            for namespace in namespaces {
                CallLimits::check_deadline()?;
                let prefix = namespace.node_name().map(|n| n.local_name().to_owned());
                if prefix.as_deref() == Some("xml") {
                    continue;
                }
                self.namespace(prefix, &namespace.string_value())?;
            }
        }
        for attribute in node.attributes() {
            CallLimits::check_deadline()?;
            self.copy_leaf(&attribute)?;
        }
        Ok(())
    }

    /// Copies a node that has no content of its own.
    fn copy_leaf(&mut self, node: &NodeRef) -> XsltResult<()> {
        let start = self.nodes.len();
        match node.node_kind() {
            NodeKind::Attribute => {
                let name = node
                    .node_name()
                    .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
                self.attribute(name, None, node.string_value())?;
            }
            NodeKind::Namespace => {
                let prefix = node.node_name().map(|n| n.local_name().to_owned());
                return self.namespace(prefix, &node.string_value());
            }
            NodeKind::Text => {
                self.text(&node.string_value(), carries_disabled_escaping(node))?;
            }
            NodeKind::Comment => self.comment(&node.string_value())?,
            NodeKind::ProcessingInstruction => {
                let target = node
                    .node_name()
                    .map(|n| n.local_name().to_owned())
                    .unwrap_or_default();
                self.processing_instruction(&target, &node.string_value())?;
            }
            NodeKind::Document | NodeKind::Element => {}
        }
        self.note_copy(start, node);
        Ok(())
    }

    /// Finishes the tree, applying namespace fixup.
    ///
    /// Returns the tree together with the arena index of each child of the document node, in
    /// order, so a caller building a *sequence* can turn them back into items.
    ///
    /// # Errors
    ///
    /// `XTDE0001` when an element is still open.
    pub(crate) fn build(mut self) -> XsltResult<(ResultTree, Vec<usize>)> {
        if !self.open.is_empty() {
            return Err(XsltError::dynamic(
                "XTDE0001",
                format!("{} element(s) are still open", self.open.len()),
            ));
        }
        let (scopes, roots) = self.settle()?;
        // A sequence constructor's top-level nodes are parentless: `/foo` must not match a
        // constructed element merely because the builder holds it.
        let end = match self.merge_root_text {
            true => u32::try_from(self.nodes.len()).map_err(|_| too_large())?,
            false => 1,
        };
        if let Some(document) = self.nodes.first_mut() {
            document.end = end;
        }
        self.nodes.shrink_to_fit();
        self.text.shrink_to_fit();
        let tree = ResultTree::from_store(ResultStore::new(
            super::store::Arena {
                nodes: self.nodes,
                text: self.text,
                strings: self.strings.finish(),
                names: self.names.finish(),
                scopes: scopes.finish(),
                positions: self.positions,
                origins: self.node_origins,
                account: self.account,
            },
            self.document_uri,
            self.dtd,
        ));
        if let Some(origins) = &self.origins {
            origins.register(&tree.store);
        }
        Ok((tree, roots))
    }

    /// Gives every node its base URI and every element its namespaces, and the names the
    /// prefixes those call for. Returns the sets of namespaces and the top-level nodes.
    ///
    /// # Errors
    ///
    /// `OXIXML0003`, and those of a deadline and a cancellation: every element may add to a
    /// different set of many namespaces.
    fn settle(&mut self) -> XsltResult<(Scopes, Vec<usize>)> {
        /// An element whose content is being gone through.
        struct Around {
            end: usize,
            scope: Id,
            base: Id,
        }
        let mut scopes = Scopes::default();
        let nothing = scopes.intern(&[Binding {
            prefix: XML_PREFIX,
            uri: XML_URI,
        }]);
        // The base URI a constructed tree carries is the one the instruction that built it was
        // written under, which is not the URI of any document — a copy of a *source* document
        // sets both, and says so at the call site.
        let tree_base = match &self.base_uri {
            Some(uri) => self.strings.intern(uri),
            None => NONE,
        };
        let mut fixup = Fixup::default();
        let mut around: Vec<Around> = Vec::new();
        let mut roots = Vec::with_capacity(self.top_level);
        let mut declared = 0;
        let mut inheritance = std::mem::take(&mut self.inheritance).into_iter().peekable();
        if let Some(document) = self.nodes.first_mut() {
            document.base = tree_base;
        }
        let mut index = 1;
        while let Some(node) = self.nodes.get(index).copied() {
            while around.last().is_some_and(|around| around.end <= index) {
                around.pop();
            }
            let (outer, base) = match around.last() {
                Some(around) => (around.scope, around.base),
                None => {
                    roots.push(index);
                    (nothing, self.base_of_top_level(index, node, tree_base))
                }
            };
            if node.kind != NodeKind::Element {
                if let Some(node) = self.nodes.get_mut(index) {
                    node.base = base;
                    node.scope = NONE;
                    if around.is_empty() && !self.merge_root_text {
                        node.parent = ABSENT;
                    }
                }
                index += 1;
                continue;
            }
            // XSLT 3.0 §11.1.4 and §11.2.3: an `xml:base` attribute among the element's content
            // gives the element — and everything under it — that base URI, resolved where it is
            // relative against the base URI in force where the element was written. This is the
            // same rule XML Base gives a parsed document, which is what §9.4 asks a temporary
            // tree to behave like.
            let base = match self.declared_base_uri(index, node) {
                Some(value) => {
                    let resolved = crate::resolve::resolve_uri(value, self.strings.get(base));
                    self.strings.intern(&resolved)
                }
                None => base,
            };
            let declarations_end = usize::try_from(node.scope).unwrap_or(usize::MAX);
            fixup.enter(
                scopes.get(outer),
                self.declarations
                    .get(declared..declarations_end)
                    .unwrap_or_default(),
            );
            declared = declarations_end;
            let content = node.content(index);
            let prefix = fixup.element(self.names.get(node.name), &mut self.strings);
            let name = self.names.with_prefix(&self.strings, node.name, prefix);
            for attribute in index + 1..content {
                let Some(node) = self.nodes.get_mut(attribute) else {
                    break;
                };
                let prefix = fixup.attribute(self.names.get(node.name), &mut self.strings);
                node.name = self.names.with_prefix(&self.strings, node.name, prefix);
                node.base = base;
                node.scope = NONE;
            }
            let scope = if fixup.scope.as_slice() == scopes.get(outer) {
                outer
            } else {
                CallLimits::check_deadline()?;
                scopes.intern(&fixup.scope)
            };
            self.charge_tables(scopes.size())?;
            if let Some(node) = self.nodes.get_mut(index) {
                node.name = name;
                node.base = base;
                node.scope = scope;
                if around.is_empty() && !self.merge_root_text {
                    node.parent = ABSENT;
                }
            }
            // XSLT 3.0 §11.7.1: what the elements written inside this one's content start from.
            // `Blocked` and `Copied` withhold the same thing — the bindings this element added —
            // for two different reasons; see [`Inheritance`].
            let withheld = inheritance.next_if(|(of, _)| *of == index).is_some();
            let end = usize::try_from(node.end).unwrap_or(usize::MAX);
            if content < end {
                around.push(Around {
                    end,
                    scope: if withheld { outer } else { scope },
                    base,
                });
            }
            index = content;
        }
        Ok((scopes, roots))
    }

    /// The base URI in force where the top-level node at `index` is.
    ///
    /// A top-level node of a *sequence* ends up parentless, so a copy among them keeps the base
    /// URI it was copied with rather than the one in force where the copy was written — and
    /// passes it on to everything it contains, which is what `base-uri-053`'s `…-deeper`
    /// assertions read back. A node the document node keeps as a child inherits from that parent
    /// instead, which is `base-uri-035`. See [`ResultBuilder::copied_base_uris`].
    ///
    /// §11.9.2 states the one exception in as many words: an element "having an `xml:base`
    /// attribute" takes its base URI from that attribute "resolved if it is relative against the
    /// base URI of the `xsl:copy-of` instruction" — against where the copy was written, that is,
    /// and not against where the original stood. `base-uri-046` deep-copies an element whose
    /// `xml:base` is `/xml/` out of a document based at `http://www.xmlexample.eu/` and wants it
    /// read against the stylesheet's own `http://www.example.org/`.
    ///
    /// [XDM 3.1 §5.2](https://www.w3.org/TR/xpath-datamodel-31/#dm-base-uri) gives an attribute,
    /// text or comment node the base URI *of its parent*, so one that has no parent has none at
    /// all — `base-uri-015` asks for all three and expects the empty sequence, and `error-1162a`
    /// reads a document name out of such a text node and expects `XTDE1162` for want of anything
    /// to resolve it against. An element keeps its own, which is why §11.1.4 troubles to say that
    /// the rule "is only relevant when creating a parentless element".
    fn base_of_top_level(&self, index: usize, node: Node, tree_base: Id) -> Id {
        if self.merge_root_text {
            return tree_base;
        }
        if node.kind != NodeKind::Element {
            return NONE;
        }
        if self.declared_base_uri(index, node).is_some() {
            return tree_base;
        }
        let copied = self
            .copied_base_uris
            .binary_search_by_key(&index, |(of, _)| *of)
            .ok()
            .and_then(|position| self.copied_base_uris.get(position));
        copied.map_or(tree_base, |(_, uri)| *uri)
    }

    /// The value of the `xml:base` attribute of the element at `index`, if it has one.
    fn declared_base_uri(&self, index: usize, node: Node) -> Option<&str> {
        self.nodes
            .get(index + 1..node.content(index))?
            .iter()
            .find(|attribute| {
                self.names.get(attribute.name).is_some_and(|entry| {
                    entry.namespace == XML_URI && entry.name.local_name() == "base"
                })
            })
            .and_then(|attribute| attribute.value(&self.text))
    }
}

/// Puts `value` at `index` of a table that has an entry for few of the nodes, or for none.
fn set_aside<T: Clone>(table: &mut Vec<Option<T>>, index: usize, value: Option<T>) {
    if table.len() <= index {
        table.resize(index + 1, None);
    }
    if let Some(entry) = table.get_mut(index) {
        *entry = value;
    }
}

/// The prefix a copied element should be spelled with.
///
/// A copy is spelled the way the original was: the prefix is part of an element's name in the
/// data model, so `<Part>` under `xmlns="some1"` stays `Part` even where a second prefix is also
/// bound to `some1`, and `<ns11:f>` stays `ns11:f` (`copy-4901` asserts both). Only when the
/// source name carries no prefix *and* the source does not bind the default namespace to the
/// name's namespace — a name that lost its prefix on the way in — is the element's own namespace
/// node list consulted for a prefix to reuse.
fn copied_element_prefix(namespaces: &[NodeRef], name: &ExpandedName) -> Option<String> {
    if let Some(written) = name.prefix().filter(|prefix| !prefix.is_empty()) {
        return Some(written.to_owned());
    }
    let namespace = name.namespace()?;
    let mut found = None;
    for binding in namespaces {
        if binding.string_value() != namespace {
            continue;
        }
        // The default namespace is the one the name is written in.
        let prefix = binding.node_name()?;
        found.get_or_insert_with(|| prefix.local_name().to_owned());
    }
    found
}

/// Whether a copy of `node` keeps its request to have output escaping disabled.
///
/// `disable-output-escaping` is a property of the text node an instruction constructs, and a copy
/// of that node keeps the property only for as long as the node has not been made part of a
/// *temporary tree*. The distinction is what the test suite settles: a template declared
/// `as="text()"` hands its text node back as a sequence item, and writing that item into the
/// final result still disables escaping (`doe-0180`, `doe-0181`, `doe-0182`), as does an
/// `xsl:try` body returning one directly or inside a constructed element (`doe-0190`,
/// `doe-0191`); but storing the very same node in a variable that builds a tree drops the
/// request, so the characters come out escaped (`doe-0183`, `doe-0185`).
///
/// The two are told apart by what the node's tree hangs from. A temporary tree is rooted in a
/// document node, whereas the top-level items of a sequence are parentless — an element of a
/// sequence roots its own subtree — so a text node whose root is a document node has been
/// through a temporary tree and a text node whose root is anything else has not.
fn carries_disabled_escaping(node: &NodeRef) -> bool {
    let store = node.store();
    if !store.is_unescaped_text(node.id()) {
        return false;
    }
    store.node_kind(store.root(node.id())) != NodeKind::Document
}

/// Settles the namespaces of one element after the other.
#[derive(Default)]
struct Fixup {
    /// What is in scope for the element, in the order in which it came into scope.
    scope: Vec<Binding>,
}

impl Fixup {
    /// Starts on an element inside of what is in scope as `outer`, with declarations of its own.
    fn enter(&mut self, outer: &[Binding], declarations: &[Binding]) {
        self.scope.clear();
        self.scope.extend_from_slice(outer);
        if declarations.is_empty() {
            return;
        }
        for declared in declarations {
            self.bind(declared.prefix, declared.uri);
        }
        self.scope
            .retain(|binding| binding.uri != EMPTY || binding.prefix == NONE);
    }

    fn lookup(&self, prefix: Id) -> Option<Id> {
        self.scope
            .iter()
            .find(|binding| binding.prefix == prefix)
            .map(|binding| binding.uri)
    }

    fn bind(&mut self, prefix: Id, uri: Id) {
        match self
            .scope
            .iter_mut()
            .find(|binding| binding.prefix == prefix)
        {
            Some(binding) => binding.uri = uri,
            None => self.scope.push(Binding { prefix, uri }),
        }
    }

    /// A prefix, other than none, that is bound to `uri`.
    fn prefix_of(&self, uri: Id) -> Option<Id> {
        self.scope
            .iter()
            .find(|binding| binding.uri == uri && binding.prefix != NONE)
            .map(|binding| binding.prefix)
    }

    fn invent_prefix(&self, strings: &mut Strings) -> Id {
        // The first that is free, or one past any that so many bindings can have taken.
        let past = self.scope.len().max(1_000);
        let mut candidate = 1;
        loop {
            let prefix = strings.intern(&format!("ns{candidate}"));
            if self.lookup(prefix).is_none() {
                return prefix;
            }
            candidate = if candidate == 999 {
                past
            } else {
                candidate + 1
            };
        }
    }

    /// Chooses the prefix an element is serialized with, adding whatever declaration it needs.
    ///
    /// [XSLT 3.0 §5.7.3](https://www.w3.org/TR/xslt-30/#namespace-fixup) lets fixup *change* the
    /// prefix of an element or attribute name when the one the stylesheet asked for is already
    /// bound to another namespace. The changed prefix is part of the name in the data model, so
    /// `fn:name` and `fn:node-name` have to report the prefix that was settled on, not the one
    /// that was requested: `bug-1501` copies two `x:aaa` attributes from two different namespaces
    /// onto one element and asserts that the two names it reads back are distinct.
    fn element(&mut self, name: Option<&Name>, strings: &mut Strings) -> Id {
        let Some(name) = name else {
            return NONE;
        };
        if name.namespace == NONE {
            // A name in no namespace needs the default namespace to be undeclared.
            if self.lookup(NONE).is_some_and(|bound| bound != EMPTY) {
                self.bind(NONE, EMPTY);
            }
            return NONE;
        }
        let wanted = name.hint;
        if self.lookup(wanted) == Some(name.namespace) {
            return wanted;
        }
        // Reuse any prefix already bound to this namespace when no particular one was asked for.
        if wanted == NONE
            && let Some(prefix) = self.prefix_of(name.namespace)
        {
            return prefix;
        }
        let prefix = match wanted != NONE && self.lookup(wanted).is_some() {
            true => self.invent_prefix(strings),
            false => wanted,
        };
        self.bind(prefix, name.namespace);
        prefix
    }

    /// Chooses the prefix an attribute is serialized with; an attribute in no namespace never
    /// takes the default namespace.
    fn attribute(&mut self, name: Option<&Name>, strings: &mut Strings) -> Id {
        let Some(name) = name.filter(|name| name.namespace != NONE) else {
            return NONE;
        };
        if name.namespace == XML_URI {
            return XML_PREFIX;
        }
        // A copied attribute carries no separate prefix hint — `copy_leaf` has only the source
        // node's name to go on — but that name retains the prefix it was written with, and reusing
        // it keeps a copy spelled the way the original was instead of inventing `ns1`.
        let wanted = match name.hint {
            NONE => name.written,
            hint => hint,
        };
        if wanted != NONE && self.lookup(wanted) == Some(name.namespace) {
            return wanted;
        }
        if let Some(prefix) = self.prefix_of(name.namespace) {
            return prefix;
        }
        let prefix = match wanted == NONE || self.lookup(wanted).is_some() {
            true => self.invent_prefix(strings),
            false => wanted,
        };
        self.bind(prefix, name.namespace);
        prefix
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::XdmNode;

    #[test]
    fn a_simple_tree_materializes_in_document_order() -> XsltResult<()> {
        let mut builder = ResultBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "out"), None)?;
        builder.attribute(ExpandedName::new(None::<&str>, "n"), None, "1")?;
        builder.text("hello", false)?;
        builder.end_element()?;
        let (tree, roots) = builder.build()?;
        assert_eq!(roots.len(), 1);

        let root = tree.root();
        let out = root.children().first().cloned().expect("one element");
        assert_eq!(out.node_kind(), NodeKind::Element);
        assert_eq!(out.string_value(), "hello");
        assert_eq!(out.attributes().len(), 1);
        Ok(())
    }

    /// XSLT 3.0 §5.7.1: the last of several attributes with one name is the one that stays, at
    /// the place of the first.
    #[test]
    fn an_attribute_replaces_one_of_many() -> XsltResult<()> {
        let mut builder = ResultBuilder::new();
        for element in ["one", "two"] {
            builder.start_element(ExpandedName::new(None::<&str>, element), None)?;
            for round in ["old", "new"] {
                for n in 0..MANY_ATTRIBUTES * 2 {
                    let name = ExpandedName::new(Some("urn:a"), format!("a{n}"));
                    let prefix = Some(round.to_owned());
                    builder.attribute(name, prefix, format!("{element} {round} {n}"))?;
                }
            }
            builder.end_element()?;
        }
        let (tree, _) = builder.build()?;
        for element in tree.root().children() {
            let own = element.node_name().expect("a name").local_name().to_owned();
            let values: Vec<String> = element
                .attributes()
                .iter()
                .map(XdmNode::string_value)
                .collect();
            let expected: Vec<String> = (0..MANY_ATTRIBUTES * 2)
                .map(|n| format!("{own} new {n}"))
                .collect();
            assert_eq!(values, expected);
        }
        Ok(())
    }

    /// Namespaces in XML 1.0 §3: two prefixes for two namespaces, however many there are.
    #[test]
    fn a_prefix_is_invented_for_each_of_very_many_namespaces() -> XsltResult<()> {
        const COUNT: usize = 1_200;
        let mut builder = ResultBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "e"), None)?;
        for n in 0..COUNT {
            let name = ExpandedName::new(Some(format!("urn:{n}")), "a");
            builder.attribute(name, None, "")?;
        }
        builder.end_element()?;
        let (tree, _) = builder.build()?;
        let element = tree.root().children().remove(0);
        let prefixes: std::collections::HashSet<String> = element
            .attributes()
            .iter()
            .filter_map(|attribute| attribute.node_name()?.prefix().map(str::to_owned))
            .collect();
        assert_eq!(prefixes.len(), COUNT);
        assert_eq!(element.namespaces().len(), COUNT + 1);
        Ok(())
    }

    #[test]
    fn namespace_fixup_invents_a_prefix_on_a_collision() -> XsltResult<()> {
        let mut builder = ResultBuilder::new();
        builder.start_element(ExpandedName::new(Some("urn:a"), "e"), Some("p".to_owned()))?;
        builder.namespace(Some("p".to_owned()), "urn:other")?;
        builder.end_element()?;
        let (tree, _) = builder.build()?;
        let element = tree
            .root()
            .children()
            .first()
            .cloned()
            .expect("one element");
        let bindings: Vec<(Option<String>, String)> = element
            .namespaces()
            .iter()
            .map(|node| {
                (
                    node.node_name().map(|n| n.local_name().to_owned()),
                    node.string_value(),
                )
            })
            .collect();
        assert!(bindings.contains(&(Some("ns1".to_owned()), "urn:a".to_owned())));
        assert!(bindings.contains(&(Some("p".to_owned()), "urn:other".to_owned())));
        Ok(())
    }

    #[test]
    fn adjacent_text_merges_inside_an_element() -> XsltResult<()> {
        let mut builder = ResultBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "e"), None)?;
        builder.text("a", false)?;
        builder.text("b", false)?;
        builder.end_element()?;
        let (tree, _) = builder.build()?;
        let element = tree.root().children().first().cloned().expect("element");
        assert_eq!(element.children().len(), 1);
        assert_eq!(element.string_value(), "ab");
        Ok(())
    }

    #[test]
    fn setting_an_attribute_twice_replaces_it() -> XsltResult<()> {
        let mut builder = ResultBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "e"), None)?;
        builder.attribute(ExpandedName::new(None::<&str>, "a"), None, "1")?;
        builder.attribute(ExpandedName::new(None::<&str>, "a"), None, "2")?;
        builder.end_element()?;
        let (tree, _) = builder.build()?;
        let element = tree.root().children().first().cloned().expect("element");
        assert_eq!(element.attributes().len(), 1);
        assert_eq!(element.attributes()[0].string_value(), "2");
        Ok(())
    }
}
