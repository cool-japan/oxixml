//! Regression tests for cool-japan/oxixml#2 and #4, driven through `version="1.0"` stylesheets.
//!
//! A stylesheet that declares `version="1.0"` compiles every expression in it as XPath 1.0, so the
//! two XPath 1.0 rules those issues are about reach it unchanged:
//!
//! * #2 — a general comparison with an *empty* node-set (`@x != 'y'` on an element with no `@x`)
//!   is false, because [XPath 1.0 §3.4](https://www.w3.org/TR/xpath-10/#booleans) makes it true
//!   only if some node of the set satisfies it; against a boolean the node-set is converted with
//!   `boolean()` instead;
//! * #4 — `processing-instruction(Literal)` takes any literal
//!   ([§2.3](https://www.w3.org/TR/xpath-10/#NT-NodeTest)); one that is not an `NCName` matches
//!   nothing rather than failing to compile.

use oxixml_infoset::Tree;
use oxixml_xslt::{Stylesheet, XsltError};

/// Wraps a body in a stylesheet of the given version that omits the XML declaration.
fn stylesheet(version: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:output method="text"/>
             {body}
           </xsl:stylesheet>"#
    )
}

/// Transforms `source` with a stylesheet of `version` built from `body`.
fn run(version: &str, body: &str, source: &str) -> Result<String, XsltError> {
    let compiled = Stylesheet::compile_str(&stylesheet(version, body))?;
    let tree = Tree::parse_str(source)
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    compiled.transform_to_string(&tree.root())
}

/// Asserts that an XSLT 1.0 transformation writes exactly `expected`.
fn check(body: &str, source: &str, expected: &str) {
    match run("1.0", body, source) {
        Ok(actual) => assert_eq!(actual, expected, "stylesheet body: {body} over {source}"),
        Err(error) => panic!("{error} (stylesheet body: {body} over {source})"),
    }
}

/// A template for `/` that writes the string value of the expression `select`.
fn value_of(select: &str) -> String {
    let escaped = select
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;");
    format!(r#"<xsl:template match="/"><xsl:value-of select="{escaped}"/></xsl:template>"#)
}

// --- #2: comparisons with an empty node-set ----------------------------------------------------

#[test]
fn issue_2_xslt_10_not_equal_on_a_missing_attribute_is_false() {
    let body = value_of("boolean(/a/@x != 'y')");
    check(&body, "<a/>", "false");
    // With the attribute present the comparison is the ordinary one.
    check(&body, r#"<a x="z"/>"#, "true");
    check(&body, r#"<a x="y"/>"#, "false");
}

#[test]
fn issue_2_xslt_10_a_test_on_a_missing_attribute_does_not_fire() {
    // The shape of an S1000D business rule: report whatever is *not* the allowed value.
    let body = concat!(
        r#"<xsl:template match="/"><xsl:apply-templates select="a"/></xsl:template>"#,
        r#"<xsl:template match="a"><xsl:if test="@x != 'y'">fired</xsl:if></xsl:template>"#,
    );
    check(body, "<a/>", "");
    check(body, r#"<a x="z"/>"#, "fired");
    check(body, r#"<a x="y"/>"#, "");
}

#[test]
fn issue_2_xslt_10_every_comparison_with_a_missing_attribute_is_false_except_against_false() {
    for (select, expected) in [
        ("/a/@x = 'y'", "false"),
        ("/a/@x != 'y'", "false"),
        ("/a/@x = ''", "false"),
        ("/a/@x != ''", "false"),
        ("/a/@x = 0", "false"),
        ("/a/@x != 0", "false"),
        ("/a/@x < 1", "false"),
        ("/a/@x = /a/@z", "false"),
        ("/a/@x != /a/@z", "false"),
        // A boolean on the other side converts the node-set with `boolean()` instead.
        ("/a/@x = false()", "true"),
        ("/a/@x != false()", "false"),
        ("/a/@x = true()", "false"),
        ("/a/@x != true()", "true"),
        ("/a/@x < true()", "true"),
    ] {
        check(&value_of(select), "<a/>", expected);
    }
}

#[test]
fn issue_2_xslt_10_an_empty_variable_is_not_an_empty_node_set() {
    // `<xsl:variable name="e"/>` is the empty string (XSLT 1.0 §11.2), and a variable with content
    // is a tree: either way it has a string value, so the comparisons below are about that
    // string. They are not about an empty node-set, against which `=` and `!=` are both false.
    let body = concat!(
        r#"<xsl:variable name="e"/>"#,
        r#"<xsl:variable name="t"><x/></xsl:variable>"#,
        r#"<xsl:template match="/">"#,
        r#"<xsl:value-of select="$e = ''"/>,"#,
        r#"<xsl:value-of select="$e != 'y'"/>,"#,
        r#"<xsl:value-of select="$t = ''"/>,"#,
        r#"<xsl:value-of select="$t != 'y'"/>"#,
        r#"</xsl:template>"#,
    );
    check(body, "<a/>", "true,true,true,true");
}

#[test]
fn issue_2_xslt_10_a_variable_bound_to_a_missing_attribute_is_an_empty_node_set() {
    // `select="a/@x"` is the empty node-set without an `@x`, and the variable keeps it: comparing
    // `$n` is comparing that node-set, in a global declaration and in a local one alike.
    let body = concat!(
        r#"<xsl:variable name="g" select="/a/@x"/>"#,
        r#"<xsl:template match="/">"#,
        r#"<xsl:variable name="n" select="a/@x"/>"#,
        r#"<xsl:value-of select="$g = ''"/>,"#,
        r#"<xsl:value-of select="$g != 'y'"/>,"#,
        r#"<xsl:value-of select="$n = ''"/>,"#,
        r#"<xsl:value-of select="$n != 'y'"/>,"#,
        r#"<xsl:value-of select="$n = false()"/>"#,
        r#"</xsl:template>"#,
    );
    check(body, "<a/>", "false,false,false,false,true");
    check(body, r#"<a x="z"/>"#, "false,true,false,true,false");
}

#[test]
fn issue_2_xslt_10_a_key_with_no_match_is_an_empty_node_set() {
    let body = concat!(
        r#"<xsl:key name="k" match="b" use="@id"/>"#,
        r#"<xsl:template match="/">"#,
        r#"<xsl:value-of select="key('k', 'nope') = ''"/>,"#,
        r#"<xsl:value-of select="key('k', 'nope') != ''"/>,"#,
        r#"<xsl:value-of select="key('k', 'nope') = false()"/>,"#,
        r#"<xsl:value-of select="key('k', '1') = 't'"/>"#,
        r#"</xsl:template>"#,
    );
    check(body, r#"<a><b id="1">t</b></a>"#, "false,false,true,true");
}

#[test]
fn issue_2_xslt_10_a_parameter_passed_an_empty_node_set_stays_one() {
    let body = concat!(
        r#"<xsl:template match="/">"#,
        r#"<xsl:call-template name="show"><xsl:with-param name="p" select="/nope"/></xsl:call-template>"#,
        r#"</xsl:template>"#,
        r#"<xsl:template name="show"><xsl:param name="p"/>"#,
        r#"<xsl:value-of select="$p = ''"/>,"#,
        r#"<xsl:value-of select="$p != ''"/>,"#,
        r#"<xsl:value-of select="boolean($p)"/>"#,
        r#"</xsl:template>"#,
    );
    check(body, "<a/>", "false,false,false");
}

#[test]
fn issue_2_xslt_10_functions_that_answer_a_string_keep_answering_the_empty_string() {
    // These return the zero-length *string* for "nothing", never an empty node-set, so `= ''`
    // keeps holding for them.
    for select in [
        "system-property('xsl:nope') = ''",
        "system-property('nope') = ''",
        "unparsed-entity-uri('nope') = ''",
        "generate-id(/nope) = ''",
        "name(/nope) = ''",
        "local-name(/nope) = ''",
        "namespace-uri(/nope) = ''",
        "name() = ''",
        "string(/nope) = ''",
        "normalize-space(/nope) = ''",
        "substring-before('abc', 'z') = ''",
        "substring-after('abc', 'z') = ''",
        "concat(/nope, '') = ''",
        "translate(/nope, 'a', 'b') = ''",
    ] {
        check(&value_of(select), "<a/>", "true");
    }
}

/// XSLT 1.0 §11.2: a parameter with no `select` and no content defaults to the empty *string*, so
/// `$p = ''` and `$p != 'x'` both hold when nothing is supplied for it — as they do in libxslt.
#[test]
fn issue_2_xslt_10_an_unsupplied_global_parameter_with_no_default_is_the_empty_string() {
    let body = concat!(
        r#"<xsl:param name="gp"/>"#,
        r#"<xsl:template match="/">"#,
        r#"<xsl:value-of select="$gp = ''"/>,"#,
        r#"<xsl:value-of select="$gp != 'x'"/>,"#,
        r#"<xsl:value-of select="string-length($gp)"/>,"#,
        r#"<xsl:value-of select="boolean($gp)"/>"#,
        r#"</xsl:template>"#,
    );
    check(body, "<a/>", "true,true,0,false");
}

// --- #4: processing-instruction(Literal) -------------------------------------------------------

#[test]
fn issue_4_xslt_10_a_non_ncname_processing_instruction_literal_compiles_and_selects_nothing() {
    check(
        &value_of("count(/a/processing-instruction('se:choice'))"),
        "<a/>",
        "0",
    );
    check(
        &value_of("count(/a/processing-instruction(\"se:choice\"))"),
        "<a><?foo bar?></a>",
        "0",
    );
}

#[test]
fn issue_4_xslt_10_the_processing_instruction_literal_is_compared_as_written() {
    let source = "<a><?foo bar?></a>";
    check(
        &value_of("count(/a/processing-instruction('foo'))"),
        source,
        "1",
    );
    // XPath 1.0 strips nothing from the literal.
    check(
        &value_of("count(/a/processing-instruction(' foo '))"),
        source,
        "0",
    );
}

#[test]
fn issue_4_xslt_10_a_pattern_with_a_non_ncname_literal_compiles_and_matches_nothing() {
    let body = concat!(
        r#"<xsl:template match="/"><xsl:apply-templates select="/a/node()"/></xsl:template>"#,
        r#"<xsl:template match="processing-instruction('se:choice')">matched</xsl:template>"#,
    );
    // The built-in rule for a processing instruction writes nothing.
    check(body, "<a><?foo bar?></a>", "");
}

#[test]
fn issue_4_later_stylesheet_versions_still_require_an_ncname_literal() {
    // XSLT 2.0 and 3.0 compile their expressions as XPath 2.0 and later, where a literal that is
    // not an `NCName` is the type error XPTY0004 — a static error here.
    let body = value_of("count(/a/processing-instruction('se:choice'))");
    for version in ["2.0", "3.0"] {
        assert!(
            run(version, &body, "<a/>").is_err(),
            "version {version} must reject the literal"
        );
    }
    // The NCName form of the same test is fine in every version.
    let body = value_of("count(/a/processing-instruction('foo'))");
    for version in ["1.0", "2.0", "3.0"] {
        assert_eq!(
            run(version, &body, "<a><?foo bar?></a>").ok().as_deref(),
            Some("1"),
            "version {version}"
        );
    }
}
