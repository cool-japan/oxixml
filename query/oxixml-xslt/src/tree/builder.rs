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

use super::store::{ResultNode, ResultStore, ResultTree};
use crate::error::{XsltError, XsltResult};
use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};
use oxixml_qname::{XML_NAMESPACE, XMLNS_NAMESPACE};

#[derive(Debug, Clone)]
struct RawNode {
    kind: NodeKind,
    name: Option<ExpandedName>,
    prefix: Option<String>,
    value: String,
    unescaped: bool,
    children: Vec<usize>,
    attributes: Vec<usize>,
    declarations: Vec<(Option<String>, String)>,
    base_uri: Option<String>,
}

impl RawNode {
    fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            name: None,
            prefix: None,
            value: String::new(),
            unescaped: false,
            children: Vec::new(),
            attributes: Vec::new(),
            declarations: Vec::new(),
            base_uri: None,
        }
    }
}

/// Builds a [`ResultTree`].
#[derive(Debug, Clone)]
pub(crate) struct ResultBuilder {
    raw: Vec<RawNode>,
    open: Vec<usize>,
    document_uri: Option<String>,
    merge_root_text: bool,
}

impl ResultBuilder {
    /// A builder whose top-level text nodes merge, which is what a result tree fragment wants.
    pub(crate) fn new() -> Self {
        Self {
            raw: vec![RawNode::new(NodeKind::Document)],
            open: Vec::new(),
            document_uri: None,
            merge_root_text: true,
        }
    }

    /// A builder whose top-level text nodes stay separate, which is what a sequence wants.
    pub(crate) fn for_sequence() -> Self {
        let mut builder = Self::new();
        builder.merge_root_text = false;
        builder
    }

    pub(crate) fn set_document_uri(&mut self, uri: Option<String>) {
        self.document_uri = uri;
    }

    /// Whether an element is currently open.
    pub(crate) fn in_element(&self) -> bool {
        !self.open.is_empty()
    }

    /// The number of nodes the document node has collected so far.
    pub(crate) fn root_child_count(&self) -> usize {
        self.raw.first().map_or(0, |data| data.children.len())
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

    /// Opens an element.
    pub(crate) fn start_element(&mut self, name: ExpandedName, prefix: Option<String>) {
        let mut node = RawNode::new(NodeKind::Element);
        node.name = Some(name);
        node.prefix = prefix;
        let index = self.push_child(node);
        self.open.push(index);
    }

    /// Closes the innermost open element.
    ///
    /// # Errors
    ///
    /// `XTDE0001` if no element is open.
    pub(crate) fn end_element(&mut self) -> XsltResult<()> {
        self.open
            .pop()
            .map(|_| ())
            .ok_or_else(|| XsltError::dynamic("XTDE0001", "there is no open element to close"))
    }

    fn attributes_still_allowed(&self, what: &str) -> XsltResult<usize> {
        let Some(index) = self.open.last().copied() else {
            // Nothing is open, so the node is being added to the content of the *document*
            // node the builder is filling. XSLT 3.0 §5.7.1 gives that its own code: `XTDE0410`
            // is an attribute misplaced within an element's content, `XTDE0420` an attribute in
            // the content of a document node.
            return Err(XsltError::dynamic(
                "XTDE0420",
                format!("{what} may not appear in the content of a document node"),
            ));
        };
        if self
            .raw
            .get(index)
            .is_some_and(|data| !data.children.is_empty())
        {
            return Err(XsltError::dynamic(
                "XTDE0410",
                format!("{what} must be added before the element has content"),
            ));
        }
        Ok(index)
    }

    /// Adds an attribute to the innermost open element, replacing any attribute of the same
    /// name, as [XSLT 3.0 §11.2](https://www.w3.org/TR/xslt-30/#creating-attributes) requires.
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
        let index = self.attributes_still_allowed("an attribute")?;
        if name.namespace() == Some(XMLNS_NAMESPACE) {
            return Err(XsltError::dynamic(
                "XTDE0865",
                "a namespace declaration is not an attribute",
            ));
        }
        let value = value.into();
        let existing = self.raw.get(index).and_then(|element| {
            element
                .attributes
                .iter()
                .copied()
                .find(|slot| self.raw.get(*slot).and_then(|d| d.name.as_ref()) == Some(&name))
        });
        if let Some(slot) = existing {
            if let Some(data) = self.raw.get_mut(slot) {
                data.value = value;
                data.prefix = prefix;
            }
            return Ok(());
        }
        let mut node = RawNode::new(NodeKind::Attribute);
        node.name = Some(name);
        node.prefix = prefix;
        node.value = value;
        let slot = self.raw.len();
        self.raw.push(node);
        if let Some(element) = self.raw.get_mut(index) {
            element.attributes.push(slot);
        }
        Ok(())
    }

    /// Adds a parentless attribute node, which a sequence constructor with `as="attribute()"`
    /// produces.
    pub(crate) fn detached_attribute(
        &mut self,
        name: ExpandedName,
        prefix: Option<String>,
        value: impl Into<String>,
    ) {
        let mut node = RawNode::new(NodeKind::Attribute);
        node.name = Some(name);
        node.prefix = prefix;
        node.value = value.into();
        self.push_child(node);
    }

    /// Adds a zero-length text node at the top level of a sequence.
    ///
    /// [XSLT 3.0 §11.4.2](https://www.w3.org/TR/xslt-30/#value-of) makes `xsl:value-of` and
    /// `xsl:text` construct a text node even when the string is empty; such a node is ignored
    /// only when it goes on to form the content of another node.
    pub(crate) fn empty_text(&mut self) {
        self.push_child(RawNode::new(NodeKind::Text));
    }

    /// Declares a namespace on the innermost open element.
    ///
    /// # Errors
    ///
    /// `XTDE0410` when no element is open or the element already has content.
    pub(crate) fn namespace(&mut self, prefix: Option<String>, uri: &str) -> XsltResult<()> {
        let index = self.attributes_still_allowed("a namespace node")?;
        if let Some(data) = self.raw.get_mut(index) {
            let already = data
                .declarations
                .iter()
                .any(|(existing, _)| existing.as_deref() == prefix.as_deref());
            if !already {
                data.declarations.push((prefix, uri.to_owned()));
            }
        }
        Ok(())
    }

    /// Appends character data.
    pub(crate) fn text(&mut self, content: &str, unescaped: bool) {
        if content.is_empty() {
            return;
        }
        let parent = self.current();
        let merge = parent != 0 || self.merge_root_text;
        let last = self
            .raw
            .get(parent)
            .and_then(|data| data.children.last().copied())
            .filter(|child| {
                self.raw
                    .get(*child)
                    .is_some_and(|data| data.kind == NodeKind::Text && data.unescaped == unescaped)
            });
        match last.filter(|_| merge) {
            Some(child) => {
                if let Some(data) = self.raw.get_mut(child) {
                    data.value.push_str(content);
                }
            }
            None => {
                let mut node = RawNode::new(NodeKind::Text);
                node.value = content.to_owned();
                node.unescaped = unescaped;
                self.push_child(node);
            }
        }
    }

    /// Appends a comment.
    pub(crate) fn comment(&mut self, content: &str) {
        let mut node = RawNode::new(NodeKind::Comment);
        node.value = content.to_owned();
        self.push_child(node);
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
        let mut node = RawNode::new(NodeKind::ProcessingInstruction);
        node.name = Some(ExpandedName::new(None::<&str>, target));
        node.value = content.to_owned();
        self.push_child(node);
        Ok(())
    }

    /// Deep-copies `node` and everything below it, as `xsl:copy-of` does.
    ///
    /// # Errors
    ///
    /// Whatever the underlying primitive raises — an attribute copied where no element is open,
    /// for instance.
    /// Deep-copies `node`, optionally dropping its namespace nodes.
    ///
    /// # Errors
    ///
    /// Whatever the underlying primitive raises.
    pub(crate) fn copy_of_with(&mut self, node: &NodeRef, copy_namespaces: bool) -> XsltResult<()> {
        match node.node_kind() {
            NodeKind::Document => {
                for child in node.children() {
                    self.copy_of_with(&child, copy_namespaces)?;
                }
            }
            NodeKind::Element => {
                let name = node
                    .node_name()
                    .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
                let prefix = node.namespaces().into_iter().find_map(|binding| {
                    (Some(binding.string_value().as_str()) == name.namespace())
                        .then(|| binding.node_name().map(|n| n.local_name().to_owned()))
                        .flatten()
                });
                self.start_element(name, prefix);
                for namespace in node.namespaces() {
                    if !copy_namespaces {
                        break;
                    }
                    let prefix = namespace.node_name().map(|n| n.local_name().to_owned());
                    if prefix.as_deref() == Some("xml") {
                        continue;
                    }
                    self.namespace(prefix, &namespace.string_value())?;
                }
                for attribute in node.attributes() {
                    let name = attribute
                        .node_name()
                        .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
                    self.attribute(name, None, attribute.string_value())?;
                }
                for child in node.children() {
                    self.copy_of_with(&child, copy_namespaces)?;
                }
                self.end_element()?;
            }
            NodeKind::Attribute => {
                let name = node
                    .node_name()
                    .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
                self.attribute(name, None, node.string_value())?;
            }
            NodeKind::Namespace => {
                let prefix = node.node_name().map(|n| n.local_name().to_owned());
                self.namespace(prefix, &node.string_value())?;
            }
            NodeKind::Text => self.text(&node.string_value(), false),
            NodeKind::Comment => self.comment(&node.string_value()),
            NodeKind::ProcessingInstruction => {
                let target = node
                    .node_name()
                    .map(|n| n.local_name().to_owned())
                    .unwrap_or_default();
                self.processing_instruction(&target, &node.string_value())?;
            }
        }
        Ok(())
    }

    /// Materializes the tree, applying namespace fixup.
    ///
    /// Returns the tree together with the arena index of each child of the document node, in
    /// order, so a caller building a *sequence* can turn them back into items.
    ///
    /// # Errors
    ///
    /// `XTDE0001` when an element is still open.
    pub(crate) fn build(self) -> XsltResult<(ResultTree, Vec<usize>)> {
        if !self.open.is_empty() {
            return Err(XsltError::dynamic(
                "XTDE0001",
                format!("{} element(s) are still open", self.open.len()),
            ));
        }
        let mut out: Vec<ResultNode> = Vec::with_capacity(self.raw.len());
        let mut document = ResultNode::new(NodeKind::Document);
        document.base_uri = self.document_uri.clone();
        out.push(document);

        let in_scope = vec![(Some("xml".to_owned()), XML_NAMESPACE.to_owned())];
        let mut roots = Vec::new();
        let root_children = self.raw.first().map(|data| data.children.clone());
        for child in root_children.unwrap_or_default() {
            roots.push(self.materialize(
                child,
                0,
                &in_scope,
                self.document_uri.as_deref(),
                &mut out,
            ));
        }
        if self.merge_root_text {
            if let Some(document) = out.first_mut() {
                document.children.clone_from(&roots);
            }
        } else {
            // A sequence constructor's top-level nodes are parentless: `/foo` must not match a
            // constructed element merely because the builder holds it.
            for root in &roots {
                if let Some(node) = out.get_mut(*root) {
                    node.parent = None;
                }
            }
        }
        Ok((
            ResultTree::from_store(ResultStore::new(out, self.document_uri)),
            roots,
        ))
    }

    fn materialize(
        &self,
        index: usize,
        parent: usize,
        in_scope: &[(Option<String>, String)],
        base: Option<&str>,
        out: &mut Vec<ResultNode>,
    ) -> usize {
        let Some(raw) = self.raw.get(index) else {
            return parent;
        };
        let self_index = out.len();
        let mut data = ResultNode::new(raw.kind);
        data.parent = Some(parent);
        data.name.clone_from(&raw.name);
        data.prefix.clone_from(&raw.prefix);
        data.value.clone_from(&raw.value);
        data.unescaped = raw.unescaped;
        data.base_uri = raw.base_uri.clone().or_else(|| base.map(str::to_owned));

        if raw.kind != NodeKind::Element {
            out.push(data);
            return self_index;
        }

        let mut scope = apply_declarations(in_scope, &raw.declarations);
        let element_prefix = fix_element_prefix(raw, &mut scope);
        data.prefix = element_prefix;
        let mut attribute_prefixes = Vec::with_capacity(raw.attributes.len());
        for attribute in &raw.attributes {
            let prefix = self
                .raw
                .get(*attribute)
                .map(|attr| fix_attribute_prefix(attr, &mut scope));
            attribute_prefixes.push(prefix.flatten());
        }
        out.push(data);

        let mut namespace_ids = Vec::with_capacity(scope.len());
        for (prefix, uri) in &scope {
            if uri.is_empty() {
                continue;
            }
            let namespace_index = out.len();
            let mut node = ResultNode::new(NodeKind::Namespace);
            node.parent = Some(self_index);
            node.name = prefix
                .as_ref()
                .map(|prefix| ExpandedName::new(None::<&str>, prefix.clone()));
            node.value.clone_from(uri);
            out.push(node);
            namespace_ids.push(namespace_index);
        }

        let mut attribute_ids = Vec::with_capacity(raw.attributes.len());
        for (slot, attribute) in raw.attributes.iter().enumerate() {
            let id = self.materialize(*attribute, self_index, &scope, base, out);
            if let Some(node) = out.get_mut(id) {
                node.prefix
                    .clone_from(attribute_prefixes.get(slot).unwrap_or(&None));
            }
            attribute_ids.push(id);
        }

        let mut child_ids = Vec::with_capacity(raw.children.len());
        for child in &raw.children {
            child_ids.push(self.materialize(*child, self_index, &scope, base, out));
        }

        if let Some(element) = out.get_mut(self_index) {
            element.namespaces = namespace_ids;
            element.attributes = attribute_ids;
            element.children = child_ids;
        }
        self_index
    }
}

fn apply_declarations(
    in_scope: &[(Option<String>, String)],
    declarations: &[(Option<String>, String)],
) -> Vec<(Option<String>, String)> {
    let mut scope: Vec<(Option<String>, String)> = in_scope.to_vec();
    for (prefix, uri) in declarations {
        match scope
            .iter_mut()
            .find(|(existing, _)| existing.as_deref() == prefix.as_deref())
        {
            Some(entry) => entry.1.clone_from(uri),
            None => scope.push((prefix.clone(), uri.clone())),
        }
    }
    scope.retain(|(prefix, uri)| !(uri.is_empty() && prefix.is_some()));
    scope
}

fn lookup<'a>(scope: &'a [(Option<String>, String)], prefix: Option<&str>) -> Option<&'a str> {
    scope
        .iter()
        .find(|(existing, _)| existing.as_deref() == prefix)
        .map(|(_, uri)| uri.as_str())
}

fn bind(scope: &mut Vec<(Option<String>, String)>, prefix: Option<String>, uri: &str) {
    match scope
        .iter_mut()
        .find(|(existing, _)| existing.as_deref() == prefix.as_deref())
    {
        Some(entry) => entry.1 = uri.to_owned(),
        None => scope.push((prefix, uri.to_owned())),
    }
}

fn invent_prefix(scope: &[(Option<String>, String)]) -> String {
    for candidate in 1..1000_u32 {
        let prefix = format!("ns{candidate}");
        if lookup(scope, Some(&prefix)).is_none() {
            return prefix;
        }
    }
    "ns".to_owned()
}

/// Chooses the prefix an element is serialized with, adding whatever declaration it needs.
fn fix_element_prefix(raw: &RawNode, scope: &mut Vec<(Option<String>, String)>) -> Option<String> {
    let name = raw.name.as_ref()?;
    let Some(uri) = name.namespace() else {
        // A name in no namespace needs the default namespace to be undeclared.
        if lookup(scope, None).is_some_and(|bound| !bound.is_empty()) {
            bind(scope, None, "");
        }
        return None;
    };
    let wanted = raw.prefix.clone();
    if lookup(scope, wanted.as_deref()) == Some(uri) {
        return wanted;
    }
    // Reuse any prefix already bound to this namespace when no particular one was asked for.
    if wanted.is_none()
        && let Some((prefix, _)) = scope
            .iter()
            .find(|(prefix, bound)| bound == uri && prefix.is_some())
    {
        return prefix.clone();
    }
    if wanted.is_some() && lookup(scope, wanted.as_deref()).is_some() {
        let generated = invent_prefix(scope);
        bind(scope, Some(generated.clone()), uri);
        return Some(generated);
    }
    bind(scope, wanted.clone(), uri);
    wanted
}

/// Chooses the prefix an attribute is serialized with; an attribute in no namespace never
/// takes the default namespace.
fn fix_attribute_prefix(
    raw: &RawNode,
    scope: &mut Vec<(Option<String>, String)>,
) -> Option<String> {
    let name = raw.name.as_ref()?;
    let uri = name.namespace()?;
    if uri == XML_NAMESPACE {
        return Some("xml".to_owned());
    }
    let wanted = raw.prefix.clone().filter(|prefix| !prefix.is_empty());
    if let Some(prefix) = &wanted
        && lookup(scope, Some(prefix)) == Some(uri)
    {
        return wanted;
    }
    if let Some((prefix, _)) = scope
        .iter()
        .find(|(prefix, bound)| bound == uri && prefix.is_some())
    {
        return prefix.clone();
    }
    let prefix = match wanted {
        Some(prefix) if lookup(scope, Some(&prefix)).is_none() => prefix,
        _ => invent_prefix(scope),
    };
    bind(scope, Some(prefix.clone()), uri);
    Some(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::XdmNode;

    #[test]
    fn a_simple_tree_materializes_in_document_order() -> XsltResult<()> {
        let mut builder = ResultBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "out"), None);
        builder.attribute(ExpandedName::new(None::<&str>, "n"), None, "1")?;
        builder.text("hello", false);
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

    #[test]
    fn namespace_fixup_invents_a_prefix_on_a_collision() -> XsltResult<()> {
        let mut builder = ResultBuilder::new();
        builder.start_element(ExpandedName::new(Some("urn:a"), "e"), Some("p".to_owned()));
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
        builder.start_element(ExpandedName::new(None::<&str>, "e"), None);
        builder.text("a", false);
        builder.text("b", false);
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
        builder.start_element(ExpandedName::new(None::<&str>, "e"), None);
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
