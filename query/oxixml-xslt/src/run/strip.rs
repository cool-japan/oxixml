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

/// Whether an attribute is `xml:space`, and then whether its value is `preserve`.
fn space_attribute(attribute: &NodeRef) -> Option<bool> {
    let name = attribute.node_name()?;
    (name.namespace() == Some(oxixml_qname::XML_NAMESPACE) && name.local_name() == "space")
        .then(|| attribute.string_value() == "preserve")
}

/// The children of `node` that whitespace stripping leaves, where `preserve` says what
/// `xml:space` has in force for it.
fn remaining_children(ir: &StylesheetIr, node: &NodeRef, preserve: bool) -> Vec<NodeRef> {
    let mut children = node.children();
    if node.node_kind() == NodeKind::Element && !preserve && strips_whitespace(ir, node) {
        children.retain(|child| {
            child.node_kind() != NodeKind::Text || !child.string_value().is_xml_blank()
        });
    }
    children
}

/// The counterpart of `target` inside `stripped`, the whitespace-stripped copy of `source`.
///
/// The way down to it is the one [`strip_whitespace`] took — the same `xml:space` state, the
/// same [`remaining_children`] — so the correspondence it reports is the one the copy was
/// actually built with rather than a guess reconstructed from the two trees.
pub(super) fn locate_in_stripped(
    ir: &StylesheetIr,
    source: &NodeRef,
    stripped: &NodeRef,
    target: &NodeRef,
) -> Option<NodeRef> {
    let mut path = Vec::new();
    let mut at = target.clone();
    while at != *source {
        let parent = at.parent()?;
        path.push(std::mem::replace(&mut at, parent));
    }
    let mut preserve = false;
    let (mut original, mut copy) = (source.clone(), stripped.clone());
    while let Some(step) = path.pop() {
        match step.node_kind() {
            NodeKind::Attribute => {
                // The attributes are copied in order and none is ever dropped.
                let position = original.attributes().iter().position(|of| *of == step)?;
                copy = copy.attributes().get(position)?.clone();
            }
            NodeKind::Namespace => {
                let name = step.node_name();
                copy = copy
                    .namespaces()
                    .into_iter()
                    .find(|binding| binding.node_name() == name)?;
            }
            _ => {
                for attribute in original.attributes() {
                    preserve = space_attribute(&attribute).unwrap_or(preserve);
                }
                let position = remaining_children(ir, &original, preserve)
                    .iter()
                    .position(|child| *child == step)?;
                copy = copy.children().get(position)?.clone();
            }
        }
        original = step;
    }
    Some(copy)
}

/// Applies the whitespace-stripping rules to a source tree, producing a stripped copy.
///
/// [XSLT 3.0 §4.4.2](https://www.w3.org/TR/xslt-30/#strip) removes a whitespace-only text node
/// unless its parent preserves space, `xml:space="preserve"` is in force, or the node is the
/// only text in an element that `xsl:preserve-space` names.
///
/// The document is as deep as whoever wrote it made it, so what is still to be copied is kept
/// here and not on the stack.
///
/// # Errors
///
/// `XTDE0001` when the copy cannot be built, and `OXIXML0003` when it is larger than the trees of
/// the transformation may be.
pub(crate) fn strip_whitespace(ir: &StylesheetIr, root: &NodeRef) -> XsltResult<ResultTree> {
    /// The children left at one level.
    struct Level {
        rest: std::vec::IntoIter<NodeRef>,
        preserve: bool,
        /// Whether an element is to be closed after them.
        closes: bool,
    }
    let mut builder = crate::tree::ResultBuilder::without_origins();
    builder.set_document_uri(root.document_uri());
    // The stripped tree is the same document, retrieved from the same place, so it keeps both
    // URIs; its DTD declared the same unparsed entities and notations, which
    // `fn:unparsed-entity-uri` and `fn:unparsed-entity-public-id` read.
    builder.set_base_uri(root.base_uri().or_else(|| root.document_uri()));
    builder.carry_declarations(&root.root());
    let mut levels = vec![Level {
        rest: vec![root.clone()].into_iter(),
        preserve: false,
        closes: false,
    }];
    while let Some(level) = levels.last_mut() {
        let preserve = level.preserve;
        let Some(node) = level.rest.next() else {
            if level.closes {
                builder.end_element()?;
            }
            levels.pop();
            continue;
        };
        match node.node_kind() {
            NodeKind::Document => levels.push(Level {
                rest: node.children().into_iter(),
                preserve,
                closes: false,
            }),
            NodeKind::Element => {
                oxixml_fn::function::CallLimits::check_deadline()?;
                let preserve = copy_start_tag(&node, &mut builder)?.unwrap_or(preserve);
                levels.push(Level {
                    rest: remaining_children(ir, &node, preserve).into_iter(),
                    preserve,
                    closes: true,
                });
            }
            _ => copy_leaf(&node, &mut builder)?,
        }
    }
    Ok(builder.build()?.0)
}

/// Opens a copy of an element with its namespaces and attributes, and says what its `xml:space`
/// attribute asks for, if it has one.
fn copy_start_tag(
    node: &NodeRef,
    builder: &mut crate::tree::ResultBuilder,
) -> XsltResult<Option<bool>> {
    let name = node
        .node_name()
        .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
    let namespaces = node.namespaces();
    let prefix = namespaces.iter().find_map(|binding| {
        (Some(binding.string_value().as_str()) == name.namespace())
            .then(|| binding.node_name().map(|n| n.local_name().to_owned()))
            .flatten()
    });
    builder.start_element(name, prefix)?;
    builder.note_position(node.source_position());
    for binding in namespaces {
        let prefix = binding.node_name().map(|n| n.local_name().to_owned());
        if prefix.as_deref() == Some("xml") {
            continue;
        }
        builder.namespace(prefix, &binding.string_value())?;
    }
    let mut preserve = None;
    for attribute in node.attributes() {
        preserve = space_attribute(&attribute).or(preserve);
        let name = attribute
            .node_name()
            .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
        // Stripping whitespace does not make a new document: §4.4.2 removes text nodes from the
        // one that was parsed, so an attribute the DTD declared `ID` is still an ID here. `fn:id`
        // and an `id(…)` pattern read exactly that property (`id-028` … `id-031` strip space and
        // then match on `id('id2')`).
        builder.typed_attribute(
            name,
            None,
            attribute.string_value(),
            attribute.is_id(),
            attribute.is_idref(),
        )?;
        builder.note_position(attribute.source_position());
    }
    Ok(preserve)
}

/// Copies a text, comment or processing-instruction node.
fn copy_leaf(node: &NodeRef, builder: &mut crate::tree::ResultBuilder) -> XsltResult<()> {
    match node.node_kind() {
        NodeKind::Text => builder.text(&node.string_value(), false)?,
        NodeKind::Comment => builder.comment(&node.string_value())?,
        NodeKind::ProcessingInstruction => {
            let target = node
                .node_name()
                .map(|name| name.local_name().to_owned())
                .unwrap_or_default();
            builder.processing_instruction(&target, &node.string_value())?;
        }
        _ => return Ok(()),
    }
    builder.note_position(node.source_position());
    Ok(())
}
