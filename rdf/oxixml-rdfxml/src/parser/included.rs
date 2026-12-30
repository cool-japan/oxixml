//! References to entities whose replacement text holds markup, which XML 1.0 §4.4.2 includes "in place
//! of the reference itself, as though it were part of the document at the location the reference was
//! recognized".

use crate::error::{RdfXmlParseError, RdfXmlSyntaxError};
use crate::parser::internal::{InternalRdfXmlParser, MAX_ENTITY_NESTING};
use oxixml_model::Triple;
use oxixml_xml::NsReader;
use oxixml_xml::events::{BytesRef, Event};
use std::borrow::Cow;
use std::collections::HashSet;
use std::mem;
use std::sync::Arc;

/// What is open where the document refers to an entity, and is again when the entity has been read.
struct Open {
    /// The scopes of the namespace resolver, when the reader of the entity has that of the reader
    /// around it.
    scopes: Option<usize>,
    /// The productions.
    productions: usize,
    /// The scopes of the RDF/XML 1.2 accessors.
    accessors: usize,
    /// The triple terms.
    triple_terms: usize,
    /// The elements of an XML literal.
    literal: usize,
}

/// An entity that waits while one it refers to is read.
struct Waiting<'t> {
    /// Its name.
    name: &'t str,
    /// Its reader.
    reader: NsReader<&'t [u8]>,
    /// What was open where it was referred to.
    open: Open,
}

impl<R> InternalRdfXmlParser<R> {
    /// The name of the entity that `reference` refers to, when its replacement text holds markup.
    pub(crate) fn markup_entity<'r>(
        &self,
        reference: &'r BytesRef<'_>,
    ) -> Result<Option<Cow<'r, str>>, RdfXmlParseError> {
        let name = reference.xml_content(self.xml_version)?;
        let holds_markup = self.custom_entities.markup(&name).is_some();
        Ok(holds_markup.then_some(name))
    }

    /// Reads the replacement text of the entity `name`, which holds markup, where the document
    /// refers to it, and appends the triples of the elements in it to `results`.
    ///
    /// All of it is read at once. How much that can be is limited as for the text of entities: by
    /// the well-formedness check of the reader, which counts what such an entity refers to for the
    /// reference to the entity and again when it is read here, and in a lenient parser by
    /// [`charge`](super::entities::EntityRegistry::charge). The entities inside the entity wait on
    /// a list, not on the stack.
    ///
    /// # Errors
    ///
    /// The first error in the text. As in the document itself, one that is not about XML does not
    /// end the reading.
    pub(crate) fn include_markup(
        &mut self,
        name: &str,
        results: &mut Vec<Triple>,
    ) -> Result<(), RdfXmlParseError> {
        let entities = Arc::clone(&self.custom_entities);
        let Some((name, text)) = entities.markup(name) else {
            return Ok(());
        };
        if let Some(read) = self.leniently_read() {
            entities.charge(text, read)?;
        }
        let document_position = self
            .document_position
            .unwrap_or_else(|| self.reader.buffer_position());
        let mut open = self.open();
        let mut parser = InternalRdfXmlParser {
            reader: enter(&mut self.reader, text, &mut open)?,
            state: Vec::new(),
            scopes: Vec::new(),
            triple_term_depth: 0,
            custom_entities: Arc::clone(&entities),
            document_position: Some(document_position),
            in_literal_depth: 0,
            known_rdf_id: HashSet::new(),
            is_end: false,
            lenient: self.lenient,
            xml_version: self.xml_version,
            text_buffer: String::new(),
        };
        self.exchange_productions(&mut parser);

        let mut name = name;
        let mut waiting: Vec<Waiting<'_>> = Vec::new();
        let mut first_error = None;
        let fatal = loop {
            let event = match parser.reader.read_event() {
                Ok(event) => event,
                Err(error) => break Some(error.into()),
            };
            let inner = match &event {
                Event::Eof if !parser.closes(&open) => break Some(unbalanced(name)),
                Event::Eof => {
                    let Some(outer) = waiting.pop() else {
                        break None;
                    };
                    let mut entity = mem::replace(&mut parser.reader, outer.reader);
                    leave(&mut entity, &mut parser.reader, &open);
                    (name, open) = (outer.name, outer.open);
                    continue;
                }
                Event::GeneralRef(reference) => match parser.markup_entity(reference) {
                    Ok(inner) => inner,
                    Err(error) => break Some(error),
                },
                _ => None,
            };
            let Some((inner, text)) = inner.and_then(|inner| entities.markup(&inner)) else {
                if let Err(error) = parser.parse_event(event, results) {
                    first_error.get_or_insert(error);
                }
                continue;
            };
            // The well-formedness check has refused both already, by the limits of the reader.
            if inner == name || waiting.iter().any(|outer| outer.name == inner) {
                break Some(
                    RdfXmlSyntaxError::msg(format!("The entity `{inner}` refers to itself")).into(),
                );
            }
            if self.lenient && waiting.len() >= MAX_ENTITY_NESTING {
                break Some(
                    RdfXmlSyntaxError::msg(format!(
                        "The entity `{inner}` is nested deeper than {MAX_ENTITY_NESTING} entities"
                    ))
                    .into(),
                );
            }
            if let Some(read) = parser.leniently_read()
                && let Err(error) = entities.charge(text, read)
            {
                break Some(error.into());
            }
            let mut inside = parser.open();
            let reader = match enter(&mut parser.reader, text, &mut inside) {
                Ok(reader) => reader,
                Err(error) => break Some(error),
            };
            waiting.push(Waiting {
                name: mem::replace(&mut name, inner),
                reader: mem::replace(&mut parser.reader, reader),
                open: mem::replace(&mut open, inside),
            });
        };
        // After a fatal error entities are still being read: what is open goes back to what it was
        // at the reference in the document.
        while let Some(outer) = waiting.pop() {
            let mut entity = mem::replace(&mut parser.reader, outer.reader);
            leave(&mut entity, &mut parser.reader, &open);
            open = outer.open;
        }
        leave(&mut parser.reader, &mut self.reader, &open);
        self.exchange_productions(&mut parser);
        self.state.truncate(open.productions);
        self.scopes.truncate(open.accessors);
        self.triple_term_depth = open.triple_terms;
        self.in_literal_depth = open.literal;
        first_error.or(fatal).map_or(Ok(()), Err)
    }

    /// What is open now.
    fn open(&self) -> Open {
        Open {
            scopes: None,
            productions: self.state.len(),
            accessors: self.scopes.len(),
            triple_terms: self.triple_term_depth,
            literal: self.in_literal_depth,
        }
    }

    /// Whether every element that was opened since `open` is closed again.
    fn closes(&self, open: &Open) -> bool {
        self.state.len() <= open.productions && self.in_literal_depth <= open.literal
    }

    /// Exchanges the productions that are open, and what is known of the document, with `other`.
    fn exchange_productions<S>(&mut self, other: &mut InternalRdfXmlParser<S>) {
        mem::swap(&mut self.state, &mut other.state);
        mem::swap(&mut self.scopes, &mut other.scopes);
        mem::swap(&mut self.triple_term_depth, &mut other.triple_term_depth);
        mem::swap(&mut self.in_literal_depth, &mut other.in_literal_depth);
        mem::swap(&mut self.known_rdf_id, &mut other.known_rdf_id);
        mem::swap(&mut self.text_buffer, &mut other.text_buffer);
    }
}

/// A reader of `text`, the replacement text of an entity that is referred to at the last event of
/// `outside`. It takes the namespace resolver of `outside`, which [`leave`] gives back: a copy of the
/// bindings in scope for each reference would take time without a limit.
fn enter<'t, R>(
    outside: &mut NsReader<R>,
    text: &'t str,
    open: &mut Open,
) -> Result<NsReader<&'t [u8]>, RdfXmlParseError> {
    // The resolver keeps names in the encoding of the document, which is that of an entity too in
    // all this crate reads: UTF-8. Were it another one, `entity_reader` would convert them.
    if outside.decoder() != NsReader::from_str("").decoder() {
        return Ok(outside.entity_reader(text)?);
    }
    let level = outside.resolver().level();
    let resolver = mem::take(outside.resolver_mut());
    let entered = outside.entity_reader(text);
    match entered {
        Ok(mut entity) => {
            *entity.resolver_mut() = resolver;
            open.scopes = Some(level);
            Ok(entity)
        }
        Err(error) => {
            *outside.resolver_mut() = resolver;
            Err(error.into())
        }
    }
}

/// Gives the namespace resolver back that [`enter`] has taken from `outside` for `entity`.
fn leave<R>(entity: &mut NsReader<&[u8]>, outside: &mut NsReader<R>, open: &Open) {
    if let Some(level) = open.scopes {
        let mut resolver = mem::take(entity.resolver_mut());
        resolver.set_level(level);
        *outside.resolver_mut() = resolver;
    }
}

/// The error of an entity that does not close what it opens.
fn unbalanced(name: &str) -> RdfXmlParseError {
    RdfXmlSyntaxError::msg(format!(
        "The entity `{name}` opens an element that it does not close"
    ))
    .into()
}
