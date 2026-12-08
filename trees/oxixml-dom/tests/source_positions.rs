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

/// `position` as it is for the same text after a byte order mark, which moves
/// no line or column but is three bytes of every offset: offsets index the text
/// as given.
fn after_a_mark(position: TextPosition) -> TextPosition {
    TextPosition::new(position.line, position.column, position.offset + 3)
}

/// [`every_position`] as it is for the same text after a byte order mark.
fn every_position_after_a_mark(doc: &Document) -> Vec<Option<TextPosition>> {
    every_position(doc)
        .into_iter()
        .map(|position| position.map(after_a_mark))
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

/// The attributes of `element`, each by qualified name with its 0-based
/// `(line, column)`.
fn attribute_positions(doc: &Document, element: NodeId) -> Vec<(String, Option<(u64, u64)>)> {
    doc.attributes(element)
        .map(|attribute| {
            let name = doc
                .attr(attribute)
                .map(|data| data.qualified_name())
                .unwrap_or_default();
            (name, at(doc, attribute))
        })
        .collect()
}

#[test]
fn an_attribute_is_located_at_its_name() -> Result<(), BuildError> {
    let doc = located("<a xmlns:p=\"urn:p\" id=\"x\"   p:q='y'/>")?;
    let a = doc.document_element().expect("a document element");
    assert_eq!(at(&doc, a), Some((0, 0)));
    assert_eq!(
        attribute_positions(&doc, a),
        [
            ("xmlns:p".to_owned(), Some((0, 3))),
            ("id".to_owned(), Some((0, 19))),
            ("p:q".to_owned(), Some((0, 28))),
        ]
    );
    Ok(())
}

#[test]
fn attribute_positions_count_lines_and_columns_as_elements_do() -> Result<(), BuildError> {
    // A start tag spread over several lines, with a `CRLF` and a lone `CR`
    // among them, and characters of more than one byte before an attribute.
    let xml = "<r>\n  <e xmlns:p=\"urn:p\" a=\"1\"\r\n     p:b='2'\r   \u{e9}t\u{e9}=\"\u{1f600}\" c=\"3\"/>\n</r>";
    let doc = located(xml)?;
    let r = doc.document_element().expect("a document element");
    let [e] = elements(&doc, r)[..] else {
        panic!("one child element");
    };
    assert_eq!(at(&doc, e), Some((1, 2)));
    assert_eq!(
        attribute_positions(&doc, e),
        [
            ("xmlns:p".to_owned(), Some((1, 5))),
            ("a".to_owned(), Some((1, 21))),
            ("p:b".to_owned(), Some((2, 5))),
            ("\u{e9}t\u{e9}".to_owned(), Some((3, 3))),
            // `é` is two bytes and the emoji four, but each is one column.
            ("c".to_owned(), Some((3, 11))),
        ]
    );
    let c = doc.attributes(e).next_back().expect("the last attribute");
    let offset = xml.find("c=\"3\"").expect("the attribute is in the text");
    assert_eq!(
        doc.source_position(c),
        Some(TextPosition::new(
            3,
            11,
            u64::try_from(offset).expect("the offset fits")
        ))
    );

    // The reader entry points agree, however the source is split, and so do
    // both entry points after a byte-order mark, which moves only the offsets.
    let marked = format!("\u{feff}{xml}");
    assert_eq!(
        every_position(&located(&marked)?),
        every_position_after_a_mark(&doc)
    );
    for (text, expected) in [
        (xml, every_position(&doc)),
        (marked.as_str(), every_position_after_a_mark(&doc)),
    ] {
        for capacity in [1, 2, 3, 4, 8 * 1024] {
            let source = BufReader::with_capacity(capacity, text.as_bytes());
            let from_reader = build::parse_reader_with(source, &recording())?;
            assert_eq!(
                every_position(&from_reader),
                expected,
                "{text:?}, read {capacity} byte(s) at a time"
            );
        }
    }
    Ok(())
}

#[test]
fn the_document_node_has_no_position() -> Result<(), BuildError> {
    let doc = located("<a id=\"x\"/>")?;
    assert_eq!(at(&doc, doc.root()), None);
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
                \x20 <z\u{e9} first=\"\u{e9}\u{1f600}\"\r\n\
                \x20     second='2'\r\
                \x20     third=\"3\"/>\n\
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

        // A byte-order mark is not part of the document, so it moves no line or
        // column, but it is three bytes of the text.
        let marked = format!("\u{feff}{body}");
        let from_marked_str = build::parse_str_with(&marked, &options)?;
        assert_eq!(
            every_position(&from_marked_str),
            every_position_after_a_mark(&from_str)
        );
        let from_marked_reader = build::parse_reader_with(marked.as_bytes(), &options)?;
        assert_eq!(
            every_position(&from_marked_reader),
            every_position_after_a_mark(&from_str)
        );
    }
    Ok(())
}

#[test]
fn a_byte_order_mark_split_across_reads_moves_only_the_offsets() -> Result<(), BuildError> {
    for body in [
        "<?xml version=\"1.0\"?>\r\n<r a=\"1\">\r\n  <x>\u{e9}t\u{e9}</x>\n  <y/>\n</r>\n",
        // The first event is the document element, which the mark comes with.
        "<r a=\"1\"><y/></r>",
    ] {
        let from_str = build::parse_str_with(body, &recording())?;
        assert!(every_position(&from_str).iter().any(Option::is_some));
        let marked = format!("\u{feff}{body}");
        for (text, expected) in [
            (body, every_position(&from_str)),
            (marked.as_str(), every_position_after_a_mark(&from_str)),
        ] {
            // Sources that offer fewer bytes at once than the mark takes, and one
            // that offers the whole document.
            for capacity in [1, 2, 3, 4, 8 * 1024] {
                let source = BufReader::with_capacity(capacity, text.as_bytes());
                let doc = build::parse_reader_with(source, &recording())?;
                assert_eq!(
                    every_position(&doc),
                    expected,
                    "{text:?}, read {capacity} byte(s) at a time"
                );
            }
        }
    }
    // The first character after the mark is at offset 3 of the text.
    let doc = located("\u{feff}<r/>")?;
    let r = doc.document_element().expect("a document element");
    assert_eq!(doc.source_position(r), Some(TextPosition::new(0, 0, 3)));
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
    let mut resolver = Table(HashMap::from([(
        "foo.entity",
        "<b x=\"1\"\n   y=\"2\"/>text",
    )]));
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
    // The attributes did not come from the document text either.
    assert_eq!(
        attribute_positions(&doc, b),
        [
            ("x".to_owned(), Some((2, 2))),
            ("y".to_owned(), Some((2, 2))),
        ]
    );
    assert_eq!(doc.character_data(text), Some("text"));
    assert_eq!(at(&doc, text), Some((2, 2)));
    Ok(())
}

/// The 0-based `(line, column)` `error` is located at, for terser assertions.
fn error_at(error: &BuildError) -> Option<(u64, u64)> {
    error
        .position()
        .map(|position| (position.line, position.column))
}

#[test]
fn an_error_is_located_at_the_construct_it_was_found_in() {
    let checked = recording().with_well_formedness_checks(true);
    for (xml, options, expected) in [
        // A mismatched end tag, at its `<`.
        ("<a>\n  <b>\n</a>", recording(), (2, 0)),
        // A start tag that never closes, at its `<`.
        ("<a>\n  <b", recording(), (1, 2)),
        // A processing instruction target that is not an `NCName`, at the `<`
        // of the instruction rather than past it.
        (
            "<?xml version=\"1.0\"?>\n<?se:choice x?><a/>",
            checked.clone(),
            (1, 0),
        ),
        // An undeclared prefix, at the start tag that uses it.
        ("<a>\n  <p:b/>\n</a>", recording(), (1, 2)),
        // Character data after the document element, where it begins, rather
        // than at the comment that ends it.
        ("<a/>\n  junk<!--c-->", recording(), (0, 4)),
        // A character that text may not hold, written as itself or as a
        // character reference, where the text it is in begins rather than at
        // the markup that ends that text.
        ("<a>\n\n  x\u{1}y\n<b/></a>", recording(), (0, 3)),
        ("<a>\n  x&#1;y\n<b/></a>", recording(), (0, 3)),
        ("<a>\n  x&#xFFFE;y\n<b/></a>", recording(), (0, 3)),
        ("<a><b/>&#1;</a>", recording(), (0, 7)),
        // An element still open at the end, and no document element at all, at
        // the end of the input.
        ("<a>\n  ", recording(), (1, 2)),
        ("<!-- nothing -->\n", recording(), (1, 0)),
    ] {
        let error = build::parse_str_with(xml, &options).expect_err(xml);
        assert_eq!(error_at(&error), Some(expected), "{xml:?}: {error}");
        assert!(
            !matches!(error.without_position(), BuildError::Located { .. }),
            "{xml:?}: {error:?}"
        );
        // The reader entry points agree, however the source is split, and so do
        // both entry points after a byte-order mark, which moves only the
        // offset.
        let position = error.position().expect("the error is located");
        let marked = format!("\u{feff}{xml}");
        let from_marked_str = build::parse_str_with(&marked, &options).expect_err(xml);
        assert_eq!(from_marked_str.position(), Some(after_a_mark(position)));
        for (text, expected) in [(xml, position), (marked.as_str(), after_a_mark(position))] {
            for capacity in [1, 2, 3, 4, 8 * 1024] {
                let source = BufReader::with_capacity(capacity, text.as_bytes());
                let from_reader = build::parse_reader_with(source, &options).expect_err(text);
                assert_eq!(
                    from_reader.position(),
                    Some(expected),
                    "{text:?}, read {capacity} byte(s) at a time: {from_reader}"
                );
            }
        }
    }
}

#[test]
fn a_located_error_says_where_once() {
    let error = build::parse_str_with("<a>\n  <b>\n</a>", &recording()).expect_err("`b` is open");
    let message = error.to_string();
    assert!(message.starts_with("XML parse error: "), "{message}");
    assert!(message.ends_with(" (at line 3, column 1)"), "{message}");
    assert_eq!(message.matches("line 3").count(), 1, "{message}");
    assert_eq!(
        format!("{} (at line 3, column 1)", error.without_position()),
        message
    );

    // The position adds nothing to the chain of sources: it is that of the
    // same error parsed without positions, starting with the parser's error.
    let unlocated = build::parse_str("<a>\n  <b>\n</a>").expect_err("`b` is open");
    let sources = |error: &BuildError| -> Vec<String> {
        std::iter::successors(std::error::Error::source(error), |source| source.source())
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(sources(&error), sources(&unlocated));
    assert!(
        std::error::Error::source(&error)
            .is_some_and(|source| source.downcast_ref::<oxixml_xml::Error>().is_some()),
        "{error:?}"
    );
}

#[test]
fn an_error_in_an_external_entity_is_located_at_the_reference() {
    let mut resolver = Table(HashMap::from([("foo.entity", "<b>\n  <c>\n</b>")]));
    let error = build::parse_str_with_resolver(
        "<!DOCTYPE a [<!ENTITY foo SYSTEM \"foo.entity\">]>\n<a>\n  &foo;</a>",
        &recording(),
        &mut resolver,
    )
    .expect_err("the entity's content is not balanced");
    assert_eq!(error_at(&error), Some((2, 2)), "{error}");
}

#[test]
fn errors_are_not_located_unless_positions_are_recorded() {
    for xml in ["<a>\n  <b>\n</a>", "<a/>\n  junk<!--c-->", "<a>\n  "] {
        let error = build::parse_str(xml).expect_err(xml);
        assert_eq!(error.position(), None, "{xml:?}");
        assert!(
            !matches!(error, BuildError::Located { .. }),
            "{xml:?}: {error:?}"
        );
        let error = build::parse_reader(xml.as_bytes()).expect_err(xml);
        assert_eq!(error.position(), None, "{xml:?}");
    }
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
