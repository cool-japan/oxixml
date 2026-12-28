//! Optional retrieval of external parsed general entities.
//!
//! A non-validating XML processor is explicitly allowed not to retrieve the text of an external
//! entity ([XML 1.0 §5.1](https://www.w3.org/TR/xml/#proc-types)), and by default
//! [`Tree::parse_str`](crate::Tree::parse_str) does not: an `&name;` whose declaration is
//! `<!ENTITY name SYSTEM "…">` has no replacement text this crate can put in a tree, so the
//! document is rejected rather than silently losing content. Retrieving it means reading whatever
//! the system identifier points at, which is a decision only the application can make — so it is
//! opt-in, through [`Tree::parse_str_with_resolver`](crate::Tree::parse_str_with_resolver) and an
//! [`ExternalEntityResolver`] the caller supplies.
//!
//! [`FileEntityResolver`] is the resolver most callers want: it resolves a relative or `file:`
//! system identifier against one base directory, reads the file, and refuses everything else. It
//! never opens a network connection and never escapes the base directory.
//!
//! # Base URIs
//!
//! Retrieval *does* move the nodes it produces: [XML Base
//! §4.2](https://www.w3.org/TR/xmlbase/#granularity) bases an element on the parent element
//! **within the same entity**, and on the entity itself when there is none — so an element or a
//! processing instruction spliced in from an external entity has the URI the entity was
//! retrieved from, which is generally not the referencing document's. A comment and a text node
//! have no `[base URI]` property of their own and go on reading their parent's.
//!
//! The entity's system identifier is resolved against the URI of the entity its *declaration* was
//! read from ([XML 1.0 §4.2.2](https://www.w3.org/TR/xml/#sec-external-ent)) to get that URI: the
//! document's ([`ParseOptions::document_uri`](crate::ParseOptions::document_uri)) for a
//! declaration in the internal subset, the external subset's for one written there. A resolver
//! finds it in [`ExternalEntity::base_uri`]. A parse
//! given no document URI has nothing to resolve a relative identifier against, and the spliced
//! content then keeps the base URI of the reference point, as everything around it does.
//!
//! # Example
//!
//! ```
//! use oxixml_infoset::{
//!     ExternalEntity, ExternalEntityError, ExternalEntityResolver, ParseOptions, Tree, XdmNode,
//! };
//!
//! /// A resolver backed by an in-memory table, which is all a test needs.
//! struct Table;
//! impl ExternalEntityResolver for Table {
//!     fn resolve(
//!         &mut self,
//!         entity: &ExternalEntity<'_>,
//!     ) -> Result<Option<String>, ExternalEntityError> {
//!         Ok((entity.system_id == "greeting.ent").then(|| "<hi>there</hi>".to_owned()))
//!     }
//! }
//!
//! let xml = r#"<!DOCTYPE doc [<!ENTITY g SYSTEM "greeting.ent">]><doc>&g;</doc>"#;
//! // Without a resolver the document is rejected: the entity has no replacement text.
//! assert!(Tree::parse_str(xml).is_err());
//!
//! // With one, the entity's content is parsed and spliced into the tree.
//! let tree = Tree::parse_str_with_resolver(xml, ParseOptions::default(), &mut Table)?;
//! let doc = tree.document_element().expect("a document element");
//! let hi = doc.children().first().cloned().expect("the spliced element");
//! assert_eq!(hi.node_name().map(|name| name.to_string()).as_deref(), Some("hi"));
//! assert_eq!(hi.string_value(), "there");
//! # Ok::<(), oxixml_infoset::XdmError>(())
//! ```

use oxixml_support::fs::{ReadError, read_within};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use oxixml_iri::Iri;

use super::builder::resolve_system_id;

/// The name [`ExternalEntity::name`] carries when what is being retrieved is the *external
/// subset* of a document type declaration rather than a general entity.
///
/// The external subset has no name of its own — `<!DOCTYPE doc SYSTEM "doc.dtd">` names only the
/// document type — so one has to be invented for a resolver that keys on names. This is the name
/// SAX2 uses for the same purpose, and it cannot collide with a real entity: `[` is not a name
/// character.
///
/// A resolver that keys on the system identifier, as [`FileEntityResolver`] does, need not look at
/// it at all.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::EXTERNAL_SUBSET_NAME;
///
/// assert_eq!(EXTERNAL_SUBSET_NAME, "[dtd]");
/// ```
pub const EXTERNAL_SUBSET_NAME: &str = "[dtd]";

/// The declaration of an external parsed entity, as the resolver sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExternalEntity<'a> {
    /// The entity name, without the `&` and `;` of a reference.
    ///
    /// [`EXTERNAL_SUBSET_NAME`] when the request is for a document type declaration's external
    /// subset, which has no name of its own, and the name with a `%` before it when it is for a
    /// parameter entity, which may share its name with a general one. Both are SAX2's conventions.
    pub name: &'a str,
    /// The public identifier of the declaration, if it had one.
    pub public_id: Option<&'a str>,
    /// The system identifier of the declaration, exactly as it was written.
    pub system_id: &'a str,
    /// What [`system_id`](Self::system_id) is relative to when it is a relative reference: the
    /// location of the entity the declaration was read from
    /// ([XML 1.0 §4.2.2](https://www.w3.org/TR/xml/#sec-external-ent)).
    ///
    /// For a declaration in the document's own internal subset, and for the external subset
    /// itself, that is the document, so this equals [`document_uri`](Self::document_uri). For a
    /// declaration in the external subset or in an external parameter entity it is the system
    /// identifier *that* entity was retrieved by, resolved in its turn; in a document with no URI
    /// the result is a reference relative to the document.
    pub base_uri: Option<&'a str>,
    /// The URI of the document being parsed, or `None` when it has none
    /// ([`ParseOptions::document_uri`](crate::ParseOptions::document_uri)).
    pub document_uri: Option<&'a str>,
}

impl ExternalEntity<'_> {
    /// The [system identifier](Self::system_id) resolved against the
    /// [base](Self::base_uri) of its declaration, which is where the entity is.
    ///
    /// Relative to the document when the document has no URI; the system identifier as written
    /// when it cannot be resolved.
    #[must_use]
    pub fn location(&self) -> String {
        resolve_reference(self.base_uri, self.system_id)
    }
}

/// Resolves `reference` against `base`, which may itself be a relative reference. In that case the
/// result is relative to whatever `base` is relative to, and keeps the leading `..` segments that
/// climb above it.
pub(super) fn resolve_reference(base: Option<&str>, reference: &str) -> String {
    if let Some(absolute) = resolve_system_id(base, reference) {
        return absolute;
    }
    let Some(base) = base.filter(|base| Iri::parse(*base).is_err()) else {
        return reference.to_owned();
    };
    if reference.starts_with('/') {
        return reference.to_owned();
    }
    join_paths(directory_of(base), reference)
}

/// `path` up to and including its last `/`, or nothing when it has none.
fn directory_of(path: &str) -> &str {
    path.rfind('/').map_or("", |slash| &path[..=slash])
}

/// `directory`, which is empty or ends with a `/`, followed by `reference`, without `.` segments
/// and with each `..` that can be applied applied.
fn join_paths(directory: &str, reference: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    let joined = format!("{directory}{reference}");
    let (root, path) = match joined.strip_prefix('/') {
        Some(path) => ("/", path),
        None => ("", joined.as_str()),
    };
    for segment in path.split('/') {
        match segment {
            "." => {}
            ".." if segments.last().is_some_and(|&last| last != "..") => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }
    format!("{root}{}", segments.join("/"))
}

/// Why an external parsed general entity could not be retrieved.
#[derive(Debug)]
#[non_exhaustive]
pub enum ExternalEntityError {
    /// The system identifier does not name something this resolver will read — a non-`file:`
    /// scheme, or a path outside the base directory.
    Refused {
        /// The system identifier as written in the declaration.
        system_id: String,
        /// Why it was refused.
        detail: &'static str,
    },
    /// Reading the entity failed.
    Io {
        /// The system identifier as written in the declaration.
        system_id: String,
        /// The underlying failure.
        source: std::io::Error,
    },
    /// The entity is larger than the resolver is willing to read.
    TooLarge {
        /// The system identifier as written in the declaration.
        system_id: String,
        /// The ceiling, in bytes.
        limit: usize,
    },
}

impl fmt::Display for ExternalEntityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { system_id, detail } => {
                write!(f, "refused to retrieve {system_id:?}: {detail}")
            }
            Self::Io { system_id, source } => write!(f, "could not read {system_id:?}: {source}"),
            Self::TooLarge { system_id, limit } => write!(
                f,
                "{system_id:?} is larger than the {limit}-byte limit on an external entity"
            ),
        }
    }
}

impl std::error::Error for ExternalEntityError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Refused { .. } | Self::TooLarge { .. } => None,
        }
    }
}

/// Retrieves the replacement text of an external parsed entity.
///
/// Returning `Ok(None)` means "I do not know this entity", which leaves a reference to a general
/// entity with no replacement text and so rejects the document — the same outcome as parsing
/// without a resolver at all; an external subset or a parameter entity is then left unread.
/// Returning `Ok(Some(text))` for a general entity hands over the entity's replacement text, which is parsed
/// as `content` ([XML 1.0 §4.3.2](https://www.w3.org/TR/xml/#wf-entities)) in the namespace scope
/// of the reference and spliced into the tree in its place.
pub trait ExternalEntityResolver {
    /// Retrieves `entity`, or declines to.
    ///
    /// # Errors
    ///
    /// Returns [`ExternalEntityError`] when retrieval was attempted and failed. Declining is
    /// `Ok(None)`, not an error.
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError>;
}

/// The default ceiling, in bytes, on one external entity read by a [`FileEntityResolver`].
pub const DEFAULT_MAX_ENTITY_BYTES: usize = 8 * 1024 * 1024;

/// An [`ExternalEntityResolver`] that reads UTF-8 files below one base directory.
///
/// A system identifier is accepted when it is a relative reference or a `file:` URI, and the path
/// it denotes stays inside the base directory. Every other scheme — `http:`, `https:`, `ftp:`, …
/// — is refused without any I/O, so a document cannot make the parser open a network connection.
/// An absolute path, a `..` that climbs out of the base directory and a host-bearing `file://`
/// authority are refused for the same reason, and so are a symbolic link that leads out of it and
/// anything that is not a regular file. No more than one byte past the
/// [limit](Self::with_max_bytes) is read.
///
/// The base directory is the directory of the document, unless
/// [`with_document_directory`](Self::with_document_directory) says otherwise. A relative system identifier
/// declared in an external subset or an external parameter entity is relative to *that* entity
/// ([`ExternalEntity::base_uri`]), and still has to stay inside the base directory.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::FileEntityResolver;
///
/// let resolver = FileEntityResolver::new(std::env::temp_dir()).with_max_bytes(4096);
/// assert_eq!(resolver.base(), std::env::temp_dir());
/// ```
#[derive(Debug, Clone)]
pub struct FileEntityResolver {
    base: PathBuf,
    /// Where the document is below `base`: empty, or a path that ends with a `/`.
    document_directory: String,
    max_bytes: usize,
}

impl FileEntityResolver {
    /// Creates a resolver that reads files below `base`.
    #[must_use]
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self {
            base: base.into(),
            document_directory: String::new(),
            max_bytes: DEFAULT_MAX_ENTITY_BYTES,
        }
    }

    /// Sets the ceiling, in bytes, on one entity. The default is [`DEFAULT_MAX_ENTITY_BYTES`].
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Says that the document is in `directory`, a `/`-separated path below the base directory,
    /// rather than in the base directory itself.
    ///
    /// This is for a document whose entities are outside its own directory: a module `fo/a.xsl`
    /// that refers to `../common/entities.ent` is read with the directory that holds both `fo`
    /// and `common` as the base, which nothing can climb out of.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::FileEntityResolver;
    ///
    /// let resolver = FileEntityResolver::new("stylesheets").with_document_directory("fo");
    /// assert_eq!(resolver.document_directory(), "fo/");
    /// ```
    #[must_use]
    pub fn with_document_directory(mut self, directory: &str) -> Self {
        let directory = directory.trim_matches('/');
        self.document_directory = match directory.is_empty() {
            true => String::new(),
            false => format!("{directory}/"),
        };
        self
    }

    /// The directory of the document below the base directory: empty, or a path that ends with a
    /// `/`.
    #[must_use]
    pub fn document_directory(&self) -> &str {
        &self.document_directory
    }

    /// The base directory, which every retrieved file is below.
    #[must_use]
    pub fn base(&self) -> &Path {
        &self.base
    }

    /// The path of `entity` below the base directory, or why it has none.
    fn locate_entity(&self, entity: &ExternalEntity<'_>) -> Result<PathBuf, &'static str> {
        // Only a relative system identifier is relative to anything; the others are for `locate`
        // to judge as they are.
        if entity.system_id.is_empty()
            || entity.system_id.starts_with('/')
            || split_scheme(entity.system_id).is_some()
        {
            return self.locate(entity.system_id);
        }
        let own = self.document_directory.as_str();
        let directory = match (entity.base_uri, entity.document_uri) {
            (Some(base), document) if entity.base_uri != document => match document {
                Some(document) => {
                    let root = directory_of(document)
                        .strip_suffix(own)
                        .ok_or("the document is not where the resolver was told it is")?;
                    let below = base
                        .strip_prefix(root)
                        .ok_or("it is declared in an entity outside the base directory")?;
                    directory_of(below).to_owned()
                }
                None => format!("{own}{}", directory_of(base)),
            },
            _ => own.to_owned(),
        };
        // Any `..` is left for `locate`, because it is what refuses the ones that climb out.
        self.locate(&format!("{directory}{}", entity.system_id))
    }

    /// Turns a system identifier into the path it names below the base directory, or explains why
    /// it names nothing this resolver will read.
    fn locate(&self, system_id: &str) -> Result<PathBuf, &'static str> {
        let relative = strip_file_scheme(system_id)?;
        let relative = percent_decode(relative);
        if relative.is_empty() {
            return Err("the system identifier is empty");
        }
        let candidate = Path::new(&relative);
        if candidate.is_absolute() {
            return Err("an absolute path is outside the base directory");
        }
        // `.` and `..` are resolved in the text, so that what the identifier names does not
        // depend on the symbolic links on the way; `read_within` refuses those that lead out.
        let mut resolved = PathBuf::new();
        for component in candidate.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !resolved.pop() {
                        return Err("the system identifier climbs out of the base directory");
                    }
                }
                Component::Normal(part) => resolved.push(part),
                Component::RootDir | Component::Prefix(_) => {
                    return Err("an absolute path is outside the base directory");
                }
            }
        }
        Ok(resolved)
    }
}

impl ExternalEntityResolver for FileEntityResolver {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        let path = self
            .locate_entity(entity)
            .map_err(|detail| ExternalEntityError::Refused {
                system_id: entity.system_id.to_owned(),
                detail,
            })?;
        let system_id = || entity.system_id.to_owned();
        let limit = u64::try_from(self.max_bytes).unwrap_or(u64::MAX);
        let bytes = read_within(&self.base, &path, limit).map_err(|error| match error {
            ReadError::Outside => ExternalEntityError::Refused {
                system_id: system_id(),
                detail: "a symbolic link leads out of the base directory",
            },
            ReadError::NotAFile => ExternalEntityError::Refused {
                system_id: system_id(),
                detail: "it is not a regular file",
            },
            ReadError::TooLarge(_) => ExternalEntityError::TooLarge {
                system_id: system_id(),
                limit: self.max_bytes,
            },
            ReadError::Io(source) => ExternalEntityError::Io {
                system_id: system_id(),
                source,
            },
            other => ExternalEntityError::Io {
                system_id: system_id(),
                source: std::io::Error::other(other),
            },
        })?;
        let text = String::from_utf8(bytes).map_err(|error| ExternalEntityError::Io {
            system_id: entity.system_id.to_owned(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, error),
        })?;
        Ok(Some(text))
    }
}

/// Strips a `file:` scheme from `system_id`, refusing every other scheme.
///
/// `file:///a/b` and `file:/a/b` both denote the absolute path `/a/b`, which this resolver
/// rejects later; `file://host/a` names another machine and is refused here.
fn strip_file_scheme(system_id: &str) -> Result<&str, &'static str> {
    let Some((scheme, rest)) = split_scheme(system_id) else {
        return Ok(system_id);
    };
    if !scheme.eq_ignore_ascii_case("file") {
        return Err("only relative and `file:` system identifiers are retrieved");
    }
    let Some(after_slashes) = rest.strip_prefix("//") else {
        return Ok(rest);
    };
    // `file://host/path`: only an empty authority means "this machine", and the path keeps its
    // leading `/`, which makes it absolute and so out of bounds.
    match after_slashes.find('/') {
        Some(0) => Ok(after_slashes),
        Some(_) | None => Err("a `file:` URI naming a host is not retrieved"),
    }
}

/// Splits `reference` into its scheme and the rest, when it begins with one.
///
/// `scheme ::= ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )` followed by `:`, as
/// [RFC 3986 §3.1](https://www.rfc-editor.org/rfc/rfc3986#section-3.1) defines it. A single
/// letter counts: a system identifier is a URI reference, not a file-system path, so
/// `c:/windows/win.ini` names the scheme `c` and is refused on every platform rather than being
/// read as a Windows drive letter on one.
fn split_scheme(reference: &str) -> Option<(&str, &str)> {
    let colon = reference.find(':')?;
    let scheme = &reference[..colon];
    let mut characters = scheme.chars();
    if !characters.next()?.is_ascii_alphabetic() {
        return None;
    }
    if !characters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return None;
    }
    Some((scheme, &reference[colon + 1..]))
}

/// Decodes the `%XX` escapes of a URI reference. A malformed escape is left alone rather than
/// being an error: it is then just a character of the path.
fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(pair) = text.get(index + 1..index + 3)
            && let Ok(byte) = u8::from_str_radix(pair, 16)
        {
            out.push(byte);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error as _;

    #[test]
    fn relative_identifiers_resolve_below_the_base() {
        let resolver = FileEntityResolver::new("/base");
        assert_eq!(resolver.locate("a.ent"), Ok(PathBuf::from("a.ent")));
        assert_eq!(
            resolver.locate("sub/./a.ent"),
            Ok(PathBuf::from("sub/a.ent"))
        );
        assert_eq!(resolver.locate("sub/../a.ent"), Ok(PathBuf::from("a.ent")));
        assert_eq!(
            resolver.locate("file:a%20b.ent"),
            Ok(PathBuf::from("a b.ent"))
        );
    }

    #[test]
    fn identifiers_outside_the_base_are_refused() {
        let resolver = FileEntityResolver::new("/base");
        assert!(resolver.locate("../secret").is_err());
        assert!(resolver.locate("sub/../../secret").is_err());
        assert!(resolver.locate("/etc/passwd").is_err());
        assert!(resolver.locate("file:///etc/passwd").is_err());
        assert!(resolver.locate("").is_err());
    }

    #[test]
    fn only_the_file_scheme_is_retrieved() {
        let resolver = FileEntityResolver::new("/base");
        assert!(resolver.locate("http://example.invalid/a.ent").is_err());
        assert!(resolver.locate("https://example.invalid/a.ent").is_err());
        assert!(resolver.locate("ftp://example.invalid/a.ent").is_err());
        assert!(resolver.locate("file://host/a.ent").is_err());
        // A single letter is a scheme, so a drive-letter-shaped identifier is refused rather than
        // read as a path.
        assert!(resolver.locate("c:/windows/win.ini").is_err());
    }

    /// XML 1.0 §4.2.2: a relative system identifier is relative to the location of the entity
    /// its declaration is in, however deep the chain of entities is.
    #[test]
    fn a_reference_is_resolved_against_a_base_that_may_be_relative_itself() {
        for (base, reference, expected) in [
            (None, "a.dtd", "a.dtd"),
            (Some("dtd/a.dtd"), "b.ent", "dtd/b.ent"),
            (Some("dtd/a.dtd"), "./x/../b.ent", "dtd/b.ent"),
            (Some("dtd/a.dtd"), "../../b.ent", "../b.ent"),
            (Some("../a.dtd"), "../b.ent", "../../b.ent"),
            (Some("dtd/a.dtd"), "/b.ent", "/b.ent"),
            (Some("dtd/a.dtd"), "http://h/b.ent", "http://h/b.ent"),
            (Some("http://h/d/a.dtd"), "../b.ent", "http://h/b.ent"),
        ] {
            assert_eq!(resolve_reference(base, reference), expected, "{base:?}");
        }
    }

    #[test]
    fn a_declaration_in_an_entity_is_located_from_that_entity() {
        let entity = |base_uri, document_uri, system_id| ExternalEntity {
            name: "e",
            public_id: None,
            system_id,
            base_uri,
            document_uri,
        };
        let flat = FileEntityResolver::new("/base");
        let nested = FileEntityResolver::new("/base").with_document_directory("fo");
        let document = Some("http://h/x/fo/a.xsl");
        // In the document itself, the directory of the document counts.
        assert_eq!(
            flat.locate_entity(&entity(document, document, "e.ent")),
            Ok(PathBuf::from("e.ent"))
        );
        assert_eq!(
            nested.locate_entity(&entity(document, document, "../common/e.ent")),
            Ok(PathBuf::from("common/e.ent"))
        );
        // In an entity, the directory of that entity, with a document URI or without.
        let common = Some("http://h/x/common/a.ent");
        assert_eq!(
            nested.locate_entity(&entity(common, document, "b.ent")),
            Ok(PathBuf::from("common/b.ent"))
        );
        assert_eq!(
            nested.locate_entity(&entity(Some("../common/a.ent"), None, "b.ent")),
            Ok(PathBuf::from("common/b.ent"))
        );
        assert_eq!(
            flat.locate_entity(&entity(Some("dtd/a.dtd"), None, "b.ent")),
            Ok(PathBuf::from("dtd/b.ent"))
        );
        // And nothing leaves the base directory on the way.
        for (resolver, base, document, system_id) in [
            (&flat, Some("dtd/a.dtd"), None, "../../secret"),
            (&flat, common, document, "b.ent"),
            (&nested, common, document, "../../secret"),
            (&nested, common, document, "/etc/passwd"),
            (&nested, common, document, "file:///etc/passwd"),
            (&nested, common, Some("http://h/other/a.xsl"), "b.ent"),
        ] {
            assert!(
                resolver
                    .locate_entity(&entity(base, document, system_id))
                    .is_err(),
                "{base:?} {system_id}"
            );
        }
    }

    #[test]
    fn a_missing_file_is_an_io_error_not_a_refusal() {
        let mut resolver = FileEntityResolver::new(std::env::temp_dir());
        let error = resolver
            .resolve(&ExternalEntity {
                name: "e",
                public_id: None,
                system_id: "oxixml-infoset-does-not-exist.ent",
                base_uri: None,
                document_uri: None,
            })
            .expect_err("the file does not exist");
        assert!(matches!(error, ExternalEntityError::Io { .. }), "{error}");
        assert!(error.source().is_some());
    }

    #[test]
    fn a_file_below_the_base_is_read_up_to_the_ceiling() {
        let dir = std::env::temp_dir().join("oxixml-infoset-external-entity");
        std::fs::create_dir_all(&dir).expect("a writable temporary directory");
        let path = dir.join("greeting.ent");
        std::fs::write(&path, "<hi>there</hi>").expect("a writable temporary file");

        let request = ExternalEntity {
            name: "g",
            public_id: None,
            system_id: "greeting.ent",
            base_uri: None,
            document_uri: None,
        };
        let mut resolver = FileEntityResolver::new(&dir);
        let text = resolver.resolve(&request).expect("the file is readable");
        assert_eq!(text.as_deref(), Some("<hi>there</hi>"));

        let mut small = FileEntityResolver::new(&dir).with_max_bytes(4);
        let error = small
            .resolve(&request)
            .expect_err("the file is over the limit");
        assert!(
            matches!(error, ExternalEntityError::TooLarge { limit: 4, .. }),
            "{error}"
        );

        let _ = std::fs::remove_file(&path);
    }
}
