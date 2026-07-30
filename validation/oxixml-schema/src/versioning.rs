//! Conditional inclusion — the `vc:` attributes of
//! [XSD 1.1 Part 1 §4.2.6](https://www.w3.org/TR/xmlschema11-1/#cip).
//!
//! A schema document may guard any of its elements with attributes in the
//! *version control* namespace, so that one document can be written for several
//! versions of XML Schema at once: an element whose guard does not hold is
//! removed **before** the document is read, exactly as if it had never been
//! written, and no schema representation constraint is applied to it.
//!
//! | Attribute | The element is kept when |
//! |---|---|
//! | `vc:minVersion` | the processor's version is **at least** the value |
//! | `vc:maxVersion` | the processor's version is **less than** the value |
//! | `vc:typeAvailable` | **every** named type is known |
//! | `vc:typeUnavailable` | **some** named type is unknown |
//! | `vc:facetAvailable` | **every** named facet is known |
//! | `vc:facetUnavailable` | **some** named facet is unknown |
//!
//! All the guards on one element are conjoined, and removing an element removes
//! its descendants with it. The guards themselves are dropped from the document
//! afterwards, so nothing downstream has to know about them.
//!
//! An XSD 1.0 processor knows nothing of this namespace, so the pass runs only
//! under [`XsdVersion::V1_1`].

use oxixml_dom::{Document, NodeId, NodeKind};

use crate::error::SchemaError;
use crate::names::{VC_NS, XSD_NS, XsdVersion};
use crate::parse::{node_path, resolve_qname};

/// The constraining facets an XSD 1.1 processor knows, for `vc:facetAvailable`.
const KNOWN_FACETS: &[&str] = &[
    "length",
    "minLength",
    "maxLength",
    "pattern",
    "enumeration",
    "whiteSpace",
    "maxInclusive",
    "maxExclusive",
    "minInclusive",
    "minExclusive",
    "totalDigits",
    "fractionDigits",
    "assertion",
    "explicitTimezone",
];

/// Removes every element of `doc` whose `vc:` guards do not hold.
///
/// Returns `false` when the guard on `xs:schema` *itself* does not hold, in
/// which case the whole schema document contributes nothing — which the
/// appendix makes a legitimate outcome rather than an error
/// (`saxonData/VC/vc006`).
///
/// # Errors
///
/// Returns `src-cip` when a guard is not of the type the appendix gives it —
/// a `minVersion` that is not a decimal, or a `typeAvailable` entry that is not
/// a QName.
pub(crate) fn prune(
    doc: &mut Document,
    root: NodeId,
    version: XsdVersion,
) -> Result<bool, SchemaError> {
    if !version.is_1_1() {
        return Ok(true);
    }
    let known_types = crate::builtins::build(version)?;
    let mut doomed = Vec::new();
    let mut guards = Vec::new();
    collect(doc, root, &known_types, &mut doomed, &mut guards)?;
    // The document element has no parent to be removed from; a failed guard on
    // it disables the document instead.
    if !holds(doc, root, &known_types)? {
        return Ok(false);
    }
    for (parent, child) in doomed {
        let _ = doc.remove_child(parent, child);
    }
    // The guards have done their work; leaving them in would make every
    // element that carries one look as though it had an unknown attribute.
    for (element, attribute) in guards {
        let _ = doc.remove_attribute_node(element, attribute);
    }
    Ok(true)
}

/// Walks the document, recording the elements to remove and the guard
/// attributes to strip.
fn collect(
    doc: &Document,
    node: NodeId,
    known_types: &crate::schema::Schema,
    doomed: &mut Vec<(NodeId, NodeId)>,
    guards: &mut Vec<(NodeId, NodeId)>,
) -> Result<(), SchemaError> {
    let mut carries_guard = false;
    if let Some(element) = doc.element(node) {
        for attribute in element.attribute_ids() {
            let Some(data) = doc.attr(*attribute) else {
                continue;
            };
            if data.namespace_uri() != Some(VC_NS) {
                continue;
            }
            carries_guard = true;
            guards.push((node, *attribute));
        }
    }
    if carries_guard && !holds(doc, node, known_types)? {
        if let Some(parent) = doc.parent(node) {
            doomed.push((parent, node));
        }
        // Everything below a removed element goes with it, guards included.
        return Ok(());
    }
    let children: Vec<NodeId> = doc
        .children(node)
        .filter(|child| doc.kind(*child) == Some(NodeKind::Element))
        .collect();
    for child in children {
        collect(doc, child, known_types, doomed, guards)?;
    }
    Ok(())
}

/// Whether every `vc:` guard on `node` holds.
fn holds(
    doc: &Document,
    node: NodeId,
    known_types: &crate::schema::Schema,
) -> Result<bool, SchemaError> {
    // This processor is an XSD 1.1 processor, so it is version 1.1 exactly.
    const VERSION: f64 = 1.1;
    let mut kept = true;
    if let Some(text) = doc.get_attribute_ns(node, Some(VC_NS), "minVersion") {
        kept &= VERSION >= decimal(text, "minVersion", doc, node)?;
    }
    if let Some(text) = doc.get_attribute_ns(node, Some(VC_NS), "maxVersion") {
        kept &= VERSION < decimal(text, "maxVersion", doc, node)?;
    }
    if let Some(text) = doc.get_attribute_ns(node, Some(VC_NS), "typeAvailable") {
        for token in text.split_whitespace() {
            kept &= type_known(doc, node, token, known_types)?;
        }
    }
    if let Some(text) = doc.get_attribute_ns(node, Some(VC_NS), "typeUnavailable") {
        let mut any_missing = false;
        for token in text.split_whitespace() {
            any_missing |= !type_known(doc, node, token, known_types)?;
        }
        kept &= any_missing;
    }
    if let Some(text) = doc.get_attribute_ns(node, Some(VC_NS), "facetAvailable") {
        for token in text.split_whitespace() {
            kept &= facet_known(doc, node, token)?;
        }
    }
    if let Some(text) = doc.get_attribute_ns(node, Some(VC_NS), "facetUnavailable") {
        let mut any_missing = false;
        for token in text.split_whitespace() {
            any_missing |= !facet_known(doc, node, token)?;
        }
        kept &= any_missing;
    }
    Ok(kept)
}

fn decimal(text: &str, name: &str, doc: &Document, node: NodeId) -> Result<f64, SchemaError> {
    let text = crate::value::collapse(text);
    crate::bigdecimal::BigDecimal::parse(&text)
        .and_then(|value| value.to_string().parse::<f64>().ok())
        .ok_or_else(|| {
            SchemaError::new(
                "src-cip",
                format!("`vc:{name}` must be an `xs:decimal`, not `{text}`"),
            )
            .at(node_path(doc, node))
        })
}

/// Whether `token` names a type this processor knows.
///
/// Only the built-in datatypes can be answered here — the pass runs before any
/// user-defined component exists — which is what the appendix intends: the
/// guards exist to hide a *vocabulary* the processor may not have.
fn type_known(
    doc: &Document,
    node: NodeId,
    token: &str,
    known_types: &crate::schema::Schema,
) -> Result<bool, SchemaError> {
    let name =
        resolve_qname(doc, node, token).map_err(|error| error.or_at(node_path(doc, node)))?;
    Ok(known_types
        .find_type(name.namespace(), name.local_name())
        .is_some())
}

/// Whether `token` names a constraining facet this processor knows.
fn facet_known(doc: &Document, node: NodeId, token: &str) -> Result<bool, SchemaError> {
    let name =
        resolve_qname(doc, node, token).map_err(|error| error.or_at(node_path(doc, node)))?;
    Ok(name.namespace() == Some(XSD_NS) && KNOWN_FACETS.contains(&name.local_name()))
}
