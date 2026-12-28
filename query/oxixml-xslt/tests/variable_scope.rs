//! Which variables an expression may refer to: XSLT 3.0 §9.9. A reference to any other is the
//! static error `XPST0008` (XPath 3.1 §3.1.2), wherever it is written and whether or not it would
//! ever be evaluated.

use oxixml_infoset::Tree;
use oxixml_xslt::{Stylesheet, XsltError};

/// The result of a stylesheet with `body` over `<r><a/></r>`, or the phase and the code of the
/// error it raises.
fn outcome(body: &str) -> String {
    let text = format!(
        r##"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:err="http://www.w3.org/2005/xqt-errors" xmlns:f="urn:f" exclude-result-prefixes="#all"><xsl:output method="text"/>{body}</xsl:stylesheet>"##
    );
    let code = |error: XsltError| error.code().unwrap_or("no code").to_owned();
    let compiled = match Stylesheet::compile_str(&text) {
        Ok(compiled) => compiled,
        Err(error) => return format!("static {}", code(error)),
    };
    let source = Tree::parse_str("<r><a/></r>").expect("well-formed");
    match compiled.transform_to_string(&source.root()) {
        Ok(output) => output,
        Err(error) => format!("dynamic {}", code(error)),
    }
}

/// `body` in a template rule for the document node.
fn within(body: &str) -> String {
    outcome(&format!(
        r#"<xsl:variable name="g" select="'g'"/><xsl:template match="/">{body}</xsl:template>"#
    ))
}

#[test]
fn an_undeclared_variable_in_a_pattern_is_a_static_error() {
    // None of these patterns is ever matched against a node that gets as far as the reference.
    for declaration in [
        r#"<xsl:template match="zz[$nope]"/>"#,
        r#"<xsl:template match="zz[a[$nope]]/b"/>"#,
        r#"<xsl:template match="(zz | yy)[@x = $nope]"/>"#,
        r#"<xsl:template match="$nope"/>"#,
        r#"<xsl:template match="id($nope)"/>"#,
        r#"<xsl:key name="k" match="zz[$nope]" use="'1'"/>"#,
        r#"<xsl:key name="k" match="zz" use="$nope"/>"#,
        r#"<xsl:template name="n"><xsl:number count="zz[$nope]"/></xsl:template>"#,
        r#"<xsl:template name="n"><xsl:number from="zz[$nope]"/></xsl:template>"#,
        r#"<xsl:template name="n"><xsl:for-each-group select="*" group-starting-with="zz[$nope]"/></xsl:template>"#,
    ] {
        assert_eq!(
            outcome(&format!(
                r#"<xsl:template match="/">ok</xsl:template>{declaration}"#
            )),
            "static XPST0008",
            "{declaration}"
        );
        // The same declaration compiles when the variable is a global one, though a later one.
        let declared = format!(
            r#"<xsl:template match="/">ok</xsl:template>{declaration}<xsl:variable name="nope" select="()"/>"#
        );
        assert_eq!(outcome(&declared), "ok", "{declaration}");
    }
}

#[test]
fn an_undeclared_variable_in_any_expression_is_a_static_error() {
    for instruction in [
        r#"<xsl:value-of select="$nope"/>"#,
        r#"<xsl:if test="false()"><xsl:value-of select="$nope"/></xsl:if>"#,
        r#"<a b="{$nope}"/>"#,
        r#"<xsl:value-of select="for $x in 1 return $x + $nope"/>"#,
        r#"<xsl:value-of select="(for $x in 1 return $x) + $x"/>"#,
        r#"<xsl:for-each select="a"><xsl:sort select="$nope"/></xsl:for-each>"#,
    ] {
        assert_eq!(within(instruction), "static XPST0008", "{instruction}");
    }
    assert_eq!(
        within(r#"<xsl:value-of select="for $x in 1 to 3 return $x"/>"#),
        "1 2 3"
    );
}

/// "A local variable binding element is visible for all following siblings and their
/// descendants", and "The binding is not visible for the `xsl:variable` or `xsl:param` element
/// itself."
#[test]
fn a_local_variable_is_visible_to_what_follows_it() {
    let variable = r#"<xsl:variable name="v" select="'v'"/>"#;
    let use_it = r#"<xsl:value-of select="$v"/>"#;
    assert_eq!(within(&format!("{variable}{use_it}")), "v");
    assert_eq!(
        within(&format!(
            r#"{variable}<xsl:for-each select="1 to 2"><xsl:if test="true()">{use_it}</xsl:if></xsl:for-each>"#
        )),
        "vv"
    );
    assert_eq!(within(&format!("{use_it}{variable}")), "static XPST0008");
    assert_eq!(
        within(&format!(
            r#"<xsl:if test="true()">{variable}</xsl:if>{use_it}"#
        )),
        "static XPST0008"
    );
    assert_eq!(
        within(r#"<xsl:variable name="v" select="$v"/>"#),
        "static XPST0008"
    );
    assert_eq!(
        within(r#"<xsl:variable name="v"><xsl:value-of select="$v"/></xsl:variable>"#),
        "static XPST0008"
    );
    // The declaration of a local variable still sees the global one that it goes on to shadow.
    assert_eq!(
        within(
            r#"<xsl:variable name="g" select="concat($g, 'l')"/><xsl:value-of select="$g"/><xsl:number value="1" format="{$g}"/>"#
        ),
        within(r#"gl<xsl:number value="1" format="gl"/>"#)
    );
}

/// "It is not visible within the subtree rooted at an `xsl:catch` instruction that is a sibling
/// of the variable binding element".
#[test]
fn a_local_variable_is_not_visible_in_a_sibling_catch() {
    let variable = r#"<xsl:variable name="v" select="'v'"/>"#;
    let use_it = r#"<xsl:value-of select="$v"/>"#;
    let failing = r#"<xsl:sequence select="error()"/>"#;
    assert_eq!(
        within(&format!(
            "<xsl:try>{variable}{failing}<xsl:catch>{use_it}</xsl:catch></xsl:try>"
        )),
        "static XPST0008"
    );
    assert_eq!(
        within(&format!(
            "{variable}<xsl:try>{failing}<xsl:catch>{use_it}</xsl:catch></xsl:try>"
        )),
        "v"
    );
}

/// XSLT 3.0 §8.3 declares six variables within `xsl:catch`, and nowhere else.
#[test]
fn the_variables_of_a_catch_are_visible_within_it() {
    let reads = r#"<xsl:value-of select="local-name-from-QName($err:code), $err:description, count($err:value), empty($err:module), empty($err:line-number), empty($err:column-number)"/>"#;
    let failing = r#"<xsl:sequence select="error(xs:QName('err:E'), 'd', 1)" xmlns:xs="http://www.w3.org/2001/XMLSchema"/>"#;
    let caught = within(&format!(
        "<xsl:try>{failing}<xsl:catch>{reads}</xsl:catch></xsl:try>"
    ));
    assert!(caught.starts_with("E d 1 "), "{caught}");
    assert_eq!(
        within(r#"<xsl:value-of select="$err:code"/>"#),
        "static XPST0008"
    );
}

/// A parameter is visible to the parameters and the body that follow it, in a template, in a
/// function and in `xsl:iterate`, whose `xsl:on-completion` sees the parameters and not the
/// variables of the body.
#[test]
fn a_parameter_is_visible_to_what_follows_it() {
    assert_eq!(
        outcome(
            r#"<xsl:template match="/"><xsl:param name="p" select="'p'"/><xsl:param name="q" select="concat($p, 'q')"/><xsl:value-of select="$q"/></xsl:template>"#
        ),
        "pq"
    );
    assert_eq!(
        outcome(
            r#"<xsl:template match="/"><xsl:param name="q" select="$p"/><xsl:param name="p" select="'p'"/></xsl:template>"#
        ),
        "static XPST0008"
    );
    assert_eq!(
        outcome(
            r#"<xsl:function name="f:f"><xsl:param name="p"/><xsl:sequence select="$p * 2"/></xsl:function><xsl:template match="/"><xsl:value-of select="f:f(4)"/></xsl:template>"#
        ),
        "8"
    );
    let iterate = |completion: &str| {
        within(&format!(
            r#"<xsl:iterate select="1 to 3"><xsl:param name="s" select="0"/><xsl:on-completion select="{completion}"/><xsl:variable name="n" select="$s + ."/><xsl:next-iteration><xsl:with-param name="s" select="$n"/></xsl:next-iteration></xsl:iterate>"#
        ))
    };
    assert_eq!(iterate("$s"), "6");
    assert_eq!(iterate("$n"), "static XPST0008");
}

/// "A global variable binding element is visible everywhere in the containing package … except
/// within the `xsl:variable` or `xsl:param` element itself".
#[test]
fn a_global_variable_is_not_visible_within_itself() {
    let template = r#"<xsl:template match="/"><xsl:value-of select="$v"/></xsl:template>"#;
    for declaration in [
        r#"<xsl:variable name="v" select="$v"/>"#,
        r#"<xsl:variable name="v"><xsl:value-of select="$v"/></xsl:variable>"#,
        r#"<xsl:param name="v"><a b="{$v}"/></xsl:param>"#,
    ] {
        assert_eq!(
            outcome(&format!("{declaration}{template}")),
            "static XPST0008",
            "{declaration}"
        );
    }
    // A local variable of the same name shadows the global one there as anywhere else.
    assert_eq!(
        outcome(&format!(
            r#"<xsl:variable name="v"><xsl:variable name="v" select="'local'"/><xsl:value-of select="$v"/></xsl:variable>{template}"#
        )),
        "local"
    );
}
