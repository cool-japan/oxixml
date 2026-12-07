use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::sync::Arc;

use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, Tree, TreeBuilder, XdmNode};
use oxixml_xpath::{DynamicContext, StaticContext, XPath, XPathErrorCode, XPathVersion};

use super::*;
use crate::location::location_path;

type TestResult = Result<(), Box<dyn Error>>;

/// The names of the `let`s a pattern's contexts see: `variables`.
fn scope(variables: &[&str]) -> Vec<String> {
    variables.iter().map(|name| (*name).to_owned()).collect()
}

/// `names`, as a set.
fn names(names: &[&str]) -> HashSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// What the contexts of a pattern see under `rules` in a schema with no namespaces whose `let`s are
/// named `names`: the pattern's scope, and the static context they compile against as written.
fn pattern_scope(names: &[String], rules: &ContextRules) -> (RuleContextScope, AsWrittenContext) {
    let bare = if rules.offers_current() {
        current::with_current(StaticContext::new())
    } else {
        StaticContext::new()
    };
    let schema = SchemaScope::new(&bare, bare.clone(), names.iter().cloned());
    (
        RuleContextScope::new(Arc::new(schema), []),
        AsWrittenContext::new(bare),
    )
}

/// `source` compiled as a rule's `context` under `rules` and `version`, in a schema with no
/// namespaces whose `let`s are named `scope`.
fn compile_under(
    source: &str,
    rules: &ContextRules,
    version: XPathVersion,
    scope: &[String],
) -> SchematronResult<RuleContext> {
    let (scope, mut as_written) = pattern_scope(scope, rules);
    compile_rule_context(source, &scope, &mut as_written, version, rules)
}

/// `source` under `xslt3`, with no variables in scope.
fn compile(source: &str) -> SchematronResult<RuleContext> {
    compile_under(source, &ContextRules::Xslt3, XPathVersion::XPath30, &[])
}

/// The context a validation matches in: the root in focus, and each of `bindings` — a name and
/// the expression its value comes from — evaluated there and bound.
fn base(tree: &Tree, bindings: &[(&str, &str)]) -> Result<DynamicContext, Box<dyn Error>> {
    let static_context = Arc::new(current::with_current(
        StaticContext::new().with_undeclared_variables(),
    ));
    let mut context = current::focus_on(&static_context, XPathVersion::XPath30, &tree.root());
    for (name, source) in bindings {
        let value = XPath::compile(source, XPathVersion::XPath30, StaticContext::new())?
            .evaluate_value_in(&context)?;
        context = context.with_variable(*name, value);
    }
    Ok(context)
}

fn matched_with(
    context: &RuleContext,
    tree: &Tree,
    base: &DynamicContext,
) -> SchematronResult<Vec<NodeRef>> {
    let mut nodes = context.matched_nodes(&tree.root(), base, &HashMap::new())?;
    nodes.sort();
    Ok(nodes)
}

fn matched(context: &RuleContext, tree: &Tree) -> Result<Vec<NodeRef>, Box<dyn Error>> {
    Ok(matched_with(context, tree, &base(tree, &[])?)?)
}

fn paths(nodes: &[NodeRef]) -> Vec<String> {
    nodes.iter().map(location_path).collect()
}

/// The alternatives of `context`, each matched on its own.
fn separate(context: &RuleContext) -> Vec<&Alternative> {
    context.alternatives.iter().collect()
}

/// How each alternative of `context` is matched on its own (see [`separate`]).
fn kinds(context: &RuleContext) -> Vec<&'static str> {
    separate(context)
        .into_iter()
        .map(|alternative| match alternative {
            Alternative::Selecting {
                expression,
                fallback: Some(fallback),
            } if fallback.steps(expression).is_some() => "selecting, else steps",
            Alternative::Selecting { .. } => "selecting",
            Alternative::EveryNode { .. } => "every node",
            Alternative::NodeByNode { matcher, .. } => match matcher {
                NodeByNode::Steps(_) => "steps",
                NodeByNode::Predicate(_) => "predicate",
                NodeByNode::ByDefinition(_) => "by definition",
            },
        })
        .collect()
}

/// The code of the error `result` holds, if it holds an evaluation error.
fn evaluation_error_code<T>(result: SchematronResult<T>) -> Option<XPathErrorCode> {
    match result {
        Err(SchematronError::Evaluation(error)) => error.code(),
        _ => None,
    }
}

#[test]
fn a_pattern_without_current_is_evaluated_once() -> TestResult {
    // Where errors are reported, each alternative once.
    for rules in [
        ContextRules::XPath,
        ContextRules::Xslt1("`xslt`".to_owned()),
    ] {
        let context = compile_under("item[@k] | note", &rules, XPathVersion::XPath10, &[])?;
        assert_eq!(kinds(&context), ["selecting", "selecting"], "{rules:?}");
    }
    // Where an error means no match, one alternative at a time, each with the steps to fall back
    // on — when it is a path of steps.
    assert_eq!(
        kinds(&compile("item[@k] | note")?),
        ["selecting, else steps", "selecting, else steps"]
    );
    assert_eq!(kinds(&compile("(item | note)[@k]")?), ["selecting"]);
    Ok(())
}

#[test]
fn current_is_matched_step_by_step() -> TestResult {
    for source in [
        "item[count(//item[@k = current()/@k]) > 1]",
        "list/item[@k = current()/../@k][not(@skip)]",
        "/list//item[some $i in //item satisfies $i/@k = current()/@k]",
        "@k[count(//@k[. = current()]) > 1]",
        "item[. is current()]",
        // A predicate that may read the position, beside `current()` or holding it.
        "item[@k = current()/@k][1]",
        "item[2][@k = current()/@k]",
        "item[count(//item[@k = current()/@k])]",
        "item[@k = current()/@k and position() > 1]",
        // `current()` before the last step, and the other forward axes.
        "list[@k = current()/@k]/item",
        "r/descendant::item[current()/@k = 'a']",
        "list//self::item[. is current()]",
        ".//item[. is current()]",
        "descendant-or-self::node()/item[. is current()]",
    ] {
        assert_eq!(kinds(&compile(source)?), ["steps"], "{source}");
    }
    Ok(())
}

#[test]
fn a_shape_the_steps_do_not_take_apart_is_matched_by_the_definition() -> TestResult {
    for source in [
        // Not a path of steps.
        "(item | entry)[@k = current()/@k]",
        "id(current()/@ref)",
        // A reverse or sideways axis.
        "item/..[. is current()/..]",
        "item/following-sibling::item[@k = current()/@k]",
    ] {
        assert_eq!(kinds(&compile(source)?), ["by definition"], "{source}");
    }
    Ok(())
}

#[test]
fn each_alternative_is_matched_its_own_way() -> TestResult {
    assert_eq!(
        kinds(&compile(
            "item[count(//item[@k = current()/@k]) > 1] | note | (entry)[current()/@k] | .[@k]"
        )?),
        [
            "steps",
            "selecting, else steps",
            "by definition",
            // Not a predicate pattern: that is a whole pattern, never one alternative of a union.
            "selecting"
        ]
    );
    assert_eq!(kinds(&compile(".[@k]")?), ["predicate"]);
    assert_eq!(kinds(&compile("(: c :) . (: d :) [@k]")?), ["predicate"]);
    assert_eq!(
        kinds(&compile(". | item")?),
        ["selecting", "selecting, else steps"]
    );
    Ok(())
}

#[test]
fn each_alternative_is_matched_on_its_own() -> TestResult {
    // Each alternative is evaluated once on its own, and matched one node at a time should that
    // raise an error, so that the error drops only the nodes of the alternative that raised it.
    let tree = Tree::parse_str(r#"<r><a n="1"/><b n="x"/><b n="2"/><c/></r>"#)?;
    for (pattern, expected) in [
        ("a | c", vec!["/r[1]/a[1]", "/r[1]/c[1]"]),
        (
            "a | b[xs:integer(@n) > 0] | c",
            vec!["/r[1]/a[1]", "/r[1]/b[2]", "/r[1]/c[1]"],
        ),
    ] {
        let context = compile(pattern)?;
        assert!(
            kinds(&context)
                .iter()
                .all(|kind| *kind == "selecting, else steps"),
            "{pattern}: {:?}",
            kinds(&context)
        );
        assert_eq!(paths(&matched(&context, &tree)?), expected, "{pattern}");
    }
    // With `current()` in one of them, each alternative is matched on its own from the start.
    let context = compile("a | b[. is current()]")?;
    assert_eq!(kinds(&context), ["selecting, else steps", "steps"]);
    assert_eq!(context.alternatives.len(), 2);
    Ok(())
}

#[test]
fn step_and_definition_matching_agree() -> TestResult {
    let documents = [
        r#"<list><item k="a"/><item k="b"/><item k="a"/><note k="b"/></list>"#,
        r#"<r><list k="a"><item k="a"/><item k="b" skip="1"/><item k="a"/></list><list k="b"><item k="b"/><item k="c"/></list></r>"#,
        r#"<r><item k="x" ref="x"/><item k="y" ref="z"/><item k="xy"/><list k="y"><item k="y"/><item k="y"><item k="y"/></item></list></r>"#,
        r#"<r><list k="a"><item k="a"><item k="b"><list k="b"><item k="b"><item k="b"/></item></list></item></item></list><item k="a"/></r>"#,
    ];
    let patterns = [
        "item[count(//item[@k = current()/@k]) > 1]",
        "list/item[@k = current()/../@k][not(@skip)]",
        "//item[some $i in //item satisfies $i/@k = current()/@k and not($i is current())]",
        "@k[count(//@k[. = current()]) > 1]",
        "item[ref = current()/@k or starts-with(current()/@k, 'x')]",
        "item[. is current()] | note[@k = current()/@k]",
        "item[count(//item[@k = current()/@k]) > 1][1]",
        "item[2][count(//item[@k = current()/@k]) > 1]",
        "item[count(//item[@k = current()/@k])]",
        "list[@k = current()/@k]/item",
        "list[@k = current()/@k]//item[@k = current()/@k]",
        "r//item[1]",
        "list/item[last()]",
        "r/descendant::item[2]",
        "list//self::item[@k = 'a']",
        "*/item[position() = last() - 1]",
        "item[@k][@k = current()/preceding-sibling::item[1]/@k]",
        "$lists/item[1]",
        "$lists//item[@k = current()/@k][2]",
        ".//item[. is current()]",
        "/r/list/item",
        "descendant-or-self::item[@k = 'b']",
        "item/@k[. = 'a']",
        "list/@k[. = current()/../item/@k]",
        "item[1][@k = current()/@k] | item[last()]",
        // After `//`, with steps before that do not call `current()` and with steps that do.
        "list//item[@k = current()/@k]",
        "r//list//item[. is current()]",
        "item//item[@k = current()/@k]",
        "$lists//item[. is current()]",
        "list[@k = current()/@k]//item//item[. is current()]",
        "list//@k[. = current()]",
        "nosuch//item[@k = current()/@k]",
    ];
    let variables = scope(&["lists"]);
    let mut compared = 0usize;
    for pattern in patterns {
        let chosen = compile_under(
            pattern,
            &ContextRules::Xslt3,
            XPathVersion::XPath30,
            &variables,
        )?;
        for document in documents {
            let tree = Tree::parse_str(document)?;
            let base = base(&tree, &[("lists", "//list")])?;
            let nodes = matched_with(&chosen, &tree, &base)?;
            assert_eq!(
                paths(&nodes),
                paths(&matched_literally(
                    pattern,
                    &tree,
                    &base,
                    XPathVersion::XPath30
                )?),
                "{pattern} on {document}"
            );
            compared += nodes.len();
        }
    }
    // The agreement is over matches, not over empty results.
    assert!(compared >= 100, "only {compared} matches compared");

    // Only `item`s count: the `note` sharing the second `item`'s key does not make it a
    // duplicate.
    let tree = Tree::parse_str(documents[0])?;
    let duplicated = matched(&compile(patterns[0])?, &tree)?;
    assert_eq!(paths(&duplicated), ["/list[1]/item[1]", "/list[1]/item[3]"]);
    Ok(())
}

#[test]
fn the_steps_to_fall_back_on_match_what_the_single_evaluation_selects() -> TestResult {
    let documents = [
        r#"<list><item k="a"/><item k="b"/><item k="a"/><note k="b"/></list>"#,
        r#"<r><list k="a"><item k="a"/><item k="b" skip="1"/><item k="a"/></list><list k="b"><item k="b"/><item k="c"/></list></r>"#,
        r#"<r xmlns:p="urn:p"><item k="x"/><item k="y"><!--c--><?pi t?></item><list k="y"><item k="y"/><item k="y">text<item p:k="y"/></item></list></r>"#,
    ];
    let patterns = [
        "item",
        "r//item[1]",
        "list/item[last()]",
        "r/descendant::item[2]",
        "list//self::item[@k = 'a']",
        "*/item[position() = last() - 1]",
        "$lists/item[1]",
        "$lists//item[@k = 'y'][2]",
        "/r/list/item",
        "//list/descendant-or-self::node()/item[1]",
        "descendant-or-self::item[@k = 'b']",
        "item/@k[. = 'a']",
        "@*",
        "@*:k[2]",
        "namespace::*[1]",
        "node()[2]",
        "text() | comment() | processing-instruction()",
        "list[@k = 'y']/item[not(@k = preceding-sibling::item/@k)]",
        "document-node()",
    ];
    let variables = scope(&["lists"]);
    let mut compared = 0usize;
    for pattern in patterns {
        let context = compile_under(
            pattern,
            &ContextRules::Xslt3,
            XPathVersion::XPath30,
            &variables,
        )?;
        for document in documents {
            let tree = Tree::parse_str(document)?;
            let base = base(&tree, &[("lists", "//list")])?;
            let matching = Matching {
                root: &tree.root(),
                base: &base,
                errors: PatternErrors::MeanNoMatch,
                union: context.union,
            };
            for alternative in separate(&context) {
                let Alternative::Selecting {
                    expression,
                    fallback: Some(fallback),
                } = alternative
                else {
                    panic!("{pattern}: {:?}", kinds(&context));
                };
                let Some(steps) = fallback.steps(expression) else {
                    panic!("{pattern}: {:?}", kinds(&context));
                };
                let mut selected = expression.evaluate_to_nodes_in(&base)?;
                selected.sort();
                let mut stepped = HashSet::new();
                steps.match_into(&matching, &HashMap::new(), &mut stepped)?;
                let mut stepped: Vec<NodeRef> = stepped.into_iter().collect();
                stepped.sort();
                assert_eq!(stepped, selected, "{pattern} on {document}");
                compared += selected.len();
            }
        }
    }
    assert!(compared >= 100, "only {compared} matches compared");
    Ok(())
}

#[test]
fn every_kind_of_node_can_be_matched_node_by_node() -> TestResult {
    // `X[. is current()]` matches exactly the nodes `X` does: a node `X` selects is in the result
    // when it is itself the node being matched; and with `[1]` after it too, since the first
    // predicate leaves only that node. So `X`, evaluated once, is the reference.
    let tree = Tree::parse_str(
        r#"<r xmlns:p="urn:p" k="1"><a xmlns:q="urn:q" p:k="2"><!--c--><?pi x?>text</a><b>more</b></r>"#,
    )?;
    for step in [
        "*",
        "a",
        "@*",
        "@*:k",
        "namespace::*",
        "text()",
        "comment()",
        "processing-instruction()",
        "node()",
    ] {
        let reference = compile_under(step, &ContextRules::XPath, XPathVersion::XPath30, &[])?;
        let expected = matched(&reference, &tree)?;
        assert!(!expected.is_empty(), "{step} selects nothing");
        for (pattern, kind) in [
            (format!("{step}[. is current()]"), "steps"),
            (format!("{step}[. is current()][1]"), "steps"),
            (format!("({step})[. is current()]"), "by definition"),
        ] {
            let context = compile(&pattern)?;
            assert_eq!(kinds(&context), [kind], "{pattern}");
            assert_eq!(matched(&context, &tree)?, expected, "{pattern}");
        }
    }
    Ok(())
}

#[test]
fn a_tree_too_deep_to_take_apart_is_matched_by_the_definition() -> TestResult {
    let deep = format!(
        "{}item[@k = current()/@k]",
        "a/".repeat(syntax::MAX_DEPTH + 1)
    );
    assert_eq!(kinds(&compile(&deep)?), ["by definition"]);
    let shallow = format!("{}item[@k = current()/@k]", "a/".repeat(8));
    assert_eq!(kinds(&compile(&shallow)?), ["steps"]);
    Ok(())
}

/// Lists with numbered items, one item and one list numbered with something that is not a
/// number.
const NUMBERED: &str = r#"<r><list n="1"><item n="1"/><item n="x"/><item n="3"/></list><list n="y"><item n="4"/></list><list n="2"><item n="5"/></list></r>"#;

#[test]
fn an_error_matching_a_node_drops_only_that_node() -> TestResult {
    let tree = Tree::parse_str(NUMBERED)?;
    let good_items = [
        "/r[1]/list[1]/item[1]",
        "/r[1]/list[1]/item[3]",
        "/r[1]/list[2]/item[1]",
        "/r[1]/list[3]/item[1]",
    ];
    // The single evaluation raises FORG0001 on `n="x"`; matched step by step instead, only that
    // `item` drops out.
    let context = compile("item[xs:integer(@n) > 0]")?;
    assert_eq!(kinds(&context), ["selecting, else steps"]);
    assert_eq!(paths(&matched(&context, &tree)?), good_items);
    // The same with `current()`, matched step by step from the start.
    let context = compile("item[xs:integer(@n) > 0 and . is current()]")?;
    assert_eq!(kinds(&context), ["steps"]);
    assert_eq!(paths(&matched(&context, &tree)?), good_items);
    // An error in an earlier step drops the nodes below the node it was raised for.
    let context = compile("list[xs:integer(@n) > 0]/item")?;
    assert_eq!(
        paths(&matched(&context, &tree)?),
        [
            "/r[1]/list[1]/item[1]",
            "/r[1]/list[1]/item[2]",
            "/r[1]/list[1]/item[3]",
            "/r[1]/list[3]/item[1]",
        ]
    );
    // A positional step is evaluated whole, from the parent, so the error drops every node it is
    // evaluated for.
    let context = compile("item[xs:integer(@n) > 0][1]")?;
    assert_eq!(
        paths(&matched(&context, &tree)?),
        ["/r[1]/list[2]/item[1]", "/r[1]/list[3]/item[1]"]
    );
    // A pattern the steps do not take apart raises the error whichever node is matched.
    let context = compile("(item)[xs:integer(@n) > 0]")?;
    assert_eq!(kinds(&context), ["selecting"]);
    assert!(matched(&context, &tree)?.is_empty());
    // A dynamic call to `current()` raises XTDE1360 whichever node is matched.
    assert!(matched(&compile("item[current#0() is .]")?, &tree)?.is_empty());
    Ok(())
}

#[test]
fn an_error_matching_a_node_is_reported_where_the_binding_reports_it() -> TestResult {
    let tree = Tree::parse_str(NUMBERED)?;
    // XPath 1.0, which the XSLT 1.0 bindings compile under, raises next to no dynamic error, so
    // their rules are tried here over XPath 2.0, as the XPath-only rules are.
    for rules in [
        ContextRules::XPath,
        ContextRules::Xslt1("`xslt`".to_owned()),
    ] {
        let context = compile_under(
            "item[xs:integer(@n) > 0]",
            &rules,
            XPathVersion::XPath20,
            &[],
        )?;
        let result = context.matched_nodes(&tree.root(), &base(&tree, &[])?, &HashMap::new());
        assert!(
            matches!(result, Err(SchematronError::Evaluation(_))),
            "{rules:?}"
        );
    }
    Ok(())
}

#[test]
fn a_static_error_is_reported_where_an_error_means_no_match() -> TestResult {
    let tree = Tree::parse_str(NUMBERED)?;
    // `$v` is declared, so the pattern compiles, but nothing binds it.
    for source in ["item[@n = $v]", "item[@n = $v and . is current()]"] {
        let context = compile_under(
            source,
            &ContextRules::Xslt3,
            XPathVersion::XPath30,
            &scope(&["v"]),
        )?;
        let result = context.matched_nodes(&tree.root(), &base(&tree, &[])?, &HashMap::new());
        assert_eq!(
            evaluation_error_code(result),
            Some(XPathErrorCode::Xpst0008),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_path_from_the_root_needs_a_tree_rooted_at_a_document_node() -> TestResult {
    let mut builder = TreeBuilder::new_element_rooted();
    builder.start_element(ExpandedName::new(None::<String>, "item"))?;
    builder.end_element()?;
    let tree = builder.build()?;
    for (rules, version) in [
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::Xslt2, XPathVersion::XPath20),
        (ContextRules::XPath, XPathVersion::XPath31),
        (
            ContextRules::Xslt1("`xslt`".to_owned()),
            XPathVersion::XPath10,
        ),
    ] {
        for source in ["item", "/item", "item[. is current()]"] {
            let Ok(context) = compile_under(source, &rules, version, &[]) else {
                continue;
            };
            let result = context.matched_nodes(&tree.root(), &base(&tree, &[])?, &HashMap::new());
            assert_eq!(
                evaluation_error_code(result),
                Some(XPathErrorCode::Xpdy0050),
                "{source} under {rules:?}"
            );
        }
    }
    // Not a path from the root: a predicate pattern, and a path from a variable.
    assert_eq!(matched(&compile(".[self::item]")?, &tree)?, [tree.root()]);
    let context = compile_under(
        "$all",
        &ContextRules::Xslt3,
        XPathVersion::XPath30,
        &scope(&["all"]),
    )?;
    assert_eq!(
        matched_with(&context, &tree, &base(&tree, &[("all", ".")])?)?,
        [tree.root()]
    );
    Ok(())
}

#[test]
fn a_predicate_pattern_matches_every_node_its_predicates_keep() -> TestResult {
    let tree = Tree::parse_str(
        r#"<r xmlns:p="urn:p" k="a"><item k="a"/><!--c--><?pi x?>text<item k="b"/></r>"#,
    )?;
    let every = matched(&compile(".")?, &tree)?;
    // The document node, two elements' worth of `r` and `item`s with their attributes, the
    // comment, the instruction and the text — but no namespace node.
    assert_eq!(every.len(), 10);
    assert!(
        every
            .iter()
            .all(|node| node.node_kind() != NodeKind::Namespace)
    );
    assert!(every.contains(&tree.root()));
    // A numeric predicate is a position in a sequence of one.
    assert_eq!(matched(&compile(".[1]")?, &tree)?, every);
    assert_eq!(matched(&compile(".[last()]")?, &tree)?, every);
    assert!(matched(&compile(".[2]")?, &tree)?.is_empty());
    assert_eq!(
        paths(&matched(&compile(".[@k = 'a']")?, &tree)?),
        ["/r[1]", "/r[1]/item[1]"]
    );
    assert_eq!(matched(&compile(".[. is current()]")?, &tree)?, every);
    // An error drops the node it is raised for.
    let numbered = Tree::parse_str(r#"<r><item n="1"/><item n="x"/><item n="2"/></r>"#)?;
    assert_eq!(
        paths(&matched(&compile(".[xs:integer(@n) > 0]")?, &numbered)?),
        ["/r[1]/item[1]", "/r[1]/item[3]"]
    );
    // Under `xslt2`, which has no predicate patterns, `.` stays the root.
    let context = compile_under(".", &ContextRules::Xslt2, XPathVersion::XPath20, &[])?;
    assert_eq!(matched(&context, &tree)?, [tree.root()]);
    Ok(())
}

#[test]
fn a_document_node_test_matches_the_document_node() -> TestResult {
    let tree = Tree::parse_str("<list><item/></list>")?;
    assert_eq!(matched(&compile("document-node()")?, &tree)?, [tree.root()]);
    assert_eq!(
        matched(&compile("document-node(element(list))")?, &tree)?,
        [tree.root()]
    );
    assert!(matched(&compile("document-node(element(other))")?, &tree)?.is_empty());
    assert_eq!(
        paths(&matched(&compile("document-node()/list")?, &tree)?),
        ["/list[1]"]
    );
    let context = compile("document-node()[. is current()]")?;
    assert_eq!(kinds(&context), ["steps"]);
    assert_eq!(matched(&context, &tree)?, [tree.root()]);
    Ok(())
}

#[test]
fn variables_reach_every_way_of_matching() -> TestResult {
    let tree =
        Tree::parse_str(r#"<list><item k="a"/><item k="b"/><item k="a"/><note k="a"/></list>"#)?;
    let variables = scope(&["k", "items"]);
    let base = base(&tree, &[("k", "'a'"), ("items", "//item")])?;
    let keyed_items = ["/list[1]/item[1]", "/list[1]/item[3]"];
    for (source, kind, expected) in [
        ("item[@k = $k]", "selecting, else steps", &keyed_items[..]),
        (
            "item[@k = $k and . is current()]",
            "steps",
            &keyed_items[..],
        ),
        (
            "(item)[@k = $k][. is current()]",
            "by definition",
            &keyed_items[..],
        ),
        ("$items[@k = $k]", "selecting", &keyed_items[..]),
        (
            "$items/self::item[@k = $k][. is current()]",
            "steps",
            &keyed_items[..],
        ),
        (
            ".[@k = $k]",
            "predicate",
            &["/list[1]/item[1]", "/list[1]/item[3]", "/list[1]/note[1]"][..],
        ),
    ] {
        let context = compile_under(
            source,
            &ContextRules::Xslt3,
            XPathVersion::XPath30,
            &variables,
        )?;
        assert_eq!(kinds(&context), [kind], "{source}");
        assert_eq!(
            paths(&matched_with(&context, &tree, &base)?),
            expected,
            "{source}"
        );
        assert!(context.may_refer_to(&names(&["k"])), "{source}");
    }
    assert!(!compile("item[@k = 'a']")?.may_refer_to(&names(&["k"])));
    Ok(())
}

#[test]
fn a_variable_not_in_scope_is_explained() -> TestResult {
    let message = |result: SchematronResult<RuleContext>| match result {
        Err(SchematronError::XPath { source, .. }) => {
            assert_eq!(source.code(), Some(XPathErrorCode::Xpst0008));
            source.message().to_owned()
        }
        other => panic!("expected an XPST0008, got {other:?}"),
    };
    let xslt1 = ContextRules::Xslt1("default `xslt`".to_owned());
    // Every binding lets a context refer to a variable in scope, XSLT 1.0's included.
    let tree = Tree::parse_str(r#"<list><item k="a"/><item k="b"/></list>"#)?;
    let in_scope = compile_under(
        "*[@k = $name]",
        &xslt1,
        XPathVersion::XPath10,
        &scope(&["name"]),
    )?;
    assert_eq!(
        paths(&matched_with(
            &in_scope,
            &tree,
            &base(&tree, &[("name", "'b'")])?
        )?),
        ["/list[1]/item[2]"]
    );
    // One that is not in scope is explained the same way under every binding.
    for unknown in [
        message(compile_under(
            "*[local-name() = $name]",
            &xslt1,
            XPathVersion::XPath10,
            &scope(&["other"]),
        )),
        message(compile_under(
            "*[local-name() = $name and . is current()]",
            &ContextRules::Xslt3,
            XPathVersion::XPath30,
            &scope(&["other"]),
        )),
    ] {
        assert!(unknown.contains("`$name`"), "{unknown}");
        assert!(unknown.contains("not those of its rule"), "{unknown}");
        assert!(!unknown.contains("XSLT 1.0"), "{unknown}");
    }
    // An unknown type name is `XPST0008` too, and is left as the parser says it.
    let type_name = message(compile_under(
        "item[. instance of schema-element(x)]",
        &ContextRules::Xslt3,
        XPathVersion::XPath30,
        &[],
    ));
    assert!(!type_name.contains("rule context"), "{type_name}");
    Ok(())
}

/// The selecting expression `source` is evaluated as where errors are reported: its parts,
/// joined, with `$v` in scope.
fn selecting_text(source: &str, version: XPathVersion) -> Result<String, Box<dyn Error>> {
    let names = scope(&["v"]);
    compile_under(source, &ContextRules::XPath, version, &names)?;
    let (scope, _) = pattern_scope(&names, &ContextRules::XPath);
    let compiler = PatternCompiler {
        scope: &scope,
        version,
        rules: &ContextRules::XPath,
    };
    let whole = XPath::compile(
        source,
        version,
        StaticContext::new().with_undeclared_variables(),
    )?;
    let tree = whole.syntax_tree();
    let parts = compiler.selecting_parts(source, tree);
    if matches!(compiler.alternatives(&parts, true), Err(Unsettled::Misread)) {
        return Ok(joined_parts(&[compiler.whole_part(source, tree)]));
    }
    Ok(joined_parts(&parts))
}

#[test]
fn a_set_operation_is_rewritten_to_apply_to_its_operands_from_every_node() -> TestResult {
    for (source, selecting) in [
        // `union` is `|`.
        ("a union b", "//a | //b"),
        ("a union b | c", "//a | //b | //c"),
        ("/r/a union b", "/r/a | //b"),
        ("document-node() union a", "//self::document-node() | //a"),
        ("(a | b) union c", "//(a | b) | //c"),
        // `intersect` and `except` apply to what their operands select from every node.
        ("* except b", "//(* except b)"),
        (
            "a intersect *[@x] except c",
            "//(a intersect *[@x] except c)",
        ),
        (
            "a intersect b union c except d",
            "//(a intersect b) | //(c except d)",
        ),
        ("(a union b) except c", "//((a union b) except c)"),
        ("$v except self::b", "//($v except self::b)"),
        ("$v except ../b", "//($v except ../b)"),
        ("$v except b except c", "//($v except b except c)"),
        ("b except $v", "//b except $v"),
        (
            "document-node() except a",
            "//(self::document-node() except a)",
        ),
        (
            "child::document-node() except a",
            "//(child::document-node() except a)",
        ),
        // Operands that select the same nodes from every node are evaluated as written, and
        // left out of the wrapping where an operator distributes over it.
        ("$v except //b", "$v except //b"),
        ("/r/a intersect $v", "/r/a intersect $v"),
        ("a intersect //b", "//a intersect //b"),
        ("a except $v intersect //b", "//a except $v intersect //b"),
        ("$v intersect b", "$v intersect //b"),
        (
            "//a intersect *[@x] except //c",
            "//a intersect //*[@x] except //c",
        ),
        // A rooted operand, less one whose first step goes down: what remains of the first.
        ("$v except b", "$v"),
        ("//item except b", "//item"),
        ("$v except @x", "$v"),
        ("$v except descendant::b[@x]", "$v"),
        ("$v except namespace::*", "$v"),
        ("id('a') except b/c", "id('a')"),
        ("$v except b except //c", "$v except //c"),
        // A rooted operand is rooted wherever it stands, whatever its first character.
        ("item union (//item)", "//item | (//item)"),
        ("a union (: every b :) //b", "//a | (: every b :) //b"),
        ("a union (: c :) ./b", "//a | (: c :) ./b"),
        ("a union (: c :) .", "//a | (: c :) ."),
        ("(: c :) $v intersect b", "(: c :) $v intersect //b"),
        ("a intersect (: c :) //b", "//a intersect (: c :) //b"),
        (
            "a union (: c :) document-node()",
            "//a | //(: c :) self::document-node()",
        ),
        (
            "(: c :) document-node() except a",
            "//((: c :) self::document-node() except a)",
        ),
        // Inside the wrapping, `.` stays the root.
        ("a except .", "//a except ."),
        ("a except . except b", "//(a except root(.) except b)"),
        // A name is not an operator.
        ("r/union union b", "//r/union | //b"),
        ("union union union", "//union | //union"),
        ("except except except", "//(except except except)"),
        ("/ union /*", "/ union /*"),
        ("Q{urn:x}union union b", "//Q{urn:x}union | //b"),
    ] {
        assert_eq!(
            selecting_text(source, XPathVersion::XPath30)?,
            selecting,
            "{source}"
        );
    }
    // Operands too deep to compare are split as the text says.
    let deep = format!("{}x except b", "x/".repeat(syntax::MAX_DEPTH + 1));
    assert_eq!(
        selecting_text(&deep, XPathVersion::XPath30)?,
        format!("//({deep})")
    );
    // A long chain is split at every operator.
    let names: Vec<String> = (0..3000).map(|index| format!("a{index}")).collect();
    for operator in [" union ", " | "] {
        let chain = names.join(operator);
        let selecting = selecting_text(&chain, XPathVersion::XPath30)?;
        assert_eq!(selecting.matches(" | ").count(), 2999, "{operator}");
        assert!(selecting.starts_with("//a0 | //a1 | "), "{operator}");
    }
    // XPath 1.0 has no `intersect` or `except`, and only `|` separates alternatives there.
    assert_eq!(
        selecting_text("a union b", XPathVersion::XPath10)?,
        "//a union b"
    );
    Ok(())
}

#[test]
fn a_word_is_an_operator_only_where_the_xpath_parser_reads_one() -> TestResult {
    for (source, selecting) in [
        // XSLT 3.0 §5.5.2: `/ union /*` is a path through an element named `union`, and
        // `(/) union (/*)` is the union of `/` and `/*`.
        ("/ union /*", "/ union /*"),
        ("/ except /*", "/ except /*"),
        ("(/) union (/*)", "(/) | (/*)"),
        ("(/) intersect (/*)", "(/) intersect (/*)"),
        ("a union / union /*", "//a | / union /*"),
        ("a intersect / union /*", "//a intersect / union /*"),
        ("a union /", "//a | /"),
        // A name is a name wherever it stands in a step.
        ("union", "//union"),
        ("a/union", "//a/union"),
        ("union/a", "//union/a"),
        ("@except", "//@except"),
        ("intersect[except]", "//intersect[except]"),
        ("@union union @except", "//@union | //@except"),
        ("child::union union b", "//child::union | //b"),
        ("current", "//current"),
        ("current/current", "//current/current"),
        ("current intersect //a", "//current intersect //a"),
        // Words are read as the XPath lexer reads them: `.`, `..` and `-` end before a name, and
        // a name goes on through `.` and `-`.
        (".union b", ". | //b"),
        ("..union b", "//.. | //b"),
        ("union.x union b", "//union.x | //b"),
        ("x-union union b", "//x-union | //b"),
        // An operand whose value cannot hold a node is read as before: `//` in front of it.
        ("'union' union b", "//'union' | //b"),
    ] {
        assert_eq!(
            selecting_text(source, XPathVersion::XPath30)?,
            selecting,
            "{source}"
        );
    }
    // An element named `current` is no call to `current()`.
    let context = compile_under(
        "current[current]",
        &ContextRules::Xslt3,
        XPathVersion::XPath30,
        &[],
    )?;
    assert_eq!(kinds(&context), ["selecting, else steps"]);
    // `-union` is `-` and a name, read as before: `//-union` does not compile, as `//-union union
    // b` never did.
    let negated = compile_under(
        "-union union b",
        &ContextRules::XPath,
        XPathVersion::XPath30,
        &[],
    );
    assert!(
        matches!(&negated, Err(SchematronError::XPath { source, .. }) if source.code() == Some(XPathErrorCode::Xpst0003)),
        "{negated:?}"
    );
    Ok(())
}

#[test]
fn an_alternative_that_is_not_a_path_is_read_as_the_definition_reads_it() -> TestResult {
    for (source, selecting) in [
        // What selects the same nodes from every node is evaluated as written.
        ("//a => head()", "//a => head()"),
        ("head(//a)", "head(//a)"),
        ("//a ! .", "//a ! ."),
        ("/ ! r", "/ ! r"),
        ("$v ! b", "$v ! b"),
        (". ! r", ". ! r"),
        ("/r treat as element()", "/r treat as element()"),
        ("//a, //b", "//a, //b"),
        // `//` in front of anything else would apply to its first operand alone, so it is
        // wrapped: `root(.)//(EE)` applies the whole of it to every node.
        ("a => head()", "//(a => head())"),
        ("(: c :) a => head()", "//((: c :) a => head())"),
        ("x/a ! .", "//(x/a ! .)"),
        ("a treat as element()+", "//(a treat as element()+)"),
        ("a, b", "//(a, b)"),
        (
            "document-node() treat as node()",
            "//(self::document-node() treat as node())",
        ),
        // A path or a filter expression takes `//` as a path does, whatever it starts with.
        ("(a, b)", "//(a, b)"),
        ("(a | b)[1]", "//(a | b)[1]"),
        ("head(//a)[1]", "//head(//a)[1]"),
        ("exactly-one(//x)/a", "//exactly-one(//x)/a"),
        // One whose value cannot hold a node matches nothing whichever way it is read, and is
        // read as before: as written when it starts with `/` or `.`, after `//` otherwise.
        ("/list/@k = 'x'", "/list/@k = 'x'"),
        ("//a = b", "//a = b"),
        ("/a and /b", "/a and /b"),
        ("/a div 2", "/a div 2"),
        (". = b", ". = b"),
        ("(: c :) /a < 3", "(: c :) /a < 3"),
        ("a = b", "//a = b"),
        ("1 = b", "//1 = b"),
        ("a instance of element()", "//a instance of element()"),
        ("/a | /b = /c", "/a | /b = /c"),
    ] {
        assert_eq!(
            selecting_text(source, XPathVersion::XPath30)?,
            selecting,
            "{source}"
        );
    }
    // Under XPath 1.0 too, as before.
    for (source, selecting) in [
        ("/list/@k = 'x'", "/list/@k = 'x'"),
        ("//a = b", "//a = b"),
        ("/a and /b", "/a and /b"),
        ("/a div 2", "/a div 2"),
        (". = b", ". = b"),
        (".5 = b", ".5 = b"),
        ("a = b", "//a = b"),
        ("/a | /b = /c", "/a | /b = /c"),
    ] {
        assert_eq!(
            selecting_text(source, XPathVersion::XPath10)?,
            selecting,
            "{source}"
        );
    }
    // A sign before a path is no path: `//` goes in front of it, which does not compile, as
    // it never has.
    for source in ["-/list", "+/list", "-.", "- /list/a"] {
        for version in [XPathVersion::XPath10, XPathVersion::XPath30] {
            let context = compile_under(source, &ContextRules::XPath, version, &[]);
            assert!(
                matches!(&context, Err(SchematronError::XPath { source, .. }) if source.code() == Some(XPathErrorCode::Xpst0003)),
                "{source} under {version:?}: {context:?}"
            );
        }
    }
    // XPath 1.0 has no parenthesized step after `//`, so such a text is prefixed there, as it
    // always has been.
    assert_eq!(selecting_text("a = b", XPathVersion::XPath10)?, "//a = b");
    assert_eq!(
        selecting_text("id(@ref)", XPathVersion::XPath10)?,
        "//id(@ref)"
    );
    let unary = compile_under("- a", &ContextRules::XPath, XPathVersion::XPath10, &[]);
    assert!(
        matches!(&unary, Err(SchematronError::XPath { source, .. }) if source.code() == Some(XPathErrorCode::Xpst0003)),
        "{unary:?}"
    );
    // Matched as the definition says: the first `a` child of every node, not of the document.
    let tree = Tree::parse_str("<r><a/><a/><b/><x><a/><b/><a/></x></r>")?;
    for rules in [ContextRules::Xslt3, ContextRules::XPath] {
        let context = compile_under("a => head()", &rules, XPathVersion::XPath30, &[])?;
        assert_eq!(
            paths(&matched(&context, &tree)?),
            ["/r[1]/a[1]", "/r[1]/x[1]/a[1]"],
            "{rules:?}"
        );
    }
    Ok(())
}

#[test]
fn a_wrapped_set_operation_is_never_taken_apart_into_steps() -> TestResult {
    for (source, expected) in [
        ("* except b", &["every node"][..]),
        ("$v except //b", &["selecting"][..]),
        ("*[@x = current()/@x] except b", &["by definition"][..]),
        ("$v[. is current()] except //b", &["by definition"][..]),
        // Each operand of a `union` is an alternative, taken apart like any other.
        (
            "a[@x = current()/@x] union b",
            &["steps", "selecting, else steps"][..],
        ),
        (
            "a union b except c",
            &["selecting, else steps", "every node"][..],
        ),
    ] {
        let context = compile_under(
            source,
            &ContextRules::Xslt3,
            XPathVersion::XPath30,
            &scope(&["v"]),
        )?;
        assert_eq!(kinds(&context), expected, "{source}");
    }
    Ok(())
}

/// The nodes of `tree` that a pattern whose equivalent expression is `equivalent` matches by the
/// letter of XSLT 3.0 §5.5.3: each node *N* for which `root(.)//(EE)`, evaluated with *N* as the
/// singleton focus and as `current()`, includes *N*.
fn matched_literally(
    equivalent: &str,
    tree: &Tree,
    base: &DynamicContext,
    version: XPathVersion,
) -> Result<Vec<NodeRef>, Box<dyn Error>> {
    let expression = XPath::compile(
        &format!("root(.)//({equivalent})"),
        version,
        current::with_current(StaticContext::new().with_undeclared_variables()),
    )?;
    let mut matched = Vec::new();
    for node in candidates(&tree.root(), true, true, |_| true) {
        let selected = expression.evaluate_to_nodes_in(&current::refocus(base, &node, &node))?;
        if selected.contains(&node) {
            matched.push(node);
        }
    }
    matched.sort();
    Ok(matched)
}

#[test]
fn set_operations_match_what_the_definition_matches() -> TestResult {
    let documents = [
        r#"<r><a/><b/><x><a x="1"/><b/><y><b x="1" y="2"/><a/></y></x><a x="2"/><c><d/></c></r>"#,
        r#"<r xmlns:p="urn:p">text<!--c--><?pi d?><a x="1" y="1">more<b/></a><b x="2"/><c><a/><d x="1"/></c></r>"#,
        r#"<r><r><a/></r><b x="1"/></r>"#,
    ];
    // Each pattern beside its equivalent expression: the pattern with the first step of each
    // relative path adjusted, which on a tree rooted at a document node changes only a leading
    // `document-node()` test.
    let without_current = [
        ("a union b", "a union b"),
        ("//a union b", "//a union b"),
        ("* except b", "* except b"),
        ("//* except b", "//* except b"),
        ("a intersect *[@x]", "a intersect *[@x]"),
        ("//a intersect *[@x]", "//a intersect *[@x]"),
        ("a intersect //*[@x]", "a intersect //*[@x]"),
        ("* except //b except $v", "* except //b except $v"),
        (
            "$v intersect b intersect *[@y]",
            "$v intersect b intersect *[@y]",
        ),
        (
            "//* intersect *[@x] except //b",
            "//* intersect *[@x] except //b",
        ),
        ("$v except b", "$v except b"),
        ("$v intersect b", "$v intersect b"),
        ("b except $v", "b except $v"),
        ("$v union b", "$v union b"),
        ("$v except //b", "$v except //b"),
        ("(a union b) except *[@x]", "(a union b) except *[@x]"),
        ("a | b except *[@x]", "a | b except *[@x]"),
        (
            "a intersect *[@x] union c except d",
            "a intersect *[@x] union c except d",
        ),
        ("x/(a union b) except x/a", "x/(a union b) except x/a"),
        ("@x except @y", "@x except @y"),
        ("*/@x union b", "*/@x union b"),
        ("node() except *", "node() except *"),
        (
            "text() union comment() union processing-instruction()",
            "text() union comment() union processing-instruction()",
        ),
        ("document-node() union a", "self::document-node() union a"),
        ("document-node() except a", "self::document-node() except a"),
        (
            "document-node(element(r)) intersect /",
            "self::document-node(element(r)) intersect /",
        ),
        (
            "* except document-node()/r",
            "* except self::document-node()/r",
        ),
    ];
    let with_current = [
        "*[@x = current()/@x] except b",
        "* except *[. is current()]",
        "*[@x = current()/@x] intersect //*[@y]",
        "$v intersect *[. is current()]",
        "a[@x = current()/@x] union b",
        "$v[. is current()] except b",
        "(a union b)[@x = current()/@x] except *[@y]",
        "b intersect *[count(//*[@x = current()/@x]) > 1]",
    ];
    let mut cases: Vec<(ContextRules, XPathVersion, &str, &str)> = Vec::new();
    for (rules, version) in [
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::Xslt2, XPathVersion::XPath20),
    ] {
        for (pattern, equivalent) in without_current {
            cases.push((rules.clone(), version, pattern, equivalent));
        }
        for pattern in with_current {
            cases.push((rules.clone(), version, pattern, pattern));
        }
    }
    for version in [
        XPathVersion::XPath20,
        XPathVersion::XPath30,
        XPathVersion::XPath31,
    ] {
        for (pattern, equivalent) in without_current {
            cases.push((ContextRules::XPath, version, pattern, equivalent));
        }
    }
    let variables = scope(&["v"]);
    let mut compared = 0usize;
    for (rules, version, pattern, equivalent) in cases {
        let chosen = compile_under(pattern, &rules, version, &variables)?;
        for document in documents {
            let tree = Tree::parse_str(document)?;
            let base = base(&tree, &[("v", "//*[@x]")])?;
            let nodes = matched_with(&chosen, &tree, &base)?;
            assert_eq!(
                paths(&nodes),
                paths(&matched_literally(equivalent, &tree, &base, version)?),
                "{pattern} under {rules:?} on {document}"
            );
            compared += nodes.len();
        }
    }
    assert!(compared >= 900, "only {compared} matches compared");
    Ok(())
}

/// Runs `test` on a thread with a stack large enough for the evaluator, which follows the nesting
/// of an expression, to evaluate the deep expressions of the test.
fn with_a_large_stack(test: fn() -> TestResult) -> TestResult {
    let outcome = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || test().map_err(|error| error.to_string()))?
        .join()
        .map_err(|_| "the test thread panicked")?;
    Ok(outcome?)
}

#[test]
fn a_context_of_any_depth_is_matched_as_its_shape_says() -> TestResult {
    with_a_large_stack(|| {
        let terms: Vec<String> = (0..300).map(|index| format!("@key = 'x{index}'")).collect();
        let terms = terms.join(" or ");
        let deep = format!("item[{terms}]");
        let tree = Tree::parse_str(r#"<r><item key="x7"/><item key="y"/><item key="x299"/></r>"#)?;
        let variables = scope(&["v"]);
        for (rules, version) in [
            (ContextRules::Xslt3, XPathVersion::XPath30),
            (ContextRules::Xslt2, XPathVersion::XPath20),
        ] {
            let context = compile_under(&deep, &rules, version, &variables)?;
            // Evaluated once — it does not call `current()`, however deep its tree — and naming
            // no variable, so no `let` is evaluated for it.
            assert_eq!(kinds(&context), ["selecting"], "{rules:?}");
            assert!(!context.may_refer_to(&names(&["v"])), "{rules:?}");
            assert_eq!(
                paths(&matched(&context, &tree)?),
                ["/r[1]/item[1]", "/r[1]/item[3]"],
                "{rules:?}"
            );
        }
        // `current()` and a variable are found however deep they stand.
        let context = compile(&format!("item[{terms} or . is current()]"))?;
        assert_eq!(kinds(&context), ["by definition"]);
        assert_eq!(
            paths(&matched(&context, &tree)?),
            ["/r[1]/item[1]", "/r[1]/item[2]", "/r[1]/item[3]"]
        );
        let context = compile_under(
            &format!("item[{terms} or @key = $v]"),
            &ContextRules::Xslt3,
            XPathVersion::XPath30,
            &variables,
        )?;
        assert!(context.may_refer_to(&names(&["v"])));
        Ok(())
    })
}

#[test]
fn only_nodes_of_the_validated_tree_are_matched() -> TestResult {
    let tree = Tree::parse_str(r#"<r><item n="1"/><list><item n="2"/></list></r>"#)?;
    let base = base(&tree, &[("other", r#"parse-xml('<r><item n="9"/></r>')"#)])?;
    let variables = scope(&["other"]);
    let items = ["/r[1]/item[1]", "/r[1]/list[1]/item[1]"];
    for (rules, version) in [
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::XPath, XPathVersion::XPath31),
    ] {
        for (source, expected) in [
            ("$other//item", &[][..]),
            ("$other", &[][..]),
            ("$other//item | item", &items[..]),
            ("$other//item union //item[@n]", &items[..]),
            (
                "($other//item | //list)/descendant-or-self::item",
                &items[1..],
            ),
            ("$other//item[. is current()]", &[][..]),
        ] {
            let Ok(context) = compile_under(source, &rules, version, &variables) else {
                // `current()` is not in scope under the XPath-only bindings.
                assert_eq!(rules, ContextRules::XPath, "{source}");
                continue;
            };
            let nodes = matched_with(&context, &tree, &base)?;
            assert_eq!(paths(&nodes), expected, "{source} under {rules:?}");
            assert!(nodes.iter().all(|node| node.root() == tree.root()));
        }
    }
    Ok(())
}

/// `<item x="1"><b/></item>`, in a tree rooted at the `item` element rather than at a document
/// node.
fn element_rooted_tree() -> Result<Tree, Box<dyn Error>> {
    let mut builder = TreeBuilder::new_element_rooted();
    builder.start_element(ExpandedName::new(None::<String>, "item"))?;
    builder.attribute(ExpandedName::new(None::<String>, "x"), "1")?;
    builder.start_element(ExpandedName::new(None::<String>, "b"))?;
    builder.end_element()?;
    builder.end_element()?;
    Ok(builder.build()?)
}

#[test]
fn every_part_evaluated_from_the_root_needs_a_tree_rooted_at_a_document_node() -> TestResult {
    let tree = element_rooted_tree()?;
    let base = base(&tree, &[("v", "descendant-or-self::*")])?;
    let variables = scope(&["v"]);
    for (rules, version) in [
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::Xslt2, XPathVersion::XPath20),
        (ContextRules::XPath, XPathVersion::XPath31),
    ] {
        for source in [
            "$v intersect item",
            "$v except //b/item",
            "$v except b",
            "$v except @x",
            "(: c :) /item",
            "item union (: c :) //b",
            "b union (: c :) document-node()",
            "$v | b",
        ] {
            let context = compile_under(source, &rules, version, &variables)?;
            let result = context.matched_nodes(&tree.root(), &base, &HashMap::new());
            assert_eq!(
                evaluation_error_code(result),
                Some(XPathErrorCode::Xpdy0050),
                "{source} under {rules:?}"
            );
        }
    }
    // So does one that is no path, rooted or wrapped.
    for source in [
        "//b ! .",
        "head(//b)",
        "$v, //b",
        "/item treat as element()",
        "item => head()",
    ] {
        for (rules, version) in [
            (ContextRules::Xslt3, XPathVersion::XPath30),
            (ContextRules::XPath, XPathVersion::XPath31),
        ] {
            let context = compile_under(source, &rules, version, &variables)?;
            let result = context.matched_nodes(&tree.root(), &base, &HashMap::new());
            assert_eq!(
                evaluation_error_code(result),
                Some(XPathErrorCode::Xpdy0050),
                "{source} under {rules:?}"
            );
        }
    }
    // What starts from a variable is matched on such a tree.
    let context = compile_under(
        "$v[self::b] | $v intersect $v[@x]",
        &ContextRules::Xslt3,
        XPathVersion::XPath30,
        &variables,
    )?;
    assert_eq!(matched_with(&context, &tree, &base)?.len(), 2);
    // An `XPDY0050` the pattern raises itself — here by `treat as` — is its own error: under
    // `xslt2` and `xslt3` the node does not match, and where errors are reported it is reported.
    for source in [
        "$v[(@x treat as xs:integer) > 0]",
        "$v[. treat as element(other)]",
    ] {
        for (rules, version) in [
            (ContextRules::Xslt3, XPathVersion::XPath30),
            (ContextRules::Xslt2, XPathVersion::XPath20),
        ] {
            let context = compile_under(source, &rules, version, &variables)?;
            assert!(
                matched_with(&context, &tree, &base)?.is_empty(),
                "{source} under {rules:?}"
            );
        }
        let context = compile_under(
            source,
            &ContextRules::XPath,
            XPathVersion::XPath31,
            &variables,
        )?;
        let result = context.matched_nodes(&tree.root(), &base, &HashMap::new());
        assert_eq!(
            evaluation_error_code(result),
            Some(XPathErrorCode::Xpdy0050),
            "{source}"
        );
    }
    // On a tree rooted at a document node, too, `treat as` only drops the node.
    let tree = Tree::parse_str(r#"<r><item x="1"/><item x="a"/></r>"#)?;
    let context = compile("item[(@x treat as xs:integer) > 0]")?;
    assert!(matched(&context, &tree)?.is_empty());
    Ok(())
}

#[test]
fn a_path_from_a_call_a_pattern_may_start_with_is_taken_apart() -> TestResult {
    let tree = Tree::parse_str(
        r#"<r><list xml:id="a"><item n="1"/><item n="x"/><item n="3"/></list><list xml:id="b"><item n="4"/></list></r>"#,
    )?;
    let good = ["/r[1]/list[1]/item[1]", "/r[1]/list[1]/item[3]"];
    // XSLT 1.0 and 2.0 admit `id()` and `key()` at the head of a path, XSLT 3.0 `doc`, `id`,
    // `element-with-id`, `key` and `root`: the path is matched step by step from the call, so an
    // error drops only the item it is raised for.
    let mut cases = vec![(
        ContextRules::Xslt2,
        XPathVersion::XPath20,
        "id('a')/item[xs:integer(@n) > 0]",
    )];
    for source in [
        "id('a')/item[xs:integer(@n) > 0]",
        "(: c :) id('a') (: d :) /item[xs:integer(@n) > 0]",
        "element-with-id('a')/item[xs:integer(@n) > 0]",
        "root()/r/list[1]/item[xs:integer(@n) > 0]",
        "id($a)/item[xs:integer(@n) > 0]",
    ] {
        cases.push((ContextRules::Xslt3, XPathVersion::XPath30, source));
    }
    let base = base(&tree, &[("a", "'a'")])?;
    for (rules, version, source) in cases {
        let context = compile_under(source, &rules, version, &scope(&["a"]))?;
        assert_eq!(
            kinds(&context),
            ["selecting, else steps"],
            "{source} under {rules:?}"
        );
        assert_eq!(
            paths(&matched_with(&context, &tree, &base)?),
            good,
            "{source} under {rules:?}"
        );
        let with_current = format!("{source}[. is current()]");
        let context = compile_under(&with_current, &rules, version, &scope(&["a"]))?;
        assert_eq!(kinds(&context), ["steps"], "{with_current}");
        assert_eq!(
            paths(&matched_with(&context, &tree, &base)?),
            good,
            "{with_current}"
        );
    }
    // Any other call at the head of a path is evaluated from every node, as `root(.)//(EE)` says,
    // and not taken apart: an error raised while it is evaluated drops every node it would select.
    for (rules, version, source) in [
        (
            ContextRules::Xslt3,
            XPathVersion::XPath30,
            "exactly-one(//list[1])/item[xs:integer(@n) > 0]",
        ),
        (
            ContextRules::Xslt3,
            XPathVersion::XPath30,
            "id(string(@ref))/item[xs:integer(@n) > 0]",
        ),
        (
            ContextRules::Xslt2,
            XPathVersion::XPath20,
            "root()/r/list[1]/item[xs:integer(@n) > 0]",
        ),
    ] {
        let context = compile_under(source, &rules, version, &[])?;
        assert_eq!(kinds(&context), ["selecting"], "{source} under {rules:?}");
        assert!(
            matched(&context, &tree)?.is_empty(),
            "{source} under {rules:?}"
        );
    }
    // Under the XSLT 1.0 bindings `id()` starts a path too.
    let context = compile_under(
        "id('b')/item",
        &ContextRules::Xslt1("`xslt`".to_owned()),
        XPathVersion::XPath10,
        &[],
    )?;
    assert_eq!(paths(&matched(&context, &tree)?), ["/r[1]/list[2]/item[1]"]);
    Ok(())
}

#[test]
fn a_rooted_operand_less_one_that_goes_down_is_what_remains_of_it() -> TestResult {
    // `I except D` with a rooted `I` and a `D` whose first step goes down from the node it is
    // applied to: on a tree rooted at a document node some node has nothing `D` can reach, so
    // `root(.)//(I except D)` is `I`. Checked against the definition on trees where `D` reaches
    // something from every element.
    let documents = [
        "<r/>",
        r#"<r x="1"/>"#,
        "<r>text</r>",
        r#"<r x="1"><r x="1"><r x="1"><b x="1"/></r></r></r>"#,
        r#"<r xmlns:p="urn:p" x="1"><b x="2"><b/></b><c x="1">t<b x="3"/></c></r>"#,
    ];
    let patterns = [
        "$v except b",
        "$v except *",
        "$v except @x",
        "$v except @*",
        "$v except namespace::*",
        "$v except descendant::*",
        "$v except node()",
        "$v except */b",
        "//b except b",
        "//* except *",
        "//@x except @x",
        "//node() except node()",
        "id('a') except b",
    ];
    let variables = scope(&["v"]);
    let mut compared = 0usize;
    for (rules, version) in [
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::Xslt2, XPathVersion::XPath20),
        (ContextRules::XPath, XPathVersion::XPath31),
    ] {
        for pattern in patterns {
            let context = compile_under(pattern, &rules, version, &variables)?;
            for document in documents {
                let tree = Tree::parse_str(document)?;
                let base = base(&tree, &[("v", "//node() | //@*")])?;
                let nodes = matched_with(&context, &tree, &base)?;
                assert_eq!(
                    paths(&nodes),
                    paths(&matched_literally(pattern, &tree, &base, version)?),
                    "{pattern} under {rules:?} on {document}"
                );
                compared += nodes.len();
            }
        }
    }
    assert!(compared >= 300, "only {compared} matches compared");
    // `D` is never evaluated, so an error it would raise is not raised.
    let tree = Tree::parse_str(r#"<r><b n="x"/><c/></r>"#)?;
    let base = base(&tree, &[("v", "//c")])?;
    for (rules, version) in [
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::XPath, XPathVersion::XPath31),
    ] {
        let context = compile_under(
            "$v except b[xs:integer(@n) > 0]",
            &rules,
            version,
            &variables,
        )?;
        assert_eq!(
            paths(&matched_with(&context, &tree, &base)?),
            ["/r[1]/c[1]"],
            "{rules:?}"
        );
    }
    Ok(())
}

#[test]
fn a_step_after_a_double_slash_is_matched_on_a_deep_chain() -> TestResult {
    let depth = 1500;
    let document = format!(
        "<list>{}{}</list>",
        r#"<item k="a">"#.repeat(depth),
        "</item>".repeat(depth)
    );
    let tree = Tree::parse_str(&document)?;
    let context = compile("list//item[@k = current()/@k]")?;
    assert_eq!(kinds(&context), ["steps"]);
    assert_eq!(matched(&context, &tree)?.len(), depth);
    let context = compile("item//item[@k = current()/@k]")?;
    assert_eq!(matched(&context, &tree)?.len(), depth - 1);
    assert!(matched(&compile("nosuch//item[@k = current()/@k]")?, &tree)?.is_empty());
    Ok(())
}

/// The ways this test puts `comment` between two tokens of `pattern`: once at each place it knows
/// to be between two tokens — either end, each space outside a string literal, and just inside
/// each bracket and each parenthesis that holds something — and once at all of them together.
fn commented(pattern: &str, comment: &str) -> Vec<String> {
    let characters: Vec<(usize, char)> = pattern.char_indices().collect();
    let character = |index: Option<usize>| {
        index
            .and_then(|index| characters.get(index))
            .map(|&(_, found)| found)
    };
    let mut places = vec![0, pattern.len()];
    let mut quote: Option<char> = None;
    for (index, &(offset, found)) in characters.iter().enumerate() {
        if let Some(open) = quote {
            if found == open {
                quote = None;
            }
            continue;
        }
        let next = character(Some(index + 1));
        let previous = character(index.checked_sub(1));
        match found {
            '\'' | '"' => quote = Some(found),
            ' ' => places.push(offset),
            '[' => places.push(offset + 1),
            ']' => places.push(offset),
            '(' if !matches!(next, Some(')' | ':')) => places.push(offset + 1),
            ')' if !matches!(previous, Some('(' | ':')) => places.push(offset),
            _ => {}
        }
    }
    places.sort_unstable();
    places.dedup();
    let mut variants: Vec<String> = places
        .iter()
        .map(|&place| format!("{}{comment}{}", &pattern[..place], &pattern[place..]))
        .collect();
    let mut everywhere = String::new();
    let mut last = 0;
    for &place in &places {
        everywhere.push_str(&pattern[last..place]);
        everywhere.push_str(comment);
        last = place;
    }
    everywhere.push_str(&pattern[last..]);
    variants.push(everywhere);
    variants
}

#[test]
fn a_comment_changes_nothing_wherever_it_stands() -> TestResult {
    let documents = [
        r#"<r><a/><b/><x><a x="1"/><b/><y><b x="1" y="2"/><a/></y></x><a x="2"/><c><d/></c></r>"#,
        r#"<r xmlns:p="urn:p">text<!--c--><?pi d?><a x="1" y="1">more<b/></a><b x="2"/><c><a/><d x="1"/></c></r>"#,
    ];
    // Each pattern, and whether its matches are those of the definition read literally — not so
    // for `.`, which is the root here, and for a leading `document-node()` test, which the
    // definition adjusts.
    let patterns = [
        ("a union b", true),
        ("a union //b", true),
        ("a | b[@x]", true),
        ("* except b", true),
        ("//* except b", true),
        ("$v except b", true),
        ("$v intersect b", true),
        ("a intersect *[@x] union c except d", true),
        ("(a union b) except *[@x]", true),
        ("x/(a union b) except x/a", true),
        ("@x except @y", true),
        ("a[not(*)]", true),
        ("a[@x = '1'] | b[@x = \"2\"]", true),
        ("*[@x = current()/@x] except b", true),
        ("a[@x = current()/@x] union b", true),
        ("x//b[. is current()]", true),
        ("document-node() union a", false),
        ("a union .", false),
        ("a union ./b", false),
        ("(: c :) .[@x]", false),
    ];
    let comments = ["(: it's \"q\" ] [ ) ( | union :)", " (: (: | :) // :) "];
    let variables = scope(&["v"]);
    let mut compared = 0usize;
    for (rules, version) in [
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::Xslt2, XPathVersion::XPath20),
        (ContextRules::XPath, XPathVersion::XPath31),
    ] {
        for (pattern, literal) in patterns {
            let Ok(plain) = compile_under(pattern, &rules, version, &variables) else {
                // `current()` is not in scope under the XPath-only bindings.
                assert_eq!(rules, ContextRules::XPath, "{pattern}");
                continue;
            };
            for document in documents {
                let tree = Tree::parse_str(document)?;
                let base = base(&tree, &[("v", "//*[@x]")])?;
                let expected = paths(&matched_with(&plain, &tree, &base)?);
                for variant in comments
                    .iter()
                    .flat_map(|comment| commented(pattern, comment))
                {
                    let context = compile_under(&variant, &rules, version, &variables)?;
                    assert_eq!(kinds(&context), kinds(&plain), "{variant} under {rules:?}");
                    let nodes = paths(&matched_with(&context, &tree, &base)?);
                    assert_eq!(nodes, expected, "{variant} under {rules:?} on {document}");
                    if literal {
                        assert_eq!(
                            nodes,
                            paths(&matched_literally(&variant, &tree, &base, version)?),
                            "{variant} under {rules:?} on {document}"
                        );
                    }
                    compared += nodes.len();
                }
            }
        }
    }
    assert!(compared >= 4000, "only {compared} matches compared");
    Ok(())
}

#[test]
fn every_generated_context_matches_the_same_with_comments_anywhere() -> TestResult {
    // Every context made of two operands and an operator, under a binding of each XPath version:
    // with a comment wherever white space may stand it compiles, is matched the same way and
    // matches the same nodes as without; and, where the definition read literally applies — not
    // to `.`, which is the root here, nor to a leading `document-node()` test, which the
    // definition adjusts, nor to `union` under XPath 1.0, which joins no alternatives there — it
    // matches what the definition does.
    let operands = [
        "a",
        "b[@x]",
        "*",
        "//b",
        "$v",
        "@x",
        "x/a",
        "id('k')/b",
        ".",
        "document-node()",
        // An element named like an operator, and expressions that are no paths, from XPath 3.0.
        "union",
        "a ! .",
        "head(//b)",
    ];
    let operators = ["|", "union", "intersect", "except"];
    let document =
        r#"<r><a/><b x="1"/><x><a x="2"/><b/><y><b x="2"/></y></x><c><b/><union/></c></r>"#;
    let tree = Tree::parse_str(document)?;
    let base = base(&tree, &[("v", "//*[@x]")])?;
    let variables = scope(&["v"]);
    let comment = "(: it's \"q\" ] [ ) ( | union :)";
    let mut contexts = 0usize;
    let mut against_definition = 0usize;
    for (rules, version) in [
        (
            ContextRules::Xslt1("xslt".to_owned()),
            XPathVersion::XPath10,
        ),
        (ContextRules::Xslt3, XPathVersion::XPath30),
        (ContextRules::XPath, XPathVersion::XPath31),
    ] {
        for left in operands {
            for operator in operators {
                for right in operands {
                    let pattern = format!("{left} {operator} {right}");
                    let plain = compile_under(&pattern, &rules, version, &variables);
                    for variant in commented(&pattern, comment) {
                        let context = compile_under(&variant, &rules, version, &variables);
                        assert_eq!(context.is_ok(), plain.is_ok(), "{variant} under {rules:?}");
                        let (Ok(context), Ok(plain)) = (context, &plain) else {
                            continue;
                        };
                        assert_eq!(kinds(&context), kinds(plain), "{variant} under {rules:?}");
                        assert_eq!(
                            paths(&matched_with(&context, &tree, &base)?),
                            paths(&matched_with(plain, &tree, &base)?),
                            "{variant} under {rules:?}"
                        );
                    }
                    let Ok(plain) = plain else {
                        continue;
                    };
                    contexts += 1;
                    let literal = ![left, right]
                        .iter()
                        .any(|operand| matches!(*operand, "." | "document-node()"))
                        && version >= XPathVersion::XPath20;
                    if literal {
                        assert_eq!(
                            paths(&matched_with(&plain, &tree, &base)?),
                            paths(&matched_literally(&pattern, &tree, &base, version)?),
                            "{pattern} under {rules:?}"
                        );
                        against_definition += 1;
                    }
                }
            }
        }
    }
    assert!(contexts >= 600, "only {contexts} contexts compiled");
    assert!(
        against_definition >= 400,
        "only {against_definition} contexts checked against the definition"
    );
    Ok(())
}

#[test]
fn the_schemas_static_context_is_lent_to_each_compile_and_taken_back() -> TestResult {
    // What a rule's context compiles against as written is not copied for each context: it is
    // lent to the compile and comes back once the compile is done with, so the next context
    // compiles against the same one.
    let rules = ContextRules::Xslt2;
    let (scope, mut as_written) = pattern_scope(&[], &rules);
    for source in [
        "item",
        "a | b union c",
        "a[. is current()]",
        "(item | note)[@k]",
        "a = b",
    ] {
        compile_rule_context(
            source,
            &scope,
            &mut as_written,
            XPathVersion::XPath20,
            &rules,
        )?;
        assert!(as_written.lent.is_some(), "{source}");
    }
    // A context that does not compile consumes the one it was lent; the next is given a copy.
    assert!(
        compile_rule_context("a[", &scope, &mut as_written, XPathVersion::XPath20, &rules).is_err()
    );
    assert!(as_written.lent.is_none());
    compile_rule_context(
        "item",
        &scope,
        &mut as_written,
        XPathVersion::XPath20,
        &rules,
    )?;
    assert!(as_written.lent.is_some());
    Ok(())
}

#[test]
fn a_part_whose_names_were_not_all_read_sees_every_binding_of_the_schema() -> TestResult {
    // Every prefix a part writes is among the namespaces read off its subtree; should one not be,
    // the part is compiled against every binding of the schema, as the pattern as written is,
    // rather than failing where the pattern compiled. A part is compiled here with no namespace
    // read for it at all.
    let rules = ContextRules::Xslt3;
    let bare = current::with_current(StaticContext::new());
    let schema = bare
        .clone()
        .with_namespace("p", "urn:p")
        .with_namespace("math", "urn:m")
        .with_namespace("", "urn:d");
    let scope = RuleContextScope::new(Arc::new(SchemaScope::new(&schema, bare, [])), []);
    let compiler = PatternCompiler {
        scope: &scope,
        version: XPathVersion::XPath30,
        rules: &rules,
    };
    let compiled = compiler.compile_part("//p:a[math:b]/c", &BTreeSet::new())?;
    let tree = Tree::parse_str(
        r#"<r xmlns="urn:d" xmlns:p="urn:p" xmlns:m="urn:m"><p:a><m:b/><c/></p:a><p:a><c/></p:a></r>"#,
    )?;
    let static_context = Arc::new(schema.with_undeclared_variables());
    let base = current::focus_on(&static_context, XPathVersion::XPath30, &tree.root());
    let selected: Vec<String> = compiled
        .evaluate_to_nodes_in(&base)?
        .iter()
        .map(location_path)
        .collect();
    assert_eq!(selected.len(), 1, "{selected:?}");
    // A prefix the schema does not bind is still an error.
    let unbound = compiler.compile_part("//zz:a", &BTreeSet::new());
    assert_eq!(
        unbound.err().and_then(|error| error.code()),
        Some(XPathErrorCode::Xpst0081)
    );
    Ok(())
}
