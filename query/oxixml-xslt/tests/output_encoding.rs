//! The `encoding` of a result: the characters that the encoding does not have, and the properties
//! that turn the text of a result into bytes.

use oxixml_infoset::Tree;
use oxixml_xslt::{OutputMethod, Parameters, Stylesheet, Transformation, XsltResult, serialize};

fn transform(output: &str, body: &str) -> XsltResult<Transformation> {
    let stylesheet = format!(
        "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
           <xsl:output omit-xml-declaration='yes' {output}/>\
           <xsl:template match='/'>{body}</xsl:template>\
         </xsl:stylesheet>"
    );
    let source = Tree::parse_str("<a/>").expect("the source is well-formed");
    let parameters = Parameters::new()
        .with_base_output_uri("file:///out/")
        .with_secondary_trees();
    Stylesheet::compile_str(&stylesheet)?.transform_with(&source.root(), &parameters)
}

/// Serialization 3.1 §5.1.3: a character that the encoding does not have is written as a character
/// reference, whatever the encoding is.
#[test]
fn a_character_that_the_encoding_does_not_have_becomes_a_reference() {
    let body = "<e a='\u{e9}\u{20ac}\u{65e5}'>\u{e9}\u{20ac}\u{65e5}<c>\u{e9}\u{65e5}</c></e>";
    for (encoding, expected, bytes) in [
        (
            "windows-1252",
            "<e a=\"\u{e9}\u{20ac}&#26085;\">\u{e9}\u{20ac}&#26085;<c><![CDATA[\u{e9}]]>&#26085;</c></e>",
            &b"<e a=\"\xE9\x80&#26085;\">\xE9\x80&#26085;<c><![CDATA[\xE9]]>&#26085;</c></e>"[..],
        ),
        (
            "ISO-8859-1",
            "<e a=\"\u{e9}&#8364;&#26085;\">\u{e9}&#8364;&#26085;<c><![CDATA[\u{e9}]]>&#26085;</c></e>",
            b"<e a=\"\xE9&#8364;&#26085;\">\xE9&#8364;&#26085;<c><![CDATA[\xE9]]>&#26085;</c></e>",
        ),
        (
            "us-ascii",
            "<e a=\"&#233;&#8364;&#26085;\">&#233;&#8364;&#26085;<c>&#233;&#26085;</c></e>",
            b"<e a=\"&#233;&#8364;&#26085;\">&#233;&#8364;&#26085;<c>&#233;&#26085;</c></e>",
        ),
        (
            "UTF-8",
            "<e a=\"\u{e9}\u{20ac}\u{65e5}\">\u{e9}\u{20ac}\u{65e5}<c><![CDATA[\u{e9}\u{65e5}]]></c></e>",
            "<e a=\"\u{e9}\u{20ac}\u{65e5}\">\u{e9}\u{20ac}\u{65e5}<c><![CDATA[\u{e9}\u{65e5}]]></c></e>"
                .as_bytes(),
        ),
    ] {
        let output = format!("encoding='{encoding}' cdata-section-elements='c'");
        let result = transform(&output, body).expect("the stylesheet is right");
        assert_eq!(result.as_str(), expected, "{encoding}");
        let encoded = result.output_properties().encode(result.as_str());
        assert_eq!(encoded.expect("can be encoded"), bytes, "{encoding}");
    }
}

/// The same holds of a result that is written without a tree: by the `json` method, whose escape
/// stands for the character, and with `build-tree="no"`.
#[test]
fn a_result_without_a_tree_has_references_and_escapes_as_well() {
    let map = "<xsl:sequence select=\"map{'\u{e9}': '\u{20ac}\u{65e5}'}\"/>";
    let element = "<e a='\u{e9}\u{65e5}'>\u{20ac}\u{65e5}<xsl:comment>\u{e9}</xsl:comment></e>";
    for (output, body, expected) in [
        (
            "method='json' encoding='windows-1252'",
            map,
            &b"{\"\xE9\":\"\x80\\u65E5\"}"[..],
        ),
        (
            "method='json' encoding='Shift_JIS'",
            map,
            b"{\"\\u00E9\":\"\\u20AC\x93\xFA\"}",
        ),
        (
            "method='json' encoding='us-ascii'",
            map,
            b"{\"\\u00E9\":\"\\u20AC\\u65E5\"}",
        ),
        (
            "build-tree='no' encoding='windows-1252'",
            element,
            b"<e a=\"\xE9&#26085;\">\x80&#26085;<!--\xE9--></e>",
        ),
        (
            "build-tree='no' encoding='ISO-8859-1'",
            element,
            b"<e a=\"\xE9&#26085;\">&#8364;&#26085;<!--\xE9--></e>",
        ),
        (
            "build-tree='no' encoding='UTF-8'",
            element,
            "<e a=\"\u{e9}\u{65e5}\">\u{20ac}\u{65e5}<!--\u{e9}--></e>".as_bytes(),
        ),
    ] {
        let result = transform(output, body).expect("the stylesheet is right");
        let encoded = result.output_properties().encode(result.as_str());
        assert_eq!(encoded.expect("can be encoded"), expected, "{output}");
    }
    // Nothing can stand for the character in a comment.
    let result =
        transform("build-tree='no' encoding='US-ASCII'", element).expect("the stylesheet is right");
    let encoded = result.output_properties().encode(result.as_str());
    let error = encoded.expect_err("it is in the comment");
    assert_eq!(error.code(), Some("SERE0008"));
}

/// The encoder of Shift_JIS and EUC-JP has bytes for a yen sign and a minus sign that a parser reads
/// as a backslash and a full-width hyphen. A reference keeps them. In a text they are what the
/// encoding has.
#[test]
fn a_yen_sign_and_a_minus_sign_stay_what_they_are() {
    let price = "<p a='\u{a5}1'>\u{a5}1 \u{2212}5 \u{ffe5}</p>";
    let map = "<xsl:sequence select=\"map{'p': '\u{a5}1 \u{2212}5'}\"/>";
    for (encoding, yen, escaped_yen) in [
        ("Shift_JIS", "&#165;", "\\u00A5"),
        ("EUC-JP", "&#165;", "\\u00A5"),
        // It has a yen sign beside the backslash.
        ("ISO-2022-JP", "\u{a5}", "\u{a5}"),
    ] {
        let written = |output: &str, body: &str| {
            let result = transform(&format!("{output} encoding='{encoding}'"), body)
                .expect("the stylesheet is right");
            let bytes = result.output_properties().encode(result.as_str());
            decode(encoding, &bytes.expect("can be encoded"))
        };
        for output in [
            "method='xml'",
            "method='html' indent='no'",
            "method='xml' build-tree='no'",
        ] {
            assert_eq!(
                written(output, price),
                format!("<p a=\"{yen}1\">{yen}1 &#8722;5 \u{ffe5}</p>"),
                "{encoding} {output}"
            );
        }
        assert_eq!(
            written("method='json'", map),
            format!("{{\"p\":\"{escaped_yen}1 \\u22125\"}}"),
            "{encoding}"
        );
    }
    let result = transform("method='text' encoding='Shift_JIS'", "\u{a5}1 \u{2212}5")
        .expect("the stylesheet is right");
    let bytes = result.output_properties().encode(result.as_str());
    assert_eq!(bytes.expect("can be encoded"), b"\x5C1 \x81\x7C5");
}

/// The text that a parser reads.
fn decode(encoding: &str, bytes: &[u8]) -> String {
    let encoding = oxixml_encoding::Encoding::for_label(encoding).expect("is known");
    let mut text = String::new();
    encoding
        .new_decoder()
        .decode_to_string(bytes, &mut text, true)
        .expect("is valid");
    text
}

/// Each secondary result has the properties that it was written with, and they write it again.
#[test]
fn the_properties_of_a_secondary_result_are_settled() {
    let result = transform(
        "encoding='ISO-8859-2'",
        "<xsl:result-document href='page'><html><body><p>1</p><p>2</p></body></html></xsl:result-document>\
         <xsl:result-document href='data' indent='yes' encoding='UTF-16'><d><e/></d></xsl:result-document>\
         <xsl:result-document href='text' method='text'>\u{104}</xsl:result-document>\
         <xsl:result-document href='map' method='json'><xsl:sequence select=\"map{'k': 1}\"/></xsl:result-document>",
    )
    .expect("the stylesheet is right");
    let expected = [
        ("file:///out/page", OutputMethod::Xml, true, "ISO-8859-2"),
        ("file:///out/data", OutputMethod::Xml, true, "UTF-16"),
        ("file:///out/text", OutputMethod::Text, false, "ISO-8859-2"),
        ("file:///out/map", OutputMethod::Json, false, "ISO-8859-2"),
    ];
    assert_eq!(result.secondary_results().len(), expected.len());
    for (position, (uri, text)) in result.secondary_results().iter().enumerate() {
        let properties = result
            .secondary_output_properties(position)
            .expect("every result has some");
        assert_eq!(
            (
                uri.as_str(),
                properties.method,
                properties.indent,
                properties.encoding.as_str()
            ),
            expected[position]
        );
        if let Some(tree) = result.secondary_tree(position) {
            assert_eq!(&serialize(tree, properties), text, "{uri}");
        }
    }
    assert!(result.secondary_output_properties(expected.len()).is_none());
    let (_, text) = &result.secondary_results()[2];
    let properties = result.secondary_output_properties(2).expect("it has some");
    assert_eq!(properties.encode(text).expect("can be encoded"), b"\xA1");
}
