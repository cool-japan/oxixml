//! The `encoding` of a result: which characters it has, and the bytes of a result in it.

use crate::error::{XsltError, XsltResult};
use crate::names::XmlText as _;
use crate::output::{OutputMethod, OutputProperties};
use oxixml_encoding::{Encoding, encode_from_utf8};

/// The encoding that the `encoding` parameter names, if this processor has it.
pub(crate) fn output_encoding(name: &str) -> Option<Encoding> {
    Encoding::for_label(match name.xml_trim() {
        // Not a label of the WHATWG standard, but written often enough.
        name if name.eq_ignore_ascii_case("utf16") => "utf-16",
        name => name,
    })
}

/// The characters that can be written as they are. For any other one, a character reference has
/// to stand in the content of a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repertoire {
    /// All of them.
    Unicode,
    /// Those up to and including this one.
    UpTo(char),
    /// Those that a legacy encoding has.
    Of(Encoding),
}

impl Repertoire {
    /// The characters of the encoding `name`. An encoding that is not known refuses none here: it
    /// is an error of its own, `SESU0007`.
    pub(crate) fn of(name: &str) -> Self {
        match output_encoding(name) {
            None | Some(Encoding::Utf8 | Encoding::Utf16Le | Encoding::Utf16Be) => Self::Unicode,
            Some(Encoding::Ascii) => Self::UpTo('\u{7f}'),
            Some(Encoding::Latin1) => Self::UpTo('\u{ff}'),
            Some(encoding) => Self::Of(encoding),
        }
    }

    /// Whether `character` is one of them.
    pub(crate) fn has(self, character: char) -> bool {
        match self {
            Self::Unicode => true,
            Self::UpTo(last) => character <= last,
            Self::Of(encoding) => {
                // These are the same in every encoding.
                matches!(character, ' '..='~' | '\t' | '\n' | '\r') || is_kept(character, encoding)
            }
        }
    }
}

/// Whether who reads `character` in `encoding` gets the same character.
///
/// An encoder may write one for which the encoding has only something similar. Those of the WHATWG
/// standard write a yen sign, U+00A5, in Shift_JIS and EUC-JP as the byte of a backslash, which
/// has the shape of a yen sign in many Japanese fonts, and the minus sign U+2212 as a full-width
/// hyphen. An XML parser reads the backslash and the hyphen.
fn is_kept(character: char, encoding: Encoding) -> bool {
    let mut buffer = [0; 4];
    let text = character.encode_utf8(&mut buffer);
    let mut bytes = Vec::new();
    encode_from_utf8(text, encoding, &mut bytes).is_ok() && is_read_as(&bytes, encoding, text)
}

/// Whether `bytes`, read in `encoding`, are `text`.
fn is_read_as(bytes: &[u8], encoding: Encoding, mut text: &str) -> bool {
    let mut decoder = encoding.new_decoder();
    let mut read = String::new();
    let mut pieces = bytes.chunks(4096).peekable();
    while let Some(piece) = pieces.next() {
        read.clear();
        let is_last = pieces.peek().is_none();
        let decoded = decoder.decode_to_string(piece, &mut read, is_last);
        match text.strip_prefix(read.as_str()) {
            Some(rest) if decoded.is_ok() => text = rest,
            _ => return false,
        }
    }
    text.is_empty()
}

impl OutputProperties {
    /// The bytes of `text`, a result that was written with these properties, in its
    /// [`encoding`](Self::encoding).
    ///
    /// A result is a string, whatever encoding the stylesheet asks for, and its XML declaration
    /// names that encoding. A program that writes the result to a file, or sends it, has to use
    /// it.
    ///
    /// The result in UTF-16 begins with a byte order mark, as XML requires (XML 1.0 §4.3.3), and is
    /// little-endian. The names `UTF-16LE` and `UTF-16BE` say what the order is; there, as in
    /// UTF-8, only [`byte_order_mark`](Self::byte_order_mark) puts a mark into the text.
    ///
    /// In a result of the `text` method, Shift_JIS and EUC-JP have the byte of a backslash for a yen
    /// sign, U+00A5, as the WHATWG standard has it: Japanese fonts show it as a yen sign. The other
    /// methods write a character reference, since a parser would read a backslash.
    ///
    /// # Errors
    ///
    /// - `SERE0008`: the encoding does not have a character of the text. In the content of an
    ///   element or attribute a character reference stands for it already, so it is where there can
    ///   be none: in a name, a comment, a processing instruction, or anywhere in a result of the
    ///   `text` method.
    /// - `SESU0007`: the encoding is not known.
    ///
    /// # Examples
    ///
    /// ```
    /// use oxixml_infoset::Tree;
    /// use oxixml_xslt::{Parameters, Stylesheet};
    ///
    /// let compiled = Stylesheet::compile_str(
    ///     "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
    ///        <xsl:output encoding='ISO-8859-1' omit-xml-declaration='yes'/>\
    ///        <xsl:template match='/'><price>caf\u{e9}: 3 \u{20ac}</price></xsl:template>\
    ///      </xsl:stylesheet>",
    /// )?;
    /// let result = compiled.transform_with(&Tree::parse_str("<a/>")?.root(), &Parameters::new())?;
    /// assert_eq!(result.as_str(), "<price>caf\u{e9}: 3 &#8364;</price>");
    /// assert_eq!(
    ///     result.output_properties().encode(result.as_str())?,
    ///     b"<price>caf\xE9: 3 &#8364;</price>"
    /// );
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn encode(&self, text: &str) -> XsltResult<Vec<u8>> {
        let name = self.encoding.xml_trim();
        let encoding = output_encoding(name).ok_or_else(|| unsupported(name))?;
        let mut bytes = Vec::with_capacity(text.len());
        let result = if encoding == Encoding::Utf16Le
            && !name.eq_ignore_ascii_case("utf-16le")
            && !text.starts_with(BYTE_ORDER_MARK)
        {
            encode_from_utf8(BYTE_ORDER_MARK, encoding, &mut bytes)
        } else {
            Ok(())
        };
        let lacks = |character: char| {
            XsltError::dynamic(
                "SERE0008",
                format!(
                    "the result has the character U+{:04X} where no character reference can \
                     stand for it, and the encoding {} does not have it",
                    character as u32,
                    encoding.name()
                ),
            )
        };
        result
            .and_then(|()| encode_from_utf8(text, encoding, &mut bytes))
            .map_err(|error| lacks(error.character))?;
        let repertoire = Repertoire::of(name);
        if self.method != OutputMethod::Text
            && matches!(repertoire, Repertoire::Of(_))
            && !is_read_as(&bytes, encoding, text)
            && let Some(character) = text.chars().find(|&character| !repertoire.has(character))
        {
            return Err(lacks(character));
        }
        Ok(bytes)
    }
}

/// The byte order mark.
const BYTE_ORDER_MARK: &str = "\u{feff}";

/// The error for an encoding that this processor does not have.
pub(crate) fn unsupported(name: &str) -> XsltError {
    XsltError::dynamic(
        "SESU0007",
        format!("the `{name}` output encoding is not supported"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(encoding: &str, text: &str) -> Result<Vec<u8>, Option<String>> {
        let properties = OutputProperties {
            encoding: encoding.to_owned(),
            ..OutputProperties::default()
        };
        properties
            .encode(text)
            .map_err(|error| error.code().map(str::to_owned))
    }

    #[test]
    fn a_result_is_encoded_as_its_declaration_says() {
        for (encoding, text, expected) in [
            ("UTF-8", "\u{e9}", &b"\xC3\xA9"[..]),
            (" utf-8 ", "\u{feff}a", b"\xEF\xBB\xBFa"),
            ("ISO-8859-1", "\u{e9}", b"\xE9"),
            ("iso-8859-15", "\u{20ac}", b"\xA4"),
            ("windows-1252", "\u{20ac}", b"\x80"),
            ("Shift_JIS", "\u{65e5}", b"\x93\xFA"),
            ("US-ASCII", "a", b"a"),
            ("GB18030", "\u{1f600}", b"\x94\x39\xFC\x36"),
        ] {
            assert_eq!(encoded(encoding, text), Ok(expected.to_vec()), "{encoding}");
        }
    }

    #[test]
    fn utf_16_begins_with_one_byte_order_mark_unless_its_name_tells_the_order() {
        for (encoding, text, expected) in [
            ("UTF-16", "a", &b"\xFF\xFEa\0"[..]),
            ("utf16", "a", b"\xFF\xFEa\0"),
            ("UTF-16", "\u{feff}a", b"\xFF\xFEa\0"),
            ("UTF-16LE", "a", b"a\0"),
            ("UTF-16BE", "a", b"\0a"),
            ("UTF-16BE", "\u{feff}a", b"\xFE\xFF\0a"),
        ] {
            assert_eq!(encoded(encoding, text), Ok(expected.to_vec()), "{encoding}");
        }
    }

    #[test]
    fn what_cannot_be_encoded_is_an_error() {
        let code = |code: &str| Err(Some(code.to_owned()));
        assert_eq!(encoded("ISO-8859-1", "a\u{20ac}"), code("SERE0008"));
        assert_eq!(encoded("US-ASCII", "\u{e9}"), code("SERE0008"));
        assert_eq!(encoded("no-such-encoding", "a"), code("SESU0007"));
    }

    /// XSLT and XQuery Serialization 3.1 §5.1.3: what cannot be represented in the encoding is an error
    /// where there can be no reference. In a text the bytes of the WHATWG standard stand for it.
    #[test]
    fn a_yen_sign_is_no_backslash_except_in_a_text() {
        let encoded = |method: OutputMethod, encoding: &str, text: &str| {
            let properties = OutputProperties {
                method,
                encoding: encoding.to_owned(),
                ..OutputProperties::default()
            };
            properties
                .encode(text)
                .map_err(|error| error.code().map(str::to_owned))
        };
        for encoding in ["Shift_JIS", "EUC-JP"] {
            assert_eq!(
                encoded(OutputMethod::Text, encoding, "\u{a5}1"),
                Ok(b"\\1".to_vec())
            );
            for method in [OutputMethod::Xml, OutputMethod::Html, OutputMethod::Json] {
                assert_eq!(
                    encoded(method, encoding, "<!--\u{a5}1-->"),
                    Err(Some("SERE0008".to_owned()))
                );
            }
        }
        // This one has a yen sign beside the backslash.
        assert_eq!(
            encoded(OutputMethod::Xml, "ISO-2022-JP", "\u{a5}\\"),
            Ok(b"\x1B(J\x5C\x1B(B\x5C".to_vec())
        );
    }

    /// What a parser reads back is what was written, or a reference stands for it.
    #[test]
    fn what_an_encoding_has_is_read_back_as_it_was() {
        for &encoding in Encoding::ALL {
            let repertoire = Repertoire::of(encoding.name());
            let mut text = String::new();
            for character in ('\0'..='\u{ffff}')
                .chain('\u{1f600}'..='\u{1f64f}')
                .filter(|&character| repertoire.has(character))
            {
                text.push(character);
                text.push('a');
            }
            let mut bytes = Vec::new();
            encode_from_utf8(&text, encoding, &mut bytes).expect("each of them can be encoded");
            assert!(is_read_as(&bytes, encoding, &text), "{}", encoding.name());
            assert!(!is_read_as(&bytes, encoding, &text[1..]));
            assert!(!is_read_as(&bytes, encoding, &format!("{text}a")));
        }
    }

    #[test]
    fn a_repertoire_is_that_of_its_encoding() {
        for (encoding, has, has_not) in [
            ("US-ASCII", "a~", "\u{e9}"),
            ("latin1", "a\u{e9}\u{ff}", "\u{20ac}\u{100}"),
            ("windows-1252", "\u{e9}\u{20ac}", "\u{65e5}"),
            ("iso-8859-2", "\u{104}", "\u{20ac}\u{65e5}"),
            (
                "EUC-JP",
                "a\u{65e5}\u{ff5e}",
                "\u{1f600}\u{a5}\u{203e}\u{2212}\u{301c}",
            ),
            (
                "Shift_JIS",
                "a\u{65e5}\u{ff5e}\u{ff0d}\u{ffe5}",
                "\u{1f600}\u{a5}\u{203e}\u{2212}\u{301c}",
            ),
            ("ISO-2022-JP", "a\u{65e5}\u{a5}\u{203e}", "\u{2212}"),
            ("UTF-16", "\u{65e5}\u{1f600}", ""),
        ] {
            let repertoire = Repertoire::of(encoding);
            assert!(has.chars().all(|c| repertoire.has(c)), "{encoding}");
            assert!(!has_not.chars().any(|c| repertoire.has(c)), "{encoding}");
        }
    }
}
