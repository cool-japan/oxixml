//! RDF 1.2 terms on the command line, with and without the crate's `rdf-12` feature.
//!
//! ```text
//! cargo test -p oxixml-cli --test rdf_12
//! cargo test -p oxixml-cli --test rdf_12 --features rdf-12
//! ```

mod support;

use support::{TempFile, run, run_no_stdin};

const DIRECTIONAL: &[u8] = b"<http://e/s> <http://e/p> \"hello\"@en--ltr .\n";
const TRIPLE_TERM: &[u8] =
    b"<http://e/s> <http://e/p> <<( <http://e/a> <http://e/b> <http://e/c> )>> .\n";
const TRIPLE_TERM_WITH_BLANK_NODE: &[u8] =
    b"_:x <http://e/p> <<( _:x <http://e/b> <http://e/c> )>> .\n";

const DIRECTIONAL_RESULTS: &str = r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#" xmlns:its="http://www.w3.org/2005/11/its">
<head><variable name="a"/></head>
<results>
<result><binding name="a"><literal xml:lang="ar" its:dir="rtl">x</literal></binding></result>
</results>
</sparql>
"#;

/// A literal that names `rdf:dirLangString` as its datatype without a language tag is an ordinary
/// typed literal, converted to every results format in every build.
const TYPED_RESULTS: &str = r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#">
<head><variable name="a"/></head>
<results>
<result><binding name="a"><literal datatype="http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString">x</literal></binding></result>
</results>
</sparql>
"#;

#[test]
fn a_literal_merely_typed_as_directional_converts_in_every_results_format() {
    let input = TempFile::new("rdf12-typed", "srx", TYPED_RESULTS);
    for (format, expected) in [
        (
            "xml",
            r#"<literal datatype="http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString">x</literal>"#,
        ),
        (
            "json",
            r#""datatype":"http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString""#,
        ),
        ("csv", "a\r\nx\r\n"),
        (
            "tsv",
            "\"x\"^^<http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString>",
        ),
    ] {
        let (status, stdout, stderr) =
            run_no_stdin(&["convert", "--results", format, input.path()]);
        assert_eq!(status, 0, "{format}: {stderr}");
        assert!(stdout.contains(expected), "{format}: {stdout}");
    }
}

#[cfg(feature = "rdf-12")]
mod with_rdf_12 {
    use super::*;
    use support::run_bytes;

    #[test]
    fn convert_writes_both_terms_in_rdf_1_2_syntax() {
        for (input, expected) in [
            (DIRECTIONAL, "\"hello\"@en--ltr"),
            (
                TRIPLE_TERM,
                "<<( <http://e/a> <http://e/b> <http://e/c> )>>",
            ),
        ] {
            for to in ["turtle", "ntriples", "nquads", "trig"] {
                let (status, stdout, stderr) =
                    run(&["convert", "--from", "ntriples", "--to", to, "-"], input);
                assert_eq!(status, 0, "{to}: {stderr}");
                assert!(stdout.contains(expected), "{to}: {stdout}");
            }
        }
    }

    /// SPARQL 1.2 Query Language, §4.1.2 (literals with a base direction) and §4.3 (triple terms,
    /// and reified triples, which stand for a reifier of the triple term).
    #[test]
    fn sparql_parses_both_terms() {
        for (pattern, expected) in [
            ("?s ?p \"hello\"@en--ltr", "\"hello\"@en--ltr"),
            (
                "?r ?p <<( ?s <http://e/q> ?o )>>",
                "(triple ?r ?p (triple ?s <http://e/q> ?o))",
            ),
            (
                "<< ?s <http://e/q> ?o ~ ?r >> ?p ?v",
                "(triple ?r <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> \
                 (triple ?s <http://e/q> ?o))",
            ),
        ] {
            let query = format!("SELECT * WHERE {{ {pattern} }}");
            for (args, input) in [
                (["sparql", "--parse", query.as_str()], ""),
                (["sparql", "--parse", "-"], query.as_str()),
            ] {
                let (status, stdout, stderr) = run(&args, input.as_bytes());
                assert_eq!(status, 0, "{query}: {stderr}");
                assert!(stdout.contains(expected), "{query}: {stdout}");
            }
        }
    }

    #[test]
    fn convert_writes_a_direction_in_json_ld() {
        let (status, stdout, stderr) = run(
            &["convert", "--from", "ntriples", "--to", "jsonld", "-"],
            DIRECTIONAL,
        );
        assert_eq!(status, 0, "{stderr}");
        assert!(stdout.contains("\"@direction\""), "{stdout}");
    }

    #[test]
    fn convert_writes_and_reads_both_terms_in_rdf_xml() {
        for (input, expected) in [
            (DIRECTIONAL, "its:dir=\"ltr\""),
            (TRIPLE_TERM, "rdf:parseType=\"Triple\""),
        ] {
            let (status, document, stderr) = run(
                &["convert", "--from", "ntriples", "--to", "rdfxml", "-"],
                input,
            );
            assert_eq!(status, 0, "{stderr}");
            assert!(document.contains(expected), "{document}");
            let (status, stdout, stderr) = run(
                &["convert", "--from", "rdfxml", "--to", "ntriples", "-"],
                document.as_bytes(),
            );
            assert_eq!(status, 0, "{stderr}");
            assert_eq!(stdout.as_bytes(), input);
        }
    }

    #[test]
    fn convert_refuses_both_terms_in_trix() {
        for input in [DIRECTIONAL, TRIPLE_TERM] {
            let (status, stdout, stderr) = run(
                &["convert", "--from", "ntriples", "--to", "trix", "-"],
                input,
            );
            assert_eq!(status, 2);
            assert!(stdout.is_empty(), "{stdout}");
            assert!(stderr.contains("cannot convert to TriX"), "{stderr}");
        }
    }

    #[test]
    fn canon_relabels_a_blank_node_inside_a_triple_term() {
        let (status, stdout, stderr) = run(
            &["canon", "--algorithm", "rdfc10", "--from", "ntriples", "-"],
            TRIPLE_TERM_WITH_BLANK_NODE,
        );
        assert_eq!(status, 0, "{stderr}");
        assert_eq!(
            stdout,
            "_:c14n0 <http://e/p> <<( _:c14n0 <http://e/b> <http://e/c> )>> .\n"
        );
    }

    #[test]
    fn hdt_stores_both_terms() {
        for input in [DIRECTIONAL, TRIPLE_TERM] {
            let (status, hdt, stderr) =
                run_bytes(&["hdt", "build", "--from", "ntriples", "-"], input);
            assert_eq!(status, 0, "{stderr}");
            let (status, stdout, stderr) = run(&["hdt", "dump", "-"], &hdt);
            assert_eq!(status, 0, "{stderr}");
            assert_eq!(stdout.as_bytes(), input);
        }
    }

    #[test]
    fn convert_results_keeps_a_direction() {
        let input = TempFile::new("rdf12-dir", "srx", DIRECTIONAL_RESULTS);
        for (format, expected) in [
            ("xml", r#"its:dir="rtl""#),
            ("json", r#""its:dir":"rtl""#),
            ("tsv", "\"x\"@ar--rtl"),
        ] {
            let (status, stdout, stderr) =
                run_no_stdin(&["convert", "--results", format, input.path()]);
            assert_eq!(status, 0, "{format}: {stderr}");
            assert!(stdout.contains(expected), "{format}: {stdout}");
        }
    }
}

/// Without this crate's `rdf-12` feature the parsers may still read RDF 1.2, when another crate
/// of the build enables their own `rdf-12` feature (Cargo unifies features across a build). So
/// each command must either refuse the input, writing nothing to stdout, or handle the term
/// faithfully; which of the two happens depends on the build, not on this crate alone.
#[cfg(not(feature = "rdf-12"))]
mod without_rdf_12 {
    use super::*;

    /// Asserts that a run either refused its input with exit status 2 and nothing on stdout, or
    /// succeeded with exactly `faithful` on stdout.
    fn refused_or_faithful(
        what: &str,
        (status, stdout, stderr): (u8, String, String),
        faithful: &str,
    ) {
        match status {
            2 => assert!(stdout.is_empty(), "{what}: {stdout}"),
            0 => assert_eq!(stdout, faithful, "{what}"),
            _ => panic!("{what}: exit status {status}: {stderr}"),
        }
    }

    #[test]
    fn convert_and_canon_refuse_both_terms_or_keep_them() {
        for (input, canonical) in [
            (
                DIRECTIONAL,
                "<http://e/s> <http://e/p> \"hello\"@en--ltr .\n",
            ),
            (
                TRIPLE_TERM,
                "<http://e/s> <http://e/p> <<( <http://e/a> <http://e/b> <http://e/c> )>> .\n",
            ),
            (
                TRIPLE_TERM_WITH_BLANK_NODE,
                "_:c14n0 <http://e/p> <<( _:c14n0 <http://e/b> <http://e/c> )>> .\n",
            ),
        ] {
            let what = String::from_utf8_lossy(input).into_owned();
            refused_or_faithful(
                &what,
                run(
                    &["convert", "--from", "ntriples", "--to", "ntriples", "-"],
                    input,
                ),
                &String::from_utf8_lossy(input),
            );
            refused_or_faithful(
                &what,
                run(
                    &["canon", "--algorithm", "rdfc10", "--from", "ntriples", "-"],
                    input,
                ),
                canonical,
            );
        }
    }

    #[test]
    fn convert_results_refuses_a_direction_or_keeps_it() {
        let input = TempFile::new("rdf12-dir", "srx", DIRECTIONAL_RESULTS);
        let (status, stdout, stderr) = run_no_stdin(&["convert", "--results", "tsv", input.path()]);
        match status {
            2 => {
                assert!(stdout.is_empty(), "{stdout}");
                assert!(stderr.contains("`rdf-12` feature"), "{stderr}");
            }
            0 => assert_eq!(stdout, "?a\n\"x\"@ar--rtl\n"),
            _ => panic!("exit status {status}: {stderr}"),
        }
    }
}
