//! Regression tests for audited parser and serializer defects.
//!
//! Every test here reproduces a concrete input that used to be mis-parsed, wrongly accepted,
//! wrongly rejected, mis-printed or that used to abort the process.

use oxixml_sparql_syntax::{Query, SparqlParser, Update};

fn q(s: &str) -> Query {
    SparqlParser::new()
        .parse_query(s)
        .unwrap_or_else(|e| panic!("failed to parse {s:?}: {e}"))
}

fn u(s: &str) -> Update {
    SparqlParser::new()
        .parse_update(s)
        .unwrap_or_else(|e| panic!("failed to parse update {s:?}: {e}"))
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

// --- generated blank nodes never collide with user-written labels -----------

#[test]
fn anonymous_blank_node_does_not_merge_with_a_user_label() {
    // `[]` used to be named `_:g0`, silently merging with the user's `_:g0`.
    let query = q("SELECT * WHERE { _:g0 <http://e/p> 1 . [] <http://e/q> 2 }");
    let sse = query.to_sse();
    assert_eq!(count_occurrences(&sse, "_:g0 "), 1, "{sse}");
    assert!(sse.contains("(triple _:g0 <http://e/p>"), "{sse}");
    assert!(!sse.contains("(triple _:g0 <http://e/q>"), "{sse}");
}

#[test]
fn insert_data_keeps_the_anonymous_node_distinct() {
    let update = u("INSERT DATA { _:g0 <http://e/p> 1 . [] <http://e/q> 2 }");
    let printed = update.to_string();
    assert_eq!(count_occurrences(&printed, "_:g0 "), 1, "{printed}");
    assert!(printed.contains("_:g0 <http://e/p>"), "{printed}");
    assert!(!printed.contains("_:g0 <http://e/q>"), "{printed}");
}

#[test]
fn collection_cells_do_not_collide_with_a_user_label() {
    let update = u("INSERT DATA { _:g0 <http://e/p> 1 . <http://e/s> <http://e/q> (2 3) }");
    let sse = update.to_sse();
    assert_eq!(count_occurrences(&sse, "_:g0 "), 1, "{sse}");
}

#[test]
fn property_path_expansion_does_not_collide_with_a_user_label() {
    let query = q("SELECT * WHERE { _:g0 <http://e/p> 1 . ?x <http://e/a>/<http://e/b> ?y }");
    let sse = query.to_sse();
    assert_eq!(count_occurrences(&sse, "_:g0 "), 1, "{sse}");
    assert!(sse.contains("(triple _:g0 <http://e/p>"), "{sse}");
}

#[test]
fn generated_labels_stay_clear_of_every_user_label_shape() {
    // Whatever the user writes, the generated label is never one of theirs.
    for label in ["g0", "gg0", "b0", "gb0", "ggb0"] {
        let query = q(&format!(
            "SELECT * WHERE {{ _:{label} <http://e/p> 1 . [] <http://e/q> 2 }}"
        ));
        let sse = query.to_sse();
        assert_eq!(count_occurrences(&sse, &format!("_:{label} ")), 1, "{sse}");
    }
}

// --- generated variables never collide with user-written variables ----------

#[test]
fn aggregate_variable_does_not_clobber_the_user_variable() {
    let query = q("SELECT ?0 (COUNT(*) AS ?c) WHERE { ?0 ?p ?o } GROUP BY ?0");
    let sse = query.to_sse();
    // The group key stays `?0`, the count gets its own variable.
    assert!(sse.contains("(group (?0) "), "{sse}");
    assert!(!sse.contains("((count) ?0)"), "{sse}");
    assert!(!sse.contains("(extend ((?c ?0))"), "{sse}");
}

#[test]
fn user_may_name_an_aggregate_output_zero() {
    let query = q("SELECT (COUNT(*) AS ?0) WHERE { ?s ?p ?o }");
    assert!(
        query.to_sse().contains("(extend ((?0 ?"),
        "{}",
        query.to_sse()
    );
}

#[test]
fn describe_target_does_not_clash_with_a_user_variable() {
    let query = q("DESCRIBE <http://e/a> WHERE { ?0 ?p ?o }");
    assert!(matches!(query, Query::Describe(_)));
}

#[test]
fn aggregate_with_having_round_trips_through_display() {
    let query = q("SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o } HAVING(COUNT(*) > 1)");
    let printed = query.to_string();
    let again = q(&printed);
    assert!(again.to_sse().contains("(count)"), "{printed}");
}

// --- GROUP BY (?x AS ?y) ----------------------------------------------------

#[test]
fn group_by_rename_of_a_bare_variable_binds_the_variable() {
    let query = q("SELECT ?y WHERE { ?x ?p ?o } GROUP BY (?x AS ?y)");
    let sse = query.to_sse();
    assert!(sse.contains("(extend ((?y ?x))"), "{sse}");
    assert!(sse.contains("(group (?y) ()"), "{sse}");

    let query = q("SELECT ?y (COUNT(*) AS ?c) WHERE { ?x ?p ?o } GROUP BY (?x AS ?y)");
    let sse = query.to_sse();
    assert!(sse.contains("(extend ((?y ?x))"), "{sse}");
    assert!(sse.contains("(group (?y) "), "{sse}");

    // A non-variable expression keeps working.
    let query = q("SELECT ?y WHERE { ?x ?p ?o } GROUP BY (?x + 1 AS ?y)");
    assert!(
        query.to_sse().contains("(group (?y) ()"),
        "{}",
        query.to_sse()
    );
}

// --- aggregates are not allowed in FILTER / BIND / GROUP BY -----------------

#[test]
fn aggregates_are_rejected_outside_of_aggregation_contexts() {
    for query in [
        "SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o FILTER(SUM(?o) > 1) }",
        "SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o BIND(SUM(?o) AS ?x) }",
        "SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o } GROUP BY (COUNT(?o) AS ?z)",
        "SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o } GROUP BY (COUNT(?o))",
        "SELECT * WHERE { ?s ?p ?o FILTER(COUNT(*) > 1) }",
    ] {
        assert!(
            SparqlParser::new().parse_query(query).is_err(),
            "{query:?} should have been rejected"
        );
    }
}

#[test]
fn aggregates_stay_allowed_where_the_specification_permits_them() {
    // HAVING and ORDER BY are evaluated above the Group node.
    q("SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o } HAVING(COUNT(*) > 1)");
    q("SELECT ?s WHERE { ?s ?p ?o } GROUP BY ?s ORDER BY DESC(COUNT(*))");
    // A FILTER inside a nested sub-SELECT opens a new aggregation scope.
    q("SELECT * WHERE { ?s ?p ?o FILTER EXISTS { SELECT (COUNT(*) AS ?c) WHERE { ?a ?b ?d } } }");
    q("SELECT * WHERE { { SELECT (COUNT(*) AS ?c) WHERE { ?a ?b ?d } HAVING(COUNT(*) > 1) } }");
}

// --- ORDER BY on a non-projected aggregate ---------------------------------

#[test]
fn order_by_a_non_projected_aggregate_survives_serialization() {
    let query = q("SELECT ?s WHERE { ?s ?p ?o } GROUP BY ?s ORDER BY DESC(COUNT(*))");
    assert!(
        query.to_sse().contains("(order ((desc ?"),
        "{}",
        query.to_sse()
    );
    let printed = query.to_string();
    assert!(printed.contains("COUNT(*)"), "{printed}");
    // The aggregate must still be defined in the printed query, and the ordering must still be on
    // it rather than on an unbound variable.
    let again = q(&printed);
    let sse = again.to_sse();
    assert!(sse.contains("(count)"), "{printed} -> {sse}");
    assert!(sse.contains("(order ((desc ?"), "{printed} -> {sse}");
}

// --- VALUES with a repeated variable ---------------------------------------

#[test]
fn values_rejects_a_repeated_variable() {
    for query in [
        "SELECT * WHERE { VALUES (?a ?a) { (1 2) } }",
        "SELECT * WHERE { VALUES (?a ?b ?a) { (1 2 3) } }",
    ] {
        assert!(
            SparqlParser::new().parse_query(query).is_err(),
            "{query:?} should have been rejected"
        );
    }
    // Distinct variables keep working.
    let query = q("SELECT * WHERE { VALUES (?a ?b) { (1 2) } }");
    assert!(
        query.to_sse().contains("(vars ?a ?b)"),
        "{}",
        query.to_sse()
    );
}

// --- keywords follow the longest-token rule --------------------------------

#[test]
fn keyword_pairs_need_a_token_boundary() {
    for query in [
        "SELECT ?s WHERE { ?s ?p ?o } GROUPBY ?s",
        "SELECT ?s WHERE { ?s ?p ?o } ORDERBY ?s",
        "SELECT * WHERE { ?s ?p ?o FILTER(NOTEXISTS { ?s ?p ?o }) }",
        "SELECTDISTINCT ?s WHERE { ?s ?p ?o }",
        "SELECT ?s WHERE { ?s ?p ?o } ORDER BY ASC?s",
    ] {
        assert!(
            SparqlParser::new().parse_query(query).is_err(),
            "{query:?} should have been rejected"
        );
    }
    for update in [
        "INSERTDATA { <http://e/a> <http://e/b> <http://e/c> }",
        "DELETEWHERE { ?s <http://e/p> ?o }",
    ] {
        assert!(
            SparqlParser::new().parse_update(update).is_err(),
            "{update:?} should have been rejected"
        );
    }
    // The properly spaced forms still parse.
    q("SELECT ?s WHERE { ?s ?p ?o } GROUP BY ?s");
    q("SELECT ?s WHERE { ?s ?p ?o } ORDER BY ?s");
    q("SELECT * WHERE { ?s ?p ?o FILTER(NOT EXISTS { ?s ?p ?o }) }");
    q("SELECT DISTINCT ?s WHERE { ?s ?p ?o }");
    u("INSERT DATA { <http://e/a> <http://e/b> <http://e/c> }");
    u("DELETE WHERE { ?s <http://e/p> ?o }");
}

#[test]
fn a_keyword_prefix_is_still_a_prefixed_name() {
    // `VALUES:` is the `PNAME_NS` of the prefix `VALUES`, not the `VALUES` keyword.
    let query =
        q("PREFIX VALUES: <http://e/> SELECT * WHERE { <http://e/s> <http://e/p> VALUES:o }");
    assert!(
        query.to_sse().contains("<http://e/o>"),
        "{}",
        query.to_sse()
    );
}

// --- unbounded recursion ----------------------------------------------------

#[test]
fn deeply_nested_expressions_are_rejected_without_overflowing_the_stack() {
    let depth = 100_000;
    let query = format!(
        "SELECT * WHERE {{ ?s ?p ?o . FILTER({}1{}) }}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    assert!(SparqlParser::new().parse_query(&query).is_err());
}

#[test]
fn deeply_nested_group_patterns_are_rejected_without_overflowing_the_stack() {
    let depth = 100_000;
    let query = format!(
        "SELECT * WHERE {}?s ?p ?o .{}",
        "{".repeat(depth),
        "}".repeat(depth)
    );
    assert!(SparqlParser::new().parse_query(&query).is_err());
}

#[test]
fn deeply_nested_collections_and_paths_are_rejected_without_overflowing_the_stack() {
    let depth = 100_000;
    let collections = format!(
        "SELECT * WHERE {{ <http://e/s> <http://e/p> {}1{} }}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    assert!(SparqlParser::new().parse_query(&collections).is_err());

    let paths = format!(
        "SELECT * WHERE {{ ?s {}<http://e/p>{} ?o }}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    assert!(SparqlParser::new().parse_query(&paths).is_err());

    let property_lists = format!(
        "SELECT * WHERE {{ {}<http://e/p> 1{} }}",
        "[ <http://e/p> ".repeat(depth),
        "]".repeat(depth)
    );
    assert!(SparqlParser::new().parse_query(&property_lists).is_err());

    let functions = format!(
        "SELECT * WHERE {{ ?s ?p ?o FILTER({}1{}) }}",
        "ABS(".repeat(depth),
        ")".repeat(depth)
    );
    assert!(SparqlParser::new().parse_query(&functions).is_err());
}

#[test]
fn reasonable_nesting_is_still_accepted() {
    let depth = 24;
    let query = format!(
        "SELECT * WHERE {{ ?s ?p ?o . FILTER({}1{} = 1) }}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    q(&query);
    let query = format!(
        "SELECT * WHERE {}?s ?p ?o .{}",
        "{".repeat(depth),
        "}".repeat(depth)
    );
    q(&query);
}

// --- documented divergences from `spargebra`'s printed form -----------------

#[test]
fn ask_is_printed_without_an_extra_projection() {
    // Documented divergence from `spargebra`, which wraps the ASK pattern in a projection of the
    // in-scope variables. Both forms answer the same boolean.
    let query = q("ASK { ?s ?p ?o }");
    assert_eq!(query.to_sse(), "(ask (bgp (triple ?s ?p ?o)))");
    assert_eq!(query.to_string(), "ASK WHERE { ?s ?p ?o . }");
    assert_eq!(q(&query.to_string()), query);
}

#[test]
fn projected_aggregates_are_printed_flat() {
    // Documented divergence: `spargebra` prints a nested sub-SELECT with a random variable name.
    let query = q("SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o } GROUP BY ?p");
    assert_eq!(
        query.to_string(),
        "SELECT (COUNT(*) AS ?c) WHERE { ?s ?p ?o . } GROUP BY ?p"
    );
    assert_eq!(q(&query.to_string()).to_sse(), query.to_sse());
}
