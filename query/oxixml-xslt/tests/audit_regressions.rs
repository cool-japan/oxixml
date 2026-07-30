//! Regression tests for the audit findings against `oxixml-xslt`.
//!
//! * `xsl:key`'s `collation` and `composite` attributes were validated and stored but never
//!   read at run time, so the index was keyed on raw strings;
//! * `xsl:sort case-order` was inert under the processor's default (code point) collation,
//!   because it was only consulted for strings the collation already called equal.

use oxixml_infoset::Tree;
use oxixml_xsd::TimezoneOffset;
use oxixml_xslt::{Parameters, Stylesheet, XsltError};

const UCA_PRIMARY: &str = "http://www.w3.org/2013/collation/UCA?lang=en;strength=primary";

fn stylesheet(body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                          xmlns:xs="http://www.w3.org/2001/XMLSchema"
                          exclude-result-prefixes="xs">
             <xsl:output omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    )
}

fn run(body: &str, source: &str) -> Result<String, XsltError> {
    let compiled = Stylesheet::compile_str(&stylesheet(body))?;
    let tree = Tree::parse_str(source)
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    compiled.transform_to_string(&tree.root())
}

fn run_with_parameters(
    body: &str,
    source: &str,
    parameters: &Parameters,
) -> Result<String, XsltError> {
    let compiled = Stylesheet::compile_str(&stylesheet(body))?;
    let tree = Tree::parse_str(source)
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    Ok(compiled
        .transform_with(&tree.root(), parameters)?
        .into_string())
}

fn check(body: &str, source: &str, expected: &str) {
    match run(body, source) {
        Ok(actual) => assert_eq!(actual, expected, "stylesheet body: {body}"),
        Err(error) => panic!("{error} (stylesheet body: {body})"),
    }
}

// --- xsl:key collation -------------------------------------------------------------------------

#[test]
fn a_key_collation_decides_which_values_match() {
    check(
        &format!(
            r#"<xsl:key name="k" match="a" use="@id" collation="{UCA_PRIMARY}"/>
               <xsl:template match="/"><xsl:value-of select="count(key('k','a'))"/></xsl:template>"#
        ),
        "<r><a id='A'/><a id='a'/></r>",
        "2",
    );
}

#[test]
fn a_key_without_a_collation_still_matches_by_code_point() {
    check(
        r#"<xsl:key name="k" match="a" use="@id"/>
           <xsl:template match="/"><xsl:value-of select="count(key('k','a'))"/></xsl:template>"#,
        "<r><a id='A'/><a id='a'/></r>",
        "1",
    );
}

// --- xsl:key composite -------------------------------------------------------------------------

#[test]
fn a_composite_key_is_not_matched_by_one_of_its_components() {
    check(
        r#"<xsl:key name="k" match="a" use="(@p,@q)" composite="yes"/>
           <xsl:template match="/"><xsl:value-of select="count(key('k','a'))"/></xsl:template>"#,
        "<r><a p='a' q='b'/></r>",
        "0",
    );
}

#[test]
fn a_composite_key_matches_the_whole_sequence() {
    check(
        r#"<xsl:key name="k" match="a" use="(@p,@q)" composite="yes"/>
           <xsl:template match="/"><xsl:value-of select="count(key('k',('a','b')))"/></xsl:template>"#,
        "<r><a p='a' q='b'/></r>",
        "1",
    );
}

#[test]
fn a_composite_key_distinguishes_the_component_order() {
    check(
        r#"<xsl:key name="k" match="a" use="(@p,@q)" composite="yes"/>
           <xsl:template match="/"><xsl:value-of select="count(key('k',('b','a')))"/></xsl:template>"#,
        "<r><a p='a' q='b'/></r>",
        "0",
    );
}

#[test]
fn a_non_composite_key_still_files_each_item_separately() {
    check(
        r#"<xsl:key name="k" match="a" use="(@p,@q)"/>
           <xsl:template match="/"><xsl:value-of
              select="count(key('k','a')), count(key('k','b')), count(key('k',('a','b')))"/></xsl:template>"#,
        "<r><a p='a' q='b'/></r>",
        "1 1 1",
    );
}

// --- xsl:sort case-order -----------------------------------------------------------------------

#[test]
fn case_order_lower_first_puts_lower_case_first_under_the_default_collation() {
    check(
        r#"<xsl:template match="/r"><xsl:for-each select="a">
             <xsl:sort select="@k" case-order="lower-first"/>
             <xsl:value-of select="@k"/></xsl:for-each></xsl:template>"#,
        "<r><a k='A'/><a k='a'/></r>",
        "aA",
    );
}

#[test]
fn case_order_upper_first_puts_upper_case_first_under_the_default_collation() {
    check(
        r#"<xsl:template match="/r"><xsl:for-each select="a">
             <xsl:sort select="@k" case-order="upper-first"/>
             <xsl:value-of select="@k"/></xsl:for-each></xsl:template>"#,
        "<r><a k='a'/><a k='A'/></r>",
        "Aa",
    );
}

#[test]
fn case_order_keeps_distinct_letters_in_order() {
    check(
        r#"<xsl:template match="/r"><xsl:for-each select="a">
             <xsl:sort select="@k" case-order="lower-first"/>
             <xsl:value-of select="@k"/></xsl:for-each></xsl:template>"#,
        "<r><a k='B'/><a k='a'/><a k='b'/><a k='A'/></r>",
        "aAbB",
    );
}

#[test]
fn without_case_order_the_code_point_collation_is_unchanged() {
    check(
        r#"<xsl:template match="/r"><xsl:for-each select="a">
             <xsl:sort select="@k"/>
             <xsl:value-of select="@k"/></xsl:for-each></xsl:template>"#,
        "<r><a k='a'/><a k='B'/></r>",
        "Ba",
    );
}

// --- dynamic errors inside a pattern ------------------------------------------------------------

/// XSLT 3.0 §5.5.3 lets a processor treat a dynamic error raised while matching a pattern as a
/// non-match. Now that the XPath layer raises `FORG0001` for a non-numeric `xs:untypedAtomic`
/// operand of a numeric comparison — instead of silently substituting `NaN` — the pattern
/// `*[.=117]` would otherwise abort a transformation over any document holding non-numeric text.
#[test]
fn a_value_error_in_a_pattern_is_a_non_match() {
    check(
        r#"<xsl:template match="/"><out><xsl:apply-templates select="//*"/></out></xsl:template>
           <xsl:template match="*[.=117]">[<xsl:value-of select="."/>]</xsl:template>
           <xsl:template match="*"/>"#,
        "<r><a>qqe</a><b>117</b></r>",
        "<out>[117]</out>",
    );
}

/// An `XT…` error keeps its meaning: a circular `xsl:key` is still `XTDE0640`, not a non-match.
#[test]
fn a_stylesheet_error_in_a_pattern_is_still_reported() {
    let body = r#"<xsl:key name="k" match="a[key('k','x')]" use="@id"/>
                  <xsl:template match="/"><xsl:value-of select="count(key('k','x'))"/></xsl:template>"#;
    let error = run(body, "<r><a id='x'/></r>").expect_err("a circular key is XTDE0640");
    assert_eq!(error.code(), Some("XTDE0640"));
}

// --- implicit timezone in xsl:sort --------------------------------------------------------------
//
// F&O 3.1 §10.4.4 reads a date/time sort key with no timezone in the *dynamic context's*
// implicit timezone before comparing, exactly as the `lt` operator would — XSLT 3.0 §13.1
// defines an untyped sort key's ordering in terms of that same operator. `Parameters` has no way
// to set a non-UTC implicit timezone until this fix, so the test also exercises that new knob.

const SORT_BY_TYPED_DATE_TIME: &str = r#"
    <xsl:template match="/r"><xsl:for-each select="a">
      <xsl:sort select="xs:dateTime(@d)"/>
      <xsl:value-of select="@id"/>
    </xsl:for-each></xsl:template>"#;

const TWO_DATE_TIMES: &str =
    "<r><a id='X' d='2000-01-01T00:00:00'/><a id='Y' d='2000-01-01T01:00:00Z'/></r>";

#[test]
fn sort_by_a_date_time_key_compares_values_not_lexical_text() {
    // A denotes 1999-12-31T23:00:00Z and B denotes 1999-12-31T23:30:00Z, so A is the *earlier*
    // instant and must sort first. Lexically, though, "1999-12-31T23:30:00Z" < "2000-01-01T…" —
    // comparing the raw text would put B first instead, so this pair only sorts correctly when
    // the key is the typed `xs:dateTime` value, not its spelling.
    check(
        SORT_BY_TYPED_DATE_TIME,
        "<r><a id='A' d='2000-01-01T00:00:00+01:00'/><a id='B' d='1999-12-31T23:30:00Z'/></r>",
        "AB",
    );
}

#[test]
fn sort_by_a_date_time_key_reads_a_floating_value_in_the_context_implicit_timezone() {
    // Under -05:00 the floating value X reads as 2000-01-01T05:00:00Z, four hours *after* Y's
    // 2000-01-01T01:00:00Z, so the order reverses relative to the UTC-default case above.
    let parameters =
        Parameters::new().with_implicit_timezone(TimezoneOffset::new(-300).expect("valid offset"));
    let actual = run_with_parameters(SORT_BY_TYPED_DATE_TIME, TWO_DATE_TIMES, &parameters)
        .expect("the transformation succeeds");
    assert_eq!(
        actual, "YX",
        "xsl:sort must use the context's implicit timezone, not hardcode UTC"
    );
}
