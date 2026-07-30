//! End-to-end tests of the public API: the DOM that comes out, the encoding
//! sniffing that goes in, serialization, fragments, quirks mode and errors.

use oxixml_encoding::Encoding;
use oxixml_html::{
    EncodingConfidence, HTML_NAMESPACE, MATHML_NAMESPACE, Namespace, ParseOptions, QuirksMode,
    SVG_NAMESPACE, SerializeOptions, dump_tree, parse_bytes, parse_document, parse_document_with,
    parse_fragment, parse_fragment_with, serialize, serialize_node, sniff_encoding,
};

fn element(parsed: &oxixml_html::ParseOutput, namespace: &str, name: &str) -> oxixml_dom::NodeId {
    let document = parsed.document();
    document
        .get_elements_by_tag_name_ns(document.root(), Some(namespace), name)
        .next()
        .unwrap_or_else(|| panic!("no <{name}> element in {}", dump_tree(parsed)))
}

#[test]
fn the_result_is_an_ordinary_dom_document() {
    let parsed =
        parse_document("<!DOCTYPE html><html lang=en><title>T</title><body><p id=x>Hello<b>!</b>");
    let document = parsed.document();

    let html = element(&parsed, HTML_NAMESPACE, "html");
    assert_eq!(document.get_attribute(html, "lang"), Some("en"));
    assert_eq!(
        document
            .doctype()
            .and_then(|node| document.node_name(node))
            .as_deref(),
        Some("html")
    );

    let paragraph = element(&parsed, HTML_NAMESPACE, "p");
    assert_eq!(document.get_attribute(paragraph, "id"), Some("x"));
    assert_eq!(document.text_content(paragraph).as_deref(), Some("Hello!"));

    // Elements really are in the XHTML namespace, so namespace-aware consumers
    // such as XPath or canonicalization see what they expect.
    assert_eq!(
        document
            .element(paragraph)
            .and_then(|data| data.namespace_uri()),
        Some(HTML_NAMESPACE)
    );
}

#[test]
fn implied_elements_are_created() {
    let parsed = parse_document("<p>only a paragraph");
    assert_eq!(
        dump_tree(&parsed),
        "\
| <html>
|   <head>
|   <body>
|     <p>
|       \"only a paragraph\"
"
    );
}

#[test]
fn foreign_content_lands_in_the_right_namespaces() {
    let parsed = parse_document("<!DOCTYPE html><svg viewbox='0 0 1 1'><circle/></svg><math><mi>x");
    let document = parsed.document();

    let svg = element(&parsed, SVG_NAMESPACE, "svg");
    // The attribute name's camel case is restored by "adjust SVG attributes".
    assert_eq!(document.get_attribute(svg, "viewBox"), Some("0 0 1 1"));
    let _ = element(&parsed, SVG_NAMESPACE, "circle");
    let _ = element(&parsed, MATHML_NAMESPACE, "mi");
}

#[test]
fn xlink_attributes_get_their_namespace() {
    let parsed = parse_document("<!DOCTYPE html><svg><a xlink:href='u' xml:lang='en'>");
    let document = parsed.document();
    let anchor = element(&parsed, SVG_NAMESPACE, "a");
    assert_eq!(
        document.get_attribute_ns(anchor, Some("http://www.w3.org/1999/xlink"), "href"),
        Some("u")
    );
    assert_eq!(
        document.get_attribute_ns(anchor, Some(oxixml_html::XML_NAMESPACE), "lang"),
        Some("en")
    );
}

#[test]
fn template_contents_live_in_a_fragment() {
    let parsed = parse_document("<!DOCTYPE html><body><template><td>cell</td></template>");
    let document = parsed.document();
    let template = element(&parsed, HTML_NAMESPACE, "template");
    assert_eq!(document.children(template).count(), 0);

    let content = parsed
        .template_contents(template)
        .expect("the template has contents");
    // A `<td>` inside a template is kept, because the template's insertion mode
    // is chosen from its contents.
    assert_eq!(document.text_content(content).as_deref(), Some("cell"));
    assert_eq!(parsed.all_template_contents().len(), 1);
}

#[test]
fn foster_parenting_moves_content_out_of_a_table() {
    let parsed = parse_document("<!DOCTYPE html><table><b>stray</b><tr><td>ok");
    assert_eq!(
        dump_tree(&parsed),
        "\
| <!DOCTYPE html>
| <html>
|   <head>
|   <body>
|     <b>
|       \"stray\"
|     <table>
|       <tbody>
|         <tr>
|           <td>
|             \"ok\"
"
    );
}

#[test]
fn quirks_mode_is_reported() {
    assert_eq!(
        parse_document("<!DOCTYPE html><p>x").quirks_mode(),
        QuirksMode::NoQuirks
    );
    assert_eq!(parse_document("<p>x").quirks_mode(), QuirksMode::Quirks);
    assert_eq!(
        parse_document(
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\" \"x\"><p>x"
        )
        .quirks_mode(),
        QuirksMode::LimitedQuirks
    );
    assert!(QuirksMode::Quirks.is_quirks());
}

#[test]
fn parse_errors_are_collected_but_never_fatal() {
    let parsed = parse_document("<p><b>unclosed");
    assert!(!parsed.errors().is_empty());
    assert!(
        parsed
            .errors()
            .iter()
            .any(|error| error.code() == "expected-doctype")
    );
    // A well-formed document has none.
    assert!(
        parse_document("<!DOCTYPE html><title>t</title><p>x</p>")
            .errors()
            .is_empty()
    );
}

#[test]
fn the_scripting_flag_changes_how_noscript_is_parsed() {
    let with_scripts = parse_document_with(
        "<!DOCTYPE html><body><noscript><p>x</p></noscript>",
        &ParseOptions::new().with_scripting(true),
    );
    // With scripting on, the content of <noscript> is raw text.
    let noscript = element(&with_scripts, HTML_NAMESPACE, "noscript");
    assert_eq!(
        with_scripts.document().text_content(noscript).as_deref(),
        Some("<p>x</p>")
    );

    let without = parse_document("<!DOCTYPE html><body><noscript><p>x</p></noscript>");
    let _ = element(&without, HTML_NAMESPACE, "p");
    assert!(!ParseOptions::new().scripting());
}

#[test]
fn fragments_depend_on_their_context_element() {
    assert_eq!(
        dump_tree(&parse_fragment("<td>x", "tr")),
        "| <td>\n|   \"x\"\n"
    );
    assert_eq!(dump_tree(&parse_fragment("<td>x", "div")), "| \"x\"\n");
    assert!(parse_fragment("<p>x", "body").is_fragment());

    // A foreign context element starts the parser in foreign content.
    let parsed = parse_fragment_with("<circle/>", Namespace::Svg, "svg", &ParseOptions::new());
    assert_eq!(dump_tree(&parsed), "| <svg circle>\n");
}

#[test]
fn fragments_of_raw_text_elements_are_not_markup() {
    let parsed = parse_fragment("a<b>c", "title");
    assert_eq!(dump_tree(&parsed), "| \"a<b>c\"\n");
}

#[test]
fn serializing_round_trips() {
    let source = "<!DOCTYPE html><html><head><title>T</title></head><body><p>a &amp; b<br>c</p></body></html>";
    let parsed = parse_document(source);
    let html = serialize(&parsed);
    assert_eq!(html, source);

    // And parsing the output again gives the same tree.
    let again = parse_document(&html);
    assert_eq!(dump_tree(&parsed), dump_tree(&again));
}

#[test]
fn serializing_a_single_node() {
    let parsed = parse_document("<!DOCTYPE html><ul><li>one<li>two");
    let list = element(&parsed, HTML_NAMESPACE, "ul");
    assert_eq!(
        serialize_node(parsed.document(), list, &SerializeOptions::inner()),
        "<li>one</li><li>two</li>"
    );
    assert_eq!(
        serialize_node(parsed.document(), list, &SerializeOptions::outer()),
        "<ul><li>one</li><li>two</li></ul>"
    );
}

#[test]
fn raw_text_elements_are_serialized_without_escaping() {
    let parsed = parse_document("<!DOCTYPE html><body><script>if (a < b) { }</script>");
    assert!(serialize(&parsed).contains("<script>if (a < b) { }</script>"));
}

#[test]
fn unrepresentable_names_and_data_are_remembered() {
    // `a<b` is a legal HTML tag name and an illegal XML one.
    let parsed = parse_document("<a<b>");
    let document = parsed.document();
    let body = element(&parsed, HTML_NAMESPACE, "body");
    let child = document.children(body).next().expect("one child");
    assert_eq!(
        document
            .element(child)
            .map(oxixml_dom::ElementData::local_name),
        Some("a_b")
    );
    assert_eq!(parsed.original_html(child), Some("a<b"));
    assert!(
        parsed
            .errors()
            .iter()
            .any(|error| error.code() == "oxixml-unrepresentable-name")
    );
    // The dump and the serializer both use the original spelling.
    assert!(dump_tree(&parsed).contains("<a<b>"));
    assert!(serialize(&parsed).contains("<a<b>"));
}

#[test]
fn comments_with_double_hyphens_survive_the_round_trip() {
    let parsed = parse_document("<!--a--b-->");
    assert!(dump_tree(&parsed).starts_with("| <!-- a--b -->"));
    assert!(serialize(&parsed).starts_with("<!--a--b-->"));
    // The DOM itself holds an XML-legal rewriting.
    let document = parsed.document();
    let comment = document
        .children(document.root())
        .next()
        .expect("a comment");
    assert_eq!(document.character_data(comment), Some("a- -b"));
}

#[test]
fn processing_instructions_are_bogus_comments_by_default() {
    // HTML § 13.2.5.6 tag open state, U+003F: an
    // `unexpected-question-mark-instead-of-tag-name` parse error reconsumed in
    // the bogus comment state.
    let parsed = parse_document("<body><?target some data?>");
    let document = parsed.document();
    let body = element(&parsed, HTML_NAMESPACE, "body");
    let node = document.children(body).next().expect("a child");
    assert_eq!(document.character_data(node), Some("?target some data?"));
    assert!(
        parsed
            .errors()
            .iter()
            .any(|error| error.code() == "unexpected-question-mark-instead-of-tag-name")
    );
}

#[test]
fn processing_instructions_become_nodes_when_enabled() {
    let options = ParseOptions::new().with_processing_instructions(true);
    let parsed = parse_document_with("<body><?target some data?>", &options);
    let document = parsed.document();
    let body = element(&parsed, HTML_NAMESPACE, "body");
    let node = document.children(body).next().expect("a child");
    let instruction = document
        .processing_instruction(node)
        .expect("a processing instruction");
    assert_eq!(instruction.target(), "target");
    assert_eq!(instruction.data(), "some data");
}

// ------------------------------------------------------------------ encoding

#[test]
fn a_byte_order_mark_is_certain() {
    let sniffed = sniff_encoding(b"\xff\xfe<\0h\0", None);
    assert_eq!(sniffed.encoding, Encoding::Utf16Le);
    assert_eq!(sniffed.confidence, EncodingConfidence::Certain);
    assert_eq!(sniffed.bom_length, 2);
}

#[test]
fn meta_charset_is_honoured() {
    let bytes = b"<!DOCTYPE html><meta charset=\"iso-8859-1\"><p>caf\xe9";
    let parsed = parse_bytes(bytes, None);
    let paragraph = element(&parsed, HTML_NAMESPACE, "p");
    assert_eq!(
        parsed.document().text_content(paragraph).as_deref(),
        Some("caf\u{e9}")
    );
}

#[test]
fn the_transport_encoding_wins() {
    let bytes = b"<meta charset=\"utf-8\"><p>\x93x\x94";
    let parsed = parse_bytes(bytes, Some("windows-1252"));
    let paragraph = element(&parsed, HTML_NAMESPACE, "p");
    assert_eq!(
        parsed.document().text_content(paragraph).as_deref(),
        Some("\u{201c}x\u{201d}")
    );
}

#[test]
fn a_utf8_bom_is_stripped() {
    let parsed = parse_bytes("\u{feff}<p>x".as_bytes(), None);
    let paragraph = element(&parsed, HTML_NAMESPACE, "p");
    assert_eq!(
        parsed.document().text_content(paragraph).as_deref(),
        Some("x")
    );
}

#[test]
fn malformed_bytes_do_not_panic() {
    // Invalid UTF-8 decodes lossily rather than failing.
    let parsed = parse_bytes(b"<p>\xff\xfe\x00ok", Some("utf-8"));
    assert!(!dump_tree(&parsed).is_empty());
}

#[test]
fn enormous_nesting_does_not_overflow_the_stack() {
    let input = "<div>".repeat(2000);
    let parsed = parse_document(&input);
    // Dropping the document must not recurse either.
    drop(parsed);
}

////////////////////////////////////////////////////////////////////////////////////////////////////
// Regression: HTML § 13.3 fragment serialization, and depth robustness
////////////////////////////////////////////////////////////////////////////////////////////////////

#[test]
fn template_contents_are_serialized() {
    // A `template` element's content lives in a separate fragment, not in its
    // child list; writing the (always empty) child list discarded every
    // template body.
    let parsed = parse_document("<template>hello<b>x</b></template>");
    assert_eq!(
        serialize(&parsed),
        "<html><head><template>hello<b>x</b></template></head><body></body></html>"
    );

    // And the result is a fixed point.
    let again = parse_document(&serialize(&parsed));
    assert_eq!(serialize(&again), serialize(&parsed));
}

#[test]
fn a_leading_newline_in_pre_survives_a_round_trip() {
    // HTML § 13.3: tree construction swallows one U+000A right after `<pre>`,
    // `<textarea>` and `<listing>`, so the serializer has to put it back or the
    // document loses one newline per round trip.
    for tag in ["pre", "textarea", "listing"] {
        let source = format!("<body><{tag}>\n\nfoo</{tag}>");
        let first = serialize(&parse_document(&source));
        let second = serialize(&parse_document(&first));
        assert!(
            first.contains(&format!("<{tag}>\n\nfoo</{tag}>")),
            "{tag}: {first}"
        );
        assert_eq!(second, first, "{tag} serialization is not a fixed point");
    }

    // An element whose text does not start with a newline is untouched.
    let once = serialize(&parse_document("<body><pre>foo</pre>"));
    assert!(once.contains("<pre>foo</pre>"), "{once}");
    assert_eq!(serialize(&parse_document(&once)), once);
}

#[test]
fn a_deeply_nested_document_parses_and_serializes() {
    // Both tree construction and serialization used to fall over here: the
    // former was quadratic in the nesting depth, the latter recursed once per
    // level and aborted the process with a stack overflow.
    const DEPTH: usize = 100_000;
    let mut source = String::from("<!DOCTYPE html><html><body>");
    source.push_str(&"<div>".repeat(DEPTH));
    source.push('x');
    source.push_str(&"</div>".repeat(DEPTH));
    source.push_str("</body></html>");

    let parsed = parse_document(&source);
    let serialized = serialize(&parsed);
    assert_eq!(serialized.matches("<div>").count(), DEPTH);
    assert_eq!(serialized.matches("</div>").count(), DEPTH);
    assert!(serialized.contains("x"));
}
