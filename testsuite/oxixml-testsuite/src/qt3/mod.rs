//! W3C **QT3** test suite (FOTS) runner, for both the XPath and XQuery engines.
//!
//! The two engines share one catalogue (`catalog.xml` plus one `test-set` file per `<test-set>`
//! entry) and almost the same `<environment>`/`<dependency>` vocabulary, so the catalogue
//! discovery, environment parsing and document resolution live here once; [`xpath_driver`] and
//! [`xquery_driver`] each add only what their engine's context type needs (a
//! [`oxixml_xpath::StaticContext`] vs. a [`oxixml_xquery::StaticQueryContext`], most of the
//! difference) and how a case's outcome converts to the [`crate::assertions`] checker's
//! normalized `Result<XpathValue, ErrorInfo>` shape.
//!
//! A case is *runnable* when every `<dependency>` it declares is decidable (a `spec` naming an
//! XPath/XQuery version, or a `feature` the engine implements) and its `<environment>` needs
//! nothing this driver cannot reproduce (no `<schema>`, no external module for XQuery). Anything
//! else — including every assertion kind [`crate::assertions::check`] does not implement, such
//! as `assert-xml` or `assert-serialization*` — is counted as skipped, never as a failure: this
//! runner's job is to measure what it *can* decide, honestly.
//!
//! # Document resolution
//!
//! `Documents` answers `fn:doc`/`fn:collection`/`fn:unparsed-text`/`fn:json-doc` for both
//! engines. Three things make it more than a lookup table:
//!
//! * a `<source uri="...">`/`<resource uri="...">` registers the document/text under *that*
//!   string too, not only under its `file` path — a case that reaches the resource through a
//!   `<param>`-bound URI (the common `fn:doc($uri)` shape) needs exactly this key to resolve;
//! * a URI nothing pre-registered (most often a relative path written directly into a query
//!   body, as the JSON Test Suite cases do throughout `misc-JsonTestSuite`) falls back to reading
//!   it from disk, relative to the test-set's own directory, rather than reporting it
//!   unconditionally unavailable; and
//! * every byte read — pre-registered or fallback — goes through real encoding detection
//!   ([`oxixml_encoding`]) instead of an infallible-looking `read_to_string` that actually just
//!   silently drops a UTF-16 or ISO-8859-1 fixture as unavailable. See `decode_resource` for
//!   the exact byte-order-mark/`$encoding`-argument/UTF-8-default priority this follows, chosen
//!   to match what the catalogue itself grades as acceptable.

pub(crate) mod budget;
pub mod xpath_driver;
pub mod xquery_driver;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use oxixml_encoding::{Encoding, detect_bom, sniff_xml_encoding};
use oxixml_fn::numeric::DecimalFormat;
use oxixml_infoset::{ExpandedName, NodeRef, ParseOptions, Tree, XdmNode};
use oxixml_xpath::{DocumentResolver, TextRetrievalError};

use crate::env;
use crate::report::SuiteReport;
use crate::xdm_util::{attribute, children_named, element_children, local_name};

/// Locates the `qt3tests` directory (or a `qt3*`-prefixed sibling) under
/// `OXIXML_XML_SUITES_DIR`.
#[must_use]
pub fn qt3_root() -> Option<PathBuf> {
    env::xml_suite_subdir("qt3tests", "catalog.xml")
}

/// A reason [`qt3_root`] returned `None`, for an unavailable [`SuiteReport`].
#[must_use]
pub fn unavailable_reason() -> String {
    match env::xml_suites_dir() {
        None => env::missing(env::XML_SUITES_DIR_VAR),
        Some(_) => env::not_found(env::XML_SUITES_DIR_VAR, "qt3tests*/catalog.xml"),
    }
}

/// Runs both the XPath and XQuery drivers over the whole catalogue, on a dedicated thread with a
/// large stack.
///
/// The catalogue includes cases built specifically to stress a recursive-descent implementation
/// — deeply parenthesized/nested expressions among them — so, like [`crate::xslt30::run`], this
/// runs on its own thread with a generous stack rather than the ambient one a test harness or the
/// `oxixml-conformance-report` binary happens to have.
#[must_use]
pub fn run() -> Vec<SuiteReport> {
    let Ok(handle) = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(run_both)
    else {
        let mut report = SuiteReport::new("qt3");
        report.record_skip("could not spawn the harness thread");
        return vec![report];
    };
    handle.join().unwrap_or_else(|_| {
        let mut xpath = SuiteReport::new("qt3-xpath");
        xpath.record_fail("harness", "the harness thread panicked");
        let mut xquery = SuiteReport::new("qt3-xquery");
        xquery.record_fail("harness", "the harness thread panicked");
        vec![xpath, xquery]
    })
}

fn run_both() -> Vec<SuiteReport> {
    vec![xpath_driver::run(), xquery_driver::run()]
}

/// Reads `bytes` as XML text, honouring a byte-order mark or an `encoding="..."` declaration in
/// the prologue (see [`oxixml_encoding::sniff_xml_encoding`]) rather than assuming UTF-8 — the
/// catalogue and several of its fixtures are plain UTF-8, but a handful of document fixtures
/// declare `encoding="ISO-8859-1"`, and a naive `read_to_string` would either mis-decode them or,
/// for a non-ASCII-compatible encoding, fail outright and be indistinguishable from a missing
/// file.
fn decode_xml_bytes(bytes: &[u8]) -> Option<String> {
    let sniffed = sniff_xml_encoding(bytes);
    let mut text = String::with_capacity(bytes.len());
    let mut decoder = sniffed.best_effort_encoding().new_decoder();
    let payload = bytes.get(sniffed.bom_len..)?;
    decoder.decode_to_string(payload, &mut text, true).ok()?;
    Some(text)
}

fn parse_file(path: &Path) -> Option<Tree> {
    let bytes = fs::read(path).ok()?;
    let text = decode_xml_bytes(&bytes)?;
    Tree::parse_str(&text).ok()
}

/// Parses a source document, giving it a document URI so `fn:document-uri`/`fn:base-uri` have
/// something to report.
fn parse_source(path: &Path) -> Option<Tree> {
    let bytes = fs::read(path).ok()?;
    let text = decode_xml_bytes(&bytes)?;
    let options = ParseOptions::default().document_uri(path.to_string_lossy().to_string());
    Tree::parse_str_with(&text, options).ok()
}

/// One `<source>` child of an `<environment>`.
#[derive(Debug, Clone, Default)]
pub struct Source {
    /// `"."` selects the context item; `"$name"` additionally binds a variable to the document's
    /// root; anything else (usually absent) contributes only to `fn:doc`/`fn:collection` lookups.
    pub role: String,
    /// The path to read from disk: relative to the test-set directory for a locally-defined
    /// environment, or already absolute for a catalogue-root shared one (see `absolutize`).
    pub file: String,
    /// The declared `uri` attribute, if any: the document is also registered under this exact
    /// string, which is what a `<param select="'that URI'">`-bound `fn:doc($param)` call looks it
    /// up by.
    pub uri: Option<String>,
}

/// One `<environment>`, whichever engine reads it.
#[derive(Default, Clone)]
pub struct Environment {
    /// Source documents, in declaration order.
    pub sources: Vec<Source>,
    /// `(prefix, uri)` namespace bindings in scope for the case's expression/query.
    pub namespaces: Vec<(String, String)>,
    /// `(name, select)` — `select` is evaluated as XPath once the case's static context exists.
    pub parameters: Vec<(String, String)>,
    /// Text resources by URI, for `fn:unparsed-text`/`fn:json-doc`: `(uri, file)`. The bytes are
    /// read raw and decoded on demand (see `decode_resource`), never eagerly as UTF-8, so a
    /// UTF-16 or ISO-8859-1 fixture is not silently treated as unavailable.
    pub resources: Vec<(String, String)>,
    /// Named collections: `(collection uri, member file paths)`; the empty string is the default
    /// collection (`fn:collection()`/`fn:collection(())`).
    pub collections: Vec<(String, Vec<String>)>,
    /// Decimal formats declared on this environment: `(name, properties)`, `None` naming the
    /// unnamed/default format `fn:format-number` uses when its own third argument is omitted.
    pub decimal_formats: Vec<(Option<ExpandedName>, DecimalFormat)>,
    /// The static base URI, from a `<static-base-uri>` child.
    pub base_uri: Option<String>,
    /// Whether a `<static-base-uri>` child spelled the catalogue's `#UNDEFINED` sentinel: not a
    /// literal URI, but a deliberate assertion that *no* base URI is available, so a relative
    /// `fn:doc`/`fn:unparsed-text`/`fn:json-doc` reference must fail to resolve rather than be
    /// read from the test-set directory (see `Documents`'s `allow_fallback`).
    pub explicit_no_base_uri: bool,
    /// A `<schema>` child means the case needs schema awareness, which neither engine has.
    pub needs_schema: bool,
}

fn read_environment(node: &NodeRef) -> Environment {
    let mut environment = Environment::default();
    for child in element_children(node) {
        match local_name(&child).as_str() {
            "source" => {
                let role = attribute(&child, "role").unwrap_or_default();
                if let Some(file) = attribute(&child, "file") {
                    let uri = attribute(&child, "uri");
                    environment.sources.push(Source { role, file, uri });
                }
            }
            "namespace" => {
                if let (Some(prefix), Some(uri)) =
                    (attribute(&child, "prefix"), attribute(&child, "uri"))
                {
                    environment.namespaces.push((prefix, uri));
                }
            }
            "param" => {
                if let (Some(name), Some(select)) =
                    (attribute(&child, "name"), attribute(&child, "select"))
                {
                    environment.parameters.push((name, select));
                }
            }
            "resource" => {
                if let (Some(file), Some(uri)) =
                    (attribute(&child, "file"), attribute(&child, "uri"))
                {
                    environment.resources.push((uri, file));
                }
            }
            "collection" => {
                let uri = attribute(&child, "uri").unwrap_or_default();
                let files: Vec<String> = children_named(&child, "source")
                    .filter_map(|source| attribute(&source, "file"))
                    .collect();
                if !files.is_empty() {
                    environment.collections.push((uri, files));
                }
            }
            "decimal-format" => {
                let name =
                    attribute(&child, "name").map(|lexical| resolve_local_qname(&lexical, &child));
                environment
                    .decimal_formats
                    .push((name, read_decimal_format(&child)));
            }
            "static-base-uri" => match attribute(&child, "uri") {
                // The catalogue's sentinel for "no base URI is available", not a literal one.
                Some(uri) if uri == "#UNDEFINED" => environment.explicit_no_base_uri = true,
                uri => environment.base_uri = uri,
            },
            "schema" => environment.needs_schema = true,
            _ => {}
        }
    }
    environment
}

/// Resolves a lexical `QName` — like the `name` on a `<decimal-format>` — against `node`'s own
/// in-scope namespaces.
///
/// Unlike `fn:resolve-QName`, an unprefixed name is always in *no* namespace: the catalogue
/// itself declares a default `xmlns` (`http://www.w3.org/2010/09/qt-fots-catalog`) that every
/// element in the document inherits, and letting that leak into an unprefixed decimal-format name
/// would silently namespace-qualify names the catalogue writes as plain (`name="ch"`,
/// `name="decimal1"`, …) — exactly the names `fn:format-number`'s third argument is written to
/// look up unqualified. A `name` attribute is treated the way XSLT/XQuery treat every
/// attribute-valued `QName` outside of an actual element/type name: no default namespace applies.
fn resolve_local_qname(lexical: &str, node: &NodeRef) -> ExpandedName {
    match lexical.split_once(':') {
        None => ExpandedName::new(None::<String>, lexical),
        Some((prefix, local)) => {
            let uri = node.namespaces().into_iter().find_map(|namespace| {
                let bound = namespace.node_name()?;
                (bound.local_name() == prefix).then(|| namespace.string_value())
            });
            ExpandedName::new(uri, local)
        }
    }
}

/// The single-character value of attribute `local` on `node`, if present — every
/// [`DecimalFormat`] property but `infinity`/`NaN` is exactly one Unicode scalar value.
fn char_attribute(node: &NodeRef, local: &str) -> Option<char> {
    attribute(node, local)?.chars().next()
}

/// Reads a `<decimal-format>` element's properties (F&O 3.1 §4.7.1) onto a fresh
/// [`DecimalFormat`], leaving every property this element does not mention at the specification
/// default.
fn read_decimal_format(node: &NodeRef) -> DecimalFormat {
    let mut format = DecimalFormat::default();
    if let Some(value) = char_attribute(node, "decimal-separator") {
        format = format.with_decimal_separator(value);
    }
    if let Some(value) = char_attribute(node, "grouping-separator") {
        format = format.with_grouping_separator(value);
    }
    if let Some(value) = char_attribute(node, "exponent-separator") {
        format = format.with_exponent_separator(value);
    }
    if let Some(value) = attribute(node, "infinity") {
        format = format.with_infinity(value);
    }
    if let Some(value) = char_attribute(node, "minus-sign") {
        format = format.with_minus_sign(value);
    }
    if let Some(value) = attribute(node, "NaN") {
        format = format.with_nan(value);
    }
    if let Some(value) = char_attribute(node, "percent") {
        format = format.with_percent(value);
    }
    if let Some(value) = char_attribute(node, "per-mille") {
        format = format.with_per_mille(value);
    }
    if let Some(value) = char_attribute(node, "zero-digit") {
        format = format.with_zero_digit(value);
    }
    if let Some(value) = char_attribute(node, "digit") {
        format = format.with_digit(value);
    }
    if let Some(value) = char_attribute(node, "pattern-separator") {
        format = format.with_pattern_separator(value);
    }
    format
}

/// Rewrites every file path a catalogue-*root*-level [`Environment`] captured to an absolute path
/// under `root`.
///
/// `catalog.xml` declares thirteen shared `<environment>`s at its own root, referenced by `ref`
/// from test-sets scattered all across the tree (`docs/works.xml`, relative to the *catalogue*
/// root, not to whichever test-set directory happens to reference it). Left relative, the same
/// `docs/works.xml` resolved against e.g. `prod/`'s own directory would look for
/// `prod/docs/works.xml`, which does not exist. Absolutizing immediately, once, when the shared
/// environment is first read, means [`resolve_environment`] can keep resolving every other
/// (test-set-local) source the same way it always has: `PathBuf::join` leaves an already-absolute
/// path alone, so no branch is needed at the point of use.
fn absolutize(environment: &mut Environment, root: &Path) {
    for source in &mut environment.sources {
        source.file = root.join(&source.file).to_string_lossy().into_owned();
    }
    for (_, file) in &mut environment.resources {
        *file = root.join(&file).to_string_lossy().into_owned();
    }
    for (_, files) in &mut environment.collections {
        for file in files {
            *file = root.join(&file).to_string_lossy().into_owned();
        }
    }
}

/// The catalogue's own root-level `<environment>` definitions — `catalog.xml`'s direct children
/// — shared by every test-set that references one by name without a local definition of its own.
/// See [`absolutize`] for why every file path is resolved immediately.
#[must_use]
pub(crate) fn shared_environments(
    catalog_root: &NodeRef,
    root: &Path,
) -> BTreeMap<String, Environment> {
    let mut environments = BTreeMap::new();
    for definition in children_named(catalog_root, "environment") {
        if let Some(name) = attribute(&definition, "name") {
            let mut environment = read_environment(&definition);
            absolutize(&mut environment, root);
            environments.insert(name, environment);
        }
    }
    environments
}

/// The documents a test-set's environment makes available to `fn:doc`/`fn:collection`, plus the
/// text resources `fn:unparsed-text`/`fn:json-doc` read — see the module documentation.
#[derive(Debug)]
pub(crate) struct Documents {
    by_uri: BTreeMap<String, NodeRef>,
    text_by_uri: BTreeMap<String, Vec<u8>>,
    /// Named collections (the empty string is the default collection): each member URI is also a
    /// key in `by_uri`.
    collections: BTreeMap<String, Vec<String>>,
    /// The test-set directory, consulted when a URI names a file nothing pre-registered — e.g. a
    /// JSON resource path written directly into a query body.
    directory: PathBuf,
    /// Whether an unregistered URI may fall back to a read from `directory` at all.
    ///
    /// `true` by default — most environments declare no `<static-base-uri>`, and the JSON Test
    /// Suite cluster (and others) rely on exactly this fallback to reach a resource named by a
    /// bare relative path written directly into the query body. It is `false` only when the
    /// environment's `<static-base-uri>` spells the catalogue's `#UNDEFINED` sentinel: a
    /// deliberate assertion that *no* base URI is available, so a relative reference must fail to
    /// resolve rather than be quietly rescued from disk (`fn-unparsed-text-023` and its siblings
    /// exist specifically to test that failure).
    allow_fallback: bool,
}

impl Default for Documents {
    fn default() -> Self {
        Self {
            by_uri: BTreeMap::new(),
            text_by_uri: BTreeMap::new(),
            collections: BTreeMap::new(),
            directory: PathBuf::new(),
            allow_fallback: true,
        }
    }
}

impl DocumentResolver for Documents {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        if let Some(node) = self.by_uri.get(uri) {
            return Some(node.clone());
        }
        if !self.allow_fallback {
            return None;
        }
        let bytes = fs::read(self.directory.join(uri)).ok()?;
        let text = decode_xml_bytes(&bytes)?;
        let options = ParseOptions::default().document_uri(uri.to_owned());
        let tree = Tree::parse_str_with(&text, options).ok()?;
        Some(tree.root())
    }

    fn collection(&self, uri: Option<&str>) -> Option<Vec<NodeRef>> {
        let key = uri.unwrap_or("");
        let members = self.collections.get(key)?;
        Some(
            members
                .iter()
                .filter_map(|member| self.by_uri.get(member).cloned())
                .collect(),
        )
    }

    fn unparsed_text(&self, uri: &str, encoding: Option<&str>) -> Option<String> {
        self.unparsed_text_result(uri, encoding).ok()
    }

    fn unparsed_text_result(
        &self,
        uri: &str,
        encoding: Option<&str>,
    ) -> Result<String, TextRetrievalError> {
        let bytes = match self.text_by_uri.get(uri) {
            Some(bytes) => bytes.clone(),
            None if self.allow_fallback => {
                fs::read(self.directory.join(uri)).map_err(|_| TextRetrievalError::Unretrievable)?
            }
            None => return Err(TextRetrievalError::Unretrievable),
        };
        decode_resource(&bytes, encoding)
    }
}

/// Decodes a retrieved resource's bytes to text, honouring — in priority order — a byte-order
/// mark, an explicit `$encoding` argument, and finally the XML/text default of UTF-8.
///
/// A byte-order mark is authoritative: F&O 3.1 §14.8 lets it override a requested `$encoding`,
/// and the QT3 catalogue exercises exactly that (`fn-unparsed-text-043`/`-044` retrieve a
/// `UTF-16LE`/`UTF-16BE`-with-BOM resource via the *one-argument* `fn:unparsed-text($href)`,
/// which supplies no `$encoding` at all — the BOM is the only signal there is).
///
/// When neither a byte-order mark nor an explicit encoding pins anything down and the UTF-8
/// default fails to decode, this is reported as [`TextRetrievalError::UnsupportedEncoding`]
/// (`FOUT1190`) rather than [`TextRetrievalError::InvalidOctets`] (`FOUT1200`): nothing
/// identified an encoding to fail *against*, so "no encoding could be determined" is the honest
/// reading. This exactly matches how the catalogue itself grades the case: `fn-unparsed-text-045`
/// retrieves an ISO-8859-1 resource with no declared encoding and accepts either the correctly
/// -guessed text or `FOUT1190` — never `FOUT1200`.
fn decode_resource(bytes: &[u8], encoding: Option<&str>) -> Result<String, TextRetrievalError> {
    let (target, skip, defaulted) = if let Some((encoding, len)) = detect_bom(bytes) {
        (encoding, len, false)
    } else if let Some(label) = encoding {
        let Some(encoding) = Encoding::for_label(label) else {
            return Err(TextRetrievalError::UnsupportedEncoding);
        };
        (encoding, 0, false)
    } else {
        (Encoding::Utf8, 0, true)
    };
    let Some(payload) = bytes.get(skip..) else {
        return Err(TextRetrievalError::Unretrievable);
    };
    let mut decoder = target.new_decoder();
    let mut text = String::with_capacity(payload.len());
    match decoder.decode_to_string(payload, &mut text, true) {
        Ok(_) => Ok(text),
        Err(_) if defaulted => Err(TextRetrievalError::UnsupportedEncoding),
        Err(_) => Err(TextRetrievalError::InvalidOctets),
    }
}

/// Everything [`resolve_environment`] assembles from an [`Environment`] that neither driver's own
/// static-context type changes: the document/collection resolver, the context item, the
/// `<source role="$name">` variable bindings, and the trees that must outlive the evaluation.
pub(crate) struct ResolvedEnvironment {
    pub(crate) documents: std::sync::Arc<Documents>,
    pub(crate) context_item: Option<NodeRef>,
    /// `(name, value)` bindings from every `<source role="$name">` — bound both as a declared
    /// variable name (by the caller, on the static context) and, here, as its dynamic value.
    pub(crate) source_variables: Vec<(String, NodeRef)>,
    pub(crate) trees: Vec<Tree>,
}

/// Resolves `environment`'s sources, resources and collections into a [`ResolvedEnvironment`],
/// relative to `directory` (a test-set's own directory, or ignored for a path [`absolutize`]
/// already made absolute). `None` when the environment needs schema awareness (neither engine
/// has any) or a declared source/collection member could not be read and parsed.
pub(crate) fn resolve_environment(
    environment: &Environment,
    directory: &Path,
) -> Option<ResolvedEnvironment> {
    if environment.needs_schema {
        return None;
    }

    let mut documents = Documents {
        directory: directory.to_path_buf(),
        allow_fallback: !environment.explicit_no_base_uri,
        ..Documents::default()
    };
    let mut trees = Vec::new();
    let mut context_item = None;
    let mut source_variables = Vec::new();

    for (uri, file) in &environment.resources {
        if let Ok(bytes) = fs::read(directory.join(file)) {
            documents.text_by_uri.insert(uri.clone(), bytes.clone());
            documents
                .text_by_uri
                .insert(directory.join(file).to_string_lossy().into_owned(), bytes);
        }
    }

    for source in &environment.sources {
        let tree = parse_source(&directory.join(&source.file))?;
        let root = tree.root();
        if source.role == "." {
            context_item = Some(root.clone());
        } else if let Some(name) = source.role.strip_prefix('$') {
            source_variables.push((name.to_owned(), root.clone()));
        }
        documents.by_uri.insert(source.file.clone(), root.clone());
        documents.by_uri.insert(
            directory.join(&source.file).to_string_lossy().into_owned(),
            root.clone(),
        );
        if let Some(uri) = &source.uri {
            documents.by_uri.insert(uri.clone(), root.clone());
        }
        trees.push(tree);
    }

    for (collection_uri, files) in &environment.collections {
        let mut member_uris = Vec::with_capacity(files.len());
        for file in files {
            let tree = parse_source(&directory.join(file))?;
            let key = directory.join(file).to_string_lossy().into_owned();
            documents.by_uri.insert(key.clone(), tree.root());
            member_uris.push(key);
            trees.push(tree);
        }
        documents
            .collections
            .insert(collection_uri.clone(), member_uris);
    }

    Some(ResolvedEnvironment {
        documents: std::sync::Arc::new(documents),
        context_item,
        source_variables,
        trees,
    })
}

/// Whether every dependency declared on `node` is one this driver can decide, given the family
/// of specification versions it accepts (`"XP"` for XPath, `"XQ"` for XQuery — the catalogue
/// spells its `spec` tokens `XP20`, `XP30`, `XQ10`, `XQ31`, …) and the feature names it
/// implements.
fn dependencies_supported(node: &NodeRef, spec_prefix: &str, supported_features: &[&str]) -> bool {
    for dependency in children_named(node, "dependency") {
        let kind = attribute(&dependency, "type").unwrap_or_default();
        let value = attribute(&dependency, "value").unwrap_or_default();
        let satisfied =
            attribute(&dependency, "satisfied").is_none_or(|text| text.trim() != "false");
        if kind != "spec" && kind != "feature" {
            return false; // an undecidable dependency kind (e.g. `xsd-version`, `unicode-version`)
        }
        let holds = if kind == "spec" {
            value
                .split_whitespace()
                .any(|token| token.starts_with(spec_prefix))
        } else {
            supported_features.contains(&value.as_str())
        };
        if holds != satisfied {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_environment_collects_every_child_kind() {
        let tree = Tree::parse_str(
            r#"<environment name="e">
                <source role="." file="in.xml" uri="urn:in"/>
                <namespace prefix="a" uri="urn:a"/>
                <param name="p" select="1"/>
                <resource file="r.txt" uri="urn:r"/>
                <static-base-uri uri="urn:base"/>
            </environment>"#,
        )
        .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        let environment = read_environment(&root);
        assert_eq!(environment.sources.len(), 1);
        assert_eq!(environment.sources[0].role, ".");
        assert_eq!(environment.sources[0].file, "in.xml");
        assert_eq!(environment.sources[0].uri.as_deref(), Some("urn:in"));
        assert_eq!(
            environment.namespaces,
            vec![("a".to_owned(), "urn:a".to_owned())]
        );
        assert_eq!(
            environment.parameters,
            vec![("p".to_owned(), "1".to_owned())]
        );
        assert_eq!(
            environment.resources,
            vec![("urn:r".to_owned(), "r.txt".to_owned())]
        );
        assert_eq!(environment.base_uri.as_deref(), Some("urn:base"));
        assert!(!environment.needs_schema);
    }

    #[test]
    fn a_schema_child_marks_the_environment_as_needing_schema_awareness() {
        let tree = Tree::parse_str(r#"<environment><schema/></environment>"#)
            .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        assert!(read_environment(&root).needs_schema);
    }

    #[test]
    fn dependencies_supported_matches_a_spec_prefix() {
        let tree = Tree::parse_str(
            r#"<test-case><dependency type="spec" value="XP31 XQ31"/></test-case>"#,
        )
        .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        assert!(dependencies_supported(&root, "XP", &[]));
        assert!(dependencies_supported(&root, "XQ", &[]));
        assert!(!dependencies_supported(&root, "ZZ", &[]));
    }

    #[test]
    fn dependencies_supported_honours_satisfied_false() {
        let tree = Tree::parse_str(r#"<test-case><dependency type="feature" value="schemaImport" satisfied="false"/></test-case>"#).expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        // `schemaImport` is unsupported (empty feature list) but the case wants it *unsatisfied*.
        assert!(dependencies_supported(&root, "XP", &[]));
    }

    #[test]
    fn dependencies_supported_rejects_an_undecidable_kind() {
        let tree = Tree::parse_str(
            r#"<test-case><dependency type="unicode-version" value="6.0"/></test-case>"#,
        )
        .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        assert!(!dependencies_supported(&root, "XP", &[]));
    }

    #[test]
    fn a_source_uri_registers_the_document_under_that_key_too() {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-source-uri-{}-{}",
            std::process::id(),
            line!()
        ));
        fs::create_dir_all(&directory).expect("scratch directory");
        fs::write(directory.join("in.xml"), "<a/>").expect("fixture file");
        let mut environment = Environment::default();
        environment.sources.push(Source {
            role: ".".to_owned(),
            file: "in.xml".to_owned(),
            uri: Some("urn:example:doc".to_owned()),
        });
        let resolved =
            resolve_environment(&environment, &directory).expect("no schema, a readable source");
        assert!(resolved.documents.document("urn:example:doc").is_some());
        assert!(resolved.documents.document("in.xml").is_some());
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn a_dollar_role_becomes_a_source_variable() {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-role-var-{}-{}",
            std::process::id(),
            line!()
        ));
        fs::create_dir_all(&directory).expect("scratch directory");
        fs::write(directory.join("in.xml"), "<a/>").expect("fixture file");
        let mut environment = Environment::default();
        environment.sources.push(Source {
            role: "$doc".to_owned(),
            file: "in.xml".to_owned(),
            uri: None,
        });
        let resolved =
            resolve_environment(&environment, &directory).expect("no schema, a readable source");
        assert!(resolved.context_item.is_none(), "no `.` role was declared");
        assert_eq!(resolved.source_variables.len(), 1);
        assert_eq!(resolved.source_variables[0].0, "doc");
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn collection_returns_none_when_nothing_is_registered() {
        let environment = Environment::default();
        let resolved = resolve_environment(&environment, Path::new("."))
            .expect("the empty environment always reproduces");
        assert!(resolved.documents.collection(None).is_none());
        assert!(resolved.documents.collection(Some("urn:x")).is_none());
    }

    #[test]
    fn a_named_collection_resolves_its_declared_members() {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-collection-{}-{}",
            std::process::id(),
            line!()
        ));
        fs::create_dir_all(&directory).expect("scratch directory");
        fs::write(directory.join("a.xml"), "<a/>").expect("fixture file");
        fs::write(directory.join("b.xml"), "<b/>").expect("fixture file");
        let mut environment = Environment::default();
        environment
            .collections
            .push((String::new(), vec!["a.xml".to_owned(), "b.xml".to_owned()]));
        let resolved =
            resolve_environment(&environment, &directory).expect("no schema, readable members");
        let members = resolved
            .documents
            .collection(None)
            .expect("the default collection was declared");
        assert_eq!(members.len(), 2);
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn decode_resource_prefers_a_byte_order_mark_over_the_requested_encoding() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("hi".as_bytes());
        // Requesting iso-8859-1 must lose to the UTF-8 BOM actually present.
        let text = decode_resource(&bytes, Some("iso-8859-1")).expect("valid UTF-8 past the BOM");
        assert_eq!(text, "hi");
    }

    #[test]
    fn decode_resource_defaults_to_utf8_and_reports_fout1190_not_fout1200() {
        // A lone high byte: invalid UTF-8, no BOM, no requested encoding.
        let bytes = [0xE9];
        let error = decode_resource(&bytes, None).expect_err("not valid UTF-8");
        assert_eq!(error, TextRetrievalError::UnsupportedEncoding);
    }

    #[test]
    fn decode_resource_reports_invalid_octets_against_an_explicit_encoding() {
        // 0xFF is not a valid US-ASCII byte.
        let bytes = [0xFF];
        let error = decode_resource(&bytes, Some("us-ascii")).expect_err("not valid US-ASCII");
        assert_eq!(error, TextRetrievalError::InvalidOctets);
    }

    #[test]
    fn decode_resource_rejects_an_unrecognized_explicit_encoding() {
        let error =
            decode_resource(b"hi", Some("utf-32")).expect_err("this crate has no UTF-32 decoder");
        assert_eq!(error, TextRetrievalError::UnsupportedEncoding);
    }

    #[test]
    fn the_undefined_sentinel_is_not_treated_as_a_literal_base_uri() {
        let tree =
            Tree::parse_str(r##"<environment><static-base-uri uri="#UNDEFINED"/></environment>"##)
                .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        let environment = read_environment(&root);
        assert_eq!(environment.base_uri, None);
        assert!(environment.explicit_no_base_uri);
    }

    #[test]
    fn an_explicit_undefined_base_uri_disables_the_filesystem_fallback() {
        // Regression: `fn-unparsed-text-023` and its siblings declare
        // `<static-base-uri uri="#UNDEFINED"/>` specifically to assert that a relative reference
        // is *unresolvable* — a resource that happens to exist on disk at that relative path
        // must not be quietly read anyway.
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-undefined-base-uri-{}-{}",
            std::process::id(),
            line!()
        ));
        fs::create_dir_all(&directory).expect("scratch directory");
        fs::write(directory.join("present.xml"), "<a/>").expect("fixture file");
        fs::write(directory.join("present.txt"), "hello").expect("fixture file");
        let environment = Environment {
            explicit_no_base_uri: true,
            ..Environment::default()
        };
        let resolved = resolve_environment(&environment, &directory).expect("reproduces");
        assert!(
            resolved.documents.document("present.xml").is_none(),
            "the fallback must be disabled, even though the file genuinely exists"
        );
        assert_eq!(
            resolved
                .documents
                .unparsed_text_result("present.txt", None)
                .expect_err("the fallback must be disabled"),
            TextRetrievalError::Unretrievable
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn document_falls_back_to_reading_the_test_set_directory() {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-doc-fallback-{}-{}",
            std::process::id(),
            line!()
        ));
        fs::create_dir_all(&directory).expect("scratch directory");
        fs::write(directory.join("unregistered.xml"), "<a/>").expect("fixture file");
        let environment = Environment::default();
        let resolved = resolve_environment(&environment, &directory).expect("reproduces");
        assert!(resolved.documents.document("unregistered.xml").is_some());
        assert!(resolved.documents.document("nope.xml").is_none());
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn unparsed_text_falls_back_to_reading_the_test_set_directory() {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-text-fallback-{}-{}",
            std::process::id(),
            line!()
        ));
        fs::create_dir_all(&directory).expect("scratch directory");
        fs::write(directory.join("data.json"), "[1,2,3]").expect("fixture file");
        let environment = Environment::default();
        let resolved = resolve_environment(&environment, &directory).expect("reproduces");
        assert_eq!(
            resolved
                .documents
                .unparsed_text_result("data.json", None)
                .expect("readable"),
            "[1,2,3]"
        );
        assert_eq!(
            resolved
                .documents
                .unparsed_text_result("missing.json", None)
                .expect_err("not on disk"),
            TextRetrievalError::Unretrievable
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn resolve_local_qname_leaves_an_unprefixed_name_in_no_namespace_even_under_a_default_xmlns() {
        let tree = Tree::parse_str(r#"<decimal-format xmlns="urn:default" name="plain"/>"#)
            .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        let resolved = resolve_local_qname("plain", &root);
        assert_eq!(resolved.namespace(), None);
        assert_eq!(resolved.local_name(), "plain");
    }

    #[test]
    fn resolve_local_qname_resolves_a_prefix_declared_on_the_element_itself() {
        let tree = Tree::parse_str(r#"<decimal-format xmlns:foo="urn:foo" name="foo:x"/>"#)
            .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        let resolved = resolve_local_qname("foo:x", &root);
        assert_eq!(resolved.namespace(), Some("urn:foo"));
        assert_eq!(resolved.local_name(), "x");
    }

    #[test]
    fn read_decimal_format_reads_every_property() {
        let tree = Tree::parse_str(
            r##"<decimal-format decimal-separator="|" grouping-separator="_"
                                infinity="oo" minus-sign="~" NaN="nan"
                                percent="c" per-mille="m" zero-digit="0"
                                digit="#" pattern-separator=";" exponent-separator="E"/>"##,
        )
        .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        let format = read_decimal_format(&root);
        assert_eq!(format.decimal_separator(), '|');
        assert_eq!(format.grouping_separator(), '_');
        assert_eq!(format.infinity(), "oo");
        assert_eq!(format.minus_sign(), '~');
        assert_eq!(format.nan(), "nan");
        assert_eq!(format.exponent_separator(), 'E');
    }

    #[test]
    fn absolutize_rewrites_source_and_resource_and_collection_paths() {
        let mut environment = Environment::default();
        environment.sources.push(Source {
            role: ".".to_owned(),
            file: "docs/a.xml".to_owned(),
            uri: None,
        });
        environment
            .resources
            .push(("urn:r".to_owned(), "docs/r.txt".to_owned()));
        environment
            .collections
            .push((String::new(), vec!["docs/c.xml".to_owned()]));
        absolutize(&mut environment, Path::new("/root"));
        assert_eq!(environment.sources[0].file, "/root/docs/a.xml");
        assert_eq!(environment.resources[0].1, "/root/docs/r.txt");
        assert_eq!(environment.collections[0].1[0], "/root/docs/c.xml");
    }

    #[test]
    fn shared_environments_reads_every_catalog_root_environment() {
        let tree = Tree::parse_str(
            r#"<catalog>
                <environment name="empty"/>
                <environment name="one"><source role="." file="a.xml"/></environment>
            </catalog>"#,
        )
        .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        let shared = shared_environments(&root, Path::new("/root"));
        assert_eq!(shared.len(), 2);
        assert_eq!(shared["one"].sources[0].file, "/root/a.xml");
    }
}
