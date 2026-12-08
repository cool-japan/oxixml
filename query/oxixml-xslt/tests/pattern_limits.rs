//! Patterns too long or too deeply nested for a recursive walk: none of them may abort the
//! process.
//!
//! A pattern is matched step by step, right to left, and its grammar is checked by recursive
//! descent. A chain of thousands of steps, a document thousands of levels deep, and thousands of
//! nested parentheses therefore used to overflow the native stack of an ordinary thread, which
//! aborts the process rather than raising anything a caller could catch. The matcher now walks
//! with a stack of its own; parentheses that hold nothing but another pair, or nothing but the
//! step a path starts with, are taken out before the grammar is checked, whatever their depth;
//! and parenthesized
//! patterns that do mean something may nest as deeply as an XPath expression may — 64 levels —
//! and are `XTSE0340` beyond that, as a deeper expression is `XPST0003`.
//!
//! Every case runs on a thread of 2 MiB, and declares that stack to the engine — except, in an
//! unoptimized build, the cases that come near the ceiling on nesting: such a build spends tens
//! of kilobytes of stack per level of an expression, which the XPath parser's own tests make
//! room for in the same way.

use oxixml_infoset::Tree;
use oxixml_xslt::{Parameters, Stylesheet, XsltError};

/// The thread the cases run on, and the stack declared to the engine.
const STACK: usize = 2 << 20;

/// The thread the cases near the ceiling on nesting run on: [`STACK`], unless the build is
/// unoptimized.
fn room() -> usize {
    if cfg!(debug_assertions) {
        64 << 20
    } else {
        STACK
    }
}

/// The `1` or `0` each element of `source` gets from a rule matching `pattern`, or the error
/// code — computed on a thread of [`STACK`] bytes.
fn matched(pattern: &str, source: &str) -> String {
    matched_on(STACK, pattern, source)
}

/// [`matched`], on a thread of `stack` bytes.
fn matched_on(stack: usize, pattern: &str, source: &str) -> String {
    let stylesheet = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:output method="text"/>
             <xsl:template match="/"><xsl:apply-templates select="//*" mode="m"/></xsl:template>
             <xsl:template match="{pattern}" mode="m" priority="5">1</xsl:template>
             <xsl:template match="node()" mode="m" priority="-5">0</xsl:template>
           </xsl:stylesheet>"#
    );
    let source = source.to_owned();
    let worker = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let run = || -> Result<String, XsltError> {
                let compiled = Stylesheet::compile_str(&stylesheet)?;
                let tree = Tree::parse_str(&source)
                    .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
                let parameters = Parameters::new().with_stack_size(stack);
                Ok(compiled
                    .transform_with(&tree.root(), &parameters)?
                    .into_string())
            };
            match run() {
                Ok(output) => output,
                Err(error) => error.code().unwrap_or("no code").to_owned(),
            }
        })
        .expect("the thread starts");
    worker.join().expect("the thread finishes")
}

#[test]
fn a_chain_of_thousands_of_steps_is_matched() {
    for step in ["/self::a", "/descendant-or-self::a", "/self::node()"] {
        let pattern = format!("a{}", step.repeat(3000));
        assert_eq!(matched(&pattern, "<a/>"), "1", "{step}");
    }
    // One that fails at the end of the chain is ruled out as plainly.
    assert_eq!(
        matched(&format!("b{}", "/self::a".repeat(3000)), "<a/>"),
        "0"
    );
}

#[test]
fn a_path_of_thousands_of_steps_matches_in_a_document_as_deep() {
    let depth = 2000;
    let source = format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
    let pattern = vec!["a"; depth].join("/");
    let output = matched(&pattern, &source);
    assert_eq!(output, format!("{}1", "0".repeat(depth - 1)));
    // And with `//` between the steps, which can reach each node in many ways.
    let pattern = vec!["a"; 40].join("//");
    let output = matched(&pattern, &source);
    assert_eq!(
        output,
        format!("{}{}", "0".repeat(39), "1".repeat(depth - 39))
    );
}

#[test]
fn parentheses_that_mean_nothing_may_nest_as_deeply_as_they_like() {
    let around = |inner: &str| format!("{}{inner}{}", "(".repeat(20_000), ")".repeat(20_000));
    let source = "<r><a/><a/><x/></r>";
    for (pattern, expected) in [
        (around("a"), "0110"),
        (format!("x | {}", around("a")), "0111"),
        (format!("{}/a", around("r")), "0110"),
        (format!("{}[2]", around("a")), "0010"),
        (around("a | x"), "0111"),
        // A step in parentheses is the step, and the predicates after it are its own.
        (
            format!("{}a{}", "(".repeat(20_000), ")[1]".repeat(20_000)),
            "0100",
        ),
    ] {
        assert_eq!(matched(&pattern, source), expected, "{}", &pattern[..40]);
    }
}

#[test]
fn parenthesized_patterns_nest_as_deeply_as_an_expression_may() {
    let source = "<r><a/><b0/></r>";
    // 64 levels of unions, each in parentheses of its own, are a pattern...
    let unions = |depth: usize| {
        let closing: String = (0..depth).map(|level| format!("|b{level})")).collect();
        format!("{}a{closing}", "(".repeat(depth))
    };
    assert_eq!(matched_on(room(), &unions(64), source), "011");
    // ...and 65 are past what this processor parses, as an XPath expression nested 65 deep is.
    assert_eq!(matched_on(room(), &unions(65), source), "XTSE0340");
    assert_eq!(matched_on(room(), &unions(20_000), source), "XTSE0340");
    // A parenthesized step with a predicate is matched as an expression, which nests a little
    // deeper than the pattern.
    let filtered = |depth: usize| format!("{}a{}", "(".repeat(depth), "|c)[1]".repeat(depth));
    assert_eq!(matched_on(room(), &filtered(32), source), "010");
    assert_eq!(matched_on(room(), &filtered(20_000), source), "XTSE0340");
    // A predicate is an expression, whose own ceiling stands.
    let deep = format!("a[{}1{}]", "(".repeat(20_000), ")".repeat(20_000));
    assert_eq!(matched_on(room(), &deep, source), "XPST0003");
}
