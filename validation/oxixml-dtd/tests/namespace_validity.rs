//! Namespaces in XML 1.0 §7: in a namespace-valid document "no attributes with a declared type of
//! ID, IDREF(S), ENTITY(IES), or NOTATION contain any colons".

use oxixml_dtd::{DocumentValidator, ValidationOptions, ValidityErrorKind};

const DOCUMENT: &str = "<!DOCTYPE r [<!ELEMENT r (r*)>\n\
    <!NOTATION n:g SYSTEM 'g'><!ENTITY e:f SYSTEM 'f' NDATA n:g>\n\
    <!ATTLIST r id ID #IMPLIED ref IDREF #IMPLIED refs IDREFS #IMPLIED\n\
    one ENTITY #IMPLIED many ENTITIES #IMPLIED\n\
    note NOTATION (n:g) 'n:g' token NMTOKENS 'a:b' list (a:b|c) 'a:b' any CDATA 'a:b'>]>\n\
    <r id='i:j' ref='i:j' refs='i:j i:j' one='e:f' many='e:f e:f'/>";

#[test]
fn a_colon_in_a_value_that_names_something_is_no_namespace_validity() {
    let options = ValidationOptions::default().with_namespace_valid(true);
    let report = DocumentValidator::new()
        .with_options(options)
        .validate_str(DOCUMENT)
        .expect("well formed");
    let found: Vec<(&str, &str)> = report
        .errors()
        .iter()
        .map(|error| match error.kind() {
            ValidityErrorKind::ColonInValue {
                element,
                attribute,
                value,
            } if element == "r" => (attribute.as_str(), value.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    // The names of the types §7 lists, the one supplied by default included, and no other value.
    assert_eq!(
        found,
        [
            ("id", "i:j"),
            ("ref", "i:j"),
            ("refs", "i:j i:j"),
            ("one", "e:f"),
            ("many", "e:f e:f"),
            ("note", "n:g"),
        ]
    );
}

#[test]
fn a_document_is_valid_by_xml_with_colons_in_its_names() {
    let report = oxixml_dtd::validate_str(DOCUMENT).expect("well formed");
    assert!(report.is_valid(), "{:?}", report.errors());
    let options = ValidationOptions::default().with_namespace_valid(true);
    let report = DocumentValidator::new()
        .with_options(options)
        .validate_str(&DOCUMENT.replace(':', "-"))
        .expect("well formed");
    assert!(report.is_valid(), "{:?}", report.errors());
}
