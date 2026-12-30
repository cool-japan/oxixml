//! What matching a pattern costs, counted rather than timed.
//!
//! Three costs that used to grow faster than the input are counted where the work is done, which
//! does not depend on how busy the machine is:
//!
//! * the questions the matcher asks of a path that can reach a node in more than one way —
//!   whether the steps up to one of them select a node, or a node of a chain of ancestors. Trying
//!   every way afresh asked exponentially many in the number of `descendant` steps and `//`
//!   connectors; remembering what failed asks a few per step and ancestor;
//! * the evaluations of a step predicate. One that cannot depend on the position used to be
//!   evaluated for every node the step selects, each time any of them was matched, which made
//!   matching all the children of one parent quadratic; it is now evaluated for the node being
//!   matched alone;
//! * the evaluations of an alternative matched as an expression over the whole tree, which used
//!   to be one per node matched; what it selects is now kept for the rest of the transformation;
//! * the nodes such an alternative is evaluated from. It was evaluated from every node of the tree,
//!   each time reading the whole tree through its rooted paths, which made one match quadratic; it
//!   is now evaluated from the nodes where its steps that start from `X` select something, and
//!   from one node where none does;
//! * the parenthesized steps written while a pattern is compiled into its equivalent expression.
//!   A step with predicates is written for each of two worlds, and one nested in another after
//!   `/` was written again for each of them, three times per level; each is now written once for
//!   each place, world and kind of node it starts from.

use std::cell::Cell;

use oxixml_infoset::Tree;

use crate::Stylesheet;
use crate::compile::{StaticEnv, XsltVersion};

/// What is counted.
#[derive(Clone, Copy)]
pub(super) enum Counted {
    /// A question [`super::path`] asks while it searches the ways to a node.
    Question,
    /// An evaluation of a step predicate.
    Predicate,
    /// An evaluation of an alternative's equivalent expression.
    Evaluation,
    /// A parenthesized step written into an equivalent expression.
    Writing,
    /// An evaluation of an equivalent expression from one node `X` of a tree.
    Start,
}

thread_local! {
    static COUNTS: Cell<[usize; 5]> = const { Cell::new([0; 5]) };
}

/// Records one unit of `what`.
pub(super) fn note(what: Counted) {
    COUNTS.with(|counts| {
        let mut all = counts.get();
        if let Some(count) = all.get_mut(what as usize) {
            *count = count.saturating_add(1);
        }
        counts.set(all);
    });
}

/// How many units of `what` compiling `stylesheet` cost — on a thread of its own, with the
/// room an unoptimized build needs for a deeply nested pattern.
fn compiling(what: Counted, stylesheet: &str) -> usize {
    let stylesheet = stylesheet.to_owned();
    let stack = if cfg!(debug_assertions) {
        64 << 20
    } else {
        8 << 20
    };
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            COUNTS.with(|counts| counts.set([0; 5]));
            Stylesheet::compile_str(&stylesheet).expect("the stylesheet compiles");
            COUNTS.with(|counts| counts.get().get(what as usize).copied().unwrap_or(0))
        })
        .expect("the thread starts")
        .join()
        .expect("the stylesheet compiles without panicking")
}

/// Runs `stylesheet` over `source` and returns its output with how many units of `what` it
/// cost.
fn counting(what: Counted, stylesheet: &str, source: &str) -> (String, usize) {
    let compiled = Stylesheet::compile_str(stylesheet).expect("the stylesheet compiles");
    let tree = Tree::parse_str(source).expect("the source parses");
    COUNTS.with(|counts| counts.set([0; 5]));
    let output = compiled
        .transform_to_string(&tree.root())
        .expect("the transformation runs");
    let count = COUNTS.with(|counts| counts.get().get(what as usize).copied().unwrap_or(0));
    (output, count)
}

/// A text-writing stylesheet that applies a rule matching `pattern` to every element, writing
/// `1` for a match and `0` otherwise.
fn matching_every_element(pattern: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:output method="text"/>
             <xsl:template match="/"><xsl:apply-templates select="//*" mode="m"/></xsl:template>
             <xsl:template match="{pattern}" mode="m" priority="5">1</xsl:template>
             <xsl:template match="node()" mode="m" priority="-5">0</xsl:template>
           </xsl:stylesheet>"#
    )
}

/// `depth` nested `a` elements, with a `b` inside the innermost — inside an `x` element when
/// `under_x` says so.
fn chain(depth: usize, under_x: bool) -> String {
    let nested = format!("{}<b/>{}", "<a>".repeat(depth), "</a>".repeat(depth));
    if under_x {
        format!("<x>{nested}</x>")
    } else {
        nested
    }
}

#[test]
fn a_path_asks_a_few_questions_per_step_and_ancestor() {
    for pattern in [
        "x/descendant::a/descendant::a/descendant::a/descendant::a/descendant::a/descendant::a/descendant::a/b",
        "x/descendant-or-self::a/descendant-or-self::a/descendant-or-self::a/descendant-or-self::a/descendant-or-self::a/descendant-or-self::a/descendant-or-self::a/b",
        "x//a//a//a//a//a//a//a/b",
        "x/descendant::a[not(@id)]/descendant::a[not(b)]//a//a//a//a/b",
    ] {
        let stylesheet = matching_every_element(pattern);
        let (output, _) = counting(Counted::Question, &stylesheet, &chain(20, true));
        assert!(
            output.ends_with('1'),
            "{pattern}: the b element matches ({output})"
        );
        // Without the `x`, nothing matches, and the match of `b` has to rule out every way of
        // reaching it: a few questions per step and ancestor — nine levels and some twenty
        // ancestors — where trying every way afresh asked hundreds of thousands.
        let (output, at_twenty) = counting(Counted::Question, &stylesheet, &chain(20, false));
        assert_eq!(output, "0".repeat(21), "{pattern}");
        assert!(
            at_twenty <= 3 * 9 * 22 * 22,
            "{pattern}: {at_twenty} questions at depth 20"
        );
        // So twice the depth costs at most about four times as much.
        let (_, at_forty) = counting(Counted::Question, &stylesheet, &chain(40, false));
        assert!(
            at_forty <= 5 * at_twenty,
            "{pattern}: {at_twenty} questions at depth 20 and {at_forty} at depth 40"
        );
    }
}

#[test]
fn a_predicate_that_does_not_depend_on_the_position_is_evaluated_once_per_match() {
    let list = |count: usize| {
        let items: String = (0..count)
            .map(|index| format!(r#"<item k="{}"/>"#, index % 7))
            .collect();
        format!("<list>{items}</list>")
    };
    for (pattern, per_match) in [
        ("item[@k = 3]", 1),
        ("item[@k]", 1),
        ("item[not(x)]", 1),
        ("list/item[@k = 3][not(x)]", 2),
    ] {
        let stylesheet = matching_every_element(pattern);
        let (_, at_200) = counting(Counted::Predicate, &stylesheet, &list(200));
        let (_, at_400) = counting(Counted::Predicate, &stylesheet, &list(400));
        assert!(
            at_200 <= 200 * per_match && at_400 <= 400 * per_match,
            "{pattern}: {at_200} evaluations for 200 items and {at_400} for 400"
        );
    }
    // A positional predicate still counts every sibling, and a number written as a literal
    // stops counting where the position is passed.
    let (output, _) = counting(
        Counted::Predicate,
        &matching_every_element("item[@k = 3][2]"),
        &list(30),
    );
    assert_eq!(output, format!("0{}1{}", "0".repeat(10), "0".repeat(19)));
}

#[test]
fn a_whole_tree_selection_is_evaluated_once_per_tree() {
    let source = |count: usize| format!("<list>{}<x><y/></x></list>", "<item/>".repeat(count));
    for pattern in ["x/(/list)", "(/list/item | x)[1]", "list/(/list/x)"] {
        let stylesheet = matching_every_element(pattern);
        let (_, at_100) = counting(Counted::Evaluation, &stylesheet, &source(100));
        let (_, at_200) = counting(Counted::Evaluation, &stylesheet, &source(200));
        assert!(
            at_100 == 1 && at_200 == 1,
            "{pattern}: {at_100} evaluations for 100 items and {at_200} for 200"
        );
    }
}

/// `(/list/item | x)[1]` matched against the first item and the list element of a list of `n`
/// items: the alternative is evaluated over the whole tree once, from the one node that stands
/// for every node without an `x` child — not from each of the `n + 2` nodes, which read the `n`
/// items each time. So are `[last()]` and each of the two compared with `position()`. Where every item has an `x` child, what `/list/item` selects
/// is still read twice only: from the root, and once for all the items.
#[test]
fn a_whole_tree_selection_is_evaluated_from_the_nodes_its_steps_start_from() {
    let applied = |pattern: &str| {
        format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                 <xsl:output method="text"/>
                 <xsl:template match="/"><xsl:apply-templates select="/list/item[1], /list" mode="m"/></xsl:template>
                 <xsl:template match="{pattern}" mode="m" priority="5">1</xsl:template>
                 <xsl:template match="node()" mode="m" priority="-5">0</xsl:template>
               </xsl:stylesheet>"#
        )
    };
    let list = |count: usize, item: &str| format!("<list>{}</list>", item.repeat(count));
    for (pattern, expected) in [
        ("(/list/item | x)[1]", "10"),
        ("(/list/item | x)[last()]", "00"),
        ("(/list/item | x)[position() = 1]", "10"),
        ("(/list/item | x)[last() eq position()]", "00"),
    ] {
        let stylesheet = applied(pattern);
        let (output, at_200) = counting(Counted::Start, &stylesheet, &list(200, "<item/>"));
        assert_eq!(output, expected, "{pattern}");
        let (_, at_400) = counting(Counted::Start, &stylesheet, &list(400, "<item/>"));
        assert!(
            at_200 == 1 && at_400 == 1,
            "{pattern}: evaluated from {at_200} nodes of 200 items and {at_400} of 400"
        );
        let (_, everywhere) =
            counting(Counted::Start, &stylesheet, &list(200, "<item><x/></item>"));
        assert_eq!(everywhere, 2, "{pattern}");
    }
}

/// How many parenthesized steps writing the equivalent expression of `pattern` takes in a
/// stylesheet of `version`, and how long the expression is — on a thread of its own, with the room
/// an unoptimized build needs for a deeply nested pattern.
fn writing(pattern: &str, version: XsltVersion) -> (usize, usize) {
    let pattern = pattern.to_owned();
    let stack = if cfg!(debug_assertions) {
        64 << 20
    } else {
        8 << 20
    };
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            COUNTS.with(|counts| counts.set([0; 5]));
            let env = StaticEnv::new(version);
            let written = super::equivalent::equivalent(&pattern, &env)
                .expect("the pattern is written")
                .expect("the pattern has the shape of the grammar");
            let count = COUNTS.with(|counts| {
                counts
                    .get()
                    .get(Counted::Writing as usize)
                    .copied()
                    .unwrap_or(0)
            });
            (count, written.text.text.len())
        })
        .expect("the thread starts")
        .join()
        .expect("the pattern is written without panicking")
}

/// `k` parenthesized steps with predicates, each after `/` inside the one before, or each the
/// first step of the one before: each is written a bounded number of times, so twice as many
/// levels take at most about twice as many writings. Written afresh for each world, the first
/// shape took three writings per level, `3^k` in all, and its text doubled per level. The text
/// grows no faster than the square of `k` — a step after `/` from a node with a parent is written
/// for the world below alone, and the shorter text it then is repeats once per level — and the
/// whole pattern still compiles.
#[test]
fn nested_parenthesized_steps_are_written_a_bounded_number_of_times() {
    let after_slash = |levels: usize| {
        let mut pattern = "(a)[1]".to_owned();
        for _ in 1..levels {
            pattern = format!("(x/{pattern})[1]");
        }
        format!("x/{pattern}")
    };
    let first = |levels: usize| {
        let mut pattern = "(a | b)[1]".to_owned();
        for _ in 1..levels {
            pattern = format!("({pattern} | c)[1]");
        }
        format!("{pattern} | c")
    };
    let stylesheet = |version: &str, pattern: &str| {
        format!(
            r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                 <xsl:template match="{pattern}">1</xsl:template>
               </xsl:stylesheet>"#
        )
    };
    for (version, number) in [(XsltVersion::V30, "3.0"), (XsltVersion::V10, "1.0")] {
        for shape in [after_slash, first] {
            let (at_12, long_12) = writing(&shape(12), version);
            assert!(
                at_12 <= 4 * 12 && long_12 <= 4_000,
                "{number} {}: {at_12} writings and {long_12} characters at 12 levels",
                shape(2)
            );
            let (at_24, long_24) = writing(&shape(24), version);
            assert!(
                at_24 <= 2 * at_12 + 8,
                "{number} {}: {at_12} writings at 12 levels and {at_24} at 24",
                shape(2)
            );
            assert!(
                long_24 <= 4 * long_12,
                "{number} {}: {long_12} characters at 12 levels and {long_24} at 24",
                shape(2)
            );
            assert!(compiling(Counted::Writing, &stylesheet(number, &shape(24))) <= at_24);
        }
    }
}

/// A predicate that counts positions looks at each sibling once over all the matches of a
/// transformation, where every match used to look at the siblings before the node, or at all of
/// them: twice as many siblings cost twice as many evaluations.
#[test]
fn a_predicate_that_counts_positions_looks_at_each_sibling_once() {
    let list = |count: usize| format!("<list>{}</list>", "<item k=\"2\"/>".repeat(count));
    for (pattern, evaluations, matched) in [
        // Each match tests its own node, and the search every other node once.
        ("item[@k = 2][3]", 2, 3),
        ("item[@k = 2][last()]", 2, 0),
        ("item[@k = 2][position() = 3]", 3, 3),
        ("item[position() > 0][@k = 2][3]", 5, 3),
    ] {
        let stylesheet = matching_every_element(pattern);
        for count in [200, 400] {
            let (output, evaluated) = counting(Counted::Predicate, &stylesheet, &list(count));
            let at = if matched == 0 { count } else { matched };
            // The first digit is that of the list element.
            let expected = format!("{}1{}", "0".repeat(at), "0".repeat(count - at));
            assert_eq!(output, expected, "{pattern}");
            assert!(
                evaluated <= evaluations * count,
                "{pattern}: {evaluated} evaluations for {count} items"
            );
        }
    }
}
