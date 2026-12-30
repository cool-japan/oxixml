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

/// RDF/XML 1.1 §7.2.17 and the 1.2 draft §6.2.17 give the content of the element to `fn:serialize`, which
/// writes comments and processing instructions, as the canonical form with comments does.
#[test]
fn an_xml_literal_keeps_comments_and_processing_instructions() -> Result<(), RdfXmlSyntaxError> {
    for (content, expected) in [
        ("<!-- a -->", "<!-- a -->"),
        ("x<!--a & b-->y", "x<!--a & b-->y"),
        ("<?p?><?p ?><?p  q \n?>", "<?p?><?p?><?p q \n?>"),
        ("<!--a\r\nb-->\r\n<?p a\rb?>", "<!--a\nb-->\n<?p a\nb?>"),
        ("&e;", "<!--in <?no?> entity--><?e f?>"),
    ] {
        let text = document(
            r#"<!ENTITY e "<!--in <?no?> entity--><?e f?>">"#,
            &format!(
                r#"<ex:p rdf:parseType="Literal">{content}</ex:p><!-- not in it --><?nor this?>"#
            ),
        );
        for triples in [
            parse(&text)?,
            RdfXmlParser::new()
                .for_reader(text.as_bytes())
                .collect::<Result<Vec<_>, _>>()
                .expect("the reader gives what the slice does"),
        ] {
            let values: Vec<&str> = triples
                .iter()
                .filter_map(|triple| match &triple.object {
                    oxixml_model::Term::Literal(literal) => Some(literal.value()),
                    _ => None,
                })
                .collect();
            assert_eq!(values, [expected], "{content:?}");
        }
    }
    // Inside an element of the literal, too.
    let triples = parse(&literal("<a>b<!--c--><d/><?e f?></a>"))?;
    let value = triples[0].object.to_string();
    assert!(value.contains(">b<!--c--><d></d><?e f?></a>"), "{value}");
    // In a property element that is no XML literal they are nothing.
    let triples = parse(&document("", "<ex:p>a<!-- b --><?c d?>e</ex:p>"))?;
    assert_eq!(triples[0].object.to_string(), "\"ae\"");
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

/// The triples of `document`, without the labels of the blank nodes, from both parsers of a document
/// in memory, which agree.
fn read(document: &str, lenient: bool) -> Result<Vec<String>, String> {
    let parser = || {
        if lenient {
            RdfXmlParser::new().lenient()
        } else {
            RdfXmlParser::new()
        }
    };
    let sorted = |triples: Result<Vec<Triple>, String>| {
        let lines: Vec<String> = triples?.iter().map(ToString::to_string).collect();
        Ok(anonymous(&lines))
    };
    let slice = parser().for_slice(document).collect::<Result<_, _>>();
    let slice = sorted(slice.map_err(|error| error.to_string()));
    let reader = parser()
        .for_reader(document.as_bytes())
        .collect::<Result<_, _>>();
    let reader = sorted(reader.map_err(|error| error.to_string()));
    assert_eq!(slice, reader);
    slice
}

/// XML 1.0 §4.4.2: the replacement text of an internal entity is "processed, in place of the
/// reference itself, as though it were part of the document at the location the reference was
/// recognized". So each document gives the triples of the one with the text written out.
#[test]
fn the_markup_of_an_entity_is_read_in_place() {
    let literal = r#"<ex:p rdf:parseType="Literal">"#;
    for (declarations, property, written_out) in [
        // A property element, a node element, and both, one in an entity inside the other.
        (
            r#"<!ENTITY m "<ex:p>v</ex:p>">"#,
            "&m;<ex:q/>&m;".to_owned(),
            "<ex:p>v</ex:p><ex:q/><ex:p>v</ex:p>".to_owned(),
        ),
        (
            r#"<!ENTITY o "<ex:C rdf:about='http://example.com/o'>&p;</ex:C>"><!ENTITY p "&q;"><!ENTITY q "<ex:q>v&t;</ex:q>"><!ENTITY t "w">"#,
            "<ex:p>&o;</ex:p>".to_owned(),
            "<ex:p><ex:C rdf:about='http://example.com/o'><ex:q>vw</ex:q></ex:C></ex:p>".to_owned(),
        ),
        // `&#60;` in the declaration is a `<` of the replacement text (§4.5).
        (
            r#"<!ENTITY m "&#60;ex:p>v&#60;/ex:p>">"#,
            "&m;".to_owned(),
            "<ex:p>v</ex:p>".to_owned(),
        ),
        // Text next to the reference and in the entity is one text.
        (
            r#"<!ENTITY m "b<![CDATA[c<]]><!-- d --><?e f?>g">"#,
            "<ex:p>a&m;h</ex:p>".to_owned(),
            "<ex:p>abc&lt;gh</ex:p>".to_owned(),
        ),
        // What the element around the reference declares holds in the entity, and what the entity
        // declares does not hold after it.
        (
            r#"<!ENTITY m "<z:p rdf:resource='d'/><ex:p xmlns:ex='urn:'>v</ex:p>">"#,
            r#"<ex:p><rdf:Description xml:lang="en" xml:base="http://example.com/a/b" xmlns:z="http://example.org/z#">&m;<ex:q/></rdf:Description></ex:p>"#.to_owned(),
            r#"<ex:p><rdf:Description xml:lang="en"><z:p xmlns:z="http://example.org/z#" rdf:resource="http://example.com/a/d"/><ex:p xmlns:ex='urn:'>v</ex:p><ex:q/></rdf:Description></ex:p>"#.to_owned(),
        ),
        // In an XML literal, at its top and below.
        (
            r#"<!ENTITY m "b<c d='&#34;'/>e">"#,
            format!("{literal}a&m;f<g>&m;</g></ex:p>"),
            format!("{literal}ab<c d='\"'/>ef<g>b<c d='\"'/>e</g></ex:p>"),
        ),
        // §3.3.2: a default value of an attribute is there in the entity as well.
        (
            r#"<!ATTLIST z:p xmlns:z CDATA "http://example.org/z#"><!ENTITY m "<z:p>v</z:p>">"#,
            "&m;".to_owned(),
            r#"<z:p xmlns:z="http://example.org/z#">v</z:p>"#.to_owned(),
        ),
    ] {
        let expected = read(&document("", &written_out), false);
        assert!(expected.is_ok(), "{written_out}: {expected:?}");
        let document = document(declarations, &property);
        let found = read(&document, false);
        assert_eq!(found, expected, "{document}");
        // A lenient parser does not read attribute-list declarations.
        if !declarations.contains("ATTLIST") {
            let found = read(&document, true);
            assert_eq!(found, expected, "{document}");
        }
    }
}

/// `lines` without the labels of the blank nodes, which are new for each parse.
fn anonymous(lines: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = lines
        .iter()
        .map(|line| {
            let words = line
                .split(' ')
                .map(|word| if word.starts_with("_:") { "_:b" } else { word });
            words.collect::<Vec<_>>().join(" ")
        })
        .collect();
    lines.sort();
    lines
}

/// Reading goes on after an entity with an error, with what was open before it.
#[test]
fn an_error_in_an_entity_is_reported_and_reading_goes_on() {
    let text = document(
        r#"<!ENTITY m "<ex:p rdf:ID='1'/>">"#,
        "&m;</rdf:Description><rdf:Description rdf:about='http://example.com/t'><ex:q>v</ex:q>",
    );
    let results: Vec<_> = RdfXmlParser::new().for_slice(&text).collect();
    assert!(matches!(results.first(), Some(Err(_))), "{results:?}");
    let last = results.last().and_then(|result| result.as_ref().ok());
    assert!(
        last.is_some_and(|triple| triple.subject.to_string() == "<http://example.com/t>"),
        "{results:?}"
    );
}

/// XML 1.0 §4.3.2: "All internal parsed entities are well-formed by definition" when their text
/// matches `content`, and §4.1, WFC No Recursion. A lenient parser does not check either, and must
/// come to an end all the same.
#[test]
fn an_entity_that_is_not_content_is_refused() {
    for (declarations, message) in [
        (r#"<!ENTITY m "<ex:p>">"#, "opens an element that it does"),
        (r#"<!ENTITY m "<ex:p>&m;</ex:p>">"#, "refers to itself"),
        (
            r#"<!ENTITY m "<ex:p>&n;</ex:p>"><!ENTITY n "&m;">"#,
            "refers to itself",
        ),
        (r#"<!ENTITY m "</rdf:Description>">"#, ""),
    ] {
        let document = document(declarations, "&m;");
        assert!(read(&document, false).is_err(), "{document}");
        let error = read(&document, true).expect_err(&document);
        assert!(error.contains(message), "{document}: {error}");
    }
}

/// The nesting of entities takes no stack, and what they hold is limited, in a lenient parser too.
#[test]
fn entities_that_hold_markup_are_limited() {
    // Each refers to the next.
    let chain = |length: usize| {
        let mut declarations = String::from(r#"<!ENTITY e0 "<ex:p/>">"#);
        for level in 1..=length {
            declarations.push_str(&format!(r#"<!ENTITY e{level} "&e{};">"#, level - 1));
        }
        document(&declarations, &format!("&e{length};"))
    };
    assert_eq!(read(&chain(1_000), true).map(|lines| lines.len()), Ok(1));
    let error = read(&chain(20_000), true).expect_err("deeper than 1024");
    assert!(error.contains("nested deeper than 1024"), "{error}");
    assert!(read(&chain(20_000), false).is_err());

    // Each stands for ten times the one before.
    let mut declarations = String::from(r#"<!ENTITY e0 "<ex:p>0123456789</ex:p>">"#);
    for level in 1..=9 {
        let references = format!("&e{};", level - 1).repeat(10);
        declarations.push_str(&format!(r#"<!ENTITY e{level} "{references}">"#));
    }
    let laughs = document(&declarations, "&e9;");
    assert!(read(&laughs, false).is_err());
    let error = read(&laughs, true).expect_err("more than 10 MiB");
    assert!(error.contains("stand for more than"), "{error}");
}

/// The namespace name of a declaration is the normalized value of the attribute (Namespaces in XML
/// 1.0 §3), in which `&amp;b;` has become the text `&b;`, not a reference to an entity `b`.
#[test]
fn a_reference_that_is_text_in_a_namespace_name_is_kept() {
    let entity = r#"<!ENTITY b "Z">"#;
    for (declared, name) in [
        ("urn:?a&amp;b;c", "urn:?a&b;c"),
        ("urn:?a&#38;b;c", "urn:?a&b;c"),
        ("urn:?a&b;c", "urn:?aZc"),
        ("urn:?a&amp;b;c&b;", "urn:?a&b;cZ"),
    ] {
        let property = format!(r#"<n:p xmlns:n="{declared}">v</n:p>"#);
        assert_eq!(
            read(&document(entity, &property), false),
            Ok(vec![format!("<http://example.com/s> <{name}p> \"v\"")]),
            "{declared}"
        );
        // In the namespace declaration of an XML literal, and in the prefixes of the parser.
        let property =
            format!(r#"<ex:p xmlns:n="{declared}" rdf:parseType="Literal"><n:e/></ex:p>"#);
        let text = document(entity, &property);
        let lines = read(&text, false).expect("the document is well-formed");
        let written = format!(r#"xmlns:n=\"{}\""#, name.replace('&', "&amp;"));
        assert!(
            lines.iter().any(|line| line.contains(&written)),
            "{lines:?}"
        );
    }
    let text = document(entity, r#"<n:p xmlns:n="urn:?a&amp;b;c">v</n:p>"#)
        .replace(r#"xmlns:ex="#, r#"xmlns:k="urn:?a&amp;b;c" xmlns:ex="#);
    let mut parser = RdfXmlParser::new().for_slice(&text);
    assert!(matches!(parser.next(), Some(Ok(_))));
    assert_eq!(
        parser.prefixes().find(|(prefix, _)| *prefix == "k"),
        Some(("k", "urn:?a&b;c"))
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
