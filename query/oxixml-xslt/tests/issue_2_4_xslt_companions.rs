//! The XSLT side of cool-japan/oxixml#2 and #4.
//!
//! #2 makes an empty value an empty node-set in XPath 1.0 comparisons, which is only right if
//! the stylesheet binds the values XSLT specifies in the first place: a variable-binding element
//! with neither a `select` attribute nor content is a zero-length string, or the empty sequence
//! when it has an `as` attribute (XSLT 3.0 §9.3, XSLT 1.0 §11.2) — never a document node.
//!
//! #4 reads the string literal of a `processing-instruction()` test as the XPath version in force
//! reads it, and a match pattern has to read it the same way — including refusing an argument
//! that never closes, which a pattern used to read as no argument at all.

use oxixml_infoset::Tree;
use oxixml_xslt::{Stylesheet, XsltError};

/// A stylesheet of `version` writing text, with `xs` bound for `as` attributes.
fn stylesheet(version: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                          xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xsl:output method="text"/>
             {body}
           </xsl:stylesheet>"#
    )
}

/// Compiles `text` and transforms `source`, returning the text output.
fn run(text: &str, source: &str) -> Result<String, XsltError> {
    let compiled = Stylesheet::compile_str(text)?;
    let tree = Tree::parse_str(source)
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    compiled.transform_to_string(&tree.root())
}

/// Runs a body in `version` against `<a/>` and checks the output.
fn check(version: &str, body: &str, expected: &str) {
    match run(&stylesheet(version, body), "<a/>") {
        Ok(actual) => assert_eq!(actual, expected, "version {version}: {body}"),
        Err(error) => panic!("version {version}: {error} ({body})"),
    }
}

// Regression test for cool-japan/oxixml#2: an unsupplied stylesheet parameter with neither a
// `select` attribute nor content is the zero-length string, so `$p = ''` and `$p != 'x'` both
// hold — in XSLT 1.0 as in 2.0 and 3.0.
#[test]
fn issue_2_unsupplied_global_param_without_default_is_the_empty_string() {
    let body = r#"<xsl:param name="p"/>
        <xsl:template match="/">
          <xsl:value-of select="concat($p = '', ' ', $p != 'x', ' ', string-length($p), ' ', boolean($p))"/>
        </xsl:template>"#;
    for version in ["1.0", "2.0", "3.0"] {
        check(version, body, "true true 0 false");
    }
    let typed = r#"<xsl:param name="p"/>
        <xsl:template match="/"><xsl:value-of select="$p instance of xs:string"/></xsl:template>"#;
    for version in ["2.0", "3.0"] {
        check(version, typed, "true");
    }
}

// Regression test for cool-japan/oxixml#2: with an `as` attribute the implicit default is the
// empty sequence instead, and an `as` that does not admit the empty sequence leaves no default at
// all — the parameter is implicitly mandatory, which this processor reports under `XTDE0700`, the
// code the W3C suite's error-0610d expects for a stylesheet parameter.
#[test]
fn issue_2_unsupplied_global_param_with_as_is_the_empty_sequence_or_mandatory() {
    let optional = r#"<xsl:param name="p" as="xs:string?"/>
        <xsl:template match="/"><xsl:value-of select="empty($p), count($p)"/></xsl:template>"#;
    for version in ["2.0", "3.0"] {
        check(version, optional, "true 0");
    }
    let mandatory = r#"<xsl:param name="p" as="xs:string"/>
        <xsl:template match="/"><xsl:value-of select="$p"/></xsl:template>"#;
    for version in ["2.0", "3.0"] {
        match run(&stylesheet(version, mandatory), "<a/>") {
            Ok(output) => panic!("version {version}: expected XTDE0700, got {output:?}"),
            Err(error) => {
                assert_eq!(error.code(), Some("XTDE0700"), "version {version}: {error}");
                assert_eq!(
                    error.phase(),
                    oxixml_xslt::ErrorPhase::Dynamic,
                    "version {version}: {error}"
                );
            }
        }
    }
}

// Regression test for cool-japan/oxixml#2: an empty `xsl:variable`, global or local, and an
// unsupplied template parameter without a default are the zero-length string rather than an
// empty document node, so they test false — as libxslt has them — while `xsl:with-param` with
// neither `select` nor content supplies the same zero-length string.
#[test]
fn issue_2_empty_variable_and_unsupplied_local_param_are_the_empty_string() {
    let body = r#"<xsl:variable name="g"/>
        <xsl:template match="/">
          <xsl:variable name="v"/>
          <xsl:call-template name="t"/>
          <xsl:call-template name="t"><xsl:with-param name="q"/></xsl:call-template>
          <xsl:value-of select="concat(boolean($g), ' ', boolean($v), ' ', $g = '', ' ', $v = '', ' ', string-length($v))"/>
        </xsl:template>
        <xsl:template name="t">
          <xsl:param name="q"/>
          <xsl:value-of select="concat(boolean($q), ' ', $q = '', ' ', $q != 'x', '|')"/>
        </xsl:template>"#;
    for version in ["1.0", "2.0", "3.0"] {
        check(
            version,
            body,
            "false true true|false true true|false false true true 0",
        );
    }
    let typed = r#"<xsl:variable name="g"/>
        <xsl:template match="/">
          <xsl:variable name="v"/>
          <xsl:call-template name="t"/>
          <xsl:value-of select="$g instance of xs:string, $v instance of xs:string"/>
        </xsl:template>
        <xsl:template name="t">
          <xsl:param name="q"/>
          <xsl:param name="tunnelled" tunnel="yes"/>
          <xsl:value-of select="$q instance of xs:string, $tunnelled instance of xs:string, boolean($tunnelled)"/>
          <xsl:text>|</xsl:text>
        </xsl:template>"#;
    for version in ["2.0", "3.0"] {
        check(version, typed, "true true false|true true");
    }
}

// Regression test for cool-japan/oxixml#2: the other rows of the XSLT 3.0 §9.3 table stay as
// they were — content without `as` builds a document node, even when it produces nothing, and
// `as` without content is the empty sequence — and an `xsl:iterate` parameter follows the same
// rule as any other.
#[test]
fn issue_2_the_rest_of_the_variable_value_table_is_unchanged() {
    let body = r#"<xsl:template match="/">
          <xsl:variable name="tree"><xsl:if test="false()">x</xsl:if></xsl:variable>
          <xsl:value-of select="concat(boolean($tree), ' ', string-length($tree))"/>
        </xsl:template>"#;
    for version in ["1.0", "2.0", "3.0"] {
        check(version, body, "true 0");
    }
    let typed = r#"<xsl:variable name="g" as="xs:string*"/>
        <xsl:template match="/">
          <xsl:variable name="tree"><xsl:if test="false()">x</xsl:if></xsl:variable>
          <xsl:variable name="none" as="item()*"/>
          <xsl:value-of select="$tree instance of document-node(), empty($g), empty($none)"/>
        </xsl:template>"#;
    for version in ["2.0", "3.0"] {
        check(version, typed, "true true true");
    }
    check(
        "3.0",
        r#"<xsl:template match="/">
             <xsl:iterate select="1 to 2">
               <xsl:param name="previous"/>
               <xsl:value-of select="concat(boolean($previous), ' ', $previous instance of xs:string, '|')"/>
               <xsl:next-iteration><xsl:with-param name="previous" select="."/></xsl:next-iteration>
             </xsl:iterate>
           </xsl:template>"#,
        "false true|true false|",
    );
}

/// A stylesheet whose only rule for processing instructions has `pattern`, run over a document
/// holding `<?foo?>` and `<?choice?>`: `matched(target)` for each one it matches.
fn pi_matches(version: &str, pattern: &str) -> Result<String, XsltError> {
    let body = format!(
        r#"<xsl:template match="/"><xsl:apply-templates select="node()"/></xsl:template>
           <xsl:template match="{pattern}">matched(<xsl:value-of select="name()"/>)</xsl:template>"#
    );
    run(&stylesheet(version, &body), "<?foo?><?choice?><a/>")
}

// Regression test for cool-japan/oxixml#4: in a match pattern, as in an expression, XSLT 1.0
// behavior reads the literal of `processing-instruction('…')` as it stands, while XSLT 2.0 and
// later match the target `fn:normalize-space` makes of it — XML whitespace only.
#[test]
fn issue_4_pi_pattern_literal_follows_the_xpath_version() -> Result<(), XsltError> {
    for (pattern, xslt10, later) in [
        ("processing-instruction(' foo ')", "", "matched(foo)"),
        ("processing-instruction('&#9;foo&#10;')", "", "matched(foo)"),
        (
            "processing-instruction('foo')",
            "matched(foo)",
            "matched(foo)",
        ),
        // The bare `NCName` form is read the same way by every version.
        (
            "processing-instruction(foo)",
            "matched(foo)",
            "matched(foo)",
        ),
        (
            "processing-instruction()",
            "matched(foo)matched(choice)",
            "matched(foo)matched(choice)",
        ),
    ] {
        assert_eq!(pi_matches("1.0", pattern)?, xslt10, "1.0: {pattern}");
        for version in ["2.0", "3.0"] {
            assert_eq!(pi_matches(version, pattern)?, later, "{version}: {pattern}");
        }
    }
    Ok(())
}

// Regression test for cool-japan/oxixml#4: outside XSLT 1.0 behavior a literal that does not
// normalize to an `NCName` is the static type error `XPTY0004`; with XSLT 1.0 behavior it is
// accepted and, since no processing instruction in a namespace-well-formed document has such a
// target, matches nothing.
#[test]
fn issue_4_pi_pattern_literal_that_is_not_an_ncname() -> Result<(), XsltError> {
    for pattern in [
        "processing-instruction('se:choice')",
        "processing-instruction('foo bar')",
        "processing-instruction('')",
        // A no-break space is not XML whitespace, so `fn:normalize-space` keeps it.
        "processing-instruction('&#xA0;foo')",
    ] {
        for version in ["2.0", "3.0"] {
            match pi_matches(version, pattern) {
                Ok(output) => panic!("{version}: {pattern} compiled and gave {output:?}"),
                Err(error) => {
                    assert_eq!(error.code(), Some("XPTY0004"), "{version}: {error}");
                    assert_eq!(
                        error.phase(),
                        oxixml_xslt::ErrorPhase::Static,
                        "{version}: {error}"
                    );
                }
            }
        }
        assert_eq!(pi_matches("1.0", pattern)?, "", "1.0: {pattern}");
    }
    Ok(())
}

// Regression test for cool-japan/oxixml#4: an expression and a match pattern read the literal of
// `processing-instruction('…')` the same way. `fn:normalize-space` strips XML whitespace only, so
// a no-break space stays part of the target, which is then not an `NCName`: in XSLT 3.0 both the
// `select` and the `match` below are the static type error `XPTY0004`.
#[test]
fn issue_4_pi_literal_with_a_no_break_space_is_xpty0004_in_select_and_match_alike() {
    let literal = "'&#xA0;foo'";
    let select = format!(
        r#"<xsl:template match="/">
             <xsl:value-of select="count(/processing-instruction({literal}))"/>
           </xsl:template>"#
    );
    let pattern = format!(r#"<xsl:template match="processing-instruction({literal})"/>"#);
    for (side, body) in [("select", select), ("match", pattern)] {
        match Stylesheet::compile_str(&stylesheet("3.0", &body)) {
            Ok(_) => panic!("{side}: `{literal}` compiled"),
            Err(error) => {
                assert_eq!(error.code(), Some("XPTY0004"), "{side}: {error}");
                assert_eq!(
                    error.phase(),
                    oxixml_xslt::ErrorPhase::Static,
                    "{side}: {error}"
                );
            }
        }
    }
}

/// Compiles a stylesheet of `version` whose only template rule has `pattern`.
fn compile_pattern(version: &str, pattern: &str) -> Result<(), XsltError> {
    Stylesheet::compile_str(&stylesheet(
        version,
        &format!(r#"<xsl:template match="{pattern}"/>"#),
    ))
    .map(drop)
}

/// Applies templates to every node and attribute of `<?pi?><r x="1" y="2"><foo/><e/></r>`, with
/// one rule for `pattern` writing `[name]` for each node it matches.
fn kind_matches(version: &str, pattern: &str) -> Result<String, XsltError> {
    let body = format!(
        r#"<xsl:template match="/"><xsl:apply-templates select="//node() | //@*"/></xsl:template>
           <xsl:template match="{pattern}">[<xsl:value-of select="name()"/>]</xsl:template>
           <xsl:template match="node() | @*" priority="-9"/>"#
    );
    run(
        &stylesheet(version, &body),
        r#"<?pi?><r x="1" y="2"><foo/><e/></r>"#,
    )
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: a kind test whose
// argument never closes — a missing `)`, or a string literal left open so that it swallows the
// `)` — is a pattern syntax error, `XTSE0340`. It used to be read as the same test with no
// argument, so `element(foo` matched every element and `processing-instruction('foo)` every
// processing instruction.
#[test]
fn issue_4_unterminated_kind_test_argument_is_xtse0340() {
    for pattern in [
        "processing-instruction('foo)",
        "processing-instruction(&quot;foo)",
        "processing-instruction(foo",
        "element(foo",
        "element(",
        "attribute('x",
        "attribute(x",
        "schema-element(foo",
        "schema-attribute(x",
        "document-node(element(foo)",
        "document-node(",
        "comment(",
        "text(",
        "node(",
        "namespace-node(",
        "r/element(foo",
        "element(foo) | attribute('x",
    ] {
        for version in ["1.0", "3.0"] {
            match compile_pattern(version, pattern) {
                Ok(_) => panic!("{version}: `{pattern}` compiled"),
                Err(error) => {
                    assert_eq!(
                        error.code(),
                        Some("XTSE0340"),
                        "{version}: {pattern}: {error}"
                    );
                    assert_eq!(
                        error.phase(),
                        oxixml_xslt::ErrorPhase::Static,
                        "{version}: {pattern}: {error}"
                    );
                }
            }
        }
    }
}

// Regression test for the same defect: the terminated forms compile as before and still match
// what they matched.
#[test]
fn issue_4_terminated_kind_tests_still_compile_and_match() -> Result<(), XsltError> {
    for pattern in [
        "processing-instruction('pi')",
        "processing-instruction(pi)",
        "processing-instruction()",
        "element(foo)",
        "element()",
        "element(*)",
        "attribute(x)",
        "attribute(*)",
        "attribute()",
        "document-node(element(r))",
        "document-node()",
        "comment()",
        "text()",
        "node()",
        "namespace-node()",
        "r/element(foo)",
        "element(foo)[1]",
        "element(foo) | attribute(x)",
    ] {
        for version in ["1.0", "3.0"] {
            if let Err(error) = compile_pattern(version, pattern) {
                panic!("{version}: `{pattern}` no longer compiles: {error}");
            }
        }
    }
    for (pattern, expected) in [
        ("processing-instruction('pi')", "[pi]"),
        ("element(foo)", "[foo]"),
        ("element()", "[r][foo][e]"),
        ("attribute(x)", "[x]"),
        ("attribute(*)", "[x][y]"),
        ("r/element(foo)", "[foo]"),
        ("element(foo) | attribute(x)", "[x][foo]"),
    ] {
        for version in ["1.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    // A comment can hold a parenthesis that the step scanner does not see past. Such a pattern
    // used to become `element()`; it now compiles through the expression path, which reads the
    // comment.
    assert_eq!(kind_matches("3.0", "element(foo (: ( :))")?, "[foo]");
    Ok(())
}

/// Asserts that `result` is the static error `code`.
fn assert_static_error<T: std::fmt::Debug>(result: Result<T, XsltError>, code: &str, what: &str) {
    match result {
        Ok(value) => panic!("{what}: expected {code}, got {value:?}"),
        Err(error) => {
            assert_eq!(error.code(), Some(code), "{what}: {error}");
            assert_eq!(
                error.phase(),
                oxixml_xslt::ErrorPhase::Static,
                "{what}: {error}"
            );
        }
    }
}

// Regression test for cool-japan/oxixml#4: only XML white space — the `S` production — may stand
// between the parentheses of `processing-instruction(…)` and its literal. A no-break space or an
// ideographic space there is not white space at all. The XPath parser refuses it in a `select`
// with `XPST0003`, and a match pattern now refuses it too, with `XTSE0340`, where it used to trim
// the character away and match `<?foo?>`. Both are static errors, under XSLT 1.0 behavior and in
// XSLT 3.0 alike.
#[test]
fn issue_4_a_non_xml_space_beside_a_pi_literal_is_a_static_error_in_select_and_match() {
    for argument in [
        "&#xA0;'foo'",
        "'foo'&#xA0;",
        "&#x3000;'foo'",
        "'foo'&#x3000;",
    ] {
        for version in ["1.0", "3.0"] {
            let select = format!(
                r#"<xsl:template match="/">
                     <xsl:value-of select="count(/processing-instruction({argument}))"/>
                   </xsl:template>"#
            );
            assert_static_error(
                Stylesheet::compile_str(&stylesheet(version, &select)).map(drop),
                "XPST0003",
                &format!("{version} select: processing-instruction({argument})"),
            );
            assert_static_error(
                compile_pattern(version, &format!("processing-instruction({argument})")),
                "XTSE0340",
                &format!("{version} match: processing-instruction({argument})"),
            );
        }
    }
}

// Regression test for the same defect in the other kind tests: their arguments pass through the
// same trimming, which now removes XML white space only, so a no-break space beside an element
// or attribute name is a pattern syntax error as well. XML white space — written here as
// character references, which attribute-value normalization keeps — is still allowed.
#[test]
fn issue_4_kind_test_arguments_are_trimmed_of_xml_white_space_only() -> Result<(), XsltError> {
    for pattern in [
        "element(&#xA0;foo)",
        "element(foo&#xA0;)",
        "element(&#x3000;*)",
        "attribute(&#xA0;x)",
        "schema-element(foo&#xA0;)",
        "document-node(&#xA0;element(r))",
        "processing-instruction(&#xA0;pi)",
    ] {
        for version in ["1.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                "XTSE0340",
                &format!("{version}: {pattern}"),
            );
        }
    }
    for (pattern, expected) in [
        ("element(&#x9;foo&#xA;)", "[foo]"),
        ("element( * )", "[r][foo][e]"),
        ("attribute(&#xD;&#xA;x )", "[x]"),
        ("processing-instruction(&#xA; pi&#x9;)", "[pi]"),
        ("processing-instruction( 'pi' )", "[pi]"),
    ] {
        for version in ["1.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    Ok(())
}

// Regression test for the same change: the name in a kind test's argument is now checked as an
// `EQName` before it is resolved, so an argument that is not one is a pattern syntax error.
// `element(foo bar)` used to compile and match nothing, and `attribute(foo bar)` was `XTSE0020`.
// The braced form of a name is still a name, and XML white space may stand between the
// `element` that `document-node(…)` holds and its parenthesis. (A `schema-element(…)` there is
// `XPST0008`, as it is on its own; see
// `issue_4_schema_element_and_schema_attribute_in_a_pattern_are_xpst0008`.)
#[test]
fn issue_4_a_kind_test_argument_that_is_not_a_name_is_xtse0340() -> Result<(), XsltError> {
    for pattern in ["element(foo bar)", "attribute(foo bar)", "element(xs:*)"] {
        for version in ["1.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                "XTSE0340",
                &format!("{version}: {pattern}"),
            );
        }
    }
    // The document node matches as `[]`: it has no name.
    for (pattern, expected) in [
        ("element(Q{}foo)", "[foo]"),
        ("document-node(element(r))", "[]"),
        ("document-node(element (r))", "[]"),
        ("document-node(element(e))", ""),
    ] {
        for version in ["1.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    Ok(())
}

/// Compiles a stylesheet of `version` whose only template writes the value of `expression`.
fn compile_select(version: &str, expression: &str) -> Result<(), XsltError> {
    Stylesheet::compile_str(&stylesheet(
        version,
        &format!(r#"<xsl:template match="/"><xsl:value-of select="{expression}"/></xsl:template>"#),
    ))
    .map(drop)
}

/// The value of `expression` in a stylesheet of `version`, over the document [`kind_matches`]
/// uses.
fn select_value(version: &str, expression: &str) -> Result<String, XsltError> {
    run(
        &stylesheet(
            version,
            &format!(
                r#"<xsl:template match="/"><xsl:value-of select="{expression}"/></xsl:template>"#
            ),
        ),
        r#"<?pi?><r x="1" y="2"><foo/><e/></r>"#,
    )
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: `schema-element(N)` and
// `schema-attribute(N)` name a declaration in the in-scope schema definitions, and this processor
// imports no schema, so a pattern holding either is the static error `XPST0008` (XPath 3.1
// §2.5.5.4 and §2.5.5.6), worded as the same test is in an expression. A pattern used to read
// them as `element(N)` and `attribute(N)`. The pattern grammar is that of XSLT 3.0 whatever the
// stylesheet's version, so a 1.0 stylesheet gets the same error. The argument is checked first:
// anything but a single name is `XTSE0340`, and a name with an unbound prefix `XTSE0280`.
#[test]
fn issue_4_schema_element_and_schema_attribute_in_a_pattern_are_xpst0008() -> Result<(), XsltError>
{
    for pattern in [
        "schema-element(foo)",
        "schema-attribute(x)",
        "@schema-attribute(x)",
        "attribute::schema-attribute(x)",
        "document-node(schema-element(r))",
        "document-node( schema-element (r) )",
        "r/schema-element(foo)",
        "schema-element(foo)[1]",
        "element(foo) | schema-element(e)",
        "(schema-element(foo))",
        "* except schema-element(foo)",
        "descendant::schema-element(foo)",
        "schema-element(Q{}foo)",
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                "XPST0008",
                &format!("{version}: {pattern}"),
            );
        }
    }
    match compile_pattern("3.0", "schema-attribute(x)") {
        Ok(()) => panic!("`schema-attribute(x)` compiled"),
        Err(error) => assert!(
            error
                .message()
                .contains("the attribute declaration `x` is not in scope"),
            "{error}"
        ),
    }
    for (pattern, code) in [
        ("schema-element(*)", "XTSE0340"),
        ("schema-element()", "XTSE0340"),
        ("schema-element(foo bar)", "XTSE0340"),
        ("schema-attribute(x&#xA0;)", "XTSE0340"),
        ("document-node(schema-element(*))", "XTSE0340"),
        ("schema-element(nope:foo)", "XTSE0280"),
    ] {
        for version in ["1.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                code,
                &format!("{version}: {pattern}"),
            );
        }
    }
    // An expression of a 2.0 or 3.0 stylesheet holding the same test is the same error.
    for expression in [
        "count(//schema-element(foo))",
        "count(//@schema-attribute(x))",
        "count(/self::document-node(schema-element(r)))",
    ] {
        for version in ["2.0", "3.0"] {
            assert_static_error(
                compile_select(version, expression),
                "XPST0008",
                &format!("{version} select: {expression}"),
            );
        }
    }
    // The tests that need no schema still match.
    for (pattern, expected) in [
        ("element(foo)", "[foo]"),
        ("attribute(x)", "[x]"),
        ("document-node(element(r))", "[]"),
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: the argument of
// `processing-instruction(…)` is a single `NCName` or a single string literal. Two literals side
// by side used to pass as one — the pattern took everything between the outermost quotes — so
// `processing-instruction('a' 'b')` compiled with XSLT 1.0 behavior and was `XPTY0004` in a 2.0 or
// 3.0 stylesheet. It is now the pattern syntax error `XTSE0340` in every version, as the same test
// is a syntax error in an expression. A doubled delimiter inside one literal still stands for the
// delimiter, as the expression parser reads it.
#[test]
fn issue_4_a_pi_test_takes_a_single_literal() -> Result<(), XsltError> {
    for argument in [
        "'a' 'b'",
        "'a','b'",
        "&quot;a&quot;'b'",
        "'a' b",
        "a 'b'",
        "a b",
    ] {
        let pattern = format!("processing-instruction({argument})");
        for version in ["1.0", "2.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, &pattern),
                "XTSE0340",
                &format!("{version}: {pattern}"),
            );
            assert_static_error(
                compile_select(version, &format!("count(//{pattern})")),
                "XPST0003",
                &format!("{version} select: {pattern}"),
            );
        }
    }
    // `'p''i'` is the one literal `p'i`: with XSLT 1.0 behavior a target no processing
    // instruction has, and in a 2.0 or 3.0 stylesheet not an `NCName` at all. A pattern has the
    // grammar of XSLT 3.0 in every stylesheet; an expression with XSLT 1.0 behavior has that of
    // XPath 1.0, whose `Literal ::= "'" [^']* "'"` (§3.7) cannot hold its own delimiter.
    let doubled = "processing-instruction('p''i')";
    assert_eq!(kind_matches("1.0", doubled)?, "", "1.0: {doubled}");
    assert_static_error(
        compile_select("1.0", &format!("count(//{doubled})")),
        "XPST0003",
        "1.0: a doubled quotation mark",
    );
    for version in ["2.0", "3.0"] {
        assert_static_error(
            compile_pattern(version, doubled),
            "XPTY0004",
            &format!("{version}: {doubled}"),
        );
        assert_static_error(
            compile_select(version, &format!("count(//{doubled})")),
            "XPTY0004",
            &format!("{version} select: {doubled}"),
        );
    }
    for pattern in [
        "processing-instruction('pi')",
        "processing-instruction(&quot;pi&quot;)",
        "processing-instruction( pi )",
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                "[pi]",
                "{version}: {pattern}"
            );
        }
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: `document-node(…)` holds
// nothing, or a single `element(…)` or `schema-element(…)` test (`DocumentTest`, XPath 3.1
// §2.5.4). Any other argument used to be read as an element name, so `document-node(r)` matched
// what `document-node(element(r))` matches; it is now the pattern syntax error `XTSE0340` in every
// version, as the same test is a syntax error in an expression.
#[test]
fn issue_4_document_node_holds_only_an_element_test() -> Result<(), XsltError> {
    for argument in [
        "r",
        "*",
        "text()",
        "attribute(x)",
        "document-node()",
        "element(r)x",
        "element(r), element(e)",
        "element(r) element(e)",
    ] {
        let pattern = format!("document-node({argument})");
        for version in ["1.0", "2.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, &pattern),
                "XTSE0340",
                &format!("{version}: {pattern}"),
            );
        }
        for version in ["2.0", "3.0"] {
            assert_static_error(
                compile_select(version, &format!("count(/self::{pattern})")),
                "XPST0003",
                &format!("{version} select: {pattern}"),
            );
        }
    }
    for (pattern, expected) in [
        ("document-node()", "[]"),
        ("document-node(element(r))", "[]"),
        ("document-node(&#x9;element&#xA;(r) )", "[]"),
        ("document-node(element(*))", "[]"),
        ("document-node(element(e))", ""),
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    Ok(())
}

// Regression test for the same defect: `document-node(E)` matches a document node whose one
// element child `E` matches (XPath 3.1 §2.5.5.2), in a pattern as in an expression. A document
// node with two element children used to match when either of them did.
#[test]
fn issue_4_a_document_test_matches_a_single_element_child() {
    let body = r#"<xsl:template match="/">
          <xsl:variable name="two"><r/><e/></xsl:variable>
          <xsl:variable name="one"><xsl:comment>c</xsl:comment><r/></xsl:variable>
          <xsl:apply-templates select="$two, $one" mode="m"/>
          <xsl:value-of select="$two instance of document-node(element(r)),
                                $one instance of document-node(element(r))"/>
        </xsl:template>
        <xsl:template match="document-node(element(r))" mode="m">[r]</xsl:template>
        <xsl:template match="document-node()" mode="m" priority="-9">[other]</xsl:template>"#;
    check("3.0", body, "[other][r]false true");
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: `node()`, `text()`,
// `comment()` and `namespace-node()` take no argument. One used to be ignored, so `node(x)`
// matched every node and `text(foo)` every text node; it is now `XTSE0340` in every version, as
// the same test is a syntax error in an expression.
#[test]
fn issue_4_a_kind_test_without_an_argument_list_refuses_an_argument() -> Result<(), XsltError> {
    for pattern in [
        "node(x)",
        "text(foo)",
        "comment('c')",
        "namespace-node(x)",
        "text( x )",
        "r/node(*)",
        "(node(x))",
        "* except text(foo)",
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                "XTSE0340",
                &format!("{version}: {pattern}"),
            );
        }
    }
    for expression in [
        "count(//node(x))",
        "count(//text(foo))",
        "count(//comment('c'))",
    ] {
        for version in ["1.0", "3.0"] {
            assert_static_error(
                compile_select(version, expression),
                "XPST0003",
                &format!("{version} select: {expression}"),
            );
        }
    }
    for (pattern, expected) in [
        ("node(&#x9;)", "[pi][r][foo][e]"),
        ("text( )", ""),
        ("comment((: none :))", ""),
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: the type name of
// `element(N, T)` and `attribute(N, T)` used to be skipped unread. It is now read as in an
// expression (XPath 3.1 §2.5.5.3 and §2.5.5.5): once XML white space is trimmed it must be an
// `EQName` — followed, in an element test only, by an optional `?` — or the pattern is
// `XTSE0340`; its prefix must be bound (`XTSE0280`); and it must name a type in scope, which
// without a schema import is one of XML Schema's built-in types, or the pattern is `XPST0008`.
#[test]
fn issue_4_the_type_name_of_an_element_or_attribute_test_is_read() {
    for pattern in [
        "element(foo, xs:string&#xA0;)",
        "element(foo, &#xA0;xs:string)",
        "element(foo, xs:string&#x3000;?)",
        "element(foo, xs:string &#xA0;?)",
        "element(foo, 1)",
        "element(foo, 'x')",
        "element(foo, xs:*)",
        "element(foo,)",
        "element(foo, ?)",
        "element(, xs:untyped)",
        "element(foo, xs:untyped, x)",
        "element(foo, xs:untyped??)",
        "attribute(x, xs:untypedAtomic?)",
        "attribute(x, xs:string&#xA0;)",
        "attribute(x,)",
        "attribute(x, xs:untypedAtomic, y)",
        "document-node(element(r, xs:untyped&#xA0;))",
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                "XTSE0340",
                &format!("{version}: {pattern}"),
            );
        }
    }
    for (pattern, code) in [
        ("element(foo, nope:t)", "XTSE0280"),
        ("element(foo, xs:nonesuch)", "XPST0008"),
        ("element(foo, untyped)", "XPST0008"),
        ("element(*, Q{urn:x}t)", "XPST0008"),
        ("attribute(x, xs:nonesuch)", "XPST0008"),
        ("document-node(element(r, xs:nonesuch))", "XPST0008"),
        ("* except element(foo, xs:nonesuch)", "XPST0008"),
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                code,
                &format!("{version}: {pattern}"),
            );
        }
    }
    // An expression holding the same test fails the same way, except that the XPath parser
    // reports a syntax error as `XPST0003`.
    for (expression, code) in [
        ("count(//element(foo, xs:string&#xA0;))", "XPST0003"),
        ("count(//@attribute(x, xs:untypedAtomic?))", "XPST0003"),
        ("count(//element(foo, xs:nonesuch))", "XPST0008"),
        ("count(//element(foo, untyped))", "XPST0008"),
    ] {
        for version in ["2.0", "3.0"] {
            assert_static_error(
                compile_select(version, expression),
                code,
                &format!("{version} select: {expression}"),
            );
        }
    }
}

// Regression test for the same defect: a pattern holding a type name matches what the same test
// selects in an expression. In a tree that was never validated every element is annotated
// `xs:untyped` and every attribute `xs:untypedAtomic`, so `element(foo, xs:string)` matches
// nothing — it used to match every `foo` element — while `element(foo, xs:untyped)` and
// `element(foo, xs:anyType)` match `foo`. The `?` changes nothing here, since such a tree has no
// nilled element.
#[test]
fn issue_4_a_typed_element_or_attribute_test_matches_by_type_annotation() -> Result<(), XsltError> {
    for (pattern, expected) in [
        ("element(foo, xs:untyped)", "[foo]"),
        ("element(foo, xs:anyType)", "[foo]"),
        ("element(foo, xs:untyped?)", "[foo]"),
        ("element(foo,&#x9;xs:untyped&#xA;?&#xD;)", "[foo]"),
        (
            "element(foo, Q{http://www.w3.org/2001/XMLSchema}untyped)",
            "[foo]",
        ),
        ("element(*, xs:untyped)", "[r][foo][e]"),
        ("element(foo, xs:string)", ""),
        ("attribute(x, xs:untypedAtomic)", "[x]"),
        ("attribute(*, xs:untypedAtomic)", "[x][y]"),
        ("attribute(x, xs:anyAtomicType)", "[x]"),
        ("attribute(x, xs:string)", ""),
        ("document-node(element(r, xs:untyped))", "[]"),
        ("document-node(element(r, xs:string))", ""),
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    for (expression, expected) in [
        ("count(//element(foo, xs:untyped))", "1"),
        ("count(//element(foo, xs:anyType))", "1"),
        ("count(//element(*, xs:untyped))", "3"),
        ("count(//element(foo, xs:string))", "0"),
        ("count(//@attribute(x, xs:untypedAtomic))", "1"),
        ("count(//@attribute(*, xs:untypedAtomic))", "2"),
        ("count(//@attribute(x, xs:anyAtomicType))", "1"),
        ("count(//@attribute(x, xs:string))", "0"),
        ("count(/self::document-node(element(r, xs:untyped)))", "1"),
    ] {
        for version in ["2.0", "3.0"] {
            assert_eq!(
                select_value(version, expression)?,
                expected,
                "{version} select: {expression}"
            );
        }
    }
    Ok(())
}

// Regression test for the same defect: a typed test takes the default priority XSLT 3.0 §6.5
// gives it — 0 for `element(*, T)`, 0.25 for `element(E, T)` and `attribute(A, T)`, and for
// `document-node(E)` the priority of `E` — where each used to take the priority of the same test
// without its type, and every document test −0.5. Each rule below used to tie with the one
// declared after it, which then won.
#[test]
fn issue_4_a_typed_kind_test_takes_its_default_priority() -> Result<(), XsltError> {
    let body = r#"<xsl:template match="/">
          <xsl:apply-templates select="/ | //foo | //e | //@x" mode="m"/>
        </xsl:template>
        <xsl:template match="document-node(element(r))" mode="m">[document-node(element(r))]</xsl:template>
        <xsl:template match="document-node()" mode="m">[document-node()]</xsl:template>
        <xsl:template match="element(foo, xs:untyped)" mode="m">[element(foo, xs:untyped)]</xsl:template>
        <xsl:template match="foo" mode="m">[foo]</xsl:template>
        <xsl:template match="element(*, xs:untyped)" mode="m">[element(*, xs:untyped)]</xsl:template>
        <xsl:template match="*" mode="m">[*]</xsl:template>
        <xsl:template match="attribute(x, xs:untypedAtomic)" mode="m">[attribute(x, xs:untypedAtomic)]</xsl:template>
        <xsl:template match="@x" mode="m">[@x]</xsl:template>"#;
    for version in ["1.0", "2.0", "3.0"] {
        assert_eq!(
            run(
                &stylesheet(version, body),
                r#"<r x="1" y="2"><foo/><e/></r>"#
            )?,
            concat!(
                "[document-node(element(r))][attribute(x, xs:untypedAtomic)]",
                "[element(foo, xs:untyped)][element(*, xs:untyped)]"
            ),
            "{version}"
        );
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: only XML white space —
// the `S` production — separates the tokens of a pattern, as XPath 3.1 §A.2.4.1 has it for an
// expression. A no-break space, an ideographic space, a line separator or a next-line character
// between two steps, around a `|` or at either end used to be skipped as white space, so
// `r&#xA0;/foo` matched what `r/foo` matches. It is now the pattern syntax error `XTSE0340`, with
// XSLT 1.0 behavior and in 2.0 and 3.0 alike, as the same text is a syntax error in an expression.
// XML white space — written as character references, which attribute-value normalization keeps —
// still separates tokens.
#[test]
fn issue_4_only_xml_white_space_separates_pattern_tokens() -> Result<(), XsltError> {
    for pattern in [
        "r&#xA0;/foo",
        "r/&#xA0;foo",
        "r&#xA0;//foo",
        "foo&#xA0;|&#xA0;e",
        "foo&#x3000;|e",
        "foo&#x2028;|e",
        "foo&#x85;|e",
        "foo&#xA0;union&#xA0;e",
        "&#xA0;foo",
        "foo&#xA0;",
        "foo[1]&#xA0;",
        "@&#xA0;x",
        "child::&#xA0;foo",
        "element&#xA0;(foo)",
        "key('k',&#xA0;'v')",
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_static_error(
                compile_pattern(version, pattern),
                "XTSE0340",
                &format!("{version}: {pattern}"),
            );
        }
    }
    for expression in [
        "count(r&#xA0;/foo)",
        "count(foo&#xA0;|&#xA0;e)",
        "count(&#xA0;foo)",
    ] {
        for version in ["1.0", "3.0"] {
            assert_static_error(
                compile_select(version, expression),
                "XPST0003",
                &format!("{version} select: {expression}"),
            );
        }
    }
    for (pattern, expected) in [
        ("r&#x9;/&#xA;foo", "[foo]"),
        ("r&#xD;//&#x9;foo", "[foo]"),
        ("&#xA;foo&#x9;|&#xD;&#xA;e&#x20;", "[foo][e]"),
        ("foo&#x9;union&#xA;e", "[foo][e]"),
        ("@&#x9;x", "[x]"),
        ("child::&#xA;foo", "[foo]"),
        ("foo[1]&#x9;", "[foo]"),
        ("element&#x9;(foo)", "[foo]"),
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            assert_eq!(
                kind_matches(version, pattern)?,
                expected,
                "{version}: {pattern}"
            );
        }
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#4: `document-node(E)` matches
// a document node that holds exactly one element, which `E` matches, and otherwise nothing but
// comments and processing instructions (XPath 3.1 §2.5.5.2). A temporary tree may hold text beside
// its element — white space only included — and then it matches no `document-node(E)`, in a
// pattern and in an expression alike. Both used to look at the element children alone, so a tree
// holding text and `<r/>` matched `document-node(element(r))`.
#[test]
fn issue_4_a_document_test_with_an_element_test_admits_no_text_child() -> Result<(), XsltError> {
    let comment = "<xsl:comment>c</xsl:comment>";
    let instruction = r#"<xsl:processing-instruction name="p">x</xsl:processing-instruction>"#;
    for (content, matches) in [
        ("<r/>".to_owned(), true),
        (format!("{comment}<r/>{instruction}"), true),
        (format!("{instruction}<r>t</r>{comment}"), true),
        ("<xsl:text>t</xsl:text><r/>".to_owned(), false),
        ("<r/><xsl:text>t</xsl:text>".to_owned(), false),
        ("<xsl:text> </xsl:text><r/>".to_owned(), false),
        (format!("{comment}<xsl:text>&#xA;</xsl:text><r/>"), false),
        ("<r/><r/>".to_owned(), false),
    ] {
        let body = format!(
            r#"<xsl:variable name="tree">{content}</xsl:variable>
               <xsl:template match="/">
                 <xsl:value-of select="$tree instance of document-node(element(r))"/>
                 <xsl:text> </xsl:text>
                 <xsl:apply-templates select="$tree" mode="m"/>
               </xsl:template>
               <xsl:template match="document-node(element(r))" mode="m">[document-node(element(r))]</xsl:template>
               <xsl:template match="document-node()" mode="m">[document-node()]</xsl:template>"#
        );
        let expected = if matches {
            "true [document-node(element(r))]"
        } else {
            "false [document-node()]"
        };
        for version in ["2.0", "3.0"] {
            assert_eq!(
                run(&stylesheet(version, &body), "<a/>")?,
                expected,
                "{version}: {content}"
            );
        }
    }
    Ok(())
}
