//! Pattern matching compared with the definition of
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics).
//!
//! Patterns are generated from the pattern grammar to a bounded depth over a small vocabulary:
//! every forward axis, written out or abbreviated; `/` and `//` before the first step and between
//! steps; name tests, wildcards and kind tests; predicates of every kind — positions written as
//! numbers and with `position()` and `last()`, values that are numbers and so compared with the
//! position (arithmetic, a call returning a number, a conditional, a variable holding one), and
//! values that are not (comparisons, paths, boolean expressions, strings, nested predicates, a
//! variable holding a boolean), one to three of them on a step; `|`, `union`, `intersect` and
//! `except`; parenthesized patterns, as a whole and as a step; paths rooted at a call; and
//! predicate patterns. Each pattern is written twice from one syntax tree — as the
//! pattern, and as its *equivalent expression* `EE` — and for every node of a handful of small
//! trees "the pattern matches the node" is compared with "the node is in `root(.)//(EE)`
//! evaluated with the node as the context item". A predicate pattern is compared with "the
//! expression it is, evaluated with a singleton focus on the item, is not empty", for atomic
//! items as well as nodes.
//!
//! The trees are a document; a document whose elements are in a default namespace, with a
//! comment and a processing instruction beside its element; a parentless element; and a
//! parentless attribute, namespace node, text node, comment and processing instruction.
//!
//! `EE` is the pattern as written, with the first step of every relative path widened to take in
//! a parentless node. For `child-or-top` that reads the definition as selecting a parentless
//! element *as well as* its children: read as selecting the element instead of them, it would
//! leave the children of a parentless element matching no pattern at all, against the stated
//! purpose of the adjustment — that `person` match every `person` element — and against its
//! reading of `para[1]`, "any para element that is the first para child of its parent, or a para
//! element that has no parent". The widened axes cannot be written in XPath, so a widened step is
//! written as the union of the `self` step the widened axis takes at a parentless node and the
//! step as written, each carrying the step's predicates. A predicate on a parenthesized step
//! counts the same way, the parentless node a sequence of its own: such a step is written twice,
//! once with the widened first steps of the paths it holds taking the parentless node and once
//! with them as written, and the two are united — so `(para)[1]` matches what `para[1]` does.
//!
//! Each alternative of a pattern — an operand of its top-level union, outer parentheses removed —
//! is compared on its own, as [§6.5](https://www.w3.org/TR/xslt-30/#default-priority) makes each
//! a template rule of its own: an error raised while one alternative is evaluated (`/` in a tree
//! whose root is not a document node) leaves the others to match. The predicates are chosen so
//! that they raise no error, which would let the outcome depend on which predicates an
//! implementation happens to evaluate.

use super::Pattern;
use crate::compile::{StaticEnv, XsltVersion};
use crate::tree::ResultBuilder;
use oxixml_infoset::{AtomicValue, ExpandedName, Item, NodeRef, Tree, XdmNode};
use oxixml_xpath::{CompiledXPath, DynamicContext};
use std::fmt::Write as _;

// --- the vocabulary -------------------------------------------------------------------------

/// The forward axes a step may write.
const AXES: &[&str] = &[
    "child",
    "descendant",
    "attribute",
    "self",
    "descendant-or-self",
    "namespace",
];

/// Name tests and wildcards for elements.
const ELEMENT_TESTS: &[&str] = &[
    "a",
    "b",
    "c",
    "r",
    "p:a",
    "*",
    "p:*",
    "*:a",
    "*:b",
    "Q{urn:d}a",
    "Q{}b",
];

/// Name tests and wildcards for attributes.
const ATTRIBUTE_TESTS: &[&str] = &["k", "b", "id", "p:b", "*", "p:*", "*:b", "Q{urn:p}b"];

/// Name tests for namespace nodes, which are named by their prefix.
const NAMESPACE_TESTS: &[&str] = &["p", "xml", "*"];

/// Kind tests.
const KIND_TESTS: &[&str] = &[
    "node()",
    "text()",
    "comment()",
    "processing-instruction()",
    "processing-instruction(t)",
    "element()",
    "element(b)",
    "element(*)",
    "element(p:a)",
    "attribute()",
    "attribute(k)",
    "document-node()",
    "document-node(element(r))",
    "namespace-node()",
];

/// Predicates that count positions.
const POSITIONAL: &[&str] = &[
    "[1]",
    "[2]",
    "[3]",
    "[last()]",
    "[last() - 1]",
    "[position() = 2]",
    "[last() eq position()]",
    "[position() > 1]",
    "[position() < last()]",
    "[last() = 1]",
    "[last() > 1]",
];

/// Predicates that test the node, none of which raises an error on any node.
const BOOLEAN: &[&str] = &[
    "[@k]",
    "[@b]",
    "[b]",
    "[*]",
    "[not(*)]",
    "[text()]",
    "[. = '2']",
    "[self::b]",
    "[@k = '2']",
    "[ancestor::c]",
    "[preceding-sibling::*]",
    "[following-sibling::b]",
    "[count(*) > 1]",
    "[parent::a]",
    "[..]",
    "[name() = 'b']",
    "[.//b]",
    "[*/b]",
    "[b/text()]",
];

/// Predicates whose value is a number, which is compared with the position, none of which raises
/// an error on any node.
const NUMERIC: &[&str] = &[
    "[1 + 1]",
    "[count(*)]",
    "[count(preceding-sibling::*) + 1]",
    "[string-length(name())]",
    "[number(@k)]",
    "[@k + 0]",
    "[$two]",
    "[if (@k) then 1 else 2]",
    "[(2, 1)[1]]",
    "[last() - count(following-sibling::*)]",
    // On the right of `!` the context item is an item of the left-hand side, here a number.
    "[2 ! .]",
    "[1 ! .]",
    "[$two ! .]",
    "[(count(preceding-sibling::*) + 1) ! .]",
    "[2 ! (if (true()) then . else ())]",
    "[2 ! .[. = 2]]",
    "[(2 ! .)]",
    "[$two ! (for $i in 1 return .)]",
    "[2 ! . ! .]",
    "[(@k, 2)[2] ! .]",
];

/// Predicates whose value is not a number and depends on the node alone, none of which raises an
/// error on any node.
const NOT_NUMERIC: &[&str] = &[
    "[@k = 2]",
    "[@k != 2]",
    "[@k < 3]",
    "[@k = $two]",
    "[count(*) = 2]",
    "[string-length(.) > 1]",
    "[name() = ('a', 'b')]",
    "[@k and b]",
    "[@k or not(*)]",
    "[not(@k = 2)]",
    "[boolean(b)]",
    "[true()]",
    "[false()]",
    "[$yes]",
    "[exists(@k)]",
    "[empty(*)]",
    "[b/@k]",
    "[*/*]",
    "[ancestor::a/@id]",
    "[b[2]]",
    "[b[@k = 2]]",
    "[*[last()]/@k]",
    "[b[1][@k]]",
    "[b[. = '2'][1]]",
    "[*[position() = 2]]",
    "[string(@k)]",
    "[name()]",
    "[. instance of element()]",
    "[some $x in * satisfies $x/@k]",
    "[let $n := name() return $n = 'b']",
    // In the predicate's own focus the context item is the node.
    "[(@k ! .) = 2]",
    "[. ! @k]",
    "[@k ! string(.)]",
    "[(* ! name()) = 'b']",
    "[2 ! (some $x in . satisfies $x = 2)]",
];

/// Predicates of a predicate pattern, which also sees atomic items.
const ITEM_PREDICATES: &[&str] = &[
    "[1]",
    "[2]",
    "[last()]",
    "[last() = 1]",
    "[position() = 1]",
    "[position() = 2]",
    "[. instance of xs:integer]",
    "[. instance of element()]",
    "[string(.) = '2']",
    "[self::b]",
    "[b]",
];

// --- the syntax tree --------------------------------------------------------------------------

/// How a step names its axis.
#[derive(Debug, Clone, Copy)]
enum AxisSpec {
    /// No axis: the abbreviated syntax picks one from the node test.
    Implicit,
    /// `@`.
    At,
    /// `axis::`.
    Written(&'static str),
}

#[derive(Debug)]
struct Step {
    axis: AxisSpec,
    test: &'static str,
    predicates: Vec<&'static str>,
}

#[derive(Debug)]
enum StepExpr {
    Axis(Step),
    Parenthesized(Box<Union>, Vec<&'static str>),
}

#[derive(Debug)]
struct Relative {
    first: StepExpr,
    /// Each later step with the `/` or `//` before it.
    rest: Vec<(&'static str, StepExpr)>,
}

#[derive(Debug)]
enum PathExpr {
    /// A lone `/`.
    Slash,
    /// `/` or `//` followed by a relative path.
    Rooted(&'static str, Relative),
    /// `root()` with predicates, optionally followed by `/` or `//` and a relative path.
    Call(Vec<&'static str>, Option<(&'static str, Relative)>),
    Relative(Relative),
}

#[derive(Debug)]
struct IntersectExcept {
    first: PathExpr,
    /// Each later operand with the operator before it.
    rest: Vec<(&'static str, PathExpr)>,
}

#[derive(Debug)]
struct Union {
    operands: Vec<IntersectExcept>,
    /// The operator before each operand after the first: `|` or `union`.
    separators: Vec<&'static str>,
}

#[derive(Debug)]
enum Generated {
    /// `.` followed by predicates.
    Predicate(Vec<&'static str>),
    Selection(Union),
}

// --- writing a pattern and its equivalent expression ------------------------------------------

/// The axis a step takes, by the rules of the abbreviated syntax when it names none.
fn effective_axis(step: &Step) -> &'static str {
    match step.axis {
        AxisSpec::Written(axis) => axis,
        AxisSpec::At => "attribute",
        AxisSpec::Implicit if step.test.starts_with("attribute(") => "attribute",
        AxisSpec::Implicit if step.test == "namespace-node()" => "namespace",
        AxisSpec::Implicit => "child",
    }
}

fn write_step(step: &Step, out: &mut String) {
    match step.axis {
        AxisSpec::Implicit => {}
        AxisSpec::At => out.push('@'),
        AxisSpec::Written(axis) => {
            out.push_str(axis);
            out.push_str("::");
        }
    }
    out.push_str(step.test);
    out.push_str(&step.predicates.concat());
}

/// The predicate that tests a parentless attribute or namespace node, the context node of a
/// widened `attribute` or `namespace` step, against the step's node test, whose principal node
/// kind is the node's own.
fn self_filter(test: &str) -> String {
    let name =
        |local: &str, uri: &str| format!("[local-name() = '{local}'][namespace-uri() = '{uri}']");
    if test.contains('(') {
        return format!("[self::{test}]");
    }
    if test == "*" {
        return String::new();
    }
    if let Some(local) = test.strip_prefix("*:") {
        return format!("[local-name() = '{local}']");
    }
    if let Some(rest) = test.strip_prefix("Q{")
        && let Some((uri, local)) = rest.split_once('}')
    {
        return if local == "*" {
            format!("[namespace-uri() = '{uri}']")
        } else {
            name(local, uri)
        };
    }
    if let Some(prefix) = test.strip_suffix(":*") {
        return format!("[namespace-uri() = '{}']", namespace_of(prefix));
    }
    match test.split_once(':') {
        Some((prefix, local)) => name(local, namespace_of(prefix)),
        None => name(test, ""),
    }
}

/// The namespace a prefix of the vocabulary is bound to.
fn namespace_of(prefix: &str) -> &'static str {
    match prefix {
        "p" => "urn:p",
        _ => "urn:unbound",
    }
}

/// How a syntax tree is written: as the pattern, or as its equivalent expression with the widened
/// first steps taking both the parentless node and what is below the context node, or one of
/// the two alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writing {
    Pattern,
    Both,
    /// The `self` step a widened axis takes at a parentless node.
    Top,
    /// The step as written.
    Below,
}

/// Writes the first step of a relative path as its equivalent expression has it.
fn write_widened(step: &Step, out: &mut String, writing: Writing) {
    let test = step.test;
    let predicates = step.predicates.concat();
    let axis = effective_axis(step);
    let document_test = test.starts_with("document-node(");
    if matches!(step.axis, AxisSpec::Implicit) && document_test {
        let _ = write!(out, "self::{test}{predicates}");
        return;
    }
    let top = if axis == "child" && !document_test {
        format!(
            "self::{test}[not(parent::node())][self::* or self::text() or self::comment() or \
             self::processing-instruction()]{predicates}"
        )
    } else if axis == "attribute" || axis == "namespace" {
        let kind = if axis == "attribute" {
            "attribute()"
        } else {
            "namespace-node()"
        };
        let filter = self_filter(test);
        format!("self::{kind}[not(parent::node())]{filter}{predicates}")
    } else {
        write_step(step, out);
        return;
    };
    let below = format!("{axis}::{test}{predicates}");
    match writing {
        Writing::Top => out.push_str(&top),
        Writing::Below => out.push_str(&below),
        Writing::Pattern | Writing::Both => {
            let _ = write!(out, "({top} | {below})");
        }
    }
}

/// Writes a step; `later` says it follows another step, so that the paths a parenthesized step
/// holds start from a node that step selected, and their widened steps take both. `contributing`
/// says whether the paths of a parenthesized first step add their nodes to the sequence the top
/// world is ([`write_path`]).
fn write_step_expr(
    step: &StepExpr,
    out: &mut String,
    writing: Writing,
    widen: bool,
    later: bool,
    contributing: bool,
) {
    match step {
        StepExpr::Axis(step) if widen => write_widened(step, out, writing),
        StepExpr::Axis(step) => write_step(step, out),
        StepExpr::Parenthesized(union, predicates) => {
            let inside = match writing {
                Writing::Pattern => Writing::Pattern,
                _ if later => Writing::Both,
                other => other,
            };
            let predicates = predicates.concat();
            // With predicates, the parentless node is a sequence of its own: the step is
            // written once in each world.
            if inside == Writing::Both && !predicates.is_empty() {
                let mut top = String::new();
                write_union(union, &mut top, Writing::Top, true);
                let mut below = String::new();
                write_union(union, &mut below, Writing::Below, true);
                if top != below {
                    let _ = write!(out, "(({top}){predicates} | ({below}){predicates})");
                    return;
                }
            }
            out.push('(');
            write_union(union, out, inside, contributing || later);
            out.push(')');
            out.push_str(&predicates);
        }
    }
}

fn write_relative(
    relative: &Relative,
    out: &mut String,
    writing: Writing,
    widen: bool,
    contributing: bool,
) {
    let first = if widen || writing == Writing::Pattern {
        writing
    } else {
        Writing::Both
    };
    write_step_expr(&relative.first, out, first, widen, false, contributing);
    let rest = if writing == Writing::Pattern {
        Writing::Pattern
    } else {
        Writing::Both
    };
    for (connector, step) in &relative.rest {
        out.push_str(connector);
        write_step_expr(step, out, rest, false, true, true);
    }
}

/// Whether a path is relative and its first step takes a widened axis, or is a parenthesized
/// step: in the top world of a parenthesized step with predicates, only such a path can select
/// the parentless node itself; any other selects nodes below it or elsewhere, which belong to
/// the world below.
fn starts_widened(path: &PathExpr) -> bool {
    match path {
        PathExpr::Relative(Relative {
            first: StepExpr::Parenthesized(..),
            ..
        }) => true,
        PathExpr::Relative(Relative {
            first: StepExpr::Axis(step),
            ..
        }) => match effective_axis(step) {
            "child" => !step.test.starts_with("document-node("),
            "attribute" | "namespace" => true,
            _ => false,
        },
        _ => false,
    }
}

/// Writes a path; `keyword_follows` says whether `union`, `intersect` or `except` comes next,
/// which would continue a lone `/` as a path, so the slash is written in parentheses then.
/// `contributing` says whether the path adds its nodes to what its parenthesized step selects,
/// rather than standing on the right of `intersect` or `except`: in the top world such a path
/// selects nothing unless its first step is widened.
fn write_path(
    path: &PathExpr,
    out: &mut String,
    writing: Writing,
    keyword_follows: bool,
    contributing: bool,
) {
    if writing == Writing::Top && contributing && !starts_widened(path) {
        out.push_str("self::node()[false()]");
        return;
    }
    match path {
        PathExpr::Slash if keyword_follows => out.push_str("(/)"),
        PathExpr::Slash => out.push('/'),
        PathExpr::Rooted(connector, relative) => {
            out.push_str(connector);
            write_relative(relative, out, writing, false, true);
        }
        PathExpr::Call(predicates, rest) => {
            out.push_str("root()");
            out.push_str(&predicates.concat());
            if let Some((connector, relative)) = rest {
                out.push_str(connector);
                write_relative(relative, out, writing, false, true);
            }
        }
        // The first step of a relative path is widened in the equivalent expression only.
        PathExpr::Relative(relative) => {
            write_relative(
                relative,
                out,
                writing,
                writing != Writing::Pattern,
                contributing,
            );
        }
    }
}

fn write_intersect_except(
    operand: &IntersectExcept,
    out: &mut String,
    writing: Writing,
    keyword_follows: bool,
    contributing: bool,
) {
    let mut paths = std::iter::once(&operand.first)
        .chain(operand.rest.iter().map(|(_, path)| path))
        .peekable();
    let mut operators = operand.rest.iter().map(|(operator, _)| *operator);
    let mut first = true;
    while let Some(path) = paths.next() {
        let last = paths.peek().is_none();
        // The right-hand side of `intersect` or `except` takes nodes away or keeps some; it
        // adds none.
        write_path(
            path,
            out,
            writing,
            !last || keyword_follows,
            contributing && first,
        );
        first = false;
        if let Some(operator) = operators.next() {
            let _ = write!(out, " {operator} ");
        }
    }
}

fn write_union(union: &Union, out: &mut String, writing: Writing, contributing: bool) {
    for (index, operand) in union.operands.iter().enumerate() {
        if let Some(separator) = index.checked_sub(1).and_then(|at| union.separators.get(at)) {
            let _ = write!(out, " {separator} ");
        }
        let keyword_follows = union
            .separators
            .get(index)
            .is_some_and(|next| *next == "union");
        write_intersect_except(operand, out, writing, keyword_follows, contributing);
    }
}

/// The alternatives of a pattern: the operands of its top-level union, with the parentheses
/// around a whole operand removed, recursively.
fn alternatives(union: &Union) -> Vec<&IntersectExcept> {
    let mut found = Vec::new();
    for operand in &union.operands {
        match operand {
            IntersectExcept {
                first:
                    PathExpr::Relative(Relative {
                        first: StepExpr::Parenthesized(inner, predicates),
                        rest,
                    }),
                rest: operators,
            } if predicates.is_empty() && rest.is_empty() && operators.is_empty() => {
                found.extend(alternatives(inner));
            }
            other => found.push(other),
        }
    }
    found
}

// --- generating patterns ----------------------------------------------------------------------

/// A deterministic source of choices (SplitMix64).
struct Choices(u64);

impl Choices {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound.max(1)).unwrap_or(1)).unwrap_or(0)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn pick(&mut self, items: &[&'static str]) -> &'static str {
        items
            .get(self.below(items.len()))
            .copied()
            .unwrap_or("node()")
    }
}

/// One predicate, of any kind.
fn predicate(choices: &mut Choices) -> &'static str {
    match choices.below(4) {
        0 => choices.pick(POSITIONAL),
        1 => choices.pick(BOOLEAN),
        2 => choices.pick(NUMERIC),
        _ => choices.pick(NOT_NUMERIC),
    }
}

fn predicates(choices: &mut Choices) -> Vec<&'static str> {
    let count = match choices.below(20) {
        0..=9 => 0,
        10..=15 => 1,
        16..=18 => 2,
        _ => 3,
    };
    (0..count).map(|_| predicate(choices)).collect()
}

fn axis_step(choices: &mut Choices) -> Step {
    let axis = match choices.below(20) {
        0..=6 => AxisSpec::Implicit,
        7..=8 => AxisSpec::At,
        _ => AxisSpec::Written(choices.pick(AXES)),
    };
    let principal = match axis {
        AxisSpec::At | AxisSpec::Written("attribute") => ATTRIBUTE_TESTS,
        AxisSpec::Written("namespace") => NAMESPACE_TESTS,
        _ => ELEMENT_TESTS,
    };
    // Mostly a test that suits the axis, sometimes any test at all.
    let test = match choices.below(10) {
        0..=5 => choices.pick(principal),
        6..=8 => choices.pick(KIND_TESTS),
        _ => {
            let any = [ELEMENT_TESTS, ATTRIBUTE_TESTS, NAMESPACE_TESTS, KIND_TESTS];
            let set = any
                .get(choices.below(any.len()))
                .copied()
                .unwrap_or(KIND_TESTS);
            choices.pick(set)
        }
    };
    Step {
        axis,
        test,
        predicates: predicates(choices),
    }
}

fn step_expr(choices: &mut Choices, depth: usize) -> StepExpr {
    if depth > 0 && choices.chance(8) {
        let inner = union(choices, depth - 1);
        let predicates = if choices.chance(30) {
            vec![predicate(choices)]
        } else {
            Vec::new()
        };
        return StepExpr::Parenthesized(Box::new(inner), predicates);
    }
    StepExpr::Axis(axis_step(choices))
}

fn connector(choices: &mut Choices) -> &'static str {
    if choices.chance(30) { "//" } else { "/" }
}

fn relative(choices: &mut Choices, depth: usize) -> Relative {
    let first = step_expr(choices, depth);
    let more = match choices.below(20) {
        0..=8 => 0,
        9..=15 => 1,
        16..=18 => 2,
        _ => 3,
    };
    let rest = (0..more)
        .map(|_| (connector(choices), step_expr(choices, depth)))
        .collect();
    Relative { first, rest }
}

fn path(choices: &mut Choices, depth: usize) -> PathExpr {
    match choices.below(100) {
        0..=59 => PathExpr::Relative(relative(choices, depth)),
        60..=62 => PathExpr::Slash,
        63..=75 => PathExpr::Rooted("/", relative(choices, depth)),
        76..=88 => PathExpr::Rooted("//", relative(choices, depth)),
        _ => {
            let predicates = if choices.chance(30) {
                vec![choices.pick(&["[self::document-node()]", "[*]", "[1]", "[2]"])]
            } else {
                Vec::new()
            };
            let rest = choices
                .chance(80)
                .then(|| (connector(choices), relative(choices, depth)));
            PathExpr::Call(predicates, rest)
        }
    }
}

fn intersect_except(choices: &mut Choices, depth: usize) -> IntersectExcept {
    let first = path(choices, depth);
    let more = match choices.below(100) {
        0..=84 => 0,
        85..=97 => 1,
        _ => 2,
    };
    let rest = (0..more)
        .map(|_| {
            let operator = if choices.chance(50) {
                "intersect"
            } else {
                "except"
            };
            (operator, path(choices, depth))
        })
        .collect();
    IntersectExcept { first, rest }
}

fn union(choices: &mut Choices, depth: usize) -> Union {
    let count = match choices.below(100) {
        0..=79 => 1,
        80..=96 => 2,
        _ => 3,
    };
    let operands = (0..count)
        .map(|_| intersect_except(choices, depth))
        .collect();
    let separators = (1..count)
        .map(|_| if choices.chance(70) { "|" } else { "union" })
        .collect();
    Union {
        operands,
        separators,
    }
}

fn generate(choices: &mut Choices) -> Generated {
    if choices.chance(8) {
        let count = choices.below(3);
        return Generated::Predicate((0..count).map(|_| choices.pick(ITEM_PREDICATES)).collect());
    }
    Generated::Selection(union(choices, 2))
}

/// Every single step — each way of naming an axis, each node test, each kind of predicate — as
/// the first, a middle and the last step of a path, after `/` and after `//`, and after a call.
///
/// `every_predicate` gives each step every one of a few predicate lists; otherwise each step
/// takes one of them in turn.
fn systematic(every_predicate: bool) -> Vec<Generated> {
    let tests: Vec<&'static str> = ELEMENT_TESTS
        .iter()
        .chain(ATTRIBUTE_TESTS)
        .chain(NAMESPACE_TESTS)
        .chain(KIND_TESTS)
        .copied()
        .collect();
    let mut axes = vec![AxisSpec::Implicit, AxisSpec::At];
    axes.extend(AXES.iter().map(|axis| AxisSpec::Written(axis)));
    let predicate_lists: [&[&'static str]; 12] = [
        &[],
        &["[1]"],
        &["[2]"],
        &["[last()]"],
        &["[b]"],
        &["[@k = 2]"],
        &["[not(*)]", "[1]"],
        &["[*]", "[last()]"],
        &["[$two]", "[@k]"],
        &["[count(*)]"],
        &["[2 ! .]"],
        &["[@k][1 ! .]"],
    ];
    let step = |axis: AxisSpec, test: &'static str, predicates: &[&'static str]| {
        StepExpr::Axis(Step {
            axis,
            test,
            predicates: predicates.to_vec(),
        })
    };
    let any = || {
        StepExpr::Axis(Step {
            axis: AxisSpec::Implicit,
            test: "*",
            predicates: Vec::new(),
        })
    };
    let node = || {
        StepExpr::Axis(Step {
            axis: AxisSpec::Written("descendant-or-self"),
            test: "node()",
            predicates: Vec::new(),
        })
    };
    let mut generated = Vec::new();
    let mut turn = 0_usize;
    for &axis in &axes {
        for &test in &tests {
            turn += 1;
            let chosen = predicate_lists
                .iter()
                .enumerate()
                .filter(|(index, _)| every_predicate || *index == turn % predicate_lists.len())
                .map(|(_, predicates)| *predicates);
            for predicates in chosen {
                let single =
                    |first: StepExpr, rest: Vec<(&'static str, StepExpr)>| Relative { first, rest };
                let shapes = [
                    PathExpr::Relative(single(step(axis, test, predicates), Vec::new())),
                    PathExpr::Rooted("/", single(step(axis, test, predicates), Vec::new())),
                    PathExpr::Rooted("//", single(step(axis, test, predicates), Vec::new())),
                    PathExpr::Relative(single(any(), vec![("/", step(axis, test, predicates))])),
                    PathExpr::Relative(single(any(), vec![("//", step(axis, test, predicates))])),
                    PathExpr::Relative(single(step(axis, test, predicates), vec![("/", node())])),
                    PathExpr::Relative(single(
                        node(),
                        vec![("/", step(axis, test, predicates)), ("//", node())],
                    )),
                    PathExpr::Call(
                        Vec::new(),
                        Some(("//", single(step(axis, test, predicates), Vec::new()))),
                    ),
                ];
                for shape in shapes {
                    generated.push(Generated::Selection(Union {
                        operands: vec![IntersectExcept {
                            first: shape,
                            rest: Vec::new(),
                        }],
                        separators: Vec::new(),
                    }));
                }
            }
        }
    }
    generated.extend(parenthesized_operands());
    generated
}

/// The paths a parenthesized step may hold: relative ones whose first step takes a widened axis
/// — `child`, `attribute` or `namespace`, written out or abbreviated — and relative ones whose
/// first step does not — `self`, `descendant`, `descendant-or-self`, `child::document-node()`,
/// or `document-node()`, which takes the `self` axis — and rooted ones.
fn operand(which: usize) -> PathExpr {
    let step = |axis: AxisSpec, test: &'static str| {
        StepExpr::Axis(Step {
            axis,
            test,
            predicates: Vec::new(),
        })
    };
    let relative = |first: StepExpr, rest: Vec<(&'static str, StepExpr)>| Relative { first, rest };
    let alone = |axis: AxisSpec, test: &'static str| {
        PathExpr::Relative(relative(step(axis, test), Vec::new()))
    };
    let below = |axis: &'static str, test: &'static str, then: &'static str| {
        PathExpr::Relative(relative(
            step(AxisSpec::Written(axis), test),
            vec![("/", step(AxisSpec::Implicit, then))],
        ))
    };
    match which {
        0 => alone(AxisSpec::Implicit, "b"),
        1 => alone(AxisSpec::Implicit, "*"),
        2 => alone(AxisSpec::At, "k"),
        3 => alone(AxisSpec::At, "*"),
        4 => alone(AxisSpec::Written("namespace"), "p"),
        5 => alone(AxisSpec::Written("child"), "a"),
        6 => below("self", "node()", "b"),
        7 => below("self", "*", "b"),
        8 => below("self", "a", "*"),
        9 => alone(AxisSpec::Written("descendant"), "b"),
        10 => alone(AxisSpec::Written("descendant-or-self"), "a"),
        11 => alone(AxisSpec::Written("self"), "node()"),
        12 => alone(AxisSpec::Implicit, "document-node()"),
        13 => alone(AxisSpec::Written("child"), "document-node()"),
        14 => PathExpr::Slash,
        15 => PathExpr::Rooted("//", relative(step(AxisSpec::Implicit, "b"), Vec::new())),
        _ => PathExpr::Call(
            Vec::new(),
            Some(("/", relative(step(AxisSpec::Implicit, "*"), Vec::new()))),
        ),
    }
}

/// How many paths [`operand`] has.
const OPERANDS: usize = 17;

/// Every pair of the paths a parenthesized step may hold ([`operand`]), joined by `|`, `except`
/// or `intersect`, in a parenthesized step with predicates — as the whole pattern, after a step,
/// and inside another parenthesized step with predicates. In the top world of such a step only a
/// path whose first step is widened can select the parentless node itself, and these are the
/// patterns where it matters what the others select there.
fn parenthesized_operands() -> Vec<Generated> {
    let predicate_lists: [&[&'static str]; 6] = [
        &["[1]"],
        &["[2]"],
        &["[last()]"],
        &["[2 = position()]"],
        &["[position() = last()]"],
        &["[position() > 1]", "[last() = 1]"],
    ];
    let one = |first: PathExpr| IntersectExcept {
        first,
        rest: Vec::new(),
    };
    let single = |operand: IntersectExcept| Union {
        operands: vec![operand],
        separators: Vec::new(),
    };
    let mut generated = Vec::new();
    for left in 0..OPERANDS {
        for right in 0..OPERANDS {
            for (turn, operator) in ["|", "except", "intersect"].into_iter().enumerate() {
                let predicates = predicate_lists
                    .get((left + right + turn) % predicate_lists.len())
                    .copied()
                    .unwrap_or(&[]);
                let held = || match operator {
                    "|" => Union {
                        operands: vec![one(operand(left)), one(operand(right))],
                        separators: vec!["|"],
                    },
                    _ => single(IntersectExcept {
                        first: operand(left),
                        rest: vec![(operator, operand(right))],
                    }),
                };
                let group = || StepExpr::Parenthesized(Box::new(held()), predicates.to_vec());
                let shapes = [
                    PathExpr::Relative(Relative {
                        first: group(),
                        rest: Vec::new(),
                    }),
                    PathExpr::Relative(Relative {
                        first: StepExpr::Axis(Step {
                            axis: AxisSpec::Implicit,
                            test: "*",
                            predicates: Vec::new(),
                        }),
                        rest: vec![("/", group())],
                    }),
                    PathExpr::Relative(Relative {
                        first: StepExpr::Parenthesized(
                            Box::new(Union {
                                operands: vec![
                                    one(PathExpr::Relative(Relative {
                                        first: group(),
                                        rest: Vec::new(),
                                    })),
                                    one(operand(0)),
                                ],
                                separators: vec!["|"],
                            }),
                            vec!["[last()]"],
                        ),
                        rest: Vec::new(),
                    }),
                ];
                for shape in shapes {
                    generated.push(Generated::Selection(single(one(shape))));
                }
            }
        }
    }
    generated
}

// --- the trees ----------------------------------------------------------------------------------

/// A document four and more levels deep, with repeated names, attributes, text, comments,
/// processing instructions and namespaces.
const DOCUMENT: &str = concat!(
    r#"<r xmlns:p="urn:p" a="1"><a id="i1" b="x"><b>1</b><b k="2">2</b><a>3<b/><!--c1--></a>"#,
    r#"<?t x?></a><c><p:a p:b="q" b="z"><a><b><a><b>deep</b><b/></a></b></a></p:a></c>"#,
    r#"tail<?t y?><!--c2--><b k="3"/></r>"#
);

/// A document whose elements are in a default namespace, with a comment and a processing
/// instruction beside its element.
const DEFAULT_NAMESPACE: &str =
    r#"<!--top--><?t z?><a xmlns="urn:d"><b/><a b="1"><b/><b/></a></a>"#;

fn name(local: &str) -> ExpandedName {
    ExpandedName::new(None::<&str>, local)
}

/// A parentless element with content, a parentless element alone, and a parentless attribute,
/// namespace node, text node, comment and processing instruction.
fn parentless() -> crate::error::XsltResult<Vec<NodeRef>> {
    let mut builder = ResultBuilder::for_sequence();
    builder.start_element(name("a"), None)?;
    builder.attribute(name("k"), None, "1")?;
    builder.start_element(name("b"), None)?;
    builder.text("t", false)?;
    builder.end_element()?;
    builder.start_element(name("a"), None)?;
    builder.start_element(name("b"), None)?;
    builder.end_element()?;
    builder.start_element(name("b"), None)?;
    builder.attribute(name("k"), None, "2")?;
    builder.end_element()?;
    builder.end_element()?;
    builder.comment("c")?;
    builder.end_element()?;
    builder.start_element(name("b"), None)?;
    builder.end_element()?;
    builder.detached_attribute(name("b"), None, "v")?;
    builder.detached_attribute(
        ExpandedName::new(Some("urn:p"), "b"),
        Some("p".to_owned()),
        "w",
    )?;
    builder.detached_namespace(Some("p".to_owned()), "urn:p")?;
    builder.text("t", false)?;
    builder.comment("c")?;
    builder.processing_instruction("t", "x")?;
    let (tree, roots) = builder.build()?;
    Ok(roots
        .iter()
        .filter_map(|index| tree.node_at(*index))
        .collect())
}

/// Every node of the tree under `root`, namespace and attribute nodes included.
fn all_nodes(root: &NodeRef) -> Vec<NodeRef> {
    let mut nodes = Vec::new();
    let mut pending = vec![root.clone()];
    while let Some(node) = pending.pop() {
        nodes.extend(node.namespaces());
        nodes.extend(node.attributes());
        let mut children = node.children();
        children.reverse();
        pending.extend(children);
        nodes.push(node);
    }
    nodes
}

struct Corpus {
    env: StaticEnv,
    context: DynamicContext,
    /// The root of each tree, with every node of the tree.
    trees: Vec<(NodeRef, Vec<NodeRef>)>,
    atomics: Vec<Item>,
    describe: CompiledXPath,
    /// Holds the parsed documents for as long as their nodes are used.
    _documents: Vec<Tree>,
}

impl Corpus {
    fn new() -> crate::error::XsltResult<Self> {
        let mut env = StaticEnv::new(XsltVersion::V30);
        env.declare_namespaces([
            (Some("p"), "urn:p"),
            (Some("xs"), "http://www.w3.org/2001/XMLSchema"),
        ]);
        let context = DynamicContext::new(env.xpath_context())
            .with_variable("two", AtomicValue::integer(2_i64))
            .with_variable("yes", AtomicValue::boolean(true));
        let mut documents = Vec::new();
        let mut roots = Vec::new();
        for text in [DOCUMENT, DEFAULT_NAMESPACE] {
            let tree = Tree::parse_str(text).map_err(|error| {
                crate::error::XsltError::dynamic("XTDE0000", error.message().to_owned())
            })?;
            roots.push(tree.root());
            documents.push(tree);
        }
        roots.extend(parentless()?);
        let trees = roots
            .into_iter()
            .map(|root| {
                let nodes = all_nodes(&root);
                (root, nodes)
            })
            .collect();
        let atomics = env
            .compile_expression("1, 2, 'b'")?
            .evaluate_in(&context)
            .map_err(|error| crate::error::XsltError::dynamic("XTDE0000", error.to_string()))?
            .into_items();
        let describe = env.compile_expression("path(.)")?;
        Ok(Self {
            env,
            context,
            trees,
            atomics,
            describe,
            _documents: documents,
        })
    }

    fn describe(&self, node: &NodeRef) -> String {
        let focus = self.context.clone().with_context_item(node.clone());
        let path = self
            .describe
            .evaluate_to_string_in(&focus)
            .unwrap_or_else(|_| "?".to_owned());
        format!("{path} ({:?})", node.node_kind())
    }
}

// --- comparing --------------------------------------------------------------------------------

/// What one comparison found.
#[derive(Default)]
struct Tally {
    patterns: usize,
    comparisons: usize,
    /// Comparisons in which the definition has the node or item match.
    matching: usize,
    /// Patterns with at least one node or item on which matching and the definition disagree.
    disagreeing_patterns: usize,
    disagreements: Vec<String>,
}

/// One alternative of a pattern, as the definition evaluates it.
enum Oracle {
    /// `root(.)//(EE)`.
    Selection(CompiledXPath),
    /// The predicate pattern as an expression.
    Predicate(CompiledXPath),
}

fn oracles(generated: &Generated, env: &StaticEnv) -> Result<Vec<Oracle>, String> {
    let compile = |text: String| {
        env.compile_expression(&text)
            .map_err(|error| format!("the definition `{text}` does not compile: {error}"))
    };
    match generated {
        Generated::Predicate(predicates) => Ok(vec![Oracle::Predicate(compile(format!(
            ".{}",
            predicates.concat()
        ))?)]),
        Generated::Selection(union) => alternatives(union)
            .into_iter()
            .map(|alternative| {
                let mut text = String::new();
                write_intersect_except(alternative, &mut text, Writing::Both, false, true);
                compile(format!("root(.)//({text})")).map(Oracle::Selection)
            })
            .collect(),
    }
}

fn pattern_text(generated: &Generated) -> String {
    match generated {
        Generated::Predicate(predicates) => format!(".{}", predicates.concat()),
        Generated::Selection(union) => {
            let mut text = String::new();
            write_union(union, &mut text, Writing::Pattern, true);
            text
        }
    }
}

fn equivalent_text(generated: &Generated) -> String {
    match generated {
        Generated::Predicate(predicates) => format!(".{}", predicates.concat()),
        Generated::Selection(union) => {
            let mut text = String::new();
            write_union(union, &mut text, Writing::Both, true);
            text
        }
    }
}

/// Compares the matcher with the definition for one pattern, on every node and atomic item.
fn compare(generated: &Generated, corpus: &Corpus, tally: &mut Tally) {
    tally.patterns += 1;
    let source = pattern_text(generated);
    let mut found = Vec::new();
    let pattern = match Pattern::compile(&source, &corpus.env) {
        Ok(pattern) => pattern,
        Err(error) => {
            found.push(format!("`{source}` is rejected: {error}"));
            tally.disagreeing_patterns += 1;
            tally.disagreements.extend(found);
            return;
        }
    };
    let oracles = match oracles(generated, &corpus.env) {
        Ok(oracles) => oracles,
        Err(message) => {
            tally.disagreeing_patterns += 1;
            tally.disagreements.push(message);
            return;
        }
    };
    let holds = |oracle: &CompiledXPath, item: Item| {
        let focus = corpus.context.clone().with_context_item(item);
        oracle
            .evaluate_in(&focus)
            .is_ok_and(|selected| !selected.into_items().is_empty())
    };
    for (root, nodes) in &corpus.trees {
        let focus = corpus.context.clone().with_context_item(root.clone());
        let mut selected = Vec::new();
        for oracle in &oracles {
            if let Oracle::Selection(expression) = oracle {
                selected.extend(expression.evaluate_to_nodes_in(&focus).unwrap_or_default());
            }
        }
        for node in nodes {
            tally.comparisons += 1;
            let expected = selected.contains(node)
                || oracles.iter().any(|oracle| match oracle {
                    Oracle::Predicate(expression) => holds(expression, Item::Node(node.clone())),
                    Oracle::Selection(_) => false,
                });
            tally.matching += usize::from(expected);
            let actual = pattern.matches(node, &corpus.context);
            if actual.as_ref().ok() != Some(&expected) {
                found.push(format!(
                    "`{source}` at {}: matched {actual:?}, the definition says {expected}",
                    corpus.describe(node)
                ));
            }
        }
    }
    for item in &corpus.atomics {
        tally.comparisons += 1;
        let expected = oracles.iter().any(|oracle| match oracle {
            Oracle::Predicate(expression) => holds(expression, item.clone()),
            Oracle::Selection(_) => false,
        });
        tally.matching += usize::from(expected);
        let actual = pattern.matches_item(item, &corpus.context);
        if actual.as_ref().ok() != Some(&expected) {
            found.push(format!(
                "`{source}` at the atomic item {item:?}: matched {actual:?}, the definition says \
                 {expected}"
            ));
        }
    }
    if !found.is_empty() {
        tally.disagreeing_patterns += 1;
        let equivalent = equivalent_text(generated);
        tally.disagreements.extend(
            found
                .into_iter()
                .map(|line| format!("{line}; EE = {equivalent}")),
        );
    }
}

/// Runs the systematic patterns and `count` generated ones from `seed`, and fails with the first
/// disagreements when there are any.
fn sweep(seed: u64, count: usize, every_predicate: bool) -> Result<Tally, String> {
    let corpus = Corpus::new().map_err(|error| error.to_string())?;
    let mut tally = Tally::default();
    for generated in systematic(every_predicate) {
        compare(&generated, &corpus, &mut tally);
    }
    let mut choices = Choices(seed);
    for _ in 0..count {
        let generated = generate(&mut choices);
        compare(&generated, &corpus, &mut tally);
    }
    if tally.disagreements.is_empty() {
        return Ok(tally);
    }
    let shown: Vec<&String> = tally.disagreements.iter().take(40).collect();
    Err(format!(
        "{} of {} patterns disagree with the definition ({} disagreements in {} comparisons); \
         the first of them:\n{}",
        tally.disagreeing_patterns,
        tally.patterns,
        tally.disagreements.len(),
        tally.comparisons,
        shown
            .iter()
            .map(|line| line.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

#[test]
fn matching_agrees_with_the_equivalent_expression() {
    match sweep(0x5EED_0001, 1500, false) {
        Ok(tally) => assert!(tally.patterns > 3000, "{} patterns", tally.patterns),
        Err(message) => panic!("{message}"),
    }
}

/// The same comparison over many more generated patterns, run on demand:
/// `OXIXML_PATTERN_SWEEP=<count> cargo test -p oxixml-xslt --release -- --ignored large_sweep`.
#[test]
#[ignore = "a long run, made on demand"]
fn large_sweep() {
    let count = std::env::var("OXIXML_PATTERN_SWEEP")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(100_000);
    match sweep(0x5EED_0002, count, true) {
        Ok(tally) => println!(
            "{} patterns, {} comparisons of which {} match, no disagreement",
            tally.patterns, tally.comparisons, tally.matching
        ),
        Err(message) => panic!("{message}"),
    }
}
