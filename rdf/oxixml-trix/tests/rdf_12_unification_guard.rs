//! Regression tests for the Cargo feature-unification hazard.
//!
//! Any crate of a build may enable `oxixml-model/rdf-12`, which adds triple terms and
//! directional language-tagged literals to the data model, while TriX has no RDF 1.2 form. These
//! tests only exist in that configuration:
//!
//! ```text
//! cargo test -p oxixml-trix --features rdf-12-unification-guard
//! ```
//!
//! They check that the serializer refuses both RDF 1.2 terms with an exact error, that nothing of a
//! refused quad is written (not even the document start or a `<graph>` element it would open), that
//! the serializer goes on with the next quad as if the refused one had never been given, and that
//! RDF 1.1 output is unchanged.
#![cfg(feature = "rdf-12-unification-guard")]

use oxixml_model::{BaseDirection, BlankNode, GraphName, Literal, NamedNode, Quad, Term, Triple};
use oxixml_trix::TriXSerializer;
use std::error::Error;
use std::io;

type TestResult = Result<(), Box<dyn Error>>;

/// The serialized document and the result of each `serialize_*` call.
type Serialized = (String, Vec<io::Result<()>>);

fn ex(local: &str) -> Result<NamedNode, Box<dyn Error>> {
    Ok(NamedNode::new(format!("http://example.com/{local}"))?)
}

fn directional() -> Result<Term, Box<dyn Error>> {
    Ok(Literal::new_directional_language_tagged_literal("hello", "en", BaseDirection::Ltr)?.into())
}

fn triple_term() -> Result<Term, Box<dyn Error>> {
    Ok(Term::Triple(Box::new(Triple::new(
        ex("a")?,
        ex("b")?,
        ex("c")?,
    ))))
}

/// An RDF 1.1 dataset exercising every literal form, both node kinds and a named graph.
fn rdf_11_quads() -> Result<Vec<Quad>, Box<dyn Error>> {
    let s = ex("s")?;
    let b = BlankNode::new("b1")?;
    let g = GraphName::from(ex("g")?);
    let d = GraphName::DefaultGraph;
    Ok(vec![
        Quad::new(
            s.clone(),
            ex("p")?,
            Literal::new_language_tagged_literal("hello", "en")?,
            d.clone(),
        ),
        Quad::new(
            s.clone(),
            ex("p")?,
            Literal::new_simple_literal("plain"),
            d.clone(),
        ),
        Quad::new(
            s.clone(),
            ex("q")?,
            Literal::new_typed_literal("42", oxixml_model::vocab::xsd::INTEGER),
            d.clone(),
        ),
        Quad::new(
            s.clone(),
            ex("q")?,
            Literal::new_typed_literal("x", ex("dt")?),
            d.clone(),
        ),
        Quad::new(s.clone(), ex("q")?, b.clone(), d.clone()),
        Quad::new(
            b.clone(),
            ex("p")?,
            Literal::new_language_tagged_literal("bonjour", "fr-CA")?,
            d,
        ),
        Quad::new(s, ex("p")?, ex("o")?, g.clone()),
        Quad::new(b, ex("p")?, Literal::new_simple_literal("in graph"), g),
    ])
}

/// The bytes the serializer wrote for [`rdf_11_quads`] before RDF 1.2 terms were refused.
const RDF_11_DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<TriX xmlns="http://www.w3.org/2004/03/trix/trix-1/">
  <graph>
    <triple>
      <uri>http://example.com/s</uri>
      <uri>http://example.com/p</uri>
      <plainLiteral xml:lang="en">hello</plainLiteral>
    </triple>
    <triple>
      <uri>http://example.com/s</uri>
      <uri>http://example.com/p</uri>
      <plainLiteral>plain</plainLiteral>
    </triple>
    <triple>
      <uri>http://example.com/s</uri>
      <uri>http://example.com/q</uri>
      <typedLiteral datatype="http://www.w3.org/2001/XMLSchema#integer">42</typedLiteral>
    </triple>
    <triple>
      <uri>http://example.com/s</uri>
      <uri>http://example.com/q</uri>
      <typedLiteral datatype="http://example.com/dt">x</typedLiteral>
    </triple>
    <triple>
      <uri>http://example.com/s</uri>
      <uri>http://example.com/q</uri>
      <id>b1</id>
    </triple>
    <triple>
      <id>b1</id>
      <uri>http://example.com/p</uri>
      <plainLiteral xml:lang="fr-ca">bonjour</plainLiteral>
    </triple>
  </graph>
  <graph>
    <uri>http://example.com/g</uri>
    <triple>
      <uri>http://example.com/s</uri>
      <uri>http://example.com/p</uri>
      <uri>http://example.com/o</uri>
    </triple>
    <triple>
      <id>b1</id>
      <uri>http://example.com/p</uri>
      <plainLiteral>in graph</plainLiteral>
    </triple>
  </graph>
</TriX>"#;

/// Serializes `quads`, returning the document and the result of each `serialize_quad` call.
fn serialize(quads: &[Quad]) -> Result<Serialized, Box<dyn Error>> {
    let mut serializer = TriXSerializer::new().for_writer(Vec::new());
    let results = quads
        .iter()
        .map(|quad| serializer.serialize_quad(quad))
        .collect();
    Ok((String::from_utf8(serializer.finish()?)?, results))
}

fn assert_refused(result: &io::Result<()>, message: &str) {
    match result {
        Err(error) => {
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(error.to_string(), message);
        }
        Ok(()) => panic!("expected the quad to be refused with `{message}`"),
    }
}

const DIRECTIONAL_REFUSAL: &str =
    "TriX has no syntax for an RDF 1.2 directional language-tagged string";
const TRIPLE_TERM_REFUSAL: &str = "TriX has no syntax for an RDF 1.2 triple term";

#[test]
fn rdf_11_output_is_unchanged() -> TestResult {
    let (document, results) = serialize(&rdf_11_quads()?)?;
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(document, RDF_11_DOCUMENT);
    Ok(())
}

#[test]
fn a_directional_literal_is_refused() -> TestResult {
    let quad = Quad::new(ex("s")?, ex("p")?, directional()?, GraphName::DefaultGraph);
    let (_, results) = serialize(&[quad])?;
    assert_refused(&results[0], DIRECTIONAL_REFUSAL);
    Ok(())
}

#[test]
fn a_triple_term_is_refused() -> TestResult {
    let quad = Quad::new(ex("s")?, ex("p")?, triple_term()?, GraphName::DefaultGraph);
    let (_, results) = serialize(&[quad])?;
    assert_refused(&results[0], TRIPLE_TERM_REFUSAL);
    Ok(())
}

/// A refused quad, wherever it falls (first of the document, opening a new graph, inside an open
/// graph, last), leaves the document exactly as if it had never been given.
#[test]
fn a_refused_quad_leaves_no_trace() -> TestResult {
    let accepted = rdf_11_quads()?;
    for refused in [directional()?, triple_term()?] {
        for position in [0, 3, 6, 8] {
            for graph in [
                GraphName::DefaultGraph,
                ex("g")?.into(),
                ex("other")?.into(),
            ] {
                let mut quads = accepted.clone();
                quads.insert(
                    position,
                    Quad::new(ex("s")?, ex("p")?, refused.clone(), graph),
                );
                let (document, results) = serialize(&quads)?;
                assert_eq!(document, RDF_11_DOCUMENT, "refused quad at {position}");
                assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
                assert!(results[position].is_err());
            }
        }
    }
    Ok(())
}

/// Nothing at all is written when every quad is refused: the document is the empty one.
#[test]
fn a_document_of_refused_quads_is_empty() -> TestResult {
    let named = GraphName::from(ex("g")?);
    let (document, results) = serialize(&[
        Quad::new(ex("s")?, ex("p")?, directional()?, named.clone()),
        Quad::new(ex("s")?, ex("p")?, triple_term()?, named),
    ])?;
    assert!(results.iter().all(Result::is_err));
    assert_eq!(
        document,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <TriX xmlns=\"http://www.w3.org/2004/03/trix/trix-1/\">\n</TriX>"
    );
    Ok(())
}

#[cfg(feature = "async-tokio")]
#[tokio::test]
async fn the_async_serializer_refuses_the_same_way() -> TestResult {
    let mut quads = rdf_11_quads()?;
    quads.insert(
        1,
        Quad::new(ex("s")?, ex("p")?, directional()?, GraphName::DefaultGraph),
    );
    quads.insert(
        4,
        Quad::new(ex("s")?, ex("p")?, triple_term()?, GraphName::DefaultGraph),
    );
    let mut serializer = TriXSerializer::new().for_tokio_async_writer(Vec::new());
    let mut results = Vec::new();
    for quad in &quads {
        results.push(serializer.serialize_quad(quad).await);
    }
    assert_refused(&results[1], DIRECTIONAL_REFUSAL);
    assert_refused(&results[4], TRIPLE_TERM_REFUSAL);
    assert_eq!(
        String::from_utf8(serializer.finish().await?)?,
        RDF_11_DOCUMENT
    );
    Ok(())
}
