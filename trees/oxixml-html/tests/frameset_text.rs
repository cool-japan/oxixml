//! Text in the "in frameset" and "after frameset" insertion modes, where each character is a
//! token of its own: white space is inserted and anything else is a parse error. U+000C FORM
//! FEED is white space to HTML but not a character an XML DOM can hold, so inserting it raises a
//! parse error of its own, and the errors come in the order of the characters that raise them,
//! as they would were the characters handled one at a time.

use oxixml_html::{
    ParseOutput, StreamingParser, dump_tree, parse_document, parse_fragment, serialize,
};

/// Parse errors as (code, line, column, offset), in the order they were raised.
type Errors = Vec<(String, u64, u64, u64)>;

fn errors(parsed: &ParseOutput) -> Errors {
    parsed
        .errors()
        .iter()
        .map(|error| {
            let position = error.position();
            (
                error.code().to_owned(),
                position.line,
                position.column,
                position.offset,
            )
        })
        .collect()
}

fn list(errors: &[(&str, u64, u64, u64)]) -> Errors {
    errors
        .iter()
        .map(|(code, line, column, offset)| ((*code).to_owned(), *line, *column, *offset))
        .collect()
}

/// The document `source` read one byte at a time, so that each character is a token of its own.
fn byte_by_byte(source: &str) -> ParseOutput {
    let mut parser = StreamingParser::new();
    for byte in source.as_bytes().chunks(1) {
        parser.write(byte);
    }
    parser.finish()
}

const DOCTYPE: (&str, u64, u64, u64) = ("expected-doctype", 0, 10, 10);
const DROPPED: &str = "oxixml-unrepresentable-character-data";
const UNEXPECTED: &str = "unexpected-character";
const EOF: &str = "unexpected-eof";

#[test]
fn each_form_feed_after_a_frameset_raises_an_error_of_its_own() {
    let source = "<frameset></frameset>\u{c}\u{c}";
    let parsed = parse_document(source);
    assert_eq!(
        serialize(&parsed),
        "<html><head></head><frameset></frameset></html>"
    );
    assert_eq!(
        errors(&parsed),
        list(&[DOCTYPE, (DROPPED, 0, 23, 23), (DROPPED, 0, 23, 23)])
    );
    assert_eq!(
        errors(&byte_by_byte(source)),
        list(&[DOCTYPE, (DROPPED, 0, 22, 22), (DROPPED, 0, 23, 23)])
    );
    assert_eq!(
        errors(&parse_fragment(source, "frameset")),
        list(&[(DROPPED, 0, 23, 23), (DROPPED, 0, 23, 23)])
    );
}

#[test]
fn form_feeds_and_other_characters_in_a_frameset_raise_their_errors_in_order() {
    let source = "<frameset>\u{c}x\u{c}";
    let parsed = parse_document(source);
    assert_eq!(
        serialize(&parsed),
        "<html><head></head><frameset></frameset></html>"
    );
    assert_eq!(
        errors(&parsed),
        list(&[
            DOCTYPE,
            (DROPPED, 0, 13, 13),
            (UNEXPECTED, 0, 13, 13),
            (DROPPED, 0, 13, 13),
            (EOF, 0, 13, 13),
        ])
    );
    assert_eq!(
        errors(&byte_by_byte(source)),
        list(&[
            DOCTYPE,
            (DROPPED, 0, 11, 11),
            (UNEXPECTED, 0, 12, 12),
            (DROPPED, 0, 13, 13),
            (EOF, 0, 13, 13),
        ])
    );
    assert_eq!(
        errors(&parse_fragment(source, "frameset")),
        list(&[
            (DROPPED, 0, 13, 13),
            (UNEXPECTED, 0, 13, 13),
            (DROPPED, 0, 13, 13),
            (EOF, 0, 13, 13),
        ])
    );
}

#[test]
fn white_space_around_form_feeds_is_kept_in_both_frameset_modes() {
    let source = "<frameset> \u{c} x \u{c}\u{1}\u{c}</frameset>\u{c} y\u{c}\u{c}z";
    let parsed = parse_document(source);
    assert_eq!(
        serialize(&parsed),
        "<html><head></head><frameset>   </frameset> </html>"
    );
    let in_frameset = [
        (DROPPED, 0, 18, 18),
        (UNEXPECTED, 0, 18, 18),
        (DROPPED, 0, 18, 18),
        (UNEXPECTED, 0, 18, 18),
        (DROPPED, 0, 18, 18),
    ];
    let after_frameset = [
        (DROPPED, 0, 35, 35),
        (UNEXPECTED, 0, 35, 35),
        (DROPPED, 0, 35, 35),
        (DROPPED, 0, 35, 35),
        (UNEXPECTED, 0, 35, 35),
    ];
    let mut expected = vec![DOCTYPE];
    expected.extend(in_frameset);
    expected.extend(after_frameset);
    assert_eq!(errors(&parsed), list(&expected));
    let mut expected = in_frameset.to_vec();
    expected.extend(after_frameset);
    assert_eq!(errors(&parse_fragment(source, "frameset")), list(&expected));
    // Without a form feed, inserting white space raises nothing.
    let parsed = parse_document("<frameset> \tx\n</frameset> y\n");
    assert_eq!(
        dump_tree(&parsed),
        "| <html>\n|   <head>\n|   <frameset>\n|     \" \t\n\"\n|   \" \n\"\n"
    );
    assert_eq!(
        errors(&parsed),
        list(&[DOCTYPE, (UNEXPECTED, 1, 0, 14), (UNEXPECTED, 2, 0, 28)])
    );
}
