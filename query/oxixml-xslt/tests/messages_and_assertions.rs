//! `xsl:message` and `xsl:assert`: XSLT 3.0 §23.1 and §23.2.

use oxixml_infoset::Tree;
use oxixml_xslt::Stylesheet;

const ERR: &str = "http://www.w3.org/2005/xqt-errors";

/// What a stylesheet does whose template rule for `/` holds `body`: the messages it sends, and its
/// result or the code of the error it fails with.
fn run(body: &str) -> (Vec<String>, String) {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:err="{ERR}"><xsl:output method="text"/><xsl:template match="/">{body}</xsl:template></xsl:stylesheet>"#
    );
    let compiled = Stylesheet::compile_str(&text).expect("compiles");
    let source = Tree::parse_str("<r><a>1</a><a>2</a></r>").expect("well-formed");
    let texts = |messages: &[oxixml_xslt::Message]| {
        messages
            .iter()
            .map(|message| message.text().to_owned())
            .collect()
    };
    match compiled.transform(&source.root()) {
        Ok(result) => (texts(result.message_records()), result.as_str().to_owned()),
        Err(error) => (
            texts(error.messages()),
            error.code().unwrap_or("no code").to_owned(),
        ),
    }
}

/// The namespace and the local part of the error `instruction` raises, as `xsl:catch` sees it.
fn caught(instruction: &str) -> String {
    run(&format!(
        r#"<xsl:try>{instruction}<xsl:catch select="'Q{{' || namespace-uri-from-QName($err:code) || '}}' || local-name-from-QName($err:code)"/></xsl:try>"#
    ))
    .1
}

/// §23.2: "the effect of the instruction is governed by the rules for evaluation of an
/// `xsl:message` instruction with the same `select` attribute, `error-code` attribute, and
/// contained sequence constructor, and with the value `terminate="yes"`".
#[test]
fn an_assertion_reads_its_error_code_as_a_message_does() {
    for code in [
        // A prefix that is not bound leaves no valid EQName, and neither does an error.
        "none:e",
        "{'none:e'}",
        "{error()}",
        "{1 div 0}",
        "",
        "a b",
    ] {
        for instruction in [
            format!(r#"<xsl:message terminate="yes" error-code="{code}"/>"#),
            format!(r#"<xsl:assert test="false()" error-code="{code}"/>"#),
        ] {
            assert_eq!(
                caught(&instruction),
                format!("Q{{{ERR}}}XTMM9000"),
                "{instruction}"
            );
        }
    }
    for instruction in [
        r#"<xsl:message terminate="yes" error-code="xml:e"/>"#,
        r#"<xsl:assert test="false()" error-code="xml:e"/>"#,
    ] {
        assert_eq!(
            caught(instruction),
            "Q{http://www.w3.org/XML/1998/namespace}e"
        );
    }
}

/// §23.2: "If the effective boolean value is false, or if a dynamic error occurs during evaluation
/// of the expression, then the assertion fails."
#[test]
fn an_error_in_the_test_makes_the_assertion_fail() {
    for test in [
        "1 div 0",
        "error()",
        "xs:QName('none:a')",
        "//a = 1 to 2, 1",
    ] {
        assert_eq!(
            caught(&format!(
                r#"<xsl:assert test="{test}" xmlns:xs="http://www.w3.org/2001/XMLSchema"/>"#
            )),
            format!("Q{{{ERR}}}XTMM9001"),
            "{test}"
        );
    }
    assert_eq!(caught(r#"<xsl:assert test="//a = 1"/>ok"#), "ok");
}

/// What a failed assertion says is a message, and what `$err:value` holds. An error in it does not
/// replace the failure (§23.1).
#[test]
fn a_failed_assertion_sends_its_message() {
    let (messages, outcome) = run(r#"<xsl:assert test="false()" select="'no', 1"/>"#);
    assert_eq!(messages, ["no 1"]);
    assert_eq!(outcome, "XTMM9001");
    let (messages, outcome) = run(r#"<xsl:assert test="true()" select="'no'"/>ok"#);
    assert_eq!((messages.len(), outcome.as_str()), (0, "ok"));
    assert_eq!(
        run(r#"<xsl:assert test="false()" select="1 div 0"/>"#).1,
        "XTMM9001"
    );
    assert_eq!(
        run(r#"<xsl:try><xsl:assert test="false()"><b/><c/></xsl:assert><xsl:catch select="$err:value ! name()"/></xsl:try>"#).1,
        "b c"
    );
}

/// §23.1: with a `select` attribute, the effect is "the same as if a single `xsl:copy-of`
/// instruction with this `select` attribute were added to the start of the sequence constructor".
#[test]
fn a_message_may_have_both_a_select_attribute_and_content() {
    for instruction in [
        r#"<xsl:message terminate="yes" select="//a">.<xsl:value-of select="3"/></xsl:message>"#,
        r#"<xsl:assert test="false()" select="//a">.<xsl:value-of select="3"/></xsl:assert>"#,
    ] {
        assert_eq!(run(instruction).0, ["12.3"], "{instruction}");
    }
}

/// F&O 3.1 §3.1.1 and XSLT 3.0 §8.3: `$err:value` is the third argument of `fn:error`.
#[test]
fn the_value_of_an_error_is_its_error_object() {
    assert_eq!(
        run(r#"<xsl:try select="error((), 'd', (1, 'b'))"><xsl:catch select="$err:value"/></xsl:try>"#).1,
        "1 b"
    );
    assert_eq!(
        run(
            r#"<xsl:try select="error((), 'd')"><xsl:catch select="count($err:value)"/></xsl:try>"#
        )
        .1,
        "0"
    );
}
