//! Integration tests for the public API: the entry points, the resolver, the
//! error surface, and the datatype libraries.

use std::io::Cursor;

use oxixml_relaxng::{
    RelaxNg, RelaxNgBuilder, ResolveError, SchemaError, SchemaErrorKind, SchemaResolver,
    ValidationErrorKind,
};

const RNG: &str = r#"xmlns="http://relaxng.org/ns/structure/1.0""#;

#[test]
fn every_entry_point_accepts_the_same_schema() -> Result<(), Box<dyn std::error::Error>> {
    let xml = format!(r#"<element {RNG} name="a"><text/></element>"#);
    let compact = "element a { text }";

    let from_xml = RelaxNg::from_xml(&xml)?;
    let from_compact = RelaxNg::from_compact(compact)?;

    for schema in [&from_xml, &from_compact] {
        assert!(schema.validate("<a>x</a>").is_ok());
        assert!(schema.validate_reader(Cursor::new(b"<a>x</a>")).is_ok());
        let document = oxixml_dom::build::parse_str("<a>x</a>")?;
        assert!(schema.validate_document(&document).is_ok());
        assert!(schema.validate("<b/>").is_err());
    }
    Ok(())
}

#[test]
fn schemas_load_from_files_with_includes() -> Result<(), Box<dyn std::error::Error>> {
    let directory = std::env::temp_dir().join(format!(
        "oxixml-relaxng-api-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory)?;

    std::fs::write(
        directory.join("common.rng"),
        format!(
            r#"<grammar {RNG}>
                 <start><notAllowed/></start>
                 <define name="title"><element name="title"><text/></element></define>
               </grammar>"#
        ),
    )?;
    std::fs::write(
        directory.join("book.rng"),
        format!(
            r#"<grammar {RNG}>
                 <include href="common.rng">
                   <start><ref name="book"/></start>
                 </include>
                 <define name="book">
                   <element name="book"><ref name="title"/></element>
                 </define>
               </grammar>"#
        ),
    )?;
    std::fs::write(
        directory.join("book.rnc"),
        "include \"common.rng\" { start = book }\nbook = element book { title }\n",
    )?;

    for name in ["book.rng", "book.rnc"] {
        let schema = RelaxNg::from_file(directory.join(name))?;
        assert!(
            schema
                .validate("<book><title>Kokoro</title></book>")
                .is_ok(),
            "{name}"
        );
        assert!(schema.validate("<book/>").is_err(), "{name}");
    }

    std::fs::remove_dir_all(&directory)?;
    Ok(())
}

struct InMemory;

impl SchemaResolver for InMemory {
    fn resolve(&self, uri: &str) -> Result<String, ResolveError> {
        match uri {
            "urn:example:card" => Ok(format!(r#"<element {RNG} name="card"><text/></element>"#)),
            other => Err(ResolveError::new(format!("no such resource: {other}"))),
        }
    }
}

#[test]
fn a_custom_resolver_serves_external_references() -> Result<(), SchemaError> {
    let schema = RelaxNgBuilder::new()
        .resolver(Box::new(InMemory))
        .compile_xml(&format!(
            r#"<element {RNG} name="deck">
                 <zeroOrMore><externalRef href="urn:example:card"/></zeroOrMore>
               </element>"#
        ))?;
    assert!(schema.validate("<deck><card>ace</card></deck>").is_ok());
    assert!(schema.validate("<deck><joker/></deck>").is_err());

    let missing = RelaxNgBuilder::new()
        .resolver(Box::new(InMemory))
        .compile_xml(&format!(
            r#"<element {RNG} name="deck"><externalRef href="urn:example:nope"/></element>"#
        ));
    assert_eq!(
        missing.err().map(|error| error.kind()),
        Some(SchemaErrorKind::Resource)
    );
    Ok(())
}

#[test]
fn schema_errors_carry_their_specification_section() {
    let cases: [(&str, SchemaErrorKind, &str); 4] = [
        ("<thisIsJunk/>", SchemaErrorKind::Grammar, "3"),
        (
            r#"<element name="a"><data type="nope"/></element>"#,
            SchemaErrorKind::Datatype,
            "4.16",
        ),
        (
            r#"<element name="a"><list><list><text/></list></list></element>"#,
            SchemaErrorKind::Restriction,
            "7.1.3",
        ),
        (
            r#"<element name="a"><group><data type="token"/><text/></group></element>"#,
            SchemaErrorKind::Restriction,
            "7.2",
        ),
    ];
    for (body, kind, section) in cases {
        let schema = body.replace("<element", &format!("<element {RNG}"));
        let schema = schema.replace("<thisIsJunk/>", &format!("<thisIsJunk {RNG}/>"));
        let error = RelaxNg::from_xml(&schema).expect_err(&format!("{schema} must be rejected"));
        assert_eq!(error.kind(), kind, "{schema}");
        assert_eq!(error.section(), section, "{schema}");
    }
}

#[test]
fn validation_errors_are_classified() -> Result<(), SchemaError> {
    let schema = RelaxNg::from_compact(
        r#"element r { attribute a { xsd:int }, element b { empty }, element c { empty } }"#,
    )?;

    let errors = schema
        .validate("<r><x/></r>")
        .expect_err("nothing matches here");
    let kinds: Vec<ValidationErrorKind> = errors
        .iter()
        .map(oxixml_relaxng::RelaxNgError::kind)
        .collect();
    assert!(
        kinds.contains(&ValidationErrorKind::UnexpectedElement),
        "{errors:?}"
    );
    assert!(
        kinds.contains(&ValidationErrorKind::UnexpectedAttribute),
        "{errors:?}"
    );

    let errors = schema
        .validate(r#"<r a="x"><b/><c/></r>"#)
        .expect_err("`x` is not an int");
    assert_eq!(errors[0].kind(), ValidationErrorKind::UnexpectedAttribute);

    let errors = schema
        .validate(r#"<r a="1"><b/>text<c/></r>"#)
        .expect_err("text is not allowed");
    assert_eq!(errors[0].kind(), ValidationErrorKind::UnexpectedText);

    let errors = schema
        .validate("<r>")
        .expect_err("the instance is not well-formed");
    assert_eq!(errors[0].kind(), ValidationErrorKind::NotWellFormed);
    Ok(())
}

#[test]
fn the_xsd_datatype_library_is_available_with_facets() -> Result<(), SchemaError> {
    let schema = RelaxNg::from_compact(
        r#"element r {
             element n { xsd:decimal { minInclusive = "0" fractionDigits = "2" } },
             element s { xsd:token { pattern = "[a-z]{3}" } },
             element d { xsd:dateTime },
             element l { list { xsd:NCName+ } }
           }"#,
    )?;
    assert!(
        schema
            .validate("<r><n>1.25</n><s>abc</s><d>2000-01-01T00:00:00Z</d><l>a b c</l></r>")
            .is_ok()
    );
    assert!(
        schema
            .validate("<r><n>-1</n><s>abc</s><d>2000-01-01T00:00:00Z</d><l>a</l></r>")
            .is_err()
    );
    assert!(
        schema
            .validate("<r><n>1.255</n><s>abc</s><d>2000-01-01T00:00:00Z</d><l>a</l></r>")
            .is_err()
    );
    assert!(
        schema
            .validate("<r><n>1</n><s>ABC</s><d>2000-01-01T00:00:00Z</d><l>a</l></r>")
            .is_err()
    );
    assert!(
        schema
            .validate("<r><n>1</n><s>abc</s><d>not-a-date</d><l>a</l></r>")
            .is_err()
    );
    assert!(
        schema
            .validate("<r><n>1</n><s>abc</s><d>2000-01-01T00:00:00Z</d><l>1a</l></r>")
            .is_err()
    );
    Ok(())
}

#[test]
fn values_compare_in_the_value_space() -> Result<(), SchemaError> {
    let schema = RelaxNg::from_compact(r#"element r { xsd:decimal "1.0" }"#)?;
    assert!(schema.validate("<r>1.00</r>").is_ok());
    assert!(schema.validate("<r> 1 </r>").is_ok());
    assert!(schema.validate("<r>1.01</r>").is_err());

    // The built-in library: `token` compares after whitespace normalization,
    // `string` does not.
    let token = RelaxNg::from_compact(r#"element r { "a b" }"#)?;
    assert!(token.validate("<r>  a   b  </r>").is_ok());
    let string = RelaxNg::from_xml(&format!(
        r#"<element {RNG} name="r"><value type="string">a b</value></element>"#
    ))?;
    assert!(string.validate("<r>a b</r>").is_ok());
    assert!(string.validate("<r>  a   b  </r>").is_err());
    Ok(())
}

#[test]
fn qnames_resolve_against_the_instance_context() -> Result<(), SchemaError> {
    let schema = RelaxNg::from_compact(
        r#"namespace ex = "urn:example"
           element r { xsd:QName "ex:target" }"#,
    )?;
    assert!(
        schema
            .validate(r#"<r xmlns:p="urn:example">p:target</r>"#)
            .is_ok()
    );
    assert!(
        schema
            .validate(r#"<r xmlns:p="urn:other">p:target</r>"#)
            .is_err()
    );
    Ok(())
}
