//! Node insertion: the "appropriate place for inserting a node" algorithm with
//! foster parenting, and the element/text/comment insertion steps built on it
//! ([HTML § 13.2.6.1](https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes)).

use std::borrow::Cow;
use std::collections::HashSet;

use oxixml_dom::{NodeId, NodeKind, is_xml_char};

use super::dom;
use super::{OpenElement, TreeBuilder};
use crate::error::codes;
use crate::ns::Namespace;
use crate::token::{Attribute, ProcessingInstruction, Tag, Token};
use crate::tokenizer::SMALL_ATTRIBUTE_COUNT;

/// Where a node is about to be inserted: a parent and an optional child to
/// insert before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InsertionPoint {
    pub(crate) parent: NodeId,
    pub(crate) before: Option<NodeId>,
}

/// One attribute after the foreign-content adjustments have been applied.
pub(crate) struct AdjustedAttribute {
    /// The qualified name to give the attribute.
    pub(crate) qualified_name: String,
    /// The namespace to put it in, or `None` for no namespace.
    pub(crate) namespace: Option<&'static str>,
    /// The value.
    pub(crate) value: String,
}

impl TreeBuilder<'_> {
    /// Maps a `template` element to the document fragment that holds its
    /// contents, and every other node to itself.
    pub(crate) fn content_of(&self, id: NodeId) -> NodeId {
        if self.template_contents.is_empty() {
            return id;
        }
        self.template_index.get(&id).copied().unwrap_or(id)
    }

    /// The "appropriate place for inserting a node" algorithm.
    pub(crate) fn appropriate_place(&mut self, override_target: Option<NodeId>) -> InsertionPoint {
        let target = override_target.or_else(|| self.current_node().map(|node| node.id));
        let Some(target) = target else {
            return InsertionPoint {
                parent: self.fragment_root.unwrap_or_else(|| self.document.root()),
                before: None,
            };
        };

        let target_is_table_ish = self
            .index_of(target)
            .and_then(|index| self.open.get(index))
            .is_some_and(|node| node.is_html_any(&["table", "tbody", "tfoot", "thead", "tr"]));

        let point = if self.foster_parenting && target_is_table_ish {
            self.foster_parent_location()
        } else {
            InsertionPoint {
                parent: target,
                before: None,
            }
        };

        // "If the adjusted insertion location is inside a template element,
        // let it instead be inside the template element's template contents."
        let content = self.content_of(point.parent);
        if content == point.parent {
            point
        } else {
            InsertionPoint {
                parent: content,
                before: None,
            }
        }
    }

    /// Steps 2.1–2.5 of the "appropriate place" algorithm: where content is
    /// foster parented to when it would otherwise land inside a table.
    fn foster_parent_location(&mut self) -> InsertionPoint {
        let last_template = self.open.iter().rposition(|node| node.is_html("template"));
        let last_table = self.open.iter().rposition(|node| node.is_html("table"));

        if let Some(template_index) = last_template {
            if last_table.is_none_or(|table_index| template_index > table_index) {
                let template = self.open[template_index].id;
                return InsertionPoint {
                    parent: self.content_of(template),
                    before: None,
                };
            }
        }

        let Some(table_index) = last_table else {
            let parent = self
                .open
                .first()
                .map_or_else(|| self.document.root(), |node| node.id);
            return InsertionPoint {
                parent,
                before: None,
            };
        };

        let table = self.open[table_index].id;
        if let Some(parent) = self.document.parent(table) {
            return InsertionPoint {
                parent,
                before: Some(table),
            };
        }
        let previous = self
            .open
            .get(table_index.wrapping_sub(1))
            .map_or(table, |node| node.id);
        InsertionPoint {
            parent: previous,
            before: None,
        }
    }

    /// Inserts an already-created node at an insertion point.
    pub(crate) fn insert_at(&mut self, point: InsertionPoint, node: NodeId) {
        self.note_insertion_into(point.parent);
        let result = self
            .document
            .insert_before(point.parent, node, point.before);
        if result.is_err() {
            // The only way this can fail is a hierarchy constraint of the
            // document node (for instance a second document element), in which
            // case the standard's own "ignore the token" recovery applies.
            self.error(codes::UNEXPECTED_START_TAG);
        }
    }

    // ------------------------------------------------------------- elements

    /// "Create an element for a token".
    pub(crate) fn create_element_for_token(
        &mut self,
        tag: &Tag,
        namespace: Namespace,
        attributes: Vec<AdjustedAttribute>,
    ) -> NodeId {
        let name = dom::element_name(&tag.name);
        let rewritten = matches!(name, std::borrow::Cow::Owned(_));
        if rewritten {
            self.error(codes::UNREPRESENTABLE_NAME);
        }
        let element = match self
            .document
            .create_element_ns(Some(namespace.uri()), name.as_ref())
        {
            Ok(element) => element,
            Err(_) => {
                self.error(codes::UNREPRESENTABLE_NAME);
                self.document
                    .create_element_ns(Some(namespace.uri()), "_")
                    .unwrap_or_else(|_| self.document.create_document_fragment())
            }
        };
        if rewritten {
            self.record_original(element, &tag.name);
        }
        // Past a few attributes, the names of the attributes given so far are
        // kept in a set, so that whether the next one is taken does not cost a
        // look through all of them; the set is keyed at random, as the
        // standard library's sets are, so names chosen to collide cannot slow
        // it down.
        let mut names = (attributes.len() > SMALL_ATTRIBUTE_COUNT)
            .then(|| HashSet::with_capacity(attributes.len()));
        for attribute in attributes {
            self.set_adjusted_attribute(element, &attribute, names.as_mut());
        }
        element
    }

    /// Gives `element` one attribute of its token. `names`, when the token
    /// has many attributes, holds the qualified names of the attributes
    /// `element` has been given so far, as the DOM spells them (see
    /// [`Self::note_attribute_name`]); without it they are looked for among
    /// the element's attributes.
    fn set_adjusted_attribute(
        &mut self,
        element: NodeId,
        attribute: &AdjustedAttribute,
        names: Option<&mut HashSet<String>>,
    ) {
        let value = dom::character_data(&attribute.value);
        if matches!(value, Cow::Owned(_)) {
            self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
        }
        let result = match attribute.namespace {
            Some(namespace) => self
                .document
                .set_attribute_ns(
                    element,
                    Some(namespace),
                    &attribute.qualified_name,
                    value.into_owned(),
                )
                .map(|node| {
                    if let Some(names) = names {
                        let given = Cow::Borrowed(attribute.qualified_name.as_str());
                        self.note_attribute_name(names, given, node);
                    }
                }),
            None => {
                let name = dom::attribute_name(&attribute.qualified_name);
                let rewritten = matches!(name, Cow::Owned(_));
                if rewritten {
                    self.error(codes::UNREPRESENTABLE_NAME);
                }
                let taken = match &names {
                    Some(names) => names.contains(name.as_ref()),
                    None => self.document.has_attribute(element, name.as_ref()),
                };
                if taken {
                    // Duplicates keep the first value, as the tokenizer does.
                    return;
                }
                let added = match &names {
                    // The set says the name is not taken, which is what
                    // `append_attribute` needs to be told.
                    Some(_) => {
                        self.document
                            .append_attribute(element, name.as_ref(), value.into_owned())
                    }
                    None => self
                        .document
                        .set_attribute(element, name.as_ref(), value.into_owned()),
                };
                match added {
                    Ok(node) => {
                        if rewritten {
                            self.record_original(node, &attribute.qualified_name);
                        }
                        if let Some(names) = names {
                            self.note_attribute_name(names, name, node);
                        }
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
        };
        if result.is_err() {
            self.error(codes::UNREPRESENTABLE_NAME);
        }
    }

    /// Adds to `names` the qualified name the DOM gives the attribute node
    /// `attribute`, which was given the name `given`. Looking a later name up
    /// among these names then gives the answer
    /// [`Document::has_attribute`](oxixml_dom::Document::has_attribute) gives,
    /// for it compares the name with the same qualified names.
    ///
    /// The DOM splits a name at its first colon into a prefix and a local
    /// name, and leaves an empty prefix out of the qualified name, so the
    /// attribute given the name `:a` is `a` there, and `::a` is `:a`. The two
    /// spellings differ only for a name that begins with a colon, so only for
    /// such a name is the DOM asked for its spelling; any other name is kept
    /// as it was given.
    pub(crate) fn note_attribute_name(
        &self,
        names: &mut HashSet<String>,
        given: Cow<'_, str>,
        attribute: NodeId,
    ) {
        if given.starts_with(':') {
            if let Some(name) = self.document.node_name(attribute) {
                names.insert(name);
            }
            return;
        }
        debug_assert!(
            self.document.node_name(attribute).as_deref() == Some(given.as_ref()),
            "a name that does not begin with a colon has no empty prefix to leave \
             out, so the DOM spells it as it was given: {given:?}"
        );
        names.insert(given.into_owned());
    }

    /// Remembers the HTML spelling of a name or of character data that had to
    /// be rewritten to fit an XML DOM.
    pub(crate) fn record_original(&mut self, node: NodeId, original: &str) {
        self.originals.push((node, original.to_owned()));
    }

    /// "Insert an HTML element for a token".
    pub(crate) fn insert_html_element(&mut self, tag: &Tag) -> NodeId {
        self.insert_element(tag, Namespace::Html, plain_attributes(&tag.attributes))
    }

    /// Inserts an element in any namespace and pushes it onto the stack of open
    /// elements, unless [`ParseOptions::max_depth`](crate::ParseOptions::max_depth)
    /// has already been reached.
    ///
    /// This is the single point every element insertion funnels through
    /// (directly, or via [`TreeBuilder::insert_html_element`]), so it is
    /// where the depth ceiling is enforced: every tree construction algorithm
    /// that walks [`TreeBuilder::open`] from the top down (matching an end
    /// tag, the six element scopes, the adoption agency algorithm) is thereby
    /// bounded by the same ceiling, without needing a check of its own. The
    /// element is still created and inserted into the document either way —
    /// only whether it becomes *tracked as open* depends on the depth check —
    /// so content past the ceiling is not lost, it is simply no longer
    /// distinguished from a sibling of whatever was current when the ceiling
    /// was first reached.
    pub(crate) fn insert_element(
        &mut self,
        tag: &Tag,
        namespace: Namespace,
        attributes: Vec<AdjustedAttribute>,
    ) -> NodeId {
        let element = self.create_element_for_token(tag, namespace, attributes);
        let point = self.appropriate_place(None);
        self.insert_at(point, element);
        if namespace == Namespace::Html && tag.name == "template" {
            let content = self.document.create_document_fragment();
            self.template_contents.push((element, content));
            self.template_index.entry(element).or_insert(content);
        }
        if namespace == Namespace::MathMl && tag.name == "annotation-xml" {
            self.note_annotation_xml(element);
        }
        if self.open.len() < self.max_depth {
            self.open
                .push(OpenElement::new(element, namespace, tag.name.clone()));
        } else if !self.max_depth_exceeded {
            self.max_depth_exceeded = true;
            self.error(codes::MAX_DEPTH_EXCEEDED);
        }
        element
    }

    /// Creates an element for a token without inserting it anywhere, which the
    /// adoption agency algorithm and "reconstruct the active formatting
    /// elements" both need.
    pub(crate) fn create_detached_html_element(&mut self, tag: &Tag) -> NodeId {
        self.create_element_for_token(tag, Namespace::Html, plain_attributes(&tag.attributes))
    }

    // ------------------------------------------------------------ character data

    /// "Insert a character": text goes into the text node immediately before
    /// the insertion position when there is one, and into a new text node
    /// otherwise.
    ///
    /// The whole of `text` is one insertion, with at most one parse error for
    /// the characters an XML DOM cannot hold; [`Self::insert_each_character`]
    /// is the same for text the standard inserts one character at a time.
    pub(crate) fn insert_characters(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let point = self.appropriate_place(None);
        if point.parent == self.document.root() {
            // "If the adjusted insertion location is in a Document node, then
            // return." Text is never a child of a document.
            return;
        }
        let clean = dom::character_data(text);
        if matches!(clean, Cow::Owned(_)) {
            self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
        }
        self.insert_text_at(point, clean);
    }

    /// Inserts the characters of `text` as running "insert a character" for
    /// each of them in turn would — one text node, or the one before the
    /// insertion position extended, with one parse error for each character
    /// an XML DOM cannot hold — in time proportional to the length of `text`.
    ///
    /// Inserting one character does not move the insertion position, so all
    /// of them go to the same place, and the errors they would raise one by
    /// one are raised here in the same order, at the same position.
    pub(crate) fn insert_each_character(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let point = self.appropriate_place(None);
        if point.parent == self.document.root() {
            return;
        }
        let clean = dom::character_data(text);
        if matches!(clean, Cow::Owned(_)) {
            for _ in text.chars().filter(|&ch| !is_xml_char(ch)) {
                self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
            }
        }
        self.insert_text_at(point, clean);
    }

    /// The characters of a run in foreign content, each handled as "in
    /// foreign content" handles a character token of its own: U+0000 is a
    /// parse error and becomes U+FFFD, and the rest are inserted as
    /// [`Self::insert_each_character`] inserts them, with the errors of both
    /// kinds raised in the order of the characters that cause them.
    pub(crate) fn insert_foreign_characters(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let point = self.appropriate_place(None);
        let at_document = point.parent == self.document.root();
        let mut clean = String::with_capacity(text.len());
        for ch in text.chars() {
            if ch == '\0' {
                self.error(codes::UNEXPECTED_NULL_CHARACTER);
                clean.push('\u{fffd}');
            } else if is_xml_char(ch) {
                clean.push(ch);
            } else if !at_document {
                self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
            }
        }
        if at_document {
            return;
        }
        self.insert_text_at(point, Cow::Owned(clean));
    }

    /// Puts character data the DOM accepts at `point`: at the end of the text
    /// node just before it when there is one, and in a new text node
    /// otherwise.
    fn insert_text_at(&mut self, point: InsertionPoint, clean: Cow<'_, str>) {
        if clean.is_empty() {
            return;
        }
        let previous = match point.before {
            Some(reference) => self.document.previous_sibling(reference),
            None => self.document.last_child(point.parent),
        };
        if let Some(previous) = previous {
            if self.document.kind(previous) == Some(NodeKind::Text) {
                let result = self.document.append_data(previous, &clean);
                debug_assert!(
                    result.is_ok(),
                    "`previous` was just confirmed to be a Text node above, which always \
                     accepts more character data, and `clean` already passed through \
                     dom::character_data, so it is made only of characters the XML Char \
                     production allows: {result:?}"
                );
                return;
            }
        }
        let Ok(node) = self.document.create_text_node(clean.into_owned()) else {
            self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
            return;
        };
        self.insert_at(point, node);
    }

    /// "Insert a comment", optionally at an explicit position.
    pub(crate) fn insert_comment(&mut self, data: &str, position: Option<InsertionPoint>) {
        let clean = dom::comment_data(data);
        let rewritten = matches!(clean, std::borrow::Cow::Owned(_));
        if rewritten {
            self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
        }
        let Ok(node) = self.document.create_comment(clean.into_owned()) else {
            self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
            return;
        };
        if rewritten {
            self.record_original(node, data);
        }
        let point = match position {
            Some(point) => point,
            None => self.appropriate_place(None),
        };
        self.insert_at(point, node);
    }

    /// "Insert a processing instruction", optionally at an explicit position.
    pub(crate) fn insert_processing_instruction(
        &mut self,
        instruction: &ProcessingInstruction,
        position: Option<InsertionPoint>,
    ) {
        let data = dom::character_data(&instruction.data);
        if matches!(data, std::borrow::Cow::Owned(_)) {
            self.error(codes::UNREPRESENTABLE_CHARACTER_DATA);
        }
        let Ok(node) = self
            .document
            .create_processing_instruction(&instruction.target, data.into_owned())
        else {
            self.error(codes::UNREPRESENTABLE_NAME);
            return;
        };
        let point = match position {
            Some(point) => point,
            None => self.appropriate_place(None),
        };
        self.insert_at(point, node);
    }

    /// Inserts a comment or processing instruction token.
    pub(crate) fn insert_markup(&mut self, token: &Token, position: Option<InsertionPoint>) {
        match token {
            Token::Comment(data) => self.insert_comment(data, position),
            Token::ProcessingInstruction(instruction) => {
                self.insert_processing_instruction(instruction, position);
            }
            _ => {}
        }
    }

    /// The insertion point "at the end of the Document", used by the modes that
    /// run after the document element has been closed.
    pub(crate) fn document_end(&self) -> InsertionPoint {
        InsertionPoint {
            parent: self.document.root(),
            before: None,
        }
    }

    /// The insertion point at the end of the `html` element, used by the "after
    /// body" insertion mode.
    pub(crate) fn html_element_end(&self) -> InsertionPoint {
        InsertionPoint {
            parent: self
                .open
                .first()
                .map_or_else(|| self.document.root(), |node| node.id),
            before: None,
        }
    }
}

/// Turns tokenizer attributes into DOM attributes with no namespace, which is
/// what every HTML element gets.
pub(crate) fn plain_attributes(attributes: &[Attribute]) -> Vec<AdjustedAttribute> {
    attributes
        .iter()
        .map(|attribute| AdjustedAttribute {
            qualified_name: attribute.name.clone(),
            namespace: None,
            value: attribute.value.clone(),
        })
        .collect()
}
