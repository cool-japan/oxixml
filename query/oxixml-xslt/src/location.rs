//! [`Location`] — a place in a stylesheet module or a source document.

use oxixml_infoset::{NodeRef, SourcePosition, XdmNode};
use std::fmt;
use std::sync::Arc;

/// Where something is written: the URI of a stylesheet module or a source document, and the line
/// and column in it.
///
/// Either part may be missing. A tree the application parsed without
/// [`record_source_positions`](oxixml_infoset::ParseOptions::record_source_positions) has no
/// lines, and a stylesheet compiled from text without a base URI has no name.
///
/// It is displayed the way compilers do, `styles/main.xsl:4:5`.
///
/// # Examples
///
/// ```
/// use oxixml_xslt::{StaticOptions, Stylesheet};
///
/// let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\n \
///            <xsl:template match='/'><xsl:nonesuch/></xsl:template></xsl:stylesheet>";
/// let options = StaticOptions::new().with_base_uri("file:///styles/main.xsl");
/// let error = Stylesheet::compile_str_with(xsl, options).expect_err("no such instruction");
/// let location = error.location().expect("the error is in the text");
/// assert_eq!(location.system_id(), Some("file:///styles/main.xsl"));
/// assert_eq!(location.line(), Some(2));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    system_id: Option<Arc<str>>,
    position: Option<SourcePosition>,
}

impl Location {
    /// The location with these parts, or `None` when there are none.
    pub(crate) fn new(
        system_id: Option<Arc<str>>,
        position: Option<SourcePosition>,
    ) -> Option<Self> {
        (system_id.is_some() || position.is_some()).then_some(Self {
            system_id,
            position,
        })
    }

    /// Where `node` is written, by what its tree recorded.
    pub(crate) fn of(node: &NodeRef) -> Option<Self> {
        Self::new(
            node.root().document_uri().map(Arc::from),
            node.source_position(),
        )
    }

    /// The URI of the module or the document.
    #[must_use]
    pub fn system_id(&self) -> Option<&str> {
        self.system_id.as_deref()
    }

    /// The line, counting from one.
    #[must_use]
    pub fn line(&self) -> Option<u32> {
        self.position.map(|position| position.line)
    }

    /// The character within the line, counting from one.
    #[must_use]
    pub fn column(&self) -> Option<u32> {
        self.position.map(|position| position.column)
    }

    /// The line and column together.
    #[must_use]
    pub const fn position(&self) -> Option<SourcePosition> {
        self.position
    }

    /// This location, in `system_id` unless it names a resource of its own.
    pub(crate) fn within(mut self, system_id: Option<&str>) -> Self {
        if self.system_id.is_none() {
            self.system_id = system_id.map(Arc::from);
        }
        self
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.system_id, self.position) {
            (Some(system_id), Some(at)) => write!(f, "{system_id}:{}:{}", at.line, at.column),
            (Some(system_id), None) => f.write_str(system_id),
            (None, Some(at)) => write!(f, "line {}, column {}", at.line, at.column),
            (None, None) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_location_is_displayed_as_far_as_it_is_known() {
        let at = Some(SourcePosition { line: 4, column: 5 });
        let shown = |system_id: Option<&str>, position| {
            Location::new(system_id.map(Arc::from), position).map(|location| location.to_string())
        };
        assert_eq!(shown(Some("a.xsl"), at).as_deref(), Some("a.xsl:4:5"));
        assert_eq!(shown(Some("a.xsl"), None).as_deref(), Some("a.xsl"));
        assert_eq!(shown(None, at).as_deref(), Some("line 4, column 5"));
        assert_eq!(shown(None, None), None);
    }
}
