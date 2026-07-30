//! The functions XSLT adds to the XPath library.
//!
//! [XSLT 3.0 §18](https://www.w3.org/TR/xslt-30/#add-func) defines a handful of functions that
//! only a *transformation* can answer — `current()`, `key()`, `document()`,
//! `current-group()`, `regex-group()`, `system-property()` and the availability tests. They are
//! registered in the `fn:` namespace alongside the F&O library, so an unprefixed call finds
//! them exactly as XSLT 1.0 expects.
//!
//! A [`FunctionRegistry`](oxixml_fn::FunctionRegistry) entry is a plain closure with nowhere to
//! hang a transformation, so each of these reads the engine
//! [published on the current thread](super::current_runtime) for the duration of a run. Outside
//! a transformation they raise `XPST0017`, which is what a conforming processor reports for a
//! function that is not available.

use super::{Transformer, current_runtime};
use crate::compile::XsltVersion;
use crate::error::XsltError;
use crate::names::is_available_instruction;
use oxixml_fn::{FN_NAMESPACE, FnError, FnErrorCode, FnResult, FunctionRegistry, builtins};
use oxixml_infoset::{AtomicValue, ExpandedName, Item, NodeRef, Sequence, XdmNode};

/// The whole function library a stylesheet compiles against: F&O plus the XSLT additions.
#[must_use]
pub(crate) fn registry() -> FunctionRegistry {
    registry_with(&[])
}

/// The library, plus one entry per `xsl:function` the stylesheet declares.
///
/// A stylesheet function is a *declaration*, so a call to it must compile wherever it is
/// written — before the declaration as well as after. The compiler therefore discovers every
/// `xsl:function` before it compiles anything, and passes the resulting name-and-arity table
/// here.
#[must_use]
pub(crate) fn registry_with(user: &[(ExpandedName, usize)]) -> FunctionRegistry {
    let mut registry = base().clone();
    for (name, arity) in user {
        let Some(namespace) = name.namespace() else {
            continue;
        };
        let key = name.clone();
        let arity = *arity;
        registry.add(namespace, name.local_name(), arity, move |_, arguments| {
            let runtime =
                current_runtime().ok_or_else(|| outside_transformation("a stylesheet function"))?;
            let mut transformer = Transformer {
                runtime: std::rc::Rc::clone(&runtime),
            };
            transformer
                .call_user_function(&key, arity, arguments)
                .map_err(convert)
        });
    }
    registry
}

/// The library without any stylesheet functions, built once per process: assembling the F&O
/// catalogue is far too expensive to repeat per stylesheet element, let alone per pattern
/// match.
fn base() -> &'static FunctionRegistry {
    static BASE: std::sync::OnceLock<FunctionRegistry> = std::sync::OnceLock::new();
    BASE.get_or_init(|| {
        let mut registry = builtins();
        register(&mut registry);
        registry
    })
}

/// The node in focus where the registered function currently running was called, if that focus
/// holds a node.
///
/// [`oxixml_xpath::calling_focus`] reports the *live* focus of the evaluator — the one a path
/// step rebinds — rather than the focus the transformation last recorded before handing an
/// expression to the evaluator. The XSLT functions that identify a document from the context
/// node need that distinction; see the comment in `register_key`.
fn calling_context_node() -> Option<Item> {
    match oxixml_xpath::calling_focus()?.item() {
        oxixml_xpath::XpathItem::Value(item @ Item::Node(_)) => Some(item.clone()),
        _ => None,
    }
}

fn outside_transformation(name: &str) -> FnError {
    FnError::new(
        FnErrorCode::Xpst0017,
        format!("`{name}` is only available inside a transformation"),
    )
}

/// Raises one of XSLT's own error codes from inside a function implementation.
fn xslt_error(code: &str, description: &str) -> FnError {
    FnError::with_name(
        ExpandedName::new(Some(crate::error::ERROR_NAMESPACE), code),
        description.to_owned(),
    )
}

fn convert(error: XsltError) -> FnError {
    let name = ExpandedName::new(
        error.namespace().map(str::to_owned),
        error.code().unwrap_or("XTDE0000"),
    );
    FnError::with_name(name, error.message().to_owned())
}

fn string_of(arguments: &[Sequence], index: usize) -> FnResult<String> {
    let Some(item) = arguments.get(index).and_then(Sequence::first) else {
        return Ok(String::new());
    };
    Ok(item.string_value()?)
}

fn strings_of(arguments: &[Sequence], index: usize) -> FnResult<Vec<String>> {
    let Some(sequence) = arguments.get(index) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(sequence.len());
    for item in sequence.iter() {
        out.push(item.string_value()?);
    }
    Ok(out)
}

fn nodes(sequence: Vec<NodeRef>) -> Sequence {
    Sequence::from_items(sequence.into_iter().map(Item::Node))
}

fn register(registry: &mut FunctionRegistry) {
    register_current(registry);
    register_key(registry);
    register_document(registry);
    register_availability(registry);
    register_grouping(registry);
    register_documented_gaps(registry);
    register_copy_functions(registry);
}

/// The zero-argument forms of `fn:copy-of` and `fn:snapshot`.
///
/// [`oxixml_fn::registry::builtins`] already registers the one-argument forms — the copying
/// itself is a pure function of the node it is given, needing nothing a transformation
/// supplies — but "no argument at all" means "default to the context item"
/// ([F&O 3.1 §2.1.1](https://www.w3.org/TR/xpath-functions-31/#dt-context-item)), and the
/// context item lives in the *dynamic* context this crate's plain function library has no
/// access to. It is available here, so the zero-argument spelling is completed here.
fn register_copy_functions(registry: &mut FunctionRegistry) {
    macro_rules! copy_of_the_context_item {
        ($local:literal, $function:path) => {
            registry.add(FN_NAMESPACE, $local, 0, |_, _| {
                let runtime = current_runtime()
                    .ok_or_else(|| outside_transformation(concat!("fn:", $local)))?;
                // The zero-argument form is exactly `fn:$local(.)`, so an absent context item
                // is the ordinary `XPDY0002` a missing context item always is — not one of
                // this crate's own XSLT-specific codes.
                let item = runtime.current_item().ok_or_else(|| {
                    FnError::new(
                        FnErrorCode::Xpdy0002,
                        concat!(
                            "fn:",
                            $local,
                            "() needs a context item, and none is defined"
                        ),
                    )
                })?;
                Ok(match item {
                    Item::Node(node) => Sequence::from(Item::Node($function(&node)?)),
                    other => Sequence::from(other),
                })
            });
        };
    }
    copy_of_the_context_item!("copy-of", oxixml_fn::nodes::copy_of);
    copy_of_the_context_item!("snapshot", oxixml_fn::nodes::snapshot);
}

/// The XSLT 3.0 functions whose *declarations* this processor does not implement.
///
/// `xsl:accumulator` and `xsl:merge` are documented gaps: the compiler rejects the
/// declarations with `OXIXML0001`, so a stylesheet this engine can run never has an accumulator
/// or a merge in scope. The functions that read them are nonetheless part of the XPath static
/// context, and leaving them unregistered reports `XPST0017` — "no such function" — where the
/// specification prescribes a specific dynamic error for exactly the situation that always
/// holds here: the accumulator is not declared, the merge group is absent.
///
/// [XSLT 3.0 §18.4.2](https://www.w3.org/TR/xslt-30/#func-accumulator-before) makes a name
/// that matches no visible `xsl:accumulator` `XTDE3340`;
/// [§18.5.1](https://www.w3.org/TR/xslt-30/#func-current-merge-group) and
/// [§18.5.2](https://www.w3.org/TR/xslt-30/#func-current-merge-key) make an absent merge group
/// `XTDE3480` and an absent merge key `XTDE3510`.
fn register_documented_gaps(registry: &mut FunctionRegistry) {
    for name in ["accumulator-before", "accumulator-after"] {
        registry.add(FN_NAMESPACE, name, 1, move |_, arguments| {
            let lexical = string_of(arguments, 0)?;
            Err(xslt_error(
                "XTDE3340",
                &format!("`{lexical}` names no xsl:accumulator declaration in scope"),
            ))
        });
    }
    for arity in 0..=1 {
        registry.add(
            FN_NAMESPACE,
            "current-merge-group",
            arity,
            move |_, _arguments| {
                Err(xslt_error(
                    "XTDE3480",
                    "fn:current-merge-group was called where the current merge group is absent",
                ))
            },
        );
    }
    registry.add(FN_NAMESPACE, "current-merge-key", 0, |_, _| {
        Err(xslt_error(
            "XTDE3510",
            "fn:current-merge-key was called where the current merge key is absent",
        ))
    });
}

fn register_current(registry: &mut FunctionRegistry) {
    registry.add(FN_NAMESPACE, "current", 0, |_, _| {
        let runtime = current_runtime().ok_or_else(|| outside_transformation("fn:current"))?;
        // XSLT 3.0 §18.1: `current()` evaluated where the context item is absent is
        // `XTDE1360`, not the empty sequence.
        match runtime.current_item() {
            Some(item) => Ok(Sequence::singleton(item)),
            None => Err(xslt_error(
                "XTDE1360",
                "fn:current was called where the context item is absent",
            )),
        }
    });

    // XSLT 3.0 §18.9: the URI of the `xsl:result-document` instruction currently being
    // evaluated, or the empty sequence in temporary output state, or for the principal output
    // destination — this processor has no notion of a URI the principal result is ultimately
    // written to, so that destination's URI is always "not known" in the sense the function
    // description reserves for the empty sequence.
    registry.add(FN_NAMESPACE, "current-output-uri", 0, |_, _| {
        let runtime =
            current_runtime().ok_or_else(|| outside_transformation("fn:current-output-uri"))?;
        Ok(match runtime.current_output_uri() {
            Some(uri) => Sequence::from(AtomicValue::any_uri(uri)),
            None => Sequence::empty(),
        })
    });
}

/// The lexical name an availability function was handed, checked against the `EQName`
/// production and against the prefixes the stylesheet declares.
///
/// [XSLT 3.0 §18.2](https://www.w3.org/TR/xslt-30/#function-available) makes a name that is
/// not an `EQName`, or one whose prefix is not in scope, a dynamic error under the code the
/// caller names.
fn check_lexical_name(lexical: &str, code: &str) -> FnResult<()> {
    let trimmed = lexical.trim();
    if trimmed.starts_with("Q{") {
        return Ok(());
    }
    if !oxixml_qname::is_qname(trimmed) {
        return Err(xslt_error(
            code,
            &format!("`{lexical}` is not a valid EQName"),
        ));
    }
    let Some((prefix, _)) = trimmed.split_once(':') else {
        return Ok(());
    };
    if prefix == "xml" || prefix == "xsl" || prefix == "fn" || prefix == "xs" {
        return Ok(());
    }
    // Outside a transformation the only caller is a `use-when` expression evaluated while the
    // stylesheet is still being compiled, where the table of declared prefixes does not exist
    // yet; the prefix is taken on trust rather than reported as undeclared.
    let Some(runtime) = current_runtime() else {
        return Ok(());
    };
    if runtime.ir.declared_prefixes.contains(prefix) {
        return Ok(());
    }
    Err(xslt_error(
        code,
        &format!("no namespace declaration is in scope for the prefix `{prefix}`"),
    ))
}

fn register_key(registry: &mut FunctionRegistry) {
    for arity in 2..=3 {
        registry.add(FN_NAMESPACE, "key", arity, move |_, arguments| {
            let runtime = current_runtime().ok_or_else(|| outside_transformation("fn:key"))?;
            let lexical = string_of(arguments, 0)?;
            let name = parse_key_name(&lexical)?;
            let values = strings_of(arguments, 1)?;
            let origin = match arguments.get(2).and_then(Sequence::first) {
                Some(Item::Node(node)) => node.clone(),
                // XSLT 3.0 §18.3: without a third argument the document to search is "the
                // document containing the context node". That is the node in focus *where the
                // call is written*, which a path step rebinds — `$e/key('k','v')` searches
                // `$e`'s tree, not the template's own (the suite's key-072). The evaluator
                // publishes that focus for the duration of the call; the transformation's own
                // record of the current node is the fallback for a call made from somewhere the
                // evaluator is not driving.
                _ => match calling_context_node().or_else(|| runtime.current_item()) {
                    Some(Item::Node(node)) => node,
                    // XSLT 3.0 §18.3 / the suite's error-1270a: calling the two-argument form
                    // with no context node at all is `XTDE1270` — the same code `key_index`
                    // already raises when a node *is* available but its tree is not rooted at
                    // a document node, not the generic `XPTY0004` a plain argument-type
                    // mismatch would be.
                    _ => {
                        return Err(xslt_error(
                            "XTDE1270",
                            "fn:key was called with two arguments where there is no context \
                             node to identify the document to search",
                        ));
                    }
                },
            };
            let mut transformer = Transformer {
                runtime: std::rc::Rc::clone(&runtime),
            };
            let found = transformer
                .key_lookup(&name, &values, &origin)
                .map_err(convert)?;
            Ok(nodes(found))
        });
    }
}

/// Parses the lexical `QName` a `key()` call names its key with.
///
/// The prefix is resolved against the namespaces the *stylesheet* declared, which the runtime
/// knows through the key declarations themselves: a key is looked up by expanded name, and an
/// unprefixed name is in no namespace.
fn parse_key_name(lexical: &str) -> FnResult<ExpandedName> {
    let runtime = current_runtime().ok_or_else(|| outside_transformation("fn:key"))?;
    let lexical = lexical.trim();
    match lexical.split_once(':') {
        None => Ok(ExpandedName::new(None::<&str>, lexical)),
        Some((prefix, local)) => runtime
            .ir
            .keys
            .iter()
            .map(|definition| &definition.name)
            // A prefixed `EQName` always expands to a non-empty namespace, so a key declared
            // in no namespace is not the one `my:k` names — `error-1260e` turns on exactly
            // that distinction.
            .find(|name| name.local_name() == local && name.namespace().is_some())
            .cloned()
            .ok_or_else(|| {
                FnError::with_name(
                    ExpandedName::new(Some(crate::error::ERROR_NAMESPACE), "XTDE1260"),
                    format!("no xsl:key named `{prefix}:{local}` is declared"),
                )
            }),
    }
}

fn register_document(registry: &mut FunctionRegistry) {
    for arity in 1..=2 {
        registry.add(FN_NAMESPACE, "document", arity, move |_, arguments| {
            let runtime = current_runtime().ok_or_else(|| outside_transformation("fn:document"))?;
            let Some(resolver) = &runtime.resolver else {
                return Err(FnError::new(
                    FnErrorCode::Fodc0002,
                    "no resolver is installed, so document() cannot retrieve anything",
                ));
            };
            // A node supplied as the second argument fixes the base URI; a *parentless* node
            // with no base URI of its own leaves the reference unresolvable, which XSLT 3.0
            // §18.6 makes `XTDE1162` rather than a fall-back to the static base URI.
            let base = match arguments.get(1).and_then(Sequence::first) {
                Some(Item::Node(node)) => base_uri_of(node, runtime.base_uri.as_deref()),
                _ => runtime.base_uri.clone(),
            };
            let mut found = Vec::new();
            let items: Vec<Item> = arguments
                .first()
                .map(|sequence| sequence.iter().cloned().collect())
                .unwrap_or_default();
            for item in items {
                let reference = item.string_value()?;
                if reference.is_empty() {
                    continue;
                }
                // A URI held in a node is resolved against *that node's* base URI.
                let base = match &item {
                    Item::Node(node) if arguments.len() < 2 => {
                        base_uri_of(node, runtime.base_uri.as_deref())
                    }
                    _ => base.clone(),
                };
                // XSLT 3.0 §18.6 gives `fn:document` its own error codes rather than the
                // generic `FODC0002` of `fn:doc`: a fragment identifier the processor cannot
                // honour is `XTRE1160`, and a relative reference with no base URI to resolve
                // it against is `XTDE1162`.
                if reference.contains('#') {
                    return Err(xslt_error(
                        "XTRE1160",
                        &format!(
                            "the fragment identifier of `{reference}` names no media type this processor recognizes"
                        ),
                    ));
                }
                if base.is_none() && !is_absolute_uri(&reference) {
                    return Err(xslt_error(
                        "XTDE1162",
                        &format!("`{reference}` is relative and there is no base URI to resolve it against"),
                    ));
                }
                let uri = resolver.resolve_uri(&reference, base.as_deref());
                let Some(node) = resolver
                    .document(&uri)
                    .or_else(|| resolver.document(&reference))
                else {
                    return Err(FnError::new(
                        FnErrorCode::Fodc0002,
                        format!("the document `{reference}` could not be retrieved"),
                    ));
                };
                let node = runtime.stripper.apply(&uri, node);
                if !found.contains(&node) {
                    found.push(node);
                }
            }
            if arguments.first().is_some_and(Sequence::is_empty) {
                return Ok(Sequence::empty());
            }
            Ok(nodes(found))
        });
    }
}

fn register_availability(registry: &mut FunctionRegistry) {
    registry.add(FN_NAMESPACE, "system-property", 1, |_, arguments| {
        let lexical = string_of(arguments, 0)?;
        check_lexical_name(&lexical, "XTDE1390")?;
        let local = lexical.rsplit(':').next().unwrap_or(&lexical).to_owned();
        let prefixed = lexical.contains(':');
        let version = current_runtime().map_or(XsltVersion::V30, |runtime| runtime.ir.version);
        let value = match local.as_str() {
            "version" if prefixed => version.as_str().to_owned(),
            "vendor" if prefixed => "COOLJAPAN OxiXML".to_owned(),
            "vendor-url" if prefixed => "https://github.com/cool-japan/oxixml".to_owned(),
            "product-name" if prefixed => "oxixml-xslt".to_owned(),
            "product-version" if prefixed => env!("CARGO_PKG_VERSION").to_owned(),
            "is-schema-aware" if prefixed => "no".to_owned(),
            "supports-serialization" if prefixed => "yes".to_owned(),
            "supports-backwards-compatibility" if prefixed => "yes".to_owned(),
            "supports-namespace-axis" if prefixed => "yes".to_owned(),
            "supports-streaming" if prefixed => "no".to_owned(),
            "supports-dynamic-evaluation" if prefixed => "no".to_owned(),
            "supports-higher-order-functions" if prefixed => "yes".to_owned(),
            "xpath-version" if prefixed => "3.1".to_owned(),
            "xsd-version" if prefixed => "1.1".to_owned(),
            _ => String::new(),
        };
        Ok(Sequence::from(AtomicValue::string(value)))
    });

    registry.add(FN_NAMESPACE, "element-available", 1, |_, arguments| {
        let lexical = string_of(arguments, 0)?;
        check_lexical_name(&lexical, "XTDE1440")?;
        let available = match lexical.split_once(':') {
            Some((_, local)) => is_available_instruction(local),
            None => false,
        };
        Ok(Sequence::from(AtomicValue::boolean(available)))
    });

    for arity in 1..=2 {
        registry.add(
            FN_NAMESPACE,
            "function-available",
            arity,
            move |_, arguments| {
                let lexical = string_of(arguments, 0)?;
                check_lexical_name(&lexical, "XTDE1400")?;
                let wanted_arity = arguments
                    .get(1)
                    .and_then(Sequence::first)
                    .and_then(|item| item.as_atomic().and_then(AtomicValue::as_f64))
                    .map(|value| value as usize);
                Ok(Sequence::from(AtomicValue::boolean(function_available(
                    &lexical,
                    wanted_arity,
                ))))
            },
        );
    }

    registry.add(FN_NAMESPACE, "type-available", 1, |_, arguments| {
        let lexical = string_of(arguments, 0)?;
        let local = lexical.rsplit(':').next().unwrap_or(&lexical);
        let known = oxixml_infoset::AtomicType::from_local_name(local).is_some()
            || matches!(
                local,
                "anyType" | "untyped" | "anySimpleType" | "anyAtomicType" | "item"
            );
        Ok(Sequence::from(AtomicValue::boolean(
            known && lexical.contains(':'),
        )))
    });

    // The unparsed-entity accessors need a DTD, which the data model this processor reads does
    // not retain; they answer as a document with no unparsed entities would. The single-argument
    // forms still have to check that a document node is in reach — XSLT 3.0 §18.3.
    registry.add(FN_NAMESPACE, "unparsed-entity-uri", 1, |_, _| {
        rooted_at_a_document("XTDE1370")?;
        Ok(Sequence::from(AtomicValue::any_uri("")))
    });
    registry.add(FN_NAMESPACE, "unparsed-entity-public-id", 1, |_, _| {
        rooted_at_a_document("XTDE1380")?;
        Ok(Sequence::from(AtomicValue::string("")))
    });
    registry.add(FN_NAMESPACE, "unparsed-entity-uri", 2, |_, _| {
        Ok(Sequence::from(AtomicValue::any_uri("")))
    });
    registry.add(FN_NAMESPACE, "unparsed-entity-public-id", 2, |_, _| {
        Ok(Sequence::from(AtomicValue::string("")))
    });
}

/// The base URI a node supplies for resolving a relative reference: its own, or the static
/// base URI when the node is part of a tree that has one.
fn base_uri_of(node: &NodeRef, static_base: Option<&str>) -> Option<String> {
    if let Some(uri) = node.base_uri() {
        return Some(uri);
    }
    // A parentless node that is not a document node — a text node a stylesheet built, say —
    // belongs to no tree with a URI, so there is nothing to resolve against.
    if node.parent().is_none() && node.node_kind() != oxixml_infoset::NodeKind::Document {
        return None;
    }
    static_base.map(str::to_owned)
}

/// Whether a URI reference is absolute — it has a scheme, so no base URI is needed.
fn is_absolute_uri(reference: &str) -> bool {
    match reference.split_once(':') {
        Some((scheme, _)) => {
            !scheme.is_empty()
                && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        None => false,
    }
}

/// Checks that a context node is in scope and that its root is a document node, which the
/// single-argument unparsed-entity accessors require.
fn rooted_at_a_document(code: &str) -> FnResult<()> {
    let node = current_runtime()
        .and_then(|runtime| runtime.current_item())
        .and_then(|item| item.as_node().cloned());
    let Some(node) = node else {
        return Err(xslt_error(code, "there is no context node"));
    };
    if node.root().node_kind() == oxixml_infoset::NodeKind::Document {
        return Ok(());
    }
    Err(xslt_error(
        code,
        "the root of the tree containing the context node is not a document node",
    ))
}

/// Whether `function-available()` should say yes.
fn function_available(lexical: &str, arity: Option<usize>) -> bool {
    let library = registry();
    let (prefix, local) = match lexical.trim().split_once(':') {
        Some((prefix, local)) => (Some(prefix), local),
        None => (None, lexical.trim()),
    };
    if let Some(runtime) = current_runtime() {
        let declared = runtime.ir.functions.keys().any(|(name, declared_arity)| {
            name.local_name() == local && arity.is_none_or(|wanted| wanted == *declared_arity)
        });
        if declared {
            return true;
        }
    }
    if prefix.is_some_and(|prefix| prefix == "xsl") {
        return false;
    }
    let name = ExpandedName::new(Some(FN_NAMESPACE), local);
    match arity {
        Some(arity) => library.contains(&name, arity),
        None => (0..=8).any(|arity| library.contains(&name, arity)),
    }
}

fn register_grouping(registry: &mut FunctionRegistry) {
    registry.add(FN_NAMESPACE, "current-group", 0, |_, _| {
        let runtime =
            current_runtime().ok_or_else(|| outside_transformation("fn:current-group"))?;
        // XSLT 3.0 §14.5: outside `xsl:for-each-group` there is no current group at all,
        // which is an error rather than an empty sequence.
        match runtime.current_group() {
            Some(group) => Ok(Sequence::from_items(group)),
            None => Err(xslt_error("XTDE1061", "there is no current group")),
        }
    });

    registry.add(FN_NAMESPACE, "current-grouping-key", 0, |_, _| {
        let runtime =
            current_runtime().ok_or_else(|| outside_transformation("fn:current-grouping-key"))?;
        match runtime.current_grouping_key() {
            Some(key) => Ok(key),
            None => Err(xslt_error("XTDE1071", "there is no current grouping key")),
        }
    });

    registry.add(FN_NAMESPACE, "regex-group", 1, |_, arguments| {
        let runtime = current_runtime().ok_or_else(|| outside_transformation("fn:regex-group"))?;
        let index = arguments
            .first()
            .and_then(Sequence::first)
            .and_then(|item| item.as_atomic().and_then(AtomicValue::as_f64))
            .unwrap_or(0.0)
            .max(0.0) as usize;
        Ok(Sequence::from(AtomicValue::string(
            runtime.regex_group(index).unwrap_or_default(),
        )))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_xslt_additions_are_registered() {
        let library = registry();
        for (local, arity) in [
            ("current", 0),
            ("current-output-uri", 0),
            ("key", 2),
            ("key", 3),
            ("document", 1),
            ("system-property", 1),
            ("element-available", 1),
            ("function-available", 1),
            ("current-group", 0),
            ("current-grouping-key", 0),
            ("regex-group", 1),
            ("copy-of", 0),
            ("snapshot", 0),
        ] {
            assert!(
                library.contains(&ExpandedName::new(Some(FN_NAMESPACE), local), arity),
                "fn:{local}#{arity} should be registered"
            );
        }
    }

    #[test]
    fn availability_reports_the_library() {
        assert!(function_available("substring", Some(2)));
        assert!(!function_available("nonesuch", None));
        assert!(!function_available("xsl:nonesuch", None));
    }

    #[test]
    fn the_functions_refuse_to_run_outside_a_transformation() {
        let library = registry();
        let current = library
            .lookup(&ExpandedName::new(Some(FN_NAMESPACE), "current"), 0)
            .expect("fn:current is registered");
        let context = oxixml_fn::FnContext::new();
        assert!(current.call(&context, &[]).is_err());
    }
}
