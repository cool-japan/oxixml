//! What a function item keeps of the expression it was made in, and what it does not.

use oxixml_infoset::Tree;
use oxixml_xslt::{Parameters, Stylesheet};

/// The text a stylesheet with `body` produces, or the code of its error.
fn outcome(body: &str) -> String {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:f="urn:f"><xsl:output method="text"/>{body}</xsl:stylesheet>"#
    );
    let source = Tree::parse_str("<r><a id='1'>one</a></r>").expect("well-formed");
    let parameters = Parameters::new().with_base_output_uri("urn:out");
    match Stylesheet::compile_str(&text)
        .and_then(|compiled| compiled.transform_with(&source.root(), &parameters))
    {
        Ok(result) => result.as_str().to_owned(),
        Err(error) => error.code().unwrap_or("no code").to_owned(),
    }
}

/// XPath 3.1 §3.1.6: a named function reference to a context-dependent function is a closure over
/// the static and dynamic context of the reference, so a prefix in an argument is expanded with
/// the namespaces in scope there (XSLT 3.0 §20.2, §24.1.1), wherever the item is applied.
#[test]
fn a_prefix_is_expanded_where_the_function_item_was_made() {
    for (made, argument, expected) in [
        ("function-available#1", "p:g", "true"),
        ("function-available(?, 0)", "p:g", "true"),
        ("element-available#1", "p:message", "false"),
        ("system-property#1", "q:version", "3.0"),
        ("type-available#1", "x:integer", "true"),
        ("key(?, '1', /)", "p:k", "one"),
        ("function($n) { key($n, '1', $doc) }", "p:k", "one"),
    ] {
        let body = format!(
            r#"<xsl:key name="f:k" match="a" use="@id"/>
            <xsl:function name="f:g"><xsl:sequence select="1"/></xsl:function>
            <xsl:function name="f:apply"><xsl:param name="item"/><xsl:param name="to"/><xsl:sequence select="$item($to)"/></xsl:function>
            <xsl:template match="/"><xsl:variable name="doc" select="/"/><xsl:variable name="made" as="function(*)" select="{made}" xmlns:p="urn:f" xmlns:q="http://www.w3.org/1999/XSL/Transform" xmlns:x="http://www.w3.org/2001/XMLSchema"/><xsl:value-of select="f:apply($made, '{argument}')" xmlns:p="urn:other"/></xsl:template>"#
        );
        assert_eq!(outcome(&body), expected, "{made}");
    }
    // The prefix of the place where the item is applied does not count.
    assert_eq!(
        outcome(
            r#"<xsl:template match="/"><xsl:variable name="made" select="function-available#1"/><xsl:value-of select="$made('p:g')" xmlns:p="urn:f"/></xsl:template>"#
        ),
        "XTDE1400"
    );
}

/// §25.3.1: the current output URI "is cleared (set to absent) while evaluating … dynamic function
/// calls", whatever is called in the body of the function item.
#[test]
fn a_dynamic_function_call_has_no_current_output_uri() {
    for (expression, expected) in [
        ("current-output-uri()", "urn:out"),
        ("current-output-uri#0()", ""),
        ("function() { current-output-uri() }()", ""),
        ("for-each(1, function($i) { current-output-uri() })", ""),
        ("function($u) { $u }(current-output-uri())", "urn:out"),
        ("(function() { 1 }(), current-output-uri())[2]", "urn:out"),
    ] {
        assert_eq!(
            outcome(&format!(
                r#"<xsl:template match="/"><xsl:value-of select="{expression}"/></xsl:template>"#
            )),
            expected,
            "{expression}"
        );
    }
}
