//! Regression tests for the Cargo feature-unification hazard.
//!
//! Any crate of a build may enable `oxixml-model/rdf-12`, which adds triple terms and
//! directional language-tagged literals to the data model, while this crate's own `rdf-12`
//! feature stays off. These tests only exist in exactly that configuration:
//!
//! ```text
//! cargo test -p oxixml-sparql-results --features rdf-12-unification-guard
//! ```
//!
//! They feed real RDF 1.2 terms to every serializer and parser and check that no term is dropped
//! or turned into a different one: TSV writes them in RDF 1.2 syntax, XML and JSON (and CSV, for a
//! triple term) refuse the solution without writing any of it, and the XML and JSON parsers keep
//! rejecting the RDF 1.2 constructs of their formats.
#![cfg(all(feature = "rdf-12-unification-guard", not(feature = "rdf-12")))]

use oxixml_model::{BaseDirection, Literal, NamedNode, Term, Triple, Variable};
use oxixml_sparql_results::{
    QueryResultsFormat, QueryResultsParser, QueryResultsSerializer, SliceQueryResultsParserOutput,
};
use std::error::Error;
use std::io;

type TestResult = Result<(), Box<dyn Error>>;

/// The serialized document and the result of each `serialize` call.
type Serialized = (String, Vec<io::Result<()>>);

fn ex(local: &str) -> Result<NamedNode, Box<dyn Error>> {
    Ok(NamedNode::new(format!("http://example.com/{local}"))?)
}

fn triple_term() -> Result<Term, Box<dyn Error>> {
    Ok(Term::Triple(Box::new(Triple::new(
        ex("a")?,
        ex("b")?,
        Literal::new_simple_literal("c"),
    ))))
}

fn directional_literal() -> Result<Term, Box<dyn Error>> {
    Ok(Literal::new_directional_language_tagged_literal("hello", "en", BaseDirection::Ltr)?.into())
}

/// Serializes one solution binding `?o` to each of `values`, in order, and returns the output
/// together with the result of each `serialize` call.
fn serialize_each(
    format: QueryResultsFormat,
    values: &[Term],
) -> Result<Serialized, Box<dyn Error>> {
    let variable = Variable::new("o")?;
    let mut serializer = QueryResultsSerializer::from_format(format)
        .serialize_solutions_to_writer(Vec::new(), vec![variable.clone()])?;
    let results = values
        .iter()
        .map(|value| serializer.serialize([(&variable, value)]))
        .collect();
    Ok((String::from_utf8(serializer.finish()?)?, results))
}

/// Checks that `format` refuses `value` with an error naming the `rdf-12` feature and that the
/// refused solution leaves no trace: the output equals that of the remaining solutions alone.
fn assert_refused(format: QueryResultsFormat, value: Term) -> TestResult {
    let plain: Term = Literal::new_simple_literal("plain").into();
    let (with_refusal, results) = serialize_each(format, &[value, plain.clone()])?;
    let [refused, accepted] = results.as_slice() else {
        return Err("expected two results".into());
    };
    let error = refused
        .as_ref()
        .err()
        .ok_or_else(|| format!("{format:?} accepted a term it cannot write faithfully"))?;
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("`rdf-12`"), "{error}");
    assert!(accepted.is_ok(), "{accepted:?}");
    let (without, _) = serialize_each(format, &[plain])?;
    assert_eq!(with_refusal, without);
    Ok(())
}

#[test]
fn xml_refuses_rdf_12_terms() -> TestResult {
    assert_refused(QueryResultsFormat::Xml, directional_literal()?)?;
    assert_refused(QueryResultsFormat::Xml, triple_term()?)
}

#[test]
fn json_refuses_rdf_12_terms() -> TestResult {
    assert_refused(QueryResultsFormat::Json, directional_literal()?)?;
    assert_refused(QueryResultsFormat::Json, triple_term()?)
}

#[test]
fn csv_refuses_a_triple_term() -> TestResult {
    assert_refused(QueryResultsFormat::Csv, triple_term()?)
}

#[test]
fn csv_writes_a_directional_literal_as_its_lexical_form() -> TestResult {
    let (output, results) = serialize_each(QueryResultsFormat::Csv, &[directional_literal()?])?;
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert_eq!(output, "o\r\nhello\r\n");
    Ok(())
}

#[test]
fn tsv_writes_and_reads_back_rdf_12_terms() -> TestResult {
    let values = [directional_literal()?, triple_term()?];
    let (output, results) = serialize_each(QueryResultsFormat::Tsv, &values)?;
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert_eq!(
        output,
        "?o\n\"hello\"@en--ltr\n\
         <<( <http://example.com/a> <http://example.com/b> \"c\" )>>\n"
    );

    let SliceQueryResultsParserOutput::Solutions(solutions) =
        QueryResultsParser::from_format(QueryResultsFormat::Tsv).for_slice(&output)?
    else {
        return Err("expected solutions".into());
    };
    let parsed = solutions
        .map(|solution| Ok(solution?.get("o").cloned()))
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    assert_eq!(parsed, values.map(Some));
    Ok(())
}

fn assert_parse_error(format: QueryResultsFormat, document: &str) {
    let rejected = match QueryResultsParser::from_format(format).for_slice(document) {
        Err(_) => true,
        Ok(SliceQueryResultsParserOutput::Solutions(mut solutions)) => {
            solutions.any(|solution| solution.is_err())
        }
        Ok(SliceQueryResultsParserOutput::Boolean(_)) => false,
    };
    assert!(rejected, "{format:?} accepted {document}");
}

#[test]
fn xml_parser_rejects_rdf_12_constructs() {
    let head = r#"<?xml version="1.0"?><sparql xmlns="http://www.w3.org/2005/sparql-results#"><head><variable name="o"/></head><results><result><binding name="o">"#;
    let tail = "</binding></result></results></sparql>";
    assert_parse_error(
        QueryResultsFormat::Xml,
        &format!(
            r#"{head}<literal xml:lang="en" its:dir="ltr" xmlns:its="http://www.w3.org/2005/11/its" its:version="2.0">hello</literal>{tail}"#
        ),
    );
    assert_parse_error(
        QueryResultsFormat::Xml,
        &format!(
            "{head}<triple><subject><uri>http://example.com/a</uri></subject><predicate><uri>http://example.com/b</uri></predicate><object><literal>c</literal></object></triple>{tail}"
        ),
    );
}

#[test]
fn json_parser_rejects_rdf_12_constructs() {
    let wrap = |term: &str| {
        format!(r#"{{"head":{{"vars":["o"]}},"results":{{"bindings":[{{"o":{term}}}]}}}}"#)
    };
    assert_parse_error(
        QueryResultsFormat::Json,
        &wrap(r#"{"type":"literal","value":"hello","xml:lang":"en","its:dir":"ltr"}"#),
    );
    assert_parse_error(
        QueryResultsFormat::Json,
        &wrap(
            r#"{"type":"triple","value":{"subject":{"type":"uri","value":"http://example.com/a"},"predicate":{"type":"uri","value":"http://example.com/b"},"object":{"type":"literal","value":"c"}}}"#,
        ),
    );
}
