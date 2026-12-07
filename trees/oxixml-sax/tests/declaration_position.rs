//! A content model whose groups nest beyond the parser's limit is reported at its declaration,
//! inside the document type declaration that holds it, however the source is split and whether
//! or not a byte order mark comes first.

use oxixml_sax::{ErrorHandler, Handlers, Locator, SaxError, SaxParseException, XMLReader};

/// Keeps the [`Locator`] of every fatal error.
#[derive(Default)]
struct LocatorRecorder(Vec<Locator>);

impl ErrorHandler for LocatorRecorder {
    fn fatal_error(&mut self, exception: &SaxParseException) -> Result<(), SaxError> {
        self.0.push(exception.locator().clone());
        Ok(())
    }
}

/// The 1-based line and column and the byte offset of each fatal error that `parse` reports,
/// which must fail, with the well-formedness checks on.
fn locate_fatal_errors(
    parse: impl FnOnce(&XMLReader, &mut Handlers<'_>) -> Result<(), SaxError>,
) -> Vec<(u64, u64, u64)> {
    let mut recorder = LocatorRecorder::default();
    let mut reader = XMLReader::new();
    reader.xml_config_mut().check_well_formedness = true;
    let outcome = {
        let mut handlers = Handlers::new().with_error(&mut recorder);
        parse(&reader, &mut handlers)
    };
    assert!(outcome.is_err(), "the parse succeeded");
    recorder
        .0
        .iter()
        .map(|locator| {
            (
                locator.line_number(),
                locator.column_number(),
                locator.byte_offset(),
            )
        })
        .collect()
}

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
    let expected = (5, 3, 60);
    assert_eq!(
        locate_fatal_errors(|reader, handlers| reader.parse_str(&unmarked, handlers)),
        [expected]
    );
    let marked = format!("\u{feff}{unmarked}");
    for (text, (line, column, offset)) in
        [(unmarked.as_str(), expected), (marked.as_str(), (5, 3, 63))]
    {
        for capacity in [1, 2, 3, 4, 8 * 1024] {
            let source = std::io::BufReader::with_capacity(capacity, text.as_bytes());
            assert_eq!(
                locate_fatal_errors(|reader, handlers| reader.parse(source, handlers)),
                [(line, column, offset)],
                "read {capacity} byte(s) at a time"
            );
        }
    }
    assert_eq!(
        locate_fatal_errors(|reader, handlers| reader.parse_str(&marked, handlers)),
        [(5, 3, 63)]
    );
}
