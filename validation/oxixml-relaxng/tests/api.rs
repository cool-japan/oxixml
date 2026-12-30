//! Integration tests for the public API: the entry points, the resolver, the
//! error surface, and the datatype libraries.

use std::io::Cursor;

use oxixml_relaxng::{
    FileResolver, Position, RelaxNg, RelaxNgBuilder, RelaxNgError, ResolveError, SchemaError,
    SchemaErrorKind, SchemaResolver, ValidationErrorKind,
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

/// A base URI says what an `href` is relative to, not that the file may be read.
#[test]
fn a_schema_given_as_text_reads_no_file_without_a_resolver()
-> Result<(), Box<dyn std::error::Error>> {
    let directory =
        std::env::temp_dir().join(format!("oxixml-relaxng-no-resolver-{}", std::process::id()));
    std::fs::create_dir_all(&directory)?;
    std::fs::write(
        directory.join("card.rng"),
        format!("<element {RNG} name='card'><text/></element>"),
    )?;
    let base = format!("file://{}/deck.rng", directory.display());
    let deck =
        |href: &str| format!("<element {RNG} name='deck'><externalRef href='{href}'/></element>");
    let relative = RelaxNgBuilder::new()
        .base_uri(&base)
        .compile_xml(&deck("card.rng"));
    let absolute = RelaxNg::from_xml(&deck(&format!("file://{}/card.rng", directory.display())));
    let allowed = RelaxNgBuilder::new()
        .base_uri(&base)
        .resolver(Box::new(FileResolver))
        .compile_xml(&deck("card.rng"));
    std::fs::remove_dir_all(&directory)?;
    for refused in [relative, absolute] {
        assert_eq!(
            refused.err().map(|error| error.kind()),
            Some(SchemaErrorKind::Resource)
        );
    }
    assert!(allowed?.validate("<deck><card>ace</card></deck>").is_ok());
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
fn deeply_nested_parentheses_in_the_compact_syntax_are_a_clean_error_not_a_stack_overflow() {
    // The compact-syntax parser's pattern/primary productions are mutually recursive with no
    // depth limit of their own; parenthesised nesting tens of thousands deep used to exhaust
    // the native call stack (a genuine, uncatchable process abort) instead of failing to parse.
    let depth = 5_000;
    let schema = format!(
        "element root {{ {}text{} }}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let error =
        RelaxNg::from_compact(&schema).expect_err("pathological pattern nesting must be rejected");
    assert_eq!(error.kind(), SchemaErrorKind::Syntax);
}

#[test]
fn deeply_nested_div_blocks_are_a_clean_error_not_a_stack_overflow() {
    // `div { div { … } }` recurses through `component`/`grammar_content` without ever calling
    // `pattern` or `primary` — a separate mutually-recursive family from ordinary pattern
    // nesting, and one a guard placed only on `primary` would miss entirely.
    let depth = 5_000;
    let schema = format!("{}{}", "div { ".repeat(depth), "}".repeat(depth));
    let error =
        RelaxNg::from_compact(&schema).expect_err("pathological div nesting must be rejected");
    assert_eq!(error.kind(), SchemaErrorKind::Syntax);
}

#[test]
fn a_flat_grammar_with_many_non_nested_defines_still_compiles()
-> Result<(), Box<dyn std::error::Error>> {
    // The nesting-depth guard must track how deeply constructs are nested inside one another,
    // not how many of them a document contains in total — a wide, flat grammar is completely
    // ordinary and must not be mistaken for pathological nesting.
    let count = 1_000;
    let mut schema = String::from("start = a0\n");
    for i in 0..count {
        schema.push_str(&format!("a{i} = element a{i} {{ text }}\n"));
    }
    RelaxNg::from_compact(&schema)?;
    Ok(())
}

/// `depth` nested `<element name="a">` elements around a `<text/>` leaf, in the XML syntax —
/// and the document of `depth` nested `<a>` elements around a text node that matches it.
fn nested_element_xml(depth: usize) -> (String, String) {
    let mut schema = format!(r#"<element {RNG} name="a">"#);
    for _ in 1..depth {
        schema.push_str(r#"<element name="a">"#);
    }
    schema.push_str("<text/>");
    for _ in 1..depth {
        schema.push_str("</element>");
    }
    schema.push_str("</element>");

    let mut document = "<a>".repeat(depth);
    document.push('x');
    document.push_str(&"</a>".repeat(depth));
    (schema, document)
}

#[test]
fn deeply_nested_elements_in_the_xml_syntax_are_a_clean_error_not_a_stack_overflow() {
    // Unlike the compact-syntax parser (guarded above), the XML syntax's own reader already
    // bounds raw element nesting — but `xml_syntax::convert`, which turns that already-bounded
    // DOM tree into this crate's own data model, recurses once per level with no depth guard of
    // its own, and pays enough stack per level (a cloned namespace map, an attribute list) that
    // a schema comfortably within the reader's own limit could still exhaust the native stack (a
    // genuine, uncatchable process abort) before this was fixed.
    let (schema, _) = nested_element_xml(1_000);
    let error =
        RelaxNg::from_xml(&schema).expect_err("pathological element nesting must be rejected");
    assert_eq!(error.kind(), SchemaErrorKind::Syntax);
}

#[test]
fn nested_elements_in_the_xml_syntax_at_the_depth_cap_still_compile()
-> Result<(), Box<dyn std::error::Error>> {
    // The guard must not reject a schema that lands exactly on the cap — only one deeper — and
    // the resulting schema must still work, not merely have compiled.
    let (schema, document) = nested_element_xml(64);
    let schema = RelaxNg::from_xml(&schema)?;
    assert!(schema.validate(&document).is_ok());

    let (one_deeper, _) = nested_element_xml(65);
    let error =
        RelaxNg::from_xml(&one_deeper).expect_err("one level past the cap must still be rejected");
    assert_eq!(error.kind(), SchemaErrorKind::Syntax);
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

#[test]
fn validating_a_deeply_recursive_instance_against_a_self_referential_schema_does_not_overflow_the_stack()
-> Result<(), SchemaError> {
    // `walk` (validate.rs) recurses once per level of the *instance* document being checked —
    // independent of how deep the compiled pattern itself is, and unguarded by any depth cap of
    // this crate's own. A schema that legitimately describes a recursive tree structure
    // (`tree = element node { tree* }`, an entirely ordinary RELAX NG idiom for validating
    // things like nested folders or outlines) can be checked against an instance nested
    // arbitrarily deep, so this confirms that walking stays safe up to the depth the shared XML
    // reader itself allows, rather than exhausting the native call stack first.
    let schema = RelaxNg::from_compact("start = tree\ntree = element node { tree* }")?;
    let depth = 1_000;
    let mut document = "<node>".repeat(depth);
    document.push_str(&"</node>".repeat(depth));
    assert!(schema.validate(&document).is_ok());
    Ok(())
}

// Regression test for cool-japan/oxixml#8: locating the elements of XML-syntax schemas leaves the
// positions of compact-syntax schema errors exactly as they were.
#[test]
fn issue_8_compact_syntax_schema_error_positions_are_unchanged() {
    let syntax_error = RelaxNg::from_compact(
        "element root {\n  element a { text },\n  element b { text ,, }\n}\n",
    )
    .expect_err("a doubled `,` is a syntax error");
    assert_eq!(syntax_error.kind(), SchemaErrorKind::Syntax);
    assert_eq!(
        syntax_error.position(),
        Position::new(3, 21),
        "{syntax_error}"
    );

    let undefined = RelaxNg::from_compact("start = root\nroot = element root {\n  missing\n}\n")
        .expect_err("`missing` is not defined");
    assert_eq!(undefined.position(), Position::new(3, 3), "{undefined}");
}

/// The kind, specification section and 1-based `(line, column)` of a schema error.
fn schema_error_at(error: &SchemaError) -> (SchemaErrorKind, &'static str, (u32, u32)) {
    let position = error.position();
    (
        error.kind(),
        error.section(),
        (position.line, position.column),
    )
}

// Regression test for cool-japan/oxixml#8: an element in the RELAX NG namespace that the XML
// syntax does not define is reported at its start tag.
#[test]
fn issue_8_an_unknown_element_in_an_xml_syntax_schema_is_reported_at_its_start_tag() {
    let schema = format!(
        "<element name=\"doc\" {RNG}>\n  <element name=\"title\"><text/></element>\n  <group>\n    <zeroOrMany>\n      <element name=\"para\"><text/></element>\n    </zeroOrMany>\n  </group>\n</element>\n"
    );
    let error = RelaxNg::from_xml(&schema).expect_err("`zeroOrMany` is not a pattern");
    assert_eq!(
        schema_error_at(&error),
        (SchemaErrorKind::Grammar, "3", (4, 5)),
        "{error}"
    );
    assert_eq!(
        error.to_string(),
        "line 4, column 5: [RELAX NG \u{a7}3] `zeroOrMany` is not a pattern"
    );
}

// Regression test for cool-japan/oxixml#8: an attribute with a bad value is reported at
// that attribute, also when it is on a later line than its element.
#[test]
fn issue_8_a_bad_attribute_value_in_an_xml_syntax_schema_is_reported_at_the_attribute() {
    let data = format!(
        "<element name=\"doc\" {RNG}\n         datatypeLibrary=\"http://www.w3.org/2001/XMLSchema-datatypes\">\n  <element name=\"count\">\n    <data\n        type=\"xsd:integer\"/>\n  </element>\n</element>\n"
    );
    let error = RelaxNg::from_xml(&data).expect_err("`xsd:integer` is not an NCName");
    assert_eq!(
        schema_error_at(&error),
        (SchemaErrorKind::Grammar, "3", (5, 9)),
        "{error}"
    );
    assert!(error.message().contains("`xsd:integer`"), "{error}");

    let combine = format!(
        "<grammar {RNG}>\n  <start>\n    <ref name=\"doc\"/>\n  </start>\n  <define name=\"doc\" combine=\"both\">\n    <element name=\"doc\"><empty/></element>\n  </define>\n</grammar>\n"
    );
    let error = RelaxNg::from_xml(&combine).expect_err("`both` is not a way to combine");
    assert_eq!(
        schema_error_at(&error),
        (SchemaErrorKind::Grammar, "3", (5, 22)),
        "{error}"
    );
}

// Regression test for cool-japan/oxixml#8: a `ref` to a definition that does not exist is
// reported at the `ref` element, although it is only found once the grammar is flattened.
#[test]
fn issue_8_an_undefined_ref_in_an_xml_syntax_schema_is_reported_at_the_ref() {
    let schema = format!(
        "<grammar {RNG}>\n  <start>\n    <ref name=\"doc\"/>\n  </start>\n  <define name=\"doc\">\n    <element name=\"doc\">\n      <ref name=\"title\"/>\n    </element>\n  </define>\n</grammar>\n"
    );
    let error = RelaxNg::from_xml(&schema).expect_err("`title` is not defined");
    assert_eq!(
        schema_error_at(&error),
        (SchemaErrorKind::Simplification, "4.18", (7, 7)),
        "{error}"
    );
}

// Regression test for cool-japan/oxixml#8: a definition combined in two different ways is
// reported at the `define` that brings in the second way. A definition repeated without any
// `combine` attribute is reported at the grammar that holds the definitions.
#[test]
fn issue_8_a_define_combine_conflict_in_an_xml_syntax_schema_is_reported_at_the_define() {
    let conflict = format!(
        "<grammar {RNG}>\n  <start><element name=\"p\"><ref name=\"inline\"/></element></start>\n  <define name=\"inline\" combine=\"choice\">\n    <element name=\"em\"><text/></element>\n  </define>\n  <define name=\"inline\"\n          combine=\"interleave\">\n    <element name=\"strong\"><text/></element>\n  </define>\n</grammar>\n"
    );
    let error = RelaxNg::from_xml(&conflict).expect_err("`inline` is combined two ways");
    assert_eq!(
        schema_error_at(&error),
        (SchemaErrorKind::Simplification, "4.17", (6, 3)),
        "{error}"
    );

    let repeated = format!(
        "<?xml version=\"1.0\"?>\n<grammar {RNG}>\n  <start><element name=\"p\"><ref name=\"inline\"/></element></start>\n  <define name=\"inline\">\n    <element name=\"em\"><text/></element>\n  </define>\n  <define name=\"inline\">\n    <element name=\"strong\"><text/></element>\n  </define>\n</grammar>\n"
    );
    let error = RelaxNg::from_xml(&repeated).expect_err("`inline` is defined twice");
    assert_eq!(
        schema_error_at(&error),
        (SchemaErrorKind::Simplification, "4.17", (2, 1)),
        "{error}"
    );
}

// Regression test for cool-japan/oxixml#8: a problem inside a resource that `include` or
// `externalRef` brings in is located within that resource, and the message names it, whether
// the problem is found while the resource is loaded or only after it has been merged into the
// including grammar, and whether the including schema is written in the XML or the compact
// syntax. A resource that cannot be retrieved is reported at the element that names it, in the
// including schema, which is not named.
#[test]
fn issue_8_an_error_in_an_included_resource_is_located_in_that_resource()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = std::env::temp_dir().join(format!(
        "oxixml-relaxng-api-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory)?;

    // `txt` starts at line 6, column 7 of `broken.rng`, where nothing starts in the schemas
    // that include it.
    std::fs::write(
        directory.join("broken.rng"),
        format!(
            "<grammar {RNG}>\n  <start><notAllowed/></start>\n  <!-- the title of a document -->\n  <define name=\"title\">\n    <element name=\"title\">\n      <txt/>\n    </element>\n  </define>\n</grammar>\n"
        ),
    )?;
    // `subtitle` is not defined anywhere, which is only found once the grammars are merged.
    std::fs::write(
        directory.join("dangling.rng"),
        format!(
            "<grammar {RNG}>\n  <start><notAllowed/></start>\n  <define name=\"title\">\n    <element name=\"title\">\n      <ref name=\"subtitle\"/>\n    </element>\n  </define>\n</grammar>\n"
        ),
    )?;
    std::fs::write(
        directory.join("card.rng"),
        format!(
            "<element name=\"card\" {RNG}>\n  <optional>\n    <attribut name=\"suit\"/>\n  </optional>\n</element>\n"
        ),
    )?;
    for (name, href) in [
        ("main-broken.rng", "broken.rng"),
        ("main-dangling.rng", "dangling.rng"),
        ("main-missing.rng", "absent.rng"),
    ] {
        std::fs::write(
            directory.join(name),
            format!(
                "<grammar {RNG}>\n  <include href=\"{href}\">\n    <start><ref name=\"doc\"/></start>\n  </include>\n  <define name=\"doc\">\n    <element name=\"doc\"><ref name=\"title\"/></element>\n  </define>\n</grammar>\n"
            ),
        )?;
    }
    std::fs::write(
        directory.join("main-broken.rnc"),
        "include \"broken.rng\" {\n  start = doc\n}\ndoc = element doc { title }\n",
    )?;
    std::fs::write(
        directory.join("deck.rng"),
        format!(
            "<element name=\"deck\" {RNG}>\n  <zeroOrMore>\n    <externalRef href=\"card.rng\"/>\n  </zeroOrMore>\n</element>\n"
        ),
    )?;

    let cases = [
        // Found while `broken.rng` is loaded.
        (
            "main-broken.rng",
            (SchemaErrorKind::Grammar, "3", (6, 7)),
            Some("broken.rng"),
        ),
        (
            "main-broken.rnc",
            (SchemaErrorKind::Grammar, "3", (6, 7)),
            Some("broken.rng"),
        ),
        // Found in `dangling.rng` after it has been merged into the including grammar.
        (
            "main-dangling.rng",
            (SchemaErrorKind::Simplification, "4.18", (5, 7)),
            Some("dangling.rng"),
        ),
        // Found in the resource an `externalRef` brings in.
        (
            "deck.rng",
            (SchemaErrorKind::Grammar, "3", (3, 5)),
            Some("card.rng"),
        ),
        // The resource cannot be retrieved: reported at the `include` that names it.
        (
            "main-missing.rng",
            (SchemaErrorKind::Resource, "4.5", (2, 3)),
            None,
        ),
    ];
    for (name, expected, resource) in cases {
        let error = RelaxNg::from_file(directory.join(name))
            .expect_err(&format!("{name} includes an incorrect or missing resource"));
        assert_eq!(schema_error_at(&error), expected, "{name}: {error}");
        match resource {
            Some(resource) => assert!(
                error.message().starts_with("in `file:")
                    && error.message().contains(&format!("/{resource}`: ")),
                "{name}: {error}"
            ),
            None => assert!(
                error.message().starts_with("cannot retrieve `file:"),
                "{name}: {error}"
            ),
        }
    }

    std::fs::remove_dir_all(&directory)?;
    Ok(())
}

/// The schema the `issue_8_*` tests validate against: a small publication-module shape with
/// attributes, nested required content, mixed content and a datatype.
const ISSUE_8_SCHEMA: &str = r#"
element dmodule {
  attribute id { xsd:NCName },
  attribute status { "draft" | "final" }?,
  element title { text },
  element section {
    attribute level { xsd:positiveInteger }?,
    element heading { text },
    element para { mixed { element emph { text }* } }+
  }*,
  element quantity { xsd:integer }?
}
"#;

/// The kind and 1-based `(line, column)` of every error, in the order reported.
fn located(errors: &[RelaxNgError]) -> Vec<(ValidationErrorKind, (u32, u32))> {
    errors
        .iter()
        .map(|error| {
            let position = error.position();
            (error.kind(), (position.line, position.column))
        })
        .collect()
}

/// Validates `instance` against [`ISSUE_8_SCHEMA`], which must reject it.
fn issue_8_errors(instance: &str) -> Result<Vec<RelaxNgError>, SchemaError> {
    let schema = RelaxNg::from_compact(ISSUE_8_SCHEMA)?;
    Ok(schema
        .validate(instance)
        .expect_err("the instance is invalid"))
}

// Regression test for cool-japan/oxixml#8: an element the schema does not allow is reported at
// the `<` of its start tag.
#[test]
fn issue_8_unexpected_element_has_the_position_of_its_start_tag() -> Result<(), SchemaError> {
    let errors = issue_8_errors(
        "<dmodule id=\"d1\">\n\
         \x20 <title>Brakes</title>\n\
         \x20 <section>\n\
         \x20   <heading>Inspection</heading>\n\
         \x20   <para>Check the pads.</para>\n\
         \x20   <figure/>\n\
         \x20 </section>\n\
         </dmodule>\n",
    )?;
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::UnexpectedElement, (6, 5))],
        "{errors:?}"
    );
    assert!(errors[0].message().contains("figure"), "{errors:?}");
    assert_eq!(
        errors[0].to_string(),
        format!("line 6, column 5: {}", errors[0].message())
    );
    Ok(())
}

// Regression test for cool-japan/oxixml#8: required content that is still missing when an
// element ends is reported at that element's start tag.
#[test]
fn issue_8_missing_required_element_is_reported_at_the_incomplete_element()
-> Result<(), SchemaError> {
    let errors = issue_8_errors(
        "<dmodule id=\"d1\">\n\
         \x20 <title>Brakes</title>\n\
         \x20 <section>\n\
         \x20   <heading>Inspection</heading>\n\
         \x20 </section>\n\
         </dmodule>\n",
    )?;
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::IncompleteContent, (3, 3))],
        "{errors:?}"
    );
    assert!(errors[0].message().contains("para"), "{errors:?}");
    Ok(())
}

// Regression test for cool-japan/oxixml#8: an attribute value that does not match is reported
// at the attribute, the first character of its name.
#[test]
fn issue_8_invalid_attribute_value_is_reported_at_the_attribute() -> Result<(), SchemaError> {
    let errors = issue_8_errors(
        "<dmodule id=\"d1\">\n\
         \x20 <title>Brakes</title>\n\
         \x20 <section level=\"two\">\n\
         \x20   <heading>Inspection</heading>\n\
         \x20   <para>Check the pads.</para>\n\
         \x20 </section>\n\
         </dmodule>\n",
    )?;
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::UnexpectedAttribute, (3, 12))],
        "{errors:?}"
    );
    assert!(errors[0].message().contains("two"), "{errors:?}");
    Ok(())
}

// Regression test for cool-japan/oxixml#8: an attribute the schema does not allow is reported
// at the attribute, on the line it is written on, while a required attribute that is missing
// has no position of its own and is reported at the start tag of the element that should carry
// it.
#[test]
fn issue_8_unexpected_attributes_are_reported_at_the_attribute_and_missing_ones_at_the_start_tag()
-> Result<(), SchemaError> {
    let errors = issue_8_errors(
        "<dmodule id=\"d1\">\n\
         \x20 <title>Brakes</title>\n\
         \x20 <section\n\
         \x20     level=\"2\"\n\
         \x20     colour=\"red\">\n\
         \x20   <heading>Inspection</heading>\n\
         \x20   <para>Check the pads.</para>\n\
         \x20 </section>\n\
         </dmodule>\n",
    )?;
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::UnexpectedAttribute, (5, 7))],
        "{errors:?}"
    );
    assert!(errors[0].message().contains("colour"), "{errors:?}");

    let errors = issue_8_errors(
        "<?xml version=\"1.0\"?>\n\
         <!-- the identifier is missing -->\n\
         <dmodule>\n\
         \x20 <title>Brakes</title>\n\
         </dmodule>\n",
    )?;
    // The errors that follow from the missing attribute are located too.
    assert_eq!(
        located(&errors)[0],
        (ValidationErrorKind::UnexpectedAttribute, (3, 1)),
        "{errors:?}"
    );
    assert!(
        errors[0].message().contains("required attribute"),
        "{errors:?}"
    );
    assert!(
        errors.iter().all(|error| !error.position().is_unknown()),
        "{errors:?}"
    );
    Ok(())
}

// Regression test for cool-japan/oxixml#8: character data that does not match is reported where
// the text begins — the first character after the start tag, leading white space included.
#[test]
fn issue_8_invalid_text_is_reported_where_the_text_begins() -> Result<(), SchemaError> {
    // A datatype mismatch: the text is the element's only content.
    let errors = issue_8_errors(
        "<dmodule id=\"d1\">\n\
         \x20 <title>Brakes</title>\n\
         \x20 <quantity>twelve</quantity>\n\
         </dmodule>\n",
    )?;
    assert_eq!(
        located(&errors),
        [
            (ValidationErrorKind::UnexpectedText, (3, 13)),
            (ValidationErrorKind::IncompleteContent, (3, 3)),
        ],
        "{errors:?}"
    );
    assert!(errors[0].message().contains("twelve"), "{errors:?}");

    // Text where only elements are allowed: the text node starts right after `<section>`.
    let errors = issue_8_errors(
        "<dmodule id=\"d1\">\n\
         \x20 <title>Brakes</title>\n\
         \x20 <section>\n\
         \x20   stray text\n\
         \x20   <heading>Inspection</heading>\n\
         \x20   <para>Check the pads.</para>\n\
         \x20 </section>\n\
         </dmodule>\n",
    )?;
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::UnexpectedText, (3, 12))],
        "{errors:?}"
    );
    assert!(errors[0].message().contains("stray text"), "{errors:?}");
    Ok(())
}

// Regression test for cool-japan/oxixml#8: when a document has several problems, each error
// carries the position of its own node.
#[test]
fn issue_8_several_errors_each_carry_their_own_position() -> Result<(), SchemaError> {
    let errors = issue_8_errors(
        "<dmodule id=\"d1\" status=\"unknown\">\n\
         \x20 <title>Brakes</title>\n\
         \x20 <section level=\"0\">\n\
         \x20   <heading>Inspection</heading>\n\
         \x20   <para>Check <emph>both</emph> pads.<note/></para>\n\
         \x20 </section>\n\
         \x20 <section>\n\
         \x20   <heading>Removal</heading>\n\
         \x20 </section>\n\
         \x20 <quantity>x</quantity>\n\
         \x20 <appendix/>\n\
         </dmodule>\n",
    )?;
    assert_eq!(
        located(&errors),
        [
            (ValidationErrorKind::UnexpectedAttribute, (1, 18)),
            (ValidationErrorKind::UnexpectedAttribute, (3, 12)),
            (ValidationErrorKind::UnexpectedElement, (5, 40)),
            (ValidationErrorKind::IncompleteContent, (7, 3)),
            (ValidationErrorKind::UnexpectedText, (10, 13)),
            (ValidationErrorKind::IncompleteContent, (10, 3)),
            (ValidationErrorKind::UnexpectedElement, (11, 3)),
        ],
        "{errors:?}"
    );
    Ok(())
}

// Regression test for cool-japan/oxixml#8: every entry point reports the same positions when it
// parses the instance itself, whatever the line ends; a tree built without source positions
// still validates, with unknown positions, and a document that is not well-formed is reported
// where the parser found the problem.
#[test]
fn issue_8_positions_through_every_entry_point() -> Result<(), Box<dyn std::error::Error>> {
    let schema = RelaxNg::from_compact(ISSUE_8_SCHEMA)?;
    let instance = "<dmodule id=\"d1\">\n\
                    \x20 <title>Brakes</title>\n\
                    \x20 <bogus/>\n\
                    </dmodule>\n";
    let expected = [(ValidationErrorKind::UnexpectedElement, (3, 3))];

    let crlf = instance.replace('\n', "\r\n");
    for text in [instance, crlf.as_str()] {
        let errors = schema.validate(text).expect_err("`bogus` is not allowed");
        assert_eq!(located(&errors), expected, "{text:?}");
        let errors = schema
            .validate_reader(Cursor::new(text.as_bytes()))
            .expect_err("`bogus` is not allowed");
        assert_eq!(located(&errors), expected, "{text:?}");
    }

    let options = oxixml_dom::BuilderOptions::new().with_source_positions(true);
    let recorded = oxixml_dom::build::parse_str_with(instance, &options)?;
    let errors = schema
        .validate_document(&recorded)
        .expect_err("`bogus` is not allowed");
    assert_eq!(located(&errors), expected);

    let plain = oxixml_dom::build::parse_str(instance)?;
    let errors = schema
        .validate_document(&plain)
        .expect_err("`bogus` is not allowed");
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::UnexpectedElement, (0, 0))]
    );
    assert!(errors[0].position().is_unknown());
    assert_eq!(errors[0].to_string(), errors[0].message());

    let malformed = "<dmodule id=\"d1\">\n  <title>Brakes\n</dmodule>\n";
    let errors = schema
        .validate(malformed)
        .expect_err("the instance is not well-formed");
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::NotWellFormed, (3, 1))]
    );
    let errors = schema
        .validate_reader(Cursor::new(malformed.as_bytes()))
        .expect_err("the instance is not well-formed");
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::NotWellFormed, (3, 1))]
    );
    Ok(())
}

#[test]
fn an_attribute_error_is_located_at_the_attribute_however_the_tag_is_written()
-> Result<(), Box<dyn std::error::Error>> {
    let schema = RelaxNg::from_compact(ISSUE_8_SCHEMA)?;
    // A start tag over several lines, with characters of more than one byte
    // before the attribute: columns count characters, as they do for elements.
    let instance = "<dmodule id=\"d1\">\n\
                    \x20 <title>Br\u{e4}kes \u{1f6e0}</title>\n\
                    \x20 <section\n\
                    \x20\x20\x20\x20 level=\"\u{e9}\u{1f600}\" colour=\"red\">\n\
                    \x20   <heading>Inspection</heading>\n\
                    \x20   <para>Check the pads.</para>\n\
                    \x20 </section>\n\
                    </dmodule>\n";
    let expected = [
        (ValidationErrorKind::UnexpectedAttribute, (4, 6)),
        // `é` is two bytes and the emoji four, but each is one column.
        (ValidationErrorKind::UnexpectedAttribute, (4, 17)),
    ];
    let crlf = instance.replace('\n', "\r\n");
    let cr = instance.replace('\n', "\r");
    let marked = format!("\u{feff}{instance}");
    for text in [instance, crlf.as_str(), cr.as_str(), marked.as_str()] {
        let errors = schema
            .validate(text)
            .expect_err("the attributes are invalid");
        assert_eq!(located(&errors), expected, "{text:?}: {errors:?}");
        for capacity in [1, 2, 3, 4, 8 * 1024] {
            let source = std::io::BufReader::with_capacity(capacity, text.as_bytes());
            let errors = schema
                .validate_reader(source)
                .expect_err("the attributes are invalid");
            assert_eq!(located(&errors), expected, "{text:?}, {capacity}");
        }
        let options = oxixml_dom::BuilderOptions::new().with_source_positions(true);
        let recorded = oxixml_dom::build::parse_str_with(text, &options)?;
        let errors = schema
            .validate_document(&recorded)
            .expect_err("the attributes are invalid");
        assert_eq!(located(&errors), expected, "{text:?}");
    }
    Ok(())
}

#[test]
fn an_attribute_without_a_position_is_reported_at_its_element()
-> Result<(), Box<dyn std::error::Error>> {
    let schema = RelaxNg::from_compact(ISSUE_8_SCHEMA)?;
    let options = oxixml_dom::BuilderOptions::new().with_source_positions(true);
    let mut document = oxixml_dom::build::parse_str_with(
        "<dmodule id=\"d1\">\n  <title>Brakes</title>\n</dmodule>\n",
        &options,
    )?;
    // An attribute added after parsing did not come from the text.
    let root = document.document_element().ok_or("a document element")?;
    document.set_attribute(root, "colour", "red")?;
    let errors = schema
        .validate_document(&document)
        .expect_err("`colour` is not allowed");
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::UnexpectedAttribute, (1, 1))],
        "{errors:?}"
    );
    Ok(())
}

#[test]
fn a_document_that_is_not_well_formed_is_located_where_the_parser_found_the_problem()
-> Result<(), SchemaError> {
    let schema = RelaxNg::from_compact(ISSUE_8_SCHEMA)?;
    for (instance, expected) in [
        // A mismatched end tag, at its `<`.
        ("<dmodule id=\"d1\">\n  <title>Brakes\n</dmodule>\n", (3, 1)),
        // A processing instruction target that is not an `NCName`, at the `<`
        // of the instruction.
        ("<?se:choice x?>\n<dmodule id=\"d1\"/>", (1, 1)),
        // An undeclared entity, at its `&`.
        (
            "<dmodule id=\"d1\">\n  <title>&nope;</title>\n</dmodule>",
            (2, 10),
        ),
        // An element left open, at the end of the document.
        ("<dmodule id=\"d1\">\n  <title>Brakes</title>\n", (3, 1)),
    ] {
        let errors = schema
            .validate(instance)
            .expect_err("the instance is not well-formed");
        assert_eq!(
            located(&errors),
            [(ValidationErrorKind::NotWellFormed, expected)],
            "{instance:?}: {errors:?}"
        );
        // The position is the error's, and the message does not repeat it.
        let line = format!("line {}", expected.0);
        assert_eq!(
            errors[0].to_string().matches(&line).count(),
            1,
            "{}",
            errors[0]
        );
        assert!(
            errors[0]
                .message()
                .starts_with("the instance is not well-formed XML: "),
            "{}",
            errors[0]
        );
    }
    Ok(())
}

#[test]
fn a_schema_that_is_not_well_formed_is_located_where_the_parser_found_the_problem() {
    let error = RelaxNg::from_xml(&format!(
        "<element name=\"root\" {RNG}>\n  <text/>\n</elemen>\n"
    ))
    .expect_err("the schema is not well-formed");
    assert_eq!(error.kind(), SchemaErrorKind::Syntax);
    assert_eq!(error.position(), Position::new(3, 1));
    let message = error.to_string();
    assert!(
        message.starts_with(
            "line 3, column 1: [RELAX NG \u{a7}2] the schema is not well-formed XML: "
        ),
        "{message}"
    );
    assert_eq!(message.matches("line 3").count(), 1, "{message}");

    // A resource the schema brings in is located within that resource.
    struct Malformed;
    impl SchemaResolver for Malformed {
        fn resolve(&self, _uri: &str) -> Result<String, ResolveError> {
            Ok(format!(
                "<element {RNG} name=\"card\">\n  <text/>\n</element"
            ))
        }
    }
    let error = RelaxNgBuilder::new()
        .resolver(Box::new(Malformed))
        .compile_xml(&format!(
            r#"<element {RNG} name="deck"><externalRef href="urn:example:card"/></element>"#
        ))
        .expect_err("the resource is not well-formed");
    assert_eq!(error.kind(), SchemaErrorKind::Syntax);
    assert_eq!(error.position(), Position::new(3, 1));
    // And the message says which resource that is.
    assert!(
        error
            .message()
            .starts_with("in `urn:example:card`: the schema is not well-formed XML: "),
        "{error}"
    );
}

/// Serves the resources it was given, by URI.
struct Resources(Vec<(&'static str, String)>);

impl SchemaResolver for Resources {
    fn resolve(&self, uri: &str) -> Result<String, ResolveError> {
        self.0
            .iter()
            .find(|(name, _)| *name == uri)
            .map(|(_, text)| text.clone())
            .ok_or_else(|| ResolveError::new(format!("no such resource: {uri}")))
    }
}

/// Compiles `schema`, in the XML syntax, with `resources` to resolve against.
fn compile_with_resources(
    schema: &str,
    resources: &[(&'static str, &str)],
) -> Result<RelaxNg, SchemaError> {
    let resources = resources
        .iter()
        .map(|&(name, text)| (name, text.replace("{RNG}", RNG)))
        .collect();
    RelaxNgBuilder::new()
        .resolver(Box::new(Resources(resources)))
        .compile_xml(&schema.replace("{RNG}", RNG))
}

#[test]
fn a_problem_in_a_resource_the_schema_brings_in_names_that_resource() {
    let including = |href: &str| {
        format!(
            "<grammar {{RNG}}>\n  <include href=\"{href}\"/>\n  \
             <start><ref name=\"x\"/></start>\n</grammar>"
        )
    };
    let cases: [(&str, &str, &str, SchemaErrorKind, Position); 6] = [
        // Not well-formed.
        (
            "urn:example:broken",
            "<grammar {RNG}>\n  <define name=\"x\"><text/></define>\n</gramma>",
            "the schema is not well-formed XML: ",
            SchemaErrorKind::Syntax,
            Position::new(3, 1),
        ),
        // A compact syntax error.
        (
            "urn:example:broken.rnc",
            "x = element a {\n  text @\n}",
            "`@` cannot start a token",
            SchemaErrorKind::Syntax,
            Position::new(2, 8),
        ),
        // Found by a later step, at a construct of the resource.
        (
            "urn:example:dangling",
            "<grammar {RNG}>\n  <define name=\"x\">\n    <ref name=\"y\"/>\n  </define>\n</grammar>",
            "",
            SchemaErrorKind::Simplification,
            Position::new(3, 5),
        ),
        (
            "urn:example:datatype",
            "<grammar {RNG}>\n  <define name=\"x\">\n    <element name=\"a\">\n      \
             <data type=\"nope\"/>\n    </element>\n  </define>\n</grammar>",
            "",
            SchemaErrorKind::Datatype,
            Position::new(4, 13),
        ),
        // Found by the restrictions of §7, at a construct of the resource and at one that
        // simplification made from it: `mixed` becomes an `interleave` of its content and a
        // `text` pattern.
        (
            "urn:example:nested",
            "<grammar {RNG}>\n  <define name=\"x\">\n    <element name=\"a\">\n      \
             <attribute name=\"b\">\n        <attribute name=\"c\"/>\n      </attribute>\n    \
             </element>\n  </define>\n</grammar>",
            "a `attribute` pattern must not appear inside a `attribute` pattern",
            SchemaErrorKind::Restriction,
            Position::new(5, 9),
        ),
        (
            "urn:example:mixed",
            "<grammar {RNG}>\n  <define name=\"x\">\n    <element name=\"a\">\n      \
             <mixed><text/></mixed>\n    </element>\n  </define>\n</grammar>",
            "a text pattern must not occur in both halves of an interleave",
            SchemaErrorKind::Restriction,
            Position::new(4, 7),
        ),
    ];
    for (uri, text, message, kind, position) in cases {
        let error = compile_with_resources(&including(uri), &[(uri, text)])
            .expect_err("the resource is not correct");
        assert_eq!(error.kind(), kind, "{uri}: {error}");
        assert_eq!(error.position(), position, "{uri}: {error}");
        let prefix = format!("in `{uri}`: {message}");
        assert!(error.message().starts_with(&prefix), "{uri}: {error}");
        assert!(
            error
                .to_string()
                .starts_with(&format!("{position}: [RELAX NG")),
            "{error}"
        );
    }

    // Brought in by `externalRef` too.
    let error = compile_with_resources(
        "<element {RNG} name=\"root\">\n  <externalRef href=\"urn:example:pattern\"/>\n</element>",
        &[(
            "urn:example:pattern",
            "<choice {RNG}>\n  <text/>\n  <data type=\"nope\"/>\n</choice>",
        )],
    )
    .expect_err("the referenced pattern is not correct");
    assert_eq!(error.kind(), SchemaErrorKind::Datatype, "{error}");
    assert_eq!(error.position(), Position::new(3, 9), "{error}");
    assert!(
        error.message().starts_with("in `urn:example:pattern`: "),
        "{error}"
    );
}

#[test]
fn a_problem_is_named_after_the_innermost_resource_it_is_in() {
    let schema = "<grammar {RNG}>\n  <include href=\"urn:example:outer\"/>\n</grammar>";
    let outer = |href: &str| {
        format!(
            "<grammar {{RNG}}>\n  <start><ref name=\"x\"/></start>\n  \
             <include href=\"{href}\"/>\n</grammar>"
        )
    };
    let broken = "<grammar {RNG}>\n  <define name=\"x\"><text/></define>\n</gramma>";
    let error = compile_with_resources(
        schema,
        &[
            ("urn:example:outer", &outer("urn:example:inner")),
            ("urn:example:inner", broken),
        ],
    )
    .expect_err("the inner resource is not well-formed");
    assert_eq!(error.position(), Position::new(3, 1), "{error}");
    assert!(
        error.message().starts_with("in `urn:example:inner`: "),
        "{error}"
    );
    assert!(!error.message().contains("urn:example:outer"), "{error}");

    // A resource that cannot be retrieved is reported at the `include` that
    // names it, so in the resource that holds that `include`...
    let error = compile_with_resources(
        schema,
        &[("urn:example:outer", &outer("urn:example:missing"))],
    )
    .expect_err("the inner resource does not exist");
    assert_eq!(error.kind(), SchemaErrorKind::Resource, "{error}");
    assert_eq!(error.position(), Position::new(3, 3), "{error}");
    assert!(
        error
            .message()
            .starts_with("in `urn:example:outer`: cannot retrieve `urn:example:missing`: "),
        "{error}"
    );

    // ... or in the schema itself, which is never named.
    let error = compile_with_resources(schema, &[]).expect_err("nothing can be retrieved");
    assert_eq!(error.kind(), SchemaErrorKind::Resource, "{error}");
    assert_eq!(error.position(), Position::new(2, 3), "{error}");
    assert!(
        error
            .message()
            .starts_with("cannot retrieve `urn:example:outer`: "),
        "{error}"
    );

    // Nor is a problem in the schema itself named after a resource it brings in.
    let error = compile_with_resources(
        "<grammar {RNG}>\n  <include href=\"urn:example:fine\"/>\n  \
         <start><ref name=\"y\"/></start>\n</grammar>",
        &[(
            "urn:example:fine",
            "<grammar {RNG}>\n  <define name=\"x\"><text/></define>\n</grammar>",
        )],
    )
    .expect_err("`y` is not defined");
    assert_eq!(error.position(), Position::new(3, 10), "{error}");
    assert!(!error.message().contains("urn:example"), "{error}");
}

#[test]
fn validate_reader_reads_any_source_alike() -> Result<(), SchemaError> {
    let schema = RelaxNg::from_compact("element root { attribute a { text }, text }")?;
    let xml = "<?xml version=\"1.0\"?>\n<root a=\"1\">text</root>\n";
    let marked = [&b"\xEF\xBB\xBF"[..], xml.as_bytes()].concat();
    let mut utf16le = vec![0xFF, 0xFE];
    let mut utf16be = vec![0xFE, 0xFF];
    for unit in xml.encode_utf16() {
        utf16le.extend_from_slice(&unit.to_le_bytes());
        utf16be.extend_from_slice(&unit.to_be_bytes());
    }
    // Sources that offer fewer bytes at once than a byte order mark takes, and
    // one that offers the whole document.
    for capacity in [1, 2, 3, 4, 8 * 1024] {
        for input in [xml.as_bytes(), marked.as_slice()] {
            let source = std::io::BufReader::with_capacity(capacity, input);
            assert_eq!(schema.validate_reader(source), Ok(()), "{capacity}");
        }
        // XML 1.0 §2.2: a processor MUST accept UTF-16.
        for utf16 in [&utf16le, &utf16be] {
            let source = std::io::BufReader::with_capacity(capacity, utf16.as_slice());
            assert_eq!(schema.validate_reader(source), Ok(()), "{capacity}");
        }
    }
    Ok(())
}

/// XML 1.0 §4.3.3: the encoding a document declares is the one it is read in, and one that cannot
/// be is a fatal error.
#[test]
fn validate_reader_reads_the_declared_encoding() -> Result<(), SchemaError> {
    let schema = RelaxNg::from_compact("element a { \"\u{e9}\" }")?;
    let latin1 = b"<?xml version='1.0' encoding='ISO-8859-1'?>\n<a>\xE9</a>";
    assert_eq!(schema.validate_reader(&latin1[..]), Ok(()));
    // Errors are located in the decoded text.
    let errors = schema
        .validate_reader(&b"<?xml version='1.0' encoding='ISO-8859-1'?>\n<a\xE9/>"[..])
        .expect_err("the element is another one");
    assert_eq!(errors[0].position(), Position::new(2, 1));
    let errors = schema
        .validate_reader(&b"<?xml version='1.0' encoding='x-nope'?><a/>"[..])
        .expect_err("the encoding is not known");
    assert_eq!(
        located(&errors),
        [(ValidationErrorKind::NotWellFormed, (0, 0))]
    );
    assert!(
        errors[0]
            .to_string()
            .contains("cannot read the instance: the encoding `x-nope` is not supported"),
        "{}",
        errors[0]
    );
    Ok(())
}

/// The line and column of the only `@` in `schema`, and `schema` without it.
fn marked(schema: &str) -> (String, Position) {
    let (before, after) = schema.split_once('@').expect("a mark");
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    let count = |value: usize| u32::try_from(value).expect("a small schema");
    (
        format!("{before}{after}"),
        Position::new(count(line), count(column)),
    )
}

#[test]
fn a_problem_with_an_attribute_is_located_at_the_attribute() {
    for (schema, message) in [
        (
            "<element {NS} @name='1'><empty/></element>",
            "must be a QName",
        ),
        (
            "<element {NS} name='a' @nope=''><empty/></element>",
            "must not have a `nope` attribute",
        ),
        (
            "<element {NS} xmlns:r='http://relaxng.org/ns/structure/1.0' name='a' @r:x=''><empty/></element>",
            "an attribute in the RELAX NG namespace is not allowed",
        ),
        (
            "<grammar {NS}>\n<start @combine='x'><empty/></start></grammar>",
            "the combine attribute must be",
        ),
        (
            "<grammar {NS}><start><empty/></start>\n<define @name='a b'><empty/></define></grammar>",
            "must be an NCName",
        ),
        (
            "<element {NS} name='a'><value @type='1'>v</value></element>",
            "the type attribute of a value element",
        ),
        (
            "<externalRef {NS} @href='a.rng'/>",
            "relative URI reference",
        ),
        ("<externalRef {NS} @href='%'/>", "must be a URI reference"),
        // The library is named by an ancestor.
        (
            "<element {NS} name='a' @datatypeLibrary='http://e/nope'><list><data type='x'/></list></element>",
            "unsupported datatype library `http://e/nope`",
        ),
        (
            "<element {NS} name='a' @datatypeLibrary='nope'><empty/></element>",
            "must not be relative",
        ),
        (
            "<element {NS} name='a'><data @type='nope'/></element>",
            "unknown datatype `nope`",
        ),
        // Rules 4.8 and 4.10: the name element comes from the attribute.
        (
            "<element {NS} @name='p:a'><empty/></element>",
            "the namespace prefix `p` is not declared",
        ),
        (
            "<element {NS} name='a'><attribute @name='xmlns'/></element>",
            "must not be named `xmlns`",
        ),
        // A parameter is an element.
        (
            "<element {NS} name='a' datatypeLibrary='http://www.w3.org/2001/XMLSchema-datatypes'><data type='string'>\n<param name='pattern'>a</param>\n @<param name='pattern'>(</param></data></element>",
            "for the parameter `pattern`",
        ),
    ] {
        let (schema, position) =
            marked(&schema.replace("{NS}", "xmlns='http://relaxng.org/ns/structure/1.0'"));
        let error = RelaxNg::from_xml(&schema).expect_err("the schema is not correct");
        assert!(error.message().contains(message), "{schema}\n{error}");
        assert_eq!(error.position(), position, "{schema}\n{error}");
    }
}

/// RELAX NG Compact Syntax §1: `datatypeName`, `param`, and `datatypeValue`.
#[test]
fn a_datatype_problem_in_the_compact_syntax_is_located_where_it_is() {
    for (schema, message) in [
        ("element a {\n  @xsd:nope\n}", "unknown datatype `nope`"),
        (
            "element a {\n  @xsd:nope { length = \"1\" }\n}",
            "unknown datatype `nope`",
        ),
        ("element a { @xsd:nope \"v\" }", "unknown datatype `nope`"),
        (
            "element a { xsd:string {\n minLength = \"1\"\n @nope = \"1\" } }",
            "unknown parameter `nope`",
        ),
        (
            "element a { xsd:string { length = \"1\" @length = \"1\" length = \"1\" } }",
            "the parameter `length` may not be repeated",
        ),
        (
            "element a { xsd:int @\"x\" }",
            "`x` is not a legal value of the datatype `int`",
        ),
        (
            "datatypes d = \"http://e/nope\"\nelement a { @d:x }",
            "unsupported datatype library `http://e/nope`",
        ),
    ] {
        let (schema, position) = marked(schema);
        let error = RelaxNg::from_compact(&schema).expect_err("the schema is not correct");
        assert!(error.message().contains(message), "{schema}\n{error}");
        assert_eq!(error.position(), position, "{schema}\n{error}");
    }
}
