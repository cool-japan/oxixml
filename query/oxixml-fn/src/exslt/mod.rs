//! The extension functions of [EXSLT](http://exslt.org/), as a registry of their own.
//!
//! XSLT 1.0 stylesheets written for other processors rely on these. They are not part of
//! [`builtins`](crate::builtins): a host that wants them asks for [`registry`], or adds them to a
//! catalogue of its own with [`register`], and hands the result to the processor — in
//! `oxixml-xslt` through `StaticOptions::with_functions`.
//!
//! | module | namespace | functions |
//! |---|---|---|
//! | Common | [`COMMON_NAMESPACE`] | `node-set`, `object-type` |
//! | Math | [`MATH_NAMESPACE`] | `min`, `max`, `highest`, `lowest`, `abs`, `sqrt`, `power`, `constant`, `log`, `exp`, `random`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2` |
//! | Sets | [`SETS_NAMESPACE`] | `difference`, `intersection`, `distinct`, `has-same-node`, `leading`, `trailing` |
//! | Strings | [`STRINGS_NAMESPACE`] | `tokenize`, `split`, `replace`, `padding`, `align`, `concat`, `encode-uri`, `decode-uri` |
//! | Regular Expressions | [`REGULAR_EXPRESSIONS_NAMESPACE`] | `test`, `match`, `replace` |
//! | Dates and Times | [`DATES_NAMESPACE`] | all of them, the ones marked *other* included |
//!
//! `node-set` is there under the names of Microsoft (`urn:schemas-microsoft-com:xslt`, `node-set`)
//! and Xalan (`http://xml.apache.org/xalan`, `nodeset`) as well.
//!
//! What is left out: `dyn:evaluate`, which needs the expression compiler, `func:function`, which
//! is an element rather than a function, and everything that writes files, such as
//! `exsl:document`. `function-available` answers `false` for them and a call is an error.
//!
//! # XPath 1.0 values
//!
//! EXSLT is defined over the four types of XPath 1.0. A string argument is therefore the string
//! value of the first item of a sequence, a number argument is what `number()` makes of that, and
//! a function that finds an argument unusable answers an empty string or `NaN` where EXSLT says
//! so rather than raising an error. A *result tree fragment* is a document node here, on which
//! paths work without `node-set`.
//!
//! # Examples
//!
//! ```
//! use oxixml_fn::{FnContext, exslt};
//! use oxixml_infoset::{AtomicValue, ExpandedName, Sequence};
//!
//! let functions = exslt::registry();
//! let week = functions
//!     .lookup(&ExpandedName::new(Some(exslt::DATES_NAMESPACE), "week-in-year"), 1)
//!     .expect("date:week-in-year");
//! let day = Sequence::from(AtomicValue::string("2005-01-01"));
//! let result = week.call(&FnContext::new(), &[day])?;
//! // 1 January 2005 is a Saturday, and belongs to the last week of 2004.
//! assert_eq!(result.first().map(ToString::to_string).as_deref(), Some("53"));
//! # Ok::<(), oxixml_fn::FnError>(())
//! ```

mod dates;
mod math;
mod regexp;
mod sets;
mod strings;

use crate::error::{FnError, FnErrorCode, FnResult};
use crate::numeric;
use crate::registry::FunctionRegistry;
use oxixml_infoset::{
    AtomicValue, ExpandedName, Item, NodeKind, NodeRef, Sequence, Tree, TreeBuilder, XdmNode,
};

/// The namespace name of EXSLT Common, usually written `exsl:`.
pub const COMMON_NAMESPACE: &str = "http://exslt.org/common";
/// The namespace name of EXSLT Math, usually written `math:`.
pub const MATH_NAMESPACE: &str = "http://exslt.org/math";
/// The namespace name of EXSLT Sets, usually written `set:`.
pub const SETS_NAMESPACE: &str = "http://exslt.org/sets";
/// The namespace name of EXSLT Strings, usually written `str:`.
pub const STRINGS_NAMESPACE: &str = "http://exslt.org/strings";
/// The namespace name of EXSLT Regular Expressions, usually written `regexp:`.
pub const REGULAR_EXPRESSIONS_NAMESPACE: &str = "http://exslt.org/regular-expressions";
/// The namespace name of EXSLT Dates and Times, usually written `date:`.
pub const DATES_NAMESPACE: &str = "http://exslt.org/dates-and-times";

/// The other names stylesheets call `exsl:node-set` by.
const NODE_SET_ALIASES: &[(&str, &str)] = &[
    ("urn:schemas-microsoft-com:xslt", "node-set"),
    ("http://xml.apache.org/xalan", "nodeset"),
    // The name Xalan had for its namespace at first.
    ("http://xml.apache.org/xslt", "nodeset"),
];

/// A catalogue of the EXSLT functions and nothing else.
#[must_use]
pub fn registry() -> FunctionRegistry {
    let mut registry = FunctionRegistry::new();
    register(&mut registry);
    registry
}

/// Adds the EXSLT functions to `registry`.
pub fn register(registry: &mut FunctionRegistry) {
    registry.add(COMMON_NAMESPACE, "node-set", 1, |_, arguments| {
        node_set(arguments)
    });
    for (namespace, local) in NODE_SET_ALIASES {
        registry.add(namespace, local, 1, |_, arguments| node_set(arguments));
    }
    registry.add(COMMON_NAMESPACE, "object-type", 1, |_, arguments| {
        Ok(string_result(object_type(argument(arguments, 0))))
    });
    math::register(registry);
    sets::register(registry);
    strings::register(registry);
    regexp::register(registry);
    dates::register(registry);
}

/// [`exsl:node-set`](http://exslt.org/exsl/functions/node-set/): nodes are themselves, and any
/// other value becomes a text node.
fn node_set(arguments: &[Sequence]) -> FnResult<Sequence> {
    let mut out = Vec::new();
    for item in argument(arguments, 0) {
        match item {
            Item::Node(_) => out.push(item.clone()),
            _ => out.extend(text_node(&item.string_value()?)?.map(Item::Node)),
        }
    }
    Ok(Sequence::from_items(out))
}

/// [`exsl:object-type`](http://exslt.org/exsl/functions/object-type/).
///
/// A result tree fragment is a document node like any other, and so a `node-set`: there is
/// nothing a stylesheet could do with the one and not with the other.
fn object_type(value: &[Item]) -> &'static str {
    match value {
        [Item::Atomic(value)] if value.as_bool().is_some() => "boolean",
        [Item::Atomic(value)] if value.is_numeric() => "number",
        [Item::Atomic(_)] => "string",
        items if items.iter().all(|item| matches!(item, Item::Node(_))) => "node-set",
        _ => "external",
    }
}

// --- arguments, as XPath 1.0 converts them ----------------------------------------------

fn argument(arguments: &[Sequence], index: usize) -> &[Item] {
    arguments.get(index).map_or(&[], Sequence::as_slice)
}

/// `string()` of XPath 1.0 §4.2: the first of several items, and nothing at all is `""`.
fn text(arguments: &[Sequence], index: usize) -> FnResult<String> {
    match argument(arguments, index).first() {
        Some(item) => Ok(item.string_value()?),
        None => Ok(String::new()),
    }
}

/// `number()` of XPath 1.0 §4.4.
fn number(arguments: &[Sequence], index: usize) -> FnResult<f64> {
    match argument(arguments, index).first() {
        Some(item) => item_number(item),
        None => Ok(f64::NAN),
    }
}

fn item_number(item: &Item) -> FnResult<f64> {
    Ok(match item {
        Item::Atomic(value) => numeric::cast_to_double(value),
        _ => numeric::cast_to_double(&AtomicValue::untyped_atomic(item.string_value()?)),
    })
}

/// `boolean()` of XPath 1.0 §4.3.
fn boolean(arguments: &[Sequence], index: usize) -> FnResult<bool> {
    match arguments.get(index) {
        Some(value) => Ok(value.effective_boolean_value()?),
        None => Ok(false),
    }
}

/// A node-set argument, in document order.
fn nodes(arguments: &[Sequence], index: usize, what: &str) -> FnResult<Vec<NodeRef>> {
    let Some(value) = arguments.get(index) else {
        return Ok(Vec::new());
    };
    if value.iter().any(|item| !matches!(item, Item::Node(_))) {
        return Err(FnError::new(
            FnErrorCode::Xpty0004,
            format!("{what} requires a node-set"),
        ));
    }
    Ok(value.nodes_in_document_order())
}

// --- results ----------------------------------------------------------------------------

fn string_result(value: impl Into<String>) -> Sequence {
    Sequence::from(AtomicValue::string(value))
}

fn number_result(value: f64) -> Sequence {
    Sequence::from(numeric::double_value(value))
}

fn boolean_result(value: bool) -> Sequence {
    Sequence::from(AtomicValue::boolean(value))
}

fn nodes_result(nodes: impl IntoIterator<Item = NodeRef>) -> Sequence {
    Sequence::from_items(nodes.into_iter().map(Item::Node))
}

fn text_node(value: &str) -> FnResult<Option<NodeRef>> {
    Ok(siblings(|builder| {
        builder.text(value)?;
        Ok(())
    })?
    .into_iter()
    .next())
}

/// Elements called `name`, in no namespace, one for each of `texts`.
fn elements<T: AsRef<str>>(name: &str, texts: impl IntoIterator<Item = T>) -> FnResult<Sequence> {
    let name = ExpandedName::new(None::<&str>, name);
    let nodes = siblings(|builder| {
        for text in texts {
            builder.start_element(name.clone())?;
            builder.text(text)?;
            builder.end_element()?;
        }
        Ok(())
    })?;
    Ok(nodes_result(nodes))
}

/// The nodes `fill` builds. They are the children of one element, so that the sibling axes work
/// between them, as they do between the nodes of the fragment other processors return.
fn siblings(fill: impl FnOnce(&mut TreeBuilder) -> FnResult<()>) -> FnResult<Vec<NodeRef>> {
    let mut builder = TreeBuilder::new().counted();
    builder.start_element(ExpandedName::new(None::<&str>, "result"))?;
    fill(&mut builder)?;
    builder.end_element()?;
    let tree: Tree = builder.build()?;
    Ok(tree
        .root()
        .children()
        .first()
        .map(XdmNode::children)
        .unwrap_or_default())
}

/// Copies `node` into `builder`; an attribute or a document contributes its text, as it does to
/// the content of an element it is not an attribute of.
fn copy_into(builder: &mut TreeBuilder, node: &NodeRef) -> FnResult<()> {
    if node.node_kind() == NodeKind::Document {
        builder.text(node.string_value())?;
        return Ok(());
    }
    let builder = std::cell::RefCell::new(builder);
    crate::nodes::traverse(
        node,
        |node| copy_start(&mut builder.borrow_mut(), node),
        |node| {
            if node.node_kind() == NodeKind::Element {
                builder.borrow_mut().end_element()?;
            }
            Ok(())
        },
    )
}

/// Copies `node` without its children, leaving an element open.
fn copy_start(builder: &mut TreeBuilder, node: &NodeRef) -> FnResult<()> {
    match node.node_kind() {
        NodeKind::Element => {
            let name = node
                .node_name()
                .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
            builder.start_element(name)?;
            for binding in node.namespaces() {
                let prefix = binding.node_name().map(|name| name.local_name().to_owned());
                if prefix.as_deref() != Some("xml") {
                    builder.declare_namespace(prefix.as_deref(), &binding.string_value())?;
                }
            }
            for attribute in node.attributes() {
                if let Some(name) = attribute.node_name() {
                    builder.attribute(name, attribute.string_value())?;
                }
            }
        }
        NodeKind::Comment => {
            builder.comment(node.string_value())?;
        }
        NodeKind::ProcessingInstruction => {
            let target = node
                .node_name()
                .map(|name| name.local_name().to_owned())
                .unwrap_or_default();
            builder.processing_instruction(target, node.string_value())?;
        }
        NodeKind::Document | NodeKind::Text | NodeKind::Attribute | NodeKind::Namespace => {
            builder.text(node.string_value())?;
        }
    }
    Ok(())
}
