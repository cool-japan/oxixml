//! What an alternative matched as its equivalent expression selects from a whole tree
//! ([`super::Domain::Anywhere`] and [`super::Domain::Whole`]).

use super::equivalent::{Operands, Text, operands};
use super::focus::Reading;
use super::scanner::Scanner;
use super::{StepPredicate, non_match_on_error, predicate_holds};
use crate::compile::StaticEnv;
use crate::error::XsltResult;
use oxixml_infoset::NodeRef;
use oxixml_xpath::{CompiledXPath, DynamicContext, Focus};

/// An equivalent expression, compiled.
#[derive(Debug)]
pub(super) struct Selecting {
    pub(super) expression: CompiledXPath,
    /// For [`super::Domain::Whole`]: the union of what the steps of the expression that start
    /// from `X` select ([`Text::from_x`]).
    from_x: Option<CompiledXPath>,
    /// For [`super::Domain::Whole`]: the parts of an alternative that can be selected apart.
    pub(super) divided: Option<Divided>,
}

impl Selecting {
    /// Compiles `text`, which was written for the pattern `source`.
    ///
    /// # Errors
    ///
    /// Whatever compiling the expression raises.
    pub(super) fn compile(text: &Text, source: &str, env: &StaticEnv) -> XsltResult<Self> {
        Ok(Self {
            expression: env.compile_for_pattern(&text.text, source)?,
            from_x: text
                .from_x
                .as_ref()
                .map(|from_x| env.compile_for_pattern(from_x, source))
                .transpose()?,
            divided: None,
        })
    }
}

/// An alternative that is a parenthesized union with predicates, some operands of which select
/// the same nodes from everywhere in the tree and some of which start from `X`:
/// `(/list/item | x)[1]`.
///
/// Evaluated as it stands, it reads all that the former select again from each `X`. Taken apart,
/// they are evaluated once, and the predicates before and at the first that counts positions are
/// answered from the two sorted sequences.
#[derive(Debug)]
pub(super) struct Divided {
    /// The union of the operands that select the same nodes from everywhere.
    constant: CompiledXPath,
    /// The union of the other operands, as they select from a node that has a parent.
    from_x: CompiledXPath,
    predicates: Box<[StepPredicate]>,
}

impl Divided {
    /// Takes apart the alternative `source`, or returns `None` when it does not have the shape or
    /// when its first predicate that counts positions is neither a number written as a literal
    /// nor `last()`.
    ///
    /// # Errors
    ///
    /// Whatever compiling the parts raises.
    pub(super) fn compile(source: &str, env: &StaticEnv) -> XsltResult<Option<Self>> {
        let Some(Operands {
            constant,
            from_x,
            predicates,
        }) = operands(source, env)?
        else {
            return Ok(None);
        };
        let predicates: Box<[StepPredicate]> = Scanner::new(&predicates)
            .predicates(env)?
            .into_iter()
            .map(|expression| StepPredicate::new(expression, env))
            .collect();
        if predicates
            .iter()
            .find(|predicate| !predicate.is_alone())
            .is_some_and(|predicate| predicate.reading == Reading::Positional)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            constant: env.compile_for_pattern(&constant, source)?,
            from_x: env.compile_for_pattern(&from_x, source)?,
            predicates,
        }))
    }

    /// The predicates before the first that counts positions, that one, and the ones after it.
    fn predicates(&self) -> (&[StepPredicate], Option<Reading>, &[StepPredicate]) {
        let first = self
            .predicates
            .iter()
            .position(|predicate| !predicate.is_alone())
            .unwrap_or(self.predicates.len());
        let (before, rest) = self.predicates.split_at(first);
        match rest.split_first() {
            Some((counting, after)) => (before, Some(counting.reading), after),
            None => (before, None, &[]),
        }
    }

    /// The nodes `expression` selects in `focus` that the predicates before the first that counts
    /// positions keep, in document order.
    fn kept(
        &self,
        expression: &CompiledXPath,
        focus: &DynamicContext,
        context: &DynamicContext,
    ) -> XsltResult<Vec<NodeRef>> {
        let mut nodes = Vec::new();
        for node in expression.evaluate_to_nodes_in(focus)? {
            if all_hold(self.predicates().0, &node, context)? {
                nodes.push(node);
            }
        }
        Ok(nodes)
    }

    /// Adds what the alternative selects from the node `focus` is on to `selected`, `constant`
    /// being what the operands that do not start from it select.
    fn select(
        &self,
        constant: &[NodeRef],
        focus: &DynamicContext,
        context: &DynamicContext,
        selected: &mut Vec<NodeRef>,
    ) -> XsltResult<()> {
        // The nodes no other operand selects, each with how many of `constant` precede it.
        let others: Vec<(usize, NodeRef)> = self
            .kept(&self.from_x, focus, context)?
            .into_iter()
            .filter_map(|node| match constant.binary_search(&node) {
                Ok(_) => None,
                Err(before) => Some((before, node)),
            })
            .collect();
        let (_, counting, after) = self.predicates();
        let chosen = match counting {
            // Nothing counts positions, so each operand selects what it selects alone; the caller
            // has added what the constant ones do.
            None => {
                selected.extend(others.into_iter().map(|(_, node)| node));
                return Ok(());
            }
            Some(Reading::Number(wanted)) => at_position(constant, &others, wanted),
            Some(_) => match (constant.last(), others.last()) {
                (Some(one), Some((_, other))) => Some(one.max(other)),
                (one, other) => one.or(other.map(|(_, node)| node)),
            },
        };
        if let Some(node) = chosen
            && all_hold(after, node, context)?
        {
            selected.push(node.clone());
        }
        Ok(())
    }
}

/// The node at position `wanted`, counted from 1, of the union in document order of `constant`
/// and `others`, whose nodes are each held with how many of `constant` precede it.
fn at_position<'a>(
    constant: &'a [NodeRef],
    others: &'a [(usize, NodeRef)],
    wanted: f64,
) -> Option<&'a NodeRef> {
    let whole = wanted >= 1.0 && wanted.fract() == 0.0 && wanted <= u32::MAX.into();
    let index = whole.then_some(wanted as usize - 1)?;
    // The node of `others` at `offset` stands at `offset` plus the constant nodes before it,
    // which grows with the offset.
    let offset = others
        .iter()
        .enumerate()
        .position(|(offset, (before, _))| before + offset >= index)
        .unwrap_or(others.len());
    match others.get(offset) {
        Some((before, node)) if before + offset == index => Some(node),
        _ => constant.get(index - offset),
    }
}

/// Whether each of `predicates` keeps `node` as the one node of a sequence.
fn all_hold(
    predicates: &[StepPredicate],
    node: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<bool> {
    if predicates.is_empty() {
        return Ok(true);
    }
    let focus = context.clone().with_focus(Focus::new(node.clone(), 1, 1));
    for predicate in predicates {
        if !predicate_holds(&predicate.expression, &focus, 1)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What an expression matched over the whole tree rooted at `root` selects from the nodes of
/// `root//.`: from the root alone when it selects the same nodes from every one of them
/// ([`super::Domain::Anywhere`], or a [`super::Domain::Whole`] expression no step of which starts
/// from `X`); otherwise from each node where one of the steps that start from `X` selects
/// something, and from the first node where none does, which stands for every other such node
/// ([`super::Domain::Whole`]). The steps are tested once per node, and the expression — which
/// reads the whole tree through its rooted paths — is evaluated from the few nodes they leave, or
/// where they leave many and the alternative can be taken apart ([`Divided`]), its rooted paths
/// are evaluated once.
///
/// The definition evaluates the expression in `root(.)//(EE)`, so the node it is evaluated from
/// has its place among the nodes of `root(.)//.` for its position, and their number for its size.
///
/// An error raised from one node leaves what the expression selects from the others: XSLT 3.0
/// §5.5.4 makes an error a non-match, and a node selected from another node matches whatever
/// happens at the first (XPath 3.1 §2.3.4 lets an expression be answered without evaluating
/// every part of it).
pub(super) fn tree_selection(
    selecting: &Selecting,
    root: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<Vec<NodeRef>> {
    #[cfg(test)]
    super::cost_tests::note(super::cost_tests::Counted::Evaluation);
    let Some(from_x) = &selecting.from_x else {
        #[cfg(test)]
        super::cost_tests::note(super::cost_tests::Counted::Start);
        let focus = context.clone().with_context_item(root.clone());
        return Ok(selecting.expression.evaluate_to_nodes_in(&focus)?);
    };
    let mut starts = vec![root.clone()];
    starts.extend(super::path::descendants(root, false, &|_| true));
    let size = starts.len();
    let mut selected = Vec::new();
    let mut stood_for = false;
    // What the operands that do not start from `X` select, once they are needed: `None` inside
    // when they raise an error, as the alternative then does from every node.
    let mut constant: Option<Option<Vec<NodeRef>>> = None;
    for (offset, start) in starts.into_iter().enumerate() {
        let focus = context
            .clone()
            .with_focus(Focus::new(start, offset + 1, size));
        // Where the steps cannot be tested, the expression says what comes of it.
        let selects = or_nothing(from_x.evaluate_to_nodes_in(&focus).map_err(Into::into))?
            .is_none_or(|nodes| !nodes.is_empty());
        if !selects && stood_for {
            continue;
        }
        stood_for |= !selects;
        // From the root the steps that start from `X` may take the root itself, which the parts
        // are not written for.
        if let Some(divided) = selecting.divided.as_ref().filter(|_| selects && offset > 0) {
            if constant.is_none() {
                #[cfg(test)]
                super::cost_tests::note(super::cost_tests::Counted::Start);
                let nodes = or_nothing(divided.kept(&divided.constant, &focus, context))?;
                if divided.predicates().1.is_none() {
                    selected.extend(nodes.iter().flatten().cloned());
                }
                constant = Some(nodes);
            }
            if let Some(Some(constant)) = &constant {
                or_nothing(divided.select(constant, &focus, context, &mut selected))?;
            }
            continue;
        }
        #[cfg(test)]
        super::cost_tests::note(super::cost_tests::Counted::Start);
        let nodes = selecting.expression.evaluate_to_nodes_in(&focus);
        selected.extend(or_nothing(nodes.map_err(Into::into))?.into_iter().flatten());
    }
    Ok(selected)
}

/// The value of `outcome`, or `None` when it is an error that makes the item being matched a
/// non-match ([`non_match_on_error`]).
fn or_nothing<T>(outcome: XsltResult<T>) -> XsltResult<Option<T>> {
    match outcome {
        Ok(value) => Ok(Some(value)),
        Err(error) => non_match_on_error(Err(error)).map(|_| None),
    }
}
