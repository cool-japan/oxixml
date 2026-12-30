//! Integration tests for the forms a rule's `context` can take beyond a plain path — a
//! parenthesized union, `.` and `..`, an expression whose value cannot hold a node, `||`, very deep
//! and very wide contexts — and for what compiling one costs, through the public API only.

use std::time::{Duration, Instant};

use oxixml_infoset::{ExpandedName, Tree, TreeBuilder};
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

/// The bindings that compile to XPath 1.0.
const XPATH_1_0_BINDINGS: [Option<&str>; 4] = [None, Some("xslt"), Some("xslt1"), Some("xpath")];

/// The bindings that compile to XPath 2.0 or later.
const LATER_BINDINGS: [Option<&str>; 5] = [
    Some("xslt2"),
    Some("xslt3"),
    Some("xpath2"),
    Some("xpath3"),
    Some("xpath31"),
];

/// A schema under `binding` with one pattern holding `rules`.
fn schema(binding: Option<&str>, rules: &str) -> String {
    let attribute = binding
        .map(|value| format!(r#" queryBinding="{value}""#))
        .unwrap_or_default();
    format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{attribute}>
             <pattern>{rules}</pattern>
           </schema>"#
    )
}

/// A rule whose context is `context`, with `&`, `<` and `"` escaped, reporting every node it fires on.
fn rule(context: &str) -> String {
    let escaped = context
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;");
    format!(r#"<rule context="{escaped}"><report test="true()">fired</report></rule>"#)
}

/// Where each rule fired, in document order.
fn fired_locations(report: &SchematronReport) -> Vec<String> {
    report
        .active_patterns
        .iter()
        .flat_map(|pattern| &pattern.fired_rules)
        .map(|rule| rule.location.clone())
        .collect()
}

/// Where a one-rule schema under `binding` whose context is `context` fires on `document`.
fn firings(
    binding: Option<&str>,
    context: &str,
    document: &str,
) -> Result<Vec<String>, SchematronError> {
    let compiled = Schematron::compile(&schema(binding, &rule(context)), None)?;
    Ok(fired_locations(&compiled.validate(document)?))
}

/// The same on `tree`.
fn firings_on(
    binding: Option<&str>,
    context: &str,
    tree: &Tree,
) -> Result<Vec<String>, SchematronError> {
    let compiled = Schematron::compile(&schema(binding, &rule(context)), None)?;
    Ok(fired_locations(&compiled.validate_tree(tree)?))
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

/// `<a k="x"><b/><c><b/><d/></c></a>` as a tree whose root is the `a` element itself.
fn element_rooted_a() -> Result<Tree, Box<dyn std::error::Error>> {
    let name = |local: &str| ExpandedName::new(None::<String>, local);
    let mut builder = TreeBuilder::new_element_rooted();
    builder
        .start_element(name("a"))?
        .attribute(name("k"), "x")?
        .start_element(name("b"))?
        .end_element()?
        .start_element(name("c"))?
        .start_element(name("b"))?
        .end_element()?
        .start_element(name("d"))?
        .end_element()?
        .end_element()?
        .end_element()?;
    Ok(builder.build()?)
}

const NESTED: &str = r#"<a k="x"><b/><c><b/><d/></c></a>"#;

// --- a parenthesized union --------------------------------------------------------------------

#[test]
fn a_parenthesized_union_is_matched_from_every_node_under_every_binding() -> TestResult {
    // A parenthesized union has no operator outside its parentheses: `(/doc | section)` is read
    // whole, `//` in front of it, as it always was — not as its first operand, `/doc`, reads.
    let rules =
        r#"<rule context="(/doc | section)"><assert test="@id">needs an id</assert></rule>"#;
    let document = r#"<doc id="d"><section/><section id="s2"><section/></section></doc>"#;
    for binding in EVERY_BINDING {
        let report = Schematron::compile(&schema(binding, rules), None)?.validate(document)?;
        assert_eq!(
            fired_locations(&report),
            [
                "/doc[1]",
                "/doc[1]/section[1]",
                "/doc[1]/section[2]",
                "/doc[1]/section[2]/section[1]"
            ],
            "{binding:?}"
        );
        let failed: Vec<&str> = report
            .failed_asserts()
            .map(|check| check.location.as_str())
            .collect();
        assert_eq!(
            failed,
            ["/doc[1]/section[1]", "/doc[1]/section[2]/section[1]"],
            "{binding:?}"
        );
    }
    let all_b = ["/a[1]/b[1]", "/a[1]/c[1]/b[1]"];
    for binding in EVERY_BINDING {
        for (context, expected) in [
            ("(/a | b)", &["/a[1]", "/a[1]/b[1]", "/a[1]/c[1]/b[1]"][..]),
            (
                "((/a) | b)",
                &["/a[1]", "/a[1]/b[1]", "/a[1]/c[1]/b[1]"][..],
            ),
            ("(//c | d)", &["/a[1]/c[1]", "/a[1]/c[1]/d[1]"][..]),
            (
                "/a | (/a/c | b)",
                &["/a[1]", "/a[1]/b[1]", "/a[1]/c[1]", "/a[1]/c[1]/b[1]"][..],
            ),
            ("(id('q') | b)", &all_b[..]),
            ("(/a | /a/c)", &["/a[1]", "/a[1]/c[1]"][..]),
        ] {
            assert_eq!(
                firings(binding, context, NESTED)?,
                expected,
                "{context} under {binding:?}"
            );
        }
    }
    // XPath 1.0 §3.3 writes a union with `|` alone.
    for binding in LATER_BINDINGS {
        assert_eq!(
            firings(binding, "(/a union b)", NESTED)?,
            ["/a[1]", "/a[1]/b[1]", "/a[1]/c[1]/b[1]"],
            "{binding:?}"
        );
    }
    for binding in XPATH_1_0_BINDINGS {
        let error = firings(binding, "(/a union b)", NESTED)
            .err()
            .ok_or("`union` compiled as XPath 1.0")?;
        assert_eq!(
            compile_error_code(&error),
            Some(XPathErrorCode::Xpst0003),
            "{binding:?}: {error}"
        );
    }
    // Inside a longer context, under first-match-wins: the parenthesized alternative matches every
    // element, so every element goes to the first rule, none to the second.
    let first = "(//comment()[position() > 1]|*)|processing-instruction()|//c";
    let rules = format!("{}{}", rule(first), rule("*"));
    for binding in EVERY_BINDING {
        let report = Schematron::compile(&schema(binding, &rules), None)?
            .validate("<r><!--x--><a/><?p d?><c/></r>")?;
        let by_rule: Vec<(&str, &str)> = report
            .active_patterns
            .iter()
            .flat_map(|pattern| &pattern.fired_rules)
            .map(|fired| (fired.context.as_str(), fired.location.as_str()))
            .collect();
        assert_eq!(
            by_rule,
            [
                (first, "/r[1]"),
                (first, "/r[1]/a[1]"),
                (first, "/r[1]/processing-instruction()[1]"),
                (first, "/r[1]/c[1]")
            ],
            "{binding:?}"
        );
    }
    Ok(())
}

// --- a context whose value cannot hold a node ---------------------------------------------------

#[test]
fn a_context_that_cannot_select_a_node_is_read_as_before() -> TestResult {
    // A comparison, a boolean or arithmetic selects no node, whichever way it is read; it is read
    // as it always was — as written if it starts with `/` or `.` — so it compiles and matches
    // nothing, and a later rule of the pattern still fires.
    let rules = format!(
        "{}{}",
        r#"<rule context="/list/@k = 'x'"><assert test="false()">never</assert></rule>"#,
        r#"<rule context="item"><assert test="@status">status</assert></rule>"#
    );
    for binding in EVERY_BINDING {
        let report = Schematron::compile(&schema(binding, &rules), None)?
            .validate(r#"<list k="x"><item/><item status="s"/></list>"#)?;
        let failed: Vec<&str> = report
            .failed_asserts()
            .map(|check| check.message.as_str())
            .collect();
        assert_eq!(failed, ["status"], "{binding:?}");
    }
    let document = r#"<list k="x"><a x="1"><b/><a/></a><b/><c><a/><b/></c></list>"#;
    for binding in EVERY_BINDING {
        for context in [
            "/list/@k = 'x'",
            "/list = /b",
            "/list | /b = /c",
            "/list and /b",
            "/list or b",
            "/list/a[1] = 'x'",
            "/list/@k != b",
            "//a = b",
            "//a and b",
            "/list=b",
            "(/list) = b",
            ".//a = b",
            "./a = b",
            ". = b",
            "a = b",
            "a = /list",
        ] {
            assert_eq!(
                firings(binding, context, document)?,
                Vec::<String>::new(),
                "{context} under {binding:?}"
            );
        }
    }
    // XPath 1.0 has no error for arithmetic on a string; `/list div 2` is `NaN`.
    for binding in XPATH_1_0_BINDINGS {
        for context in [
            "/list < 3",
            "/list div 2",
            "/list mod b",
            "/list * 2",
            "/list - 1",
        ] {
            assert_eq!(
                firings(binding, context, document)?,
                Vec::<String>::new(),
                "{context} under {binding:?}"
            );
        }
    }
    // A sign before a path cannot have `//` in front of it; the whole is read from every node
    // instead, has no node to give, and matches nothing. In XPath 1.0 §3.5 a sign applies to a
    // whole union, and there is no unary plus.
    for context in ["-/list", "-.", "- /list/a", "-(/list)", "- a", "-a | b"] {
        for binding in XPATH_1_0_BINDINGS {
            assert_eq!(
                firings(binding, context, document)?,
                Vec::<String>::new(),
                "{context} under {binding:?}"
            );
        }
    }
    for binding in [Some("xslt2"), Some("xslt3")] {
        for context in ["-/list", "+/list", "-.", "- /list/a", "-(/list)", "- a"] {
            assert_eq!(
                firings(binding, context, document)?,
                Vec::<String>::new(),
                "{context} under {binding:?}"
            );
        }
        // In XPath 2.0 and later a sign binds tighter than `|`: `(-a) | b` and `a | (-1)`, whose
        // other operand still matches where an error means no match.
        for (context, expected) in [
            (
                "-a | b",
                &["/list[1]/a[1]/b[1]", "/list[1]/b[1]", "/list[1]/c[1]/b[1]"][..],
            ),
            ("c | -1", &["/list[1]/c[1]"][..]),
        ] {
            assert_eq!(
                firings(binding, context, document)?,
                expected,
                "{context} under {binding:?}"
            );
        }
    }
    // XPath 2.0 §3.3.3: an operand of `|` that is not a sequence of nodes is a type error.
    for binding in [Some("xpath2"), Some("xpath3"), Some("xpath31")] {
        for context in ["c | -1", "-1 | c"] {
            let error = firings(binding, context, document)
                .err()
                .ok_or_else(|| format!("{context} under {binding:?} raised nothing"))?;
            assert_eq!(
                evaluation_error_code(&error),
                Some(XPathErrorCode::Xpty0004),
                "{context} under {binding:?}: {error}"
            );
        }
    }
    for binding in XPATH_1_0_BINDINGS {
        for context in ["+/list", "a | -1", "a | -b"] {
            let error = firings(binding, context, document)
                .err()
                .ok_or_else(|| format!("{context} compiled under {binding:?}"))?;
            assert_eq!(
                compile_error_code(&error),
                Some(XPathErrorCode::Xpst0003),
                "{context} under {binding:?}: {error}"
            );
        }
    }
    // Read as written, `. = b` is evaluated from the root, whatever kind of node that is.
    let tree = element_rooted_a()?;
    for binding in EVERY_BINDING {
        assert_eq!(
            firings_on(binding, ". = b", &tree)?,
            Vec::<String>::new(),
            "{binding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_concatenation_at_the_top_of_a_context_is_an_error() -> TestResult {
    // A pattern's alternatives are separated by `|`; `||` there is no pattern under any binding.
    for binding in EVERY_BINDING {
        for context in ["a || b", "a ||b", "a | b || c", "(a) || 'x'"] {
            let error = firings(binding, context, NESTED).expect_err("`||` is no pattern");
            assert_eq!(
                compile_error_code(&error),
                Some(XPathErrorCode::Xpst0003),
                "{context} under {binding:?}: {error}"
            );
        }
    }
    // Inside a predicate, or inside parentheses, it is an expression like any other.
    for binding in [Some("xslt3"), Some("xpath3"), Some("xpath31")] {
        assert_eq!(
            firings(binding, "b[(name() || 'x') = 'bx']", NESTED)?,
            ["/a[1]/b[1]", "/a[1]/c[1]/b[1]"],
            "{binding:?}"
        );
        assert_eq!(firings(binding, "(a || b)", NESTED)?, Vec::<String>::new());
    }
    Ok(())
}

#[test]
fn a_part_matched_on_its_own_raises_the_type_errors_of_the_union() -> TestResult {
    // A part evaluated from every node is matched apart from the others, but it is still an
    // operand of the union that joins the alternatives, which holds nodes only.
    let document = r#"<r><a k="x"/><b/></r>"#;
    for (binding, context, code) in [
        (
            Some("xpath31"),
            "a ! string() | b",
            XPathErrorCode::Xpty0004,
        ),
        (
            Some("xpath2"),
            "data(@k)[. instance of element()] | data(@k)",
            XPathErrorCode::Xpty0004,
        ),
        (
            Some("xpath31"),
            "data(@k)[. instance of element()] | data(@k)",
            XPathErrorCode::Xpty0004,
        ),
        (
            Some("xpath31"),
            "a intersect (a ! string())",
            XPathErrorCode::Xpty0004,
        ),
        // A path whose last step gives nodes from some nodes and strings from others.
        (
            Some("xpath31"),
            "* ! (if (self::b) then . else string())",
            XPathErrorCode::Xpty0018,
        ),
    ] {
        let error = firings(binding, context, document).expect_err("a type error");
        assert_eq!(
            evaluation_error_code(&error),
            Some(code),
            "{context} under {binding:?}"
        );
    }
    // Alone, a part whose value holds no node matches nothing, with no error.
    for binding in [Some("xslt3"), Some("xpath31")] {
        assert_eq!(
            firings(binding, "a ! string()", document)?,
            Vec::<String>::new()
        );
    }
    // Under `xslt3` the error drops what that alternative matches, and only that.
    assert_eq!(
        firings(Some("xslt3"), "a ! string() | b", document)?,
        ["/r[1]/b[1]"]
    );
    Ok(())
}

// --- `.` and `..` -------------------------------------------------------------------------------

#[test]
fn a_dot_in_parentheses_is_the_node_being_evaluated() -> TestResult {
    // `.` is the root only as the first token of an alternative; inside parentheses it is the
    // node the expression is evaluated for, so these select from every node, as the definition
    // says, and as they always did.
    let every_node = [
        "/",
        "/a[1]",
        "/a[1]/b[1]",
        "/a[1]/c[1]",
        "/a[1]/c[1]/b[1]",
        "/a[1]/c[1]/d[1]",
    ];
    for binding in EVERY_BINDING {
        for (context, expected) in [
            ("(.)/b", &["/a[1]/b[1]", "/a[1]/c[1]/b[1]"][..]),
            ("(./c)/b", &["/a[1]/c[1]/b[1]"][..]),
            ("(. | /a)/b", &["/a[1]/b[1]", "/a[1]/c[1]/b[1]"][..]),
            ("(. | /a)", &every_node[..]),
            ("(.)", &every_node[..]),
            ("(.)[b]", &["/a[1]", "/a[1]/c[1]"][..]),
            // As the first token, `.` is the root.
            (".", &["/"][..]),
            ("./c/b", &[][..]),
            (". | b", &["/", "/a[1]/b[1]", "/a[1]/c[1]/b[1]"][..]),
        ] {
            if binding == Some("xslt3") && context == "." {
                // A predicate pattern, under `xslt3`.
                continue;
            }
            assert_eq!(
                firings(binding, context, NESTED)?,
                expected,
                "{context} under {binding:?}"
            );
        }
    }
    // From every node: a tree not rooted at a document node cannot be matched that way.
    let tree = element_rooted_a()?;
    for binding in EVERY_BINDING {
        let error = firings_on(binding, "(.)//b", &tree).expect_err("`//(.)//b`");
        assert_eq!(
            evaluation_error_code(&error),
            Some(XPathErrorCode::Xpdy0050),
            "{binding:?}"
        );
        assert_eq!(
            firings_on(binding, ".//b", &tree)?,
            ["/a[1]/b[1]", "/a[1]/c[1]/b[1]"]
        );
    }
    Ok(())
}

#[test]
fn a_context_starting_with_two_dots_is_matched_from_every_node() -> TestResult {
    // `..` is a step to the parent, read from every node as any relative step is: it matches
    // every node with a child, as the definition says. It used to be kept as written, from the
    // root, which has no parent.
    for binding in EVERY_BINDING {
        assert_eq!(
            firings(binding, "..", NESTED)?,
            ["/", "/a[1]", "/a[1]/c[1]"],
            "{binding:?}"
        );
        assert_eq!(
            firings(binding, "../b", NESTED)?,
            ["/a[1]/b[1]", "/a[1]/c[1]/b[1]"],
            "{binding:?}"
        );
    }
    // So it needs a tree rooted at a document node, as `//..` does.
    let tree = element_rooted_a()?;
    for binding in EVERY_BINDING {
        for context in ["..", "../b"] {
            let error = firings_on(binding, context, &tree).expect_err("`//..`");
            assert_eq!(
                evaluation_error_code(&error),
                Some(XPathErrorCode::Xpdy0050),
                "{context} under {binding:?}"
            );
        }
    }
    // And so does a set operation whose `.` operand is the root, read from every node.
    for binding in LATER_BINDINGS {
        for context in [". except b", ". union b", ". intersect self::node()"] {
            let error = firings_on(binding, context, &tree).expect_err("from every node");
            assert_eq!(
                evaluation_error_code(&error),
                Some(XPathErrorCode::Xpdy0050),
                "{context} under {binding:?}"
            );
        }
    }
    Ok(())
}

// --- static errors before the rewriting -------------------------------------------------------

#[test]
fn a_static_error_in_a_part_the_rewriting_leaves_out_is_reported() -> TestResult {
    // `I except D` with a rooted `I` and a `D` that goes down is `I`, and `D` is not evaluated;
    // but the context is checked as written first, `D` included.
    for binding in LATER_BINDINGS {
        for context in [
            "//b except d[$undeclared]",
            "//b except d[$undeclared] union c",
        ] {
            let error = firings(binding, context, NESTED).expect_err("`$undeclared`");
            assert_eq!(
                compile_error_code(&error),
                Some(XPathErrorCode::Xpst0008),
                "{context} under {binding:?}"
            );
            assert!(error.to_string().contains("a rule context sees"), "{error}");
        }
        for context in [
            "//b except d[no-such-function()]",
            "//b except d[nope:x]",
            "//b except d[1 +]",
        ] {
            assert!(
                compile_error_code(&firings(binding, context, NESTED).expect_err("static"))
                    .is_some(),
                "{context} under {binding:?}"
            );
        }
    }
    for binding in [Some("xpath2"), Some("xpath3"), Some("xpath31")] {
        let error = firings(binding, "//b except d[current()]", NESTED).expect_err("no current()");
        assert_eq!(
            compile_error_code(&error),
            Some(XPathErrorCode::Xpst0017),
            "{binding:?}"
        );
    }
    // A pattern's `let` named in the dropped operand only is still taken to be named: it is
    // evaluated before the rules are matched, and its error fails the validation.
    for binding in [
        Some("xslt2"),
        Some("xslt3"),
        Some("xpath2"),
        Some("xpath31"),
    ] {
        let rules = r#"<let name="bad" value="xs:integer('x')"/>
             <rule context="//nosuch except b[$bad]"><report test="true()">m</report></rule>"#;
        let compiled = Schematron::compile(&schema(binding, rules), None)?;
        let error = compiled
            .validate(NESTED)
            .expect_err("the `let` is evaluated");
        assert_eq!(
            evaluation_error_code(&error),
            Some(XPathErrorCode::Forg0001),
            "{binding:?}"
        );
    }
    Ok(())
}

// --- nesting ------------------------------------------------------------------------------------

#[test]
fn a_context_nested_as_deep_as_the_parser_allows_compiles() -> TestResult {
    // The XPath parser takes 64 levels of nesting; the rewriting takes none of them away, so a
    // context nested 63 deep in parentheses inside a set operation still compiles and matches.
    // The parser descends those levels on the native stack, which in an unoptimized build takes
    // more than a thread's default 2 MiB, so this runs with more.
    on_a_stack_of(64 * 1024 * 1024, || {
        let deep = format!("{}a{}", "(".repeat(63), ")".repeat(63));
        for binding in LATER_BINDINGS {
            for context in [format!("a intersect {deep}"), format!("{deep} intersect a")] {
                assert_eq!(
                    firings(binding, &context, "<r><a/><x><a/></x></r>")?,
                    ["/r[1]/a[1]", "/r[1]/x[1]/a[1]"],
                    "{binding:?}"
                );
            }
        }
        // One level more is a syntax error as written.
        let deeper = format!("a intersect {}a{}", "(".repeat(64), ")".repeat(64));
        for binding in LATER_BINDINGS {
            let error = firings(binding, &deeper, NESTED).expect_err("65 levels");
            assert_eq!(
                compile_error_code(&error),
                Some(XPathErrorCode::Xpst0003),
                "{binding:?}"
            );
        }
        Ok(())
    })
}

/// Runs `body` on a thread with a 2 MiB stack, which is what a thread a library is handed has
/// unless the program asks for more, and fails if the body fails or the thread does not finish.
fn on_a_small_stack(body: impl FnOnce() -> TestResult + Send + 'static) -> TestResult {
    on_a_stack_of(2 * 1024 * 1024, body)
}

/// Runs `body` on a thread with a stack of `size` bytes, and fails if the body fails or the
/// thread does not finish.
fn on_a_stack_of(size: usize, body: impl FnOnce() -> TestResult + Send + 'static) -> TestResult {
    let handle = std::thread::Builder::new()
        .stack_size(size)
        .spawn(move || body().map_err(|error| error.to_string()))?;
    match handle.join() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(error.into()),
        Err(_) => Err("the thread panicked".into()),
    }
}

#[test]
fn a_deep_or_wide_context_needs_no_deep_stack() -> TestResult {
    // A context is compiled, matched, copied, printed and freed without following its syntax
    // tree's nesting on the native stack, however deep or wide it is: here on a 2 MiB stack.
    on_a_small_stack(|| {
        let path = |steps: usize| vec!["item"; steps].join("/");
        let items: String = (0..20).map(|n| format!(r#"<item key="k{n}"/>"#)).collect();
        let document = format!("<list>{items}</list>");
        for (binding, context) in [
            (Some("xslt2"), format!("a intersect {}", path(22_000))),
            (Some("xslt2"), format!("a union {}", path(22_000))),
            (None, format!("a | {}", path(22_000))),
            (Some("xslt3"), format!("a | {}", path(22_000))),
            (Some("xpath31"), format!("{} except b", path(22_000))),
        ] {
            let compiled = Schematron::compile(&schema(binding, &rule(&context)), None)?;
            let copy = compiled.clone();
            assert!(format!("{copy:?}").len() > 100);
            assert!(
                fired_locations(&copy.validate(&document)?).is_empty(),
                "{binding:?}"
            );
            drop(compiled);
        }
        // A predicate evaluated on each node a set operation selects from every node, and one
        // evaluated on the document's own `item`s.
        let predicate = (0..4_000)
            .map(|n| format!("@key = 'x{n}'"))
            .collect::<Vec<_>>()
            .join(" or ");
        for context in [
            format!("a intersect item[{predicate}]"),
            format!("item[{predicate}]"),
            format!("item[{}]", predicate.replace(" or ", " and ")),
        ] {
            let compiled = Schematron::compile(&schema(Some("xslt3"), &rule(&context)), None)?;
            assert!(fired_locations(&compiled.validate(&document)?).is_empty());
        }
        // A wide union whose one evaluation raises an error, so that it is taken apart.
        let mut alternatives: Vec<String> = (0..10_000).map(|n| format!("a{n}")).collect();
        alternatives.push("item[xs:integer(@key) > 0]".to_owned());
        let context = alternatives.join(" | ");
        let compiled = Schematron::compile(&schema(Some("xslt2"), &rule(&context)), None)?;
        assert!(fired_locations(&compiled.validate(&document)?).is_empty());
        let reported = Schematron::compile(&schema(Some("xpath2"), &rule(&context)), None)?;
        let error = reported
            .validate(&document)
            .expect_err("`xs:integer('k0')`");
        assert_eq!(
            evaluation_error_code(&error),
            Some(XPathErrorCode::Forg0001)
        );
        Ok(())
    })
}

// --- what compiling a context costs -------------------------------------------------------------

#[test]
fn compiling_a_context_costs_what_its_size_does() -> TestResult {
    // A part of a context is compiled against the namespaces it writes, not every namespace of
    // the schema, and a scope is shared, not copied, per pattern and per alternative: 3,000
    // namespaces and a context of 3,000 alternatives compile in a fraction of a second, where
    // copying the namespaces per alternative took minutes in a debug build.
    let count = 3_000;
    let namespaces: String = (0..count)
        .map(|n| format!(r#"<ns prefix="p{n}" uri="urn:x:{n}"/>"#))
        .collect();
    let context: Vec<String> = (0..count).map(|n| format!("p{n}:a")).collect();
    let context = context.join(" | ");
    let lets: String = (0..count)
        .map(|n| format!(r#"<let name="g{n}" value="{n}"/>"#))
        .collect();
    let patterns: String = (0..count)
        .map(|n| format!(r#"<pattern><rule context="item[@n = {n}]"><report test="true()">m</report></rule></pattern>"#))
        .collect();
    for text in [
        format!(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">{namespaces}<pattern>{}</pattern></schema>"#,
            rule(&context)
        ),
        format!(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt2">{lets}{patterns}</schema>"#
        ),
    ] {
        let started = Instant::now();
        Schematron::compile(&text, None)?;
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(30),
            "compiling took {elapsed:?}"
        );
    }
    let wide: Vec<String> = (0..8_000).map(|n| format!("p{n}:a")).collect();
    let started = Instant::now();
    let selecting = context_selecting_expression(&wide.join(" | "));
    let elapsed = started.elapsed();
    assert!(selecting.starts_with("//p0:a | //p1:a | "));
    assert!(
        elapsed < Duration::from_secs(30),
        "rewriting took {elapsed:?}"
    );
    Ok(())
}

#[test]
fn a_context_that_cannot_hold_a_node_is_split_at_every_bar_as_before() -> TestResult {
    // Read as 0.1.2 read it: `a | b = 1` is `//a | //b = 1`, which compares every `b` of the
    // document with 1 — so it fails where the one `b` holds no number, and holds where the first
    // `b` of the document is 1, as it always did.
    let error_bindings = [Some("xpath2"), Some("xpath3"), Some("xpath31")];
    let document = "<r><x><b>t</b></x></r>";
    for context in ["a | b = 1", "b | a = 1", "a | b + 1"] {
        for binding in XPATH_1_0_BINDINGS
            .into_iter()
            .chain([Some("xslt2"), Some("xslt3")])
        {
            assert_eq!(
                firings(binding, context, document)?,
                Vec::<String>::new(),
                "{context} under {binding:?}"
            );
        }
        for binding in error_bindings {
            let error = firings(binding, context, document)
                .err()
                .ok_or_else(|| format!("{context} under {binding:?} raised nothing"))?;
            assert_eq!(
                evaluation_error_code(&error),
                Some(XPathErrorCode::Forg0001),
                "{context} under {binding:?}: {error}"
            );
        }
    }
    for context in ["a | b = 1", "b | a = 1"] {
        for binding in EVERY_BINDING {
            assert_eq!(
                firings(binding, context, "<r><b>1</b><x><b>t</b></x></r>")?,
                Vec::<String>::new(),
                "{context} under {binding:?}"
            );
        }
    }
    let context = "a | b[error()] = 1";
    for binding in XPATH_1_0_BINDINGS.into_iter().chain(error_bindings) {
        let error = firings(binding, context, document)
            .err()
            .ok_or_else(|| format!("{context} under {binding:?} raised nothing"))?;
        assert_eq!(
            evaluation_error_code(&error),
            Some(XPathErrorCode::Foer0000),
            "{context} under {binding:?}: {error}"
        );
    }
    for binding in [Some("xslt2"), Some("xslt3")] {
        assert_eq!(firings(binding, context, document)?, Vec::<String>::new());
    }
    Ok(())
}

#[test]
fn a_leading_dot_is_the_root_wherever_the_syntax_tree_puts_it() -> TestResult {
    let document = r#"<a k="x"><b/><c><b/><d/></c></a>"#;
    let tree = element_rooted_a()?;
    // `./b => head()` is `head(./b)`, whose `.` is the root: evaluated once, as written.
    for binding in [Some("xslt3"), Some("xpath31")] {
        assert_eq!(firings_on(binding, "./b => head()", &tree)?, ["/a[1]/b[1]"]);
        assert_eq!(
            firings(binding, "./b => head()", document)?,
            Vec::<String>::new()
        );
    }
    for binding in LATER_BINDINGS {
        // `. treat as node()+ union b` is `. union b`: the root and every `b`.
        let union = firings(binding, ". union b", document)?;
        assert_eq!(union, ["/", "/a[1]/b[1]", "/a[1]/c[1]/b[1]"], "{binding:?}");
        assert_eq!(
            firings(binding, ". treat as node()+ union b", document)?,
            union,
            "{binding:?}"
        );
        assert_eq!(
            firings(binding, ". treat as node()+ except b", document)?,
            ["/"],
            "{binding:?}"
        );
        // `./b, c` takes its `b` from the root and its `c` from every node, as `./b | c` does:
        // on a tree whose root is not a document node it fails with `XPDY0050`, as any context
        // read from every node does.
        assert_eq!(
            firings(binding, "./b, c", document)?,
            ["/a[1]/c[1]"],
            "{binding:?}"
        );
        let error = firings_on(binding, "./b, c", &tree)
            .err()
            .ok_or_else(|| format!("./b, c under {binding:?} raised nothing"))?;
        assert_eq!(
            evaluation_error_code(&error),
            Some(XPathErrorCode::Xpdy0050),
            "{binding:?}"
        );
    }
    // `id('i')` is evaluated as written on any tree: on one whose root is not a document node
    // it raises `FODC0001`, which means no match under `xslt2` and `xslt3`.
    for binding in EVERY_BINDING {
        let found = firings_on(binding, "id('i')", &tree);
        if matches!(binding, Some("xslt2" | "xslt3")) {
            assert_eq!(found?, Vec::<String>::new(), "{binding:?}");
        } else {
            let error = found
                .err()
                .ok_or_else(|| format!("id('i') under {binding:?} raised nothing"))?;
            let name = match &error {
                SchematronError::Evaluation(source) => source.name().local_name().to_owned(),
                other => format!("{other}"),
            };
            assert_eq!(name, "FODC0001", "{binding:?}: {error}");
        }
    }
    Ok(())
}

#[test]
fn compiling_a_context_costs_what_its_size_does_with_many_namespaces() -> TestResult {
    // No part of a context is compiled against more of the schema's namespaces than its names
    // need, so 6,000 namespaces and a context of 6,000 operands, each with its own prefix,
    // compile in seconds in a debug build; copying the namespaces per operand took minutes.
    let count = 6_000;
    let namespaces: String = (0..count)
        .map(|n| format!(r#"<ns prefix="p{n}" uri="urn:x:{n}"/>"#))
        .collect();
    let joined = |separator: &str, operand: &dyn Fn(usize) -> String| {
        (0..count).map(operand).collect::<Vec<_>>().join(separator)
    };
    let schema_with = |binding: &str, context: &str| {
        format!(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{binding}>{namespaces}<pattern>{}</pattern></schema>"#,
            rule(context)
        )
    };
    let axis_union = joined(" union ", &|n| format!("child::p{n}:a"));
    let axis_bars = joined(" | ", &|n| format!("child::p{n}:a"));
    let qnames = format!(
        "(p0:QName | p1:QName) | {}",
        (2..count)
            .map(|n| format!("p{n}:QName"))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    let failing = format!(
        "{} | item[xs:integer(@key) > 0]",
        joined(" | ", &|n| format!("child::p{n}:a"))
    );
    for (shape, text, document) in [
        ("union of steps", schema_with("", &axis_bars), None),
        (
            "union of steps, xslt2",
            schema_with(r#" queryBinding="xslt2""#, &axis_union),
            None,
        ),
        ("QName alternatives", schema_with("", &qnames), None),
        (
            "alternatives matched apart, xslt2",
            schema_with(r#" queryBinding="xslt2""#, &failing),
            Some(r#"<list><item key="x"/></list>"#),
        ),
    ] {
        let started = Instant::now();
        let compiled = Schematron::compile(&text, None)?;
        if let Some(document) = document {
            compiled.validate(document)?;
        }
        let elapsed = started.elapsed();
        eprintln!("{shape}: {elapsed:?}");
        assert!(
            elapsed < Duration::from_secs(30),
            "{shape}: compiling took {elapsed:?}"
        );
    }
    // The public rewriting, with no schema to bind the prefixes.
    let wide = 8_000;
    for context in [
        format!(
            "(p0:QName | p1:QName) | {}",
            (2..wide)
                .map(|n| format!("p{n}:QName"))
                .collect::<Vec<_>>()
                .join(" | ")
        ),
        (0..wide)
            .map(|n| {
                if n % 2 == 0 {
                    format!("p{n}:a")
                } else {
                    format!("child::q{n}:b")
                }
            })
            .collect::<Vec<_>>()
            .join(" | "),
    ] {
        let started = Instant::now();
        let selecting = context_selecting_expression(&context);
        let elapsed = started.elapsed();
        eprintln!("public rewriting: {elapsed:?}");
        assert!(selecting.contains("| //p2"), "{}", &selecting[..80]);
        assert!(
            elapsed < Duration::from_secs(30),
            "rewriting took {elapsed:?}"
        );
    }
    // A pattern whose context names one of the schema's `let`s many times, beside many `let`s
    // of its own: whether the pattern's `let`s are needed for matching is found in linear time.
    // The XPath parser follows the chain of `or`s on the native stack, so this runs on a large
    // one.
    on_a_stack_of(1024 * 1024 * 1024, || {
        let lets = 24_000;
        let text = format!(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"><let name="g" value="1"/><pattern>{}{}</pattern></schema>"#,
            (0..lets)
                .map(|n| format!(r#"<let name="v{n}" value="{n}"/>"#))
                .collect::<String>(),
            rule(&format!(
                "item[{}]",
                (0..lets)
                    .map(|_| "@n = $g")
                    .collect::<Vec<_>>()
                    .join(" or ")
            ))
        );
        let started = Instant::now();
        Schematron::compile(&text, None)?;
        let elapsed = started.elapsed();
        eprintln!("lets named many times: {elapsed:?}");
        assert!(
            elapsed < Duration::from_secs(30),
            "compiling took {elapsed:?}"
        );
        Ok(())
    })
}
