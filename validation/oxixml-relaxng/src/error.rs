//! Errors reported while compiling a RELAX NG schema and while validating an
//! instance against it.
//!
//! The crate separates the two phases the way [ISO/IEC 19757-2][spec] does:
//!
//! * a schema is either *correct* or not — an incorrect schema yields a
//!   [`SchemaError`], and no validation can be attempted;
//! * an instance is either *valid* or not with respect to a correct schema —
//!   an invalid instance yields a list of [`RelaxNgError`]s.
//!
//! [spec]: https://relaxng.org/spec-20011203.html

use std::fmt;

/// The position a diagnostic refers to, when one is available.
///
/// Positions are 1-based, as in every XML error report. A position of
/// `(0, 0)` means "unknown".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord, Hash)]
pub struct Position {
    /// The 1-based line number, or `0` when unknown.
    pub line: u32,
    /// The 1-based column number, or `0` when unknown.
    pub column: u32,
}

impl Position {
    /// The "unknown position" marker.
    pub const UNKNOWN: Self = Self { line: 0, column: 0 };

    /// Builds a position from a 1-based line and column.
    #[must_use]
    pub const fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }

    /// Returns `true` when neither the line nor the column is known.
    #[must_use]
    pub const fn is_unknown(self) -> bool {
        self.line == 0 && self.column == 0
    }

    /// Where `node` began in the text `document` was parsed from, converted from
    /// the 0-based position the tree records to a 1-based one, or
    /// [`Position::UNKNOWN`] when the tree recorded none.
    pub(crate) fn of_node(document: &oxixml_dom::Document, node: oxixml_dom::NodeId) -> Self {
        document
            .source_position(node)
            .map_or(Self::UNKNOWN, |position| {
                Self::new(one_based(position.line), one_based(position.column))
            })
    }
}

/// Converts a 0-based line or column to a 1-based one, saturating rather than
/// wrapping on a text too large for a `u32` to count.
fn one_based(value: u64) -> u32 {
    u32::try_from(value.saturating_add(1)).unwrap_or(u32::MAX)
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_unknown() {
            f.write_str("<unknown position>")
        } else if self.column == 0 {
            write!(f, "line {}", self.line)
        } else {
            write!(f, "line {}, column {}", self.line, self.column)
        }
    }
}

/// A reason why a document is not a *correct* RELAX NG schema.
///
/// This covers every failure of the schema-compilation pipeline: the XML (or
/// compact) syntax itself, the full-syntax grammar of
/// [§3](https://relaxng.org/spec-20011203.html#syntax), the constraints attached
/// to the simplification rules of
/// [§4](https://relaxng.org/spec-20011203.html#simplification), and the
/// restrictions of [§7](https://relaxng.org/spec-20011203.html#restrictions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaError {
    kind: SchemaErrorKind,
    message: String,
    position: Position,
    /// The section of the specification the failed rule belongs to, e.g. `"7.3"`.
    section: &'static str,
}

impl SchemaError {
    pub(crate) fn new(
        kind: SchemaErrorKind,
        section: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            position: Position::UNKNOWN,
            section,
        }
    }

    pub(crate) fn at(mut self, position: Position) -> Self {
        if self.position.is_unknown() {
            self.position = position;
        }
        self
    }

    /// The broad category the error falls into.
    #[must_use]
    pub const fn kind(&self) -> SchemaErrorKind {
        self.kind
    }

    /// A human-readable description of what is wrong.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Where in the schema the problem was detected, as a 1-based line and
    /// column (counted in characters).
    ///
    /// The position is that of the construct the problem was detected at:
    ///
    /// * in the XML syntax, the `<` of the start tag of the schema element —
    ///   attributes are not located individually, so an attribute that is not
    ///   allowed or has a bad value is reported at the start tag of its element;
    /// * in the compact syntax, the token where the problem was detected — for a
    ///   problem with a whole construct, the token it was built from, usually its
    ///   first.
    ///
    /// The elements simplification creates — the `div` an `include` becomes, the
    /// `name` element a `name` attribute turns into, and so on — carry the
    /// position of the element they were made from, so a problem detected late
    /// in the pipeline still points at the schema text it came from.
    ///
    /// A problem inside a resource that an `include` or `externalRef` brought in
    /// is located within *that* resource, and the error does not say which
    /// resource it is: the line and column are not necessarily in the schema
    /// that was compiled. A resource that cannot be retrieved is reported at the
    /// `include` or `externalRef` element that names it.
    ///
    /// The position is [`Position::UNKNOWN`] when the problem is not tied to a
    /// place in the schema text: a schema in the XML syntax that is not
    /// well-formed (whether the schema itself or a resource it brings in), and a
    /// schema file that cannot be read.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_relaxng::{Position, RelaxNg};
    ///
    /// let error = RelaxNg::from_xml(
    ///     "<element name=\"doc\" xmlns=\"http://relaxng.org/ns/structure/1.0\">\n  <txt/>\n</element>",
    /// )
    /// .expect_err("`txt` is not a pattern");
    /// assert_eq!(error.position(), Position::new(2, 3));
    /// assert!(error.to_string().starts_with("line 2, column 3: "));
    ///
    /// let error = RelaxNg::from_compact("element doc {\n  txt\n}")
    ///     .expect_err("`txt` is not defined");
    /// assert_eq!(error.position(), Position::new(2, 3));
    /// ```
    #[must_use]
    pub const fn position(&self) -> Position {
        self.position
    }

    /// The specification section whose rule was violated (`"3"`, `"4.16"`, …).
    #[must_use]
    pub const fn section(&self) -> &'static str {
        self.section
    }
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.position.is_unknown() {
            write!(f, "[RELAX NG \u{a7}{}] {}", self.section, self.message)
        } else {
            write!(
                f,
                "{}: [RELAX NG \u{a7}{}] {}",
                self.position, self.section, self.message
            )
        }
    }
}

impl std::error::Error for SchemaError {}

/// The broad category a [`SchemaError`] falls into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SchemaErrorKind {
    /// The schema is not well-formed XML, or the compact syntax did not parse.
    Syntax,
    /// The schema does not match the full syntax of §3.
    Grammar,
    /// A constraint attached to one of the simplification rules of §4 failed.
    Simplification,
    /// One of the restrictions of §7 is violated.
    Restriction,
    /// A datatype library, datatype or parameter is unknown or misused.
    Datatype,
    /// An `include` or `externalRef` could not be resolved or retrieved.
    Resource,
}

impl fmt::Display for SchemaErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Syntax => "syntax error",
            Self::Grammar => "grammar error",
            Self::Simplification => "simplification error",
            Self::Restriction => "restriction violation",
            Self::Datatype => "datatype error",
            Self::Resource => "resource error",
        })
    }
}

/// A reason why an instance document is not valid against a schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelaxNgError {
    kind: ValidationErrorKind,
    message: String,
    position: Position,
}

impl RelaxNgError {
    pub(crate) fn new(kind: ValidationErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            position: Position::UNKNOWN,
        }
    }

    pub(crate) const fn at(mut self, position: Position) -> Self {
        self.position = position;
        self
    }

    /// The broad category the error falls into.
    #[must_use]
    pub const fn kind(&self) -> ValidationErrorKind {
        self.kind
    }

    /// A human-readable description of what is wrong.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Where in the instance the problem was detected, as a 1-based line and
    /// column (counted in characters).
    ///
    /// The position is that of the node where validation failed:
    ///
    /// * an element the schema does not allow
    ///   ([`UnexpectedElement`](ValidationErrorKind::UnexpectedElement)): the
    ///   `<` of its start tag;
    /// * an attribute that is not allowed, or whose value does not match, and a
    ///   required attribute that is missing
    ///   ([`UnexpectedAttribute`](ValidationErrorKind::UnexpectedAttribute)):
    ///   the start tag of the element that carries, or should carry, it —
    ///   attributes are not located individually;
    /// * character data that is not allowed or does not match a datatype or
    ///   value ([`UnexpectedText`](ValidationErrorKind::UnexpectedText)): the
    ///   first character of the text, leading white space included, or the
    ///   start tag of the enclosing element when the text has no position;
    /// * content that ends while the schema requires more
    ///   ([`IncompleteContent`](ValidationErrorKind::IncompleteContent)): the
    ///   start tag of the element whose content is incomplete, or of the
    ///   document element when it is the document as a whole that does not
    ///   match.
    ///
    /// Positions come from the parser, so they are known when the instance is
    /// parsed by [`RelaxNg::validate`](crate::RelaxNg::validate) or
    /// [`RelaxNg::validate_reader`](crate::RelaxNg::validate_reader). For
    /// [`RelaxNg::validate_document`](crate::RelaxNg::validate_document) they
    /// are known only when the tree was built with
    /// [`BuilderOptions::with_source_positions`](oxixml_dom::BuilderOptions::with_source_positions),
    /// and only for the nodes that came from the parsed text. In every other
    /// case — including a document that is not well-formed
    /// ([`NotWellFormed`](ValidationErrorKind::NotWellFormed)) — the position
    /// is [`Position::UNKNOWN`].
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_relaxng::{Position, RelaxNg};
    ///
    /// let schema = RelaxNg::from_compact("element list { element item { text }* }")?;
    /// let errors = schema
    ///     .validate("<list>\n  <item>one</item>\n  <other/>\n</list>")
    ///     .expect_err("`other` is not allowed");
    /// assert_eq!(errors[0].position(), Position::new(3, 3));
    /// assert!(errors[0].to_string().starts_with("line 3, column 3: "));
    /// # Ok::<(), oxixml_relaxng::SchemaError>(())
    /// ```
    #[must_use]
    pub const fn position(&self) -> Position {
        self.position
    }
}

impl fmt::Display for RelaxNgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.position.is_unknown() {
            f.write_str(&self.message)
        } else {
            write!(f, "{}: {}", self.position, self.message)
        }
    }
}

impl std::error::Error for RelaxNgError {}

/// The broad category a [`RelaxNgError`] falls into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ValidationErrorKind {
    /// The instance is not well-formed XML.
    NotWellFormed,
    /// An element appeared where the schema does not allow it.
    UnexpectedElement,
    /// An attribute appeared where the schema does not allow it.
    UnexpectedAttribute,
    /// Character data appeared where the schema does not allow it.
    UnexpectedText,
    /// The content of an element ended while the schema required more.
    IncompleteContent,
    /// A string did not match the datatype (or value) required by the schema.
    InvalidValue,
}

impl fmt::Display for ValidationErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotWellFormed => "not well-formed",
            Self::UnexpectedElement => "unexpected element",
            Self::UnexpectedAttribute => "unexpected attribute",
            Self::UnexpectedText => "unexpected text",
            Self::IncompleteContent => "incomplete content",
            Self::InvalidValue => "invalid value",
        })
    }
}

pub(crate) fn syntax(message: impl Into<String>) -> SchemaError {
    SchemaError::new(SchemaErrorKind::Syntax, "2", message)
}

pub(crate) fn grammar(message: impl Into<String>) -> SchemaError {
    SchemaError::new(SchemaErrorKind::Grammar, "3", message)
}

pub(crate) fn simplify(section: &'static str, message: impl Into<String>) -> SchemaError {
    SchemaError::new(SchemaErrorKind::Simplification, section, message)
}

pub(crate) fn restriction(section: &'static str, message: impl Into<String>) -> SchemaError {
    SchemaError::new(SchemaErrorKind::Restriction, section, message)
}

pub(crate) fn datatype(section: &'static str, message: impl Into<String>) -> SchemaError {
    SchemaError::new(SchemaErrorKind::Datatype, section, message)
}

pub(crate) fn resource(section: &'static str, message: impl Into<String>) -> SchemaError {
    SchemaError::new(SchemaErrorKind::Resource, section, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_display() {
        assert_eq!(Position::UNKNOWN.to_string(), "<unknown position>");
        assert_eq!(Position::new(3, 0).to_string(), "line 3");
        assert_eq!(Position::new(3, 7).to_string(), "line 3, column 7");
    }

    #[test]
    fn schema_error_display_carries_section() {
        let err = grammar("bad").at(Position::new(1, 2));
        assert!(err.to_string().contains("\u{a7}3"));
        assert_eq!(err.kind(), SchemaErrorKind::Grammar);
        assert_eq!(err.message(), "bad");
    }

    #[test]
    fn first_position_wins() {
        let err = grammar("bad")
            .at(Position::new(1, 2))
            .at(Position::new(9, 9));
        assert_eq!(err.position(), Position::new(1, 2));
    }
}
