//! The text of the external subset and of external entities: its text declaration (XML 1.0
//! §4.3.1), its characters (§2.2), its line ends (§2.11) and, for a document of XML 1.1, the
//! rules of that version, which hold for every entity of the document (XML 1.1 §4.3.4).

use oxixml_dtd::{
    DocumentValidator, DtdErrorKind, DtdParser, Error, MemoryResolver, ValidationReport,
};

fn validate(files: &[(&str, &str)], document: &str) -> Result<ValidationReport, Error> {
    let resolver = files
        .iter()
        .fold(MemoryResolver::new(), |resolver, (name, text)| {
            resolver.with(*name, *text)
        });
    DocumentValidator::new()
        .with_resolver(Box::new(resolver))
        .validate_str(document)
}

fn assert_valid(files: &[(&str, &str)], document: &str) {
    match validate(files, document) {
        Ok(report) => assert!(report.is_valid(), "{document:?}: {:?}", report.errors()),
        Err(error) => panic!("{document:?}: {error}"),
    }
}

/// The kind of the fatal DTD error of `document`, and where it is (1-based), and in what.
fn fatal(files: &[(&str, &str)], document: &str) -> (DtdErrorKind, (u64, u64), Vec<String>) {
    match validate(files, document) {
        Err(Error::Dtd(error)) => {
            let (position, stack) = (error.position(), error.entity_stack().to_vec());
            let place = (position.line + 1, position.column + 1);
            (error.into_kind(), place, stack)
        }
        other => panic!("{document:?}: {other:?}"),
    }
}

const DECLARATIONS: &str = "<!ELEMENT r ANY>";

#[test]
fn a_text_declaration_is_checked_wherever_an_external_entity_is_read() {
    // `TextDecl ::= '<?xml' VersionInfo? EncodingDecl S? '?>'` [77]: the encoding is required,
    // `standalone` belongs to the declaration of a document.
    for declaration in [
        "<?xml version='1.0'?>",
        "<?xml version='1.0' encoding='UTF-8' standalone='yes'?>",
        "<?xml encoding='UTF-8' version='1.0'?>",
        "<?xml version='1.0' encoding='UTF-8'",
        // Of a later version than the document (XML 1.1 §4.3.4).
        "<?xml version='1.1' encoding='UTF-8'?>",
    ] {
        let text = format!("{declaration}{DECLARATIONS}");
        let (kind, place, stack) = fatal(&[("e", text.as_str())], "<!DOCTYPE r SYSTEM 'e'><r/>");
        assert!(
            matches!(kind, DtdErrorKind::InvalidTextDeclaration { .. }),
            "{declaration}: {kind:?}"
        );
        assert_eq!((place, stack), ((1, 1), vec!["[dtd]".to_owned()]));
        let (kind, place, stack) = fatal(
            &[("e", text.as_str())],
            "<!DOCTYPE r [<!ENTITY % e SYSTEM 'e'>%e;]><r/>",
        );
        assert!(
            matches!(kind, DtdErrorKind::InvalidTextDeclaration { .. }),
            "{declaration}: {kind:?}"
        );
        assert_eq!((place, stack), ((1, 1), vec!["e".to_owned()]));
        // A general entity, which `Error::Xml` reports as it does its content.
        let document = format!("<!DOCTYPE r [{DECLARATIONS}<!ENTITY e SYSTEM 'e'>]><r>&e;</r>");
        assert!(matches!(
            validate(&[("e", declaration)], &document),
            Err(Error::Xml(_))
        ));
        assert!(DtdParser::new().parse_external_subset(&text).is_err());
    }
    for declaration in [
        "<?xml encoding='UTF-8'?>",
        "\u{feff}<?xml version=\"1.0\" encoding='x-any' ?>",
        "<?xml-stylesheet href='s'?>",
    ] {
        let text = format!("{declaration}{DECLARATIONS}");
        assert_valid(&[("e", &text)], "<!DOCTYPE r SYSTEM 'e'><r/>");
        assert_valid(
            &[("e", &text)],
            "<!DOCTYPE r [<!ENTITY % e SYSTEM 'e'>%e;]><r/>",
        );
    }
}

#[test]
fn a_position_after_a_text_declaration_counts_the_declaration() {
    let files = [("e", "<?xml encoding='UTF-8'?> <!WHAT>")];
    let (_, place, _) = fatal(&files, "<!DOCTYPE r SYSTEM 'e'><r/>");
    assert_eq!(place, (1, 26));
    let (_, place, _) = fatal(&files, "<!DOCTYPE r [<!ENTITY % e SYSTEM 'e'>%e;]><r/>");
    assert_eq!(place, (1, 26));
}

#[test]
fn a_percent_sign_in_an_entity_value_begins_a_reference() {
    // `EntityValue ::= '"' ([^%&"] | PEReference | Reference)* '"'` [9].
    let (kind, place, _) = fatal(
        &[("e", "<!ENTITY e '100%'>")],
        "<!DOCTYPE r SYSTEM 'e'><r/>",
    );
    assert!(matches!(kind, DtdErrorKind::Unexpected { .. }), "{kind:?}");
    assert_eq!(place, (1, 17));
    assert_valid(
        &[("e", "<!ENTITY e '100&#37;'><!ELEMENT r ANY>")],
        "<!DOCTYPE r SYSTEM 'e'><r>&e;</r>",
    );
    // An attribute value and a system identifier may hold one.
    assert_valid(
        &[(
            "e",
            "<!ELEMENT r ANY><!ATTLIST r a CDATA '100%'><!NOTATION n SYSTEM '%'>",
        )],
        "<!DOCTYPE r SYSTEM 'e'><r/>",
    );
}

#[test]
fn a_character_that_is_no_char_is_refused_in_a_dtd() {
    for (text, character, place) in [
        ("<!-- a\n\u{1} -->", '\u{1}', (2, 1)),
        ("\r\n<!ENTITY e '\u{FFFE}'>", '\u{FFFE}', (2, 13)),
    ] {
        let (kind, found, _) = fatal(&[("e", text)], "<!DOCTYPE r SYSTEM 'e'><r/>");
        assert_eq!(
            (kind, found),
            (DtdErrorKind::InvalidCharacter(character), place)
        );
    }
    // In the internal subset, in the document.
    let (kind, place, stack) = fatal(&[], "\r\n<!DOCTYPE r [\r\n<!-- \u{b} -->]><r/>");
    assert_eq!(
        (kind, place, stack),
        (DtdErrorKind::InvalidCharacter('\u{b}'), (3, 6), vec![])
    );
}

const XML11: &str = "<?xml version='1.1'?>";

#[test]
fn a_document_of_xml_11_refers_to_control_characters() {
    // XML 1.1 §2.2: `Char` holds U+0001 to U+001F, which `RestrictedChar` keeps from being
    // written as themselves.
    let subset = "<!ELEMENT r ANY><!ATTLIST r a CDATA #FIXED '&#1;'><!ENTITY bell '[&#7;]'>";
    let root = "<r a='&#x1;'>&bell;&#31;<r a='&#1;'/></r>";
    let document = format!("<!DOCTYPE r [{subset}]>{root}");
    assert_valid(&[], &format!("{XML11}{document}"));
    assert!(validate(&[], &document).is_err());
    // The same declarations in the external subset.
    let document = format!("<!DOCTYPE r SYSTEM 'e'>{root}");
    assert_valid(&[("e", subset)], &format!("{XML11}{document}"));
    let (kind, place, _) = fatal(&[("e", subset)], &document);
    assert_eq!(kind, DtdErrorKind::InvalidCharRef("1".to_owned()));
    assert_eq!(place.0, 1);
}

#[test]
fn a_document_of_xml_11_writes_no_control_character_as_itself() {
    // U+0080 is a `Char` of XML 1.0, and a `RestrictedChar` of XML 1.1.
    let files = [("d", "<!ELEMENT r ANY><!ENTITY e '\u{80}'>")];
    let document = "<!DOCTYPE r SYSTEM 'd'><r>&e;</r>";
    assert_valid(&files, document);
    let (kind, _, _) = fatal(&files, &format!("{XML11}{document}"));
    assert_eq!(kind, DtdErrorKind::InvalidCharacter('\u{80}'));
    // In an external entity, whether or not that says it is of version 1.0.
    let document = "<!DOCTYPE r [<!ELEMENT r ANY><!ENTITY x SYSTEM 'x'>]><r>&x;</r>";
    for text in ["\u{80}", "<?xml version='1.0' encoding='UTF-8'?>\u{80}"] {
        assert_valid(&[("x", text)], document);
        assert!(matches!(
            validate(&[("x", text)], &format!("{XML11}{document}")),
            Err(Error::Xml(_))
        ));
    }
    // A name an entity holds a control character in is no name in either version.
    let files = [("d", "<!ELEMENT r ANY><!ENTITY e '<r&#1;/>'>")];
    let document = format!("{XML11}<!DOCTYPE r SYSTEM 'd'><r>&e;</r>");
    assert!(matches!(validate(&files, &document), Err(Error::Xml(_))));
}

#[test]
fn nel_and_line_separator_are_line_ends_in_xml_11_only() {
    // XML 1.1 §2.11. In element content a line end is white space, which is allowed there; in
    // XML 1.0 the same characters are character data, which is not.
    let document = "<!DOCTYPE r [<!ELEMENT r (e)><!ELEMENT e EMPTY>]>\
                    <r>\u{85}<e/>\u{2028}</r>";
    assert_valid(&[], &format!("{XML11}{document}"));
    let errors = validate(&[], document).expect("well formed");
    assert_eq!(errors.errors().len(), 2);
    // In an external entity and in the external subset, where they separate tokens too.
    let files = [
        ("x", "\u{85}<e/>\u{2028}"),
        (
            "d",
            "<!ELEMENT\u{2028}r (e)>\u{85}<!ELEMENT e EMPTY><!ENTITY x SYSTEM 'x'>",
        ),
    ];
    let document = "<!DOCTYPE r SYSTEM 'd'><r>&x;</r>";
    assert_valid(&files, &format!("{XML11}{document}"));
    assert!(validate(&files, document).is_err());
}

#[test]
fn a_line_end_in_an_attribute_value_is_one_space() {
    // §2.11 comes before §3.3.3: `CR LF` is one line feed, which becomes one space.
    let document = "<!DOCTYPE r [<!ELEMENT r EMPTY><!ATTLIST r a CDATA #FIXED 'x y'>]>\
                    <r a='x\r\ny'/>";
    assert_valid(&[], document);
    let document = document.replace("\r\n", "\r\u{85}");
    assert_valid(&[], &format!("{XML11}{document}"));
    assert!(!validate(&[], &document).expect("well formed").is_valid());
}

#[test]
fn a_validator_takes_the_version_from_each_document() {
    let mut validator = DocumentValidator::new();
    let document = "<!DOCTYPE r [<!ELEMENT r ANY>]><r>&#1;</r>";
    for _ in 0..2 {
        let report = validator.validate_str(&format!("{XML11}{document}"));
        assert!(matches!(report, Ok(report) if report.is_valid()));
        assert!(validator.validate_str(document).is_err());
        let default = "<!DOCTYPE r [<!ELEMENT r ANY><!ATTLIST r a CDATA '&#1;'>]><r/>";
        assert!(validator.validate_str(default).is_err());
    }
}
