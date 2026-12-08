//! Regression tests for the Cargo feature-unification hazard.
//!
//! Any crate of a build may enable `oxixml-model/rdf-12`, which adds triple terms and
//! directional language-tagged literals to the data model, while this crate has no `rdf-12`
//! feature of its own. These tests only exist in that configuration:
//!
//! ```text
//! cargo test -p oxixml-hdt --features rdf-12-unification-guard
//! ```
//!
//! They check that both RDF 1.2 terms survive a write and a read unchanged.
#![cfg(feature = "rdf-12-unification-guard")]

use oxixml_hdt::{Hdt, HdtWriter};
use oxixml_model::{BaseDirection, BlankNode, Literal, NamedNode, Term, Triple};
use std::error::Error;

type TestResult = Result<(), Box<dyn Error>>;

fn ex(local: &str) -> Result<NamedNode, Box<dyn Error>> {
    Ok(NamedNode::new(format!("http://example.com/{local}"))?)
}

#[test]
fn rdf_12_terms_round_trip() -> TestResult {
    let directional = Literal::new_directional_language_tagged_literal(
        "a \"quoted\" text",
        "ar",
        BaseDirection::Rtl,
    )?;
    let triple_term = Term::Triple(Box::new(Triple::new(
        BlankNode::new("b")?,
        ex("p")?,
        Literal::new_directional_language_tagged_literal("x", "en", BaseDirection::Ltr)?,
    )));
    let mut triples = vec![
        Triple::new(ex("s")?, ex("p")?, directional),
        Triple::new(
            ex("s")?,
            ex("p")?,
            Literal::new_language_tagged_literal("same text", "ar")?,
        ),
        Triple::new(ex("s")?, ex("q")?, triple_term),
    ];
    let mut bytes = Vec::new();
    HdtWriter::new().write(&mut bytes, triples.clone())?;

    let mut read: Vec<Triple> = Hdt::from_bytes(&bytes)?
        .triples()
        .collect::<Result<_, _>>()?;
    read.sort_by_key(ToString::to_string);
    triples.sort_by_key(ToString::to_string);
    assert_eq!(read, triples);
    Ok(())
}
