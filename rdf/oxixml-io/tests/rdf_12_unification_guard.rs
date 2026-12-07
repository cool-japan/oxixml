//! Regression tests for the Cargo feature-unification hazard, through the public API.
//!
//! Any crate of a build may enable `oxixml-turtle/rdf-12` (and with it `oxixml-model/rdf-12`)
//! while this crate's own `rdf-12` feature stays off. The Turtle backend then parses triple
//! terms that this crate was not compiled for. These tests only exist in that configuration:
//!
//! ```text
//! cargo test -p oxixml-io --features rdf-12-unification-guard
//! ```
#![cfg(all(feature = "rdf-12-unification-guard", not(feature = "rdf-12")))]

use oxixml_io::{RdfFormat, RdfParser};
use oxixml_model::{BlankNode, Literal, NamedNode, Quad, Term, Triple};
use std::error::Error;

const DOCUMENT: &str =
    "<http://example.com/s> <http://example.com/p> <<( _:x <http://example.com/q> \"o\" )>> .\n";

#[test]
fn a_triple_term_passes_through_unchanged() -> Result<(), Box<dyn Error>> {
    let quads = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(DOCUMENT)
        .collect::<Result<Vec<_>, _>>()?;
    let expected = Quad::new(
        NamedNode::new("http://example.com/s")?,
        NamedNode::new("http://example.com/p")?,
        Term::Triple(Box::new(Triple::new(
            BlankNode::new("x")?,
            NamedNode::new("http://example.com/q")?,
            Literal::new_simple_literal("o"),
        ))),
        oxixml_model::GraphName::DefaultGraph,
    );
    assert_eq!(quads, [expected]);
    Ok(())
}

#[test]
fn renaming_the_blank_nodes_of_a_triple_term_is_refused() {
    let results = RdfParser::from_format(RdfFormat::Turtle)
        .rename_blank_nodes()
        .for_slice(DOCUMENT)
        .collect::<Vec<_>>();
    assert_eq!(results.len(), 1, "{results:?}");
    let message = results
        .into_iter()
        .find_map(Result::err)
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(message.contains("`rdf-12`"), "{message}");
}
