//! Which nodes a pattern matches when its steps take the `self`, `descendant`,
//! `descendant-or-self`, `attribute` and `namespace` axes, and what a predicate pattern's
//! predicates see.
//!
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) defines the meaning of a
//! selection pattern by its equivalent expression: a node `N` matches when `root(N)//(EE)`
//! selects it. Every step keeps the axis it is written with, so `a/self::b` selects the `b`
//! elements that are `a` elements — none — and a positional predicate counts in what the step's
//! own axis selects: the `self` axis selects one node, so `self::b[1]` is every `b` and
//! `self::b[2]` none. A predicate pattern is evaluated "with a singleton focus based on" the item,
//! so `position()` and `last()` are 1 in each of its predicates, whatever the item's siblings.
//!
//! The thorough check of the definition, over every forward axis and every place a step can
//! stand, is a differential test inside the crate; these cases pin the examples in plain view.

use oxixml_infoset::Tree;
use oxixml_xslt::{MemoryResolver, StaticOptions, Stylesheet, XsltError};
use std::sync::Arc;

/// The document most cases match against: two `a` elements, one inside the other, and two `b`
/// elements beside the inner `a`.
const SOURCE: &str = "<r><a><b>1</b><b>2</b><a>3</a></a><c/></r>";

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

/// The `path()` of each node of `source` — attributes and namespace nodes included — that a
/// template rule of an XSLT 3.0 stylesheet matching `pattern` selects, in document order, each
/// followed by a space. `attributes` go on the stylesheet element.
fn matched_in(attributes: &str, pattern: &str, source: &str) -> String {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" {attributes}>
             <xsl:output method="text"/>
             <xsl:template match="/">
               <xsl:apply-templates select="(/, //node(), //@*, //*/namespace::*)" mode="m"/>
             </xsl:template>
             <xsl:template match="{pattern}" mode="m" priority="1"><xsl:value-of select="path()"/><xsl:text> </xsl:text></xsl:template>
             <xsl:template match="/ | node() | @* | namespace-node()" mode="m" priority="-9"/>
           </xsl:stylesheet>"#
    );
    outcome(&text, source)
}

/// [`matched_in`] with no attributes on the stylesheet element.
fn matched(pattern: &str, source: &str) -> String {
    matched_in("", pattern, source)
}

const R: &str = "/Q{}r[1] ";
const OUTER_A: &str = "/Q{}r[1]/Q{}a[1] ";
const INNER_A: &str = "/Q{}r[1]/Q{}a[1]/Q{}a[1] ";
const B1: &str = "/Q{}r[1]/Q{}a[1]/Q{}b[1] ";
const B2: &str = "/Q{}r[1]/Q{}a[1]/Q{}b[2] ";

#[test]
fn a_self_step_selects_the_node_it_is_at() {
    for (pattern, expected) in [
        // The `b` children of an `a` are not `a` elements, so `self::b` selects none of them.
        ("a/self::b", String::new()),
        // Both `a` elements have a parent, so both are `a` children of something.
        ("a/self::a", format!("{OUTER_A}{INNER_A}")),
        ("r/a/self::a/b", format!("{B1}{B2}")),
        ("a/self::a/self::a", format!("{OUTER_A}{INNER_A}")),
        ("self::a/b", format!("{B1}{B2}")),
        ("r//self::a", format!("{OUTER_A}{INNER_A}")),
        ("//self::a", format!("{OUTER_A}{INNER_A}")),
        ("/self::node()", "/ ".to_owned()),
        ("/r/self::r", R.to_owned()),
        ("self::r/a/b/self::b", format!("{B1}{B2}")),
    ] {
        assert_eq!(matched(pattern, SOURCE), expected, "{pattern}");
    }
}

#[test]
fn a_positional_predicate_counts_in_what_the_steps_own_axis_selects() {
    for (pattern, expected) in [
        // The self axis selects one node: `[1]` keeps it and `[2]` never does.
        ("self::b[1]", format!("{B1}{B2}")),
        ("self::b[2]", String::new()),
        ("self::b[last()]", format!("{B1}{B2}")),
        ("self::b[position() = last()]", format!("{B1}{B2}")),
        ("a/self::a[1]", format!("{OUTER_A}{INNER_A}")),
        ("a/self::a[2]", String::new()),
        // The child axis counts among siblings.
        ("b[1]", B1.to_owned()),
        ("b[2]", B2.to_owned()),
        ("b[last()]", B2.to_owned()),
        // The descendant axes count from some node the steps on their left reach: the first `b`
        // below any node is the first `b` of the document; the second `a` at or below the
        // document node, the `r` element or the outer `a` is the inner one.
        ("descendant::b[1]", B1.to_owned()),
        ("descendant::b[2]", B2.to_owned()),
        ("r/descendant::b[2]", B2.to_owned()),
        ("descendant-or-self::a[2]", INNER_A.to_owned()),
        ("descendant-or-self::a[1]", format!("{OUTER_A}{INNER_A}")),
        // From each `a` child, its own descendant-or-self axis starts with that `a`.
        ("a/descendant-or-self::a[1]", format!("{OUTER_A}{INNER_A}")),
        ("a/descendant-or-self::a[2]", INNER_A.to_owned()),
        (
            "a/descendant::node()[1]",
            format!("{B1}/Q{{}}r[1]/Q{{}}a[1]/Q{{}}a[1]/text()[1] "),
        ),
    ] {
        assert_eq!(matched(pattern, SOURCE), expected, "{pattern}");
    }
}

#[test]
fn every_forward_axis_may_be_a_first_a_middle_and_a_last_step() {
    let source = r#"<r k="1"><a k="2"><b>x</b></a><a><b k="3"/></a></r>"#;
    let b_with_text = "/Q{}r[1]/Q{}a[1]/Q{}b[1] ";
    let b_with_k = "/Q{}r[1]/Q{}a[2]/Q{}b[1] ";
    let a_with_k = "/Q{}r[1]/Q{}a[1] ";
    for (pattern, expected) in [
        ("descendant::b", format!("{b_with_text}{b_with_k}")),
        (
            "r/descendant::b/self::b",
            format!("{b_with_text}{b_with_k}"),
        ),
        (
            "descendant::a/attribute::k",
            "/Q{}r[1]/Q{}a[1]/@k ".to_owned(),
        ),
        (
            "a[@k]/descendant-or-self::node()/self::b",
            b_with_text.to_owned(),
        ),
        ("descendant-or-self::a[@k]", a_with_k.to_owned()),
        (
            "child::a/child::b/attribute::k",
            "/Q{}r[1]/Q{}a[2]/Q{}b[1]/@k ".to_owned(),
        ),
        (
            "@k/self::attribute()",
            "/Q{}r[1]/@k /Q{}r[1]/Q{}a[1]/@k /Q{}r[1]/Q{}a[2]/Q{}b[1]/@k ".to_owned(),
        ),
        (
            "@k/descendant-or-self::node()",
            "/Q{}r[1]/@k /Q{}r[1]/Q{}a[1]/@k /Q{}r[1]/Q{}a[2]/Q{}b[1]/@k ".to_owned(),
        ),
        (
            "descendant::b//self::text()",
            "/Q{}r[1]/Q{}a[1]/Q{}b[1]/text()[1] ".to_owned(),
        ),
        (
            "r//b/attribute::k",
            "/Q{}r[1]/Q{}a[2]/Q{}b[1]/@k ".to_owned(),
        ),
        ("//descendant::b[1]", format!("{b_with_text}{b_with_k}")),
    ] {
        assert_eq!(matched(pattern, source), expected, "{pattern}");
    }
}

/// An unprefixed name on the namespace axis names a namespace node by its prefix, in no
/// namespace: `xpath-default-namespace` applies to element names only.
#[test]
fn an_unprefixed_name_on_the_namespace_axis_is_in_no_namespace() {
    let source = r#"<r xmlns:p="urn:p"><e/></r>"#;
    for (attributes, pattern) in [
        ("", "namespace::p"),
        (r#"xpath-default-namespace="urn:x""#, "namespace::p"),
        (r#"xpath-default-namespace="urn:x""#, "*/namespace::p"),
    ] {
        assert_eq!(
            matched_in(attributes, pattern, source),
            "/Q{}r[1]/namespace::p /Q{}r[1]/Q{}e[1]/namespace::p ",
            "{attributes} {pattern}"
        );
    }
}

/// A predicate pattern evaluates its predicates with the item as a singleton focus, so a node is
/// at position 1 of 1 whatever its siblings: `.[1]` is every item, `.[2]` none, and
/// `last() = 1` always holds.
#[test]
fn a_predicate_pattern_sees_the_item_alone() {
    for (pattern, expected) in [
        (".[2][self::b]", String::new()),
        (".[1][self::b]", format!("{B1}{B2}")),
        (".[self::b][1]", format!("{B1}{B2}")),
        (".[self::b][2]", String::new()),
        (".[last() = 1][self::b]", format!("{B1}{B2}")),
        (".[position() = 1][self::b]", format!("{B1}{B2}")),
        (".[self::b][position() = last()]", format!("{B1}{B2}")),
        (".[self::b][last() = 2]", String::new()),
    ] {
        assert_eq!(matched(pattern, SOURCE), expected, "{pattern}");
    }
}

/// The same holds for an atomic value and for a function item.
#[test]
fn a_predicate_pattern_sees_an_atomic_item_alone() {
    for (pattern, expected) in [
        (".[1]", "[1][2][3][m][f]"),
        (".[2]", ""),
        (".[last() = 1]", "[1][2][3][m][f]"),
        (".[position() = last()]", "[1][2][3][m][f]"),
        (".[. instance of xs:integer][2]", ""),
        (".[. instance of xs:integer][1]", "[1][2][3]"),
        (".[. instance of map(*)][last()]", "[m]"),
    ] {
        let text = format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                              xmlns:xs="http://www.w3.org/2001/XMLSchema">
                 <xsl:output method="text"/>
                 <xsl:template match="/">
                   <xsl:apply-templates select="1, 2, 3, map {{}}, true#0" mode="m"/>
                 </xsl:template>
                 <xsl:template match="{pattern}" mode="m" priority="1">
                   <xsl:choose>
                     <xsl:when test=". instance of map(*)">[m]</xsl:when>
                     <xsl:when test=". instance of function(*)">[f]</xsl:when>
                     <xsl:otherwise>[<xsl:value-of select="."/>]</xsl:otherwise>
                   </xsl:choose>
                 </xsl:template>
                 <xsl:template match="." mode="m" priority="-9"/>
               </xsl:stylesheet>"#
        );
        assert_eq!(outcome(&text, "<doc/>"), expected, "{pattern}");
    }
}

/// An XSLT 1.0 stylesheet may write a kind test on any of the forward axes, as an XSLT 3.0
/// stylesheet may: the pattern grammar is the same whatever the version, and only the
/// expressions inside the predicates are read as XPath 1.0.
#[test]
fn a_kind_test_is_accepted_on_every_axis_whatever_the_version() {
    let source = r#"<r k="1"><b>x</b><a><b/></a></r>"#;
    for (pattern, expected) in [
        ("child::element(b)", "[b][b]"),
        ("element(b)", "[b][b]"),
        ("descendant::element(b)", "[b][b]"),
        ("descendant-or-self::element(b)", "[b][b]"),
        ("self::element(b)", "[b][b]"),
        ("r/descendant::element(b)", "[b][b]"),
        ("a/descendant-or-self::element()", "[a][b]"),
        ("attribute::attribute(k)", "[k]"),
        ("descendant::text()", "[x]"),
        ("descendant-or-self::node()[self::text()]", "[x]"),
        ("r/descendant::element(b)[1]", "[b]"),
    ] {
        let text = format!(
            r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                 <xsl:output method="text"/>
                 <xsl:template match="/"><xsl:apply-templates select="//node() | //@*" mode="m"/></xsl:template>
                 <xsl:template match="{pattern}" mode="m" priority="1">[<xsl:value-of select="concat(name(), self::text())"/>]</xsl:template>
                 <xsl:template match="node() | @*" mode="m" priority="-9"/>
               </xsl:stylesheet>"#
        );
        assert_eq!(outcome(&text, source), expected, "{pattern}");
    }
}

/// A predicate on a parenthesized step judges what a rooted path inside it selects together with
/// what the rest of it selects from the node the step starts at — and §5.5.3 starts it at every
/// node of the tree, not only at the ancestors of the node being matched.
#[test]
fn a_predicate_on_a_parenthesized_step_sees_its_rooted_paths_from_every_node() {
    // From a node with no element child, `* | /` is the document node alone.
    assert_eq!(matched("(* | /)[last() = 1]", SOURCE), "/ ");
    // From the `a` element, `/* | @b` is the document element and the attribute, so the first of
    // the two is the document element; from its ancestors it is the document element alone.
    assert_eq!(
        matched("(/* | @b)[last() - 1]", r#"<r><a b="1"/></r>"#),
        "/Q{}r[1] "
    );
}

/// The `@i` of each node of a parentless tree that a template rule matching `pattern` selects —
/// `<a i="top"><a i="1"/><a i="2"/></a>`, held in a variable and so with no document node above
/// it — in document order, each followed by a space.
fn matched_without_a_document(pattern: &str) -> String {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:output method="text"/>
             <xsl:variable name="tree" as="element()"><a i="top"><a i="1"/><a i="2"/></a></xsl:variable>
             <xsl:template match="/">
               <xsl:apply-templates select="$tree/descendant-or-self::node()" mode="m"/>
             </xsl:template>
             <xsl:template match="{pattern}" mode="m" priority="1"><xsl:value-of select="@i"/><xsl:text> </xsl:text></xsl:template>
             <xsl:template match="node()" mode="m" priority="-9"/>
           </xsl:stylesheet>"#
    );
    outcome(&text, "<unused/>")
}

/// A parentless node is a sequence of its own, and the nodes below it are counted among the
/// children of their parent — the reading [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics)
/// gives `para[1]`, "any para element that is the first para child of its parent, or a para
/// element that has no parent". A predicate on a parenthesized step counts the same way, so
/// `(a)[1]` matches the parentless `a` and the first `a` child, and `(a)[2]` the second child.
#[test]
fn a_parentless_node_is_a_sequence_of_its_own_in_parentheses_too() {
    for (pattern, expected) in [
        ("a[1]", "top 1 "),
        ("a[2]", "2 "),
        ("(a)[1]", "top 1 "),
        ("(a)[2]", "2 "),
        ("((a))[2]", "2 "),
        ("(a)[last()]", "top 2 "),
        ("(a[@i])[2]", "2 "),
        ("(a | b)[1]", "top 1 "),
        ("(a | b)[2]", "2 "),
        ("(a | b)[last()]", "top 2 "),
        ("(a except a[@i = '1'])[1]", "top 2 "),
        ("(a | b)[@i = 'top']", "top "),
    ] {
        assert_eq!(matched_without_a_document(pattern), expected, "{pattern}");
    }
}

/// A parentless attribute or namespace node matches a parenthesized `@k` or `namespace::p` with
/// a predicate as it matches `@k[1]` — in a module that compiles its expressions as XPath 1.0,
/// which has no kind test to tell an attribute from a namespace node, as in one that does not.
/// An attribute named `k` never matches a namespace step, nor a namespace node bound to the
/// prefix `k` an attribute step.
#[test]
fn a_parentless_attribute_or_namespace_node_matches_alike_in_parentheses() {
    let patterns = [
        "(@k)[1]",
        "(namespace::p)[1]",
        "(@k | @j)[1]",
        "(namespace::k | namespace::q)[1]",
        "@k[1]",
        "(@k | namespace::k)[last()]",
    ];
    let rules = |version: &str, prefix: &str| -> String {
        let templates: String = patterns
            .iter()
            .enumerate()
            .map(|(index, pattern)| {
                format!(
                    r#"<xsl:template match="{pattern}" mode="{prefix}{index}">1</xsl:template>"#
                )
            })
            .collect();
        format!(
            r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">{templates}</xsl:stylesheet>"#
        )
    };
    let applied = |prefix: &str| -> String {
        (0..patterns.len())
            .map(|index| {
                format!(
                    r#"<xsl:apply-templates select="$k, $j, $p, $nk" mode="{prefix}{index}"/>|"#
                )
            })
            .collect()
    };
    let text = format!(
        r##"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:include href="urn:one"/>
             <xsl:include href="urn:three"/>
             <xsl:output method="text"/>
             <xsl:variable name="k" as="attribute()"><xsl:attribute name="k">v</xsl:attribute></xsl:variable>
             <xsl:variable name="j" as="attribute()"><xsl:attribute name="j">v</xsl:attribute></xsl:variable>
             <xsl:variable name="p" as="namespace-node()"><xsl:namespace name="p">urn:p</xsl:namespace></xsl:variable>
             <xsl:variable name="nk" as="namespace-node()"><xsl:namespace name="k">urn:k</xsl:namespace></xsl:variable>
             <xsl:template match="/">{}#{}</xsl:template>
             <xsl:template match="@* | namespace-node() | node()" mode="#all" priority="-9">0</xsl:template>
           </xsl:stylesheet>"##,
        applied("one"),
        applied("three"),
    );
    let resolver = MemoryResolver::new()
        .with_document("urn:one", &rules("1.0", "one"))
        .with_document("urn:three", &rules("3.0", "three"));
    let compiled = Stylesheet::compile_str_with(
        &text,
        StaticOptions::new().with_resolver(Arc::new(resolver)),
    )
    .expect("the stylesheet compiles");
    let tree = Tree::parse_str("<unused/>").expect("the source parses");
    let output = compiled
        .transform_to_string(&tree.root())
        .expect("the transformation runs");
    // For each pattern, whether `$k`, `$j`, `$p` and `$nk` match it.
    let expected = "1000|0010|1100|0001|1000|1001|";
    assert_eq!(output, format!("{expected}#{expected}"));
}

/// A parenthesized step after `/` or `//` holds a relative path of its own, whose first step
/// takes the widened axis (XSLT 3.0 §5.5.3), so it selects a parentless context node itself where
/// the same step without the parentheses would not: the parentheses mean something there.
#[test]
fn a_parenthesized_step_after_a_slash_takes_the_widened_axis() {
    let parentless = |pattern: &str| {
        let text = format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                 <xsl:output method="text"/>
                 <xsl:variable name="tree" as="element()"><b i="top"><b i="1"/></b></xsl:variable>
                 <xsl:template match="/">
                   <xsl:apply-templates select="$tree/descendant-or-self::node()" mode="m"/>
                 </xsl:template>
                 <xsl:template match="{pattern}" mode="m" priority="1"><xsl:value-of select="@i"/><xsl:text> </xsl:text></xsl:template>
                 <xsl:template match="node()" mode="m" priority="-9"/>
               </xsl:stylesheet>"#
        );
        outcome(&text, "<unused/>")
    };
    for (pattern, expected) in [
        ("*/(b)", "top 1 "),
        ("*/b", "1 "),
        ("root()/(b)", "top 1 "),
        ("root()/b", "1 "),
        ("root()//(b)[1]", "top 1 "),
        ("(b)/(b)", "top 1 "),
    ] {
        assert_eq!(parentless(pattern), expected, "{pattern}");
    }
    // `document-node()` written without an axis takes the self axis there.
    assert_eq!(matched("//(document-node())", SOURCE), "/ ");
    assert_eq!(matched("//document-node()", SOURCE), "");
}

/// Four `item` elements, two with an `n` attribute, under an `r` element with three attributes.
const NUMBERED: &str =
    r#"<r a="1" b="2" c="3"><item k="1"/><item k="3" n="2"/><item k="3" n="x"/><item k="2"/></r>"#;

/// A `1` for each node `select` selects in [`NUMBERED`] that a template rule matching `pattern`
/// matches, and a `0` for each other, in an XSLT 3.0 stylesheet where `$two` is 2.
fn numbered(pattern: &str, select: &str) -> String {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                           xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xsl:output method="text"/>
             <xsl:variable name="two" select="2"/>
             <xsl:template match="/"><xsl:apply-templates select="{select}" mode="m"/></xsl:template>
             <xsl:template match="{pattern}" mode="m" priority="5">1</xsl:template>
             <xsl:template match="node() | @*" mode="m">0</xsl:template>
           </xsl:stylesheet>"#
    );
    outcome(&text, NUMBERED)
}

/// "The value of the numeric predicate is true if the value is equal to the context position" ([XPath
/// 3.1 §3.3.3](https://www.w3.org/TR/xpath-31/#id-predicate)), and `position() = N` compares the same
/// two numbers, an `xs:decimal` exactly: one that is no position keeps nothing, however near it is.
#[test]
fn a_number_that_is_no_position_keeps_nothing() {
    for path in ["b", "(//b | x)", "(/r/a/b | x)", "a/(b)", "a/b"] {
        assert_eq!(matched(&format!("{path}[1]"), SOURCE), B1, "{path}");
        let near = ["1.00000000000000001", "0.9999999999999999999999999"];
        let numbers = ["0", "0.5", "1.5", "1e30", "99999999999999999999"];
        let alone = numbers.map(str::to_owned).into_iter();
        let compared = numbers.iter().chain(&near).flat_map(|number| {
            [
                format!("position() = {number}"),
                format!("{number} eq position()"),
            ]
        });
        for predicate in alone.chain(compared) {
            let pattern = format!("{path}[{predicate}]");
            assert_eq!(matched(&pattern, SOURCE), "", "{pattern}");
        }
    }
    // The rooted path is counted together with what `x` selects from each node.
    let source = "<a><b/><b/><b><x/></b></a>";
    for predicate in ["0", "0.5", "position() = 0", "position() = 0.5"] {
        let pattern = format!("(/a/b | x)[{predicate}]");
        assert_eq!(matched(&pattern, source), "", "{pattern}");
    }
}

/// A predicate whose value is a number keeps the node at that position among those its step
/// selects ([XPath 3.1 §3.3.3](https://www.w3.org/TR/xpath-31/#id-predicate)), wherever the
/// number comes from. On the right of `!` the context item is an item of the left-hand side,
/// which can be a number — `item[2 ! .]` is `item[2]` — on every axis a step may take and among
/// other predicates; in the predicate's own focus it is the node itself.
#[test]
fn a_number_reached_through_a_simple_map_is_a_position() {
    for (predicate, expected) in [
        ("2 ! .", "0100"),
        ("1 ! .", "1000"),
        ("$two ! .", "0100"),
        ("xs:integer(@n) ! .", "0100"),
        ("(count(preceding-sibling::item) + 1) ! .", "1111"),
        ("2 ! (if (true()) then . else ())", "0100"),
        ("2 ! .[. = 2]", "0100"),
        ("(2 ! .)", "0100"),
        ("$two ! (for $i in 1 return .)", "0100"),
        ("2 ! . ! .", "0100"),
        ("(@k, 2)[2] ! .", "0100"),
        ("(@k ! .) = 3", "0110"),
        ("data(@n) ! .", "0110"),
        ("@k ! 2", "0100"),
    ] {
        assert_eq!(
            numbered(&format!("item[{predicate}]"), "//item"),
            expected,
            "item[{predicate}]"
        );
    }
    for (pattern, select, expected) in [
        ("r//item[2 ! .]", "//item", "0100"),
        ("r/descendant::item[2 ! .]", "//item", "0100"),
        ("r/descendant-or-self::item[2 ! .]", "//item", "0100"),
        ("(item)[2 ! .]", "//item", "0100"),
        ("item[2 ! .][@k]", "//item", "0100"),
        ("item[@k][2 ! .]", "//item", "0100"),
        ("r/item[2 ! .]/@k", "//item/@k", "0100"),
        ("@*[2 ! .]", "/r/@*", "010"),
        ("r[item[2 ! .]]", "/r", "1"),
    ] {
        assert_eq!(numbered(pattern, select), expected, "{pattern}");
    }
}

/// In the top world of a parenthesized step with predicates — the parentless node, a sequence of
/// its own — only a path whose first step takes a widened axis selects anything, and only the
/// parentless node itself: a path whose first step does not, or a rooted one, selects nodes below
/// it or elsewhere, which are counted below it. On a document, where no node but the document
/// node is parentless, such a step therefore selects what `/descendant-or-self::node()/(…)`
/// selects, in every XSLT version; the second half of each answer is that expression's.
#[test]
fn a_path_whose_first_step_is_not_widened_is_counted_below_the_parentless_node() {
    let source = r#"<r><a i="1"><b/><b i="2"/><c/><c/></a><x><b/><c/><c/><c/></x></r>"#;
    // XPath 1.0 has no parenthesized step after `/`, so the expression is one of `version="3.0"`.
    let answers = |version: &str, pattern: &str| {
        let text = format!(
            r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                 <xsl:output method="text"/>
                 <xsl:template match="/">
                   <xsl:variable version="3.0" name="selected" select="/descendant-or-self::node()/({pattern})"/>
                   <xsl:for-each select="//* | //@*"><xsl:apply-templates select="." mode="m"/></xsl:for-each>
                   <xsl:text>/</xsl:text>
                   <xsl:for-each select="//* | //@*">
                     <xsl:variable name="node" select="."/>
                     <xsl:value-of select="count($selected[count(. | $node) = 1])"/>
                   </xsl:for-each>
                 </xsl:template>
                 <xsl:template match="node() | @*" mode="m">0</xsl:template>
                 <xsl:template match="{pattern}" mode="m" priority="5">1</xsl:template>
               </xsl:stylesheet>"#
        );
        outcome(&text, source)
    };
    for version in ["3.0", "2.0", "1.0"] {
        for (pattern, expected) in [
            ("(@i | self::node()/b)[1]", "0010010001000"),
            ("(@i | self::node()/*)[2]", "0001000010100"),
            ("(@i | self::*/c)[1]", "0010010000100"),
            ("(@i | self::a/*)[2]", "0001000000000"),
            ("(x | self::node())[last()]", "0101101111111"),
            ("(@i | descendant::c)[2]", "0000001100010"),
            ("(/ | c)[last()]", "0000000100001"),
        ] {
            assert_eq!(
                answers(version, pattern),
                format!("{expected}/{expected}"),
                "{version} {pattern}"
            );
        }
    }
    // Over a parentless `a` with two `a` children, the parentless `a` is the last of its own
    // sequence, which `self::node()/a` adds nothing to, and the second child the last of the
    // sequence below it.
    assert_eq!(
        matched_without_a_document("(self::node()/a | a)[last()]"),
        "top 2 "
    );
    // `document-node()` written without an axis takes the self axis, but the document node is
    // not a node that a widened step takes at the top: from it, the document node and the `r`
    // element are one sequence, whose last node is the `r` element.
    assert_eq!(matched("(document-node() | r)[last()]", SOURCE), R);
}
