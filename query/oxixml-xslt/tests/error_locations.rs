//! Where an error says it is, and what the transformation had said by then.
//!
//! The lines and columns are counted by hand in the stylesheets below: a position is that of the
//! `<` of the start tag, both numbers counting from one. That it is the innermost instruction is
//! what [XSLT 3.0 §8.3](https://www.w3.org/TR/xslt-30/#element-catch) asks of `$err:line-number`.

use oxixml_infoset::Tree;
use oxixml_xslt::{
    CompiledStylesheet, MemoryResolver, Parameters, StaticOptions, Stylesheet, XsltError,
};
use std::sync::{Arc, Mutex};

const HEAD: &str = r#"<xsl:stylesheet version="2.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:f="urn:f" xmlns:err="http://www.w3.org/2005/xqt-errors" xmlns:xs="http://www.w3.org/2001/XMLSchema" exclude-result-prefixes="f err xs">"#;

/// `body` as a stylesheet module, starting on line 2.
fn module(body: &str) -> String {
    format!("{HEAD}\n{body}\n</xsl:stylesheet>")
}

fn try_compile(body: &str) -> Result<CompiledStylesheet, XsltError> {
    let resolver = MemoryResolver::new()
        .with_document("urn:broken.xsl", "<a\n  b='c'>\n  <a></b>")
        .with_document(
            "urn:lib.xsl",
            &module("<xsl:template name=\"lib\">\n  <xsl:value-of select=\"1 div 0\"/>\n</xsl:template>"),
        )
        .with_document("urn:static.xsl", &module("<xsl:template name=\"x\">\n <xsl:nope/>\n</xsl:template>"));
    Stylesheet::compile_str_with(
        &module(body),
        StaticOptions::new()
            .with_base_uri("urn:main.xsl")
            .with_resolver(Arc::new(resolver)),
    )
}

fn static_error(body: &str) -> XsltError {
    try_compile(body).expect_err("the stylesheet is in error")
}

fn transform(body: &str) -> Result<String, XsltError> {
    let source = Tree::parse_str("<in/>").expect("well-formed");
    Ok(try_compile(body)?.transform(&source.root())?.into_string())
}

/// `(code, location)` of the error transforming with `body` ends in.
#[track_caller]
fn assert_fails(body: &str, code: &str, location: &str) {
    let error = transform(body).expect_err("the transformation fails");
    let at = error.location().map(ToString::to_string);
    assert_eq!(
        (error.code(), at.as_deref()),
        (Some(code), Some(location)),
        "{error}"
    );
}

#[test]
fn a_static_error_names_module_line_and_column() {
    let error = static_error("<xsl:template match=\"/\">\n    <xsl:nope/>\n</xsl:template>");
    let location = error.location().expect("located");
    assert_eq!(location.system_id(), Some("urn:main.xsl"));
    assert_eq!((location.line(), location.column()), (Some(3), Some(5)));
    assert!(
        error
            .to_string()
            .starts_with("urn:main.xsl:3:5: XTSE0010: "),
        "{error}"
    );
}

#[test]
fn errors_found_after_all_declarations_are_read_are_located_too() {
    for (body, code, at) in [
        (
            "<xsl:template name=\"t\"/>\n<xsl:template match=\"/\"><a>\n <xsl:call-template name=\"t\"><xsl:with-param name=\"p\"/></xsl:call-template></a></xsl:template>",
            "XTSE0680",
            "urn:main.xsl:4:2",
        ),
        (
            "<xsl:variable name=\"v\" select=\"1\"/>\n  <xsl:variable name=\"v\" select=\"2\"/>",
            "XTSE0630",
            "urn:main.xsl:3:3",
        ),
        (
            "\n<xsl:variable name=\"v\" select=\"$v\"/>",
            "XPST0008",
            "urn:main.xsl:3:1",
        ),
        (
            "<xsl:template match=\"/\">\n\n <a xsl:use-attribute-sets=\"none\"/></xsl:template>",
            "XTSE0710",
            "urn:main.xsl:4:2",
        ),
        (
            "<xsl:template match=\"/\">\n <xsl:apply-templates>\n  <xsl:with-param name=\"p\" select=\"1 +\"/></xsl:apply-templates></xsl:template>",
            "XPST0003",
            "urn:main.xsl:4:3",
        ),
        (
            "<xsl:template name=\"t\">\n  <xsl:param name=\"p\" select=\"$q +\"/></xsl:template>",
            "XPST0003",
            "urn:main.xsl:3:3",
        ),
        (
            "\n <xsl:include href=\"urn:missing.xsl\"/>",
            "XTSE0165",
            "urn:main.xsl:3:2",
        ),
        (
            "<xsl:include href=\"urn:static.xsl\"/>",
            "XTSE0010",
            "urn:static.xsl:3:2",
        ),
    ] {
        let error = static_error(body);
        let shown = error.location().map(ToString::to_string);
        assert_eq!(
            (error.code(), shown.as_deref()),
            (Some(code), Some(at)),
            "{error}"
        );
    }
}

#[test]
fn a_module_that_is_not_well_formed_is_where_the_error_is() {
    for error in [
        static_error("<xsl:include href=\"urn:broken.xsl\"/>"),
        Stylesheet::compile_str_with(
            "<a\n  b='c'>\n  <a></b>",
            StaticOptions::new().with_base_uri("urn:broken.xsl"),
        )
        .expect_err("the text is not well-formed"),
    ] {
        assert!(error.is("XTSE0165"));
        let location = error.location().expect("located");
        assert_eq!(location.system_id(), Some("urn:broken.xsl"));
        // Line 3 is the one with the end tag that does not match.
        assert_eq!(location.line(), Some(3));
    }
}

#[test]
fn a_dynamic_error_names_the_innermost_instruction() {
    // An instruction in a literal result element in a template called from another module's.
    assert_fails(
        "<xsl:include href=\"urn:lib.xsl\"/><xsl:template match=\"/\">\n <a><xsl:call-template name=\"lib\"/></a></xsl:template>",
        "FOAR0001",
        "urn:lib.xsl:3:3",
    );
    // An attribute value template of a literal result element.
    assert_fails(
        "<xsl:template match=\"/\">\n <a>\n  <b c=\"{1 div 0}\"/></a></xsl:template>",
        "FOAR0001",
        "urn:main.xsl:4:3",
    );
    // A test, and a variable.
    assert_fails(
        "<xsl:template match=\"/\">\n <xsl:if test=\"1 div 0 = 1\">x</xsl:if></xsl:template>",
        "FOAR0001",
        "urn:main.xsl:3:2",
    );
    assert_fails(
        "<xsl:template match=\"/\"><xsl:for-each select=\"*\">\n  <xsl:variable name=\"v\" select=\"1 div 0\"/>\n<xsl:value-of select=\"$v\"/></xsl:for-each></xsl:template>",
        "FOAR0001",
        "urn:main.xsl:3:3",
    );
}

#[test]
fn a_call_of_a_template_that_does_not_exist_is_located() {
    assert_fails(
        "<xsl:template match=\"/\">\n  <xsl:call-template name=\"none\"/>\n</xsl:template>",
        "XTSE0650",
        "urn:main.xsl:3:3",
    );
}

#[test]
fn a_binding_that_fails_is_located_at_the_binding_element() {
    assert_fails(
        "<xsl:template match=\"/\"><xsl:value-of select=\"$g\"/></xsl:template>\n   <xsl:variable name=\"g\" select=\"1 div 0\"/>",
        "FOAR0001",
        "urn:main.xsl:3:4",
    );
    // A default that does not fit is the parameter's fault, a supplied value the caller's.
    let called = "<xsl:template name=\"t\">\n  <xsl:param name=\"p\" as=\"xs:integer\" select=\"'x'\"/><a/></xsl:template>\n<xsl:template match=\"/\">\n ";
    assert_fails(
        &format!("{called}<xsl:call-template name=\"t\"/></xsl:template>"),
        "XTTE0600",
        "urn:main.xsl:3:3",
    );
    assert_fails(
        &format!(
            "{called}<xsl:call-template name=\"t\"><xsl:with-param name=\"p\" select=\"'y'\"/></xsl:call-template></xsl:template>"
        ),
        "XTTE0590",
        "urn:main.xsl:5:2",
    );
}

#[test]
fn an_error_in_a_stylesheet_function_is_located_in_the_function() {
    assert_fails(
        "<xsl:function name=\"f:x\">\n <xsl:sequence select=\"1 div 0\"/></xsl:function>\n<xsl:template match=\"/\"><xsl:value-of select=\"f:x() + 1\"/></xsl:template>",
        "FOAR0001",
        "urn:main.xsl:3:2",
    );
}

#[test]
fn a_catch_reads_module_and_line_of_an_included_module() {
    let text = transform(
        "<xsl:include href=\"urn:lib.xsl\"/><xsl:output method=\"text\"/><xsl:template match=\"/\"><xsl:try><xsl:call-template name=\"lib\"/><xsl:catch><xsl:value-of select=\"$err:module, $err:line-number, $err:column-number\"/></xsl:catch></xsl:try></xsl:template>",
    )
    .expect("the error is caught");
    assert_eq!(text, "urn:lib.xsl 3 3");
}

#[test]
fn an_error_about_the_invocation_has_no_location() {
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let error = try_compile("<xsl:template match=\"/\"/>")
        .expect("compiles")
        .transform_with(
            &source.root(),
            &Parameters::new().with_initial_template("absent"),
        )
        .expect_err("there is no such template");
    assert!(error.is("XTDE0040"), "{error}");
    assert_eq!(error.location(), None);
    assert!(error.to_string().starts_with("XTDE0040: "), "{error}");
}

/// The texts the sink heard, whatever the outcome, with the outcome.
fn heard(body: &str) -> (Vec<String>, Result<Vec<String>, XsltError>) {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    let parameters = Parameters::new().with_message_sink(move |message| {
        sink.lock()
            .expect("no sink panicked")
            .push(message.text().to_owned());
    });
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let outcome = try_compile(body)
        .expect("compiles")
        .transform_with(&source.root(), &parameters)
        .map(|done| done.messages().to_vec());
    let heard = heard.lock().expect("no sink panicked").clone();
    (heard, outcome)
}

#[test]
fn the_messages_of_a_transformation_that_fails_are_kept() {
    let error = transform(
        "<xsl:template match=\"/\">\n <xsl:message>one</xsl:message>\n  <xsl:message terminate=\"yes\">two</xsl:message></xsl:template>",
    )
    .expect_err("terminated");
    // XSLT 3.0 §23.1: the default error code is XTMM9000.
    assert!(error.is("XTMM9000"));
    let messages: Vec<(String, bool)> = error
        .messages()
        .iter()
        .map(|message| (message.to_string(), message.terminates()))
        .collect();
    assert_eq!(
        messages,
        [
            ("urn:main.xsl:3:2: one".to_owned(), false),
            ("urn:main.xsl:4:3: two".to_owned(), true)
        ]
    );
    // One that fails for another reason, after a message in a global variable.
    let error = transform(
        "<xsl:variable name=\"g\"><xsl:message>global</xsl:message></xsl:variable><xsl:template match=\"/\"><xsl:value-of select=\"$g, 1 div 0\"/></xsl:template>",
    )
    .expect_err("division by zero");
    assert_eq!(error.messages().len(), 1);
    assert_eq!(error.messages()[0].text(), "global");
}

#[test]
fn the_sink_is_called_while_the_transformation_runs() {
    let body = "<xsl:template match=\"/\"><xsl:message>one</xsl:message><xsl:message>two</xsl:message><xsl:value-of select=\"1 div 0\"/></xsl:template>";
    let running = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&running);
    let parameters = Parameters::new().with_message_sink(move |message| {
        sink.lock()
            .expect("no panic")
            .push(message.text().to_owned());
    });
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let outcome = try_compile(body)
        .expect("compiles")
        .transform_with(&source.root(), &parameters);
    assert!(outcome.is_err());
    assert_eq!(*running.lock().expect("no panic"), ["one", "two"]);
}

#[test]
fn a_sink_hears_content_that_is_evaluated_twice_once() {
    let said = "<xsl:message>said</xsl:message>";
    for body in [
        format!("<xsl:where-populated>{said}<a>x</a></xsl:where-populated>"),
        format!("<xsl:where-populated>{said}<a/></xsl:where-populated>"),
        format!("<a>{said}<xsl:on-empty>nothing</xsl:on-empty></a>"),
        format!("<a>{said}<b/><xsl:on-empty>nothing</xsl:on-empty></a>"),
        format!(
            "<xsl:where-populated><a>{said}<xsl:on-empty>nothing</xsl:on-empty></a></xsl:where-populated>"
        ),
    ] {
        let (heard, outcome) = heard(&format!("<xsl:template match=\"/\">{body}</xsl:template>"));
        assert_eq!(heard, ["said"], "{body}");
        assert_eq!(outcome.expect("succeeds"), ["said"], "{body}");
    }
}

#[test]
fn a_global_that_waits_for_another_says_everything_once() {
    let globals = |later: &str| {
        format!(
            "<xsl:variable name=\"a\"><xsl:message>a</xsl:message><xsl:value-of select=\"$b\"/></xsl:variable><xsl:variable name=\"b\" select=\"{later}\"/><xsl:template match=\"/\"><xsl:value-of select=\"$a, $b, $a\"/></xsl:template>"
        )
    };
    let (told, outcome) = heard(&globals("1"));
    assert_eq!(told, ["a"]);
    assert_eq!(outcome.expect("succeeds"), ["a"]);
    let failing = "<xsl:variable name=\"b\"><xsl:message>b</xsl:message><xsl:value-of select=\"1 div 0\"/></xsl:variable><xsl:template match=\"/\"><xsl:value-of select=\"$b\"/></xsl:template>";
    let (told, outcome) = heard(failing);
    assert_eq!(told, ["b"]);
    assert_eq!(outcome.expect_err("division by zero").messages().len(), 1);
}

/// [F&O 3.1](https://www.w3.org/TR/xpath-functions-31/#func-transform) leaves the destination of
/// the messages of `fn:transform` to the implementation: they join those of the transformation that calls it.
#[test]
fn the_messages_of_a_nested_transformation_are_heard() {
    let nested = |options: &str, message: &str| {
        format!(
            "<xsl:variable name=\"inner\"><xsl:text>&lt;xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>&lt;xsl:template name='xsl:initial-template'>{message}&lt;/xsl:template>&lt;/xsl:stylesheet></xsl:text></xsl:variable>\
             <xsl:template match=\"/\"><xsl:message>before</xsl:message><xsl:sequence select=\"transform(map{{'stylesheet-text': string($inner){options}}})?output\"/><xsl:message>after</xsl:message></xsl:template>"
        )
    };
    let says = "&lt;xsl:message>inner&lt;/xsl:message>";
    let (sink, outcome) = heard(&nested("", says));
    assert_eq!(sink, ["before", "inner", "after"]);
    assert_eq!(outcome.expect("runs"), sink);
    let (sink, _) = heard(&nested(", 'enable-messages': false()", says));
    assert_eq!(sink, ["before", "after"]);

    let (sink, outcome) = heard(&nested(
        "",
        "&lt;xsl:message terminate='yes'>inner&lt;/xsl:message>",
    ));
    assert_eq!(sink, ["before", "inner"]);
    let error = outcome.expect_err("terminated");
    assert_eq!(error.code(), Some("XTMM9000"));
    // The code is not repeated in the description.
    assert!(!error.message().contains("XTMM9000"), "{}", error.message());
}
