//! One document, written in every encoding the `encoding` feature reads, must
//! read exactly like its UTF-8 form: names, attribute values, namespace names
//! and the deserialized value alike.
//!
//! The encoded forms are spliced together from an ASCII template and the bytes
//! of two characters per encoding, so that no encoder is needed here. The
//! characters are chosen so that none of their bytes is one the lexer looks
//! for, which is what lets ISO-2022-JP take part: every run of non-ASCII
//! characters in the template is a single character with its own escape
//! sequences. UTF-16, which this byte-oriented reader cannot lex, is read
//! through `DecodingReader`.

use std::borrow::Cow;
use std::io::BufRead;

use oxixml_encoding::Encoding;
use oxixml_xml::XmlVersion;
use oxixml_xml::encoding::DecodingReader;
use oxixml_xml::errors::{Error, WellFormedError};
use oxixml_xml::events::Event;
use oxixml_xml::name::{PrefixDeclaration, ResolveResult};
use oxixml_xml::reader::{NsReader, Reader};

/// An encoding by name, with two characters it has beyond ASCII and their bytes in it.
type EncodedPair = (&'static str, char, &'static [u8], char, &'static [u8]);

/// Every encoding the `encoding` feature reads natively that has characters
/// beyond ASCII, with two of them and their bytes in it.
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
/// attribute values (with references), in namespace names (one of which needs
/// normalizing), in an attribute default and in an entity of the internal
/// subset.
const DOCUMENT: &str = "<?xml version=\"1.0\" encoding=\"{label}\"?>\n\
<!DOCTYPE r{c} [\n\
<!ATTLIST r{c} df{c} CDATA \"dv{c}&amp;{d}\">\n\
<!ENTITY en{c} \"ev{d}\">\n\
]>\n\
<r{c} xmlns=\"urn:d:{c}\" xmlns:p{c}=\"urn:p:{d}\" xmlns:q{c}=\"urn:q:{c}&amp;&#x{x};\" \
a{c}=\"v{c}&#x20;{d}&amp;\" p{c}:b{d}=\"w{d}-{c}\" q{c}:z=\"&en{c};-{c}\">\
<c{d} x=\"{d}\">t{c}</c{d}><p{c}:e{c}/><q{c}:f/></r{c}>\n";

/// The same document in all the forms it is read in.
struct Forms {
    label: String,
    utf8: Vec<u8>,
    /// The bytes of the encoded form, and whether they need transcoding.
    encoded: Vec<(String, Vec<u8>, bool)>,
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

fn utf8_form(template: &str, label: &str, c: char, d: char) -> Vec<u8> {
    let x = format!("{:X}", u32::from(d));
    fill(
        template,
        label,
        c.encode_utf8(&mut [0; 4]).as_bytes(),
        d.encode_utf8(&mut [0; 4]).as_bytes(),
        &x,
    )
}

fn utf16(text: &[u8], little_endian: bool, bom: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    if bom {
        bytes.extend_from_slice(if little_endian {
            &[0xFF, 0xFE]
        } else {
            &[0xFE, 0xFF]
        });
    }
    for unit in String::from_utf8_lossy(text).encode_utf16() {
        if little_endian {
            bytes.extend_from_slice(&unit.to_le_bytes());
        } else {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
    }
    bytes
}

/// Every encoded form of `template`, each with the UTF-8 form it must read as.
fn all_forms(template: &str) -> Vec<Forms> {
    let mut forms: Vec<Forms> = ENCODINGS
        .iter()
        .map(|&(label, c, c_bytes, d, d_bytes)| {
            let x = format!("{:X}", u32::from(d));
            Forms {
                label: label.to_owned(),
                utf8: utf8_form(template, "UTF-8", c, d),
                encoded: vec![(
                    label.to_owned(),
                    fill(template, label, c_bytes, d_bytes, &x),
                    false,
                )],
            }
        })
        .collect();
    // UTF-16, in both byte orders, with and without a byte order mark.
    let declared = utf8_form(template, "UTF-16", 'é', 'ж');
    let mut encoded = Vec::new();
    for little_endian in [true, false] {
        for bom in [true, false] {
            let name = format!(
                "UTF-16{}{}",
                if little_endian { "LE" } else { "BE" },
                if bom { " with a byte order mark" } else { "" }
            );
            encoded.push((name, utf16(&declared, little_endian, bom), true));
        }
    }
    forms.push(Forms {
        label: "UTF-16".to_owned(),
        utf8: utf8_form(template, "UTF-8", 'é', 'ж'),
        encoded,
    });
    forms
}

/// What the plain reader makes of a document: element names, attribute names
/// and values, and text, all decoded with the reader's decoder.
fn read_with_reader<R: BufRead>(source: R, check: bool) -> Result<Vec<String>, Error> {
    read_events(Reader::from_reader(source), check)
}

fn read_events<R: BufRead>(mut reader: Reader<R>, check: bool) -> Result<Vec<String>, Error> {
    reader.config_mut().check_well_formedness = check;
    let mut entity: Option<(String, String)> = None;
    let mut out = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let event = reader.read_event_into(&mut buf)?;
        let decoder = reader.decoder();
        match event {
            Event::Eof => break,
            Event::DocType(doctype) => {
                // The one entity the document declares, for the value that
                // references it.
                let text = doctype.decode()?;
                if let Some(rest) = text.split("<!ENTITY ").nth(1) {
                    let mut parts = rest.split('"');
                    if let (Some(name), Some(value)) = (parts.next(), parts.next()) {
                        entity = Some((name.trim().to_owned(), value.to_owned()));
                    }
                }
                out.push(text.into_owned());
            }
            Event::Start(start) | Event::Empty(start) => {
                out.push(format!("<{}", decoder.decode(start.name().as_ref())?));
                for attribute in start.attributes() {
                    let attribute = attribute?;
                    let value = attribute.decoded_and_normalized_value_with(
                        XmlVersion::Implicit1_0,
                        decoder,
                        8,
                        |name| match &entity {
                            Some((declared, value)) if declared == name => Some(value.as_str()),
                            _ => oxixml_xml::escape::resolve_predefined_entity(name),
                        },
                    )?;
                    out.push(format!(
                        "{}={value}",
                        decoder.decode(attribute.key.as_ref())?
                    ));
                }
            }
            Event::End(end) => out.push(format!("</{}", decoder.decode(end.name().as_ref())?)),
            Event::Text(text) => out.push(text.decode()?.into_owned()),
            _ => {}
        }
    }
    Ok(out)
}

/// What the namespace-aware reader makes of a document: the namespace name and
/// local name of every element and attribute, and the bindings in scope,
/// decoded with the reader's decoder.
fn read_with_ns_reader<R: BufRead>(source: R, check: bool) -> Result<Vec<String>, Error> {
    read_resolved(NsReader::from_reader(source), check)
}

fn read_resolved<R: BufRead>(mut reader: NsReader<R>, check: bool) -> Result<Vec<String>, Error> {
    reader.config_mut().check_well_formedness = check;
    let mut out = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let event = reader.read_event_into(&mut buf)?;
        let decoder = reader.decoder();
        match event {
            Event::Eof => break,
            Event::Start(start) | Event::Empty(start) => {
                let (resolved, local) = reader.resolve_element(start.name());
                out.push(format!(
                    "<{{{}}}{}",
                    namespace(&resolved, decoder),
                    decoder.decode(local.as_ref())?
                ));
                for attribute in start.attributes() {
                    let attribute = attribute?;
                    let (resolved, local) = reader.resolve_attribute(attribute.key);
                    out.push(format!(
                        "@{{{}}}{}",
                        namespace(&resolved, decoder),
                        decoder.decode(local.as_ref())?
                    ));
                }
                for (prefix, bound) in reader.prefixes() {
                    let prefix = match prefix {
                        PrefixDeclaration::Default => Cow::Borrowed("xmlns"),
                        PrefixDeclaration::Named(prefix) => decoder.decode(prefix)?,
                    };
                    out.push(format!(
                        "{prefix}={}",
                        namespace(&ResolveResult::Bound(bound), decoder)
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// A resolved namespace name, decoded with the reader's decoder.
fn namespace(result: &ResolveResult<'_>, decoder: oxixml_xml::Decoder) -> String {
    match result {
        ResolveResult::Bound(namespace) => match decoder.decode(namespace.as_ref()) {
            Ok(name) => name.into_owned(),
            Err(error) => format!("undecodable: {error}"),
        },
        ResolveResult::Unbound => "-".to_owned(),
        ResolveResult::Unknown(prefix) => format!("unknown {prefix:?}"),
    }
}

/// Reads every form of the document with `read` and checks that each gives
/// what its UTF-8 form gives.
fn assert_like_utf8<T: PartialEq + std::fmt::Debug>(
    template: &str,
    read: impl Fn(&[u8], bool) -> Result<T, String>,
) {
    for forms in all_forms(template) {
        let expected = read(&forms.utf8, false);
        assert!(expected.is_ok(), "{}: {expected:?}", forms.label);
        for (name, bytes, transcode) in &forms.encoded {
            assert_eq!(read(bytes, *transcode), expected, "{name}");
        }
    }
}

#[test]
fn names_and_attribute_values_read_like_the_utf8_form() {
    for check in [false, true] {
        assert_like_utf8(DOCUMENT, |bytes, transcode| {
            let result = if transcode {
                read_with_reader(DecodingReader::new(bytes), check)
            } else {
                read_with_reader(bytes, check)
            };
            result.map_err(|error| error.to_string())
        });
    }
}

#[test]
fn namespace_names_resolve_like_the_utf8_form() {
    for check in [false, true] {
        assert_like_utf8(DOCUMENT, |bytes, transcode| {
            let result = if transcode {
                read_with_ns_reader(DecodingReader::new(bytes), check)
            } else {
                read_with_ns_reader(bytes, check)
            };
            result.map_err(|error| error.to_string())
        });
    }
}

/// Two attributes whose prefixes are bound to the same namespace name, spelled
/// differently, are the same attribute in a document in any encoding.
#[test]
fn duplicate_expanded_names_are_found_in_every_encoding() {
    const TWICE: &[&str] = &[
        // A character reference, which the resolver replaces itself.
        "<?xml version=\"1.0\" encoding=\"{label}\"?>\
         <r xmlns:a=\"urn:{c}\" xmlns:b=\"urn:&#x{x};\" a:z=\"1\" b:z=\"2\"/>",
        // An entity the document declares, which only the reader can replace.
        "<?xml version=\"1.0\" encoding=\"{label}\"?>\
         <!DOCTYPE r [<!ENTITY e \"{c}\">]>\
         <r xmlns:a=\"urn:{c}\" xmlns:b=\"urn:&e;\" a:z=\"1\" b:z=\"2\"/>",
    ];
    for template in TWICE {
        for &(label, c, c_bytes, _, _) in ENCODINGS {
            let x = format!("{:X}", u32::from(c));
            for (name, bytes) in [
                ("UTF-8".to_owned(), utf8_form(template, "UTF-8", c, c)),
                (
                    label.to_owned(),
                    fill(template, label, c_bytes, c_bytes, &x),
                ),
            ] {
                let result = read_with_ns_reader(bytes.as_slice(), true);
                assert!(
                    matches!(
                        result,
                        Err(Error::NotWellFormed(WellFormedError::DuplicateAttribute(ref attribute)))
                            if attribute == "b:z"
                    ),
                    "{name}: {result:?}"
                );
            }
        }
    }
}

/// A declaration naming UTF-16 cannot describe the stream it was read from one
/// byte per character: a stream `DecodingReader` transcoded is read as the
/// UTF-8 it is, and so is a document mislabelled that way.
#[test]
fn a_utf16_declaration_does_not_switch_a_single_byte_stream() -> Result<(), Error> {
    for label in ["UTF-16", "UTF-16LE", "UTF-16BE", "utf-16"] {
        let text = format!("<?xml version='1.0' encoding='{label}'?><r a='\u{e9}'>\u{e9}</r>");
        let mut reader = Reader::from_reader(text.as_bytes());
        let mut buf = Vec::new();
        let mut decoded = Vec::new();
        loop {
            buf.clear();
            match reader.read_event_into(&mut buf)? {
                Event::Eof => break,
                Event::Start(start) => {
                    for attribute in start.attributes() {
                        decoded.push(
                            attribute?
                                .decoded_and_normalized_value(
                                    XmlVersion::Implicit1_0,
                                    reader.decoder(),
                                )?
                                .into_owned(),
                        );
                    }
                }
                Event::Text(text) => decoded.push(text.decode()?.into_owned()),
                _ => {}
            }
        }
        assert_eq!(reader.decoder().encoding(), Encoding::Utf8, "{label}");
        assert_eq!(decoded, ["\u{e9}", "\u{e9}"], "{label}");
    }
    // A byte order mark still decides, and is confirmed by the declaration.
    let mut bytes = vec![0xFE, 0xFF];
    bytes.extend_from_slice(b"<?xml version='1.0' encoding='UTF-16'?>");
    let mut reader = Reader::from_reader(bytes.as_slice());
    assert!(matches!(reader.read_event()?, Event::Decl(_)));
    assert_eq!(reader.decoder().encoding(), Encoding::Utf16Be);
    Ok(())
}

/// Text that is UTF-8 already — decoded from the encoding its declaration still
/// names — reads as UTF-8 whatever that declaration says.
#[test]
fn a_utf8_reader_ignores_the_declared_encoding() -> Result<(), Error> {
    let mut labels: Vec<&str> = ENCODINGS.iter().map(|&(label, ..)| label).collect();
    labels.push("UTF-16");
    for label in labels {
        let declared = utf8_form(DOCUMENT, label, 'é', 'ж');
        let utf8 = utf8_form(DOCUMENT, "UTF-8", 'é', 'ж');
        for check in [false, true] {
            assert_eq!(
                read_events(Reader::from_utf8_reader(declared.as_slice()), check)?,
                read_events(Reader::from_reader(utf8.as_slice()), check)?,
                "{label}"
            );
            let mut reader = Reader::from_utf8_reader(declared.as_slice());
            assert!(matches!(reader.read_event()?, Event::Decl(_)), "{label}");
            assert_eq!(reader.decoder().encoding(), Encoding::Utf8, "{label}");
            assert_eq!(
                read_resolved(NsReader::from_utf8_reader(declared.as_slice()), check)?,
                read_resolved(NsReader::from_reader(utf8.as_slice()), check)?,
                "{label}"
            );
        }
    }
    Ok(())
}

#[cfg(feature = "serialize")]
mod serde_forms {
    use super::*;

    use std::collections::BTreeMap;

    use serde::Deserialize;
    use serde::de::{Deserializer, MapAccess, Visitor};

    /// A string or a map of such values, which is all an XML document
    /// deserializes into here.
    #[derive(Debug, PartialEq, Eq)]
    enum Value {
        String(String),
        Map(BTreeMap<String, Value>),
        Unit,
    }

    impl<'de> Deserialize<'de> for Value {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct ValueVisitor;

            impl<'de> Visitor<'de> for ValueVisitor {
                type Value = Value;

                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("any XML value")
                }

                fn visit_str<E>(self, value: &str) -> Result<Value, E> {
                    Ok(Value::String(value.to_owned()))
                }

                fn visit_string<E>(self, value: String) -> Result<Value, E> {
                    Ok(Value::String(value))
                }

                fn visit_unit<E>(self) -> Result<Value, E> {
                    Ok(Value::Unit)
                }

                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
                    let mut entries = BTreeMap::new();
                    while let Some((key, value)) = map.next_entry::<String, Value>()? {
                        entries.insert(key, value);
                    }
                    Ok(Value::Map(entries))
                }
            }

            deserializer.deserialize_map(ValueVisitor)
        }
    }

    /// The deserializer resolves only the predefined entities, so this form
    /// leaves the internal subset out.
    const SERDE_DOCUMENT: &str = "<?xml version=\"1.0\" encoding=\"{label}\"?>\n\
    <r{c} a{c}=\"v{c}&#x20;{d}&amp;\" xmlns:p{c}=\"urn:p:{d}\" p{c}:b{d}=\"w{d}-{c}\">\
    <c{d} x=\"{d}\">t{c}</c{d}></r{c}>\n";

    #[test]
    fn deserialized_values_are_those_of_the_utf8_form() {
        assert_like_utf8(SERDE_DOCUMENT, |bytes, transcode| {
            let result: Result<BTreeMap<String, Value>, _> = if transcode {
                oxixml_xml::de::from_reader(std::io::BufReader::new(DecodingReader::new(bytes)))
            } else {
                oxixml_xml::de::from_reader(bytes)
            };
            result.map_err(|error| error.to_string())
        });
    }
}

/// The values a decoder-less normalization gives for a UTF-8 document are those
/// the decoder gives, so that reading with the decoder changes nothing there.
#[test]
fn decoding_utf8_changes_nothing() -> Result<(), Error> {
    let text = "<r a='x&#9;\u{e9}&amp;\ty'/>";
    let mut reader = Reader::from_str(text);
    match reader.read_event()? {
        Event::Empty(start) => {
            for attribute in start.attributes() {
                let attribute = attribute?;
                let plain = attribute.normalized_value(XmlVersion::Implicit1_0)?;
                let decoded = attribute
                    .decoded_and_normalized_value(XmlVersion::Implicit1_0, reader.decoder())?;
                assert_eq!(plain, decoded);
                assert!(matches!(decoded, Cow::Owned(_)));
            }
        }
        other => panic!("expected an empty element, got {other:?}"),
    }
    Ok(())
}

/// A UTF-8 document with a byte order mark that declares `label`.
fn marked(label: &str) -> Vec<u8> {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(declaring(label).as_bytes());
    bytes
}

/// A UTF-8 document that declares `label`.
fn declaring(label: &str) -> String {
    format!("<?xml version='1.0' encoding='{label}'?><r>é</r>")
}

/// XML 1.0 §4.3.3: "it is a fatal error for an entity including an encoding
/// declaration to be presented to the XML processor in an encoding other than
/// that named in the declaration", and the byte order mark tells which it is.
#[test]
fn a_byte_order_mark_of_another_encoding_than_declared_is_an_error() {
    for (label, conflicts) in [
        ("ISO-8859-1", true),
        ("UTF-16", true),
        ("Shift_JIS", true),
        ("UTF-8", false),
        ("utf-8", false),
    ] {
        let bytes = marked(label);
        let checked = read_with_reader(bytes.as_slice(), true);
        if conflicts {
            let Err(Error::NotWellFormed(error)) = &checked else {
                panic!("{label}: {checked:?}");
            };
            assert_eq!(
                error,
                &WellFormedError::ConflictingEncoding {
                    byte_order_mark: "UTF-8",
                    declared: label.to_owned(),
                }
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "the XML declaration names the encoding `{label}`, but the document starts \
                     with the byte order mark of UTF-8"
                )
            );
            // It is an error of the document, so both kinds of reader find it.
            assert!(read_with_ns_reader(bytes.as_slice(), true).is_err());
        } else {
            assert_eq!(checked.ok(), Some(expected()), "{label}");
        }
        // Without the checks the mark is what counts.
        assert_eq!(
            read_with_reader(bytes.as_slice(), false).ok(),
            Some(expected()),
            "{label}"
        );
    }
}

/// What [`read_with_reader`] makes of the documents above.
fn expected() -> Vec<String> {
    ["<r", "é", "</r"].map(str::to_owned).to_vec()
}

/// XML 1.0 §4.3.3: "It is a fatal error when an XML processor encounters an
/// entity with an encoding that it is unable to process."
#[test]
fn a_declared_encoding_that_is_not_supported_is_an_error() {
    for label in ["UTF-32", "UTF-7", "IBM037", "x-user-defined"] {
        for bytes in [declaring(label).into_bytes(), marked(label)] {
            let checked = read_with_reader(bytes.as_slice(), true);
            assert!(
                matches!(
                    &checked,
                    Err(Error::NotWellFormed(WellFormedError::UnsupportedEncoding(name)))
                        if name == label
                ),
                "{label}: {checked:?}"
            );
            assert_eq!(
                read_with_reader(bytes.as_slice(), false).ok(),
                Some(expected()),
                "{label}"
            );
        }
    }
    // A name that is not an `EncName` at all breaks the grammar first.
    assert!(matches!(
        read_with_reader(declaring("8 bit").as_bytes(), true),
        Err(Error::NotWellFormed(
            WellFormedError::InvalidXmlDeclaration(_)
        ))
    ));
}

/// A document that is a string already, or that was transcoded, is in UTF-8
/// whatever it declares, so the name declared is not looked at.
#[test]
fn the_declared_encoding_of_a_transcoded_document_is_passed_over() {
    for label in ["UTF-32", "UTF-16", "ISO-8859-1"] {
        let bytes = marked(label);
        assert_eq!(
            read_events(Reader::from_utf8_reader(bytes.as_slice()), true).ok(),
            Some(expected()),
            "{label}"
        );
    }
}

/// The position of a declaration that is refused counts the bytes of the document, not those its
/// text takes in UTF-8.
#[test]
fn a_position_in_an_event_counts_the_bytes_of_the_input() {
    let model = format!("{}a{}", "(".repeat(2_000), ")".repeat(2_000));
    for &(encoding, first, first_bytes, second, second_bytes) in ENCODINGS {
        let mut document = format!("<?xml version='1.0' encoding='{encoding}'?>").into_bytes();
        let event = document.len();
        document.extend_from_slice(b"<!DOCTYPE  r [<!ELEMENT a EMPTY><!-- ");
        document.extend_from_slice(first_bytes);
        document.extend_from_slice(b" -->\r\n<!-- ");
        document.extend_from_slice(second_bytes);
        document.extend_from_slice(b" --> ");
        let declaration = document.len();
        document
            .extend_from_slice(format!("<!ELEMENT r {model}><!ELEMENT b ANY>]><r/>").as_bytes());

        let mut reader = Reader::from_reader(document.as_slice());
        reader.config_mut().check_well_formedness = true;
        let mut buffer = Vec::new();
        let error = loop {
            match reader.read_event_into(&mut buffer) {
                Ok(Event::Eof) => panic!("{encoding}: the content model is accepted"),
                Ok(_) => {}
                Err(error) => break error,
            }
        };
        let position = error
            .position_in_event()
            .unwrap_or_else(|| panic!("{encoding}: {error}"));
        assert_eq!(position.bytes, (declaration - event) as u64, "{encoding}");
        assert_eq!(
            (position.lines, position.column),
            (1, 11),
            "{encoding}: {first} {second}"
        );
    }
}
