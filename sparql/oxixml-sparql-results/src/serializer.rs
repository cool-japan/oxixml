//! [`QueryResultsSerializer`]: serialization entry point for the four SPARQL query results
//! formats.

#[cfg(feature = "async-tokio")]
use crate::csv::{
    TokioAsyncWriterCsvSolutionsSerializer, TokioAsyncWriterTsvSolutionsSerializer,
    tokio_async_write_boolean_csv_result,
};
use crate::csv::{
    WriterCsvSolutionsSerializer, WriterTsvSolutionsSerializer, write_boolean_csv_result,
};
use crate::format::QueryResultsFormat;
#[cfg(feature = "async-tokio")]
use crate::json::{TokioAsyncWriterJsonSolutionsSerializer, tokio_async_write_boolean_json_result};
use crate::json::{WriterJsonSolutionsSerializer, write_boolean_json_result};
#[cfg(feature = "async-tokio")]
use crate::xml::{TokioAsyncWriterXmlSolutionsSerializer, tokio_async_write_boolean_xml_result};
use crate::xml::{WriterXmlSolutionsSerializer, write_boolean_xml_result};
use oxixml_model::{Term, Variable};
use std::io::{self, Write};
#[cfg(feature = "async-tokio")]
use tokio::io::AsyncWrite;

/// A serializer for [SPARQL query](https://www.w3.org/TR/sparql11-query/) results serialization
/// formats.
///
/// It currently supports the following formats:
/// * [SPARQL Query Results XML Format](https://www.w3.org/TR/rdf-sparql-XMLres/)
///   ([`QueryResultsFormat::Xml`]).
/// * [SPARQL Query Results JSON Format](https://www.w3.org/TR/sparql11-results-json/)
///   ([`QueryResultsFormat::Json`]).
/// * [SPARQL Query Results CSV Format](https://www.w3.org/TR/sparql11-results-csv-tsv/)
///   ([`QueryResultsFormat::Csv`]).
/// * [SPARQL Query Results TSV Format](https://www.w3.org/TR/sparql11-results-csv-tsv/)
///   ([`QueryResultsFormat::Tsv`]).
///
/// Example in JSON (the API is the same for XML, CSV and TSV):
/// ```
/// use oxixml_model::{Literal, Variable};
/// use oxixml_sparql_results::{QueryResultsFormat, QueryResultsSerializer};
/// use std::iter::once;
///
/// let json_serializer = QueryResultsSerializer::from_format(QueryResultsFormat::Json);
///
/// // boolean
/// let mut buffer = Vec::new();
/// json_serializer.clone().serialize_boolean_to_writer(&mut buffer, true)?;
/// assert_eq!(buffer, br#"{"head":{},"boolean":true}"#);
///
/// // solutions
/// let mut buffer = Vec::new();
/// let mut serializer = json_serializer
///     .serialize_solutions_to_writer(&mut buffer, vec![Variable::new("foo")?, Variable::new("bar")?])?;
/// serializer.serialize(once((&Variable::new("foo")?, &Literal::new_simple_literal("test").into())))?;
/// serializer.finish()?;
/// assert_eq!(
///     buffer,
///     br#"{"head":{"vars":["foo","bar"]},"results":{"bindings":[{"foo":{"type":"literal","value":"test"}}]}}"#
/// );
/// # Result::<_, Box<dyn std::error::Error>>::Ok(())
/// ```
#[must_use]
#[derive(Clone)]
pub struct QueryResultsSerializer {
    format: QueryResultsFormat,
}

impl QueryResultsSerializer {
    /// Builds a serializer for the given format.
    #[inline]
    pub const fn from_format(format: QueryResultsFormat) -> Self {
        Self { format }
    }

    /// Writes a boolean query result (from an `ASK` query) into the given [`Write`]
    /// implementation.
    pub fn serialize_boolean_to_writer<W: Write>(self, writer: W, value: bool) -> io::Result<W> {
        match self.format {
            QueryResultsFormat::Xml => write_boolean_xml_result(writer, value),
            QueryResultsFormat::Json => write_boolean_json_result(writer, value),
            QueryResultsFormat::Csv | QueryResultsFormat::Tsv => {
                write_boolean_csv_result(writer, value)
            }
        }
    }

    /// Writes a boolean query result (from an `ASK` query) into the given [`AsyncWrite`]
    /// implementation.
    ///
    /// This is the asynchronous counterpart of
    /// [`serialize_boolean_to_writer`](Self::serialize_boolean_to_writer).
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying writer fails.
    #[cfg(feature = "async-tokio")]
    pub async fn serialize_boolean_to_tokio_async_write<W: AsyncWrite + Unpin>(
        self,
        writer: W,
        value: bool,
    ) -> io::Result<W> {
        match self.format {
            QueryResultsFormat::Xml => tokio_async_write_boolean_xml_result(writer, value).await,
            QueryResultsFormat::Json => tokio_async_write_boolean_json_result(writer, value).await,
            QueryResultsFormat::Csv | QueryResultsFormat::Tsv => {
                tokio_async_write_boolean_csv_result(writer, value).await
            }
        }
    }

    /// Returns a [`WriterSolutionsSerializer`] allowing writing query solutions into the given
    /// [`Write`] implementation.
    ///
    /// <div class="warning">
    ///
    /// Do not forget to run the [`finish`](WriterSolutionsSerializer::finish()) method to
    /// properly write the last bytes of the file.</div>
    ///
    /// <div class="warning">
    ///
    /// This writer does unbuffered writes. You might want to use
    /// [`BufWriter`](io::BufWriter) to avoid that.</div>
    pub fn serialize_solutions_to_writer<W: Write>(
        self,
        writer: W,
        variables: Vec<Variable>,
    ) -> io::Result<WriterSolutionsSerializer<W>> {
        Ok(WriterSolutionsSerializer {
            formatter: match self.format {
                QueryResultsFormat::Xml => WriterSolutionsSerializerKind::Xml(Box::new(
                    WriterXmlSolutionsSerializer::start(writer, &variables)?,
                )),
                QueryResultsFormat::Json => WriterSolutionsSerializerKind::Json(
                    WriterJsonSolutionsSerializer::start(writer, &variables)?,
                ),
                QueryResultsFormat::Csv => WriterSolutionsSerializerKind::Csv(
                    WriterCsvSolutionsSerializer::start(writer, variables)?,
                ),
                QueryResultsFormat::Tsv => WriterSolutionsSerializerKind::Tsv(
                    WriterTsvSolutionsSerializer::start(writer, variables)?,
                ),
            },
        })
    }

    /// Returns a [`TokioAsyncWriterSolutionsSerializer`] allowing writing query solutions into
    /// the given [`AsyncWrite`] implementation.
    ///
    /// This is the asynchronous counterpart of
    /// [`serialize_solutions_to_writer`](Self::serialize_solutions_to_writer).
    ///
    /// <div class="warning">
    ///
    /// Do not forget to run the
    /// [`finish`](TokioAsyncWriterSolutionsSerializer::finish()) method to properly write the
    /// last bytes of the file.</div>
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying writer fails.
    #[cfg(feature = "async-tokio")]
    pub async fn serialize_solutions_to_tokio_async_write<W: AsyncWrite + Unpin>(
        self,
        writer: W,
        variables: Vec<Variable>,
    ) -> io::Result<TokioAsyncWriterSolutionsSerializer<W>> {
        Ok(TokioAsyncWriterSolutionsSerializer {
            formatter: match self.format {
                QueryResultsFormat::Xml => TokioAsyncWriterSolutionsSerializerKind::Xml(Box::new(
                    TokioAsyncWriterXmlSolutionsSerializer::start(writer, &variables).await?,
                )),
                QueryResultsFormat::Json => TokioAsyncWriterSolutionsSerializerKind::Json(
                    TokioAsyncWriterJsonSolutionsSerializer::start(writer, &variables).await?,
                ),
                QueryResultsFormat::Csv => TokioAsyncWriterSolutionsSerializerKind::Csv(
                    TokioAsyncWriterCsvSolutionsSerializer::start(writer, variables).await?,
                ),
                QueryResultsFormat::Tsv => TokioAsyncWriterSolutionsSerializerKind::Tsv(
                    TokioAsyncWriterTsvSolutionsSerializer::start(writer, variables).await?,
                ),
            },
        })
    }
}

/// Allows writing query results into an [`AsyncWrite`] implementation.
///
/// Built using [`QueryResultsSerializer::serialize_solutions_to_tokio_async_write`].
///
/// <div class="warning">
///
/// Do not forget to run the [`finish`](Self::finish()) method to properly write the last bytes
/// of the file.</div>
#[cfg(feature = "async-tokio")]
#[must_use]
pub struct TokioAsyncWriterSolutionsSerializer<W: AsyncWrite + Unpin> {
    formatter: TokioAsyncWriterSolutionsSerializerKind<W>,
}

/// Which syntax the solutions are written in; boxed for the reason given on
/// `WriterSolutionsSerializerKind`.
#[cfg(feature = "async-tokio")]
enum TokioAsyncWriterSolutionsSerializerKind<W: AsyncWrite + Unpin> {
    Xml(Box<TokioAsyncWriterXmlSolutionsSerializer<W>>),
    Json(TokioAsyncWriterJsonSolutionsSerializer<W>),
    Csv(TokioAsyncWriterCsvSolutionsSerializer<W>),
    Tsv(TokioAsyncWriterTsvSolutionsSerializer<W>),
}

#[cfg(feature = "async-tokio")]
impl<W: AsyncWrite + Unpin> TokioAsyncWriterSolutionsSerializer<W> {
    /// Writes a solution.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying writer fails, or if a term cannot be written faithfully
    /// (see [`WriterSolutionsSerializer::serialize`]); nothing of the solution is written then.
    pub async fn serialize<'a>(
        &mut self,
        solution: impl IntoIterator<Item = (&'a Variable, &'a Term)>,
    ) -> io::Result<()> {
        match &mut self.formatter {
            TokioAsyncWriterSolutionsSerializerKind::Xml(writer) => {
                writer.serialize(solution).await
            }
            TokioAsyncWriterSolutionsSerializerKind::Json(writer) => {
                writer.serialize(solution).await
            }
            TokioAsyncWriterSolutionsSerializerKind::Csv(writer) => {
                writer.serialize(solution).await
            }
            TokioAsyncWriterSolutionsSerializerKind::Tsv(writer) => {
                writer.serialize(solution).await
            }
        }
    }

    /// Writes the last bytes of the file.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying writer fails.
    pub async fn finish(self) -> io::Result<W> {
        match self.formatter {
            TokioAsyncWriterSolutionsSerializerKind::Xml(serializer) => serializer.finish().await,
            TokioAsyncWriterSolutionsSerializerKind::Json(serializer) => serializer.finish().await,
            TokioAsyncWriterSolutionsSerializerKind::Csv(serializer) => Ok(serializer.finish()),
            TokioAsyncWriterSolutionsSerializerKind::Tsv(serializer) => Ok(serializer.finish()),
        }
    }
}

/// The IRI of `rdf:dirLangString`, the datatype of directional language-tagged strings.
///
/// `oxixml-model` only names it with its own `rdf-12` feature, while this crate needs to recognize
/// such a literal precisely when its own `rdf-12` feature is off.
#[cfg(not(feature = "rdf-12"))]
const RDF_DIR_LANG_STRING: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString";

/// Whether `literal` is a directional language-tagged string, which this crate cannot spell
/// without its `rdf-12` feature.
///
/// Both parts are needed: the datatype alone does not make a literal directional. A literal that
/// merely names `rdf:dirLangString` as its datatype and has no language tag is an ordinary typed
/// literal (legal, if ill-typed, RDF 1.1), which every format writes as before.
#[cfg(not(feature = "rdf-12"))]
pub(crate) fn is_directional(literal: &oxixml_model::Literal) -> bool {
    literal.language().is_some() && literal.datatype().as_str() == RDF_DIR_LANG_STRING
}

/// The error returned when a solution holds a term that this crate cannot write faithfully
/// because it was built without its `rdf-12` feature.
///
/// `oxixml-model` may have been built with its own `rdf-12` feature by another crate of the same
/// build (Cargo unifies features), so a [`Term`] can be a triple term or a directional
/// language-tagged string even though this crate cannot read its parts.
pub(crate) fn rdf_12_required(term_kind: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "writing {term_kind} in this format requires the `rdf-12` feature of oxixml-sparql-results"
        ),
    )
}

impl From<QueryResultsFormat> for QueryResultsSerializer {
    #[inline]
    fn from(format: QueryResultsFormat) -> Self {
        Self::from_format(format)
    }
}

/// Allows writing query results into a [`Write`] implementation.
///
/// Built using [`QueryResultsSerializer::serialize_solutions_to_writer`].
///
/// <div class="warning">
///
/// Do not forget to run the [`finish`](Self::finish()) method to properly write the last bytes
/// of the file.</div>
///
/// <div class="warning">
///
/// This writer does unbuffered writes. You might want to use [`BufWriter`](io::BufWriter) to
/// avoid that.</div>
#[must_use]
pub struct WriterSolutionsSerializer<W: Write> {
    formatter: WriterSolutionsSerializerKind<W>,
}

/// Which syntax the solutions are written in.
///
/// The XML serializer is boxed: its size is that of the XML layer's writer, which carries
/// formatting state that grows with that layer, while the other serializers hold little beyond
/// the output itself; held inline it would make every serializer as large as the XML one.
enum WriterSolutionsSerializerKind<W: Write> {
    Xml(Box<WriterXmlSolutionsSerializer<W>>),
    Json(WriterJsonSolutionsSerializer<W>),
    Csv(WriterCsvSolutionsSerializer<W>),
    Tsv(WriterTsvSolutionsSerializer<W>),
}

impl<W: Write> WriterSolutionsSerializer<W> {
    /// Writes a solution.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying writer fails. Without this crate's `rdf-12` feature,
    /// the data model can still hold RDF 1.2 terms when another crate of the build enables
    /// `oxixml-model/rdf-12`. Such a term is then never dropped or turned into a different one:
    ///
    /// * TSV writes a triple term and a directional language-tagged string in their RDF 1.2
    ///   syntax (`<<( s p o )>>`, `"text"@en--ltr`), as with the `rdf-12` feature.
    /// * XML and JSON cannot spell them without the feature and return an
    ///   [`InvalidInput`](io::ErrorKind::InvalidInput) error naming it.
    /// * CSV returns that error for a triple term; a directional language-tagged string is
    ///   written as its lexical form, as CSV writes every literal.
    ///
    /// When this method returns such an error, nothing of the solution has been written and the
    /// serializer can go on with the next solution.
    pub fn serialize<'a>(
        &mut self,
        solution: impl IntoIterator<Item = (&'a Variable, &'a Term)>,
    ) -> io::Result<()> {
        match &mut self.formatter {
            WriterSolutionsSerializerKind::Xml(writer) => writer.serialize(solution),
            WriterSolutionsSerializerKind::Json(writer) => writer.serialize(solution),
            WriterSolutionsSerializerKind::Csv(writer) => writer.serialize(solution),
            WriterSolutionsSerializerKind::Tsv(writer) => writer.serialize(solution),
        }
    }

    /// Writes the last bytes of the file.
    pub fn finish(self) -> io::Result<W> {
        match self.formatter {
            WriterSolutionsSerializerKind::Xml(serializer) => serializer.finish(),
            WriterSolutionsSerializerKind::Json(serializer) => serializer.finish(),
            WriterSolutionsSerializerKind::Csv(serializer) => Ok(serializer.finish()),
            WriterSolutionsSerializerKind::Tsv(serializer) => Ok(serializer.finish()),
        }
    }
}
