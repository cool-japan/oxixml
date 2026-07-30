//! [`fn:parse-xml`](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml) and
//! [`fn:parse-xml-fragment`](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml-fragment).
//!
//! `fn:parse-xml` is a thin wrapper over [`oxixml_infoset::Tree::parse_str_with`]. The fragment
//! form needs more: an *external general parsed entity* may contain several top-level elements,
//! text, comments and processing instructions, which is a shape the in-memory `Tree` builder
//! rejects because it enforces the one-document-element rule. The fragment is therefore parsed
//! inside a synthetic wrapper element and then *re-rooted* onto a document node by
//! `FragmentStore`, a small [`XdmStore`] of its own.

use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_infoset::{
    AtomicValue, DocumentOrderKey, ExpandedName, NodeId, NodeKind, NodeRef, ParseOptions, Sequence,
    Tree, XdmError, XdmNode, XdmStore, next_tree_id,
};
use std::sync::Arc;

/// [`fn:parse-xml`](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml): parses a string
/// as a well-formed XML document and returns its document node.
///
/// # Errors
///
/// [`FnErrorCode::Fodc0006`] when the string is not a well-formed document, and
/// [`FnErrorCode::Fodc0007`] when `base_uri` is not an absolute URI.
///
/// # Examples
///
/// ```
/// use oxixml_fn::xmlio::parse_xml;
/// use oxixml_infoset::{NodeKind, XdmNode};
///
/// let tree = parse_xml("<a><b>text</b></a>", None)?;
/// assert_eq!(tree.root().node_kind(), NodeKind::Document);
/// assert_eq!(tree.root().string_value(), "text");
/// assert!(parse_xml("<a>", None).is_err());
/// # Ok::<(), oxixml_fn::FnError>(())
/// ```
pub fn parse_xml(xml: &str, base_uri: Option<&str>) -> FnResult<Tree> {
    let mut options = ParseOptions::default();
    if let Some(base_uri) = base_uri {
        if !crate::strings::uri::is_absolute_uri(base_uri) {
            return Err(FnError::new(
                FnErrorCode::Fodc0007,
                format!("`{base_uri}` is not a valid absolute URI"),
            ));
        }
        options = options.document_uri(base_uri);
    }
    Tree::parse_str_with(xml, options).map_err(|error| {
        FnError::new(
            FnErrorCode::Fodc0006,
            format!("fn:parse-xml: {}", error.message()),
        )
    })
}

/// [`fn:parse-xml-fragment`](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml-fragment):
/// parses a string as an external general parsed entity and returns a document node whose
/// children are the fragment's top-level nodes.
///
/// # Errors
///
/// [`FnErrorCode::Fodc0006`] when the fragment is not well-balanced, and
/// [`FnErrorCode::Fodc0007`] when `base_uri` is not an absolute URI.
///
/// # Examples
///
/// ```
/// use oxixml_fn::xmlio::parse_xml_fragment;
/// use oxixml_infoset::{NodeKind, XdmNode};
///
/// // Several top-level elements, which a document may not have but a fragment may.
/// let document = parse_xml_fragment("<a/>text<b/>", None)?;
/// assert_eq!(document.node_kind(), NodeKind::Document);
/// assert_eq!(document.children().len(), 3);
/// assert_eq!(document.string_value(), "text");
///
/// // A fragment may also be empty.
/// assert!(parse_xml_fragment("", None)?.children().is_empty());
/// # Ok::<(), oxixml_fn::FnError>(())
/// ```
pub fn parse_xml_fragment(fragment: &str, base_uri: Option<&str>) -> FnResult<NodeRef> {
    if let Some(base_uri) = base_uri {
        if !crate::strings::uri::is_absolute_uri(base_uri) {
            return Err(FnError::new(
                FnErrorCode::Fodc0007,
                format!("`{base_uri}` is not a valid absolute URI"),
            ));
        }
    }
    let wrapped = format!(
        "<{WRAPPER}>{}</{WRAPPER}>",
        without_text_declaration(fragment)?
    );
    let mut options = ParseOptions::default();
    if let Some(base_uri) = base_uri {
        options = options.document_uri(base_uri);
    }
    let tree = Tree::parse_str_with(&wrapped, options).map_err(|error| {
        FnError::new(
            FnErrorCode::Fodc0006,
            format!("fn:parse-xml-fragment: {}", error.message()),
        )
    })?;
    let wrapper = tree.document_element().ok_or_else(|| {
        FnError::new(
            FnErrorCode::Fodc0006,
            "fn:parse-xml-fragment: the fragment did not parse",
        )
    })?;
    Ok(FragmentStore::reroot(&wrapper, base_uri))
}

/// Strips a leading text declaration from a fragment, rejecting a malformed one.
///
/// F&O 3.1 §14.7.2 parses the argument as an *external general parsed entity*, whose production
/// is `extParsedEnt ::= TextDecl? content` — so a leading `<?xml … ?>` is allowed, but only in
/// the shape [XML §4.3.1](https://www.w3.org/TR/xml/#sec-TextDecl) gives it:
///
/// ```text
/// TextDecl ::= '<?xml' VersionInfo? EncodingDecl S? '?>'
/// ```
///
/// The encoding is *required* and `standalone` is not permitted, which is why
/// `<?xml version='1.0'?><a/>` and `<?xml version='1.0' encoding='utf-8' standalone='yes'?><a/>`
/// are both `FODC0006` (QT3 `parse-xml-fragment-016`, `-017`) while
/// `<?xml version='1.0' encoding='utf-8'?>abc` is the single text node `abc` (`-014`, `-015`).
///
/// Removing the declaration is necessary because the fragment is parsed inside a wrapper
/// element, where XML would no longer accept it at all.
fn without_text_declaration(fragment: &str) -> FnResult<&str> {
    let Some(rest) = fragment.strip_prefix("<?xml") else {
        return Ok(fragment);
    };
    // `<?xmlfoo?>` is an ordinary processing instruction: a name character may not follow.
    if !rest.starts_with([' ', '\t', '\r', '\n']) {
        return Ok(fragment);
    }
    let malformed = || {
        FnError::new(
            FnErrorCode::Fodc0006,
            "fn:parse-xml-fragment: the text declaration must be \
             `<?xml version=\"…\"? encoding=\"…\" ?>`",
        )
    };
    let end = rest.find("?>").ok_or_else(malformed)?;
    // The name of each pseudo-attribute is the last word before its `=`, which tolerates the
    // whitespace XML allows on either side of the equals sign.
    let body = &rest[..end];
    let segments: Vec<&str> = body.split('=').collect();
    let mut pseudo_attributes = segments[..segments.len().saturating_sub(1)]
        .iter()
        .map(|segment| segment.split_whitespace().next_back().unwrap_or_default());
    let mut next = pseudo_attributes.next();
    if next == Some("version") {
        next = pseudo_attributes.next();
    }
    if next != Some("encoding") || pseudo_attributes.next().is_some() {
        return Err(malformed());
    }
    Ok(&rest[end + "?>".len()..])
}

/// The element name the fragment is wrapped in while it is parsed. It never appears in the
/// result, because the wrapper's children are re-rooted onto a fresh document node.
const WRAPPER: &str = "oxixml-parse-xml-fragment";

/// One node of a re-rooted fragment. Every property is computed once, at construction time, so
/// that the store's accessors are plain lookups.
#[derive(Debug, Clone)]
struct FragmentNode {
    kind: NodeKind,
    name: Option<ExpandedName>,
    string_value: String,
    typed_value: Option<Sequence>,
    type_name: Option<ExpandedName>,
    nilled: Option<bool>,
    parent: Option<usize>,
    children: Vec<usize>,
    attributes: Vec<usize>,
    namespaces: Vec<usize>,
    base_uri: Option<String>,
    is_id: bool,
    is_idref: bool,
}

/// An [`XdmStore`] holding a document node whose children are the top-level nodes of a parsed
/// external entity.
#[derive(Debug)]
struct FragmentStore {
    tree_id: u64,
    nodes: Vec<FragmentNode>,
}

impl FragmentStore {
    /// Copies the children of `wrapper` under a fresh document node and returns that node.
    fn reroot(wrapper: &NodeRef, base_uri: Option<&str>) -> NodeRef {
        let mut store = Self {
            tree_id: next_tree_id(),
            nodes: Vec::new(),
        };
        store.nodes.push(FragmentNode {
            kind: NodeKind::Document,
            name: None,
            string_value: String::new(),
            typed_value: None,
            type_name: None,
            nilled: None,
            parent: None,
            children: Vec::new(),
            attributes: Vec::new(),
            namespaces: Vec::new(),
            base_uri: base_uri.map(str::to_owned),
            is_id: false,
            is_idref: false,
        });
        let mut children = Vec::new();
        for child in wrapper.children() {
            children.push(store.copy(&child, 0));
        }
        let mut text = String::new();
        for child in &children {
            if let Some(node) = store.nodes.get(*child) {
                text.push_str(&node.string_value);
            }
        }
        if let Some(document) = store.nodes.first_mut() {
            document.children = children;
            document.string_value.clone_from(&text);
            document.typed_value = Some(Sequence::from(AtomicValue::untyped_atomic(text)));
        }
        NodeRef::new(Arc::new(store), NodeId(0))
    }

    /// Copies `source` and its subtree into the arena, in document order, and returns its index.
    fn copy(&mut self, source: &NodeRef, parent: usize) -> usize {
        let index = self.nodes.len();
        self.nodes.push(FragmentNode {
            kind: source.node_kind(),
            name: source.node_name(),
            string_value: source.string_value(),
            typed_value: source.typed_value().ok(),
            type_name: source.type_name(),
            nilled: source.nilled(),
            parent: Some(parent),
            children: Vec::new(),
            attributes: Vec::new(),
            namespaces: Vec::new(),
            base_uri: source.base_uri(),
            is_id: source.is_id(),
            is_idref: source.is_idref(),
        });

        let namespaces: Vec<usize> = source
            .namespaces()
            .iter()
            .map(|node| self.copy_leaf(node, index))
            .collect();
        let attributes: Vec<usize> = source
            .attributes()
            .iter()
            .map(|node| self.copy_leaf(node, index))
            .collect();
        let mut children = Vec::new();
        for child in source.children() {
            children.push(self.copy(&child, index));
        }

        if let Some(node) = self.nodes.get_mut(index) {
            node.namespaces = namespaces;
            node.attributes = attributes;
            node.children = children;
        }
        index
    }

    fn copy_leaf(&mut self, source: &NodeRef, parent: usize) -> usize {
        let index = self.nodes.len();
        self.nodes.push(FragmentNode {
            kind: source.node_kind(),
            name: source.node_name(),
            string_value: source.string_value(),
            typed_value: source.typed_value().ok(),
            type_name: source.type_name(),
            nilled: source.nilled(),
            parent: Some(parent),
            children: Vec::new(),
            attributes: Vec::new(),
            namespaces: Vec::new(),
            base_uri: source.base_uri(),
            is_id: source.is_id(),
            is_idref: source.is_idref(),
        });
        index
    }

    fn node(&self, node: NodeId) -> Option<&FragmentNode> {
        usize::try_from(node.0)
            .ok()
            .and_then(|index| self.nodes.get(index))
    }

    fn ids(indices: &[usize]) -> Vec<NodeId> {
        indices
            .iter()
            .map(|index| NodeId(u64::try_from(*index).unwrap_or_default()))
            .collect()
    }
}

impl XdmStore for FragmentStore {
    fn node_kind(&self, node: NodeId) -> NodeKind {
        self.node(node).map_or(NodeKind::Document, |data| data.kind)
    }

    fn node_name(&self, node: NodeId) -> Option<ExpandedName> {
        self.node(node).and_then(|data| data.name.clone())
    }

    fn string_value(&self, node: NodeId) -> String {
        self.node(node)
            .map(|data| data.string_value.clone())
            .unwrap_or_default()
    }

    fn typed_value(&self, node: NodeId) -> Result<Sequence, XdmError> {
        match self.node(node).and_then(|data| data.typed_value.clone()) {
            Some(value) => Ok(value),
            None => Err(XdmError::new(
                oxixml_infoset::ErrorCode::Foty0012,
                "the node has no typed value",
            )),
        }
    }

    fn type_name(&self, node: NodeId) -> Option<ExpandedName> {
        self.node(node).and_then(|data| data.type_name.clone())
    }

    fn nilled(&self, node: NodeId) -> Option<bool> {
        self.node(node).and_then(|data| data.nilled)
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.node(node)
            .and_then(|data| data.parent)
            .map(|index| NodeId(u64::try_from(index).unwrap_or_default()))
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.node(node)
            .map(|data| Self::ids(&data.children))
            .unwrap_or_default()
    }

    fn attributes(&self, node: NodeId) -> Vec<NodeId> {
        self.node(node)
            .map(|data| Self::ids(&data.attributes))
            .unwrap_or_default()
    }

    fn namespaces(&self, node: NodeId) -> Vec<NodeId> {
        self.node(node)
            .map(|data| Self::ids(&data.namespaces))
            .unwrap_or_default()
    }

    fn base_uri(&self, node: NodeId) -> Option<String> {
        self.node(node).and_then(|data| data.base_uri.clone())
    }

    fn document_uri(&self, _node: NodeId) -> Option<String> {
        // fn:parse-xml-fragment leaves the document-uri property absent.
        None
    }

    fn document_order_key(&self, node: NodeId) -> DocumentOrderKey {
        DocumentOrderKey {
            tree: self.tree_id,
            position: node.0,
        }
    }

    fn is_id(&self, node: NodeId) -> bool {
        self.node(node).is_some_and(|data| data.is_id)
    }

    fn is_idref(&self, node: NodeId) -> bool {
        self.node(node).is_some_and(|data| data.is_idref)
    }

    fn root(&self, _node: NodeId) -> NodeId {
        NodeId(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::{Axis, axis_nodes};

    /// XML §4.3.1: `TextDecl ::= '<?xml' VersionInfo? EncodingDecl S? '?>'` — the encoding is
    /// required, and `standalone` is not part of it.
    #[test]
    fn a_fragment_may_open_with_a_text_declaration() -> FnResult<()> {
        assert_eq!(
            parse_xml_fragment("<?xml version='1.0' encoding='utf-8'?>abc", None)?.string_value(),
            "abc"
        );
        assert_eq!(
            parse_xml_fragment("<?xml encoding = \"UTF-8\" ?><a/>", None)?
                .children()
                .len(),
            1,
            "whitespace around the equals sign is allowed"
        );
        assert!(
            parse_xml_fragment("<?xml version='1.0'?><a/>", None).is_err(),
            "a text declaration must state the encoding"
        );
        assert!(
            parse_xml_fragment(
                "<?xml version='1.0' encoding='utf-8' standalone='yes'?>",
                None
            )
            .is_err(),
            "`standalone` belongs to an XML declaration, not a text declaration"
        );
        // An ordinary processing instruction whose target merely starts with `xml` is untouched.
        assert_eq!(
            parse_xml_fragment("<?xmlfoo bar?>abc", None)?
                .children()
                .len(),
            2
        );
        Ok(())
    }

    #[test]
    fn parse_xml_returns_a_document_node() -> FnResult<()> {
        let tree = parse_xml("<a><b>text</b></a>", None)?;
        assert_eq!(tree.root().node_kind(), NodeKind::Document);
        assert_eq!(tree.root().string_value(), "text");
        assert!(tree.document_element().is_some());
        Ok(())
    }

    #[test]
    fn parse_xml_reports_ill_formed_input() {
        let error = parse_xml("<a>", None).expect_err("not well formed");
        assert!(error.is(FnErrorCode::Fodc0006));
        assert!(parse_xml("<a/><b/>", None).is_err());
    }

    #[test]
    fn parse_xml_validates_the_base_uri() -> FnResult<()> {
        assert!(
            parse_xml("<a/>", Some("relative/path"))
                .expect_err("not absolute")
                .is(FnErrorCode::Fodc0007)
        );
        let tree = parse_xml("<a/>", Some("http://example.com/doc.xml"))?;
        assert_eq!(tree.document_uri(), Some("http://example.com/doc.xml"));
        Ok(())
    }

    #[test]
    fn a_fragment_may_have_several_top_level_nodes() -> FnResult<()> {
        let document = parse_xml_fragment("<a/>text<b/>", None)?;
        assert_eq!(document.node_kind(), NodeKind::Document);
        assert_eq!(document.children().len(), 3);
        assert_eq!(document.string_value(), "text");
        assert_eq!(document.parent(), None);
        Ok(())
    }

    #[test]
    fn a_fragment_preserves_structure_and_navigation() -> FnResult<()> {
        let document = parse_xml_fragment("<a x='1'><c/></a><b/>", None)?;
        let children = document.children();
        assert_eq!(children.len(), 2);

        let a = children[0].clone();
        assert_eq!(a.node_kind(), NodeKind::Element);
        assert_eq!(
            a.node_name().map(|name| name.local_name().to_owned()),
            Some("a".to_owned())
        );
        assert_eq!(a.attributes().len(), 1);
        assert_eq!(a.attributes()[0].string_value(), "1");
        assert_eq!(a.parent(), Some(document.clone()));
        assert_eq!(a.root(), document);

        // Document order is preserved through the copy.
        let descendants = axis_nodes(&document, Axis::Descendant);
        assert_eq!(descendants.len(), 3);
        assert!(descendants[0].document_order_key() < descendants[1].document_order_key());
        Ok(())
    }

    #[test]
    fn an_empty_fragment_has_no_children() -> FnResult<()> {
        let document = parse_xml_fragment("", None)?;
        assert!(document.children().is_empty());
        assert_eq!(document.string_value(), "");
        Ok(())
    }

    #[test]
    fn a_fragment_atomizes_as_untyped() -> FnResult<()> {
        let document = parse_xml_fragment("<a>x</a>", None)?;
        let atomized = document.typed_value()?;
        assert_eq!(atomized.len(), 1);
        assert_eq!(
            atomized.first().map(ToString::to_string),
            Some("x".to_owned())
        );
        Ok(())
    }

    #[test]
    fn an_unbalanced_fragment_is_an_error() {
        assert!(parse_xml_fragment("<a>", None).is_err());
        assert!(parse_xml_fragment("</a>", None).is_err());
    }

    #[test]
    fn namespaces_survive_the_reroot() -> FnResult<()> {
        let document = parse_xml_fragment("<p:a xmlns:p='urn:p'/>", None)?;
        let a = document
            .children()
            .first()
            .cloned()
            .ok_or_else(|| FnError::new(FnErrorCode::Fodc0006, "expected one child"))?;
        assert_eq!(
            a.node_name()
                .and_then(|name| name.namespace().map(str::to_owned)),
            Some("urn:p".to_owned())
        );
        assert!(
            a.namespaces()
                .iter()
                .any(|node| node.string_value() == "urn:p")
        );
        Ok(())
    }
}
