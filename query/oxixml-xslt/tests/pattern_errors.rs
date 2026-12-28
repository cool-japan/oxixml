//! Which error a pattern that does not compile raises.
//!
//! `XTSE0340` is for an attribute whose value "does not match the production Pattern30" (XSLT 3.0
//! §5.5.2). A pattern that does match it and holds an expression
//! that is wrong raises the error of that expression, as it would anywhere else in the stylesheet
//! (§2.12), however the pattern is matched.

use oxixml_xslt::Stylesheet;

/// The error of compiling `pattern` as a match pattern, as `(code, message)`.
fn error(pattern: &str) -> (String, String) {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:template match="{pattern}"/></xsl:stylesheet>"#
    );
    match Stylesheet::compile_str(&text) {
        Ok(_) => ("compiles".to_owned(), String::new()),
        Err(error) => (
            error.code().unwrap_or("no code").to_owned(),
            error.message().to_owned(),
        ),
    }
}

/// The three forms of an alternative: matched step by step, and matched as an expression because
/// of a parenthesized step or of `intersect`.
#[test]
fn an_error_in_a_predicate_keeps_its_code_in_every_form_of_pattern() {
    for (predicate, code) in [
        ("nope()", "XPST0017"),
        ("$nope", "XPST0008"),
        ("nope:a", "XPST0081"),
        ("1 +", "XPST0003"),
        ("1 instance of xs:nope", "XPST0051"),
    ] {
        for pattern in ["a[P]", "(a | b)[P]", "c/(a | b)[P]", "a[P] intersect b"] {
            let pattern = pattern.replace('P', predicate);
            assert_eq!(error(&pattern).0, code, "{pattern}");
        }
    }
    // The message quotes the pattern and not the expression it is matched as.
    let (_, message) = error("c/(a | b)[nope()]");
    assert!(message.contains("`c/(a | b)[nope()]`"), "{message}");
}

#[test]
fn a_text_that_is_no_pattern_is_xtse0340() {
    for text in [
        "a + 1",
        "(a | b) + 1",
        "ancestor::a",
        "(a | ..)",
        "fn:none()",
        "a[1](b)",
        "(a | 1)",
    ] {
        assert_eq!(error(text).0, "XTSE0340", "{text}");
    }
}

/// The ceiling on the nesting of an expression applies to a pattern matched as one, and the error
/// says so.
#[test]
fn a_pattern_that_nests_too_deeply_says_so() {
    let nested =
        |depth: usize| (0..depth).fold("a".to_owned(), |inner, _| format!("x/({inner} | b)[c]"));
    let (code, message) = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || error(&nested(64)))
        .expect("the thread starts")
        .join()
        .expect("nothing overflows");
    assert_eq!(code, "XPST0003");
    assert!(
        message.contains("nests more than 64 levels deep"),
        "{message}"
    );
}
