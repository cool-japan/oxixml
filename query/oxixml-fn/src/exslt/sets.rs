//! [EXSLT Sets](http://exslt.org/set/).

use super::{SETS_NAMESPACE, boolean_result, nodes, nodes_result};
use crate::error::FnResult;
use crate::registry::FunctionRegistry;
use oxixml_infoset::{DocumentOrderKey, NodeRef, Sequence, XdmNode};
use std::collections::HashSet;

pub(super) fn register(registry: &mut FunctionRegistry) {
    registry.add(SETS_NAMESPACE, "difference", 2, |_, arguments| {
        let (first, second) = both(arguments, "set:difference")?;
        let second = keys(&second);
        Ok(nodes_result(first.into_iter().filter(|node| {
            !second.contains(&node.document_order_key())
        })))
    });
    registry.add(SETS_NAMESPACE, "intersection", 2, |_, arguments| {
        let (first, second) = both(arguments, "set:intersection")?;
        let second = keys(&second);
        Ok(nodes_result(first.into_iter().filter(|node| {
            second.contains(&node.document_order_key())
        })))
    });
    registry.add(SETS_NAMESPACE, "has-same-node", 2, |_, arguments| {
        let (first, second) = both(arguments, "set:has-same-node")?;
        let second = keys(&second);
        Ok(boolean_result(
            first
                .iter()
                .any(|node| second.contains(&node.document_order_key())),
        ))
    });
    registry.add(SETS_NAMESPACE, "distinct", 1, |_, arguments| {
        let mut seen = HashSet::new();
        Ok(nodes_result(
            nodes(arguments, 0, "set:distinct")?
                .into_iter()
                .filter(|node| seen.insert(node.string_value())),
        ))
    });
    registry.add(SETS_NAMESPACE, "leading", 2, |_, arguments| {
        let (mut first, second) = both(arguments, "set:leading")?;
        if let Some(at) = divide(&first, &second) {
            first.truncate(at.unwrap_or(0));
        }
        Ok(nodes_result(first))
    });
    registry.add(SETS_NAMESPACE, "trailing", 2, |_, arguments| {
        let (first, second) = both(arguments, "set:trailing")?;
        let start = match divide(&first, &second) {
            Some(at) => at.map_or(first.len(), |at| at + 1),
            None => 0,
        };
        Ok(nodes_result(first.into_iter().skip(start)))
    });
}

fn both(arguments: &[Sequence], what: &str) -> FnResult<(Vec<NodeRef>, Vec<NodeRef>)> {
    Ok((nodes(arguments, 0, what)?, nodes(arguments, 1, what)?))
}

fn keys(nodes: &[NodeRef]) -> HashSet<DocumentOrderKey> {
    nodes.iter().map(XdmNode::document_order_key).collect()
}

/// Where in `first` the first node of `second` is: `None` when `second` is empty, in which case
/// EXSLT returns `first`, and `Some(None)` when it is not in `first`, which gives an empty set.
fn divide(first: &[NodeRef], second: &[NodeRef]) -> Option<Option<usize>> {
    let boundary = second.first()?;
    Some(first.iter().position(|node| node == boundary))
}
