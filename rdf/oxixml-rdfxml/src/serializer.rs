//! The [RDF/XML](https://www.w3.org/TR/rdf-syntax-grammar/) streaming serializer.

use crate::rdf_12;
use crate::utils::{is_name_char, is_name_start_char, is_nc_name};
use oxixml_iri::{Iri, IriParseError};
#[cfg(feature = "rdf-12")]
use oxixml_model::BaseDirection;
use oxixml_model::vocab::{rdf, xsd};
use oxixml_model::{NamedNodeRef, NamedOrBlankNode, NamedOrBlankNodeRef, TermRef, TripleRef};
use oxixml_xml::Writer;
use oxixml_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io;
use std::io::Write;
#[cfg(feature = "async-tokio")]
use std::sync::Arc;
#[cfg(feature = "async-tokio")]
use tokio::io::AsyncWrite;

/// A [RDF/XML](https://www.w3.org/TR/rdf-syntax-grammar/) serializer.
///
/// Triples are written in streaming: consecutive triples that share a subject are grouped into a
/// single `rdf:Description` (or into a typed node element when the first of them is an
/// `rdf:type`), so it is worth sorting the input by subject before serializing it.
///
/// # RDF 1.2
///
/// With the `rdf-12` feature of this crate, triple terms and directional language-tagged strings
/// (`"text"@en--ltr`) are written in the syntax of the [RDF/XML 1.2 Working Draft of 10 December
/// 2026](https://www.w3.org/TR/2026/WD-rdf12-xml-20261210/). The `rdf:version`, `its:version` and
/// `xmlns:its` attributes they need are on the property element itself, so a graph without them
/// is written as RDF/XML 1.1.
///
/// Without it, the serializer writes the RDF/XML 1.1 grammar. When `oxixml-model` is built with its
/// `rdf-12` feature (which any crate of the build may switch on), a triple whose object is an RDF 1.2 triple
/// term or a directional language-tagged string (`"text"@en--ltr`) is refused with an
/// [`io::ErrorKind::InvalidInput`] error: RDF/XML 1.1 has no syntax for either, and writing only
/// the `xml:lang` of a directional string would silently produce a different literal. The refusal
/// happens before anything of the triple is written, so the serializer stays usable and the
/// document it finishes is exactly the one the accepted triples describe.
///
/// ```
/// use oxixml_model::vocab::rdf;
/// use oxixml_model::{Literal, NamedNode, Triple};
/// use oxixml_rdfxml::RdfXmlSerializer;
///
/// let mut serializer = RdfXmlSerializer::new()
///     .with_prefix("schema", "http://schema.org/")?
///     .for_writer(Vec::new());
/// serializer.serialize_triple(&Triple::new(
///     NamedNode::new("http://example.com#me")?,
///     rdf::TYPE,
///     NamedNode::new("http://schema.org/Person")?,
/// ))?;
/// serializer.serialize_triple(&Triple::new(
///     NamedNode::new("http://example.com#me")?,
///     NamedNode::new("http://schema.org/name")?,
///     Literal::new_language_tagged_literal_unchecked("Foo Bar", "en"),
/// ))?;
/// assert_eq!(
///     b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns:schema=\"http://schema.org/\" xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\t<schema:Person rdf:about=\"http://example.com#me\">\n\t\t<schema:name xml:lang=\"en\">Foo Bar</schema:name>\n\t</schema:Person>\n</rdf:RDF>",
///     serializer.finish()?.as_slice()
/// );
/// # Result::<_, Box<dyn std::error::Error>>::Ok(())
/// ```
#[derive(Default, Clone)]
#[must_use]
pub struct RdfXmlSerializer {
    prefixes: BTreeMap<String, String>,
    base_iri: Option<Iri<String>>,
}

impl RdfXmlSerializer {
    /// Builds a new [`RdfXmlSerializer`].
    #[inline]
    pub fn new() -> Self {
        Self {
            prefixes: BTreeMap::new(),
            base_iri: None,
        }
    }

    /// Adds a `xmlns:` prefix declaration to the `rdf:RDF` element.
    ///
    /// The `rdf` prefix is reserved and always bound to its standard IRI; so is the internal
    /// `oxprefix` prefix, used for IRIs no declared prefix covers. The `its` prefix can only be
    /// bound to `http://www.w3.org/2005/11/its`. A declaration of a reserved prefix is ignored, and
    /// so is one that Namespaces in XML forbids: of a prefix that is not an `NCName`, of `xml` and
    /// `xmlns`, or of the namespaces of these two.
    ///
    /// # Errors
    ///
    /// Returns an [`IriParseError`] if `prefix_iri` is not a valid absolute IRI.
    #[inline]
    pub fn with_prefix(
        mut self,
        prefix_name: impl Into<String>,
        prefix_iri: impl Into<String>,
    ) -> Result<Self, IriParseError> {
        let prefix_name = prefix_name.into();
        if prefix_name == "oxprefix" {
            return Ok(self); // It is reserved
        }
        let prefix_iri = Iri::parse(prefix_iri.into())?.into_inner();
        let is_declarable = (prefix_name.is_empty() || is_nc_name(&prefix_name))
            && !matches!(prefix_name.as_str(), "xml" | "xmlns")
            && ![XML_NAMESPACE, XMLNS_NAMESPACE].contains(&prefix_iri.as_str())
            && (prefix_name != "its" || prefix_iri == rdf_12::ITS_NAMESPACE);
        if is_declarable {
            self.prefixes.insert(prefix_name, prefix_iri);
        }
        Ok(self)
    }

    /// Sets the `xml:base` of the `rdf:RDF` element; IRIs are then written relative to it.
    ///
    /// ```
    /// use oxixml_model::{NamedNode, Triple};
    /// use oxixml_rdfxml::RdfXmlSerializer;
    ///
    /// let mut serializer = RdfXmlSerializer::new()
    ///     .with_base_iri("http://example.com")?
    ///     .with_prefix("ex", "http://example.com/ns#")?
    ///     .for_writer(Vec::new());
    /// serializer.serialize_triple(&Triple::new(
    ///     NamedNode::new("http://example.com#me")?,
    ///     NamedNode::new("http://www.w3.org/1999/02/22-rdf-syntax-ns#type")?,
    ///     NamedNode::new("http://example.com/ns#Person")?,
    /// ))?;
    /// serializer.serialize_triple(&Triple::new(
    ///     NamedNode::new("http://example.com#me")?,
    ///     NamedNode::new("http://example.com/ns#parent")?,
    ///     NamedNode::new("http://example.com#other")?,
    /// ))?;
    /// assert_eq!(
    ///     b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xml:base=\"http://example.com\" xmlns:ex=\"http://example.com/ns#\" xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\t<ex:Person rdf:about=\"#me\">\n\t\t<ex:parent rdf:resource=\"#other\"/>\n\t</ex:Person>\n</rdf:RDF>",
    ///     serializer.finish()?.as_slice()
    /// );
    /// # Result::<_,Box<dyn std::error::Error>>::Ok(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an [`IriParseError`] if `base_iri` is not a valid absolute IRI.
    #[inline]
    pub fn with_base_iri(mut self, base_iri: impl Into<String>) -> Result<Self, IriParseError> {
        self.base_iri = Some(Iri::parse(base_iri.into())?);
        Ok(self)
    }

    /// Serializes a RDF/XML file to a [`Write`] implementation.
    ///
    /// This writer does unbuffered writes.
    ///
    /// ```
    /// use oxixml_model::vocab::rdf;
    /// use oxixml_model::{Literal, NamedNode, Triple};
    /// use oxixml_rdfxml::RdfXmlSerializer;
    ///
    /// let mut serializer = RdfXmlSerializer::new()
    ///     .with_prefix("schema", "http://schema.org/")?
    ///     .for_writer(Vec::new());
    /// serializer.serialize_triple(&Triple::new(
    ///     NamedNode::new("http://example.com#me")?,
    ///     rdf::TYPE,
    ///     NamedNode::new("http://schema.org/Person")?,
    /// ))?;
    /// assert_eq!(
    ///     b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns:schema=\"http://schema.org/\" xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\t<schema:Person rdf:about=\"http://example.com#me\">\n\t</schema:Person>\n</rdf:RDF>",
    ///     serializer.finish()?.as_slice()
    /// );
    /// # Result::<_, Box<dyn std::error::Error>>::Ok(())
    /// ```
    pub fn for_writer<W: Write>(self, writer: W) -> WriterRdfXmlSerializer<W> {
        WriterRdfXmlSerializer {
            writer: Writer::new_with_indent(writer, b'\t', 1),
            inner: self.inner_writer(),
        }
    }

    /// Writes an RDF/XML file to a [`AsyncWrite`] implementation.
    ///
    /// This is the asynchronous counterpart of [`for_writer`](Self::for_writer): it emits exactly
    /// the same event stream, awaiting each write instead of blocking on it.
    #[cfg(feature = "async-tokio")]
    pub fn for_tokio_async_writer<W: AsyncWrite + Unpin>(
        self,
        writer: W,
    ) -> TokioAsyncWriterRdfXmlSerializer<W> {
        TokioAsyncWriterRdfXmlSerializer {
            writer: Writer::new_with_indent(writer, b'\t', 1),
            inner: self.inner_writer(),
        }
    }

    /// Normalizes the prefix map and builds the shared serialization state.
    fn inner_writer(mut self) -> InnerRdfXmlWriter {
        // Makes sure 'rdf' is the proper prefix, by first removing it
        self.prefixes.remove("rdf");
        let custom_default_prefix = self.prefixes.contains_key("");
        // The serializer wants to have the URL first, we swap
        let mut prefixes = self
            .prefixes
            .into_iter()
            .map(|(key, value)| (value, key))
            .collect::<BTreeMap<_, _>>();
        prefixes.insert(
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#".into(),
            "rdf".into(),
        );
        InnerRdfXmlWriter {
            current_subject: None,
            current_resource_tag: None,
            custom_default_prefix,
            prefixes_by_iri: prefixes,
            base_iri: self.base_iri,
        }
    }
}

/// Serializes a RDF/XML file to a [`Write`] implementation.
///
/// Can be built using [`RdfXmlSerializer::for_writer`].
///
/// ```
/// use oxixml_model::vocab::rdf;
/// use oxixml_model::{Literal, NamedNode, Triple};
/// use oxixml_rdfxml::RdfXmlSerializer;
///
/// let mut serializer = RdfXmlSerializer::new()
///     .with_prefix("schema", "http://schema.org/")?
///     .for_writer(Vec::new());
/// serializer.serialize_triple(&Triple::new(
///     NamedNode::new("http://example.com#me")?,
///     rdf::TYPE,
///     NamedNode::new("http://schema.org/Person")?,
/// ))?;
/// serializer.serialize_triple(&Triple::new(
///     NamedNode::new("http://example.com#me")?,
///     NamedNode::new("http://schema.org/name")?,
///     Literal::new_language_tagged_literal_unchecked("Foo Bar", "en"),
/// ))?;
/// assert_eq!(
///     b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns:schema=\"http://schema.org/\" xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\t<schema:Person rdf:about=\"http://example.com#me\">\n\t\t<schema:name xml:lang=\"en\">Foo Bar</schema:name>\n\t</schema:Person>\n</rdf:RDF>",
///     serializer.finish()?.as_slice()
/// );
/// # Result::<_, Box<dyn std::error::Error>>::Ok(())
/// ```
#[must_use]
pub struct WriterRdfXmlSerializer<W: Write> {
    writer: Writer<W>,
    inner: InnerRdfXmlWriter,
}

impl<W: Write> WriterRdfXmlSerializer<W> {
    /// Serializes an extra triple.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if the underlying writer fails. Returns an
    /// [`io::ErrorKind::InvalidInput`] error, before anything of the triple is written, if the
    /// triple uses an RDF/XML reserved syntax term as its predicate, or a predicate whose IRI does
    /// not end in an XML name, if its object is an RDF 1.2 triple term or directional
    /// language-tagged string (see [`RdfXmlSerializer`]), or if any of its terms holds a code
    /// point that XML cannot represent; the serializer can then go on with the next triple.
    pub fn serialize_triple<'a>(&mut self, t: impl Into<TripleRef<'a>>) -> io::Result<()> {
        let mut buffer = Vec::new();
        self.inner.serialize_triple(t, &mut buffer)?;
        self.flush_buffer(&mut buffer)
    }

    /// Ends the write process and returns the underlying [`Write`].
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if the underlying writer fails.
    pub fn finish(mut self) -> io::Result<W> {
        let mut buffer = Vec::new();
        self.inner.finish(&mut buffer);
        self.flush_buffer(&mut buffer)?;
        Ok(self.writer.into_inner())
    }

    /// Writes the events accumulated for one triple.
    fn flush_buffer(&mut self, buffer: &mut Vec<Event<'_>>) -> io::Result<()> {
        for event in buffer.drain(0..) {
            self.writer.write_event(event)?;
        }
        Ok(())
    }
}

/// The namespace the `xml` prefix is bound to.
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
/// The namespace the `xmlns` prefix is bound to, which nothing else may be bound to.
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

/// The RDF/XML syntax terms that may never name a property element (RDF/XML 1.1 §7.2.7), nor be
/// written as the name of a node element.
const RESERVED_SYNTAX_TERMS: [&str; 12] = [
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#Description",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#li",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#RDF",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#ID",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#about",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#parseType",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#resource",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#nodeID",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#datatype",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#aboutEach",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#aboutEachPrefix",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#bagID",
];

/// Whether `iri` is a syntax term, which names no element that states something.
fn is_reserved_syntax_term(iri: &str) -> bool {
    RESERVED_SYNTAX_TERMS.contains(&iri) || rdf_12::is_added_syntax_term(iri)
}

/// The datatype IRI of an RDF 1.2 directional language-tagged string.
///
/// Spelled out rather than taken from `oxixml_model::vocab::rdf`, where it only exists when
/// `oxixml-model` is built with its `rdf-12` feature.
const RDF_DIR_LANG_STRING: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString";

/// Refuses an RDF/XML syntax term used as a predicate.
fn reject_reserved_predicate(predicate: NamedNodeRef<'_>) -> io::Result<()> {
    if is_reserved_syntax_term(predicate.as_str()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "RDF/XML reserved syntax term is not allowed as a predicate",
        ));
    }
    Ok(())
}

/// Refuses a predicate whose IRI does not end in an XML name.
///
/// RDF/XML writes a predicate as an element whose name is a namespace prefix and a local name
/// split off the end of the IRI. An IRI such as `http://example.com/`, `http://example.com/1` or
/// `urn:x:` leaves no local name, and the element would be named `prefix:`, which is not XML.
///
/// Answers the predicate's IRI split into its namespace and its local name, which the property
/// element is then named from.
fn reject_unnamable_predicate(predicate: NamedNodeRef<'_>) -> io::Result<(&str, &str)> {
    split_iri(predicate.as_str()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "RDF/XML cannot write the predicate <{}>: its IRI does not end in an XML name",
                predicate.as_str()
            ),
        )
    })
}

/// Refuses the RDF 1.2 terms the RDF/XML 1.1 grammar has no production for, unless the `rdf-12`
/// feature of this crate is on.
///
/// Both only exist when `oxixml-model` is built with its `rdf-12` feature, which another crate of
/// the build may switch on through Cargo feature unification:
///
/// * a triple term (RDF/XML 1.2 writes it as `rdf:parseType="Triple"`);
/// * a directional language-tagged string (RDF/XML 1.2 adds `its:dir`). Writing only its
///   `xml:lang` would silently turn it into a different literal, so it is refused instead.
fn reject_rdf_12_object(object: TermRef<'_>) -> io::Result<()> {
    match object {
        TermRef::NamedNode(_) | TermRef::BlankNode(_) => Ok(()),
        TermRef::Literal(literal) => {
            if !rdf_12::ENABLED
                && literal.language().is_some()
                && literal.datatype().as_str() == RDF_DIR_LANG_STRING
            {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "RDF/XML 1.1 has no syntax for an RDF 1.2 directional language-tagged string",
                ))
            } else {
                Ok(())
            }
        }
        #[cfg(feature = "rdf-12")]
        TermRef::Triple(_) => Ok(()),
        #[allow(
            unreachable_patterns,
            reason = "only reachable when oxixml-model/rdf-12 is enabled elsewhere in the build"
        )]
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "RDF/XML 1.1 has no syntax for an RDF 1.2 triple term",
        )),
    }
}

/// Refuses a triple any of whose strings holds a code point the XML `Char` production forbids
/// (see [`reject_illegal_xml_char`]).
///
/// Every string the serializer writes — attribute values, element text and the namespace part of
/// an element name — is taken from the subject, the predicate or the object, so checking these
/// whole before anything is written means that the writers below never have to refuse a triple
/// half-way, after its subject has been opened.
fn reject_unwritable_chars(triple: TripleRef<'_>) -> io::Result<()> {
    match triple.subject {
        NamedOrBlankNodeRef::NamedNode(node) => reject_illegal_xml_char(IRI, node.as_str()),
        NamedOrBlankNodeRef::BlankNode(node) => {
            reject_illegal_xml_char(BLANK_NODE_LABEL, node.as_str())
        }
    }?;
    reject_illegal_xml_char(IRI, triple.predicate.as_str())?;
    match triple.object {
        TermRef::NamedNode(node) => reject_illegal_xml_char(IRI, node.as_str()),
        TermRef::BlankNode(node) => reject_illegal_xml_char(BLANK_NODE_LABEL, node.as_str()),
        TermRef::Literal(literal) => {
            reject_illegal_xml_char("literal value", literal.value())?;
            if let Some(language) = literal.language() {
                reject_illegal_xml_char("language tag", language)?;
            }
            reject_illegal_xml_char(IRI, literal.datatype().as_str())
        }
        // The terms of a triple term are checked on their own, by [`check_triple`].
        #[allow(
            unreachable_patterns,
            reason = "only reachable when oxixml-model/rdf-12 is enabled somewhere in the build"
        )]
        _ => Ok(()),
    }
}

/// What [`reject_illegal_xml_char`] calls an IRI.
const IRI: &str = "IRI";
/// What [`reject_illegal_xml_char`] calls a blank node label.
const BLANK_NODE_LABEL: &str = "blank node label";

/// Refuses a triple that has no RDF/XML form, for any of the reasons above.
///
/// Answers the name of its property element: a namespace and a local name.
fn check_triple(triple: TripleRef<'_>) -> io::Result<(&str, &str)> {
    reject_reserved_predicate(triple.predicate)?;
    let name = reject_unnamable_predicate(triple.predicate)?;
    reject_rdf_12_object(triple.object)?;
    reject_unwritable_chars(triple)?;
    #[cfg(feature = "rdf-12")]
    if let TermRef::Triple(term) = triple.object {
        check_triple(term.as_ref())?;
    }
    Ok(name)
}

/// Writes an RDF/XML file to a [`AsyncWrite`] implementation.
///
/// Can be built using [`RdfXmlSerializer::for_tokio_async_writer`].
#[cfg(feature = "async-tokio")]
#[must_use]
pub struct TokioAsyncWriterRdfXmlSerializer<W: AsyncWrite + Unpin> {
    writer: Writer<W>,
    inner: InnerRdfXmlWriter,
}

#[cfg(feature = "async-tokio")]
impl<W: AsyncWrite + Unpin> TokioAsyncWriterRdfXmlSerializer<W> {
    /// Serializes an extra triple.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if the underlying writer fails. Returns an
    /// [`io::ErrorKind::InvalidInput`] error, before anything of the triple is written, if the
    /// triple uses an RDF/XML reserved syntax term as its predicate, or a predicate whose IRI does
    /// not end in an XML name, if its object is an RDF 1.2 triple term or directional
    /// language-tagged string (see [`RdfXmlSerializer`]), or if any of its terms holds a code
    /// point that XML cannot represent; the serializer can then go on with the next triple.
    pub async fn serialize_triple<'a>(&mut self, t: impl Into<TripleRef<'a>>) -> io::Result<()> {
        let mut buffer = Vec::new();
        self.inner.serialize_triple(t, &mut buffer)?;
        self.flush_buffer(&mut buffer).await
    }

    /// Ends the write process and returns the underlying [`AsyncWrite`].
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if the underlying writer fails.
    pub async fn finish(mut self) -> io::Result<W> {
        let mut buffer = Vec::new();
        self.inner.finish(&mut buffer);
        self.flush_buffer(&mut buffer).await?;
        Ok(self.writer.into_inner())
    }

    /// Writes the events accumulated for one triple.
    async fn flush_buffer(&mut self, buffer: &mut Vec<Event<'_>>) -> io::Result<()> {
        for event in buffer.drain(0..) {
            self.writer
                .write_event_async(event)
                .await
                .map_err(map_xml_err)?;
        }
        Ok(())
    }
}

/// Maps an `oxixml-xml` writer error back to [`io::Error`].
///
/// The synchronous [`Writer::write_event`] already returns [`io::Error`]; the asynchronous
/// counterpart returns the richer [`oxixml_xml::Error`], so the I/O variant is unwrapped back out
/// (recovering the original error whenever this is the only live reference) and anything else is
/// wrapped with [`io::Error::other`].
#[cfg(feature = "async-tokio")]
fn map_xml_err(error: oxixml_xml::Error) -> io::Error {
    if let oxixml_xml::Error::Io(error) = error {
        Arc::try_unwrap(error).unwrap_or_else(|error| io::Error::new(error.kind(), error))
    } else {
        io::Error::other(error)
    }
}

/// The writer-agnostic serialization state: which subject is open and which prefixes are bound.
struct InnerRdfXmlWriter {
    current_subject: Option<NamedOrBlankNode>,
    current_resource_tag: Option<String>,
    custom_default_prefix: bool,
    prefixes_by_iri: BTreeMap<String, String>,
    base_iri: Option<Iri<String>>,
}

impl InnerRdfXmlWriter {
    /// Turns one triple into XML events.
    fn serialize_triple<'a>(
        &mut self,
        triple: impl Into<TripleRef<'a>>,
        output: &mut Vec<Event<'a>>,
    ) -> io::Result<()> {
        let triple = triple.into();
        // Everything that can refuse the triple is checked before any state changes, so a refused
        // triple leaves no trace: nothing of it reaches the output and the next triple is written
        // exactly as if the refused one had never been given.
        let predicate_name = check_triple(triple)?;

        if self.current_subject.is_none() {
            self.write_start(output);
        }

        // We open a new rdf:Description if useful
        if self.current_subject.as_ref().map(NamedOrBlankNode::as_ref) != Some(triple.subject) {
            if self.current_subject.is_some() {
                output.push(Event::End(
                    self.current_resource_tag
                        .take()
                        .map_or_else(|| BytesEnd::new("rdf:Description"), BytesEnd::new),
                ));
            }
            self.current_subject = Some(triple.subject.into_owned());

            // An `rdf:type` names the element, when its object can: a syntax term says nothing about
            // the node, and some IRIs do not end in an XML name.
            let type_name = match triple.object {
                TermRef::NamedNode(t)
                    if triple.predicate == rdf::TYPE && !is_reserved_syntax_term(t.as_str()) =>
                {
                    split_iri(t.as_str())
                }
                _ => None,
            };
            let mut description_start = if let Some((namespace, local_name)) = type_name {
                let (qname, xmlns) = self.qname_and_xmlns(namespace, local_name);
                let mut description_start = BytesStart::new(qname.clone());
                push_optional_xmlns(&mut description_start, xmlns);
                self.current_resource_tag = Some(qname.into_owned());
                description_start
            } else {
                BytesStart::new("rdf:Description")
            };
            self.push_subject(&mut description_start, triple.subject);
            output.push(Event::Start(description_start));
            if type_name.is_some() {
                return Ok(()); // No need for a value
            }
        }
        self.write_predicate_object(predicate_name, triple.object, output);
        Ok(())
    }

    /// Adds the attribute that says which node a node element describes.
    fn push_subject(&self, start: &mut BytesStart<'_>, subject: NamedOrBlankNodeRef<'_>) {
        match subject {
            NamedOrBlankNodeRef::NamedNode(node) => {
                let iri = relative_iri(node.as_str(), &self.base_iri);
                push_escaped_attribute(start, "rdf:about", &iri);
            }
            NamedOrBlankNodeRef::BlankNode(node) => {
                push_escaped_attribute(start, "rdf:nodeID", node.as_str());
            }
        }
    }

    /// Writes one property element, named from the predicate's namespace and local name.
    ///
    /// The predicate and the object have already been accepted by [`reject_reserved_predicate`],
    /// [`reject_unnamable_predicate`] and [`reject_rdf_12_object`].
    fn write_predicate_object<'a>(
        &self,
        name: (&'a str, &'a str),
        object: TermRef<'a>,
        output: &mut Vec<Event<'a>>,
    ) {
        let (prop_qname, prop_xmlns) = self.qname_and_xmlns(name.0, name.1);
        let mut property_open = BytesStart::new(prop_qname.clone());
        push_optional_xmlns(&mut property_open, prop_xmlns);
        match object {
            TermRef::NamedNode(node) => {
                let resource = relative_iri(node.as_str(), &self.base_iri);
                push_escaped_attribute(&mut property_open, "rdf:resource", &resource);
                output.push(Event::Empty(property_open));
            }
            TermRef::BlankNode(node) => {
                push_escaped_attribute(&mut property_open, "rdf:nodeID", node.as_str());
                output.push(Event::Empty(property_open));
            }
            TermRef::Literal(literal) => {
                if let Some(language) = literal.language() {
                    push_escaped_attribute(&mut property_open, "xml:lang", language);
                    #[cfg(feature = "rdf-12")]
                    if let Some(direction) = literal.direction() {
                        self.push_direction(&mut property_open, direction);
                    }
                } else if literal.datatype() != xsd::STRING {
                    let datatype = relative_iri(literal.datatype().as_str(), &self.base_iri);
                    push_escaped_attribute(&mut property_open, "rdf:datatype", &datatype);
                }
                output.push(Event::Start(property_open));
                push_literal_text(output, literal.value());
                output.push(Event::End(BytesEnd::new(prop_qname)));
            }
            #[cfg(feature = "rdf-12")]
            TermRef::Triple(triple) => {
                push_escaped_attribute(&mut property_open, "rdf:version", "1.2");
                push_escaped_attribute(&mut property_open, "rdf:parseType", "Triple");
                output.push(Event::Start(property_open));
                let mut node_open = BytesStart::new("rdf:Description");
                self.push_subject(&mut node_open, triple.subject.as_ref());
                output.push(Event::Start(node_open));
                if let Some(name) = split_iri(triple.predicate.as_str()) {
                    self.write_predicate_object(name, triple.object.as_ref(), output);
                }
                output.push(Event::End(BytesEnd::new("rdf:Description")));
                output.push(Event::End(BytesEnd::new(prop_qname)));
            }
            // `Term::Triple` only exists when `oxixml-model` is built with its `rdf-12` feature,
            // which another crate of the build may switch on. [`check_triple`] has already refused
            // it; the arm keeps the match exhaustive in that build.
            #[allow(
                unreachable_patterns,
                reason = "only reachable when oxixml-model/rdf-12 is enabled elsewhere in the build"
            )]
            _ => (),
        }
    }

    /// Adds the attributes that give a literal its base direction (RDF/XML 1.2 §2.8). ITS 2.0 §5.3
    /// wants its version wherever its attributes are used.
    #[cfg(feature = "rdf-12")]
    fn push_direction(&self, start: &mut BytesStart<'_>, direction: BaseDirection) {
        push_escaped_attribute(start, "rdf:version", "1.2");
        if self
            .prefixes_by_iri
            .get(rdf_12::ITS_NAMESPACE)
            .is_none_or(|prefix| prefix != "its")
        {
            push_escaped_attribute(start, "xmlns:its", rdf_12::ITS_NAMESPACE);
        }
        push_escaped_attribute(start, "its:version", "2.0");
        let direction = match direction {
            BaseDirection::Ltr => "ltr",
            BaseDirection::Rtl => "rtl",
        };
        push_escaped_attribute(start, "its:dir", direction);
    }

    /// Writes the XML declaration and the opening `rdf:RDF` tag.
    fn write_start(&self, output: &mut Vec<Event<'_>>) {
        output.push(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)));
        let mut rdf_open = BytesStart::new("rdf:RDF");
        if let Some(base_iri) = &self.base_iri {
            rdf_open.push_attribute(("xml:base", base_iri.as_str()));
        }
        for (prefix_value, prefix_name) in &self.prefixes_by_iri {
            rdf_open.push_attribute((
                if prefix_name.is_empty() {
                    "xmlns".into()
                } else {
                    format!("xmlns:{prefix_name}")
                }
                .as_str(),
                prefix_value.as_str(),
            ));
        }
        output.push(Event::Start(rdf_open));
    }

    /// Closes the last `rdf:Description` and the `rdf:RDF` element.
    fn finish(&mut self, output: &mut Vec<Event<'static>>) {
        if self.current_subject.is_some() {
            output.push(Event::End(
                self.current_resource_tag
                    .take()
                    .map_or_else(|| BytesEnd::new("rdf:Description"), BytesEnd::new),
            ));
        } else {
            self.write_start(output);
        }
        output.push(Event::End(BytesEnd::new("rdf:RDF")));
    }

    /// Turns an IRI already split into its namespace and its local name into a QName, adding an
    /// inline `xmlns` declaration when needed.
    fn qname_and_xmlns<'a>(
        &self,
        prop_prefix: &'a str,
        prop_value: &'a str,
    ) -> (Cow<'a, str>, Option<(&'a str, &'a str)>) {
        if let Some(prop_prefix) = self.prefixes_by_iri.get(prop_prefix) {
            (
                if prop_prefix.is_empty() {
                    Cow::Borrowed(prop_value)
                } else {
                    Cow::Owned(format!("{prop_prefix}:{prop_value}"))
                },
                None,
            )
        } else if !self.custom_default_prefix {
            (Cow::Borrowed(prop_value), Some(("xmlns", prop_prefix)))
        } else {
            (
                Cow::Owned(format!("oxprefix:{prop_value}")),
                Some(("xmlns:oxprefix", prop_prefix)),
            )
        }
    }
}

/// Pushes a literal's value as element text content, escaping an embedded carriage return.
/// [`check_triple`] has refused a value with a code point the XML `Char` production forbids.
///
/// # Carriage returns
///
/// XML's end-of-line handling ([XML 1.0 §2.11]) requires every conformant parser to silently
/// rewrite a raw, unescaped `\r` (and `\r\n`) in text content to `\n`; a character reference is
/// explicitly exempt from that rewrite. So a literal value containing a lone `\r` is written as
/// two [`Event::Text`] runs around a `&#13;` reference (itself carried by a `Event::Text` built
/// with [`BytesText::from_escaped`], which -- unlike [`BytesText::new`] -- writes its argument
/// verbatim instead of re-escaping it) rather than as one run that a re-parse would silently
/// turn into `\n`.
///
/// # Code points XML cannot represent
///
/// The C0 controls other than tab/LF/CR, and the two byte-order-mark-adjacent noncharacters
/// U+FFFE/U+FFFF, are outside the XML `Char` production: there is no legal way to write them,
/// escaped or not, because a character reference still expands back to the same forbidden code
/// point on re-parse. Rather than silently emit a document that is not well-formed XML, such a
/// literal is rejected with [`io::ErrorKind::InvalidInput`].
///
/// [XML 1.0 §2.11]: https://www.w3.org/TR/xml/#sec-line-ends
fn push_literal_text<'a>(output: &mut Vec<Event<'a>>, value: &'a str) {
    let mut parts = value.split('\r');
    if let Some(first) = parts.next() {
        output.push(Event::Text(BytesText::new(first)));
    }
    for part in parts {
        output.push(Event::Text(BytesText::from_escaped("&#13;")));
        output.push(Event::Text(BytesText::new(part)));
    }
}

/// Returns an error naming the first code point in `value` that the XML 1.0 `Char` production
/// forbids, if any: `Char ::= #x9 | #xA | #xD | [#x20-#xD7FF] | [#xE000-#xFFFD] |
/// [#x10000-#x10FFFF]` ([XML 1.0 §2.2]).
///
/// [XML 1.0 §2.2]: https://www.w3.org/TR/xml/#charsets
fn reject_illegal_xml_char(what: &str, value: &str) -> io::Result<()> {
    if let Some(c) = first_illegal_char(value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{what} contains U+{:04X}, which the XML `Char` production forbids and cannot be serialized as RDF/XML",
                c as u32
            ),
        ));
    }
    Ok(())
}

/// The first code point in `value` that the XML 1.0 `Char` production forbids, if any.
fn first_illegal_char(value: &str) -> Option<char> {
    if !may_hold_illegal_xml_char(value) {
        return None;
    }
    value.chars().find(|c| !is_xml_char(*c))
}

/// Whether `value` may hold a code point the XML 1.0 `Char` production forbids: in UTF-8, every
/// such code point is a byte below 0x20 other than tab, LF and CR, or U+FFFE or U+FFFF, which
/// start with the byte 0xEF. A string with no byte below 0x20 and no 0xEF, which is nearly every
/// string, needs no decoding at all.
fn may_hold_illegal_xml_char(value: &str) -> bool {
    // Tab, LF and CR are let through to the exact check too: they are rare, and leaving them in
    // keeps this a branch-free pass over the bytes.
    value
        .bytes()
        .fold(false, |found, byte| found | (byte < 0x20) | (byte == 0xEF))
}

/// Returns whether `c` is allowed by the XML 1.0 `Char` production; see
/// [`reject_illegal_xml_char`].
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r')
        || ('\u{20}'..='\u{D7FF}').contains(&c)
        || ('\u{E000}'..='\u{FFFD}').contains(&c)
        || ('\u{10000}'..='\u{10FFFF}').contains(&c)
}

/// Adds `name="value"` to `start`, escaping `value` for attribute syntax and which
/// [`check_triple`] has found to hold only code points that XML allows.
///
/// `value` here is always an IRI, a blank node label, a language tag, or a namespace IRI pulled
/// out of one of those for an inline `xmlns` declaration -- never itself XML-validated by
/// `oxixml-model` before an `_unchecked` constructor, exactly like a literal's value.
/// `oxixml_xml`'s own attribute constructor escapes `<`, `>`, `&`, `'` and `"` but, like
/// [`BytesText::new`], leaves tab/CR/LF alone; for an *attribute* value that is a worse defect
/// than for text content, because XML attribute-value normalization ([XML 1.0
/// §3.3.3](https://www.w3.org/TR/xml/#AVNormalize)) collapses a raw, unescaped one of the three
/// to a single space on every conformant re-parse, silently changing the value rather than only
/// its line-ending spelling. A character reference is exempt from that normalization the same
/// way it is exempt from end-of-line handling, so `value` is escaped by hand into a plain
/// `String` and pushed through `oxixml_xml`'s raw-bytes attribute constructor (bypassing its own
/// escaping, which would otherwise re-escape the `&` these character references start with).
fn push_escaped_attribute(start: &mut BytesStart<'_>, name: &str, value: &str) {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '&' => escaped.push_str("&amp;"),
            '\'' => escaped.push_str("&apos;"),
            '"' => escaped.push_str("&quot;"),
            '\t' => escaped.push_str("&#9;"),
            '\n' => escaped.push_str("&#10;"),
            '\r' => escaped.push_str("&#13;"),
            _ => escaped.push(ch),
        }
    }
    start.push_attribute((name.as_bytes(), escaped.as_bytes()));
}

/// Adds the `("xmlns"` or `"xmlns:oxprefix", namespace_iri)` attribute
/// [`qname_and_xmlns`](InnerRdfXmlWriter::qname_and_xmlns) returns, if any, to
/// `start` -- escaping `namespace_iri` exactly like [`push_escaped_attribute`]'s other callers.
/// `namespace_iri` is a slice of a [`NamedNode`]'s own IRI text (the predicate's, or an
/// `rdf:type` object's, when it is written as a typed node element name instead), so it carries
/// exactly the same "not necessarily validated by `oxixml-model`" risk as `rdf:about`,
/// `rdf:resource`, and the rest.
fn push_optional_xmlns(start: &mut BytesStart<'_>, xmlns: Option<(&str, &str)>) {
    if let Some((name, namespace_iri)) = xmlns {
        push_escaped_attribute(start, name, namespace_iri);
    }
}

/// Splits an IRI into a namespace name and a local name an element can be named with: the longest
/// `NCName` the IRI ends in. `None` when it does not end in one.
///
/// Nothing can be declared to be in the namespace of `xmlns` (Namespaces in XML 1.0 §3), so an IRI
/// is split one character later rather than there.
fn split_iri(iri: &str) -> Option<(&str, &str)> {
    let base = iri.rfind(|c| !is_name_char(c) || c == ':')?;
    iri[base..]
        .char_indices()
        .filter(|(_, c)| is_name_start_char(*c) && *c != ':')
        .map(|(at, _)| iri.split_at(base + at))
        .find(|(namespace, _)| *namespace != XMLNS_NAMESPACE)
}

/// Relativizes `iri` against `base_iri` when possible.
fn relative_iri<'a>(iri: &'a str, base_iri: &Option<Iri<String>>) -> Cow<'a, str> {
    if let Some(base_iri) = base_iri {
        if let Ok(relative) = base_iri.relativize(&Iri::parse_unchecked(iri)) {
            return relative.into_inner().into();
        }
    }
    iri.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_model::{BlankNode, Literal, NamedNode, Term, Triple};
    use std::error::Error;

    #[test]
    fn test_split_iri() {
        assert_eq!(
            split_iri("http://schema.org/Person"),
            Some(("http://schema.org/", "Person"))
        );
        assert_eq!(split_iri("http://schema.org/"), None);
        assert_eq!(
            split_iri("http://schema.org#foo"),
            Some(("http://schema.org#", "foo"))
        );
        assert_eq!(split_iri("urn:isbn:foo"), Some(("urn:isbn:", "foo")));
        assert_eq!(
            split_iri("http://www.w3.org/2000/xmlns/foo"),
            Some(("http://www.w3.org/2000/xmlns/f", "oo"))
        );
        assert_eq!(split_iri("http://www.w3.org/2000/xmlns/f"), None);
    }

    #[test]
    fn test_custom_rdf_ns() -> Result<(), Box<dyn Error>> {
        let output = RdfXmlSerializer::new()
            .with_prefix("rdf", "http://example.com/")?
            .for_writer(Vec::new())
            .finish()?;
        assert_eq!(
            String::from_utf8(output)?,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n</rdf:RDF>"
        );
        Ok(())
    }

    #[test]
    fn test_custom_empty_ns() -> Result<(), Box<dyn Error>> {
        let mut serializer = RdfXmlSerializer::new()
            .with_prefix("", "http://example.com/")?
            .for_writer(Vec::new());
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s")?,
            rdf::TYPE,
            NamedNode::new("http://example.org/o")?,
        ))?;
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s")?,
            NamedNode::new("http://example.com/p")?,
            NamedNode::new("http://example.com/o2")?,
        ))?;
        let output = serializer.finish()?;
        assert_eq!(
            String::from_utf8_lossy(&output),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns=\"http://example.com/\" xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\t<oxprefix:o xmlns:oxprefix=\"http://example.org/\" rdf:about=\"http://example.com/s\">\n\t\t<p rdf:resource=\"http://example.com/o2\"/>\n\t</oxprefix:o>\n</rdf:RDF>"
        );
        Ok(())
    }

    #[test]
    fn reserved_predicate_is_rejected() -> Result<(), Box<dyn Error>> {
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        let error = serializer
            .serialize_triple(&Triple::new(
                NamedNode::new("http://example.com/s")?,
                NamedNode::new("http://www.w3.org/1999/02/22-rdf-syntax-ns#li")?,
                NamedNode::new("http://example.com/o")?,
            ))
            .expect_err("reserved term");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        Ok(())
    }

    /// A refused triple leaves no trace, whether it is the first of the document or opens a new
    /// subject: the output is exactly that of the accepted triples alone.
    #[test]
    fn a_refused_reserved_predicate_leaves_no_trace() -> Result<(), Box<dyn Error>> {
        let s = NamedNode::new("http://example.com/s")?;
        let other = NamedNode::new("http://example.com/other")?;
        let li = NamedNode::new("http://www.w3.org/1999/02/22-rdf-syntax-ns#li")?;
        let p = NamedNode::new("http://example.com/p")?;
        let accepted = [
            Triple::new(s.clone(), p.clone(), Literal::new_simple_literal("a")),
            Triple::new(s.clone(), p.clone(), Literal::new_simple_literal("b")),
        ];
        let serialize = |triples: &[Triple]| -> Result<String, Box<dyn Error>> {
            let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
            for triple in triples {
                if let Err(error) = serializer.serialize_triple(triple) {
                    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
                }
            }
            Ok(String::from_utf8(serializer.finish()?)?)
        };
        let expected = serialize(&accepted)?;
        assert!(expected.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF"));
        for (position, subject) in [(0, s.clone()), (1, other.clone()), (1, s), (2, other)] {
            let mut triples = accepted.to_vec();
            triples.insert(position, Triple::new(subject, li.clone(), p.clone()));
            assert_eq!(
                serialize(&triples)?,
                expected,
                "refused triple at {position}"
            );
        }
        Ok(())
    }

    #[test]
    fn typed_literal_uses_rdf_datatype() -> Result<(), Box<dyn Error>> {
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s")?,
            NamedNode::new("http://example.com/p")?,
            Literal::new_typed_literal("1", NamedNode::new("http://example.com/dt")?),
        ))?;
        let output = String::from_utf8(serializer.finish()?)?;
        assert!(
            output.contains("rdf:datatype=\"http://example.com/dt\""),
            "{output}"
        );
        Ok(())
    }

    /// Regression test: a literal's embedded `\r` used to be written as a raw, unescaped byte.
    /// XML mandates that a conformant parser silently rewrite that to `\n` on re-parse (XML 1.0
    /// end-of-line handling), so the value did not round-trip. It must now survive as a `&#13;`
    /// character reference, which end-of-line handling does not touch.
    #[test]
    fn literal_with_carriage_return_round_trips() -> Result<(), Box<dyn Error>> {
        let value = "a\tb\nc\rd";
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s")?,
            NamedNode::new("http://example.com/p")?,
            Literal::new_simple_literal(value),
        ))?;
        let output = serializer.finish()?;
        assert!(
            String::from_utf8_lossy(&output).contains("&#13;"),
            "expected an escaped carriage return in {}",
            String::from_utf8_lossy(&output)
        );
        let triples = crate::RdfXmlParser::new()
            .for_slice(&output)
            .collect::<Result<Vec<_>, _>>()
            .unwrap_or_else(|e| {
                panic!(
                    "re-parsing the serialized document failed: {e}\n---\n{}",
                    String::from_utf8_lossy(&output)
                )
            });
        assert_eq!(triples.len(), 1);
        let Term::Literal(literal) = &triples[0].object else {
            panic!("expected a literal object, got {:?}", triples[0].object);
        };
        assert_eq!(literal.value(), value);
        Ok(())
    }

    /// Regression test: code points the XML `Char` production forbids (here, NUL and the
    /// noncharacter U+FFFE) must be rejected rather than written as non-well-formed XML.
    #[test]
    fn literal_with_illegal_xml_char_is_rejected() -> Result<(), Box<dyn Error>> {
        for value in ["\u{0}", "\u{fffe}", "\u{b}"] {
            let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
            let error = serializer
                .serialize_triple(&Triple::new(
                    NamedNode::new("http://example.com/s")?,
                    NamedNode::new("http://example.com/p")?,
                    Literal::new_simple_literal(value),
                ))
                .expect_err("illegal XML character");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
        Ok(())
    }

    /// Regression test: `rdf:about`/`rdf:resource`/`rdf:nodeID`/`xml:lang`/`rdf:datatype` are
    /// attribute values carrying an IRI, a blank node label or a language tag -- the same class
    /// of "arbitrary text this crate did not itself validate" as a literal's value, reachable
    /// through an `_unchecked` constructor. They used to go through `oxixml_xml`'s own attribute
    /// escaping, which (like `BytesText::new`) never escapes tab/CR/LF; for an *attribute* value
    /// that is worse than for text content, since attribute-value normalization collapses a raw
    /// one of the three to a single space on re-parse rather than only rewriting `\r` to `\n`.
    ///
    /// Unlike a literal's value, every one of these fields has its own grammar (IRI syntax,
    /// `NCName`, BCP 47) that a bare `\r` violates regardless of how the XML layer carries it, so
    /// re-parsing this output back into equal terms is not the right check (the same reasoning
    /// `oxixml-trix`'s equivalent test documents for `<uri>`/`<id>`). This asserts the byte-level
    /// fix instead: the serialized document must carry `&#13;`, not a raw carriage return.
    #[test]
    fn attribute_values_escape_carriage_return_instead_of_corrupting() -> Result<(), Box<dyn Error>>
    {
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        // subject (rdf:nodeID), object (rdf:resource).
        serializer.serialize_triple(&Triple::new(
            BlankNode::new_unchecked("s\r1"),
            NamedNode::new("http://example.com/p")?,
            NamedNode::new_unchecked("http://example.com/o\r1"),
        ))?;
        // object (rdf:nodeID on a fresh subject, so a new rdf:Description is opened).
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s2")?,
            NamedNode::new("http://example.com/p2")?,
            BlankNode::new_unchecked("o\r2"),
        ))?;
        // xml:lang and rdf:datatype.
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s3")?,
            NamedNode::new("http://example.com/p3")?,
            Literal::new_language_tagged_literal_unchecked("hello", "en\r"),
        ))?;
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s4")?,
            NamedNode::new("http://example.com/p4")?,
            Literal::new_typed_literal("1", NamedNode::new_unchecked("http://example.com/dt\r1")),
        ))?;
        let output = serializer.finish()?;
        let text = String::from_utf8_lossy(&output);
        assert!(
            !text.contains('\r'),
            "a raw carriage return leaked through: {text}"
        );
        assert_eq!(
            text.matches("&#13;").count(),
            5,
            "expected one escaped carriage return per attribute value: {text}"
        );
        Ok(())
    }

    /// Regression test: the same illegal-code-point rejection as
    /// [`literal_with_illegal_xml_char_is_rejected`], but for an attribute value (`rdf:about`).
    #[test]
    fn attribute_value_with_illegal_xml_char_is_rejected() -> Result<(), Box<dyn Error>> {
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        let error = serializer
            .serialize_triple(&Triple::new(
                NamedNode::new_unchecked("http://example.com/s\u{0}"),
                NamedNode::new("http://example.com/p")?,
                NamedNode::new("http://example.com/o")?,
            ))
            .expect_err("illegal XML character in rdf:about");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        Ok(())
    }

    /// Regression test: `uri_to_qname_and_xmlns` injects an inline `xmlns` declaration whose
    /// value is a slice of the predicate's own IRI text (the namespace half `split_iri` finds),
    /// reachable through `NamedNode::new_unchecked` exactly like `rdf:about`/`rdf:resource`; it
    /// used to go through the raw, unescaping `push_attribute` instead of
    /// [`push_escaped_attribute`]. A `\r` in it must now come out as `&#13;` rather than
    /// silently corrupting on re-parse, the same as every other attribute value in this file.
    #[test]
    fn predicate_xmlns_declaration_escapes_carriage_return() -> Result<(), Box<dyn Error>> {
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s")?,
            NamedNode::new_unchecked("http://example.com/p\r/pred"),
            NamedNode::new("http://example.com/o")?,
        ))?;
        let output = serializer.finish()?;
        let text = String::from_utf8_lossy(&output);
        assert!(
            !text.contains('\r'),
            "a raw carriage return leaked through the predicate's xmlns declaration: {text}"
        );
        assert!(text.contains("&#13;"), "{text}");
        Ok(())
    }

    /// Same defect as [`predicate_xmlns_declaration_escapes_carriage_return`], reached through
    /// the other call site: an `rdf:type` object written as a typed node element name (instead
    /// of an `rdf:Description` with a plain `rdf:type` property) carries its own inline `xmlns`
    /// declaration the same way a predicate does.
    #[test]
    fn typed_node_xmlns_declaration_escapes_carriage_return() -> Result<(), Box<dyn Error>> {
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        serializer.serialize_triple(&Triple::new(
            NamedNode::new("http://example.com/s")?,
            rdf::TYPE,
            NamedNode::new_unchecked("http://example.com/T\r/Type"),
        ))?;
        let output = serializer.finish()?;
        let text = String::from_utf8_lossy(&output);
        assert!(
            !text.contains('\r'),
            "a raw carriage return leaked through the typed node's xmlns declaration: {text}"
        );
        assert!(text.contains("&#13;"), "{text}");
        Ok(())
    }

    /// Regression test: the same illegal-code-point rejection as
    /// [`attribute_value_with_illegal_xml_char_is_rejected`], but for the predicate's inline
    /// `xmlns` declaration (see [`predicate_xmlns_declaration_escapes_carriage_return`]).
    #[test]
    fn predicate_xmlns_declaration_rejects_illegal_xml_char() -> Result<(), Box<dyn Error>> {
        let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
        let error = serializer
            .serialize_triple(&Triple::new(
                NamedNode::new("http://example.com/s")?,
                NamedNode::new_unchecked("http://example.com/p\u{0}/pred"),
                NamedNode::new("http://example.com/o")?,
            ))
            .expect_err("illegal XML character in the predicate's xmlns declaration");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        Ok(())
    }

    /// The byte test never lets a forbidden code point through: every code point, alone and
    /// after an allowed one, is judged exactly as the `Char` production judges it.
    #[test]
    fn the_byte_test_agrees_with_the_char_production_on_every_code_point() {
        let mut buffer = [0_u8; 8];
        for code_point in 0..=0x10_FFFF_u32 {
            let Some(c) = char::from_u32(code_point) else {
                continue;
            };
            let alone: &str = c.encode_utf8(&mut buffer);
            assert_eq!(
                first_illegal_char(alone),
                (!is_xml_char(c)).then_some(c),
                "U+{code_point:04X}"
            );
            let after = format!("a{c}");
            assert_eq!(
                first_illegal_char(&after),
                (!is_xml_char(c)).then_some(c),
                "U+{code_point:04X}"
            );
        }
    }
}
