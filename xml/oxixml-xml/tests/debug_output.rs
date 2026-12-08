//! What `{:?}` prints for the reader's types is the same text for the same input every time,
//! whatever key the tables kept for tags with many attributes and for many namespace bindings
//! are hashed under: two readers of one document print the same.

use oxixml_xml::events::{BytesStart, Event};
use oxixml_xml::reader::NsReader;

/// The content of a start tag `e` with `count` attributes.
fn wide_tag(count: usize) -> String {
    let mut content = String::from("e");
    for i in 0..count {
        content.push_str(&format!(" a{i}=\"v\""));
    }
    content
}

#[test]
fn an_attribute_iterator_prints_the_same_once_it_has_seen_many_names() {
    for count in [31, 33, 100] {
        let content = wide_tag(count);
        let render = || {
            let start = BytesStart::from_content(content.as_str(), 1);
            let mut attributes = start.attributes();
            for _ in 0..count {
                let _ = attributes.next();
            }
            format!("{attributes:?}")
        };
        assert_eq!(render(), render(), "{count} attributes");
    }
}

#[test]
fn a_namespace_reader_prints_the_same_with_many_bindings_in_scope() {
    for count in [10, 40, 100] {
        let mut document = String::from("<root");
        for i in 0..count {
            document.push_str(&format!(" xmlns:p{i}=\"urn:example:{i}\""));
        }
        document.push_str("><p1:a p2:b=\"v\"/></root>");
        let render = || {
            let mut reader = NsReader::from_str(&document);
            let mut printed = Vec::new();
            loop {
                match reader.read_resolved_event() {
                    Ok((_, Event::Eof)) | Err(_) => break,
                    Ok(_) => printed.push(format!("{reader:?}")),
                }
            }
            printed
        };
        assert_eq!(render(), render(), "{count} bindings");
    }
}
