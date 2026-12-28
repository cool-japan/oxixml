//! `oxixml lint` and `oxixml validate` read a document in the encoding its XML declaration names,
//! as a parser reading its bytes does, so that the two answer alike for it.

mod support;

use support::{TempFile, run};

const DTD: &str = "<!ELEMENT doc ANY>\n<!ATTLIST doc a CDATA #IMPLIED>\n";

const RNC: &str = "element doc { attribute a { text }?, text }\n";

/// A document in ISO-8859-1, with a character outside ASCII in an attribute value and in text.
const LATIN1: &[u8] =
    b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n<doc a=\"\xe9\">\xe9t\xe9</doc>\n";

#[test]
fn a_document_in_a_declared_encoding_is_read_in_it() {
    let dtd = TempFile::new("encoding-dtd", "dtd", DTD);
    let rnc = TempFile::new("encoding-rnc", "rnc", RNC);
    let (status, stdout, stderr) = run(&["lint", "-"], LATIN1);
    assert_eq!(status, 0, "{stdout} {stderr}");
    for args in [
        ["validate", "--dtd", dtd.path(), "-"],
        ["validate", "--rnc", rnc.path(), "-"],
    ] {
        let (status, stdout, stderr) = run(&args, LATIN1);
        assert_eq!(status, 0, "{args:?}: {stdout} {stderr}");
        assert!(stdout.contains("valid"), "{args:?}: {stdout}");
    }
}

#[test]
fn a_document_not_well_formed_in_its_declared_encoding_is_valid_for_neither() {
    let dtd = TempFile::new("encoding-dtd", "dtd", DTD);
    // The bytes of U+017F in UTF-8, in a document declared ISO-8859-1: read as declared, the name
    // holds U+00BF, which no name may.
    let mislabelled = "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n<doc\u{17f}/>\n";
    // A declaration naming UTF-16 over bytes that are not UTF-16.
    let not_utf16 = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n<doc/>\n".as_bytes();
    // A UTF-8 byte order mark before a declaration naming ISO-8859-1.
    let utf8_mark = "\u{feff}<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n<doc/>\n".as_bytes();
    // A UTF-16 byte order mark before a declaration, in UTF-16, naming UTF-8.
    let utf16_mark: Vec<u8> = std::iter::once(0xFE_u8)
        .chain(std::iter::once(0xFF))
        .chain(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><doc/>"
                .bytes()
                .flat_map(|byte| [0, byte]),
        )
        .collect();
    for text in [mislabelled.as_bytes(), not_utf16, utf8_mark, &utf16_mark] {
        let (lint, lint_stdout, lint_stderr) = run(&["lint", "-"], text);
        assert_ne!(lint, 0, "{text:?}: {lint_stdout} {lint_stderr}");
        let (status, stdout, stderr) = run(&["validate", "--dtd", dtd.path(), "-"], text);
        assert_eq!(status, 2, "{text:?}: {stdout} {stderr}");
        assert!(!stdout.contains("valid"), "{text:?}: {stdout}");
    }
}

#[test]
fn a_utf16_label_over_bytes_that_are_not_utf16_is_refused_by_every_command() {
    let dtd = TempFile::new("encoding-dtd", "dtd", DTD);
    let rnc = TempFile::new("encoding-rnc", "rnc", RNC);
    let rng = TempFile::new(
        "encoding-rng",
        "rng",
        "<element name=\"doc\" xmlns=\"http://relaxng.org/ns/structure/1.0\"><empty/></element>\n",
    );
    let schematron = TempFile::new(
        "encoding-sch",
        "sch",
        "<schema xmlns=\"http://purl.oclc.org/dsdl/schematron\"/>\n",
    );
    // Every label of the UTF-16 family, however it is spelt.
    for label in [
        "UTF-16",
        "utf-16",
        "UTF-16LE",
        "utf-16le",
        "UTF-16BE",
        "unicode",
        "ucs-2",
        "csUnicode",
        "iso-10646-ucs-2",
        "unicodeFFFE",
    ] {
        let text = format!("<?xml version=\"1.0\" encoding=\"{label}\"?>\n<doc/>\n");
        let file = TempFile::new("encoding-utf16-label", "xml", &text);
        for path in [file.path(), "-"] {
            for args in [
                vec!["lint", path],
                vec!["validate", "--dtd", dtd.path(), path],
                vec!["validate", "--rng", rng.path(), path],
                vec!["validate", "--rnc", rnc.path(), path],
                vec!["validate", "--schematron", schematron.path(), path],
            ] {
                let (status, stdout, stderr) = run(&args, text.as_bytes());
                assert_eq!(status, 2, "{label} {args:?}: {stdout} {stderr}");
                assert!(
                    stderr.contains("a UTF-16 encoding, but the document is not in UTF-16"),
                    "{label} {args:?}: {stderr}"
                );
            }
        }
    }
}

/// `text`, whose characters are all below U+0100, in ISO-8859-1.
fn latin1(text: &str) -> Vec<u8> {
    text.chars()
        .map(|character| u8::try_from(character).expect("a character of ISO-8859-1"))
        .collect()
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

/// XML 1.0 §4.3.3: a document is in the encoding it declares, whatever is done with it. Output is
/// UTF-8.
#[test]
fn every_command_reads_a_document_in_its_encoding() {
    let stylesheet = TempFile::new(
        "encoding-xsl",
        "xsl",
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:output method='text'/>\
         <xsl:template match='/'>[<xsl:value-of select='doc/@a'/>]</xsl:template></xsl:stylesheet>",
    );
    for (label, encode) in [
        ("ISO-8859-1", latin1 as fn(&str) -> Vec<u8>),
        ("UTF-16", utf16le),
    ] {
        let input = encode(&format!(
            "<?xml version=\"1.0\" encoding=\"{label}\"?>\n<doc a=\"\u{e9}\"><b>\u{fc}</b></doc>"
        ));
        for (args, expected) in [
            (
                vec!["fmt", "-"],
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<doc a=\"\u{e9}\">\n  <b>\u{fc}</b>\n</doc>\n",
            ),
            (
                vec!["fmt", "--preserve-space", "-"],
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<doc a=\"\u{e9}\"><b>\u{fc}</b></doc>\n",
            ),
            (
                vec!["canon", "--algorithm", "c14n", "-"],
                "<doc a=\"\u{e9}\"><b>\u{fc}</b></doc>",
            ),
            (vec!["query", "--xpath", "string(/doc/b)", "-"], "\u{fc}"),
            (
                vec!["query", "--xinclude", "--xpath", "string(/doc/b)", "-"],
                "\u{fc}",
            ),
            (
                vec!["transform", "--xsl", stylesheet.path(), "-"],
                "[\u{e9}]",
            ),
            (
                vec!["transform", "--xinclude", "--xsl", stylesheet.path(), "-"],
                "[\u{e9}]",
            ),
        ] {
            let (status, stdout, stderr) = run(&args, &input);
            assert_eq!(status, 0, "{label} {args:?}: {stderr}");
            assert_eq!(stdout.trim_end(), expected.trim_end(), "{label} {args:?}");
        }
        let svg = encode(&format!(
            "<?xml version=\"1.0\" encoding=\"{label}\"?>\
             <svg xmlns=\"http://www.w3.org/2000/svg\"><title>\u{e9}</title></svg>"
        ));
        let (status, stdout, stderr) = run(&["svg", "--pretty", "-"], &svg);
        assert_eq!(status, 0, "{label}: {stderr}");
        assert!(stdout.contains("<title>\u{e9}</title>"), "{stdout}");
    }
}

/// Schemas and stylesheets are XML documents too.
#[test]
fn a_schema_is_read_in_its_encoding() {
    let declaration = "<?xml version='1.0' encoding='ISO-8859-1'?>";
    for (flag, schema) in [
        (
            "--xsd",
            "<xs:schema xmlns:xs='http://www.w3.org/2001/XMLSchema'><xs:element name='\u{e9}'/></xs:schema>",
        ),
        (
            "--rng",
            "<element name='\u{e9}' xmlns='http://relaxng.org/ns/structure/1.0'><empty/></element>",
        ),
        (
            "--schematron",
            "<schema xmlns='http://purl.oclc.org/dsdl/schematron'><pattern><rule context='/*'>\
             <assert test=\"local-name() = '\u{e9}'\">no</assert></rule></pattern></schema>",
        ),
    ] {
        let schema = latin1(&format!("{declaration}{schema}"));
        let instance = TempFile::new("encoding-instance", "xml", "<\u{e9}/>");
        let other = TempFile::new("encoding-instance", "xml", "<\u{e8}/>");
        let (status, stdout, stderr) = run(&["validate", flag, "-", instance.path()], &schema);
        assert_eq!(status, 0, "{flag}: {stdout} {stderr}");
        let (status, stdout, stderr) = run(&["validate", flag, "-", other.path()], &schema);
        assert_eq!(status, 3, "{flag}: {stdout} {stderr}");
    }
}

/// XML 1.0 §4.3.3: "It is a fatal error when an XML processor encounters an entity with an encoding
/// that it is unable to process."
#[test]
fn an_encoding_that_is_not_known_is_refused() {
    for label in ["UTF-32", "UTF-7", "IBM037", "x-user-defined", "nope"] {
        let text = format!("<?xml version=\"1.0\" encoding=\"{label}\"?>\n<doc/>\n");
        for args in [vec!["lint", "-"], vec!["fmt", "-"], vec!["svg", "-"]] {
            let (status, stdout, stderr) = run(&args, text.as_bytes());
            assert_eq!(status, 2, "{label} {args:?}: {stdout} {stderr}");
            assert!(
                stderr.contains(&format!("the encoding `{label}` is not supported")),
                "{label} {args:?}: {stderr}"
            );
        }
    }
    // What does not have the form of an encoding's name is a syntax error, in its place.
    let (status, stdout, stderr) = run(
        &["lint", "-"],
        b"<?xml version='1.0' encoding='a/b'?><doc/>",
    );
    assert_eq!(status, 3, "{stderr}");
    assert!(
        stdout.starts_with("<stdin>:1:1: error: ") && stdout.contains("`a/b` does not match"),
        "{stdout}"
    );
    let utf32le: Vec<u8> = "<doc/>"
        .chars()
        .flat_map(|character| u32::from(character).to_le_bytes())
        .collect();
    let marked: Vec<u8> = [0xFF, 0xFE, 0, 0]
        .into_iter()
        .chain(utf32le.clone())
        .collect();
    for (bytes, name) in [
        (utf32le, "UTF-32"),
        (marked, "UTF-32"),
        (b"\x4C\x6F\xA7\x94\x93".to_vec(), "EBCDIC"),
    ] {
        let (status, _, stderr) = run(&["lint", "-"], &bytes);
        assert_eq!(status, 2, "{name}: {stderr}");
        assert!(
            stderr.contains(&format!("the encoding `{name}` is not supported")),
            "{name}: {stderr}"
        );
    }
}
