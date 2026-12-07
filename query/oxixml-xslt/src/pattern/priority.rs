//! The default priority of a template rule's pattern —
//! [XSLT 3.0 §6.5](https://www.w3.org/TR/xslt-30/#default-priority).
//!
//! The priority is read off the syntax of the pattern, alternative by alternative, whichever
//! way the alternative is compiled: a chain of steps the matcher walks itself, or an expression
//! it evaluates. So `descendant::e`, which only an expression matches, takes the priority of `e`,
//! and `child :: e` the priority of `child::e`: "If the pattern is a PathExprP taking the form of
//! an EQName optionally preceded by a ForwardAxisP … then the priority is 0 (zero)", and the
//! rules for the element and attribute tests, for `processing-instruction(…)`, for the wildcards
//! and for the remaining node tests each say the same of a `ForwardAxisP`. The six forward axes
//! a pattern may write are all alike here.

use super::{Anchor, PatternAxis, PatternStep, PatternTest, Scanner, kind};
use super::{strip_outer_parentheses, strip_xpath_comments};
use crate::compile::{StaticEnv, trim_xml_whitespace};
use oxixml_xpath::KindTest;

/// The forward axes a pattern may write.
const FORWARD_AXES: &[(&str, PatternAxis)] = &[
    ("descendant-or-self", PatternAxis::DescendantOrSelf),
    ("descendant", PatternAxis::Descendant),
    ("child", PatternAxis::Child),
    ("attribute", PatternAxis::Attribute),
    ("self", PatternAxis::SelfAxis),
    ("namespace", PatternAxis::Namespace),
];

/// The priority of an alternative compiled as a chain of steps: that of its one step when it is
/// a single step with no predicate, and 0.5 for anything longer, anything rooted, and anything
/// with a predicate.
pub(super) fn step_priority(steps: &[PatternStep], rooted: bool, anchor: &Anchor) -> f64 {
    if rooted || matches!(anchor, Anchor::Selection(_)) || steps.len() != 1 {
        return 0.5;
    }
    match steps.first() {
        Some(step) if step.predicates.is_empty() => node_test_priority(&step.test),
        _ => 0.5,
    }
}

/// The priority of a single step with no predicate, which depends on its node test alone: the
/// step may take any forward axis, written out or abbreviated, and the priority is the same.
fn node_test_priority(test: &PatternTest) -> f64 {
    match test {
        PatternTest::Name(_) | PatternTest::ProcessingInstruction(Some(_)) => 0.0,
        PatternTest::Element(test) | PatternTest::Attribute(test) => kind::default_priority(test),
        // "If it does include an ElementTest or SchemaElementTest, then the priority is the same
        // as the priority of that ElementTest or SchemaElementTest"; without one it is −0.5.
        PatternTest::DocumentNode(test) => match test.as_ref() {
            KindTest::Document(Some(element)) => kind::default_priority(element),
            _ => -0.5,
        },
        PatternTest::AnyLocal(_) | PatternTest::AnyNamespace(_) => -0.25,
        _ => -0.5,
    }
}

/// The priority of an alternative matched as an expression.
///
/// "If the top-level pattern is an IntersectExceptExprP containing two or more PathExprP operands
/// separated by intersect or except operators, then the priority of the pattern is that of the
/// first PathExprP", so `e except f` takes the priority of `e`, 0, and `* except f` that of `*`,
/// −0.5. A single `PathExprP` takes the priority of its one step when it is a single step on any
/// forward axis with no predicate, −0.5 when it is `/`, and 0.5 otherwise.
pub(super) fn expression_priority(source: &str, env: &StaticEnv) -> f64 {
    let first = crate::pattern30::layout(source)
        .and_then(|layout| {
            layout
                .intersect_except
                .first()
                .map(|operator| operator.start)
        })
        .and_then(|end| source.get(..end))
        .unwrap_or(source);
    path_priority(first, env)
}

/// The priority of one `PathExprP`.
///
/// A path in parentheses takes the priority of what the parentheses hold when that is a single
/// alternative, as the rules strip the parentheses of a whole pattern; a union has no one
/// priority, and takes 0.5.
fn path_priority(text: &str, env: &StaticEnv) -> f64 {
    let trimmed = trim_xml_whitespace(text);
    if let Some(inner) = strip_outer_parentheses(trimmed) {
        let single = crate::pattern30::layout(inner).is_some_and(|layout| layout.unions.is_empty());
        return if single {
            expression_priority(inner, env)
        } else {
            0.5
        };
    }
    if trim_xml_whitespace(&strip_xpath_comments(trimmed)) == "/" {
        return -0.5;
    }
    let mut scanner = Scanner::new(trimmed);
    scanner.skip_whitespace();
    let axis = if scanner.eat("@") {
        PatternAxis::Attribute
    } else {
        scanner
            .forward_axis(FORWARD_AXES)
            .unwrap_or(PatternAxis::Child)
    };
    scanner.skip_whitespace();
    let Ok(test) = scanner.node_test(env, axis) else {
        return 0.5;
    };
    scanner.skip_whitespace();
    if scanner.at_end() {
        node_test_priority(&test)
    } else {
        0.5
    }
}
