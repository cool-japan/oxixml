//! The arena and the [`XdmStore`] implementation behind a result tree.

use super::budget::Account;
use super::intern::{Binding, Id, NONE, NameTable, ScopeTable, StringTable};
use crate::origin::NodeOrigin;
use oxixml_infoset::{
    DocumentOrderKey, ExpandedName, NodeId, NodeKind, NodeRef, Notation, Sequence, SourcePosition,
    UnparsedEntity, XdmError, XdmStore, next_tree_id,
};
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

/// The DTD declarations a result tree carries on its document node.
///
/// A result tree normally has none — nothing a stylesheet constructs declares an entity. The
/// exception is the stripped copy of a *source* document that `xsl:strip-space` produces: it is
/// still the same document, so [XDM 3.1 §6.1](https://www.w3.org/TR/xpath-datamodel-31/#DocumentNode)'s
/// `[unparsed entities]` and `[notations]` properties have to survive the copy, or
/// `fn:unparsed-entity-uri` would answer differently for a stylesheet that strips whitespace.
#[derive(Debug, Clone, Default)]
pub(crate) struct Declarations {
    pub(crate) unparsed_entities: BTreeMap<String, UnparsedEntity>,
    pub(crate) notations: BTreeMap<String, Notation>,
}

impl Declarations {
    /// Whether nothing at all was declared, which is the common case.
    fn is_empty(&self) -> bool {
        self.unparsed_entities.is_empty() && self.notations.is_empty()
    }
}

/// Bits that say more about a node.
pub(super) type Flags = u8;

/// Set on a text node produced with `disable-output-escaping="yes"`.
pub(super) const UNESCAPED: Flags = 1;
/// Set on an attribute whose source counterpart was typed as an ID.
pub(super) const IS_ID: Flags = 2;
/// Set on an attribute whose source counterpart was typed as an IDREF or IDREFS.
pub(super) const IDREF: Flags = 4;

/// The [`Node::parent`] of a node that has none.
pub(super) const ABSENT: u32 = u32::MAX;

/// One node of a result tree.
///
/// The arena holds the nodes in document order: an element, its attributes, its children with
/// all that is below them. A node therefore says where what is below it ends, and needs no list
/// of its children. What nodes have in common is in the tables of [`super::intern`], which leaves
/// 36 bytes for a node and its value in the text of the tree.
#[derive(Debug, Clone, Copy)]
pub(super) struct Node {
    pub(super) kind: NodeKind,
    pub(super) flags: Flags,
    /// Its entry in the table of names.
    pub(super) name: Id,
    /// Its parent, or [`ABSENT`].
    pub(super) parent: u32,
    /// The position after everything below it.
    pub(super) end: u32,
    /// How many of the nodes after it are its attributes.
    pub(super) attributes: u32,
    /// The namespaces in scope for an element. While the tree is being built, where its
    /// declarations end.
    pub(super) scope: Id,
    /// Its base URI.
    pub(super) base: Id,
    /// Where its value is in the text of the tree.
    pub(super) start: u32,
    pub(super) length: u32,
}

impl Node {
    pub(super) const fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            flags: 0,
            name: NONE,
            parent: ABSENT,
            end: 1,
            attributes: 0,
            scope: NONE,
            base: NONE,
            start: 0,
            length: 0,
        }
    }

    /// Where the content of the node starts, which is at `index`: after its attributes.
    pub(super) fn content(&self, index: usize) -> usize {
        index + 1 + usize::try_from(self.attributes).unwrap_or(usize::MAX - index - 1)
    }

    pub(super) fn value<'a>(&self, text: &'a str) -> Option<&'a str> {
        let start = usize::try_from(self.start).ok()?;
        let length = usize::try_from(self.length).ok()?;
        text.get(start..start.checked_add(length)?)
    }
}

/// The nodes of a tree with what they refer to.
#[derive(Debug)]
pub(super) struct Arena {
    pub(super) nodes: Vec<Node>,
    pub(super) text: String,
    pub(super) strings: StringTable,
    pub(super) names: NameTable,
    pub(super) scopes: ScopeTable,
    /// Where nodes are written, in the stripped copy of a source document. Empty in other trees.
    pub(super) positions: Vec<Option<SourcePosition>>,
    /// What made each node, when the transformation keeps that. Empty when it does not.
    pub(super) origins: Vec<Option<Arc<NodeOrigin>>>,
    /// Gives back what the tree took from the budget. Nothing reads it.
    #[allow(dead_code)]
    pub(super) account: Account,
}

/// A node of a result tree, with the prefix hints and the output-escaping flags that the XDM view
/// does not model.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ResultNode<'a> {
    arena: &'a Arena,
    index: usize,
    node: &'a Node,
}

impl<'a> ResultNode<'a> {
    pub(crate) fn kind(&self) -> NodeKind {
        self.node.kind
    }

    pub(crate) fn name(&self) -> Option<&'a ExpandedName> {
        Some(&self.arena.names.get(self.node.name)?.name)
    }

    /// The prefix the serializer should use, when the stylesheet asked for a particular one.
    pub(crate) fn prefix(&self) -> Option<&'a str> {
        self.arena
            .strings
            .get(self.arena.names.get(self.node.name)?.hint)
    }

    pub(crate) fn value(&self) -> &'a str {
        self.node.value(&self.arena.text).unwrap_or_default()
    }

    pub(crate) fn unescaped(&self) -> bool {
        self.node.flags & UNESCAPED != 0
    }

    pub(crate) fn children(&self) -> Children<'a> {
        let below = self.below();
        Children {
            nodes: &self.arena.nodes,
            next: below.start,
            end: below.end,
        }
    }

    /// The positions of everything below the node, however deep, with the attributes of the
    /// elements there.
    pub(crate) fn below(&self) -> Range<usize> {
        let start = self.node.content(self.index);
        let end = match self.node.kind {
            NodeKind::Document | NodeKind::Element => usize::try_from(self.node.end).unwrap_or(0),
            _ => start,
        };
        start..end
    }

    /// The positions of the attributes in the arena.
    pub(crate) fn attributes(&self) -> Range<usize> {
        self.index + 1..self.node.content(self.index)
    }

    /// The prefix, if there is one, and the name of each namespace in scope.
    pub(crate) fn namespaces(&self) -> impl Iterator<Item = (Option<&'a str>, &'a str)> {
        let arena = self.arena;
        self.bindings().map(move |(_, binding)| {
            (
                arena.strings.get(binding.prefix),
                arena.strings.get(binding.uri).unwrap_or_default(),
            )
        })
    }

    /// The namespaces in scope, each with its place among the bindings of the element.
    fn bindings(&self) -> impl Iterator<Item = (usize, Binding)> {
        let scope = match self.node.kind {
            NodeKind::Element => self.arena.scopes.get(self.node.scope),
            _ => &[],
        };
        scope
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, binding)| binding.is_a_node())
    }
}

/// The positions of the children of a node, in order.
#[derive(Debug, Clone)]
pub(crate) struct Children<'a> {
    nodes: &'a [Node],
    next: usize,
    end: usize,
}

impl Iterator for Children<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        if self.next >= self.end {
            return None;
        }
        let child = self.next;
        self.next = usize::try_from(self.nodes.get(child)?.end).ok()?;
        Some(child)
    }
}

/// The arena a [`ResultTree`](super::ResultTree) hands [`NodeRef`]s into.
///
/// A [`NodeId`] is the position of a node in the arena and, in its [`NAMESPACE_BITS`] upper bits,
/// zero for that node itself or one more than the place of a namespace among those in scope for
/// it. A namespace node takes no room this way: a stylesheet with ten namespaces would otherwise
/// add ten nodes to every element of its result. With the two parts exchanged the number is the
/// position in document order, where the namespaces of an element come between the element and its
/// attributes.
pub(crate) struct ResultStore {
    arena: Arena,
    tree: u64,
    document_uri: Option<String>,
    declarations: Declarations,
}

/// How many bits of a [`NodeId`] number the namespaces of one element.
const NAMESPACE_BITS: u32 = 24;

/// What the place of a namespace is multiplied with in a [`NodeId`].
const NAMESPACE_UNIT: u64 = 1 << (u64::BITS - NAMESPACE_BITS);

impl fmt::Debug for ResultStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResultStore")
            .field("nodes", &self.arena.nodes.len())
            .field("tree", &self.tree)
            .finish()
    }
}

impl ResultStore {
    pub(super) fn new(
        arena: Arena,
        document_uri: Option<String>,
        declarations: Declarations,
    ) -> Self {
        Self {
            arena,
            tree: next_tree_id(),
            document_uri,
            declarations,
        }
    }

    pub(crate) fn raw(&self, index: usize) -> Option<ResultNode<'_>> {
        Some(ResultNode {
            arena: &self.arena,
            index,
            node: self.arena.nodes.get(index)?,
        })
    }

    /// The number that tells this tree from every other one.
    pub(crate) fn tree_id(&self) -> u64 {
        self.tree
    }

    pub(crate) fn origin(&self, id: NodeId) -> Option<&Arc<NodeOrigin>> {
        let (index, None) = split(id)? else {
            return None;
        };
        self.arena.origins.get(index)?.as_ref()
    }

    /// The node `id` numbers, unless that is the namespace node of an element.
    fn get(&self, id: NodeId) -> Option<ResultNode<'_>> {
        match split(id)? {
            (index, None) => self.raw(index),
            (_, Some(_)) => None,
        }
    }

    /// The namespace node of an element that `id` numbers.
    fn binding(&self, id: NodeId) -> Option<Binding> {
        let (index, Some(place)) = split(id)? else {
            return None;
        };
        let node = self.arena.nodes.get(index)?;
        self.arena.scopes.get(node.scope).get(place).copied()
    }
}

fn to_id(index: usize) -> NodeId {
    NodeId(index as u64)
}

/// The position in the arena, and the place of the namespace, that `id` stands for.
fn split(id: NodeId) -> Option<(usize, Option<usize>)> {
    let index = usize::try_from(id.0 & (NAMESPACE_UNIT - 1)).ok()?;
    let slot = usize::try_from(id.0 / NAMESPACE_UNIT).ok()?;
    Some((index, slot.checked_sub(1)))
}

impl XdmStore for ResultStore {
    fn node_kind(&self, node: NodeId) -> NodeKind {
        match self.get(node) {
            Some(data) => data.kind(),
            None if self.binding(node).is_some() => NodeKind::Namespace,
            None => NodeKind::Document,
        }
    }

    fn node_name(&self, node: NodeId) -> Option<ExpandedName> {
        match self.get(node) {
            Some(data) => data.name().cloned(),
            None => self
                .arena
                .strings
                .get(self.binding(node)?.prefix)
                .map(|prefix| ExpandedName::new(None::<&str>, prefix)),
        }
    }

    fn string_value(&self, node: NodeId) -> String {
        let Some(data) = self.get(node) else {
            return self
                .binding(node)
                .and_then(|binding| self.arena.strings.get(binding.uri))
                .unwrap_or_default()
                .to_owned();
        };
        match data.kind() {
            NodeKind::Document | NodeKind::Element => {
                let below = self.arena.nodes.get(data.below()).unwrap_or_default();
                let mut out = String::new();
                for text in below.iter().filter(|node| node.kind == NodeKind::Text) {
                    out.push_str(text.value(&self.arena.text).unwrap_or_default());
                }
                out
            }
            _ => data.value().to_owned(),
        }
    }

    fn typed_value(&self, node: NodeId) -> Result<Sequence, XdmError> {
        Ok(Sequence::from(oxixml_infoset::AtomicValue::untyped_atomic(
            self.string_value(node),
        )))
    }

    fn type_name(&self, _node: NodeId) -> Option<ExpandedName> {
        None
    }

    fn nilled(&self, node: NodeId) -> Option<bool> {
        (self.node_kind(node) == NodeKind::Element).then_some(false)
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        let Some(data) = self.get(node) else {
            self.binding(node)?;
            return split(node).map(|(element, _)| to_id(element));
        };
        let parent = Some(data.node.parent).filter(|parent| *parent != ABSENT)?;
        usize::try_from(parent).ok().map(to_id)
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.get(node)
            .map(|data| data.children().map(to_id).collect())
            .unwrap_or_default()
    }

    fn attributes(&self, node: NodeId) -> Vec<NodeId> {
        self.get(node)
            .map(|data| data.attributes().map(to_id).collect())
            .unwrap_or_default()
    }

    fn namespaces(&self, node: NodeId) -> Vec<NodeId> {
        self.get(node)
            .map(|data| {
                data.bindings()
                    .map(|(place, _)| NodeId(node.0 + (place as u64 + 1) * NAMESPACE_UNIT))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn base_uri(&self, node: NodeId) -> Option<String> {
        self.arena
            .strings
            .get(self.get(node)?.node.base)
            .map(str::to_owned)
    }

    fn document_uri(&self, node: NodeId) -> Option<String> {
        (node == NodeId(0))
            .then(|| self.document_uri.clone())
            .flatten()
    }

    fn document_order_key(&self, node: NodeId) -> DocumentOrderKey {
        DocumentOrderKey {
            tree: self.tree,
            position: node.0.rotate_left(NAMESPACE_BITS),
        }
    }

    fn source_position(&self, node: NodeId) -> Option<SourcePosition> {
        let position = self.arena.positions.get(self.get(node)?.index)?;
        *position
    }

    fn is_unescaped_text(&self, node: NodeId) -> bool {
        self.get(node)
            .is_some_and(|data| data.kind() == NodeKind::Text && data.unescaped())
    }

    /// Whether the node is an ID.
    ///
    /// A tree a stylesheet *constructs* has no DTD and no schema, so the only ID it can carry is
    /// the one [xml:id](https://www.w3.org/TR/xml-id/) defines: "an `xml:id` attribute … is an
    /// ID", which holds wherever the attribute occurs and therefore in a tree a stylesheet built
    /// as much as in one a parser did. `key-077` builds a lookup table of `<code xml:id="…">`
    /// elements in a variable and reads it back with `id('d', $lookup)`.
    ///
    /// A tree this crate builds is not always a constructed one, though: whitespace stripping
    /// ([XSLT 3.0 §4.4.2](https://www.w3.org/TR/xslt-30/#strip)) re-materializes a *source*
    /// document, and the result is the same document with some text nodes removed — the DTD that
    /// declared an attribute `ID` still did so. The typing is therefore carried across that copy
    /// and answered here, exactly as the unparsed entities and notations beside it are; without
    /// it a stylesheet that strips whitespace loses every `fn:id` and every `id(…)` pattern over
    /// a DTD-declared identifier (`id-028` … `id-031`).
    fn is_id(&self, node: NodeId) -> bool {
        self.get(node).is_some_and(|data| {
            data.kind() == NodeKind::Attribute
                && (data.node.flags & IS_ID != 0
                    || data.name().is_some_and(|name| {
                        name.namespace() == Some(oxixml_qname::XML_NAMESPACE)
                            && name.local_name() == "id"
                    }))
        })
    }

    fn is_idref(&self, node: NodeId) -> bool {
        self.get(node)
            .is_some_and(|data| data.kind() == NodeKind::Attribute && data.node.flags & IDREF != 0)
    }

    fn unparsed_entity(&self, node: NodeId, name: &str) -> Option<UnparsedEntity> {
        self.on_a_document_node(node)?
            .unparsed_entities
            .get(name)
            .cloned()
    }

    fn unparsed_entity_names(&self, node: NodeId) -> Vec<String> {
        self.on_a_document_node(node)
            .map(|declarations| declarations.unparsed_entities.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn notation(&self, node: NodeId, name: &str) -> Option<Notation> {
        self.on_a_document_node(node)?.notations.get(name).cloned()
    }

    fn notation_names(&self, node: NodeId) -> Vec<String> {
        self.on_a_document_node(node)
            .map(|declarations| declarations.notations.keys().cloned().collect())
            .unwrap_or_default()
    }
}

impl ResultStore {
    /// The DTD declarations, when `node` is the document node they belong to.
    ///
    /// XDM 3.1 makes `[unparsed entities]` and `[notations]` properties of a *document* node, so
    /// an element or a text node reports none of its own; a caller reaches them through
    /// `fn:root`, which is exactly the `XTDE1370`/`XTDE1380` condition of the accessors.
    fn on_a_document_node(&self, node: NodeId) -> Option<&Declarations> {
        (!self.declarations.is_empty() && self.node_kind(node) == NodeKind::Document)
            .then_some(&self.declarations)
    }
}

/// A materialized result tree: the output of a sequence constructor.
///
/// It is a full [`XdmStore`], so a variable bound to one can be navigated by XPath exactly like
/// a source document.
#[derive(Debug, Clone)]
pub struct ResultTree {
    pub(crate) store: Arc<ResultStore>,
    /// The text a destination whose serialization method builds *no* tree already produced.
    ///
    /// [XSLT 3.0 §26](https://www.w3.org/TR/xslt-30/#serialization) gives `build-tree` the
    /// default `no` for the `json` and `adaptive` methods: what such a destination produces is
    /// a *raw result*, a sequence that may hold a map or an array, and there is no tree it could
    /// be normalized into. The destination is still one of the transformation's result trees as
    /// far as every caller is concerned, so it is carried as one — with an empty document node
    /// standing for the tree, and the serialization it really produced held here for
    /// [`crate::serialize::serialize`] to hand back unchanged.
    raw_serialization: Option<String>,
}

impl ResultTree {
    pub(crate) fn from_store(store: ResultStore) -> Self {
        Self {
            store: Arc::new(store),
            raw_serialization: None,
        }
    }

    /// Records the serialization a method that builds no tree produced — see
    /// [`ResultTree::raw_serialization`].
    #[must_use]
    pub(crate) fn with_raw_serialization(mut self, text: String) -> Self {
        self.raw_serialization = Some(text);
        self
    }

    /// The serialization a method that builds no tree produced, if this is such a destination.
    pub(crate) fn raw_serialization(&self) -> Option<&str> {
        self.raw_serialization.as_deref()
    }

    /// The document node at the root of the tree.
    #[must_use]
    pub fn root(&self) -> NodeRef {
        NodeRef::new(Arc::clone(&self.store) as Arc<dyn XdmStore>, NodeId(0))
    }

    /// A handle to the node at `index` in the arena.
    #[must_use]
    pub(crate) fn node_at(&self, index: usize) -> Option<NodeRef> {
        (index < self.store.arena.nodes.len())
            .then(|| NodeRef::new(Arc::clone(&self.store) as Arc<dyn XdmStore>, to_id(index)))
    }

    /// Which instruction made `node`, a node of this tree, and from what.
    ///
    /// `None` unless the transformation was run
    /// [with node origins](crate::Parameters::with_node_origins), and for the document node,
    /// namespace nodes and the nodes of other trees.
    #[must_use]
    pub fn origin(&self, node: &NodeRef) -> Option<&NodeOrigin> {
        use oxixml_infoset::XdmNode;
        (node.document_order_key().tree == self.store.tree)
            .then(|| self.store.origin(node.id()))
            .flatten()
            .map(Arc::as_ref)
    }

    /// The number of nodes in the tree, the namespace nodes of its elements included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes().map(|node| 1 + node.bindings().count()).sum()
    }

    /// The nodes of the tree, in document order, without the namespace nodes of its elements.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = ResultNode<'_>> {
        (0..self.store.arena.nodes.len()).filter_map(|index| self.store.raw(index))
    }

    /// Always `false`: a result tree always has its document node.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The arena entry at `index`, for the serializer.
    pub(crate) fn raw(&self, index: usize) -> Option<ResultNode<'_>> {
        self.store.raw(index)
    }

    /// The children of the document node.
    pub(crate) fn root_children(&self) -> Vec<usize> {
        self.store
            .raw(0)
            .map(|data| data.children().collect())
            .unwrap_or_default()
    }
}
