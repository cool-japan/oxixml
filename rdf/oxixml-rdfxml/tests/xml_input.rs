//! What an RDF/XML document is as an XML document: well-formed, namespace-well-formed, and copied
//! faithfully into XML literals.

use oxixml_model::Triple;
use oxixml_rdfxml::{RdfXmlParser, RdfXmlSyntaxError};

/// An RDF/XML document with `declarations` in its internal subset and `property` in a node
/// element about `http://example.com/s`.
fn document(declarations: &str, property: &str) -> String {
    format!(
        r#"<!DOCTYPE rdf:RDF [{declarations}]><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="http://example.org/"><rdf:Description rdf:about="http://example.com/s">{property}</rdf:Description></rdf:RDF>"#
    )
}

fn literal(content: &str) -> String {
    document(
        "",
        &format!(r#"<ex:p rdf:parseType="Literal">{content}</ex:p>"#),
    )
}

fn parse(document: &str) -> Result<Vec<Triple>, RdfXmlSyntaxError> {
    RdfXmlParser::new().for_slice(document).collect()
}

/// Each document breaks one constraint of XML 1.0 or of Namespaces in XML 1.0.
#[test]
fn input_that_is_not_well_formed_is_refused() {
    let whole = document("", "");
    for (document, expected) in [
        // XML 1.0 WFC Unique Att Spec, inside an XML literal and outside of one.
        (
            literal("<a b='1' b='2'/>"),
            "the attribute `b` is specified more than once",
        ),
        // Namespaces in XML 1.0 §6.3: two prefixes for one namespace name.
        (
            literal("<a xmlns:x='urn:n' xmlns:y='urn:n' x:b='1' y:b='2'/>"),
            "the attribute `y:b` is specified more than once",
        ),
        // Namespaces in XML 1.0, NSC Prefix Declared.
        (literal("<a><p:b/></a>"), r#"unknown namespace prefix "p""#),
        (literal("<a p:b='1'/>"), r#"unknown namespace prefix "p""#),
        // [14] CharData.
        (
            literal("a]]>b"),
            "the sequence `]]>` is not allowed in character data",
        ),
        // WFC No < in Attribute Values.
        (
            literal("<a b='<'/>"),
            "value of the attribute `b` contains a literal `<`",
        ),
        // WFC Entity Declared, in an attribute value.
        (
            literal("<a b='&undeclared;'/>"),
            "reference to the undeclared entity `undeclared`",
        ),
        // [15] Comment.
        (
            literal("<!-- a -- b -->"),
            "forbidden string `--` was found in a comment",
        ),
        // [1] document.
        (
            format!("{whole}<a/>"),
            "the document has more than one root element",
        ),
        (
            whole.replace("</rdf:RDF>", ""),
            "start tag not closed: `</rdf:RDF>` not found before end of input",
        ),
    ] {
        let from_slice = parse(&document).map_err(|error| error.to_string());
        let from_reader = RdfXmlParser::new()
            .for_reader(document.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string());
        for result in [from_slice, from_reader] {
            let error = result.expect_err(&document);
            assert!(error.contains(expected), "{error}\n{document}");
        }
    }
}

/// An XML literal is read without the document around it: every prefix in it is declared once, and
/// its references and quotes are those of XML (Canonical XML 1.1 §2.3, attribute nodes).
#[test]
fn an_xml_literal_of_a_well_formed_document_is_well_formed() -> Result<(), RdfXmlSyntaxError> {
    let declared = r#" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="http://example.org/""#;
    for (content, expected) in [
        (
            r#"<a xmlns:z="urn:z" z:q="1"><b xmlns:z="urn:y"/></a>"#,
            format!(r#"<a z:q="1"{declared} xmlns:z="urn:z"><b xmlns:z="urn:y"></b></a>"#),
        ),
        (
            r#"<a q='x"y'/>"#,
            format!(r#"<a q="x&quot;y"{declared}></a>"#),
        ),
        (
            r#"<a q="&e;-&amp;&lt;"/>"#,
            format!(r#"<a q="http://ent/-&amp;&lt;"{declared}></a>"#),
        ),
        (
            r#"<a xmlns:z="http://e/?a&amp;b"/>"#,
            format!(r#"<a{declared} xmlns:z="http://e/?a&amp;b"></a>"#),
        ),
        (
            r#"<a xmlns:z="&e;"/>"#,
            format!(r#"<a{declared} xmlns:z="http://ent/"></a>"#),
        ),
    ] {
        let document = document(
            r#"<!ENTITY e "http://ent/">"#,
            &format!(r#"<ex:p rdf:parseType="Literal">{content}</ex:p>"#),
        );
        let triples = parse(&document)?;
        let values: Vec<String> = triples
            .iter()
            .map(|triple| match &triple.object {
                oxixml_model::Term::Literal(literal) => literal.value().to_owned(),
                other => other.to_string(),
            })
            .collect();
        assert_eq!(values, [expected], "{content}");
    }
    Ok(())
}

/// Namespaces in XML 1.0 §2.3: a namespace name is the normalized value of its declaration.
#[test]
fn references_in_a_namespace_name_are_replaced_once() -> Result<(), RdfXmlSyntaxError> {
    for (declaration, expected) in [
        ("http://e/?a&amp;b=", "http://e/?a&b=q"),
        ("&e;", "http://ent/?x&y=q"),
        ("&e;&#x26;z=", "http://ent/?x&y=&z=q"),
    ] {
        let document = document(
            r#"<!ENTITY e "http://ent/?x&#38;#38;y=">"#,
            &format!(r#"<w:q xmlns:w="{declaration}">v</w:q>"#),
        );
        let predicates: Vec<String> = parse(&document)?
            .iter()
            .map(|triple| triple.predicate.as_str().to_owned())
            .collect();
        assert_eq!(predicates, [expected], "{declaration}");
    }
    Ok(())
}

/// The position is one in the input as given. The mark is three bytes in UTF-8.
#[test]
fn the_buffer_position_counts_a_byte_order_mark() {
    let start = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="http://e/s"><rdf:value>v</rdf:value>"#;
    let rest = "</rdf:Description></rdf:RDF>";
    for mark in ["", "\u{feff}"] {
        let document = format!("{mark}{start}{rest}");
        let expected = u64::try_from(mark.len() + start.len()).ok();
        let mut slice = RdfXmlParser::new().for_slice(&document);
        assert!(matches!(slice.next(), Some(Ok(_))));
        assert_eq!(Some(slice.buffer_position()), expected);
        let mut reader = RdfXmlParser::new().for_reader(document.as_bytes());
        assert!(matches!(reader.next(), Some(Ok(_))));
        assert_eq!(Some(reader.buffer_position()), expected);
    }
}

/// A document in another encoding is refused, but reading may go on after the error. When another
/// crate of the build switches on the encodings of `oxixml-xml`, the rest is decoded, and a
/// namespace name that ISO-8859-1 cannot spell is still the name that was written.
#[test]
fn a_namespace_name_the_encoding_cannot_spell_is_read_as_written() {
    let document = "<?xml version='1.0' encoding='ISO-8859-1'?>\
        <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:ex='http://e/&#x4e2d;/'>\
        <rdf:Description rdf:about='http://e/s'><ex:p>v</ex:p></rdf:Description></rdf:RDF>";
    let mut results = RdfXmlParser::new().for_slice(document);
    let error = results
        .next()
        .and_then(Result::err)
        .map(|error| error.to_string());
    assert_eq!(
        error.as_deref(),
        Some("Only UTF-8 is supported by the RDF/XML parser")
    );
    for triple in results.flatten() {
        assert_eq!(triple.predicate.as_str(), "http://e/\u{4e2d}/p");
    }
}

/// XML 1.0 §4.4.2 includes the replacement text as part of the document. Its markup is not read,
/// and must not be taken for text.
#[test]
fn an_entity_that_holds_markup_is_refused() {
    let document = document(r#"<!ENTITY m "a<b/>">"#, "<ex:p>&m;</ex:p>");
    assert_eq!(
        parse(&document).map_err(|error| error.to_string()),
        Err("The entity `m` holds markup, which is not supported".to_owned())
    );
}

/// XML 1.0 §2.8: "When an XML 1.0 processor encounters a document that specifies a 1.x version number
/// other than '1.0', it will process it as a 1.0 document."
#[test]
fn a_document_of_another_version_1_x_is_read_as_1_0() {
    let document = literal("x");
    let declared = |version: &str| {
        parse(&format!("<?xml version='{version}'?>{document}")).map(|triples| triples.len())
    };
    assert!(matches!(declared("1.5"), Ok(1)));
    assert!(declared("2.0").is_err());
}

/// A lenient parser skips the well-formedness check, which holds the limit on how much text the
/// entities of a document stand for: it takes ten times what it has read, or 10 MiB if that is more.
#[test]
fn the_text_of_entities_is_limited_in_a_lenient_parser_too() {
    let lenient = |declaration: &str, property: &str| {
        RdfXmlParser::new()
            .lenient()
            .for_slice(&document(declaration, property))
            .collect::<Result<Vec<_>, _>>()
            .map(|triples| triples.len())
            .map_err(|error| error.to_string())
    };
    // 1 MiB of text, referred to 20 times.
    let declaration = format!(r#"<!ENTITY e "{}">"#, "x".repeat(1 << 20));
    for property in [
        format!("<ex:p>{}</ex:p>", "&e;".repeat(20)),
        "<ex:p>&e;</ex:p>".repeat(20),
        format!(r#"<ex:p ex:q="{}"/>"#, "&e;".repeat(20)),
        r#"<ex:p ex:q="&e;"/>"#.repeat(20),
        format!(
            r#"<ex:p rdf:parseType="Literal">{}</ex:p>"#,
            r#"<a q="&e;"/>"#.repeat(20)
        ),
    ] {
        let error = lenient(&declaration, &property).expect_err("20 MiB of 1 MiB");
        assert!(
            error.starts_with("The entities of the document stand for more than 10"),
            "{error}"
        );
    }
    // 12 MiB, in a document of more than 13 MB: 256 bytes for each of 49,152 references.
    let declaration = format!(r#"<!ENTITY e "{}">"#, "x".repeat(256));
    let property = format!("<ex:p>{}&e;</ex:p>", "y".repeat(256)).repeat(49_152);
    assert_eq!(lenient(&declaration, &property), Ok(49_152));
}
