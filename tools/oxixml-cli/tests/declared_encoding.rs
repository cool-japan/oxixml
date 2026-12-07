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
