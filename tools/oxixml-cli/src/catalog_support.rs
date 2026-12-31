//! Wires `--catalog` (OASIS XML Catalog resolution, via [`oxixml_catalog`]) into the handful of
//! places this workspace lets an application plug in its own resource retrieval: XInclude's
//! [`ResourceLoader`](oxixml_xinclude::ResourceLoader), RELAX NG's
//! [`SchemaResolver`](oxixml_relaxng::SchemaResolver), XML Schema's
//! [`SchemaResolver`](oxixml_schema::SchemaResolver), XSLT's
//! [`Resolver`](oxixml_xslt::Resolver), and the
//! [`DocumentResolver`](oxixml_xpath::DocumentResolver) of a Schematron schema.
//!
//! Every adapter here follows the same shape: consult the catalog (if one was loaded) for a
//! rewritten URI, then read *that* — or, when there is no catalog or no matching entry, the
//! original URI or path — from the local filesystem. None of this crate's dependencies perform
//! network access, so a `http:`/`https:` catalog entry can be *matched* but not *fetched*; only
//! `file:` URIs and plain paths ever actually resolve to bytes.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use oxixml_catalog::{Catalog, CatalogLoader, UnusableCatalog};
use oxixml_xpath::ResourceError;

use crate::global;
use crate::io_util;
use crate::report::Warnings;
use crate::result_documents::FilesRead;

/// The catalog that `--catalog` names, and what it leads to: the files of its `nextCatalog` and
/// `delegate*` entries are read, and one that cannot be used is a warning.
#[derive(Debug, Clone)]
pub struct Catalogs {
    root: Catalog,
    warnings: Warnings,
    files: FilesRead,
}

impl Catalogs {
    /// Where the catalogs say that `uri` is.
    pub fn resolve_uri(&self, uri: &str) -> Option<String> {
        self.root.resolve_uri_with(uri, Some(self))
    }

    /// Where the catalogs say that an external entity is.
    pub fn resolve_entity(&self, public_id: Option<&str>, system_id: &str) -> Option<String> {
        match public_id {
            Some(public_id) => {
                self.root
                    .resolve_public_with(public_id, Some(system_id), Some(self))
            }
            None => self.root.resolve_system_with(system_id, Some(self)),
        }
    }
}

impl CatalogLoader for Catalogs {
    fn load(&self, uri: &str) -> Option<String> {
        let read = match uri.split_once(':') {
            Some((scheme, _)) if scheme.eq_ignore_ascii_case("file") => {
                let path = uri_to_path(uri, Path::new("."));
                self.files.add(&path);
                fs::read(path)
                    .and_then(io_util::xml_text)
                    .map_err(|error| error.to_string())
            }
            _ => Err("only `file:` URIs are read".to_owned()),
        };
        read.inspect_err(|error| {
            self.warnings
                .add(format!("the catalog `{uri}` cannot be read: {error}"));
        })
        .ok()
    }

    fn unusable(&self, uri: &str, reason: &UnusableCatalog) {
        // `load` has said more about one that is not there.
        if !matches!(reason, UnusableCatalog::Unavailable) {
            self.warnings
                .add(format!("the catalog `{uri}` is not used: {reason}"));
        }
    }
}

/// Reads and parses the OASIS XML Catalog document at `path`.
///
/// # Errors
///
/// A human-readable message when the file cannot be read or is not a well-formed catalog
/// document.
pub fn load(
    path: &str,
    globals: &global::Options,
    stdin: &mut dyn Read,
) -> Result<Catalogs, String> {
    let text = io_util::read_xml_text(path, stdin)
        .map_err(|error| format!("cannot read catalog `{path}`: {error}"))?;
    let base = io_util::file_base_uri(path).unwrap_or_else(|| "file:///catalog.xml".to_owned());
    let root = Catalog::parse(&text, &base)
        .map_err(|error| format!("invalid catalog `{path}`: {error}"))?;
    Ok(Catalogs {
        root,
        warnings: globals.warnings.clone(),
        files: globals.files.clone(),
    })
}

/// Undoes the percent-encoding a `file:` URI applies to a path.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Turns a `file:` URI or a plain (possibly relative) path into a filesystem path, joining a
/// relative one against `base_dir`.
///
/// It has to be the file that the loader of `oxixml-xslt` reads for the same URI: the case of the
/// scheme does not matter, `localhost` is this machine, and on Windows a drive comes after a slash
/// (RFC 8089, Appendix E.2).
pub fn uri_to_path(uri: &str, base_dir: &Path) -> PathBuf {
    let path = match uri.split_once(':') {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("file") => {
            match rest.strip_prefix("//") {
                None => rest,
                Some(after) => match after.split_at(after.find('/').unwrap_or(0)) {
                    (host, path) if host.eq_ignore_ascii_case("localhost") => path,
                    _ => after,
                },
            }
        }
        _ => uri,
    };
    let path = path.split(['#', '?']).next().unwrap_or(path);
    let decoded = percent_decode(path);
    let decoded = match decoded.strip_prefix('/') {
        Some(rest) if cfg!(windows) && rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => &decoded,
    };
    // An absolute path takes the place of the directory.
    base_dir.join(decoded)
}

/// Reads the bytes `uri` names: rewritten through `catalog` first when one is given and it knows
/// `uri`, otherwise `uri` itself, resolved as a `file:` URI or a path relative to `base_dir`.
///
/// # Errors
///
/// Any [`io::Error`] the underlying read raises.
fn read_via_catalog(
    catalog: Option<&Catalogs>,
    uri: &str,
    base_dir: &Path,
) -> io::Result<(PathBuf, Vec<u8>)> {
    let rewritten = catalog.and_then(|catalog| catalog.resolve_uri(uri));
    let target = rewritten.as_deref().unwrap_or(uri);
    let path = uri_to_path(target, base_dir);
    let bytes = fs::read(&path)?;
    Ok((path, bytes))
}

/// An [`oxixml_xinclude::ResourceLoader`] that reads `file:` URIs (and plain paths) from the
/// local filesystem, first offering each one to an optional catalog for rewriting.
#[derive(Debug, Clone, Default)]
pub struct XIncludeLoader {
    catalog: Option<Catalogs>,
    files: FilesRead,
}

impl XIncludeLoader {
    /// Builds a loader, with or without a catalog.
    #[must_use]
    pub fn new(catalog: Option<Catalogs>) -> Self {
        Self {
            catalog,
            files: FilesRead::default(),
        }
    }

    /// Adds what is read to `files`.
    #[must_use]
    pub fn with_files(mut self, files: FilesRead) -> Self {
        self.files = files;
        self
    }
}

impl oxixml_xinclude::ResourceLoader for XIncludeLoader {
    fn load(
        &self,
        iri: &str,
        _accept: Option<&str>,
        _accept_language: Option<&str>,
    ) -> Result<Vec<u8>, oxixml_xinclude::LoadError> {
        read_via_catalog(self.catalog.as_ref(), iri, Path::new("."))
            .map(|(path, bytes)| {
                self.files.add(&path);
                bytes
            })
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => oxixml_xinclude::LoadError::NotFound,
                io::ErrorKind::PermissionDenied => oxixml_xinclude::LoadError::PermissionDenied,
                _ => oxixml_xinclude::LoadError::Other(error.to_string()),
            })
    }
}

/// An [`oxixml_relaxng::SchemaResolver`] for `include`/`externalRef`, catalog-aware.
#[derive(Debug, Clone, Default)]
pub struct RelaxNgCatalogResolver {
    catalog: Option<Catalogs>,
}

impl RelaxNgCatalogResolver {
    /// Builds a resolver, with or without a catalog.
    #[must_use]
    pub const fn new(catalog: Option<Catalogs>) -> Self {
        Self { catalog }
    }
}

impl oxixml_relaxng::SchemaResolver for RelaxNgCatalogResolver {
    fn resolve(&self, uri: &str) -> Result<String, oxixml_relaxng::ResolveError> {
        let (path, bytes) =
            read_via_catalog(self.catalog.as_ref(), uri, Path::new(".")).map_err(|error| {
                oxixml_relaxng::ResolveError::new(format!("cannot read `{uri}`: {error}"))
            })?;
        io_util::xml_text(bytes).map_err(|error| {
            oxixml_relaxng::ResolveError::new(format!("cannot read `{}`: {error}", path.display()))
        })
    }
}

/// An [`oxixml_schema::SchemaResolver`] for `xs:include`/`xs:import`/`xs:redefine`, catalog-aware
/// and falling back to [`oxixml_schema::FileSystemResolver`] when the catalog has nothing to say.
#[derive(Debug)]
pub struct SchemaCatalogResolver {
    catalog: Option<Catalogs>,
    fallback: oxixml_schema::FileSystemResolver,
}

impl SchemaCatalogResolver {
    /// Builds a resolver, with or without a catalog.
    #[must_use]
    pub fn new(catalog: Option<Catalogs>) -> Self {
        Self {
            catalog,
            fallback: oxixml_schema::FileSystemResolver::new(),
        }
    }
}

impl oxixml_schema::SchemaResolver for SchemaCatalogResolver {
    fn resolve(
        &mut self,
        location: &str,
        base: Option<&str>,
    ) -> Result<Option<oxixml_schema::ResolvedSchema>, oxixml_schema::SchemaError> {
        if let Some(catalog) = &self.catalog
            && let Some(rewritten) = catalog.resolve_uri(location)
        {
            let path = uri_to_path(&rewritten, Path::new("."));
            if let Ok(bytes) = fs::read(&path) {
                let text = io_util::xml_text(bytes).map_err(|error| {
                    oxixml_schema::SchemaError::new(
                        "src-include",
                        format!("cannot read `{}`: {error}", path.display()),
                    )
                })?;
                return Ok(Some(oxixml_schema::ResolvedSchema {
                    uri: path.to_string_lossy().into_owned(),
                    text,
                }));
            }
        }
        self.fallback.resolve(location, base)
    }
}

/// An [`oxixml_xslt::Resolver`] for `xsl:include`/`xsl:import`/`document()`, catalog-aware and
/// falling back to [`oxixml_xslt::FileResolver`] when the catalog has nothing to say.
#[derive(Debug)]
pub struct XsltCatalogResolver {
    catalog: Option<Catalogs>,
    fallback: oxixml_xslt::FileResolver,
    directory: PathBuf,
    files: FilesRead,
}

impl XsltCatalogResolver {
    /// Builds a resolver rooted at `directory`, with or without a catalog.
    ///
    /// The files it serves are not confined to `directory`: the command runs with the authority
    /// of whoever typed it, and a stylesheet in `styles/fo` includes `../common/names.xsl`.
    #[must_use]
    pub fn new(catalog: Option<Catalogs>, directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        Self {
            catalog,
            fallback: oxixml_xslt::FileResolver::unconfined(directory.clone()),
            directory,
            files: FilesRead::default(),
        }
    }

    /// Adds what is read to `files`.
    #[must_use]
    pub fn with_files(mut self, files: FilesRead) -> Self {
        self.files = files;
        self
    }

    /// Retrieves what the catalog gives for `uri`, or `uri` itself when it gives nothing or
    /// names a file that is not there.
    fn retrieve<T>(
        &self,
        uri: &str,
        get: impl Fn(&str) -> Result<T, ResourceError>,
    ) -> Result<T, ResourceError> {
        let get = |uri: &str| {
            let outcome = get(uri);
            if outcome.is_ok() {
                self.files.add(&uri_to_path(uri, &self.directory));
            }
            outcome
        };
        let given = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.resolve_uri(uri));
        let Some(given) = given else {
            return get(uri);
        };
        match get(&given) {
            Err(ResourceError::NotFound) => get(uri).map_err(|_| ResourceError::Unreadable {
                message: format!("the catalog gives `{given}` for it, which was not found"),
            }),
            Err(ResourceError::Refused { reason }) => {
                get(uri).map_err(|_| ResourceError::Refused {
                    reason: format!("the catalog gives `{given}` for it, and {reason}"),
                })
            }
            outcome => outcome,
        }
    }
}

impl oxixml_xslt::Resolver for XsltCatalogResolver {
    fn document(&self, uri: &str) -> Option<oxixml_infoset::NodeRef> {
        self.document_result(uri).ok()
    }

    fn unparsed_text(&self, uri: &str, encoding: Option<&str>) -> Option<String> {
        self.unparsed_text_result(uri, encoding).ok()
    }

    fn document_result(&self, uri: &str) -> Result<oxixml_infoset::NodeRef, ResourceError> {
        self.retrieve(uri, |uri| self.fallback.document_result(uri))
    }

    fn stylesheet_result(&self, uri: &str) -> Result<oxixml_infoset::NodeRef, ResourceError> {
        self.retrieve(uri, |uri| self.fallback.stylesheet_result(uri))
    }

    fn unparsed_text_result(
        &self,
        uri: &str,
        encoding: Option<&str>,
    ) -> Result<String, ResourceError> {
        self.retrieve(uri, |uri| self.fallback.unparsed_text_result(uri, encoding))
    }
}

/// An [`oxixml_xpath::DocumentResolver`] for the documents a Schematron schema asks for, in the
/// `documents` attribute of a pattern or with `doc()`: catalog-aware, and read from files as
/// [`XsltCatalogResolver`] reads them, each once.
#[derive(Debug)]
pub struct SchematronDocuments(XsltCatalogResolver);

impl SchematronDocuments {
    /// Builds a resolver, with or without a catalog, that takes a relative reference to be
    /// relative to `directory`, that of the schema.
    #[must_use]
    pub fn new(catalog: Option<Catalogs>, directory: impl Into<PathBuf>) -> Self {
        Self(XsltCatalogResolver::new(catalog, directory))
    }
}

impl oxixml_xpath::DocumentResolver for SchematronDocuments {
    fn document(&self, uri: &str) -> Option<oxixml_infoset::NodeRef> {
        self.document_result(uri).ok()
    }

    fn document_result(&self, uri: &str) -> Result<oxixml_infoset::NodeRef, ResourceError> {
        oxixml_xslt::Resolver::document_result(&self.0, uri)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_relaxng::SchemaResolver as _;
    use oxixml_xinclude::ResourceLoader as _;
    use std::env;

    fn temp_file(name: &str, contents: &str) -> PathBuf {
        let path = env::temp_dir().join(format!(
            "oxixml-cli-catalog-support-{}-{name}",
            std::process::id()
        ));
        fs::write(&path, contents).expect("write temp file");
        path
    }

    #[test]
    fn every_form_of_a_file_uri_names_the_file() {
        let base = Path::new("/base");
        for uri in [
            "/a/b c.xml",
            "file:/a/b%20c.xml",
            "file:///a/b%20c.xml",
            "FILE:///a/b%20c.xml?x",
            "file://localhost/a/b%20c.xml#x",
            "File://LocalHost/a/b%20c.xml",
        ] {
            assert_eq!(uri_to_path(uri, base), Path::new("/a/b c.xml"), "{uri}");
        }
        for uri in ["b c.xml", "b%20c.xml", "file:b%20c.xml"] {
            assert_eq!(uri_to_path(uri, base), base.join("b c.xml"), "{uri}");
        }
        if cfg!(windows) {
            assert_eq!(uri_to_path("file:///C:/a", base), Path::new("C:/a"));
        }
    }

    #[test]
    fn xinclude_loader_reads_a_plain_absolute_path_without_a_catalog() {
        let path = temp_file("a.xml", "<p>hi</p>");
        let loader = XIncludeLoader::new(None);
        let bytes = loader
            .load(path.to_str().expect("utf8 path"), None, None)
            .expect("reads");
        assert_eq!(bytes, b"<p>hi</p>");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn xinclude_loader_reports_not_found() {
        let loader = XIncludeLoader::new(None);
        let error = loader
            .load("/no/such/file/oxixml-cli-test", None, None)
            .expect_err("missing file");
        assert_eq!(error, oxixml_xinclude::LoadError::NotFound);
    }

    #[test]
    fn relaxng_resolver_reads_plain_paths() {
        let path = temp_file("schema.rng", "<grammar/>");
        let resolver = RelaxNgCatalogResolver::new(None);
        let text = resolver
            .resolve(path.to_str().expect("utf8 path"))
            .expect("reads");
        assert_eq!(text, "<grammar/>");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn catalog_rewrites_take_priority() {
        let target = temp_file("rewritten.xml", "<rewritten/>");
        let catalog_xml = format!(
            r#"<catalog xmlns="urn:oasis:names:tc:entity:xmlns:xml:catalog">
                 <uri name="urn:example:thing" uri="{}"/>
               </catalog>"#,
            io_util::path_to_file_uri(&target)
        );
        let catalog = Catalogs {
            root: Catalog::parse(&catalog_xml, "file:///catalog.xml").expect("valid catalog"),
            warnings: Warnings::default(),
            files: FilesRead::default(),
        };
        let loader = XIncludeLoader::new(Some(catalog));
        let bytes = loader.load("urn:example:thing", None, None).expect("reads");
        assert_eq!(bytes, b"<rewritten/>");
        let _ = fs::remove_file(&target);
    }
}
