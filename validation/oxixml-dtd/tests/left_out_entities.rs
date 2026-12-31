//! A DTD read as by a processor that does not validate (XML 1.0 §5.1): external entities that the
//! resolver does not supply are left out, and what comes after them may not be the declaration
//! that binds.

use oxixml_dtd::{Dtd, DtdErrorKind, DtdParser, MAX_CONTENT_MODEL_POSITIONS, MemoryResolver};

const ENTITIES: [(&str, &str); 3] = [
    ("main.dtd", "<!ATTLIST a b CDATA 'main' late CDATA 'main'>"),
    ("common.ent", "<!ATTLIST a b CDATA 'common'>"),
    // The first reference is to nothing that is known, and the second to nothing declared.
    (
        "nested.dtd",
        "<!ATTLIST a b CDATA 'nested'><!ENTITY % gone SYSTEM 'gone.ent'> %gone;
         <!ENTITY % later \"<!ATTLIST a late CDATA 'nested'>\"> %later;
         <!NOTATION end SYSTEM 'end'>",
    ),
];

fn parser(validate: bool) -> DtdParser {
    let mut resolver = MemoryResolver::new();
    for (name, text) in ENTITIES {
        resolver.insert(name, text);
    }
    DtdParser::new()
        .with_resolver(Box::new(resolver))
        .with_validation(validate)
}

fn read(declaration: &str) -> Dtd {
    parser(false)
        .parse_doctype(declaration)
        .unwrap_or_else(|error| panic!("{declaration}: {error}"))
}

/// The default value of the attribute `name` of `a`.
fn default<'d>(dtd: &'d Dtd, name: &str) -> Option<&'d str> {
    dtd.attributes("a")?.get(name)?.default().value()
}

#[test]
fn an_external_subset_that_is_not_there_is_left_out() {
    let declaration = "a SYSTEM 'gone.dtd' [<!ATTLIST a b CDATA 'internal'>]";
    let dtd = read(declaration);
    assert_eq!(default(&dtd, "b"), Some("internal"));
    assert!(dtd.has_left_out_entities() && dtd.has_external_subset());
    assert!(!dtd.external_subset_read());

    let error = parser(true)
        .parse_doctype(declaration)
        .expect_err("an error for a processor that validates");
    assert!(matches!(
        error.kind(),
        DtdErrorKind::ExternalEntityDenied { system_id } if system_id == "gone.dtd"
    ));
}

#[test]
fn what_the_resolver_supplies_is_read() {
    let dtd = read("a SYSTEM 'main.dtd' [<!ENTITY % c SYSTEM 'common.ent'> %c;]");
    assert_eq!(default(&dtd, "b"), Some("common"));
    assert_eq!(default(&dtd, "late"), Some("main"));
    assert!(!dtd.has_left_out_entities() && dtd.external_subset_read());
}

/// "[...] entity declarations or attribute-list declarations [...] after a reference to a parameter
/// entity that is not read" are not used, "since the entity may have contained overriding
/// declarations", unless the document is `standalone`.
#[test]
fn declarations_after_an_entity_that_was_left_out_bind_in_a_standalone_document_only() {
    let declaration = "a SYSTEM 'main.dtd' [<!ATTLIST a b CDATA 'before'>
        <!ENTITY % gone SYSTEM 'gone.ent'> %gone;
        <!ATTLIST a c CDATA 'after'><!ENTITY e 'after'><!NOTATION n SYSTEM 'n'>]";
    let dtd = read(declaration);
    assert_eq!(default(&dtd, "b"), Some("before"));
    assert_eq!(default(&dtd, "c"), None);
    assert_eq!(
        default(&dtd, "late"),
        None,
        "the external subset comes after it, too"
    );
    assert!(dtd.general_entity("e").is_none());
    assert!(
        dtd.notation("n").is_some(),
        "a notation is declared but once"
    );
    assert!(dtd.has_left_out_entities());

    let dtd = parser(false)
        .with_standalone(true)
        .parse_doctype(declaration)
        .expect("a valid declaration");
    assert_eq!(default(&dtd, "c"), Some("after"));
    assert_eq!(default(&dtd, "late"), Some("main"));
    assert_eq!(
        dtd.general_entity("e").and_then(|e| e.internal_text()),
        Some("after")
    );
    assert!(dtd.has_left_out_entities());
}

#[test]
fn a_reference_to_an_entity_whose_declaration_is_not_used_is_left_out_as_well() {
    let dtd = read("a SYSTEM 'nested.dtd'");
    assert_eq!(default(&dtd, "b"), Some("nested"));
    assert_eq!(default(&dtd, "late"), None);
    assert!(
        dtd.notation("end").is_some(),
        "the subset is read to its end"
    );
    assert!(dtd.external_subset_read() && dtd.has_left_out_entities());
}

/// A default value there may refer to an entity that nobody has seen declared.
#[test]
fn a_declaration_that_is_not_used_violates_nothing() {
    let dtd = read(
        "a [<!ENTITY % gone SYSTEM 'gone.ent'> %gone; <!ATTLIST a c CDATA '&declared-in-gone;'>]",
    );
    assert_eq!(dtd.declaration_errors(), []);
}

/// XML 1.0 §4.1, VC: Entity Declared: what an undeclared parameter entity was to declare is as
/// unknown as what one declares that was left out.
#[test]
fn an_undeclared_parameter_entity_is_left_out_unless_the_document_is_standalone() {
    let declaration = "a [<!ATTLIST a b CDATA 'before'> %missing; %other;
        <!ATTLIST a c CDATA 'after'>]";
    let dtd = read(declaration);
    assert_eq!(default(&dtd, "b"), Some("before"));
    assert_eq!(default(&dtd, "c"), None);
    assert!(dtd.has_left_out_entities());
    assert_eq!(dtd.declaration_errors().len(), 1, "`other` may be declared");

    let error = parser(false)
        .with_standalone(true)
        .parse_doctype(declaration)
        .expect_err("WFC: Entity Declared");
    assert!(matches!(
        error.kind(),
        DtdErrorKind::UndeclaredParameterEntity(name) if name == "missing"
    ));

    let dtd = parser(true)
        .parse_doctype(declaration)
        .expect("a violated validity constraint");
    assert_eq!(default(&dtd, "c"), Some("after"));
    assert_eq!(dtd.declaration_errors().len(), 2);
}

/// For a reference within the external subset there is the validity constraint only.
#[test]
fn an_undeclared_parameter_entity_in_the_external_subset_is_left_out() {
    let subset = "<!ATTLIST a b CDATA 'before'> %missing; <!ATTLIST a c CDATA 'after'>";
    let read = |validate: bool, standalone: bool| {
        DtdParser::new()
            .with_resolver(Box::new(MemoryResolver::new().with("a.dtd", subset)))
            .with_validation(validate)
            .with_standalone(standalone)
            .parse_doctype("a SYSTEM 'a.dtd'")
    };
    let dtd = read(false, false).expect("no fatal error");
    assert_eq!(default(&dtd, "b"), Some("before"));
    assert_eq!(default(&dtd, "c"), None);
    assert!(dtd.has_left_out_entities());
    assert_eq!(dtd.declaration_errors().len(), 1);

    let dtd = read(false, true).expect("no fatal error");
    assert_eq!(default(&dtd, "c"), Some("after"));
    assert!(
        read(true, false).is_err(),
        "as `UndeclaredParameterEntity` says"
    );
}

#[test]
fn a_content_model_of_any_size_is_read_and_not_kept() {
    let names: Vec<String> = (0..MAX_CONTENT_MODEL_POSITIONS + 1)
        .map(|i| format!("e{i}"))
        .collect();
    let declaration = format!("a [<!ELEMENT a ({})+>]", names.join("|"));
    let dtd = read(&declaration);
    assert!(dtd.element("a").is_none() && !dtd.has_left_out_entities());
    assert!(parser(true).parse_doctype(&declaration).is_err());
    assert!(
        parser(false)
            .parse_doctype("a [<!ELEMENT a (b|c,d)>]")
            .is_err(),
        "one that is not well-formed is an error all the same"
    );
}

/// The entity may be declared in what was left out, or not at all: the value is not known.
#[test]
fn a_default_value_that_cannot_be_told_is_marked() {
    let dtd = read(
        "a SYSTEM 'gone.dtd' [<!ENTITY e '[&deep;]'><!ENTITY f 'f'>
         <!ATTLIST a b CDATA ' &e; ' c NMTOKENS ' &f;  &f; ' d CDATA '&amp;e;' x CDATA #IMPLIED>]",
    );
    let told: Vec<(&str, bool, Option<&str>)> = dtd
        .attributes("a")
        .expect("declared")
        .iter()
        .map(|a| (a.name(), a.has_unresolved_default(), a.default().value()))
        .collect();
    assert_eq!(
        told,
        [
            ("b", true, Some(" &e; ")),
            ("c", false, Some("f f")),
            ("d", false, Some("&e;")),
            ("x", false, None),
        ]
    );
}
