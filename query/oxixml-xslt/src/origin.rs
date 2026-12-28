//! [`NodeOrigin`] — which instruction made a node of the result, and from what.

use crate::location::Location;
use crate::tree::ResultStore;
use oxixml_infoset::{NodeRef, XdmNode};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Weak};

/// Where a node of a result tree comes from.
///
/// A transformation keeps this when it is asked to with
/// [`Parameters::with_node_origins`](crate::Parameters::with_node_origins), and
/// [`ResultTree::origin`](crate::ResultTree::origin) answers it: a processor that reads the result
/// — a formatter, a validator — can then point at the stylesheet and at the source document
/// instead of at a tree nobody wrote.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::{ParseOptions, Tree, XdmNode};
/// use oxixml_xslt::{Parameters, StaticOptions, Stylesheet};
///
/// let compiled = Stylesheet::compile_str_with(
///     "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\n\
///      <xsl:template match='p'><block/></xsl:template>\n\
///      </xsl:stylesheet>",
///     StaticOptions::new().with_base_uri("urn:style.xsl"),
/// )?;
/// let options = ParseOptions::default()
///     .document_uri("urn:in.xml")
///     .record_source_positions(true);
/// let source = Tree::parse_str_with("<doc>\n  <p/></doc>", options)?;
/// let result = compiled.transform_with(
///     &source.root(),
///     &Parameters::new().with_node_origins(true),
/// )?;
/// let block = result.root().children().into_iter().last().expect("the block");
/// let origin = result.tree().origin(&block).expect("origins are kept");
/// assert_eq!(origin.instruction().expect("known").to_string(), "urn:style.xsl:2:25");
/// assert_eq!(origin.source().expect("known").to_string(), "urn:in.xml:2:3");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeOrigin {
    instruction: Option<Location>,
    source: Option<Location>,
}

impl NodeOrigin {
    /// Where the instruction, or the literal result element, that made the node is written.
    ///
    /// A node that was built in a variable and copied from there names the instruction that built
    /// it. `None` when the stylesheet does not know its own positions.
    #[must_use]
    pub const fn instruction(&self) -> Option<&Location> {
        self.instruction.as_ref()
    }

    /// Where the node being processed at that moment is written: the context node, or the
    /// innermost one there was, where the context item is not a node.
    ///
    /// For a node copied from a source document this is the original. Lines and columns are known
    /// for a document parsed with
    /// [`record_source_positions`](oxixml_infoset::ParseOptions::record_source_positions).
    #[must_use]
    pub const fn source(&self) -> Option<&Location> {
        self.source.as_ref()
    }
}

/// What is being executed, innermost last.
#[derive(Debug)]
struct Activity {
    instruction: Option<Location>,
    node: Option<NodeRef>,
    /// The origin of what it makes, once it has made anything.
    origin: OnceCell<Arc<NodeOrigin>>,
}

/// Keeps track of the origins of the nodes one transformation makes.
#[derive(Debug, Default)]
pub(crate) struct Origins {
    activities: RefCell<Vec<Activity>>,
    /// The trees made so far that are still in use, by tree id, so that a copy of one of their
    /// nodes can take over its origin.
    trees: RefCell<HashMap<u64, Weak<ResultStore>>>,
    /// The URI of the document asked about last, whose nodes share one copy of it.
    uri: RefCell<Option<(u64, Option<Arc<str>>)>>,
}

impl Origins {
    /// Enters an instruction, or without one the built-in rule for `node`.
    pub(crate) fn enter(&self, instruction: Option<&Location>, node: Option<&NodeRef>) {
        let mut activities = self.activities.borrow_mut();
        let around = activities.last();
        let activity = Activity {
            instruction: instruction
                .or_else(|| around.and_then(|around| around.instruction.as_ref()))
                .cloned(),
            node: node
                .or_else(|| around.and_then(|around| around.node.as_ref()))
                .cloned(),
            origin: OnceCell::new(),
        };
        activities.push(activity);
    }

    pub(crate) fn leave(&self) {
        self.activities.borrow_mut().pop();
    }

    /// The origin of a node made now.
    pub(crate) fn current(&self) -> Option<Arc<NodeOrigin>> {
        let activities = self.activities.borrow();
        let activity = activities.last()?;
        let origin = activity.origin.get_or_init(|| {
            Arc::new(NodeOrigin {
                instruction: activity.instruction.clone(),
                source: activity.node.as_ref().and_then(|node| self.locate(node)),
            })
        });
        Some(Arc::clone(origin))
    }

    /// The origin of a copy of `node` made now.
    pub(crate) fn of_copy(&self, node: &NodeRef) -> Option<Arc<NodeOrigin>> {
        if let Some(origin) = self.recorded(node) {
            return Some(origin);
        }
        let instruction = self
            .activities
            .borrow()
            .last()
            .and_then(|activity| activity.instruction.clone());
        Some(Arc::new(NodeOrigin {
            instruction,
            source: self.locate(node),
        }))
    }

    /// Remembers a finished tree.
    pub(crate) fn register(&self, store: &Arc<ResultStore>) {
        let mut trees = self.trees.borrow_mut();
        if trees.len() == trees.capacity() {
            // Trees nobody holds any more make room before the table grows.
            trees.retain(|_, tree| tree.strong_count() > 0);
            let live = trees.len();
            trees.reserve(live + 1);
        }
        trees.insert(store.tree_id(), Arc::downgrade(store));
    }

    fn recorded(&self, node: &NodeRef) -> Option<Arc<NodeOrigin>> {
        let tree = node.document_order_key().tree;
        let store = self.trees.borrow().get(&tree)?.upgrade()?;
        store.origin(node.id()).cloned()
    }

    /// Where `node` is written: itself, or, for one this transformation made, its source.
    fn locate(&self, node: &NodeRef) -> Option<Location> {
        if let Some(origin) = self.recorded(node) {
            return origin.source.clone();
        }
        let tree = node.document_order_key().tree;
        let mut known = self.uri.borrow_mut();
        let uri = match known.as_ref() {
            Some((of, uri)) if *of == tree => uri.clone(),
            _ => {
                let uri: Option<Arc<str>> = node.root().document_uri().map(Arc::from);
                *known = Some((tree, uri.clone()));
                uri
            }
        };
        Location::new(uri, node.source_position())
    }
}
