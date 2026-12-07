//! A document that is not well formed is never valid (XML 1.0 §5.1: a validating processor
//! must report every violation of well-formedness), and the error says where the problem is.

use oxixml_dtd::{
    DocumentValidator, DtdErrorKind, Error, MAX_CONTENT_MODEL_DEPTH, MemoryResolver,
    ValidationReport, validate_str,
};

/// The declarations every element and attribute of the documents below satisfies.
const PERMISSIVE: &str = "<!DOCTYPE doc [<!ELEMENT doc ANY><!ELEMENT item ANY>\
                          <!ATTLIST item n CDATA #IMPLIED>]>";

/// The message of the well-formedness error `xml` must produce.
fn not_well_formed(xml: &str) -> String {
    match validate_str(xml) {
        Err(Error::Xml(message)) => message,
        other => panic!("{xml:?} must not be well formed, got {other:?}"),
    }
}

/// The report for `xml`, which must be well formed.
fn validate(validator: &mut DocumentValidator, xml: &str) -> ValidationReport {
    match validator.validate_str(xml) {
        Ok(report) => report,
        Err(error) => panic!("{xml:?} is well formed, got {error}"),
    }
}

#[test]
fn a_document_that_is_not_well_formed_is_never_called_valid() {
    for body in [
        "<doc><item n=\"a<b\">1</item></doc>",
        "<doc><item>\u{1}</item></doc>",
        "<doc><item>1</item></doc>\ntrailing\n",
        "<doc/><doc/>",
        "<doc><item>",
        "<doc><!-- a -- b --></doc>",
        "<doc>x]]>y</doc>",
        "<doc><?xml version='1.0'?></doc>",
        "<doc>&#1;</doc>",
        "<doc>&undeclared;</doc>",
        "<doc/><!DOCTYPE doc>",
        "<![CDATA[x]]><doc/>",
    ] {
        not_well_formed(&format!("{PERMISSIVE}{body}"));
    }
    for xml in [
        "",
        "\n",
        "junk<doc/>",
        "\u{feff}\u{feff}<?xml version=\"1.0\"?><doc/>",
        "<?xml version='1.0'?><!-- a -- b --><doc/>",
        "<?xml version='2.0' standalone='maybe'?><doc/>",
        "<!doctype doc [<!ELEMENT doc ANY>]><doc/>",
        "<doc>&undeclared;</doc>",
    ] {
        not_well_formed(xml);
    }
    // The same documents, well formed, are valid.
    let report = validate(
        &mut DocumentValidator::new(),
        &format!("{PERMISSIVE}<doc><item n=\"a&lt;b\">1</item><!-- a - b --></doc>\n"),
    );
    assert!(report.is_valid(), "{:?}", report.errors());
}

#[test]
fn the_error_is_located_where_the_construct_starts() {
    for (xml, at) in [
        // Lines are counted as `oxixml lint` counts them, whichever line break is used, ...
        (
            "<!DOCTYPE doc [<!ELEMENT doc ANY>]>\n<doc>\n  <b x='1<'/>\n</doc>",
            "(at line 3, column 3)",
        ),
        (
            "<!DOCTYPE doc [<!ELEMENT doc ANY>]>\r\n<doc>\r\n  <b>\u{1}</b>\r\n</doc>",
            "(at line 3, column 6)",
        ),
        // ... in the prolog as in the document element, ...
        (
            "<?xml version='1.0'?>\n<!-- a -- b -->\n<doc/>",
            "(at line 2, column 1)",
        ),
        ("<doc/>\ntrailing", "(at line 1, column 7)"),
        ("<doc><b>", "(at line 1, column 9)"),
        // ... and a byte order mark is no character of the first line.
        ("\u{feff}<doc>\u{1}</doc>", "(at line 1, column 6)"),
        ("\u{feff}\u{feff}<doc/>", "(at line 1, column 1)"),
    ] {
        let message = not_well_formed(xml);
        assert!(message.ends_with(at), "{xml:?}: {message}");
    }
}

#[test]
fn replacement_text_is_content_not_a_document() {
    // Character data around several elements is fine in the replacement text of an entity ...
    let mut validator = DocumentValidator::new();
    let report = validate(
        &mut validator,
        &format!(
            "{}<!ENTITY e 'text<item/>more<item n=\"1\"/>'>]><doc>&e;</doc>",
            PERMISSIVE.trim_end_matches("]>")
        ),
    );
    assert!(report.is_valid(), "{:?}", report.errors());
    // ... but every element it opens must close in it, and the rest of what a document
    // may not hold, it may not hold either.
    for value in [
        "<item>",
        "<item n='1' n='2'/>",
        "<item n='&#60;'/>",
        "x]]>y",
        "<!-- a -- b -->",
        "<!DOCTYPE item>",
        "&#38;#1;",
    ] {
        let message = not_well_formed(&format!(
            "{}<!ENTITY e \"{value}\">]>\n<doc>&e;</doc>",
            PERMISSIVE.trim_end_matches("]>")
        ));
        assert!(
            message.contains("replacement text of the entity `e`"),
            "{value:?}: {message}"
        );
        assert!(
            message.ends_with("(at line 2, column 6)"),
            "{value:?}: {message}"
        );
    }
}

#[test]
fn replacement_text_is_checked_wherever_the_entity_is_declared() {
    let resolver = || {
        MemoryResolver::new()
            .with(
                "doc.dtd",
                concat!(
                    "<!ELEMENT doc ANY><!ELEMENT item ANY><!ATTLIST item n CDATA #IMPLIED>",
                    "<!ENTITY fine 'text<item/>more'>",
                    "<!ENTITY open '<item>'>",
                    "<!ENTITY close '</item>'>",
                    "<!ENTITY less-than \"<item n='&#60;'/>\">",
                    "<!ENTITY external SYSTEM 'external.ent'>",
                    "<!ENTITY declared SYSTEM 'declared.ent'>",
                    "<!ENTITY unclosed SYSTEM 'unclosed.ent'>",
                    "<!ENTITY control SYSTEM 'control.ent'>",
                    "<!ENTITY no-encoding SYSTEM 'no-encoding.ent'>",
                    "<!ENTITY standalone SYSTEM 'standalone.ent'>",
                    "<!ENTITY late SYSTEM 'late.ent'>",
                ),
            )
            .with("external.ent", "text<item/>")
            .with(
                "declared.ent",
                "<?xml version='1.0' encoding='UTF-8'?><item/>",
            )
            .with("unclosed.ent", "<item>")
            .with("control.ent", "x\u{1}y")
            .with("no-encoding.ent", "<?xml version='1.0'?><item/>")
            .with(
                "standalone.ent",
                "<?xml version='1.0' encoding='UTF-8' standalone='yes'?><item/>",
            )
            .with("late.ent", "<item/><?xml version='1.0' encoding='UTF-8'?>")
    };
    let run = |reference: &str| {
        DocumentValidator::new()
            .with_resolver(Box::new(resolver()))
            .validate_str(&format!(
                "<!DOCTYPE doc SYSTEM 'doc.dtd'>\n<doc>{reference}</doc>"
            ))
    };
    // Declared in the external subset, or external: fine when it is content.
    for reference in ["&fine;", "&external;", "&declared;", "<item>&fine;</item>"] {
        match run(reference) {
            Ok(report) => assert!(report.is_valid(), "{reference}: {:?}", report.errors()),
            Err(error) => panic!("{reference}: {error}"),
        }
    }
    // ... and not when it is not.
    for (reference, entity) in [
        ("&open;", "open"),
        ("<item>&close;</item>", "close"),
        ("&less-than;", "less-than"),
        ("&unclosed;", "unclosed"),
        ("&control;", "control"),
        ("&no-encoding;", "no-encoding"),
        ("&standalone;", "standalone"),
        ("&late;", "late"),
    ] {
        match run(reference) {
            Err(Error::Xml(message)) => assert!(
                message.contains(&format!("replacement text of the entity `{entity}`"))
                    && message.contains("(at line 2, column "),
                "{reference}: {message}"
            ),
            other => panic!("{reference} must not be well formed, got {other:?}"),
        }
    }
}

#[test]
fn a_fatal_error_the_validator_reports_itself_keeps_its_kind() {
    // An entity referring to itself breaks well-formedness, and the reader's checks meet the
    // reference first; the validator's own error, which says which constraint failed, wins.
    let recursive = "<!DOCTYPE a [<!ELEMENT a ANY><!ENTITY e '&e;'>]><a>&e;</a>";
    match validate_str(recursive) {
        Err(Error::Dtd(error)) => assert!(
            matches!(error.kind(), DtdErrorKind::RecursiveEntity { .. }),
            "{error}"
        ),
        other => panic!("expected a DTD error, got {other:?}"),
    }
    // Where the validator has nothing to say, the reader's error is the one reported.
    let message = not_well_formed("<!DOCTYPE a [<!ELEMENT a ANY><!ENTITY e '<b>'>]><a>&e;</a>");
    assert!(
        message.contains("replacement text of the entity `e`"),
        "{message}"
    );
}

#[test]
fn the_document_type_declaration_reaches_the_dtd_parser_first() {
    // Up to the declaration, the prolog is checked as it is read ...
    let message = not_well_formed("<!-- a -- b -->\n<!DOCTYPE doc [<!ELEMENT doc ANY>]><doc/>");
    assert!(message.ends_with("(at line 1, column 1)"), "{message}");
    // ... but the declaration itself goes to the DTD parser before any check that recurses
    // through its content models, so that a hostile one stays a clean error.
    let depth = MAX_CONTENT_MODEL_DEPTH * 400;
    let hostile = format!(
        "<!DOCTYPE doc [<!ELEMENT doc {}a{}>]><doc/>",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    match validate_str(&hostile) {
        Err(Error::Dtd(error)) => assert!(
            matches!(error.kind(), DtdErrorKind::ContentModelDepth(_)),
            "{error}"
        ),
        other => panic!("expected a DTD error, got {other:?}"),
    }
}

#[test]
fn names_are_those_of_xml_1_0_without_namespaces() {
    // Validity against a DTD is defined for XML 1.0, where a colon is a name character like
    // any other: the constraints of Namespaces in XML are not well-formedness constraints here.
    let mut validator = DocumentValidator::new();
    for xml in [
        "<!DOCTYPE a:b:c [<!ELEMENT a:b:c EMPTY>]><a:b:c/>",
        "<!DOCTYPE p:a [<!ELEMENT p:a EMPTY><!ATTLIST p:a q:x CDATA #IMPLIED>]><p:a q:x='1'/>",
        "<!DOCTYPE doc [<!ELEMENT doc EMPTY><!ATTLIST doc : CDATA #IMPLIED>]><doc :='v1'/>",
    ] {
        let report = validate(&mut validator, xml);
        assert!(report.is_valid(), "{xml}: {:?}", report.errors());
    }
    // A name that is not a `Name` at all is another matter.
    not_well_formed("<!DOCTYPE doc [<!ELEMENT doc ANY>]><doc><b 1x='1'/></doc>");
}

#[test]
fn a_validator_is_reusable_after_a_document_that_is_not_well_formed() {
    let mut validator = DocumentValidator::new();
    assert!(matches!(
        validator.validate_str(&format!("{PERMISSIVE}<doc>\u{1}</doc>")),
        Err(Error::Xml(_))
    ));
    let report = validate(&mut validator, &format!("{PERMISSIVE}<doc><item/></doc>"));
    assert!(report.is_valid(), "{:?}", report.errors());
}
