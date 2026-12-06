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
// The braced form of a name is still a name, and the `schema-element(…)` that `document-node(…)`
// may hold is read as `element(…)`, as it is on its own, instead of as a name that matched
// nothing.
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
        ("document-node(schema-element(r))", "[]"),
        ("document-node(schema-element (r))", "[]"),
        ("document-node(element (r))", "[]"),
        ("document-node(schema-element(e))", ""),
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
