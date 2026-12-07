//! Tests of [`super`]: the readings of a pattern's syntax tree and the splits of its text.

use super::*;
use oxixml_xpath::{CompiledXPath, StaticContext, XPath, XPathError};

/// `text` compiled under `version`, with any variable and `current()`'s absence allowed for.
fn compile_in(text: &str, version: XPathVersion) -> Result<CompiledXPath, XPathError> {
    XPath::compile(
        text,
        version,
        StaticContext::new().with_undeclared_variables(),
    )
}

fn compile(text: &str) -> Result<CompiledXPath, XPathError> {
    compile_in(text, XPathVersion::XPath30)
}

#[test]
fn the_trailing_predicates_are_split_off_their_step() {
    assert_eq!(
        split_trailing_predicates("a/b[x][y]"),
        Some(("a/b", vec!["x", "y"]))
    );
    assert_eq!(
        split_trailing_predicates("item [ a = ']' ] [\"[\"]"),
        Some(("item ", vec![" a = ']' ", "\"[\""]))
    );
    assert_eq!(
        split_trailing_predicates("a[b[c]]/d[e(: ] :)]"),
        Some(("a[b[c]]/d", vec!["e(: ] :)"]))
    );
    assert_eq!(
        split_trailing_predicates("Q{urn:x[}a[1]"),
        Some(("Q{urn:x[}a", vec!["1"]))
    );
    assert_eq!(
        split_trailing_predicates("a['it''s'][2]"),
        Some(("a", vec!["'it''s'", "2"]))
    );
    // A comment is white space, wherever it stands and whatever it holds.
    assert_eq!(
        split_trailing_predicates("a[x](: c :)"),
        Some(("a", vec!["x"]))
    );
    assert_eq!(
        split_trailing_predicates("a[x] (: ] [ 'it's :) [y](: (: | :) :)"),
        Some(("a", vec!["x", "y"]))
    );
    // Not a trailing group: something follows it.
    assert_eq!(split_trailing_predicates("a[x]/b"), None);
    assert_eq!(split_trailing_predicates("a[x] 'b'"), None);
    // Unbalanced or unterminated.
    assert_eq!(split_trailing_predicates("a[x"), None);
    assert_eq!(split_trailing_predicates("a[x)]"), None);
    assert_eq!(split_trailing_predicates("a['x]"), None);
    assert_eq!(split_trailing_predicates("a[x](: c"), None);
}

#[test]
fn a_path_is_split_at_its_top_level_slashes() {
    let split = |text| split_path(text).map(|path| (path.head, path.steps));
    assert_eq!(
        split("//item[p]/sub"),
        Some((None, vec![(true, "item[p]"), (false, "sub")]))
    );
    assert_eq!(
        split("/r / list//item"),
        Some((None, vec![(false, "r"), (false, "list"), (true, "item")]))
    );
    assert_eq!(split("$v[1]//x"), Some((Some("$v[1]"), vec![(true, "x")])));
    assert_eq!(split(".//x"), Some((Some("."), vec![(true, "x")])));
    assert_eq!(split("/"), Some((None, vec![])));
    assert_eq!(split("$v"), Some((Some("$v"), vec![])));
    // A slash nested in a predicate, a string, a comment or a braced URI is not a separator.
    assert_eq!(
        split("//a[b/c = '/'](: / :)/Q{urn:/x}d"),
        Some((
            None,
            vec![(true, "a[b/c = '/'](: / :)"), (false, "Q{urn:/x}d")]
        ))
    );
    // Comments before the first separator start no rooted path.
    assert_eq!(split("(: c :) //x"), Some((None, vec![(true, "x")])));
    assert_eq!(
        split("$v (: c :)/x"),
        Some((Some("$v (: c :)"), vec![(false, "x")]))
    );
    assert_eq!(split("/ (: c :)"), Some((None, vec![])));
    // Malformed.
    assert_eq!(split("//a/"), None);
    assert_eq!(split("//a/(: c :)"), None);
    assert_eq!(split("///a"), None);
    assert_eq!(split("//a[/b"), None);
}

#[test]
fn the_alternatives_are_split_at_the_top_level_bars() {
    assert_eq!(split_alternatives("a | b|c"), Some(vec!["a ", " b", "c"]));
    // A bar in a comment, a string, a braced URI or brackets separates nothing, whatever
    // else the comment holds.
    assert_eq!(
        split_alternatives("a (: it's :) | b"),
        Some(vec!["a (: it's :) ", " b"])
    );
    assert_eq!(
        split_alternatives("a(: ) :)[b | c]"),
        Some(vec!["a(: ) :)[b | c]"])
    );
    assert_eq!(
        split_alternatives("@k intersect @*(: ] ) :)[. is current()(: | :)]"),
        Some(vec!["@k intersect @*(: ] ) :)[. is current()(: | :)]"])
    );
    assert_eq!(
        split_alternatives("a[. = '|'] | Q{urn:|}b | (c | d) | e(: (: | :) | :)"),
        Some(vec![
            "a[. = '|'] ",
            " Q{urn:|}b ",
            " (c | d) ",
            " e(: (: | :) | :)"
        ])
    );
    // `||` is string concatenation.
    assert_eq!(
        split_alternatives("a[@x || 'y' = 'z'] | b || c"),
        Some(vec!["a[@x || 'y' = 'z'] ", " b || c"])
    );
    // Unbalanced or unterminated.
    assert_eq!(split_alternatives("a | (b"), None);
    assert_eq!(split_alternatives("a | b (: c"), None);
    assert_eq!(split_alternatives("a | 'b"), None);
}

#[test]
fn the_prefixes_are_found_outside_strings_and_comments() {
    assert_eq!(
        prefixes("x:item[@y:a = 'z:b'] | x:* (: w:c :) | f:g(Q{urn:v}d) | child::e"),
        ["x", "y", "x", "f"]
    );
    assert_eq!(prefixes("*:item | a:b:c"), ["a"]);
    assert!(prefixes("item").is_empty());
}

#[test]
fn a_predicate_pattern_is_dot_and_predicates() -> Result<(), XPathError> {
    let tree = |text: &str| {
        compile(text).map(|compiled| is_predicate_pattern(text, compiled.syntax_tree()))
    };
    assert!(tree(".")?);
    assert!(tree(".[@a][1]")?);
    assert!(tree("(: c :) . (: d :) [@a]")?);
    assert!(!tree(".//a")?);
    assert!(!tree("./a")?);
    assert!(!tree("(.)/a")?);
    // `.` in parentheses is no predicate pattern, though its tree is the same as one's.
    assert!(!tree("(.)")?);
    assert!(!tree("(.)[@a]")?);
    assert!(!tree("..")?);
    Ok(())
}

#[test]
fn a_set_operation_is_split_where_its_operators_stand() {
    use BinaryOp::{Except, Intersect, Union};
    let split = |text| {
        split_set_operators(text).map(|split| {
            let SetOperands {
                operands,
                operators,
                ..
            } = split;
            (operands, operators)
        })
    };
    assert_eq!(
        split("a union b except c"),
        Some((vec!["a", "b", "c"], vec![Union, Except]))
    );
    assert_eq!(
        split("*[@k] intersect //b(: union :)"),
        Some((vec!["*[@k]", "//b(: union :)"], vec![Intersect]))
    );
    // A comment is white space beside an operator too.
    assert_eq!(
        split("a union (: every b :) //b"),
        Some((vec!["a", "(: every b :) //b"], vec![Union]))
    );
    assert_eq!(
        split("a intersect(: all of them :)//a"),
        Some((vec!["a", "(: all of them :)//a"], vec![Intersect]))
    );
    // A name where an operand starts: at the start, after `/`, `@`, `$`, `::` or an operator.
    assert_eq!(
        split("r/union union b"),
        Some((vec!["r/union", "b"], vec![Union]))
    );
    assert_eq!(
        split("union union union"),
        Some((vec!["union", "union"], vec![Union]))
    );
    assert_eq!(
        split("@except except $intersect intersect child::union"),
        Some((
            vec!["@except", "$intersect", "child::union"],
            vec![Except, Intersect]
        ))
    );
    assert_eq!(split("/ union /*"), Some((vec!["/ union /*"], vec![])));
    // An operator after a group, a string, `*` or a braced name; none inside them.
    assert_eq!(
        split("(a union b)[1] except x:*"),
        Some((vec!["(a union b)[1]", "x:*"], vec![Except]))
    );
    assert_eq!(
        split("* except 'except' union Q{urn:union}union union b"),
        Some((
            vec!["*", "'except'", "Q{urn:union}union", "b"],
            vec![Except, Union, Union]
        ))
    );
    // A name that only contains an operator.
    assert_eq!(
        split("a-union union union.b"),
        Some((vec!["a-union", "union.b"], vec![Union]))
    );
    // Words as the XPath lexer reads them: `.`, `..` and `-` end before a name, a name goes on
    // through `.` and `-`, and a number is an operand.
    assert_eq!(split(".union b"), Some((vec![".", "b"], vec![Union])));
    assert_eq!(split("..union b"), Some((vec!["..", "b"], vec![Union])));
    assert_eq!(
        split("-union union b"),
        Some((vec!["-union", "b"], vec![Union]))
    );
    assert_eq!(
        split("x.union union b"),
        Some((vec!["x.union", "b"], vec![Union]))
    );
    assert_eq!(split("x-union"), Some((vec!["x-union"], vec![])));
    assert_eq!(
        split("1 union .5 except 2.5e1"),
        Some((vec!["1", ".5", "2.5e1"], vec![Union, Except]))
    );
    // An operand missing, or brackets that do not balance.
    assert_eq!(split("a union"), None);
    assert_eq!(split("a union (b"), None);
}

/// The `union`, `intersect` and `except` operators at the top of `tree`, in the order they
/// stand in its text, if no operand of theirs is a parenthesized set operation.
fn operators_in(tree: &Expr) -> Vec<BinaryOp> {
    match tree {
        Expr::Binary {
            op: op @ (BinaryOp::Union | BinaryOp::Intersect | BinaryOp::Except),
            left,
            right,
        } => {
            let mut operators = operators_in(left);
            operators.push(*op);
            operators.extend(operators_in(right));
            operators
        }
        _ => Vec::new(),
    }
}

#[test]
fn the_scan_finds_an_operator_where_the_parser_reads_one() -> Result<(), XPathError> {
    for text in [
        "/ union /*",
        "/ except /*",
        "/ intersect /*",
        "/ union",
        "/ * union b",
        "/ union /* union b",
        "a union / union /*",
        "a intersect / union /*",
        "a union /",
        "(/) union /*",
        "(/) union (/*)",
        "union",
        "union union union",
        "except except except",
        "* except except",
        "union intersect *[except]",
        "a/union",
        "union/a",
        "@except",
        "intersect[except]",
        "a[union union b]",
        "@union union @except",
        "child::union union b",
        "union/union union union/union",
        "$union union except",
        "current",
        "current/current",
        "current intersect //a",
        ".union b",
        "..union b",
        "-union union b",
        "union.x union b",
        "x-union union b",
        "1 union b",
        ".5 union b",
        "-1 union b",
        "'union' union b",
        "Q{urn:x}union union b",
        "a (: union :) union b",
        "a union (: b union :) c",
        "a union b except c intersect d",
    ] {
        for version in [
            XPathVersion::XPath20,
            XPathVersion::XPath30,
            XPathVersion::XPath31,
        ] {
            // A braced URI is XPath 3.0's.
            if matches!(version, XPathVersion::XPath20) && text.contains("Q{") {
                continue;
            }
            let tree = compile_in(text, version)?;
            assert_eq!(
                split_set_operators(text).map(|split| split.operators),
                Some(operators_in(tree.syntax_tree())),
                "{text} under {version:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_parenthesized_expression_is_one_pair_of_parentheses() {
    assert!(is_parenthesized("(a union b)"));
    assert!(is_parenthesized(" ((a) except (b)) "));
    assert!(is_parenthesized("(: c :) (a union b) (: d :)"));
    assert!(!is_parenthesized("(a) except (b)"));
    assert!(!is_parenthesized("(a union b)[1]"));
    assert!(!is_parenthesized("(: c :) a"));
    assert!(!is_parenthesized("(: x :) a union (b)"));
    assert!(!is_parenthesized(""));
}

#[test]
fn what_starts_a_path_decides_whether_it_is_rooted() -> Result<(), XPathError> {
    use XPathVersion::{XPath10, XPath20, XPath30};
    for (text, version, rooted, from_root) in [
        ("/a", XPath30, true, true),
        ("//a[1]/b", XPath30, true, true),
        ("(: c :) //b", XPath30, true, true),
        ("(//a)[1]/b", XPath30, true, true),
        ("$v[1]/b", XPath30, true, false),
        (".", XPath30, true, false),
        ("./b", XPath30, true, false),
        ("(: c :) .//b", XPath30, true, false),
        (". ! b", XPath30, true, false),
        // `.` is the root only as the first token: in parentheses it is the node the
        // expression is evaluated for, as its tree, the same as that of `./b`, cannot say.
        ("(.)[1]/b", XPath30, false, false),
        ("(.)/b", XPath30, false, false),
        ("(./c)/b", XPath30, false, false),
        ("(. | /a)/b", XPath30, false, true),
        ("(. | /a)", XPath30, false, true),
        ("..", XPath30, false, false),
        ("../b", XPath30, false, false),
        ("(/a | $v)/b", XPath30, true, true),
        ("($v except /a)//b", XPath30, true, true),
        ("(/a | b)/c", XPath30, false, true),
        ("(. | b)/c", XPath30, false, false),
        ("a", XPath30, false, false),
        ("a/$v", XPath30, false, false),
        ("@k", XPath30, false, false),
        ("document-node()/a", XPath30, false, false),
        // A call to a function that may start a rooted path, with literal or variable
        // arguments.
        ("id('a')/item", XPath10, true, false),
        ("id($v)//item", XPath20, true, false),
        (
            "Q{http://www.w3.org/2005/xpath-functions}id('a')",
            XPath30,
            true,
            false,
        ),
        ("doc('d.xml')//item", XPath30, true, false),
        ("element-with-id('a', $v)/b", XPath30, true, false),
        ("root()/a", XPath30, true, false),
        // Any other call, or an argument that depends on the focus.
        ("doc('d.xml')//item", XPath20, false, false),
        ("root()/a", XPath20, false, false),
        ("root(.)/a", XPath30, false, false),
        ("id(@ref)/item", XPath30, false, false),
        ("exactly-one(a)/b", XPath30, false, false),
    ] {
        let tree = compile_in(text, version)?;
        assert_eq!(
            is_rooted(text, tree.syntax_tree(), version),
            rooted,
            "{text} under {version:?}"
        );
        assert_eq!(starts_from_root(tree.syntax_tree()), from_root, "{text}");
    }
    // Only a leading `.` makes these rooted — wherever the tree puts it, as in the call an arrow
    // writes after it.
    for (text, by_dot) in [
        (".", true),
        ("./a", true),
        (". ! b", true),
        ("./b => head()", true),
        (". treat as node()", true),
        ("(. | $v)/a", false),
        ("(.)/a", false),
        ("head(./b)", false),
        ("$v/a", false),
        ("a", false),
    ] {
        let tree = compile(text)?;
        let dot = leading_dot(text, tree.syntax_tree());
        let tree = tree.syntax_tree();
        assert_eq!(
            dot.is_some_and(|dot| rooted(tree, XPath30, Some(dot))) && !rooted(tree, XPath30, None),
            by_dot,
            "{text}"
        );
    }
    // A set operation is rooted, and starts from the root, by its operands.
    for (text, rooted, from_root) in [
        ("$v except //b", true, true),
        ("/a intersect $v[1]/b union //c", true, true),
        ("$v except b", false, false),
        ("a union //b", false, true),
        ("id('x') except //b", true, true),
        ("$v intersect //(b)", true, true),
    ] {
        let tree = compile(text)?;
        assert!(is_set_operation(tree.syntax_tree()), "{text}");
        assert_eq!(
            is_rooted(text, tree.syntax_tree(), XPath30),
            rooted,
            "{text}"
        );
        assert_eq!(starts_from_root(tree.syntax_tree()), from_root, "{text}");
    }
    Ok(())
}

#[test]
fn only_a_first_step_that_goes_down_starts_downward() -> Result<(), XPathError> {
    for (text, downward) in [
        ("b", true),
        ("@x", true),
        ("namespace::*", true),
        ("descendant::b[1]", true),
        ("b/..", true),
        ("(b)[1]/c", true),
        ("b[xs:integer(@n) > 0]", true),
        ("self::b", false),
        ("descendant-or-self::b", false),
        (".//b", false),
        ("..", false),
        ("//b", false),
        ("$v/b", false),
        ("(b | c)", false),
    ] {
        let tree = compile(text)?;
        assert_eq!(starts_downward(tree.syntax_tree()), downward, "{text}");
    }
    Ok(())
}

#[test]
fn a_leading_document_node_test_is_found_past_comments() -> Result<(), XPathError> {
    for (text, offset) in [
        ("document-node()", Some(0)),
        ("document-node (element(r))/a", Some(0)),
        ("(: c :) document-node()", Some(8)),
        ("(: it's (: nested :) :)document-node()[1]", Some(23)),
        ("child::document-node()", None),
        ("(document-node())/r", None),
        ("document-node-list", None),
        ("a/document-node()", None),
    ] {
        let tree = compile(text)?;
        assert_eq!(
            leading_document_node_test(text, tree.syntax_tree()),
            offset,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn a_union_is_split_at_both_spellings_and_each_is_told_apart() {
    let split =
        |text| split_set_operators(text).map(|split| (split.operands, split.operators, split.bars));
    assert_eq!(
        split("a | b union c"),
        Some((
            vec!["a", "b", "c"],
            vec![BinaryOp::Union, BinaryOp::Union],
            vec![true, false]
        ))
    );
    assert_eq!(
        split("a union (b | c)"),
        Some((vec!["a", "(b | c)"], vec![BinaryOp::Union], vec![false]))
    );
    assert_eq!(
        split("a | b intersect c"),
        Some((
            vec!["a", "b", "c"],
            vec![BinaryOp::Union, BinaryOp::Intersect],
            vec![true, false]
        ))
    );
    // `||` is no `|`.
    assert_eq!(
        split("a || b").map(|(operands, ..)| operands.len()),
        Some(1)
    );
}

#[test]
fn a_tree_of_any_depth_is_walked_whole() -> Result<(), XPathError> {
    let terms = MAX_DEPTH + 50;
    let deep = |last: &str| {
        let mut text = String::from("item[");
        for index in 0..terms {
            text.push_str(&format!("@k = 'x{index}' or "));
        }
        text.push_str(last);
        text.push(']');
        text
    };
    let plain = compile(&deep("false()"))?;
    assert!(!within_depth(plain.syntax_tree()));
    assert!(!calls_current(plain.syntax_tree()));
    assert!(free_variables(plain.syntax_tree()).is_empty());
    let static_context =
        crate::current::with_current(StaticContext::new().with_undeclared_variables());
    let with_current = XPath::compile(
        &deep(". is current()"),
        XPathVersion::XPath30,
        static_context.clone(),
    )?;
    assert!(calls_current(with_current.syntax_tree()));
    let with_variable = XPath::compile(&deep("@k = $v"), XPathVersion::XPath30, static_context)?;
    let free: Vec<&str> = free_variables(with_variable.syntax_tree())
        .iter()
        .map(|name| name.local_name())
        .collect();
    assert_eq!(free, ["v"]);
    // A predicate too deep to compare may still be known not to read the position.
    assert!(
        matches!(plain.syntax_tree(), Expr::Step(step) if step.predicates.iter().all(is_position_independent))
    );
    Ok(())
}
#[test]
fn how_an_alternative_starts_is_read_off_its_first_token_and_its_tree() -> Result<(), XPathError> {
    for (text, leads) in [
        (".", true),
        ("./a", true),
        ("(: c :) .[x]", true),
        (". ! b", true),
        ("..", false),
        (".5", false),
        ("(.)", false),
        ("(. | a)", false),
        ("a", false),
        ("", false),
    ] {
        assert_eq!(leads_with_context_item(text), leads, "{text}");
    }
    assert_eq!(first_character("(: c :) /a"), Some('/'));
    assert_eq!(first_character("  .5 = a"), Some('.'));
    assert_eq!(first_character("(: only a comment :)"), None);
    for (text, may) in [
        ("a = b", false),
        ("/a and /b", false),
        ("- a", false),
        ("'x'", false),
        ("a || b", false),
        ("1 to 3", false),
        ("a instance of element()", false),
        ("some $x in a satisfies $x", false),
        ("a treat as element()", true),
        ("a ! b", true),
        ("head(a)", true),
        ("(a | b)", true),
        ("if (a) then b else c", true),
        ("a", true),
    ] {
        assert_eq!(
            can_select_nodes(compile(text)?.syntax_tree()),
            may,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn a_concatenation_is_found_only_at_the_top_level() {
    assert_eq!(top_level_concatenation("a || b"), Some(2));
    assert_eq!(top_level_concatenation("a |||b"), Some(2));
    assert_eq!(top_level_concatenation("a | b || c"), Some(6));
    assert_eq!(top_level_concatenation("a | | b"), None);
    assert_eq!(top_level_concatenation("(a || b)"), None);
    assert_eq!(top_level_concatenation("a[b || c]"), None);
    assert_eq!(top_level_concatenation("'||' | b"), None);
    assert_eq!(top_level_concatenation("a (: || :) | b"), None);
}

#[test]
fn the_variables_free_in_a_tree_are_those_it_does_not_bind() -> Result<(), XPathError> {
    let free = |text: &str| -> Result<Vec<String>, XPathError> {
        Ok(free_variables(compile(text)?.syntax_tree())
            .iter()
            .map(|name| name.local_name().to_owned())
            .collect())
    };
    assert_eq!(free("a[@k = $g or @n = $g]")?, ["g"]);
    assert_eq!(free("a[some $x in @k satisfies $x = $g]")?, ["g"]);
    // A binding's value sees only the bindings before it.
    assert_eq!(free("for $x in $x, $y in $x return $y")?, ["x"]);
    assert_eq!(free("a[let $v := 1 return $v][$v]")?, ["v"]);
    assert_eq!(free("a[function($p) { $p + $q }(1)]")?, ["q"]);
    // A chain far deeper than the native stack is walked without following it.
    let deep = vec!["@n = $g"; 20_000].join(" or ");
    assert_eq!(free(&format!("a[{deep}]"))?, ["g"]);
    Ok(())
}

#[test]
fn the_namespaces_of_the_names_of_a_tree_are_read_off_it() -> Result<(), XPathError> {
    let context = StaticContext::new()
        .with_namespace("p", "urn:p")
        .with_namespace("q", "urn:q")
        .with_default_element_namespace("urn:d")
        .with_undeclared_variables();
    let namespaces = |text: &str| -> Result<Vec<String>, XPathError> {
        let compiled = XPath::compile(text, XPathVersion::XPath30, context.clone())?;
        let mut found = BTreeSet::new();
        namespaces_in(compiled.syntax_tree(), &mut found);
        Ok(found.into_iter().collect())
    };
    assert_eq!(namespaces("child::p:a[parent::q:*]")?, ["urn:p", "urn:q"]);
    assert_eq!(namespaces("a/@p:k")?, ["urn:d", "urn:p"]);
    assert_eq!(namespaces("*:a | Q{urn:x}b")?, ["urn:x"]);
    assert_eq!(
        namespaces("a[. instance of element(p:b)]")?,
        ["urn:d", "urn:p"]
    );
    assert_eq!(
        namespaces("@k cast as xs:integer")?,
        [oxixml_xpath::XSD_NAMESPACE]
    );
    assert_eq!(namespaces("some $p:x in @k satisfies $p:x")?, ["urn:p"]);
    Ok(())
}

#[test]
fn a_prefix_is_read_at_the_offset_the_parser_reports_it_unbound() {
    for (text, prefix) in [
        ("é[child::p:a]", "p"),
        ("ä | b[parent::q:b]", "q"),
        ("é//element(r:a)", "r"),
        ("ü[s:*]", "s"),
        ("ö[t:f()]", "t"),
        ("€[@u:k]", "u"),
    ] {
        let error = XPath::compile(text, XPathVersion::XPath30, StaticContext::new())
            .err()
            .filter(|error| error.code() == Some(oxixml_xpath::XPathErrorCode::Xpst0081));
        let offset = error.and_then(|error| error.offset());
        assert_eq!(
            offset.and_then(|offset| prefix_at(text, offset)),
            Some(prefix),
            "{text}"
        );
    }
    assert_eq!(prefix_at("child::p:a", 0), None);
    assert_eq!(prefix_at("p:a", 1), None);
    assert_eq!(prefixes("a[child::p:b]/q:c"), ["p", "q"]);
}

#[test]
fn two_trees_too_deep_to_compare_are_taken_to_be_the_same() -> Result<(), XPathError> {
    // Two trees too deep to compare are taken to be the same; one on one side only is not.
    let deep = compile(&vec!["a"; MAX_DEPTH + 10].join("/"))?;
    let other = compile(&vec!["b"; MAX_DEPTH + 10].join("/"))?;
    let shallow = compile("a/a")?;
    assert!(same_tree(deep.syntax_tree(), other.syntax_tree()));
    assert!(!same_tree(deep.syntax_tree(), shallow.syntax_tree()));
    assert!(same_tree(
        shallow.syntax_tree(),
        compile("a/a")?.syntax_tree()
    ));
    assert!(!same_tree(
        shallow.syntax_tree(),
        compile("a/b")?.syntax_tree()
    ));
    Ok(())
}
