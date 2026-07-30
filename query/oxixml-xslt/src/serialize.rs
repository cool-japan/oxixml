//! Turning a [`ResultTree`] into text, under a set of [`OutputProperties`].
//!
//! This is the serializer of
//! [XSLT and XQuery Serialization 3.1](https://www.w3.org/TR/xslt-xquery-serialization-31/):
//! the `xml`, `xhtml`, `html` and `text` output methods, the XML declaration and document type
//! declaration, CDATA sections, indentation, character maps, and the escaping rules — including
//! the `disable-output-escaping` flag XSLT 1.0 puts on individual text nodes.

use crate::output::{OutputMethod, OutputProperties, Standalone};
use crate::tree::ResultTree;
use oxixml_infoset::{ExpandedName, NodeKind};

/// The HTML elements written without an end tag.
const HTML_VOID_ELEMENTS: &[&str] = &[
    "area", "base", "basefont", "br", "col", "embed", "frame", "hr", "img", "input", "isindex",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

/// The HTML elements whose content is CDATA and is therefore never escaped.
const HTML_RAW_TEXT_ELEMENTS: &[&str] = &["script", "style"];

/// The HTML attributes that are written minimized when their value equals their name.
const HTML_BOOLEAN_ATTRIBUTES: &[&str] = &[
    "checked", "compact", "declare", "defer", "disabled", "ismap", "multiple", "nohref",
    "noresize", "noshade", "nowrap", "readonly", "selected",
];

/// The `(element, attribute)` pairs whose values are URIs, for `escape-uri-attributes`.
const HTML_URI_ATTRIBUTES: &[(&str, &str)] = &[
    ("a", "href"),
    ("area", "href"),
    ("base", "href"),
    ("blockquote", "cite"),
    ("del", "cite"),
    ("form", "action"),
    ("frame", "longdesc"),
    ("frame", "src"),
    ("head", "profile"),
    ("iframe", "longdesc"),
    ("iframe", "src"),
    ("img", "longdesc"),
    ("img", "src"),
    ("img", "usemap"),
    ("input", "src"),
    ("input", "usemap"),
    ("ins", "cite"),
    ("link", "href"),
    ("object", "classid"),
    ("object", "codebase"),
    ("object", "data"),
    ("object", "usemap"),
    ("q", "cite"),
    ("script", "src"),
];

/// Serializes `tree` under `properties`.
///
/// # Examples
///
/// ```
/// use oxixml_xslt::{OutputProperties, Stylesheet};
/// use oxixml_infoset::Tree;
///
/// let stylesheet = Tree::parse_str(
///     r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
///          <xsl:template match="/"><out/></xsl:template>
///        </xsl:stylesheet>"#,
/// )?;
/// let compiled = Stylesheet::compile(&stylesheet.root())?;
/// let text = compiled.transform_to_string(&Tree::parse_str("<in/>")?.root())?;
/// assert!(text.ends_with("<out/>"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn serialize(tree: &ResultTree, properties: &OutputProperties) -> String {
    let method = effective_method(tree, properties);
    let mut writer = Writer {
        out: String::new(),
        properties,
        method,
        scope: vec![(
            Some("xml".to_owned()),
            oxixml_qname::XML_NAMESPACE.to_owned(),
        )],
    };
    writer.document(tree);
    writer.out
}

/// Applies the `normalization-form` serialization parameter to the serialized result.
///
/// [XSLT and XQuery Serialization 3.1 §3](https://www.w3.org/TR/xslt-xquery-serialization-31/#serparam-normalization-form)
/// names the four Unicode normalization forms plus `none`; `fully-normalized` is a documented
/// gap and is treated as `none`.
#[must_use]
fn normalize(text: String, form: Option<&str>) -> String {
    match form.map(str::trim) {
        Some("NFC") => oxixml_unicode::norm::nfc(&text),
        Some("NFD") => oxixml_unicode::norm::nfd(&text),
        Some("NFKC") => oxixml_unicode::norm::nfkc(&text),
        Some("NFKD") => oxixml_unicode::norm::nfkd(&text),
        _ => text,
    }
}

/// Applies the specification's method-sniffing rule: an unspecified method is `html` when the
/// first element written is `html` in no namespace.
fn effective_method(tree: &ResultTree, properties: &OutputProperties) -> OutputMethod {
    if properties.method_specified {
        return properties.method;
    }
    for index in tree.root_children() {
        let Some(node) = tree.raw(index) else {
            continue;
        };
        match node.kind {
            NodeKind::Element => {
                let is_html = node.name.as_ref().is_some_and(|name| {
                    name.namespace().is_none() && name.local_name().eq_ignore_ascii_case("html")
                });
                return if is_html {
                    OutputMethod::Html
                } else {
                    OutputMethod::Xml
                };
            }
            NodeKind::Text if !node.value.trim().is_empty() => return OutputMethod::Xml,
            _ => {}
        }
    }
    OutputMethod::Xml
}

struct Writer<'a> {
    out: String,
    properties: &'a OutputProperties,
    method: OutputMethod,
    /// The namespace bindings an ancestor already declared, so that only the ones a start tag
    /// actually changes are written out.
    scope: Vec<(Option<String>, String)>,
}

/// The namespace the `xhtml` output method treats as HTML.
const XHTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";

impl Writer<'_> {
    fn document(&mut self, tree: &ResultTree) {
        if self.properties.byte_order_mark {
            self.out.push('\u{feff}');
        }
        if self.method == OutputMethod::Text {
            self.text_only(tree, 0);
            return;
        }
        self.declaration();
        let children = self.visible_children(tree, 0);
        let indent = self.properties.indent && self.indentable(tree, &children);
        // The document type declaration goes immediately before the first element, so any
        // comment or processing instruction the result starts with precedes it.
        let first_element = children.iter().position(|index| {
            tree.raw(*index)
                .is_some_and(|node| node.kind == NodeKind::Element)
        });
        for (position, index) in children.iter().enumerate() {
            if indent && position > 0 {
                self.out.push('\n');
            }
            if first_element == Some(position) {
                self.doctype(tree, *index);
            }
            self.node(tree, *index, 0, indent);
        }
        if self.properties.indent && !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    fn declaration(&mut self) {
        if self.method == OutputMethod::Html || self.properties.omit_xml_declaration {
            return;
        }
        self.out.push_str("<?xml version=\"");
        self.out.push_str(self.properties.xml_version());
        self.out.push_str("\" encoding=\"");
        self.out.push_str(&self.properties.encoding);
        self.out.push('"');
        match self.properties.standalone {
            Standalone::Omit => {}
            Standalone::Yes => self.out.push_str(" standalone=\"yes\""),
            Standalone::No => self.out.push_str(" standalone=\"no\""),
        }
        self.out.push_str("?>");
        // Saxon and the suite's expected serializations put the declaration and the document
        // element on one line unless indentation was asked for.
        if self.properties.indent {
            self.out.push('\n');
        }
    }

    /// Writes the document type declaration for the document element at `index`.
    ///
    /// [Serialization 3.1 §5](https://www.w3.org/TR/xslt-xquery-serialization-31/) makes
    /// `doctype-system` the trigger: `doctype-public` on its own is ignored. The `html` and
    /// `xhtml` methods add one more case — an HTML version of 5 or later writes the bare
    /// `<!DOCTYPE html>` that HTML5 defines.
    fn doctype(&mut self, tree: &ResultTree, index: usize) {
        let public = self.properties.doctype_public.as_deref();
        let system = self.properties.doctype_system.as_deref();
        let Some(node) = tree.raw(index) else { return };
        let name = qualified_name(node.prefix.as_deref(), node.name.as_ref());
        match system {
            Some(system) => {
                self.out.push_str("<!DOCTYPE ");
                self.out.push_str(&name);
                match public {
                    Some(public) => {
                        self.out
                            .push_str(&format!(" PUBLIC {} {}", quoted(public), quoted(system)))
                    }
                    None => self.out.push_str(&format!(" SYSTEM {}", quoted(system))),
                }
                self.out.push_str(">\n");
            }
            None => {
                if !matches!(self.method, OutputMethod::Html | OutputMethod::Xhtml)
                    || !self.properties.wants_html5_doctype()
                {
                    return;
                }
                // Serialization 3.1 §7.1: the HTML5 document type declaration goes in front of
                // an `html` document element only. `output-0215`, whose document element is
                // `html` in an alien namespace, asserts that no `DOCTYPE` appears at all.
                let qualifies = node.name.as_ref().is_some_and(|name| {
                    name.local_name().eq_ignore_ascii_case("html")
                        && match self.method {
                            OutputMethod::Xhtml => name.namespace() == Some(XHTML_NAMESPACE),
                            _ => matches!(name.namespace(), None | Some(XHTML_NAMESPACE)),
                        }
                });
                if !qualifies {
                    return;
                }
                // The HTML5 document type declaration is the fixed string `<!DOCTYPE html>`;
                // a prefix the result tree carried on its `html` element plays no part in it.
                let name = match self.method {
                    OutputMethod::Xhtml => node
                        .name
                        .as_ref()
                        .map(ExpandedName::local_name)
                        .unwrap_or(&name)
                        .to_owned(),
                    _ => name,
                };
                self.out.push_str(&format!("<!DOCTYPE {name}>\n"));
            }
        }
    }

    fn text_only(&mut self, tree: &ResultTree, index: usize) {
        let Some(node) = tree.raw(index) else { return };
        match node.kind {
            NodeKind::Text => {
                let text = self.prepare_raw(&node.value);
                self.out.push_str(&text);
            }
            NodeKind::Document | NodeKind::Element => {
                for child in &node.children {
                    self.text_only(tree, *child);
                }
            }
            _ => {}
        }
    }

    /// The children that survive indentation, with whitespace-only text dropped when the
    /// element is being indented.
    fn visible_children(&self, tree: &ResultTree, index: usize) -> Vec<usize> {
        let Some(node) = tree.raw(index) else {
            return Vec::new();
        };
        if !self.properties.indent {
            return node.children.clone();
        }
        let has_significant_text = node.children.iter().any(|child| {
            tree.raw(*child)
                .is_some_and(|data| data.kind == NodeKind::Text && !data.value.trim().is_empty())
        });
        if has_significant_text {
            return node.children.clone();
        }
        node.children
            .iter()
            .copied()
            .filter(|child| {
                tree.raw(*child)
                    .is_some_and(|data| data.kind != NodeKind::Text)
            })
            .collect()
    }

    /// Whether an element's children may be laid out one per line.
    fn indentable(&self, tree: &ResultTree, children: &[usize]) -> bool {
        !children.is_empty()
            && children.iter().all(|child| {
                tree.raw(*child)
                    .is_some_and(|data| data.kind != NodeKind::Text)
            })
    }

    fn node(&mut self, tree: &ResultTree, index: usize, depth: usize, indented: bool) {
        let Some(node) = tree.raw(index) else { return };
        if indented {
            self.push_indent(depth);
        }
        match node.kind {
            NodeKind::Element => self.element(tree, index, depth),
            NodeKind::Text => {
                if node.unescaped {
                    self.out.push_str(&self.prepare_raw(&node.value));
                } else {
                    self.out.push_str(&self.escape_text(&node.value));
                }
            }
            NodeKind::Comment => {
                self.out.push_str("<!--");
                self.out.push_str(&node.value);
                self.out.push_str("-->");
            }
            NodeKind::ProcessingInstruction => {
                let target = node
                    .name
                    .as_ref()
                    .map(ExpandedName::local_name)
                    .unwrap_or_default();
                self.out.push_str("<?");
                self.out.push_str(target);
                if !node.value.is_empty() {
                    self.out.push(' ');
                    self.out.push_str(&node.value);
                }
                self.out.push_str(if self.method == OutputMethod::Html {
                    ">"
                } else {
                    "?>"
                });
            }
            NodeKind::Document => {
                for child in node.children.clone() {
                    self.node(tree, child, depth, false);
                }
            }
            NodeKind::Attribute | NodeKind::Namespace => {}
        }
    }

    fn element(&mut self, tree: &ResultTree, index: usize, depth: usize) {
        let Some(node) = tree.raw(index) else { return };
        // Serialization 3.1 §7 (as amended by the resolution of W3C bug 20261): the XHTML
        // output method with `html-version` 5 writes markup an HTML5 parser can read, and an
        // HTML5 parser has no notion of namespace prefixes. Every element is therefore
        // serialized unprefixed, with its namespace supplied as the default declaration —
        // `<h:html xmlns:h="…xhtml">` comes out as `<html xmlns="…xhtml">`.
        // Only the three namespaces an HTML5 parser understands without a prefix qualify;
        // `output-0215` keeps `<z:html xmlns:z="http://www.example.com/not-xhtml">` prefixed
        // precisely because an alien namespace has no unprefixed HTML5 spelling.
        let unprefixed = self.method == OutputMethod::Xhtml
            && self.properties.wants_html5_doctype()
            && node
                .name
                .as_ref()
                .and_then(ExpandedName::namespace)
                .is_some_and(is_html5_namespace);
        let name = if unprefixed {
            node.name
                .as_ref()
                .map(ExpandedName::local_name)
                .unwrap_or_default()
                .to_owned()
        } else {
            qualified_name(node.prefix.as_deref(), node.name.as_ref())
        };
        let local = node
            .name
            .as_ref()
            .map(ExpandedName::local_name)
            .unwrap_or_default()
            .to_owned();
        // The `html` method treats elements in no namespace as HTML; the `xhtml` method treats
        // elements in the XHTML namespace as HTML. Accepting either under both methods is what
        // a result tree built by a stylesheet that declares `xmlns="…xhtml"` needs.
        let html_element = node.name.as_ref().is_some_and(|name| {
            matches!(name.namespace(), None | Some(XHTML_NAMESPACE))
                && matches!(self.method, OutputMethod::Html | OutputMethod::Xhtml)
        });
        self.out.push('<');
        self.out.push_str(&name);

        let outer = self.scope.len();
        if unprefixed && let Some(uri) = node.name.as_ref().and_then(ExpandedName::namespace) {
            let already = self
                .scope
                .iter()
                .any(|(bound, bound_uri)| bound.is_none() && bound_uri == uri);
            if !already {
                self.scope.push((None, uri.to_owned()));
                self.out.push_str(" xmlns=\"");
                self.out.push_str(&self.escape_markup(uri));
                self.out.push('"');
            }
        }
        for namespace in node.namespaces.clone() {
            let Some(binding) = tree.raw(namespace) else {
                continue;
            };
            let prefix = binding.name.as_ref().map(ExpandedName::local_name);
            if prefix == Some("xml") {
                continue;
            }
            // A prefix an unprefixed serialization never uses is not declared; only a prefix
            // one of this element's attributes actually carries survives.
            if unprefixed
                && prefix.is_some()
                && !node.attributes.iter().any(|attribute| {
                    tree.raw(*attribute)
                        .is_some_and(|data| data.prefix.as_deref() == prefix)
                })
            {
                continue;
            }
            let owned = prefix.map(str::to_owned);
            let already = self
                .scope
                .iter()
                .any(|(bound, uri)| bound.as_deref() == prefix && *uri == binding.value);
            self.scope.push((owned.clone(), binding.value.clone()));
            if already || self.method == OutputMethod::Html {
                continue;
            }
            match prefix {
                Some(prefix) => {
                    self.out.push_str(&format!(" xmlns:{prefix}=\""));
                }
                None => self.out.push_str(" xmlns=\""),
            }
            self.out.push_str(&self.escape_markup(&binding.value));
            self.out.push('"');
        }

        for attribute in node.attributes.clone() {
            let Some(data) = tree.raw(attribute) else {
                continue;
            };
            let attribute_name = qualified_name(data.prefix.as_deref(), data.name.as_ref());
            if self.method == OutputMethod::Html
                && HTML_BOOLEAN_ATTRIBUTES.contains(&attribute_name.to_ascii_lowercase().as_str())
                && data.value.eq_ignore_ascii_case(&attribute_name)
            {
                self.out.push(' ');
                self.out.push_str(&attribute_name);
                continue;
            }
            // Serialization 3.1 §5.1.5 and the resolution of CR bug 2459: URI escaping
            // happens on the attribute's own value, and the character map is applied
            // afterwards, as part of writing the escaped value out.
            let mut value = data.value.clone();
            if html_element
                && self.properties.escape_uri_attributes
                && is_uri_attribute(&local, &attribute_name)
            {
                value = escape_uri(&value);
            }
            self.out.push(' ');
            self.out.push_str(&attribute_name);
            self.out.push_str("=\"");
            if data.unescaped {
                self.out.push_str(&self.prepare_raw(&value));
            } else {
                self.out.push_str(&self.escape_attribute(&value));
            }
            self.out.push('"');
        }

        let html_void =
            html_element && HTML_VOID_ELEMENTS.contains(&local.to_ascii_lowercase().as_str());
        let mut children = self.visible_children(tree, index);
        // `include-content-type` replaces any `<meta http-equiv="Content-Type">` the stylesheet
        // wrote with one naming the encoding actually used.
        let inject_content_type = html_element
            && self.properties.include_content_type
            && local.eq_ignore_ascii_case("head");
        if inject_content_type {
            children.retain(|child| !self.is_content_type_meta(tree, *child));
        }

        if children.is_empty() && !inject_content_type {
            match self.method {
                OutputMethod::Html => {
                    self.out.push('>');
                    if !html_void {
                        self.out.push_str(&format!("</{name}>"));
                    }
                }
                OutputMethod::Xhtml if html_void => self.out.push_str(" />"),
                OutputMethod::Xhtml => self.out.push_str(&format!("></{name}>")),
                _ => self.out.push_str("/>"),
            }
            self.scope.truncate(outer);
            return;
        }
        self.out.push('>');

        if inject_content_type {
            self.content_type_meta();
        }
        let raw_text =
            html_element && HTML_RAW_TEXT_ELEMENTS.contains(&local.to_ascii_lowercase().as_str());
        let cdata = node
            .name
            .as_ref()
            .is_some_and(|name| self.properties.is_cdata_element(name));
        let indent = self.properties.indent
            && self.indentable(tree, &children)
            && !self.suppressed(node.name.as_ref());

        for child in &children {
            if indent {
                self.out.push('\n');
            }
            if raw_text
                && let Some(data) = tree.raw(*child)
                && data.kind == NodeKind::Text
            {
                self.out.push_str(&self.prepare_raw(&data.value));
                continue;
            }
            if cdata
                && let Some(data) = tree.raw(*child)
                && data.kind == NodeKind::Text
            {
                // Serialization 3.1 §5.1.6 applies a character map to a text node only where
                // the text is escaped; the content of a CDATA section is written verbatim, so
                // `output-0115c` asserts that the map leaves it alone.
                self.write_cdata(&self.normalized(&data.value));
                continue;
            }
            self.node(tree, *child, depth + 1, indent);
        }
        if indent {
            self.out.push('\n');
            self.push_indent(depth);
        }
        self.out.push_str(&format!("</{name}>"));
        self.scope.truncate(outer);
    }

    /// Whether the node is a `meta` element that states the content type, which
    /// `include-content-type` replaces with one naming the encoding actually used.
    fn is_content_type_meta(&self, tree: &ResultTree, index: usize) -> bool {
        let Some(node) = tree.raw(index) else {
            return false;
        };
        if node.kind != NodeKind::Element {
            return false;
        }
        let is_meta = node.name.as_ref().is_some_and(|name| {
            matches!(name.namespace(), None | Some(XHTML_NAMESPACE))
                && name.local_name().eq_ignore_ascii_case("meta")
        });
        if !is_meta {
            return false;
        }
        node.attributes.iter().any(|attribute| {
            tree.raw(*attribute).is_some_and(|data| {
                data.name
                    .as_ref()
                    .is_some_and(|name| name.local_name().eq_ignore_ascii_case("http-equiv"))
                    && data.value.trim().eq_ignore_ascii_case("content-type")
            })
        })
    }

    /// Writes the `meta` element `include-content-type` asks for.
    fn content_type_meta(&mut self) {
        let media = self.properties.effective_media_type().to_owned();
        let encoding = self.properties.encoding.clone();
        // `character-map-017` notes that the map does reach the generated `meta` element:
        // "Not very desirable but that's what the spec says."
        let content = self.prepare_raw(&format!("{media}; charset={encoding}"));
        self.out.push_str(&format!(
            "<meta http-equiv=\"Content-Type\" content=\"{content}\""
        ));
        self.out.push_str(if self.method == OutputMethod::Xhtml {
            " />"
        } else {
            ">"
        });
    }

    fn suppressed(&self, name: Option<&ExpandedName>) -> bool {
        name.is_some_and(|name| self.properties.suppress_indentation.contains(name))
    }

    fn push_indent(&mut self, depth: usize) {
        for _ in 0..depth {
            self.out.push_str("   ");
        }
    }

    /// Writes a CDATA section, splitting it around any `]]>` the text contains and around any
    /// character the output encoding cannot represent.
    fn write_cdata(&mut self, text: &str) {
        let escaped = text
            .split("]]>")
            .collect::<Vec<_>>()
            .join("]]]]><![CDATA[>");
        let mut open = false;
        for character in escaped.chars() {
            if self.representable(character) {
                if !open {
                    self.out.push_str("<![CDATA[");
                    open = true;
                }
                self.out.push(character);
                continue;
            }
            if open {
                self.out.push_str("]]>");
                open = false;
            }
            self.out.push_str(&format!("&#{};", character as u32));
        }
        if open {
            self.out.push_str("]]>");
        }
    }

    /// Whether the output encoding can represent the character; anything else is written as a
    /// numeric character reference.
    fn representable(&self, character: char) -> bool {
        match self.properties.encoding.to_ascii_uppercase().as_str() {
            "US-ASCII" | "ASCII" | "ANSI_X3.4-1968" => character.is_ascii(),
            "ISO-8859-1" | "LATIN1" | "ISO_8859-1" => (character as u32) < 0x100,
            _ => true,
        }
    }

    /// Applies the `normalization-form` serialization parameter to a run of content.
    ///
    /// Normalization has to happen *before* escaping, so that a character the encoding cannot
    /// represent is written as a reference to the normalized code point rather than to the one
    /// the tree happened to hold — see `output-0115d`, which normalizes to NFD and expects the
    /// decomposed `c` to stay inside the CDATA section with only the combining cedilla
    /// escaped.
    fn normalized(&self, text: &str) -> String {
        match self.properties.normalization_form.as_deref() {
            None => text.to_owned(),
            Some(form) => normalize(text.to_owned(), Some(form)),
        }
    }

    /// Splits `text` into the runs a character map leaves alone and the replacements it
    /// substitutes.
    ///
    /// [Serialization 3.1 §5.1.6](https://www.w3.org/TR/xslt-xquery-serialization-31/#character-maps)
    /// makes a replacement immune to everything that follows: it is neither escaped nor
    /// Unicode-normalized. `character-map-028` pins the consequence down — with
    /// `normalization-form="NFD"` and a map from `c` to `#ç#`, the `ç` the *map* produced stays
    /// composed while the `ç` the *source* held is decomposed.
    fn runs(&self, text: &str) -> Vec<(bool, String)> {
        if self.properties.character_map.is_empty() {
            return vec![(false, text.to_owned())];
        }
        let mut out: Vec<(bool, String)> = Vec::new();
        for character in text.chars() {
            let (replacement, piece) = match self.properties.character_map.get(&character) {
                Some(replacement) => (true, replacement.clone()),
                None => (false, character.to_string()),
            };
            match out.last_mut() {
                Some((kind, run)) if *kind == replacement => run.push_str(&piece),
                _ => out.push((replacement, piece)),
            }
        }
        out
    }

    /// Writes content out the way a text node or an attribute value needs it: character-map
    /// replacements verbatim, everything else normalized and then escaped.
    fn prepare(&self, text: &str, escape: fn(&Self, &str) -> String) -> String {
        let mut out = String::with_capacity(text.len());
        for (replacement, run) in self.runs(text) {
            if replacement {
                out.push_str(&run);
                continue;
            }
            out.push_str(&escape(self, &self.normalized(&run)));
        }
        out
    }

    /// The same, for text that is written without escaping — `disable-output-escaping`, and
    /// the content of an HTML `script` or `style` element.
    fn prepare_raw(&self, text: &str) -> String {
        self.prepare(text, |_, run| run.to_owned())
    }

    /// Escapes a text node.
    fn escape_text(&self, text: &str) -> String {
        self.prepare(text, Self::escape_text_run)
    }

    fn escape_text_run(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for character in text.chars() {
            match character {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '\r' => out.push_str("&#xD;"),
                other if !self.representable(other) => {
                    out.push_str(&format!("&#{};", other as u32));
                }
                other => out.push(other),
            }
        }
        out
    }

    /// Escapes an attribute value.
    fn escape_attribute(&self, text: &str) -> String {
        self.prepare(text, Self::escape_attribute_run)
    }

    /// Escapes a value a character map must not reach: a namespace URI, which is markup rather
    /// than content, so `character-map-017` expects `http://www.w3.org/1999/xhtml` to survive a
    /// map that rewrites `x`.
    fn escape_markup(&self, text: &str) -> String {
        self.escape_attribute_run(text)
    }

    fn escape_attribute_run(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for character in text.chars() {
            match character {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' if self.method.is_xml_like() => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\n' => out.push_str("&#xA;"),
                '\r' => out.push_str("&#xD;"),
                '\t' => out.push_str("&#x9;"),
                other if !self.representable(other) => {
                    out.push_str(&format!("&#{};", other as u32));
                }
                other => out.push(other),
            }
        }
        out
    }
}

/// The namespaces the HTML5 syntax spells without a prefix.
fn is_html5_namespace(uri: &str) -> bool {
    matches!(
        uri,
        XHTML_NAMESPACE | "http://www.w3.org/2000/svg" | "http://www.w3.org/1998/Math/MathML"
    )
}

fn is_uri_attribute(element: &str, attribute: &str) -> bool {
    HTML_URI_ATTRIBUTES.iter().any(|(owner, name)| {
        owner.eq_ignore_ascii_case(element) && name.eq_ignore_ascii_case(attribute)
    })
}

/// Percent-encodes the characters `escape-uri-attributes` requires, leaving an existing escape
/// sequence alone.
fn escape_uri(value: &str) -> String {
    // The escaped octets are those of the URI in Unicode Normalization Form C, so that a
    // decomposed `å` and a precomposed one escape alike.
    let value = &oxixml_unicode::norm::nfc(value);
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_ascii()
            && !matches!(
                character,
                ' ' | '<' | '>' | '"' | '{' | '}' | '|' | '\\' | '^' | '`'
            )
        {
            out.push(character);
            continue;
        }
        let mut buffer = [0_u8; 4];
        for byte in character.encode_utf8(&mut buffer).as_bytes() {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Quotes an external identifier, switching to apostrophes when it contains a quotation mark.
fn quoted(value: &str) -> String {
    if value.contains('"') {
        return format!("'{value}'");
    }
    format!("\"{value}\"")
}

/// Reassembles `prefix:local` for output.
fn qualified_name(prefix: Option<&str>, name: Option<&ExpandedName>) -> String {
    let local = name.map(ExpandedName::local_name).unwrap_or_default();
    match prefix.filter(|prefix| !prefix.is_empty()) {
        Some(prefix) => format!("{prefix}:{local}"),
        None => local.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_escaping_leaves_ascii_alone() {
        assert_eq!(escape_uri("a/b?c=1"), "a/b?c=1");
        assert_eq!(escape_uri("a b"), "a%20b");
        assert_eq!(escape_uri("\u{e9}"), "%C3%A9");
    }

    #[test]
    fn qualified_names_reassemble() {
        let name = ExpandedName::new(Some("urn:x"), "e");
        assert_eq!(qualified_name(Some("p"), Some(&name)), "p:e");
        assert_eq!(qualified_name(None, Some(&name)), "e");
        assert_eq!(qualified_name(Some(""), Some(&name)), "e");
    }

    #[test]
    fn uri_attributes_are_recognized_case_insensitively() {
        assert!(is_uri_attribute("A", "HREF"));
        assert!(!is_uri_attribute("a", "title"));
    }
}
