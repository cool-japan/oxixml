//! A generated differential test: rule contexts made of every operand of a small vocabulary,
//! alone and in pairs joined by each operator, matched under each kind of binding on several
//! documents and checked against the definition of a match wherever the definition is how the
//! context is read.

use std::collections::HashMap;
use std::error::Error;
use std::sync::Arc;

use oxixml_infoset::{NodeRef, Tree, XdmNode, descendant_or_self};
use oxixml_xpath::{DynamicContext, Focus, StaticContext, XPath, XPathVersion};

use super::{
    AsWrittenContext, ContextRules, RuleContextScope, SchemaScope, compile_rule_context, current,
};
use crate::location::location_path;

type TestResult = Result<(), Box<dyn Error>>;

/// One operand of the vocabulary.
struct Operand {
    text: &'static str,
    /// Whether the context is read by the definition when this operand starts an alternative: not
    /// for a leading `.`, which is the root there, as it always has been.
    by_definition: bool,
}

const fn operand(text: &'static str) -> Operand {
    Operand {
        text,
        by_definition: true,
    }
}

const OPERANDS: [Operand; 16] = [
    operand("a"),
    operand("*"),
    operand("x/a"),
    operand("//b"),
    operand("@x"),
    operand("../b"),
    operand("$v"),
    operand("id('k')/b"),
    // Parenthesized: a union, `.` as the node evaluated for, a filter.
    operand("(a | b)"),
    operand("(/r | b)"),
    operand("(.)/b"),
    operand("(. | b)"),
    operand("(a | b)[1]"),
    // An expression whose value cannot hold a node.
    operand("a = b"),
    // A leading `.`, which is the root.
    Operand {
        text: ".",
        by_definition: false,
    },
    Operand {
        text: "./a",
        by_definition: false,
    },
];

const DOCUMENTS: [&str; 2] = [
    r#"<r xml:id="r"><a x="1"/><b x="2"><a/></b><x><a x="3"/><b/><x><a/></x></x><c xml:id="k"><b x="4"/><a/></c></r>"#,
    r#"<r><!--c--><x><x><a/><b/></x></x><?p q?><b><b x="1"/></b>t<c xml:id="k"><b/></c></r>"#,
];

/// What the contexts of a pattern of a schema with no namespaces and one `let`, `$v`, see under
/// `rules`: the pattern's scope, and the static context they compile against as written.
fn scope(rules: &ContextRules) -> (RuleContextScope, AsWrittenContext) {
    let bare = if rules.offers_current() {
        current::with_current(StaticContext::new())
    } else {
        StaticContext::new()
    };
    let schema = SchemaScope::new(&bare, bare.clone(), ["v".to_owned()]);
    (
        RuleContextScope::new(Arc::new(schema), []),
        AsWrittenContext::new(bare),
    )
}

/// The root of `tree` in focus, with `$v` bound to `//*[@x]`.
fn base(tree: &Tree) -> Result<DynamicContext, Box<dyn Error>> {
    let static_context = Arc::new(StaticContext::new().with_undeclared_variables());
    let context = current::focus_on(&static_context, XPathVersion::XPath30, &tree.root());
    let value = XPath::compile("//*[@x]", XPathVersion::XPath30, StaticContext::new())?
        .evaluate_value_in(&context)?;
    Ok(context.with_variable("v", value))
}

/// The location paths of `nodes`, sorted, without repeats.
fn paths(mut nodes: Vec<NodeRef>) -> Vec<String> {
    nodes.sort();
    nodes.dedup();
    nodes.iter().map(location_path).collect()
}

/// What `context`, which calls no `current()`, matches on `tree` by the definition: what
/// `root(.)//(EE)` selects, the same from every node of a tree rooted at a document node — and,
/// under XPath 1.0, which cannot write that, the union over every node *X* of the tree of what
/// *EE* selects from *X*, as `//` would evaluate it.
fn by_definition(
    context: &str,
    tree: &Tree,
    base: &DynamicContext,
    version: XPathVersion,
) -> Result<Vec<String>, Box<dyn Error>> {
    let static_context = StaticContext::new().with_undeclared_variables();
    if version == XPathVersion::XPath10 {
        let expression = XPath::compile(context, version, static_context)?;
        let nodes = descendant_or_self(&tree.root());
        let size = nodes.len();
        let mut selected = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            let focused = base
                .clone()
                .with_focus(Focus::new(node.clone(), index + 1, size));
            selected.extend(expression.evaluate_to_nodes_in(&focused)?);
        }
        return Ok(paths(selected));
    }
    let expression = XPath::compile(&format!("root(.)//({context})"), version, static_context)?;
    Ok(paths(expression.evaluate_to_nodes_in(base)?))
}

#[test]
fn every_generated_context_is_matched_as_its_reading_says() -> TestResult {
    // A binding of each XPath version and each way of reading an error.
    let bindings = [
        (ContextRules::XPath, XPathVersion::XPath10),
        (ContextRules::Xslt2, XPathVersion::XPath20),
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::XPath, XPathVersion::XPath31),
    ];
    let mut compared = 0usize;
    let mut contexts = 0usize;
    for document in DOCUMENTS {
        let tree = Tree::parse_str(document)?;
        let base = base(&tree)?;
        for (rules, version) in &bindings {
            // Every operand alone, and every pair joined by each operator the version has —
            // under XPath 1.0 `|` only, `union` being read as before there.
            let operators: &[&str] = if *version == XPathVersion::XPath10 {
                &["|"]
            } else {
                &["|", "union", "intersect", "except"]
            };
            let mut cases: Vec<(String, bool)> = OPERANDS
                .iter()
                .map(|operand| (operand.text.to_owned(), operand.by_definition))
                .collect();
            for left in &OPERANDS {
                for operator in operators {
                    for right in &OPERANDS {
                        cases.push((
                            format!("{} {operator} {}", left.text, right.text),
                            left.by_definition && right.by_definition,
                        ));
                    }
                }
            }
            for (context, read_by_definition) in cases {
                let (scope, mut as_written) = scope(rules);
                let compiled =
                    compile_rule_context(&context, &scope, &mut as_written, *version, rules);
                let lenient = StaticContext::new().with_undeclared_variables();
                if XPath::compile(&context, *version, lenient).is_err() {
                    // No expression, such as `a = b | a = b`: no context either.
                    assert!(compiled.is_err(), "{context} under {rules:?} {version:?}");
                    continue;
                }
                let compiled = compiled
                    .map_err(|error| format!("{context} under {rules:?} {version:?}: {error}"))?;
                let matched = paths(
                    compiled
                        .matched_nodes(&tree.root(), &base, &HashMap::new())
                        .map_err(|error| format!("{context} under {rules:?}: {error}"))?,
                );
                contexts += 1;
                if !read_by_definition {
                    continue;
                }
                assert_eq!(
                    matched,
                    by_definition(&context, &tree, &base, *version)?,
                    "{context} under {rules:?} {version:?} on {document}"
                );
                compared += 1;
            }
        }
    }
    assert!(contexts >= 6_000, "only {contexts} contexts matched");
    assert!(
        compared >= 4_500,
        "only {compared} contexts compared with the definition"
    );
    Ok(())
}

/// The namespaces a schema binds, as its `<ns>` elements would: the empty prefix stands for the
/// default element namespace. Among them, prefixes every XPath expression has, bound to other
/// namespaces.
const SCHEMAS: [&[(&str, &str)]; 5] = [
    &[],
    &[("p", "urn:p")],
    &[("p", "urn:p"), ("q", "urn:q"), ("", "urn:p")],
    &[("p", "urn:p"), ("q", "urn:p"), ("", "urn:d")],
    &[
        ("math", "urn:p"),
        ("err", "urn:q"),
        ("p", "urn:q"),
        ("xsi", "urn:p"),
    ],
];

/// Documents without namespaces, with a default namespace, and with several.
const NAMED_DOCUMENTS: [&str; 3] = [
    r#"<r><a k="x"/><b><a/></b><c xml:id="k"><a k="p:a"/></c></r>"#,
    r#"<r xmlns="urn:p"><a k="x"/><b><a/></b><c><a k="p:a"/></c></r>"#,
    r#"<r xmlns:p="urn:p" xmlns:q="urn:q" xmlns="urn:d"><p:a p:k="x"/><q:b><a/><p:a/></q:b><b xmlns="urn:p"><a k="y"/><q:a/></b></r>"#,
];

/// Operands that write names in every position a name stands in, each with the first XPath
/// version that has its syntax: name tests after each kind of axis and in predicates, wildcards,
/// kind tests, type names, function names and named function references, the names of variables
/// bound by `some`, `let` and an inline function, `Q{…}` names, a prefix in a comment and in a
/// string, and a cast to `xs:QName` at run time; with the prefixes every expression has, the
/// prefix `zz`, which no schema binds, and two kind tests whose wildcard is not XPath.
const NAMED: [(&str, XPathVersion); 42] = [
    ("p:a", XPathVersion::XPath10),
    ("a", XPathVersion::XPath10),
    ("child::p:a", XPathVersion::XPath10),
    ("descendant::p:a", XPathVersion::XPath10),
    ("descendant-or-self::q:a", XPathVersion::XPath10),
    ("a[parent::p:b]", XPathVersion::XPath10),
    ("*[self::p:a]", XPathVersion::XPath10),
    ("*[ancestor::q:b]", XPathVersion::XPath10),
    ("a[following-sibling::p:a]", XPathVersion::XPath10),
    ("p:*", XPathVersion::XPath10),
    ("@p:k", XPathVersion::XPath10),
    ("attribute::p:k", XPathVersion::XPath10),
    ("math:a", XPathVersion::XPath10),
    ("err:a", XPathVersion::XPath10),
    ("xsi:*", XPathVersion::XPath10),
    ("p:a[(: q:b :) not(q:b)]", XPathVersion::XPath10),
    ("*[@k = 'p:a']", XPathVersion::XPath10),
    ("*[fn:local-name() = 'a']", XPathVersion::XPath10),
    ("zz:a", XPathVersion::XPath10),
    ("a[ancestor::zz:b]", XPathVersion::XPath10),
    ("zz:*", XPathVersion::XPath10),
    ("*[zz:f()]", XPathVersion::XPath10),
    ("*:a", XPathVersion::XPath20),
    ("element(p:a)", XPathVersion::XPath20),
    ("attribute(p:k)", XPathVersion::XPath20),
    ("*[self::element(p:a)]", XPathVersion::XPath20),
    ("element(p:*)", XPathVersion::XPath20),
    ("attribute(p:*)", XPathVersion::XPath20),
    ("element(zz:a)", XPathVersion::XPath20),
    ("*[node-name(.) = xs:QName('p:a')]", XPathVersion::XPath20),
    ("*[@k castable as xs:double]", XPathVersion::XPath20),
    (
        "*[some $p:x in * satisfies $p:x/self::p:a]",
        XPathVersion::XPath20,
    ),
    ("*[some $zz:v in * satisfies $zz:v]", XPathVersion::XPath20),
    ("Q{urn:p}a", XPathVersion::XPath30),
    ("Q{}a | a", XPathVersion::XPath30),
    ("Q{urn:q}*", XPathVersion::XPath30),
    ("*[math:sqrt(4) = 2]", XPathVersion::XPath30),
    ("*[exists(fn:true#0)]", XPathVersion::XPath30),
    ("*[@k => fn:string() = 'x']", XPathVersion::XPath30),
    ("*[let $q:y := @k return $q:y = 'x']", XPathVersion::XPath30),
    (
        "*[function($p:x) { $p:x }(@k) = 'x']",
        XPathVersion::XPath30,
    ),
    (
        "*[@k cast as xs:QName = xs:QName('p:a')]",
        XPathVersion::XPath30,
    ),
];

/// What a pattern matches by its oracle — the nodes, or the code of the error compiling it or
/// evaluating it raises.
#[derive(Debug, PartialEq)]
enum Outcome {
    Matched(Vec<String>),
    NotCompiled(Option<oxixml_xpath::XPathErrorCode>),
    Failed,
}

/// 0.1.2's reading of `context`: split at every top-level `|`, each piece as written if it starts
/// with `/` or `.` and after `//` otherwise.
fn base_reading(context: &str) -> String {
    let mut pieces = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut start = 0usize;
    for (index, character) in context.char_indices() {
        if let Some(open) = quote {
            if character == open {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => quote = Some(character),
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            '|' if depth == 0 => {
                pieces.push(&context[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    pieces.push(&context[start..]);
    pieces
        .into_iter()
        .map(|piece| {
            let piece = piece.trim();
            if piece.starts_with('/') || piece.starts_with('.') {
                piece.to_owned()
            } else {
                format!("//{piece}")
            }
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// What `text`, compiled under `version` against `static_context`, selects from the root of
/// `tree` in `base`.
fn oracle(
    text: &str,
    version: XPathVersion,
    static_context: &StaticContext,
    tree: &Tree,
    base: &DynamicContext,
) -> Outcome {
    match XPath::compile(text, version, static_context.clone()) {
        Err(error) => Outcome::NotCompiled(error.code()),
        Ok(compiled) => match compiled.evaluate_to_nodes_in(base) {
            Ok(nodes) => Outcome::Matched(paths(
                nodes
                    .into_iter()
                    .filter(|node| node.root() == tree.root())
                    .collect(),
            )),
            Err(_) => Outcome::Failed,
        },
    }
}

#[test]
fn every_generated_context_with_names_is_matched_as_the_schema_binds_them() -> TestResult {
    let bindings = [
        (ContextRules::XPath, XPathVersion::XPath10),
        (ContextRules::Xslt2, XPathVersion::XPath20),
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::XPath, XPathVersion::XPath31),
    ];
    let mut compared = 0usize;
    let mut rejected = 0usize;
    for namespaces in SCHEMAS {
        for (rules, version) in &bindings {
            let bare = if rules.offers_current() {
                current::with_current(StaticContext::new())
            } else {
                StaticContext::new()
            };
            let schema = namespaces
                .iter()
                .fold(bare.clone(), |context, (prefix, uri)| {
                    context.with_namespace(*prefix, *uri)
                });
            let scope = RuleContextScope::new(Arc::new(SchemaScope::new(&schema, bare, [])), []);
            let mut as_written = AsWrittenContext::new(schema.clone());
            let lenient = schema.clone().with_undeclared_variables();
            let static_context = Arc::new(lenient.clone());
            // Each operand alone, and a sample of pairs — every operand with two others —
            // joined by each operator the version has.
            let operands: Vec<&str> = NAMED
                .iter()
                .filter(|(_, since)| *since <= *version)
                .map(|(text, _)| *text)
                .collect();
            let operators: &[&str] = if *version == XPathVersion::XPath10 {
                &["|"]
            } else {
                &["|", "union", "intersect", "except"]
            };
            let mut contexts: Vec<String> =
                operands.iter().map(|text| (*text).to_owned()).collect();
            for (index, left) in operands.iter().enumerate() {
                for step in [3, 7] {
                    let right = operands[(index * step + 1) % operands.len()];
                    let operator = operators[(index + step) % operators.len()];
                    contexts.push(format!("{left} {operator} {right}"));
                }
            }
            for document in NAMED_DOCUMENTS {
                let tree = Tree::parse_str(document)?;
                let base = current::focus_on(&static_context, *version, &tree.root());
                for context in &contexts {
                    let expected = if *version == XPathVersion::XPath10 {
                        oracle(&base_reading(context), *version, &lenient, &tree, &base)
                    } else {
                        match XPath::compile(context, *version, lenient.clone()) {
                            Err(error) => Outcome::NotCompiled(error.code()),
                            Ok(_) => oracle(
                                &format!("root(.)//({context})"),
                                *version,
                                &lenient,
                                &tree,
                                &base,
                            ),
                        }
                    };
                    let compiled =
                        compile_rule_context(context, &scope, &mut as_written, *version, rules);
                    let found = match compiled {
                        Err(crate::SchematronError::XPath { source, .. }) => {
                            Outcome::NotCompiled(source.code())
                        }
                        Err(other) => return Err(format!("{context}: {other}").into()),
                        Ok(compiled) => {
                            match compiled.matched_nodes(&tree.root(), &base, &HashMap::new()) {
                                Ok(nodes) => Outcome::Matched(paths(nodes)),
                                Err(_) => Outcome::Failed,
                            }
                        }
                    };
                    let where_ = format!(
                        "{context} under {rules:?} {version:?} with {namespaces:?} on {document}"
                    );
                    match (&expected, &found) {
                        // An error that means no match drops what the alternative that raised
                        // it selects, which the oracle's evaluation of the whole cannot tell.
                        (Outcome::Failed, _) if rules.offers_current() => {}
                        (Outcome::NotCompiled(_), _) => {
                            assert_eq!(found, expected, "{where_}");
                            rejected += 1;
                        }
                        _ => {
                            assert_eq!(found, expected, "{where_}");
                            compared += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(compared >= 2_000, "only {compared} contexts compared");
    assert!(rejected >= 500, "only {rejected} contexts rejected");
    Ok(())
}
