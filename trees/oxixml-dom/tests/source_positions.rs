//! Where each node began in the source text, which the parsing functions record
//! only when asked to.
//!
//! The positions live in a table on the document rather than in the nodes, so a
//! document built without them costs nothing extra. When they are recorded, a
//! node is located at the character that opens its markup, so that a diagnostic
//! points at the construct rather than past it. Lines, columns and byte offsets
//! are all 0-based, as in every `TextPosition`.

use std::collections::HashMap;
use std::io::BufReader;

use oxixml_dom::build::{self, BuilderOptions};
use oxixml_dom::external::{ExternalEntity, ExternalEntityError, ExternalEntityResolver};
use oxixml_dom::{BuildError, Document, NodeId, NodeKind, TextPosition};

/// The default options with source positions turned on.
fn recording() -> BuilderOptions {
    BuilderOptions::new().with_source_positions(true)
}

/// Parses `xml` with source positions recorded.
fn located(xml: &str) -> Result<Document, BuildError> {
    build::parse_str_with(xml, &recording())
}

/// The 0-based `(line, column)` of `node`, for terser assertions.
fn at(doc: &Document, node: NodeId) -> Option<(u64, u64)> {
    doc.source_position(node)
        .map(|position| (position.line, position.column))
}

/// The children of `parent`, in order.
fn children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    doc.children(parent).collect()
}

/// The element children of `parent`, in order.
fn elements(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    doc.children(parent)
        .filter(|&child| doc.kind(child) == Some(NodeKind::Element))
        .collect()
}

/// Every slot of the arena, in creation order, with the position recorded for it.
fn every_position(doc: &Document) -> Vec<Option<TextPosition>> {
    (0..doc.len())
        .map(|index| {
            let index = u32::try_from(index).expect("the arena index fits in a u32");
            doc.source_position(NodeId::from_index(index))
        })
        .collect()
}

#[test]
fn nothing_is_recorded_unless_it_is_asked_for() -> Result<(), BuildError> {
    let xml = "<a>\n  <b>text</b>\n</a>";
    for doc in [
        build::parse_str(xml)?,
        build::parse_reader(xml.as_bytes())?,
        build::parse_str_with(xml, &BuilderOptions::new().with_source_positions(false))?,
    ] {
        assert!(every_position(&doc).iter().all(Option::is_none));
    }
    Ok(())
}

#[test]
fn an_element_is_located_at_the_start_of_its_start_tag() -> Result<(), BuildError> {
    let doc = located(
        "<?xml version=\"1.0\"?>\n\
         <root>\n\
         \x20 <first/>\n\
         \x20 <second>\n\
         \x20   <deep/>\n\
         \x20 </second>\n\
         </root>",
    )?;
    let root = doc.document_element().expect("a document element");
    assert_eq!(at(&doc, root), Some((1, 0)));
    let [first, second] = elements(&doc, root)[..] else {
        panic!("two child elements");
    };
    assert_eq!(at(&doc, first), Some((2, 2)));
    assert_eq!(at(&doc, second), Some((3, 2)));
    let deep = elements(&doc, second)[0];
    assert_eq!(at(&doc, deep), Some((4, 4)));
    // `Display` gives the 1-based form a person expects to read.
    assert_eq!(
        doc.source_position(deep)
            .map(|position| position.to_string()),
        Some("line 5, column 5".to_owned())
    );
    Ok(())
}

#[test]
fn every_kind_of_parsed_node_is_located_at_its_markup() -> Result<(), BuildError> {
    let doc = located(
        "<!DOCTYPE a>\n\
         <a>text\n\
         <!--note-->\n\
         <?target data?><![CDATA[raw]]>&undeclared;</a>",
    )?;
    let doctype = doc.first_child(doc.root()).expect("the doctype");
    assert_eq!(doc.kind(doctype), Some(NodeKind::DocumentType));
    assert_eq!(at(&doc, doctype), Some((0, 0)));

    let a = doc.document_element().expect("a document element");
    assert_eq!(at(&doc, a), Some((1, 0)));
    let kinds_and_positions: Vec<_> = children(&doc, a)
        .into_iter()
        .map(|child| (doc.kind(child), at(&doc, child)))
        .collect();
    assert_eq!(
        kinds_and_positions,
        [
            (Some(NodeKind::Text), Some((1, 3))),
            (Some(NodeKind::Comment), Some((2, 0))),
            (Some(NodeKind::Text), Some((2, 11))),
            (Some(NodeKind::ProcessingInstruction), Some((3, 0))),
            (Some(NodeKind::CdataSection), Some((3, 15))),
            (Some(NodeKind::EntityReference), Some((3, 30))),
        ]
    );
    Ok(())
}

#[test]
fn a_text_node_is_located_at_its_first_contribution() -> Result<(), BuildError> {
    // Character data reaches the builder in pieces — plain text, references, CDATA
    // sections merged into the text — and the node belongs where the first piece
    // began, leading white space included.
    let options = recording().with_cdata_as_text(true);
    let doc = build::parse_str_with(
        "<r>\n\
         \x20 <p>\n\
         \x20   lead &amp; more</p>\n\
         \x20 <q><![CDATA[cdata]]> after</q>\n\
         \x20 <s>&amp;tail</s>\n\
         </r>",
        &options,
    )?;
    let r = doc.document_element().expect("a document element");
    let [p, q, s] = elements(&doc, r)[..] else {
        panic!("three child elements");
    };
    for (element, text, position) in [
        (p, "\n    lead & more", (1, 5)),
        (q, "cdata after", (3, 5)),
        (s, "&tail", (4, 5)),
    ] {
        let [node] = children(&doc, element)[..] else {
            panic!("one text node");
        };
        assert_eq!(doc.character_data(node), Some(text));
        assert_eq!(at(&doc, node), Some(position), "{text:?}");
    }
    Ok(())
}

#[test]
fn every_line_end_starts_a_line_and_columns_count_characters() -> Result<(), BuildError> {
    let doc = located("<a>\r\n<b/>\r<c/>\n\u{e9}\u{1f600}<d/></a>")?;
    let a = doc.document_element().expect("a document element");
    let [b, c, d] = elements(&doc, a)[..] else {
        panic!("three child elements");
    };
    assert_eq!(at(&doc, b), Some((1, 0)));
    assert_eq!(at(&doc, c), Some((2, 0)));
    // `é` is two bytes and the emoji four, but each is one column.
    assert_eq!(doc.source_position(d), Some(TextPosition::new(3, 2, 21)));
    Ok(())
}

#[test]
fn attribute_and_document_nodes_have_no_position() -> Result<(), BuildError> {
    let doc = located("<a xmlns:p=\"urn:p\" id=\"x\"/>")?;
    assert_eq!(at(&doc, doc.root()), None);
    let a = doc.document_element().expect("a document element");
    assert_eq!(at(&doc, a), Some((0, 0)));
    let attributes: Vec<NodeId> = doc.attributes(a).collect();
    assert_eq!(attributes.len(), 2);
    for attribute in attributes {
        assert_eq!(at(&doc, attribute), None);
    }
    Ok(())
}

#[test]
fn the_reader_entry_points_record_the_same_positions() -> Result<(), BuildError> {
    let body = "<?xml version=\"1.0\"?>\r\n\
                <!DOCTYPE r [<!ENTITY e \"entity text\">]>\r\n\
                <r a=\"1\">\r\n\
                \x20 <!-- \u{e9}t\u{e9} -->\r\n\
                \x20 <x>&e; &amp; \u{1f600}</x><![CDATA[c\r\nd]]>\r\
                \x20 <?pi data?>\n\
                \x20 <y/>\n\
                </r>\n";
    for options in [recording(), recording().with_cdata_as_text(true)] {
        let from_str = build::parse_str_with(body, &options)?;
        assert!(every_position(&from_str).iter().any(Option::is_some));

        let from_reader = build::parse_reader_with(body.as_bytes(), &options)?;
        assert_eq!(every_position(&from_reader), every_position(&from_str));

        // A reader that hands over one byte at a time splits every line end.
        let trickle = BufReader::with_capacity(1, body.as_bytes());
        let from_trickle = build::parse_reader_with(trickle, &options)?;
        assert_eq!(every_position(&from_trickle), every_position(&from_str));

        // A byte-order mark is not part of the document, so it moves nothing.
        let marked = format!("\u{feff}{body}");
        let from_marked_str = build::parse_str_with(&marked, &options)?;
        assert_eq!(every_position(&from_marked_str), every_position(&from_str));
        let from_marked_reader = build::parse_reader_with(marked.as_bytes(), &options)?;
        assert_eq!(
            every_position(&from_marked_reader),
            every_position(&from_str)
        );
    }
    Ok(())
}

#[test]
fn only_parsed_nodes_have_a_position() -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = located("<a>\n  <b>x<!--c-->y</b>\n  <c/>\n</a>")?;
    let a = doc.document_element().expect("a document element");
    let [b, c] = elements(&doc, a)[..] else {
        panic!("two child elements");
    };

    // A node created or cloned after parsing did not come from the text.
    let created = doc.create_element("new")?;
    doc.append_child(a, created)?;
    assert_eq!(at(&doc, created), None);
    let clone = doc.clone_node(b, true)?;
    assert_eq!(at(&doc, clone), None);
    let other = located("<other/>")?;
    let imported = doc.import_node(&other, other.document_element().expect("root"), true)?;
    assert_eq!(at(&doc, imported), None);

    // A parsed node keeps its position wherever it is moved.
    doc.remove_child(a, c)?;
    doc.append_child(b, c)?;
    assert_eq!(at(&doc, c), Some((2, 2)));

    // Merging text nodes keeps the position of the first.
    let comment = children(&doc, b)[1];
    assert_eq!(doc.kind(comment), Some(NodeKind::Comment));
    doc.remove_child(b, comment)?;
    doc.normalize(b)?;
    let text = children(&doc, b)[0];
    assert_eq!(doc.character_data(text), Some("xy"));
    assert_eq!(at(&doc, text), Some((1, 5)));
    Ok(())
}

/// A resolver backed by a table, so that splicing needs no file system.
struct Table(HashMap<&'static str, &'static str>);

impl ExternalEntityResolver for Table {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        Ok(self.0.get(entity.system_id).map(|text| (*text).to_owned()))
    }
}

#[test]
fn a_node_from_an_external_entity_is_located_at_the_reference() -> Result<(), BuildError> {
    let mut resolver = Table(HashMap::from([("foo.entity", "<b/>text")]));
    let doc = build::parse_str_with_resolver(
        "<!DOCTYPE a [<!ENTITY foo SYSTEM \"foo.entity\">]>\n<a>\n  &foo;</a>",
        &recording(),
        &mut resolver,
    )?;
    let a = doc.document_element().expect("a document element");
    let [leading, b, text] = children(&doc, a)[..] else {
        panic!("text, the spliced element and the spliced text");
    };
    assert_eq!(doc.character_data(leading), Some("\n  "));
    assert_eq!(at(&doc, leading), Some((1, 3)));
    assert_eq!(doc.kind(b), Some(NodeKind::Element));
    assert_eq!(at(&doc, b), Some((2, 2)));
    assert_eq!(doc.character_data(text), Some("text"));
    assert_eq!(at(&doc, text), Some((2, 2)));
    Ok(())
}

#[test]
fn a_builder_driven_by_another_event_source_records_nothing() -> Result<(), BuildError> {
    let mut builder = build::DocumentBuilder::with_options(recording());
    builder.push_element_start(None, "a")?;
    builder.push_text("text");
    builder.push_element_end()?;
    let doc = builder.finish()?;
    assert!(every_position(&doc).iter().all(Option::is_none));
    Ok(())
}
