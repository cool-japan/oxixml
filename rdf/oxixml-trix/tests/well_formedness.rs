//! A document that is not well-formed XML, or not namespace-well-formed, is not a TriX document:
//! it is rejected even when what breaks the rules is in a part the parser otherwise ignores.

use oxixml_trix::TriXParser;

/// A TriX document using each kind of element and both kinds of literal.
const DOCUMENT: &str = concat!(
    r#"<?xml version="1.0"?><TriX xmlns="http://www.w3.org/2004/03/trix/trix-1/"><graph>"#,
    r#"<uri>http://example.com/g</uri><triple><uri>http://example.com/s</uri>"#,
    r#"<uri>http://example.com/p</uri><plainLiteral xml:lang="en">hello</plainLiteral>"#,
    r#"</triple><triple><id>b1</id><uri>http://example.com/q</uri>"#,
    r#"<typedLiteral datatype="http://www.w3.org/2001/XMLSchema#integer">1</typedLiteral>"#,
    r#"</triple></graph></TriX>"#
);

/// The number of quads read from `document`, or the message of the first error.
fn outcome(document: &str) -> Result<usize, String> {
    TriXParser::new()
        .for_slice(document)
        .collect::<Result<Vec<_>, _>>()
        .map(|quads| quads.len())
        .map_err(|error| error.to_string())
}

/// `DOCUMENT` with `from` replaced by `to`, once.
fn edited(from: &str, to: &str) -> String {
    assert!(DOCUMENT.contains(from), "{from:?}");
    DOCUMENT.replacen(from, to, 1)
}

#[test]
fn the_document_itself_is_accepted() {
    assert_eq!(outcome(DOCUMENT), Ok(2));
}

#[test]
fn an_attribute_given_twice_is_rejected_on_every_element() {
    let edits = [
        (
            r#"<TriX xmlns="http://www.w3.org/2004/03/trix/trix-1/">"#,
            r#"<TriX xmlns="http://www.w3.org/2004/03/trix/trix-1/" a="1" a="2">"#,
        ),
        ("<graph>", r#"<graph a='1' a='2'>"#),
        (
            "<uri>http://example.com/g</uri>",
            r#"<uri a="1" a="2">http://example.com/g</uri>"#,
        ),
        ("<triple><uri>", r#"<triple a="1" a="2"><uri>"#),
        (
            r#"<plainLiteral xml:lang="en">"#,
            r#"<plainLiteral xml:lang="en" xml:lang="fr">"#,
        ),
        (
            r#"datatype="http://www.w3.org/2001/XMLSchema#integer""#,
            r#"datatype="http://www.w3.org/2001/XMLSchema#integer" datatype="urn:x""#,
        ),
        (
            "<typedLiteral datatype=",
            r#"<typedLiteral a="1" a="2" datatype="#,
        ),
    ];
    for (from, to) in edits {
        let error = outcome(&edited(from, to)).expect_err(to);
        assert!(error.contains("specified more than once"), "{to}: {error}");
    }
}

#[test]
fn an_attribute_whose_prefix_is_not_bound_is_rejected() {
    for (from, to) in [
        ("<graph>", r#"<graph q:a="1">"#),
        (
            "<uri>http://example.com/p</uri>",
            r#"<uri q:a="1">http://example.com/p</uri>"#,
        ),
        (
            r#"<plainLiteral xml:lang="en">"#,
            r#"<plainLiteral xml:lang="en" q:a="1">"#,
        ),
        // Inside a term, where the text of the term is being read.
        (
            "<uri>http://example.com/p</uri>",
            r#"<uri>http://example.com/p<q:b/></uri>"#,
        ),
    ] {
        let error = outcome(&edited(from, to)).expect_err(to);
        assert!(error.contains("unknown namespace prefix"), "{to}: {error}");
        // Located at the end of the tag, where the reader locates the other errors it finds in
        // a tag, not at the start of the document.
        let tag_end = DOCUMENT.find(from).map_or(0, |start| {
            // The tag that names the unbound prefix: the nested one, if any.
            let tag = to.find("<q:").unwrap_or(0);
            start + to[tag..].find('>').map_or(to.len(), |end| tag + end + 1)
        });
        assert!(
            error.starts_with(&format!("at byte {tag_end}:")),
            "{to}: {error}"
        );
    }
    // Bound, the same prefix is accepted.
    assert_eq!(
        outcome(&edited("<graph>", r#"<graph xmlns:q="urn:q" q:a="1">"#)),
        Ok(2)
    );
}

#[test]
fn other_breaches_of_well_formedness_in_ignored_places_are_rejected() {
    for (from, to) in [
        // A comment and a processing instruction, which the parser skips.
        ("<graph>", "<graph><!-- a -- b -->"),
        ("<graph>", "<graph><?xml-stylesheet href='a'?><?xml x?>"),
        ("<graph>", "<graph><!-- \u{1} -->"),
        // The value of an attribute that is never read.
        ("<graph>", r#"<graph a="<">"#),
        ("<graph>", r#"<graph a="&undeclared;">"#),
        // The XML declaration.
        (
            r#"<?xml version="1.0"?>"#,
            r#"<?xml version="1.0" standalone="maybe"?>"#,
        ),
        // Names that are not names.
        ("<graph>", r#"<graph 1a="1">"#),
        ("<graph>", r#"<graph xmlns:p="">"#),
    ] {
        assert!(outcome(&edited(from, to)).is_err(), "{to}");
    }
}

#[test]
fn errors_at_the_end_of_the_input_are_reported_once_in_the_terms_of_trix() {
    let truncated = &DOCUMENT[..DOCUMENT.len() - "</graph></TriX>".len()];
    let results: Vec<_> = TriXParser::new().for_slice(truncated).take(5).collect();
    assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
    let error = results
        .iter()
        .find_map(|result| result.as_ref().err())
        .map(ToString::to_string)
        .unwrap_or_default();
    assert!(error.contains("an element was not closed"), "{error}");

    let results: Vec<_> = TriXParser::new().for_slice("<!-- -->").take(5).collect();
    assert_eq!(results.len(), 1, "{results:?}");
    let error = results
        .first()
        .and_then(|result| result.as_ref().err())
        .map(ToString::to_string)
        .unwrap_or_default();
    assert!(error.contains("missing document element"), "{error}");
}

/// XML 1.0 §2.8: "When an XML 1.0 processor encounters a document that specifies a 1.x version number
/// other than '1.0', it will process it as a 1.0 document."
#[test]
fn a_document_of_another_version_1_x_is_read_as_1_0() {
    let declared = |version: &str| outcome(&edited("version=\"1.0\"", version));
    assert_eq!(declared("version=\"1.5\""), Ok(2));
    assert!(declared("version=\"2.0\"").is_err());
}
