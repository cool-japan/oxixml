//! Building a [`Tree`] from XML text, via the [`oxixml_xml`] pull parser.

use super::builder::TreeBuilder;
use super::tree_impl::Tree;
use crate::error::{ErrorCode, XdmError};
use oxixml_qname::{ExpandedName, NameContext, NamespaceStack, NamespacesVersion};
use oxixml_xml::XmlVersion;
use oxixml_xml::events::{BytesStart, Event};
use oxixml_xml::reader::Reader;

/// How [`Tree::parse_str_with`] should turn XML text into a tree.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::{ParseOptions, Tree, XdmNode};
///
/// // Boundary whitespace is significant by default…
/// let kept = Tree::parse_str("<a>\n  <b/>\n</a>")?;
/// assert_eq!(kept.document_element().expect("root").children().len(), 3);
///
/// // …unless it is stripped.
/// let stripped = Tree::parse_str_with(
///     "<a>\n  <b/>\n</a>",
///     ParseOptions::default().strip_boundary_whitespace(true),
/// )?;
/// assert_eq!(stripped.document_element().expect("root").children().len(), 1);
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    document_uri: Option<String>,
    strip_boundary_whitespace: bool,
    namespaces_version: Option<NamespacesVersion>,
}

impl ParseOptions {
    /// Sets the document URI, which becomes the tree's `document-uri` property and seeds the
    /// base URI of every node.
    #[must_use]
    pub fn document_uri(mut self, uri: impl Into<String>) -> Self {
        self.document_uri = Some(uri.into());
        self
    }

    /// Drops text nodes that consist entirely of white space and have no non-whitespace sibling
    /// text — the "strip boundary whitespace" behaviour of XSLT's `xsl:strip-space` and of
    /// XQuery's default boundary-space policy.
    #[must_use]
    pub const fn strip_boundary_whitespace(mut self, strip: bool) -> Self {
        self.strip_boundary_whitespace = strip;
        self
    }

    /// Selects the version of Namespaces in XML whose rules apply. Defaults to
    /// [`NamespacesVersion::default`].
    #[must_use]
    pub const fn namespaces_version(mut self, version: NamespacesVersion) -> Self {
        self.namespaces_version = Some(version);
        self
    }
}

impl Tree {
    /// Parses `xml` into a tree, with well-formedness and namespace constraints enforced.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if `xml` is not a well-formed, namespace-well-formed XML
    /// document.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{Tree, XdmNode};
    ///
    /// let tree = Tree::parse_str(r#"<p xmlns="urn:x">hello <b>world</b></p>"#)?;
    /// let p = tree.document_element().expect("a document element");
    /// assert_eq!(
    ///     p.node_name().map(|name| name.to_string()).as_deref(),
    ///     Some("{urn:x}p")
    /// );
    /// assert_eq!(p.string_value(), "hello world");
    ///
    /// assert!(Tree::parse_str("<a><b></a>").is_err());
    /// assert!(Tree::parse_str("<a:b/>").is_err(), "the prefix is not bound");
    /// # Ok::<(), oxixml_infoset::XdmError>(())
    /// ```
    pub fn parse_str(xml: &str) -> Result<Self, XdmError> {
        Self::parse_str_with(xml, ParseOptions::default())
    }

    /// Parses `xml` into a tree under `options`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Fodc0006`] if `xml` is not a well-formed, namespace-well-formed XML
    /// document.
    pub fn parse_str_with(xml: &str, options: ParseOptions) -> Result<Self, XdmError> {
        Parser::new(xml, options).run()
    }
}

fn malformed(message: impl Into<String>) -> XdmError {
    XdmError::new(ErrorCode::Fodc0006, message)
}

/// Normalizes line endings per [XML 1.0 §2.11](https://www.w3.org/TR/xml/#sec-line-ends):
/// `\r\n` and a lone `\r` both become `\n`. The operation is idempotent.
fn normalize_line_endings(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(character);
        }
    }
    out
}

struct Parser<'a> {
    xml: &'a str,
    options: ParseOptions,
    builder: TreeBuilder,
    namespaces: NamespaceStack,
    depth: usize,
    /// Text accumulated since the last non-text event, together with whether any of it was
    /// non-whitespace or came from a CDATA section (both of which make it unstrippable).
    pending_text: String,
    pending_is_significant: bool,
    /// The version declared by the XML declaration, which decides how attribute values are
    /// normalized (XML 1.1 also folds `&#xD;` and friends).
    xml_version: XmlVersion,
}

impl<'a> Parser<'a> {
    fn new(xml: &'a str, options: ParseOptions) -> Self {
        let builder = match &options.document_uri {
            Some(uri) => TreeBuilder::with_document_uri(uri.clone()),
            None => TreeBuilder::new(),
        };
        let namespaces = NamespaceStack::new(options.namespaces_version.unwrap_or_default());
        Self {
            xml,
            options,
            builder,
            namespaces,
            depth: 0,
            pending_text: String::new(),
            pending_is_significant: false,
            xml_version: XmlVersion::default(),
        }
    }

    fn run(mut self) -> Result<Tree, XdmError> {
        let mut reader = Reader::from_str(self.xml);
        reader.config_mut().check_well_formedness = true;
        reader.config_mut().expand_empty_elements = false;
        loop {
            let event = reader
                .read_event()
                .map_err(|error| malformed(error.to_string()))?;
            match event {
                Event::Start(start) => {
                    self.flush_text()?;
                    self.open_element(&start)?;
                }
                Event::Empty(start) => {
                    self.flush_text()?;
                    self.open_element(&start)?;
                    self.close_element()?;
                }
                Event::End(_) => {
                    self.flush_text()?;
                    self.close_element()?;
                }
                Event::Text(text) => {
                    let decoded = text
                        .decode()
                        .map_err(|error| malformed(error.to_string()))?;
                    self.push_text(&normalize_line_endings(&decoded), false);
                }
                Event::CData(cdata) => {
                    let decoded = cdata
                        .decode()
                        .map_err(|error| malformed(error.to_string()))?;
                    self.push_text(&normalize_line_endings(&decoded), true);
                }
                Event::GeneralRef(reference) => {
                    let resolved = resolve_reference(&reference)?;
                    self.push_text(&resolved, true);
                }
                Event::Comment(comment) => {
                    self.flush_text()?;
                    let decoded = comment
                        .decode()
                        .map_err(|error| malformed(error.to_string()))?;
                    self.builder.comment(normalize_line_endings(&decoded))?;
                }
                Event::PI(instruction) => {
                    self.flush_text()?;
                    let target = std::str::from_utf8(instruction.target())
                        .map_err(|error| malformed(error.to_string()))?
                        .to_owned();
                    let content = std::str::from_utf8(instruction.content())
                        .map_err(|error| malformed(error.to_string()))?;
                    self.builder.processing_instruction(
                        target,
                        normalize_line_endings(content.strip_prefix(' ').unwrap_or(content)),
                    )?;
                }
                Event::Decl(declaration) => {
                    self.flush_text()?;
                    self.xml_version = declaration
                        .xml_version()
                        .map_err(|error| malformed(error.to_string()))?;
                }
                Event::DocType(_) => {
                    self.flush_text()?;
                }
                Event::Eof => {
                    self.flush_text()?;
                    break;
                }
            }
        }
        if self.depth != 0 {
            return Err(malformed("the document ends with unclosed elements"));
        }
        self.builder.build()
    }

    fn push_text(&mut self, text: &str, significant: bool) {
        if text.is_empty() {
            return;
        }
        self.pending_text.push_str(text);
        self.pending_is_significant |=
            significant || text.chars().any(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'));
    }

    fn flush_text(&mut self) -> Result<(), XdmError> {
        let text = std::mem::take(&mut self.pending_text);
        let significant = std::mem::take(&mut self.pending_is_significant);
        if text.is_empty() || self.depth == 0 {
            // Whitespace outside the document element is not part of the data model, and the
            // reader has already rejected anything else there.
            return Ok(());
        }
        if self.options.strip_boundary_whitespace && !significant {
            return Ok(());
        }
        self.builder.text(text)?;
        Ok(())
    }

    fn open_element(&mut self, start: &BytesStart<'_>) -> Result<(), XdmError> {
        self.namespaces.push_scope();

        // Namespace declarations must be processed before any name is resolved, because they
        // are in scope on the element that carries them.
        let mut declarations: Vec<(Option<String>, String)> = Vec::new();
        for attribute in start.attributes() {
            let attribute = attribute.map_err(|error| malformed(error.to_string()))?;
            let key = attribute.key.as_ref();
            let prefix = if key == b"xmlns" {
                None
            } else if let Some(rest) = key.strip_prefix(b"xmlns:".as_slice()) {
                Some(
                    std::str::from_utf8(rest)
                        .map_err(|error| malformed(error.to_string()))?
                        .to_owned(),
                )
            } else {
                continue;
            };
            let value = attribute
                .normalized_value(self.xml_version)
                .map_err(|error| malformed(error.to_string()))?
                .into_owned();
            self.namespaces
                .declare(prefix.as_deref(), &value)
                .map_err(|error| malformed(error.to_string()))?;
            declarations.push((prefix, value));
        }

        let name = self.resolve(start.name().as_ref(), NameContext::Element)?;
        self.builder.start_element(name)?;
        for (prefix, value) in declarations {
            self.builder.declare_namespace(prefix.as_deref(), &value)?;
        }

        for attribute in start.attributes() {
            let attribute = attribute.map_err(|error| malformed(error.to_string()))?;
            let key = attribute.key.as_ref();
            if key == b"xmlns" || key.starts_with(b"xmlns:".as_slice()) {
                continue;
            }
            let name = self.resolve(key, NameContext::Attribute)?;
            let value = attribute
                .normalized_value(self.xml_version)
                .map_err(|error| malformed(error.to_string()))?;
            self.builder.attribute(name, value.into_owned())?;
        }

        self.depth += 1;
        Ok(())
    }

    fn close_element(&mut self) -> Result<(), XdmError> {
        self.builder.end_element()?;
        self.namespaces.pop_scope();
        self.depth = self.depth.saturating_sub(1);
        Ok(())
    }

    /// Expands a lexical name, *retaining* the prefix it was written with.
    ///
    /// XDM 3.1 §5.4 keeps the prefix as a third component of a node's name so that
    /// `fn:node-name` and `fn:prefix-from-QName` can report the spelling the document used. The
    /// prefix takes no part in equality, so name tests and comparisons are unaffected.
    fn resolve(&self, name: &[u8], context: NameContext) -> Result<ExpandedName, XdmError> {
        let name = std::str::from_utf8(name).map_err(|error| malformed(error.to_string()))?;
        let expanded = self
            .namespaces
            .resolve_qname(name, context)
            .map_err(|error| malformed(error.to_string()))?;
        Ok(match name.split_once(':') {
            Some((prefix, _)) => expanded.with_prefix(prefix),
            None => expanded,
        })
    }
}

/// Resolves a `&...;` reference: character references and the five predefined general entities
/// are expanded; anything else is an error, because this crate does not process a DTD.
fn resolve_reference(reference: &oxixml_xml::events::BytesRef<'_>) -> Result<String, XdmError> {
    if let Some(character) = reference
        .resolve_char_ref()
        .map_err(|error| malformed(error.to_string()))?
    {
        return Ok(character.to_string());
    }
    let name = reference
        .decode()
        .map_err(|error| malformed(error.to_string()))?;
    match name.as_ref() {
        "lt" => Ok("<".to_owned()),
        "gt" => Ok(">".to_owned()),
        "amp" => Ok("&".to_owned()),
        "apos" => Ok("'".to_owned()),
        "quot" => Ok("\"".to_owned()),
        other => Err(malformed(format!(
            "the general entity `{other}` is not declared; this crate expands only character \
             references and the five predefined entities"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{NodeKind, XdmNode};

    #[test]
    fn namespaces_are_resolved_for_elements_and_attributes() -> Result<(), XdmError> {
        let tree = Tree::parse_str(
            r#"<root xmlns="urn:default" xmlns:p="urn:p" p:a="1" b="2"><p:child/></root>"#,
        )?;
        let root = tree.document_element().expect("a document element");
        assert_eq!(
            root.node_name().map(|name| name.to_string()).as_deref(),
            Some("{urn:default}root")
        );

        let attribute_names: Vec<_> = root
            .attributes()
            .iter()
            .filter_map(XdmNode::node_name)
            .map(|name| name.to_string())
            .collect();
        assert_eq!(attribute_names, ["{urn:p}a", "b"]);

        let child = root.children().first().cloned().expect("one child");
        assert_eq!(
            child.node_name().map(|name| name.to_string()).as_deref(),
            Some("{urn:p}child")
        );
        Ok(())
    }

    #[test]
    fn namespace_nodes_are_inherited() -> Result<(), XdmError> {
        let tree = Tree::parse_str(r#"<a xmlns:p="urn:p"><b xmlns:q="urn:q"><c/></b></a>"#)?;
        let a = tree.document_element().expect("a document element");
        let b = a.children().first().cloned().expect("one child");
        let c = b.children().first().cloned().expect("one grandchild");

        let prefixes = |node: &crate::node::NodeRef| -> Vec<String> {
            node.namespaces()
                .iter()
                .filter_map(XdmNode::node_name)
                .map(|name| name.local_name().to_owned())
                .collect()
        };
        assert_eq!(prefixes(&a), ["p", "xml"]);
        assert_eq!(prefixes(&b), ["p", "q", "xml"]);
        assert_eq!(prefixes(&c), ["p", "q", "xml"]);
        Ok(())
    }

    #[test]
    fn entities_and_cdata_merge_into_one_text_node() -> Result<(), XdmError> {
        let tree = Tree::parse_str("<a>x &amp; y<![CDATA[ & z]]>&#65;</a>")?;
        let a = tree.document_element().expect("a document element");
        assert_eq!(a.children().len(), 1, "no adjacent text nodes");
        assert_eq!(a.string_value(), "x & y & zA");
        assert_eq!(a.children()[0].node_kind(), NodeKind::Text);
        Ok(())
    }

    #[test]
    fn undeclared_entities_and_prefixes_are_errors() {
        assert!(Tree::parse_str("<a>&nope;</a>").is_err());
        assert!(Tree::parse_str("<p:a/>").is_err());
        assert!(Tree::parse_str("<a></b>").is_err());
        assert!(Tree::parse_str("<a/><b/>").is_err());
    }

    #[test]
    fn comments_and_processing_instructions_survive() -> Result<(), XdmError> {
        let tree = Tree::parse_str("<?xml version='1.0'?><!--top--><a><?target data?></a>")?;
        let root_children = tree.root().children();
        assert_eq!(root_children.len(), 2);
        assert_eq!(root_children[0].node_kind(), NodeKind::Comment);
        assert_eq!(root_children[0].string_value(), "top");

        let a = tree.document_element().expect("a document element");
        let instruction = a.children().first().cloned().expect("one child");
        assert_eq!(instruction.node_kind(), NodeKind::ProcessingInstruction);
        assert_eq!(
            instruction
                .node_name()
                .map(|name| name.local_name().to_owned())
                .as_deref(),
            Some("target")
        );
        assert_eq!(instruction.string_value(), "data");
        Ok(())
    }

    #[test]
    fn line_endings_are_normalized() -> Result<(), XdmError> {
        let tree = Tree::parse_str("<a>one\r\ntwo\rthree</a>")?;
        assert_eq!(
            tree.document_element().expect("root").string_value(),
            "one\ntwo\nthree"
        );
        assert_eq!(
            normalize_line_endings("no carriage returns"),
            "no carriage returns"
        );
        Ok(())
    }

    #[test]
    fn boundary_whitespace_stripping_is_opt_in() -> Result<(), XdmError> {
        let xml = "<a>\n  <b>text</b>\n  <c> </c>\n</a>";
        let kept = Tree::parse_str(xml)?;
        assert_eq!(kept.document_element().expect("root").children().len(), 5);

        let stripped =
            Tree::parse_str_with(xml, ParseOptions::default().strip_boundary_whitespace(true))?;
        let a = stripped.document_element().expect("root");
        assert_eq!(a.children().len(), 2);
        assert_eq!(a.string_value(), "text");
        Ok(())
    }

    #[test]
    fn document_uri_seeds_the_base_uri() -> Result<(), XdmError> {
        let tree = Tree::parse_str_with(
            "<a/>",
            ParseOptions::default().document_uri("http://example.com/d.xml"),
        )?;
        assert_eq!(tree.document_uri(), Some("http://example.com/d.xml"));
        assert_eq!(
            tree.document_element().expect("root").base_uri().as_deref(),
            Some("http://example.com/d.xml")
        );
        assert_eq!(
            tree.root().document_uri().as_deref(),
            Some("http://example.com/d.xml")
        );
        Ok(())
    }
}
