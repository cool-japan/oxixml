//! Unit tests for the optional well-formedness checks.

use crate::errors::{Error, WellFormedError};
use crate::events::Event;
use crate::reader::Reader;

/// Parses `xml` with all checks enabled and returns the first error, if any.
fn parse(xml: &str) -> Result<(), Error> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().enable_all_checks(true);
    loop {
        match reader.read_event()? {
            Event::Eof => return Ok(()),
            _ => continue,
        }
    }
}

/// Asserts that `xml` is rejected and returns the reported error.
fn reject(xml: &str) -> Error {
    match parse(xml) {
        Ok(()) => panic!("`{xml}` was accepted but is not well-formed"),
        Err(error) => error,
    }
}

#[test]
fn accepts_well_formed_documents() -> Result<(), Error> {
    parse("<doc/>")?;
    parse("<?xml version='1.0' encoding='UTF-8' standalone='yes'?>\n<doc>text</doc>\n")?;
    parse("<!-- lead --><?pi data?><doc><a/><![CDATA[<not markup>]]></doc><!-- trail -->")?;
    parse("<!DOCTYPE doc [<!ELEMENT doc (#PCDATA)><!ENTITY e 'text'>]><doc>&e;&amp;</doc>")?;
    parse("<doc a='&#65;&amp;' b=\"v\"/>")?;
    Ok(())
}

#[test]
fn rejects_structural_problems() {
    assert!(matches!(
        reject(""),
        Error::NotWellFormed(WellFormedError::MissingRootElement)
    ));
    assert!(matches!(
        reject("<a/><b/>"),
        Error::NotWellFormed(WellFormedError::MultipleRootElements)
    ));
    assert!(matches!(
        reject("<a/>trailing"),
        Error::NotWellFormed(WellFormedError::ContentOutsideRoot)
    ));
    assert!(matches!(
        reject("<a/><![CDATA[x]]>"),
        Error::NotWellFormed(WellFormedError::ContentOutsideRoot)
    ));
    assert!(matches!(
        reject(" <?xml version='1.0'?><a/>"),
        Error::NotWellFormed(WellFormedError::MisplacedXmlDeclaration)
    ));
    assert!(matches!(
        reject("<a><!DOCTYPE doc></a>"),
        Error::NotWellFormed(WellFormedError::MisplacedDoctype)
    ));
}

#[test]
fn rejects_names_and_characters() {
    assert!(matches!(
        reject("<0a/>"),
        Error::NotWellFormed(WellFormedError::InvalidName(_))
    ));
    assert!(matches!(
        reject("<doc>\u{c}</doc>"),
        Error::NotWellFormed(WellFormedError::InvalidCharacter('\u{c}'))
    ));
    assert!(matches!(
        reject("<doc>]]></doc>"),
        Error::NotWellFormed(WellFormedError::CDataEndInContent)
    ));
    assert!(matches!(
        reject("<doc><?xml-stylesheet?><?XML?></doc>"),
        Error::NotWellFormed(WellFormedError::ReservedPiTarget(_))
    ));
}

#[test]
fn rejects_attribute_problems() {
    assert!(matches!(
        reject("<doc a='<'/>"),
        Error::NotWellFormed(WellFormedError::LessThanInAttributeValue(_))
    ));
    assert!(matches!(
        reject("<doc a='&#123:'/>"),
        Error::NotWellFormed(WellFormedError::InvalidReference(_))
    ));
    assert!(matches!(
        reject("<doc x='1' x='2'/>"),
        Error::NotWellFormed(WellFormedError::DuplicateAttribute(_))
    ));
    assert!(matches!(
        reject("<doc a='1'b='2'/>"),
        Error::NotWellFormed(WellFormedError::MalformedTag(_))
    ));
}

#[test]
fn rejects_entity_problems() {
    assert!(matches!(
        reject("<doc>&foo;</doc>"),
        Error::NotWellFormed(WellFormedError::UndeclaredEntity(_))
    ));
    assert!(matches!(
        reject("<!DOCTYPE doc [<!ENTITY e1 '&e2;'><!ENTITY e2 '&e1;'>]><doc>&e1;</doc>"),
        Error::NotWellFormed(WellFormedError::IllFormedEntity { .. })
    ));
    assert!(matches!(
        reject("<!DOCTYPE doc [<!ENTITY e SYSTEM 'x' NDATA n>]><doc>&e;</doc>"),
        Error::NotWellFormed(WellFormedError::UnparsedEntityReference(_))
    ));
    assert!(matches!(
        reject("<!DOCTYPE doc [<!ENTITY e '&#60;foo>'>]><doc>&e;</doc>"),
        Error::NotWellFormed(WellFormedError::IllFormedEntity { .. })
    ));
}

#[test]
fn default_configuration_stays_permissive() -> Result<(), Error> {
    // Everything above is accepted by the `quick-xml`-compatible default path.
    for xml in [
        "<a/><b/>",
        "<0a/>",
        "<doc>&foo;</doc>",
        "<doc a='<'/>",
        "trailing text",
    ] {
        let mut reader = Reader::from_str(xml);
        loop {
            if matches!(reader.read_event()?, Event::Eof) {
                break;
            }
        }
    }
    Ok(())
}

/// Parses `xml` with all checks enabled through the namespace-aware reader.
fn parse_ns(xml: &str) -> Result<(), Error> {
    let mut reader = crate::reader::NsReader::from_str(xml);
    reader.config_mut().enable_all_checks(true);
    loop {
        match reader.read_event()? {
            Event::Eof => return Ok(()),
            _ => continue,
        }
    }
}

/// Every code point of the XML 1.1 `RestrictedChar` production.
const RESTRICTED_CHARS: [char; 10] = [
    '\u{1}', '\u{8}', '\u{B}', '\u{C}', '\u{E}', '\u{1F}', '\u{7F}', '\u{84}', '\u{86}', '\u{9F}',
];

/// XML 1.1 section 2.1 subtracts `RestrictedChar` from the `document`
/// production: those characters are a fatal error when they appear literally.
///
/// Covers the W3C cases `ibm-1-1-not-wf-P02-ibm02n01`..`n63` and
/// `eduni/xml-1.1/rmt-011`, `rmt-013`, `rmt-039` and `rmt-041`.
#[test]
fn rejects_literal_xml11_restricted_characters() {
    for ch in RESTRICTED_CHARS {
        for xml in [
            format!("<?xml version='1.1'?><root>{ch}</root>"),
            format!("<?xml version='1.1'?><root a='{ch}'/>"),
            format!("<?xml version='1.1'?><root><![CDATA[{ch}]]></root>"),
            format!("<?xml version='1.1'?><!-- {ch} --><root/>"),
            format!("<?xml version='1.1'?><!DOCTYPE root [<!ELEMENT root{ch} EMPTY>]><root/>"),
        ] {
            assert!(
                matches!(
                    reject(&xml),
                    Error::NotWellFormed(
                        WellFormedError::InvalidCharacter(_) | WellFormedError::InvalidDoctype(_)
                    )
                ),
                "U+{:04X} was accepted in `{}`",
                ch as u32,
                xml.escape_debug(),
            );
        }
    }
}

/// A `RestrictedChar` remains legal when it is written as a character
/// reference, and the characters that are *not* restricted stay legal too.
#[test]
fn accepts_referenced_xml11_restricted_characters() -> Result<(), Error> {
    for ch in RESTRICTED_CHARS {
        parse(&format!(
            "<?xml version='1.1'?><root>&#{};</root>",
            ch as u32
        ))?;
        parse(&format!(
            "<?xml version='1.1'?><!DOCTYPE root [<!ENTITY e '&#{};'>]><root>&e;</root>",
            ch as u32
        ))?;
    }
    // `#x85` and `#x2028` are line endings in XML 1.1, not restricted characters.
    parse("<?xml version='1.1'?><root>\u{85}\u{2028}</root>")?;
    Ok(())
}

/// The restriction applies only to XML 1.1: in XML 1.0 the very same code
/// points are either plain characters (`#x85`) or already outside `Char`.
#[test]
fn xml10_character_rules_are_unchanged() -> Result<(), Error> {
    parse("<?xml version='1.0'?><root>\u{85}</root>")?;
    assert!(matches!(
        reject("<?xml version='1.0'?><root>\u{1}</root>"),
        Error::NotWellFormed(WellFormedError::InvalidCharacter('\u{1}'))
    ));
    Ok(())
}

/// Namespaces in XML 1.1 section 6.1 allows `xmlns:p=""` to undeclare a prefix,
/// which Namespaces in XML 1.0 forbids.
///
/// Covers the W3C cases `eduni/namespaces/1.1/rmt-ns11-003` and `-004`.
#[test]
fn xml11_allows_prefix_undeclaration() -> Result<(), Error> {
    parse_ns("<?xml version='1.1'?><foo xmlns:a='http://example.org/ns'><bar xmlns:a=''/></foo>")?;
    // ... but XML 1.0 does not.
    let mut reader = crate::reader::NsReader::from_str(
        "<?xml version='1.0'?><foo xmlns:a='http://example.org/ns'><bar xmlns:a=''/></foo>",
    );
    reader.config_mut().enable_all_checks(true);
    let error = loop {
        match reader.read_event() {
            Ok(Event::Eof) => panic!("prefix undeclaration must be rejected in XML 1.0"),
            Ok(_) => continue,
            Err(error) => break error,
        }
    };
    assert!(matches!(
        error,
        Error::NotWellFormed(WellFormedError::EmptyPrefixBinding(_))
    ));
    // Undeclaring the *default* namespace is allowed in both versions.
    parse_ns("<?xml version='1.0'?><foo xmlns='http://example.org/ns'><bar xmlns=''/></foo>")?;
    Ok(())
}

/// The Entity Declared constraint is suspended by an external subset only when
/// the document is not `standalone="yes"` (XML 1.0 section 4.1).
#[test]
fn standalone_documents_keep_the_entity_declared_constraint() -> Result<(), Error> {
    assert!(matches!(
        reject("<?xml version='1.0' standalone='yes'?><!DOCTYPE d SYSTEM 'd.dtd'><d>&e;</d>"),
        Error::NotWellFormed(WellFormedError::UndeclaredEntity(_))
    ));
    assert!(matches!(
        reject(
            "<?xml version='1.0' standalone='yes'?><!DOCTYPE d [<!ENTITY % p SYSTEM 'p'>%p;]><d>&e;</d>"
        ),
        Error::NotWellFormed(WellFormedError::UndeclaredEntity(_))
    ));
    assert!(matches!(
        reject("<?xml version='1.0' standalone='yes'?><!DOCTYPE d SYSTEM 'd.dtd'><d a='&e;'/>"),
        Error::NotWellFormed(WellFormedError::UndeclaredEntity(_))
    ));
    // Without `standalone="yes"` the declaration may live in the external subset.
    parse("<?xml version='1.0' standalone='no'?><!DOCTYPE d SYSTEM 'd.dtd'><d>&e;</d>")?;
    parse("<?xml version='1.0'?><!DOCTYPE d SYSTEM 'd.dtd'><d>&e;</d>")?;
    Ok(())
}

/// `Comment ::= '<!--' ((Char - '-') | ('-' (Char - '-')))* '-->'` cannot match
/// a body that ends with `-`, inside the internal subset just as anywhere else.
#[test]
fn rejects_comment_ending_with_hyphen_inside_the_dtd() {
    assert!(matches!(
        reject("<!DOCTYPE doc [<!----->]><doc/>"),
        Error::NotWellFormed(WellFormedError::InvalidDoctype(_))
    ));
    assert!(matches!(
        reject("<!DOCTYPE doc [<!--a--b-->]><doc/>"),
        Error::NotWellFormed(WellFormedError::InvalidDoctype(_))
    ));
    // The same comment in element content is rejected as well.
    assert!(matches!(
        reject("<doc><!-----></doc>"),
        Error::IllFormed(crate::errors::IllFormedError::DoubleHyphenInComment)
    ));
}

/// The "billion laughs" bomb never repeats an entity name and stays far below
/// the nesting limit, so only the expansion budget stops it.
#[test]
fn rejects_exponential_entity_expansion() {
    let mut dtd = String::from("<!DOCTYPE bomb [<!ENTITY lol0 'lol'>");
    for level in 1..=9 {
        dtd.push_str(&format!(
            "<!ENTITY lol{level} '{}'>",
            format!("&lol{};", level - 1).repeat(10)
        ));
    }
    dtd.push_str("]>");

    let content = format!("{dtd}<bomb>&lol9;</bomb>");
    assert!(matches!(
        reject(&content),
        Error::NotWellFormed(WellFormedError::EntityExpansionLimit { .. })
    ));

    let attribute = format!("{dtd}<bomb a='&lol9;'/>");
    assert!(matches!(
        reject(&attribute),
        Error::NotWellFormed(WellFormedError::EntityExpansionLimit { .. })
    ));

    // A moderate amount of expansion is still accepted.
    let mut small = String::from("<!DOCTYPE ok [<!ENTITY e0 'text'>");
    for level in 1..=3 {
        small.push_str(&format!(
            "<!ENTITY e{level} '{}'>",
            format!("&e{};", level - 1).repeat(3)
        ));
    }
    small.push_str("]><ok>&e3;</ok>");
    assert!(parse(&small).is_ok(), "a small expansion must be accepted");
}

/// Parses `xml` through the namespace-aware reader with all checks enabled and
/// returns the error it reports.
fn reject_ns(xml: &str) -> Error {
    match parse_ns(xml) {
        Ok(()) => panic!("`{xml}` was accepted but is not namespace-well-formed"),
        Err(error) => error,
    }
}

/// Namespaces in XML 1.0 §7 forbids a colon in an entity name, a processing
/// instruction target and a notation name, so each of them must match the
/// `NCName` production — which is the production the error names, not `QName`.
///
/// Covers the W3C cases `eduni/namespaces/1.0/rmt-ns10-042`, `-043` and `-044`.
#[test]
fn colons_in_entity_pi_and_notation_names_violate_ncname() {
    for (xml, name) in [
        ("<?se:choice x?><doc/>", "se:choice"),
        ("<doc><?se:choice x?></doc>", "se:choice"),
        ("<!DOCTYPE doc [<?se:choice x?>]><doc/>", "se:choice"),
        ("<!DOCTYPE doc [<!ENTITY a:b 'bogus'>]><doc/>", "a:b"),
        ("<!DOCTYPE doc [<!NOTATION a:b SYSTEM 'n'>]><doc/>", "a:b"),
        ("<!DOCTYPE doc [<!ENTITY ab 'x'>]><doc>&a:b;</doc>", "a:b"),
        // A notation named by an unparsed entity or by an attribute type.
        (
            "<!DOCTYPE doc [<!NOTATION n SYSTEM 'n'><!ENTITY e SYSTEM 'x' NDATA a:b>]><doc/>",
            "a:b",
        ),
        (
            "<!DOCTYPE doc [<!ATTLIST doc t NOTATION (n | a:b) #IMPLIED>]><doc/>",
            "a:b",
        ),
        // An entity referred to from the internal subset, from an entity value
        // and from an attribute default.
        ("<!DOCTYPE doc [<!ENTITY % p 'x'> %a:b; ]><doc/>", "a:b"),
        ("<!DOCTYPE doc [<!ENTITY e '&a:b;'>]><doc/>", "a:b"),
        (
            "<!DOCTYPE doc [<!ATTLIST doc t CDATA '&a:b;'>]><doc/>",
            "a:b",
        ),
        // An entity referred to from an attribute value, which an external
        // subset that is not read could otherwise have declared.
        ("<!DOCTYPE doc SYSTEM 'doc.dtd'><doc t='&a:b;'/>", "a:b"),
        ("<!DOCTYPE doc [<!ENTITY ab 'x'>]><doc t='x&a:b;'/>", "a:b"),
    ] {
        let error = reject_ns(xml);
        match &error {
            Error::NotWellFormed(WellFormedError::InvalidNcName(reported)) => {
                assert_eq!(reported, name, "{xml}");
            }
            other => panic!("`{xml}` was rejected with {other:?}"),
        }
        assert_eq!(
            error.to_string(),
            format!("not well-formed document: `{name}` does not match the `NCName` production"),
            "{xml}"
        );
    }
    // Without namespace processing the same names are plain XML `Name`s.
    parse("<?se:choice x?><doc/>").expect("a colon is a name character in XML 1.0");
    parse("<!DOCTYPE doc [<?se:choice x?><!ENTITY a:b 'x'>]><doc>&a:b;</doc>")
        .expect("a colon is a name character in XML 1.0");
    parse(
        "<!DOCTYPE doc [<!NOTATION a:b SYSTEM 'n'><!ENTITY e SYSTEM 'x' NDATA a:b>\
         <!ENTITY c:d 'x'><!ATTLIST doc t NOTATION (a:b) #IMPLIED u CDATA '&c:d;'>\
         <!ENTITY % p:q ''> %p:q; <!ENTITY f '&c:d;'>]><doc v='&c:d;'/>",
    )
    .expect("a colon is a name character in XML 1.0");
    // Names without a colon are accepted with namespace processing too.
    parse_ns(
        "<!DOCTYPE doc [<!NOTATION n SYSTEM 'n'><!ENTITY e SYSTEM 'x' NDATA n>\
         <!ENTITY c 'x'><!ATTLIST doc t NOTATION (n) #IMPLIED u CDATA '&c;'>\
         <!ENTITY % p ''> %p; <!ENTITY f '&c;'>]><doc v='&c;'/>",
    )
    .expect("every name is an NCName");
}

/// Element and attribute names keep being checked against `QName`, which does
/// allow one colon.
#[test]
fn element_and_attribute_names_are_still_checked_against_qname() {
    let error = reject_ns("<a:b:c xmlns:a='urn:a'/>");
    assert!(
        matches!(
            &error,
            Error::NotWellFormed(WellFormedError::InvalidQName(name)) if name == "a:b:c"
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "not well-formed document: `a:b:c` does not match the `QName` production"
    );
}

/// A reference in content whose name is not even a `Name` is reported as such,
/// with namespace processing as without it.
#[test]
fn a_reference_whose_name_is_not_a_name_is_reported_alike_with_namespaces() {
    for (xml, name) in [("<doc>&.e;</doc>", ".e"), ("<doc>& e;</doc>", " e")] {
        for error in [reject(xml), reject_ns(xml)] {
            assert!(
                matches!(
                    &error,
                    Error::NotWellFormed(WellFormedError::InvalidName(reported))
                        if reported == name
                ),
                "`{xml}` was rejected with {error:?}"
            );
        }
    }
}

/// An attribute name given twice in one start tag is reported the same way, naming the same
/// attribute, whether the tag has fewer names than the check compares one by one or more: for
/// tags on either side of that number, with the second occurrence early, in the middle and last,
/// and repeating the first, a middle or the latest name before it. A tag of distinct names is
/// accepted on either side, with namespace processing as without it.
#[test]
fn a_repeated_attribute_is_reported_alike_however_many_the_tag_has() {
    use crate::events::attributes::SMALL_ATTRIBUTE_COUNT;
    for count in [
        SMALL_ATTRIBUTE_COUNT - 1,
        SMALL_ATTRIBUTE_COUNT,
        SMALL_ATTRIBUTE_COUNT + 1,
        SMALL_ATTRIBUTE_COUNT + 2,
        3 * SMALL_ATTRIBUTE_COUNT,
    ] {
        let names: Vec<String> = (0..count).map(|i| format!("a{i}")).collect();
        let tag = |names: &[String]| {
            let attributes: String = names.iter().map(|name| format!(" {name}='v'")).collect();
            format!("<doc{attributes}/>")
        };
        let distinct = tag(&names);
        assert!(parse(&distinct).is_ok(), "`{distinct}` was rejected");
        assert!(parse_ns(&distinct).is_ok(), "`{distinct}` was rejected");
        for at in [1, count / 2, count] {
            for of in [0, at / 2, at - 1] {
                let mut repeated = names.clone();
                repeated.insert(at, names[of].clone());
                let xml = tag(&repeated);
                for error in [reject(&xml), reject_ns(&xml)] {
                    assert!(
                        matches!(
                            &error,
                            Error::NotWellFormed(WellFormedError::DuplicateAttribute(name))
                                if *name == names[of]
                        ),
                        "{count} names, the name at {of} repeated at {at}: {error:?}"
                    );
                }
            }
        }
    }
}

/// Runs `checker` over the events of `xml`, read without checks of their own.
fn check_with(checker: &mut super::WellFormed, xml: &str) -> Result<(), Error> {
    let mut reader = Reader::from_str(xml);
    loop {
        let event = reader.read_event()?;
        checker.check(&event, crate::encoding::Decoder::utf8())?;
        if matches!(event, Event::Eof) {
            return Ok(());
        }
    }
}

#[test]
fn the_replacement_text_of_an_entity_is_read_once_however_often_it_is_referred_to() {
    use std::sync::atomic::Ordering;

    let text = format!("<p>{}</p>", "q".repeat(10_000));
    let xml = format!(
        "<!DOCTYPE r [<!ENTITY e '{text}'><!ENTITY f '&e;&e;'>]><r>{}</r>",
        "&e;&f;".repeat(250)
    );
    let mut checker = super::WellFormed::default();
    assert!(check_with(&mut checker, &xml).is_ok());
    // `e` and `f` are read once each, ...
    assert_eq!(checker.budget.texts_read.load(Ordering::Relaxed), 2);
    // ... and the budget is charged for every expansion, as when each reference was read: 250
    // of `e`, and 250 of `f` with two of `e` each.
    assert_eq!(
        checker.budget.totals(),
        (
            250 + 250 * 3,
            250 * text.len() + 250 * ("&e;&e;".len() + 2 * text.len())
        )
    );
}

/// The same for a reference in an attribute value (XML 1.0 §3.1, WFC: No `<` in Attribute Values,
/// and §4.1, WFC: No Recursion, apply to the replacement text, whose check comes out the same each
/// time). An entity that refers to nothing has nothing to read.
#[test]
fn an_entity_in_attribute_values_is_followed_once_however_often_it_is_referred_to() {
    use std::sync::atomic::Ordering;

    let xml = format!(
        "<!DOCTYPE r [<!ENTITY e 'text'><!ENTITY f '&e;&e;'><!ENTITY g '&f;&e;'>]><r a='{0}' b='{0}'/>",
        "&e;&f;&g;".repeat(100)
    );
    let mut checker = super::WellFormed::default();
    assert!(check_with(&mut checker, &xml).is_ok());
    assert_eq!(checker.budget.texts_read.load(Ordering::Relaxed), 2);
    // `e` takes one expansion of 4 bytes, `f` 3 of 6 + 2 * 4, and `g` 1 + 3 + 1 of 6 + 14 + 4.
    assert_eq!(
        checker.budget.totals(),
        (200 * (1 + 3 + 5), 200 * (4 + 14 + 24))
    );

    // The two entities of each level are read once, and once more where the limit is passed.
    let mut bomb = String::from("<!DOCTYPE r [<!ENTITY l0 'lol'>");
    for level in 1..=9 {
        let inner = format!("&l{};", level - 1).repeat(10);
        bomb.push_str(&format!("<!ENTITY l{level} '{inner}'>"));
    }
    bomb.push_str("]><r a='&l9;'/>");
    let mut checker = super::WellFormed::default();
    assert!(matches!(
        check_with(&mut checker, &bomb),
        Err(Error::NotWellFormed(
            WellFormedError::EntityExpansionLimit { .. }
        ))
    ));
    assert!(checker.budget.texts_read.load(Ordering::Relaxed) <= 18);
}

/// What is known of an entity never hides an error of a later reference to it.
#[test]
fn a_followed_entity_of_attribute_values_is_held_to_the_limits_where_it_is_referred_to() {
    let declared = "<!DOCTYPE r [<!ENTITY c 'x'><!ENTITY b '&c;'><!ENTITY a '&b;'>]>";
    let outcome = |value: &str, depth: usize, expansions: usize| {
        let document = format!("{declared}<r v='{value}'/>");
        let mut reader = Reader::from_str(&document);
        reader.config_mut().check_well_formedness = true;
        reader.config_mut().max_entity_depth = depth;
        reader.config_mut().max_entity_expansions = expansions;
        loop {
            match reader.read_event() {
                Ok(Event::Eof) => return None,
                Ok(_) => {}
                Err(Error::NotWellFormed(WellFormedError::EntityExpansionLimit {
                    entity,
                    limit,
                })) => return Some((entity, limit)),
                Err(error) => panic!("{error}"),
            }
        }
    };
    let deep = "limit on the nesting depth of entities";
    let many = "limit on the number of entity expansions";
    assert_eq!(outcome("&b;&b;", 2, 4), None);
    assert_eq!(outcome("&b;&a;", 2, 100), Some(("c".to_owned(), deep)));
    assert_eq!(outcome("&b;&a;&a;", 3, 8), None);
    assert_eq!(outcome("&b;&b;", 3, 3), Some(("c".to_owned(), many)));
    assert_eq!(outcome("&b;&b;", 3, 2), Some(("b".to_owned(), many)));
}

/// The entities open in an attribute value count for the depth of the entity whose content holds
/// the value: what is known of `e` is 3 levels, `e`, `b` and `c`, and one more is `f`.
#[test]
fn the_depth_of_a_checked_entity_counts_the_entities_of_its_attribute_values() {
    let declared = "<!DOCTYPE r [<!ENTITY c 'x'><!ENTITY b '&c;'>\
                    <!ENTITY e '<i v=\"&#38;b;\"/>'><!ENTITY f '&e;'>]>";
    let outcome = |content: &str, depth: usize| {
        let document = format!("{declared}<r>{content}</r>");
        let mut reader = Reader::from_str(&document);
        reader.config_mut().check_well_formedness = true;
        reader.config_mut().max_entity_depth = depth;
        loop {
            match reader.read_event() {
                Ok(Event::Eof) => return Ok(()),
                Ok(_) => {}
                Err(error) => return Err(error.to_string()),
            }
        }
    };
    assert_eq!(outcome("&e;&e;", 3), Ok(()));
    assert_eq!(outcome("&e;&f;", 4), Ok(()));
    let alone = outcome("&f;", 3).expect_err("four entities are open at once");
    assert!(alone.contains("nesting depth"), "{alone}");
    assert_eq!(outcome("&e;&f;", 3), Err(alone));
}

#[test]
fn a_reference_to_a_checked_entity_that_passes_a_limit_is_reported_where_it_passes_it() {
    let chain = "<!DOCTYPE r [<!ENTITY e3 'x'><!ENTITY e2 '&e3;'><!ENTITY e1 '&e2;'>]>";
    // `e2` checks out two entities deep; inside `e1`, it would be three.
    let document = format!("{chain}<r>&e2;&e1;</r>");
    let mut reader = Reader::from_str(&document);
    reader.config_mut().check_well_formedness = true;
    reader.config_mut().max_entity_depth = 2;
    let error = loop {
        match reader.read_event() {
            Ok(Event::Eof) => panic!("the depth limit is passed"),
            Ok(_) => {}
            Err(error) => break error,
        }
    };
    assert!(
        matches!(
            error,
            Error::NotWellFormed(WellFormedError::EntityExpansionLimit { ref entity, limit })
                if entity == "e3" && limit.contains("nesting depth")
        ),
        "{error:?}"
    );
    // The third reference to `e` is one expansion too many, as when each was read.
    let mut reader = Reader::from_str("<!DOCTYPE r [<!ENTITY e 'x'>]><r>&e;&e;&e;</r>");
    reader.config_mut().check_well_formedness = true;
    reader.config_mut().max_entity_expansions = 2;
    let mut references = 0;
    let error = loop {
        match reader.read_event() {
            Ok(Event::Eof) => panic!("the expansion limit is passed"),
            Ok(Event::GeneralRef(_)) => references += 1,
            Ok(_) => {}
            Err(error) => break error,
        }
    };
    assert_eq!(references, 2);
    assert!(
        matches!(
            error,
            Error::NotWellFormed(WellFormedError::EntityExpansionLimit { ref entity, limit })
                if entity == "e" && limit.contains("number of entity expansions")
        ),
        "{error:?}"
    );
}

#[test]
fn the_open_entities_are_known_again_after_an_entity_inside_them_is_closed() {
    // `b` is closed when `a` is reached again, which `a` is open around still.
    for cycle in ["&b;&a;", "&b;<x/>&b;<y>&a;</y>"] {
        let error = reject(&format!(
            "<!DOCTYPE r [<!ENTITY a '{cycle}'><!ENTITY b '&c;'><!ENTITY c 'x'>]><r>&a;</r>"
        ));
        let told = error.to_string();
        assert!(told.contains("entity `a` refers to itself"), "{told}");
        assert!(!told.contains("`b`"), "{told}");
    }
    // Nothing is left open after a reference that checks out.
    assert!(parse("<!DOCTYPE r [<!ENTITY a '&b;&b;'><!ENTITY b 'x'>]><r>&a;&b;&a;</r>").is_ok());
}

#[test]
fn the_names_of_the_open_entities_are_held_once() {
    // With a copy in each frame, a chain of n entities held names in the square of n.
    let mut document = super::WellFormed::default();
    let mut outer = document.frame("a", "&b;");
    let inner = outer.checker.frame("b", "x");
    assert_eq!(inner.checker.stack, ["a", "b"]);
    assert_eq!(outer.checker.stack.capacity(), 0);
    outer.checker.stack = inner.close();
    assert_eq!(outer.checker.stack, ["a"]);
    assert!(outer.close().is_empty());
}
