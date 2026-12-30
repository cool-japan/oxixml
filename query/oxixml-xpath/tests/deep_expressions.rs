//! Expressions that nest deeply, or have a great many operators, on a thread with the 2 MiB of
//! stack that `std::thread::spawn` gives it. Running out of stack aborts the process, so a test
//! here fails by taking the whole test program down with it.

use oxixml_xpath::{StaticContext, XPath, XPathErrorCode, XPathResult, XPathVersion};

const STACK: usize = 2 * 1024 * 1024;

/// The string value of `expression`, compiled, evaluated and freed on a thread of [`STACK`].
fn evaluated(expression: String) -> XPathResult<String> {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let compiled =
                XPath::compile(&expression, XPathVersion::XPath31, StaticContext::new())?;
            compiled.evaluate_to_string_in(&compiled.context())
        })
        .expect("the thread starts")
        .join()
        .expect("the thread finishes")
}

/// `count` times `term`, with `operator` in between, and `last` behind it.
fn chain(term: &str, operator: &str, count: usize, last: &str) -> String {
    let mut out = format!("{term}{operator}").repeat(count);
    out.push_str(last);
    out
}

/// XPath 3.1 §3.8: `and` is true when every operand is, `or` when one is.
#[test]
fn chains_of_logical_operators_take_no_stack() {
    for (expression, expected) in [
        (chain("true()", " and ", 100_000, "true()"), "true"),
        (chain("true()", " and ", 100_000, "false()"), "false"),
        (chain("false()", " or ", 100_000, "false()"), "false"),
        (chain("false()", " or ", 100_000, "true()"), "true"),
        // `and` binds more tightly than `or`.
        (
            chain("true() and false()", " or ", 50_000, "true() and true()"),
            "true",
        ),
    ] {
        assert_eq!(evaluated(expression).as_deref(), Ok(expected));
    }
}

/// XPath 3.1 §3.8.1: once an operand has settled the result, a processor need not evaluate the
/// rest, and this one says that it does not.
#[test]
fn a_chain_stops_at_the_operand_that_settles_it() {
    let expression = chain("true()", " and ", 1_000, "false() and error()");
    assert_eq!(evaluated(expression).as_deref(), Ok("false"));
    let expression = chain("false()", " or ", 1_000, "true() or error()");
    assert_eq!(evaluated(expression).as_deref(), Ok("true"));
    let error = evaluated(chain("true()", " and ", 1_000, "error() and false()"))
        .expect_err("the operand before `false()` fails");
    assert_eq!(error.name().local_name(), "FOER0000");
}

/// Simple maps, predicates and lookups stand behind their operand, without limit.
#[test]
fn chains_of_postfix_expressions_take_no_stack() {
    for (expression, expected) in [
        (
            chain("(1, 2)", "", 1, &" ! (. + 1)".repeat(50_000)),
            "50001 50002",
        ),
        (format!("(7, 8){}", "[1]".repeat(50_000)), "7"),
        (format!("(1 to 2000000000)[3]{}", "[1]".repeat(50_000)), "3"),
        (format!("count(map{{}}{})", "?a".repeat(50_000)), "0"),
    ] {
        let expression = format!("string-join({expression}, ' ')");
        assert_eq!(evaluated(expression).as_deref(), Ok(expected));
    }
}

/// XPath 3.1 §3.9 to §3.11: each binding is in scope for those behind it and for the body.
#[test]
fn a_great_many_variables_take_no_stack() {
    let bound = |clause: &str, assign: &str, body: &str| {
        let bindings: Vec<String> = (0..40_000)
            .map(|index| match index {
                0 => format!("$v0 {assign} 1"),
                _ => format!("$v{index} {assign} $v{} + 1", index - 1),
            })
            .collect();
        format!("{clause} {} {body}", bindings.join(", "))
    };
    for (expression, expected) in [
        (bound("let", ":=", "return $v39999"), "40000"),
        (bound("for", "in", "return $v39999"), "40000"),
        (bound("some", "in", "satisfies $v39999 = 40000"), "true"),
        (bound("every", "in", "satisfies $v39999 = 1"), "false"),
    ] {
        assert_eq!(evaluated(expression).as_deref(), Ok(expected));
    }
}

/// The tuples of several bindings come in the order of nested loops, and a quantified expression
/// ends at the first that settles it.
#[test]
fn several_bindings_are_nested_loops() {
    for (expression, expected) in [
        (
            "string-join(for $a in 1 to 2, $b in ($a, 9), $c in ('x', 'y') return $a || $b || $c, ' ')",
            "11x 11y 19x 19y 22x 22y 29x 29y",
        ),
        (
            "count(for $a in 1 to 3, $b in (), $c in 1 to 3 return 1)",
            "0",
        ),
        (
            "some $a in 1 to 3, $b in 1 to 3 satisfies $a * $b = 6",
            "true",
        ),
        (
            "some $a in 1 to 3, $b in 1 to 3 satisfies $a * $b = 5",
            "false",
        ),
        (
            "every $a in 1 to 3, $b in 1 to 3 satisfies $a * $b < 9",
            "false",
        ),
        ("every $a in 1 to 3, $b in () satisfies error()", "true"),
        (
            "some $a in (1, 2), $b in (3, 4) satisfies $a + $b = 4 or error()",
            "true",
        ),
    ] {
        assert_eq!(evaluated(expression.to_owned()).as_deref(), Ok(expected));
    }
}

/// Everything the grammar can nest may be 60 levels deep, of the 64 the parser allows, in a
/// build without optimization too.
#[test]
fn sixty_levels_of_nesting_fit_on_a_thread() {
    let nested = |open: &str, core: &str, close: &str, levels: usize| {
        format!("{}{core}{}", open.repeat(levels), close.repeat(levels))
    };
    for (expression, expected) in [
        (nested("(", "1", ")", 60), "1"),
        (nested("(1 + ", "1", ")", 60), "61"),
        (nested("abs(", "-1", ")", 60), "1"),
        (nested("-(", "1", ")", 60), "1"),
        (nested("(0, ", "1", ")[2]", 30), "1"),
        (nested("if (true()) then ", "1", " else 0", 60), "1"),
        (nested("let $a := 1 return ", "$a", "", 60), "1"),
        (nested("for $a in 1 return ", "$a", "", 60), "1"),
        (nested("some $a in 1 satisfies ", "true()", "", 60), "true"),
        (nested("(true() and ", "true()", ")", 60), "true"),
        (nested("[", "1", "]", 20) + &"?1".repeat(20), "1"),
        (nested("map{'a': ", "1", "}", 20) + &"?a".repeat(20), "1"),
        (nested("(1 ! ", ".", ")", 60), "1"),
        (nested("string(1 = ", "1", ")", 1), "true"),
        (nested("(1 cast as xs:string || ", "''", ")", 60), {
            const ONES: &str = "111111111111111111111111111111111111111111111111111111111111";
            ONES
        }),
    ] {
        assert_eq!(
            evaluated(expression.clone()).as_deref(),
            Ok(expected),
            "{expression}"
        );
    }
    let error = evaluated(nested("(", "1", ")", 64)).expect_err("65 levels are too many");
    assert_eq!(error.code(), Some(XPathErrorCode::Xpst0003));
}

/// Each arrow makes the expression before it an argument (XPath 3.1 §3.16), which nests. What
/// does not fit is an error and not the end of the process.
#[test]
fn arrows_are_evaluated_or_refused() {
    let arrows = |count: usize| format!("-1{}", " => abs()".repeat(count));
    // `ArrowExpr ::= UnaryExpr ( "=>" ArrowFunctionSpecifier ArgumentList )*`: `abs(-1)`.
    assert_eq!(evaluated(arrows(100)).as_deref(), Ok("1"));
    let error = evaluated(arrows(100_000)).expect_err("a hundred thousand do not fit");
    assert_eq!(error.code(), Some(XPathErrorCode::Xpdy0130));
}
