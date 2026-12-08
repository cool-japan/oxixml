//! The XML results parser recognizes the ITS `dir` attribute by its namespace, not by its prefix.
//!
//! With the `rdf-12` feature it reads a literal's base direction from it; without, it rejects the
//! document, because reading the literal without its direction would state a different literal.
//! A `dir` attribute in another namespace is no direction at all and is ignored in every build.

use oxixml_model::{Literal, Term};
use oxixml_sparql_results::{
    QueryResultsFormat, QueryResultsParser, ReaderQueryResultsParserOutput,
};
use std::error::Error;

/// A results document whose single solution binds `?a` to `<literal {attributes}>x</literal>`,
/// with `declarations` on the root element.
fn document(declarations: &str, attributes: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#"{declarations}>
<head><variable name="a"/></head>
<results>
<result><binding name="a"><literal {attributes}>x</literal></binding></result>
</results>
</sparql>"#
    )
}

/// Parses `document` and returns the value bound to `?a`.
fn parsed(document: &str) -> Result<Term, Box<dyn Error>> {
    match QueryResultsParser::from_format(QueryResultsFormat::Xml)
        .for_reader(document.as_bytes())?
    {
        ReaderQueryResultsParserOutput::Solutions(mut solutions) => {
            let solution = solutions.next().ok_or("no solution")??;
            Ok(solution.get("a").ok_or("?a is unbound")?.clone())
        }
        ReaderQueryResultsParserOutput::Boolean(_) => Err("a boolean result".into()),
    }
}

/// The ITS namespace under prefixes other than `its`, declared on the root or on the literal.
fn its_under_other_prefixes() -> [String; 3] {
    [
        document(
            r#" xmlns:i="http://www.w3.org/2005/11/its""#,
            r#"xml:lang="ar" i:dir="rtl""#,
        ),
        document(
            "",
            r#"xmlns:dir="http://www.w3.org/2005/11/its" xml:lang="ar" dir:dir="rtl""#,
        ),
        document(
            r#" xmlns:its="http://www.w3.org/2005/11/its""#,
            r#"xml:lang="ar" its:dir="rtl""#,
        ),
    ]
}

#[cfg(feature = "rdf-12")]
#[test]
fn its_dir_is_read_under_any_prefix() -> Result<(), Box<dyn Error>> {
    let expected: Term = Literal::new_directional_language_tagged_literal(
        "x",
        "ar",
        oxixml_model::BaseDirection::Rtl,
    )?
    .into();
    for document in its_under_other_prefixes() {
        assert_eq!(parsed(&document)?, expected, "{document}");
    }
    Ok(())
}

#[cfg(not(feature = "rdf-12"))]
#[test]
fn its_dir_is_rejected_under_any_prefix() {
    for document in its_under_other_prefixes() {
        let error = parsed(&document).expect_err("a direction this build cannot read");
        assert!(
            error
                .to_string()
                .contains("only supported when the `rdf-12` feature is enabled"),
            "{document}: {error}"
        );
    }
}

/// `its:dir` with `its` bound to another namespace, and a `dir` attribute in no namespace, are
/// not the ITS attribute: the literal is an ordinary language-tagged string in every build.
#[test]
fn a_dir_attribute_in_another_namespace_is_ignored() -> Result<(), Box<dyn Error>> {
    let expected: Term = Literal::new_language_tagged_literal("x", "ar")?.into();
    for document in [
        document(
            r#" xmlns:its="urn:not-its""#,
            r#"xml:lang="ar" its:dir="rtl""#,
        ),
        document("", r#"xmlns:its="urn:not-its" xml:lang="ar" its:dir="rtl""#),
        document("", r#"xml:lang="ar" dir="rtl""#),
    ] {
        assert_eq!(parsed(&document)?, expected, "{document}");
    }
    Ok(())
}

/// A binding declared on an inner element goes out of scope with it.
#[test]
fn a_namespace_binding_ends_with_its_element() -> Result<(), Box<dyn Error>> {
    let document = r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#" xmlns:its="urn:not-its">
<head><variable name="a"/></head>
<results>
<result xmlns:its="http://www.w3.org/2005/11/its"><binding name="a"><literal xml:lang="ar">x</literal></binding></result>
<result><binding name="a"><literal xml:lang="ar" its:dir="rtl">y</literal></binding></result>
</results>
</sparql>"#;
    let ReaderQueryResultsParserOutput::Solutions(solutions) =
        QueryResultsParser::from_format(QueryResultsFormat::Xml).for_reader(document.as_bytes())?
    else {
        return Err("a boolean result".into());
    };
    let values: Vec<Term> = solutions
        .map(|solution| -> Result<Term, Box<dyn Error>> {
            Ok(solution?.get("a").ok_or("?a is unbound")?.clone())
        })
        .collect::<Result<_, _>>()?;
    let expected: [Term; 2] = [
        Literal::new_language_tagged_literal("x", "ar")?.into(),
        Literal::new_language_tagged_literal("y", "ar")?.into(),
    ];
    assert_eq!(values, expected);
    Ok(())
}

/// Reads `document` to its end, answering one line per item: the solution's bindings, or the
/// error, or the boolean.
fn outcomes(document: &str) -> Vec<String> {
    match QueryResultsParser::from_format(QueryResultsFormat::Xml).for_reader(document.as_bytes()) {
        Ok(ReaderQueryResultsParserOutput::Solutions(solutions)) => solutions
            .map(|solution| match solution {
                Ok(solution) => solution
                    .iter()
                    .map(|(variable, value)| format!("{variable}={value}"))
                    .collect::<Vec<_>>()
                    .join(" "),
                Err(error) => format!("error: {error}"),
            })
            .collect(),
        Ok(ReaderQueryResultsParserOutput::Boolean(value)) => vec![format!("boolean {value}")],
        Err(error) => vec![format!("error: {error}")],
    }
}

/// Asserts that `document` reads as `expected`, an error line matching by its start.
fn assert_outcomes(document: &str, expected: &[&str]) {
    let actual = outcomes(document);
    assert_eq!(actual.len(), expected.len(), "{actual:?}\n{document}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            actual.starts_with(expected),
            "{actual} vs {expected}\n{document}"
        );
    }
}

/// Namespace declarations are not checked against the constraints of Namespaces in XML: a
/// document that breaks them, or that declares many prefixes, is read as it always was, and a
/// declaration never costs a solution or adds an error.
mod namespace_declarations {
    use super::assert_outcomes;

    const HEAD_XY: &str = r#"<head><variable name="x"/><variable name="y"/></head>"#;

    fn sparql(declarations: &str, body: &str) -> String {
        format!(
            r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#"{declarations}>{body}</sparql>"#
        )
    }

    #[test]
    fn a_rebound_xml_prefix_on_a_value_element_costs_nothing() {
        let document = sparql(
            "",
            &format!(
                r#"{HEAD_XY}<results><result><binding name="y"><literal>first</literal></binding><binding name="x"><bnode xmlns:xml="urn:bad">b0</bnode></binding></result><result><binding name="x"><literal>second</literal></binding></result></results>"#
            ),
        );
        assert_outcomes(&document, &[r#"?x=_:b0 ?y="first""#, r#"?x="second""#]);
    }

    #[test]
    fn declarations_breaking_the_namespace_constraints_are_read_as_written() {
        for body in [
            r#"<results><result xmlns:xml="urn:bad"><binding name="x"><literal>a</literal></binding><binding name="y"><literal>a2</literal></binding></result><result><binding name="x"><literal>b</literal></binding></result><result><binding name="y"><literal>c</literal></binding></result></results>"#,
            r#"<results><result><binding name="x" xmlns:xmlns="urn:x"><literal>a</literal></binding><binding name="y"><literal>a2</literal></binding></result><result><binding name="x"><literal>b</literal></binding></result><result><binding name="y"><literal>c</literal></binding></result></results>"#,
            r#"<results><result><binding name="x"><literal xmlns:xml="urn:bad">a</literal></binding><binding name="y"><literal>a2</literal></binding></result><result><binding name="x"><literal>b</literal></binding></result><result><binding name="y"><literal>c</literal></binding></result></results>"#,
        ] {
            let document = sparql("", &format!("{HEAD_XY}{body}"));
            assert_outcomes(&document, &[r#"?x="a" ?y="a2""#, r#"?x="b""#, r#"?y="c""#]);
        }
        let document = sparql(
            "",
            &format!(
                r#"{HEAD_XY}<results><result><binding name="x"><uri xmlns:p="http://www.w3.org/2000/xmlns/">http://e/a</uri></binding><binding name="y"><literal>a2</literal></binding></result><result><binding name="y"><literal>b</literal></binding></result></results>"#
            ),
        );
        assert_outcomes(&document, &[r#"?x=<http://e/a> ?y="a2""#, r#"?y="b""#]);
        let document = sparql(
            "",
            r#"<head><variable name="x"/></head><results xmlns:xml="urn:bad"><result><binding name="x"><literal>a</literal></binding></result></results>"#,
        );
        assert_outcomes(&document, &[r#"?x="a""#]);
    }

    #[test]
    fn misbound_reserved_prefixes_on_the_root_are_read_as_written() {
        let body = r#"<head><variable name="x"/></head><results><result><binding name="x"><literal>v</literal></binding></result></results>"#;
        for declarations in [
            r#" xmlns:x="http://www.w3.org/XML/1998/namespace""#,
            r#" xmlns:xmlns="urn:x""#,
        ] {
            assert_outcomes(&sparql(declarations, body), &[r#"?x="v""#]);
        }
        let document = sparql(
            "",
            r#"<head><variable name="x"/></head><results><result><binding name="x" xmlns:xml="urn:not-xml"><literal>v</literal></binding></result></results>"#,
        );
        assert_outcomes(&document, &[r#"?x="v""#]);
        let document = sparql(
            r#" xmlns:x="http://www.w3.org/XML/1998/namespace""#,
            "<head/><boolean>true</boolean>",
        );
        assert_outcomes(&document, &["boolean true"]);
    }

    #[test]
    fn any_number_of_declarations_is_read() {
        for count in [256, 257, 1000] {
            let declarations: String = (1..=count)
                .map(|index| format!(r#" xmlns:n{index}="urn:n{index}""#))
                .collect();
            let document = sparql(
                &declarations,
                r#"<head><variable name="x"/></head><results><result><binding name="x"><literal>v</literal></binding></result></results>"#,
            );
            assert_outcomes(&document, &[r#"?x="v""#]);
        }
    }
}

/// A `dir` attribute whose prefix is bound to nothing, or the ITS `dir` given twice, is one error
/// in every build, and the next `<result>` is read as usual.
mod malformed_directions {
    use super::assert_outcomes;

    fn document(declarations: &str, attributes: &str) -> String {
        format!(
            r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#"{declarations}><head><variable name="x"/></head><results><result><binding name="x"><literal xml:lang="ar" {attributes}>v</literal></binding></result><result><binding name="x"><literal>next</literal></binding></result></results></sparql>"#
        )
    }

    #[test]
    fn a_dir_attribute_with_an_unbound_prefix_is_an_error() {
        for document in [
            document("", r#"its:dir="rtl""#),
            document(
                r#" xmlns:i="http://www.w3.org/2005/11/its""#,
                r#"xmlns:i="" i:dir="rtl""#,
            ),
        ] {
            assert_outcomes(
                &document,
                &["error: The prefix of the attribute", r#"?x="next""#],
            );
        }
        // A binding on an earlier `<result>` is out of scope here.
        let document = r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#"><head><variable name="x"/></head><results><result xmlns:i="http://www.w3.org/2005/11/its"><binding name="x"><literal>w</literal></binding></result><result><binding name="x"><literal xml:lang="ar" i:dir="rtl">v</literal></binding></result></results></sparql>"#;
        assert_outcomes(
            document,
            &[r#"?x="w""#, "error: The prefix of the attribute 'i:dir'"],
        );
    }

    /// Without the `rdf-12` feature a `<triple>` is one error, whatever it holds; with it, the
    /// direction of a literal inside is read.
    #[test]
    fn a_direction_inside_a_triple_term() {
        let document = r#"<?xml version="1.0"?>
<sparql xmlns="http://www.w3.org/2005/sparql-results#" xmlns:i="http://www.w3.org/2005/11/its"><head><variable name="x"/></head><results><result><binding name="x"><triple><subject><uri>http://e/s</uri></subject><predicate><uri>http://e/p</uri></predicate><object><literal xml:lang="ar" i:dir="ltr">v</literal></object></triple></binding></result><result><binding name="x"><literal>next</literal></binding></result></results></sparql>"#;
        #[cfg(feature = "rdf-12")]
        let first = r#"?x=<<( <http://e/s> <http://e/p> "v"@ar--ltr )>>"#;
        #[cfg(not(feature = "rdf-12"))]
        let first = "error: The <triple> tag is only supported when the `rdf-12` feature";
        assert_outcomes(document, &[first, r#"?x="next""#]);
    }

    #[test]
    fn the_its_dir_attribute_twice_is_an_error() {
        let document = document(
            r#" xmlns:its="http://www.w3.org/2005/11/its" xmlns:i="http://www.w3.org/2005/11/its""#,
            r#"its:dir="rtl" i:dir="ltr""#,
        );
        #[cfg(feature = "rdf-12")]
        let error = "error: The its:dir attribute is given twice";
        #[cfg(not(feature = "rdf-12"))]
        let error = "error: The its:dir attribute is only supported when the `rdf-12` feature";
        assert_outcomes(&document, &[error, r#"?x="next""#]);
    }
}
