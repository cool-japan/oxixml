//! Semantics and error codes the W3C *QT3* suite pins, checked without the suite.
//!
//! Each test names the catalogue cases it was written from, so that a change of behaviour points
//! straight at the wording it would contradict. The queries are the catalogue's, reduced to what
//! the assertion needs; the suite itself runs them against its own environments in `qt3.rs`.

use oxixml_fn::{CASELESS_COLLATION, CollectingTrace, FnContext};
use oxixml_infoset::Tree;
use oxixml_xpath::{
    DocumentResolver, DynamicContext, StaticContext, XPath, XPathError, XPathErrorCode,
    XPathVersion,
};
use std::sync::Arc;

fn compile(expression: &str) -> Result<oxixml_xpath::CompiledXPath, XPathError> {
    XPath::compile(expression, XPathVersion::XPath31, StaticContext::new())
}

/// The value of `expression` with `document` in focus, as a string.
fn value_in(expression: &str, document: &str) -> String {
    let tree = Tree::parse_str(document).expect("the document parses");
    let compiled = compile(expression).expect("the expression compiles");
    let context = compiled.context_with(tree.root());
    compiled
        .evaluate_value_in(&context)
        .expect("the expression evaluates")
        .to_string()
}

/// The code `expression` raises with `document` in focus, whether at compile time or at run time.
fn code_in(expression: &str, document: &str) -> Option<XPathErrorCode> {
    let tree = Tree::parse_str(document).expect("the document parses");
    match compile(expression) {
        Err(error) => error.code(),
        Ok(compiled) => {
            let context = compiled.context_with(tree.root());
            compiled.evaluate_value_in(&context).err()?.code()
        }
    }
}

/// The value of `expression` with no context item, as a string.
fn value_of(expression: &str) -> String {
    let compiled = compile(expression).expect("the expression compiles");
    compiled
        .evaluate_value_in(&compiled.context())
        .expect("the expression evaluates")
        .to_string()
}

/// The code `expression` raises with no context item.
fn code_of(expression: &str) -> Option<XPathErrorCode> {
    match compile(expression) {
        Err(error) => error.code(),
        Ok(compiled) => compiled
            .evaluate_value_in(&compiled.context())
            .err()?
            .code(),
    }
}

/// The value of `expression` compiled at `version`, with `document` in focus, as a string; an
/// error — at compile time or at run time — is rendered as `error: …` so that a table of rows
/// can name every row that went wrong.
fn value_at(version: XPathVersion, expression: &str, document: &str) -> String {
    let outcome = Tree::parse_str(document)
        .map_err(XPathError::from)
        .and_then(|tree| {
            let compiled = XPath::compile(expression, version, StaticContext::new())?;
            let context = compiled.context_with(tree.root());
            compiled.evaluate_value_in(&context)
        });
    match outcome {
        Ok(value) => value.to_string(),
        Err(error) => format!("error: {error}"),
    }
}

/// The code `expression` raises when compiled at `version` and evaluated with `document` in
/// focus, whether at compile time or at run time.
fn code_at(version: XPathVersion, expression: &str, document: &str) -> Option<XPathErrorCode> {
    let tree = Tree::parse_str(document).expect("the document parses");
    match XPath::compile(expression, version, StaticContext::new()) {
        Err(error) => error.code(),
        Ok(compiled) => {
            let context = compiled.context_with(tree.root());
            compiled.evaluate_value_in(&context).err()?.code()
        }
    }
}

/// Asserts that every `(expression, expected)` row holds at `version` over `document`, naming
/// *all* the rows that do not rather than stopping at the first.
fn assert_rows(version: XPathVersion, document: &str, rows: &[(&str, &str)]) {
    let mismatches: Vec<String> = rows
        .iter()
        .filter_map(|(expression, expected)| {
            let actual = value_at(version, expression, document);
            (actual != *expected).then(|| {
                format!(
                    "{version:?} `{expression}` over `{document}`: expected `{expected}`, \
                     got `{actual}`"
                )
            })
        })
        .collect();
    assert!(
        mismatches.is_empty(),
        "{} row(s) differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

// --- path expressions ------------------------------------------------------------------------

/// `XPTY0019` is the code for an operand of `/` that is not a sequence of nodes, whether the
/// step that produced it is the last one or not — QT3 `XPTY0019_1`, `XPTY0019_3`, `K2-Axes-51`.
#[test]
fn a_step_applied_to_a_non_node_is_xpty0019() {
    assert_eq!(
        code_in("a/1/node()", "<a/>"),
        Some(XPathErrorCode::Xpty0019)
    );
    assert_eq!(
        code_in("string(a)/3", "<a/>"),
        Some(XPathErrorCode::Xpty0019)
    );
}

/// A step that mixes nodes and non-nodes is `XPTY0018` only as the *last* step; earlier it is an
/// operand of the following `/`, so it is `XPTY0019` (QT3 `XPTY0019_3`).
#[test]
fn a_mixed_step_is_xpty0018_last_and_xpty0019_before() {
    assert_eq!(
        code_in("a/(b, 1)", "<a><b/></a>"),
        Some(XPathErrorCode::Xpty0018)
    );
    assert_eq!(
        code_in("a/(b, 1)/c", "<a><b/></a>"),
        Some(XPathErrorCode::Xpty0019)
    );
}

/// A predicate of a reverse-axis step numbers the nodes along the axis, so `ancestor::*[1]` is
/// the nearest ancestor and `[last()]` the outermost — QT3 `K2-ancestorAxis-8`, `-11`.
#[test]
fn a_reverse_axis_numbers_its_predicates_along_the_axis() {
    let document = "<a><b c=''><c/></b><d/></a>";
    assert_eq!(value_in("name(a/b/c/ancestor::*[1])", document), "b");
    assert_eq!(value_in("name(a/b/c/ancestor::*[last()])", document), "a");
    assert_eq!(value_in("name(a/d/preceding-sibling::*[1])", document), "b");
    // The step's *value* is still in document order, which is what makes the parenthesized form
    // select the other end.
    assert_eq!(value_in("name((a/b/c/ancestor::*)[1])", document), "a");
}

/// An abbreviated step whose node test is `namespace-node()` runs on the namespace axis — QT3
/// `Axes113`.
#[test]
fn an_abbreviated_namespace_node_step_uses_the_namespace_axis() {
    let document = "<a xmlns:p='urn:example'><b/></a>";
    assert_eq!(value_in("count(a/namespace-node())", document), "2");
    assert_eq!(value_in("count(a/namespace::*)", document), "2");
    // With an axis of its own the test means what it says.
    assert_eq!(
        value_in("count(a/attribute::namespace-node())", document),
        "0"
    );
}

// --- node tests ------------------------------------------------------------------------------

/// The string-literal form of `processing-instruction()` takes an `NCName` after leading and
/// trailing whitespace is stripped; anything else is `XPTY0004` — QT3 `K2-NameTest-21`, `-22`,
/// `-23`.
#[test]
fn a_processing_instruction_target_must_be_an_ncname() {
    let document = "<a><?b asd?></a>";
    assert_eq!(
        value_in("count(a/processing-instruction('b '))", document),
        "1"
    );
    assert_eq!(
        code_in("a/processing-instruction('123ncname')", document),
        Some(XPathErrorCode::Xpty0004)
    );
    assert_eq!(
        code_in("a/processing-instruction('prefix:b')", document),
        Some(XPathErrorCode::Xpty0004)
    );
}

/// Regression test for cool-japan/oxixml#4. [XPath 1.0 §2.3](https://www.w3.org/TR/xpath-10/#NT-NodeTest)
/// lets `processing-instruction()` take *a* `Literal` and selects the processing instructions
/// "that [have] a name equal to the value of the Literal". A literal that is not an `NCName` is
/// still a `Literal`; it matches nothing, but it is not an error.
#[test]
fn issue_4_a_non_ncname_processing_instruction_literal_compiles_in_xpath_10() {
    // The reporter's expression on the reporter's document.
    let tree = Tree::parse_str("<a/>").expect("the document parses");
    let compiled = XPath::compile(
        "/a/processing-instruction('se:choice')",
        XPathVersion::XPath10,
        StaticContext::new(),
    )
    .expect("a Literal that is not an NCName still compiles in XPath 1.0");
    let selected = compiled
        .evaluate_to_nodes(tree.root())
        .expect("the expression evaluates");
    assert!(
        selected.is_empty(),
        "`se:choice` names no processing instruction"
    );

    // Whatever else the literal looks like, it is just a literal.
    let document = "<a><?foo bar?></a>";
    assert_rows(
        XPathVersion::XPath10,
        document,
        &[
            ("count(/a/processing-instruction('se:choice'))", "0"),
            ("count(/a/processing-instruction(\"se:choice\"))", "0"),
            ("count(/a/processing-instruction('foo bar'))", "0"),
            ("count(/a/processing-instruction('1abc'))", "0"),
            ("count(/a/processing-instruction('-foo'))", "0"),
            ("count(/a/processing-instruction(''))", "0"),
            ("count(/a/processing-instruction(' '))", "0"),
            // The NCName form of the same test still selects, whichever way it is quoted.
            ("count(/a/processing-instruction('foo'))", "1"),
            ("count(/a/processing-instruction(\"foo\"))", "1"),
            ("count(/a/processing-instruction())", "1"),
        ],
    );
}

/// XPath 1.0 §2.3 compares the target with the literal *as written*: nothing is stripped from
/// either end, so `' foo '` names no processing instruction. XPath 2.0 and later compare it with
/// `fn:normalize-space(N)` (XPath 3.1 §2.5.5.2), so the same expression selects the `foo`
/// instruction there — the other half of cool-japan/oxixml#4: the two versions deliberately
/// disagree about what the literal means.
#[test]
fn issue_4_the_processing_instruction_literal_is_compared_verbatim_in_xpath_10_only() {
    let document = "<a><?foo bar?></a>";
    let padded = "count(/a/processing-instruction(' foo '))";
    assert_eq!(value_at(XPathVersion::XPath10, padded, document), "0");
    for version in [
        XPathVersion::XPath20,
        XPathVersion::XPath30,
        XPathVersion::XPath31,
    ] {
        assert_eq!(value_at(version, padded, document), "1", "{version:?}");
    }
}

/// XPath 2.0 and later keep requiring an `NCName` (after the whitespace is stripped), and the
/// error is the type error `XPTY0004` — cool-japan/oxixml#4 must not loosen it.
#[test]
fn issue_4_xpath_20_and_later_still_require_an_ncname_literal() {
    let document = "<a><?foo bar?></a>";
    for version in [
        XPathVersion::XPath20,
        XPathVersion::XPath30,
        XPathVersion::XPath31,
    ] {
        for expression in [
            "/a/processing-instruction('se:choice')",
            "/a/processing-instruction(\"se:choice\")",
            "/a/processing-instruction('1abc')",
            "/a/processing-instruction('foo bar')",
            "/a/processing-instruction('')",
        ] {
            assert_eq!(
                code_at(version, expression, document),
                Some(XPathErrorCode::Xpty0004),
                "{version:?} {expression}"
            );
        }
    }
}

/// `fn:normalize-space`, which XPath 3.1 §2.5.5.2 applies to the literal, strips XML whitespace
/// only — #x20, #x9, #xD and #xA. A no-break space, an ideographic space or any other character
/// Unicode calls a space is part of the target, which is then not an `NCName`: the test is
/// `XPTY0004`. Spaces, tabs and line ends around an `NCName` are stripped, and it still selects.
#[test]
fn a_processing_instruction_literal_is_stripped_of_xml_whitespace_only() {
    let document = "<a><?foo?></a>";
    for literal in [
        "\u{A0}foo",
        "foo\u{A0}",
        "\u{3000}foo",
        "\u{2003}foo",
        "\u{85}foo",
    ] {
        let expression = format!("/a/processing-instruction('{literal}')");
        assert_eq!(
            code_at(XPathVersion::XPath31, &expression, document),
            Some(XPathErrorCode::Xpty0004),
            "{expression:?}"
        );
    }
    assert_rows(
        XPathVersion::XPath31,
        document,
        &[
            ("count(/a/processing-instruction(' foo '))", "1"),
            ("count(/a/processing-instruction('\tfoo\n'))", "1"),
            ("count(/a/processing-instruction('\r\n foo \t'))", "1"),
        ],
    );
}

// --- names -----------------------------------------------------------------------------------

/// No name may be in the namespace of the `xmlns` attributes, however it is spelt — QT3
/// `eqname-910`. A braced URI literal is whitespace-normalized first, so the leading space in
/// the catalogue's spelling does not evade the check.
#[test]
fn the_xmlns_namespace_may_not_be_named() {
    assert_eq!(
        code_of("Q{ http://www.w3.org/2000/xmlns/}name"),
        Some(XPathErrorCode::Xqst0070)
    );
    assert_eq!(
        code_of("Q{http://www.w3.org/2000/xmlns/}name"),
        Some(XPathErrorCode::Xqst0070)
    );
}

/// A `KeySpecifier` is an `NCName`, so `?xs:integer` is a syntax error rather than a lookup of
/// the key `xs:integer` — QT3 `Lookup-156`.
#[test]
fn a_lookup_key_must_be_an_ncname() {
    assert_eq!(
        code_of("map{'xs:integer': true()} ? xs:integer"),
        Some(XPathErrorCode::Xpst0003)
    );
    assert_eq!(value_in("map{'a': 1} ? a", "<x/>"), "1");
}

/// A braced URI literal admits no entity or character reference in XPath, so `&#x2f;` is six
/// characters of the URI — the counterpart of the XQuery reading `qt3.rs` exercises through
/// `eqname-029`.
#[test]
fn xpath_takes_a_braced_uri_literal_verbatim() {
    // The URI is not the one the reference would spell, so no function of that name is in scope.
    assert_eq!(
        code_of("Q{http:&#x2F;&#x2F;www.w3.org/2005/xpath-functions/math}pi()"),
        Some(XPathErrorCode::Xpst0017)
    );
}

// --- function items --------------------------------------------------------------------------

/// A named function reference's arity is an unbounded `xs:integer`, so one beyond this
/// processor's range is the numeric error `FOAR0002` and not a syntax error — QT3
/// `fn-function-arity-017`, `fn-function-name-018`.
#[test]
fn an_out_of_range_arity_is_foar0002() {
    assert_eq!(
        code_of("fn:function-arity(fn:concat#340282366920938463463374607431768211456)"),
        Some(XPathErrorCode::Foar0002)
    );
    assert_eq!(
        code_of("fn:function-name(fn:concat#340282366920938463463374607431768211456)"),
        Some(XPathErrorCode::Foar0002)
    );
    assert_eq!(value_in("fn:function-arity(fn:concat#3)", "<x/>"), "3");
}

/// A `function(…) as …` test judges a function item by its declared signature, with the
/// parameters contravariant and the result covariant — QT3 `hof-037`, `hof-038`, here on the
/// inline functions XPath has.
#[test]
fn a_function_test_is_contravariant_in_its_parameters() {
    let sequence = "let $f := function($x as xs:long, $y as xs:NCName) as xs:string { 'v' } \
                    return ($f instance of function(*), \
                            $f instance of function(xs:long, xs:NCName) as xs:string, \
                            $f instance of function(xs:anyAtomicType?, xs:anyAtomicType?) as xs:string, \
                            $f instance of function(item()*, item()*) as xs:string)";
    assert_eq!(value_in(sequence, "<x/>"), "true true false false");
}

/// A map or an array used as a function is `map:get`/`array:get`, whose argument goes through
/// the function conversion rules — so a node argument is atomized rather than rejected — QT3
/// `UseCaseR31-009`.
#[test]
fn a_map_used_as_a_function_atomizes_its_key() {
    assert_eq!(value_in("map{'a': 1}(a)", "<a>a</a>"), "1");
    assert_eq!(value_in("array{'x', 'y'}(a)", "<a>2</a>"), "y");
    // Two items still have no single key.
    assert_eq!(
        code_in("map{'a': 1}((a, a))", "<a>a</a>"),
        Some(XPathErrorCode::Xpty0004)
    );
}

// --- external resources ----------------------------------------------------------------------

#[derive(Debug)]
struct NoDocuments;

impl DocumentResolver for NoDocuments {
    fn document(&self, _uri: &str) -> Option<oxixml_infoset::NodeRef> {
        None
    }
}

/// `fn:doc` decides that its argument is a URI reference before it tries to retrieve anything,
/// so a malformed reference is `FODC0005` rather than "nothing is there" — QT3
/// `K2-SeqDocFunc-14`.
#[test]
fn fn_doc_rejects_a_malformed_uri_before_retrieval() {
    let compiled = compile("doc(':/')").expect("the expression compiles");
    let context = DynamicContext::new(Arc::clone(compiled.static_context()))
        .with_document_resolver(Arc::new(NoDocuments));
    assert_eq!(
        compiled
            .evaluate_value_in(&context)
            .expect_err("`:/` has an empty scheme")
            .code(),
        Some(XPathErrorCode::Fodc0005)
    );

    // A reference with no scheme at all is merely unavailable.
    let compiled = compile("doc('works.xml')").expect("the expression compiles");
    let context = DynamicContext::new(Arc::clone(compiled.static_context()))
        .with_document_resolver(Arc::new(NoDocuments));
    assert_eq!(
        compiled
            .evaluate_value_in(&context)
            .expect_err("nothing is registered")
            .code(),
        Some(XPathErrorCode::Fodc0002)
    );
}

// --- comparisons -----------------------------------------------------------------------------

/// A general comparison raises whatever comparing one of its pairs raises; it may stop at a pair
/// that satisfies the comparison, but it may not step over one that fails — QT3 `K-GenCompEq-23`.
#[test]
fn a_general_comparison_reports_an_incomparable_pair() {
    assert_eq!(
        code_of(
            "(xs:anyURI('example.com/'), 1, QName('example.com', 'ncname')) \
             = (xs:anyURI('example.com/NOT'), 0, QName('example.com', 'p:ncname'))"
        ),
        Some(XPathErrorCode::Xpty0004)
    );
    // A satisfying pair reached first still short-circuits.
    assert_eq!(value_in("(1, 'a') = (1, 2)", "<x/>"), "true");
}

/// Regression test for cool-japan/oxixml#2: an *empty* node-set satisfies no comparison with a
/// string, a number or another node-set, `!=` included — [XPath 1.0
/// §3.4](https://www.w3.org/TR/xpath-10/#booleans) makes the comparison true only if *some node*
/// of the set satisfies it, and an empty set has none. S1000D BREX rules written `@attr != "…"`
/// fired on every element that lacked the attribute. The three rows are the reporter's table, and
/// XPath 3.1 agrees with all of them.
#[test]
fn issue_2_not_equal_against_an_empty_node_set_is_false() {
    let rows = [
        ("boolean(/a/@x != 'y')", "false"),
        ("boolean(/a/@x = 'y')", "false"),
        ("boolean(/a/@x != /a/@z)", "false"),
    ];
    assert_rows(XPathVersion::XPath10, "<a/>", &rows);
    assert_rows(XPathVersion::XPath31, "<a/>", &rows);
}

/// The same rule for every operator and every operand a node-set can meet: with an empty
/// node-set on either side no pair exists, so the answer is false — including the cases where
/// converting the empty set to a string (`""`) or a number (`NaN`) would have made `=` or `!=`
/// true.
#[test]
fn issue_2_an_empty_node_set_satisfies_no_comparison_with_a_scalar_or_a_node_set() {
    let mut rows: Vec<(String, &str)> = Vec::new();
    // `/a/@x` and `/a/@z` are empty; `/a` is a one-node set.
    for operand in ["'y'", "''", "'0'", "0", "1", "/a/@z", "/a"] {
        for operator in ["=", "!=", "<", "<=", ">", ">="] {
            rows.push((format!("boolean(/a/@x {operator} {operand})"), "false"));
            rows.push((format!("boolean({operand} {operator} /a/@x)"), "false"));
        }
    }
    let rows: Vec<(&str, &str)> = rows
        .iter()
        .map(|(expression, expected)| (expression.as_str(), *expected))
        .collect();
    assert_rows(XPathVersion::XPath10, "<a/>", &rows);
}

/// A node-set compared with a *boolean* is not existential: [XPath 1.0
/// §3.4](https://www.w3.org/TR/xpath-10/#booleans) converts the node-set with `boolean()` and
/// compares the two booleans — as numbers for `<`, `<=`, `>`, `>=` — for all six operators.
/// An empty node-set is therefore `false()`, which is why `= false()` is *true* where `= 'y'` is
/// false. XPath 3.1 has only the existential rule, so there the same rows are all false.
#[test]
fn issue_2_an_empty_node_set_against_a_boolean_compares_the_two_booleans() {
    let document = "<a/>";
    assert_rows(
        XPathVersion::XPath10,
        document,
        &[
            ("boolean(/a/@x = false())", "true"),
            ("boolean(/a/@x != true())", "true"),
            ("boolean(/a/@x = true())", "false"),
            ("boolean(/a/@x != false())", "false"),
            ("boolean(/a/@x < true())", "true"),
            ("boolean(/a/@x < false())", "false"),
            ("boolean(/a/@x <= true())", "true"),
            ("boolean(/a/@x <= false())", "true"),
            ("boolean(/a/@x > true())", "false"),
            ("boolean(/a/@x > false())", "false"),
            ("boolean(/a/@x >= true())", "false"),
            ("boolean(/a/@x >= false())", "true"),
            // The operands swap sides, and so must the order the booleans are compared in.
            ("boolean(false() = /a/@x)", "true"),
            ("boolean(true() != /a/@x)", "true"),
            ("boolean(true() = /a/@x)", "false"),
            ("boolean(true() > /a/@x)", "true"),
            ("boolean(true() < /a/@x)", "false"),
            ("boolean(true() >= /a/@x)", "true"),
            ("boolean(true() <= /a/@x)", "false"),
            ("boolean(false() > /a/@x)", "false"),
            ("boolean(false() < /a/@x)", "false"),
            ("boolean(false() >= /a/@x)", "true"),
            ("boolean(false() <= /a/@x)", "true"),
        ],
    );
    assert_rows(
        XPathVersion::XPath31,
        document,
        &[
            ("boolean(/a/@x = false())", "false"),
            ("boolean(/a/@x != true())", "false"),
        ],
    );
}

/// With a non-empty node-set the boolean rule looks at *whether there is a node*, not at what the
/// nodes say: `@x` is `true()` for `x="0"` and for `x=""` alike, and `@x > true()` is `true() >
/// true()`, which is false however large `@x` is as a number.
#[test]
fn issue_2_a_node_set_against_a_boolean_compares_booleans_whatever_the_nodes_hold() {
    for document in [r#"<a x="5"/>"#, r#"<a x="0"/>"#, r#"<a x=""/>"#] {
        assert_rows(
            XPathVersion::XPath10,
            document,
            &[
                ("boolean(/a/@x = true())", "true"),
                ("boolean(/a/@x != true())", "false"),
                ("boolean(/a/@x = false())", "false"),
                ("boolean(/a/@x != false())", "true"),
                ("boolean(/a/@x < true())", "false"),
                ("boolean(/a/@x <= true())", "true"),
                ("boolean(/a/@x > true())", "false"),
                ("boolean(/a/@x >= true())", "true"),
                ("boolean(/a/@x < false())", "false"),
                ("boolean(/a/@x <= false())", "false"),
                ("boolean(/a/@x > false())", "true"),
                ("boolean(/a/@x >= false())", "true"),
                ("boolean(true() > /a/@x)", "false"),
                ("boolean(true() >= /a/@x)", "true"),
                ("boolean(false() < /a/@x)", "true"),
                ("boolean(false() <= /a/@x)", "true"),
                ("boolean(false() > /a/@x)", "false"),
            ],
        );
    }
}

/// The controls: a node-set that is *not* empty is compared as before, existentially, and the
/// answers agree between XPath 1.0 and XPath 3.1.
#[test]
fn issue_2_a_non_empty_node_set_is_still_compared_existentially() {
    let rows = [
        ("boolean(/a/@x != 'y')", "true"),
        ("boolean(/a/@x = '1')", "true"),
        ("boolean(/a/@x = 1)", "true"),
        ("boolean(/a/@x != '1')", "false"),
        ("boolean(/a/@x != 1)", "false"),
        ("boolean(/a/@x = 'y')", "false"),
        ("boolean(/a/@x < 2)", "true"),
        ("boolean(/a/@x > 2)", "false"),
        ("boolean(/a/@x = /a/@x)", "true"),
        ("boolean(/a/@x != /a/@x)", "false"),
    ];
    assert_rows(XPathVersion::XPath10, r#"<a x="1"/>"#, &rows);
    assert_rows(XPathVersion::XPath31, r#"<a x="1"/>"#, &rows);

    // Several nodes: one satisfying pair is enough, so `=` and `!=` can both hold.
    let several = "<a><b>1</b><b>2</b></a>";
    assert_rows(
        XPathVersion::XPath10,
        several,
        &[
            ("boolean(/a/b = 1)", "true"),
            ("boolean(/a/b != 1)", "true"),
            ("boolean(/a/b = 3)", "false"),
            ("boolean(/a/b != 3)", "true"),
            ("boolean(/a/b > 1)", "true"),
            ("boolean(/a/b < 1)", "false"),
            ("boolean(/a/b = /a/b)", "true"),
            ("boolean(/a/b != /a/b)", "true"),
            ("boolean(/a/b = /a/c)", "false"),
            ("boolean(/a/b != /a/c)", "false"),
            ("boolean(/a/c != /a/b)", "false"),
            ("boolean(/a/b = '2')", "true"),
            ("boolean(/a/b != '2')", "true"),
        ],
    );
}

/// The functions that answer "nothing" with the zero-length *string* rather than with an empty
/// node-set keep comparing as that string: the empty value that makes `!=` false is the empty
/// node-set only, and these never return it.
#[test]
fn issue_2_functions_that_answer_a_string_still_compare_as_one() {
    assert_rows(
        XPathVersion::XPath10,
        "<a/>",
        &[
            ("boolean(name(/nope) = '')", "true"),
            ("boolean(local-name(/nope) = '')", "true"),
            ("boolean(namespace-uri(/nope) = '')", "true"),
            ("boolean(name() = '')", "true"),
            ("boolean(string(/nope) = '')", "true"),
            ("boolean(string(/nope) != 'x')", "true"),
            ("boolean(normalize-space(/nope) = '')", "true"),
            ("boolean(substring-before('abc', 'z') = '')", "true"),
            ("boolean(substring-after('abc', 'z') = '')", "true"),
            ("boolean(concat(/nope, '') = '')", "true"),
            ("boolean(translate(/nope, 'a', 'b') = '')", "true"),
            ("boolean(substring(/nope, 1) = '')", "true"),
        ],
    );
}

/// An empty node-set that arrives through a variable is classified like one that a path
/// produced: the engine cannot tell where an empty value came from, and XPath 1.0 has no other
/// empty value. A host that means the empty *string* binds `''` — see
/// `DynamicContext::with_variable`.
#[test]
fn issue_2_an_empty_node_set_bound_to_a_variable_behaves_like_a_path_that_selects_nothing() {
    use oxixml_xpath::XpathValue;

    let tree = Tree::parse_str("<a/>").expect("the document parses");
    let rows = [
        ("boolean($v != 'y')", "false"),
        ("boolean($v = 'y')", "false"),
        ("boolean($v = '')", "false"),
        ("boolean($v != 0)", "false"),
        ("boolean($v != $v)", "false"),
        ("boolean($v = false())", "true"),
        ("boolean($v != true())", "true"),
        ("boolean($v < true())", "true"),
    ];
    for (expression, expected) in rows {
        let compiled = XPath::compile(
            expression,
            XPathVersion::XPath10,
            StaticContext::new().with_variable("v"),
        )
        .expect("the expression compiles");
        let context = compiled
            .context_with(tree.root())
            .with_variable("v", XpathValue::empty());
        let actual = compiled
            .evaluate_value_in(&context)
            .expect("the expression evaluates")
            .to_string();
        assert_eq!(actual, expected, "{expression}");
    }
}

// --- the supported year range ------------------------------------------------------------

/// A year outside the range `oxixml-xsd` supports is an *overflow* of the date/time value
/// space, `FODT0001`, and not the lexical `FORG0001` — QT3 `cbcl-cast-date-001`/`-002`/`-003`,
/// `cbcl-cast-dateTime-001`/`-002`, and the XSLT 3.0 `date-094e`/`-094f`/`-095e`/`-095f` cases,
/// which cast a year of `±4294967297` and demand `FODT0001` from every processor.
#[test]
fn a_year_past_the_supported_range_is_fodt0001() {
    for expression in [
        "xs:date('4294967297-01-02')",
        "xs:date('-4294967297-01-02')",
        "xs:dateTime('4294967297-01-02T02:23:12.987')",
        "xs:dateTime('-4294967297-01-02T02:23:12.987')",
        "'25252734927766555-07-29' cast as xs:date",
        "'-25252734927766555-06-06T00:00:00Z' cast as xs:dateTime",
        "xs:gYear('4294967296')",
        "xs:gYearMonth('4294967296-01')",
    ] {
        assert_eq!(
            code_of(expression),
            Some(XPathErrorCode::Fodt0001),
            "{expression}"
        );
    }
    // `castable as` answers false rather than raising — QT3 `cbcl-castable-date-001`/`-002`.
    assert_eq!(
        value_in("'25252734927766555-07-29' castable as xs:date", "<x/>"),
        "false"
    );
}

/// The other side of the same boundary: the last supported year is an ordinary value, and a
/// year–month duration may still carry a date to it. QT3
/// `cbcl-add-yearMonthDuration-to-dateTime-003` adds `P4026720960Y` to a 2008 `dateTime` and
/// expects the year `4026722968` to come out intact.
#[test]
fn the_last_supported_year_is_an_ordinary_value() {
    for (expression, expected) in [
        ("string(xs:date('4294967295-01-02'))", "4294967295-01-02"),
        ("string(xs:date('-4294967295-01-02'))", "-4294967295-01-02"),
        (
            "string(xs:dateTime('4294967295-01-02T02:23:12.987'))",
            "4294967295-01-02T02:23:12.987",
        ),
        ("string(xs:gYear('4294967295'))", "4294967295"),
        (
            "string(xs:dateTime('2008-05-12T12:59:00') + xs:yearMonthDuration('P4026720960Y'))",
            "4026722968-05-12T12:59:00",
        ),
    ] {
        assert_eq!(value_in(expression, "<x/>"), expected, "{expression}");
    }
}

// --- duration arithmetic ---------------------------------------------------------------

/// Multiplying and dividing an `xs:dayTimeDuration` by a number is exact when the factor is
/// exact, and the result is written in the canonical form — which carries as many days, hours
/// and minutes as it can before reaching the seconds. Every row is one line of the XSLT 3.0
/// `date-061` case, whose nine inputs cover whole days, mixed units, a fractional-second
/// duration, zero and a negative duration, in both operand orders.
#[test]
fn a_day_time_duration_scales_exactly_in_both_operand_orders() {
    for (input, times_three, halved, divided_by_two) in [
        ("P2D", "P6D", "P1D", "P1D"),
        ("P1DT36H", "P7DT12H", "P1DT6H", "P1DT6H"),
        ("P1DT6H", "P3DT18H", "PT15H", "PT15H"),
        ("PT1H0M0S", "PT3H", "PT30M", "PT30M"),
        ("PT3600S", "PT3H", "PT30M", "PT30M"),
        ("PT10.03S", "PT30.09S", "PT5.015S", "PT5.015S"),
        ("PT10.02S", "PT30.06S", "PT5.01S", "PT5.01S"),
        ("PT0S", "PT0S", "PT0S", "PT0S"),
        ("-PT100S", "-PT5M", "-PT50S", "-PT50S"),
    ] {
        assert_eq!(
            value_in(&format!("xs:dayTimeDuration('{input}') * 3"), "<x/>"),
            times_three,
            "{input} * 3"
        );
        // The commuted product must agree: `op:multiply-dayTimeDuration` is defined on
        // (duration, number), and the (number, duration) spelling is the same operator.
        assert_eq!(
            value_in(&format!("3 * xs:dayTimeDuration('{input}')"), "<x/>"),
            times_three,
            "3 * {input}"
        );
        assert_eq!(
            value_in(&format!("0.5 * xs:dayTimeDuration('{input}')"), "<x/>"),
            halved,
            "0.5 * {input}"
        );
        assert_eq!(
            value_in(&format!("xs:dayTimeDuration('{input}') div 2"), "<x/>"),
            divided_by_two,
            "{input} div 2"
        );
    }
}

/// The year–month sibling of the same operator: the product is a whole number of months, so it
/// is *rounded* rather than truncated — the `fn:round` F&O 3.1 §9.6.2 prescribes.
#[test]
fn a_year_month_duration_scales_by_rounding_to_whole_months() {
    for (expression, expected) in [
        ("xs:yearMonthDuration('P17Y') * 47", "P799Y"),
        ("xs:yearMonthDuration('P2Y11M') * 2.3", "P6Y9M"),
        ("2.3 * xs:yearMonthDuration('P2Y11M')", "P6Y9M"),
        ("xs:yearMonthDuration('P1Y') div 1.5", "P8M"),
        ("xs:yearMonthDuration('P1Y') div -1.5", "-P8M"),
        ("xs:yearMonthDuration('P0M') * 3", "P0M"),
    ] {
        assert_eq!(value_in(expression, "<x/>"), expected, "{expression}");
    }
    // Dividing either kind of duration by zero overflows rather than being a division error.
    assert_eq!(
        code_of("xs:yearMonthDuration('P1Y') div 0"),
        Some(XPathErrorCode::Fodt0002)
    );
    assert_eq!(
        code_of("xs:dayTimeDuration('P1D') div 0"),
        Some(XPathErrorCode::Fodt0002)
    );
}

// --- the default collation across a replaced function context --------------------------

/// `compare('a', 'A')` under `context`, as a string.
fn compare_a_with_capital_a(statik: StaticContext, supplied: Option<FnContext>) -> String {
    let compiled = XPath::compile("compare('a', 'A')", XPathVersion::XPath31, statik)
        .expect("the expression compiles");
    let context = match supplied {
        Some(fn_context) => compiled.context().with_fn_context(fn_context),
        None => compiled.context(),
    };
    compiled
        .evaluate_to_string_in(&context)
        .expect("the comparison evaluates")
}

/// Installing a [`FnContext`] of one's own — to redirect `fn:trace`, say — must not silently
/// discard the default collation the static context declared: it is a *static* context
/// component, exactly like the static base URI that `with_fn_context` already carries over.
///
/// The QT3 catalogue drives this through `<collation default="true">` environments, whose cases
/// (`fn-compare/collation-*`, `fn-contains/*-collation-*`) compare `'a'` with `'A'` and expect
/// the environment's collation, not code points, to decide the answer.
#[test]
fn a_replaced_function_context_keeps_the_declared_default_collation() {
    // The collation is observable: under code points 'a' follows 'A', under the caseless one
    // the two are equal. Both readings are exercised, so neither answer can be a coincidence.
    assert_eq!(compare_a_with_capital_a(StaticContext::new(), None), "1");
    let declared = || StaticContext::new().with_default_collation(CASELESS_COLLATION);
    assert_eq!(compare_a_with_capital_a(declared(), None), "0");

    // Replacing the function context wholesale keeps the declaration.
    let plain = || FnContext::new().with_trace_sink(Arc::new(CollectingTrace::new()));
    assert_eq!(compare_a_with_capital_a(declared(), Some(plain())), "0");

    // Restating the same collation on the supplied context — what a host that worked around
    // this defect had to do — stays correct rather than conflicting with the carry-over.
    let restated = plain()
        .with_default_collation(CASELESS_COLLATION)
        .expect("a built-in collation");
    assert_eq!(compare_a_with_capital_a(declared(), Some(restated)), "0");

    // A supplied context that names a collation of its own keeps it: the static context here
    // declares nothing, and the carry-over must not overwrite the caller's choice.
    let chosen = plain()
        .with_default_collation(CASELESS_COLLATION)
        .expect("a built-in collation");
    assert_eq!(
        compare_a_with_capital_a(StaticContext::new(), Some(chosen)),
        "0"
    );
}

// --- casting to the built-in list types --------------------------------------------------

/// `xs:IDREFS`, `xs:NMTOKENS` and `xs:ENTITIES` are the three list types every processor has in
/// scope, and XPath 3.1 §19.3.4 defines a cast to them: the input's string value is split on
/// white space and each token cast to the list's item type, so the result is a *sequence*.
///
/// QT3 `CastAs-ListType-6`, `-12`, `-14`.
#[test]
fn casting_to_a_list_type_yields_one_item_per_token() {
    assert_eq!(value_of("'a b c' cast as xs:IDREFS"), "a b c");
    assert_eq!(
        value_of("' aa  bb\tc123 ' cast as xs:NMTOKENS"),
        "aa bb c123"
    );
    assert_eq!(value_of("'a b c' cast as xs:ENTITIES"), "a b c");
    // The constructor function is the same cast, so it answers the same — QT3
    // `CastAs-ListType-9`, `-11` reach it through a function item and a partial application.
    assert_eq!(value_of("xs:IDREFS('a b c')"), "a b c");
    assert_eq!(
        value_of("let $f := xs:IDREFS#1 return $f('a b c')"),
        "a b c"
    );
    // Every token keeps the list's *item* type, not `xs:string`.
    assert_eq!(
        value_of("'a b' cast as xs:NMTOKENS instance of xs:NMTOKEN+"),
        "true"
    );
}

/// All three list types are declared with `minLength = 1`, so a value that yields no token is
/// not in the type — QT3 `CastAs-ListType-8`, `-13`, `-15`, and the XSLT 3.0 suite's
/// `castable-007`/`-008`/`-009`, whose `<f>` assertions are exactly the empty, blank and
/// newline-only inputs.
#[test]
fn a_list_type_needs_at_least_one_token() {
    for empty in ["''", "' '", "'  &#10; '", "xs:untypedAtomic('')"] {
        assert_eq!(
            code_of(&format!("{empty} cast as xs:NMTOKENS")),
            Some(XPathErrorCode::Forg0001),
            "{empty} cast as xs:NMTOKENS"
        );
        assert_eq!(
            value_of(&format!("{empty} castable as xs:NMTOKENS")),
            "false",
            "{empty} castable as xs:NMTOKENS"
        );
    }
    assert_eq!(
        code_of("xs:IDREFS('')"),
        Some(XPathErrorCode::Forg0001),
        "the constructor answers the cast"
    );
}

/// `castable as` over a list type is total: it answers `false` where the cast would fail, and
/// only the operand's own evaluation propagates.
///
/// The XSLT 3.0 suite's `castable-007`, `-008` and `-009` are transcribed here token for token;
/// QT3's `cbcl-castable-ENTITIES-*` set says the same for `xs:ENTITIES`.
#[test]
fn castable_over_a_list_type_answers_rather_than_raising() {
    // `castable-007`: an NMTOKEN admits digits, so `1 2 3` is a list of three of them.
    for source in ["'a b c'", "' a b c '", "'1 2 3 '"] {
        assert_eq!(
            value_of(&format!("{source} castable as xs:NMTOKENS")),
            "true",
            "{source} castable as xs:NMTOKENS"
        );
    }
    // `castable-008`/`-009`: an IDREF and an ENTITY are NCNames, so a digit-initial token is not
    // one, and neither is `1/2`.
    for list in ["xs:IDREFS", "xs:ENTITIES"] {
        for source in ["'a b c'", "' aa bb c123 '", "' aa bb c1.2 '"] {
            assert_eq!(
                value_of(&format!("{source} castable as {list}")),
                "true",
                "{source} castable as {list}"
            );
        }
        for source in ["'1 2 3 '", "' 1/2 '", "''", "' '"] {
            assert_eq!(
                value_of(&format!("{source} castable as {list}")),
                "false",
                "{source} castable as {list}"
            );
        }
    }
    // The empty sequence needs the `?`, and a sequence of more than one item is `false` rather
    // than the `XPTY0004` the cast would raise — QT3 `cbcl-castable-ENTITIES-007`, `-008`.
    assert_eq!(value_of("() castable as xs:ENTITIES"), "false");
    assert_eq!(value_of("() castable as xs:ENTITIES?"), "true");
    assert_eq!(value_of("('a', 'b') castable as xs:ENTITIES"), "false");
    assert_eq!(value_of("xs:ENTITY('a') castable as xs:ENTITIES"), "true");
    assert_eq!(
        code_of("() cast as xs:ENTITIES"),
        Some(XPathErrorCode::Xpty0004)
    );
    assert!(compile("() cast as xs:ENTITIES?").is_ok());
}

/// The input has to be a string in the type hierarchy: XPath 3.1 §19.3.4 admits `xs:string`,
/// `xs:untypedAtomic` and anything derived from them, and QT3's `CastAs-ListType-17` pins the
/// converse for `xs:anyURI`.
#[test]
fn a_list_type_takes_a_string_and_nothing_else() {
    assert_eq!(value_of("xs:untypedAtomic('a b') cast as xs:IDREFS"), "a b");
    // `xs:ENTITY` is derived from `xs:string`, so it is admitted where `xs:anyURI` is not.
    assert_eq!(value_of("xs:ENTITY('a') cast as xs:ENTITIES"), "a");
    assert_eq!(
        code_of("xs:ENTITIES(xs:anyURI('abcd'))"),
        Some(XPathErrorCode::Xpty0004)
    );
    assert_eq!(
        value_of("xs:anyURI('abcd') castable as xs:ENTITIES"),
        "false"
    );
}
