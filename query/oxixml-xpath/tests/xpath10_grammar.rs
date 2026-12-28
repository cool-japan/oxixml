//! The grammar of [XPath 1.0](https://www.w3.org/TR/1999/REC-xpath-19991116/) where a later
//! version has more, or reads the same text another way.

use oxixml_infoset::Tree;
use oxixml_xpath::{StaticContext, XPath, XPathErrorCode, XPathResult, XPathVersion};
use std::sync::Arc;

/// The string value of `expression` as XPath 1.0, from the root of `document`.
fn string(expression: &str, document: &str) -> XPathResult<String> {
    let tree = Tree::parse_str(document)?;
    XPath::compile_10(expression)?.evaluate_to_string(tree.root())
}

fn later(expression: &str) -> XPathResult<()> {
    let scope = StaticContext::new().with_variable("v");
    XPath::compile(expression, XPathVersion::XPath20, scope).map(|_| ())
}

/// Every one of these is an expression of XPath 2.0 whose characters XPath 1.0 has too, and none
/// is produced by the XPath 1.0 grammar.
#[test]
fn forms_that_later_versions_added_are_syntax_errors() {
    for expression in [
        "a union b",      // [18] UnionExpr has `|` alone
        "/r//(a | b)",    // [4] Step
        "/r/(a)",         // [4] Step
        "/r/'x'",         // [4] Step
        "/r/3",           // [4] Step
        "/r/$v",          // [4] Step
        "/r/string()",    // [4] Step
        "+1",             // [27] UnaryExpr
        "1 + + 1",        // [27] UnaryExpr
        "1 (: one :)",    // [39] ExprWhitespace
        "(: one :) 1",    // [39] ExprWhitespace
        "a[(: one :) 1]", // [39] ExprWhitespace
        "()",             // [15] PrimaryExpr
        "count(())",      // [15] PrimaryExpr
        "'it''s'",        // [29] Literal
        "\"a\"\"b\"",     // [29] Literal
        "1e3",            // [30] Number
        "a | -1",         // [18] UnionExpr
        "/r/a[1] | -b",   // [18] UnionExpr
        ".[a]",           // [12] AbbreviatedStep
        "a/..[b]",        // [12] AbbreviatedStep
    ] {
        let scope = StaticContext::new().with_variable("v");
        let error = XPath::compile(expression, XPathVersion::XPath10, scope)
            .expect_err("not an XPath 1.0 expression");
        assert_eq!(error.code(), Some(XPathErrorCode::Xpst0003), "{expression}");
        assert_eq!(later(expression), Ok(()), "{expression}");
    }
}

/// What XPath 1.0 does have next to them: §2.1, §3.3 and §3.7.
#[test]
fn forms_that_look_like_them_are_not() -> XPathResult<()> {
    let document = "<r><union>u</union><a>1</a><b>2</b></r>";
    for (expression, expected) in [
        ("string(/r/union)", "u"),
        ("string((/r/a | /r/b)[2])", "2"),
        ("string((/r | /r/a)/b)", "2"),
        ("count((/r)//*)", "3"),
        ("count(/r/.)", "1"),
        ("count(/r/a/..)", "1"),
        ("count(//.)", "8"),
        ("('x')", "x"),
        ("\"it's\"", "it's"),
        ("1.", "1"),
        (".5", "0.5"),
        ("count(/r/a|/r/b)", "2"),
    ] {
        assert_eq!(string(expression, document)?, expected, "{expression}");
    }
    Ok(())
}

/// §3.5: `UnaryExpr ::= UnionExpr | '-' UnaryExpr`, so the sign applies to the union. In document
/// order the first node of `/r/a | /r/b` is `b`, 4. XPath 2.0 reads `(- /r/a) | /r/b`, whose left
/// operand is not a node.
#[test]
fn the_sign_binds_less_tightly_than_the_union() -> XPathResult<()> {
    let document = "<r><b>4</b><a>3</a></r>";
    assert_eq!(string("- /r/a | /r/b", document)?, "-4");
    assert_eq!(string("- - /r/a | /r/b", document)?, "4");
    assert_eq!(string("1 - /r/a | /r/b", document)?, "-3");
    assert_eq!(string("2 * - /r/a | /r/b", document)?, "-8");
    let tree = Tree::parse_str("<r><b>4</b><a>3</a></r>")?;
    let error = XPath::compile("- /r/a | /r/b", XPathVersion::XPath20, StaticContext::new())?
        .evaluate(tree.root())
        .expect_err("a number is no operand of a union");
    assert_eq!(error.code(), Some(XPathErrorCode::Xpty0004));
    Ok(())
}

/// §3.4: "The effect of the above grammar is that the order of precedence is … `=`, `!=` … `<=`,
/// `<`, `>=`, `>` and the operators are all left associative. For example, `3 > 2 > 1` is
/// equivalent to `(3 > 2) > 1`, which evaluates to false."
#[test]
fn comparisons_associate_to_the_left() -> XPathResult<()> {
    for (expression, expected) in [
        ("3 > 2 > 1", "false"),
        ("3 > 2 >= 1", "true"),
        // `1 = (3 > 2)`, where `=` and `>` at one level give `(1 = 3) > 2`.
        ("1 = 3 > 2", "true"),
        ("2 = 2 = 2", "true"),
        ("2 != 2 != 1", "true"),
    ] {
        assert_eq!(string(expression, "<r/>")?, expected, "{expression}");
    }
    let error = XPath::compile("3 > 2 > 1", XPathVersion::XPath20, StaticContext::new())
        .expect_err("XPath 2.0 §3.5 has one comparison");
    assert_eq!(error.code(), Some(XPathErrorCode::Xpst0003));
    Ok(())
}

/// A long chain of comparisons ends in a result or in an error, not in a stack overflow.
#[test]
fn a_long_chain_of_comparisons_does_not_overflow_the_stack() {
    let outcome = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let expression = format!("1{}", " = 1".repeat(100_000));
            XPath::compile_10(&expression)?.evaluate_to_string_without_context()
        })
        .expect("the thread starts")
        .join()
        .expect("the thread finishes");
    match outcome {
        Ok(value) => assert_eq!(value, "true"),
        Err(error) => assert_eq!(error.code(), Some(XPathErrorCode::Xpdy0130)),
    }
}

/// `ArrowExpr` is new in [XPath 3.1](https://www.w3.org/TR/xpath-31/#id-arrow-operator).
#[test]
fn the_arrow_operator_is_of_xpath_31() {
    for (version, accepted) in [
        (XPathVersion::XPath10, false),
        (XPathVersion::XPath20, false),
        (XPathVersion::XPath30, false),
        (XPathVersion::XPath31, true),
    ] {
        let compiled = XPath::compile("'a' => upper-case()", version, StaticContext::new());
        match compiled {
            Ok(_) => assert!(accepted, "{version}"),
            Err(error) => {
                assert!(!accepted, "{version}");
                assert_eq!(error.code(), Some(XPathErrorCode::Xpst0003), "{version}");
            }
        }
    }
}

/// What a host derives may have a parenthesized step; the precedence is still that of XPath 1.0.
#[test]
fn a_derived_expression_keeps_the_meaning_of_its_version() -> XPathResult<()> {
    let tree = Tree::parse_str("<r><b>4</b><a>3</a></r>")?;
    let scope = Arc::new(StaticContext::new());
    let derived = |text: &str| {
        XPath::compile_derived(text, XPathVersion::XPath10, Arc::clone(&scope))?
            .evaluate_to_string(tree.root())
    };
    assert_eq!(derived("string(//(a | b)[1])")?, "4");
    assert_eq!(derived("- /r/a | /r/b")?, "-4");
    assert_eq!(derived("'it''s'")?, "it's");
    assert!(derived("//a union //b").is_err());
    Ok(())
}

/// The two parts of `NCName:*` and of `*:NCName` stand next to one another whatever the letters
/// of the name: XPath 3.1 §A.2.4.1.
#[test]
fn a_wildcard_may_have_a_name_that_is_not_ascii() -> XPathResult<()> {
    let tree = Tree::parse_str("<r xmlns:é='urn:é'><é:ü>1</é:ü><ü>2</ü></r>")?;
    let scope = Arc::new(StaticContext::new().with_namespace("é", "urn:é"));
    let count = |text: &str| {
        XPath::compile_shared(text, XPathVersion::XPath31, Arc::clone(&scope))?
            .evaluate_to_number(tree.root())
    };
    assert_eq!(count("count(//é:*)")?, 1.0);
    assert_eq!(count("count(//*:ü)")?, 2.0);
    Ok(())
}
