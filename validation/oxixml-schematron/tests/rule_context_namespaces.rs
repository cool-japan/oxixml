//! Integration tests for the names a rule's `context` writes: what its prefixes and its unprefixed
//! element names resolve to — as the schema binds them, in every part of a context that is matched
//! on its own — what an undeclared prefix or variable is, and what the public rewriting returns for
//! a context that writes prefixes, through the public API only.

use oxixml_schematron::compile::context_selecting_expression;
use oxixml_schematron::{Schematron, SchematronError, SchematronReport};
use oxixml_xpath::{XPathError, XPathErrorCode};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Every query binding: absent, then each spelling.
const EVERY_BINDING: [Option<&str>; 9] = [
    None,
    Some("xslt"),
    Some("xslt1"),
    Some("xslt2"),
    Some("xslt3"),
    Some("xpath"),
    Some("xpath2"),
    Some("xpath3"),
    Some("xpath31"),
];

/// The bindings that compile to XPath 2.0 or later.
const LATER_BINDINGS: [Option<&str>; 5] = [
    Some("xslt2"),
    Some("xslt3"),
    Some("xpath2"),
    Some("xpath3"),
    Some("xpath31"),
];

/// The bindings that compile to XPath 3.1, which has the arrow operator.
const XPATH_3_1_BINDINGS: [Option<&str>; 2] = [Some("xslt3"), Some("xpath31")];

/// The bindings under which an error raised while matching a node means that it does not match.
const NO_MATCH_BINDINGS: [Option<&str>; 2] = [Some("xslt2"), Some("xslt3")];

/// A schema under `binding` that declares `namespaces` (`<ns>` elements) and holds `patterns`.
fn schema(binding: Option<&str>, namespaces: &str, patterns: &str) -> String {
    let attribute = binding
        .map(|value| format!(r#" queryBinding="{value}""#))
        .unwrap_or_default();
    format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{attribute}>
             {namespaces}{patterns}
           </schema>"#
    )
}

/// A pattern of one rule whose context is `context`, with `&`, `<` and `"` escaped, reporting
/// every node it fires on.
fn pattern(context: &str) -> String {
    let escaped = context
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;");
    format!(
        r#"<pattern><rule context="{escaped}"><report test="true()">fired</report></rule></pattern>"#
    )
}

/// Where each rule fired, pattern after pattern, in document order within each.
fn fired_locations(report: &SchematronReport) -> Vec<String> {
    report
        .active_patterns
        .iter()
        .flat_map(|pattern| &pattern.fired_rules)
        .map(|rule| rule.location.clone())
        .collect()
}

/// Where a one-rule schema under `binding` declaring `namespaces` fires on `document`.
fn firings(
    binding: Option<&str>,
    namespaces: &str,
    context: &str,
    document: &str,
) -> Result<Vec<String>, SchematronError> {
    let compiled = Schematron::compile(&schema(binding, namespaces, &pattern(context)), None)?;
    Ok(fired_locations(&compiled.validate(document)?))
}

/// The code of the XPath error that failed a schema's compilation.
fn compile_error_code(error: &SchematronError) -> Option<XPathErrorCode> {
    match error {
        SchematronError::XPath { source, .. } => source.code(),
        _ => None,
    }
}

/// The code of the XPath error that failed a validation.
fn evaluation_error_code(error: &SchematronError) -> Option<XPathErrorCode> {
    match error {
        SchematronError::Evaluation(source) => XPathError::code(source),
        _ => None,
    }
}

/// Where `context` must fire, under `bindings`, on `document`, with `namespaces` declared.
fn assert_fires(
    bindings: &[Option<&str>],
    namespaces: &str,
    context: &str,
    document: &str,
    expected: &[&str],
) -> TestResult {
    for &binding in bindings {
        let found = firings(binding, namespaces, context, document)
            .map_err(|error| format!("{context} under {binding:?}: {error}"))?;
        assert_eq!(found, expected, "{context} under {binding:?}");
    }
    Ok(())
}

#[test]
fn the_default_element_namespace_of_the_schema_applies_to_every_rule_context() -> TestResult {
    let namespaces = r#"<ns prefix="" uri="urn:x"/>"#;
    let document = r#"<list xmlns="urn:x"><item/><item id="a"/></list>"#;
    let list = "/Q{urn:x}list[1]";
    let first = "/Q{urn:x}list[1]/Q{urn:x}item[1]";
    let second = "/Q{urn:x}list[1]/Q{urn:x}item[2]";
    for (context, expected) in [
        ("item", vec![first, second]),
        ("child::item", vec![first, second]),
        ("list/item", vec![first, second]),
        ("/list/item", vec![first, second]),
        ("*[self::item]", vec![first, second]),
        ("item[not(@id)]", vec![first]),
        ("item[@id] | list", vec![list, second]),
        ("list | item", vec![list, first, second]),
        ("item[parent::list]", vec![first, second]),
        ("(item | list)", vec![list, first, second]),
    ] {
        assert_fires(&EVERY_BINDING, namespaces, context, document, &expected)?;
    }
    for (context, expected) in [
        ("item union list", vec![list, first, second]),
        ("item except item[@id]", vec![first]),
        ("list intersect *", vec![list]),
        ("(item, list)", vec![list, first, second]),
        ("item treat as element()*", vec![first, second]),
    ] {
        assert_fires(&LATER_BINDINGS, namespaces, context, document, &expected)?;
    }
    assert_fires(
        &XPATH_3_1_BINDINGS,
        namespaces,
        "item => head()",
        document,
        &[first],
    )?;
    // Matched node by node: through `current()`, and alternative by alternative once the
    // evaluation of the whole union has raised an error that means no match.
    assert_fires(
        &NO_MATCH_BINDINGS,
        namespaces,
        "item[. is current()]",
        document,
        &[first, second],
    )?;
    assert_fires(
        &NO_MATCH_BINDINGS,
        namespaces,
        "item | *[xs:integer(@n) > 0]",
        r#"<list xmlns="urn:x" n="x"><item/><item id="a"/></list>"#,
        &[first, second],
    )?;
    // The assertion and the context see the same namespace.
    for binding in EVERY_BINDING {
        let compiled = Schematron::compile(
            &schema(
                binding,
                namespaces,
                r#"<pattern><rule context="item"><assert test="@id">an item needs an id</assert></rule></pattern>"#,
            ),
            None,
        )?;
        let report = compiled.validate(document)?;
        assert_eq!(fired_locations(&report), [first, second], "{binding:?}");
        assert_eq!(report.failed_asserts().count(), 1, "{binding:?}");
    }
    Ok(())
}

#[test]
fn a_prefix_every_expression_has_resolves_as_the_schema_binds_it() -> TestResult {
    let math = "http://www.w3.org/1998/Math/MathML";
    let namespaces = format!(r#"<ns prefix="math" uri="{math}"/>"#);
    let patterns = [
        "*[self::math:mi or self::math:mo]",
        "child::math:mrow",
        "text()[parent::math:mtext]",
        "math:mn",
    ]
    .map(pattern)
    .concat();
    let document = format!(
        r#"<math xmlns="{math}"><mrow><mi/><mo>+</mo><mn>1</mn><mtext>t</mtext></mrow><mrow/></math>"#
    );
    let row = format!("/Q{{{math}}}math[1]/Q{{{math}}}mrow[1]");
    let expected = [
        format!("{row}/Q{{{math}}}mi[1]"),
        format!("{row}/Q{{{math}}}mo[1]"),
        row.clone(),
        format!("/Q{{{math}}}math[1]/Q{{{math}}}mrow[2]"),
        format!("{row}/Q{{{math}}}mtext[1]/text()[1]"),
        format!("{row}/Q{{{math}}}mn[1]"),
    ];
    for binding in EVERY_BINDING {
        let compiled = Schematron::compile(&schema(binding, &namespaces, &patterns), None)?;
        let found = fired_locations(&compiled.validate(&document)?);
        assert_eq!(found, expected, "{binding:?}");
    }
    // Each prefix every XPath expression has, rebound by the schema, in every position a name
    // can stand in.
    let document = r#"<r xmlns:p="urn:p"><p:a/><a/></r>"#;
    for prefix in ["math", "map", "array", "err", "xsi", "fn", "xs"] {
        let namespaces = format!(r#"<ns prefix="{prefix}" uri="urn:p"/>"#);
        for context in [
            format!("{prefix}:a"),
            format!("child::{prefix}:a"),
            format!("descendant::{prefix}:a"),
            format!("*[self::{prefix}:a]"),
            format!("r/{prefix}:a"),
            format!("{prefix}:a | b"),
            format!("b | child::{prefix}:a"),
            format!("*[parent::r][self::{prefix}:*]"),
        ] {
            assert_fires(
                &EVERY_BINDING,
                &namespaces,
                &context,
                document,
                &["/r[1]/p:a[1]"],
            )?;
        }
        for context in [
            format!("{prefix}:a union b"),
            format!("element({prefix}:a)"),
            format!("*[. instance of element({prefix}:a)]"),
        ] {
            assert_fires(
                &LATER_BINDINGS,
                &namespaces,
                &context,
                document,
                &["/r[1]/p:a[1]"],
            )?;
        }
    }
    Ok(())
}

#[test]
fn a_prefix_the_schema_does_not_bind_is_an_error_wherever_it_stands() -> TestResult {
    let namespaces = r#"<ns prefix="p" uri="urn:p"/>"#;
    let check = |bindings: &[Option<&str>], context: &str| -> TestResult {
        for &binding in bindings {
            let error = Schematron::compile(&schema(binding, namespaces, &pattern(context)), None)
                .err()
                .ok_or_else(|| format!("{context} compiled under {binding:?}"))?;
            assert_eq!(
                compile_error_code(&error),
                Some(XPathErrorCode::Xpst0081),
                "{context} under {binding:?}: {error}"
            );
        }
        Ok(())
    };
    for context in [
        "zz:a",
        "child::zz:a",
        "a[parent::zz:b]",
        "a[@zz:k]",
        "zz:*",
        "a[zz:f()]",
        "descendant::zz:a | p:b",
        "p:a | b[ancestor::zz:c]",
    ] {
        check(&EVERY_BINDING, context)?;
    }
    for context in [
        "p:a[(: zz:b :) child::zz:b]",
        "element(zz:a)",
        "a[. instance of element(zz:b)]",
        "a union zz:b",
        "a except child::zz:b",
    ] {
        check(&LATER_BINDINGS, context)?;
    }
    Ok(())
}

#[test]
fn a_variable_not_in_scope_is_an_error_wherever_the_prefixes_stand() -> TestResult {
    let namespaces = r#"<ns prefix="p" uri="urn:p"/>"#;
    for context in [
        "child::p:a[@k = $undeclared]",
        "p:a[@k = $undeclared]",
        "self::p:a[$undeclared]",
        "b[parent::p:a][$undeclared]",
        "b[$undeclared]",
        "zzz[descendant::p:a][@k = $undeclared]",
        "zzz[p:a][@k = $undeclared]",
        "descendant::(: c :)p:a[@k = $nope]",
        "descendant::p:a[@k = $nope]",
        "p:a | b[$nope]",
    ] {
        // XPath 1.0 has no comments.
        let bindings = if context.contains("(:") {
            &LATER_BINDINGS[..]
        } else {
            &EVERY_BINDING[..]
        };
        for &binding in bindings {
            let error = Schematron::compile(&schema(binding, namespaces, &pattern(context)), None)
                .err()
                .ok_or_else(|| format!("{context} compiled under {binding:?}"))?;
            assert_eq!(
                compile_error_code(&error),
                Some(XPathErrorCode::Xpst0008),
                "{context} under {binding:?}: {error}"
            );
        }
    }
    // A name the context binds itself is no reference to a `let`, and a `let` in scope is one.
    let document = r#"<r xmlns:p="urn:p"><p:a k="x"/><b/></r>"#;
    for binding in LATER_BINDINGS {
        let compiled = Schematron::compile(
            &schema(
                binding,
                &format!(r#"{namespaces}<let name="wanted" value="'x'"/>"#),
                &pattern("child::p:a[some $x in @k satisfies $x = $wanted]"),
            ),
            None,
        )?;
        assert_eq!(
            fired_locations(&compiled.validate(document)?),
            ["/r[1]/p:a[1]"],
            "{binding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_string_cast_to_a_qname_resolves_its_prefix_as_the_schema_binds_it() -> TestResult {
    let namespaces = r#"<ns prefix="p" uri="urn:p"/><ns prefix="q" uri="urn:p"/>"#;
    let document = r#"<r xmlns:p="urn:p" k="p:a"><p:a k="q:a"/><p:b k="p:a"/><a/></r>"#;
    for (context, expected) in [
        ("*[node-name(.) = xs:QName('p:a')]", vec!["/r[1]/p:a[1]"]),
        (
            "b | *[node-name(.) = xs:QName('q:a')]",
            vec!["/r[1]/p:a[1]"],
        ),
        ("*[@k = node-name(.)]", vec!["/r[1]/p:a[1]"]),
        (
            "*[QName('urn:p', 'b') = node-name(.)] | child::p:a",
            vec!["/r[1]/p:a[1]", "/r[1]/p:b[1]"],
        ),
    ] {
        assert_fires(&LATER_BINDINGS, namespaces, context, document, &expected)?;
    }
    Ok(())
}

#[test]
fn the_public_rewriting_reads_a_prefix_wherever_it_stands() {
    for (context, expected) in [
        ("a[parent::p:b]", "//a[parent::p:b]"),
        ("self::p:a | b", "//self::p:a | //b"),
        ("child::p:a", "//child::p:a"),
        ("p:*[@q:k]", "//p:*[@q:k]"),
        ("a[ancestor::p:b][q:c]", "//a[ancestor::p:b][q:c]"),
        ("element(p:a)", "//element(p:a)"),
        ("math:mi | xs:a", "//math:mi | //xs:a"),
        (
            "a[. instance of element(p:b)]",
            "//a[. instance of element(p:b)]",
        ),
    ] {
        assert_eq!(context_selecting_expression(context), expected, "{context}");
    }
}

#[test]
fn the_contexts_of_a_schema_that_binds_many_prefixes_see_each_binding() -> TestResult {
    // A part of a context matched on its own sees every binding its names need, however many
    // the schema has.
    let count = 200;
    let namespaces: String = (0..count)
        .map(|index| format!(r#"<ns prefix="p{index}" uri="urn:x:{index}"/>"#))
        .collect();
    let document = r#"<r xmlns:a="urn:x:7" xmlns:b="urn:x:150"><a:e/><b:e/><e/></r>"#;
    for (bindings, context) in [
        (
            &EVERY_BINDING[..],
            (0..count)
                .map(|index| format!("child::p{index}:e"))
                .collect::<Vec<_>>()
                .join(" | "),
        ),
        (
            &LATER_BINDINGS[..],
            (0..count)
                .map(|index| format!("child::p{index}:e"))
                .collect::<Vec<_>>()
                .join(" union "),
        ),
        (
            &EVERY_BINDING[..],
            format!(
                "(p0:e | p1:e) | {}",
                (2..count)
                    .map(|index| format!("p{index}:e"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            ),
        ),
    ] {
        assert_fires(
            bindings,
            &namespaces,
            &context,
            document,
            &["/r[1]/a:e[1]", "/r[1]/b:e[1]"],
        )?;
    }
    // Under `xslt2`, alternative by alternative after the union raised an error.
    assert_fires(
        &NO_MATCH_BINDINGS,
        &namespaces,
        &format!(
            "{} | *[xs:integer(@n) > 0]",
            (0..count)
                .map(|index| format!("child::p{index}:e"))
                .collect::<Vec<_>>()
                .join(" | ")
        ),
        r#"<r xmlns:a="urn:x:7" xmlns:b="urn:x:150" n="x"><a:e/><b:e/><e/></r>"#,
        &["/r[1]/a:e[1]", "/r[1]/b:e[1]"],
    )?;
    // An error the union raises is still reported where errors are.
    let error = firings(
        Some("xpath2"),
        &namespaces,
        "child::p7:e | *[xs:integer(@n) > 0]",
        r#"<r xmlns:a="urn:x:7" n="x"><a:e/></r>"#,
    )
    .err()
    .ok_or("the cast did not fail")?;
    assert_eq!(
        evaluation_error_code(&error),
        Some(XPathErrorCode::Forg0001)
    );
    Ok(())
}
