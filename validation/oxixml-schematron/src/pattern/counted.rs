//! Counted guards on what compiling rule contexts costs: the namespace bindings held by the static
//! contexts made for them, and the bytes of text compiled for them, counted for schemas of two
//! sizes. Each count must grow in proportion to the size of the schema, whatever shape its
//! namespace declarations take: one prefix to each namespace, many prefixes to one namespace, to
//! the function or the XML Schema namespace, or to no namespace at all.

use std::cell::Cell;
use std::error::Error;
use std::sync::Arc;
use std::thread;

use oxixml_xpath::{FN_NAMESPACE, StaticContext, XPathVersion, XSD_NAMESPACE};

use super::{
    AsWrittenContext, ContextRules, RuleContextScope, SchemaScope, compile_rule_context, current,
};

type TestResult = Result<(), Box<dyn Error>>;

thread_local! {
    static COPIED: Cell<usize> = const { Cell::new(0) };
    static COMPILED: Cell<usize> = const { Cell::new(0) };
}

/// Counts `bindings` namespace bindings held by a static context made to compile a rule context or
/// a part of one.
pub(super) fn copied(bindings: usize) {
    COPIED.with(|count| count.set(count.get() + bindings));
}

/// Counts `bytes` of text compiled for a rule context or a part of one.
pub(super) fn compiled(bytes: usize) {
    COMPILED.with(|count| count.set(count.get() + bytes));
}

/// The counts so far on this thread, which start again from zero.
fn take() -> Counts {
    Counts {
        copied: COPIED.with(|count| count.replace(0)),
        compiled: COMPILED.with(|count| count.replace(0)),
    }
}

/// What compiling the rule contexts of one schema cost.
#[derive(Debug, Clone, Copy)]
struct Counts {
    copied: usize,
    compiled: usize,
}

/// A schema's rule contexts: the namespaces the schema binds, its contexts, and its binding.
struct Shape {
    namespaces: Vec<(String, String)>,
    contexts: Vec<String>,
    rules: ContextRules,
    version: XPathVersion,
}

/// The default binding, `xslt`, which compiles to XPath 1.0.
fn by_default() -> (ContextRules, XPathVersion) {
    (
        ContextRules::Xslt1("`xslt`".to_owned()),
        XPathVersion::XPath10,
    )
}

/// `count` prefixes, `p0` to `p(count - 1)`, bound to `uri`.
fn prefixes_of(uri: &str, count: usize) -> Vec<(String, String)> {
    (0..count)
        .map(|index| (format!("p{index}"), uri.to_owned()))
        .collect()
}

/// `count` prefixes, `p0` to `p(count - 1)`, each bound to a namespace of its own.
fn distinct(count: usize) -> Vec<(String, String)> {
    (0..count)
        .map(|index| (format!("p{index}"), format!("urn:x:{index}")))
        .collect()
}

/// One context: the alternatives `alternative(0)` to `alternative(count - 1)` joined by
/// `operator`.
fn joined(count: usize, operator: &str, alternative: impl Fn(usize) -> String) -> Vec<String> {
    vec![
        (0..count)
            .map(alternative)
            .collect::<Vec<_>>()
            .join(operator),
    ]
}

/// What compiling the contexts of `shape` costs, on a thread of its own with a stack large enough
/// for the XPath parser's recursion on long chains of operators in an unoptimized build.
fn cost(shape: Shape) -> Result<Counts, String> {
    let worker = thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let bare = if shape.rules.offers_current() {
                current::with_current(StaticContext::new())
            } else {
                StaticContext::new()
            };
            let schema = shape
                .namespaces
                .iter()
                .fold(bare.clone(), |context, (prefix, uri)| {
                    context.with_namespace(prefix.as_str(), uri.as_str())
                });
            let scope = RuleContextScope::new(Arc::new(SchemaScope::new(&schema, bare, [])), []);
            let mut as_written = AsWrittenContext::new(schema);
            take();
            for context in &shape.contexts {
                compile_rule_context(
                    context,
                    &scope,
                    &mut as_written,
                    shape.version,
                    &shape.rules,
                )
                .map_err(|error| format!("{context}: {error}"))?;
            }
            Ok(take())
        })
        .map_err(|error| error.to_string())?;
    worker
        .join()
        .map_err(|_| "compiling the contexts panicked".to_owned())?
}

/// Checks that each count for `shape(large)` is at most five quarters of `large / small` times
/// the count for `shape(small)` — where a count that grew with the square of the size would be
/// `large / small` times that again.
fn grows_in_proportion(name: &str, shape: impl Fn(usize) -> Shape) -> TestResult {
    let (small, large) = (200, 800);
    let at_small = cost(shape(small))?;
    let at_large = cost(shape(large))?;
    let factor = large / small;
    for (what, before, after) in [
        ("bindings copied", at_small.copied, at_large.copied),
        ("bytes compiled", at_small.compiled, at_large.compiled),
    ] {
        assert!(
            after * 4 <= before * factor * 5,
            "{name}: {what} grew from {before} to {after} for {factor} times the size"
        );
    }
    Ok(())
}

#[test]
fn compiling_contexts_costs_in_proportion_to_the_schema_when_prefixes_share_a_namespace()
-> TestResult {
    let (by_default, version_1) = by_default();
    // n prefixes of one namespace, one context of n alternatives that each write one of them.
    grows_in_proportion("same-alt", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: joined(count, " | ", |index| format!("p{index}:a")),
        rules: by_default.clone(),
        version: version_1,
    })?;
    grows_in_proportion("same-union", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: joined(count, " union ", |index| format!("p{index}:a")),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })?;
    // n rules, each writing one of the prefixes.
    grows_in_proportion("same-rules", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: (0..count).map(|index| format!("p{index}:a")).collect(),
        rules: by_default.clone(),
        version: version_1,
    })?;
    // n prefixes of the function namespace, called through one each, or none.
    grows_in_proportion("fn-alt", |count| Shape {
        namespaces: prefixes_of(FN_NAMESPACE, count),
        contexts: joined(count, " | ", |index| format!("a{index}[p{index}:true()]")),
        rules: by_default.clone(),
        version: version_1,
    })?;
    grows_in_proportion("fn-plain-alt", |count| Shape {
        namespaces: prefixes_of(FN_NAMESPACE, count),
        contexts: joined(count, " | ", |index| format!("a{index}[true()]")),
        rules: by_default.clone(),
        version: version_1,
    })?;
    // n prefixes of the XML Schema namespace, a type written with `xs` or with one of them.
    grows_in_proportion("xs-alt", |count| Shape {
        namespaces: prefixes_of(XSD_NAMESPACE, count),
        contexts: joined(count, " | ", |index| {
            format!("a{index}[@k castable as xs:integer]")
        }),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })?;
    grows_in_proportion("xs-prefix-alt", |count| Shape {
        namespaces: prefixes_of(XSD_NAMESPACE, count),
        contexts: joined(count, " | ", |index| {
            format!("a{index}[@k castable as p{index}:integer]")
        }),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })?;
    // n prefixes of one namespace, n alternatives evaluated from every node.
    grows_in_proportion("same-everynode", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: joined(count, " | ", |index| format!("(p{index}:a => head())")),
        rules: ContextRules::Xslt3,
        version: XPathVersion::XPath30,
    })
}

#[test]
fn compiling_contexts_costs_in_proportion_to_the_schema_for_pieces_and_the_empty_namespace()
-> TestResult {
    let (by_default, version_1) = by_default();
    // Parenthesized alternatives that call `current()`, which are taken apart into steps.
    grows_in_proportion("parencur", |count| Shape {
        namespaces: distinct(count),
        contexts: joined(count, " | ", |index| {
            format!("(//p{index}:a[. is current()])")
        }),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })?;
    grows_in_proportion("parencur-rules", |count| Shape {
        namespaces: distinct(count),
        contexts: (0..count)
            .map(|index| format!("(//p{index}:a[. is current()])"))
            .collect(),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })?;
    // A prefix bound to no namespace, written in a wildcard.
    grows_in_proportion("empty-uri", |count| {
        let mut namespaces = distinct(count);
        namespaces.push(("e".to_owned(), String::new()));
        Shape {
            namespaces,
            contexts: joined(count, " | ", |index| format!("e:*[@k{index}]")),
            rules: by_default.clone(),
            version: version_1,
        }
    })?;
    // The same pieces with the prefixes all bound to one namespace.
    grows_in_proportion("parencur-same", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: joined(count, " | ", |index| {
            format!("(//p{index}:a[. is current()])")
        }),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })?;
    // Paths that call `current()`, taken apart into steps that write several of the prefixes.
    grows_in_proportion("path-current-same", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: joined(count, " | ", |index| {
            format!(
                "p{index}:a/p{}:b/p{}:c[. is current()]",
                (index + 1) % count,
                (index + 2) % count
            )
        }),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })
}

#[test]
fn compiling_contexts_costs_in_proportion_to_the_schema_when_one_alternative_writes_many_prefixes()
-> TestResult {
    let (by_default, version_1) = by_default();
    // One path whose steps write n prefixes of one namespace.
    grows_in_proportion("same-path", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: vec![
            (0..count)
                .map(|index| format!("p{index}:a"))
                .collect::<Vec<_>>()
                .join("/"),
        ],
        rules: by_default.clone(),
        version: version_1,
    })?;
    // One predicate that calls a function through n prefixes of its namespace.
    grows_in_proportion("fn-and", |count| Shape {
        namespaces: prefixes_of(FN_NAMESPACE, count),
        contexts: vec![format!(
            "a[{}]",
            (0..count)
                .map(|index| format!("p{index}:true()"))
                .collect::<Vec<_>>()
                .join(" and ")
        )],
        rules: by_default.clone(),
        version: version_1,
    })?;
    // n alternatives, each writing three prefixes of one namespace.
    grows_in_proportion("same-window", |count| Shape {
        namespaces: prefixes_of("urn:same", count),
        contexts: joined(count, " | ", |index| {
            format!(
                "p{index}:a/p{}:b/p{}:c",
                (index + 1) % count,
                (index + 2) % count
            )
        }),
        rules: by_default.clone(),
        version: version_1,
    })?;
    // One predicate that casts through n prefixes of the XML Schema namespace, whose names the
    // context that shows the others cannot show.
    grows_in_proportion("xs-and", |count| Shape {
        namespaces: prefixes_of(XSD_NAMESPACE, count),
        contexts: vec![format!(
            "a[{}]",
            (0..count)
                .map(|index| format!("@k castable as p{index}:integer"))
                .collect::<Vec<_>>()
                .join(" and ")
        )],
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })?;
    // n alternatives, each referring to a function and calling two through prefixes of its
    // namespace.
    grows_in_proportion("fn-ref-window", |count| Shape {
        namespaces: prefixes_of(FN_NAMESPACE, count),
        contexts: joined(count, " | ", |index| {
            format!(
                "a{index}[exists(p{index}:true#0)][p{}:true()][p{}:false()]",
                (index + 1) % count,
                (index + 2) % count
            )
        }),
        rules: ContextRules::Xslt3,
        version: XPathVersion::XPath30,
    })
}

#[test]
fn compiling_contexts_costs_in_proportion_to_the_schema_when_alternatives_write_twenty_prefixes()
-> TestResult {
    // n prefixes of the function namespace, n alternatives each calling through twenty of them.
    grows_in_proportion("fn-k20", |count| Shape {
        namespaces: prefixes_of(FN_NAMESPACE, count),
        contexts: joined(count, " | ", |index| {
            let calls: Vec<String> = (0..20)
                .map(|step| format!("p{}:true()", (index + step) % count))
                .collect();
            format!("a{index}[{}]", calls.join(" and "))
        }),
        rules: by_default().0,
        version: by_default().1,
    })?;
    // n prefixes of the XML Schema namespace, n alternatives each casting through twenty of
    // them, which only the parser's reports can tell apart.
    grows_in_proportion("xs-k20", |count| Shape {
        namespaces: prefixes_of(XSD_NAMESPACE, count),
        contexts: joined(count, " | ", |index| {
            let casts: Vec<String> = (0..20)
                .map(|step| format!("@k castable as p{}:integer", (index + step) % count))
                .collect();
            format!("a{index}[{}]", casts.join(" and "))
        }),
        rules: ContextRules::Xslt2,
        version: XPathVersion::XPath20,
    })
}

#[test]
fn the_parser_names_the_prefix_it_reports_unbound() -> TestResult {
    // A part learns which of the prefixes sharing a namespace its text writes from the XPath
    // parser's report of a prefix it cannot resolve; the report names it.
    let schema = StaticContext::new()
        .with_namespace("p", "urn:same")
        .with_namespace("q", "urn:same");
    let scope = SchemaScope::new(&schema, StaticContext::new(), []);
    for (text, prefix) in [
        ("child::q:a", "q"),
        ("a[p:b]", "p"),
        ("q:*", "q"),
        ("a[@k castable as xs:integer][q:b]", "q"),
    ] {
        let error = oxixml_xpath::XPath::compile(text, XPathVersion::XPath20, StaticContext::new())
            .err()
            .ok_or(text)?;
        assert_eq!(
            scope.reported(&error),
            Some((prefix, "urn:same")),
            "{text}: {}",
            error.message()
        );
    }
    Ok(())
}
