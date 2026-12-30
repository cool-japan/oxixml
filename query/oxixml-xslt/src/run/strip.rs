//! `xsl:strip-space` and `xsl:preserve-space` applied to source trees
//! ([XSLT 3.0 §4.4.2](https://www.w3.org/TR/xslt-30/#strip)).

use crate::compile::StylesheetIr;
use crate::error::XsltResult;
use crate::names::XmlText as _;
use crate::tree::ResultTree;
use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};

/// Whether whitespace-only text under `parent` is stripped, per `xsl:strip-space`.
pub(crate) fn strips_whitespace(ir: &StylesheetIr, element: &NodeRef) -> bool {
    let Some(name) = element.node_name() else {
        return false;
    };
    // §4.4.2: of equal precedence and priority, "the declaration that appears last in declaration
    // order is used".
    let mut best: Option<(usize, f64, bool)> = None;
    for control in &ir.space_controls {
        let matched = match &control.test {
            crate::compile::SpaceTest::Any => true,
            crate::compile::SpaceTest::AnyLocal(namespace) => {
                name.namespace().unwrap_or_default() == namespace
            }
            crate::compile::SpaceTest::AnyNamespace(local) => name.local_name() == local,
            crate::compile::SpaceTest::Name(wanted) => *wanted == name,
        };
        if !matched {
            continue;
        }
        let candidate = (control.import_precedence, control.priority, control.strip);
        best = match best {
            Some(current) if (current.0, current.1) > (candidate.0, candidate.1) => Some(current),
            _ => Some(candidate),
        };
    }
    best.is_some_and(|(_, _, strip)| strip)
}

/// The counterpart of `target` inside `stripped`, the whitespace-stripped copy of `source`.
///
/// The walk mirrors [`copy_stripped`] step for step — the same `xml:space` state, the same
/// [`strips_whitespace`] decision — so the correspondence it reports is the one the copy was
/// actually built with rather than a guess reconstructed from the two trees.
pub(super) fn locate_in_stripped(
    ir: &StylesheetIr,
    source: &NodeRef,
    stripped: &NodeRef,
    target: &NodeRef,
    preserve: bool,
) -> Option<NodeRef> {
    if source == target {
        return Some(stripped.clone());
    }
    if !matches!(source.node_kind(), NodeKind::Document | NodeKind::Element) {
        return None;
    }
    let mut preserve_here = preserve;
    if source.node_kind() == NodeKind::Element {
        for (position, attribute) in source.attributes().into_iter().enumerate() {
            if attribute.node_name().is_some_and(|name| {
                name.namespace() == Some(oxixml_qname::XML_NAMESPACE)
                    && name.local_name() == "space"
            }) {
                preserve_here = attribute.string_value() == "preserve";
            }
            if &attribute == target {
                // The attributes are copied in order and none is ever dropped.
                return stripped.attributes().get(position).cloned();
            }
        }
    }
    let strip =
        source.node_kind() == NodeKind::Element && !preserve_here && strips_whitespace(ir, source);
    let mut copies = stripped.children().into_iter();
    for child in source.children() {
        if strip && child.node_kind() == NodeKind::Text && child.string_value().is_xml_blank() {
            continue;
        }
        let copy = copies.next()?;
        if let Some(found) = locate_in_stripped(ir, &child, &copy, target, preserve_here) {
            return Some(found);
        }
    }
    None
}

/// Applies the whitespace-stripping rules to a source tree, producing a stripped copy.
///
/// [XSLT 3.0 §4.4.2](https://www.w3.org/TR/xslt-30/#strip) removes a whitespace-only text node
/// unless its parent preserves space, `xml:space="preserve"` is in force, or the node is the
/// only text in an element that `xsl:preserve-space` names.
///
/// # Errors
///
/// `XTDE0001` when the copy cannot be built.
pub(crate) fn strip_whitespace(ir: &StylesheetIr, root: &NodeRef) -> XsltResult<ResultTree> {
    let mut builder = crate::tree::ResultBuilder::without_origins();
    builder.set_document_uri(root.document_uri());
    // The stripped tree is the same document, retrieved from the same place, so it keeps both
    // URIs; its DTD declared the same unparsed entities and notations, which
    // `fn:unparsed-entity-uri` and `fn:unparsed-entity-public-id` read.
    builder.set_base_uri(root.base_uri().or_else(|| root.document_uri()));
    builder.carry_declarations(&root.root());
    copy_stripped(ir, root, &mut builder, false)?;
    Ok(builder.build()?.0)
}

fn copy_stripped(
    ir: &StylesheetIr,
    node: &NodeRef,
    builder: &mut crate::tree::ResultBuilder,
    preserve: bool,
) -> XsltResult<()> {
    match node.node_kind() {
        NodeKind::Document => {
            for child in node.children() {
                copy_stripped(ir, &child, builder, preserve)?;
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
            builder.start_element(name, prefix);
            builder.note_position(node.source_position());
            for binding in node.namespaces() {
                let prefix = binding.node_name().map(|n| n.local_name().to_owned());
                if prefix.as_deref() == Some("xml") {
                    continue;
                }
                builder.namespace(prefix, &binding.string_value())?;
            }
            let mut preserve_here = preserve;
            for attribute in node.attributes() {
                let attribute_name = attribute
                    .node_name()
                    .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
                if attribute_name.namespace() == Some(oxixml_qname::XML_NAMESPACE)
                    && attribute_name.local_name() == "space"
                {
                    preserve_here = attribute.string_value() == "preserve";
                }
                // Stripping whitespace does not make a new document: §4.4.2 removes text nodes
                // from the one that was parsed, so an attribute the DTD declared `ID` is still
                // an ID here. `fn:id` and an `id(…)` pattern read exactly that property
                // (`id-028` … `id-031` strip space and then match on `id('id2')`).
                builder.typed_attribute(
                    attribute_name,
                    None,
                    attribute.string_value(),
                    attribute.is_id(),
                    attribute.is_idref(),
                )?;
                builder.note_position(attribute.source_position());
            }
            let strip = !preserve_here && strips_whitespace(ir, node);
            for child in node.children() {
                if strip
                    && child.node_kind() == NodeKind::Text
                    && child.string_value().is_xml_blank()
                {
                    continue;
                }
                copy_stripped(ir, &child, builder, preserve_here)?;
            }
            builder.end_element()?;
        }
        NodeKind::Text => {
            builder.text(&node.string_value(), false);
            builder.note_position(node.source_position());
        }
        NodeKind::Comment => {
            builder.comment(&node.string_value());
            builder.note_position(node.source_position());
        }
        NodeKind::ProcessingInstruction => {
            let target = node
                .node_name()
                .map(|name| name.local_name().to_owned())
                .unwrap_or_default();
            builder.processing_instruction(&target, &node.string_value())?;
            builder.note_position(node.source_position());
        }
        NodeKind::Attribute | NodeKind::Namespace => {}
    }
    Ok(())
}
