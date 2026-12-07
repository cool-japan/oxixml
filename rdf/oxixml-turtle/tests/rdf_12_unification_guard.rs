//! Regression tests for the Cargo feature-unification hazard.
//!
//! Any crate of a build may enable `oxixml-model/rdf-12`, which adds triple terms and
//! directional language-tagged literals to the data model, while this crate's own `rdf-12`
//! feature stays off. These tests only exist in exactly that configuration:
//!
//! ```text
//! cargo test -p oxixml-turtle --features rdf-12-unification-guard
//! ```
//!
//! They feed real RDF 1.2 terms to every place of this crate that meets them without having been
//! compiled for them, and check that the result is total and truthful: serializers write the term
//! in RDF 1.2 syntax, the infallible N3 conversion weakens a triple term to a fresh blank node,
//! and the parsers keep rejecting RDF 1.2 syntax.
#![cfg(all(feature = "rdf-12-unification-guard", not(feature = "rdf-12")))]

use oxixml_model::{BaseDirection, BlankNode, GraphName, Literal, NamedNode, Quad, Term, Triple};
use oxixml_turtle::n3::{N3Quad, N3Term};
use oxixml_turtle::{
    N3Parser, NQuadsParser, NQuadsSerializer, NTriplesParser, NTriplesSerializer, TriGParser,
    TriGSerializer, TurtleParser, TurtleSerializer,
};
use std::error::Error;

type TestResult = Result<(), Box<dyn Error>>;

fn ex(local: &str) -> Result<NamedNode, Box<dyn Error>> {
    Ok(NamedNode::new(format!("http://example.com/{local}"))?)
}

/// `<http://example.com/s> <http://example.com/p> <<( <http://example.com/a> <http://example.com/b> "c" )>>`
fn statement_with_triple_term() -> Result<Triple, Box<dyn Error>> {
    let inner = Triple::new(ex("a")?, ex("b")?, Literal::new_simple_literal("c"));
    Ok(Triple::new(
        ex("s")?,
        ex("p")?,
        Term::Triple(Box::new(inner)),
    ))
}

fn directional_literal() -> Result<Literal, Box<dyn Error>> {
    Ok(Literal::new_directional_language_tagged_literal(
        "hello",
        "en",
        BaseDirection::Ltr,
    )?)
}

#[test]
fn n3_term_from_triple_term_is_a_fresh_blank_node() -> TestResult {
    let term = statement_with_triple_term()?.object;
    let first = N3Term::from(term.clone());
    let second = N3Term::from(term);
    assert!(matches!(first, N3Term::BlankNode(_)), "got {first:?}");
    assert!(matches!(second, N3Term::BlankNode(_)), "got {second:?}");
    assert_ne!(first, second, "every conversion must mint a new blank node");
    Ok(())
}

#[test]
fn n3_quad_from_quad_weakens_only_the_triple_term() -> TestResult {
    let triple = statement_with_triple_term()?;
    let graph = BlankNode::new("g")?;
    let quad = N3Quad::from(Quad::new(
        triple.subject.clone(),
        triple.predicate.clone(),
        triple.object,
        graph.clone(),
    ));
    assert_eq!(quad.subject, N3Term::from(triple.subject));
    assert_eq!(quad.predicate, N3Term::from(triple.predicate));
    assert!(matches!(quad.object, N3Term::BlankNode(_)), "got {quad:?}");
    assert_eq!(quad.graph_name, GraphName::from(graph));
    Ok(())
}

#[test]
fn n3_term_keeps_a_directional_literal() -> TestResult {
    let literal = directional_literal()?;
    assert_eq!(
        N3Term::from(Term::from(literal.clone())),
        N3Term::Literal(literal)
    );
    Ok(())
}

#[test]
fn turtle_serializer_writes_a_triple_term_in_rdf_12_syntax() -> TestResult {
    let mut serializer = TurtleSerializer::new()
        .with_prefix("ex", "http://example.com/")?
        .for_writer(Vec::new());
    serializer.serialize_triple(&statement_with_triple_term()?)?;
    assert_eq!(
        String::from_utf8(serializer.finish()?)?,
        "@prefix ex: <http://example.com/> .\n\
         ex:s ex:p <<( <http://example.com/a> <http://example.com/b> \"c\" )>> .\n"
    );
    Ok(())
}

#[test]
fn trig_serializer_writes_a_triple_term_in_rdf_12_syntax() -> TestResult {
    let triple = statement_with_triple_term()?;
    let mut serializer = TriGSerializer::new()
        .with_prefix("ex", "http://example.com/")?
        .for_writer(Vec::new());
    serializer.serialize_quad(&Quad::new(
        triple.subject,
        triple.predicate,
        triple.object,
        ex("g")?,
    ))?;
    assert_eq!(
        String::from_utf8(serializer.finish()?)?,
        "@prefix ex: <http://example.com/> .\n\
         ex:g {\n\tex:s ex:p <<( <http://example.com/a> <http://example.com/b> \"c\" )>> .\n}\n"
    );
    Ok(())
}

#[test]
fn turtle_serializer_keeps_language_and_direction() -> TestResult {
    let mut serializer = TurtleSerializer::new().for_writer(Vec::new());
    serializer.serialize_triple(&Triple::new(ex("s")?, ex("p")?, directional_literal()?))?;
    assert_eq!(
        String::from_utf8(serializer.finish()?)?,
        "<http://example.com/s> <http://example.com/p> \"hello\"@en--ltr .\n"
    );
    Ok(())
}

#[test]
fn line_serializers_write_rdf_12_terms() -> TestResult {
    let triple = statement_with_triple_term()?;
    let mut ntriples = NTriplesSerializer::new().for_writer(Vec::new());
    ntriples.serialize_triple(&triple)?;
    ntriples.serialize_triple(&Triple::new(ex("s")?, ex("p")?, directional_literal()?))?;
    assert_eq!(
        String::from_utf8(ntriples.finish())?,
        "<http://example.com/s> <http://example.com/p> \
         <<( <http://example.com/a> <http://example.com/b> \"c\" )>> .\n\
         <http://example.com/s> <http://example.com/p> \"hello\"@en--ltr .\n"
    );

    let mut nquads = NQuadsSerializer::new().for_writer(Vec::new());
    nquads.serialize_quad(&Quad::new(
        triple.subject,
        triple.predicate,
        triple.object,
        ex("g")?,
    ))?;
    assert_eq!(
        String::from_utf8(nquads.finish())?,
        "<http://example.com/s> <http://example.com/p> \
         <<( <http://example.com/a> <http://example.com/b> \"c\" )>> <http://example.com/g> .\n"
    );
    Ok(())
}

#[test]
fn parsers_still_reject_rdf_12_syntax() {
    let triple_term = "<http://example.com/s> <http://example.com/p> \
                       <<( <http://example.com/a> <http://example.com/b> \"c\" )>> .\n";
    let directional = "<http://example.com/s> <http://example.com/p> \"hello\"@en--ltr .\n";
    for input in [triple_term, directional] {
        assert!(
            NTriplesParser::new()
                .for_slice(input)
                .any(|result| result.is_err()),
            "N-Triples accepted {input}"
        );
        assert!(
            TurtleParser::new()
                .for_slice(input)
                .any(|result| result.is_err()),
            "Turtle accepted {input}"
        );
        assert!(
            NQuadsParser::new()
                .for_slice(input)
                .any(|result| result.is_err()),
            "N-Quads accepted {input}"
        );
        assert!(
            TriGParser::new()
                .for_slice(input)
                .any(|result| result.is_err()),
            "TriG accepted {input}"
        );
        assert!(
            N3Parser::new()
                .for_slice(input)
                .any(|result| result.is_err()),
            "N3 accepted {input}"
        );
    }
}
