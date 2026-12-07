//! Reading command-line input (honoring the `-` = stdin convention every subcommand shares) and
//! deriving a `file:` base URI from a real path.

use std::io::{self, Read, Write};
use std::path::Path;

/// The path argument that means "read from stdin".
pub const STDIN: &str = "-";

/// Reads `path` as bytes: `stdin` verbatim when `path` is [`STDIN`], the named file otherwise.
///
/// # Errors
///
/// Any [`io::Error`] the underlying read raises.
pub fn read_bytes(path: &str, stdin: &mut dyn Read) -> io::Result<Vec<u8>> {
    if path == STDIN {
        let mut buffer = Vec::new();
        stdin.read_to_end(&mut buffer)?;
        Ok(buffer)
    } else {
        std::fs::read(path)
    }
}

/// Reads `path` as UTF-8 text: `stdin` verbatim when `path` is [`STDIN`], the named file
/// otherwise.
///
/// # Errors
///
/// Any [`io::Error`] the underlying read raises, including [`io::ErrorKind::InvalidData`] when
/// the bytes are not valid UTF-8.
pub fn read_string(path: &str, stdin: &mut dyn Read) -> io::Result<String> {
    let bytes = read_bytes(path, stdin)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Reads `path` as an XML document, as [`read_bytes`] does, and returns its text: UTF-8 as it
/// stands, and a document in any other encoding — named by its byte order mark or by its XML
/// declaration — decoded, so that every command reads a document as the parser reading its bytes
/// would.
///
/// A declaration that contradicts the encoding the bytes are in is refused (XML 1.0 §4.3.3): one
/// naming UTF-16 in a document read one byte per character, which an entity in UTF-16, beginning
/// with its byte order mark, never is; and one naming another encoding than the byte order mark
/// of the document.
///
/// # Errors
///
/// Any [`io::Error`] the underlying read raises, and [`io::ErrorKind::InvalidData`] when the
/// bytes do not decode in the document's encoding or do not match its declaration.
pub fn read_xml_text(path: &str, stdin: &mut dyn Read) -> io::Result<String> {
    xml_text(read_bytes(path, stdin)?)
}

/// An [`io::ErrorKind::InvalidData`] error saying `message`.
fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// The text of the XML document `bytes`; see [`read_xml_text`].
fn xml_text(bytes: Vec<u8>) -> io::Result<String> {
    use oxixml_xml::encoding::{DetectedEncoding, decode, detect_encoding};

    let detected = detect_encoding(&bytes);
    let text = match detected {
        Some(
            found @ (DetectedEncoding::Utf16LeBom
            | DetectedEncoding::Utf16BeBom
            | DetectedEncoding::Utf16LeLike
            | DetectedEncoding::Utf16BeLike),
        ) => decode(
            bytes.get(found.bom_len()..).unwrap_or_default(),
            found.encoding(),
        )
        .map_err(|error| invalid_data(error.to_string()))?
        .into_owned(),
        Some(DetectedEncoding::Utf8Bom) => {
            String::from_utf8(bytes).map_err(|error| invalid_data(error.to_string()))?
        }
        Some(DetectedEncoding::AsciiCompatible) | None => return declared_text(bytes),
    };
    // The byte order mark, or UTF-16's first characters, decided the encoding: a declaration must
    // name that encoding, if it names one.
    let mut reader = oxixml_xml::reader::Reader::from_str(&text);
    if let Ok(oxixml_xml::events::Event::Decl(declaration)) = reader.read_event()
        && let Some(declared) = declaration.encoder()
        && let Some(found) = detected
        && family(declared.name()) != family(found.encoding().name())
    {
        return Err(invalid_data(format!(
            "the XML declaration names {}, but the document is in {}",
            declared.name(),
            found.encoding().name()
        )));
    }
    Ok(text)
}

/// The encoding named `name`, with the two byte orders of UTF-16 taken for one: a declaration
/// names UTF-16, and the byte order mark says which.
fn family(name: &str) -> &str {
    if name.starts_with("UTF-16") {
        "UTF-16"
    } else {
        name
    }
}

/// The text of the XML document `bytes`, with neither a byte order mark nor UTF-16's first
/// characters: in the encoding its XML declaration names, UTF-8 when it names none.
fn declared_text(bytes: Vec<u8>) -> io::Result<String> {
    use oxixml_xml::events::Event;

    let mut reader = oxixml_xml::reader::Reader::from_reader(bytes.as_slice());
    let mut buffer = Vec::new();
    // Reading the first event settles the encoding: the XML declaration, if there is one. What
    // decides is the encoding its label names, not how the label is spelt: `UTF-16LE`, `ucs-2`
    // and `unicode` name UTF-16 as `UTF-16` does.
    let declared_utf16 = match reader.read_event_into(&mut buffer) {
        Ok(Event::Decl(declaration)) => declaration
            .encoder()
            .filter(|encoding| family(encoding.name()) == "UTF-16")
            .and_then(|_| declaration.encoding())
            .and_then(Result::ok)
            .map(|label| String::from_utf8_lossy(&label).into_owned()),
        _ => None,
    };
    let decoder = reader.decoder();
    if decoder.encoding().name() == "UTF-8" {
        if let Some(label) = declared_utf16 {
            return Err(invalid_data(format!(
                "the XML declaration names {label}, a UTF-16 encoding, but the document is not in \
                 UTF-16: it has no UTF-16 byte order mark"
            )));
        }
        return String::from_utf8(bytes).map_err(|error| invalid_data(error.to_string()));
    }
    let text = decoder
        .decode(&bytes)
        .map_err(|error| invalid_data(error.to_string()))?;
    Ok(text.into_owned())
}

/// The label used in diagnostics and error messages for `path`: `<stdin>` for [`STDIN`], the
/// path itself otherwise.
#[must_use]
pub fn display_path(path: &str) -> &str {
    if path == STDIN { "<stdin>" } else { path }
}

/// Writes `output`'s bytes to `path`: the named file when `path` is `Some`, `stdout` otherwise.
///
/// # Errors
///
/// Any [`io::Error`] the underlying write raises.
pub fn write_output(path: Option<&str>, output: &[u8], stdout: &mut dyn Write) -> io::Result<()> {
    match path {
        Some(path) => std::fs::write(path, output),
        None => stdout.write_all(output),
    }
}

/// Derives a `file:` base URI for `path`, for resolving relative references inside the document
/// it names. Returns `None` for [`STDIN`] (there is nothing to resolve against) and for a path
/// whose absolute form cannot be computed.
#[must_use]
pub fn file_base_uri(path: &str) -> Option<String> {
    if path == STDIN {
        return None;
    }
    let absolute = std::path::absolute(Path::new(path)).ok()?;
    Some(path_to_file_uri(&absolute))
}

/// Renders an absolute filesystem path as a `file:` URI, percent-encoding the handful of octets
/// that are not allowed unescaped in a URI path segment.
#[must_use]
pub fn path_to_file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for component in path.components() {
        let text = component.as_os_str().to_string_lossy();
        if text == "/" {
            continue;
        }
        uri.push('/');
        for byte in text.as_bytes().iter().copied() {
            match byte {
                b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'-'
                | b'_'
                | b'.'
                | b'~'
                | b'/'
                | b':' => uri.push(byte as char),
                other => uri.push_str(&format!("%{other:02X}")),
            }
        }
    }
    uri
}

/// The directory a path lives in, as a string usable as a resolver root — `.` for a bare file
/// name and for [`STDIN`].
#[must_use]
pub fn parent_dir(path: &str) -> String {
    if path == STDIN {
        return ".".to_owned();
    }
    Path::new(path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(
            || ".".to_owned(),
            |parent| parent.to_string_lossy().into_owned(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdin_reads_from_the_provided_reader() {
        let mut input: &[u8] = b"hello";
        let bytes = read_bytes(STDIN, &mut input).expect("reads");
        assert_eq!(bytes, b"hello");
    }

    #[test]
    fn a_real_path_is_read_from_disk() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "oxixml-cli-io-util-test-{}.txt",
            std::process::id()
        ));
        std::fs::write(&path, b"disk").expect("write temp file");
        let mut input: &[u8] = &[];
        let bytes = read_bytes(path.to_str().expect("utf8 path"), &mut input).expect("reads");
        assert_eq!(bytes, b"disk");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn display_path_labels_stdin() {
        assert_eq!(display_path(STDIN), "<stdin>");
        assert_eq!(display_path("a.xml"), "a.xml");
    }

    #[test]
    fn file_base_uri_is_none_for_stdin() {
        assert_eq!(file_base_uri(STDIN), None);
    }

    #[test]
    fn file_base_uri_starts_with_the_file_scheme() {
        let uri = file_base_uri("a.xml").expect("resolvable");
        assert!(uri.starts_with("file:///"), "{uri}");
        assert!(uri.ends_with("a.xml"), "{uri}");
    }

    #[test]
    fn parent_dir_of_a_bare_name_is_the_current_directory() {
        assert_eq!(parent_dir("a.xml"), ".");
        assert_eq!(parent_dir(STDIN), ".");
    }

    #[test]
    fn parent_dir_of_a_nested_path_is_its_directory() {
        assert_eq!(parent_dir("dir/a.xml"), "dir");
    }
}
