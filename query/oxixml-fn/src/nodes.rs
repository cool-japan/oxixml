//! The functions on nodes of
//! [F&O 3.1 §14](https://www.w3.org/TR/xpath-functions-31/#nodes): naming (`fn:name`,
//! `fn:local-name`, `fn:namespace-uri`), navigation (`fn:root`, `fn:has-children`), language
//! matching (`fn:lang`), the ID functions (`fn:id`, `fn:idref`, `fn:element-with-id`) and
//! `fn:generate-id`.

use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_infoset::{
    Axis, ExpandedName, NodeKind, NodeRef, TreeBuilder, XdmError, XdmNode, axis_nodes,
    descendant_or_self, is_ancestor_of, sort_document_order,
};
use oxixml_qname::XML_NAMESPACE;

/// [`fn:name`](https://www.w3.org/TR/xpath-functions-31/#func-name): the node's name in its
/// lexical `QName` form, or the zero-length string for a node with no name.
///
/// The prefix is the one the node's own `ExpandedName` cannot carry, so this reports the
/// *lexical* name by looking the namespace up among the element's in-scope bindings.
///
/// # Examples
///
/// ```
/// use oxixml_fn::nodes::name;
/// use oxixml_infoset::{Tree, XdmNode};
///
/// let tree = Tree::parse_str("<p:a xmlns:p='urn:p'><b/></p:a>")?;
/// let root = tree.document_element().expect("a document element");
/// assert_eq!(name(&root), "p:a");
/// assert_eq!(name(&root.children()[0]), "b");
/// assert_eq!(name(&tree.root()), "");
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[must_use]
pub fn name(node: &NodeRef) -> String {
    let Some(expanded) = node.node_name() else {
        return String::new();
    };
    let Some(namespace) = expanded.namespace() else {
        return expanded.local_name().to_owned();
    };
    if namespace == XML_NAMESPACE {
        return format!("xml:{}", expanded.local_name());
    }
    let element = if node.node_kind() == NodeKind::Element {
        Some(node.clone())
    } else {
        node.parent()
    };
    let prefix = element.and_then(|element| {
        crate::qnames::in_scope_namespaces(&element)
            .into_iter()
            .find(|(prefix, bound)| bound == namespace && prefix.is_some())
            .and_then(|(prefix, _)| prefix)
    });
    match prefix {
        Some(prefix) => format!("{prefix}:{}", expanded.local_name()),
        None => expanded.local_name().to_owned(),
    }
}

/// [`fn:local-name`](https://www.w3.org/TR/xpath-functions-31/#func-local-name).
#[must_use]
pub fn local_name(node: &NodeRef) -> String {
    node.node_name()
        .map(|name| name.local_name().to_owned())
        .unwrap_or_default()
}

/// [`fn:namespace-uri`](https://www.w3.org/TR/xpath-functions-31/#func-namespace-uri), which is
/// the zero-length `xs:anyURI` for a node with no name or a name in no namespace.
#[must_use]
pub fn namespace_uri(node: &NodeRef) -> String {
    node.node_name()
        .and_then(|name| name.namespace().map(str::to_owned))
        .unwrap_or_default()
}

/// [`fn:root`](https://www.w3.org/TR/xpath-functions-31/#func-root).
#[must_use]
pub fn root(node: &NodeRef) -> NodeRef {
    node.root()
}

/// [`fn:has-children`](https://www.w3.org/TR/xpath-functions-31/#func-has-children).
#[must_use]
pub fn has_children(node: &NodeRef) -> bool {
    !node.children().is_empty()
}

/// [`fn:lang`](https://www.w3.org/TR/xpath-functions-31/#func-lang): whether the node's
/// `xml:lang` — its own or the nearest ancestor's — is `test_language` or a sublanguage of it.
///
/// The comparison is case-insensitive, and a sublanguage match requires the extra text to begin
/// with a hyphen, so `en` matches `en-GB` but not `english`.
///
/// # Examples
///
/// ```
/// use oxixml_fn::nodes::lang;
/// use oxixml_infoset::{Tree, XdmNode};
///
/// let tree = Tree::parse_str("<a xml:lang='en'><b/><c xml:lang='en-GB'/><d xml:lang='fr'/></a>")?;
/// let a = tree.document_element().expect("a document element");
/// let children = a.children();
///
/// assert!(lang("en", &a));
/// assert!(lang("EN", &a));
/// // Inherited from the ancestor.
/// assert!(lang("en", &children[0]));
/// // `en` matches the sublanguage `en-GB`.
/// assert!(lang("en", &children[1]));
/// assert!(!lang("en-US", &children[1]));
/// assert!(!lang("en", &children[2]));
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[must_use]
pub fn lang(test_language: &str, node: &NodeRef) -> bool {
    let Some(declared) = xml_lang(node) else {
        return false;
    };
    let declared = declared.to_lowercase();
    let wanted = test_language.to_lowercase();
    declared == wanted
        || (declared.len() > wanted.len()
            && declared.starts_with(&wanted)
            && declared.as_bytes().get(wanted.len()) == Some(&b'-'))
}

/// The `xml:lang` in force on a node: its own, or the nearest ancestor's.
#[must_use]
pub fn xml_lang(node: &NodeRef) -> Option<String> {
    let mut current = Some(node.clone());
    while let Some(candidate) = current {
        if candidate.node_kind() == NodeKind::Element {
            for attribute in candidate.attributes() {
                let is_xml_lang = attribute.node_name().is_some_and(|name| {
                    name.namespace() == Some(XML_NAMESPACE) && name.local_name() == "lang"
                });
                if is_xml_lang {
                    return Some(attribute.string_value());
                }
            }
        }
        current = candidate.parent();
    }
    None
}

/// [`fn:generate-id`](https://www.w3.org/TR/xpath-functions-31/#func-generate-id): a string that
/// uniquely identifies a node and is a valid `NCName`.
///
/// The identifier is derived from the node's document-order key, so it is stable for as long as
/// the tree is alive and distinct for every node of every tree in the process.
///
/// # Examples
///
/// ```
/// use oxixml_fn::nodes::generate_id;
/// use oxixml_infoset::{Tree, XdmNode};
///
/// let tree = Tree::parse_str("<a><b/><c/></a>")?;
/// let root = tree.document_element().expect("a document element");
/// let children = root.children();
///
/// assert_eq!(generate_id(&root), generate_id(&root));
/// assert_ne!(generate_id(&children[0]), generate_id(&children[1]));
/// assert!(generate_id(&root).starts_with('d'));
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[must_use]
pub fn generate_id(node: &NodeRef) -> String {
    let key = node.document_order_key();
    format!("d{}n{}", key.tree, key.position)
}

/// [`fn:path`](https://www.w3.org/TR/xpath-functions-31/#func-path): a path expression that
/// selects `node` and nothing else, written with the `Q{uri}local` notation so that it needs no
/// namespace bindings.
///
/// A node whose root is not a document node is rooted at `Q{...}root()`, as the specification
/// requires.
///
/// # Examples
///
/// ```
/// use oxixml_fn::nodes::path;
/// use oxixml_infoset::{Tree, XdmNode};
///
/// let tree = Tree::parse_str("<a><b/><b x='1'/></a>")?;
/// assert_eq!(path(&tree.root()), "/");
///
/// let a = tree.document_element().expect("a document element");
/// assert_eq!(path(&a), "/Q{}a[1]");
///
/// let second = a.children()[1].clone();
/// assert_eq!(path(&second), "/Q{}a[1]/Q{}b[2]");
/// assert_eq!(path(&second.attributes()[0]), "/Q{}a[1]/Q{}b[2]/@x");
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[must_use]
pub fn path(node: &NodeRef) -> String {
    // The root of the tree is what `Q{…}root()` denotes, so it contributes no step of its own —
    // whichever node it is. In a tree with no document node the root is an element (or a
    // parentless attribute or text node), and `fn:path(<a b="c"/>/@b)` is therefore
    // `Q{…}root()/@b`, not `Q{…}root()/Q{}a[1]/@b` (F&O 3.1 §14.7.1; `path016`–`path019`).
    let root = node.root();
    let mut steps = Vec::new();
    let mut current = Some(node.clone());
    while let Some(candidate) = current {
        if candidate.node_kind() == NodeKind::Document || candidate == root {
            break;
        }
        steps.push(path_step(&candidate));
        current = candidate.parent();
    }
    steps.reverse();
    let rooted_at_document = root.node_kind() == NodeKind::Document;
    if steps.is_empty() {
        return if rooted_at_document {
            "/".to_owned()
        } else {
            format!("Q{{{}}}root()", oxixml_fn_namespace())
        };
    }
    if rooted_at_document {
        format!("/{}", steps.join("/"))
    } else {
        format!("Q{{{}}}root()/{}", oxixml_fn_namespace(), steps.join("/"))
    }
}

fn oxixml_fn_namespace() -> &'static str {
    "http://www.w3.org/2005/xpath-functions"
}

fn path_step(node: &NodeRef) -> String {
    let name = node.node_name();
    let namespace = name
        .as_ref()
        .and_then(|name| name.namespace())
        .unwrap_or_default();
    let local = name
        .as_ref()
        .map(|name| name.local_name().to_owned())
        .unwrap_or_default();
    match node.node_kind() {
        NodeKind::Element => {
            format!("Q{{{namespace}}}{local}[{}]", sibling_position(node))
        }
        NodeKind::Attribute => {
            if namespace.is_empty() {
                format!("@{local}")
            } else {
                format!("@Q{{{namespace}}}{local}")
            }
        }
        NodeKind::Namespace => format!("namespace::{local}"),
        NodeKind::Text => format!("text()[{}]", sibling_position(node)),
        NodeKind::Comment => format!("comment()[{}]", sibling_position(node)),
        NodeKind::ProcessingInstruction => {
            format!(
                "processing-instruction({local})[{}]",
                sibling_position(node)
            )
        }
        NodeKind::Document => String::new(),
    }
}

/// The one-based position of `node` among the siblings that a `fn:path` step would select.
fn sibling_position(node: &NodeRef) -> usize {
    let Some(parent) = node.parent() else {
        return 1;
    };
    let kind = node.node_kind();
    let name = node.node_name();
    parent
        .children()
        .into_iter()
        .filter(|sibling| sibling.node_kind() == kind && sibling.node_name() == name)
        .position(|sibling| sibling == *node)
        .map_or(1, |index| index + 1)
}

/// [`fn:innermost`](https://www.w3.org/TR/xpath-functions-31/#func-innermost): the nodes of
/// `sequence` that are not ancestors of any other node in it, in document order.
#[must_use]
pub fn innermost(nodes: &[NodeRef]) -> Vec<NodeRef> {
    let mut kept: Vec<NodeRef> = nodes
        .iter()
        .filter(|candidate| {
            !nodes
                .iter()
                .any(|other| other != *candidate && is_ancestor_of(candidate, other))
        })
        .cloned()
        .collect();
    sort_document_order(&mut kept);
    kept.dedup();
    kept
}

/// [`fn:outermost`](https://www.w3.org/TR/xpath-functions-31/#func-outermost): the nodes of
/// `sequence` that have no ancestor in it, in document order.
#[must_use]
pub fn outermost(nodes: &[NodeRef]) -> Vec<NodeRef> {
    let mut kept: Vec<NodeRef> = nodes
        .iter()
        .filter(|candidate| {
            !nodes
                .iter()
                .any(|other| other != *candidate && is_ancestor_of(other, candidate))
        })
        .cloned()
        .collect();
    sort_document_order(&mut kept);
    kept.dedup();
    kept
}

/// Splits an `fn:id` argument into whitespace-separated `xs:ID` tokens.
#[must_use]
pub fn id_tokens(values: &[String]) -> Vec<String> {
    values
        .iter()
        .flat_map(|value| value.split_whitespace())
        .map(str::to_owned)
        .collect()
}

/// [`fn:id`](https://www.w3.org/TR/xpath-functions-31/#func-id): the element nodes of `node`'s
/// tree whose `xs:ID` matches one of the supplied tokens, in document order.
///
/// # Errors
///
/// [`FnErrorCode::Fodc0001`] when `node` is not in a tree whose root is a document node.
///
/// # Examples
///
/// ```
/// use oxixml_fn::nodes::id;
/// use oxixml_infoset::{Tree, XdmNode};
///
/// let tree = Tree::parse_str("<a><b xml:id='x'/><c xml:id='y'/></a>")?;
/// let root = tree.document_element().expect("a document element");
///
/// let found = id(&["x y".to_owned()], &root)?;
/// assert_eq!(found.len(), 2);
/// assert!(id(&["z".to_owned()], &root)?.is_empty());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn id(values: &[String], node: &NodeRef) -> FnResult<Vec<NodeRef>> {
    let tokens = id_tokens(values);
    let root = require_document_root(node, "fn:id")?;
    let mut found: Vec<NodeRef> = descendant_or_self(&root)
        .into_iter()
        .filter(|candidate| candidate.node_kind() == NodeKind::Element)
        .filter(|element| element_has_id(element, &tokens))
        .collect();
    sort_document_order(&mut found);
    Ok(found)
}

/// [`fn:element-with-id`](https://www.w3.org/TR/xpath-functions-31/#func-element-with-id), which
/// for a tree without a DTD or schema behaves exactly like [`id`].
///
/// # Errors
///
/// See [`id`].
pub fn element_with_id(values: &[String], node: &NodeRef) -> FnResult<Vec<NodeRef>> {
    id(values, node)
}

/// [`fn:idref`](https://www.w3.org/TR/xpath-functions-31/#func-idref): the nodes of `node`'s tree
/// whose `xs:IDREF` or `xs:IDREFS` value contains one of the supplied tokens.
///
/// # Errors
///
/// [`FnErrorCode::Fodc0001`] when `node` is not in a tree whose root is a document node.
pub fn idref(values: &[String], node: &NodeRef) -> FnResult<Vec<NodeRef>> {
    let tokens = id_tokens(values);
    let root = require_document_root(node, "fn:idref")?;
    let mut found = Vec::new();
    for element in descendant_or_self(&root) {
        if element.node_kind() != NodeKind::Element {
            continue;
        }
        if element.is_idref() && references(&element.string_value(), &tokens) {
            found.push(element.clone());
        }
        for attribute in axis_nodes(&element, Axis::Attribute) {
            if attribute.is_idref() && references(&attribute.string_value(), &tokens) {
                found.push(attribute);
            }
        }
    }
    sort_document_order(&mut found);
    Ok(found)
}

fn element_has_id(element: &NodeRef, tokens: &[String]) -> bool {
    if element.is_id() && tokens.iter().any(|token| *token == element.string_value()) {
        return true;
    }
    element.attributes().iter().any(|attribute| {
        attribute.is_id()
            && tokens
                .iter()
                .any(|token| *token == attribute.string_value())
    })
}

fn references(value: &str, tokens: &[String]) -> bool {
    value
        .split_whitespace()
        .any(|reference| tokens.iter().any(|token| token == reference))
}

fn require_document_root(node: &NodeRef, what: &str) -> FnResult<NodeRef> {
    let root = node.root();
    if root.node_kind() == NodeKind::Document {
        Ok(root)
    } else {
        Err(FnError::new(
            FnErrorCode::Fodc0001,
            format!("{what} needs a node whose root is a document node"),
        ))
    }
}

/// [`fn:copy-of`](https://www.w3.org/TR/xslt-30/#func-copy-of) applied to a single node: a deep
/// copy, sharing no node with `node`'s own tree.
///
/// Every descendant is copied too, but `node`'s ancestors are not: a copied element becomes the
/// root of a brand new tree, exactly as evaluating `xsl:copy-of` with `copy-namespaces="yes"`
/// does. Compare [`snapshot`], whose copy keeps the path back to the root.
///
/// The caller maps a non-node item straight through unchanged rather than calling this — a
/// `copy-of`/`snapshot` argument is `item()*`, and only the node items need a fresh identity.
///
/// # Errors
///
/// [`FnErrorCode::Fodc0006`] when `node` is an [`NodeKind::Attribute`], [`NodeKind::Namespace`]
/// or [`NodeKind::Text`] node with no parent element supplying it — a node the copy of which
/// would itself have to be parentless. [`TreeBuilder`] — the general-purpose tree constructor
/// every copy in this crate goes through — always roots what it builds at a document node,
/// which XDM does not allow a text node to be a direct child of, and which an attribute or a
/// namespace node never has anyway; every other kind, and every node *nested inside* a larger
/// copy regardless of its own kind, copies without error.
///
/// # Examples
///
/// ```
/// use oxixml_fn::nodes::copy_of;
/// use oxixml_infoset::{NodeKind, Tree, XdmNode};
///
/// let tree = Tree::parse_str("<r><a x='1'><b/></a></r>")?;
/// let root = tree.document_element().expect("a document element");
/// let a = root.children()[0].clone();
/// let copy = copy_of(&a)?;
///
/// assert_ne!(copy, a, "a fresh identity");
/// // `a`'s own new document, not `r` — the ancestor is not carried over.
/// let parent = copy.parent().expect("the document node that roots the copy");
/// assert_eq!(parent.node_kind(), NodeKind::Document);
/// assert_ne!(parent, tree.root());
/// assert_eq!(copy.attributes()[0].string_value(), "1");
/// assert_eq!(copy.children().len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn copy_of(node: &NodeRef) -> FnResult<NodeRef> {
    if let Some(error) = standalone_copy_unsupported(node, false) {
        return Err(error);
    }
    let mut builder = TreeBuilder::new();
    copy_subtree(&mut builder, node)?;
    Ok(extract_copy(builder, node.node_kind())?)
}

/// [`fn:snapshot`](https://www.w3.org/TR/xslt-30/#func-snapshot) applied to a single node: like
/// [`copy_of`], but the copy also carries `node`'s ancestors up to and including the root — with
/// each ancestor's own attributes and in-scope namespaces, but *not* any of the ancestor's other
/// descendants — so that `root()` and the parent axis still work on the result the way they did
/// on `node` itself.
///
/// # Errors
///
/// As [`copy_of`].
///
/// # Examples
///
/// ```
/// use oxixml_fn::nodes::{local_name, snapshot};
/// use oxixml_infoset::{NodeKind, Tree, XdmNode};
///
/// let tree = Tree::parse_str("<a x='1'><b/><c><d/></c></a>")?;
/// let a = tree.document_element().expect("a document element");
/// let c = a.children()[1].clone();
/// let copy = snapshot(&c)?;
///
/// // The ancestor chain survives, carrying the ancestor's own attributes …
/// let copied_parent = copy.parent().expect("the ancestor path was kept");
/// assert_eq!(local_name(&copied_parent), "a");
/// assert_eq!(copied_parent.attributes()[0].string_value(), "1");
/// assert_eq!(copy.root().node_kind(), NodeKind::Document);
/// // … but not the ancestor's other children (`b` is not among them).
/// assert_eq!(copied_parent.children().len(), 1);
/// // `c`'s own subtree, by contrast, is copied in full.
/// assert_eq!(copy.children().len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn snapshot(node: &NodeRef) -> FnResult<NodeRef> {
    if let Some(error) = standalone_copy_unsupported(node, true) {
        return Err(error);
    }
    let mut chain = vec![node.clone()];
    let mut current = node.parent();
    while let Some(ancestor) = current {
        current = ancestor.parent();
        chain.push(ancestor);
    }
    chain.reverse(); // root-first, `node` last.
    // Every ancestor written by `copy_ancestor_chain` — every `Element` in `chain` before
    // `node`, a leading `Document` contributes no explicit level of its own — becomes one level
    // of nesting under `TreeBuilder`'s own implicit document; `node` itself is one level deeper
    // still, unless it *is* the document (which never has ancestors, and is `TreeBuilder`'s
    // implicit root already).
    let element_ancestors = chain[..chain.len() - 1]
        .iter()
        .filter(|ancestor| ancestor.node_kind() == NodeKind::Element)
        .count();
    let descents = element_ancestors + usize::from(node.node_kind() != NodeKind::Document);
    let mut builder = TreeBuilder::new();
    copy_ancestor_chain(&mut builder, &chain)?;
    let tree = builder.build()?;
    let mut cursor = tree.root();
    for _ in 0..descents {
        cursor = cursor.children().into_iter().next().ok_or_else(|| {
            XdmError::new(
                oxixml_infoset::ErrorCode::Fodc0006,
                "the snapshot copy came out shallower than the original ancestor path",
            )
        })?;
    }
    Ok(cursor)
}

/// Whether `copy_of`/`snapshot` can build a copy of `node` at all, given that
/// [`TreeBuilder`] always roots what it builds at a document node.
///
/// An [`NodeKind::Attribute`] or [`NodeKind::Namespace`] copy would have to be parentless —
/// neither kind can be a document's or an element's child — and `TreeBuilder` has no way to
/// build a node with no parent whatsoever. A [`NodeKind::Text`] copy needs *some* element to be
/// its parent, since XDM does not allow a text node to be a direct child of a document node
/// either: `snapshot` (`carries_ancestor = true`) supplies one whenever `node` itself has a
/// parent to carry over, but `copy_of` never carries the original parent over, so a text node's
/// copy is unsupported there regardless.
fn standalone_copy_unsupported(node: &NodeRef, carries_ancestor: bool) -> Option<FnError> {
    let blocked = match node.node_kind() {
        NodeKind::Attribute | NodeKind::Namespace => true,
        NodeKind::Text => !(carries_ancestor && node.parent().is_some()),
        _ => false,
    };
    blocked.then(|| {
        FnError::new(
            FnErrorCode::Fodc0006,
            format!(
                "this processor cannot build a parentless copy of a {} node: fn:copy-of and \
                 fn:snapshot need a node whose copy can be given a document or element parent",
                node.node_kind()
            ),
        )
    })
}

/// Writes a deep copy of `node` — attributes, in-scope namespaces (`xml` aside, which every
/// tree has implicitly) and children, recursively — into whatever `builder` currently has open.
fn copy_subtree(builder: &mut TreeBuilder, node: &NodeRef) -> Result<(), XdmError> {
    match node.node_kind() {
        NodeKind::Document => {
            for child in node.children() {
                copy_subtree(builder, &child)?;
            }
        }
        NodeKind::Element => {
            open_element_shell(builder, node)?;
            for child in node.children() {
                copy_subtree(builder, &child)?;
            }
            builder.end_element()?;
        }
        NodeKind::Text => {
            builder.text(node.string_value())?;
        }
        NodeKind::Comment => {
            builder.comment(node.string_value())?;
        }
        NodeKind::ProcessingInstruction => {
            builder.processing_instruction(pi_target(node), node.string_value())?;
        }
        // Neither kind can be a document's or an element's child; `copy_of`/`snapshot` handle
        // them — the only place either can be the argument itself — before calling here.
        NodeKind::Attribute | NodeKind::Namespace => {}
    }
    Ok(())
}

/// Writes the root-to-`node` path `chain` describes (outermost first, `node` itself last) into
/// `builder`: every ancestor element is opened with its own attributes and namespaces but only
/// the next step of the path as a child, and the last element of `chain` gets its full subtree.
fn copy_ancestor_chain(builder: &mut TreeBuilder, chain: &[NodeRef]) -> Result<(), XdmError> {
    let [here, rest @ ..] = chain else {
        return Ok(());
    };
    match here.node_kind() {
        // A document node has no parent, so it can only ever be `chain`'s first entry — either
        // with more of the path still ahead (the ordinary case) or, when `node` itself is the
        // document being snapshotted, as the sole entry: `rest` is empty and there is no
        // "shell" to open, only the document's own children to copy in full.
        NodeKind::Document if rest.is_empty() => {
            for child in here.children() {
                copy_subtree(builder, &child)?;
            }
        }
        NodeKind::Document => copy_ancestor_chain(builder, rest)?,
        NodeKind::Element => {
            open_element_shell(builder, here)?;
            if rest.is_empty() {
                for child in here.children() {
                    copy_subtree(builder, &child)?;
                }
            } else {
                copy_ancestor_chain(builder, rest)?;
            }
            builder.end_element()?;
        }
        // Only a document node or an element node can have children, so every other kind can
        // only be the last (and first) element of the chain — `node` itself, with no ancestors.
        _ => copy_subtree(builder, here)?,
    }
    Ok(())
}

/// Opens a copy of element `node` — name, in-scope namespaces and attributes — leaving it open
/// for the caller to add children and then close it.
fn open_element_shell(builder: &mut TreeBuilder, node: &NodeRef) -> Result<(), XdmError> {
    let name = node
        .node_name()
        .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
    builder.start_element(name)?;
    for namespace in node.namespaces() {
        let prefix = namespace
            .node_name()
            .map(|name| name.local_name().to_owned());
        if prefix.as_deref() == Some("xml") {
            // Every tree `TreeBuilder` produces already binds `xml` implicitly.
            continue;
        }
        builder.declare_namespace(prefix.as_deref(), &namespace.string_value())?;
    }
    for attribute in node.attributes() {
        let name = attribute
            .node_name()
            .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
        builder.attribute(name, attribute.string_value())?;
    }
    Ok(())
}

fn pi_target(node: &NodeRef) -> String {
    node.node_name()
        .map(|name| name.local_name().to_owned())
        .unwrap_or_default()
}

/// Materializes `builder` and picks out the node that corresponds to what was copied: the
/// document node itself for a document, the document element for an element, or the sole
/// top-level child for anything else (text, comment or processing instruction).
fn extract_copy(builder: TreeBuilder, kind: NodeKind) -> Result<NodeRef, XdmError> {
    let tree = builder.build()?;
    match kind {
        NodeKind::Document => Ok(tree.root()),
        NodeKind::Element => tree.document_element().ok_or_else(|| {
            XdmError::new(
                oxixml_infoset::ErrorCode::Fodc0006,
                "the copy has no document element",
            )
        }),
        // `copy_of`/`snapshot` reject a standalone attribute or namespace before ever building,
        // so in practice only `Text`, `Comment` and `ProcessingInstruction` reach this arm; it
        // is written to degrade to the same "no node was written" error rather than panic if
        // that ever stops being true.
        NodeKind::Attribute
        | NodeKind::Namespace
        | NodeKind::Text
        | NodeKind::Comment
        | NodeKind::ProcessingInstruction => {
            tree.root().children().into_iter().next().ok_or_else(|| {
                XdmError::new(
                    oxixml_infoset::ErrorCode::Fodc0006,
                    "the copy produced no node",
                )
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::Tree;

    #[test]
    fn naming_functions() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<p:a xmlns:p='urn:p'><b c='1'/></p:a>")?;
        let root = tree.document_element().ok_or("no root")?;
        assert_eq!(name(&root), "p:a");
        assert_eq!(local_name(&root), "a");
        assert_eq!(namespace_uri(&root), "urn:p");

        let b = root.children().first().cloned().ok_or("no child")?;
        assert_eq!(name(&b), "b");
        assert_eq!(namespace_uri(&b), "");

        assert_eq!(name(&tree.root()), "");
        assert_eq!(local_name(&tree.root()), "");
        assert_eq!(namespace_uri(&tree.root()), "");
        Ok(())
    }

    #[test]
    fn root_and_has_children() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a><b/></a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let b = a.children().first().cloned().ok_or("no child")?;
        assert_eq!(root(&b), tree.root());
        assert!(has_children(&a));
        assert!(!has_children(&b));
        Ok(())
    }

    #[test]
    fn lang_examples_from_the_specification() -> Result<(), Box<dyn std::error::Error>> {
        let tree =
            Tree::parse_str("<a xml:lang='en'><b/><c xml:lang='en-GB'/><d xml:lang='fr'/></a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let children = a.children();
        assert!(lang("en", &a));
        assert!(lang("EN", &a));
        assert!(lang("en", &children[0]));
        assert!(lang("en", &children[1]));
        assert!(!lang("en-US", &children[1]));
        assert!(!lang("en", &children[2]));

        let plain = Tree::parse_str("<a/>")?;
        assert!(!lang("en", &plain.document_element().ok_or("no root")?));
        Ok(())
    }

    #[test]
    fn generate_id_is_stable_and_unique() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a><b/><c/></a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let children = a.children();
        assert_eq!(generate_id(&a), generate_id(&a));
        assert_ne!(generate_id(&children[0]), generate_id(&children[1]));

        let other = Tree::parse_str("<a><b/><c/></a>")?;
        assert_ne!(
            generate_id(&a),
            generate_id(&other.document_element().ok_or("no root")?)
        );
        Ok(())
    }

    #[test]
    fn id_finds_elements_by_xml_id() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a><b xml:id='x'/><c xml:id='y'/></a>")?;
        let root = tree.document_element().ok_or("no root")?;
        let found = id(&["x y".to_owned()], &root)?;
        assert_eq!(found.len(), 2);
        assert_eq!(local_name(&found[0]), "b");
        assert_eq!(local_name(&found[1]), "c");
        assert!(id(&["z".to_owned()], &root)?.is_empty());
        assert_eq!(element_with_id(&["x".to_owned()], &root)?.len(), 1);
        Ok(())
    }

    #[test]
    fn id_tokens_split_on_whitespace() {
        assert_eq!(
            id_tokens(&["a  b".to_owned(), "\tc\n".to_owned()]),
            vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
        );
    }

    #[test]
    fn path_names_a_node_uniquely() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a xmlns:p='urn:p'><b/><b x='1'/><!-- c -->text</a>")?;
        assert_eq!(path(&tree.root()), "/");

        let a = tree.document_element().ok_or("no root")?;
        assert_eq!(path(&a), "/Q{}a[1]");

        let children = a.children();
        assert_eq!(path(&children[0]), "/Q{}a[1]/Q{}b[1]");
        assert_eq!(path(&children[1]), "/Q{}a[1]/Q{}b[2]");
        assert_eq!(path(&children[2]), "/Q{}a[1]/comment()[1]");
        assert_eq!(path(&children[3]), "/Q{}a[1]/text()[1]");
        assert_eq!(path(&children[1].attributes()[0]), "/Q{}a[1]/Q{}b[2]/@x");
        Ok(())
    }

    #[test]
    fn innermost_and_outermost() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a><b><c/></b></a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let b = a.children().first().cloned().ok_or("no child")?;
        let c = b.children().first().cloned().ok_or("no grandchild")?;
        let all = [a.clone(), b.clone(), c.clone()];

        assert_eq!(innermost(&all), vec![c.clone()]);
        assert_eq!(outermost(&all), vec![a.clone()]);
        assert_eq!(innermost(&[b.clone(), c.clone()]), vec![c]);
        assert_eq!(outermost(&[a.clone(), b]), vec![a]);
        assert!(innermost(&[]).is_empty());
        Ok(())
    }

    #[test]
    fn idref_needs_annotated_nodes() -> Result<(), Box<dyn std::error::Error>> {
        // Without a DTD or schema no attribute is an IDREF, so the result is empty rather than
        // an error.
        let tree = Tree::parse_str("<a><b ref='x'/></a>")?;
        let root = tree.document_element().ok_or("no root")?;
        assert!(idref(&["x".to_owned()], &root)?.is_empty());
        Ok(())
    }

    #[test]
    fn copy_of_a_document_copies_the_whole_tree() -> Result<(), Box<dyn std::error::Error>> {
        // unparsed-entity-uri-07/08 (shape): `copy-of(.)` at the top level of a `match="/"`
        // template, where `.` is the document node.
        let tree = Tree::parse_str("<!--top--><a x='1'><b/>text</a>")?;
        let copy = copy_of(&tree.root())?;
        assert_eq!(copy.node_kind(), NodeKind::Document);
        assert_ne!(copy, tree.root());
        let copied_a = copy
            .children()
            .into_iter()
            .find(|child| child.node_kind() == NodeKind::Element)
            .ok_or("copy kept the document element")?;
        assert_eq!(local_name(&copied_a), "a");
        assert_eq!(copied_a.attributes()[0].string_value(), "1");
        assert_eq!(copied_a.children().len(), 2, "the element and the text");
        assert_eq!(copy.children().len(), 2, "the comment and the element");
        Ok(())
    }

    #[test]
    fn copy_of_comments_and_processing_instructions() -> Result<(), Box<dyn std::error::Error>> {
        // Unlike a text node (below), a comment or a processing instruction is a legal direct
        // child of a document node, so `copy_of` can place its copy there with no wrapping
        // element — no ancestor is needed either way.
        let tree = Tree::parse_str("<a><!--c--><?pi data?></a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let children = a.children();

        let comment = copy_of(&children[0])?;
        assert_eq!(comment.node_kind(), NodeKind::Comment);
        assert_eq!(comment.string_value(), "c");

        let pi = copy_of(&children[1])?;
        assert_eq!(pi.node_kind(), NodeKind::ProcessingInstruction);
        assert_eq!(local_name(&pi), "pi");
        assert_eq!(pi.string_value(), "data");
        Ok(())
    }

    #[test]
    fn copy_of_a_text_node_is_unsupported_even_though_it_has_a_parent()
    -> Result<(), Box<dyn std::error::Error>> {
        // `copy_of` never carries the original parent over, and XDM does not allow a text node
        // to be a direct child of a document node — so even a text node that has a parent in
        // the source tree cannot be placed anywhere in `copy_of`'s own (parent-less) output.
        let tree = Tree::parse_str("<a>text</a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let text = a.children()[0].clone();
        assert!(text.parent().is_some());
        let error = copy_of(&text).expect_err("a bare copy of a text node is unsupported");
        assert!(error.is(FnErrorCode::Fodc0006));
        Ok(())
    }

    #[test]
    fn snapshot_of_a_text_node_keeps_it_under_its_copied_parent()
    -> Result<(), Box<dyn std::error::Error>> {
        // Unlike `copy_of`, `snapshot` carries the ancestor over, so a text node *with* a
        // parent copies successfully — nested under the copy of that parent.
        let tree = Tree::parse_str("<a x='1'>text</a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let text = a.children()[0].clone();

        let copy = snapshot(&text)?;
        assert_eq!(copy.node_kind(), NodeKind::Text);
        assert_eq!(copy.string_value(), "text");
        let parent = copy.parent().ok_or("the text's ancestor was kept")?;
        assert_eq!(local_name(&parent), "a");
        assert_eq!(parent.attributes()[0].string_value(), "1");
        Ok(())
    }

    #[test]
    fn copy_of_carries_inherited_namespaces_but_not_the_ancestor()
    -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<r xmlns:p='urn:p'><a><p:b/></a></r>")?;
        let root = tree.document_element().ok_or("no root")?;
        let a = root.children()[0].clone();
        let copy = copy_of(&a)?;
        assert_eq!(copy.children().len(), 1);
        // `p` was declared on `r`, an ancestor `copy_of` does not carry over — but the binding
        // must still resolve on the copy, since a namespace node reports the full in-scope set.
        assert_eq!(name(&copy.children()[0]), "p:b");
        assert_eq!(namespace_uri(&copy.children()[0]), "urn:p");
        Ok(())
    }

    #[test]
    fn copy_of_rejects_a_standalone_attribute_or_namespace()
    -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a x='1'/>")?;
        let root = tree.document_element().ok_or("no root")?;
        let attribute = root.attributes()[0].clone();
        let error = copy_of(&attribute).expect_err("a standalone attribute is not copyable");
        assert!(error.is(FnErrorCode::Fodc0006));
        Ok(())
    }

    #[test]
    fn snapshot_of_the_document_node_matches_copy_of() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a><b/></a>")?;
        let copy = snapshot(&tree.root())?;
        assert_eq!(copy.node_kind(), NodeKind::Document);
        let document_element = copy
            .children()
            .into_iter()
            .find(|child| child.node_kind() == NodeKind::Element)
            .ok_or("no root")?;
        assert_eq!(local_name(&document_element), "a");
        Ok(())
    }

    #[test]
    fn snapshot_keeps_the_ancestor_path_and_its_attributes_but_not_its_siblings()
    -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a x='1'><b/><c><d/><e/></c></a>")?;
        let root = tree.document_element().ok_or("no root")?;
        let c = root.children()[1].clone();
        let d = c.children()[0].clone();

        let copy = snapshot(&d)?;
        assert_eq!(copy.node_kind(), NodeKind::Element);
        assert_eq!(local_name(&copy), "d");
        assert_ne!(copy, d, "a fresh identity, same as copy_of");

        let copied_c = copy.parent().ok_or("d's ancestor c was kept")?;
        assert_eq!(local_name(&copied_c), "c");
        assert_eq!(
            copied_c.children().len(),
            1,
            "e, c's other child, is excluded"
        );

        let copied_a = copied_c.parent().ok_or("c's ancestor a was kept")?;
        assert_eq!(local_name(&copied_a), "a");
        assert_eq!(
            copied_a.attributes()[0].string_value(),
            "1",
            "a's attributes are kept"
        );
        assert_eq!(
            copied_a.children().len(),
            1,
            "b, a's other child, is excluded"
        );

        assert_eq!(
            copy.root(),
            copied_a.root(),
            "root() reaches the same copied document"
        );
        assert_eq!(copy.root().node_kind(), NodeKind::Document);
        Ok(())
    }

    #[test]
    fn snapshot_of_a_root_element_needs_no_ancestor_wrapping()
    -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a x='1'><b/></a>")?;
        let a = tree.document_element().ok_or("no root")?;
        let copy = snapshot(&a)?;
        assert_eq!(local_name(&copy), "a");
        assert_eq!(copy.attributes()[0].string_value(), "1");
        assert_eq!(copy.children().len(), 1);
        let wrapping_document = copy.parent().ok_or("the implicit document root")?;
        assert_eq!(wrapping_document.node_kind(), NodeKind::Document);
        Ok(())
    }

    /// `Q{…}root()` denotes the root of the tree, so the root contributes no step of its own.
    #[test]
    fn a_path_is_relative_to_the_root_node() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a b='c'><d/><d/></a>")?;
        // Rooted at a document node, the document element is still a step.
        let root = tree.document_element().ok_or("no document element")?;
        assert_eq!(path(&root), "/Q{}a[1]");
        let second = root.children().get(1).cloned().ok_or("no second child")?;
        assert_eq!(path(&second), "/Q{}a[1]/Q{}d[2]");
        assert_eq!(path(&tree.root()), "/");
        Ok(())
    }
}
