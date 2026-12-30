//! [`Resolver`] — how a stylesheet reaches outside itself.
//!
//! `xsl:include`, `xsl:import`, `document()`, `fn:doc()` and `fn:unparsed-text()` all need
//! something the library cannot invent: the bytes behind a URI. A Pure-Rust library does not
//! read the filesystem or the network on its caller's behalf, so nothing is reachable until an
//! application installs a resolver.
//!
//! Two are supplied: [`MemoryResolver`], which serves documents an application registered by
//! URI, and [`FileResolver`], which an application can opt into to read from one directory.

use crate::error::XsltResult;
use oxixml_infoset::{
    ExternalEntity, ExternalEntityError, ExternalEntityResolver, NodeRef, ParseOptions, Tree,
    XdmNode,
};
use oxixml_xpath::{ResourceError, TextRetrievalError};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

mod file;

pub use file::FileResolver;

/// Supplies documents and text to a transformation.
///
/// # Examples
///
/// ```
/// use oxixml_xslt::{MemoryResolver, Resolver};
///
/// let resolver = MemoryResolver::new().with_document("urn:x", "<a/>");
/// assert!(resolver.document("urn:x").is_some());
/// assert!(resolver.document("urn:missing").is_none());
/// ```
pub trait Resolver: fmt::Debug + Send + Sync {
    /// The document `uri` names, already parsed.
    fn document(&self, uri: &str) -> Option<NodeRef>;

    /// The stylesheet module `uri` names. Defaults to [`Resolver::document`].
    fn stylesheet(&self, uri: &str) -> Option<NodeRef> {
        self.document(uri)
    }

    /// The text `uri` names, for `fn:unparsed-text`.
    fn unparsed_text(&self, uri: &str, encoding: Option<&str>) -> Option<String> {
        let _ = (uri, encoding);
        None
    }

    /// The same retrieval as [`Resolver::document`], but saying *why* it failed.
    ///
    /// The processor calls this method, and the reason ends up in the message of the error it
    /// raises. The default implementation delegates to [`Resolver::document`] and reports
    /// [`ResourceError::NotFound`], so a resolver written without it keeps working; one that can
    /// tell a missing document from one it refuses, or from one that is not well-formed,
    /// overrides it. `document` is then best written as `self.document_result(uri).ok()`.
    ///
    /// # Errors
    ///
    /// The reason there is no document.
    fn document_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        self.document(uri).ok_or(ResourceError::NotFound)
    }

    /// The same retrieval as [`Resolver::stylesheet`], but saying *why* it failed; `xsl:include`,
    /// `xsl:import` and `fn:transform` go through it.
    ///
    /// The default implementation delegates to [`Resolver::stylesheet`]. A resolver that
    /// overrides [`Resolver::document_result`] and serves modules the same way overrides this
    /// one too, to call it.
    ///
    /// # Errors
    ///
    /// The reason there is no module.
    fn stylesheet_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        self.stylesheet(uri).ok_or(ResourceError::NotFound)
    }

    /// The same retrieval as [`Resolver::unparsed_text`], but saying *why* it failed, which
    /// selects between `FOUT1170`, `FOUT1190` and `FOUT1200`
    /// ([F&O 3.1 §14.6.5](https://www.w3.org/TR/xpath-functions-31/#func-unparsed-text)).
    ///
    /// # Errors
    ///
    /// The reason there is no text.
    fn unparsed_text_result(
        &self,
        uri: &str,
        encoding: Option<&str>,
    ) -> Result<String, ResourceError> {
        self.unparsed_text(uri, encoding)
            .ok_or(ResourceError::NotFound)
    }

    /// The nodes `fn:collection(uri)` returns.
    fn collection(&self, uri: Option<&str>) -> Option<Vec<NodeRef>> {
        let _ = uri;
        None
    }

    /// The text of an external entity that a text refers to which the library parses itself, or
    /// of the external subset of its document type declaration. Such a text is the argument of
    /// `parse-xml()`, a stylesheet that `transform()` is given as `stylesheet-text`, and one
    /// given to [`Stylesheet::compile_str_with`](crate::Stylesheet::compile_str_with).
    ///
    /// Whoever wrote the text chooses the address, which may be data from anywhere. The default
    /// implementation declines everything. [`ExternalEntity::location`] is the address, resolved
    /// against the base URI of the text.
    ///
    /// `Ok(None)` declines. The external subset and a parameter entity are then left out, and a
    /// reference to a general entity is an error. A document or module that this resolver
    /// retrieves is parsed by the resolver, so its entities are not asked for here.
    ///
    /// # Errors
    ///
    /// The reason there is no text.
    fn external_entity(
        &self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ResourceError> {
        let _ = entity;
        Ok(None)
    }

    /// Resolves `href` against `base`, which the default implementation does with
    /// [`oxixml_iri`].
    fn resolve_uri(&self, href: &str, base: Option<&str>) -> String {
        resolve_uri(href, base)
    }
}

/// The external entities of a text, as the resolver of the host gives them.
pub(crate) struct EntitiesOfHost<'a>(pub(crate) &'a dyn Resolver);

impl ExternalEntityResolver for EntitiesOfHost<'_> {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        self.0
            .external_entity(entity)
            .map_err(|error| error.of_entity(entity.system_id))
    }
}

/// Resolves `href` against `base`, falling back to `href` when either is not a legal IRI.
#[must_use]
pub fn resolve_uri(href: &str, base: Option<&str>) -> String {
    let Some(base) = base else {
        return href.to_owned();
    };
    let Ok(base) = oxixml_iri::Iri::parse(base.to_owned()) else {
        return href.to_owned();
    };
    let Ok(reference) = oxixml_iri::IriRef::parse(href.to_owned()) else {
        return href.to_owned();
    };
    match base.resolve(&reference) {
        Ok(resolved) => resolved.into_inner(),
        Err(_) => href.to_owned(),
    }
}

/// A resolver serving documents an application registered up front.
#[derive(Debug, Default)]
pub struct MemoryResolver {
    documents: Mutex<HashMap<String, Result<Tree, ResourceError>>>,
    texts: Mutex<HashMap<String, String>>,
}

impl MemoryResolver {
    /// An empty resolver.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `xml` under `uri`.
    ///
    /// Text that is not well-formed XML is no document: retrieving it reports
    /// [`ResourceError::NotWellFormed`].
    #[must_use]
    pub fn with_document(self, uri: impl Into<String>, xml: &str) -> Self {
        let uri = uri.into();
        let options = ParseOptions::default()
            .document_uri(uri.clone())
            .record_source_positions(true);
        let parsed = Tree::parse_str_with(xml, options)
            .map_err(|error| ResourceError::not_well_formed(&*uri, &error));
        if let Ok(mut documents) = self.documents.lock() {
            documents.insert(uri, parsed);
        }
        self
    }

    /// Registers `text` under `uri`, for `fn:unparsed-text` and as the text of an external entity.
    #[must_use]
    pub fn with_text(self, uri: impl Into<String>, text: impl Into<String>) -> Self {
        if let Ok(mut texts) = self.texts.lock() {
            texts.insert(uri.into(), text.into());
        }
        self
    }

    /// Registers an already-parsed tree.
    pub fn insert_tree(&self, uri: impl Into<String>, tree: Tree) {
        if let Ok(mut documents) = self.documents.lock() {
            documents.insert(uri.into(), Ok(tree));
        }
    }
}

impl Resolver for MemoryResolver {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.document_result(uri).ok()
    }

    fn document_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        let documents = self.documents.lock().map_err(|_| ResourceError::NotFound)?;
        match documents.get(uri) {
            Some(Ok(tree)) => Ok(tree.root()),
            Some(Err(error)) => Err(error.clone()),
            None => Err(ResourceError::NotFound),
        }
    }

    fn stylesheet_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        self.document_result(uri)
    }

    fn unparsed_text(&self, uri: &str, _encoding: Option<&str>) -> Option<String> {
        let texts = self.texts.lock().ok()?;
        texts.get(uri).cloned()
    }

    fn external_entity(
        &self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ResourceError> {
        Ok(self.unparsed_text(&entity.location(), None))
    }
}

/// Applies the stylesheet's whitespace-stripping rules to every source document a
/// transformation loads, not only to the initial one.
///
/// [XSLT 3.0 §4.4](https://www.w3.org/TR/xslt-30/#preprocessing-source-docs) scopes
/// `xsl:strip-space` to "all documents in the input", which includes the trees `fn:doc`,
/// `fn:document` and `fn:collection` return. The stripped copy is cached per URI so that two
/// references to the same document keep node identity — `doc('x') is doc('x')` has to hold.
pub(crate) struct DocumentStripper {
    ir: Arc<crate::compile::StylesheetIr>,
    cache: Mutex<HashMap<String, NodeRef>>,
}

impl fmt::Debug for DocumentStripper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocumentStripper").finish_non_exhaustive()
    }
}

impl DocumentStripper {
    pub(crate) fn new(ir: Arc<crate::compile::StylesheetIr>) -> Self {
        Self {
            ir,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// The stripped counterpart of `node`, or `node` itself when the stylesheet strips
    /// nothing.
    ///
    /// # Errors
    ///
    /// Those of building the stripped tree.
    pub(crate) fn apply(&self, uri: &str, node: NodeRef) -> XsltResult<NodeRef> {
        if !self.ir.strips_any_space {
            return Ok(node);
        }
        if let Ok(cache) = self.cache.lock()
            && let Some(found) = cache.get(uri)
        {
            return Ok(found.clone());
        }
        let stripped = crate::run::strip_whitespace(&self.ir, &node.root())?.root();
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(uri.to_owned(), stripped.clone());
        }
        Ok(stripped)
    }
}

/// Adapts a [`Resolver`] to the XPath engine's document resolver.
#[derive(Debug)]
pub(crate) struct XPathResolver {
    pub(crate) inner: Arc<dyn Resolver>,
    pub(crate) base: Option<String>,
    pub(crate) stripper: Arc<DocumentStripper>,
}

impl XPathResolver {
    /// Retrieves what `reference` names, resolved against the base URI or, failing that, as it
    /// is written — a resolver may key its resources on either.
    fn retrieve<T>(
        &self,
        reference: &str,
        get: impl Fn(&dyn Resolver, &str) -> Result<T, ResourceError>,
    ) -> Result<(String, T), ResourceError> {
        let resolved = self.inner.resolve_uri(reference, self.base.as_deref());
        retrieve_either(&resolved, reference, |uri| get(&*self.inner, uri))
            .map(|found| (resolved, found))
    }
}

/// Retrieves `resolved`, or `written` when that fails and is another name.
///
/// When neither names anything, the reason that says more is reported: that `resolved` was not
/// found is no news when `written` was found and is not well-formed.
pub(crate) fn retrieve_either<T>(
    resolved: &str,
    written: &str,
    get: impl Fn(&str) -> Result<T, ResourceError>,
) -> Result<T, ResourceError> {
    match get(resolved) {
        Err(first) if resolved != written => get(written).map_err(|second| match first {
            ResourceError::NotFound => second,
            first => first,
        }),
        outcome => outcome,
    }
}

impl oxixml_xpath::DocumentResolver for XPathResolver {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.document_result(uri).ok()
    }

    fn document_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        let (resolved, found) =
            self.retrieve(uri, |resolver, uri| resolver.document_result(uri))?;
        self.stripper
            .apply(&resolved, found)
            .map_err(|error| ResourceError::refused(error.message()))
    }

    fn collection(&self, uri: Option<&str>) -> Option<Vec<NodeRef>> {
        self.inner.collection(uri)
    }

    fn unparsed_text(&self, uri: &str, encoding: Option<&str>) -> Option<String> {
        self.unparsed_text_result(uri, encoding).ok()
    }

    fn unparsed_text_result(
        &self,
        uri: &str,
        encoding: Option<&str>,
    ) -> Result<String, TextRetrievalError> {
        self.retrieve(uri, |resolver, uri| {
            resolver.unparsed_text_result(uri, encoding)
        })
        .map(|(_, text)| text)
        .map_err(|error| TextRetrievalError::from(&error))
    }

    fn external_entity(
        &self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ResourceError> {
        self.inner.external_entity(entity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_memory_resolver_serves_what_it_was_given() {
        let resolver = MemoryResolver::new()
            .with_document("urn:a", "<a/>")
            .with_text("urn:t", "hello");
        assert!(resolver.document("urn:a").is_some());
        assert_eq!(
            resolver.unparsed_text("urn:t", None).as_deref(),
            Some("hello")
        );
        assert!(resolver.document("urn:b").is_none());
    }

    #[test]
    fn relative_references_resolve_against_the_base() {
        assert_eq!(
            resolve_uri("b.xml", Some("http://example.com/a/c.xml")),
            "http://example.com/a/b.xml"
        );
        assert_eq!(resolve_uri("b.xml", None), "b.xml");
    }
}
