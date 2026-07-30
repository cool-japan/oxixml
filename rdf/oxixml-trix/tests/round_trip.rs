//! Round-trip and cross-format interoperability tests.

use std::collections::HashSet;

use oxixml_model::dataset::CanonicalizationAlgorithm;
use oxixml_model::{BlankNode, Dataset, GraphName, Literal, NamedNode, Quad};
use oxixml_trix::{TriXParser, TriXSerializer};
use oxixml_turtle::NQuadsParser;

/// Serializes `quads`, re-parses the result, and returns the parsed quads together with the
/// serialized bytes (for debugging test failures).
fn round_trip(quads: &[Quad]) -> (Vec<Quad>, Vec<u8>) {
    let mut serializer = TriXSerializer::new().for_writer(Vec::new());
    for quad in quads {
        serializer
            .serialize_quad(quad)
            .expect("serialization must not fail for a Vec<u8> sink");
    }
    let bytes = serializer.finish().expect("finish must not fail");
    let parsed = TriXParser::new()
        .for_slice(&bytes)
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|e| {
            panic!(
                "re-parsing the serialized document failed: {e}\n---\n{}",
                String::from_utf8_lossy(&bytes)
            )
        });
    (parsed, bytes)
}

fn as_set(quads: &[Quad]) -> HashSet<Quad> {
    quads.iter().cloned().collect()
}

#[test]
fn round_trip_every_term_kind() -> Result<(), Box<dyn std::error::Error>> {
    let quads = vec![
        Quad::new(
            NamedNode::new("http://example.com/s1")?,
            NamedNode::new("http://example.com/p1")?,
            NamedNode::new("http://example.com/o1")?,
            NamedNode::new("http://example.com/g1")?,
        ),
        Quad::new(
            BlankNode::new_unchecked("b1"),
            NamedNode::new("http://example.com/p2")?,
            Literal::new_simple_literal("plain value"),
            NamedNode::new("http://example.com/g1")?,
        ),
        Quad::new(
            NamedNode::new("http://example.com/s3")?,
            NamedNode::new("http://example.com/p3")?,
            Literal::new_language_tagged_literal("hello", "en-us")?,
            GraphName::DefaultGraph,
        ),
        Quad::new(
            NamedNode::new("http://example.com/s4")?,
            NamedNode::new("http://example.com/p4")?,
            Literal::new_typed_literal(
                "1.5",
                NamedNode::new("http://www.w3.org/2001/XMLSchema#decimal")?,
            ),
            BlankNode::new_unchecked("g2"),
        ),
        Quad::new(
            NamedNode::new("http://example.com/s5")?,
            NamedNode::new("http://example.com/p5")?,
            BlankNode::new_unchecked("b1"),
            NamedNode::new("http://example.com/g1")?,
        ),
    ];
    let (parsed, bytes) = round_trip(&quads);
    assert_eq!(
        as_set(&parsed),
        as_set(&quads),
        "round-tripped quads differ; serialized document was:\n{}",
        String::from_utf8_lossy(&bytes),
    );
    // The two quads sharing `b1` and graph `g1` must still share it after the round trip.
    let b1_subject: oxixml_model::Term = parsed
        .iter()
        .find(|q| q.predicate.as_str() == "http://example.com/p2")
        .expect("p2 quad")
        .subject
        .clone()
        .into();
    let b1_object = parsed
        .iter()
        .find(|q| q.predicate.as_str() == "http://example.com/p5")
        .expect("p5 quad")
        .object
        .clone();
    assert_eq!(b1_subject, b1_object);
    Ok(())
}

#[test]
fn round_trip_unicode_literal() -> Result<(), Box<dyn std::error::Error>> {
    let quads = vec![Quad::new(
        NamedNode::new("http://example.com/s")?,
        NamedNode::new("http://example.com/p")?,
        Literal::new_simple_literal("日本語 emoji \u{1F600} caf\u{e9} <weird> & \"quoted\""),
        GraphName::DefaultGraph,
    )];
    let (parsed, _) = round_trip(&quads);
    assert_eq!(parsed, quads);
    Ok(())
}

#[test]
fn round_trip_empty_string_values() -> Result<(), Box<dyn std::error::Error>> {
    let quads = vec![Quad::new(
        NamedNode::new("http://example.com/s")?,
        NamedNode::new("http://example.com/p")?,
        Literal::new_simple_literal(""),
        GraphName::DefaultGraph,
    )];
    let (parsed, _) = round_trip(&quads);
    assert_eq!(parsed, quads);
    Ok(())
}

#[test]
fn round_trip_empty_dataset() {
    let (parsed, bytes) = round_trip(&[]);
    assert!(parsed.is_empty());
    assert!(String::from_utf8(bytes).expect("utf-8").contains("TriX"));
}

#[test]
fn round_trip_interleaved_graphs() -> Result<(), Box<dyn std::error::Error>> {
    // Two graphs whose triples are interleaved: the serializer must still produce
    // well-formed, semantically equivalent TriX (by emitting more than one
    // `<graph>` element for the graph that gets interrupted).
    let g1 = NamedNode::new("http://example.com/g1")?;
    let g2 = NamedNode::new("http://example.com/g2")?;
    let quads = vec![
        Quad::new(
            NamedNode::new("http://example.com/s1")?,
            NamedNode::new("http://example.com/p")?,
            NamedNode::new("http://example.com/o1")?,
            g1.clone(),
        ),
        Quad::new(
            NamedNode::new("http://example.com/s2")?,
            NamedNode::new("http://example.com/p")?,
            NamedNode::new("http://example.com/o2")?,
            g2.clone(),
        ),
        Quad::new(
            NamedNode::new("http://example.com/s3")?,
            NamedNode::new("http://example.com/p")?,
            NamedNode::new("http://example.com/o3")?,
            g1,
        ),
    ];
    let (parsed, bytes) = round_trip(&quads);
    assert_eq!(
        as_set(&parsed),
        as_set(&quads),
        "serialized document was:\n{}",
        String::from_utf8_lossy(&bytes)
    );
    Ok(())
}

/// Parses the same dataset as both TriX and N-Quads, canonicalizes both resulting
/// [`Dataset`]s, and checks that they are isomorphic — this is the interop fixture requested
/// for this crate: confirm equal quad sets (up to blank node renaming) across formats.
#[test]
fn interop_with_nquads_is_dataset_isomorphic() -> Result<(), Box<dyn std::error::Error>> {
    let trix = r#"<?xml version="1.0" encoding="utf-8"?>
<TriX xmlns="http://www.w3.org/2004/03/trix/trix-1/">
  <graph>
    <uri>http://example.com/graph1</uri>
    <triple>
      <id>a</id>
      <uri>http://example.com/knows</uri>
      <id>b</id>
    </triple>
    <triple>
      <id>b</id>
      <uri>http://example.com/name</uri>
      <plainLiteral xml:lang="en">Bob</plainLiteral>
    </triple>
    <triple>
      <uri>http://example.com/alice</uri>
      <uri>http://example.com/age</uri>
      <typedLiteral datatype="http://www.w3.org/2001/XMLSchema#integer">42</typedLiteral>
    </triple>
  </graph>
  <graph>
    <triple>
      <uri>http://example.com/alice</uri>
      <uri>http://example.com/knows</uri>
      <id>a</id>
    </triple>
  </graph>
</TriX>"#;

    let nquads = r#"_:a <http://example.com/knows> _:b <http://example.com/graph1> .
_:b <http://example.com/name> "Bob"@en <http://example.com/graph1> .
<http://example.com/alice> <http://example.com/age> "42"^^<http://www.w3.org/2001/XMLSchema#integer> <http://example.com/graph1> .
<http://example.com/alice> <http://example.com/knows> _:a .
"#;

    let mut from_trix = Dataset::new();
    for quad in TriXParser::new().for_slice(trix) {
        from_trix.insert(quad?);
    }

    let mut from_nquads = Dataset::new();
    for quad in NQuadsParser::new().for_slice(nquads) {
        from_nquads.insert(quad?);
    }

    assert_eq!(from_trix.len(), from_nquads.len());
    from_trix.canonicalize(CanonicalizationAlgorithm::Unstable);
    from_nquads.canonicalize(CanonicalizationAlgorithm::Unstable);
    assert_eq!(from_trix, from_nquads);
    Ok(())
}
