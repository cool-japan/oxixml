//! Unit tests of the parser.

use super::*;
use crate::ast::NodeTest;
use crate::types::NameTest;
use oxixml_infoset::Axis;

fn parse31(source: &str) -> XPathResult<Expr> {
    parse(source, XPathVersion::XPath31, &StaticContext::new())
}

fn parse_at(source: &str, version: XPathVersion) -> XPathResult<Expr> {
    parse(source, version, &StaticContext::new())
}

/// A name is only reserved once the version gives it another meaning, and a function only
/// exists once the version adds it — both make an earlier version report `XPST0017` where
/// 3.1 reports something else entirely.
#[test]
fn the_function_catalogue_and_the_reserved_names_follow_the_version() {
    for source in ["map()", "array()", "switch()", "function()"] {
        let failure = parse_at(source, XPathVersion::XPath20)
            .expect_err("not a function anyone has declared");
        assert_eq!(
            failure.code(),
            Some(XPathErrorCode::Xpst0017),
            "for `{source}` under XPath 2.0"
        );
    }
    assert_eq!(
        parse_at("map()", XPathVersion::XPath31)
            .expect_err("reserved in 3.1")
            .code(),
        Some(XPathErrorCode::Xpst0003)
    );
    assert!(parse_at("map{1:2}", XPathVersion::XPath31).is_ok());

    for source in ["format-number(3, '0000')", "round(1, 2)", "data()"] {
        assert_eq!(
            parse_at(source, XPathVersion::XPath20)
                .expect_err("added after 2.0")
                .code(),
            Some(XPathErrorCode::Xpst0017),
            "for `{source}`"
        );
        assert!(parse_at(source, XPathVersion::XPath31).is_ok(), "{source}");
    }
    // `namespace-node()` is a kind test from 3.0 only; before that it is a function name.
    assert_eq!(
        parse_at("namespace-node(1)", XPathVersion::XPath20)
            .expect_err("no such function")
            .code(),
        Some(XPathErrorCode::Xpst0017)
    );
}

#[test]
fn an_inline_function_may_not_repeat_a_parameter_name() {
    let failure = parse31("function($a, $a) { $a }").expect_err("a repeated parameter");
    assert_eq!(failure.code(), Some(XPathErrorCode::Xqst0039));
    assert!(parse31("function($a, $b) { $a }").is_ok());
    // The body may be empty from 3.1 onwards, and not before.
    assert!(parse31("function($a) {}").is_ok());
    assert_eq!(
        parse_at("function($a) {}", XPathVersion::XPath30)
            .expect_err("3.0 requires an expression")
            .code(),
        Some(XPathErrorCode::Xpst0003)
    );
}

#[test]
fn abbreviations_normalize() -> XPathResult<()> {
    let expression = parse31("//b")?;
    let Expr::Path(left, right) = &expression else {
        panic!("expected a path");
    };
    assert!(matches!(**left, Expr::Path(_, _)));
    let Expr::Step(step) = &**right else {
        panic!("expected a step");
    };
    assert_eq!(step.axis, Axis::Child);
    assert_eq!(
        step.node_test,
        NodeTest::Name(NameTest::Name(ExpandedName::new(None::<String>, "b")))
    );
    Ok(())
}

#[test]
fn precedence_binds_as_the_grammar_says() -> XPathResult<()> {
    // `1 + 2 * 3` is `1 + (2 * 3)`.
    let expression = parse31("1 + 2 * 3")?;
    let Expr::Binary { op, right, .. } = &expression else {
        panic!("expected a binary expression");
    };
    assert_eq!(*op, BinaryOp::Add);
    assert!(matches!(
        **right,
        Expr::Binary {
            op: BinaryOp::Multiply,
            ..
        }
    ));
    Ok(())
}

#[test]
fn keywords_are_only_operators_in_operator_position() -> XPathResult<()> {
    assert!(matches!(parse31("child::div")?, Expr::Step(_)));
    assert!(matches!(
        parse31("a div b")?,
        Expr::Binary {
            op: BinaryOp::Divide,
            ..
        }
    ));
    assert!(matches!(parse31("/div")?, Expr::Path(_, _)));
    Ok(())
}

#[test]
fn version_gates_reject_later_constructs() {
    let context = StaticContext::new();
    for source in [
        "1 to 3",
        "1 idiv 2",
        "a intersect b",
        "a eq b",
        "a is b",
        "'a' || 'b'",
        "a ! b",
        "for $x in 1 return $x",
        "if (1) then 2 else 3",
        "1 instance of xs:integer",
        "1 cast as xs:string",
        "map { 1 : 2 }",
        "[1, 2]",
        "fn:abs#1",
        "function($x) { $x }",
    ] {
        assert!(
            parse(source, XPathVersion::XPath10, &context).is_err(),
            "`{source}` must not parse as XPath 1.0"
        );
        assert!(
            parse(source, XPathVersion::XPath31, &context).is_ok(),
            "`{source}` must parse as XPath 3.1"
        );
    }
}

#[test]
fn static_errors_are_reported() {
    let context = StaticContext::new();
    assert_eq!(
        parse("$nope", XPathVersion::XPath31, &context)
            .expect_err("undeclared")
            .code(),
        Some(XPathErrorCode::Xpst0008)
    );
    assert_eq!(
        parse("nope:x", XPathVersion::XPath31, &context)
            .expect_err("unbound prefix")
            .code(),
        Some(XPathErrorCode::Xpst0081)
    );
    assert_eq!(
        parse("fn:no-such-function()", XPathVersion::XPath31, &context)
            .expect_err("unknown function")
            .code(),
        Some(XPathErrorCode::Xpst0017)
    );
    assert_eq!(
        parse("1 +", XPathVersion::XPath31, &context)
            .expect_err("truncated")
            .code(),
        Some(XPathErrorCode::Xpst0003)
    );
    assert!(parse("1 2", XPathVersion::XPath31, &context).is_err());
}

#[test]
fn bindings_are_in_scope_for_later_bindings_and_the_body() -> XPathResult<()> {
    parse31("for $x in (1, 2), $y in $x return $x + $y")?;
    parse31("let $x := 1, $y := $x + 1 return $y")?;
    parse31("some $x in (1, 2) satisfies $x = 1")?;
    parse31("function($x) { $x + 1 }")?;
    assert!(parse31("(for $x in 1 return $x) + $x").is_err());
    Ok(())
}

#[test]
fn placeholders_become_partial_applications() -> XPathResult<()> {
    assert!(matches!(
        parse31("fn:substring(?, 2)")?,
        Expr::PartialCall { .. }
    ));
    assert!(matches!(
        parse31("fn:substring('abc', 2)")?,
        Expr::FunctionCall { .. }
    ));
    // `?a` inside an argument list is a unary lookup, not a placeholder.
    assert!(matches!(
        parse31("fn:count(?a)")?,
        Expr::FunctionCall { .. }
    ));
    Ok(())
}

#[test]
fn the_arrow_operator_rewrites_to_a_call() -> XPathResult<()> {
    let expression = parse31("'abc' => fn:upper-case()")?;
    let Expr::FunctionCall { name, arguments } = &expression else {
        panic!("expected a function call");
    };
    assert_eq!(name.local_name(), "upper-case");
    assert_eq!(arguments.len(), 1);
    Ok(())
}

#[test]
fn comments_and_whitespace_are_ignored() -> XPathResult<()> {
    assert_eq!(parse31("1 (: two :) + 2")?, parse31("1+2")?);
    Ok(())
}

/// XPath 3.1 §2.1.1: "If an expression contains a prefix that is not in the statically known
/// namespaces, a static error is raised [err:XPST0081]". The error says which, wherever in the
/// grammar each stands, and keeps the position and the message of the first.
#[test]
fn an_unbound_prefix_error_names_all_of_them() {
    let context = StaticContext::new().with_namespace("ok", "urn:ok");
    let prefixes = |source: &str| {
        let error = parse(source, XPathVersion::XPath31, &context).expect_err(source);
        assert_eq!(error.code(), Some(XPathErrorCode::Xpst0081), "{source}");
        (error.unbound_prefixes().join(" "), error.offset())
    };
    for (source, expected, offset) in [
        ("a:x", "a", 0),
        ("ok:x/a:x", "a", 5),
        ("a:*/@b:*/ok:*", "a b", 0),
        ("a:f(b:g#2, $c:v)", "a b c", 0),
        ("a:x[b:x]/a:y | c:x", "a b c", 0),
        (". cast as a:t, . castable as b:t?", "a b", 10),
        (
            "function($a:x as b:t*) as map(c:t, d:t) {$a:x}",
            "a b c d",
            10,
        ),
        ("element(a:x, b:t), attribute(c:x)", "a b c", 8),
        // The syntax error at the end leaves what stands before it.
        ("a:x + b:x + ]", "a b", 0),
    ] {
        assert_eq!(
            prefixes(source),
            (expected.to_owned(), Some(offset)),
            "{source}"
        );
    }
    let other = parse("$nope", XPathVersion::XPath31, &context).expect_err("undeclared");
    assert!(other.unbound_prefixes().is_empty());
}
