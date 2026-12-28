//! A document written in any encoding the `encoding` feature reads builds the
//! tree its UTF-8 form builds: the same element and attribute names, attribute
//! values, namespace names and character data, whether it is read from its
//! bytes or from the text they decode to.
//!
//! The encoded forms are spliced together from an ASCII template and the bytes
//! of two characters per encoding, so that no encoder is needed here. UTF-16,
//! which the byte-oriented reader cannot lex, is read through
//! `oxixml_xml::encoding::DecodingReader`.

use oxixml_dom::build::{self, BuilderOptions};
use oxixml_dom::{BuildError, Document};
use oxixml_xml::encoding::DecodingReader;

/// An encoding by name, with two characters it has beyond ASCII and their bytes in it.
type EncodedPair = (&'static str, char, &'static [u8], char, &'static [u8]);

/// Every encoding the `encoding` feature reads natively that has characters
/// beyond ASCII, with two of them and their bytes in it. The characters are
/// chosen so that none of their bytes is one the lexer looks for, which is what
/// lets ISO-2022-JP take part: every run of non-ASCII characters in the
/// documents below is a single character with its own escape sequences.
const ENCODINGS: &[EncodedPair] = &[
    ("ISO-8859-1", 'é', b"\xE9", 'ü', b"\xFC"),
    ("windows-1252", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-2", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-3", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-4", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-5", 'ж', b"\xD6", 'ч', b"\xE7"),
    ("ISO-8859-6", 'ع', b"\xD9", 'ب', b"\xC8"),
    ("ISO-8859-7", 'α', b"\xE1", 'ω', b"\xF9"),
    ("ISO-8859-8", 'א', b"\xE0", 'ש', b"\xF9"),
    ("ISO-8859-9", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-10", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-13", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-14", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-15", 'é', b"\xE9", 'ü', b"\xFC"),
    ("ISO-8859-16", 'é', b"\xE9", 'ü', b"\xFC"),
    ("windows-1250", 'é', b"\xE9", 'ü', b"\xFC"),
    ("windows-1251", 'ж', b"\xE6", 'ч', b"\xF7"),
    ("windows-1253", 'α', b"\xE1", 'ω', b"\xF9"),
    ("windows-1254", 'é', b"\xE9", 'ü', b"\xFC"),
    ("windows-1255", 'א', b"\xE0", 'ש', b"\xF9"),
    ("windows-1256", 'é', b"\xE9", 'ü', b"\xFC"),
    ("windows-1257", 'é', b"\xE9", 'ü', b"\xFC"),
    ("windows-1258", 'é', b"\xE9", 'ü', b"\xFC"),
    ("KOI8-R", 'ж', b"\xD6", 'ч', b"\xDE"),
    ("KOI8-U", 'ж', b"\xD6", 'ч', b"\xDE"),
    ("IBM866", 'ж', b"\xA6", 'ч', b"\xE7"),
    ("macintosh", 'é', b"\x8E", 'ü', b"\x9F"),
    ("x-mac-cyrillic", 'ж', b"\xE6", 'ч', b"\xF7"),
    ("Shift_JIS", 'ж', b"\x84w", 'α', b"\x83\xBF"),
    ("EUC-JP", 'ж', b"\xA7\xD8", 'α', b"\xA6\xC1"),
    (
        "ISO-2022-JP",
        '漢',
        b"\x1B$B4A\x1B(B",
        '字',
        b"\x1B$B;z\x1B(B",
    ),
    ("GBK", 'é', b"\xA8\xA6", 'ü', b"\xA8\xB9"),
    ("gb18030", 'é', b"\xA8\xA6", 'ü', b"\xA8\xB9"),
    ("Big5", 'ж', b"\xC8\\", 'α', b"\xA3\\"),
    ("EUC-KR", 'ł', b"\xA9\xA9", 'ж', b"\xAC\xD8"),
];

/// The document: `{c}` and `{d}` are the two characters, `{x}` the
/// hexadecimal code of `{d}`. It puts them in element and attribute names, in
/// attribute values (with references, one to an entity of the internal
/// subset), in namespace names (one of which needs normalizing) and in an
/// attribute default.
const DOCUMENT: &str = "<?xml version=\"1.0\" encoding=\"{label}\"?>\n\
<!DOCTYPE r{c} [\n\
<!ATTLIST r{c} df{c} CDATA \"dv{c}&amp;{d}\">\n\
<!ENTITY en{c} \"ev{d}\">\n\
]>\n\
<r{c} xmlns=\"urn:d:{c}\" xmlns:p{c}=\"urn:p:{d}\" xmlns:q{c}=\"urn:q:{c}&amp;&#x{x};\" \
a{c}=\"v{c}&#x20;{d}&amp;\" p{c}:b{d}=\"w{d}-{c}\" q{c}:z=\"&en{c};-{c}\">\
<c{d} x=\"{d}\">t{c}</c{d}><p{c}:e{c}/><q{c}:f/></r{c}>\n";

/// The template with a processing instruction, whose target and data are
/// decoded like everything else.
fn with_instruction(template: &str) -> String {
    template.replacen("<c{d}", "<?t{c} d{d}?><c{d}", 1)
}

/// Replaces the placeholders of `template` by the given bytes.
fn fill(template: &str, label: &str, c: &[u8], d: &[u8], x: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.extend_from_slice(&rest.as_bytes()[..start]);
        let after = &rest[start..];
        let (bytes, len): (&[u8], usize) = if after.starts_with("{c}") {
            (c, 3)
        } else if after.starts_with("{d}") {
            (d, 3)
        } else if after.starts_with("{x}") {
            (x.as_bytes(), 3)
        } else if after.starts_with("{label}") {
            (label.as_bytes(), 7)
        } else {
            (b"{", 1)
        };
        out.extend_from_slice(bytes);
        rest = &after[len..];
    }
    out.extend_from_slice(rest.as_bytes());
    out
}

/// `template` with UTF-8 characters, declaring `label`.
fn utf8_form(template: &str, label: &str, c: char, d: char) -> String {
    let x = format!("{:X}", u32::from(d));
    let bytes = fill(
        template,
        label,
        c.encode_utf8(&mut [0; 4]).as_bytes(),
        d.encode_utf8(&mut [0; 4]).as_bytes(),
        &x,
    );
    String::from_utf8_lossy(&bytes).into_owned()
}

fn utf16(text: &str, little_endian: bool, bom: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    if bom {
        bytes.extend_from_slice(if little_endian {
            &[0xFF, 0xFE]
        } else {
            &[0xFE, 0xFF]
        });
    }
    for unit in text.encode_utf16() {
        if little_endian {
            bytes.extend_from_slice(&unit.to_le_bytes());
        } else {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
    }
    bytes
}

/// One encoded form of a document.
struct Encoded {
    /// The encoding, as the assertion messages name it.
    name: String,
    bytes: Vec<u8>,
    /// Whether the bytes are UTF-16, which is read through `DecodingReader`.
    utf16: bool,
}

/// Every encoded form of `template`, each with the UTF-8 form it must read as.
fn all_forms(template: &str) -> Vec<(String, Vec<Encoded>)> {
    let mut forms: Vec<(String, Vec<Encoded>)> = ENCODINGS
        .iter()
        .map(|&(label, c, c_bytes, d, d_bytes)| {
            let x = format!("{:X}", u32::from(d));
            let encoded = Encoded {
                name: label.to_owned(),
                bytes: fill(template, label, c_bytes, d_bytes, &x),
                utf16: false,
            };
            (utf8_form(template, "UTF-8", c, d), vec![encoded])
        })
        .collect();
    // UTF-16, in both byte orders, with and without a byte order mark.
    let declared = utf8_form(template, "UTF-16", 'é', 'ж');
    let mut encoded = Vec::new();
    for little_endian in [true, false] {
        for bom in [true, false] {
            encoded.push(Encoded {
                name: format!(
                    "UTF-16{}{}",
                    if little_endian { "LE" } else { "BE" },
                    if bom { " with a byte order mark" } else { "" }
                ),
                bytes: utf16(&declared, little_endian, bom),
                utf16: true,
            });
        }
    }
    forms.push((utf8_form(template, "UTF-8", 'é', 'ж'), encoded));
    forms
}

/// The text of an encoded document, decoded with the encoding it declares —
/// what a caller holding the bytes hands to a parser that takes text.
fn decoded(encoded: &Encoded) -> Result<String, String> {
    if encoded.utf16 {
        let mut text = String::new();
        std::io::Read::read_to_string(
            &mut oxixml_xml::encoding::DecodingReader::new(encoded.bytes.as_slice()),
            &mut text,
        )
        .map_err(|error| error.to_string())?;
        return Ok(text);
    }
    // Reading the declaration is what sets the decoder.
    let mut reader = oxixml_xml::reader::Reader::from_reader(encoded.bytes.as_slice());
    reader
        .read_event_into(&mut Vec::new())
        .map_err(|error| error.to_string())?;
    reader
        .decoder()
        .decode(&encoded.bytes)
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| error.to_string())
}

/// The serialization of a document, without the XML declaration, which names
/// the encoding.
fn body(document: &Document) -> String {
    let xml = document.to_xml();
    match xml
        .strip_prefix("<?xml")
        .and_then(|rest| rest.split_once("?>"))
    {
        Some((_, rest)) => rest.to_owned(),
        None => xml,
    }
}

fn build_from_bytes(encoded: &Encoded, options: &BuilderOptions) -> Result<String, String> {
    let document = if encoded.utf16 {
        build::parse_reader_with(DecodingReader::new(encoded.bytes.as_slice()), options)
    } else {
        build::parse_reader_with(encoded.bytes.as_slice(), options)
    };
    document
        .map(|document| body(&document))
        .map_err(|error| error.to_string())
}

#[test]
fn every_encoding_builds_the_tree_of_the_utf8_form() -> Result<(), BuildError> {
    let template = with_instruction(DOCUMENT);
    for check in [false, true] {
        let options = BuilderOptions::new().with_well_formedness_checks(check);
        for (utf8, forms) in all_forms(&template) {
            let expected = body(&build::parse_reader_with(utf8.as_bytes(), &options)?);
            for encoded in &forms {
                assert_eq!(
                    build_from_bytes(encoded, &options),
                    Ok(expected.clone()),
                    "{}, well-formedness checks: {check}",
                    encoded.name
                );
            }
        }
    }
    Ok(())
}

/// Text decoded from another encoding still declares it, and is read as the
/// UTF-8 it is now.
#[test]
fn decoded_text_builds_the_tree_of_the_utf8_form() -> Result<(), BuildError> {
    for (utf8, forms) in all_forms(&with_instruction(DOCUMENT)) {
        let expected = body(&build::parse_str(&utf8)?);
        for encoded in &forms {
            let text = decoded(encoded);
            assert!(text.is_ok(), "{}: {text:?}", encoded.name);
            let built = text
                .and_then(|text| build::parse_str(&text).map_err(|error| error.to_string()))
                .map(|document| body(&document));
            assert_eq!(built, Ok(expected.clone()), "{}", encoded.name);
        }
    }
    Ok(())
}

/// XML 1.1 admits a C0 control in an attribute value only as a character
/// reference, whatever the encoding the literal one is written in.
#[test]
fn a_literal_restricted_character_is_rejected_in_any_encoding() {
    let template = "<?xml version=\"1.1\" encoding=\"{label}\"?><r a=\"{c}\u{1}\"/>";
    for &(label, c, c_bytes, _, _) in ENCODINGS {
        for (form, bytes) in [
            ("UTF-8", utf8_form(template, "UTF-8", c, c).into_bytes()),
            (label, fill(template, label, c_bytes, c_bytes, "")),
        ] {
            let result = build::parse_reader(bytes.as_slice()).map(|_| ());
            assert!(
                matches!(
                    result,
                    Err(BuildError::RestrictedCharacter { character: '\u{1}' })
                ),
                "{form}: {result:?}"
            );
        }
    }
}

/// An undeclared entity referenced from an attribute value is named in the
/// error as the document spells it.
#[test]
fn an_unknown_entity_in_an_attribute_value_is_named_in_any_encoding() {
    let template = "<?xml version=\"1.0\" encoding=\"{label}\"?><r a=\"{c}-&u{c};\"/>";
    for &(label, c, c_bytes, _, _) in ENCODINGS {
        for (form, bytes) in [
            ("UTF-8", utf8_form(template, "UTF-8", c, c).into_bytes()),
            (label, fill(template, label, c_bytes, c_bytes, "")),
        ] {
            let result = build::parse_reader(bytes.as_slice()).map(|_| ());
            let expected = format!("u{c}");
            assert!(
                matches!(&result, Err(BuildError::UnknownEntity { name }) if *name == expected),
                "{form}: {result:?}"
            );
        }
    }
}

/// Bytes that were transcoded to UTF-8 are read as that, whatever encoding the
/// XML declaration still names: here one that spells `é` as two other letters.
#[test]
fn transcoded_bytes_are_read_as_utf8() -> Result<(), BuildError> {
    let document = "<?xml version='1.0' encoding='ISO-8859-1'?><a>é</a>".as_bytes();
    let options = BuilderOptions::new();
    assert_eq!(body(&build::parse_utf8_reader(document)?), "<a>é</a>");
    assert_eq!(
        body(&build::parse_utf8_reader_with(document, &options)?),
        "<a>é</a>"
    );
    assert_eq!(body(&build::parse_reader(document)?), "<a>Ã©</a>");
    Ok(())
}
