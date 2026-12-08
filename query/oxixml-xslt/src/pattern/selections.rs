//! What the alternatives matched as their equivalent expression select from a tree, kept for
//! the rest of a transformation.
//!
//! An alternative whose expression has to be evaluated over the whole tree for every node it is
//! matched against — `x/(/list)`, `(/list/item | x)[1]`, `(key('k', '3') | x)[1]` — costs that
//! evaluation each time, which makes matching it against every node of a tree quadratic. What
//! the expression selects from the tree is the same each time, so long as it reads nothing but
//! the tree and the global variables ([`super::focus::Reads`]): it is computed at the first match
//! and every later match against a node of the same tree is a lookup. The global variables are
//! settled one by one while the transformation starts, so a selection is kept for one state of
//! them, and computed afresh when they have changed since.
//!
//! A selection does not keep its tree alive: it holds the identifiers of the nodes selected, and
//! the tree's store only weakly, so a tree the transformation lets go of — a temporary tree built
//! in a loop — is freed as it would be otherwise, and the selections kept for it are let go the
//! next time the store looks for trees that are gone. The selections are bounded as well: when
//! keeping another would take the nodes kept past [`MOST_NODES`], the ones kept so far are let go
//! first.

use oxixml_infoset::{NodeId, NodeRef, XdmStore};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Weak};

/// The most nodes kept, over every selection.
const MOST_NODES: usize = 1 << 20;

/// How many selections are kept before the store first looks for those whose tree is gone.
const FIRST_SWEEP: usize = 16;

/// The selections of one transformation, keyed by the address of the alternative — which lives
/// as long as the stylesheet the transformation runs — and the tree: the address of its store
/// and the identifier of its root. An entry holds the store weakly, which also keeps the address
/// from being taken by another store while the entry is there.
pub(crate) struct Selections {
    entries: HashMap<(usize, usize, NodeId), Kept>,
    nodes: usize,
    /// How many entries there may be before the store next lets go of the ones whose tree is gone.
    sweep_at: usize,
}

impl Default for Selections {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            nodes: 0,
            sweep_at: FIRST_SWEEP,
        }
    }
}

struct Kept {
    /// The state of the global variables the selection was computed under.
    generation: u64,
    /// The store the tree lives in, held weakly.
    store: Weak<dyn XdmStore>,
    /// The nodes of that store the expression selects.
    nodes: Rc<HashSet<NodeId>>,
}

/// The address of the store `node` lives in.
fn store_address(node: &NodeRef) -> usize {
    Arc::as_ptr(node.store()).cast::<()>() as usize
}

impl Selections {
    /// The nodes of the tree rooted at `root` that the alternative at `alternative` selects,
    /// when that was computed under the same state of the global variables.
    pub(super) fn get(
        &self,
        alternative: usize,
        root: &NodeRef,
        generation: u64,
    ) -> Option<Rc<HashSet<NodeId>>> {
        self.entries
            .get(&(alternative, store_address(root), root.id()))
            .filter(|kept| {
                kept.generation == generation
                    && kept
                        .store
                        .upgrade()
                        .is_some_and(|store| Arc::ptr_eq(&store, root.store()))
            })
            .map(|kept| Rc::clone(&kept.nodes))
    }

    /// Keeps which of `selected` — the nodes the alternative at `alternative` selects from the
    /// tree rooted at `root` — are nodes of that tree's store, and returns them.
    pub(super) fn keep(
        &mut self,
        alternative: usize,
        root: &NodeRef,
        generation: u64,
        selected: &[NodeRef],
    ) -> Rc<HashSet<NodeId>> {
        let address = store_address(root);
        let nodes: Rc<HashSet<NodeId>> = Rc::new(
            selected
                .iter()
                .filter(|node| store_address(node) == address)
                .map(NodeRef::id)
                .collect(),
        );
        if self.entries.len() >= self.sweep_at {
            self.entries.retain(|_, kept| kept.store.strong_count() > 0);
            self.nodes = self.entries.values().map(|kept| kept.nodes.len()).sum();
            self.sweep_at = FIRST_SWEEP.max(2 * self.entries.len());
        }
        if nodes.len() > MOST_NODES {
            return nodes;
        }
        if self.nodes + nodes.len() > MOST_NODES {
            self.entries.clear();
            self.nodes = 0;
        }
        self.nodes += nodes.len();
        let kept = Kept {
            generation,
            store: Arc::downgrade(root.store()),
            nodes: Rc::clone(&nodes),
        };
        if let Some(replaced) = self.entries.insert((alternative, address, root.id()), kept) {
            self.nodes = self.nodes.saturating_sub(replaced.nodes.len());
        }
        nodes
    }

    /// How many selections are held.
    #[cfg(test)]
    fn held(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::{Tree, XdmNode};

    /// A tree of `items` items under a `list` element.
    fn list(items: usize) -> Tree {
        let text = format!("<list>{}</list>", "<item/>".repeat(items));
        Tree::parse_str(&text).expect("the list parses")
    }

    /// A selection kept for a tree does not keep the tree alive, and once the tree is gone the
    /// store lets go of the selection too: over a thousand trees built, matched and dropped one
    /// after another, no tree outlives its last handle and the store never holds more than a
    /// few dozen selections.
    #[test]
    fn a_kept_selection_does_not_keep_its_tree_alive() {
        let mut selections = Selections::default();
        let mut most_held = 0;
        for alternative in [1, 2] {
            for _ in 0..1_000 {
                let tree = list(20);
                let root = tree.root();
                let first: Vec<NodeRef> = root
                    .children()
                    .into_iter()
                    .flat_map(|list| list.children())
                    .take(1)
                    .collect();
                let kept = selections.keep(alternative, &root, 0, &first);
                assert_eq!(kept.len(), 1);
                assert!(
                    selections
                        .get(alternative, &root, 0)
                        .is_some_and(|nodes| first.iter().all(|node| nodes.contains(&node.id())))
                );
                let store = Arc::downgrade(root.store());
                drop(first);
                drop(root);
                drop(tree);
                assert_eq!(
                    store.strong_count(),
                    0,
                    "the tree is freed with its last handle"
                );
                most_held = most_held.max(selections.held());
            }
        }
        assert!(most_held <= 2 * FIRST_SWEEP, "{most_held} selections held");
    }

    /// A selection is found again for its own tree only, under the same state of the global
    /// variables, and holds no node of another tree.
    #[test]
    fn a_kept_selection_is_found_for_its_own_tree_alone() {
        let mut selections = Selections::default();
        let one = list(3);
        let other = list(3);
        let elsewhere: Vec<NodeRef> = other.root().children();
        let kept = selections.keep(7, &one.root(), 1, &elsewhere);
        assert!(kept.is_empty());
        assert!(selections.get(7, &one.root(), 1).is_some());
        assert!(selections.get(7, &one.root(), 2).is_none());
        assert!(selections.get(7, &other.root(), 1).is_none());
        assert!(selections.get(8, &one.root(), 1).is_none());
    }
}
