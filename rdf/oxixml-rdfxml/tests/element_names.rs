//! The names the serializer gives elements, and the prefixes it declares.

use oxixml_model::vocab::rdf;
use oxixml_model::{Literal, NamedNode, Triple};
use oxixml_rdfxml::{RdfXmlParser, RdfXmlSerializer};
use std::error::Error;

type TestResult = Result<(), Box<dyn Error>>;

fn node(iri: &str) -> NamedNode {
    NamedNode::new_unchecked(iri)
}

fn serialize(serializer: RdfXmlSerializer, triples: &[Triple]) -> Result<String, Box<dyn Error>> {
    let mut writer = serializer.for_writer(Vec::new());
    for triple in triples {
        writer.serialize_triple(triple)?;
    }
    Ok(String::from_utf8(writer.finish()?)?)
}

fn parse(document: &str) -> Result<Vec<Triple>, Box<dyn Error>> {
    Ok(RdfXmlParser::new()
        .for_slice(document)
        .collect::<Result<_, _>>()?)
}

/// RDF/XML 1.1 §7.2.7 propertyElementURIs excludes the `oldTerms` of §7.2.4, which the parser
/// rejects.
#[test]
fn the_withdrawn_terms_are_refused_as_predicates() {
    for term in ["aboutEach", "aboutEachPrefix", "bagID"] {
        let iri = format!("http://www.w3.org/1999/02/22-rdf-syntax-ns#{term}");
        let result = RdfXmlSerializer::new()
            .for_writer(Vec::new())
            .serialize_triple(&Triple::new(
                node("http://e/s"),
                node(&iri),
                node("http://e/o"),
            ));
        assert_eq!(
            result.map_err(|error| error.to_string()),
            Err("RDF/XML reserved syntax term is not allowed as a predicate".to_owned())
        );
    }
}

/// A type that cannot name an element is written with `rdf:type`: an IRI that does not end in an
/// XML name, or a syntax term (RDF/XML 1.1 §7.2.5 nodeElementURIs).
#[test]
fn a_type_without_an_element_name_is_a_property() -> TestResult {
    for class in [
        "http://e/",
        "http://e/1",
        "urn:x:",
        "http://www.w3.org/2000/xmlns/a",
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#bagID",
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#li",
    ] {
        let triples = [
            Triple::new(node("http://e/s"), rdf::TYPE, node(class)),
            Triple::new(
                node("http://e/s"),
                node("http://e/p"),
                Literal::new_simple_literal("v"),
            ),
        ];
        let document = serialize(RdfXmlSerializer::new(), &triples)?;
        let expected = format!(
            "<rdf:Description rdf:about=\"http://e/s\">\n\t\t<rdf:type rdf:resource=\"{class}\"/>"
        );
        assert!(document.contains(&expected), "{document}");
        assert_eq!(parse(&document)?, triples);
    }
    Ok(())
}

/// Namespaces in XML 1.0 §3: no prefix may be bound to the namespace of `xmlns`, which must not be
/// the default one either, and elements must not have the prefix `xmlns`.
#[test]
fn nothing_is_named_in_the_namespace_of_xmlns() -> TestResult {
    let triples = [Triple::new(
        node("http://e/s"),
        node("http://www.w3.org/2000/xmlns/foo"),
        node("http://e/o"),
    )];
    let document = serialize(RdfXmlSerializer::new(), &triples)?;
    assert!(
        document
            .contains("<oo xmlns=\"http://www.w3.org/2000/xmlns/f\" rdf:resource=\"http://e/o\"/>"),
        "{document}"
    );
    assert_eq!(parse(&document)?, triples);
    Ok(())
}

/// Namespaces in XML 1.0 §3 and [7] PrefixedAttName: a declaration that these forbid is left out,
/// and the document is well-formed without it.
#[test]
fn a_prefix_that_cannot_be_declared_is_left_out() -> TestResult {
    let triples = [Triple::new(
        node("http://e/s"),
        node("http://e/p"),
        node("http://e/o"),
    )];
    let expected = serialize(RdfXmlSerializer::new(), &triples)?;
    for (prefix, iri) in [
        ("a b", "http://e/"),
        ("1", "http://e/"),
        ("a:b", "http://e/"),
        ("xml", "http://e/"),
        ("xmlns", "http://e/"),
        ("x", "http://www.w3.org/XML/1998/namespace"),
        ("x", "http://www.w3.org/2000/xmlns/"),
        ("its", "http://e/"),
    ] {
        let serializer = RdfXmlSerializer::new().with_prefix(prefix, iri)?;
        assert_eq!(serialize(serializer, &triples)?, expected, "{prefix}");
    }
    let its = serialize(
        RdfXmlSerializer::new().with_prefix("its", "http://www.w3.org/2005/11/its")?,
        &triples,
    )?;
    assert!(
        its.contains(" xmlns:its=\"http://www.w3.org/2005/11/its\""),
        "{its}"
    );
    assert_eq!(parse(&its)?, triples);
    Ok(())
}
