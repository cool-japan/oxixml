//! [`FileResolver`] — documents, stylesheet modules and texts read from one directory.

use super::Resolver;
use oxixml_encoding::{Encoding, sniff_xml_encoding};
use oxixml_infoset::{
    DEFAULT_MAX_ENTITY_BYTES, ExternalEntity, ExternalEntityError, ExternalEntityResolver, NodeRef,
    ParseOptions, Tree,
};
use oxixml_xpath::ResourceError;
use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf, PrefixComponent};
use std::sync::Mutex;

/// A resolver that reads from a directory on the local filesystem, and from nowhere else.
///
/// An application opts into filesystem access by constructing one; nothing in this crate does
/// so on its own.
///
/// # What can be reached
///
/// A reference is a relative path, an absolute path, or a `file:` URI ([RFC 8089]) with no host
/// or the host `localhost`. It is percent-decoded, its `.` and `..` segments are resolved, and a
/// relative one is taken to be relative to the directory; what results is opened only when the
/// file it names — with every symbolic link on the way followed — lies in the directory. So
/// `/etc/passwd`, `file:///etc/passwd`, `../../etc/passwd`, `%2e%2e/%2e%2e/etc/passwd` and a
/// symbolic link to any of them all name nothing, for `document()`, `doc()`, `unparsed-text()`,
/// `xsl:include` and `xsl:import` alike, and so does every URI of another scheme.
///
/// The check is made on names, before the file is opened. It confines what a *stylesheet* can
/// ask for; it is no defence against another process that swaps a directory for a symbolic link
/// at the same moment.
///
/// # Examples
///
/// ```
/// use oxixml_xslt::{FileResolver, Resolver};
///
/// let directory = std::env::temp_dir().join(format!("oxixml-doc-{}", std::process::id()));
/// std::fs::create_dir_all(directory.join("styles"))?;
/// std::fs::write(directory.join("styles/a.xml"), "<a/>")?;
/// std::fs::write(directory.join("private.xml"), "<b/>")?;
///
/// let resolver = FileResolver::new(directory.join("styles"));
/// assert!(resolver.document("a.xml").is_some());
/// assert!(resolver.document("../private.xml").is_none());
/// # std::fs::remove_dir_all(&directory)?;
/// # Ok::<(), std::io::Error>(())
/// ```
///
/// [RFC 8089]: https://www.rfc-editor.org/rfc/rfc8089
#[derive(Debug)]
pub struct FileResolver {
    root: PathBuf,
    confined: bool,
    external_entities: bool,
    cache: Mutex<HashMap<String, Result<Tree, ResourceError>>>,
}

/// A file a reference was found to name.
struct Located {
    /// The path to open.
    path: PathBuf,
    /// The document URI of what is read from it.
    uri: String,
}

impl FileResolver {
    /// A resolver that serves what is in `directory`, and refuses everything else.
    #[must_use]
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            root: directory.into(),
            confined: true,
            external_entities: false,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// A resolver that takes a relative reference to be relative to `directory` but serves
    /// *any* file the process may read.
    ///
    /// This is what a command-line tool wants, whose stylesheet has no authority its caller
    /// lacks. It is not safe for a stylesheet, or for a source document whose content a
    /// stylesheet passes to `document()`, that comes from anybody else.
    #[must_use]
    pub fn unconfined(directory: impl Into<PathBuf>) -> Self {
        Self {
            confined: false,
            ..Self::new(directory)
        }
    }

    /// Reads the external entities a document or stylesheet module refers to, and the external
    /// subset of its document type declaration, under the same confinement.
    ///
    /// Without it, a reference to an external entity makes the document one that is not
    /// well-formed, and an external subset is not read. Parameter entities count as entities here.
    /// A system identifier is relative to the document or entity that declares it
    /// ([XML 1.0 §4.2.2]), and a single entity may hold [`DEFAULT_MAX_ENTITY_BYTES`] octets.
    ///
    /// [XML 1.0 §4.2.2]: https://www.w3.org/TR/xml/#sec-external-ent
    #[must_use]
    pub const fn with_external_entities(mut self) -> Self {
        self.external_entities = true;
        self
    }

    /// The file `reference` names, or why there is none to open.
    fn locate(&self, reference: &str) -> Result<Located, ResourceError> {
        let named = local_path(reference).map_err(ResourceError::refused)?;
        // Both sides are made absolute, so that a directory given as `styles` and a base URI
        // built from its absolute path speak of the same place.
        // The empty path, which is what `Path::parent` makes of a bare file name, is the current
        // directory.
        let root = match self.root.as_os_str().is_empty() {
            true => Path::new("."),
            false => &self.root,
        };
        let root = std::path::absolute(root).map_err(|error| unreadable(&error))?;
        let root = normalize(&root);
        let lexical = normalize(&root.join(named));
        let uri = file_uri(&lexical);
        if !self.confined {
            return match lexical.is_file() {
                true => Ok(Located { path: lexical, uri }),
                false => Err(ResourceError::NotFound),
            };
        }
        let outside = || ResourceError::refused("it is outside the directory of the resolver");
        let real_root = root.canonicalize().map_err(|error| unreadable(&error))?;
        // On Windows, looking for a file on another machine already talks to that machine.
        let named_volume = volume(&lexical);
        if named_volume != volume(&root) && named_volume != volume(&real_root) {
            return Err(outside());
        }
        // Whether a file outside the directory exists is not the stylesheet's business either, so
        // the answer for one does not depend on it.
        let Ok(path) = lexical.canonicalize() else {
            return match leads_into(&lexical, &real_root) {
                true => Err(ResourceError::NotFound),
                false => Err(outside()),
            };
        };
        if !path.starts_with(&real_root) {
            return Err(outside());
        }
        match path.is_file() {
            true => Ok(Located { path, uri }),
            false => Err(ResourceError::NotFound),
        }
    }

    fn tree_for(&self, uri: &str) -> Result<Tree, ResourceError> {
        if let Ok(cache) = self.cache.lock()
            && let Some(entry) = cache.get(uri)
        {
            return entry.clone();
        }
        let parsed = self.locate(uri).and_then(|located| self.parse(&located));
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(uri.to_owned(), parsed.clone());
        }
        parsed
    }

    fn parse(&self, located: &Located) -> Result<Tree, ResourceError> {
        let bytes = std::fs::read(&located.path).map_err(|error| unreadable(&error))?;
        let text = xml_text(&bytes)?;
        // The positions cost a pass over the text, and are what lets an error in a module and a
        // node of a result tell where they come from.
        let options = ParseOptions::default()
            .document_uri(located.uri.clone())
            .record_source_positions(true)
            .read_external_subset(self.external_entities);
        match self.external_entities {
            false => Tree::parse_str_with(&text, options),
            true => {
                let mut entities = Entities { files: self };
                Tree::parse_str_with_resolver(&text, options, &mut entities)
            }
        }
        .map_err(|error| ResourceError::not_well_formed(&*located.uri, &error))
    }
}

impl Resolver for FileResolver {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.document_result(uri).ok()
    }

    fn unparsed_text(&self, uri: &str, encoding: Option<&str>) -> Option<String> {
        self.unparsed_text_result(uri, encoding).ok()
    }

    fn document_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        self.tree_for(uri).map(|tree| tree.root())
    }

    fn stylesheet_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        self.document_result(uri)
    }

    fn unparsed_text_result(
        &self,
        uri: &str,
        encoding: Option<&str>,
    ) -> Result<String, ResourceError> {
        let located = self.locate(uri)?;
        let bytes = std::fs::read(&located.path).map_err(|error| unreadable(&error))?;
        plain_text(&bytes, encoding)
    }
}

/// The external entities of one document, read through the resolver that read the document.
struct Entities<'a> {
    files: &'a FileResolver,
}

impl ExternalEntityResolver for Entities<'_> {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        let failed = |error: ResourceError| ExternalEntityError::Io {
            system_id: entity.system_id.to_owned(),
            source: std::io::Error::other(error),
        };
        // A declaration in the external subset, or in a parameter entity, is relative to that.
        let uri = super::resolve_uri(entity.system_id, entity.base_uri);
        let located = self.files.locate(&uri).map_err(failed)?;
        // No more is read than it takes to see that the entity is too large.
        let mut bytes = Vec::new();
        std::fs::File::open(&located.path)
            .and_then(|file| {
                let most = u64::try_from(DEFAULT_MAX_ENTITY_BYTES).unwrap_or(u64::MAX);
                file.take(most.saturating_add(1)).read_to_end(&mut bytes)
            })
            .map_err(|error| failed(unreadable(&error)))?;
        if bytes.len() > DEFAULT_MAX_ENTITY_BYTES {
            return Err(ExternalEntityError::TooLarge {
                system_id: entity.system_id.to_owned(),
                limit: DEFAULT_MAX_ENTITY_BYTES,
            });
        }
        xml_text(&bytes).map(Some).map_err(failed)
    }
}

fn unreadable(error: &std::io::Error) -> ResourceError {
    ResourceError::Unreadable {
        message: error.to_string(),
    }
}

/// The characters of an XML entity, in the encoding its byte order mark or its declaration names
/// and in UTF-8 without either
/// ([XML 1.0 §4.3.3](https://www.w3.org/TR/xml/#charencoding)).
fn xml_text(bytes: &[u8]) -> Result<String, ResourceError> {
    let sniffed = sniff_xml_encoding(bytes);
    if let (Some(label), None) = (&sniffed.declared_label, sniffed.declared_encoding) {
        return Err(ResourceError::UnsupportedEncoding {
            encoding: label.clone(),
        });
    }
    let content = bytes.get(sniffed.bom_len..).unwrap_or_default();
    decode(content, sniffed.best_effort_encoding()).ok_or(ResourceError::InvalidOctets)
}

/// The characters of a text resource, by the rules of
/// [F&O 3.1 §14.6.5](https://www.w3.org/TR/xpath-functions-31/#func-unparsed-text): nothing
/// outside the resource gives its encoding here, so the one the caller named is used, and UTF-8
/// when there is none. A byte order mark that says otherwise is believed: it is in the resource,
/// and no other encoding begins with those octets.
fn plain_text(bytes: &[u8], encoding: Option<&str>) -> Result<String, ResourceError> {
    let marked = oxixml_encoding::detect_bom(bytes);
    let requested =
        match encoding {
            Some(label) => Some(Encoding::for_label(label).ok_or_else(|| {
                ResourceError::UnsupportedEncoding {
                    encoding: label.to_owned(),
                }
            })?),
            None => None,
        };
    let (encoding, skipped) = match (marked, requested) {
        (Some((found, length)), _) => (found, length),
        (None, Some(requested)) => (requested, 0),
        (None, None) => (Encoding::Utf8, 0),
    };
    let content = bytes.get(skipped..).unwrap_or_default();
    decode(content, encoding).ok_or(match (marked, requested) {
        // `FOUT1190` is also for an encoding that cannot be determined: nothing named one, and
        // UTF-8 it is not.
        (None, None) => ResourceError::UnknownEncoding,
        _ => ResourceError::InvalidOctets,
    })
}

fn decode(bytes: &[u8], encoding: Encoding) -> Option<String> {
    let mut text = String::with_capacity(bytes.len());
    encoding
        .new_decoder()
        .decode_to_string(bytes, &mut text, true)
        .ok()?;
    Some(text)
}

/// The path a reference denotes on this machine, percent-decoded and without its query and
/// fragment.
fn local_path(reference: &str) -> Result<PathBuf, &'static str> {
    let path = match scheme_of(reference) {
        None => reference,
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("file") => {
            match rest.strip_prefix("//") {
                // `file:/a/b`, the minimal form of RFC 8089 Appendix B.
                None => rest,
                Some(after) => {
                    let (host, path) = after.split_at(after.find('/').unwrap_or(after.len()));
                    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                        return Err("it is a `file:` URI of another machine");
                    }
                    path
                }
            }
        }
        Some(_) => return Err("only `file:` URIs and paths are served"),
    };
    let path = path.split(['#', '?']).next().unwrap_or(path);
    let decoded = percent_decode(path);
    if decoded.is_empty() {
        return Err("it names no file");
    }
    // RFC 8089 Appendix E.2 writes the drive of a DOS path after a slash, `file:///c:/a`.
    let decoded = match decoded.strip_prefix('/') {
        Some(rest) if cfg!(windows) && rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => decoded.as_str(),
    };
    Ok(PathBuf::from(decoded))
}

/// Splits a URI scheme from what follows its `:`. A single letter is a DOS drive rather than a
/// scheme, and a `:` that is not preceded by a scheme's characters is part of a path.
fn scheme_of(reference: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = reference.split_once(':')?;
    let is_scheme = scheme.len() > 1
        && scheme.starts_with(|first: char| first.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    is_scheme.then_some((scheme, rest))
}

/// The drive or share a path begins with, where paths have one.
fn volume(path: &Path) -> Option<PrefixComponent<'_>> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => Some(prefix),
        _ => None,
    }
}

/// Whether `path`, which cannot be resolved as a whole, is in `real_root` as far as it can be.
///
/// A symbolic link that leads nowhere is not followed any further: where it points would be told
/// apart from a link to a file that exists.
fn leads_into(path: &Path, real_root: &Path) -> bool {
    for ancestor in path.ancestors() {
        if let Ok(real) = ancestor.canonicalize() {
            return real.starts_with(real_root);
        }
        if ancestor.is_symlink() {
            return false;
        }
    }
    false
}

/// Resolves the `.` and `..` components of an absolute path by name, the way RFC 3986 §5.2.4
/// removes the dot segments of a URI: `..` above the root stays at the root.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The `file:` URI of an absolute path, with every octet a path segment may not hold
/// ([RFC 3986 §3.3](https://www.rfc-editor.org/rfc/rfc3986#section-3.3)) percent-encoded.
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for component in path.components() {
        let text = match component {
            Component::Prefix(_) | Component::Normal(_) => component.as_os_str().to_string_lossy(),
            _ => continue,
        };
        uri.push('/');
        for &byte in text.as_bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => uri.push(char::from(byte)),
                b'-' | b'.' | b'_' | b'~' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*'
                | b'+' | b',' | b';' | b'=' | b':' | b'@' => uri.push(char::from(byte)),
                other => uri.push_str(&format!("%{other:02X}")),
            }
        }
    }
    uri
}

/// Undoes the percent-encoding a URI applies to a path.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let digit = |at: usize| {
            bytes
                .get(at)
                .and_then(|&byte| char::from(byte).to_digit(16))
        };
        if byte == b'%'
            && let (Some(high), Some(low)) = (digit(index + 1), digit(index + 2))
            && let Ok(decoded) = u8::try_from(high * 16 + low)
        {
            out.push(decoded);
            index += 3;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_escapes_are_decoded() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
        // An escape at the very end of the text is one too.
        assert_eq!(percent_decode("a%2e"), "a.");
        assert_eq!(percent_decode("a%2"), "a%2");
    }

    #[test]
    fn only_paths_and_local_file_uris_are_paths() {
        assert_eq!(local_path("a/b.xml#x"), Ok(PathBuf::from("a/b.xml")));
        assert_eq!(local_path("file:/a%20b"), Ok(PathBuf::from("/a b")));
        assert_eq!(local_path("file:///a?q"), Ok(PathBuf::from("/a")));
        assert_eq!(local_path("dir/a:b"), Ok(PathBuf::from("dir/a:b")));
        assert!(local_path("file://host/a").is_err());
        assert!(local_path("http://example.com/a").is_err());
        assert!(local_path("").is_err());
        assert!(local_path("#fragment").is_err());
    }

    #[test]
    fn dot_segments_are_removed_by_name() {
        assert_eq!(normalize(Path::new("/a/./b/../c")), PathBuf::from("/a/c"));
        assert_eq!(normalize(Path::new("/../../a")), PathBuf::from("/a"));
    }
}
