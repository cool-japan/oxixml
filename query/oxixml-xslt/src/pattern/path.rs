//! Matching a path pattern right to left.
//!
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) has a node `N` match a
//! selection pattern when `N` is in the result of `root(.)//(EE)`, `EE` being the pattern read as
//! an expression with its first step adjusted. Every step of a path pattern takes a forward axis,
//! so each step selects nodes at or below its context node, and every context node a match can go
//! through is an ancestor-or-self of `N`. The matcher therefore starts at `N` with the last step
//! and works leftwards: a step is satisfied at a node when the node passes the step's node test
//! and there is a context node, found by inverting the step's axis, from which the step's
//! predicates keep the node and which the steps to its left reach in turn.
//!
//! The axes invert as follows: `child`, `attribute` and `namespace` lead to the parent; `self` to
//! the node itself; `descendant` to each proper ancestor; `descendant-or-self` to each
//! ancestor-or-self — except at an attribute or a namespace node, whose descendant-or-self axis
//! holds nothing but the node. A predicate counts positions in what the axis selects from the
//! context node, in document order, so `self::b[2]` never matches (the self axis selects one node)
//! and `descendant::b[1]` matches the first `b` below *some* node from which the steps to its left
//! continue.
//!
//! The left end of the path is its anchor:
//!
//! * a relative path is evaluated from every `X` in `root(N)//.`, which is every node of the tree
//!   other than an attribute or namespace node that has a parent. Its first step is adjusted: the
//!   `child` axis becomes `child-or-top`, which at a parentless element, text node, comment or
//!   processing instruction selects that node itself; `attribute` and `namespace` likewise select
//!   a parentless attribute or namespace node itself; and `document-node(…)` written without an
//!   axis takes the `self` axis. A parentless node therefore matches `p` and `p[1]` whatever its
//!   siblings would have been, while a node with a parent counts among the children of its
//!   parent, as the specification's own reading of `para[1]` has it: "any para element that is
//!   the first para child of its parent, or a para element that has no parent";
//! * `/` asks for the document node at the root of `N`'s tree and `//` for any node of that
//!   tree's `root(N)//.`, and neither matches anything in a tree whose root is not a document
//!   node, where the expression `/` raises an error;
//! * a variable reference or a call to `doc`, `id`, `element-with-id`, `key` or `root` asks for a
//!   node of what the expression selects, or with `//` for a node at or below one.

use super::focus::Reading;
use super::{Anchor, Connector, PathPattern, PatternAxis, PatternStep, PatternTest, StepPredicate};
use super::{non_match_on_error, predicate_holds};
use crate::error::XsltResult;
use oxixml_infoset::{NodeKind, NodeRef, XdmNode};
use oxixml_xpath::{DynamicContext, Focus};
use std::collections::HashSet;

/// What a step's axis selects from one context node: the sequence the step's predicates count
/// positions in.
#[derive(Clone, Copy)]
enum Selected<'a> {
    /// The node being matched alone — the self axis, and the `-or-top` axes at a parentless node.
    Itself,
    /// The children of the node.
    Children(&'a NodeRef),
    /// The attributes of the node.
    Attributes(&'a NodeRef),
    /// The namespace nodes of the node.
    Namespaces(&'a NodeRef),
    /// The descendants of the node, in document order.
    Descendants(&'a NodeRef),
    /// The node and its descendants, in document order.
    DescendantsOrSelf(&'a NodeRef),
}

/// The state of one match: the dynamic context, and what the path's rooting expression selects,
/// evaluated once the match first needs it.
struct Matching<'a> {
    path: &'a PathPattern,
    context: &'a DynamicContext,
    selection: Option<Vec<NodeRef>>,
}

impl Matching<'_> {
    /// What the expression a path is rooted at selects, evaluated with the root of the tree
    /// being matched as the context item: `key()`, `id()`, `element-with-id()` and `root()`
    /// read the tree from the context node, which is any node of the tree, and `doc()` and a
    /// variable reference do not read it at all.
    fn selection(&mut self, any_node: &NodeRef) -> XsltResult<&[NodeRef]> {
        if self.selection.is_none() {
            let nodes = match &self.path.anchor {
                Anchor::Selection(expression) => expression.evaluate_to_nodes_in(
                    &self.context.clone().with_context_item(any_node.root()),
                )?,
                Anchor::Relative | Anchor::Root => Vec::new(),
            };
            self.selection = Some(nodes);
        }
        Ok(self.selection.as_deref().unwrap_or_default())
    }

    /// Whether the anchor admits `node` as the context node of the first step when the two are
    /// joined by `/`: any node of `root(.)//.` for a relative path, the document node at the root
    /// for `/`, and a node of what the rooting expression selects.
    fn admits_start(&mut self, node: &NodeRef) -> XsltResult<bool> {
        match &self.path.anchor {
            Anchor::Relative => Ok(!is_parented_attribute_or_namespace(node)),
            Anchor::Root => Ok(node.parent().is_none() && node.node_kind() == NodeKind::Document),
            Anchor::Selection(_) => Ok(self.selection(node)?.contains(node)),
        }
    }
}

/// Whether `node` matches the path.
///
/// # Errors
///
/// Whatever evaluating a predicate or the rooting expression raises, for the caller to judge
/// under [XSLT 3.0 §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors).
#[inline]
pub(super) fn matches(
    path: &PathPattern,
    node: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<bool> {
    let mut matching = Matching {
        path,
        context,
        selection: None,
    };
    let Some(last) = path.steps.len().checked_sub(1) else {
        return match &path.anchor {
            // `root(.)//(/)` is the root of the tree when that is a document node.
            Anchor::Root => Ok(node.node_kind() == NodeKind::Document),
            Anchor::Relative => Ok(false),
            Anchor::Selection(_) => Ok(matching.selection(node)?.contains(node)),
        };
    };
    if path.linear {
        walk(&mut matching, last, node)
    } else {
        search(&mut matching, last, node)
    }
}

/// Whether the step at `index` admits `node` at all: its node test, and the kinds of node its
/// axis can select.
#[inline]
fn admits(step: &PatternStep, node: &NodeRef, kind: NodeKind) -> bool {
    if !test_matches_kind(&step.test, node, kind, step.axis.principal()) {
        return false;
    }
    match step.axis {
        PatternAxis::Child | PatternAxis::Descendant => is_child_kind(kind),
        PatternAxis::Attribute => kind == NodeKind::Attribute,
        PatternAxis::Namespace => kind == NodeKind::Namespace,
        PatternAxis::SelfAxis | PatternAxis::DescendantOrSelf => true,
    }
}

/// The first context node from which the step selects `node`, by inverting its axis — `top`
/// saying that the step is the first of a relative path, which takes the `-or-top` axes.
///
/// The axes invert as follows: `child`, `attribute` and `namespace` lead to the parent, or at a
/// parentless node of the first step to the node itself; `self` to the node; `descendant` to the
/// parent and on to every ancestor ([`next_context`]); `descendant-or-self` to the node and on to
/// every ancestor — except at an attribute or a namespace node, whose descendant-or-self axis
/// holds nothing but the node.
fn first_context(step: &PatternStep, node: &NodeRef, top: bool) -> Option<NodeRef> {
    match step.axis {
        PatternAxis::Child | PatternAxis::Attribute | PatternAxis::Namespace => {
            match node.parent() {
                Some(parent) => Some(parent),
                None if top => Some(node.clone()),
                None => None,
            }
        }
        PatternAxis::SelfAxis | PatternAxis::DescendantOrSelf => Some(node.clone()),
        PatternAxis::Descendant => node.parent(),
    }
}

/// The context node to try after `current`, from which the step also selects `node`.
fn next_context(step: &PatternStep, node: &NodeRef, current: &NodeRef) -> Option<NodeRef> {
    match step.axis {
        PatternAxis::Descendant => current.parent(),
        PatternAxis::DescendantOrSelf if !is_attribute_or_namespace(node) => current.parent(),
        _ => None,
    }
}

/// What the step's axis selects from `context`, among which its predicates count `node`.
fn selected<'a>(step: &PatternStep, node: &NodeRef, context: &'a NodeRef) -> Selected<'a> {
    match step.axis {
        PatternAxis::SelfAxis => Selected::Itself,
        _ if context == node && step.axis != PatternAxis::DescendantOrSelf => Selected::Itself,
        PatternAxis::Child => Selected::Children(context),
        PatternAxis::Attribute => Selected::Attributes(context),
        PatternAxis::Namespace => Selected::Namespaces(context),
        PatternAxis::Descendant => Selected::Descendants(context),
        PatternAxis::DescendantOrSelf if is_attribute_or_namespace(node) => Selected::Itself,
        PatternAxis::DescendantOrSelf => Selected::DescendantsOrSelf(context),
    }
}

/// Whether the step's predicates keep `node` among what it selects from `context`.
fn kept(
    step: &PatternStep,
    node: &NodeRef,
    context: &NodeRef,
    dynamic: &DynamicContext,
) -> XsltResult<bool> {
    if step.predicates.is_empty() {
        return Ok(true);
    }
    predicates_keep(step, node, selected(step, node, context), dynamic)
}

/// Matches a path every step of which leads to one context node at most: a walk up the tree,
/// step by step, with nothing to go back to and no native recursion, however many steps there
/// are.
#[inline]
fn walk(matching: &mut Matching<'_>, last: usize, node: &NodeRef) -> XsltResult<bool> {
    let path = matching.path;
    let relative = matches!(path.anchor, Anchor::Relative);
    let mut index = last;
    // The node the step at `index` has to select: `node` itself, until a step has led on.
    let mut reached: Option<NodeRef> = None;
    loop {
        let current = reached.as_ref().unwrap_or(node);
        let Some(step) = path.steps.get(index) else {
            return Ok(false);
        };
        let kind = current.node_kind();
        if !admits(step, current, kind) {
            return Ok(false);
        }
        let top = index == 0 && relative;
        // The first step of a relative path with no predicate needs no context node: the axis
        // admits the node from its parent, or at the top from itself — `admits` has checked
        // its kind — and on the self axis from itself; and `root(.)//.` holds every one of
        // those but an attribute or a namespace node that has a parent.
        if top && step.predicates.is_empty() {
            return Ok(match step.axis {
                PatternAxis::SelfAxis | PatternAxis::DescendantOrSelf => {
                    !matches!(kind, NodeKind::Attribute | NodeKind::Namespace)
                        || current.parent().is_none()
                }
                PatternAxis::Child | PatternAxis::Attribute | PatternAxis::Namespace => true,
                PatternAxis::Descendant => current.parent().is_some(),
            });
        }
        let Some(context) = first_context(step, current, top) else {
            return Ok(false);
        };
        if !kept(step, current, &context, matching.context)? {
            return Ok(false);
        }
        if index == 0 {
            return anchored(matching, step.connector, &context);
        }
        index -= 1;
        reached = Some(context);
    }
}

/// What [`search`] has still to try, one frame per question it is answering.
enum Frame {
    /// Whether the steps up to `level` select `node` — the steps are counted from 1, level 0
    /// being the anchor: `next` is the context node to try next, from which the step at `level`
    /// selects `node`.
    Goal {
        level: usize,
        node: NodeRef,
        next: Option<NodeRef>,
    },
    /// Whether the steps up to `level` select some node of a chain: a node, then its parent
    /// unless it is an attribute or a namespace node, and so on up. `next` is the node to try
    /// next, and `walked` the nodes tried so far.
    Above {
        level: usize,
        walked: Vec<NodeRef>,
        next: Option<NodeRef>,
    },
}

/// A search of the ways the steps of a path can reach a node, which remembers what failed.
struct Search<'s, 'm> {
    matching: &'s mut Matching<'m>,
    /// The `(level, node)` pairs found not to be selected by the steps up to `level`.
    failed_goals: HashSet<(usize, NodeRef)>,
    /// The `(level, node)` pairs from which no node up the chain is selected by the steps up to
    /// `level`.
    failed_above: HashSet<(usize, NodeRef)>,
    stack: Vec<Frame>,
}

/// Matches a path that can reach a node in more than one way — through a `descendant` or
/// `descendant-or-self` step, or a `//` between two steps — as a depth-first search that keeps
/// its own stack, however many steps there are.
///
/// The search asks two kinds of question. Whether the steps up to a level select a node: the
/// step at that level selects it from one or more context nodes, and for each the steps on the
/// left must select the context node (`/`) or a node of its chain of ancestors-or-self (`//`).
/// And whether the steps up to a level select some node of such a chain. Both answers depend on
/// the level and the node alone, so each failure is remembered for the rest of the match, and a
/// chain walked up is cut short where an earlier walk failed; a `descendant` or
/// `descendant-or-self` step whose predicates do not depend on the position selects the node
/// from every node of a chain at once. A match therefore costs at most a few questions per step
/// and ancestor, where trying every way afresh would cost exponentially many in the number of
/// such steps.
fn search(matching: &mut Matching<'_>, last: usize, node: &NodeRef) -> XsltResult<bool> {
    let mut search = Search {
        matching,
        failed_goals: HashSet::new(),
        failed_above: HashSet::new(),
        stack: Vec::new(),
    };
    if search.goal(last + 1, node.clone())? {
        return Ok(true);
    }
    search.run()
}

impl Search<'_, '_> {
    /// Starts finding out whether the steps up to `level` select `node`: `true` when that is
    /// known to be so at once, which settles the match; otherwise what is left to try is on the
    /// stack, or nothing is when the answer is no.
    fn goal(&mut self, level: usize, node: NodeRef) -> XsltResult<bool> {
        #[cfg(test)]
        super::cost_tests::note(super::cost_tests::Counted::Question);
        let path = self.matching.path;
        let Some(index) = level.checked_sub(1) else {
            return self.matching.admits_start(&node);
        };
        if self.failed_goals.contains(&(level, node.clone())) {
            return Ok(false);
        }
        let Some(step) = path.steps.get(index) else {
            return Ok(false);
        };
        let top = index == 0 && matches!(path.anchor, Anchor::Relative);
        let first = if admits(step, &node, node.node_kind()) {
            first_context(step, &node, top)
        } else {
            None
        };
        let Some(first) = first else {
            self.failed_goals.insert((level, node));
            return Ok(false);
        };
        let every_ancestor = matches!(
            step.axis,
            PatternAxis::Descendant | PatternAxis::DescendantOrSelf
        );
        if every_ancestor && step.predicates.iter().all(StepPredicate::is_alone) {
            // The step selects the node from every node of the chain that starts at `first` —
            // its proper ancestors, or its ancestors-or-self — and the predicates keep it or not
            // whichever that is. So the steps on the left need only select some node of that
            // chain, through `/` or `//` alike: the chain of a node of a chain is part of it.
            if !kept(step, &node, &first, self.matching.context)? {
                self.failed_goals.insert((level, node));
                return Ok(false);
            }
            self.stack.push(Frame::Goal {
                level,
                node,
                next: None,
            });
            return Ok(self.above(index, first));
        }
        self.stack.push(Frame::Goal {
            level,
            node,
            next: Some(first),
        });
        Ok(false)
    }

    /// Starts finding out whether the steps up to `level` select `start` or a node above it;
    /// never known at once.
    fn above(&mut self, level: usize, start: NodeRef) -> bool {
        #[cfg(test)]
        super::cost_tests::note(super::cost_tests::Counted::Question);
        if !self.failed_above.contains(&(level, start.clone())) {
            self.stack.push(Frame::Above {
                level,
                walked: Vec::new(),
                next: Some(start),
            });
        }
        false
    }

    /// Works through the stack until a way to reach the node is found, or none is left.
    fn run(&mut self) -> XsltResult<bool> {
        let path = self.matching.path;
        let dynamic = self.matching.context;
        while let Some(frame) = self.stack.last_mut() {
            match frame {
                Frame::Goal { level, node, next } => {
                    let level = *level;
                    let Some(context) = next.take() else {
                        if let Some(Frame::Goal { level, node, .. }) = self.stack.pop() {
                            self.failed_goals.insert((level, node));
                        }
                        continue;
                    };
                    let Some(step) = level.checked_sub(1).and_then(|index| path.steps.get(index))
                    else {
                        return Ok(false);
                    };
                    *next = next_context(step, node, &context);
                    let node = node.clone();
                    if !kept(step, &node, &context, dynamic)? {
                        continue;
                    }
                    let reached = match step.connector {
                        Connector::Parent => self.goal(level - 1, context)?,
                        // `a//b` is `a/descendant-or-self::node()/b`: the context of `b` is the
                        // node the steps on the left select, or a descendant of it.
                        Connector::Ancestor => self.above(level - 1, context),
                    };
                    if reached {
                        return Ok(true);
                    }
                }
                Frame::Above {
                    level,
                    walked,
                    next,
                } => {
                    let level = *level;
                    let current = next
                        .take()
                        .filter(|current| !self.failed_above.contains(&(level, current.clone())));
                    let Some(current) = current else {
                        // Nothing up the chain from any node walked is selected either.
                        if let Some(Frame::Above { level, walked, .. }) = self.stack.pop() {
                            self.failed_above
                                .extend(walked.into_iter().map(|node| (level, node)));
                        }
                        continue;
                    };
                    // An attribute or a namespace node is in no node's descendants but its own
                    // descendant-or-self axis, so a chain ends there.
                    *next = if is_attribute_or_namespace(&current) {
                        None
                    } else {
                        current.parent()
                    };
                    walked.push(current.clone());
                    if self.goal(level, current)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
}

/// Whether the anchor admits `context_node` as the context of the first step, which `connector`
/// joins to it.
fn anchored(
    matching: &mut Matching<'_>,
    connector: Connector,
    context_node: &NodeRef,
) -> XsltResult<bool> {
    match &matching.path.anchor {
        // `root(.)//(EE)` evaluates a relative path from every node in `root(.)//.`.
        Anchor::Relative => Ok(!is_parented_attribute_or_namespace(context_node)),
        Anchor::Root => {
            let root = context_node.root();
            if root.node_kind() != NodeKind::Document {
                return Ok(false);
            }
            Ok(match connector {
                Connector::Parent => *context_node == root,
                Connector::Ancestor => !is_parented_attribute_or_namespace(context_node),
            })
        }
        Anchor::Selection(_) => {
            let selected = matching.selection(context_node)?;
            Ok(match connector {
                Connector::Parent => selected.contains(context_node),
                Connector::Ancestor => {
                    let mut candidate = Some(context_node.clone());
                    let mut found = false;
                    while let Some(current) = candidate {
                        if selected.contains(&current) {
                            found = true;
                            break;
                        }
                        candidate = if is_attribute_or_namespace(&current) {
                            None
                        } else {
                            current.parent()
                        };
                    }
                    found
                }
            })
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
fn predicates_keep(
    step: &PatternStep,
    node: &NodeRef,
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
    let candidates = candidates(step, node, selected);
    let Some(at) = candidates.iter().position(|candidate| candidate == node) else {
        return Ok(false);
    };
    if before.iter().all(StepPredicate::is_alone) {
        // `node` has passed `before` already.
        let survives = |candidate: &NodeRef| -> XsltResult<bool> {
            for predicate in before {
                if !holds_alone(predicate, candidate, context)? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        match positional.reading {
            Reading::Number(wanted) => {
                if !(wanted >= 1.0 && wanted.fract() == 0.0) {
                    return Ok(false);
                }
                let mut position = 1.0_f64;
                for candidate in candidates.iter().take(at) {
                    if survives(candidate)? {
                        position += 1.0;
                        if position > wanted {
                            return Ok(false);
                        }
                    }
                }
                return Ok(position == wanted);
            }
            Reading::Last => {
                for candidate in candidates.iter().skip(at + 1) {
                    if survives(candidate)? {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
            Reading::Alone | Reading::Positional => {}
        }
    }
    let mut current = candidates;
    for predicate in before {
        let size = current.len();
        let mut kept = Vec::with_capacity(size);
        for (offset, candidate) in current.iter().enumerate() {
            // `node` has passed every predicate that does not depend on the position.
            let holds = if predicate.is_alone() && candidate == node {
                true
            } else {
                #[cfg(test)]
                super::cost_tests::note(super::cost_tests::Counted::Predicate);
                let focus = Focus::new(candidate.clone(), offset + 1, size);
                let scoped = context.clone().with_focus(focus);
                non_match_on_error(predicate_holds(&predicate.expression, &scoped, offset + 1))?
            };
            if holds {
                kept.push(candidate.clone());
            }
        }
        if !kept.iter().any(|candidate| candidate == node) {
            return Ok(false);
        }
        current = kept;
    }
    // The last positional predicate only needs to be told where `node` stands.
    let Some(offset) = current.iter().position(|candidate| candidate == node) else {
        return Ok(false);
    };
    #[cfg(test)]
    super::cost_tests::note(super::cost_tests::Counted::Predicate);
    let focus = context
        .clone()
        .with_focus(Focus::new(node.clone(), offset + 1, current.len()));
    non_match_on_error(predicate_holds(&positional.expression, &focus, offset + 1))
}

/// Whether `predicate`, which does not depend on the position, keeps `node`.
fn holds_alone(
    predicate: &StepPredicate,
    node: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<bool> {
    #[cfg(test)]
    super::cost_tests::note(super::cost_tests::Counted::Predicate);
    let focus = context.clone().with_focus(Focus::new(node.clone(), 1, 1));
    non_match_on_error(predicate_holds(&predicate.expression, &focus, 1))
}

/// The nodes `selected` holds that pass the step's node test, in document order.
fn candidates(step: &PatternStep, node: &NodeRef, selected: Selected<'_>) -> Vec<NodeRef> {
    let principal = step.axis.principal();
    let admits = |candidate: &NodeRef| test_matches(&step.test, candidate, principal);
    match selected {
        Selected::Itself => vec![node.clone()],
        Selected::Children(parent) => parent.children().into_iter().filter(admits).collect(),
        Selected::Attributes(parent) => parent.attributes().into_iter().filter(admits).collect(),
        Selected::Namespaces(parent) => parent.namespaces().into_iter().filter(admits).collect(),
        Selected::Descendants(ancestor) => descendants(ancestor, false, &admits),
        Selected::DescendantsOrSelf(ancestor) => descendants(ancestor, true, &admits),
    }
}

/// The descendants of `ancestor` that `admits` accepts, in document order, preceded by
/// `ancestor` itself when `or_self` asks for it and `admits` accepts it.
///
/// The walk keeps its own stack, so a deep tree costs heap rather than native stack.
fn descendants(
    ancestor: &NodeRef,
    or_self: bool,
    admits: &dyn Fn(&NodeRef) -> bool,
) -> Vec<NodeRef> {
    let mut out = Vec::new();
    if or_self && admits(ancestor) {
        out.push(ancestor.clone());
    }
    let mut pending: Vec<NodeRef> = ancestor.children();
    pending.reverse();
    while let Some(next) = pending.pop() {
        if admits(&next) {
            out.push(next.clone());
        }
        let mut children = next.children();
        children.reverse();
        pending.extend(children);
    }
    out
}

/// Whether a node of this kind can be a child: an element, a text node, a comment or a
/// processing instruction.
fn is_child_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Element | NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction
    )
}

/// Whether `node` is an attribute or a namespace node.
pub(super) fn is_attribute_or_namespace(node: &NodeRef) -> bool {
    matches!(node.node_kind(), NodeKind::Attribute | NodeKind::Namespace)
}

/// Whether `node` is an attribute or a namespace node that has a parent — the nodes of a tree
/// that `root(.)//.` does not reach.
pub(super) fn is_parented_attribute_or_namespace(node: &NodeRef) -> bool {
    is_attribute_or_namespace(node) && node.parent().is_some()
}

/// Whether `node` passes `test` on an axis whose principal node kind is `principal`.
pub(super) fn test_matches(test: &PatternTest, node: &NodeRef, principal: NodeKind) -> bool {
    test_matches_kind(test, node, node.node_kind(), principal)
}

/// [`test_matches`], for a node whose kind is known to be `kind`.
#[inline]
fn test_matches_kind(
    test: &PatternTest,
    node: &NodeRef,
    kind: NodeKind,
    principal: NodeKind,
) -> bool {
    match test {
        PatternTest::AnyName => kind == principal,
        PatternTest::Name(name) => kind == principal && node.node_name().as_ref() == Some(name),
        PatternTest::AnyLocal(namespace) => {
            kind == principal
                && node
                    .node_name()
                    .is_some_and(|name| match namespace.is_empty() {
                        // `Q{}*` names the nodes in no namespace, which no prefix can be bound to.
                        true => name.namespace().is_none(),
                        false => name.namespace() == Some(namespace.as_str()),
                    })
        }
        PatternTest::AnyNamespace(local) => {
            kind == principal
                && node
                    .node_name()
                    .is_some_and(|name| name.local_name() == local)
        }
        PatternTest::AnyNode => true,
        PatternTest::Text => kind == NodeKind::Text,
        PatternTest::Comment => kind == NodeKind::Comment,
        PatternTest::ProcessingInstruction(target) => {
            kind == NodeKind::ProcessingInstruction
                && target.as_ref().is_none_or(|target| {
                    node.node_name()
                        .is_some_and(|name| name.local_name() == target)
                })
        }
        PatternTest::Namespace => kind == NodeKind::Namespace,
        // A pattern that is a kind test matches exactly what the test matches in an expression
        // ([XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics)): the name, the
        // type annotation and the nilled property for `element(…)` and `attribute(…)`, and for
        // `document-node(…)` a single element child satisfying the inner test.
        PatternTest::Element(test)
        | PatternTest::Attribute(test)
        | PatternTest::DocumentNode(test) => test.matches(node),
    }
}
