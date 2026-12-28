//! The static context of a *static expression* — an `[xsl:]use-when` attribute, the `select` of
//! a static variable or parameter, an expression in a shadow attribute — in a stylesheet that
//! `fn:transform` compiles while another transformation is running.
//!
//! [XSLT 3.0 §9.7](https://www.w3.org/TR/xslt-30/#static-expression) evaluates a static
//! expression against its own static context, and §24.1.1, §24.1.4, §24.2.2 and §20.4.4 expand
//! the name given to `function-available`, `type-available`, `element-available` and
//! `system-property` with the namespace declarations in scope for the expression the call is
//! written in. A stylesheet compiled by `fn:transform` is compiled like any other, so whatever
//! the stylesheet running around the call binds its prefixes to, and whatever version it
//! declares, cannot change what the static expressions of the stylesheet being compiled answer.
//! Each case below compiles the same inner stylesheet under outer stylesheets that bind its
//! prefixes elsewhere, or not at all, and from a `select`, a pattern predicate and a global
//! variable of the outer stylesheet.

use oxixml_infoset::Tree;
use oxixml_xslt::{Stylesheet, XsltError};

/// The namespaces the inner stylesheet binds `s` and `x` to.
const INNER_BINDINGS: &str =
    r#"xmlns:s="http://www.w3.org/2001/XMLSchema" xmlns:x="http://www.w3.org/1999/XSL/Transform""#;

/// What the outer stylesheet binds `s` and `x` to: the same namespaces, others, or nothing.
const OUTER_BINDINGS: &[(&str, &str)] = &[
    (
        "the same bindings",
        r#"xmlns:s="http://www.w3.org/2001/XMLSchema" xmlns:x="http://www.w3.org/1999/XSL/Transform""#,
    ),
    (
        "other bindings",
        r#"xmlns:s="urn:other" xmlns:x="urn:other""#,
    ),
    ("no binding", ""),
];

/// Escapes `text` for an XML attribute or text node.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// An inner XSLT 3.0 stylesheet binding `s` and `x` as [`INNER_BINDINGS`] says, holding `body`.
fn inner(body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" {INNER_BINDINGS}><xsl:output method="text"/>{body}</xsl:stylesheet>"#
    )
}

/// The ways the outer stylesheet can make the `fn:transform` call: from a `select`, from a
/// pattern predicate, and from a global variable.
const CALL_SITES: &[&str] = &["select", "pattern", "global"];

/// An outer stylesheet of `version` with `bindings` on its root element that transforms its
/// source with `inner_text` from `call_site` and writes the result.
fn outer(version: &str, bindings: &str, call_site: &str, inner_text: &str) -> String {
    let call = "string(transform(map{'stylesheet-text': $inner, 'source-node': root(.), \
                'delivery-format': 'serialized'})?output)";
    let body = match call_site {
        "select" => {
            format!(r#"<xsl:template match="/"><xsl:value-of select="{call}"/></xsl:template>"#)
        }
        "pattern" => format!(
            r#"<xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
               <xsl:template match="e[{call} != '']"><xsl:value-of select="{call}"/></xsl:template>
               <xsl:template match="e" priority="-9">no match</xsl:template>"#
        ),
        _ => format!(
            r#"<xsl:variable name="g" select="{call}"/>
               <xsl:template match="/"><xsl:value-of select="$g"/></xsl:template>"#
        ),
    };
    format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                          xmlns:xs="http://www.w3.org/2001/XMLSchema" {bindings}>
             <xsl:output method="text"/>
             <xsl:variable name="inner" as="xs:string">{}</xsl:variable>
             {body}
           </xsl:stylesheet>"#,
        escape(inner_text)
    )
}

/// The output of compiling `text` and transforming `<doc><e/></doc>`, or the code of the error.
fn outcome(text: &str) -> String {
    let run = || -> Result<String, XsltError> {
        let compiled = Stylesheet::compile_str(text)?;
        let tree = Tree::parse_str("<doc><e/></doc>")
            .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
        compiled.transform_to_string(&tree.root())
    };
    match run() {
        Ok(output) => output,
        Err(error) => error.code().unwrap_or("no code").to_owned(),
    }
}

/// Checks that `inner_text` gives `expected` under every outer binding and from every call site,
/// in an outer stylesheet of each of `versions`.
fn check_everywhere(label: &str, inner_text: &str, versions: &[&str], expected: &str) {
    for version in versions {
        for (binding, bindings) in OUTER_BINDINGS {
            for call_site in CALL_SITES {
                assert_eq!(
                    outcome(&outer(version, bindings, call_site, inner_text)),
                    expected,
                    "{label}: outer version {version}, {binding}, called from a {call_site}"
                );
            }
        }
    }
}

/// `use-when` templates that write `[yes]` when `test` holds and `[no]` when it does not.
fn use_when(test: &str) -> String {
    inner(&format!(
        r#"<xsl:template match="/" use-when="{test}">[yes]</xsl:template><xsl:template match="/" use-when="not({test})">[no]</xsl:template>"#
    ))
}

/// The availability functions in a `use-when` expand their argument with the inner stylesheet's
/// namespaces. Under an outer stylesheet that bound the prefix elsewhere they used to answer for
/// that other namespace, and under one that did not bind it the compilation failed with the
/// function's own error, which `fn:transform` reported as `FOXT0002`.
#[test]
fn availability_in_use_when_reads_the_namespaces_of_the_stylesheet_being_compiled() {
    for test in [
        "function-available('s:integer')",
        "type-available('s:integer')",
        "element-available('x:if')",
    ] {
        check_everywhere(test, &use_when(test), &["3.0"], "[yes]");
    }
}

/// `system-property` in a `use-when` expands its argument with the inner stylesheet's namespaces
/// too. Under an outer stylesheet that bound `x` to another namespace it used to answer the empty
/// string, so the `[no]` template was kept.
#[test]
fn system_property_in_use_when_reads_the_namespaces_of_the_stylesheet_being_compiled() {
    check_everywhere(
        "system-property('x:version')",
        &use_when("system-property('x:version') = '3.0'"),
        &["3.0"],
        "[yes]",
    );
}

/// A static expression answers `system-property('xsl:version')` as a compilation started on its
/// own does, with the version of XSLT the processor implements, and not with the version the
/// outer stylesheet declares — which it used to read from the running transformation.
#[test]
fn system_property_in_use_when_does_not_report_the_outer_stylesheets_version() {
    check_everywhere(
        "system-property('xsl:version')",
        &use_when("system-property('xsl:version') = '3.0'"),
        &["2.0", "3.0"],
        "[yes]",
    );
    // The stylesheet compiled on its own gives the same answer.
    assert_eq!(
        outcome(&use_when("system-property('xsl:version') = '3.0'")),
        "[yes]"
    );
}

/// The `select` of a static variable or a static parameter and an expression in a shadow
/// attribute are static expressions as well, evaluated against the inner stylesheet's namespaces.
#[test]
fn static_declarations_and_shadow_attributes_read_the_namespaces_of_the_compiled_stylesheet() {
    for declaration in ["variable", "param"] {
        let static_declaration = inner(&format!(
            r#"<xsl:{declaration} name="v" static="yes" select="function-available('s:integer') and type-available('s:integer') and element-available('x:if') and system-property('x:version') = '3.0'"/><xsl:template match="/">[<xsl:value-of select="$v"/>]</xsl:template>"#
        ));
        check_everywhere(
            &format!("static {declaration}"),
            &static_declaration,
            &["3.0"],
            "[true]",
        );
    }
    let shadow = inner(
        r#"<xsl:template match="/">[<xsl:value-of _select="{function-available('s:integer') and type-available('s:integer') and element-available('x:if')}()"/>]</xsl:template>"#,
    );
    check_everywhere("shadow attribute", &shadow, &["3.0"], "[true]");
}

/// What the inner stylesheet's ordinary expressions answer at run time is unchanged: they always
/// read the namespaces of the inner stylesheet, which is the transformation they belong to.
#[test]
fn run_time_calls_of_the_inner_stylesheet_are_unchanged() {
    let calls = inner(
        r#"<xsl:template match="/">[<xsl:value-of select="function-available('s:integer'), type-available('s:integer'), element-available('x:if'), system-property('x:version')"/>]</xsl:template>"#,
    );
    check_everywhere("run-time calls", &calls, &["3.0"], "[true true true 3.0]");
}

/// XSLT 3.0 §9.7 gives a static expression "the core functions defined in Functions and
/// Operators", of which `fn:transform` is one, also in a `use-when` attribute. F&O 3.1 §16.3.2
/// resolves a relative `stylesheet-location` "against the static base URI of the `fn:transform`
/// function call", which here is that of an included module — at run time as well.
#[test]
fn a_use_when_may_run_a_transformation() {
    let stylesheet = |body: &str| {
        format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:output method="text"/>{body}</xsl:stylesheet>"#
        )
    };
    let call = "string(transform(map{'stylesheet-location': 'inner.xsl', 'delivery-format': 'serialized'})?output)";
    let inner = |answer: &str| {
        stylesheet(&format!(
            r#"<xsl:template name="xsl:initial-template">{answer}</xsl:template>"#
        ))
    };
    let part = stylesheet(&format!(
        r#"<xsl:template match="/"><xsl:text use-when="{call} = 'part'">included </xsl:text><xsl:text use-when="{call} = 'main'">excluded </xsl:text><xsl:value-of select="{call}"/></xsl:template>"#
    ));
    let resolver = oxixml_xslt::MemoryResolver::new()
        .with_document("http://example.org/inner.xsl", &inner("main"))
        .with_document("http://example.org/sub/inner.xsl", &inner("part"))
        .with_document("http://example.org/sub/part.xsl", &part);
    let compiled = Stylesheet::compile_str_with(
        &stylesheet(r#"<xsl:include href="sub/part.xsl"/>"#),
        oxixml_xslt::StaticOptions::new()
            .with_resolver(std::sync::Arc::new(resolver))
            .with_base_uri("http://example.org/main.xsl"),
    )
    .expect("compiles");
    let source = Tree::parse_str("<r/>").expect("well-formed");
    let result = compiled.transform(&source.root()).expect("runs");
    assert_eq!(result.as_str(), "included part");
}
