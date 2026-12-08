//! Self-contained round-trip tests: parse -> serialize -> parse must produce identical
//! solutions for the three lossless formats (XML, JSON, TSV). CSV is intentionally lossy and
//! is checked separately for its documented escaping behavior only.

use oxixml_model::{BlankNode, Literal, NamedNode, Variable};
use oxixml_sparql_results::{
    QueryResultsFormat, QueryResultsParser, QueryResultsSerializer, QuerySolution,
    ReaderQueryResultsParserOutput,
};
use std::error::Error;

fn sample_variables() -> Vec<Variable> {
    vec![
        Variable::new("s").expect("valid variable"),
        Variable::new("p").expect("valid variable"),
        Variable::new("o").expect("valid variable"),
    ]
}

fn sample_solutions(variables: &[Variable]) -> Vec<QuerySolution> {
    vec![
        QuerySolution::from((
            variables.to_vec(),
            vec![
                Some(NamedNode::new_unchecked("http://example.com/s1").into()),
                Some(NamedNode::new_unchecked("http://example.com/p1").into()),
                // Note: XML SPARQL results trims leading/trailing ASCII whitespace from decoded
                // `<literal>` text content (matching `sparesults`' exact behavior), so this
                // fixture keeps whitespace mid-string rather than at either boundary.
                Some(Literal::new_simple_literal("hello\n\"world\"\tend").into()),
            ],
        )),
        QuerySolution::from((
            variables.to_vec(),
            vec![
                Some(BlankNode::new_unchecked("b0").into()),
                Some(NamedNode::new_unchecked("http://example.com/p2").into()),
                Some(
                    Literal::new_language_tagged_literal("bonjour", "fr")
                        .expect("valid lang tag")
                        .into(),
                ),
            ],
        )),
        QuerySolution::from((
            variables.to_vec(),
            vec![
                Some(NamedNode::new_unchecked("http://example.com/s3").into()),
                None,
                Some(Literal::from(42).into()),
            ],
        )),
        QuerySolution::from((variables.to_vec(), vec![None, None, None])),
    ]
}

fn round_trip(format: QueryResultsFormat) -> Result<(), Box<dyn Error>> {
    let variables = sample_variables();
    let solutions = sample_solutions(&variables);

    let mut buffer = Vec::new();
    let mut writer = QueryResultsSerializer::from_format(format)
        .serialize_solutions_to_writer(&mut buffer, variables.clone())?;
    for solution in &solutions {
        writer.serialize(solution.iter())?;
    }
    writer.finish()?;

    let parsed = match QueryResultsParser::from_format(format).for_reader(buffer.as_slice())? {
        ReaderQueryResultsParserOutput::Solutions(reader) => {
            assert_eq!(
                reader.variables(),
                variables.as_slice(),
                "format {format:?} variables"
            );
            reader.collect::<Result<Vec<_>, _>>()?
        }
        ReaderQueryResultsParserOutput::Boolean(_) => panic!("expected solutions, found a boolean"),
    };

    assert_eq!(
        parsed.len(),
        solutions.len(),
        "format {format:?} solution count"
    );
    for (expected, actual) in solutions.iter().zip(&parsed) {
        assert_eq!(expected, actual, "format {format:?} solution mismatch");
    }
    Ok(())
}

#[test]
fn xml_round_trip() -> Result<(), Box<dyn Error>> {
    round_trip(QueryResultsFormat::Xml)
}

#[test]
fn json_round_trip() -> Result<(), Box<dyn Error>> {
    round_trip(QueryResultsFormat::Json)
}

#[test]
fn tsv_round_trip() -> Result<(), Box<dyn Error>> {
    round_trip(QueryResultsFormat::Tsv)
}

#[test]
fn boolean_round_trip_all_formats() -> Result<(), Box<dyn Error>> {
    for format in [
        QueryResultsFormat::Xml,
        QueryResultsFormat::Json,
        QueryResultsFormat::Csv,
        QueryResultsFormat::Tsv,
    ] {
        for value in [true, false] {
            let mut buffer = Vec::new();
            QueryResultsSerializer::from_format(format)
                .serialize_boolean_to_writer(&mut buffer, value)?;
            if format == QueryResultsFormat::Csv {
                // CSV/TSV booleans share the bare `true`/`false` serialization and are not
                // format-tagged, so only round-trip XML/JSON/TSV through the parser.
                continue;
            }
            match QueryResultsParser::from_format(format).for_reader(buffer.as_slice())? {
                ReaderQueryResultsParserOutput::Boolean(v) => {
                    assert_eq!(v, value, "format {format:?}")
                }
                ReaderQueryResultsParserOutput::Solutions(_) => panic!("expected a boolean"),
            }
        }
    }
    Ok(())
}

#[test]
fn csv_is_write_only() {
    let mut buffer = Vec::new();
    let mut writer = QueryResultsSerializer::from_format(QueryResultsFormat::Csv)
        .serialize_solutions_to_writer(&mut buffer, sample_variables())
        .expect("csv writer starts");
    writer
        .serialize(std::iter::empty())
        .expect("csv row writes");
    writer.finish().expect("csv writer finishes");
    assert!(
        QueryResultsParser::from_format(QueryResultsFormat::Csv)
            .for_slice(&buffer)
            .is_err(),
        "CSV parsing must be rejected: the format is lossy"
    );
}

/// Writes one solution binding `?a` to `value` and returns the document.
fn written(format: QueryResultsFormat, value: Literal) -> Result<String, Box<dyn Error>> {
    let variable = Variable::new("a")?;
    let mut buffer = Vec::new();
    let mut writer = QueryResultsSerializer::from_format(format)
        .serialize_solutions_to_writer(&mut buffer, vec![variable.clone()])?;
    writer.serialize([(&variable, &value.into())])?;
    writer.finish()?;
    Ok(String::from_utf8(buffer)?)
}

/// A literal that names `rdf:dirLangString` or `rdf:langString` as its datatype but has no
/// language tag is an ordinary typed literal. It is neither a directional nor a language-tagged
/// string, so no build — with or without `rdf-12` — refuses it: XML, JSON and TSV write it with
/// its datatype and read it back unchanged, and CSV writes its lexical form.
#[test]
fn a_literal_merely_typed_as_a_language_string_is_written_as_a_typed_literal()
-> Result<(), Box<dyn Error>> {
    for datatype in [
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString",
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString",
    ] {
        let literal = Literal::new_typed_literal("x", NamedNode::new(datatype)?);
        for (format, expected) in [
            (
                QueryResultsFormat::Xml,
                format!(
                    "<binding name=\"a\"><literal datatype=\"{datatype}\">x</literal></binding>"
                ),
            ),
            (
                QueryResultsFormat::Json,
                format!(
                    "{{\"a\":{{\"type\":\"literal\",\"value\":\"x\",\"datatype\":\"{datatype}\"}}}}"
                ),
            ),
            (
                QueryResultsFormat::Tsv,
                format!("?a\n\"x\"^^<{datatype}>\n"),
            ),
            (QueryResultsFormat::Csv, "a\r\nx\r\n".to_owned()),
        ] {
            let document = written(format, literal.clone())?;
            assert!(
                document.contains(&expected),
                "{format:?} for {datatype}: {document}"
            );
            if format == QueryResultsFormat::Csv {
                continue;
            }
            match QueryResultsParser::from_format(format).for_reader(document.as_bytes())? {
                ReaderQueryResultsParserOutput::Solutions(reader) => {
                    let solutions = reader.collect::<Result<Vec<_>, _>>()?;
                    assert_eq!(solutions.len(), 1);
                    assert_eq!(
                        solutions[0].get("a"),
                        Some(&literal.clone().into()),
                        "{format:?} for {datatype}"
                    );
                }
                ReaderQueryResultsParserOutput::Boolean(_) => {
                    panic!("expected solutions, found a boolean")
                }
            }
        }
    }
    Ok(())
}

/// TSV writes a number or a boolean as its Turtle shorthand, inside a triple term as well, and
/// reads every one of them back to the same literal.
#[cfg(feature = "rdf-12")]
#[test]
fn tsv_reads_back_shorthand_literals_inside_triple_terms() -> Result<(), Box<dyn Error>> {
    use oxixml_model::vocab::xsd;
    use oxixml_model::{Term, Triple};

    let ex = |local: &str| NamedNode::new_unchecked(format!("http://example.com/{local}"));
    for (value, datatype) in [
        ("1", xsd::INTEGER),
        ("-12", xsd::INTEGER),
        ("1.5", xsd::DECIMAL),
        ("1e3", xsd::DOUBLE),
        ("true", xsd::BOOLEAN),
    ] {
        let literal = Literal::new_typed_literal(value, datatype);
        let inner: Term = Triple::new(ex("s"), ex("p"), literal.clone()).into();
        let nested: Term = Triple::new(ex("s"), ex("p"), inner.clone()).into();
        for term in [Term::from(literal), inner, nested] {
            let variable = Variable::new("a")?;
            let mut buffer = Vec::new();
            let mut writer = QueryResultsSerializer::from_format(QueryResultsFormat::Tsv)
                .serialize_solutions_to_writer(&mut buffer, vec![variable.clone()])?;
            writer.serialize([(&variable, &term)])?;
            writer.finish()?;
            let ReaderQueryResultsParserOutput::Solutions(solutions) =
                QueryResultsParser::from_format(QueryResultsFormat::Tsv)
                    .for_reader(buffer.as_slice())?
            else {
                panic!("expected solutions, found a boolean")
            };
            let solutions = solutions.collect::<Result<Vec<_>, _>>()?;
            assert_eq!(solutions.len(), 1);
            assert_eq!(solutions[0].get("a"), Some(&term), "{term}");
        }
    }
    Ok(())
}
