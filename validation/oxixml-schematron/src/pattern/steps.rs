//! Matching a path pattern one node at a time, right to left.
//!
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) defines a pattern's matches
//! as the nodes an expression selects, and adds that "an implementation, of course, may use any
//! algorithm it wishes for evaluating patterns, so long as the result corresponds with the formal
//! definition", reading `appendix//section` as an example "from right to left, but this time
//! testing the ancestors of a node rather than its parent". [`StepMatcher`] is that reading of a
//! path made of forward axis steps: a node is selected by a step if it passes the step's axis and
//! node test and survives the step's predicates, evaluated from a node the axis reaches it from,
//! and if that node is in turn selected by the steps before — or, for the first step, is the
//! path's origin.

use std::collections::{HashMap, HashSet};

use oxixml_infoset::{Axis, NodeKind, NodeRef, XdmNode, ancestors};
use oxixml_xpath::ast::{AxisStep, Expr, NodeTest};

use super::syntax;
use super::{Expression, Matching, PatternCompiler, candidates};
use crate::error::SchematronResult;

/// A path pattern, taken apart for matching one node at a time.
///
/// Built only after every part it evaluates on its own — the origin, each predicate and each
/// positional step — is compiled from its text, with the schema's binding of the prefixes it
/// writes, and found equal to the matching part of the whole path's syntax tree, so it evaluates
/// exactly what the path does; a text it misreads costs only the matcher, never a change in what
/// the pattern matches.
#[derive(Debug, Clone)]
pub(super) struct StepMatcher {
    origin: Origin,
    /// At least one.
    steps: Vec<MatchStep>,
    /// How many of the steps, counted from the first, call `current()` neither in themselves nor
    /// in the origin: whether those select a node does not depend on the node being matched, so
    /// the answer is kept for every candidate.
    shared_prefix: usize,
}

/// What a path's first step is applied to.
#[derive(Debug, Clone)]
enum Origin {
    /// `/`: the root of the tree, a document node.
    Root,
    /// The expression a rooted path starts with (see [`syntax::is_rooted`]) — `$v`, `.`, or a
    /// call a pattern may start a path with, such as `id('a')`, or under the bindings whose XPath
    /// is 3.0 or later `doc('d.xml')` — which does not call `current()`, evaluated once from the
    /// root.
    Expression(Expression),
}

/// One step of a [`StepMatcher`]: a forward axis, a node test and the predicates.
#[derive(Debug, Clone)]
struct MatchStep {
    /// Whether `//` precedes the step, so that it is applied to the descendants-or-self of what
    /// the steps before select rather than to those nodes themselves.
    after_descendants: bool,
    /// `self`, `child`, `descendant`, `descendant-or-self`, `attribute` or `namespace`.
    axis: Axis,
    test: NodeTest,
    filter: StepFilter,
    /// Whether a predicate calls `current()`.
    calls_current: bool,
}

/// How a step's predicates are applied to a node it may select.
#[derive(Debug, Clone)]
enum StepFilter {
    /// There are none.
    None,
    /// None of them can tell where a node stands among those the step selects, so each tests
    /// the node alone: a node survives them exactly when each holds with the node as the context
    /// item.
    Independent(Vec<Expression>),
    /// One of them may read the position, so a node survives them only as a member of what the
    /// whole step selects from a node the axis reaches it from. The predicates before the first
    /// such one test the node alone, so a node that fails one of those is turned away first.
    Positional {
        leading: Vec<Expression>,
        step: Expression,
    },
}

impl StepMatcher {
    /// The matcher for `compiled`, the selecting expression `selecting` of one alternative, or
    /// `None` when it is not a path of forward axis steps from `/` or from an expression that
    /// does not call `current()` — or when its parts cannot be compiled and checked on their own.
    pub(super) fn build(
        selecting: &str,
        compiled: &Expression,
        compiler: &PatternCompiler<'_>,
    ) -> Option<Self> {
        let tree = compiled.syntax_tree();
        if !syntax::within_depth(tree) {
            return None;
        }
        let (origin_tree, tree_steps) = syntax::flatten_path(tree)?;
        let text = syntax::split_path(selecting)?;
        let origin = match (text.head, origin_tree) {
            (None, Expr::Root) => Origin::Root,
            (Some(head), _) => {
                if syntax::calls_current(origin_tree) {
                    return None;
                }
                let expression = compiler.compile_for(head, origin_tree).ok()?;
                if !syntax::same_tree(expression.syntax_tree(), origin_tree) {
                    return None;
                }
                Origin::Expression(Expression::new(expression))
            }
            (None, _) => return None,
        };
        let mut tree_steps = tree_steps.into_iter();
        let mut steps = Vec::with_capacity(text.steps.len());
        for (after_descendants, step_text) in text.steps {
            if after_descendants && !syntax::is_descendant_or_self_node(tree_steps.next()?) {
                return None;
            }
            let step = tree_steps.next()?;
            steps.push(MatchStep::build(
                after_descendants,
                step_text,
                step,
                compiler,
            )?);
        }
        if steps.is_empty() || tree_steps.next().is_some() {
            return None;
        }
        let shared_prefix = steps.iter().take_while(|step| !step.calls_current).count();
        Some(Self {
            origin,
            steps,
            shared_prefix,
        })
    }

    /// Adds to `matched` every node of the document that the path selects with itself as
    /// `current()`, skipping those in `claimed` or already in `matched`.
    pub(super) fn match_into(
        &self,
        matching: &Matching<'_>,
        claimed: &HashMap<NodeRef, usize>,
        matched: &mut HashSet<NodeRef>,
    ) -> SchematronResult<()> {
        let Some((last_index, last)) = self.steps.len().checked_sub(1).zip(self.steps.last())
        else {
            return Ok(());
        };
        let found = candidates(
            matching.root,
            last.may_reach(NodeKind::Attribute),
            last.may_reach(NodeKind::Namespace),
            |node| last.may_select(node),
        );
        let mut run = Run::default();
        for candidate in found {
            if claimed.contains_key(&candidate) || matched.contains(&candidate) {
                continue;
            }
            run.per_candidate.clear();
            if self.selected(last_index, &candidate, &candidate, matching, &mut run)? {
                matched.insert(candidate);
            }
        }
        Ok(())
    }

    /// Whether the steps up to and including `index` select `node`, with `current` as
    /// `current()`.
    fn selected(
        &self,
        index: usize,
        node: &NodeRef,
        current: &NodeRef,
        matching: &Matching<'_>,
        run: &mut Run,
    ) -> SchematronResult<bool> {
        let shared = index < self.shared_prefix;
        let key = (index, node.clone());
        let known = if shared {
            run.shared.get(&key)
        } else {
            run.per_candidate.get(&key)
        };
        if let Some(&answer) = known {
            return Ok(answer);
        }
        let answer = self.selected_afresh(index, node, current, matching, run)?;
        if shared {
            run.shared.insert(key, answer);
        } else {
            run.per_candidate.insert(key, answer);
        }
        Ok(answer)
    }

    fn selected_afresh(
        &self,
        index: usize,
        node: &NodeRef,
        current: &NodeRef,
        matching: &Matching<'_>,
        run: &mut Run,
    ) -> SchematronResult<bool> {
        let Some(step) = self.steps.get(index) else {
            return Ok(false);
        };
        if !step.may_select(node) {
            return Ok(false);
        }
        let alone: &[Expression] = match &step.filter {
            StepFilter::None => &[],
            StepFilter::Independent(predicates) => predicates,
            StepFilter::Positional { leading, .. } => leading,
        };
        if !alone.is_empty() {
            let focus = matching.focus(node, current);
            for predicate in alone {
                // A predicate that tests the node alone never evaluates to a number, so its truth
                // is its effective boolean value: the numeric reading never applies.
                match predicate.evaluate_to_boolean_in(&focus) {
                    Ok(true) => {}
                    Ok(false) => return Ok(false),
                    Err(error) => return matching.no_match(error).map(|()| false),
                }
            }
        }
        for context_node in step.context_nodes(node) {
            if let StepFilter::Positional {
                step: expression, ..
            } = &step.filter
            {
                let selects = self.selects_from(
                    index,
                    expression,
                    &context_node,
                    node,
                    current,
                    matching,
                    run,
                )?;
                if !selects {
                    continue;
                }
            }
            if self.applied_to(index, &context_node, current, matching, run)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether step `index` is applied to `context_node`: whether the steps before it — or the
    /// origin, for the first — select that node, or, after `//`, a node it descends from or is.
    ///
    /// After `//`, that is a walk up the ancestors of `context_node`. When what the steps before
    /// select does not depend on the node being matched, the answer for every node met on the way
    /// is kept, so that each node of the document is looked at once whatever the number of
    /// candidates below it. When it does — when a step before calls `current()` — the ancestors
    /// are walked again for every candidate, at a cost that grows with the depth of the tree;
    /// so does every candidate an explicit `descendant` or `descendant-or-self` axis reaches,
    /// whose context nodes are its ancestors.
    fn applied_to(
        &self,
        index: usize,
        context_node: &NodeRef,
        current: &NodeRef,
        matching: &Matching<'_>,
        run: &mut Run,
    ) -> SchematronResult<bool> {
        let after_descendants = self
            .steps
            .get(index)
            .is_some_and(|step| step.after_descendants);
        if !after_descendants {
            return self.reached(index, context_node, current, matching, run);
        }
        if index > self.shared_prefix {
            for start in &descendant_or_self_sources(context_node) {
                if self.reached(index, start, current, matching, run)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        // What the steps before select is the same for every candidate: walk up only as far as a
        // node already answered for, and keep the answer for each node on the way.
        let mut walked: Vec<NodeRef> = Vec::new();
        let mut next = Some(context_node.clone());
        let mut answer = false;
        while let Some(node) = next {
            if let Some(&known) = run.below.get(&(index, node.clone())) {
                answer = known;
                break;
            }
            if self.reached(index, &node, current, matching, run)? {
                answer = true;
                walked.push(node);
                break;
            }
            // An attribute or a namespace node is no element's descendant.
            next = if matches!(node.node_kind(), NodeKind::Attribute | NodeKind::Namespace) {
                None
            } else {
                node.parent()
            };
            walked.push(node);
        }
        for node in walked {
            run.below.insert((index, node), answer);
        }
        Ok(answer)
    }

    /// Whether the steps before step `index` — or the origin, for the first — select `node`.
    fn reached(
        &self,
        index: usize,
        node: &NodeRef,
        current: &NodeRef,
        matching: &Matching<'_>,
        run: &mut Run,
    ) -> SchematronResult<bool> {
        match index.checked_sub(1) {
            None => self.in_origin(node, matching, run),
            Some(previous) => self.selected(previous, node, current, matching, run),
        }
    }

    /// Whether `node` is what the first step is applied to.
    fn in_origin(
        &self,
        node: &NodeRef,
        matching: &Matching<'_>,
        run: &mut Run,
    ) -> SchematronResult<bool> {
        match &self.origin {
            // `Matching::require_document_root` has made sure the root is a document node.
            Origin::Root => Ok(node == matching.root),
            Origin::Expression(expression) => {
                if run.origin.is_none() {
                    let context = matching.focus(matching.root, matching.root);
                    let nodes = match expression.evaluate_to_nodes_in(&context) {
                        Ok(nodes) => nodes.into_iter().collect(),
                        Err(error) => {
                            matching.no_match(error)?;
                            HashSet::new()
                        }
                    };
                    run.origin = Some(nodes);
                }
                Ok(run
                    .origin
                    .as_ref()
                    .is_some_and(|nodes| nodes.contains(node)))
            }
        }
    }

    /// Whether step `index`, evaluated whole from `context_node`, selects `node`.
    #[allow(clippy::too_many_arguments)]
    fn selects_from(
        &self,
        index: usize,
        expression: &Expression,
        context_node: &NodeRef,
        node: &NodeRef,
        current: &NodeRef,
        matching: &Matching<'_>,
        run: &mut Run,
    ) -> SchematronResult<bool> {
        let shared = self
            .steps
            .get(index)
            .is_some_and(|step| !step.calls_current);
        let key = (index, context_node.clone());
        if shared {
            if let Some(selected) = run.positional.get(&key) {
                return Ok(selected.contains(node));
            }
        }
        let selected: HashSet<NodeRef> =
            match expression.evaluate_to_nodes_in(&matching.focus(context_node, current)) {
                Ok(nodes) => nodes.into_iter().collect(),
                Err(error) => {
                    matching.no_match(error)?;
                    HashSet::new()
                }
            };
        let found = selected.contains(node);
        if shared {
            run.positional.insert(key, selected);
        }
        Ok(found)
    }
}

/// What one [`StepMatcher`] has worked out while matching one document.
#[derive(Debug, Default)]
struct Run {
    /// What the origin expression selects, once evaluated.
    origin: Option<HashSet<NodeRef>>,
    /// Whether a step selects a node, for the steps that do not depend on the node being matched.
    shared: HashMap<(usize, NodeRef), bool>,
    /// The same for the other steps, for the candidate being matched.
    per_candidate: HashMap<(usize, NodeRef), bool>,
    /// What a positional step that does not call `current()` selects from a node.
    positional: HashMap<(usize, NodeRef), HashSet<NodeRef>>,
    /// Whether a step after `//` is applied to a node — whether the steps before it select the
    /// node or one of its ancestors — for the steps whose steps before do not call `current()`.
    below: HashMap<(usize, NodeRef), bool>,
}

impl MatchStep {
    fn build(
        after_descendants: bool,
        text: &str,
        step: &AxisStep,
        compiler: &PatternCompiler<'_>,
    ) -> Option<Self> {
        if !matches!(
            step.axis,
            Axis::SelfAxis
                | Axis::Child
                | Axis::Descendant
                | Axis::DescendantOrSelf
                | Axis::Attribute
                | Axis::Namespace
        ) {
            return None;
        }
        let filter = if step.predicates.is_empty() {
            // The text must not carry predicates the tree does not have.
            if syntax::split_trailing_predicates(text).is_some() {
                return None;
            }
            StepFilter::None
        } else {
            let predicates = compile_predicates(text, step, compiler);
            if step.predicates.iter().all(syntax::is_position_independent) {
                StepFilter::Independent(predicates?)
            } else {
                let whole = compiler.compile_for_step(text, step).ok()?;
                if !matches!(whole.syntax_tree(), Expr::Step(compiled) if **compiled == *step) {
                    return None;
                }
                let whole = Expression::new(whole);
                let leading = predicates
                    .map(|predicates| {
                        predicates
                            .into_iter()
                            .zip(&step.predicates)
                            .take_while(|(_, tree)| syntax::is_position_independent(tree))
                            .map(|(predicate, _)| predicate)
                            .collect()
                    })
                    .unwrap_or_default();
                StepFilter::Positional {
                    leading,
                    step: whole,
                }
            }
        };
        Some(Self {
            after_descendants,
            axis: step.axis,
            test: step.node_test.clone(),
            filter,
            calls_current: step.predicates.iter().any(syntax::calls_current),
        })
    }

    /// Whether the step could select `node` from some node: whether the axis can reach a node of
    /// its kind, and the node passes the node test the way the step applies it — a name test only
    /// to nodes of the axis's principal node kind.
    fn may_select(&self, node: &NodeRef) -> bool {
        let kind = node.node_kind();
        let reachable = match self.axis {
            Axis::Child | Axis::Descendant => !matches!(
                kind,
                NodeKind::Attribute | NodeKind::Namespace | NodeKind::Document
            ),
            Axis::Attribute => kind == NodeKind::Attribute,
            Axis::Namespace => kind == NodeKind::Namespace,
            _ => true,
        };
        reachable
            && match &self.test {
                NodeTest::Name(name) => {
                    kind == self.axis.principal_node_kind() && name.matches(node)
                }
                NodeTest::Kind(test) => test.matches(node),
            }
    }

    /// Whether the step could select a node of `kind`, attributes and namespace nodes being the
    /// kinds a walk of the tree's descendants does not meet.
    fn may_reach(&self, kind: NodeKind) -> bool {
        let axis_reaches = match self.axis {
            Axis::Attribute => kind == NodeKind::Attribute,
            Axis::Namespace => kind == NodeKind::Namespace,
            Axis::SelfAxis | Axis::DescendantOrSelf => true,
            _ => false,
        };
        axis_reaches
            && match &self.test {
                NodeTest::Name(_) => self.axis.principal_node_kind() == kind,
                NodeTest::Kind(test) => test.node_kind().is_none_or(|only| only == kind),
            }
    }

    /// The nodes from which the step's axis reaches `node`.
    fn context_nodes(&self, node: &NodeRef) -> Vec<NodeRef> {
        match self.axis {
            Axis::SelfAxis => vec![node.clone()],
            Axis::Child | Axis::Attribute | Axis::Namespace => node.parent().into_iter().collect(),
            Axis::Descendant => ancestors(node),
            Axis::DescendantOrSelf => descendant_or_self_sources(node),
            _ => Vec::new(),
        }
    }
}

/// Each predicate of `step`, compiled from its text in `text` and checked against the tree — or
/// `None` when the text does not split into the predicates the tree has.
fn compile_predicates(
    text: &str,
    step: &AxisStep,
    compiler: &PatternCompiler<'_>,
) -> Option<Vec<Expression>> {
    let (_, texts) = syntax::split_trailing_predicates(text)?;
    if texts.len() != step.predicates.len() {
        return None;
    }
    texts
        .into_iter()
        .zip(&step.predicates)
        .map(|(text, expected)| {
            let compiled = compiler.compile_for(text, expected).ok()?;
            (compiled.syntax_tree() == expected).then(|| Expression::new(compiled))
        })
        .collect()
}

/// The nodes whose `descendant-or-self::node()` includes `node`: the node and its ancestors, or
/// only the node for an attribute or a namespace node, which is no element's descendant.
fn descendant_or_self_sources(node: &NodeRef) -> Vec<NodeRef> {
    let mut sources = vec![node.clone()];
    if !matches!(node.node_kind(), NodeKind::Attribute | NodeKind::Namespace) {
        sources.extend(ancestors(node));
    }
    sources
}
