//! Turning the bytes of an instance document into the text the parser wants.
//!
//! The encoding is what [XML 1.0 Appendix F](https://www.w3.org/TR/xml/#sec-guessing) says it is: a
//! byte order mark, then the pattern of the first four bytes, then the encoding declaration, and
//! UTF-8 without any of them.

use oxixml_encoding::{ByteOrderGuess, Encoding, sniff_xml_encoding};

/// Decodes the bytes of a document. The text of a UTF-8 one keeps its byte order mark.
///
/// # Errors
///
/// Says why the document cannot be read when it is in an encoding that is not supported, or in
/// another one than it declares, or when its bytes are not valid in its encoding, which XML 1.0
/// §4.3.3 all makes fatal errors.
pub(crate) fn decode(bytes: Vec<u8>) -> Result<String, String> {
    let sniffed = sniff_xml_encoding(&bytes);
    let label = sniffed.declared_label.as_deref().unwrap_or_default();
    if let Some(guess) = sniffed.byte_order_guess
        && guess.supported_encoding().is_none()
    {
        let family = if guess == ByteOrderGuess::Ebcdic {
            "EBCDIC"
        } else {
            "UTF-32"
        };
        return Err(format!("the encoding {family} is not supported"));
    }
    if !label.is_empty() && sniffed.declared_encoding.is_none() {
        return Err(format!("the encoding `{label}` is not supported"));
    }
    let encoding = sniffed.best_effort_encoding();
    let has_utf8_mark = sniffed.bom_len == 3;
    if sniffed.has_conflicting_declaration() || (has_utf8_mark && encoding != Encoding::Utf8) {
        return Err(format!(
            "the document declares the encoding `{label}` but is not in it"
        ));
    }
    if encoding == Encoding::Utf8 {
        return String::from_utf8(bytes).map_err(|error| error.utf8_error().to_string());
    }
    let body = bytes.get(sniffed.bom_len..).unwrap_or_default();
    let mut text = String::with_capacity(body.len());
    encoding
        .new_decoder()
        .decode_to_string(body, &mut text, true)
        .map_err(|_| format!("the document is not valid {encoding}"))?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::decode;

    fn utf16(text: &str, little: bool) -> Vec<u8> {
        text.encode_utf16()
            .flat_map(|unit| {
                if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                }
            })
            .collect()
    }

    /// Appendix F.1 (with an encoding declaration, the first four bytes are enough) and F.2.
    #[test]
    fn a_document_is_decoded_as_it_says() {
        let declared = "<?xml version='1.0' encoding='UTF-16'?><a>\u{e9}</a>";
        for little in [true, false] {
            assert_eq!(decode(utf16(declared, little)).as_deref(), Ok(declared));
            let marked = utf16(&format!("\u{feff}{declared}"), little);
            assert_eq!(decode(marked).as_deref(), Ok(declared));
        }
        assert_eq!(
            decode(b"<?xml version='1.0' encoding='ISO-8859-1'?><a>\xE9</a>".to_vec()).as_deref(),
            Ok("<?xml version='1.0' encoding='ISO-8859-1'?><a>\u{e9}</a>")
        );
        assert_eq!(
            decode("\u{feff}<a>\u{e9}</a>".into()).as_deref(),
            Ok("\u{feff}<a>\u{e9}</a>")
        );
    }

    /// The fatal errors of §4.3.3.
    #[test]
    fn a_document_that_cannot_be_decoded_is_refused() {
        for (bytes, expected) in [
            (
                b"<?xml version='1.0' encoding='x-nope'?><a/>".to_vec(),
                "the encoding `x-nope` is not supported",
            ),
            (
                b"\xFF\xFE\x00\x00<\x00\x00\x00".to_vec(),
                "the encoding UTF-32 is not supported",
            ),
            (
                b"\x4C\x6F\xA7\x94".to_vec(),
                "the encoding EBCDIC is not supported",
            ),
            (
                b"<?xml version='1.0' encoding='UTF-16'?><a/>".to_vec(),
                "the document declares the encoding `UTF-16` but is not in it",
            ),
            (
                b"\xEF\xBB\xBF<?xml version='1.0' encoding='ISO-8859-1'?><a/>".to_vec(),
                "the document declares the encoding `ISO-8859-1` but is not in it",
            ),
            (
                utf16("\u{feff}<?xml version='1.0' encoding='UTF-8'?><a/>", true),
                "the document declares the encoding `UTF-8` but is not in it",
            ),
            (
                b"<a>\xE9</a>".to_vec(),
                "invalid utf-8 sequence of 1 bytes from index 3",
            ),
            (
                b"\xFF\xFE<\x00a".to_vec(),
                "the document is not valid UTF-16LE",
            ),
        ] {
            assert_eq!(decode(bytes), Err(expected.to_owned()));
        }
    }
}
