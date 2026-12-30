//! `EvaluationLimits::declare_memory` for what XQuery adds to XPath: tuples and constructors.

use oxixml_infoset::memory;
use oxixml_xpath::{EvaluationLimits, XpathValue};
use oxixml_xquery::{DynamicQueryContext, XQuery, XQueryResult};

const LIMIT: u64 = 2_000_000;

fn execute(query: &str) -> XQueryResult<XpathValue> {
    XQuery::compile_default(query)
        .expect(query)
        .execute_value(&DynamicQueryContext::new())
}

#[test]
fn no_query_gets_more_than_the_limit() {
    let doubled = [
        ("'x'", "$x || $x"),
        ("'x'", "``[`{$x}``{$x}`]``"),
        ("'x'", "string(<a>{$x}{$x}</a>)"),
        ("'x'", "<a b='{$x}{$x}'/>/@b"),
        ("'x'", "text { $x, $x }"),
        ("'x'", "string(comment { $x, $x })"),
        ("1", "($x, $x)"),
        ("<x/>", "<a>{$x, $x}</a>"),
        ("<x/>", "document { $x, $x }"),
        ("map{ 'k': 1 }", "map{ 'k': $x?k, 'l': $x?*, 'm': $x?* }"),
    ]
    .map(|(start, step)| {
        format!(
            "declare function local:d($x, $n) {{ \
             if ($n = 0) then $x else local:d({step}, $n - 1) }}; local:d({start}, 60)"
        )
    });
    let many = [
        "for $a in 1 to 10000, $b in 1 to 10000 return $a",
        "for $a in 1 to 10000, $b in 1 to 10000 order by $a return $a",
        "for $a in 1 to 10000, $b in 1 to 10000 group by $a return $a",
        "for $a in 1 to 10000, $b in 1 to 10000 count $c where $c = 3 return $a",
        "for $a in 1 to 1000 let $b := (1 to 1000, $a) order by $a return count($b)",
        "for sliding window $w in 1 to 10000 start when true() end when false() return $w",
        "(1 to 30000) ! <a/>",
        "(1 to 30000) ! text { 'abc' }",
        "let $b := <a>{(1 to 1000) ! <b/>}</a> return <c>{(1 to 1000) ! $b}</c>",
        "<c>{fold-left(1 to 60, [1], function($t, $_) { [$t, $t] })}</c>",
        "let $b := 1 to 10000 return (for $x in 1 to 1000 return map{ 'k': $b })?k",
        "try { fold-left(1 to 60, 'x', function($t, $_) { $t || $t }) } catch * { 'caught' }",
        // Every copy has the bindings and the base URIs that are in scope as its own.
        "let $a := <a>{(1 to 100) ! namespace { 'p' || . } { 'urn:x' }, (1 to 10) ! <e/>}</a> \
         return (1 to 100) ! <x>{$a}</x>",
    ]
    .map(str::to_owned);
    for query in doubled.into_iter().chain(many) {
        let _limit = EvaluationLimits::declare_memory(LIMIT);
        let error = execute(&query).expect_err(&query);
        assert_eq!(error.name().local_name(), "XPDY0130", "{query}: {error}");
        assert_eq!(memory::exceeded(), Some(LIMIT), "{query}: {error}");
    }
}

#[test]
fn what_is_gone_does_not_count() {
    let _limit = EvaluationLimits::declare_memory(LIMIT);
    let before = memory::available();
    for query in [
        "for $a in 1 to 1000 let $b := string($a) where $a mod 3 = 0 order by $b return $b",
        "for $a in 1 to 1000 group by $k := $a mod 7 return count($a)",
        "for tumbling window $w in 1 to 100 start when true() end at $e when $e mod 3 = 0 \
         return sum($w)",
        "count((1 to 200) ! <a b='{.}'>text{.}<c/></a>)",
        "let $a := <a xmlns:p='urn:x' xml:base='http://example.com/'><b/>text</a> \
         return <c>{$a, $a/b}</c>",
        "string(<a>{1, 2, 'x'}</a>)",
        "try { error() } catch * { $err:code }",
    ] {
        drop(execute(query).expect(query));
        assert_eq!(memory::available(), before, "{query}");
    }
}
