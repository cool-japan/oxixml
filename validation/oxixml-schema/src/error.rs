//! Errors: schema-assembly failures and instance-validation failures.
//!
//! Both carry the *constraint identifier* the W3C Recommendation gives the rule
//! that was broken (`src-element.1`, `cvc-complex-type.2.4.a`, …), so a caller
//! can key behaviour off the exact rule rather than off message text.

use std::fmt;

use oxixml_dom::{Document, NodeId, TextPosition};

use crate::parse::{NodePath, node_path};

/// A schema-assembly error: the schema document is not a conforming schema
/// document, or the components it maps onto do not satisfy a *schema component
/// constraint*.
///
/// The [`code`](SchemaError::code) is the identifier used by the
/// Recommendation — `src-…` for a "schema representation constraint",
/// `st-props-…`/`ct-props-…`/`cos-…`/`derivation-ok-…` for a "schema component
/// constraint" — which is also what Xerces reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaError {
    /// Boxed, so that a result that is passed up through the recursion of
    /// assembly takes little of the stack.
    details: Box<SchemaErrorDetails>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SchemaErrorDetails {
    code: String,
    message: String,
    location: Option<String>,
    position: Option<TextPosition>,
    document: Option<String>,
}

impl SchemaError {
    /// Builds an error for the constraint `code`.
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            details: Box::new(SchemaErrorDetails {
                code: code.into(),
                message: message.into(),
                location: None,
                position: None,
                document: None,
            }),
        }
    }

    /// Attaches a human-readable location (usually a document URI plus an
    /// element path).
    #[must_use]
    pub fn at(mut self, location: impl Into<String>) -> Self {
        self.details.location = Some(location.into());
        self
    }

    /// Attaches `location` only if none is set yet.
    #[must_use]
    pub fn or_at(self, location: impl Into<String>) -> Self {
        if self.details.location.is_some() {
            self
        } else {
            self.at(location)
        }
    }

    /// Locates the error at a node of a schema document.
    pub(crate) fn at_node(mut self, node: NodePath) -> Self {
        self.details.position = node.position;
        self.at(node.path)
    }

    /// Locates the error at a node, unless it is located already.
    pub(crate) fn or_at_node(self, node: NodePath) -> Self {
        if self.details.location.is_some() {
            self
        } else {
            self.at_node(node)
        }
    }

    /// Says which document the error is in, and locates it at `node` of that
    /// document, each unless that is known already.
    pub(crate) fn within(self, doc: &Document, node: NodeId, uri: &str) -> Self {
        let mut error = if self.details.location.is_some() {
            self
        } else {
            self.at_node(node_path(doc, node))
        };
        if error.details.document.is_none() {
            error.details.document = Some(uri.to_owned());
        }
        error
    }

    /// Locates the error at `position` of the text of the document `uri`, which
    /// has no nodes.
    pub(crate) fn at_position(mut self, position: TextPosition, uri: &str) -> Self {
        self.details.position = Some(position);
        self.details.document = Some(uri.to_owned());
        self.at(position.to_string())
    }

    /// The constraint identifier, for example `src-resolve`.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.details.code
    }

    /// The human-readable explanation.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.details.message
    }

    /// Where the problem is, when known: a simplified XPath to the element of
    /// the schema document that breaks the rule, such as
    /// `/xs:schema[1]/xs:element[2]`, or the line and the column of a problem
    /// that keeps the document from being parsed.
    #[must_use]
    pub fn location(&self) -> Option<&str> {
        self.details.location.as_deref()
    }

    /// The line and column of that place in the text of
    /// [`document_uri`](Self::document_uri), when known.
    ///
    /// Like every [`TextPosition`], it counts from 0, and is written from 1.
    #[must_use]
    pub fn position(&self) -> Option<TextPosition> {
        self.details.position
    }

    /// The URI of the schema document the problem is in, when known: one of
    /// [`SchemaSet::document_uris`](crate::SchemaSet::document_uris), which for
    /// a document added without a URI is a name such as `#inline1`.
    #[must_use]
    pub fn document_uri(&self) -> Option<&str> {
        self.details.document.as_deref()
    }
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.details.code, self.details.message)?;
        if let Some(location) = &self.details.location {
            write!(f, " (at {location}")?;
            // The location of a document that cannot be parsed is its position,
            // and the message names the document.
            if let Some(position) = self.details.position.map(|position| position.to_string())
                && position != *location
            {
                write!(f, ", {position}")?;
                if let Some(document) = &self.details.document {
                    write!(f, " of `{document}`")?;
                }
            }
            f.write_str(")")?;
        }
        Ok(())
    }
}

impl std::error::Error for SchemaError {}

/// A single instance-validation failure.
///
/// The [`code`](ValidationError::code) is the `cvc-…` identifier of the
/// *validation rule* that failed, and [`path`](ValidationError::path) is a
/// simplified XPath locating the offending node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    code: String,
    message: String,
    path: String,
    position: Option<TextPosition>,
}

impl ValidationError {
    /// Builds a validation error.
    #[must_use]
    pub fn new(
        code: impl Into<String>,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            path: path.into(),
            position: None,
        }
    }

    /// Builds a validation error about a node.
    pub(crate) fn at_node(code: &str, node: NodePath, message: String) -> Self {
        Self {
            code: code.to_owned(),
            message,
            path: node.path,
            position: node.position,
        }
    }

    /// The `cvc-…` identifier of the rule that failed.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// The human-readable explanation.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// A simplified XPath to the offending node, such as `/a/b[2]/@c`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Where the offending node begins in the text of the instance, or where the
    /// parser found the problem of an instance that is not well-formed.
    ///
    /// Like every [`TextPosition`], it counts from 0, and is written from 1. It
    /// is known for an instance that [`Schema::validate_str`](crate::Schema::validate_str)
    /// or [`Schema::validate_file`](crate::Schema::validate_file) parses, and for
    /// a document that was built with
    /// [`BuilderOptions::with_source_positions`](oxixml_dom::BuilderOptions::with_source_positions).
    #[must_use]
    pub fn position(&self) -> Option<TextPosition> {
        self.position
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(position) = self.position {
            write!(f, "{position}: ")?;
        }
        write!(f, "{}: [{}] {}", self.path, self.code, self.message)
    }
}

impl std::error::Error for ValidationError {}

/// The result type of schema assembly.
pub type SchemaResult<T> = Result<T, SchemaError>;
