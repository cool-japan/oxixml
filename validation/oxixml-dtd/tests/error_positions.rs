//! Every error of a validated document says where in the document it is, as 1-based
//! `line:column` pairs here.

use oxixml_dtd::{
    DocumentValidator, DtdErrorKind, DtdParser, Error, MemoryResolver, ValidityError,
    ValidityErrorKind,
};

fn validator(files: &[(&str, &str)]) -> DocumentValidator {
    let resolver = files
        .iter()
        .fold(MemoryResolver::new(), |resolver, (name, text)| {
            resolver.with(*name, *text)
        });
    DocumentValidator::new().with_resolver(Box::new(resolver))
}

/// Where the validity errors of `document` are, in the order reported, with the offsets.
fn places(files: &[(&str, &str)], document: &str) -> Vec<(u64, u64)> {
    let report = validator(files)
        .validate_str(document)
        .unwrap_or_else(|error| panic!("{error}"));
    for error in report.errors() {
        // The byte offset says the same as the line and the column.
        let position = error.position();
        let before = document
            .get(..usize::try_from(position.offset).expect("a small document"))
            .expect("on a character boundary")
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let line_start = before.rfind('\n').map_or(0, |index| index + 1);
        assert_eq!(position.line, before.matches('\n').count() as u64);
        let column = before[line_start..].trim_start_matches('\u{feff}').chars();
        assert_eq!(position.column, column.count() as u64);
    }
    report.errors().iter().map(one_based).collect()
}

fn one_based(error: &ValidityError) -> (u64, u64) {
    (error.position().line + 1, error.position().column + 1)
}

#[test]
fn a_violation_in_the_document_is_located_at_its_markup() {
    let document = "<!DOCTYPE r [\n<!ELEMENT r (a)*>\n<!ELEMENT a EMPTY>\n]>\n\
                    <r>\n  <a/>é<a>x</a>\n  <a b='1'/>\n  <a><!-- --></a>\n</r>";
    // `é` in element content, `x` in an EMPTY element, an undeclared attribute, a comment in an
    // EMPTY element.
    assert_eq!(places(&[], document), [(6, 7), (6, 11), (7, 3), (8, 6)]);
}

#[test]
fn line_ends_and_a_byte_order_mark_do_not_move_a_position() {
    for (mark, line_end) in [("", "\n"), ("", "\r\n"), ("", "\r"), ("\u{feff}", "\r\n")] {
        let document = [
            "<!DOCTYPE r [",
            "<!ELEMENT r EMPTY>",
            " <!ELEMENT r ANY>",
            "]><r>",
            "x</r>",
        ]
        .join(line_end);
        assert_eq!(
            places(&[], &format!("{mark}{document}")),
            [(3, 2), (4, 6)],
            "{mark:?} {line_end:?}"
        );
    }
}

#[test]
fn a_violation_in_an_entity_is_located_at_the_reference_in_the_document() {
    let document = "<!DOCTYPE r [<!ELEMENT r (a)*><!ELEMENT a EMPTY>\n\
                    <!ENTITY outer '\n\n<a/>&inner;'><!ENTITY inner '\n<b/>'>]>\n<r>\n &outer;</r>";
    // `b` is neither declared nor in the content model of `r`.
    assert_eq!(places(&[], document), [(7, 2), (7, 2)]);
}

#[test]
fn a_dangling_idref_is_located_where_it_is_written() {
    let document = "<!DOCTYPE r [<!ELEMENT r (r*)><!ATTLIST r i ID #IMPLIED f IDREF #IMPLIED>]>\n\
                    <r>\n<r f='no'/>\n<r i='a' f='a'/>\n</r>";
    assert_eq!(places(&[], document), [(3, 1)]);
}

#[test]
fn a_violation_in_a_declaration_is_located_at_the_declaration() {
    let document = "<!DOCTYPE r SYSTEM 'e.dtd' [\n\
                    <!ELEMENT r (#PCDATA|r|r)*>\n\
                    <!ATTLIST r\n i ID 'x'\n j ID #IMPLIED>\n\
                    <!ENTITY u SYSTEM 'u' NDATA none>\n\
                    <!ENTITY % late '<!ELEMENT r ANY>'>\n\
                    \n  %late;\n]><r/>";
    let external = "<!ELEMENT x EMPTY>\n\n<!ELEMENT x ANY>";
    assert_eq!(
        places(&[("e.dtd", external)], document),
        [
            // The duplicate type, the duplicate declaration a parameter entity makes, at its
            // reference, and the one of the external subset, at the document type declaration.
            (2, 1),
            (9, 3),
            (1, 11),
            // The default of an ID, the second ID, the undeclared notation.
            (4, 2),
            (5, 2),
            (6, 1),
        ]
    );
}

#[test]
fn the_parser_locates_violations_in_the_text_it_reads() {
    let external = "<!ELEMENT x EMPTY>\n <!ELEMENT x ANY>\n<!ATTLIST x\n  a NMTOKEN '?'>";
    let dtd = DtdParser::new()
        .parse_external_subset(external)
        .expect("a DTD");
    let found: Vec<_> = dtd.declaration_errors().iter().map(one_based).collect();
    assert_eq!(found, [(2, 2), (4, 3)]);
    assert!(matches!(
        dtd.declaration_errors()[1].kind(),
        ValidityErrorKind::DefaultValueInvalid { .. }
    ));
}

/// The fatal DTD error of `document`: where it is, and the entities around it.
fn fatal(files: &[(&str, &str)], document: &str) -> (u64, u64, Vec<String>) {
    match validator(files).validate_str(document) {
        Err(Error::Dtd(error)) => (
            error.position().line + 1,
            error.position().column + 1,
            error.entity_stack().to_vec(),
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_fatal_error_is_located_too() {
    // In the internal subset.
    assert_eq!(
        fatal(
            &[],
            "\n<!DOCTYPE r [\r\n<!ELEMENT r EMPTY>\r\n <!WHAT>]><r/>"
        ),
        (4, 2, vec![])
    );
    // In the external subset, and a parameter entity of it, in the text that holds it.
    assert_eq!(
        fatal(
            &[("e.dtd", "<!ELEMENT r EMPTY>\n<!WHAT>")],
            "\n\n<!DOCTYPE r SYSTEM 'e.dtd'><r/>"
        ),
        (2, 1, vec!["[dtd]".to_owned()])
    );
    assert_eq!(
        fatal(
            &[("e.dtd", "<!ENTITY % p '\n<!WHAT>'>%p;")],
            "<!DOCTYPE r SYSTEM 'e.dtd'><r/>"
        ),
        (2, 1, vec!["[dtd]".to_owned(), "p".to_owned()])
    );
    // An external subset that cannot be read, at the declaration that names it.
    assert_eq!(
        fatal(&[], "\n<!DOCTYPE r SYSTEM 'e.dtd'><r/>"),
        (2, 11, vec![])
    );
    // A default value.
    assert_eq!(
        fatal(
            &[],
            "<!DOCTYPE r [<!ELEMENT r EMPTY>\n<!ENTITY l '<'>\n<!ATTLIST r\n a CDATA '&l;'>]><r/>"
        ),
        (4, 2, vec![])
    );
}

#[test]
fn a_fatal_error_in_content_is_located_at_the_markup_that_leads_to_it() {
    let subset = "<!DOCTYPE r [<!ELEMENT r ANY><!ATTLIST r a CDATA #IMPLIED>\n\
                  <!ENTITY x SYSTEM 'none'><!ENTITY i 'text\n\n&x;'><!ENTITY l '<'>\n\
                  <!NOTATION n SYSTEM 'n'><!ENTITY u SYSTEM 'u' NDATA n>]>\n";
    for (root, place) in [
        ("<r>\n<r/>&x;</r>", (7, 5)),
        ("<r>\n<r/>&i;</r>", (7, 5)),
        ("<r>\n&u;</r>", (7, 1)),
        ("<r>\n\n <r a='&l;'/></r>", (8, 2)),
    ] {
        let (line, column, stack) = fatal(&[], &format!("{subset}{root}"));
        assert_eq!((line, column), place, "{root}");
        assert_eq!(stack, Vec::<String>::new());
    }
}

#[test]
fn many_errors_are_located_in_one_reading() {
    // 100,000 violations in a megabyte: a reading of the text for each would take hours.
    let count = 100_000;
    let document = format!(
        "<!DOCTYPE r [<!ELEMENT r (r)*>]><r>{}</r>",
        "\n<r>x</r>".repeat(count)
    );
    let report = DocumentValidator::new()
        .validate_str(&document)
        .expect("well formed");
    assert_eq!(report.errors().len(), count);
    assert_eq!(
        report.errors().last().map(one_based),
        Some((count as u64 + 1, 4))
    );
}

#[test]
fn the_message_of_an_error_tells_where_it_is() {
    let error = validator(&[("e.dtd", "\n%none;")])
        .validate_str("<!DOCTYPE r SYSTEM 'e.dtd'><r/>")
        .expect_err("an undeclared parameter entity");
    assert!(matches!(&error, Error::Dtd(error)
            if matches!(error.kind(), DtdErrorKind::UndeclaredParameterEntity(_))));
    assert_eq!(
        error.to_string(),
        "parameter entity `%none;` is not declared (at line 2, column 7 of entity `[dtd]`)"
    );
}
