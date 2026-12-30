//! `Reader::error_position()` for an error inside a declaration, and the byte order mark that no
//! position counts.

use oxixml_xml::events::Event;
use oxixml_xml::reader::{NsReader, Reader};

/// Reads `document` to its first error, answering the error position and the message.
fn first_error(document: &[u8]) -> Option<(usize, String)> {
    let mut reader = NsReader::from_reader(document);
    reader.config_mut().check_well_formedness = true;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Eof) => return None,
            Ok(_) => {}
            Err(error) => {
                let position = usize::try_from(reader.error_position()).ok()?;
                return Some((position, error.to_string()));
            }
        }
    }
}

/// Documents that break the grammar of a declaration, with `¦` where they break it.
const BROKEN_DECLARATIONS: [&str; 27] = [
    // [23] XMLDecl
    "<?xml ¦encoding='UTF-8'?><r/>",
    "<?xml version='1.0' standalone='¦maybe'?><r/>",
    "<?xml version='¦2'?><r/>",
    "<?xml version='1.0' ¦valid='no'?><r/>",
    // [28] doctypedecl
    "<!DOCTYPE \r\n ¦1><r/>",
    "<!DOCTYPE r [] ¦x><r/>",
    // [28a] DeclSep
    "<!DOCTYPE r [ ¦text ]><r/>",
    // [2] Char
    "<!DOCTYPE r [<!-- é ¦\u{1} -->]><r/>",
    // [15] Comment
    "<!DOCTYPE r [<!-- a ¦-- b -->]><r/>",
    "<!DOCTYPE r [<!-- a ¦--->]><r/>",
    // [17] PITarget
    "<!DOCTYPE r [<?¦XML ?>]><r/>",
    // [45] elementdecl
    "<!DOCTYPE r [<!-- é --><!ELEMENT r¦>]><r/>",
    "<!DOCTYPE r [<!ELEMENT r (a|b¦,c)>]><r/>",
    "<!DOCTYPE r [<!ELEMENT r ¦wrong>]><r/>",
    // [52] AttlistDecl
    "<!DOCTYPE r [<!ATTLIST r a CDATA ¦unquoted>]><r/>",
    "<!DOCTYPE r [<!ATTLIST r a CDATA 'x¦<y'>]><r/>",
    // WFC Entity Declared
    "<!DOCTYPE r [<!ATTLIST r a CDATA ¦'&e;'>]><r/>",
    // [68] EntityRef, [66] CharRef
    "<!DOCTYPE r [<!ENTITY e 'a¦&b'>]><r/>",
    "<!DOCTYPE r [<!ENTITY e 'a¦&#0;'>]><r/>",
    // WFC PEs in Internal Subset
    "<!DOCTYPE r [<!ENTITY e 'a¦%b;'>]><r/>",
    // [72] PEDecl has no NDataDecl
    "<!DOCTYPE r [<!ENTITY % e SYSTEM 'e' ¦NDATA n>]><r/>",
    // [75] ExternalID, [12] PubidLiteral
    "<!DOCTYPE r [<!ENTITY e SYSTEM ¦e>]><r/>",
    "<!DOCTYPE r PUBLIC 'a¦\\b' 'c'><r/>",
    // Namespaces in XML 1.0 §7: entity and notation names are NCNames
    "<!DOCTYPE r [<!ENTITY ¦a:b 'c'>]><r/>",
    "<!DOCTYPE r [<!NOTATION ¦a:b SYSTEM 'c'>]><r/>",
    // [82] NotationDecl
    "<!DOCTYPE r [<!NOTATION n ¦'c'>]><r/>",
    "<!DOCTYPE r [\r\n<!UNKNOWN>]><r/>",
];

#[test]
fn errors_in_declarations_are_reported_where_the_grammar_is_broken() {
    for marked in BROKEN_DECLARATIONS {
        // The last document has its declaration on a line of its own, and no mark.
        let expected = marked
            .find('¦')
            .or_else(|| marked.find("<!UNKNOWN"))
            .unwrap_or_default();
        let document = marked.replace('¦', "");
        let found = first_error(document.as_bytes());
        assert_eq!(
            found.as_ref().map(|(position, _)| *position),
            Some(expected),
            "{marked}: {found:?}"
        );
    }
}

/// The offsets are those of the input, not of the text it decodes to.
#[cfg(feature = "encoding")]
#[test]
fn errors_in_declarations_of_other_encodings_are_reported_at_input_offsets() {
    let mut document =
        b"<?xml version='1.0' encoding='ISO-8859-1'?><!DOCTYPE r [<!-- \xE9\xE9 --><!ELEMENT r "
            .to_vec();
    let expected = document.len();
    document.extend_from_slice(b"wrong>]><r/>");
    assert_eq!(
        first_error(&document).map(|(position, _)| position),
        Some(expected)
    );
}

#[test]
fn the_length_of_the_byte_order_mark_is_told_once_reading_has_begun() {
    for (document, expected) in [("\u{feff}<a/>", 3), ("<a/>", 0), ("", 0)] {
        let mut from_str = Reader::from_str(document);
        assert_eq!(from_str.byte_order_mark_len(), 0);
        assert!(from_str.read_event().is_ok());
        assert_eq!(from_str.byte_order_mark_len(), expected);
        assert_eq!(from_str.buffer_position() + expected, document.len() as u64);

        // One byte at a time, so that the mark is recognized across chunks.
        let source = std::io::BufReader::with_capacity(1, document.as_bytes());
        let mut buffered = Reader::from_reader(source);
        assert!(buffered.read_event_into(&mut Vec::new()).is_ok());
        assert_eq!(buffered.byte_order_mark_len(), expected);
        assert_eq!(buffered.buffer_position() + expected, document.len() as u64);
    }
}
