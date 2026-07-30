//! The [TriX](https://en.wikipedia.org/wiki/TriX_(syntax)) serializer.

use std::io::{self, Write};
#[cfg(feature = "async-tokio")]
use tokio::io::{AsyncWrite, AsyncWriteExt};

use oxixml_model::vocab::xsd;
use oxixml_model::{GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term};
use oxixml_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use oxixml_xml::writer::Writer;

use crate::parser::TRIX_NAMESPACE;

/// A [TriX](https://en.wikipedia.org/wiki/TriX_(syntax)) serializer.
///
/// # Example
///
/// ```
/// use oxixml_model::{NamedNode, Quad};
/// use oxixml_trix::TriXSerializer;
///
/// let mut serializer = TriXSerializer::new().for_writer(Vec::new());
/// serializer.serialize_quad(&Quad::new(
///     NamedNode::new("http://example.com/s")?,
///     NamedNode::new("http://example.com/p")?,
///     NamedNode::new("http://example.com/o")?,
///     NamedNode::new("http://example.com/g")?,
/// ))?;
/// let bytes = serializer.finish()?;
/// assert!(std::str::from_utf8(&bytes)?.contains("<graph>"));
/// # Result::<_, Box<dyn std::error::Error>>::Ok(())
/// ```
#[derive(Default, Clone, Copy)]
#[must_use]
pub struct TriXSerializer {
    _private: (),
}

impl TriXSerializer {
    /// Builds a new [`TriXSerializer`].
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Serializes a TriX document to a [`Write`] implementation.
    ///
    /// This writer does unbuffered writes.
    pub fn for_writer<W: Write>(self, writer: W) -> WriterTriXSerializer<W> {
        WriterTriXSerializer {
            writer: Writer::new_with_indent(writer, b' ', 2),
            started: false,
            current_graph: None,
            graph_open: false,
        }
    }

    /// Serializes a TriX document to a [`AsyncWrite`] implementation.
    ///
    /// The asynchronous counterpart of [`for_writer`](Self::for_writer). It renders each quad
    /// with the very same event stream as the blocking path, into a small scratch buffer that is
    /// then flushed to the sink, so the bytes produced are identical.
    #[cfg(feature = "async-tokio")]
    pub fn for_tokio_async_writer<W: AsyncWrite + Unpin>(
        self,
        writer: W,
    ) -> TokioAsyncWriterTriXSerializer<W> {
        TokioAsyncWriterTriXSerializer {
            inner: self.for_writer(Vec::new()),
            writer,
        }
    }
}

/// Serializes a TriX document to a [`AsyncWrite`] implementation.
///
/// Can be built using [`TriXSerializer::for_tokio_async_writer`]. Quads are grouped by graph
/// exactly as in [`WriterTriXSerializer`].
#[cfg(feature = "async-tokio")]
#[must_use]
pub struct TokioAsyncWriterTriXSerializer<W: AsyncWrite + Unpin> {
    /// The blocking serializer, writing into an in-memory scratch buffer.
    inner: WriterTriXSerializer<Vec<u8>>,
    writer: W,
}

#[cfg(feature = "async-tokio")]
impl<W: AsyncWrite + Unpin> TokioAsyncWriterTriXSerializer<W> {
    /// Serializes an extra quad.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying writer fails.
    pub async fn serialize_quad(&mut self, quad: &Quad) -> io::Result<()> {
        self.inner.serialize_quad(quad)?;
        self.flush_buffer().await
    }

    /// Ends the write process and returns the underlying [`AsyncWrite`] implementation.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying writer fails.
    pub async fn finish(mut self) -> io::Result<W> {
        self.flush_buffer().await?;
        let buffer = self.inner.finish()?;
        self.writer.write_all(&buffer).await?;
        Ok(self.writer)
    }

    /// Moves everything the blocking serializer has rendered so far out to the async sink.
    async fn flush_buffer(&mut self) -> io::Result<()> {
        let buffer = self.inner.take_buffer();
        if !buffer.is_empty() {
            self.writer.write_all(&buffer).await?;
        }
        Ok(())
    }
}

/// Serializes a TriX document to a [`Write`] implementation.
///
/// Can be built using [`TriXSerializer::for_writer`]. Quads are grouped by graph as they/// Serializes a TriX document to a [`Write`] implementation.
///
/// Can be built using [`TriXSerializer::for_writer`]. Quads are grouped by graph as they
/// arrive: consecutive quads sharing a [`graph_name`](Quad::graph_name) are written under a
/// single `<graph>` element, while a change of graph closes the current `<graph>` element and
/// opens a new one (even if that graph name was already seen earlier — TriX allows a dataset's
/// graph to be split across several `<graph>` elements, each contributing triples to it).
#[must_use]
pub struct WriterTriXSerializer<W: Write> {
    writer: Writer<W>,
    started: bool,
    current_graph: Option<GraphName>,
    graph_open: bool,
}

impl<W: Write> WriterTriXSerializer<W> {
    /// Serializes an extra quad.
    pub fn serialize_quad(&mut self, quad: &Quad) -> io::Result<()> {
        self.ensure_started()?;
        if self.current_graph.as_ref() != Some(&quad.graph_name) {
            self.close_graph()?;
            self.open_graph(&quad.graph_name)?;
        }
        self.writer
            .write_event(Event::Start(BytesStart::new("triple")))?;
        write_named_or_blank(&mut self.writer, &quad.subject)?;
        write_named(&mut self.writer, &quad.predicate)?;
        write_term(&mut self.writer, &quad.object)?;
        self.writer.write_event(Event::End(BytesEnd::new("triple")))
    }

    /// Ends the write process and returns the underlying [`Write`] implementation.
    pub fn finish(mut self) -> io::Result<W> {
        self.ensure_started()?;
        self.close_graph()?;
        self.writer.write_event(Event::End(BytesEnd::new("TriX")))?;
        Ok(self.writer.into_inner())
    }

    fn ensure_started(&mut self) -> io::Result<()> {
        if self.started {
            return Ok(());
        }
        self.writer
            .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
        let root = BytesStart::new("TriX").with_attributes([("xmlns", TRIX_NAMESPACE)]);
        self.writer.write_event(Event::Start(root))?;
        self.started = true;
        Ok(())
    }

    fn open_graph(&mut self, name: &GraphName) -> io::Result<()> {
        self.writer
            .write_event(Event::Start(BytesStart::new("graph")))?;
        write_graph_name(&mut self.writer, name)?;
        self.current_graph = Some(name.clone());
        self.graph_open = true;
        Ok(())
    }

    fn close_graph(&mut self) -> io::Result<()> {
        if self.graph_open {
            self.writer
                .write_event(Event::End(BytesEnd::new("graph")))?;
            self.graph_open = false;
        }
        Ok(())
    }
}

#[cfg(feature = "async-tokio")]
impl WriterTriXSerializer<Vec<u8>> {
    /// Empties the in-memory scratch buffer, returning everything rendered so far.
    ///
    /// Used by [`TokioAsyncWriterTriXSerializer`] to move rendered bytes out to its async sink
    /// after each quad, so that memory use stays bounded rather than accumulating the whole
    /// document.
    fn take_buffer(&mut self) -> Vec<u8> {
        std::mem::take(self.writer.get_mut())
    }
}

fn write_named_or_blank<W: Write>(
    writer: &mut Writer<W>,
    node: &NamedOrBlankNode,
) -> io::Result<()> {
    match node {
        NamedOrBlankNode::NamedNode(n) => write_uri(writer, n.as_str()),
        NamedOrBlankNode::BlankNode(b) => write_id(writer, b.as_str()),
    }
}

fn write_named<W: Write>(writer: &mut Writer<W>, node: &NamedNode) -> io::Result<()> {
    write_uri(writer, node.as_str())
}

fn write_term<W: Write>(writer: &mut Writer<W>, term: &Term) -> io::Result<()> {
    match term {
        Term::NamedNode(n) => write_uri(writer, n.as_str()),
        Term::BlankNode(b) => write_id(writer, b.as_str()),
        Term::Literal(lit) => write_literal(writer, lit),
        // `Term::Triple` only exists when `oxixml-model` is built with its `rdf-12` feature, which
        // another crate of the build may switch on. TriX has no element for an RDF 1.2 triple
        // term, so the quad is rejected rather than silently written out as something else.
        #[allow(
            unreachable_patterns,
            reason = "only reachable when oxixml-model/rdf-12 is enabled elsewhere in the build"
        )]
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TriX has no syntax for an RDF 1.2 triple term",
        )),
    }
}

fn write_graph_name<W: Write>(writer: &mut Writer<W>, name: &GraphName) -> io::Result<()> {
    match name {
        GraphName::NamedNode(n) => write_uri(writer, n.as_str()),
        GraphName::BlankNode(b) => write_id(writer, b.as_str()),
        GraphName::DefaultGraph => Ok(()),
    }
}

fn write_uri<W: Write>(writer: &mut Writer<W>, value: &str) -> io::Result<()> {
    write_text_element(writer, "uri", None, value)
}

fn write_id<W: Write>(writer: &mut Writer<W>, value: &str) -> io::Result<()> {
    write_text_element(writer, "id", None, value)
}

fn write_literal<W: Write>(writer: &mut Writer<W>, literal: &Literal) -> io::Result<()> {
    if let Some(lang) = literal.language() {
        write_text_element(
            writer,
            "plainLiteral",
            Some(("xml:lang", lang)),
            literal.value(),
        )
    } else if literal.datatype().as_str() == xsd::STRING.as_str() {
        write_text_element(writer, "plainLiteral", None, literal.value())
    } else {
        write_text_element(
            writer,
            "typedLiteral",
            Some(("datatype", literal.datatype().as_str())),
            literal.value(),
        )
    }
}

/// Writes `<name attr_name="attr_value">value</name>` (or without the attribute if `attr` is
/// `None`).
fn write_text_element<W: Write>(
    writer: &mut Writer<W>,
    name: &str,
    attr: Option<(&str, &str)>,
    value: &str,
) -> io::Result<()> {
    let start = match attr {
        Some((attr_name, attr_value)) => {
            BytesStart::new(name).with_attributes([(attr_name, attr_value)])
        }
        None => BytesStart::new(name),
    };
    writer.write_event(Event::Start(start))?;
    writer.write_event(Event::Text(BytesText::new(value)))?;
    writer.write_event(Event::End(BytesEnd::new(name)))
}
