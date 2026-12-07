//! Unit tests of the pattern compiler: the splitting of a pattern into alternatives, the
//! scanner, and which compilations take a static context.

use super::*;

#[test]
fn alternatives_split_on_the_bar_and_the_keyword() {
    assert_eq!(pattern_alternatives("a | b union c"), ["a", "b", "c"]);
    assert_eq!(pattern_alternatives("unionised"), ["unionised"]);
    assert_eq!(pattern_alternatives("(a | (b)) | c"), ["a", "b", "c"]);
    assert_eq!(pattern_alternatives("(a | b)/c"), ["(a | b)/c"]);
}

#[test]
fn an_operator_keyword_where_an_operand_starts_is_a_name() {
    for (pattern, expected) in [
        ("union", &["union"][..]),
        ("union|e", &["union", "e"]),
        ("(union)", &["union"]),
        ("union union intersect", &["union", "intersect"]),
        ("union union union", &["union", "union"]),
        ("intersect except except", &["intersect except except"]),
        ("a/union | union/a", &["a/union", "union/a"]),
        ("@union union union[except]", &["@union", "union[except]"]),
        ("/ union /*", &["/ union /*"]),
        ("(/) union (/*)", &["/", "/*"]),
        ("except | (intersect)", &["except", "intersect"]),
    ] {
        assert_eq!(pattern_alternatives(pattern), expected, "{pattern}");
    }
}

#[test]
fn top_level_splitting_respects_nesting() {
    assert_eq!(split_top_level("a|b", '|'), ["a", "b"]);
    assert_eq!(split_top_level("a[b|c]|d", '|'), ["a[b|c]", "d"]);
    assert_eq!(split_top_level("'a|b'", '|'), ["'a|b'"]);
}

#[test]
fn a_bare_dot_is_a_predicate_pattern_of_arity_zero() {
    assert_eq!(predicate_pattern_arity("."), Some(0));
    assert_eq!(predicate_pattern_arity("  .  "), Some(0));
    assert_eq!(predicate_pattern_arity(". (: comment :)"), Some(0));
    assert_eq!(predicate_pattern_arity(".[a]"), Some(1));
    assert_eq!(predicate_pattern_arity(".[a][b]"), Some(2));
    // A dot that only *starts* a path is not a predicate pattern.
    assert_eq!(predicate_pattern_arity(".."), None);
    assert_eq!(predicate_pattern_arity("./a"), None);
    assert_eq!(predicate_pattern_arity("a"), None);
}

#[test]
fn balanced_scanning_handles_quotes() {
    let mut scanner = Scanner::new("('a)b', 2)rest");
    assert_eq!(scanner.balanced('(', ')').as_deref(), Some("'a)b', 2"));
    assert_eq!(scanner.name(), "rest");
}

#[test]
fn a_pattern_that_evaluates_nothing_holds_no_static_context() {
    let env = StaticEnv::new(crate::compile::XsltVersion::V30);
    for source in [
        "e",
        "chapter/title",
        "a//b",
        "@id",
        "/",
        "/doc/e",
        "* | text()",
        "(e | f)",
        "child :: e",
        "processing-instruction('pi')",
        "element(e)",
        "document-node(element(e))",
    ] {
        let pattern = Pattern::compile(source, &env).expect("the pattern compiles");
        assert!(pattern.static_context().is_none(), "{source}");
    }
    // Compiling such a pattern does not build the environment's static context either, so a
    // template rule with a plain pattern costs what its body costs and nothing more.
    assert!(!env.has_cached_context());
}

#[test]
fn patterns_written_under_one_environment_share_its_static_context() {
    let env = StaticEnv::new(crate::compile::XsltVersion::V30);
    // As `xsl:number` would compile its `count` and `from`: two patterns on one element.
    let count = Pattern::compile("item[@kind = 'x']", &env).expect("the pattern compiles");
    let from = Pattern::compile("key('k', 'v') | $start | e except f", &env)
        .expect("the pattern compiles");
    let predicate_pattern =
        Pattern::compile(".[. instance of xs:string]", &env).expect("the pattern compiles");
    let shared = env.xpath_context();
    for (label, pattern) in [
        ("count", &count),
        ("from", &from),
        ("predicate pattern", &predicate_pattern),
    ] {
        let held = pattern
            .static_context()
            .expect("the pattern holds a static context");
        assert!(Arc::ptr_eq(held, &shared), "{label}");
    }
}
