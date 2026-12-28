//! RDF/XML 1.2, after the W3C Working Draft of 10 December 2026 (WD-rdf12-xml-20261210). The
//! section numbers below are its.
#![cfg(feature = "rdf-12")]

use oxixml_model::vocab::rdf;
use oxixml_model::{BaseDirection, BlankNode, Literal, NamedNode, Term, Triple};
use oxixml_rdfxml::{RdfXmlParser, RdfXmlSerializer};
use std::error::Error;

type TestResult = Result<(), Box<dyn Error>>;

const DIR_LTR: &str =
    r#"rdf:version="1.2" xmlns:its="http://www.w3.org/2005/11/its" xml:lang="en" its:dir="ltr""#;

fn ex(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("http://example.org/{local}"))
}

fn directional(value: &str, direction: BaseDirection) -> Literal {
    Literal::new_directional_language_tagged_literal_unchecked(value, "en", direction)
}

fn triple_term(triple: Triple) -> Term {
    Term::Triple(Box::new(triple))
}

/// `triples` in an order of its own: a graph is a set.
fn graph(mut triples: Vec<Triple>) -> Vec<Triple> {
    triples.sort_by_cached_key(ToString::to_string);
    triples
}

/// Parses `body` in an `rdf:RDF` element with `attributes`.
fn parse(attributes: &str, body: &str) -> Result<Vec<Triple>, String> {
    let document = format!(
        r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="http://example.org/" xml:base="http://example.org/" {attributes}>{body}</rdf:RDF>"#
    );
    RdfXmlParser::new()
        .for_slice(&document)
        .collect::<Result<_, _>>()
        .map(graph)
        .map_err(|error| error.to_string())
}

fn parse_error(attributes: &str, body: &str) -> String {
    match parse(attributes, body) {
        Ok(triples) => panic!("no error, but {triples:?}\n{body}"),
        Err(error) => error,
    }
}

/// §5.1.2: the direction is that of the parent unless the element has an `its:dir`, the empty
/// string takes it away, and a literal without a language is a simple one.
#[test]
fn the_direction_is_inherited() {
    let en = |value: &str| Literal::new_language_tagged_literal_unchecked(value, "en");
    for (inner, expected) in [
        ("", directional("v", BaseDirection::Ltr)),
        (r#"its:dir="rtl""#, directional("v", BaseDirection::Rtl)),
        (r#"its:dir="""#, en("v")),
        (r#"xml:lang="""#, Literal::new_simple_literal("v")),
        (r#"its:version="2.0""#, directional("v", BaseDirection::Ltr)),
    ] {
        let expected = Triple::new(ex("s"), ex("p"), expected);
        let element =
            format!(r#"<rdf:Description rdf:about="s"><ex:p {inner}>v</ex:p></rdf:Description>"#);
        let attribute = format!(r#"<rdf:Description rdf:about="s" {inner} ex:p="v"/>"#);
        assert_eq!(parse(DIR_LTR, &element), Ok(vec![expected.clone()]));
        assert_eq!(parse(DIR_LTR, &attribute), Ok(vec![expected]));
    }
    // The value of the attribute MUST be one of the three.
    assert_eq!(
        parse_error(DIR_LTR, r#"<rdf:Description its:dir="LTR"/>"#),
        "`LTR` is not a valid its:dir value: `ltr`, `rtl` or nothing is expected"
    );
}

/// §5.1.2: `its:dir` is read when the version is "1.2-basic", "1.2" or greater, in whatever order
/// the attributes are. Otherwise it is a property attribute, as in RDF/XML 1.1.
#[test]
fn the_direction_needs_the_version() {
    let node = |attributes: &str| {
        parse(
            r#"xmlns:its="http://www.w3.org/2005/11/its" xml:lang="en""#,
            &format!(r#"<rdf:Description rdf:about="s" {attributes} ex:p="v"/>"#),
        )
    };
    let read = Triple::new(ex("s"), ex("p"), directional("v", BaseDirection::Rtl));
    for version in ["1.2-basic", "1.2", "1.3", "2.0"] {
        for attributes in [
            format!(r#"rdf:version="{version}" its:dir="rtl""#),
            format!(r#"its:dir="rtl" rdf:version="{version}""#),
        ] {
            assert_eq!(node(&attributes), Ok(vec![read.clone()]), "{attributes}");
        }
    }
    let en = |value: &str| Literal::new_language_tagged_literal_unchecked(value, "en");
    let unread = graph(vec![
        Triple::new(
            ex("s"),
            NamedNode::new_unchecked("http://www.w3.org/2005/11/itsdir"),
            en("rtl"),
        ),
        Triple::new(ex("s"), ex("p"), en("v")),
    ]);
    assert_eq!(node(r#"its:dir="rtl""#), Ok(unread.clone()));
    assert_eq!(node(r#"rdf:version="1.1" its:dir="rtl""#), Ok(unread));
}

/// §6.2.19: the content describes a graph of its own, which MUST be a single triple.
#[test]
fn a_triple_term_is_a_single_triple() {
    let version = r#"rdf:version="1.2""#;
    let document = |content: &str, attributes: &str| {
        format!(
            r#"<rdf:Description rdf:about="s"><ex:p rdf:parseType="Triple" {attributes}>{content}</ex:p></rdf:Description>"#
        )
    };
    let inner = Triple::new(ex("a"), ex("b"), Literal::new_simple_literal("c"));
    let outer = Triple::new(ex("s"), ex("p"), triple_term(inner.clone()));
    for content in [
        r#"<rdf:Description rdf:about="a"><ex:b>c</ex:b></rdf:Description>"#,
        r#"<rdf:Description rdf:about="a" ex:b="c"/>"#,
        // The same triple twice: a graph is a set.
        " <rdf:Description rdf:about=\"a\" ex:b=\"c\"><ex:b>c</ex:b></rdf:Description>\n",
    ] {
        assert_eq!(
            parse(version, &document(content, "")),
            Ok(vec![outer.clone()]),
            "{content}"
        );
    }
    // Triples after the triple term are asserted again.
    assert_eq!(
        parse(
            version,
            &format!(
                r#"{}<rdf:Description rdf:about="a" ex:b="c"/>"#,
                document(r#"<rdf:Description rdf:about="a" ex:b="c"/>"#, "")
            )
        ),
        Ok(graph(vec![outer.clone(), inner.clone()]))
    );

    let one = "The content of an rdf:parseType=\"Triple\" property element must describe exactly one triple";
    let single = "An rdf:parseType=\"Triple\" property element must hold a single node element";
    for (content, expected) in [
        ("", one),
        (r#"<rdf:Description rdf:about="a"/>"#, one),
        (r#"<ex:C rdf:about="a" ex:b="c"/>"#, one),
        // Two triples more come with the collection.
        (
            r#"<rdf:Description rdf:about="a"><ex:b rdf:parseType="Collection"><ex:C/></ex:b></rdf:Description>"#,
            one,
        ),
        // The reifier of the inner triple.
        (
            r#"<rdf:Description rdf:about="a"><ex:b rdf:annotation="r">c</ex:b></rdf:Description>"#,
            one,
        ),
        (
            r#"<rdf:Description rdf:about="a"/><rdf:Description rdf:about="a" ex:b="c"/>"#,
            single,
        ),
        ("text", "Unexpected text event: 'text'"),
    ] {
        assert_eq!(parse_error(version, &document(content, "")), expected);
    }
    // The production has no other attribute that would give an object.
    assert_eq!(
        parse_error(version, &document("", r#"rdf:resource="o""#)),
        "rdf:parseType must not be combined with rdf:resource, rdf:nodeID, rdf:datatype, rdf:type \
         or a property attribute"
    );
}

/// The model compares and drops a term by recursion.
#[test]
fn the_nesting_of_triple_terms_is_bounded() -> TestResult {
    let nested = |depth: usize| {
        let start = r#"<rdf:Description rdf:about="s"><ex:p rdf:parseType="Triple">"#;
        let end = "</ex:p></rdf:Description>";
        parse(
            r#"rdf:version="1.2""#,
            &format!(
                r#"{}<rdf:Description rdf:about="a" ex:b="c"/>{}"#,
                start.repeat(depth),
                end.repeat(depth)
            ),
        )
    };
    assert_eq!(nested(128)?.len(), 1);
    assert_eq!(
        nested(129),
        Err("Triple terms are nested more than 128 deep".to_owned())
    );
    Ok(())
}

/// §6.2.15 to §6.2.22: the reifier reifies the triple of the property element, next to what
/// `rdf:ID` does.
#[test]
fn an_annotation_reifies_the_triple() {
    let asserted = Triple::new(ex("s"), ex("p"), Literal::new_simple_literal("v"));
    let property = |attributes: &str| {
        parse(
            "",
            &format!(
                r#"<rdf:Description rdf:about="s"><ex:p {attributes}>v</ex:p></rdf:Description>"#
            ),
        )
    };
    assert_eq!(
        property(r#"rdf:annotation="r""#),
        Ok(graph(vec![
            Triple::new(ex("r"), rdf::REIFIES, triple_term(asserted.clone())),
            asserted.clone(),
        ]))
    );
    assert_eq!(
        property(r#"rdf:annotationNodeID="r""#),
        Ok(graph(vec![
            Triple::new(
                BlankNode::new_unchecked("r"),
                rdf::REIFIES,
                triple_term(asserted.clone())
            ),
            asserted,
        ]))
    );
    for (attributes, expected) in [
        (
            r#"rdf:annotation="r" rdf:annotationNodeID="r""#,
            "Not both rdf:annotation and rdf:annotationNodeID could be set at the same time",
        ),
        (
            r#"rdf:annotationNodeID="1""#,
            "1 is not a valid rdf:annotationNodeID value",
        ),
    ] {
        assert_eq!(property(attributes), Err(expected.to_owned()));
    }
}

/// §6.2.2 and §6.2.5 to §6.2.7: the added syntax terms name attributes of the grammar only.
#[test]
fn the_added_syntax_terms_name_nothing_else() {
    for term in ["annotation", "annotationNodeID", "version"] {
        assert_eq!(
            parse_error("", &format!("<rdf:{term}/>")),
            format!(
                "Invalid node element tag name: http://www.w3.org/1999/02/22-rdf-syntax-ns#{term}"
            )
        );
        assert_eq!(
            parse_error(
                "",
                &format!("<rdf:Description><rdf:{term}/></rdf:Description>")
            ),
            format!(
                "Invalid property element tag name: http://www.w3.org/1999/02/22-rdf-syntax-ns#{term}"
            )
        );
        let iri = format!("http://www.w3.org/1999/02/22-rdf-syntax-ns#{term}");
        let result = RdfXmlSerializer::new()
            .for_writer(Vec::new())
            .serialize_triple(&Triple::new(
                ex("s"),
                NamedNode::new_unchecked(iri),
                ex("o"),
            ));
        assert_eq!(
            result.map_err(|error| error.to_string()),
            Err("RDF/XML reserved syntax term is not allowed as a predicate".to_owned())
        );
    }
    assert_eq!(
        parse_error("", r#"<rdf:Description rdf:annotation="r"/>"#),
        "rdf:annotation and rdf:annotationNodeID are not valid attributes of a node element"
    );
}

/// The attributes RDF/XML 1.2 needs are where they are needed: the rest is RDF/XML 1.1.
#[test]
fn rdf_12_terms_are_written_and_read_back() -> TestResult {
    let inner = Triple::new(
        BlankNode::new("b")?,
        ex("q"),
        directional("x < y", BaseDirection::Ltr),
    );
    let triples = [
        Triple::new(ex("s"), ex("p"), Literal::new_simple_literal("v")),
        Triple::new(ex("s"), ex("p"), directional("v", BaseDirection::Rtl)),
        Triple::new(
            ex("s"),
            NamedNode::new("http://example.com/other#p")?,
            triple_term(Triple::new(ex("a"), ex("p"), triple_term(inner))),
        ),
        Triple::new(ex("s"), ex("p"), ex("o")),
    ];
    let mut serializer = RdfXmlSerializer::new()
        .with_prefix("ex", "http://example.org/")?
        .for_writer(Vec::new());
    for triple in &triples {
        serializer.serialize_triple(triple)?;
    }
    let document = String::from_utf8(serializer.finish()?)?;
    assert_eq!(
        document,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:ex="http://example.org/" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
	<rdf:Description rdf:about="http://example.org/s">
		<ex:p>v</ex:p>
		<ex:p xml:lang="en" rdf:version="1.2" xmlns:its="http://www.w3.org/2005/11/its" its:version="2.0" its:dir="rtl">v</ex:p>
		<p xmlns="http://example.com/other#" rdf:version="1.2" rdf:parseType="Triple">
			<rdf:Description rdf:about="http://example.org/a">
				<ex:p rdf:version="1.2" rdf:parseType="Triple">
					<rdf:Description rdf:nodeID="b">
						<ex:q xml:lang="en" rdf:version="1.2" xmlns:its="http://www.w3.org/2005/11/its" its:version="2.0" its:dir="ltr">x &lt; y</ex:q>
					</rdf:Description>
				</ex:p>
			</rdf:Description>
		</p>
		<ex:p rdf:resource="http://example.org/o"/>
	</rdf:Description>
</rdf:RDF>"#
    );
    let read = RdfXmlParser::new()
        .for_slice(&document)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(read, triples);
    Ok(())
}

/// Every reason to refuse a triple holds for the triple of a triple term, before anything is
/// written.
#[test]
fn a_triple_term_that_cannot_be_written_is_refused() -> TestResult {
    let mut serializer = RdfXmlSerializer::new().for_writer(Vec::new());
    for (inner, expected) in [
        (
            Triple::new(ex("a"), NamedNode::new("http://example.org/")?, ex("c")),
            "RDF/XML cannot write the predicate <http://example.org/>: its IRI does not end in an XML name",
        ),
        (
            Triple::new(ex("a"), ex("b"), Literal::new_simple_literal("\u{1}")),
            "literal value contains U+0001, which the XML `Char` production forbids and cannot be serialized as RDF/XML",
        ),
    ] {
        let result = serializer.serialize_triple(&Triple::new(
            ex("s"),
            ex("p"),
            triple_term(Triple::new(ex("a"), ex("b"), triple_term(inner))),
        ));
        assert_eq!(
            result.map_err(|error| error.to_string()),
            Err(expected.to_owned())
        );
    }
    assert_eq!(
        String::from_utf8(serializer.finish()?)?,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n</rdf:RDF>"
    );
    Ok(())
}
