//! How the serializer treats RDF 1.2 terms, in every build of the data model.
//!
//! * Always: RDF 1.1 output is unchanged.
//! * With this crate's `rdf-12` feature: a directional language-tagged string is written with
//!   `@direction`, whatever `rdf_direction` says, and a triple term is refused.
//! * With `oxixml-model/rdf-12` switched on by another crate of the build but this crate's
//!   `rdf-12` off (reproduced by `--features rdf-12-unification-guard`): both RDF 1.2 terms are
//!   refused, and nothing is written.

use oxixml_jsonld::JsonLdSerializer;
use oxixml_model::{BlankNode, GraphName, Literal, NamedNode, Quad};
use std::error::Error;

type TestResult = Result<(), Box<dyn Error>>;

fn ex(local: &str) -> Result<NamedNode, Box<dyn Error>> {
    Ok(NamedNode::new(format!("http://example.com/{local}"))?)
}

/// Serializes `quads` with the streaming serializer.
fn serialize(quads: &[Quad]) -> Result<std::io::Result<Vec<u8>>, Box<dyn Error>> {
    let mut serializer = JsonLdSerializer::new().for_writer(Vec::new());
    for quad in quads {
        serializer.serialize_quad(quad)?;
    }
    Ok(serializer.finish())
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

/// The bytes the serializer wrote for [`rdf_11_quads`] before RDF 1.2 terms were handled.
const RDF_11_DOCUMENT: &str = r#"[{"@id":"http://example.com/s","http://example.com/p":[{"@language":"en","@value":"hello"},{"@value":"plain"}],"http://example.com/q":[{"@value":"42","@type":"http://www.w3.org/2001/XMLSchema#integer"},{"@value":"x","@type":"http://example.com/dt"},{"@id":"_:b1"}]},{"@id":"_:b1","http://example.com/p":[{"@language":"fr-ca","@value":"bonjour"}]},{"@id":"http://example.com/g","@graph":[{"@id":"http://example.com/s","http://example.com/p":[{"@id":"http://example.com/o"}]},{"@id":"_:b1","http://example.com/p":[{"@value":"in graph"}]}]}]"#;

#[test]
fn rdf_11_output_is_unchanged() -> TestResult {
    assert_eq!(
        String::from_utf8(serialize(&rdf_11_quads()?)??)?,
        RDF_11_DOCUMENT
    );
    Ok(())
}

#[cfg(any(feature = "rdf-12", feature = "rdf-12-unification-guard"))]
fn triple_term_quad() -> Result<Quad, Box<dyn Error>> {
    use oxixml_model::{Term, Triple};
    Ok(Quad::new(
        ex("s")?,
        ex("p")?,
        Term::Triple(Box::new(Triple::new(ex("a")?, ex("b")?, ex("c")?))),
        GraphName::DefaultGraph,
    ))
}

#[cfg(any(feature = "rdf-12", feature = "rdf-12-unification-guard"))]
fn directional_quad(direction: oxixml_model::BaseDirection) -> Result<Quad, Box<dyn Error>> {
    Ok(Quad::new(
        ex("s")?,
        ex("p")?,
        Literal::new_directional_language_tagged_literal("hello", "en", direction)?,
        GraphName::DefaultGraph,
    ))
}

/// Asserts that serializing `quads` fails with `code` and `message`, writing nothing.
#[cfg(any(feature = "rdf-12", feature = "rdf-12-unification-guard"))]
fn assert_refused(
    quads: &[Quad],
    code: oxixml_jsonld::JsonLdErrorCode,
    message: &str,
) -> TestResult {
    use oxixml_jsonld::{JsonLdOptions, from_rdf};
    let error = from_rdf(quads, &JsonLdOptions::new())
        .err()
        .ok_or("expected the dataset to be refused")?;
    assert_eq!(error.code(), Some(code));
    assert_eq!(error.message(), message);

    let mut written = Vec::new();
    let mut serializer = JsonLdSerializer::new().for_writer(&mut written);
    for quad in quads {
        serializer.serialize_quad(quad)?;
    }
    let error = serializer
        .finish()
        .err()
        .ok_or("expected the dataset to be refused")?;
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains(message), "{error}");
    assert!(
        written.is_empty(),
        "nothing is written for a refused dataset"
    );
    Ok(())
}

#[cfg(any(feature = "rdf-12", feature = "rdf-12-unification-guard"))]
const TRIPLE_TERM_REFUSAL: &str = "JSON-LD 1.1 cannot represent an RDF 1.2 triple term";

#[cfg(feature = "rdf-12")]
mod with_rdf_12 {
    use super::*;
    use oxixml_jsonld::{JsonLdErrorCode, JsonLdOptions, RdfDirection, from_rdf, to_rdf};
    use oxixml_model::BaseDirection;

    #[test]
    fn a_directional_literal_is_written_with_its_direction() -> TestResult {
        for (direction, name) in [(BaseDirection::Ltr, "ltr"), (BaseDirection::Rtl, "rtl")] {
            let document = String::from_utf8(serialize(&[directional_quad(direction)?])??)?;
            assert_eq!(
                document,
                format!(
                    r#"[{{"@id":"http://example.com/s","http://example.com/p":[{{"@language":"en","@direction":"{name}","@value":"hello"}}]}}]"#
                )
            );
        }
        Ok(())
    }

    #[test]
    fn rdf_direction_does_not_change_how_a_directional_literal_is_written() -> TestResult {
        let quads = [directional_quad(BaseDirection::Rtl)?];
        let expected = from_rdf(&quads, &JsonLdOptions::new())?;
        for rdf_direction in [RdfDirection::I18nDatatype, RdfDirection::CompoundLiteral] {
            let options = JsonLdOptions {
                rdf_direction,
                ..JsonLdOptions::new()
            };
            assert_eq!(from_rdf(&quads, &options)?, expected);
        }
        Ok(())
    }

    /// Reading follows JSON-LD 1.1: `rdfDirection` null drops `@direction`; the RDF 1.1
    /// encodings keep it.
    #[test]
    fn reading_follows_json_ld_1_1() -> TestResult {
        let document = from_rdf(
            &[directional_quad(BaseDirection::Rtl)?],
            &JsonLdOptions::new(),
        )?;
        let plain = to_rdf(document.clone(), &JsonLdOptions::new())?;
        assert_eq!(
            plain,
            [Quad::new(
                ex("s")?,
                ex("p")?,
                Literal::new_language_tagged_literal("hello", "en")?,
                GraphName::DefaultGraph,
            )]
        );
        let options = JsonLdOptions {
            rdf_direction: RdfDirection::I18nDatatype,
            ..JsonLdOptions::new()
        };
        assert_eq!(
            to_rdf(document, &options)?,
            [Quad::new(
                ex("s")?,
                ex("p")?,
                Literal::new_typed_literal(
                    "hello",
                    NamedNode::new("https://www.w3.org/ns/i18n#en_rtl")?
                ),
                GraphName::DefaultGraph,
            )]
        );
        Ok(())
    }

    #[test]
    fn a_triple_term_is_refused() -> TestResult {
        assert_refused(
            &[triple_term_quad()?],
            JsonLdErrorCode::UnsupportedTripleTerm,
            TRIPLE_TERM_REFUSAL,
        )
    }
}

#[cfg(all(feature = "rdf-12-unification-guard", not(feature = "rdf-12")))]
mod without_rdf_12 {
    use super::*;
    use oxixml_jsonld::JsonLdErrorCode;
    use oxixml_model::BaseDirection;

    const DIRECTIONAL_REFUSAL: &str = "writing an RDF 1.2 directional language-tagged string as \
                                       JSON-LD requires the `rdf-12` feature of oxixml-jsonld";

    #[test]
    fn a_directional_literal_is_refused() -> TestResult {
        for direction in [BaseDirection::Ltr, BaseDirection::Rtl] {
            let mut quads = rdf_11_quads()?;
            quads.push(directional_quad(direction)?);
            assert_refused(
                &quads,
                JsonLdErrorCode::UnsupportedDirectionalLiteral,
                DIRECTIONAL_REFUSAL,
            )?;
        }
        Ok(())
    }

    #[test]
    fn a_triple_term_is_refused() -> TestResult {
        let mut quads = rdf_11_quads()?;
        quads.insert(0, triple_term_quad()?);
        assert_refused(
            &quads,
            JsonLdErrorCode::UnsupportedTripleTerm,
            TRIPLE_TERM_REFUSAL,
        )
    }

    /// Only a language-tagged string with the `rdf:dirLangString` datatype is refused: a typed
    /// literal that merely names that datatype is an ordinary RDF 1.1 literal.
    #[test]
    fn a_typed_literal_naming_the_datatype_is_not_refused() -> TestResult {
        let datatype = NamedNode::new("http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString")?;
        let quad = Quad::new(
            ex("s")?,
            ex("p")?,
            Literal::new_typed_literal("hello", datatype),
            GraphName::DefaultGraph,
        );
        let document = String::from_utf8(serialize(&[quad])??)?;
        assert_eq!(
            document,
            r#"[{"@id":"http://example.com/s","http://example.com/p":[{"@value":"hello","@type":"http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString"}]}]"#
        );
        Ok(())
    }
}
