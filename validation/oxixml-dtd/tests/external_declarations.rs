//! What the reader of the document never sees, the external subset and the entities declared in
//! it, is held to the same grammar and the same constraints as the document.

use oxixml_dtd::{
    DocumentValidator, DtdErrorKind, DtdParser, Error, MemoryResolver, ValidityErrorKind,
};

/// Validates `document` with `subset` as `e.dtd`: the kinds of its validity errors.
fn validate(subset: &str, document: &str) -> Result<Vec<ValidityErrorKind>, Error> {
    DocumentValidator::new()
        .with_resolver(Box::new(
            MemoryResolver::new()
                .with("e.dtd", subset)
                .with("x.ent", "text"),
        ))
        .validate_str(document)
        .map(|report| {
            let errors = report.errors().iter();
            errors.map(|error| error.kind().clone()).collect()
        })
}

const DOCUMENT: &str = "<!DOCTYPE r SYSTEM 'e.dtd'><r/>";

/// The kind of the fatal error `subset` is refused with.
fn refused(subset: &str) -> DtdErrorKind {
    let subset = format!("<!ELEMENT r ANY>{subset}");
    match validate(&subset, DOCUMENT) {
        Err(Error::Dtd(error)) => error.into_kind(),
        other => panic!("{subset}: {other:?}"),
    }
}

fn not_declared(name: &str) -> ValidityErrorKind {
    ValidityErrorKind::EntityNotDeclared {
        name: name.to_owned(),
    }
}

#[test]
fn a_default_value_refers_to_entities_declared_before_it() {
    // XML 1.0 §4.1, VC: Entity Declared.
    for (subset, expected) in [
        ("<!ATTLIST r a CDATA '&none;'>", vec![not_declared("none")]),
        (
            "<!ATTLIST r a CDATA '&late;'><!ENTITY late 'x'>",
            vec![not_declared("late")],
        ),
        (
            "<!ENTITY e '[&none;]'><!ATTLIST r a CDATA '&e;'>",
            vec![not_declared("none")],
        ),
        ("<!ENTITY e 'x'><!ATTLIST r a CDATA '&e;&lt;&#65;'>", vec![]),
    ] {
        let subset = format!("<!ELEMENT r ANY>{subset}");
        assert_eq!(validate(&subset, DOCUMENT), Ok(expected), "{subset}");
    }
    // The same is WFC: Entity Declared when the document is standalone.
    let standalone = format!("<?xml version='1.0' standalone='yes'?>{DOCUMENT}");
    match validate("<!ELEMENT r ANY><!ATTLIST r a CDATA '&none;'>", &standalone) {
        Err(Error::Dtd(error)) => assert_eq!(
            error.kind(),
            &DtdErrorKind::UndeclaredGeneralEntity("none".to_owned())
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_default_value_refers_to_no_external_entity() {
    // §3.1, WFC: No External Entity References, directly or indirectly.
    for subset in [
        "<!ENTITY x SYSTEM 'x.ent'><!ATTLIST r a CDATA '&x;'>",
        "<!ENTITY x SYSTEM 'x.ent'><!ENTITY e '&x;'><!ATTLIST r a CDATA '&e;'>",
    ] {
        assert!(
            matches!(refused(subset), DtdErrorKind::ExternalEntityDenied { ref system_id } if system_id == "x.ent"),
            "{subset}"
        );
    }
}

#[test]
fn an_ampersand_begins_a_reference() {
    let no_reference = DtdErrorKind::Unexpected {
        expected: "an entity or character reference".to_owned(),
        found: "`&`".to_owned(),
    };
    for subset in [
        "<!ATTLIST r a CDATA 'a & b'>",
        "<!ATTLIST r a CDATA 'a & b; c'>",
        "<!ATTLIST r a CDATA '&;'>",
        // "AT&T", whose `&T;` is recognized as a reference if a `;` follows, and none otherwise.
        "<!ENTITY e 'AT&#38;T'><!ATTLIST r a CDATA '&e;'>",
    ] {
        assert_eq!(refused(subset), no_reference, "{subset}");
    }
    for (subset, reference) in [
        ("<!ATTLIST r a CDATA '&#x;'>", "x"),
        ("<!ATTLIST r a CDATA '&#0;'>", "0"),
        // `CharRef ::= '&#' [0-9]+ ';' | '&#x' [0-9a-fA-F]+ ';'` [66].
        ("<!ATTLIST r a CDATA '&#X41;'>", "X41"),
        ("<!ENTITY e '&#X41;'>", "X41"),
    ] {
        let expected = DtdErrorKind::InvalidCharRef(reference.to_owned());
        assert_eq!(refused(subset), expected, "{subset}");
    }
}

#[test]
fn an_attribute_value_refers_to_no_ill_formed_entity() {
    let subset = "<!ELEMENT r ANY><!ATTLIST r a CDATA #IMPLIED><!ENTITY e 'AT&#38;T'>";
    let document = "<!DOCTYPE r SYSTEM 'e.dtd'><r a='&e;'/>";
    assert!(matches!(
        validate(subset, document),
        Err(Error::Dtd(error)) if matches!(error.kind(), DtdErrorKind::Unexpected { .. })
    ));
    let subset = subset.replace("&#38;", "&#38;#38;");
    assert_eq!(validate(&subset, document), Ok(vec![]));
}

#[test]
fn the_separators_the_grammar_asks_for_are_required() {
    let space = |found: &str| DtdErrorKind::Unexpected {
        expected: "white space".to_owned(),
        found: format!("`{found}`"),
    };
    for (subset, found) in [
        // `AttDef ::= S Name S AttType S DefaultDecl` [53].
        ("<!ATTLIST r a CDATA 'x'b CDATA #IMPLIED>", "b"),
        // `NDataDecl ::= S 'NDATA' S Name` [76].
        ("<!NOTATION n SYSTEM 'n'><!ENTITY u SYSTEM 'u'NDATA n>", "N"),
        // `ExternalID ::= … | 'PUBLIC' S PubidLiteral S SystemLiteral` [75].
        ("<!NOTATION n PUBLIC 'p''s'>", "'"),
    ] {
        assert_eq!(refused(subset), space(found), "{subset}");
    }
    let subset = "<!ELEMENT r ANY><!ENTITY % d 'b CDATA #IMPLIED'>\
                  <!NOTATION n PUBLIC 'p'><!NOTATION m PUBLIC 'p' 's'>\
                  <!ENTITY u SYSTEM 'u' NDATA n>\
                  <!ATTLIST r a CDATA 'x'%d;>";
    assert_eq!(validate(subset, DOCUMENT), Ok(vec![]));
}

#[test]
fn comments_and_processing_instructions_match_their_productions() {
    for subset in [
        // `Comment ::= '<!--' ((Char - '-') | ('-' (Char - '-')))* '-->'` [15].
        "<!-- a --->",
        // `PI ::= '<?' PITarget (S (Char* - (Char* '?>' Char*)))? '?>'` [16], with
        // `PITarget ::= Name - (('X' | 'x') ('M' | 'm') ('L' | 'l'))` [17].
        "<?target,data?>",
        "<?xml?>",
        "<?XML ?>",
    ] {
        let kind = refused(subset);
        assert!(
            matches!(kind, DtdErrorKind::Unexpected { .. }),
            "{subset}: {kind:?}"
        );
    }
    let subset = "<!ELEMENT r ANY><!-- - --><?t?><?t ?><?t a?b?><?xml-x a?>";
    assert_eq!(validate(subset, DOCUMENT), Ok(vec![]));
}

#[test]
fn an_undeclared_parameter_entity_between_declarations_is_a_validity_error() {
    // XML 1.0 §4.1: with a reference to a parameter entity in the internal subset, only a
    // document that is `standalone="yes"` breaks a well-formedness constraint.
    let document = "<!DOCTYPE r [<!ELEMENT r (e)>\n %none;<!ELEMENT e EMPTY>]><r><e/></r>";
    let missing = ValidityErrorKind::ParameterEntityNotDeclared {
        name: "none".to_owned(),
    };
    let report = oxixml_dtd::validate_str(document).expect("well formed");
    let errors: Vec<_> = report
        .errors()
        .iter()
        .map(|error| {
            (
                error.kind().clone(),
                error.position().line,
                error.position().column,
            )
        })
        .collect();
    assert_eq!(errors, [(missing.clone(), 1, 1)]);
    // Through a parameter entity that is declared, and in a subset on its own.
    let indirect = document.replace("%none;", "<!ENTITY % p '&#37;none;<!ENTITY g \"x\">'>%p;");
    assert_eq!(validate("", &indirect), Ok(vec![missing.clone()]));
    let dtd = DtdParser::new()
        .parse_internal_subset("%none;<!ELEMENT r ANY>")
        .expect("read");
    assert!(dtd.element("r").is_some());
    assert_eq!(dtd.declaration_errors()[0].kind(), &missing);

    let standalone = format!("<?xml version='1.0' standalone='yes'?>{document}");
    assert!(matches!(
        validate("", &standalone),
        Err(Error::Dtd(error)) if matches!(
            error.kind(),
            DtdErrorKind::UndeclaredParameterEntity(name) if name == "none"
        )
    ));
}
