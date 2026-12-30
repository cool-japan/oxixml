//! What RDF/XML 1.2 adds to RDF/XML 1.1, after the W3C Working Draft of 10 December 2026
//! ([WD-rdf12-xml-20261210](https://www.w3.org/TR/2026/WD-rdf12-xml-20261210/)).
//!
//! The `rdf-12` feature switches it on. Without it the names below have the meaning RDF/XML 1.1
//! gives them, which is none, and no direction and no triple term is ever built.

use crate::error::RdfXmlSyntaxError;
use oxixml_model::{Literal, OxString, Term, Triple};

/// Whether the parser and the serializer know RDF/XML 1.2.
pub(crate) const ENABLED: bool = cfg!(feature = "rdf-12");

/// The namespace of the `its:dir` and `its:version` attributes (ITS 2.0).
pub(crate) const ITS_NAMESPACE: &str = "http://www.w3.org/2005/11/its";
/// The `rdf:annotation` attribute.
pub(crate) const RDF_ANNOTATION: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#annotation";
/// The `rdf:annotationNodeID` attribute.
pub(crate) const RDF_ANNOTATION_NODE_ID: &str =
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#annotationNodeID";
/// The `rdf:version` attribute.
pub(crate) const RDF_VERSION: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#version";
/// The property from a reifier to a triple term.
pub(crate) const RDF_REIFIES: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies";

/// Whether `iri` is one of the names RDF/XML 1.2 adds to the `coreSyntaxTerms` (§6.2.2): they name
/// attributes only, neither a node, nor a property, nor a property attribute.
pub(crate) fn is_added_syntax_term(iri: &str) -> bool {
    ENABLED && [RDF_ANNOTATION, RDF_ANNOTATION_NODE_ID, RDF_VERSION].contains(&iri)
}

/// The base direction of a literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    /// `its:dir="ltr"`.
    Ltr,
    /// `its:dir="rtl"`.
    Rtl,
}

/// The accessors of an element event that RDF/XML 1.2 adds, and that an element without the
/// attribute takes from its parent (§5.1.2).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Scope {
    /// The value of `its:dir`: `None` for the empty string.
    pub(crate) direction: Option<Direction>,
    /// Whether `rdf:version` announces RDF 1.2.
    pub(crate) announces_rdf_12: bool,
}

impl Scope {
    /// The direction of a literal in `language`: a literal has a direction only with a language.
    pub(crate) fn literal(self, value: OxString, language: Option<OxString>) -> Literal {
        match (language, self.direction) {
            (None, _) => Literal::new_simple_literal(value),
            (Some(language), None) => {
                Literal::new_language_tagged_literal_unchecked(value, language)
            }
            (Some(language), Some(direction)) => directional_literal(value, language, direction),
        }
    }
}

/// Whether the value of an `rdf:version` attribute announces RDF 1.2: `1.2-basic`, `1.2` or
/// greater (§5.1.2). The version labels are those of RDF 1.2 Concepts §2.1.
pub(crate) fn announces_rdf_12(version: &str) -> bool {
    let number = version.strip_suffix("-basic").unwrap_or(version);
    let Some((major, minor)) = number.split_once('.') else {
        return false;
    };
    // `parse` takes a sign.
    let is_number = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if !is_number(major) || !is_number(minor) {
        return false;
    }
    let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>()) else {
        return false;
    };
    (major, minor) >= (1, 2)
}

/// Reads the value of an `its:dir` attribute.
pub(crate) fn parse_direction(value: &str) -> Result<Option<Direction>, RdfXmlSyntaxError> {
    match value {
        "" => Ok(None),
        "ltr" => Ok(Some(Direction::Ltr)),
        "rtl" => Ok(Some(Direction::Rtl)),
        _ => Err(RdfXmlSyntaxError::msg(format!(
            "`{value}` is not a valid its:dir value: `ltr`, `rtl` or nothing is expected"
        ))),
    }
}

#[cfg(feature = "rdf-12")]
fn directional_literal(value: OxString, language: OxString, direction: Direction) -> Literal {
    use oxixml_model::BaseDirection;
    Literal::new_directional_language_tagged_literal_unchecked(
        value,
        language,
        match direction {
            Direction::Ltr => BaseDirection::Ltr,
            Direction::Rtl => BaseDirection::Rtl,
        },
    )
}

/// No attribute gives a [`Direction`] without the feature.
#[cfg(not(feature = "rdf-12"))]
fn directional_literal(value: OxString, language: OxString, _: Direction) -> Literal {
    Literal::new_language_tagged_literal_unchecked(value, language)
}

/// The triple term that `graph`, the content of an `rdf:parseType="Triple"` property element,
/// describes.
///
/// # Errors
///
/// When the graph is not made of exactly one triple (§6.2.19).
#[cfg(feature = "rdf-12")]
pub(crate) fn triple_term(graph: Vec<Triple>) -> Result<Term, RdfXmlSyntaxError> {
    let mut triples = graph.into_iter();
    // A graph is a set: the same triple twice is one triple.
    match triples.next() {
        Some(triple) if triples.all(|other| other == triple) => Ok(triple.into()),
        _ => Err(RdfXmlSyntaxError::msg(
            "The content of an rdf:parseType=\"Triple\" property element must describe exactly one triple",
        )),
    }
}

/// `rdf:parseType="Triple"` is any other parse type without the feature.
#[cfg(not(feature = "rdf-12"))]
pub(crate) fn triple_term(_: Vec<Triple>) -> Result<Term, RdfXmlSyntaxError> {
    Err(RdfXmlSyntaxError::msg(
        "The `rdf-12` feature is needed to read triple terms",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RDF 1.2 Concepts §2.1 lists "1.1", "1.2-basic" and "1.2".
    #[test]
    fn versions_that_announce_rdf_12() {
        for version in ["1.2", "1.2-basic", "1.3", "1.10", "2.0"] {
            assert!(announces_rdf_12(version), "{version}");
        }
        for version in [
            "",
            "1",
            "1.1",
            "1.0",
            "0.9",
            "1.2-other",
            "1.2.",
            "+1.+2",
            "one.two",
        ] {
            assert!(!announces_rdf_12(version), "{version}");
        }
    }
}
