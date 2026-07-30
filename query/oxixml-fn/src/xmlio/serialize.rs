//! [`fn:serialize`](https://www.w3.org/TR/xpath-functions-31/#func-serialize) and the subset of
//! [XSLT and XQuery Serialization 3.1](https://www.w3.org/TR/xslt-xquery-serialization-31/) that
//! a function library needs.
//!
//! Three output methods are implemented:
//!
//! * `xml` — the full element/attribute/namespace/comment/processing-instruction serialization,
//!   with optional indentation and an optional XML declaration and document type declaration;
//! * `text` — the concatenated string values of the items;
//! * `adaptive` — the diagnostic method of Serialization 3.1 §11, which renders atomic values in
//!   their `xs:string` form, nodes as XML, and maps and arrays in the XPath 3.1 constructor
//!   syntax;
//! * `json` — the JSON output method of Serialization 3.1 §4.7, which writes a map, an array or
//!   a single atomic value as JSON text;
//! * `html` — HTML output, which differs from `xml` in that the empty elements of HTML are
//!   written without a closing tag and never self-closed.

use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_infoset::{ExpandedName, Item, NodeKind, NodeRef, Sequence, XdmNode};
use oxixml_qname::XML_NAMESPACE;
use std::fmt::Write as _;

/// The output method `fn:serialize` applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputMethod {
    /// `method="xml"`, the default.
    #[default]
    Xml,
    /// `method="text"`.
    Text,
    /// `method="adaptive"`.
    Adaptive,
    /// `method="json"`.
    Json,
    /// `method="html"`.
    Html,
}

impl OutputMethod {
    /// Parses a `method` serialization parameter.
    ///
    /// # Errors
    ///
    /// [`FnErrorCode::Forg0006`] for a method this implementation does not provide.
    pub fn parse(name: &str) -> FnResult<Self> {
        match name {
            "xml" | "" => Ok(Self::Xml),
            "text" => Ok(Self::Text),
            "adaptive" => Ok(Self::Adaptive),
            "json" => Ok(Self::Json),
            "html" => Ok(Self::Html),
            other => Err(FnError::new(
                FnErrorCode::Forg0006,
                format!("the serialization method `{other}` is not supported"),
            )),
        }
    }
}

/// The serialization parameters `fn:serialize` honours.
///
/// # Examples
///
/// ```
/// use oxixml_fn::xmlio::SerializationParameters;
///
/// let parameters = SerializationParameters::default()
///     .with_indent(true)
///     .with_omit_xml_declaration(false);
/// assert!(parameters.indent());
/// assert!(!parameters.omit_xml_declaration());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerializationParameters {
    method: OutputMethod,
    indent: bool,
    omit_xml_declaration: bool,
    version: String,
    encoding: String,
    standalone: Option<bool>,
    item_separator: Option<String>,
    doctype_system: Option<String>,
    doctype_public: Option<String>,
    character_map: Vec<(char, String)>,
    allow_duplicate_names: bool,
    json_node_output_method: OutputMethod,
    html_version: String,
}

impl SerializationParameters {
    /// The `use-character-maps` parameter: characters that are replaced by arbitrary text on
    /// output, *after* markup escaping and without being escaped themselves.
    #[must_use]
    pub fn character_map(&self) -> &[(char, String)] {
        &self.character_map
    }

    /// Replaces the `use-character-maps` parameter.
    #[must_use]
    pub fn with_character_map(mut self, mappings: Vec<(char, String)>) -> Self {
        self.character_map = mappings;
        self
    }

    /// Whether the `html-version` parameter names HTML 5 or later, which is what decides the
    /// document type declaration the `html` output method writes.
    fn is_html5(&self) -> bool {
        self.html_version
            .trim()
            .parse::<f64>()
            .is_ok_and(|version| version >= 5.0)
    }

    /// The replacement `character` maps to, if any.
    fn mapped(&self, character: char) -> Option<&str> {
        self.character_map
            .iter()
            .find(|(from, _)| *from == character)
            .map(|(_, to)| to.as_str())
    }
}

impl Default for SerializationParameters {
    /// The Serialization 3.1 defaults, except that the XML declaration is omitted, which is what
    /// `fn:serialize` specifies for its own default parameter set.
    fn default() -> Self {
        Self {
            method: OutputMethod::Xml,
            indent: false,
            omit_xml_declaration: true,
            version: "1.0".to_owned(),
            encoding: "UTF-8".to_owned(),
            standalone: None,
            item_separator: None,
            doctype_system: None,
            doctype_public: None,
            character_map: Vec::new(),
            allow_duplicate_names: false,
            json_node_output_method: OutputMethod::Xml,
            html_version: "5".to_owned(),
        }
    }
}

macro_rules! parameters {
    ($( $field:ident : $ty:ty, $with:ident ),+ $(,)?) => {
        impl SerializationParameters {
            $(
                #[doc = concat!("The `", stringify!($field), "` serialization parameter.")]
                #[must_use]
                pub fn $field(&self) -> $ty {
                    self.$field.clone()
                }

                #[doc = concat!("Replaces the `", stringify!($field), "` serialization parameter.")]
                #[must_use]
                pub fn $with(mut self, value: impl Into<$ty>) -> Self {
                    self.$field = value.into();
                    self
                }
            )+
        }
    };
}

parameters! {
    method: OutputMethod, with_method,
    indent: bool, with_indent,
    omit_xml_declaration: bool, with_omit_xml_declaration,
    version: String, with_version,
    encoding: String, with_encoding,
    standalone: Option<bool>, with_standalone,
    item_separator: Option<String>, with_item_separator,
    doctype_system: Option<String>, with_doctype_system,
    doctype_public: Option<String>, with_doctype_public,
    allow_duplicate_names: bool, with_allow_duplicate_names,
    json_node_output_method: OutputMethod, with_json_node_output_method,
    html_version: String, with_html_version,
}

/// The namespace of the `output:serialization-parameters` vocabulary,
/// `http://www.w3.org/2010/xslt-xquery-serialization`.
pub const SERIALIZATION_NAMESPACE: &str = "http://www.w3.org/2010/xslt-xquery-serialization";

/// The parameters `fn:serialize` accepts as an *element*, which
/// [Serialization 3.1 §3.1](https://www.w3.org/TR/xslt-xquery-serialization-31/#serparams-in-xdm)
/// defines as an alternative to the option map.
///
/// The element is `output:serialization-parameters`, and each of its children names one
/// parameter and carries its value in a `value` attribute; `output:use-character-maps` instead
/// holds `output:character-map` children with `character` and `map-string`.
///
/// # Errors
///
/// [`FnErrorCode::Sepm0017`] for an unknown parameter, an unexpected attribute, a child in the
/// wrong namespace or a value the parameter does not admit, and
/// [`FnErrorCode::Sepm0019`] for a parameter given twice.
///
/// # Examples
///
/// ```
/// use oxixml_fn::xmlio::{parameters_from_element, SERIALIZATION_NAMESPACE};
/// use oxixml_infoset::{Tree, XdmNode};
///
/// let tree = Tree::parse_str(&format!(
///     "<serialization-parameters xmlns=\"{SERIALIZATION_NAMESPACE}\"><indent value=\"yes\"/></serialization-parameters>"
/// ))?;
/// let element = tree.document_element().expect("a document element");
/// assert!(parameters_from_element(&element)?.indent());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn parameters_from_element(element: &NodeRef) -> FnResult<SerializationParameters> {
    let mut parameters = SerializationParameters::default();
    if !is_serialization_element(element, "serialization-parameters") {
        return Err(invalid_parameters(
            "the element must be output:serialization-parameters",
        ));
    }
    reject_foreign_attributes(element)?;
    let mut seen: Vec<ExpandedName> = Vec::new();
    for child in element.children() {
        if child.node_kind() != NodeKind::Element {
            continue;
        }
        let Some(name) = child.node_name() else {
            continue;
        };
        if seen.contains(&name) {
            return Err(FnError::new(
                FnErrorCode::Sepm0019,
                format!("the serialization parameter `{name}` is specified more than once"),
            ));
        }
        seen.push(name.clone());
        // A parameter in a foreign namespace is a processor extension, and an unknown one is
        // simply ignored — but a repeat of it is still `SEPM0019`, which the check above made.
        match name.namespace() {
            Some(SERIALIZATION_NAMESPACE) => {}
            Some(_) => continue,
            None => {
                return Err(invalid_parameters(format!(
                    "`{}` is not in the serialization parameter namespace",
                    name.local_name()
                )));
            }
        }
        parameters = apply_parameter(parameters, &child, name.local_name())?;
    }
    Ok(parameters)
}

fn apply_parameter(
    parameters: SerializationParameters,
    element: &NodeRef,
    local: &str,
) -> FnResult<SerializationParameters> {
    if local == "use-character-maps" {
        return character_maps(parameters, element);
    }
    reject_foreign_attributes(element)?;
    let value = element
        .attributes()
        .into_iter()
        .find(|attribute| {
            attribute
                .node_name()
                .is_some_and(|name| name.namespace().is_none() && name.local_name() == "value")
        })
        .map(|attribute| attribute.string_value())
        .ok_or_else(|| invalid_parameters(format!("`{local}` needs a `value` attribute")))?;
    let trimmed = value.trim();
    let flag = |text: &str| match text {
        "yes" | "true" | "1" => Ok(true),
        "no" | "false" | "0" => Ok(false),
        other => Err(invalid_parameters(format!(
            "`{other}` is not a yes/no value for `{local}`"
        ))),
    };
    Ok(match local {
        "method" => parameters.with_method(OutputMethod::parse(trimmed).map_err(|_| {
            invalid_parameters(format!("`{trimmed}` is not a supported output method"))
        })?),
        "indent" => parameters.with_indent(flag(trimmed)?),
        "omit-xml-declaration" => parameters.with_omit_xml_declaration(flag(trimmed)?),
        "version" => parameters.with_version(trimmed.to_owned()),
        "encoding" => parameters.with_encoding(trimmed.to_owned()),
        "standalone" => {
            if trimmed == "omit" {
                parameters.with_standalone(None)
            } else {
                parameters.with_standalone(Some(flag(trimmed)?))
            }
        }
        "allow-duplicate-names" => parameters.with_allow_duplicate_names(flag(trimmed)?),
        "json-node-output-method" => {
            parameters.with_json_node_output_method(OutputMethod::parse(trimmed).map_err(|_| {
                invalid_parameters(format!("`{trimmed}` is not a supported output method"))
            })?)
        }
        "item-separator" => parameters.with_item_separator(Some(value)),
        "doctype-system" => parameters.with_doctype_system(Some(value)),
        "doctype-public" => parameters.with_doctype_public(Some(value)),
        "html-version" => parameters.with_html_version(trimmed.to_owned()),
        // Parameters this serializer accepts and does not act on. Their *values* are still
        // checked, because an invalid value is `SEPM0017` whether or not the parameter has an
        // effect here.
        "escape-uri-attributes"
        | "include-content-type"
        | "undeclare-prefixes"
        | "byte-order-mark"
        | "normalization-form"
        | "media-type"
        | "cdata-section-elements"
        | "suppress-indentation"
        | "parameter-document" => {
            if matches!(
                local,
                "escape-uri-attributes"
                    | "include-content-type"
                    | "undeclare-prefixes"
                    | "byte-order-mark"
            ) {
                flag(trimmed)?;
            }
            parameters
        }
        other => {
            return Err(invalid_parameters(format!(
                "`{other}` is not a serialization parameter"
            )));
        }
    })
}

fn character_maps(
    parameters: SerializationParameters,
    element: &NodeRef,
) -> FnResult<SerializationParameters> {
    if !element.attributes().is_empty() {
        return Err(invalid_parameters(
            "output:use-character-maps takes no attributes",
        ));
    }
    let mut mappings: Vec<(char, String)> = Vec::new();
    for child in element.children() {
        if child.node_kind() != NodeKind::Element {
            continue;
        }
        if !is_serialization_element(&child, "character-map") {
            return Err(invalid_parameters(
                "output:use-character-maps may only contain output:character-map",
            ));
        }
        let mut character = None;
        let mut mapped = None;
        for attribute in child.attributes() {
            let Some(name) = attribute.node_name() else {
                continue;
            };
            if name.namespace().is_some() {
                continue;
            }
            match name.local_name() {
                "character" => character = Some(attribute.string_value()),
                "map-string" => mapped = Some(attribute.string_value()),
                other => {
                    return Err(invalid_parameters(format!(
                        "`{other}` is not an attribute of output:character-map"
                    )));
                }
            }
        }
        let (Some(character), Some(mapped)) = (character, mapped) else {
            return Err(invalid_parameters(
                "output:character-map needs both `character` and `map-string`",
            ));
        };
        let mut characters = character.chars();
        let (Some(single), None) = (characters.next(), characters.next()) else {
            return Err(invalid_parameters(
                "the `character` attribute must be exactly one character",
            ));
        };
        if mappings.iter().any(|(seen, _)| *seen == single) {
            return Err(FnError::new(
                FnErrorCode::Sepm0019,
                format!("the character `{single}` is mapped more than once"),
            ));
        }
        mappings.push((single, mapped));
    }
    Ok(parameters.with_character_map(mappings))
}

fn is_serialization_element(element: &NodeRef, local: &str) -> bool {
    element.node_kind() == NodeKind::Element
        && element.node_name().is_some_and(|name| {
            name.namespace() == Some(SERIALIZATION_NAMESPACE) && name.local_name() == local
        })
}

/// Rejects any attribute in no namespace other than `value`, which is `SEPM0017`.
fn reject_foreign_attributes(element: &NodeRef) -> FnResult<()> {
    for attribute in element.attributes() {
        let Some(name) = attribute.node_name() else {
            continue;
        };
        if name.namespace().is_none() && name.local_name() != "value" {
            return Err(invalid_parameters(format!(
                "`{}` is not an attribute of a serialization parameter",
                name.local_name()
            )));
        }
    }
    Ok(())
}

fn invalid_parameters(what: impl Into<String>) -> FnError {
    FnError::new(FnErrorCode::Sepm0017, what.into())
}

/// [`fn:serialize`](https://www.w3.org/TR/xpath-functions-31/#func-serialize).
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] when an item cannot be serialized by the chosen method — an
/// attribute or namespace node with `method="xml"`, or a function item with any method.
///
/// # Examples
///
/// ```
/// use oxixml_fn::xmlio::{serialize, SerializationParameters};
/// use oxixml_infoset::{Sequence, Tree};
///
/// let tree = Tree::parse_str("<a b='1'><c>text</c><!-- note --></a>")?;
/// let value = Sequence::from(tree.document_element().expect("a document element"));
/// assert_eq!(
///     serialize(&value, &SerializationParameters::default())?,
///     r#"<a b="1"><c>text</c><!-- note --></a>"#
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn serialize(sequence: &Sequence, parameters: &SerializationParameters) -> FnResult<String> {
    match parameters.method {
        OutputMethod::Text => serialize_text(sequence, parameters),
        OutputMethod::Adaptive => serialize_adaptive(sequence, parameters),
        OutputMethod::Json => {
            // Serialization 3.1 §10: a node inside the value is serialized with the
            // `json-node-output-method` and its lexical form written as a JSON string.
            let node_parameters = SerializationParameters {
                method: parameters.json_node_output_method,
                ..parameters.clone()
            };
            let node_serializer = |node: &NodeRef| -> FnResult<String> {
                serialize(&Sequence::from(node.clone()), &node_parameters)
            };
            let options = crate::json::JsonOutputOptions {
                indent: parameters.indent,
                allow_duplicate_names: parameters.allow_duplicate_names,
                node_serializer: Some(&node_serializer),
                escape_beyond: crate::json::escapes_non_ascii(&parameters.encoding),
            };
            crate::json::serialize_json_with(sequence, &options)
        }
        OutputMethod::Xml | OutputMethod::Html => serialize_xml(sequence, parameters),
    }
}

fn separator(parameters: &SerializationParameters, default: &str) -> String {
    parameters
        .item_separator
        .clone()
        .unwrap_or_else(|| default.to_owned())
}

fn serialize_text(sequence: &Sequence, parameters: &SerializationParameters) -> FnResult<String> {
    let separator = separator(parameters, "");
    let mut out = String::new();
    for (index, item) in sequence.iter().enumerate() {
        if index > 0 {
            out.push_str(&separator);
        }
        out.push_str(&item.string_value()?);
    }
    Ok(out)
}

fn serialize_adaptive(
    sequence: &Sequence,
    parameters: &SerializationParameters,
) -> FnResult<String> {
    let separator = separator(parameters, "\n");
    let mut out = String::new();
    for (index, item) in sequence.iter().enumerate() {
        if index > 0 {
            out.push_str(&separator);
        }
        out.push_str(&adaptive_item(item, parameters)?);
    }
    Ok(out)
}

fn adaptive_item(item: &Item, parameters: &SerializationParameters) -> FnResult<String> {
    match item {
        Item::Atomic(value) => Ok(value.string_value()),
        Item::Node(node) => {
            // Serialization 3.1 §11: the adaptive method is defined for *every* node kind, and
            // writes an attribute or namespace node the way it appears in a start tag — where
            // the `xml` output method has no serialization for it at all.
            if matches!(node.node_kind(), NodeKind::Attribute | NodeKind::Namespace) {
                let name = node
                    .node_name()
                    .map_or_else(String::new, |name| name.local_name().to_owned());
                let name = if node.node_kind() == NodeKind::Namespace {
                    if name.is_empty() {
                        "xmlns".to_owned()
                    } else {
                        format!("xmlns:{name}")
                    }
                } else {
                    name
                };
                let mut out = format!("{name}=\"");
                escape_attribute(&mut out, &node.string_value(), parameters);
                out.push('"');
                return Ok(out);
            }
            let mut out = String::new();
            write_node(&mut out, node, parameters, 0, &[])?;
            Ok(out)
        }
        Item::Array(array) => {
            let mut parts = Vec::with_capacity(array.len());
            for member in array.members() {
                parts.push(adaptive_sequence(member, parameters)?);
            }
            Ok(format!("[{}]", parts.join(",")))
        }
        Item::Map(map) => {
            let mut parts = Vec::with_capacity(map.len());
            for (key, value) in map.entries() {
                parts.push(format!(
                    "{}:{}",
                    adaptive_key(key),
                    adaptive_sequence(value, parameters)?
                ));
            }
            Ok(format!("map{{{}}}", parts.join(",")))
        }
        // Serialization 3.1 §5: the adaptive method writes a function item as its name and
        // arity, which is the only property of it the data model exposes.
        Item::Function(function) => Ok(function.to_string()),
    }
}

fn adaptive_sequence(
    sequence: &Sequence,
    parameters: &SerializationParameters,
) -> FnResult<String> {
    let mut parts = Vec::with_capacity(sequence.len());
    for item in sequence.iter() {
        // Inside a `map{…}` or `[…]` constructor the adaptive method writes each atomic value in
        // the *constructor* syntax, so that what it prints could be read back as an expression:
        // a string in quotes, a boolean as `true()`/`false()`, a number as its lexical form.
        match item {
            Item::Atomic(value) => parts.push(adaptive_key(value)),
            other => parts.push(adaptive_item(other, parameters)?),
        }
    }
    match parts.len() {
        1 => Ok(parts.into_iter().next().unwrap_or_default()),
        _ => Ok(format!("({})", parts.join(","))),
    }
}

/// One atomic value in the adaptive method's constructor syntax (Serialization 3.1 §11).
fn adaptive_key(value: &oxixml_infoset::AtomicValue) -> String {
    let atomic_type = value.atomic_type();
    if let Some(flag) = value.as_bool() {
        return if flag { "true()" } else { "false()" }.to_owned();
    }
    if atomic_type.is_numeric() {
        return value.string_value();
    }
    format!("\"{}\"", value.string_value().replace('"', "\"\""))
}

fn serialize_xml(sequence: &Sequence, parameters: &SerializationParameters) -> FnResult<String> {
    let mut out = String::new();
    if !parameters.omit_xml_declaration {
        let _ = write!(
            out,
            "<?xml version=\"{}\" encoding=\"{}\"",
            parameters.version, parameters.encoding
        );
        if let Some(standalone) = parameters.standalone {
            let _ = write!(
                out,
                " standalone=\"{}\"",
                if standalone { "yes" } else { "no" }
            );
        }
        out.push_str("?>");
        if parameters.indent {
            out.push('\n');
        }
    }
    if parameters.method == OutputMethod::Html
        && parameters.doctype_system.is_none()
        && parameters.doctype_public.is_none()
        && parameters.is_html5()
        // Only a *document*, whose outermost element is `html`, gets a document type
        // declaration: an HTML fragment such as a bare `body` must not (QT3 `serialize-html-003`).
        && document_element_name(sequence).eq_ignore_ascii_case("html")
    {
        // Serialization 3.1 §7.2: with `html-version` 5.0 and no `doctype-system`, the HTML
        // output method writes the HTML5 document type declaration.
        out.push_str("<!DOCTYPE html>");
        out.push('\n');
    }
    if let Some(system) = &parameters.doctype_system {
        let root = document_element_name(sequence);
        match &parameters.doctype_public {
            Some(public) => {
                let _ = write!(out, "<!DOCTYPE {root} PUBLIC \"{public}\" \"{system}\">");
            }
            None => {
                let _ = write!(out, "<!DOCTYPE {root} SYSTEM \"{system}\">");
            }
        }
        if parameters.indent {
            out.push('\n');
        }
    }

    let separator = parameters.item_separator.clone();
    for (index, item) in sequence.iter().enumerate() {
        if index > 0 {
            if let Some(separator) = &separator {
                out.push_str(separator);
            }
        }
        match item {
            Item::Node(node) => write_node(&mut out, node, parameters, 0, &[])?,
            Item::Atomic(value) => {
                if index > 0 && separator.is_none() {
                    out.push(' ');
                }
                escape_text(&mut out, &value.string_value(), parameters);
            }
            Item::Map(_) | Item::Array(_) | Item::Function(_) => {
                return Err(FnError::new(
                    FnErrorCode::Senr0001,
                    "a function item cannot be serialized with method=\"xml\"",
                ));
            }
        }
    }
    Ok(out)
}

fn document_element_name(sequence: &Sequence) -> String {
    sequence
        .iter()
        .find_map(|item| {
            let node = item.as_node()?;
            match node.node_kind() {
                NodeKind::Element => Some(qualified_name(node, &[])),
                NodeKind::Document => node
                    .children()
                    .into_iter()
                    .find(|child| child.node_kind() == NodeKind::Element)
                    .map(|element| qualified_name(&element, &[])),
                _ => None,
            }
        })
        .unwrap_or_else(|| "root".to_owned())
}

/// The in-scope `(prefix, namespace)` bindings of a node, with `None` for the default namespace.
type Bindings = [(Option<String>, String)];

fn write_node(
    out: &mut String,
    node: &NodeRef,
    parameters: &SerializationParameters,
    depth: usize,
    inherited: &Bindings,
) -> FnResult<()> {
    match node.node_kind() {
        NodeKind::Document => {
            for child in node.children() {
                write_node(out, &child, parameters, depth, inherited)?;
            }
            Ok(())
        }
        NodeKind::Element => write_element(out, node, parameters, depth, inherited),
        NodeKind::Text => {
            escape_text(out, &node.string_value(), parameters);
            Ok(())
        }
        NodeKind::Comment => {
            let _ = write!(out, "<!--{}-->", node.string_value());
            Ok(())
        }
        NodeKind::ProcessingInstruction => {
            let target = node
                .node_name()
                .map(|name| name.local_name().to_owned())
                .unwrap_or_default();
            let content = node.string_value();
            if content.is_empty() {
                let _ = write!(out, "<?{target}?>");
            } else {
                let _ = write!(out, "<?{target} {content}?>");
            }
            Ok(())
        }
        // Serialization 3.1 §2: a parentless attribute or namespace node has no serialization
        // under the `xml` and `html` output methods.
        NodeKind::Attribute | NodeKind::Namespace => Err(FnError::new(
            FnErrorCode::Senr0001,
            "an attribute or namespace node cannot be serialized with method=\"xml\"",
        )),
    }
}

fn write_element(
    out: &mut String,
    element: &NodeRef,
    parameters: &SerializationParameters,
    depth: usize,
    inherited: &Bindings,
) -> FnResult<()> {
    let bindings = element_bindings(element);
    let name = qualified_name(element, &bindings);

    if parameters.indent && depth > 0 {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
    let _ = write!(out, "<{name}");

    // An element whose *name* is in no namespace may not be written under a default-namespace
    // declaration: it would be read back in that namespace. The default binding it happens to
    // carry in scope is therefore suppressed, and undeclared with `xmlns=""` when an enclosing
    // element declared one — the namespace *undeclaration* of
    // [Serialization 3.1 §2](https://www.w3.org/TR/xslt-xquery-serialization-31/#serparam).
    // Only the default namespace can be undeclared in XML 1.0, so no `xmlns:p=""` is written.
    let in_no_namespace = element
        .node_name()
        .is_none_or(|name| name.namespace().is_none());
    let mut effective: Vec<(Option<String>, String)> = Vec::with_capacity(bindings.len());
    for (prefix, namespace) in &bindings {
        if prefix.is_none() && in_no_namespace {
            continue;
        }
        effective.push((prefix.clone(), namespace.clone()));
        if prefix.as_deref() == Some("xml") {
            continue;
        }
        if inherited
            .iter()
            .any(|(bound, uri)| bound == prefix && uri == namespace)
        {
            continue;
        }
        match prefix {
            Some(prefix) => {
                let _ = write!(out, " xmlns:{prefix}=\"");
            }
            None => out.push_str(" xmlns=\""),
        }
        escape_attribute(out, namespace, parameters);
        out.push('"');
    }
    if in_no_namespace {
        let inherits_default = inherited
            .iter()
            .any(|(prefix, uri)| prefix.is_none() && !uri.is_empty());
        if inherits_default {
            out.push_str(" xmlns=\"\"");
        }
        effective.push((None, String::new()));
    }

    for attribute in element.attributes() {
        let _ = write!(out, " {}=\"", qualified_name(&attribute, &bindings));
        escape_attribute(out, &attribute.string_value(), parameters);
        out.push('"');
    }

    // Serialization 3.1 §7.4, `include-content-type`: the HTML output method adds a `meta`
    // element declaring the character encoding as the first child of `head`. HTML 5 spells it
    // `<meta charset="…">`, which is what the current HTML specification defines and what QT3's
    // `serialize-html-001` accepts alongside the older `http-equiv` form.
    let content_type = (parameters.method == OutputMethod::Html
        && element.node_name().is_some_and(|name| {
            name.namespace().is_none() && name.local_name().eq_ignore_ascii_case("head")
        }))
    .then(|| format!("<meta charset=\"{}\">", parameters.encoding));

    let children = element.children();
    if children.is_empty() {
        match &content_type {
            Some(meta) => {
                let _ = write!(out, ">{meta}</{name}>");
            }
            None => out.push_str("/>"),
        }
        return Ok(());
    }
    out.push('>');
    if let Some(meta) = &content_type {
        out.push_str(meta);
    }
    let indentable = parameters.indent
        && children
            .iter()
            .all(|child| child.node_kind() != NodeKind::Text);
    for child in &children {
        write_node(
            out,
            child,
            parameters,
            if indentable { depth + 1 } else { depth },
            &effective,
        )?;
    }
    if indentable {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
    let _ = write!(out, "</{name}>");
    Ok(())
}

fn element_bindings(element: &NodeRef) -> Vec<(Option<String>, String)> {
    element
        .namespaces()
        .into_iter()
        .map(|node| {
            (
                node.node_name().map(|name| name.local_name().to_owned()),
                node.string_value(),
            )
        })
        .collect()
}

fn qualified_name(node: &NodeRef, bindings: &Bindings) -> String {
    let Some(name) = node.node_name() else {
        return String::new();
    };
    let Some(namespace) = name.namespace() else {
        return name.local_name().to_owned();
    };
    if namespace == XML_NAMESPACE {
        return format!("xml:{}", name.local_name());
    }
    let prefix = bindings
        .iter()
        .find(|(prefix, uri)| uri == namespace && prefix.is_some())
        .and_then(|(prefix, _)| prefix.clone())
        .or_else(|| {
            node.parent().and_then(|parent| {
                element_bindings(&parent)
                    .into_iter()
                    .find(|(prefix, uri)| uri == namespace && prefix.is_some())
                    .and_then(|(prefix, _)| prefix)
            })
        });
    match prefix {
        Some(prefix) => format!("{prefix}:{}", name.local_name()),
        None => name.local_name().to_owned(),
    }
}

fn escape_text(out: &mut String, value: &str, parameters: &SerializationParameters) {
    for character in value.chars() {
        // A character map replaces the character with text that is *not* escaped in turn, which
        // is what makes `use-character-maps` able to inject markup.
        if let Some(replacement) = parameters.mapped(character) {
            out.push_str(replacement);
            continue;
        }
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#xD;"),
            other => out.push(other),
        }
    }
}

fn escape_attribute(out: &mut String, value: &str, parameters: &SerializationParameters) {
    for character in value.chars() {
        if let Some(replacement) = parameters.mapped(character) {
            out.push_str(replacement);
            continue;
        }
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::{AtomicValue, Tree, XdmArray, XdmMap};

    fn document(xml: &str) -> Result<Sequence, Box<dyn std::error::Error>> {
        let tree = Tree::parse_str(xml)?;
        Ok(Sequence::from(
            tree.document_element().ok_or("no document element")?,
        ))
    }

    #[test]
    fn xml_method_round_trips_a_simple_document() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<a b='1'><c>text</c><!-- note --></a>")?;
        assert_eq!(
            serialize(&value, &SerializationParameters::default())?,
            r#"<a b="1"><c>text</c><!-- note --></a>"#
        );
        Ok(())
    }

    #[test]
    fn markup_and_attribute_values_are_escaped() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<a b='&lt;&amp;&quot;'>1 &lt; 2 &amp; 3</a>")?;
        assert_eq!(
            serialize(&value, &SerializationParameters::default())?,
            r#"<a b="&lt;&amp;&quot;">1 &lt; 2 &amp; 3</a>"#
        );
        Ok(())
    }

    #[test]
    fn namespaces_are_declared_once() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<p:a xmlns:p='urn:p'><p:b/></p:a>")?;
        assert_eq!(
            serialize(&value, &SerializationParameters::default())?,
            r#"<p:a xmlns:p="urn:p"><p:b/></p:a>"#
        );

        let default_namespace = document("<a xmlns='urn:d'><b/></a>")?;
        assert_eq!(
            serialize(&default_namespace, &SerializationParameters::default())?,
            r#"<a xmlns="urn:d"><b/></a>"#
        );
        Ok(())
    }

    #[test]
    fn processing_instructions_and_empty_elements() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<a><?target data?><b/></a>")?;
        assert_eq!(
            serialize(&value, &SerializationParameters::default())?,
            "<a><?target data?><b/></a>"
        );
        Ok(())
    }

    #[test]
    fn the_xml_declaration_is_optional() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<a/>")?;
        let parameters = SerializationParameters::default()
            .with_omit_xml_declaration(false)
            .with_standalone(Some(true));
        assert_eq!(
            serialize(&value, &parameters)?,
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a/>"#
        );
        Ok(())
    }

    #[test]
    fn a_doctype_declaration_can_be_emitted() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<html><body/></html>")?;
        let parameters = SerializationParameters::default()
            .with_doctype_system(Some("about:legacy-compat".to_owned()));
        assert_eq!(
            serialize(&value, &parameters)?,
            r#"<!DOCTYPE html SYSTEM "about:legacy-compat"><html><body/></html>"#
        );
        Ok(())
    }

    #[test]
    fn indentation_is_applied_to_element_only_content() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<a><b/><c><d/></c></a>")?;
        let parameters = SerializationParameters::default().with_indent(true);
        assert_eq!(
            serialize(&value, &parameters)?,
            "<a>\n  <b/>\n  <c>\n    <d/>\n  </c>\n</a>"
        );
        Ok(())
    }

    #[test]
    fn the_text_method_concatenates_string_values() -> Result<(), Box<dyn std::error::Error>> {
        let value = document("<a>one<b>two</b></a>")?;
        let parameters = SerializationParameters::default().with_method(OutputMethod::Text);
        assert_eq!(serialize(&value, &parameters)?, "onetwo");

        let atoms = Sequence::from_iter([AtomicValue::string("a"), AtomicValue::string("b")]);
        let separated = parameters.clone().with_item_separator(Some("-".to_owned()));
        assert_eq!(serialize(&atoms, &separated)?, "a-b");
        Ok(())
    }

    #[test]
    fn the_adaptive_method_renders_maps_and_arrays() -> FnResult<()> {
        let parameters = SerializationParameters::default().with_method(OutputMethod::Adaptive);
        let array = XdmArray::from_iter([AtomicValue::integer(1_i64), AtomicValue::integer(2_i64)]);
        assert_eq!(
            serialize(&Sequence::singleton(Item::from(array)), &parameters)?,
            "[1,2]"
        );

        let map = XdmMap::new().put(
            AtomicValue::string("k"),
            Sequence::from(AtomicValue::integer(1_i64)),
        );
        assert_eq!(
            serialize(&Sequence::singleton(Item::from(map)), &parameters)?,
            "map{\"k\":1}"
        );
        Ok(())
    }

    /// Serialization 3.1 §2: an item no output method can write is `SENR0001`.
    #[test]
    fn function_items_cannot_be_serialized_as_xml() {
        let parameters = SerializationParameters::default();
        let map = Sequence::singleton(Item::from(XdmMap::new()));
        assert!(
            serialize(&map, &parameters)
                .expect_err("a map is not XML")
                .is(FnErrorCode::Senr0001)
        );
    }

    #[test]
    fn attribute_nodes_cannot_be_serialized_as_xml() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<a b='1'/>")?;
        let element = tree.document_element().ok_or("no root")?;
        let attribute = element
            .attributes()
            .first()
            .cloned()
            .ok_or("no attribute")?;
        assert!(
            serialize(
                &Sequence::from(attribute),
                &SerializationParameters::default()
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn output_methods_are_parsed() -> FnResult<()> {
        assert_eq!(OutputMethod::parse("xml")?, OutputMethod::Xml);
        assert_eq!(OutputMethod::parse("")?, OutputMethod::Xml);
        assert_eq!(OutputMethod::parse("text")?, OutputMethod::Text);
        assert_eq!(OutputMethod::parse("adaptive")?, OutputMethod::Adaptive);
        assert_eq!(OutputMethod::parse("json")?, OutputMethod::Json);
        assert_eq!(OutputMethod::parse("html")?, OutputMethod::Html);
        assert!(OutputMethod::parse("xhtml").is_err());
        Ok(())
    }
}
