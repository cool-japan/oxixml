//! From a rule's `context` to the selecting expressions of its alternatives.
//!
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) matches a node *N* against a
//! selection pattern if `root(.)//(EE)`, evaluated with a singleton focus based on *N*, includes
//! *N*, where *EE* is the pattern read as an expression, with the first step of each relative path
//! adjusted. On a tree rooted at a document node `root(.)` is that document node whatever *N* is,
//! and the one adjustment that changes anything is the one that takes a leading `document-node()`
//! test "as self rather than child". The pattern then matches what `//(EE)` selects, evaluated
//! once from the root: what *EE* selects from every node of the document.
//!
//! [`PatternCompiler::selecting_parts`] writes that out as one [`Part`] per alternative, each in a
//! form that is cheaper to evaluate than `//(…)`:
//!
//! * The alternatives are the operands of the pattern's top-level `|` and — under the bindings
//!   whose XPath has the operator — `union`.
//! * A *rooted* alternative ([`syntax::is_rooted`]) selects the same nodes from every node of the
//!   tree, so it is evaluated as written: one whose first step is the root, a variable
//!   reference, a call to a function a pattern may start a path with, such as `id('a')`, or `.`
//!   as its first token, which is the root there, the reading a `context` starting with `.` has
//!   always had in this crate; or a parenthesized expression whose operands all are rooted. So is
//!   an expression no pattern grammar admits whose value, read the same way, is the same from
//!   every node, such as `//a ! b` or `./b => head()`.
//! * Any other alternative is prefixed with `//` — with `self::` before a leading `document-node()`
//!   test that has no axis written before it — if `//` in front of it applies to the whole of it
//!   ([`PatternCompiler::takes_prefix`]); under XPath 1.0, which has no parenthesized step after
//!   `//`, every such alternative is. Otherwise, as for `a => head()`, it is evaluated from every
//!   node of the tree, which is what `//(…)` around it would do ([`Evaluation::EveryNode`]), with
//!   `root(.)` in place of a leading `.`.
//! * An alternative whose value cannot hold a node ([`syntax::can_select_nodes`]) — a comparison,
//!   arithmetic, a boolean, a cast or a literal — matches no node whichever way it is read, and is
//!   read as 0.1.2 read every alternative ([`as_before`]): as written if it starts with `/` or `.`,
//!   with `//` in front of it otherwise. A whole pattern whose value cannot hold a node is read
//!   as 0.1.2 read it, split at every top-level `|` ([`as_before_whole`]). Whether it compiles,
//!   and the errors it can raise, stay what they were.
//! * Operands joined by `intersect` and `except` are evaluated from every node, apart from those
//!   that can be evaluated once ([`PatternCompiler::push_run`]).
//!
//! Each of those readings is decided by the syntax tree of the text it applies to, read off the
//! tree of the whole pattern as it was compiled — never compiled again on its own — but for a
//! leading `.`, which is read off the first token. The text is split where a scan of it finds the
//! operators; the scan only proposes the pieces, and each part records the shape its compiled
//! tree must have in terms of the pattern's own subtrees ([`Shape`]): a part whose compiled text
//! does not have that shape was split where the grammar does not split it, and the pattern is then
//! matched whole, from every node, as the definition does (see
//! [`super::PatternCompiler::alternatives`]).

use std::collections::BTreeSet;

use oxixml_fn::FN_NAMESPACE;
use oxixml_infoset::Axis;
use oxixml_xpath::XPathVersion;
use oxixml_xpath::ast::{BinaryOp, Expr};

use super::{PatternCompiler, syntax};

/// One part of a pattern's selecting expression: the selecting expression of one alternative,
/// evaluated from the root, with what it must compile to. It borrows the subtrees of the pattern
/// as it was compiled, `'w`.
#[derive(Debug, Clone)]
pub(super) struct Part<'w> {
    /// The part as an expression that, evaluated once from the root, selects what the part
    /// does: what [`crate::compile::context_selecting_expression`] writes for it. A part
    /// evaluated from every node is written with `//(…)` here, though it is not evaluated so.
    pub(super) text: String,
    /// How the part is evaluated, and what its texts compile to.
    pub(super) evaluation: Evaluation<'w>,
    /// Whether matching the part needs a tree rooted at a document node: it evaluates a leading
    /// `/` at its top level — written in the pattern or put there by the rewriting — or it is
    /// evaluated from every node, or it is the reduced form of an operation that is (see
    /// [`PatternCompiler::push_run`]).
    pub(super) needs_document_root: bool,
}

/// How a [`Part`] is evaluated.
#[derive(Debug, Clone)]
pub(super) enum Evaluation<'w> {
    /// [`Part::text`] itself, once, from the root; it compiles to `Shape`.
    Once(Shape<'w>),
    /// [`Part::text`] itself, once, from the root, read as 0.1.2 read it ([`as_before`]): it may
    /// not compile, and the error is then the pattern's, as it always was. It compiles to the
    /// shape given, which names the subtrees its names are in, when the `bool` says the reading
    /// keeps to them; a whole pattern split at every `|` ([`as_before_whole`]) does not.
    AsBefore(Shape<'w>, bool),
    /// From every node of the tree: see [`EveryNode`].
    EveryNode(EveryNode<'w>),
}

/// A part evaluated from every node of the tree: what `body` selects from each node of the tree
/// and its descendants — what `//(body)` selects — intersected first with what `left` selects,
/// then combined, in order, with what each of `right` selects; `left` and `right` are rooted,
/// and evaluated once, from the root. Each text comes with the shape it compiles to.
///
/// It is evaluated so rather than as `//(…)`, which would nest the body one level deeper than
/// the pattern does and so could take from the pattern a level of nesting the XPath parser
/// allows.
#[derive(Debug, Clone)]
pub(super) struct EveryNode<'w> {
    pub(super) left: Option<(String, Shape<'w>)>,
    pub(super) body: (String, Shape<'w>),
    /// Each operator is `intersect` or `except`.
    pub(super) right: Vec<(BinaryOp, String, Shape<'w>)>,
}

impl<'w> EveryNode<'w> {
    /// The part this is, written as `//(…)` with the rooted operands around it.
    fn into_part(self) -> Part<'w> {
        let mut text = match &self.left {
            Some((left, _)) => format!("{left} intersect //({})", self.body.0),
            None => format!("//({})", self.body.0),
        };
        push_operations(
            &mut text,
            self.right
                .iter()
                .map(|(operator, text, _)| (*operator, text.as_str())),
        );
        Part {
            text,
            evaluation: Evaluation::EveryNode(self),
            needs_document_root: true,
        }
    }
}

/// What the text of a part compiles to, in terms of the subtrees of the pattern it was read from.
///
/// A part's text is a piece of the pattern's text, or pieces joined by operators, with `//`,
/// `self::` or `root(.)` written where its text starts. Its compiled tree then has a shape the
/// subtrees it was read from determine — the subtree itself, edited where its text starts
/// ([`Edit`]), or such subtrees joined by the operators — and has it only if each piece of text
/// was the subtree it was taken for.
#[derive(Debug, Clone)]
pub(super) enum Shape<'w> {
    /// The subtree, with the edit made where its text starts.
    Edited(&'w Expr, Edit),
    /// The shapes joined, from left to right, by the operators, which are set operators.
    Joined(Vec<Shape<'w>>, Vec<BinaryOp>),
}

/// What the rewriting writes where the text of a subtree starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    /// Nothing: the subtree as written.
    AsWritten,
    /// `//` in front of it.
    Prefix,
    /// `self::` before its leading `document-node()` test.
    SelfAxis,
    /// Both: `//self::document-node()…`.
    PrefixSelfAxis,
    /// `root(.)` in place of its leading `.`.
    Root,
}

impl Edit {
    /// The same edit with `//` in front of the text too.
    fn prefixed(self) -> Self {
        match self {
            Edit::SelfAxis => Edit::PrefixSelfAxis,
            _ => Edit::Prefix,
        }
    }
}

impl Shape<'_> {
    /// Whether `tree`, a part's text compiled, has this shape.
    pub(super) fn conforms(&self, tree: &Expr) -> bool {
        match self {
            Shape::Edited(reference, edit) => edited(tree, reference, *edit),
            Shape::Joined(shapes, operators) => {
                let [first, rest @ ..] = shapes.as_slice() else {
                    return false;
                };
                let mut node = tree;
                for (shape, operator) in rest.iter().zip(operators).rev() {
                    let Expr::Binary { op, left, right } = node else {
                        return false;
                    };
                    if op != operator || !shape.conforms(right) {
                        return false;
                    }
                    node = left;
                }
                rest.len() == operators.len() && first.conforms(node)
            }
        }
    }

    /// Adds to `into` the namespaces of the names the subtrees of the shape hold (see
    /// [`syntax::namespaces_in`]): what compiling the part's text needs bound.
    pub(super) fn namespaces(&self, into: &mut BTreeSet<String>) {
        let mut pending = vec![self];
        while let Some(shape) = pending.pop() {
            match shape {
                Shape::Edited(tree, _) => syntax::namespaces_in(tree, into),
                Shape::Joined(shapes, _) => pending.extend(shapes),
            }
        }
    }
}

/// Whether `tree` is `reference` with `edit` made where its text starts.
///
/// The edit can only change the expression the text starts with, so the two trees are walked
/// together down the expressions their texts start with ([`syntax::leading_context_item`] lists
/// them), the rest of each node compared as it stands: `//` in front is the root and
/// `descendant-or-self::node()` grafted onto the first of them it applies to, `self::` the axis
/// of the first step, and `root(.)` a call in place of the leading `.`.
fn edited(tree: &Expr, reference: &Expr, edit: Edit) -> bool {
    let mut tree = tree;
    let mut reference = reference;
    let mut edit = edit;
    loop {
        if edit == Edit::AsWritten {
            return syntax::same_tree(tree, reference);
        }
        if matches!(edit, Edit::Prefix | Edit::PrefixSelfAxis) {
            if let Some(grafted) = after_descendants(tree) {
                tree = grafted;
                edit = if edit == Edit::Prefix {
                    Edit::AsWritten
                } else {
                    Edit::SelfAxis
                };
                continue;
            }
        }
        match (edit, tree, reference) {
            (Edit::SelfAxis, Expr::Step(step), Expr::Step(expected)) => {
                return step.axis == Axis::SelfAxis
                    && expected.axis == Axis::Child
                    && step.node_test == expected.node_test
                    && step.predicates == expected.predicates;
            }
            (Edit::Root, call, Expr::ContextItem) => {
                return matches!(
                    call,
                    Expr::FunctionCall { name, arguments }
                        if name.namespace() == Some(FN_NAMESPACE)
                            && name.local_name() == "root"
                            && matches!(arguments.as_slice(), [Expr::ContextItem])
                );
            }
            _ => {}
        }
        let Some((next, expected)) = descend(tree, reference) else {
            return false;
        };
        tree = next;
        reference = expected;
    }
}

/// What `tree` applies `//` to, when it is `//` applied to it: the root, then
/// `descendant-or-self::node()`, then that expression.
fn after_descendants(tree: &Expr) -> Option<&Expr> {
    let Expr::Path(start, after) = tree else {
        return None;
    };
    let Expr::Path(root, step) = start.as_ref() else {
        return None;
    };
    let Expr::Step(step) = step.as_ref() else {
        return None;
    };
    (matches!(root.as_ref(), Expr::Root) && syntax::is_descendant_or_self_node(step))
        .then_some(after.as_ref())
}

/// The expressions the texts of `tree` and `reference` start with, when the two are the same
/// kind of node and agree on everything else: the next pair [`edited`] compares.
fn descend<'t, 'r>(tree: &'t Expr, reference: &'r Expr) -> Option<(&'t Expr, &'r Expr)> {
    use syntax::same_tree as same;
    match (tree, reference) {
        (Expr::Path(first, rest), Expr::Path(expected, expected_rest))
        | (Expr::Filter(first, rest), Expr::Filter(expected, expected_rest))
        | (Expr::SimpleMap(first, rest), Expr::SimpleMap(expected, expected_rest))
        | (Expr::And(first, rest), Expr::And(expected, expected_rest))
        | (Expr::Or(first, rest), Expr::Or(expected, expected_rest)) => {
            same(rest, expected_rest).then_some((first.as_ref(), expected.as_ref()))
        }
        (
            Expr::Binary { op, left, right },
            Expr::Binary {
                op: expected_op,
                left: expected,
                right: expected_right,
            },
        ) => (op == expected_op && same(right, expected_right))
            .then_some((left.as_ref(), expected.as_ref())),
        (
            Expr::General { op, left, right },
            Expr::General {
                op: expected_op,
                left: expected,
                right: expected_right,
            },
        ) => (op == expected_op && same(right, expected_right))
            .then_some((left.as_ref(), expected.as_ref())),
        (
            Expr::Value { op, left, right },
            Expr::Value {
                op: expected_op,
                left: expected,
                right: expected_right,
            },
        ) => (op == expected_op && same(right, expected_right))
            .then_some((left.as_ref(), expected.as_ref())),
        (
            Expr::Node { op, left, right },
            Expr::Node {
                op: expected_op,
                left: expected,
                right: expected_right,
            },
        ) => (op == expected_op && same(right, expected_right))
            .then_some((left.as_ref(), expected.as_ref())),
        (Expr::TreatAs(operand, kind), Expr::TreatAs(expected, expected_kind))
        | (Expr::InstanceOf(operand, kind), Expr::InstanceOf(expected, expected_kind)) => {
            (kind == expected_kind).then_some((operand.as_ref(), expected.as_ref()))
        }
        (Expr::Castable(operand, kind), Expr::Castable(expected, expected_kind))
        | (Expr::Cast(operand, kind), Expr::Cast(expected, expected_kind)) => {
            (kind == expected_kind).then_some((operand.as_ref(), expected.as_ref()))
        }
        (Expr::CastableList(operand, kind), Expr::CastableList(expected, expected_kind))
        | (Expr::CastList(operand, kind), Expr::CastList(expected, expected_kind)) => {
            (kind == expected_kind).then_some((operand.as_ref(), expected.as_ref()))
        }
        (
            Expr::Lookup {
                base: Some(base),
                key,
            },
            Expr::Lookup {
                base: Some(expected),
                key: expected_key,
            },
        ) => (key == expected_key).then_some((base.as_ref(), expected.as_ref())),
        (Expr::Sequence(items), Expr::Sequence(expected))
        | (
            Expr::FunctionCall {
                arguments: items, ..
            },
            Expr::FunctionCall {
                arguments: expected,
                ..
            },
        ) => {
            let names_agree = match (tree, reference) {
                (
                    Expr::FunctionCall { name, .. },
                    Expr::FunctionCall {
                        name: expected_name,
                        ..
                    },
                ) => name == expected_name,
                _ => true,
            };
            let ([first, rest @ ..], [expected_first, expected_rest @ ..]) =
                (items.as_slice(), expected.as_slice())
            else {
                return None;
            };
            (names_agree
                && rest.len() == expected_rest.len()
                && rest.iter().zip(expected_rest).all(|(a, b)| same(a, b)))
            .then_some((first, expected_first))
        }
        _ => None,
    }
}

/// A part evaluated once: `text`, compiling to `shape`, with `needs_document_root` as
/// [`Part::needs_document_root`].
fn once<'w>(text: String, shape: Shape<'w>, needs_document_root: bool) -> Part<'w> {
    Part {
        text,
        evaluation: Evaluation::Once(shape),
        needs_document_root,
    }
}

/// Appends to `text` each operator and operand of `operations`, as ` op operand`.
fn push_operations<'t>(
    text: &mut String,
    operations: impl IntoIterator<Item = (BinaryOp, &'t str)>,
) {
    for (operator, operand) in operations {
        text.push(' ');
        text.push_str(operator.as_str());
        text.push(' ');
        text.push_str(operand);
    }
}

/// A piece of a pattern's text and the subtree of the pattern it was read as.
#[derive(Debug, Clone, Copy)]
pub(super) struct Operand<'t, 'w> {
    pub(super) text: &'t str,
    pub(super) tree: &'w Expr,
}

impl PatternCompiler<'_> {
    /// The parts of the selecting expression of the pattern `source`, whose syntax tree is
    /// `whole`, in order (see the module documentation).
    ///
    /// The text is split at its top-level `|` and — under the bindings whose XPath has them —
    /// `union`, `intersect` and `except`, and the subtree of each piece is read off `whole`
    /// ([`Self::union_operands`]); under the bindings that compile to XPath 1.0, where a `union`
    /// separates no alternatives, the operands between two `|` make one alternative, which
    /// starts as its first operand does. A pattern whose pieces cannot be read off its tree is one
    /// alternative.
    pub(super) fn selecting_parts<'w>(&self, source: &str, whole: &'w Expr) -> Vec<Part<'w>> {
        if !syntax::can_select_nodes(whole) {
            return vec![as_before_whole(source, whole)];
        }
        let later = self.version >= XPathVersion::XPath20;
        let mut parts = Vec::new();
        match self.union_operands(source, whole) {
            None => parts.push(self.whole_part(source, whole)),
            Some(operands) if later => {
                for (operand, _) in operands {
                    self.push_operand(operand, &mut parts);
                }
            }
            Some(operands) => {
                let mut group: Vec<Operand<'_, 'w>> = Vec::new();
                for (operand, after_bar) in operands {
                    if after_bar {
                        if let Some((first, rest)) = group.split_first() {
                            parts.push(self.union_alternative(source, *first, rest));
                        }
                        group.clear();
                    }
                    group.push(operand);
                }
                if let Some((first, rest)) = group.split_first() {
                    parts.push(self.union_alternative(source, *first, rest));
                }
            }
        }
        parts
    }

    /// The operands of `source`'s top-level union operators, each with its subtree and whether a
    /// `|` stands before it, if the split of the text reads off `whole`, its syntax tree: the
    /// unions down the left side of the tree, one per operator, give the subtrees right to left,
    /// and the subtree left over is the first operand's. An operand that is itself a union, which
    /// only a parenthesized one can be, must be parenthesized in the text.
    ///
    /// Under the bindings whose XPath has `intersect` and `except`, the operands of a top-level
    /// union are themselves split at those, which bind more tightly than `union`, by
    /// [`Self::push_operand`].
    fn union_operands<'t, 'w>(
        &self,
        source: &'t str,
        whole: &'w Expr,
    ) -> Option<Vec<(Operand<'t, 'w>, bool)>> {
        let split = syntax::split_set_operators(source)?;
        // The operands of the union operators: runs of operands joined by the other operators.
        let mut runs: Vec<(usize, usize, bool)> = Vec::new();
        let mut start = 0usize;
        let mut after_bar = false;
        for (index, (&operator, &bar)) in split.operators.iter().zip(&split.bars).enumerate() {
            if operator == BinaryOp::Union {
                runs.push((start, index, after_bar));
                start = index + 1;
                after_bar = bar;
            }
        }
        runs.push((start, split.operands.len() - 1, after_bar));
        let mut trees: Vec<&'w Expr> = Vec::with_capacity(runs.len());
        let mut node = whole;
        for _ in 1..runs.len() {
            let Expr::Binary {
                op: BinaryOp::Union,
                left,
                right,
            } = node
            else {
                return None;
            };
            trees.push(right);
            node = left;
        }
        trees.push(node);
        trees.reverse();
        let mut operands = Vec::with_capacity(runs.len());
        for ((first, last, after_bar), tree) in runs.into_iter().zip(trees) {
            let text = text_between(source, split.operands[first], split.operands[last]);
            if is_union(tree) && !syntax::is_parenthesized(text) {
                return None;
            }
            operands.push((Operand { text, tree }, after_bar));
        }
        Some(operands)
    }

    /// The part for the whole pattern `source`, whose syntax tree is `whole`, read without being
    /// split: as written if it is rooted, and from every node otherwise — with `//` in front of
    /// it if it is parenthesized, and `root(.)` in place of a leading `.`. This is the
    /// definition's reading, which [`super::PatternCompiler::rule_context`] falls back on should a
    /// part not compile to the shape the rewriting gives it.
    pub(super) fn whole_part<'w>(&self, source: &str, whole: &'w Expr) -> Part<'w> {
        let source = source.trim();
        if syntax::is_rooted(source, whole, self.version) {
            once(
                source.to_owned(),
                Shape::Edited(whole, Edit::AsWritten),
                syntax::starts_from_root(whole),
            )
        } else if syntax::is_parenthesized(source) {
            once(
                format!("//{source}"),
                Shape::Edited(whole, Edit::Prefix),
                true,
            )
        } else {
            // Under XPath 1.0, which has no `root()`, a pattern that starts with `.` is rooted.
            let (body, edit) = if self.version >= XPathVersion::XPath20 {
                self.adjusted(source, whole)
            } else {
                (source.to_owned(), Edit::AsWritten)
            };
            EveryNode {
                left: None,
                body: (body, Shape::Edited(whole, edit)),
                right: Vec::new(),
            }
            .into_part()
        }
    }

    /// Pushes onto `parts` the part for `operand`, an operand of the pattern's top-level union
    /// under the bindings whose XPath has `union`, `intersect` and `except`: an alternative of
    /// its own, rewritten by [`Self::push_run`] when it is a run of operands joined by
    /// `intersect` and `except`.
    fn push_operand<'w>(&self, operand: Operand<'_, 'w>, parts: &mut Vec<Part<'w>>) {
        if !syntax::is_set_operation(operand.tree) || syntax::is_parenthesized(operand.text) {
            parts.push(self.alternative_part(operand.text, operand.tree));
            return;
        }
        match self.run_operands(operand) {
            Some((run, operators)) => self.push_run(&run, &operators, parts),
            None => parts.push(self.whole_part(operand.text, operand.tree)),
        }
    }

    /// The operands of `operand`, a run of operands joined by `intersect` and `except`, and the
    /// operators between them, if the split of its text reads off its subtree: the operations
    /// down the left side of the subtree, one per operator, give the operands right to left. An
    /// operand that is itself a set operation must be parenthesized in the text.
    fn run_operands<'t, 'w>(
        &self,
        operand: Operand<'t, 'w>,
    ) -> Option<(Vec<Operand<'t, 'w>>, Vec<BinaryOp>)> {
        let split = syntax::split_set_operators(operand.text)?;
        if split.operators.is_empty() || split.operators.contains(&BinaryOp::Union) {
            return None;
        }
        let mut trees: Vec<&'w Expr> = Vec::with_capacity(split.operands.len());
        let mut node = operand.tree;
        for operator in split.operators.iter().rev() {
            let Expr::Binary { op, left, right } = node else {
                return None;
            };
            if op != operator {
                return None;
            }
            trees.push(right);
            node = left;
        }
        trees.push(node);
        trees.reverse();
        let mut operands = Vec::with_capacity(trees.len());
        for (text, tree) in split.operands.into_iter().zip(trees) {
            if syntax::is_set_operation(tree) && !syntax::is_parenthesized(text) {
                return None;
            }
            operands.push(Operand { text, tree });
        }
        Some((operands, split.operators))
    }

    /// The part for `first` and `rest`, the operands of the pattern's top-level union between two
    /// `|` under the bindings that compile to XPath 1.0, where a `union` separates no
    /// alternatives: as always, the prefix stands before the first operand alone, so the
    /// alternative starts as that operand does. A group of one operand is any other alternative.
    fn union_alternative<'w>(
        &self,
        source: &str,
        first: Operand<'_, 'w>,
        rest: &[Operand<'_, 'w>],
    ) -> Part<'w> {
        let Some(last) = rest.last() else {
            return self.alternative_part(first.text, first.tree);
        };
        let text = text_between(source, first.text, last.text);
        let needs_document_root = std::iter::once(&first)
            .chain(rest)
            .any(|operand| syntax::starts_from_root(operand.tree));
        let shape = |edit: Edit| {
            let mut shapes = vec![Shape::Edited(first.tree, edit)];
            shapes.extend(
                rest.iter()
                    .map(|operand| Shape::Edited(operand.tree, Edit::AsWritten)),
            );
            Shape::Joined(shapes, vec![BinaryOp::Union; rest.len()])
        };
        if !syntax::can_select_nodes(first.tree) {
            return match syntax::first_character(text) {
                Some('/' | '.') => Part {
                    text: text.to_owned(),
                    evaluation: Evaluation::AsBefore(shape(Edit::AsWritten), true),
                    needs_document_root,
                },
                _ => Part {
                    text: format!("//{text}"),
                    evaluation: Evaluation::AsBefore(shape(Edit::Prefix), true),
                    needs_document_root: true,
                },
            };
        }
        if syntax::is_rooted(first.text, first.tree, self.version) {
            once(text.to_owned(), shape(Edit::AsWritten), needs_document_root)
        } else {
            once(format!("//{text}"), shape(Edit::Prefix), true)
        }
    }

    /// The part for `text`, an alternative or an operand whose syntax tree is `tree`, taken
    /// whole: read as before if its value cannot hold a node, evaluated as written if it is
    /// rooted, and otherwise evaluated from every node — with `//` in front of it where that
    /// applies to the whole of it ([`Self::takes_prefix`]).
    fn alternative_part<'w>(&self, text: &str, tree: &'w Expr) -> Part<'w> {
        if !syntax::can_select_nodes(tree) {
            return as_before(text, tree);
        }
        if syntax::is_rooted(text, tree, self.version) {
            return once(
                text.to_owned(),
                Shape::Edited(tree, Edit::AsWritten),
                syntax::starts_from_root(tree),
            );
        }
        let (adjusted, edit) = self.adjusted(text, tree);
        if edit != Edit::Root && self.takes_prefix(text, tree) {
            once(
                format!("//{adjusted}"),
                Shape::Edited(tree, edit.prefixed()),
                true,
            )
        } else {
            EveryNode {
                left: None,
                body: (adjusted, Shape::Edited(tree, edit)),
                right: Vec::new(),
            }
            .into_part()
        }
    }

    /// Whether `//` written in front of `text`, whose syntax tree is `tree`, applies to the whole
    /// of it ([`syntax::is_relative_path_text`]) — and, under XPath 1.0, whose grammar has no
    /// parenthesized step after `//` and whose expressions that may select nodes are all paths,
    /// always, as it always has been.
    fn takes_prefix(&self, text: &str, tree: &Expr) -> bool {
        self.version < XPathVersion::XPath20 || syntax::is_relative_path_text(text, tree)
    }

    /// The text of `text`, an alternative or an operand whose syntax tree is `tree`, as it is
    /// evaluated from every node of the document, with the edit made: `root(.)` in place of its
    /// leading `.`, which is the root wherever it is evaluated
    /// ([`syntax::leading_context_item`]); `self::` before a leading `document-node()` test with
    /// no axis, as XSLT 2.0 and 3.0 §5.5.3 take it; or nothing.
    fn adjusted(&self, text: &str, tree: &Expr) -> (String, Edit) {
        let text = text.trim();
        if syntax::leading_dot(text, tree).is_some() {
            if let Some(offset) = syntax::first_token(text) {
                return (
                    format!("{}root(.){}", &text[..offset], &text[offset + 1..]),
                    Edit::Root,
                );
            }
        }
        match syntax::leading_document_node_test(text, tree) {
            Some(offset) => (with_self_axis(text, offset), Edit::SelfAxis),
            None => (text.to_owned(), Edit::AsWritten),
        }
    }

    /// Pushes onto `parts` the selecting expression of `run`, operands of a set operation joined
    /// by `operators`, which are `intersect` and `except`.
    ///
    /// The run selects, from the root, what `root(.)//(EE)` does: the union over every node *X*
    /// of the document of what the run selects from *X*. A rooted operand selects the same nodes
    /// from every *X*, so the run can be evaluated with fewer operands applied to every node:
    ///
    /// * Both operators distribute over that union when a rooted operand is on their right, so
    ///   the rooted operands that end the run are evaluated once, outside the rest:
    ///   `a intersect //b` is `//a intersect //b`.
    /// * So is the left side of a last `intersect` whose operands all are rooted:
    ///   `$v intersect b` is `$v intersect //b`.
    /// * `I except D`, with a rooted `I` and a `D` whose first step goes strictly down from the
    ///   node it is applied to ([`syntax::starts_downward`]), is `I`. *Proof.* Whatever `D`
    ///   selects from *X* is reached through a node that the first step of `D` selects from *X*.
    ///   Every finite tree has a node with no children, which the `child` and `descendant` axes
    ///   reach nothing from, and on a tree rooted at a document node the root is in the range of
    ///   *X* and has no attributes and no namespace nodes. So for some *X* `D` selects nothing,
    ///   `I except D` is `I` from that *X*, and the union over every *X* — none of which gives
    ///   more than `I` — is `I`. `D` is then never evaluated, so an error it would raise is not
    ///   raised: [XPath 3.1 §2.3.4](https://www.w3.org/TR/xpath-31/#id-errors-and-opt) lets an
    ///   implementation rewrite an expression on those terms — "Other than the raising or not
    ///   raising of errors, the result of evaluating a rewritten expression must conform to the
    ///   semantics defined in this specification for the original expression" — and adds that
    ///   "where none of the items in a sequence contributes to the result of an expression, the
    ///   processor is not obliged to evaluate any part of the sequence". A static error in `D`
    ///   is still reported: the pattern is compiled as written before it is rewritten (see
    ///   [`super::compile_rule_context`]). The part still needs a tree rooted at a document node,
    ///   as the form it stands for does, which is what makes the root one of the *X*.
    ///
    /// The rest of the run is evaluated from every node ([`EveryNode`]), with each operand read
    /// as [`Self::adjusted`] says; a single operand that `//` in front of applies to the whole of
    /// is written that way instead, as `//b` is.
    fn push_run<'w>(
        &self,
        run: &[Operand<'_, 'w>],
        operators: &[BinaryOp],
        parts: &mut Vec<Part<'w>>,
    ) {
        let [first, rest @ ..] = run else {
            return;
        };
        if rest.is_empty() {
            parts.push(self.alternative_part(first.text, first.tree));
            return;
        }
        let rooted: Vec<bool> = run
            .iter()
            .map(|operand| syntax::is_rooted(operand.text, operand.tree, self.version))
            .collect();
        let mut kept = run.len();
        while kept > 1 && rooted[kept - 1] {
            kept -= 1;
        }
        let trailing: Vec<(BinaryOp, &Operand<'_, 'w>)> = operators[kept - 1..]
            .iter()
            .copied()
            .zip(&run[kept..])
            .collect();
        let trailing_from_root = run[kept..]
            .iter()
            .any(|operand| syntax::starts_from_root(operand.tree));
        // The part evaluated once whose text starts with `text`, compiling to `shapes` joined by
        // `joins`, and goes on with the trailing operations.
        let with_trailing = |text: String,
                             mut shapes: Vec<Shape<'w>>,
                             mut joins: Vec<BinaryOp>,
                             needs_document_root: bool| {
            let mut text = text;
            push_operations(
                &mut text,
                trailing
                    .iter()
                    .map(|(operator, operand)| (*operator, operand.text)),
            );
            for (operator, operand) in &trailing {
                shapes.push(Shape::Edited(operand.tree, Edit::AsWritten));
                joins.push(*operator);
            }
            once(
                text,
                Shape::Joined(shapes, joins),
                needs_document_root || trailing_from_root,
            )
        };
        if kept == 1 && rooted[0] {
            parts.push(with_trailing(
                first.text.to_owned(),
                vec![Shape::Edited(first.tree, Edit::AsWritten)],
                Vec::new(),
                syntax::starts_from_root(first.tree),
            ));
            return;
        }
        if kept == 2
            && rooted[0]
            && operators[0] == BinaryOp::Except
            && syntax::starts_downward(run[1].tree)
        {
            parts.push(with_trailing(
                first.text.to_owned(),
                vec![Shape::Edited(first.tree, Edit::AsWritten)],
                Vec::new(),
                true,
            ));
            return;
        }
        let every_node = |left: Option<(String, Shape<'w>)>, body: (String, Shape<'w>)| {
            EveryNode {
                left,
                body,
                right: trailing
                    .iter()
                    .map(|(operator, operand)| {
                        (
                            *operator,
                            operand.text.to_owned(),
                            Shape::Edited(operand.tree, Edit::AsWritten),
                        )
                    })
                    .collect(),
            }
            .into_part()
        };
        let last = run[kept - 1];
        if kept == 1 {
            let (body, edit) = self.adjusted(first.text, first.tree);
            parts.push(
                if edit != Edit::Root && self.takes_prefix(first.text, first.tree) {
                    with_trailing(
                        format!("//{body}"),
                        vec![Shape::Edited(first.tree, edit.prefixed())],
                        Vec::new(),
                        true,
                    )
                } else {
                    every_node(None, (body, Shape::Edited(first.tree, edit)))
                },
            );
            return;
        }
        let as_written = |operands: &[Operand<'_, 'w>]| {
            Shape::Joined(
                operands
                    .iter()
                    .map(|operand| Shape::Edited(operand.tree, Edit::AsWritten))
                    .collect(),
                operators[..operands.len() - 1].to_vec(),
            )
        };
        if operators[kept - 2] == BinaryOp::Intersect
            && rooted[..kept - 1].iter().all(|&rooted| rooted)
        {
            let left = joined_text(&run[..kept - 1], operators, |operand| {
                operand.text.to_owned()
            });
            let (body, edit) = self.adjusted(last.text, last.tree);
            parts.push(
                if edit != Edit::Root && self.takes_prefix(last.text, last.tree) {
                    let mut shapes: Vec<Shape<'w>> = run[..kept - 1]
                        .iter()
                        .map(|operand| Shape::Edited(operand.tree, Edit::AsWritten))
                        .collect();
                    shapes.push(Shape::Edited(last.tree, edit.prefixed()));
                    with_trailing(
                        format!("{left} intersect //{body}"),
                        shapes,
                        operators[..kept - 1].to_vec(),
                        true,
                    )
                } else {
                    every_node(
                        Some((left, as_written(&run[..kept - 1]))),
                        (body, Shape::Edited(last.tree, edit)),
                    )
                },
            );
            return;
        }
        let adjusted: Vec<(String, Edit)> = run[..kept]
            .iter()
            .map(|operand| self.adjusted(operand.text, operand.tree))
            .collect();
        let mut body = String::new();
        for (index, (text, _)) in adjusted.iter().enumerate() {
            if let Some(operator) = index
                .checked_sub(1)
                .and_then(|before| operators.get(before))
            {
                push_operations(&mut body, [(*operator, text.as_str())]);
            } else {
                body.push_str(text);
            }
        }
        let shape = Shape::Joined(
            run[..kept]
                .iter()
                .zip(&adjusted)
                .map(|(operand, (_, edit))| Shape::Edited(operand.tree, *edit))
                .collect(),
            operators[..kept - 1].to_vec(),
        );
        parts.push(every_node(None, (body, shape)));
    }
}

/// Whether the tree's outermost operator is `union` (or `|`).
fn is_union(tree: &Expr) -> bool {
    matches!(
        tree,
        Expr::Binary {
            op: BinaryOp::Union,
            ..
        }
    )
}

/// The text of `source` from the start of `first` to the end of `last`, two pieces of it.
fn text_between<'t>(source: &'t str, first: &'t str, last: &'t str) -> &'t str {
    let start = first.as_ptr() as usize - source.as_ptr() as usize;
    let end = last.as_ptr() as usize - source.as_ptr() as usize + last.len();
    source.get(start..end).unwrap_or(first)
}

/// `text` with `self::` written at byte offset `offset`, before a leading `document-node()` test.
fn with_self_axis(text: &str, offset: usize) -> String {
    format!("{}self::{}", &text[..offset], &text[offset..])
}

/// The part for `text`, an alternative or a `union` operand whose syntax tree is `tree` and whose
/// value cannot hold a node, read as 0.1.2 read every alternative: as written if its first
/// character, white space and comments aside, is `/` or `.`, and with `//` in front of it
/// otherwise — which applies to its first operand alone, as it always has. It matches no node
/// either way; reading it as before keeps whether it compiles, as `-/list`, which `//` makes
/// `//-/list`, does not, and the errors evaluating it can raise.
fn as_before<'w>(text: &str, tree: &'w Expr) -> Part<'w> {
    let text = text.trim();
    let (text, edit, needs_document_root) = match syntax::first_character(text) {
        Some('/') => (text.to_owned(), Edit::AsWritten, true),
        Some('.') => (
            text.to_owned(),
            Edit::AsWritten,
            syntax::starts_from_root(tree),
        ),
        _ => (format!("//{text}"), Edit::Prefix, true),
    };
    Part {
        text,
        evaluation: Evaluation::AsBefore(Shape::Edited(tree, edit), true),
        needs_document_root,
    }
}

/// The part for `source`, a whole pattern whose syntax tree is `whole` and whose value cannot
/// hold a node, read as 0.1.2 read every pattern: split at every top-level `|`, each piece as
/// written if it starts with `/` or `.` and with `//` in front of it otherwise. So `a | b = 1`,
/// which is `(a | b) = 1`, is read `//a | //b = 1`, which compares every `b` with `1`, as it always
/// has been. A pattern with no top-level `|` is read as [`as_before`] reads it.
fn as_before_whole<'w>(source: &str, whole: &'w Expr) -> Part<'w> {
    let pieces = syntax::split_alternatives(source).unwrap_or_else(|| vec![source]);
    if pieces.len() < 2 {
        return as_before(source, whole);
    }
    let mut needs_document_root = false;
    let texts: Vec<String> = pieces
        .iter()
        .map(|piece| {
            let piece = piece.trim();
            match syntax::first_character(piece) {
                Some('.') => piece.to_owned(),
                Some('/') => {
                    needs_document_root = true;
                    piece.to_owned()
                }
                _ => {
                    needs_document_root = true;
                    format!("//{piece}")
                }
            }
        })
        .collect();
    Part {
        text: texts.join(" | "),
        evaluation: Evaluation::AsBefore(Shape::Edited(whole, Edit::AsWritten), false),
        needs_document_root,
    }
}

/// The text of `operands`, each as `text_of` gives it, with `operators[i]` between the operands at
/// `i` and `i + 1`.
fn joined_text(
    operands: &[Operand<'_, '_>],
    operators: &[BinaryOp],
    text_of: impl Fn(&Operand<'_, '_>) -> String,
) -> String {
    let mut text = String::new();
    for (index, operand) in operands.iter().enumerate() {
        if let Some(operator) = index
            .checked_sub(1)
            .and_then(|before| operators.get(before))
        {
            text.push(' ');
            text.push_str(operator.as_str());
            text.push(' ');
        }
        text.push_str(&text_of(operand));
    }
    text
}
