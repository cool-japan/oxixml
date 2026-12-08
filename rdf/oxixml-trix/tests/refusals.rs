//! A refused quad leaves no trace.
//!
//! For every reason the serializer can refuse a quad, the refused quad is put at the start, in the
//! middle and at the end of a sequence of accepted ones, in the graph before it, the graph after
//! it, a graph of its own or the default graph. Whatever the sequence, the finished document must
//! parse back to exactly the accepted quads.
//!
//! With the `rdf-12-unification-guard` feature, the two RDF 1.2 terms TriX cannot write are among
//! the reasons as well.

use oxixml_model::{BlankNode, GraphName, Literal, NamedNode, Quad};
#[cfg(feature = "rdf-12-unification-guard")]
use oxixml_model::{Term, Triple};
use oxixml_trix::{TriXParser, TriXSerializer};
use std::collections::BTreeSet;
use std::error::Error;
use std::io;

type TestResult = Result<(), Box<dyn Error>>;

fn ex(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("http://example.com/{local}"))
}

/// Quads the serializer accepts, over the default graph and two named graphs.
fn accepted() -> Vec<Quad> {
    vec![
        Quad::new(
            ex("s1"),
            ex("p"),
            Literal::new_simple_literal("a"),
            GraphName::DefaultGraph,
        ),
        Quad::new(ex("s1"), ex("q"), ex("o"), GraphName::DefaultGraph),
        Quad::new(
            ex("s2"),
            ex("p"),
            Literal::new_simple_literal("b"),
            ex("g1"),
        ),
        Quad::new(
            ex("s2"),
            ex("p"),
            Literal::new_language_tagged_literal_unchecked("c", "en"),
            ex("g1"),
        ),
        Quad::new(
            ex("s3"),
            ex("p"),
            Literal::new_simple_literal("d"),
            ex("g2"),
        ),
    ]
}

/// One quad for each reason to refuse, all in `graph`.
fn refused(graph: &GraphName) -> Vec<(&'static str, Quad)> {
    let bad = "a\u{1}b";
    let quad = |subject: NamedNode, predicate: NamedNode, object: oxixml_model::Term| {
        Quad::new(subject, predicate, object, graph.clone())
    };
    let quads = vec![
        (
            "illegal character in a literal value",
            quad(ex("s"), ex("p"), Literal::new_simple_literal(bad).into()),
        ),
        (
            "illegal character in a language tag",
            quad(
                ex("s"),
                ex("p"),
                Literal::new_language_tagged_literal_unchecked("x", "e\u{1}n").into(),
            ),
        ),
        (
            "illegal character in a datatype",
            quad(
                ex("s"),
                ex("p"),
                Literal::new_typed_literal("x", NamedNode::new_unchecked("http://e/\u{1}t")).into(),
            ),
        ),
        (
            "illegal character in a typed literal value",
            quad(
                ex("s"),
                ex("p"),
                Literal::new_typed_literal(bad, ex("t")).into(),
            ),
        ),
        (
            "illegal character in an object IRI",
            quad(ex("s"), ex("p"), ex(bad).into()),
        ),
        (
            "illegal character in a blank node object",
            quad(ex("s"), ex("p"), BlankNode::new_unchecked(bad).into()),
        ),
        (
            "illegal character in a predicate",
            quad(ex("s"), ex(bad), Literal::new_simple_literal("x").into()),
        ),
        (
            "illegal character in a subject IRI",
            quad(ex(bad), ex("p"), Literal::new_simple_literal("x").into()),
        ),
        (
            "illegal character in a subject blank node",
            Quad::new(
                BlankNode::new_unchecked(bad),
                ex("p"),
                Literal::new_simple_literal("x"),
                graph.clone(),
            ),
        ),
    ];
    #[cfg(feature = "rdf-12-unification-guard")]
    let quads = {
        let mut quads = quads;
        quads.push((
            "directional language-tagged string",
            quad(
                ex("s"),
                ex("p"),
                Literal::new_directional_language_tagged_literal_unchecked(
                    "x",
                    "en",
                    oxixml_model::BaseDirection::Rtl,
                )
                .into(),
            ),
        ));
        quads.push((
            "triple term",
            quad(
                ex("s"),
                ex("p"),
                Term::Triple(Box::new(Triple::new(ex("a"), ex("b"), ex("c")))),
            ),
        ));
        quads
    };
    quads
}

/// One quad for each reason to refuse that lies in the graph name itself.
fn refused_graphs() -> Vec<(&'static str, Quad)> {
    let triple =
        |graph: GraphName| Quad::new(ex("s"), ex("p"), Literal::new_simple_literal("x"), graph);
    vec![
        (
            "illegal character in a graph IRI",
            triple(ex("g\u{1}").into()),
        ),
        (
            "illegal character in a graph blank node",
            triple(BlankNode::new_unchecked("g\u{1}").into()),
        ),
    ]
}

/// Serializes `sequence`, checking that exactly the quads at `refused_at` are refused, and returns
/// the document.
fn serialize(sequence: &[Quad], refused_at: &BTreeSet<usize>) -> Result<String, Box<dyn Error>> {
    let mut serializer = TriXSerializer::new().for_writer(Vec::new());
    for (index, quad) in sequence.iter().enumerate() {
        match serializer.serialize_quad(quad) {
            Ok(()) => assert!(
                !refused_at.contains(&index),
                "quad {index} was accepted: {quad}"
            ),
            Err(error) => {
                assert!(
                    refused_at.contains(&index),
                    "quad {index} was refused: {quad}: {error}"
                );
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            }
        }
    }
    Ok(String::from_utf8(serializer.finish()?)?)
}

/// Serializes `sequence` and checks that the document reads back to exactly its accepted quads.
fn check(reason: &str, sequence: &[Quad], refused_at: &BTreeSet<usize>) -> TestResult {
    let document = serialize(sequence, refused_at)?;
    let expected: Vec<String> = sequence
        .iter()
        .enumerate()
        .filter(|(index, _)| !refused_at.contains(index))
        .map(|(_, quad)| quad.to_string())
        .collect();
    let parsed = TriXParser::new()
        .for_reader(document.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("{reason}: the document does not parse: {error}\n{document}"))?;
    let actual: Vec<String> = parsed.iter().map(ToString::to_string).collect();
    assert_eq!(
        actual, expected,
        "{reason}: the document does not hold exactly the accepted quads\n{document}"
    );
    Ok(())
}

#[test]
fn a_refused_quad_leaves_no_trace_wherever_it_comes() -> TestResult {
    let accepted = accepted();
    let graphs: Vec<GraphName> = vec![
        GraphName::DefaultGraph,
        ex("g1").into(),
        ex("g2").into(),
        ex("other").into(),
    ];
    let mut sequences = 0;
    // At the start, inside the default graph, between two graphs, inside a named graph, and at
    // the end.
    for position in [0, 1, 2, 3, accepted.len()] {
        for graph in &graphs {
            for (reason, quad) in refused(graph) {
                let mut sequence = accepted.clone();
                sequence.insert(position, quad);
                check(reason, &sequence, &BTreeSet::from([position]))?;
                sequences += 1;
            }
        }
        for (reason, quad) in refused_graphs() {
            let mut sequence = accepted.clone();
            sequence.insert(position, quad);
            check(reason, &sequence, &BTreeSet::from([position]))?;
            sequences += 1;
        }
    }
    assert!(sequences >= 190, "{sequences} sequences");
    Ok(())
}

/// Every quad refused, and refusals one after another around accepted quads.
#[test]
fn consecutive_refusals_leave_no_trace() -> TestResult {
    let refused: Vec<Quad> = refused(&ex("g1").into())
        .into_iter()
        .chain(refused_graphs())
        .map(|(_, quad)| quad)
        .collect();
    let all_refused: BTreeSet<usize> = (0..refused.len()).collect();
    check("only refused quads", &refused, &all_refused)?;

    let mut sequence = refused.clone();
    sequence.extend(accepted());
    sequence.extend(refused.iter().cloned());
    let refused_at: BTreeSet<usize> = (0..refused.len())
        .chain(refused.len() + accepted().len()..sequence.len())
        .collect();
    check("refusals around accepted quads", &sequence, &refused_at)
}
