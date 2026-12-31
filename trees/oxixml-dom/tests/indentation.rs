//! What indentation does to the white space of a document: which of it is layout, which is
//! text, and what `xml:space` says about it.

use oxixml_dom::{
    BuilderOptions, Document, EntityPolicy, NodeId, NodeKind, SerializeOptions, build,
};

fn parse(xml: &str) -> Document {
    let options = BuilderOptions::new().with_entity_policy(EntityPolicy::Keep);
    build::parse_str_with(xml, &options).unwrap_or_else(|error| panic!("{xml}: {error}"))
}

fn reindented(xml: &str) -> String {
    parse(xml).to_xml_with(&SerializeOptions::pretty().with_reindent(true))
}

/// The first element with this name.
fn element(doc: &Document, name: &str) -> NodeId {
    let mut open = vec![doc.root()];
    while let Some(node) = open.pop() {
        if doc
            .element(node)
            .is_some_and(|data| data.local_name() == name)
        {
            return node;
        }
        let children: Vec<NodeId> = doc.children(node).collect();
        open.extend(children.into_iter().rev());
    }
    panic!("no element `{name}`");
}

#[test]
fn reindenting_replaces_the_layout_of_a_document() {
    let expected = "<a>\n  <b>\n    <c/>\n    <!-- d -->\n    <?e f?>\n  </b>\n  <g>text</g>\n</a>";
    for source in [
        expected,
        "<a><b><c/><!-- d --><?e f?></b><g>text</g></a>",
        "<a>\n        <b>\n        <c/>\n<!-- d -->\n<?e f?></b>\n\n\n<g>text</g>\n    </a>",
        "<a>\r\n\t<b>\r\n\t\t<c/> <!-- d -->\t<?e f?>\r\n\t</b>\r\n\t<g>text</g>\r\n</a>\r\n",
    ] {
        assert_eq!(reindented(source), expected, "{source:?}");
    }
}

#[test]
fn without_reindenting_the_layout_of_a_document_is_text() {
    let source = "<a>\n <b><c/></b>\n <d/></a>";
    assert_eq!(
        parse(source).to_xml_with(&SerializeOptions::pretty()),
        source
    );
    // The other way round, nothing is replaced where nothing is indented.
    let compact = SerializeOptions::new().with_reindent(true);
    assert_eq!(parse(source).to_xml_with(&compact), source);
}

#[test]
fn text_keeps_its_white_space() {
    for source in [
        "<a> </a>",
        "<a>\n\n</a>",
        "<a> one <b/> two </a>",
        "<a><b/>\n one\n <c>\n  <d/>\n </c>\n</a>",
        "<a> <b/> <![CDATA[ ]]></a>",
        "<a> <![CDATA[ ]]> </a>",
        "<!DOCTYPE a [<!ENTITY e \"x\">]>\n<a> <b/> &e; </a>",
    ] {
        assert_eq!(reindented(source), source);
    }
    assert_eq!(
        reindented("<a> <b> </b> <c> one <d> <e/> </d></c> </a>"),
        "<a>\n  <b> </b>\n  <c> one <d> <e/> </d></c>\n</a>"
    );
}

/// `SerializeOptions::pretty` promised this before, but put line breaks into `b`.
#[test]
fn mixed_content_is_on_one_line_with_all_that_it_contains() {
    let source = "<a><p>one <b><c/><d/></b></p></a>";
    let expected = "<a>\n  <p>one <b><c/><d/></b></p>\n</a>";
    assert_eq!(
        parse(source).to_xml_with(&SerializeOptions::pretty()),
        expected
    );
    assert_eq!(reindented(source), expected);
}

#[test]
fn xml_space_decides_for_an_element_and_its_descendants() {
    let source = "<a> <b xml:space=\"preserve\"> <c><d/> <e/></c><f xml:space=\"default\"> <g/><h/></f></b><i xml:space=\"other\"><j/></i></a>";
    let expected = "<a>
  <b xml:space=\"preserve\"> <c><d/> <e/></c><f xml:space=\"default\">
      <g/>
      <h/>
    </f></b>
  <i xml:space=\"other\">
    <j/>
  </i>
</a>";
    assert_eq!(reindented(source), expected);

    // It applies to a part of the document as well.
    let doc = parse(source);
    let options = SerializeOptions::pretty().with_reindent(true);
    assert_eq!(
        doc.node_to_xml(element(&doc, "c"), &options),
        "<c><d/> <e/></c>"
    );
    assert_eq!(
        doc.node_to_xml(element(&doc, "f"), &options),
        "<f xml:space=\"default\">\n  <g/>\n  <h/>\n</f>"
    );
}

#[test]
fn a_verbatim_element_is_written_as_it_is() {
    let doc = parse(
        "<a xmlns:s=\"urn:s\"><s:t><b/> <c xml:space=\"default\"><d/><e/></c></s:t><t><b/><b/></t></a>",
    );
    let options = SerializeOptions::pretty()
        .with_reindent(true)
        .with_verbatim_element(Some("urn:s"), "t")
        .with_verbatim_element(None, "u");
    assert_eq!(
        doc.to_xml_with(&options),
        "<a xmlns:s=\"urn:s\">
  <s:t><b/> <c xml:space=\"default\"><d/><e/></c></s:t>
  <t>
    <b/>
    <b/>
  </t>
</a>"
    );
    assert_eq!(
        doc.node_to_xml(element(&doc, "c"), &options),
        "<c xml:space=\"default\"><d/><e/></c>"
    );
}

/// What is laid out once stays as it is, and no text is lost or added.
#[test]
fn reindenting_is_stable_and_keeps_the_text() {
    fn text(doc: &Document) -> String {
        let mut all = String::new();
        let mut open = vec![doc.root()];
        while let Some(node) = open.pop() {
            if doc.kind(node) == Some(NodeKind::Text) {
                all += &doc.text_content(node).unwrap_or_default();
            }
            let children: Vec<NodeId> = doc.children(node).collect();
            open.extend(children.into_iter().rev());
        }
        all.split_whitespace().collect()
    }
    for source in [
        "<?xml version=\"1.0\"?><!-- a --><?b c?><d>\n<e>one</e>\n\n <f>two <g>three</g></f></d>",
        "<a>\n    <b>\n  one</b><c>\n <d>two</d> </c></a>",
        "<a xml:space=\"preserve\">\n <b> one </b>\n</a>",
    ] {
        let once = reindented(source);
        assert_eq!(reindented(&once), once, "{source}");
        assert_eq!(text(&parse(&once)), text(&parse(source)), "{source}");
    }
}
