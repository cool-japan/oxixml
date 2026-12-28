//! The XML results parser reads well-formed documents only (XML 1.0 §2.1), whichever way the
//! document reaches it.

use oxixml_sparql_results::{
    QueryResultsFormat, QueryResultsParser, ReaderQueryResultsParserOutput,
    SliceQueryResultsParserOutput,
};

/// Reads `document` to its end, answering the number of solutions (1 for a boolean) or the first
/// error.
fn read_slice(document: &str) -> Result<usize, String> {
    match QueryResultsParser::from_format(QueryResultsFormat::Xml).for_slice(document.as_bytes()) {
        Ok(SliceQueryResultsParserOutput::Solutions(mut solutions)) => solutions
            .try_fold(0, |count, solution| solution.map(|_| count + 1))
            .map_err(|error| error.to_string()),
        Ok(SliceQueryResultsParserOutput::Boolean(_)) => Ok(1),
        Err(error) => Err(error.to_string()),
    }
}

/// As [`read_slice`], from a reader.
fn read_stream(document: &str) -> Result<usize, String> {
    match QueryResultsParser::from_format(QueryResultsFormat::Xml).for_reader(document.as_bytes()) {
        Ok(ReaderQueryResultsParserOutput::Solutions(mut solutions)) => solutions
            .try_fold(0, |count, solution| solution.map(|_| count + 1))
            .map_err(|error| error.to_string()),
        Ok(ReaderQueryResultsParserOutput::Boolean(_)) => Ok(1),
        Err(error) => Err(error.to_string()),
    }
}

const START: &str = r#"<sparql xmlns="http://www.w3.org/2005/sparql-results#">"#;

fn solutions(value: &str) -> String {
    format!(
        r#"{START}<head><variable name="x"/></head><results><result><binding name="x">{value}</binding></result></results></sparql>"#
    )
}

/// Each document breaks one constraint, named with its clause of XML 1.0.
fn not_well_formed() -> Vec<(String, &'static str)> {
    let good = solutions("<uri>http://e/a</uri>");
    let boolean = format!("{START}<head/><boolean>true</boolean></sparql>");
    vec![
        (
            // WFC Unique Att Spec.
            solutions(r#"<literal xml:lang="en" xml:lang="fr">v</literal>"#),
            "the attribute `xml:lang` is specified more than once",
        ),
        (
            // [14] CharData.
            solutions("<literal>a]]>b</literal>"),
            "the sequence `]]>` is not allowed in character data",
        ),
        (
            // [2] Char.
            solutions("<literal>\u{1}</literal>"),
            "character U+0001 is not allowed by the `Char` production",
        ),
        (
            // WFC No < in Attribute Values.
            solutions(r#"<literal xml:lang="<">v</literal>"#),
            "value of the attribute `xml:lang` contains a literal `<`",
        ),
        (
            // WFC Entity Declared.
            solutions("<literal>&undeclared;</literal>"),
            "reference to the undeclared entity `undeclared`",
        ),
        (
            // [15] Comment.
            solutions("<!-- a -- b --><literal>v</literal>"),
            "forbidden string `--` was found in a comment",
        ),
        (
            // [39] element: the end tags of the root and of `results` are missing.
            good.replace("</results></sparql>", ""),
            "start tag not closed: `</results>` not found before end of input",
        ),
        (
            // [1] document: one root element.
            format!("{good}<sparql/>"),
            "the document has more than one root element",
        ),
        (
            // [1] document, after a boolean: the document has to be read to its end.
            format!("{boolean}text"),
            "character data is not allowed outside of the root element",
        ),
        (
            boolean.replace("</sparql>", ""),
            "start tag not closed: `</sparql>` not found before end of input",
        ),
        (
            boolean.replace("</sparql>", "</results>"),
            "expected `</sparql>`, but `</results>` was found",
        ),
    ]
}

#[test]
fn input_that_is_not_well_formed_is_refused() {
    assert_eq!(read_slice(&solutions("<uri>http://e/a</uri>")), Ok(1));
    for (document, expected) in not_well_formed() {
        for result in [read_slice(&document), read_stream(&document)] {
            let error = result.expect_err(&document);
            assert!(error.ends_with(expected), "{error}\n{document}");
        }
    }
}

#[cfg(feature = "async-tokio")]
#[tokio::test]
async fn input_that_is_not_well_formed_is_refused_asynchronously() {
    use oxixml_sparql_results::TokioAsyncReaderQueryResultsParserOutput;

    for (document, expected) in not_well_formed() {
        let error = match QueryResultsParser::from_format(QueryResultsFormat::Xml)
            .for_tokio_async_reader(document.as_bytes())
            .await
        {
            Ok(TokioAsyncReaderQueryResultsParserOutput::Solutions(mut solutions)) => loop {
                match solutions.next().await {
                    Some(Ok(_)) => {}
                    Some(Err(error)) => break Some(error.to_string()),
                    None => break None,
                }
            },
            Ok(TokioAsyncReaderQueryResultsParserOutput::Boolean(_)) => None,
            Err(error) => Some(error.to_string()),
        };
        let error = error.expect(&document);
        assert!(error.ends_with(expected), "{error}\n{document}");
    }
}
