//! Regression tests for the audit findings against `oxixml-xpath`.
//!
//! * the recursive-descent parser had no nesting-depth guard, so a few hundred bytes of nested
//!   parentheses aborted the *process* with a stack overflow;
//! * a flat but very long path or operator chain, parsed iteratively, overflowed the stack on
//!   the derived recursive `Drop` when the compiled expression was freed;
//! * a general comparison against a number treated a non-numeric `xs:untypedAtomic` operand as
//!   `NaN` instead of raising `FORG0001`;
//! * casting a syntactically valid but too-large decimal from a string reported `FORG0001`
//!   instead of the range error `FOCA0001`.

use oxixml_infoset::Tree;
use oxixml_xpath::{StaticContext, XPath, XPathError, XPathErrorCode, XPathVersion};
use oxixml_xsd::TimezoneOffset;

fn compile(expression: &str) -> Result<oxixml_xpath::CompiledXPath, XPathError> {
    XPath::compile(expression, XPathVersion::XPath31, StaticContext::new())
}

/// Runs `body` on a thread with room for the deepest expression the parser still accepts.
///
/// An unoptimized build spends roughly 80 KiB of stack per nesting level, which is comfortable
/// inside a default 8 MiB main-thread stack but not inside the much smaller one the test
/// harness gives each test, so the cases that deliberately approach the limit get their own.
fn with_room<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(body)
        .expect("the helper thread starts")
        .join()
        .expect("the helper thread finishes")
}

fn code_of(expression: &str, document: &str) -> Option<XPathErrorCode> {
    let tree = Tree::parse_str(document).expect("the document parses");
    let compiled = compile(expression).expect("the expression compiles");
    let context = compiled.context_with(tree.root());
    compiled
        .evaluate_value_in(&context)
        .err()
        .and_then(|error: XPathError| -> Option<XPathErrorCode> { error.code() })
}

// --- parser nesting depth ----------------------------------------------------------------------

#[test]
fn a_deeply_nested_parenthesized_expression_is_a_static_error_not_a_crash() {
    for depth in [200_usize, 1_000, 100_000] {
        let expression = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let code = with_room(move || compile(&expression).err().and_then(|error| error.code()));
        assert_eq!(code, Some(XPathErrorCode::Xpst0003), "at depth {depth}");
    }
}

#[test]
fn deep_nesting_through_predicates_and_arguments_is_bounded_too() {
    let depth = 5_000;
    let predicates = format!("a{}{}", "[a".repeat(depth), "]".repeat(depth));
    let arguments = format!("{}1{}", "count((".repeat(depth), "))".repeat(depth));
    let codes = with_room(move || {
        (
            compile(&predicates).err().and_then(|error| error.code()),
            compile(&arguments).err().and_then(|error| error.code()),
        )
    });
    assert_eq!(codes.0, Some(XPathErrorCode::Xpst0003));
    assert_eq!(codes.1, Some(XPathErrorCode::Xpst0003));
}

#[test]
fn deep_but_legal_nesting_still_compiles() {
    let depth = 60;
    let expression = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
    assert!(with_room(move || compile(&expression).is_ok()));
}

// --- freeing a long flat chain -----------------------------------------------------------------

#[test]
fn a_hundred_thousand_path_steps_compile_and_are_freed_without_recursing() {
    with_room(|| {
        let expression = std::iter::repeat_n("a", 100_000)
            .collect::<Vec<_>>()
            .join("/");
        let compiled = compile(&expression).expect("a flat path chain is parsed iteratively");
        // Dropping used to overflow the stack: the derived `Drop` recursed once per step.
        drop(compiled);
    });
}

#[test]
fn a_hundred_thousand_operators_compile_and_are_freed_without_recursing() {
    with_room(|| {
        let expression = std::iter::repeat_n("1", 100_000)
            .collect::<Vec<_>>()
            .join("+");
        let compiled = compile(&expression).expect("a flat operator chain is parsed iteratively");
        drop(compiled);
    });
}

// --- untypedAtomic against a number ------------------------------------------------------------

#[test]
fn a_non_numeric_untyped_operand_compared_with_a_number_is_forg0001() {
    let document = "<r><a>notanumber</a></r>";
    assert_eq!(
        code_of("/r/a = 1", document),
        Some(XPathErrorCode::Forg0001)
    );
    assert_eq!(
        code_of("/r/a < 1", document),
        Some(XPathErrorCode::Forg0001)
    );
    assert_eq!(
        code_of("xs:untypedAtomic('x') = 1", document),
        Some(XPathErrorCode::Forg0001)
    );
    // The non-numeric branch already behaved this way, and still does.
    assert_eq!(
        code_of("xs:untypedAtomic('x') = xs:date('2000-01-01')", document),
        Some(XPathErrorCode::Forg0001)
    );
}

#[test]
fn a_numeric_untyped_operand_still_compares_by_value() {
    let document = "<r><a>2</a></r>";
    let tree = Tree::parse_str(document).expect("the document parses");
    let compiled = compile("/r/a = 2").expect("the expression compiles");
    let context = compiled.context_with(tree.root());
    assert_eq!(
        compiled
            .evaluate_value_in(&context)
            .expect("a numeric lexical form casts")
            .to_string(),
        "true"
    );
}

// --- casting a too-large decimal from a string --------------------------------------------------

#[test]
fn a_string_that_overflows_xs_decimal_is_foca0001() {
    let document = "<r/>";
    assert_eq!(
        code_of(
            "xs:decimal('99999999999999999999999999999999999999999999.5')",
            document
        ),
        Some(XPathErrorCode::Foca0001)
    );
    // A genuinely malformed lexical form stays FORG0001.
    assert_eq!(
        code_of("xs:decimal('12x34')", document),
        Some(XPathErrorCode::Forg0001)
    );
    // As does a value a *facet* rejects, rather than the range.
    assert_eq!(
        code_of("xs:nonNegativeInteger('-1')", document),
        Some(XPathErrorCode::Forg0001)
    );
}

#[test]
fn a_string_that_overflows_xs_integer_is_foca0003() {
    assert_eq!(
        code_of("xs:integer('999999999999999999999999999')", "<r/>"),
        Some(XPathErrorCode::Foca0003)
    );
}

// --- implicit timezone in value and general comparisons ----------------------------------------
//
// F&O 3.1 §10.4.4 (and the `op:*-equal`/`op:*-less-than` functions it backs) reads a date/time
// operand with no timezone in the *dynamic context's* implicit timezone before comparing — not
// always UTC. A context whose implicit timezone is left at the default UTC cannot tell a
// processor that threads the context through from one that quietly hardcodes UTC, so every case
// here pins a non-UTC implicit timezone, `-05:00`.

fn compile_31(expression: &str) -> oxixml_xpath::CompiledXPath {
    XPath::compile(expression, XPathVersion::XPath31, StaticContext::new())
        .expect("the expression compiles")
}

fn minus_five() -> TimezoneOffset {
    TimezoneOffset::new(-300).expect("-05:00 is a valid offset")
}

#[test]
fn value_comparison_reads_a_floating_date_time_in_the_context_implicit_timezone() {
    let tree = Tree::parse_str("<r/>").expect("the document parses");
    let compiled =
        compile_31("xs:dateTime('2000-01-01T00:00:00') eq xs:dateTime('2000-01-01T05:00:00Z')");
    let context = compiled
        .context_with(tree.root())
        .with_implicit_timezone(minus_five());
    // Read in -05:00, the floating operand denotes the same instant as the zoned one.
    assert_eq!(
        compiled.evaluate_to_boolean_in(&context),
        Ok(true),
        "eq must use the context's implicit timezone, not hardcode UTC"
    );

    // Under the default (UTC) implicit timezone the same pair is *not* the same instant.
    let default_context = compiled.context_with(tree.root());
    assert_eq!(compiled.evaluate_to_boolean_in(&default_context), Ok(false));
}

#[test]
fn value_comparison_orders_a_floating_date_time_by_the_context_implicit_timezone() {
    let tree = Tree::parse_str("<r/>").expect("the document parses");
    // Read in -05:00 the floating operand is 05:00Z, five hours *after* 01:00Z.
    let compiled =
        compile_31("xs:dateTime('2000-01-01T00:00:00') gt xs:dateTime('2000-01-01T01:00:00Z')");
    let context = compiled
        .context_with(tree.root())
        .with_implicit_timezone(minus_five());
    assert_eq!(compiled.evaluate_to_boolean_in(&context), Ok(true));
}

#[test]
fn general_comparison_reads_a_floating_date_time_in_the_context_implicit_timezone() {
    let document = "<r><a>2000-01-01T00:00:00</a></r>";
    let tree = Tree::parse_str(document).expect("the document parses");
    let compiled = compile_31("xs:dateTime(/r/a) = xs:dateTime('2000-01-01T05:00:00Z')");
    let context = compiled
        .context_with(tree.root())
        .with_implicit_timezone(minus_five());
    assert_eq!(
        compiled.evaluate_to_boolean_in(&context),
        Ok(true),
        "general comparisons must thread the implicit timezone too, not only `eq`/`ne`"
    );
}
