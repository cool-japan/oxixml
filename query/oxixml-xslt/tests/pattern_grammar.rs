//! The grammar of a pattern and the default priority it gives a template rule.
//!
//! [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) gives a pattern its own
//! grammar. Three of its rules are pinned here:
//!
//! * `union`, `intersect` and `except` are operators only where an operator can stand, after a
//!   complete operand; where an operand starts they are names, so an element named `union` can
//!   be matched (the note in §5.5.2 reads `/ union /*` as the path `/union/*`);
//! * a path may start at a call to `doc`, `id`, `element-with-id`, `key` or `root` whose name is
//!   written without a prefix, with a prefix bound to the standard function namespace, or as a
//!   `URIQualifiedName`, and whose every argument is a variable reference or a literal;
//! * white space may stand on either side of the `::` of an axis, as between any two tokens.
//!
//! [§6.5](https://www.w3.org/TR/xslt-30/#default-priority) computes the default priority from the
//! syntax: a single step with no predicate takes the priority of its node test whatever forward
//! axis it is written with, and an `IntersectExceptExprP` takes the priority of its first operand.
//! Each priority is checked through conflict resolution, against rules of a priority just below
//! and just above it.

use oxixml_infoset::Tree;
use oxixml_xslt::{Stylesheet, XsltError};

/// Compiles `text` and transforms `source`, returning the text output or the error code.
fn outcome(text: &str, source: &str) -> String {
    let run = || -> Result<String, XsltError> {
        let compiled = Stylesheet::compile_str(text)?;
        let tree = Tree::parse_str(source)
            .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
        compiled.transform_to_string(&tree.root())
    };
    match run() {
        Ok(output) => output,
        Err(error) => error.code().unwrap_or("no code").to_owned(),
    }
}

/// A text-writing stylesheet of `version` with `p` and `f` bound, holding `body`.
fn stylesheet(version: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                          xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:p="urn:p"
                          xmlns:f="http://www.w3.org/2005/xpath-functions" xmlns:g="urn:g">
             <xsl:output method="text"/>
             {body}
           </xsl:stylesheet>"#
    )
}

/// A document whose elements are named after the operators.
const KEYWORDS: &str =
    r#"<union union="u"><except/><intersect/><union a="1"><except/></union><e/></union>"#;

/// The names of the nodes of [`KEYWORDS`] that a template rule matching `pattern` selects, in
/// document order, each in brackets.
fn keyword_matches(version: &str, pattern: &str) -> String {
    let body = format!(
        r#"<xsl:template match="/"><xsl:apply-templates select="//node() | //@*"/></xsl:template>
           <xsl:template match="{pattern}">[<xsl:value-of select="name()"/>]</xsl:template>
           <xsl:template match="node() | @*" priority="-9"/>"#
    );
    outcome(&stylesheet(version, &body), KEYWORDS)
}

/// An operator keyword where an operand starts is a name test, in every position a name test can
/// take, so a valid stylesheet can match an element named `union`, `intersect` or `except`. The
/// patterns `union`, `union|e`, `(union)` and `union union intersect` used to be `XTSE0340` "has
/// an empty alternative", because the text was split at every `union` that stood alone.
#[test]
fn an_operator_keyword_where_an_operand_starts_is_a_name() {
    for version in ["1.0", "2.0", "3.0"] {
        for (pattern, expected) in [
            ("union", "[union][union]"),
            ("union|e", "[union][union][e]"),
            ("(union)", "[union][union]"),
            ("union union intersect", "[union][intersect][union]"),
            ("union union union", "[union][union]"),
            ("union/except", "[except][except]"),
            ("*/union", "[union]"),
            ("@union", "[union]"),
            ("union[except]", "[union][union]"),
            ("union//except", "[except][except]"),
            ("except union except", "[except][except]"),
            ("intersect", "[intersect]"),
            // The leading lone slash is followed by a name, so this is the path `/union/*`.
            ("/ union /*", "[except][intersect][union][e]"),
        ] {
            assert_eq!(
                keyword_matches(version, pattern),
                expected,
                "{pattern} in a {version} stylesheet"
            );
        }
    }
    // `intersect` and `except` as operators: XPath 1.0, which a 1.0 stylesheet's expressions are
    // compiled as, has neither, so these alternatives, matched as expressions, need 2.0 or later.
    for version in ["2.0", "3.0"] {
        for (pattern, expected) in [
            ("intersect except except", "[intersect]"),
            ("union intersect union", "[union][union]"),
            ("union except union", ""),
        ] {
            assert_eq!(
                keyword_matches(version, pattern),
                expected,
                "{pattern} in a {version} stylesheet"
            );
        }
    }
}

/// The same names in a `select` expression, which the XPath compiler tells apart the same way.
#[test]
fn an_operator_keyword_where_an_operand_starts_is_a_name_in_an_expression() {
    let count = |version: &str, expression: &str| {
        let body = format!(
            r#"<xsl:template match="/"><xsl:for-each select="/*"><xsl:value-of select="count({expression})"/></xsl:for-each></xsl:template>"#
        );
        outcome(&stylesheet(version, &body), KEYWORDS)
    };
    for version in ["1.0", "2.0", "3.0"] {
        for (expression, expected) in [
            ("union", "1"),
            ("union | e", "2"),
            ("(union)", "1"),
            ("union/except", "1"),
            ("@union", "1"),
            ("union[except]", "1"),
            ("/ union /*", "4"),
            ("except", "1"),
            ("intersect", "1"),
        ] {
            assert_eq!(
                count(version, expression),
                expected,
                "{expression} in a {version} stylesheet"
            );
        }
    }
    for version in ["2.0", "3.0"] {
        for (expression, expected) in [
            ("union union union", "1"),
            ("intersect except except", "1"),
            ("union except union", "0"),
        ] {
            assert_eq!(
                count(version, expression),
                expected,
                "{expression} in a {version} stylesheet"
            );
        }
    }
}

/// The document every priority is checked against.
const PRIORITIES: &str =
    r#"<doc xmlns:p="urn:p"><e a="1" p:b="2"><?pi x?><!--c-->t</e><p:f/></doc>"#;

/// The rules a rule matching `pattern` is set against: one of a priority 0.1 below `expected`, in
/// the mode `lower`, and one 0.1 above it, in the mode `upper`. The priorities of §6.5 are at
/// least 0.25 apart, so the rule wins the first contest and loses the second exactly when its
/// default priority is `expected`.
fn contest(pattern: &str, select: &str, expected: f64) -> String {
    let lower = expected - 0.1;
    let upper = expected + 0.1;
    let any = "node() | @* | namespace-node() | document-node()";
    let body = format!(
        r#"<xsl:template match="/">
             <xsl:apply-templates select="({select})[1]" mode="lower"/>
             <xsl:apply-templates select="({select})[1]" mode="upper"/>
           </xsl:template>
           <xsl:template match="{pattern}" mode="lower upper">[rule]</xsl:template>
           <xsl:template match="{any}" mode="lower" priority="{lower}">[lower]</xsl:template>
           <xsl:template match="{any}" mode="upper" priority="{upper}">[upper]</xsl:template>"#
    );
    outcome(&stylesheet("3.0", &body), PRIORITIES)
}

/// Checks each `(pattern, select, priority)`: the rule takes the priority for the first node the
/// expression selects.
fn check_priorities(cases: &[(&str, &str, f64)]) {
    for (pattern, select, expected) in cases {
        assert_eq!(
            contest(pattern, select, *expected),
            "[rule][upper]",
            "`{pattern}` should take the priority {expected}"
        );
    }
}

/// A single step with no predicate takes the priority of its node test, on every forward axis a
/// pattern may write — `child`, `descendant`, `attribute`, `self`, `descendant-or-self` and
/// `namespace` — and with white space around the `::` or without it. A step on a descendant axis,
/// and any step written with white space before its `::`, used to take 0.5.
#[test]
fn a_single_step_takes_the_priority_of_its_node_test_on_every_forward_axis() {
    check_priorities(&[
        // An EQName, optionally preceded by a ForwardAxisP: 0.
        ("e", "//e", 0.0),
        ("child::e", "//e", 0.0),
        ("child :: e", "//e", 0.0),
        ("child ::e", "//e", 0.0),
        ("descendant::e", "//e", 0.0),
        ("descendant :: e", "//e", 0.0),
        ("descendant-or-self::e", "//e", 0.0),
        ("self::e", "//e", 0.0),
        ("self :: e", "//e", 0.0),
        ("@a", "//@a", 0.0),
        ("attribute::a", "//@a", 0.0),
        ("attribute :: a", "//@a", 0.0),
        ("namespace::p", "//e/namespace::p", 0.0),
        ("namespace :: p", "//e/namespace::p", 0.0),
        ("p:f", "//p:f", 0.0),
        ("descendant::p:f", "//p:f", 0.0),
        ("descendant::Q{urn:p}f", "//p:f", 0.0),
        // processing-instruction(StringLiteral) and processing-instruction(NCName): 0.
        (
            "processing-instruction('pi')",
            "//processing-instruction()",
            0.0,
        ),
        (
            "processing-instruction(pi)",
            "//processing-instruction()",
            0.0,
        ),
        (
            "child::processing-instruction(pi)",
            "//processing-instruction()",
            0.0,
        ),
        (
            "descendant::processing-instruction('pi')",
            "//processing-instruction()",
            0.0,
        ),
        (
            "descendant-or-self::processing-instruction(pi)",
            "//processing-instruction()",
            0.0,
        ),
        (
            "self::processing-instruction('pi')",
            "//processing-instruction()",
            0.0,
        ),
        // NCName:* and *:NCName: −0.25.
        ("p:*", "//p:f", -0.25),
        ("child::p:*", "//p:f", -0.25),
        ("descendant::p:*", "//p:f", -0.25),
        ("descendant-or-self::p:*", "//p:f", -0.25),
        ("self::p:*", "//p:f", -0.25),
        ("*:f", "//p:f", -0.25),
        ("descendant::*:f", "//p:f", -0.25),
        ("Q{urn:p}*", "//p:f", -0.25),
        ("descendant::Q{urn:p}*", "//p:f", -0.25),
        ("@p:*", "//@p:b", -0.25),
        ("attribute::p:*", "//@p:b", -0.25),
        ("attribute :: p:*", "//@p:b", -0.25),
        ("@*:b", "//@p:b", -0.25),
        ("attribute::*:b", "//@p:b", -0.25),
        // Any other node test: −0.5.
        ("*", "//e", -0.5),
        ("child::*", "//e", -0.5),
        ("descendant::*", "//e", -0.5),
        ("descendant-or-self::*", "//e", -0.5),
        ("self::*", "//e", -0.5),
        ("node()", "//e", -0.5),
        ("descendant::node()", "//e", -0.5),
        ("descendant-or-self::node()", "//e", -0.5),
        ("self :: node()", "//e", -0.5),
        ("text()", "//text()", -0.5),
        ("descendant::text()", "//text()", -0.5),
        ("comment()", "//comment()", -0.5),
        ("descendant::comment()", "//comment()", -0.5),
        (
            "processing-instruction()",
            "//processing-instruction()",
            -0.5,
        ),
        (
            "descendant::processing-instruction()",
            "//processing-instruction()",
            -0.5,
        ),
        ("@*", "//@a", -0.5),
        ("attribute::*", "//@a", -0.5),
        ("attribute::node()", "//@a", -0.5),
        ("namespace-node()", "//e/namespace::p", -0.5),
        ("namespace::*", "//e/namespace::p", -0.5),
        ("namespace::namespace-node()", "//e/namespace::p", -0.5),
        ("document-node()", "/", -0.5),
        ("self::document-node()", "/", -0.5),
        ("descendant-or-self::document-node()", "/", -0.5),
        // A predicate, a second step, or a root: 0.5.
        ("descendant::e[1]", "//e", 0.5),
        ("child :: e[1]", "//e", 0.5),
        ("doc/descendant::e", "//e", 0.5),
        ("//e", "//e", 0.5),
        ("/doc/e", "//e", 0.5),
        // And the lone slash: −0.5.
        ("/", "/", -0.5),
    ]);
}

/// The element and attribute tests take the priorities of the table in §6.5, and a document test
/// the priority of the element test it holds, on every forward axis as well.
#[test]
fn the_element_and_attribute_tests_take_the_table_priority_on_every_forward_axis() {
    check_priorities(&[
        ("element()", "//e", -0.5),
        ("element(*)", "//e", -0.5),
        ("descendant::element()", "//e", -0.5),
        ("self::element(*)", "//e", -0.5),
        ("element(e)", "//e", 0.0),
        ("descendant::element(e)", "//e", 0.0),
        ("self::element(e)", "//e", 0.0),
        ("element(*, xs:untyped)", "//e", 0.0),
        ("descendant-or-self::element(*, xs:untyped)", "//e", 0.0),
        ("element(e, xs:untyped)", "//e", 0.25),
        ("child::element(e, xs:untyped)", "//e", 0.25),
        ("descendant::element(e, xs:untyped)", "//e", 0.25),
        ("attribute()", "//@a", -0.5),
        ("attribute(*)", "//@a", -0.5),
        ("attribute::attribute()", "//@a", -0.5),
        ("attribute(a)", "//@a", 0.0),
        ("attribute::attribute(a)", "//@a", 0.0),
        ("attribute(*, xs:untypedAtomic)", "//@a", 0.0),
        ("attribute(a, xs:untypedAtomic)", "//@a", 0.25),
        ("attribute::attribute(a, xs:untypedAtomic)", "//@a", 0.25),
        ("document-node(element(doc))", "/", 0.0),
        ("self::document-node(element(doc))", "/", 0.0),
        ("descendant-or-self::document-node(element(doc))", "/", 0.0),
        ("document-node(element(doc, xs:untyped))", "/", 0.25),
    ]);
}

/// An `IntersectExceptExprP` takes the priority of its first operand, which used to be ignored in
/// favour of 0.5.
#[test]
fn an_intersect_or_except_pattern_takes_the_priority_of_its_first_operand() {
    check_priorities(&[
        ("e except p:f", "//e", 0.0),
        ("e intersect e", "//e", 0.0),
        ("e intersect e except p:f", "//e", 0.0),
        ("child :: e except p:f", "//e", 0.0),
        ("descendant::e except p:f", "//e", 0.0),
        ("(e) except p:f", "//e", 0.0),
        ("* except p:f", "//e", -0.5),
        ("p:* except e", "//p:f", -0.25),
        ("@a except @p:b", "//@a", 0.0),
        ("@* except @p:b", "//@a", -0.5),
        ("e[1] except p:f", "//e", 0.5),
        ("doc/e except p:f", "//e", 0.5),
        ("(e | p:f) except p:f", "//e", 0.5),
    ]);
}

/// The source the calls are matched against.
const KEYED: &str = r#"<doc><e id="e1" v="a"/><e id="e2" v="b"/></doc>"#;

/// The `id` of each `e` of [`KEYED`] a rule matching `pattern` selects, or the error code.
fn call_matches(version: &str, pattern: &str) -> String {
    let body = format!(
        r#"<xsl:key name="k" match="e" use="@v"/>
           <xsl:param name="n" select="'k'"/>
           <xsl:variable name="d" select="/"/>
           <xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
           <xsl:template match="{pattern}">[<xsl:value-of select="@id"/>]</xsl:template>
           <xsl:template match="e" priority="-9"/>"#
    );
    outcome(&stylesheet(version, &body), KEYED)
}

/// A path may start at a call written in each of the three spellings the grammar admits, with a
/// variable reference or a literal wherever `ArgumentP` allows one, in every XSLT version. A bare
/// `key($n, 'a')` used to be `XTSE0340`, and so were the `URIQualifiedName` spelling and a prefix
/// other than `fn` bound to the standard function namespace.
#[test]
fn a_path_may_start_at_a_call_in_every_spelling() {
    const FN: &str = "Q{http://www.w3.org/2005/xpath-functions}";
    for version in ["1.0", "2.0", "3.0"] {
        for (pattern, expected) in [
            ("key('k', 'a')".to_owned(), "[e1]"),
            ("key($n, 'a')".to_owned(), "[e1]"),
            ("fn:key($n, 'a')".to_owned(), "[e1]"),
            ("f:key('k', 'a')".to_owned(), "[e1]"),
            ("f:key($n, 'a', $d)".to_owned(), "[e1]"),
            (format!("{FN}key('k', 'a')"), "[e1]"),
            (format!("{FN}key($n, 'b')"), "[e2]"),
            (
                "Q{ http://www.w3.org/2005/xpath-functions }key('k', 'a')".to_owned(),
                "[e1]",
            ),
            (format!("{FN}id('e2')"), ""),
            ("f:root()//e".to_owned(), "[e1][e2]"),
            (format!("{FN}root()/doc/e"), "[e1][e2]"),
            (format!("{FN}key('k', 'a') | {FN}key('k', 'b')"), "[e1][e2]"),
            ("key('k', 'a', ())".to_owned(), "[e1]"),
        ] {
            assert_eq!(
                call_matches(version, &pattern),
                expected,
                "{pattern} in a {version} stylesheet"
            );
        }
    }
    // A call that is an operand of `except`, which XPath 1.0 does not have.
    for version in ["2.0", "3.0"] {
        assert_eq!(
            call_matches(version, &format!("e except {FN}key('k', 'b')")),
            "[e1]",
            "except in a {version} stylesheet"
        );
    }
}

/// What the grammar does not admit stays `XTSE0340` in the spellings it was not accepted in
/// before, and is checked wherever a call stands: an argument that is not a variable reference
/// or a literal, a number of arguments the function does not take, an argument to `root()`, and
/// a prefix bound to another namespace. A prefix with no binding at all is `XTSE0280`. The two
/// spellings read more loosely before — an argument of a bare `doc()`, `element-with-id()` or
/// `root()` call, and of a call with the prefix `fn` — still are.
#[test]
fn a_call_outside_the_grammar_is_rejected_in_the_strict_spellings() {
    const FN: &str = "Q{http://www.w3.org/2005/xpath-functions}";
    for (pattern, expected) in [
        (format!("{FN}root(.)"), "XTSE0340"),
        ("f:root(.)".to_owned(), "XTSE0340"),
        (format!("{FN}doc(concat('a', 'b'))"), "XTSE0340"),
        ("f:key(concat('k', ''), 'a')".to_owned(), "XTSE0340"),
        ("f:key('k')".to_owned(), "XTSE0340"),
        (format!("{FN}id('a', $d, 1)"), "XTSE0340"),
        ("key('k', 40+2)".to_owned(), "XTSE0340"),
        ("e except key('k', 40+2)".to_owned(), "XTSE0340"),
        ("(key('k', 'a' || 'b'))".to_owned(), "XTSE0340"),
        ("g:key('k', 'a')".to_owned(), "XTSE0340"),
        ("h:key('k', 'a')".to_owned(), "XTSE0280"),
        // Accepted beyond the grammar, as before.
        ("root(.)//e".to_owned(), "[e1][e2]"),
        ("fn:root(.)//e".to_owned(), "[e1][e2]"),
        ("fn:key(concat('k', ''), 'a')".to_owned(), "[e1]"),
        // Compiled, and matching nothing, since no document can be retrieved at that URI.
        ("doc(concat('none', '.xml'))//e".to_owned(), ""),
    ] {
        assert_eq!(call_matches("3.0", &pattern), expected, "{pattern}");
    }
    // `fn` means what the stylesheet binds it to.
    let rebound = stylesheet(
        "3.0",
        r#"<xsl:key name="k" match="e" use="@v"/>
           <xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
           <xsl:template match="fn:key('k', 'a')" xmlns:fn="urn:not-fn">[<xsl:value-of select="@id"/>]</xsl:template>"#,
    );
    assert_eq!(outcome(&rebound, KEYED), "XTSE0340");
}

/// A key name written as a string literal is checked statically in every spelling and wherever
/// the call stands, and one given by a variable is left to run.
#[test]
fn a_literal_key_name_is_checked_in_every_spelling() {
    const FN: &str = "Q{http://www.w3.org/2005/xpath-functions}";
    for pattern in [
        "key('nope', 'a')".to_owned(),
        "fn:key('nope', 'a')".to_owned(),
        "f:key('nope', 'a')".to_owned(),
        format!("{FN}key('nope', 'a')"),
        "e except key('nope', 'a')".to_owned(),
        "(key('zz:k', 'a'))/x".to_owned(),
    ] {
        assert_eq!(call_matches("3.0", &pattern), "XTDE1260", "{pattern}");
    }
    let by_variable = stylesheet(
        "3.0",
        r#"<xsl:key name="k" match="e" use="@v"/>
           <xsl:param name="n" select="'nope'"/>
           <xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
           <xsl:template match="key($n, 'a')">[<xsl:value-of select="@id"/>]</xsl:template>
           <xsl:template match="e" priority="-9">-</xsl:template>"#,
    );
    // The call raises XTDE1260 at each node, and §5.5.4 makes that a non-match.
    assert_eq!(outcome(&by_variable, KEYED), "--");
}
