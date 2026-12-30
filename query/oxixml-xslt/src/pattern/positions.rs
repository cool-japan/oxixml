//! The predicates of a pattern step that count positions.
//!
//! Whether `item[@k = 3][1]` keeps an `item` depends on the siblings before it, and matching each
//! of `n` siblings by counting afresh is quadratic. Within a transformation the count is
//! therefore kept from one match to the next, by step and context node ([`super::selections`]):
//! which nodes the step selects from the context node, and how far the search for the one the
//! predicate keeps has come. The search looks at no more nodes than a match needs, and at none
//! twice.

use super::focus::{Reading, Reads};
use super::path::{Selected, candidates, holds_alone};
use super::selections::PerNode;
use super::{PatternStep, StepPredicate, non_match_on_error, predicate_holds};
use crate::error::XsltResult;
use oxixml_infoset::{NodeId, NodeRef};
use oxixml_xpath::{DynamicContext, Focus};
use std::collections::HashMap;

/// The most nodes a step may select from one context node for them to be counted afresh each time:
/// so few cost less to count than to look up.
const FEW: usize = 16;

/// The counts of a transformation, by step and context node.
pub(crate) type Positions = PerNode<Count>;

/// How far the count of what one step selects from one context node has come.
pub(crate) struct Count {
    /// The nodes counted, in document order.
    nodes: Vec<NodeId>,
    /// Where each stands among them, when they are more than a [`FEW`].
    places: Option<HashMap<NodeId, usize>>,
    progress: Progress,
}

enum Progress {
    /// For a predicate that keeps the one node at a position, or the last one: the search for that
    /// node among those the predicates before keep.
    Search {
        /// How many nodes have been looked at, from the front for a position and from the back for
        /// the last one.
        looked_at: usize,
        /// How many of those the predicates before keep.
        kept: usize,
        /// Where the node looked for stands, once it is found.
        found: Option<usize>,
    },
    /// For any other predicate: the nodes held are those the predicates before keep, and the
    /// predicate is evaluated for the node being matched with its place among them.
    Settled,
}

impl Count {
    fn new(nodes: &[NodeRef], progress: Progress) -> Self {
        let nodes: Vec<NodeId> = nodes.iter().map(NodeRef::id).collect();
        let places = (nodes.len() > FEW).then(|| {
            nodes
                .iter()
                .enumerate()
                .map(|(place, node)| (*node, place))
                .collect()
        });
        Self {
            nodes,
            places,
            progress,
        }
    }

    /// Where `node` stands among the nodes counted, when it is one of them.
    fn place(&self, node: NodeId) -> Option<usize> {
        match &self.places {
            Some(places) => places.get(&node).copied(),
            None => self.nodes.iter().position(|counted| *counted == node),
        }
    }
}

/// Applies the step's predicates to what its axis selects from the context node, and reports
/// whether `node` survives them.
///
/// A predicate that does not depend on the position ([`super::focus`]) keeps or drops a node
/// whatever the others are, so each is first applied to `node` alone, and when every predicate
/// is of that kind nothing else is evaluated and the sequence is not even gathered. Otherwise
/// `node` has to be placed among the candidates that survive the predicates before the last
/// positional one. When those predicates are all independent of the position, each candidate
/// survives them on its own merits, and a number written as a literal, `[1]`, or `[last()]`
/// settles the matter by counting — before `node` until the position is passed, or after it
/// until a survivor turns up. Any other positional predicate is applied to every candidate, as
/// it needs the whole sequence — so a *candidate* whose value raises must not abort the match:
/// the error drops that candidate, as
/// [XSLT 3.0 §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors) has an error drop the item
/// being matched.
pub(super) fn predicates_keep(
    step: &PatternStep,
    node: &NodeRef,
    context_node: &NodeRef,
    selected: Selected<'_>,
    context: &DynamicContext,
) -> XsltResult<bool> {
    let predicates = &step.predicates;
    for predicate in predicates.iter().filter(|predicate| predicate.is_alone()) {
        if !holds_alone(predicate, node, context)? {
            return Ok(false);
        }
    }
    let Some(last_positional) = predicates
        .iter()
        .rposition(|predicate| !predicate.is_alone())
    else {
        return Ok(true);
    };
    let (before, from) = predicates.split_at(last_positional);
    let Some(positional) = from.first() else {
        return Ok(true);
    };
    let counting = Counting {
        before,
        positional,
        context,
    };
    // What the predicates before read decides whether the count can be kept; the one that counts
    // positions is evaluated, if at all, for `node` alone.
    let runtime = if matches!(selected, Selected::Itself)
        || before
            .iter()
            .any(|predicate| predicate.reads == Reads::More)
    {
        None
    } else {
        crate::run::current_runtime()
    };
    let part = std::ptr::from_ref(step) as usize;
    // Nothing is borrowed while a predicate is evaluated: a function it calls may match this very
    // step, which then counts for itself.
    let kept = runtime.as_ref().and_then(|runtime| {
        runtime
            .pattern_positions
            .borrow_mut()
            .take(part, context_node)
    });
    let mut count = match kept {
        Some(count) => count,
        None => {
            let nodes = candidates(step, node, selected);
            let few = nodes.len() <= FEW;
            let mut count = counting.start(nodes)?;
            if few {
                return counting.keeps(&mut count, node);
            }
            count
        }
    };
    let outcome = counting.keeps(&mut count, node);
    if let Some(runtime) = runtime {
        let weight = count.nodes.len();
        runtime
            .pattern_positions
            .borrow_mut()
            .put(part, context_node, count, weight);
    }
    outcome
}

/// The predicates of a step up to the last that counts positions.
struct Counting<'a> {
    before: &'a [StepPredicate],
    positional: &'a StepPredicate,
    context: &'a DynamicContext,
}

impl Counting<'_> {
    /// Starts the count of `nodes`, which is all the step selects from the context node.
    fn start(&self, nodes: Vec<NodeRef>) -> XsltResult<Count> {
        if matches!(self.positional.reading, Reading::Number(_) | Reading::Last)
            && self.before.iter().all(StepPredicate::is_alone)
        {
            let progress = Progress::Search {
                looked_at: 0,
                kept: 0,
                found: None,
            };
            return Ok(Count::new(&nodes, progress));
        }
        let mut current = nodes;
        for predicate in self.before {
            let size = current.len();
            let mut kept = Vec::with_capacity(size);
            for (offset, candidate) in current.into_iter().enumerate() {
                let focus = Focus::new(candidate.clone(), offset + 1, size);
                if self.holds(predicate, focus, offset + 1)? {
                    kept.push(candidate);
                }
            }
            current = kept;
        }
        Ok(Count::new(&current, Progress::Settled))
    }

    /// Whether `predicate` holds in `focus`, at `position`.
    fn holds(&self, predicate: &StepPredicate, focus: Focus, position: usize) -> XsltResult<bool> {
        #[cfg(test)]
        super::cost_tests::note(super::cost_tests::Counted::Predicate);
        let scoped = self.context.clone().with_focus(focus);
        non_match_on_error(predicate_holds(&predicate.expression, &scoped, position))
    }

    /// Whether `node`, which has passed the predicates that do not depend on the position, is
    /// kept by the others.
    fn keeps(&self, count: &mut Count, node: &NodeRef) -> XsltResult<bool> {
        let Some(place) = count.place(node.id()) else {
            return Ok(false);
        };
        let size = count.nodes.len();
        let Progress::Search {
            looked_at,
            kept,
            found,
        } = &mut count.progress
        else {
            let focus = Focus::new(node.clone(), place + 1, size);
            return self.holds(self.positional, focus, place + 1);
        };
        // The search goes on until it has passed `node` or found what it looks for.
        let from_the_back = self.positional.reading == Reading::Last;
        let wanted = match self.positional.reading {
            Reading::Number(wanted) if wanted >= 1.0 && wanted.fract() == 0.0 => wanted,
            Reading::Number(_) => return Ok(false),
            _ => 1.0,
        };
        let until = if from_the_back {
            size - place
        } else {
            place + 1
        };
        while found.is_none() && *looked_at < until {
            let at = if from_the_back {
                size - 1 - *looked_at
            } else {
                *looked_at
            };
            let survives = match count.nodes.get(at) {
                // `node` has passed the predicates before.
                _ if at == place => true,
                Some(candidate) => {
                    let candidate = NodeRef::new(node.store().clone(), *candidate);
                    self.survives(&candidate)?
                }
                None => false,
            };
            *looked_at += 1;
            if survives {
                *kept += 1;
                if *kept as f64 == wanted {
                    *found = Some(at);
                }
            }
        }
        Ok(*found == Some(place))
    }

    /// Whether `candidate` passes the predicates before, none of which depends on the position.
    fn survives(&self, candidate: &NodeRef) -> XsltResult<bool> {
        for predicate in self.before {
            if !holds_alone(predicate, candidate, self.context)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
