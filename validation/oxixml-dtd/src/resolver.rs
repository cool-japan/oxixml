//! Pluggable, opt-in resolution of external entities.
//!
//! An XML processor that silently dereferences every `SYSTEM` identifier it
//! meets is an SSRF gadget and a file-disclosure gadget. This crate therefore
//! never fetches anything by itself: the external subset, external parameter
//! entities and external general entities are only read when the caller
//! installs an [`EntityResolver`] that agrees to supply them.
//!
//! The default, [`DenyExternalEntities`], supplies nothing, so
//! [`DtdParser`](crate::DtdParser) out of the box cannot touch the network or
//! the file system.
//!
//! Two ready-made resolvers cover the common cases:
//!
//! * [`MemoryResolver`] — a fixed table of system identifiers to text; ideal
//!   for tests and for embedding a known DTD in the binary.
//! * [`FilesystemResolver`] — reads from a directory tree, refusing to escape
//!   the root it was given.
//!
//! # Examples
//!
//! ```
//! use oxixml_dtd::{DtdParser, MemoryResolver};
//!
//! let mut resolver = MemoryResolver::new();
//! resolver.insert("common.ent", "<!ELEMENT note (#PCDATA)>");
//!
//! let dtd = DtdParser::new()
//!     .with_resolver(Box::new(resolver))
//!     .parse_internal_subset(r#"<!ENTITY % common SYSTEM "common.ent"> %common;"#)?;
//! assert!(dtd.element("note").is_some());
//! # Ok::<(), oxixml_dtd::DtdError>(())
//! ```

use oxixml_encoding::{ByteOrderGuess, Encoding, sniff_xml_encoding};
use oxixml_support::fs::{ReadError, read_within};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// What is being resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternalKind {
    /// The external DTD subset named by the document type declaration.
    Subset,
    /// An external parameter entity (`<!ENTITY % name SYSTEM "…">`).
    ParameterEntity,
    /// An external *parsed* general entity (`<!ENTITY name SYSTEM "…">`).
    GeneralEntity,
}

impl fmt::Display for ExternalKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Subset => "external subset",
            Self::ParameterEntity => "external parameter entity",
            Self::GeneralEntity => "external general entity",
        };
        f.write_str(text)
    }
}

/// Everything a resolver is told about the entity it is being asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolveRequest<'a> {
    /// Whether this is the external subset, a parameter entity or a general
    /// entity.
    pub kind: ExternalKind,
    /// The entity's name, absent for the external subset.
    pub name: Option<&'a str>,
    /// The public identifier, when the declaration gave one.
    pub public_id: Option<&'a str>,
    /// The system identifier, exactly as written in the declaration — *not*
    /// resolved against any base. Resolvers that understand relative references
    /// should combine it with [`base`](Self::base) themselves.
    pub system_id: &'a str,
    /// The base URI of the entity that contained the declaration, when known.
    pub base: Option<&'a str>,
}

/// Text supplied by a resolver, plus the base URI to use for anything nested
/// inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEntity {
    /// The entity's replacement text, already decoded to UTF-8.
    pub text: String,
    /// The base URI of the resolved entity, used to resolve relative system
    /// identifiers that occur inside it.
    pub base: Option<String>,
}

impl ResolvedEntity {
    /// Builds a resolved entity with no base URI.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            base: None,
        }
    }

    /// Sets the base URI used for nested relative system identifiers.
    #[must_use]
    pub fn with_base(mut self, base: impl Into<String>) -> Self {
        self.base = Some(base.into());
        self
    }
}

/// Why a resolver could not supply an entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolverError {
    /// The resolver refuses to dereference this identifier at all. Surfaces as
    /// [`DtdErrorKind::ExternalEntityDenied`](crate::DtdErrorKind::ExternalEntityDenied).
    Denied,
    /// The resolver tried and failed. Surfaces as
    /// [`DtdErrorKind::ExternalEntityUnavailable`](crate::DtdErrorKind::ExternalEntityUnavailable).
    Unavailable(String),
}

impl fmt::Display for ResolverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied => f.write_str("denied by the entity resolver"),
            Self::Unavailable(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ResolverError {}

/// Supplies the text of external entities.
///
/// Implementations receive `&mut self` so that a resolver may cache, count or
/// rate-limit what it hands out.
pub trait EntityResolver {
    /// Resolves one external entity.
    ///
    /// # Errors
    ///
    /// Return [`ResolverError::Denied`] to refuse, or
    /// [`ResolverError::Unavailable`] when resolution was attempted and failed.
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError>;
}

impl<T: EntityResolver + ?Sized> EntityResolver for Box<T> {
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        (**self).resolve(request)
    }
}

/// The default resolver: refuses everything, so nothing external is ever read.
///
/// # Examples
///
/// ```
/// use oxixml_dtd::{DtdErrorKind, DtdParser};
///
/// let error = DtdParser::new()
///     .parse_internal_subset(r#"<!ENTITY % ext SYSTEM "http://example.invalid/x.ent"> %ext;"#)
///     .expect_err("external entities are denied by default");
/// assert!(matches!(error.kind(), DtdErrorKind::ExternalEntityDenied { .. }));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DenyExternalEntities;

impl EntityResolver for DenyExternalEntities {
    fn resolve(&mut self, _request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        Err(ResolverError::Denied)
    }
}

/// A resolver backed by an in-memory table.
///
/// Lookup tries the public identifier first (when the declaration gave one and
/// the table has an entry for it), then the system identifier. Matching is
/// exact — no relative-reference resolution is attempted, which keeps the
/// behaviour predictable for tests.
///
/// # Examples
///
/// ```
/// use oxixml_dtd::{EntityResolver, ExternalKind, MemoryResolver, ResolveRequest};
///
/// let mut resolver = MemoryResolver::new();
/// resolver.insert("urn:x", "<!ELEMENT a EMPTY>");
///
/// let request = ResolveRequest {
///     kind: ExternalKind::ParameterEntity,
///     name: Some("p"),
///     public_id: None,
///     system_id: "urn:x",
///     base: None,
/// };
/// assert_eq!(resolver.resolve(&request)?.text, "<!ELEMENT a EMPTY>");
/// # Ok::<(), oxixml_dtd::ResolverError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryResolver {
    entries: BTreeMap<String, String>,
}

impl MemoryResolver {
    /// Creates an empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `text` under `identifier` (a system *or* public identifier).
    pub fn insert(&mut self, identifier: impl Into<String>, text: impl Into<String>) {
        self.entries.insert(identifier.into(), text.into());
    }

    /// Builder-style [`insert`](Self::insert).
    #[must_use]
    pub fn with(mut self, identifier: impl Into<String>, text: impl Into<String>) -> Self {
        self.insert(identifier, text);
        self
    }

    /// The number of registered identifiers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when nothing is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl EntityResolver for MemoryResolver {
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        if let Some(public_id) = request.public_id
            && let Some(text) = self.entries.get(public_id)
        {
            return Ok(ResolvedEntity::new(text.clone()));
        }
        self.entries
            .get(request.system_id)
            .map(|text| ResolvedEntity::new(text.clone()).with_base(request.system_id))
            .ok_or(ResolverError::Denied)
    }
}

/// A resolver that reads files from below a fixed root directory.
///
/// Relative system identifiers are resolved against the requesting entity's
/// [base](ResolveRequest::base); the result is then normalised and checked to
/// still be inside the root, so a system identifier of `../../etc/passwd`
/// is refused rather than followed. An absolute path, or a `file:` URL, names
/// a file below the root too: `/a/b.ent` and `file:///a/b.ent` both name
/// `a/b.ent` in it. Any other scheme (`http:` and the like) is refused, and so
/// is a file that symbolic links lead outside the root.
///
/// Only a regular file is read: a FIFO, a device, a socket or a directory is
/// refused. The type is checked on the path before the file is opened, as
/// opening a FIFO waits for a writer, and on the file once it is open; a FIFO
/// put in the file's place between the two checks would still be opened, and
/// the open would wait. At most [`max_file_size`](Self::max_file_size) bytes
/// are read; a larger file is refused once one byte more than that has been
/// read.
///
/// The file is decoded as [XML 1.0 §4.3.3](https://www.w3.org/TR/xml/#charencoding)
/// has it: as its byte order mark says, which is stripped, or else in the
/// encoding its text declaration names, or else as UTF-8. A file in an encoding
/// [`oxixml_encoding`] does not know, or in another one than it declares, is an
/// error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesystemResolver {
    root: PathBuf,
    max_file_size: u64,
}

impl FilesystemResolver {
    /// The most bytes of one file a resolver reads unless
    /// [`with_max_file_size`](Self::with_max_file_size) sets another limit: 40 MiB, four
    /// bytes for each character the [default](crate::ExpansionLimits::DEFAULT) expansion
    /// limits let expansions produce in all. It applies to every file the resolver reads,
    /// an external subset included, which those limits do not bound: a DTD larger than
    /// that is refused too.
    pub const DEFAULT_MAX_FILE_SIZE: u64 = 40 * 1024 * 1024;

    /// Creates a resolver rooted at `root`, which reads at most
    /// [`DEFAULT_MAX_FILE_SIZE`](Self::DEFAULT_MAX_FILE_SIZE) bytes of a file.
    ///
    /// Nothing outside `root` will ever be read.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            max_file_size: Self::DEFAULT_MAX_FILE_SIZE,
        }
    }

    /// Sets the most bytes of one file this resolver reads; a larger file is refused.
    #[must_use]
    pub const fn with_max_file_size(mut self, bytes: u64) -> Self {
        self.max_file_size = bytes;
        self
    }

    /// The directory this resolver is confined to.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The most bytes of one file this resolver reads.
    #[must_use]
    pub const fn max_file_size(&self) -> u64 {
        self.max_file_size
    }

    /// Resolves `system_id` against `base`, returning a path relative to the
    /// root, or `None` when the result escapes the root or is not a plain
    /// relative reference.
    fn locate(&self, system_id: &str, base: Option<&str>) -> Option<PathBuf> {
        let reference = system_id.strip_prefix("file://").unwrap_or(system_id);
        if reference.contains("://") {
            return None;
        }
        let mut combined = if reference.starts_with('/') {
            PathBuf::from(reference.trim_start_matches('/'))
        } else {
            let mut directory = match base {
                Some(base) => {
                    let base = base.strip_prefix("file://").unwrap_or(base);
                    let mut path = PathBuf::from(base);
                    path.pop();
                    path
                }
                None => PathBuf::new(),
            };
            directory.push(reference);
            directory
        };
        combined = normalize_relative(&combined)?;
        Some(combined)
    }
}

/// Collapses `.` and `..` components, returning `None` when the path would
/// escape its starting directory or is not relative.
fn normalize_relative(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(part) => out.push(part),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

impl EntityResolver for FilesystemResolver {
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        let relative = self
            .locate(request.system_id, request.base)
            .ok_or_else(|| {
                ResolverError::Unavailable(format!(
                    "`{}` resolves outside the resolver root",
                    request.system_id
                ))
            })?;
        // `locate` collapses `.` and `..` in the text of the identifier only; `read_within` follows
        // the symbolic links on the way, and refuses a file they lead outside the root.
        let bytes =
            read_within(&self.root, &relative, self.max_file_size).map_err(
                |error| match error {
                    ReadError::Outside => ResolverError::Unavailable(format!(
                        "`{}` resolves outside the resolver root",
                        request.system_id
                    )),
                    ReadError::NotAFile => ResolverError::Unavailable(format!(
                        "`{}` is not a regular file",
                        request.system_id
                    )),
                    ReadError::TooLarge(limit) => ResolverError::Unavailable(format!(
                        "`{}` is larger than {limit} bytes, the most this resolver reads of a file",
                        request.system_id
                    )),
                    ReadError::Io(error) => ResolverError::Unavailable(format!(
                        "`{}` cannot be read: {error}",
                        request.system_id
                    )),
                    other => ResolverError::Unavailable(format!("`{}` {other}", request.system_id)),
                },
            )?;
        let text = decode(bytes).map_err(|reason| {
            ResolverError::Unavailable(format!(
                "`{}` cannot be decoded: {reason}",
                request.system_id
            ))
        })?;
        let base = relative.to_string_lossy().replace('\\', "/");
        Ok(ResolvedEntity {
            text,
            base: Some(base),
        })
    }
}

/// The characters of an external parsed entity, in the encoding its byte order mark or its text
/// declaration names, and in UTF-8 without either (XML 1.0 §4.3.3), without copying UTF-8. A byte
/// order mark is taken off, except before another U+FEFF: that one is a character of the entity,
/// which the parser would take for the byte order mark.
fn decode(mut bytes: Vec<u8>) -> Result<String, String> {
    let sniffed = sniff_xml_encoding(&bytes);
    let from_bytes = match sniffed.byte_order_guess {
        None => None,
        Some(guess) => Some(guess.supported_encoding().ok_or_else(|| {
            let family = match guess {
                ByteOrderGuess::Ebcdic => "EBCDIC",
                _ => "UTF-32",
            };
            format!("it is in {family}, which is not supported")
        })?),
    };
    let declared = match (&sniffed.declared_label, sniffed.declared_encoding) {
        (Some(label), None) => return Err(format!("the encoding `{label}` is not supported")),
        (Some(label), Some(encoding)) => Some((label, encoding)),
        (None, _) => None,
    };
    // "it is a fatal error for an entity including an encoding declaration to be presented to the
    // XML processor in an encoding other than that named in the declaration". What the bytes tell
    // is UTF-16 or not: `ucs-2` and `unicode` name it as `UTF-16` does, without a byte order. A byte
    // order mark that is not of UTF-16 is that of UTF-8, and tells that, too.
    let is_marked_utf8 = sniffed.bom_len > 0 && !from_bytes.is_some_and(is_utf16);
    if let Some((label, encoding)) = declared
        && (is_utf16(encoding) != from_bytes.is_some_and(is_utf16)
            || is_marked_utf8 && encoding != Encoding::Utf8)
    {
        return Err(format!(
            "its text declaration names the encoding `{label}`, which it is not in"
        ));
    }
    let encoding = match from_bytes {
        Some(encoding) if is_utf16(encoding) => encoding,
        _ => declared.map_or(Encoding::Utf8, |(_, encoding)| encoding),
    };
    let content = bytes.get(sniffed.bom_len..).unwrap_or_default();
    if encoding == Encoding::Utf8 {
        if !content.starts_with("\u{feff}".as_bytes()) {
            bytes.drain(..sniffed.bom_len);
        }
        return String::from_utf8(bytes).map_err(|error| error.to_string());
    }
    let mut text = String::with_capacity(content.len());
    encoding
        .new_decoder()
        .decode_to_string(content, &mut text, true)
        .map_err(|error| error.to_string())?;
    if text.starts_with('\u{feff}') {
        text.insert(0, '\u{feff}');
    }
    Ok(text)
}

const fn is_utf16(encoding: Encoding) -> bool {
    matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deny_resolver_refuses_everything() {
        let request = ResolveRequest {
            kind: ExternalKind::Subset,
            name: None,
            public_id: None,
            system_id: "x.dtd",
            base: None,
        };
        assert_eq!(
            DenyExternalEntities.resolve(&request),
            Err(ResolverError::Denied)
        );
    }

    #[test]
    fn memory_resolver_prefers_the_public_identifier() {
        let mut resolver = MemoryResolver::new()
            .with("-//X//DTD//EN", "public")
            .with("x.dtd", "system");
        let request = ResolveRequest {
            kind: ExternalKind::Subset,
            name: None,
            public_id: Some("-//X//DTD//EN"),
            system_id: "x.dtd",
            base: None,
        };
        assert_eq!(
            resolver.resolve(&request).map(|entity| entity.text),
            Ok("public".to_owned())
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_symlink_inside_root_pointing_outside_is_refused_not_followed() {
        // `locate`/`normalize_relative` only collapse `.`/`..` lexically in the *requested*
        // path string; a symlink placed inside `root` that points elsewhere on disk bypasses
        // that check entirely unless the actual read path is also verified against the root
        // after the OS resolves every symlink.
        use std::os::unix::fs::symlink;

        let base = std::env::temp_dir().join(format!(
            "oxixml-dtd-resolver-escape-{}-{}",
            std::process::id(),
            line!()
        ));
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).expect("create the root directory");
        std::fs::create_dir_all(&outside).expect("create the outside directory");
        std::fs::write(outside.join("secret.dtd"), "TOP SECRET OUTSIDE ROOT")
            .expect("write the file outside root");
        symlink(outside.join("secret.dtd"), root.join("escape.dtd"))
            .expect("create the escaping symlink");

        let mut resolver = FilesystemResolver::new(&root);
        let request = ResolveRequest {
            kind: ExternalKind::Subset,
            name: None,
            public_id: None,
            system_id: "escape.dtd",
            base: None,
        };
        let error = resolver
            .resolve(&request)
            .expect_err("a symlink escaping the root must be refused, not followed");
        assert!(matches!(error, ResolverError::Unavailable(_)), "{error:?}");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    #[cfg(unix)]
    fn a_symlink_that_stays_inside_root_still_resolves() {
        // The containment check must reject an escape without also rejecting the common,
        // entirely legitimate case of a symlink that happens to stay inside the root (shared
        // DTD directories built by unpacking archives commonly contain exactly this shape).
        use std::os::unix::fs::symlink;

        let base = std::env::temp_dir().join(format!(
            "oxixml-dtd-resolver-inroot-{}-{}",
            std::process::id(),
            line!()
        ));
        // Canonicalized up front so the assertions below compare like with like even on a
        // platform (macOS) where the system temporary directory is itself reached through a
        // symlink (`/var` -> `/private/var`) — the resolver canonicalizes its own root
        // internally regardless, so this only sharpens what the test expects.
        std::fs::create_dir_all(&base).expect("create the base directory");
        let base = std::fs::canonicalize(&base).expect("canonicalize the base directory");
        let root = base.join("root");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).expect("create the nested directory");
        std::fs::write(nested.join("real.dtd"), "<!ELEMENT a EMPTY>").expect("write the real file");
        symlink(nested.join("real.dtd"), root.join("alias.dtd"))
            .expect("create the in-root symlink");

        let mut resolver = FilesystemResolver::new(&root);
        let request = ResolveRequest {
            kind: ExternalKind::Subset,
            name: None,
            public_id: None,
            system_id: "alias.dtd",
            base: None,
        };
        let resolved = resolver
            .resolve(&request)
            .expect("a symlink that stays inside the root must still resolve");
        assert_eq!(resolved.text, "<!ELEMENT a EMPTY>");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn filesystem_resolver_refuses_to_escape_its_root() {
        let resolver = FilesystemResolver::new("/srv/dtds");
        assert_eq!(resolver.locate("../../etc/passwd", None), None);
        assert_eq!(resolver.locate("http://example.invalid/x", None), None);
        assert_eq!(
            resolver.locate("common.ent", Some("sub/main.dtd")),
            Some(PathBuf::from("sub/common.ent"))
        );
    }

    #[test]
    fn utf16_input_is_decoded() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend_from_slice(&[b'a', 0, b'b', 0]);
        assert_eq!(decode(bytes), Ok("ab".to_owned()));
        assert_eq!(decode(b"\xEF\xBB\xBFab".to_vec()), Ok("ab".to_owned()));
    }

    /// Only the first U+FEFF is a byte order mark (XML 1.0 §4.3.3): of what this returns the parser
    /// takes it off, and leaves the character.
    #[test]
    fn a_second_byte_order_mark_is_a_character_of_the_entity() {
        let text = "\u{feff}\u{feff}ab";
        let utf16: Vec<u16> = text.encode_utf16().collect();
        for bytes in [
            text.as_bytes().to_vec(),
            utf16.iter().copied().flat_map(u16::to_le_bytes).collect(),
            utf16.iter().copied().flat_map(u16::to_be_bytes).collect(),
        ] {
            assert_eq!(decode(bytes), Ok(text.to_owned()));
        }
    }

    /// XML 1.0 §4.3.3: "parsed entities which are stored in an encoding other than UTF-8 or UTF-16
    /// MUST begin with a text declaration containing an encoding declaration", and it is a fatal
    /// error for an entity to be in another encoding than the one it declares.
    #[test]
    fn a_text_declaration_names_the_encoding() {
        let entity = |label: &str, content: &[u8]| {
            let mut bytes = format!("<?xml encoding='{label}'?>").into_bytes();
            bytes.extend_from_slice(content);
            decode(bytes).map(|text| text.split_once("?>").map(|(_, rest)| rest.to_owned()))
        };
        for (label, content, text) in [
            ("ISO-8859-1", &b"caf\xE9"[..], "café"),
            ("iso-8859-2", b"\xB3", "ł"),
            ("Shift_JIS", b"\x82\xA0", "あ"),
            ("EUC-JP", b"\xA4\xA2", "あ"),
            ("UTF-8", "あ".as_bytes(), "あ"),
        ] {
            assert_eq!(entity(label, content), Ok(Some(text.to_owned())), "{label}");
        }
        for label in ["UTF-16", "UTF-16LE", "x-unheard-of"] {
            let error = entity(label, b"a").expect_err(label);
            assert!(error.contains(label), "{error}");
        }
        // A byte order mark of UTF-8 does not go with another encoding, though it does without one.
        let marked =
            |label: &str| decode(format!("\u{feff}<?xml encoding='{label}'?>é").into_bytes());
        assert_eq!(marked("utf-8"), Ok("<?xml encoding='utf-8'?>é".to_owned()));
        for label in ["ISO-8859-1", "Shift_JIS", "UTF-16"] {
            let error = marked(label).expect_err(label);
            assert!(error.contains(label), "{error}");
        }
        assert!(entity("UTF-8", b"\xE9").is_err());
        assert!(decode(b"caf\xE9".to_vec()).is_err());

        let utf16 = |label: &str| {
            let text = format!("\u{feff}<?xml encoding='{label}'?>é");
            decode(text.encode_utf16().flat_map(u16::to_be_bytes).collect())
        };
        assert_eq!(utf16("UTF-16"), Ok("<?xml encoding='UTF-16'?>é".to_owned()));
        assert!(utf16("ISO-8859-1").is_err());
        // UTF-32 and EBCDIC, by their first four bytes (Appendix F.1).
        assert!(decode(vec![0, 0, 0xFE, 0xFF, 0, 0, 0, b'a']).is_err());
        assert!(decode(vec![0x4C, 0x6F, 0xA7, 0x94]).is_err());
    }
}
