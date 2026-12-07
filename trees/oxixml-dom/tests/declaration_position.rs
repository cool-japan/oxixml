//! A content model whose groups nest beyond the parser's limit is reported at its declaration,
//! inside the document type declaration that holds it, by every parsing function that records
//! source positions, however the source is split and whether or not a byte order mark comes
//! first. Lines, columns and byte offsets are 0-based, as in every `TextPosition`.

use std::io::BufReader;

use oxixml_dom::build::{self, BuilderOptions};
use oxixml_dom::{BuildError, TextPosition};

#[test]
fn a_content_model_nested_too_deeply_is_located_at_its_declaration() {
    // The declaration begins on the fifth line, after two spaces, 60 bytes into the document,
    // past line breaks of each kind, one of them in the white space after `<!DOCTYPE` that the
    // event's text leaves out.
    let unmarked = format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE\n  a [\n<!ELEMENT b EMPTY>\r\n  <!ELEMENT a {}b{}>\n]>\n<a/>",
        "(".repeat(300),
        ")".repeat(300)
    );
    let marked = format!("\u{feff}{unmarked}");
    let options = BuilderOptions::new()
        .with_source_positions(true)
        .with_well_formedness_checks(true);
    let position = |error: &BuildError| error.position();
    for (text, expected) in [
        (unmarked.as_str(), TextPosition::new(4, 2, 60)),
        (marked.as_str(), TextPosition::new(4, 2, 63)),
    ] {
        let error = build::parse_str_with(text, &options).expect_err("the model is too deep");
        assert_eq!(position(&error), Some(expected), "{error}");
        for capacity in [1, 2, 3, 4, 8 * 1024] {
            let source = BufReader::with_capacity(capacity, text.as_bytes());
            let error = build::parse_reader_with(source, &options).expect_err("too deep");
            assert_eq!(
                position(&error),
                Some(expected),
                "read {capacity} byte(s) at a time: {error}"
            );
        }
    }
    // Without positions, the error is the same and located nowhere.
    let error = build::parse_str_with(
        &unmarked,
        &BuilderOptions::new().with_well_formedness_checks(true),
    )
    .expect_err("the model is too deep");
    assert_eq!(error.position(), None);
    assert!(
        error
            .to_string()
            .contains("nests its groups more than 256 deep"),
        "{error}"
    );
}
