//! The arena and the [`XdmStore`] implementation behind a result tree.

use oxixml_infoset::{
    DocumentOrderKey, ExpandedName, NodeId, NodeKind, NodeRef, Sequence, XdmError, XdmStore,
    next_tree_id,
};
use std::fmt;
use std::sync::Arc;

/// One node of a result tree, laid out in document order.
#[derive(Debug, Clone)]
pub(crate) struct ResultNode {
    pub(crate) kind: NodeKind,
    pub(crate) name: Option<ExpandedName>,
    /// The prefix the serializer should use, when the stylesheet asked for a particular one.
    pub(crate) prefix: Option<String>,
    pub(crate) value: String,
    /// Set on a text node produced with `disable-output-escaping="yes"`.
    pub(crate) unescaped: bool,
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    pub(crate) attributes: Vec<usize>,
    pub(crate) namespaces: Vec<usize>,
    pub(crate) base_uri: Option<String>,
}

impl ResultNode {
    pub(crate) fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            name: None,
            prefix: None,
            value: String::new(),
            unescaped: false,
            parent: None,
            children: Vec::new(),
            attributes: Vec::new(),
            namespaces: Vec::new(),
            base_uri: None,
        }
    }
}

/// The arena a [`ResultTree`](super::ResultTree) hands [`NodeRef`]s into.
pub(crate) struct ResultStore {
    nodes: Vec<ResultNode>,
    tree: u64,
    document_uri: Option<String>,
}

impl fmt::Debug for ResultStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResultStore")
            .field("nodes", &self.nodes.len())
            .field("tree", &self.tree)
            .finish()
    }
}

impl ResultStore {
    pub(crate) fn new(nodes: Vec<ResultNode>, document_uri: Option<String>) -> Self {
        Self {
            nodes,
            tree: next_tree_id(),
            document_uri,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn node(&self, id: NodeId) -> Option<&ResultNode> {
        usize::try_from(id.0).ok().and_then(|id| self.nodes.get(id))
    }

    pub(crate) fn raw(&self, index: usize) -> Option<&ResultNode> {
        self.nodes.get(index)
    }

    fn get(&self, id: NodeId) -> Option<&ResultNode> {
        self.node(id)
    }
}

fn to_id(index: usize) -> NodeId {
    NodeId(index as u64)
}

impl XdmStore for ResultStore {
    fn node_kind(&self, node: NodeId) -> NodeKind {
        self.get(node).map_or(NodeKind::Document, |data| data.kind)
    }

    fn node_name(&self, node: NodeId) -> Option<ExpandedName> {
        self.get(node).and_then(|data| data.name.clone())
    }

    fn string_value(&self, node: NodeId) -> String {
        let Some(data) = self.get(node) else {
            return String::new();
        };
        match data.kind {
            NodeKind::Document | NodeKind::Element => {
                let mut out = String::new();
                self.append_text(node, &mut out);
                out
            }
            _ => data.value.clone(),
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
        self.get(node).and_then(|data| data.parent).map(to_id)
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.get(node)
            .map(|data| data.children.iter().copied().map(to_id).collect())
            .unwrap_or_default()
    }

    fn attributes(&self, node: NodeId) -> Vec<NodeId> {
        self.get(node)
            .map(|data| data.attributes.iter().copied().map(to_id).collect())
            .unwrap_or_default()
    }

    fn namespaces(&self, node: NodeId) -> Vec<NodeId> {
        self.get(node)
            .map(|data| data.namespaces.iter().copied().map(to_id).collect())
            .unwrap_or_default()
    }

    fn base_uri(&self, node: NodeId) -> Option<String> {
        self.get(node).and_then(|data| data.base_uri.clone())
    }

    fn document_uri(&self, node: NodeId) -> Option<String> {
        (node == NodeId(0))
            .then(|| self.document_uri.clone())
            .flatten()
    }

    fn document_order_key(&self, node: NodeId) -> DocumentOrderKey {
        DocumentOrderKey {
            tree: self.tree,
            position: node.0,
        }
    }

    fn is_id(&self, _node: NodeId) -> bool {
        false
    }

    fn is_idref(&self, _node: NodeId) -> bool {
        false
    }
}

impl ResultStore {
    fn append_text(&self, node: NodeId, out: &mut String) {
        let Some(data) = self.get(node) else {
            return;
        };
        match data.kind {
            NodeKind::Text => out.push_str(&data.value),
            NodeKind::Document | NodeKind::Element => {
                for child in &data.children {
                    self.append_text(to_id(*child), out);
                }
            }
            _ => {}
        }
    }
}

/// A materialized result tree: the output of a sequence constructor.
///
/// It is a full [`XdmStore`], so a variable bound to one can be navigated by XPath exactly like
/// a source document.
#[derive(Debug, Clone)]
pub struct ResultTree {
    pub(crate) store: Arc<ResultStore>,
}

impl ResultTree {
    pub(crate) fn from_store(store: ResultStore) -> Self {
        Self {
            store: Arc::new(store),
        }
    }

    /// The document node at the root of the tree.
    #[must_use]
    pub fn root(&self) -> NodeRef {
        NodeRef::new(Arc::clone(&self.store) as Arc<dyn XdmStore>, NodeId(0))
    }

    /// A handle to the node at `index` in the arena.
    #[must_use]
    pub(crate) fn node_at(&self, index: usize) -> Option<NodeRef> {
        (index < self.store.len())
            .then(|| NodeRef::new(Arc::clone(&self.store) as Arc<dyn XdmStore>, to_id(index)))
    }

    /// The number of nodes in the tree.
    #[must_use]
    pub fn len(&self) -> usize {
        self.store.len()
    }

    /// Always `false`: a result tree always has its document node.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The arena entry at `index`, for the serializer, which needs the prefix hints and the
    /// output-escaping flags that the XDM view does not model.
    pub(crate) fn raw(&self, index: usize) -> Option<&ResultNode> {
        self.store.raw(index)
    }

    /// The children of the document node.
    pub(crate) fn root_children(&self) -> Vec<usize> {
        self.store
            .raw(0)
            .map(|data| data.children.clone())
            .unwrap_or_default()
    }
}
