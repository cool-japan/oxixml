//! Where an indented result is broken into lines.
//!
//! [Serialization 3.1](https://www.w3.org/TR/xslt-xquery-serialization-31/) lets a serializer add
//! and replace white space only where it is layout. For the `xml` method that is the content of an
//! element that has element children and no text (§5.1.4). The `html` and `xhtml` methods must not
//! change what a browser shows (§7.4.3, §6.1.4): they break lines next to block elements, but never
//! next to an inline element, nor anywhere in a formatted one.

use super::{TextStyle, Writer, XHTML_NAMESPACE};
use crate::names::XmlText as _;
use crate::output::OutputMethod;
use crate::tree::{ResultNode, ResultTree};
use oxixml_infoset::{ExpandedName, NodeKind};

/// The HTML elements that white space can be put next to: those that begin and end a line anyway,
/// and the parts of tables, lists of options and framesets, between which white space shows nowhere.
///
/// Every other element counts as inline: the phrasing elements of HTML5 and those of `%inline;` in
/// HTML 4.01, and what HTML does not know, which §7.1 treats like a `span`. An element that is not
/// rendered, as a `dialog` that is closed, is not here either: it does not keep apart what stands
/// on its two sides.
const BLOCK_ELEMENTS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "legend",
    "li",
    "listing",
    "main",
    "menu",
    "nav",
    "ol",
    "optgroup",
    "option",
    "p",
    "plaintext",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
    "xmp",
];

/// The elements that stand on lines of their own in the `head`. Elsewhere they are part of the line:
/// they are not rendered, and HTML5 has `link` and `meta` among its phrasing elements.
const HEAD_ELEMENTS: &[&str] = &["base", "link", "meta", "style", "title"];

/// The formatted elements of §7.4.3, and those that HTML had for preformatted text once.
const FORMATTED_ELEMENTS: &[&str] = &[
    "listing",
    "plaintext",
    "pre",
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
];

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const MATHML_NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";

/// The deepest level that the lines of a page are indented to.
///
/// What indentation takes grows with the square of the depth, and the `html` and `xhtml` methods
/// add it without being asked.
const DEEPEST_HTML_LEVEL: usize = 40;

/// What stands on one side of a place where a line may end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    /// A tag of the element around it, or the start or the end of the result.
    Edge,
    /// Something that white space can be put next to.
    Block,
    /// An element that is part of a line.
    Inline,
    /// A comment or a processing instruction in HTML, which is not there for the reader.
    Hidden,
}

impl Side {
    /// Whether a line may end between `self` and `next`. White space is put next to a block, or in
    /// the place of `space` that the result has there already.
    fn may_break(self, next: Self, space: bool) -> bool {
        self != Self::Inline
            && next != Self::Inline
            && (space || self == Self::Block || next == Self::Block)
    }
}

/// How far the content of an element, or the whole result, is laid out.
pub(super) struct Layout {
    /// How deep its lines are indented.
    level: usize,
    /// What was written last.
    previous: Side,
    /// The white space that comes next in the result. What follows it decides whether it stays.
    space: Vec<usize>,
    /// Whether this is the content of a `head` element.
    in_head: bool,
    /// How text is written there.
    text: TextStyle,
}

impl Layout {
    pub(super) const fn new(level: usize, previous: Side, in_head: bool, text: TextStyle) -> Self {
        Self {
            level,
            previous,
            space: Vec::new(),
            in_head,
            text,
        }
    }
}

/// Why the content of an element is written as it is, with everything below it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Kept {
    /// The element is a formatted one, or `suppress-indentation` names it.
    suppressed: bool,
    /// `xml:space="preserve"` is in force, which an element can end with `xml:space="default"`
    /// ([XML 1.0 §2.10](https://www.w3.org/TR/xml/#sec-white-space)).
    preserved: bool,
}

impl Writer<'_> {
    /// Whether the content `children` is laid out: it has no text, and `has_block`, or a child that
    /// is one, says that there is something to lay out.
    pub(super) fn is_laid_out(
        &self,
        tree: &ResultTree,
        children: &[usize],
        in_head: bool,
        mut has_block: bool,
    ) -> bool {
        if !self.indent || self.kept.suppressed || self.kept.preserved {
            return false;
        }
        for node in children.iter().filter_map(|child| tree.raw(*child)) {
            match node.kind() {
                NodeKind::Text if !self.is_space(node) => return false,
                NodeKind::Element => {
                    has_block = has_block || self.side(node, in_head) == Side::Block;
                }
                _ => {}
            }
        }
        has_block
    }

    /// Whether the node is white space, and none that a character map makes something else of.
    pub(super) fn is_space(&self, node: ResultNode<'_>) -> bool {
        let map = &self.properties.character_map;
        node.kind() == NodeKind::Text
            && node.value().is_xml_blank()
            && (map.is_empty() || !node.value().chars().any(|space| map.contains_key(&space)))
    }

    /// Comes to the child at `index` of content that is laid out. Returns whether it is written
    /// now, which white space is not.
    pub(super) fn reach(&mut self, tree: &ResultTree, layout: &mut Layout, index: usize) -> bool {
        let Some(node) = tree.raw(index) else {
            return false;
        };
        if node.kind() == NodeKind::Text {
            layout.space.push(index);
            return false;
        }
        let next = self.side(node, layout.in_head);
        self.gap(tree, layout, next);
        true
    }

    /// Ends the line before `next`, or writes the white space that the result has there.
    pub(super) fn gap(&mut self, tree: &ResultTree, layout: &mut Layout, next: Side) {
        if layout.previous.may_break(next, !layout.space.is_empty()) {
            layout.space.clear();
            if self.out.len() > self.start {
                self.out.push('\n');
            }
            self.push_indent(match next {
                Side::Edge => layout.level.saturating_sub(1),
                _ => layout.level,
            });
        } else {
            for node in layout.space.drain(..).filter_map(|index| tree.raw(index)) {
                self.text(node, layout.text);
            }
        }
        layout.previous = next;
    }

    fn push_indent(&mut self, level: usize) {
        let level = match self.writes_html() {
            true => level.min(DEEPEST_HTML_LEVEL),
            false => level,
        };
        for _ in 0..level {
            self.out.push_str("   ");
        }
    }

    /// What holds for the content of the element `node`, given what holds for the element.
    pub(super) fn kept_in(&self, tree: &ResultTree, node: ResultNode<'_>) -> Kept {
        if !self.indent {
            return self.kept;
        }
        Kept {
            suppressed: self.kept.suppressed
                || node.name().is_some_and(|name| {
                    self.is_suppressed(name) || (self.writes_html() && is_formatted(name))
                }),
            preserved: preserves_space(tree, node).unwrap_or(self.kept.preserved),
        }
    }

    /// Whether `suppress-indentation` names the element.
    ///
    /// The `html` and `xhtml` methods compare the names of HTML elements without regard to case,
    /// and take one in no namespace for one in the XHTML namespace. HTML 4 does not have the second
    /// rule, but nothing obliges a serializer to add white space.
    fn is_suppressed(&self, name: &ExpandedName) -> bool {
        self.properties.suppress_indentation.iter().any(|listed| {
            listed == name
                || (self.writes_html()
                    && is_html(listed)
                    && is_html(name)
                    && listed.local_name().eq_ignore_ascii_case(name.local_name()))
        })
    }

    /// What the node, which is no text, is to the white space next to it.
    fn side(&self, node: ResultNode<'_>, in_head: bool) -> Side {
        if !self.writes_html() {
            return Side::Block;
        }
        match (node.kind(), node.name()) {
            (NodeKind::Element, Some(name)) if is_block(name, in_head) => Side::Block,
            (NodeKind::Element, _) => Side::Inline,
            _ => Side::Hidden,
        }
    }

    pub(super) const fn writes_html(&self) -> bool {
        matches!(self.method, OutputMethod::Html | OutputMethod::Xhtml)
    }
}

/// Whether the name is one that HTML can have.
fn is_html(name: &ExpandedName) -> bool {
    matches!(name.namespace(), None | Some(XHTML_NAMESPACE))
}

fn is_one_of(names: &[&str], local: &str) -> bool {
    names.iter().any(|name| name.eq_ignore_ascii_case(local))
}

/// Whether white space can be put next to the element.
///
/// §7.1 has an element in another namespace written like a `div`, and one within it like one within
/// a `div`. HTML5 counts the outermost elements of SVG and MathML among its phrasing elements.
fn is_block(name: &ExpandedName, in_head: bool) -> bool {
    let local = name.local_name();
    match name.namespace() {
        None | Some(XHTML_NAMESPACE) => {
            is_one_of(BLOCK_ELEMENTS, local) || (in_head && is_one_of(HEAD_ELEMENTS, local))
        }
        Some(SVG_NAMESPACE) => local != "svg",
        Some(MATHML_NAMESPACE) => local != "math",
        Some(_) => true,
    }
}

/// Whether the white space in the element is part of a text that is shown: that of a formatted
/// element of HTML, of a text in SVG, where it separates the `tspan` elements, or of a token in
/// MathML.
fn is_formatted(name: &ExpandedName) -> bool {
    let local = name.local_name();
    match name.namespace() {
        None | Some(XHTML_NAMESPACE) => is_one_of(FORMATTED_ELEMENTS, local),
        Some(SVG_NAMESPACE) => matches!(local, "text" | "title" | "desc"),
        Some(MATHML_NAMESPACE) => matches!(local, "mi" | "mn" | "mo" | "ms" | "mtext"),
        Some(_) => false,
    }
}

/// What the `xml:space` attribute of the element says, if it has one.
fn preserves_space(tree: &ResultTree, node: ResultNode<'_>) -> Option<bool> {
    let attribute = node
        .attributes()
        .filter_map(|index| tree.raw(index))
        .find(|attribute| {
            attribute.name().is_some_and(|name| {
                name.namespace() == Some(oxixml_qname::XML_NAMESPACE)
                    && name.local_name() == "space"
            })
        })?;
    match attribute.value().xml_trim() {
        "preserve" => Some(true),
        "default" => Some(false),
        _ => None,
    }
}
