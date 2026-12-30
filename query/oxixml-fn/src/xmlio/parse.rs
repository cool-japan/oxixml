//! [`fn:parse-xml`](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml) and
//! [`fn:parse-xml-fragment`](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml-fragment).
//!
//! `fn:parse-xml` is [`oxixml_infoset::Tree::parse_str_with`] behind a small [`XdmStore`],
//! `ParsedDocument`, that hides the tree's *document* URI: the result carries the static base URI
//! of the call but was never retrieved from a URI of its own. The fragment form needs more: an
//! *external general parsed entity* may contain several top-level elements, text, comments and
//! processing instructions, which is a shape the in-memory `Tree` builder rejects because it
//! enforces the one-document-element rule. The fragment is therefore parsed inside a synthetic
//! wrapper element, which `FragmentStore` then presents as a document node.
//!
//! # External entities
//!
//! [F&O 3.1 §14.7.1](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml) leaves it
//! implementation-defined whether `fn:parse-xml` retrieves what the text it is given refers to:
//! the external subset of its document type declaration and its external entities. Whoever wrote
//! the text chooses the addresses, and that is seldom whoever wrote the query, so nothing here
//! opens any. [`parse_xml_with_resolver`] asks the resolver of the host and [`parse_xml`] has none
//! to ask; a reference to an external entity then is `FODC0006`. The text of a fragment has no
//! document type declaration and so cannot refer to anything.

use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_infoset::memory;
use oxixml_infoset::{
    DocumentOrderKey, ExpandedName, ExternalEntityResolver, NodeId, NodeKind, NodeRef,
    ParseOptions, Sequence, Tree, XdmError, XdmStore,
};
use std::sync::Arc;

/// [`fn:parse-xml`](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml): parses a string
/// as a well-formed XML document and returns its document node.
///
/// `base_uri` is the static base URI of the calling expression, which
/// [F&O 3.1 §14.7.1](https://www.w3.org/TR/xpath-functions-31/#func-parse-xml) makes the *base*
/// URI of the result — so that a relative URI written inside the parsed text resolves the way one
/// written in the calling expression would. The result's `document-uri` property stays **absent**:
/// the document was constructed from a string rather than retrieved from a URI.
///
/// Nothing the text refers to is read: neither an external entity nor the external subset of its
/// document type declaration. [`parse_xml_with_resolver`] is for a host that can say what may be.
///
/// # Errors
///
/// [`FnErrorCode::Fodc0006`] when the string is not a well-formed document or refers to an
/// external entity, and [`FnErrorCode::Fodc0007`] when `base_uri` is not an absolute URI.
///
/// # Examples
///
/// ```
/// use oxixml_fn::xmlio::parse_xml;
/// use oxixml_infoset::{NodeKind, XdmNode};
///
/// let document = parse_xml("<a><b>text</b></a>", None)?;
/// assert_eq!(document.node_kind(), NodeKind::Document);
/// assert_eq!(document.string_value(), "text");
/// assert!(parse_xml("<a>", None).is_err());
///
/// // The base URI is the caller's; the document URI is absent.
/// let document = parse_xml("<a/>", Some("http://example.com/query.xq"))?;
/// assert_eq!(document.base_uri().as_deref(), Some("http://example.com/query.xq"));
/// assert_eq!(document.document_uri(), None);
/// # Ok::<(), oxixml_fn::FnError>(())
/// ```
pub fn parse_xml(xml: &str, base_uri: Option<&str>) -> FnResult<NodeRef> {
    parse(xml, base_uri, None)
}

/// [`parse_xml`] for a host that has something to say about what the text refers to.
///
/// `resolver` is asked for the external subset of the document type declaration, for the external
/// parameter entities and for each external general entity that the text refers to. What it
/// declines, or refuses, is not read; for a general entity that makes the text an error, since its
/// content would be missing.
///
/// # Errors
///
/// As [`parse_xml`], and [`FnErrorCode::Fodc0006`] when the resolver fails.
///
/// # Examples
///
/// ```
/// use oxixml_fn::xmlio::{parse_xml, parse_xml_with_resolver};
/// use oxixml_infoset::{ExternalEntity, ExternalEntityError, ExternalEntityResolver, XdmNode};
///
/// struct Greeting;
/// impl ExternalEntityResolver for Greeting {
///     fn resolve(
///         &mut self,
///         entity: &ExternalEntity<'_>,
///     ) -> Result<Option<String>, ExternalEntityError> {
///         Ok((entity.location() == "urn:greeting").then(|| "hello".to_owned()))
///     }
/// }
///
/// let text = r#"<!DOCTYPE a [<!ENTITY g SYSTEM "urn:greeting">]><a>&g;</a>"#;
/// let document = parse_xml_with_resolver(text, None, &mut Greeting)?;
/// assert_eq!(document.string_value(), "hello");
/// assert!(parse_xml(text, None).is_err());
/// # Ok::<(), oxixml_fn::FnError>(())
/// ```
pub fn parse_xml_with_resolver(
    xml: &str,
    base_uri: Option<&str>,
    resolver: &mut dyn ExternalEntityResolver,
) -> FnResult<NodeRef> {
    parse(xml, base_uri, Some(resolver))
}

fn parse(
    xml: &str,
    base_uri: Option<&str>,
    resolver: Option<&mut dyn ExternalEntityResolver>,
) -> FnResult<NodeRef> {
    let mut options = ParseOptions::default().counted(true);
    if let Some(base_uri) = base_uri {
        if !crate::strings::uri::is_absolute_uri(base_uri) {
            return Err(FnError::new(
                FnErrorCode::Fodc0007,
                format!("`{base_uri}` is not a valid absolute URI"),
            ));
        }
        // The tree builder seeds the base URI of every node from the document URI, which is the
        // only way to give the whole tree a base URI to resolve `xml:base` against; the store
        // built around it then hides the document URI again.
        options = options.document_uri(base_uri);
    }
    let parsed = match resolver {
        Some(resolver) => {
            Tree::parse_str_with_resolver(xml, options.read_external_subset(true), resolver)
        }
        None => Tree::parse_str_with(xml, options),
    };
    memory::check()?;
    let tree = parsed.map_err(|error| {
        FnError::new(
            FnErrorCode::Fodc0006,
            format!("fn:parse-xml: {}", error.message()),
        )
    })?;
    Ok(ParsedDocument::wrap(&tree))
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
    if let Some(base_uri) = base_uri
        && !crate::strings::uri::is_absolute_uri(base_uri)
    {
        return Err(FnError::new(
            FnErrorCode::Fodc0007,
            format!("`{base_uri}` is not a valid absolute URI"),
        ));
    }
    let wrapped = format!(
        "<{WRAPPER}>{}</{WRAPPER}>",
        without_text_declaration(fragment)?
    );
    let mut options = ParseOptions::default().counted(true);
    if let Some(base_uri) = base_uri {
        options = options.document_uri(base_uri);
    }
    let parsed = Tree::parse_str_with(&wrapped, options);
    memory::check()?;
    let tree = parsed.map_err(|error| {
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
    // whitespace XML allows on either side of the equals sign — the four characters of the `S`
    // production and no others, so a name run together with the one before it by any other
    // character is not the name the declaration needs.
    let body = &rest[..end];
    let segments: Vec<&str> = body.split('=').collect();
    let mut pseudo_attributes =
        segments[..segments.len().saturating_sub(1)]
            .iter()
            .map(|segment| {
                segment
                    .split([' ', '\t', '\r', '\n'])
                    .rfind(|word| !word.is_empty())
                    .unwrap_or_default()
            });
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
/// result, because the wrapper is seen as a document node.
const WRAPPER: &str = "oxixml-parse-xml-fragment";

/// A parsed document seen without its document URI.
///
/// [XDM 3.1 §6.1.2](https://www.w3.org/TR/xpath-datamodel-31/#DocumentNodeAccessors) gives a document node
/// two independent URI properties: `base-uri`, which relative URIs inside the document resolve
/// against, and `document-uri`, which is the URI the document was *retrieved* from and which
/// `fn:doc($uri)` must round-trip. `fn:parse-xml` sets the first and leaves the second absent
/// (QT3 `parse-xml-007` and `parse-xml-011` pin the pair), but the tree builder has a single
/// document URI that seeds both. This store is that tree with one accessor overridden, so no node
/// is copied and every other property — including document order, on which node identity and the
/// `is` operator rest — is the parsed tree's own.
#[derive(Debug)]
struct ParsedDocument {
    tree: Arc<dyn XdmStore>,
}

impl ParsedDocument {
    /// The root of `tree`, seen through a store that reports no document URI.
    fn wrap(tree: &Tree) -> NodeRef {
        let root = tree.root();
        let store = Self {
            tree: Arc::clone(root.store()),
        };
        NodeRef::new(Arc::new(store), root.id())
    }
}

impl XdmStore for ParsedDocument {
    fn node_kind(&self, node: NodeId) -> NodeKind {
        self.tree.node_kind(node)
    }

    fn node_name(&self, node: NodeId) -> Option<ExpandedName> {
        self.tree.node_name(node)
    }

    fn string_value(&self, node: NodeId) -> String {
        self.tree.string_value(node)
    }

    fn typed_value(&self, node: NodeId) -> Result<Sequence, XdmError> {
        self.tree.typed_value(node)
    }

    fn type_name(&self, node: NodeId) -> Option<ExpandedName> {
        self.tree.type_name(node)
    }

    fn nilled(&self, node: NodeId) -> Option<bool> {
        self.tree.nilled(node)
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.tree.parent(node)
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.tree.children(node)
    }

    fn attributes(&self, node: NodeId) -> Vec<NodeId> {
        self.tree.attributes(node)
    }

    fn namespaces(&self, node: NodeId) -> Vec<NodeId> {
        self.tree.namespaces(node)
    }

    fn base_uri(&self, node: NodeId) -> Option<String> {
        self.tree.base_uri(node)
    }

    fn document_uri(&self, _node: NodeId) -> Option<String> {
        // The whole point of the wrapper: fn:parse-xml builds a document, it does not retrieve
        // one, so the document-uri property is absent however the base URI was seeded.
        None
    }

    fn document_order_key(&self, node: NodeId) -> DocumentOrderKey {
        self.tree.document_order_key(node)
    }

    fn is_id(&self, node: NodeId) -> bool {
        self.tree.is_id(node)
    }

    fn is_idref(&self, node: NodeId) -> bool {
        self.tree.is_idref(node)
    }

    fn root(&self, node: NodeId) -> NodeId {
        self.tree.root(node)
    }
}

/// The parsed wrapper element of a fragment, seen as the document node the fragment belongs to.
///
/// The nodes are those of the tree that was parsed. Only what is different about a document node
/// is answered here: it has no name, no attributes, no namespaces and no parent, and is the root.
#[derive(Debug)]
struct FragmentStore {
    tree: Arc<dyn XdmStore>,
    document: NodeId,
    base_uri: Option<String>,
}

impl FragmentStore {
    /// The document node whose children are those of `wrapper`.
    fn reroot(wrapper: &NodeRef, base_uri: Option<&str>) -> NodeRef {
        let store = Self {
            tree: Arc::clone(wrapper.store()),
            document: wrapper.id(),
            base_uri: base_uri.map(str::to_owned),
        };
        NodeRef::new(Arc::new(store), wrapper.id())
    }

    /// `answer` for a node of the fragment, and `None` for the document node.
    fn below<R>(&self, node: NodeId, answer: impl FnOnce(&dyn XdmStore) -> Option<R>) -> Option<R> {
        (node != self.document)
            .then(|| answer(&*self.tree))
            .flatten()
    }
}

impl XdmStore for FragmentStore {
    fn node_kind(&self, node: NodeId) -> NodeKind {
        self.below(node, |tree| Some(tree.node_kind(node)))
            .unwrap_or(NodeKind::Document)
    }

    fn node_name(&self, node: NodeId) -> Option<ExpandedName> {
        self.below(node, |tree| tree.node_name(node))
    }

    fn string_value(&self, node: NodeId) -> String {
        self.tree.string_value(node)
    }

    fn typed_value(&self, node: NodeId) -> Result<Sequence, XdmError> {
        self.tree.typed_value(node)
    }

    fn type_name(&self, node: NodeId) -> Option<ExpandedName> {
        self.below(node, |tree| tree.type_name(node))
    }

    fn nilled(&self, node: NodeId) -> Option<bool> {
        self.below(node, |tree| tree.nilled(node))
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.below(node, |tree| tree.parent(node))
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.tree.children(node)
    }

    fn attributes(&self, node: NodeId) -> Vec<NodeId> {
        self.below(node, |tree| Some(tree.attributes(node)))
            .unwrap_or_default()
    }

    fn namespaces(&self, node: NodeId) -> Vec<NodeId> {
        self.below(node, |tree| Some(tree.namespaces(node)))
            .unwrap_or_default()
    }

    fn base_uri(&self, node: NodeId) -> Option<String> {
        match node == self.document {
            true => self.base_uri.clone(),
            false => self.tree.base_uri(node),
        }
    }

    fn document_uri(&self, _node: NodeId) -> Option<String> {
        // fn:parse-xml-fragment leaves the document-uri property absent.
        None
    }

    fn document_order_key(&self, node: NodeId) -> DocumentOrderKey {
        self.tree.document_order_key(node)
    }

    fn is_id(&self, node: NodeId) -> bool {
        self.tree.is_id(node)
    }

    fn is_idref(&self, node: NodeId) -> bool {
        self.tree.is_idref(node)
    }

    fn root(&self, _node: NodeId) -> NodeId {
        self.document
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::{Axis, XdmNode, axis_nodes};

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
        // XML separates the parts of a declaration with the `S` production and nothing else, so a
        // no-break space between them does not make two pseudo-attributes out of one.
        assert!(
            parse_xml_fragment("<?xml version='1.0'\u{a0}encoding='utf-8'?><a/>", None).is_err(),
            "only XML white space separates the parts of a text declaration"
        );
        Ok(())
    }

    #[test]
    fn parse_xml_returns_a_document_node() -> FnResult<()> {
        let document = parse_xml("<a><b>text</b></a>", None)?;
        assert_eq!(document.node_kind(), NodeKind::Document);
        assert_eq!(document.string_value(), "text");
        assert_eq!(document.parent(), None);
        let children = document.children();
        let [element] = children.as_slice() else {
            return Err(FnError::new(
                FnErrorCode::Fodc0006,
                "a document has one document element",
            ));
        };
        assert_eq!(element.node_kind(), NodeKind::Element);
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
        let document = parse_xml("<a/>", Some("http://example.com/doc.xml"))?;
        assert_eq!(
            document.base_uri().as_deref(),
            Some("http://example.com/doc.xml")
        );
        Ok(())
    }

    /// F&O 3.1 §14.7.1 gives the result the static base URI of the call and leaves its
    /// `document-uri` absent — the two properties the QT3 pair `parse-xml-007` (`base-uri(…) eq
    /// static-base-uri()`) and `parse-xml-011` (`document-uri(…)` is empty) pin against each
    /// other, so that neither can be satisfied by dropping the other.
    #[test]
    fn parse_xml_has_a_base_uri_but_no_document_uri() -> FnResult<()> {
        let document = parse_xml("<a>foo</a>", Some("http://example.com/query.xq"))?;
        assert_eq!(
            document.base_uri().as_deref(),
            Some("http://example.com/query.xq"),
            "the base URI is the static base URI of the call"
        );
        assert_eq!(
            document.document_uri(),
            None,
            "the document was built from a string, not retrieved from a URI"
        );
        // Every node of the result agrees, and navigation stays inside the wrapper.
        let children = document.children();
        let [element] = children.as_slice() else {
            return Err(FnError::new(
                FnErrorCode::Fodc0006,
                "a document has one document element",
            ));
        };
        assert_eq!(
            element.base_uri().as_deref(),
            Some("http://example.com/query.xq")
        );
        assert_eq!(element.document_uri(), None);
        assert_eq!(element.root(), document);
        assert_eq!(element.parent().as_ref(), Some(&document));

        // The document-uri stays absent when there is no base URI to seed it with either.
        assert_eq!(parse_xml("<a/>", None)?.document_uri(), None);
        Ok(())
    }

    /// An `xml:base` inside the parsed text resolves against the static base URI, which is what
    /// the base URI has to be seeded through the tree for.
    #[test]
    fn parse_xml_resolves_xml_base_against_the_static_base_uri() -> FnResult<()> {
        let document = parse_xml(
            r#"<a xml:base="sub/"><b/></a>"#,
            Some("http://example.com/here/query.xq"),
        )?;
        let children = document.children();
        let [element] = children.as_slice() else {
            return Err(FnError::new(
                FnErrorCode::Fodc0006,
                "a document has one document element",
            ));
        };
        assert_eq!(
            element.base_uri().as_deref(),
            Some("http://example.com/here/sub/")
        );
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

    /// XDM 3.1 §6.1: a document node has no name, no parent and no attributes, and is the root of
    /// the nodes below it. An element knows its own text and no copy of it is kept.
    #[test]
    fn the_nodes_of_a_fragment_are_below_a_document_node() -> FnResult<()> {
        let document = parse_xml_fragment("<a xml:id='i'>x<b>y</b></a>z", Some("urn:base:"))?;
        assert_eq!(document.node_name(), None);
        assert_eq!((document.type_name(), document.nilled()), (None, None));
        assert!(document.attributes().is_empty() && document.namespaces().is_empty());
        assert_eq!(document.string_value(), "xyz");
        assert_eq!(document.base_uri().as_deref(), Some("urn:base:"));
        let a = document.children().first().cloned().expect("an element");
        assert_eq!((a.string_value().as_str(), a.document_uri()), ("xy", None));
        assert_eq!(a.base_uri().as_deref(), Some("urn:base:"));
        assert_eq!(a.attributes()[0].root(), document);
        let depth = 5_000;
        let text = format!(
            "{}{}{}",
            "<a>".repeat(depth),
            "x".repeat(200_000),
            "</a>".repeat(depth)
        );
        let deep = parse_xml_fragment(&text, None)?;
        assert_eq!(axis_nodes(&deep, Axis::Descendant).len(), depth + 1);
        assert_eq!(deep.string_value().len(), 200_000);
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

    /// A resolver that keeps what it was asked for, and has one entity.
    #[derive(Default)]
    struct Host(Vec<String>);

    impl ExternalEntityResolver for Host {
        fn resolve(
            &mut self,
            entity: &oxixml_infoset::ExternalEntity<'_>,
        ) -> Result<Option<String>, oxixml_infoset::ExternalEntityError> {
            self.0.push(entity.location());
            Ok(entity
                .location()
                .ends_with("/foo.entity")
                .then(|| "<bar>baz</bar>".to_owned()))
        }
    }

    /// F&O 3.1 §14.7.1 leaves external-entity retrieval implementation-defined. It is up to the
    /// host here (QT3 `fn/parse-xml/parse-xml-010`, whose document this is).
    #[test]
    fn an_external_entity_is_the_hosts_to_give() -> FnResult<()> {
        let document = concat!(
            "<!DOCTYPE a [<!ELEMENT a (#PCDATA)>",
            "<!ENTITY foo SYSTEM 'parse-xml/foo.entity'>]><a>&foo;</a>"
        );
        let base = Some("file:///suite/parse-xml.xml");
        let mut host = Host::default();
        let parsed = parse_xml_with_resolver(document, base, &mut host)?;
        assert_eq!(
            crate::xmlio::serialize(
                &Sequence::from(parsed),
                &crate::xmlio::SerializationParameters::default(),
            )?,
            "<a><bar>baz</bar></a>"
        );
        assert_eq!(host.0, ["file:///suite/parse-xml/foo.entity"]);
        let declined = "<!DOCTYPE a [<!ENTITY x SYSTEM 'x'>]><a>&x;</a>";
        let error = parse_xml_with_resolver(declined, base, &mut host).expect_err("it has none");
        assert!(error.is(FnErrorCode::Fodc0006), "{error}");
        Ok(())
    }

    #[test]
    fn the_external_subset_is_asked_for_and_may_be_declined() -> FnResult<()> {
        let mut host = Host::default();
        let document = "<!DOCTYPE a SYSTEM 'a.dtd'><a/>";
        parse_xml_with_resolver(document, Some("urn:x:y"), &mut host)?;
        assert_eq!(host.0.len(), 1, "{:?}", host.0);
        parse_xml(document, None)?;
        Ok(())
    }

    /// No base URI gives leave to read anything, whatever lies beside it.
    #[test]
    fn without_a_host_no_file_is_read() -> Result<(), Box<dyn std::error::Error>> {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-fn-parse-xml-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&directory)?;
        std::fs::write(directory.join("foo.entity"), "<bar>baz</bar>")?;
        let document = "<!DOCTYPE a [<!ENTITY foo SYSTEM 'foo.entity'>]><a>&foo;</a>";
        let base = format!("file://{}/parse-xml.xml", directory.display());
        let outcome = parse_xml(document, Some(&base));
        std::fs::remove_dir_all(&directory)?;
        let error = outcome.expect_err("nobody has allowed it");
        assert!(error.is(FnErrorCode::Fodc0006), "{error}");
        Ok(())
    }
}
