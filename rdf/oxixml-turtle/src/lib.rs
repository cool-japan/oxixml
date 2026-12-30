//! `oxixml-turtle` — streaming parsers and serializers for the RDF Turtle family of
//! syntaxes: [N-Triples](https://www.w3.org/TR/n-triples/),
//! [N-Quads](https://www.w3.org/TR/n-quads/), [Turtle](https://www.w3.org/TR/turtle/),
//! [TriG](https://www.w3.org/TR/trig/) and [Notation3](https://w3c.github.io/N3/spec/).
//!
//! Part of the [OxiXML](https://github.com/cool-japan/oxixml) workspace — the COOLJAPAN
//! Pure-Rust foundation for all XML and RDF processing. This crate is the `std`-only,
//! dependency-light replacement for [`oxttl`](https://crates.io/crates/oxttl), mirroring its
//! public API so that code written against `oxttl` ports over by changing only the `use` path.
//!
//! Every format exposes a builder-style parser (`*Parser::new()`) with:
//!
//! * `for_slice` / `for_reader` iterators that yield `Result<Triple, TurtleParseError>` (or
//!   `Quad` for the quad formats),
//! * a low-level incremental push API (`LowLevel*Parser`) that consumes bytes and produces
//!   parse events, exposing [`prefixes`](turtle::LowLevelTurtleParser::prefixes) and
//!   [`base_iri`](turtle::LowLevelTurtleParser::base_iri) accessors mid-parse,
//! * syntax errors carrying precise [`TextPosition`] line/column/offset ranges.
//!
//! Serializers offer the mirrored `for_writer` and low-level forms.
//!
//! # Features
//!
//! * `rdf-12` — RDF 1.2 / RDF-star: quoted/triple terms and directional language-tagged
//!   strings, forwarded to [`oxixml-model`](oxixml_model).
//! * `async-tokio` — asynchronous parsing and serialization on top of `tokio`'s `AsyncRead`
//!   and `AsyncWrite`, mirroring `oxttl`'s feature of the same name: every parser gains
//!   `for_tokio_async_reader` and every serializer gains `for_tokio_async_writer`. The async
//!   wrappers feed the very same incremental cores as the blocking ones, so parsing behaviour
//!   is identical. Off by default, keeping the default build third-party-free.
//!
//! Cargo unifies features across a build, so another crate may enable `oxixml-model/rdf-12`
//! while this crate's `rdf-12` stays off. The data model then contains triple terms and
//! directional language-tagged literals that this crate was not compiled for. The parsers keep
//! accepting RDF 1.1 syntax only and never produce such terms. The N-Triples, N-Quads, Turtle and
//! TriG serializers write them in RDF 1.2 syntax through the data model's own `Display` (a triple
//! term as `<<( s p o )>>` with full IRIs, a literal as `"text"@lang--ltr`), output that this
//! crate cannot parse back in that configuration. [`n3::N3Term`] has no variant for a triple
//! term there, so its infallible `From<Term>` conversion replaces a triple term by a fresh blank
//! node, a statement that the original entails. The `rdf-12-unification-guard` feature, meant
//! for this crate's own tests, reproduces that configuration.
//!
//! # Example: parsing Turtle
//!
//! ```
//! use oxixml_turtle::TurtleParser;
//! use oxixml_model::vocab::rdf;
//! use oxixml_model::NamedNode;
//!
//! let data = br#"@base <http://example.com/> .
//! @prefix schema: <http://schema.org/> .
//! <foo> a schema:Person ;
//!     schema:name "Foo" ."#;
//!
//! let schema_person = NamedNode::new("http://schema.org/Person")?;
//! let mut count = 0;
//! for triple in TurtleParser::new().for_slice(data) {
//!     let triple = triple?;
//!     if triple.predicate == rdf::TYPE {
//!         assert!(triple.object == schema_person);
//!     }
//!     count += 1;
//! }
//! assert_eq!(count, 2);
//! # Result::<_, Box<dyn std::error::Error>>::Ok(())
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(missing_docs)]

mod chunker;
mod lexer;
mod line_formats;
pub mod n3;
pub mod nquads;
pub mod ntriples;
mod terse;
mod toolkit;
pub mod trig;
pub mod turtle;

pub use crate::n3::N3Parser;
pub use crate::nquads::{NQuadsParser, NQuadsSerializer};
pub use crate::ntriples::{NTriplesParser, NTriplesSerializer};
pub use crate::toolkit::{TextPosition, TurtleParseError, TurtleSyntaxError};
pub use crate::trig::{TriGParser, TriGSerializer};
pub use crate::turtle::{TurtleParser, TurtleSerializer};

pub(crate) const MIN_BUFFER_SIZE: usize = 4096;
/// Represents a reasonable default max buffer size in bytes for parsing
/// rdf data
pub(crate) const DEFAULT_MAX_BUFFER_SIZE: usize = 4096 * 4096;
pub(crate) const MIN_PARALLEL_CHUNK_SIZE: usize = 16384;
/// How deep triple terms may be nested, as in the term parser of `oxixml-model`: comparing, writing
/// and dropping a term recurses into it.
#[cfg(feature = "rdf-12")]
pub(crate) const MAX_TRIPLE_TERM_NESTING: usize = 128;
/// What is wrong with a triple term nested deeper than that.
#[cfg(feature = "rdf-12")]
pub(crate) const TRIPLE_TERM_NESTING_ERROR: &str = "Triple terms are nested more than 128 deep";
