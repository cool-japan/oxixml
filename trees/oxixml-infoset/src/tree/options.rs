//! [`ParseOptions`]: what a caller can choose about the tree that a parse builds.

#[cfg(doc)]
use super::tree_impl::Tree;
use oxixml_qname::NamespacesVersion;

/// How deep the elements of a document may nest unless
/// [`ParseOptions::max_depth`] says otherwise.
pub const DEFAULT_MAX_DEPTH: usize = 10_000;

/// How [`Tree::parse_str_with`] should turn XML text into a tree.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::{ParseOptions, Tree, XdmNode};
///
/// // Boundary whitespace is significant by default…
/// let kept = Tree::parse_str("<a>\n  <b/>\n</a>")?;
/// assert_eq!(kept.document_element().expect("root").children().len(), 3);
///
/// // …unless it is stripped.
/// let stripped = Tree::parse_str_with(
///     "<a>\n  <b/>\n</a>",
///     ParseOptions::default().strip_boundary_whitespace(true),
/// )?;
/// assert_eq!(stripped.document_element().expect("root").children().len(), 1);
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    pub(super) document_uri: Option<String>,
    pub(super) strip_boundary_whitespace: bool,
    pub(super) namespaces_version: Option<NamespacesVersion>,
    pub(super) record_source_positions: bool,
    pub(super) read_external_subset: bool,
    pub(super) preserve_element_content_whitespace: bool,
    pub(super) max_depth: Option<usize>,
    pub(super) counted: bool,
}

impl ParseOptions {
    /// Sets the document URI, which becomes the tree's `document-uri` property and seeds the
    /// base URI of every node.
    #[must_use]
    pub fn document_uri(mut self, uri: impl Into<String>) -> Self {
        self.document_uri = Some(uri.into());
        self
    }

    /// Drops text nodes that consist entirely of white space and have no non-whitespace sibling
    /// text — the "strip boundary whitespace" behaviour of XSLT's `xsl:strip-space` and of
    /// XQuery's default boundary-space policy.
    #[must_use]
    pub const fn strip_boundary_whitespace(mut self, strip: bool) -> Self {
        self.strip_boundary_whitespace = strip;
        self
    }

    /// Selects the version of Namespaces in XML whose rules apply.
    ///
    /// Without a choice the document decides, since [Namespaces in XML
    /// 1.1](https://www.w3.org/TR/xml-names11/) is the edition for XML 1.1 documents: one
    /// that declares `version="1.1"` may undeclare a prefix with `xmlns:p=""`, and any other
    /// document may not.
    #[must_use]
    pub const fn namespaces_version(mut self, version: NamespacesVersion) -> Self {
        self.namespaces_version = Some(version);
        self
    }

    /// Has the tree count as the [memory](crate::memory) of the values of this thread, as
    /// [`TreeBuilder::counted`](crate::TreeBuilder::counted) does.
    ///
    /// Off by default, since the documents of a host are its own to limit. This is for a text
    /// that an expression has, the argument of `fn:parse-xml` for instance. Where the limit does
    /// not allow for the tree, the parse fails with
    /// [`ErrorCode::Xpdy0130`](crate::ErrorCode::Xpdy0130).
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::memory::MemoryLimit;
    /// use oxixml_infoset::{ErrorCode, ParseOptions, Tree};
    ///
    /// let _limit = MemoryLimit::declare(100_000);
    /// let text = format!("<a>{}</a>", "<b/>".repeat(10_000));
    /// assert!(Tree::parse_str(&text).is_ok());
    /// let error = Tree::parse_str_with(&text, ParseOptions::default().counted(true))
    ///     .expect_err("the nodes take more");
    /// assert_eq!(error.code(), ErrorCode::Xpdy0130);
    /// ```
    #[must_use]
    pub const fn counted(mut self, counted: bool) -> Self {
        self.counted = counted;
        self
    }

    /// Keeps the `(line, column)` each node began at, which
    /// [`XdmNode::source_position`](crate::XdmNode::source_position) then reports.
    ///
    /// Off by default: the data model has no such property, and a tree that is only queried has
    /// no use for one. Turn it on for a *source module* — a stylesheet or a query — whose
    /// diagnostics must name a place in the file the user wrote.
    ///
    /// Positions are recorded for element, text, comment and processing-instruction nodes.
    /// Attribute, namespace and document nodes have none: an attribute is written inside its
    /// element's start tag, which is where a diagnostic points anyway, and the other two have no
    /// markup of their own.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{ParseOptions, SourcePosition, Tree, XdmNode};
    ///
    /// let tree = Tree::parse_str_with(
    ///     "<a>\n  <b/>\n</a>",
    ///     ParseOptions::default().record_source_positions(true),
    /// )?;
    /// let a = tree.document_element().expect("a document element");
    /// assert_eq!(a.source_position(), Some(SourcePosition { line: 1, column: 1 }));
    ///
    /// // Nothing is recorded unless it was asked for.
    /// let plain = Tree::parse_str("<a>\n  <b/>\n</a>")?;
    /// assert_eq!(plain.document_element().expect("root").source_position(), None);
    /// # Ok::<(), oxixml_infoset::XdmError>(())
    /// ```
    #[must_use]
    pub const fn record_source_positions(mut self, record: bool) -> Self {
        self.record_source_positions = record;
        self
    }

    /// Retrieves and scans the *external subset* of the document type declaration, and the
    /// *external parameter entities* referenced in either subset, when parsing was given a
    /// resolver to retrieve them with.
    ///
    /// Off by default, and it has no effect at all unless the tree is built through
    /// [`Tree::parse_str_with_resolver`]: reading the external subset means reading whatever the
    /// `<!DOCTYPE … SYSTEM "…">` points at, and [XML 1.0
    /// §5.1](https://www.w3.org/TR/xml/#proc-types) explicitly allows a non-validating processor
    /// not to. Turning it on makes the entity, notation and attribute-default declarations written
    /// there count exactly as if they had been written in the internal subset — except that the
    /// internal subset is read first, so where both declare the same name the internal one binds
    /// ([XML 1.0 §2.8](https://www.w3.org/TR/xml/#sec-prolog-dtd)).
    ///
    /// The subset is requested from the resolver under the name
    /// [`EXTERNAL_SUBSET_NAME`](crate::EXTERNAL_SUBSET_NAME). A resolver that declines it —
    /// `Ok(None)` — leaves the document parsed as though the subset had not been read, which is
    /// the behaviour the specification permits; a resolver that *fails* rejects the document,
    /// because the caller asked for the subset and cannot be told it was skipped otherwise.
    ///
    /// An external parameter entity (`<!ENTITY % ext SYSTEM "entity.ent"> %ext;`) is requested
    /// under its name with a `%` before it, the first time it is referenced, and on the same
    /// terms. An *internal* parameter entity needs no retrieval and is expanded in every parse.
    ///
    /// A system identifier is relative to the entity it is declared in, which
    /// [`ExternalEntity::base_uri`](crate::ExternalEntity::base_uri) tells the resolver.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{
    ///     ExternalEntity, ExternalEntityError, ExternalEntityResolver, ParseOptions, Tree,
    ///     XdmNode,
    /// };
    ///
    /// struct Common;
    /// impl ExternalEntityResolver for Common {
    ///     fn resolve(
    ///         &mut self,
    ///         entity: &ExternalEntity<'_>,
    ///     ) -> Result<Option<String>, ExternalEntityError> {
    ///         Ok((entity.name == "%common").then(|| "<!ENTITY nbsp '&#160;'>".to_owned()))
    ///     }
    /// }
    ///
    /// let tree = Tree::parse_str_with_resolver(
    ///     r#"<!DOCTYPE r [<!ENTITY % common SYSTEM "common.ent"> %common;]><r>&nbsp;</r>"#,
    ///     ParseOptions::default().read_external_subset(true),
    ///     &mut Common,
    /// )?;
    /// assert_eq!(tree.document_element().expect("root").string_value(), "\u{a0}");
    /// # Ok::<(), oxixml_infoset::XdmError>(())
    /// ```
    #[must_use]
    pub const fn read_external_subset(mut self, read: bool) -> Self {
        self.read_external_subset = read;
        self
    }

    /// Keeps the white space that separates the children of an element the document type
    /// declaration gives an *element content* model.
    ///
    /// Off by default, because a [`Tree`] is an XDM instance rather than a raw infoset.
    /// [XML 1.0 §3.2.1](https://www.w3.org/TR/xml/#sec-element-content) gives an element type
    /// declared as `<!ELEMENT chapter (section*)>` element content — child elements "optionally
    /// separated by white space" — and [XML 1.0
    /// §2.10](https://www.w3.org/TR/xml/#sec-white-space) calls that separating white space
    /// *element content white space*. Constructing an XDM tree from an infoset discards it, which
    /// is why [XSLT 3.0 §4.4.2](https://www.w3.org/TR/xslt-30/#strip) records that
    /// "elements that are defined in a DTD or a Schema to contain element-only content will have
    /// whitespace text nodes stripped, regardless of the `xsl:strip-space` and
    /// `xsl:preserve-space` declarations in the stylesheet".
    ///
    /// Turning this on keeps those text nodes, which is what a consumer that wants the infoset
    /// the document literally wrote — a formatter, a round-tripping editor — needs. Nothing else
    /// changes: an element declared `EMPTY`, `ANY` or with a mixed model has no element content
    /// white space to begin with, and a document without a document type declaration, or one
    /// whose content models this parser cannot see, is unaffected either way.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{ParseOptions, Tree, XdmNode};
    ///
    /// let xml = "<!DOCTYPE a [<!ELEMENT a (b*)><!ELEMENT b EMPTY>]>\n<a>\n  <b/>\n</a>";
    ///
    /// // The layout white space between the children of `a` is element content white space.
    /// let tree = Tree::parse_str(xml)?;
    /// assert_eq!(tree.document_element().expect("root").children().len(), 1);
    ///
    /// // Unless the infoset is wanted verbatim.
    /// let verbatim = Tree::parse_str_with(
    ///     xml,
    ///     ParseOptions::default().preserve_element_content_whitespace(true),
    /// )?;
    /// assert_eq!(verbatim.document_element().expect("root").children().len(), 3);
    /// # Ok::<(), oxixml_infoset::XdmError>(())
    /// ```
    #[must_use]
    pub const fn preserve_element_content_whitespace(mut self, preserve: bool) -> Self {
        self.preserve_element_content_whitespace = preserve;
        self
    }

    /// Limits how deep the elements of the document may nest; without a choice
    /// [`DEFAULT_MAX_DEPTH`].
    ///
    /// A tree of any depth can be built and queried without a deep stack. The limit is for what is
    /// done with the tree elsewhere, and against documents that nest for no other purpose than to
    /// do harm: every document that people write stays below a few hundred levels. A document that
    /// nests deeper is refused while it is read.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::{ParseOptions, Tree};
    ///
    /// let options = ParseOptions::default().max_depth(2);
    /// assert!(Tree::parse_str_with("<a><b/></a>", options.clone()).is_ok());
    /// assert!(Tree::parse_str_with("<a><b><c/></b></a>", options).is_err());
    /// ```
    #[must_use]
    pub const fn max_depth(mut self, levels: usize) -> Self {
        self.max_depth = Some(levels);
        self
    }
}
