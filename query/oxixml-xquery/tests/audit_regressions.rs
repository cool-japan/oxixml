//! Regression tests for the audit findings against `oxixml-xquery`.
//!
//! * `order by … collation "…UCA…"` raised `XPTY0004` on ordinary strings, because the sort
//!   keys were compared through the infoset layer, which knows only the two built-in
//!   collations;
//! * `group by … collation` silently swallowed the same `FOCH0002` into "not equal", so keys
//!   the collation calls equal landed in different groups;
//! * a relative `order by … collation` URI must still resolve against the static base URI, and
//!   cyclic module imports must keep compiling (XQuery 3.0 erratum E8);
//! * the recursive-descent parser had no nesting-depth guard, so deeply nested parentheses
//!   aborted the process with a stack overflow.

use oxixml_xquery::{
    DynamicQueryContext, InMemoryModules, StaticQueryContext, XQuery, XQueryErrorCode, XQueryResult,
};
use oxixml_xsd::TimezoneOffset;
use std::sync::Arc;

const UCA_PRIMARY: &str = "http://www.w3.org/2013/collation/UCA?lang=en;strength=primary";

fn run(query: &str) -> XQueryResult<String> {
    XQuery::compile_default(query)?.execute_to_string(&DynamicQueryContext::new())
}

fn code_of(query: &str) -> Option<XQueryErrorCode> {
    run(query).err().and_then(|error| error.code())
}

fn run_in(query: &str, context: &DynamicQueryContext) -> XQueryResult<String> {
    XQuery::compile_default(query)?.execute_to_string(context)
}

fn minus_five() -> TimezoneOffset {
    TimezoneOffset::new(-300).expect("-05:00 is a valid offset")
}

/// Runs `body` on a thread with room for the deepest expression the parser still accepts.
fn with_room<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(body)
        .expect("the helper thread starts")
        .join()
        .expect("the helper thread finishes")
}

// --- order by under a collation ------------------------------------------------------------

#[test]
fn order_by_honours_an_explicit_uca_collation() -> XQueryResult<()> {
    assert_eq!(
        run(&format!(
            "for $x in ('B','a') order by $x collation '{UCA_PRIMARY}' return $x"
        ))?,
        "a B"
    );
    Ok(())
}

#[test]
fn order_by_honours_the_prolog_default_collation() -> XQueryResult<()> {
    assert_eq!(
        run(&format!(
            "declare default collation '{UCA_PRIMARY}'; for $x in ('B','a') order by $x return $x"
        ))?,
        "a B"
    );
    Ok(())
}

#[test]
fn order_by_still_orders_by_code_point_without_a_collation() -> XQueryResult<()> {
    assert_eq!(run("for $x in ('B','a') order by $x return $x")?, "B a");
    Ok(())
}

#[test]
fn order_by_still_reports_incomparable_types() {
    assert_eq!(
        code_of("for $x in (1, 'a') order by $x return $x"),
        Some(XQueryErrorCode::Xpty0004)
    );
}

#[test]
fn an_unknown_order_by_collation_is_reported() {
    assert!(code_of("for $x in ('a') order by $x collation 'urn:nope' return $x").is_some());
}

// --- group by under a collation ------------------------------------------------------------

#[test]
fn group_by_honours_an_explicit_uca_collation() -> XQueryResult<()> {
    assert_eq!(
        run(&format!(
            "count(for $x in ('a','A') group by $k := $x collation '{UCA_PRIMARY}' return $k)"
        ))?,
        "1"
    );
    Ok(())
}

#[test]
fn group_by_honours_the_prolog_default_collation() -> XQueryResult<()> {
    assert_eq!(
        run(&format!(
            "declare default collation '{UCA_PRIMARY}'; \
             count(for $x in ('a','A') group by $k := $x return $k)"
        ))?,
        "1"
    );
    Ok(())
}

#[test]
fn group_by_still_separates_by_code_point_without_a_collation() -> XQueryResult<()> {
    assert_eq!(
        run("count(for $x in ('a','A') group by $k := $x return $k)")?,
        "2"
    );
    Ok(())
}

// --- module import cycles --------------------------------------------------------------------

fn compile_with_modules(query: &str, modules: &[(&str, &str)]) -> Option<XQueryErrorCode> {
    let mut library = InMemoryModules::new();
    for (namespace, source) in modules {
        library = library.with_module(*namespace, *source);
    }
    let context = StaticQueryContext::new().with_module_resolver(Arc::new(library));
    XQuery::compile(query, context).err().and_then(|e| e.code())
}

/// XQuery 3.0 erratum E8 removed the prohibition on cyclic module imports, and the W3C suite
/// (`modules-circular`, `errata8-002a`, `errata8-003`) requires them to compile and run, so
/// `XQST0093` must *not* be raised for a self-import or a cycle.
#[test]
fn a_module_that_imports_itself_still_compiles() {
    let module = "module namespace a = 'urn:example:a'; \
                  import module namespace self = 'urn:example:a'; \
                  declare function a:one() { 1 };";
    assert_eq!(
        compile_with_modules(
            "import module namespace a = 'urn:example:a'; a:one()",
            &[("urn:example:a", module)],
        ),
        None
    );
}

#[test]
fn an_indirect_module_import_cycle_still_compiles() {
    let a = "module namespace a = 'urn:example:a2'; \
             import module namespace b = 'urn:example:b2'; \
             declare function a:one() { 1 };";
    let b = "module namespace b = 'urn:example:b2'; \
             import module namespace a = 'urn:example:a2'; \
             declare function b:two() { 2 };";
    assert_eq!(
        compile_with_modules(
            "import module namespace a = 'urn:example:a2'; a:one()",
            &[("urn:example:a2", a), ("urn:example:b2", b)],
        ),
        None
    );
}

#[test]
fn a_diamond_module_import_is_still_legal() {
    let d = "module namespace d = 'urn:example:d3'; declare function d:four() { 4 };";
    let b = "module namespace b = 'urn:example:b3'; \
             import module namespace d = 'urn:example:d3'; \
             declare function b:two() { 2 };";
    let c = "module namespace c = 'urn:example:c3'; \
             import module namespace d = 'urn:example:d3'; \
             declare function c:three() { 3 };";
    assert_eq!(
        compile_with_modules(
            "import module namespace b = 'urn:example:b3'; \
             import module namespace c = 'urn:example:c3'; \
             (b:two(), c:three())",
            &[
                ("urn:example:b3", b),
                ("urn:example:c3", c),
                ("urn:example:d3", d),
            ],
        ),
        None,
        "a diamond import is not a cycle"
    );
}

// --- parser nesting depth ----------------------------------------------------------------------

#[test]
fn a_deeply_nested_query_is_a_static_error_not_a_crash() {
    for depth in [200_usize, 1_000, 10_000] {
        let query = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let outcome = with_room(move || XQuery::compile_default(&query).is_err());
        assert!(outcome, "the nesting limit is enforced at depth {depth}");
    }
}

#[test]
fn deep_but_legal_nesting_still_compiles() {
    let query = format!("{}1{}", "(".repeat(60), ")".repeat(60));
    assert!(with_room(move || XQuery::compile_default(&query).is_ok()));
}

// --- implicit timezone in `order by` and `group by` ---------------------------------------------
//
// F&O 3.1 §10.4.4 reads a date/time value with no timezone in the *dynamic context's* implicit
// timezone. `order by` and `group by` keys go through the same atomic comparison the `eq`/`lt`
// operators do, so a context whose implicit timezone is not UTC must change both the order and
// the grouping of otherwise-identical-looking dateTime keys — proving the context is actually
// threaded through rather than a hardcoded UTC default silently standing in for it.

#[test]
fn order_by_reads_a_floating_date_time_key_in_the_context_implicit_timezone() -> XQueryResult<()> {
    let query = "for $x in (xs:dateTime('2000-01-01T00:00:00'), xs:dateTime('2000-01-01T01:00:00Z')) \
                 order by $x return xs:string($x)";
    // Under the default (UTC) implicit timezone the floating value reads as 00:00:00Z, before
    // 01:00:00Z.
    assert_eq!(run(query)?, "2000-01-01T00:00:00 2000-01-01T01:00:00Z");
    // Under -05:00 the same floating value reads as 05:00:00Z, five hours *after* 01:00:00Z, so
    // the order reverses.
    let context = DynamicQueryContext::new().with_implicit_timezone(minus_five());
    assert_eq!(
        run_in(query, &context)?,
        "2000-01-01T01:00:00Z 2000-01-01T00:00:00",
        "`order by` must use the context's implicit timezone, not hardcode UTC"
    );
    Ok(())
}

#[test]
fn group_by_reads_a_floating_date_time_key_in_the_context_implicit_timezone() -> XQueryResult<()> {
    let query = "count(for $x in (xs:dateTime('2000-01-01T00:00:00'), xs:dateTime('2000-01-01T05:00:00Z')) \
                 group by $k := $x return $k)";
    // Under the default (UTC) implicit timezone the two keys denote different instants.
    assert_eq!(run(query)?, "2");
    // Under -05:00 the floating key denotes the same instant as the zoned one, so they group
    // together.
    let context = DynamicQueryContext::new().with_implicit_timezone(minus_five());
    assert_eq!(
        run_in(query, &context)?,
        "1",
        "`group by` must use the context's implicit timezone, not hardcode UTC"
    );
    Ok(())
}
