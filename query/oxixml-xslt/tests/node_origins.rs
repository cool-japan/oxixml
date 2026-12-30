//! Which instruction made a result node, and from which source node: both counted by hand in the
//! texts below, a position being that of the `<` of a start tag, or of the first character of a
//! text node, from one.

use oxixml_infoset::{NodeKind, NodeRef, ParseOptions, Tree, XdmNode};
use oxixml_xslt::{Parameters, StaticOptions, Stylesheet, Transformation};

const SOURCE: &str = "<doc>\n  <p>one</p>\n    <p id=\"i\">two</p>\n</doc>";

/// Runs the templates `body`, which start on line 2 of the stylesheet.
fn transform(body: &str, keep: bool) -> Transformation {
    let stylesheet = format!(
        "<xsl:stylesheet version=\"2.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n{body}\n</xsl:stylesheet>"
    );
    let compiled =
        Stylesheet::compile_str_with(&stylesheet, StaticOptions::new().with_base_uri("urn:s.xsl"))
            .expect("compiles");
    let source = Tree::parse_str_with(
        SOURCE,
        ParseOptions::default()
            .document_uri("urn:in.xml")
            .record_source_positions(true),
    )
    .expect("well-formed");
    compiled
        .transform_with(&source.root(), &Parameters::new().with_node_origins(keep))
        .expect("transforms")
}

/// Every element, attribute and text node of the result as `name|text instruction source`.
fn origins(done: &Transformation) -> Vec<String> {
    fn walk(done: &Transformation, node: &NodeRef, out: &mut Vec<String>) {
        if node.node_kind() != NodeKind::Document {
            let label = match node.node_name() {
                Some(name) if node.node_kind() == NodeKind::Attribute => {
                    format!("@{}", name.local_name())
                }
                Some(name) => name.local_name().to_owned(),
                None => node.string_value(),
            };
            let origin = done.tree().origin(node).expect("the origin is kept");
            let shown = |location: Option<&oxixml_xslt::Location>| {
                location.map_or_else(|| "-".to_owned(), ToString::to_string)
            };
            out.push(format!(
                "{label} {} {}",
                shown(origin.instruction()),
                shown(origin.source())
            ));
        }
        for child in node.attributes().iter().chain(&node.children()) {
            walk(done, child, out);
        }
    }
    let mut out = Vec::new();
    walk(done, &done.root(), &mut out);
    out
}

#[test]
fn constructed_nodes_name_their_instruction_and_the_current_node() {
    let done = transform(
        "<xsl:template match=\"doc\">\n <flow><xsl:apply-templates select=\"p\"/></flow></xsl:template>\n<xsl:template match=\"p\">\n   <block a=\"1\">\n    <xsl:attribute name=\"b\" select=\"2\"/>\n    <xsl:value-of select=\".\"/></block></xsl:template>",
        true,
    );
    assert_eq!(
        origins(&done),
        [
            "flow urn:s.xsl:3:2 urn:in.xml:1:1",
            "block urn:s.xsl:5:4 urn:in.xml:2:3",
            "@a urn:s.xsl:5:4 urn:in.xml:2:3",
            "@b urn:s.xsl:6:5 urn:in.xml:2:3",
            "one urn:s.xsl:7:5 urn:in.xml:2:3",
            "block urn:s.xsl:5:4 urn:in.xml:3:5",
            "@a urn:s.xsl:5:4 urn:in.xml:3:5",
            "@b urn:s.xsl:6:5 urn:in.xml:3:5",
            "two urn:s.xsl:7:5 urn:in.xml:3:5",
        ]
    );
}

#[test]
fn a_copy_of_a_source_node_names_the_original() {
    let done = transform(
        "<xsl:template match=\"doc\">\n <xsl:copy-of select=\"p[1]\"/></xsl:template>",
        true,
    );
    assert_eq!(
        origins(&done),
        [
            "p urn:s.xsl:3:2 urn:in.xml:2:3",
            // The text starts behind `  <p>`.
            "one urn:s.xsl:3:2 urn:in.xml:2:6",
        ]
    );
}

#[test]
fn a_node_built_in_a_variable_keeps_its_origin_through_copies() {
    let done = transform(
        "<xsl:template match=\"doc\"><xsl:variable name=\"v\"><xsl:apply-templates select=\"p[2]\"/></xsl:variable>\n <xsl:copy-of select=\"$v\"/></xsl:template>\n<xsl:template match=\"p\">\n   <block/></xsl:template>",
        true,
    );
    assert_eq!(origins(&done), ["block urn:s.xsl:5:4 urn:in.xml:3:5"]);
    // A second pass over a constructed tree: the source is still what the first pass read.
    let done = transform(
        "<xsl:template match=\"doc\"><xsl:variable name=\"v\"><xsl:copy-of select=\"p[2]\"/></xsl:variable>\n <xsl:apply-templates select=\"$v/p\"/></xsl:template>\n<xsl:template match=\"p\">\n   <block/></xsl:template>",
        true,
    );
    assert_eq!(origins(&done), ["block urn:s.xsl:5:4 urn:in.xml:3:5"]);
}

#[test]
fn a_stripped_source_and_the_built_in_rules_keep_the_positions() {
    let done = transform(
        "<xsl:strip-space elements=\"*\"/><xsl:template match=\"doc\"><a>\n <xsl:apply-templates select=\"p[1]\"/></a></xsl:template>",
        true,
    );
    assert_eq!(
        origins(&done),
        [
            "a urn:s.xsl:2:58 urn:in.xml:1:1",
            "one urn:s.xsl:3:2 urn:in.xml:2:6",
        ]
    );
}

#[test]
fn origins_are_kept_on_request_only() {
    let done = transform("<xsl:template match=\"doc\"><a/></xsl:template>", false);
    let element = done.root().children().remove(0);
    assert_eq!(done.tree().origin(&element), None);
    // A node of another tree has no origin in this one.
    let kept = transform("<xsl:template match=\"doc\"><a/></xsl:template>", true);
    assert_eq!(kept.tree().origin(&element), None);
}
