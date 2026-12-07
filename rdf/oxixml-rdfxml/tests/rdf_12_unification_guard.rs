//! Regression tests for the Cargo feature-unification hazard.
//!
//! Any crate of a build may enable `oxixml-model/rdf-12`, which adds triple terms and
//! directional language-tagged literals to the data model, while this crate implements the
//! RDF/XML 1.1 grammar only. These tests only exist in that configuration:
//!
//! ```text
//! cargo test -p oxixml-rdfxml --features rdf-12-unification-guard
//! ```
//!
//! They check that the serializer refuses both RDF 1.2 terms with an exact error, that nothing of a
//! refused triple is written, that the serializer goes on with the next triple as if the refused
//! one had never been given, and that RDF 1.1 output is unchanged.
#![cfg(feature = "rdf-12-unification-guard")]

use oxixml_model::{BaseDirection, BlankNode, Literal, NamedNode, Term, Triple};
use oxixml_rdfxml::RdfXmlSerializer;
use std::error::Error;
use std::io;

type TestResult = Result<(), Box<dyn Error>>;

/// The serialized document and the result of each `serialize_*` call.
type Serialized = (String, Vec<io::Result<()>>);

fn ex(local: &str) -> Result<NamedNode, Box<dyn Error>> {
    Ok(NamedNode::new(format!("http://example.com/{local}"))?)
}

fn directional() -> Result<Term, Box<dyn Error>> {
    Ok(Literal::new_directional_language_tagged_literal("hello", "en", BaseDirection::Rtl)?.into())
}

fn triple_term() -> Result<Term, Box<dyn Error>> {
    Ok(Term::Triple(Box::new(Triple::new(
        ex("a")?,
        ex("b")?,
        ex("c")?,
    ))))
}

/// An RDF 1.1 graph exercising every literal form and both node kinds.
fn rdf_11_triples() -> Result<Vec<Triple>, Box<dyn Error>> {
    let s = ex("s")?;
    let b = BlankNode::new("b1")?;
    Ok(vec![
        Triple::new(
            s.clone(),
            ex("p")?,
            Literal::new_language_tagged_literal("hello", "en")?,
        ),
        Triple::new(s.clone(), ex("p")?, Literal::new_simple_literal("plain")),
        Triple::new(
            s.clone(),
            ex("q")?,
            Literal::new_typed_literal("42", oxixml_model::vocab::xsd::INTEGER),
        ),
        Triple::new(
            s.clone(),
            ex("q")?,
            Literal::new_typed_literal("x", ex("dt")?),
        ),
        Triple::new(s, ex("q")?, b.clone()),
        Triple::new(
            b,
            ex("p")?,
            Literal::new_language_tagged_literal("bonjour", "fr-CA")?,
        ),
    ])
}

/// The bytes the serializer wrote for [`rdf_11_triples`] before RDF 1.2 terms were refused.
const RDF_11_DOCUMENT: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<rdf:RDF xmlns:ex=\"http://example.com/\" xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:its=\"http://www.w3.org/2005/11/its\">\n\
\t<rdf:Description rdf:about=\"http://example.com/s\">\n\
\t\t<ex:p xml:lang=\"en\">hello</ex:p>\n\
\t\t<ex:p>plain</ex:p>\n\
\t\t<ex:q rdf:datatype=\"http://www.w3.org/2001/XMLSchema#integer\">42</ex:q>\n\
\t\t<ex:q rdf:datatype=\"http://example.com/dt\">x</ex:q>\n\
\t\t<ex:q rdf:nodeID=\"b1\"/>\n\
\t</rdf:Description>\n\
\t<rdf:Description rdf:nodeID=\"b1\">\n\
\t\t<ex:p xml:lang=\"fr-ca\">bonjour</ex:p>\n\
\t</rdf:Description>\n\
</rdf:RDF>";

/// Serializes `triples`, returning the document and the result of each `serialize_triple` call.
fn serialize(triples: &[Triple]) -> Result<Serialized, Box<dyn Error>> {
    let mut serializer = RdfXmlSerializer::new()
        .with_prefix("ex", "http://example.com/")?
        .for_writer(Vec::new());
    let results = triples
        .iter()
        .map(|triple| serializer.serialize_triple(triple))
        .collect();
    Ok((String::from_utf8(serializer.finish()?)?, results))
}

fn assert_refused(result: &io::Result<()>, message: &str) {
    match result {
        Err(error) => {
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(error.to_string(), message);
        }
        Ok(()) => panic!("expected the triple to be refused with `{message}`"),
    }
}

const DIRECTIONAL_REFUSAL: &str =
    "RDF/XML 1.1 has no syntax for an RDF 1.2 directional language-tagged string";
const TRIPLE_TERM_REFUSAL: &str = "RDF/XML 1.1 has no syntax for an RDF 1.2 triple term";

#[test]
fn rdf_11_output_is_unchanged() -> TestResult {
    let (document, results) = serialize(&rdf_11_triples()?)?;
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(document, RDF_11_DOCUMENT);
    Ok(())
}

#[test]
fn a_directional_literal_is_refused() -> TestResult {
    let (_, results) = serialize(&[Triple::new(ex("s")?, ex("p")?, directional()?)])?;
    assert_refused(&results[0], DIRECTIONAL_REFUSAL);
    Ok(())
}

#[test]
fn a_triple_term_is_refused() -> TestResult {
    let (_, results) = serialize(&[Triple::new(ex("s")?, ex("p")?, triple_term()?)])?;
    assert_refused(&results[0], TRIPLE_TERM_REFUSAL);
    Ok(())
}

/// A refused triple, wherever it falls (first triple of the document, first of a new subject,
/// inside an open subject), leaves the document exactly as if it had never been given.
#[test]
fn a_refused_triple_leaves_no_trace() -> TestResult {
    let accepted = rdf_11_triples()?;
    for refused in [directional()?, triple_term()?] {
        for position in [0, 2, 5] {
            for subject in [ex("s")?, ex("other")?] {
                let mut triples = accepted.clone();
                triples.insert(position, Triple::new(subject, ex("p")?, refused.clone()));
                let (document, results) = serialize(&triples)?;
                assert_eq!(document, RDF_11_DOCUMENT, "refused triple at {position}");
                assert_eq!(
                    results.iter().filter(|result| result.is_err()).count(),
                    1,
                    "only the RDF 1.2 triple is refused"
                );
                assert!(results[position].is_err());
            }
        }
    }
    Ok(())
}

/// Nothing at all is written when the only triple is refused: the document is the empty one.
#[test]
fn a_document_of_refused_triples_is_empty() -> TestResult {
    let (document, results) = serialize(&[
        Triple::new(ex("s")?, ex("p")?, directional()?),
        Triple::new(ex("s")?, ex("p")?, triple_term()?),
    ])?;
    assert!(results.iter().all(Result::is_err));
    assert_eq!(
        document,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns:ex=\"http://example.com/\" \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
         xmlns:its=\"http://www.w3.org/2005/11/its\">\n</rdf:RDF>"
    );
    Ok(())
}

#[cfg(feature = "async-tokio")]
#[tokio::test]
async fn the_async_serializer_refuses_the_same_way() -> TestResult {
    let mut triples = rdf_11_triples()?;
    triples.insert(0, Triple::new(ex("s")?, ex("p")?, directional()?));
    triples.insert(3, Triple::new(ex("other")?, ex("p")?, triple_term()?));
    let mut serializer = RdfXmlSerializer::new()
        .with_prefix("ex", "http://example.com/")?
        .for_tokio_async_writer(Vec::new());
    let mut results = Vec::new();
    for triple in &triples {
        results.push(serializer.serialize_triple(triple).await);
    }
    assert_refused(&results[0], DIRECTIONAL_REFUSAL);
    assert_refused(&results[3], TRIPLE_TERM_REFUSAL);
    assert_eq!(
        String::from_utf8(serializer.finish().await?)?,
        RDF_11_DOCUMENT
    );
    Ok(())
}
