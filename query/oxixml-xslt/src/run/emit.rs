//! [`Emitter`] — where a sequence constructor's output goes.
//!
//! XSLT 2.0 made the result of a sequence constructor a *sequence*, not a tree: `xsl:sequence`
//! can hand back the very nodes a path expression selected, and a variable with an `as`
//! attribute keeps atomic values atomic. A variable *without* `as`, and the result of the
//! transformation itself, are still trees, and there the conversion rules of
//! [XSLT 3.0 §5.7.1](https://www.w3.org/TR/xslt-30/#constructing-complex-content) apply:
//! adjacent atomic values are separated by one space, and every node is copied.
//!
//! One emitter serves both: it always owns a [`ResultBuilder`], and in *sequence mode* it also
//! records what each top-level item was, so the tree and the sequence can both come out at the
//! end.

use crate::error::{XsltError, XsltResult};
use crate::tree::{ResultBuilder, ResultTree};
use oxixml_infoset::{AtomicValue, ExpandedName, Item, NodeRef, XdmNode};

/// One item produced at the top level of a sequence constructor.
#[derive(Debug)]
enum Entry {
    /// An atomic value, kept as such.
    Atomic(AtomicValue),
    /// A node the constructor returned rather than built.
    Existing(NodeRef),
    /// A node the constructor built: the ordinal of the document node's child.
    Constructed(usize),
    /// A map, an array or another function item — kept as-is, since none of them corresponds
    /// to anything the tree-shaped [`ResultBuilder`] can represent.
    Function(Item),
}

/// Collects the output of a sequence constructor.
#[derive(Debug)]
pub(crate) struct Emitter {
    builder: ResultBuilder,
    entries: Vec<Entry>,
    sequence_mode: bool,
    /// Whether this emitter collects a *final result tree* — the principal result, or the body
    /// of an `xsl:result-document` with an `href` — which is on its way to the serializer.
    final_result: bool,
    /// Whether the previous thing written at the current level was an atomic value, which
    /// decides whether the next one is preceded by a space.
    previous_was_atomic: Vec<bool>,
}

impl Emitter {
    /// An emitter whose result is a tree: every item is copied in, atomics become text.
    pub(crate) fn tree() -> Self {
        Self {
            builder: ResultBuilder::new(),
            entries: Vec::new(),
            sequence_mode: false,
            final_result: false,
            previous_was_atomic: vec![false],
        }
    }

    /// An emitter for a *final result tree*: as [`Emitter::tree`], except that an item the
    /// serializer could not write is reported as the serialization error `SENR0001` rather
    /// than as the tree-construction error `XTDE0450` — see [`Emitter::item`].
    pub(crate) fn final_result() -> Self {
        Self {
            final_result: true,
            ..Self::tree()
        }
    }

    /// An emitter whose result is a sequence.
    pub(crate) fn sequence() -> Self {
        Self {
            builder: ResultBuilder::for_sequence(),
            entries: Vec::new(),
            sequence_mode: true,
            final_result: false,
            previous_was_atomic: vec![false],
        }
    }

    /// Sets the document URI of the tree being built.
    pub(crate) fn set_document_uri(&mut self, uri: Option<String>) {
        self.builder.set_document_uri(uri);
    }

    /// Whether output is currently going inside a constructed element.
    fn nested(&self) -> bool {
        self.builder.in_element()
    }

    /// Whether what is written next becomes a top-level item of a sequence, where a document
    /// node stays a document node instead of being replaced by its children.
    pub(crate) fn wants_document_item(&self) -> bool {
        self.sequence_mode && !self.nested()
    }

    fn note_non_atomic(&mut self) {
        if let Some(last) = self.previous_was_atomic.last_mut() {
            *last = false;
        }
    }

    /// Opens a constructed element.
    pub(crate) fn start_element(&mut self, name: ExpandedName, prefix: Option<String>) {
        if !self.nested() {
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
        }
        self.note_non_atomic();
        self.builder.start_element(name, prefix);
        self.previous_was_atomic.push(false);
    }

    /// Closes the innermost constructed element.
    ///
    /// # Errors
    ///
    /// `XTDE0001` when no element is open.
    pub(crate) fn end_element(&mut self) -> XsltResult<()> {
        self.previous_was_atomic.pop();
        self.builder.end_element()
    }

    /// Adds an attribute to the innermost open element.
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
        if !self.nested() && self.sequence_mode {
            // A sequence constructor may build a parentless attribute node, which is what a
            // variable declared `as="attribute()"` holds.
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
            self.builder.detached_attribute(name, prefix, value);
            return Ok(());
        }
        self.builder.attribute(name, prefix, value)
    }

    /// Declares a namespace on the innermost open element.
    ///
    /// # Errors
    ///
    /// `XTDE0410` when no element is open or the element already has content.
    pub(crate) fn namespace(&mut self, prefix: Option<String>, uri: &str) -> XsltResult<()> {
        self.builder.namespace(prefix, uri)
    }

    /// Writes character data.
    pub(crate) fn text(&mut self, content: &str, unescaped: bool) {
        if content.is_empty() {
            return;
        }
        if !self.nested() {
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
        }
        self.note_non_atomic();
        self.builder.text(content, unescaped);
    }

    /// Writes the text node an `xsl:text` or `xsl:value-of` constructs.
    ///
    /// [XSLT 3.0 §11.4.2](https://www.w3.org/TR/xslt-30/#value-of) makes those two
    /// instructions construct a text node even when the string is zero-length; such a node is
    /// a real item of a sequence, and is ignored only when it forms the content of a node.
    pub(crate) fn text_node(&mut self, content: &str, unescaped: bool) {
        if !content.is_empty() {
            self.text(content, unescaped);
            return;
        }
        if self.sequence_mode && !self.nested() {
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
            self.builder.empty_text();
        }
    }

    /// Writes a comment.
    pub(crate) fn comment(&mut self, content: &str) {
        if !self.nested() {
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
        }
        self.note_non_atomic();
        self.builder.comment(content);
    }

    /// Writes a processing instruction.
    ///
    /// # Errors
    ///
    /// `XTDE0890` when the target is not an `NCName`.
    pub(crate) fn processing_instruction(&mut self, target: &str, content: &str) -> XsltResult<()> {
        if !self.nested() {
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
        }
        self.note_non_atomic();
        self.builder.processing_instruction(target, content)
    }

    /// Appends an atomic value: kept atomic at the top level of a sequence, and turned into
    /// text — space-separated from its predecessor — anywhere else.
    pub(crate) fn atomic(&mut self, value: AtomicValue) -> XsltResult<()> {
        if self.sequence_mode && !self.nested() {
            self.entries.push(Entry::Atomic(value));
            return Ok(());
        }
        let separated = self.previous_was_atomic.last().copied().unwrap_or(false);
        let text = value.string_value();
        if separated {
            self.builder.text(" ", false);
        }
        if !self.nested() {
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
        }
        self.builder.text(&text, false);
        if let Some(last) = self.previous_was_atomic.last_mut() {
            *last = true;
        }
        Ok(())
    }

    /// Appends a node the constructor *returned* — `xsl:sequence` — without copying it when
    /// the result is a sequence.
    ///
    /// # Errors
    ///
    /// Whatever copying raises when the node has to be copied.
    pub(crate) fn append_node(&mut self, node: &NodeRef) -> XsltResult<()> {
        if self.sequence_mode && !self.nested() {
            self.entries.push(Entry::Existing(node.clone()));
            return Ok(());
        }
        self.copy_node(node)
    }

    /// Deep-copies a node — `xsl:copy-of`.
    ///
    /// # Errors
    ///
    /// `XTDE0410` when an attribute is copied where no element is open.
    pub(crate) fn copy_node(&mut self, node: &NodeRef) -> XsltResult<()> {
        self.copy_node_with(node, true)
    }

    /// Deep-copies a node, optionally dropping the namespace nodes — the
    /// `copy-namespaces="no"` case of `xsl:copy-of`.
    ///
    /// # Errors
    ///
    /// `XTDE0410` when an attribute is copied where no element is open.
    pub(crate) fn copy_node_with(
        &mut self,
        node: &NodeRef,
        copy_namespaces: bool,
    ) -> XsltResult<()> {
        use oxixml_infoset::NodeKind;
        // A parentless attribute is a legitimate item of a sequence — `as="attribute()"` — so
        // copying one at the top level of a sequence constructor builds a detached copy
        // rather than raising `XTDE0410`.
        // A copy of a document node is a document node, which only survives as such at the
        // top level of a sequence: inside constructed content it is replaced by its children.
        if self.wants_document_item() && node.node_kind() == NodeKind::Document {
            let mut builder = ResultBuilder::new();
            for child in node.children() {
                builder.copy_of_with(&child, copy_namespaces)?;
            }
            let (tree, _) = builder.build()?;
            self.entries.push(Entry::Existing(tree.root()));
            return Ok(());
        }
        if self.sequence_mode && !self.nested() && node.node_kind() == NodeKind::Attribute {
            let name = node
                .node_name()
                .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
            return self.attribute(name, None, node.string_value());
        }
        if !self.nested() && !matches!(node.node_kind(), NodeKind::Attribute | NodeKind::Namespace)
        {
            self.entries
                .push(Entry::Constructed(self.builder.root_child_count()));
        }
        self.note_non_atomic();
        self.builder.copy_of_with(node, copy_namespaces)
    }

    /// Appends an item of any kind.
    ///
    /// A map, an array or another function item is a legitimate top-level item of a
    /// *sequence* — `xsl:sequence select="map{...}"` inside a variable declared `as="map(*)"`,
    /// say — since [XSLT 3.0 §5.7.1](https://www.w3.org/TR/xslt-30/#constructing-complex-content)
    /// restricts *complex content construction* (an actual tree — a constructed element, the
    /// principal result, an `xsl:copy`…) to nodes and atomic values; it never restricts what a
    /// sequence constructor not building a tree may return.
    ///
    /// A function item that reaches the *top level of a final result* is a different fault
    /// again. [XSLT 3.0 §2.3.6](https://www.w3.org/TR/xslt-30/#result-trees) keeps result-tree
    /// construction and serialization apart — "the raw result may be serialized", and the
    /// decision to build a tree first "is determined by the rules of the transformation API …
    /// and is not influenced by anything in the stylesheet" — so an item that never enters
    /// constructed complex content but goes straight to the serializer fails under
    /// serialization's own code, `SENR0001`, not `XTDE0450`. That is what the suite's
    /// output-0710/0711/0712 ask for: `<xsl:sequence select="$maps"/>` as the whole body of the
    /// initial template, with `<output serialize="yes"/>` on the case.
    ///
    /// # Errors
    ///
    /// `SENR0001` for a map, an array or a function item at the top level of a final result
    /// tree; `XTDE0450` for one anywhere else that is not the top level of a sequence — nested
    /// inside constructed element content, say, or a temporary tree (`Emitter::tree`).
    /// Otherwise, whatever the underlying primitive raises.
    pub(crate) fn item(&mut self, item: &Item) -> XsltResult<()> {
        match item {
            Item::Node(node) => self.append_node(node),
            Item::Atomic(value) => self.atomic(value.clone()),
            Item::Map(_) | Item::Array(_) | Item::Function(_) => {
                if self.sequence_mode && !self.nested() {
                    self.entries.push(Entry::Function(item.clone()));
                    return Ok(());
                }
                if self.final_result && !self.nested() {
                    return Err(XsltError::dynamic(
                        "SENR0001",
                        "a function item cannot be serialized",
                    ));
                }
                Err(XsltError::dynamic(
                    "XTDE0450",
                    "a function item cannot be written to a result tree",
                ))
            }
        }
    }

    /// Whether nothing at all has been written.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.builder.root_child_count() == 0
    }

    /// Materializes the result.
    ///
    /// # Errors
    ///
    /// `XTDE0001` when an element is still open.
    pub(crate) fn finish(self) -> XsltResult<(ResultTree, Vec<Item>)> {
        let sequence_mode = self.sequence_mode;
        let entries = self.entries;
        let (tree, roots) = self.builder.build()?;
        if !sequence_mode {
            return Ok((tree, Vec::new()));
        }
        let mut items = Vec::with_capacity(entries.len());
        for entry in entries {
            match entry {
                Entry::Atomic(value) => items.push(Item::Atomic(value)),
                Entry::Existing(node) => items.push(Item::Node(node)),
                Entry::Constructed(ordinal) => {
                    if let Some(node) = roots.get(ordinal).and_then(|index| tree.node_at(*index)) {
                        items.push(Item::Node(node));
                    }
                }
                Entry::Function(item) => items.push(item),
            }
        }
        Ok((tree, items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::{Sequence, Tree};

    #[test]
    fn a_tree_emitter_turns_atomics_into_separated_text() -> XsltResult<()> {
        let mut emitter = Emitter::tree();
        emitter.start_element(ExpandedName::new(None::<&str>, "e"), None);
        emitter.atomic(AtomicValue::integer(1_i64))?;
        emitter.atomic(AtomicValue::integer(2_i64))?;
        emitter.end_element()?;
        let (tree, items) = emitter.finish()?;
        assert!(items.is_empty());
        let element = tree.root().children().first().cloned().expect("element");
        assert_eq!(element.string_value(), "1 2");
        Ok(())
    }

    #[test]
    fn a_sequence_emitter_keeps_items_apart() -> XsltResult<()> {
        let source = Tree::parse_str("<a/>")?;
        let mut emitter = Emitter::sequence();
        emitter.atomic(AtomicValue::integer(7_i64))?;
        emitter.append_node(&source.document_element().expect("an element"))?;
        emitter.start_element(ExpandedName::new(None::<&str>, "built"), None);
        emitter.end_element()?;
        let (_, items) = emitter.finish()?;
        assert_eq!(items.len(), 3);
        assert!(items[0].is_atomic());
        assert!(items[1].is_node());
        assert_eq!(Sequence::from_items(items).len(), 3);
        Ok(())
    }

    #[test]
    fn emptiness_is_observable() -> XsltResult<()> {
        let mut emitter = Emitter::tree();
        assert!(emitter.is_empty());
        emitter.text("x", false);
        assert!(!emitter.is_empty());
        Ok(())
    }
}
