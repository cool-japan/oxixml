//! Host extension functions supplied through `StaticOptions::with_functions`
//! (cool-japan/oxixml#7).
//!
//! A host registers functions in a `FunctionRegistry` and hands it to the compiler; every XPath
//! expression of the stylesheet can then call them, `function-available()` reports them, and a
//! stylesheet function of the same name and arity takes precedence unless it declares
//! `override-extension-function="no"`.

use oxixml_fn::FnError;
use oxixml_infoset::{AtomicValue, ExpandedName, Item, NodeKind, Sequence, Tree, XdmNode};
use oxixml_xsd::TimezoneOffset;
use oxixml_xslt::{
    FunctionRegistry, MemoryResolver, Parameters, StaticOptions, Stylesheet, XsltError,
};
use std::sync::Arc;

/// The namespace the host functions of these tests live in.
const APP: &str = "urn:app";

/// The string value of the first item of the argument at `index`, the empty string for the
/// empty sequence.
fn string_argument(arguments: &[Sequence], index: usize) -> Result<String, FnError> {
    match arguments.get(index).and_then(Sequence::first) {
        Some(item) => Ok(item.string_value()?),
        None => Ok(String::new()),
    }
}

/// `app:lookup($code)`, `app:join($a, $b)`, `app:children($node)`, `app:here()`,
/// `app:position()` and `app:fail()`.
fn host_functions() -> FunctionRegistry {
    let mut functions = FunctionRegistry::new();
    functions.add(APP, "lookup", 1, |_context, arguments| {
        let label = match string_argument(arguments, 0)?.as_str() {
            "kg" => "kilogram",
            "m" => "metre",
            _ => "unknown",
        };
        Ok(Sequence::from(AtomicValue::string(label)))
    });
    functions.add(APP, "join", 2, |_context, arguments| {
        let joined = format!(
            "{}+{}",
            string_argument(arguments, 0)?,
            string_argument(arguments, 1)?
        );
        Ok(Sequence::from(AtomicValue::string(joined)))
    });
    // Returns nodes of the argument's own tree, so that a path can continue from them.
    functions.add(APP, "children", 1, |_context, arguments| {
        let mut children = Vec::new();
        if let Some(Item::Node(node)) = arguments.first().and_then(Sequence::first) {
            for child in node.children() {
                if child.node_kind() == NodeKind::Element {
                    children.push(Item::Node(child));
                }
            }
        }
        Ok(Sequence::from_items(children))
    });
    // The context item and position at the call site, through `oxixml_xpath::calling_focus`.
    functions.add(APP, "here", 0, |_context, _arguments| {
        let name = oxixml_xpath::calling_focus()
            .and_then(|focus| focus.item().as_node().and_then(XdmNode::node_name))
            .map(|name| name.local_name().to_owned())
            .unwrap_or_default();
        Ok(Sequence::from(AtomicValue::string(name)))
    });
    functions.add(APP, "position", 0, |_context, _arguments| {
        let position = oxixml_xpath::calling_focus().map_or(0, |focus| focus.position());
        Ok(Sequence::from(AtomicValue::integer(
            i64::try_from(position).unwrap_or(i64::MAX),
        )))
    });
    functions.add(APP, "fail", 0, |_context, _arguments| {
        Err(FnError::with_name(
            ExpandedName::new(Some(APP), "NOTFOUND"),
            "no such entry",
        ))
    });
    functions
}

/// A 3.0 stylesheet binding `app` and omitting the XML declaration.
fn stylesheet(body: &str) -> String {
    stylesheet_with_version("3.0", body)
}

fn stylesheet_with_version(version: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                          xmlns:app="urn:app" exclude-result-prefixes="app">
             <xsl:output omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    )
}

/// Compiles `text` with the host functions and transforms `source`.
fn run_text(text: &str, source: &str) -> Result<String, XsltError> {
    let compiled =
        Stylesheet::compile_str_with(text, StaticOptions::new().with_functions(host_functions()))?;
    let tree = Tree::parse_str(source)
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    compiled.transform_to_string(&tree.root())
}

fn check(body: &str, source: &str, expected: &str) {
    match run_text(&stylesheet(body), source) {
        Ok(actual) => assert_eq!(actual, expected, "stylesheet body: {body}"),
        Err(error) => panic!("{error} (stylesheet body: {body})"),
    }
}

// Regression test for cool-japan/oxixml#7: arguments arrive as the stylesheet evaluated them,
// nodes included, and a node the function returns is the source node itself — not a copy — so
// a path can continue from it.
#[test]
fn issue_7_host_function_receives_arguments_and_returns_nodes() {
    check(
        concat!(
            r#"<xsl:template match="/a">"#,
            r#"<out j="{app:join(@x, 2)}" n="{count(app:children(.))}" "#,
            r#"same="{app:children(.)[1] is b[1]}" up="{name(app:children(.)[2]/..)}">"#,
            r#"<xsl:copy-of select="app:children(.)[2]"/>"#,
            r#"<xsl:value-of select="app:children(.)/@id" separator=","/>"#,
            r#"<xsl:value-of select="app:lookup(b[1]/@unit)"/>"#,
            r#"</out></xsl:template>"#,
        ),
        r#"<a x="1"><b id="p" unit="kg"/>text<b id="q"><c/></b></a>"#,
        r#"<out j="1+2" n="2" same="true" up="a"><b id="q"><c/></b>p,qkilogram</out>"#,
    );
}

// Regression test for cool-japan/oxixml#7: the context item and position at the call site are
// the live ones — the template's node, the node a predicate tests, the `xsl:for-each` item.
#[test]
fn issue_7_host_function_reads_the_context_item() {
    check(
        concat!(
            r#"<xsl:template match="/a"><out t="{app:here()}">"#,
            r#"<xsl:for-each select="*"><xsl:value-of select="app:here(), app:position()"/>;</xsl:for-each>"#,
            r#"<xsl:value-of select="count(*[app:here() = 'c'])"/>"#,
            r#"</out></xsl:template>"#,
        ),
        "<a><b/><c/><c/></a>",
        r#"<out t="a">b 1;c 2;c 3;2</out>"#,
    );
}

// Regression test for cool-japan/oxixml#7: `function-available()` reports a host function by
// name, and by name and arity, in ordinary and static expressions alike.
#[test]
fn issue_7_function_available_reports_host_functions() {
    check(
        concat!(
            r#"<xsl:template match="/"><out>"#,
            r#"<xsl:value-of select="function-available('app:lookup'),"#,
            r#" function-available('app:lookup', 1), function-available('app:lookup', 2),"#,
            r#" function-available('app:nonesuch'), function-available('Q{urn:app}join', 2)"#,
            r#" " separator=","/>"#,
            r#"<static xsl:use-when="function-available('app:lookup', 1)"/>"#,
            r#"<missing xsl:use-when="function-available('app:lookup', 2)"/>"#,
            r#"</out></xsl:template>"#,
        ),
        "<a/>",
        "<out>true,true,false,false,true<static/></out>",
    );
    // Without the registry, the same names are not available.
    let compiled = Stylesheet::compile_str(&stylesheet(
        r#"<xsl:template match="/"><out><xsl:value-of select="function-available('app:lookup')"/></out></xsl:template>"#,
    ));
    let tree = Tree::parse_str("<a/>");
    match (compiled, tree) {
        (Ok(compiled), Ok(tree)) => match compiled.transform_to_string(&tree.root()) {
            Ok(output) => assert_eq!(output, "<out>false</out>"),
            Err(error) => panic!("{error}"),
        },
        _ => panic!("the stylesheet and the source should both parse"),
    }
}

// Regression test for cool-japan/oxixml#7: a call with an arity the host did not register is the
// static error XPST0017 — or, with XSLT 1.0 behavior, the dynamic error XTDE1425 if evaluated.
#[test]
fn issue_7_arity_mismatch() {
    let body = r#"<xsl:template match="/"><out><xsl:value-of select="app:lookup('kg', 2)"/></out></xsl:template>"#;
    match run_text(&stylesheet(body), "<a/>") {
        Ok(output) => panic!("expected XPST0017, got {output}"),
        Err(error) => {
            assert_eq!(error.code(), Some("XPST0017"), "{error}");
            assert_eq!(error.phase(), oxixml_xslt::ErrorPhase::Static, "{error}");
        }
    }
    match run_text(&stylesheet_with_version("1.0", body), "<a/>") {
        Ok(output) => panic!("expected XTDE1425, got {output}"),
        Err(error) => {
            assert_eq!(error.code(), Some("XTDE1425"), "{error}");
            assert_eq!(error.phase(), oxixml_xslt::ErrorPhase::Dynamic, "{error}");
        }
    }
}

// Regression test for cool-japan/oxixml#7: an `xsl:function` of the same name and arity is used
// in preference to the host function, unless it says `override-extension-function="no"` — or
// `override="no"`, the XSLT 2.0 spelling — when the host function is called instead.
#[test]
fn issue_7_override_extension_function_decides_precedence() {
    let with_function = |attributes: &str| {
        format!(
            r#"<xsl:function name="app:lookup" {attributes}><xsl:param name="code"/><xsl:sequence select="'stylesheet:' || $code"/></xsl:function>
               <xsl:template match="/"><out a="{{app:lookup('kg')}}" r="{{function-available('app:lookup', 1)}}"><xsl:sequence select="app:lookup#1('m')"/></out></xsl:template>"#
        )
    };
    for (attributes, expected) in [
        ("", r#"<out a="stylesheet:kg" r="true">stylesheet:m</out>"#),
        (
            r#"override-extension-function="yes""#,
            r#"<out a="stylesheet:kg" r="true">stylesheet:m</out>"#,
        ),
        (
            r#"override-extension-function="no""#,
            r#"<out a="kilogram" r="true">metre</out>"#,
        ),
        (
            r#"override="no""#,
            r#"<out a="kilogram" r="true">metre</out>"#,
        ),
        (
            r#"override-extension-function="no" override="false""#,
            r#"<out a="kilogram" r="true">metre</out>"#,
        ),
    ] {
        check(&with_function(attributes), "<a/>", expected);
    }
    // A stylesheet function that declares `no` is still the one called when the host supplies
    // nothing of that name and arity.
    let body = with_function(r#"override-extension-function="no""#);
    let compiled = Stylesheet::compile_str(&stylesheet(&body));
    let tree = Tree::parse_str("<a/>");
    match (compiled, tree) {
        (Ok(compiled), Ok(tree)) => match compiled.transform_to_string(&tree.root()) {
            Ok(output) => assert_eq!(
                output,
                r#"<out a="stylesheet:kg" r="true">stylesheet:m</out>"#
            ),
            Err(error) => panic!("{error}"),
        },
        _ => panic!("the stylesheet and the source should both parse"),
    }
}

// Regression test for cool-japan/oxixml#7: the declaration with the highest import precedence
// is the one whose `override-extension-function` counts.
#[test]
fn issue_7_override_of_the_winning_declaration_counts() -> Result<(), XsltError> {
    // `(imported, principal, expected)`: the attributes of the two declarations, and the result.
    for (imported, principal, expected) in [
        (
            "",
            r#"override-extension-function="no""#,
            "<out>kilogram</out>",
        ),
        (
            r#"override-extension-function="no""#,
            "",
            "<out>principal</out>",
        ),
    ] {
        let resolver = MemoryResolver::new().with_document(
            "urn:imported",
            &format!(
                r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:app="urn:app">
                     <xsl:function name="app:lookup" {imported}><xsl:param name="code"/><xsl:sequence select="'imported'"/></xsl:function>
                   </xsl:stylesheet>"#
            ),
        );
        let options = StaticOptions::new()
            .with_resolver(Arc::new(resolver))
            .with_base_uri("urn:principal")
            .with_functions(host_functions());
        let compiled = Stylesheet::compile_str_with(
            &stylesheet(&format!(
                r#"<xsl:import href="urn:imported"/>
                   <xsl:function name="app:lookup" {principal}><xsl:param name="code"/><xsl:sequence select="'principal'"/></xsl:function>
                   <xsl:template match="/"><out><xsl:value-of select="app:lookup('kg')"/></out></xsl:template>
                   <xsl:template match="a[app:lookup('kg') = 'imported']">never</xsl:template>"#
            )),
            options,
        )?;
        let tree = Tree::parse_str("<a/>")
            .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
        assert_eq!(
            compiled.transform_to_string(&tree.root())?,
            expected,
            "imported: {imported:?}, principal: {principal:?}"
        );
    }
    Ok(())
}

// Regression test for cool-japan/oxixml#7: with XSLT 1.0 behavior a registered function is called
// like any other, not bound to the XTDE1425 fallback.
#[test]
fn issue_7_xslt10_stylesheet_calls_host_function() -> Result<(), XsltError> {
    let text = stylesheet_with_version(
        "1.0",
        concat!(
            r#"<xsl:template match="/a"><out>"#,
            r#"<xsl:if test="function-available('app:lookup')"><xsl:value-of select="app:lookup(@unit)"/></xsl:if>"#,
            r#"<xsl:apply-templates select="b[app:here() = 'b']"/>"#,
            r#"</out></xsl:template>"#,
            r#"<xsl:template match="b[app:lookup(@unit) = 'metre']">metre</xsl:template>"#,
        ),
    );
    assert_eq!(
        run_text(&text, r#"<a unit="kg"><b unit="m"/></a>"#)?,
        "<out>kilogrammetre</out>"
    );
    Ok(())
}

// Regression test for cool-japan/oxixml#7: every kind of expression sees the host functions —
// match-pattern predicates, keys, sort keys, grouping keys, stylesheet function bodies,
// variables, `use-when`, static parameters and shadow attributes.
#[test]
fn issue_7_host_functions_reach_every_kind_of_expression() {
    check(
        concat!(
            r#"<xsl:param name="unit" static="yes" select="app:lookup('kg')"/>"#,
            r#"<xsl:key name="by-label" match="b" use="app:lookup(@unit)"/>"#,
            r#"<xsl:variable name="global" select="app:join('g', 1)"/>"#,
            r#"<xsl:function name="app:twice"><xsl:param name="code"/>"#,
            r#"<xsl:sequence select="app:join(app:lookup($code), app:lookup($code))"/></xsl:function>"#,
            r#"<xsl:template match="/a">"#,
            r#"<out unit="{$unit}" g="{$global}" t="{app:twice('m')}">"#,
            r#"<xsl:attribute _name="{app:lookup('m')}" select="1"/>"#,
            r#"<k><xsl:value-of select="key('by-label', 'metre')/@n"/></k>"#,
            r#"<s><xsl:for-each select="b"><xsl:sort select="app:lookup(@unit)"/><xsl:value-of select="@n"/></xsl:for-each></s>"#,
            r#"<grp><xsl:for-each-group select="b" group-by="app:lookup(@unit)"><xsl:value-of select="current-grouping-key()"/>;</xsl:for-each-group></grp>"#,
            r#"<xsl:apply-templates select="b"/>"#,
            r#"<when xsl:use-when="function-available('app:join', 2)"/>"#,
            r#"</out></xsl:template>"#,
            r#"<xsl:template match="b[app:lookup(@unit) = 'kilogram']">K</xsl:template>"#,
            r#"<xsl:template match="b">-</xsl:template>"#,
        ),
        r#"<a><b n="1" unit="m"/><b n="2" unit="kg"/><b n="3" unit="m"/></a>"#,
        concat!(
            r#"<out unit="kilogram" g="g+1" t="metre+metre" metre="1">"#,
            r#"<k>1 3</k><s>213</s><grp>metre;kilogram;</grp>-K-<when/></out>"#,
        ),
    );
}

// Regression test for cool-japan/oxixml#7: imported and included modules see the host functions
// as well as the principal module does.
#[test]
fn issue_7_imported_and_included_modules_see_host_functions() -> Result<(), XsltError> {
    let resolver = MemoryResolver::new()
        .with_document(
            "urn:imported",
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:app="urn:app"
                               exclude-result-prefixes="app">
                 <xsl:template name="imported"><i><xsl:value-of select="app:lookup('kg')"/></i></xsl:template>
               </xsl:stylesheet>"#,
        )
        .with_document(
            "urn:included",
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:app="urn:app"
                               exclude-result-prefixes="app">
                 <xsl:template name="included"><n xsl:use-when="function-available('app:lookup')"><xsl:value-of select="app:lookup('m')"/></n></xsl:template>
               </xsl:stylesheet>"#,
        );
    let options = StaticOptions::new()
        .with_resolver(Arc::new(resolver))
        .with_base_uri("urn:principal")
        .with_functions(host_functions());
    let compiled = Stylesheet::compile_str_with(
        &stylesheet(concat!(
            r#"<xsl:import href="urn:imported"/>"#,
            r#"<xsl:include href="urn:included"/>"#,
            r#"<xsl:template match="/"><out><xsl:call-template name="imported"/><xsl:call-template name="included"/></out></xsl:template>"#,
        )),
        options,
    )?;
    let tree = Tree::parse_str("<a/>")
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    assert_eq!(
        compiled.transform_to_string(&tree.root())?,
        "<out><i>kilogram</i><n>metre</n></out>"
    );
    Ok(())
}

// Regression test for cool-japan/oxixml#7: a function registered in no namespace or in a reserved
// namespace is ignored, so the standard library cannot be replaced.
#[test]
fn issue_7_reserved_and_null_namespace_functions_are_ignored() {
    let mut functions = FunctionRegistry::new();
    functions.add(
        "http://www.w3.org/2005/xpath-functions",
        "upper-case",
        1,
        |_context, _arguments| Ok(Sequence::from(AtomicValue::string("replaced"))),
    );
    functions.add(
        "http://www.w3.org/2005/xpath-functions",
        "nonesuch",
        0,
        |_context, _arguments| Ok(Sequence::from(AtomicValue::string("reserved"))),
    );
    let options = StaticOptions::new().with_functions(functions);
    assert!(
        options
            .functions()
            .is_some_and(|functions| functions.len() == 2)
    );
    let run = |body: &str| -> Result<String, XsltError> {
        let compiled = Stylesheet::compile_str_with(&stylesheet(body), options.clone())?;
        let tree = Tree::parse_str("<a/>")
            .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
        compiled.transform_to_string(&tree.root())
    };
    match run(
        r#"<xsl:template match="/"><out><xsl:value-of select="upper-case('x'), function-available('fn:nonesuch')"/></out></xsl:template>"#,
    ) {
        Ok(output) => assert_eq!(output, "<out>X false</out>"),
        Err(error) => panic!("{error}"),
    }
    match run(
        r#"<xsl:template match="/"><out><xsl:value-of select="fn:nonesuch()"/></out></xsl:template>"#,
    ) {
        Ok(output) => panic!("expected XPST0017, got {output}"),
        Err(error) => assert_eq!(error.code(), Some("XPST0017"), "{error}"),
    }
}

// Regression test for cool-japan/oxixml#7: an error the host function returns is raised under its
// own code, which `xsl:catch` can select.
#[test]
fn issue_7_host_function_error_keeps_its_code() {
    match run_text(
        &stylesheet(
            r#"<xsl:template match="/"><out><xsl:value-of select="app:fail()"/></out></xsl:template>"#,
        ),
        "<a/>",
    ) {
        Ok(output) => panic!("expected app:NOTFOUND, got {output}"),
        Err(error) => {
            assert_eq!(error.code(), Some("NOTFOUND"), "{error}");
            assert_eq!(error.namespace(), Some(APP), "{error}");
            assert_eq!(error.phase(), oxixml_xslt::ErrorPhase::Dynamic, "{error}");
        }
    }
    check(
        concat!(
            r#"<xsl:template match="/"><out><xsl:try><xsl:value-of select="app:fail()"/>"#,
            r#"<xsl:catch errors="app:NOTFOUND" select="'caught: ' || $err:description" xmlns:err="http://www.w3.org/2005/xqt-errors"/>"#,
            r#"</xsl:try></out></xsl:template>"#,
        ),
        "<a/>",
        "<out>caught: no such entry</out>",
    );
}

// Regression test for cool-japan/oxixml#7: the `FnContext` a host function receives is the call
// site's — the static base URI and default collation `static-base-uri()` and
// `default-collation()` report there, and the transformation's implicit timezone.
#[test]
fn issue_7_fn_context_is_the_call_sites() -> Result<(), Box<dyn std::error::Error>> {
    let mut functions = FunctionRegistry::new();
    functions.add(APP, "base", 0, |context, _arguments| {
        let base = context.static_base_uri().unwrap_or_default();
        Ok(Sequence::from(AtomicValue::string(base)))
    });
    functions.add(APP, "collation", 0, |context, _arguments| {
        let collation = context.default_collation().uri().to_owned();
        Ok(Sequence::from(AtomicValue::string(collation)))
    });
    functions.add(APP, "timezone", 0, |context, _arguments| {
        let timezone = context.implicit_timezone().to_string();
        Ok(Sequence::from(AtomicValue::string(timezone)))
    });
    let text = stylesheet(concat!(
        r#"<xsl:template match="/">"#,
        r#"<out><xsl:value-of select="app:base(), app:base() = static-base-uri()" separator="|"/>"#,
        r#"<xsl:element name="inner" xml:base="sub/" default-collation="http://www.w3.org/2005/xpath-functions/collation/html-ascii-case-insensitive">"#,
        r#"<xsl:value-of select="app:base(), app:collation(), app:collation() = default-collation()" separator="|"/>"#,
        r#"</xsl:element><xsl:value-of select="app:collation(), app:timezone(), implicit-timezone()" separator="|"/>"#,
        r#"</out></xsl:template>"#,
    ));
    let options = StaticOptions::new()
        .with_base_uri("http://example.com/style/main.xsl")
        .with_functions(functions);
    let compiled = Stylesheet::compile_str_with(&text, options)?;
    let source = Tree::parse_str("<a/>")?;
    let parameters = Parameters::new().with_implicit_timezone(TimezoneOffset::new(-300)?);
    assert_eq!(
        compiled
            .transform_with(&source.root(), &parameters)?
            .into_string(),
        concat!(
            "<out>http://example.com/style/main.xsl|true",
            "<inner>http://example.com/style/sub/",
            "|http://www.w3.org/2005/xpath-functions/collation/html-ascii-case-insensitive|true</inner>",
            "http://www.w3.org/2005/xpath-functions/collation/codepoint|-05:00|-PT5H</out>",
        )
    );
    Ok(())
}

/// A text-writing stylesheet of `version` binding `app`, `xs`, and `other` — a prefix whose
/// namespace holds none of the functions, elements and types the availability tests ask about.
fn availability_stylesheet(version: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                          xmlns:app="urn:app" xmlns:other="urn:other"
                          xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xsl:output method="text"/>
             {body}
           </xsl:stylesheet>"#
    )
}

/// Runs [`availability_stylesheet`] with the host functions over `source`.
fn run_availability(version: &str, body: &str, source: &str) -> Result<String, XsltError> {
    run_text(&availability_stylesheet(version, body), source)
}

/// The elements of `<r><foo/><e/></r>` a template rule matching `*[{call}]` writes, and the value
/// of `call` in a `select`, in a stylesheet of `version`.
fn availability_in_match_and_select(
    version: &str,
    call: &str,
) -> Result<(String, String), XsltError> {
    let matched = run_availability(
        version,
        &format!(
            r#"<xsl:template match="/"><xsl:apply-templates select="//*"/></xsl:template>
               <xsl:template match="*[{call}]">[<xsl:value-of select="name()"/>]</xsl:template>
               <xsl:template match="*" priority="-9"/>"#
        ),
        "<r><foo/><e/></r>",
    )?;
    let selected = run_availability(
        version,
        &format!(r#"<xsl:template match="/"><xsl:value-of select="{call}"/></xsl:template>"#),
        "<r/>",
    )?;
    Ok((matched, selected))
}

/// What a template rule matching `*[{call}]` writes for each element of `<r><foo/><e/></r>`: its
/// name when the rule matches, and `-` from a rule of lower priority when it does not.
fn match_only(version: &str, call: &str) -> Result<String, XsltError> {
    run_availability(
        version,
        &format!(
            r#"<xsl:template match="/"><xsl:apply-templates select="//*"/></xsl:template>
               <xsl:template match="*[{call}]">[<xsl:value-of select="name()"/>]</xsl:template>
               <xsl:template match="*" priority="-9">-</xsl:template>"#
        ),
        "<r><foo/><e/></r>",
    )
}

// Regression test for a defect found while fixing cool-japan/oxixml#7: an availability
// function called in a pattern predicate expands a prefix with the namespace declarations in
// scope for the pattern, as XSLT 3.0 §24.1.1, §24.1.4 and §24.2.2 ask of every expression. No
// static context was published while a pattern was matched, so the prefix used to be ignored and
// the name looked up by its local part alone: `*[function-available('other:lookup')]` matched
// every element while the same call in a `select` said `false`.
#[test]
fn issue_7_availability_in_a_pattern_predicate_expands_the_prefix() -> Result<(), XsltError> {
    for (call, available) in [
        ("function-available('app:lookup')", true),
        ("function-available('app:lookup', 1)", true),
        ("function-available('Q{urn:app}lookup')", true),
        ("function-available('other:lookup')", false),
        ("function-available('other:lookup', 1)", false),
        ("function-available('concat')", true),
        ("function-available('other:concat')", false),
        ("function-available('other:string', 1)", false),
        ("element-available('xsl:value-of')", true),
        ("element-available('other:value-of')", false),
        ("type-available('xs:string')", true),
        ("type-available('other:string')", false),
    ] {
        for version in ["1.0", "3.0"] {
            let (matched, selected) = availability_in_match_and_select(version, call)?;
            let expected = if available { "[r][foo][e]" } else { "" };
            assert_eq!(matched, expected, "{version} match: {call}");
            assert_eq!(selected, available.to_string(), "{version} select: {call}");
        }
    }
    // A stylesheet function is found under its own namespace only.
    let body = r#"<xsl:function name="app:f"><xsl:sequence select="1"/></xsl:function>"#;
    for (call, expected) in [
        ("function-available('app:f')", "[r][foo][e]"),
        ("function-available('other:f')", ""),
    ] {
        let matched = run_availability(
            "3.0",
            &format!(
                r#"{body}<xsl:template match="/"><xsl:apply-templates select="//*"/></xsl:template>
                   <xsl:template match="*[{call}]">[<xsl:value-of select="name()"/>]</xsl:template>
                   <xsl:template match="*" priority="-9"/>"#
            ),
            "<r><foo/><e/></r>",
        )?;
        assert_eq!(matched, expected, "match: {call}");
    }
    Ok(())
}

// Regression test for the same defect in the other places a pattern is matched: `xsl:key/@match`,
// `xsl:number/@count` and `@from`, and `group-starting-with` and `group-ending-with` of
// `xsl:for-each-group` all expand the prefix with the namespaces in scope for the pattern.
#[test]
fn issue_7_availability_in_key_number_and_grouping_patterns_expands_the_prefix()
-> Result<(), XsltError> {
    for (prefix, available) in [("app", true), ("other", false)] {
        let predicate = format!("function-available('{prefix}:lookup')");
        let expect = |if_available: &str, otherwise: &str| {
            let chosen = if available { if_available } else { otherwise };
            chosen.to_owned()
        };
        for version in ["1.0", "3.0"] {
            // The index is built when `key()` is first called, here from an element that binds
            // `other` to the namespace of the host functions; the pattern still reads `other`
            // as the `xsl:key` declaration has it.
            let key = run_availability(
                version,
                &format!(
                    r#"<xsl:key name="k" match="*[{predicate}]" use="name()"/>
                       <xsl:template match="/">
                         <out xmlns:other="urn:app"><xsl:value-of select="count(key('k', 'foo'))"/></out>
                       </xsl:template>"#
                ),
                "<r><foo/><e/></r>",
            )?;
            assert_eq!(key, expect("1", "0"), "{version} key: {prefix}");
            let count = run_availability(
                version,
                &format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
                       <xsl:template match="e"><xsl:number level="any" count="*[{predicate}]"/></xsl:template>"#
                ),
                "<r><foo/><e/></r>",
            )?;
            assert_eq!(count, expect("3", ""), "{version} count: {prefix}");
            let from = run_availability(
                version,
                &format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="//e[last()]"/></xsl:template>
                       <xsl:template match="e"><xsl:number level="any" count="e" from="foo[{predicate}]"/></xsl:template>"#
                ),
                "<r><e/><foo/><e/></r>",
            )?;
            assert_eq!(from, expect("1", "2"), "{version} from: {prefix}");
        }
        for (attribute, if_available) in [
            ("group-starting-with", "[1][1]"),
            ("group-ending-with", "[1][1]"),
        ] {
            let groups = run_availability(
                "3.0",
                &format!(
                    r#"<xsl:template match="/">
                         <xsl:for-each-group select="r/*" {attribute}="*[{predicate}]">[<xsl:value-of select="count(current-group())"/>]</xsl:for-each-group>
                       </xsl:template>"#
                ),
                "<r><foo/><e/></r>",
            )?;
            assert_eq!(groups, expect(if_available, "[2]"), "{attribute}: {prefix}");
        }
    }
    Ok(())
}

// Regression test for the same defect: the namespaces are those in scope where the pattern is
// written, not where the instruction that applies it is. Here the template applying the rules
// binds `other` to the namespace of the host functions, so its own `select` answers `true`,
// while the pattern, written where `other` names a namespace with no such function, does not
// match.
#[test]
fn issue_7_a_pattern_predicate_expands_the_prefix_where_the_pattern_is_written()
-> Result<(), XsltError> {
    let body = r#"<xsl:function name="app:apply">
          <xsl:param name="nodes"/>
          <xsl:apply-templates select="$nodes"/>
        </xsl:function>
        <xsl:template match="/">
          <out xmlns:other="urn:app"><xsl:value-of select="function-available('other:lookup'), app:apply(//foo)"/></out>
        </xsl:template>
        <xsl:template match="*[function-available('other:lookup')]">matched</xsl:template>
        <xsl:template match="*" priority="-9">unmatched</xsl:template>"#;
    assert_eq!(
        run_availability("3.0", body, "<r><foo/></r>")?,
        "true unmatched"
    );
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#7: the name an
// availability function or `system-property` is given is trimmed of XML white space only
// (XSLT 3.0 §24.1.1, §24.1.4, §24.2.2, §20.4.4). A name padded with a no-break space or an
// ideographic space used to be trimmed with it and answered; it is not an `EQName`, so in a
// `select` it is now `XTDE1400` for `function-available`, `XTDE1440` for `element-available`,
// `XTDE1428` for `type-available` and `XTDE1390` for `system-property`. In a pattern predicate
// the same error makes the item a non-match (§5.5.4), so the rule matches nothing.
#[test]
fn issue_7_availability_names_are_trimmed_of_xml_white_space_only() -> Result<(), XsltError> {
    for (call, code) in [
        ("function-available('&#xA0;concat')", "XTDE1400"),
        ("function-available('concat&#x3000;', 2)", "XTDE1400"),
        ("function-available('Q{urn:app}&#xA0;lookup')", "XTDE1400"),
        ("element-available('&#xA0;xsl:value-of')", "XTDE1440"),
        ("type-available('xs:string&#x3000;')", "XTDE1428"),
        ("system-property('xsl:version&#xA0;')", "XTDE1390"),
    ] {
        for version in ["1.0", "3.0"] {
            let selected = run_availability(
                version,
                &format!(
                    r#"<xsl:template match="/"><xsl:value-of select="{call}"/></xsl:template>"#
                ),
                "<r/>",
            );
            match selected {
                Ok(output) => panic!("{version}: {call} gave {output:?}"),
                Err(error) => {
                    assert_eq!(error.code(), Some(code), "{version}: {call}: {error}");
                    assert_eq!(
                        error.phase(),
                        oxixml_xslt::ErrorPhase::Dynamic,
                        "{version}: {call}: {error}"
                    );
                }
            }
            assert_eq!(match_only(version, "true()")?, "[r][foo][e]", "{version}");
            assert_eq!(match_only(version, call)?, "---", "{version} match: {call}");
        }
    }
    // XML white space around the name is still trimmed.
    for call in [
        "function-available('&#x9; concat &#xA;')",
        "function-available('&#xD;app:lookup ', 1)",
        "element-available(' xsl:value-of&#x9;')",
        "type-available('&#xA;xs:string ')",
    ] {
        for version in ["1.0", "3.0"] {
            let (matched, selected) = availability_in_match_and_select(version, call)?;
            assert_eq!(matched, "[r][foo][e]", "{version} match: {call}");
            assert_eq!(selected, "true", "{version} select: {call}");
        }
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#7: `system-property`
// expands a prefixed name with the namespace declarations in scope for the expression and takes
// an unprefixed one to be in no namespace (XSLT 3.0 §20.4.4), in a `select` and in a pattern
// predicate alike. It used to look at the part after the last colon, so
// `system-property('other:is-schema-aware')` answered `no` whatever `other` was bound to, while
// the braced form and a name padded with XML white space answered nothing.
#[test]
fn issue_7_system_property_expands_the_prefix() -> Result<(), XsltError> {
    for (call, expected) in [
        ("system-property('xsl:is-schema-aware')", "no"),
        ("system-property('&#x9;xsl:is-schema-aware ')", "no"),
        (
            "system-property('Q{http://www.w3.org/1999/XSL/Transform}is-schema-aware')",
            "no",
        ),
        ("system-property('other:is-schema-aware')", ""),
        ("system-property('is-schema-aware')", ""),
    ] {
        for version in ["1.0", "3.0"] {
            let (matched, selected) = availability_in_match_and_select(version, call)?;
            let matches = if expected.is_empty() {
                ""
            } else {
                "[r][foo][e]"
            };
            assert_eq!(matched, matches, "{version} match: {call}");
            assert_eq!(selected, expected, "{version} select: {call}");
        }
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#7: the URI of a `Q{uri}local`
// name given to an availability function or `system-property` is whitespace-collapsed, as in an
// expression (XPath 3.1 §2.4.5), so XML white space inside the braces leaves the same namespace. A
// no-break space is not XML white space: it stays part of the URI, which then names nothing. The
// URI used to be taken as written, so a name padded inside its braces with XML white space was
// not found.
#[test]
fn issue_7_the_uri_of_a_braced_availability_name_is_whitespace_collapsed() -> Result<(), XsltError>
{
    for (call, expected) in [
        (
            "function-available('Q{&#x20;urn:app&#x9;}lookup', 1)",
            "true",
        ),
        ("function-available('Q{&#xA;urn:app&#xD;}lookup')", "true"),
        ("function-available('Q{urn:app&#xA0;}lookup', 1)", "false"),
        (
            "function-available('Q{ http://www.w3.org/2005/xpath-functions }concat')",
            "true",
        ),
        (
            "system-property('Q{&#x9;http://www.w3.org/1999/XSL/Transform }version')",
            "3.0",
        ),
        (
            "system-property('Q{http://www.w3.org/1999/XSL/Transform&#xA0;}version')",
            "",
        ),
        (
            "element-available('Q{ http://www.w3.org/1999/XSL/Transform }value-of')",
            "true",
        ),
        (
            "type-available('Q{ http://www.w3.org/2001/XMLSchema }string')",
            "true",
        ),
    ] {
        let output = run_availability(
            "3.0",
            &format!(r#"<xsl:template match="/"><xsl:value-of select="{call}"/></xsl:template>"#),
            "<r/>",
        )?;
        assert_eq!(output, expected, "{call}");
    }
    Ok(())
}

// Regression test for a defect found while fixing cool-japan/oxixml#7: the prefix of the name an
// availability function or `system-property` is given must be bound where the call is written,
// since the name is expanded "using the namespace declarations in scope for the expression"
// (XSLT 3.0 §24.1.1, §24.1.4, §24.2.2, §20.4.4). A prefix declared only on some other element of
// the stylesheet is no more in scope than one declared nowhere, so in a `select` the call raises
// the function's own error — `XTDE1400`, `XTDE1440`, `XTDE1428` or `XTDE1390` — and in a pattern
// predicate the error makes the item a non-match (§5.5.4). During a transformation such a prefix
// used to pass, because every prefix the stylesheet declared anywhere did, and the call answered
// as for a name nothing is known under.
#[test]
fn issue_7_a_prefix_declared_elsewhere_in_the_stylesheet_is_not_in_scope() -> Result<(), XsltError>
{
    // `q` is declared, but only on a template that neither call below is written in.
    let elsewhere = r#"<xsl:template name="unused" xmlns:q="urn:q"><xsl:sequence select="q:f()"/></xsl:template>
        <xsl:function name="q:f" xmlns:q="urn:q"><xsl:sequence select="1"/></xsl:function>"#;
    for (call, code, answer) in [
        ("function-available('q:f')", "XTDE1400", "true"),
        ("function-available('q:f', 0)", "XTDE1400", "true"),
        ("function-available('q:g', 1)", "XTDE1400", "false"),
        ("element-available('q:e')", "XTDE1440", "false"),
        ("type-available('q:t')", "XTDE1428", "false"),
        ("system-property('q:p')", "XTDE1390", ""),
    ] {
        for version in ["1.0", "3.0"] {
            let selected = run_availability(
                version,
                &format!(
                    r#"{elsewhere}<xsl:template match="/"><xsl:value-of select="{call}"/></xsl:template>"#
                ),
                "<r/>",
            );
            assert_eq!(
                selected.err().as_ref().and_then(XsltError::code),
                Some(code),
                "{version} select: {call}"
            );
            let matched = run_availability(
                version,
                &format!(
                    r#"{elsewhere}<xsl:template match="/"><xsl:apply-templates select="//*"/></xsl:template>
                       <xsl:template match="*[{call}]">[matched]</xsl:template>
                       <xsl:template match="*" priority="-9">-</xsl:template>"#
                ),
                "<r/>",
            )?;
            assert_eq!(matched, "-", "{version} match: {call}");
            // Declared where the call is written, the same prefix is answered for.
            let in_scope = run_availability(
                version,
                &format!(
                    r#"{elsewhere}<xsl:template match="/" xmlns:q="urn:q">
                         <xsl:apply-templates select="r"/>|<xsl:value-of select="{call}"/>
                       </xsl:template>
                       <xsl:template match="*[{call}]" xmlns:q="urn:q">[matched]</xsl:template>
                       <xsl:template match="*" priority="-9"/>"#
                ),
                "<r/>",
            )?;
            let matched = if answer.is_empty() || answer == "false" {
                ""
            } else {
                "[matched]"
            };
            assert_eq!(in_scope, format!("{matched}|{answer}"), "{version}: {call}");
        }
    }
    Ok(())
}
