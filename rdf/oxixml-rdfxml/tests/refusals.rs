//! A refused triple leaves no trace.
//!
//! For every reason the serializer can refuse a triple, the refused triple is put at the start, in
//! the middle and at the end of a sequence of accepted ones, under the subject before it, the
//! subject after it, or a subject of its own. Whatever the sequence, the finished document must
//! parse back to exactly the accepted triples: a refusal may neither leave part of the refused
//! triple behind nor change how the next triple is written.
//!
//! With the `rdf-12-unification-guard` feature and without `rdf-12`, the two RDF 1.2 terms the
//! RDF/XML 1.1 grammar cannot write are among the reasons as well.

use oxixml_model::vocab::rdf;
use oxixml_model::{BlankNode, Literal, NamedNode, NamedOrBlankNode, Triple};
use oxixml_rdfxml::{RdfXmlParser, RdfXmlSerializer};
use std::collections::BTreeSet;
use std::error::Error;
use std::io;

type TestResult = Result<(), Box<dyn Error>>;

fn ex(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("http://example.com/{local}"))
}

/// Triples the serializer accepts, over three subjects, including an `rdf:type` that opens a
/// subject (written as a typed node element) and one that does not.
fn accepted() -> Vec<Triple> {
    vec![
        Triple::new(ex("s1"), rdf::TYPE, ex("C")),
        Triple::new(ex("s1"), ex("p"), Literal::new_simple_literal("a")),
        Triple::new(ex("s1"), ex("q"), ex("o")),
        Triple::new(ex("s2"), ex("p"), Literal::new_simple_literal("b")),
        Triple::new(ex("s2"), rdf::TYPE, ex("D")),
        Triple::new(ex("s3"), ex("p"), Literal::new_simple_literal("c")),
    ]
}

/// One triple for each reason to refuse, all with `subject`.
fn refused(subject: &NamedOrBlankNode) -> Vec<(&'static str, Triple)> {
    let bad = "a\u{1}b";
    let triples = vec![
        (
            "reserved predicate",
            Triple::new(
                subject.clone(),
                NamedNode::new_unchecked("http://www.w3.org/1999/02/22-rdf-syntax-ns#li"),
                Literal::new_simple_literal("x"),
            ),
        ),
        (
            "illegal character in a literal value",
            Triple::new(subject.clone(), ex("p"), Literal::new_simple_literal(bad)),
        ),
        (
            "illegal character in a language tag",
            Triple::new(
                subject.clone(),
                ex("p"),
                Literal::new_language_tagged_literal_unchecked("x", "e\u{1}n"),
            ),
        ),
        (
            "illegal character in a datatype",
            Triple::new(
                subject.clone(),
                ex("p"),
                Literal::new_typed_literal("x", NamedNode::new_unchecked("http://e/\u{1}t")),
            ),
        ),
        (
            "illegal character in an object IRI",
            Triple::new(subject.clone(), ex("p"), ex(bad)),
        ),
        (
            "illegal character in a blank node object",
            Triple::new(subject.clone(), ex("p"), BlankNode::new_unchecked(bad)),
        ),
        (
            "illegal character in an rdf:type object",
            Triple::new(subject.clone(), rdf::TYPE, ex(bad)),
        ),
        (
            "predicate without a local name",
            Triple::new(
                subject.clone(),
                NamedNode::new_unchecked("http://example.com/"),
                Literal::new_simple_literal("x"),
            ),
        ),
        (
            "predicate ending in a digit",
            Triple::new(
                subject.clone(),
                NamedNode::new_unchecked("http://example.com/1"),
                Literal::new_simple_literal("x"),
            ),
        ),
        (
            "predicate ending in a colon",
            Triple::new(
                subject.clone(),
                NamedNode::new_unchecked("urn:x:"),
                Literal::new_simple_literal("x"),
            ),
        ),
        (
            "illegal character in a predicate namespace",
            Triple::new(
                subject.clone(),
                NamedNode::new_unchecked("http://e/\u{1}/p"),
                Literal::new_simple_literal("x"),
            ),
        ),
    ];
    #[cfg(all(feature = "rdf-12-unification-guard", not(feature = "rdf-12")))]
    let triples = {
        use oxixml_model::Term;
        let mut triples = triples;
        triples.push((
            "directional language-tagged string",
            Triple::new(
                subject.clone(),
                ex("p"),
                Literal::new_directional_language_tagged_literal_unchecked(
                    "x",
                    "en",
                    oxixml_model::BaseDirection::Rtl,
                ),
            ),
        ));
        triples.push((
            "triple term",
            Triple::new(
                subject.clone(),
                ex("p"),
                Term::Triple(Box::new(Triple::new(ex("a"), ex("b"), ex("c")))),
            ),
        ));
        triples
    };
    triples
}

/// One triple for each reason to refuse that lies in the subject itself.
fn refused_subjects() -> Vec<(&'static str, Triple)> {
    vec![
        (
            "illegal character in a subject IRI",
            Triple::new(ex("s\u{1}"), ex("p"), Literal::new_simple_literal("x")),
        ),
        (
            "illegal character in a subject blank node",
            Triple::new(
                BlankNode::new_unchecked("b\u{1}"),
                ex("p"),
                Literal::new_simple_literal("x"),
            ),
        ),
    ]
}

/// Serializes `sequence`, checking that exactly the triples at `refused_at` are refused, and
/// returns the document.
fn serialize(sequence: &[Triple], refused_at: &BTreeSet<usize>) -> Result<String, Box<dyn Error>> {
    let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
    for (index, triple) in sequence.iter().enumerate() {
        match serializer.serialize_triple(triple) {
            Ok(()) => assert!(
                !refused_at.contains(&index),
                "triple {index} was accepted: {triple}"
            ),
            Err(error) => {
                assert!(
                    refused_at.contains(&index),
                    "triple {index} was refused: {triple}: {error}"
                );
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            }
        }
    }
    Ok(String::from_utf8(serializer.finish()?)?)
}

/// Serializes `sequence` and checks that the document reads back to exactly its accepted triples.
fn check(reason: &str, sequence: &[Triple], refused_at: &BTreeSet<usize>) -> TestResult {
    let document = serialize(sequence, refused_at)?;
    let expected: BTreeSet<String> = sequence
        .iter()
        .enumerate()
        .filter(|(index, _)| !refused_at.contains(index))
        .map(|(_, triple)| triple.to_string())
        .collect();
    let parsed = RdfXmlParser::new()
        .for_reader(document.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("{reason}: the document does not parse: {error}\n{document}"))?;
    let actual: BTreeSet<String> = parsed.iter().map(ToString::to_string).collect();
    assert_eq!(
        actual, expected,
        "{reason}: the document does not hold exactly the accepted triples\n{document}"
    );
    assert_eq!(parsed.len(), expected.len(), "{reason}\n{document}");
    Ok(())
}

#[test]
fn a_refused_triple_leaves_no_trace_wherever_it_comes() -> TestResult {
    let accepted = accepted();
    let subjects: Vec<NamedOrBlankNode> = vec![
        ex("s1").into(),
        ex("s2").into(),
        ex("s3").into(),
        ex("other").into(),
    ];
    let mut sequences = 0;
    // At the start, before the first change of subject, in the middle of a subject, between two
    // subjects, and at the end.
    for position in [0, 1, 3, 4, accepted.len()] {
        for subject in &subjects {
            for (reason, triple) in refused(subject) {
                let mut sequence = accepted.clone();
                sequence.insert(position, triple);
                check(reason, &sequence, &BTreeSet::from([position]))?;
                sequences += 1;
            }
        }
        for (reason, triple) in refused_subjects() {
            let mut sequence = accepted.clone();
            sequence.insert(position, triple);
            check(reason, &sequence, &BTreeSet::from([position]))?;
            sequences += 1;
        }
    }
    assert!(sequences >= 170, "{sequences} sequences");
    Ok(())
}

/// Every triple refused, and refusals one after another around accepted triples.
#[test]
fn consecutive_refusals_leave_no_trace() -> TestResult {
    let subject: NamedOrBlankNode = ex("s1").into();
    let refused: Vec<Triple> = refused(&subject)
        .into_iter()
        .chain(refused_subjects())
        .map(|(_, triple)| triple)
        .collect();
    let all_refused: BTreeSet<usize> = (0..refused.len()).collect();
    check("only refused triples", &refused, &all_refused)?;

    let mut sequence = refused.clone();
    sequence.extend(accepted());
    sequence.extend(refused.iter().cloned());
    let refused_at: BTreeSet<usize> = (0..refused.len())
        .chain(refused.len() + accepted().len()..sequence.len())
        .collect();
    check("refusals around accepted triples", &sequence, &refused_at)
}

/// The message says what the character is in.
#[test]
fn the_refusal_of_a_character_names_its_place() {
    let s = NamedNode::new_unchecked("http://example.com/s");
    let literal = || Literal::new_simple_literal("x");
    for (triple, what) in [
        (Triple::new(ex("s\u{1}"), ex("p"), literal()), "IRI"),
        (
            Triple::new(BlankNode::new_unchecked("b\u{1}"), ex("p"), literal()),
            "blank node label",
        ),
        (
            Triple::new(
                s.clone(),
                NamedNode::new_unchecked("http://e/\u{1}/p"),
                literal(),
            ),
            "IRI",
        ),
        (Triple::new(s.clone(), ex("p"), ex("o\u{1}")), "IRI"),
        (
            Triple::new(s.clone(), ex("p"), BlankNode::new_unchecked("b\u{1}")),
            "blank node label",
        ),
        (
            Triple::new(s.clone(), ex("p"), Literal::new_simple_literal("\u{1}")),
            "literal value",
        ),
        (
            Triple::new(
                s.clone(),
                ex("p"),
                Literal::new_language_tagged_literal_unchecked("x", "e\u{1}"),
            ),
            "language tag",
        ),
        (
            Triple::new(s, ex("p"), Literal::new_typed_literal("x", ex("t\u{1}"))),
            "IRI",
        ),
    ] {
        let result = RdfXmlSerializer::new()
            .for_writer(Vec::new())
            .serialize_triple(&triple);
        assert_eq!(
            result.map_err(|error| error.to_string()),
            Err(format!(
                "{what} contains U+0001, which the XML `Char` production forbids and cannot be serialized as RDF/XML"
            ))
        );
    }
}
