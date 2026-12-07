//! Driving the derivative algorithm over an instance document.
//!
//! The validator is written as a push interface — `start_element`, `characters`,
//! `end_element` — so that any event source can feed it. Two drivers are
//! provided: one over an [`oxixml_dom::Document`] and one that parses a string
//! into such a document first.
//!
//! # Error recovery
//!
//! A pure derivative validator answers yes or no. To report *several* problems,
//! this one recovers: an element the schema does not allow is reported and its
//! whole subtree skipped, a rejected attribute is reported and dropped, and an
//! element whose content is incomplete resumes with the continuation its `after`
//! pattern would have produced. Recovery only ever affects which *additional*
//! errors are reported — a document with no reported error is valid.
//!
//! # Positions
//!
//! Each event carries the [`Position`] of the node it comes from, or
//! [`Position::UNKNOWN`], and every error is reported at the node where
//! validation failed: an element's start tag, an attribute's name, or the first
//! character of the character data that did not match. The rules are spelled
//! out on [`RelaxNgError::position`].

use std::rc::Rc;

use oxixml_dom::{Document, NodeId, NodeKind, XMLNS_NAMESPACE};

use crate::compile::Schema;
use crate::datatype::DatatypeContext;
use crate::deriv::Engine;
use crate::error::{Position, RelaxNgError, ValidationErrorKind};
use crate::pattern::{NOT_ALLOWED, PatId};
use crate::tree::{NamespaceMap, is_whitespace};

/// One attribute of an element, as the data model sees it.
#[derive(Debug, Clone)]
pub(crate) struct Attribute<'a> {
    /// The namespace name, or `""` when the attribute is in no namespace.
    pub namespace: &'a str,
    /// The local name.
    pub local: &'a str,
    /// The normalized value.
    pub value: &'a str,
    /// Where the attribute's name is in the start tag, or
    /// [`Position::UNKNOWN`].
    pub position: Position,
}

struct Frame {
    name: String,
    continuation: PatId,
    text: String,
    saw_element: bool,
    context: DatatypeContext,
    /// Where the element's start tag is.
    position: Position,
    /// Where the character data accumulated in `text` begins.
    text_position: Position,
}

/// The push-driven validator.
pub(crate) struct Validator<'a> {
    engine: Engine<'a>,
    current: PatId,
    frames: Vec<Frame>,
    errors: Vec<RelaxNgError>,
    skip: usize,
    /// Where the document element's start tag is.
    document_position: Position,
}

impl<'a> Validator<'a> {
    /// Starts a validation run against `schema`.
    pub(crate) fn new(schema: &'a Schema) -> Self {
        let engine = Engine::new(schema);
        let current = engine.start();
        Self {
            engine,
            current,
            frames: Vec::new(),
            errors: Vec::new(),
            skip: 0,
            document_position: Position::UNKNOWN,
        }
    }

    fn path(&self) -> String {
        if self.frames.is_empty() {
            return "/".to_owned();
        }
        let mut path = String::new();
        for frame in &self.frames {
            path.push('/');
            path.push_str(&frame.name);
        }
        path
    }

    fn report(&mut self, kind: ValidationErrorKind, message: String, position: Position) {
        self.errors
            .push(RelaxNgError::new(kind, message).at(position));
    }

    /// Feeds an element start tag together with all of its attributes;
    /// `position` is where the start tag is.
    pub(crate) fn start_element(
        &mut self,
        namespace: &str,
        local: &str,
        attributes: &[Attribute<'_>],
        namespaces: Rc<NamespaceMap>,
        position: Position,
    ) {
        if self.skip > 0 {
            self.skip += 1;
            return;
        }
        self.flush_text(true);
        if self.frames.is_empty() {
            self.document_position = position;
        }

        let display = display_name(namespace, local);
        let opened = self
            .engine
            .start_tag_open_deriv(self.current, namespace, local);
        if opened == NOT_ALLOWED {
            let expected = self.engine.expected(self.current);
            let path = self.path();
            let message = if expected.is_empty() {
                format!("element `{display}` is not allowed here (in {path})")
            } else {
                format!(
                    "element `{display}` is not allowed here (in {path}); expected one of: {}",
                    expected.join(", ")
                )
            };
            self.report(ValidationErrorKind::UnexpectedElement, message, position);
            self.skip = 1;
            return;
        }

        let context = DatatypeContext {
            namespaces: Rc::clone(&namespaces),
        };
        let mut pattern = opened;
        for attribute in attributes {
            let derived = self.engine.att_deriv(
                pattern,
                attribute.namespace,
                attribute.local,
                attribute.value,
                &context,
            );
            if derived == NOT_ALLOWED {
                let name = display_name(attribute.namespace, attribute.local);
                let message = format!(
                    "attribute `{name}` is not allowed on element `{display}`, or its value \
                     `{}` does not match the schema",
                    attribute.value
                );
                // At the attribute itself when it is located, otherwise at the
                // start tag that carries it.
                let at = if attribute.position.is_unknown() {
                    position
                } else {
                    attribute.position
                };
                self.report(ValidationErrorKind::UnexpectedAttribute, message, at);
            } else {
                pattern = derived;
            }
        }

        let closed = self.engine.start_tag_close_deriv(pattern);
        // A missing attribute has no position of its own: it is reported at the
        // start tag that should carry it.
        if closed == NOT_ALLOWED {
            let expected = self.engine.expected(pattern);
            let message = if expected.is_empty() {
                format!("element `{display}` is missing a required attribute")
            } else {
                format!(
                    "element `{display}` is missing a required attribute; expected one of: {}",
                    expected.join(", ")
                )
            };
            self.report(ValidationErrorKind::UnexpectedAttribute, message, position);
        } else {
            pattern = closed;
        }

        let continuation = self.engine.recovery_continuation(pattern);
        self.frames.push(Frame {
            name: display,
            continuation,
            text: String::new(),
            saw_element: false,
            context,
            position,
            text_position: Position::UNKNOWN,
        });
        self.current = pattern;
    }

    /// Feeds character data that begins at `position`. Consecutive calls
    /// accumulate into a single string, which is what the data model requires:
    /// comments and processing instructions do not split character data. The
    /// string is located where its first part begins.
    pub(crate) fn characters(&mut self, text: &str, position: Position) {
        if self.skip > 0 {
            return;
        }
        if let Some(frame) = self.frames.last_mut() {
            if frame.text.is_empty() {
                frame.text_position = position;
            }
            frame.text.push_str(text);
        }
    }

    /// Feeds an element end tag.
    pub(crate) fn end_element(&mut self) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        self.flush_text(false);
        let Some(frame) = self.frames.pop() else {
            return;
        };
        let ended = self.engine.end_tag_deriv(self.current);
        if ended == NOT_ALLOWED {
            let expected = self.engine.expected(self.current);
            let message = if expected.is_empty() {
                format!("the content of element `{}` is incomplete", frame.name)
            } else {
                format!(
                    "the content of element `{}` is incomplete; expected one of: {}",
                    frame.name,
                    expected.join(", ")
                )
            };
            self.report(
                ValidationErrorKind::IncompleteContent,
                message,
                frame.position,
            );
            self.current = frame.continuation;
        } else {
            self.current = ended;
        }
    }

    /// Applies the accumulated character data of the innermost frame.
    ///
    /// `before_element` distinguishes the two cases of `childrenDeriv`: a lone
    /// text child is matched as-is (and whitespace is optional), whereas in mixed
    /// content whitespace-only strings are stripped.
    fn flush_text(&mut self, before_element: bool) {
        let (text, context, name, only_child, position) = {
            let Some(frame) = self.frames.last_mut() else {
                return;
            };
            let text = std::mem::take(&mut frame.text);
            let text_position = std::mem::take(&mut frame.text_position);
            // Text with no position of its own is reported at its element.
            let position = if text_position.is_unknown() {
                frame.position
            } else {
                text_position
            };
            let only_child = !frame.saw_element && !before_element;
            if before_element {
                frame.saw_element = true;
            }
            (
                text,
                frame.context.clone(),
                frame.name.clone(),
                only_child,
                position,
            )
        };

        if only_child {
            let derived = self.engine.text_deriv(self.current, &text, &context);
            if is_whitespace(&text) {
                self.current = self.engine.choice(self.current, derived);
            } else if derived == NOT_ALLOWED {
                self.report(
                    ValidationErrorKind::UnexpectedText,
                    format!(
                        "character data is not allowed in element `{name}`, or `{}` does not \
                         match the schema",
                        summarize(&text)
                    ),
                    position,
                );
            } else {
                self.current = derived;
            }
            return;
        }

        if text.is_empty() || is_whitespace(&text) {
            return;
        }
        let derived = self.engine.text_deriv(self.current, &text, &context);
        if derived == NOT_ALLOWED {
            self.report(
                ValidationErrorKind::UnexpectedText,
                format!(
                    "character data is not allowed here in element `{name}`, or `{}` does not \
                     match the schema",
                    summarize(&text)
                ),
                position,
            );
        } else {
            self.current = derived;
        }
    }

    /// Finishes the run, returning every error found.
    pub(crate) fn finish(mut self) -> Vec<RelaxNgError> {
        if self.errors.is_empty() && !self.engine.nullable(self.current) {
            let position = self.document_position;
            self.report(
                ValidationErrorKind::IncompleteContent,
                "the document does not match the schema".to_owned(),
                position,
            );
        }
        self.errors
    }
}

fn display_name(namespace: &str, local: &str) -> String {
    if namespace.is_empty() {
        local.to_owned()
    } else {
        format!("{{{namespace}}}{local}")
    }
}

fn summarize(text: &str) -> String {
    let trimmed = crate::tree::trim_whitespace(text);
    if trimmed.chars().count() <= 40 {
        return trimmed.to_owned();
    }
    let head: String = trimmed.chars().take(37).collect();
    format!("{head}...")
}

/// Validates a whole DOM document.
pub(crate) fn validate_document(schema: &Schema, document: &Document) -> Vec<RelaxNgError> {
    let mut validator = Validator::new(schema);
    let Some(root) = document.document_element() else {
        return vec![RelaxNgError::new(
            ValidationErrorKind::NotWellFormed,
            "the instance has no document element".to_owned(),
        )];
    };
    let namespaces = Rc::new(NamespaceMap::initial());
    walk(&mut validator, document, root, &namespaces);
    validator.finish()
}

fn walk(
    validator: &mut Validator<'_>,
    document: &Document,
    node: NodeId,
    namespaces: &Rc<NamespaceMap>,
) {
    let Some(data) = document.element(node) else {
        return;
    };
    let declarations = document.namespace_declarations(node);
    let namespaces = if declarations.is_empty() {
        Rc::clone(namespaces)
    } else {
        let mut map = (**namespaces).clone();
        for (prefix, namespace) in declarations {
            match prefix {
                Some(prefix) => map.bind(prefix, namespace),
                None => map.set_default(namespace),
            }
        }
        Rc::new(map)
    };

    let mut attributes = Vec::new();
    for id in document.attributes(node) {
        let Some(attribute) = document.attr(id) else {
            continue;
        };
        if attribute.namespace_uri() == Some(XMLNS_NAMESPACE)
            || attribute.qualified_name() == "xmlns"
        {
            continue;
        }
        attributes.push(Attribute {
            namespace: attribute.namespace_uri().unwrap_or_default(),
            local: attribute.local_name(),
            value: attribute.value(),
            position: Position::of_node(document, id),
        });
    }

    validator.start_element(
        data.namespace_uri().unwrap_or_default(),
        data.local_name(),
        &attributes,
        Rc::clone(&namespaces),
        Position::of_node(document, node),
    );

    for child in document.children(node) {
        match document.kind(child) {
            Some(NodeKind::Text | NodeKind::CdataSection) => {
                if let Some(text) = document.character_data(child) {
                    validator.characters(text, Position::of_node(document, child));
                }
            }
            Some(NodeKind::Element) => walk(validator, document, child, &namespaces),
            _ => {}
        }
    }

    validator.end_element();
}
