//! `EvaluationLimits::declare_memory`: an expression that asks for more memory than its host
//! allows is an error, whichever way it asks.

use oxixml_infoset::{Item, memory};
use oxixml_xpath::{EvaluationLimits, XPath, XPathErrorCode, XPathResult, XpathValue};

const LIMIT: u64 = 2_000_000;

fn evaluate(expression: &str) -> XPathResult<XpathValue> {
    let compiled = XPath::compile_31(expression).expect(expression);
    compiled.evaluate_value_in(&compiled.context())
}

/// Without the limit, most of these would need more memory than any computer has.
#[test]
fn no_expression_gets_more_than_the_limit() {
    let folds = [
        ("'x'", "$t || $t"),
        ("'x'", "concat($t, $t)"),
        ("'x'", "string-join(($t, $t), '-')"),
        ("'x'", "string-join(($t, 1, $t))"),
        ("'x'", "replace($t, '^', $t, 'q') || $t"),
        ("'x'", "upper-case($t || $t)"),
        ("'x'", "translate($t || $t, 'x', 'y')"),
        ("'x'", "encode-for-uri($t || '%' || $t)"),
        (
            "'x'",
            "codepoints-to-string((string-to-codepoints($t), string-to-codepoints($t)))",
        ),
        ("1", "($t, $t)"),
        ("1", "insert-before($t, 1, $t)"),
        ("1", "$t ! (., .)"),
        ("1", "for $i in $t return (1, 2)"),
        ("1", "for-each($t, function($i) { $i, $i })"),
        (
            "1",
            "for-each-pair(($t, $t), ($t, $t), function($a, $b) { $a })",
        ),
        ("1", "sort(($t, $t))"),
        ("1", "reverse(($t, $t))"),
        ("1", "array{ $t, $t }?*"),
        ("1", "map{ 1: $t, 2: $t }?*"),
        (
            "1",
            "map:for-each(map{ 1: $t, 2: $t }, function($k, $v) { $v })",
        ),
        ("[1]", "array:join(($t, $t))"),
        ("[1]", "array:append($t, $t?*)"),
        ("map{ 'k': 1 }", "map{ 'k': ($t?k, $t?k) }"),
    ];
    let folds = folds
        .iter()
        .map(|(start, step)| format!("fold-left(1 to 60, {start}, function($t, $_) {{ {step} }})"));
    // An array that holds itself twice, over and over, is small until something walks it.
    let twice = "fold-left(1 to 60, [1], function($t, $_) { [$t, $t] })";
    let walks = [
        "array:flatten(T)",
        "data(T)",
        "string-join(T)",
        "serialize(T, map{ 'method': 'json' })",
        "serialize(T, map{ 'method': 'adaptive' })",
        "serialize(T, map{ 'method': 'text' })",
        "serialize(T, map{ 'method': 'xml' })",
        "map:find(fold-left(1 to 60, map{ 1: 1 }, function($t, $_) { [$t, $t] }), 1)",
    ]
    .iter()
    .map(|walk| walk.replace('T', twice));
    let many = [
        "for $a in 1 to 100000, $b in 1 to 100000 return $a",
        "for $a in 1 to 10000, $b in 1 to 100000 return 'text'",
        "(1 to 10000) ! (1 to 10000)",
        "1 to 2000000",
        "let $b := string-join((1 to 10000) ! 'xyz') return (1 to 100000) ! ($b || .)",
        "let $b := string-join((1 to 10000) ! 'xyz') return string-join((1 to 100000) ! $b)",
        "let $b := string-join((1 to 10000) ! 'xyz') return replace($b, 'x', $b)",
        "let $b := string-join((1 to 10000) ! 'xyz') return tokenize(string-join((1 to 10) ! $b), 'x')",
        "let $b := string-join((1 to 10000) ! 'xyz') return string-to-codepoints(string-join((1 to 10) ! $b))",
        "let $b := string-join((1 to 10000) ! 'xy') return analyze-string($b, '(((x)))')",
        "map:merge((1 to 30000) ! map{ .: . })",
        "fold-left(1 to 30000, map{}, function($m, $i) { map:put($m, $i, $i) })",
        "fold-left(1 to 30000, [], function($m, $i) { array:append($m, $i) })",
        "(1 to 30000) ! [ . ]",
        "(1 to 20000) ! function() { 1 }",
        "(1 to 30000) ! ('0123456789012345678901234567890123456789' || .)",
        "(1 to 20000) ! parse-xml('<a><b/></a>')",
        "(1 to 20000) ! parse-xml-fragment('<b/>c')",
        "parse-xml('<a>' || string-join((1 to 30000) ! '<b/>') || '</a>')",
        "parse-json('[' || string-join((1 to 30000) ! '1', ',') || ']')",
        "json-to-xml('[' || string-join((1 to 30000) ! '1', ',') || ']')",
        "format-date(xs:date('2020-01-01'), '[Y,99999999999-99999999999]')",
    ]
    .map(str::to_owned);
    for expression in folds.chain(walks).chain(many) {
        let _limit = EvaluationLimits::declare_memory(LIMIT);
        let error = evaluate(&expression).expect_err(&expression);
        assert_eq!(
            error.code(),
            Some(XPathErrorCode::Xpdy0130),
            "{expression}: {error}"
        );
        assert_eq!(memory::exceeded(), Some(LIMIT), "{expression}: {error}");
    }
}

/// What an operation takes on its way to a small result, and what one character can become.
#[test]
fn the_working_memory_of_a_function_is_limited() {
    // A string made of a few others takes no more than it has: the sequence that `string-join`
    // needs would be over the limit by itself.
    let times = |text: &str, doublings: usize| {
        format!("fold-left(1 to {doublings}, '{text}', function($t, $_) {{ $t || $t }})")
    };
    // The first four and the last make a hundred thousand million characters of these.
    let long = times("b", 19);
    let (some, more) = (times("a", 19), times("a", 14));
    let expressions = [
        format!("serialize({some}, map{{ 'use-character-maps': map{{ 'a': {long} }} }})"),
        format!(
            "serialize(parse-xml('<a b=\"' || {some} || '\"/>'), \
             map{{ 'use-character-maps': map{{ 'a': {long} }} }})"
        ),
        format!(
            "serialize({some}, \
             map{{ 'method': 'json', 'use-character-maps': map{{ 'a': {long} }} }})"
        ),
        format!(
            "parse-json('\"' || {} || '\"', map{{ 'fallback': function($c) {{ {long} }} }})",
            times("\\u0000", 15)
        ),
        // UAX #15: the compatibility decomposition of U+FDFA has 18 characters.
        format!("normalize-unicode({}, 'NFKC')", times("\u{FDFA}", 16)),
        format!("normalize-unicode({}, 'NFKD')", times("\u{FDFA}", 16)),
        format!(
            "serialize({}, parse-xml('<o:serialization-parameters \
             xmlns:o=\"http://www.w3.org/2010/xslt-xquery-serialization\">\
             <o:normalization-form value=\"NFKC\"/></o:serialization-parameters>'))",
            times("\u{FDFA}", 16)
        ),
        format!(
            "compare({0}, {0}, 'http://www.w3.org/2013/collation/UCA')",
            times("e", 16)
        ),
        format!(
            "string-length(string(collation-key({}, \
             'http://www.w3.org/2013/collation/UCA')))",
            times("e", 16)
        ),
        format!("{} castable as xs:NMTOKENS", times("x ", 15)),
        // Each of the groups can match the empty string.
        format!("matches({more}, {})", times("(a?)", 10)),
        format!("matches({more}, {} || '\\1b')", times("(a?)", 10)),
        format!("matches('a', {})", times("a", 16)),
        format!("string-length(replace({some}, 'a+', {}))", times("$0", 18)),
    ];
    for expression in expressions {
        let _limit = EvaluationLimits::declare_memory(LIMIT);
        let error = evaluate(&expression).expect_err(&expression);
        assert_eq!(memory::exceeded(), Some(LIMIT), "{expression}: {error}");
    }
}

/// A host such as XSLT compiles what was computed.
#[test]
fn an_expression_counts() {
    let long = "1,".repeat(100_000) + "1";
    let _limit = EvaluationLimits::declare_memory(LIMIT);
    let before = memory::available();
    let kept = XPath::compile_31("1 + 1").expect("small");
    assert!(memory::available() < before);
    drop(kept);
    assert_eq!(memory::available(), before);
    let error = XPath::compile_31(&long).expect_err("large");
    assert_eq!(error.code(), Some(XPathErrorCode::Xpdy0130));
}

/// What an expression has used and no longer holds does not count, whatever it was.
#[test]
fn what_is_gone_does_not_count() {
    let _limit = EvaluationLimits::declare_memory(LIMIT);
    let before = memory::available();
    for expression in [
        // Each round takes a tenth of the limit.
        "sum((1 to 100) ! string-length(string-join((1 to 200000 idiv size_of) ! 'xy')))",
        "count((1 to 50) ! count((1 to 3000) ! ('0123456789' || .)))",
        "sum((1 to 5000)[. mod 2 = 0])",
        "fold-left(1 to 5000, 'x', function($t, $i) { string($i) })",
        "let $m := map:merge((1 to 1000) ! map{ .: string(.) }) return map:remove($m, 1 to 990)",
        "array:sort(array{ reverse(1 to 1000) })",
        "count(tokenize(string-join((1 to 1000) ! 'x', ' '), ' '))",
        "count(parse-xml('<a><b c=\"d\"/></a>')//@c)",
        "count(json-to-xml('[1, 2, {\"a\": 3}]')//*)",
        "count(analyze-string('banana', 'a')//node())",
        "let $f := concat('a', ?) return ($f, $f('b'))",
        "path(parse-xml-fragment('<a/>')/a)",
        "node-name(parse-xml('<p:a xmlns:p=\"urn:x\"/>')/*)",
        "123456789012345678901234567890 * 98765432109876543210",
        "xs:hexBinary('0123456789ABCDEF')",
        "serialize(map{ 'a': (1, 2, [3]) }, map{ 'method': 'adaptive' })",
        "try-this-is-no-function",
    ] {
        let expression = expression.replace("size_of", &size_of::<Item>().to_string());
        // The last one is a path that has no context item: an error lets go of everything too.
        drop(evaluate(&expression));
        assert_eq!(memory::exceeded(), None, "{expression}");
        assert_eq!(memory::available(), before, "{expression}");
    }
}

/// The value of a variable is one, however often an expression refers to it.
#[test]
fn a_long_string_is_held_once() {
    let _limit = EvaluationLimits::declare_memory(LIMIT);
    let value = evaluate(
        "let $text := string-join((1 to 5000) ! '0123456789') \
         return count((1 to 1000) ! $text)",
    );
    assert_eq!(value.expect("within the limit").to_string(), "1000");
}
