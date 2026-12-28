//! Where a TriX syntax error is reported: at an offset into the input as it was given.

use oxixml_trix::{TriXParseError, TriXParser};

/// The position of a syntax error.
fn position<T>(result: Result<T, TriXParseError>) -> Option<u64> {
    match result {
        Err(TriXParseError::Syntax(error)) => Some(error.position()),
        _ => None,
    }
}

/// The position of the error of `document`, the same from a slice and from a reader.
fn error_position(document: &str) -> Option<usize> {
    let from_slice = TriXParser::new().for_slice(document).find_map(position);
    let from_reader = TriXParser::new()
        .for_reader(document.as_bytes())
        .find_map(position);
    assert_eq!(from_slice, from_reader, "{document}");
    from_slice.and_then(|position| usize::try_from(position).ok())
}

/// Each document has `¦` where the reported offset points.
#[test]
fn error_positions_are_offsets_into_the_input() {
    for marked in [
        // Inside the XML declaration ([80] EncodingDecl) and the document type declaration ([45]
        // elementdecl, [2] Char).
        "<?xml version='1.0' encoding='¦?'?><TriX/>",
        "<!DOCTYPE TriX [<!-- é --><!ELEMENT TriX ¦wrong>]><TriX/>",
        "<!DOCTYPE TriX [<!-- ¦\u{1} -->]><TriX/>",
        // Errors of the TriX grammar: behind the markup.
        "<unknown>¦</unknown>",
        "<TriX xmlns='http://www.w3.org/2004/03/trix/trix-1/'><graph><uri>http://e/ a</uri>¦</graph></TriX>",
    ] {
        for mark in ["", "\u{feff}"] {
            let marked = format!("{mark}{marked}");
            assert_eq!(
                error_position(&marked.replace('¦', "")),
                marked.find('¦'),
                "{marked}"
            );
        }
    }
}
