//! The [`ExpansionLimits`] a [`DocumentValidator`] is given govern every expansion it performs or
//! has the reader perform while it checks that the document is well formed: a document just
//! under one of its limits is valid, one just over it is refused with that limit, for the
//! default, strict and relaxed sets and for values of the caller's own, wherever an entity is
//! expanded.

use oxixml_dtd::{
    DocumentValidator, DtdErrorKind, Error, ExpansionLimit, ExpansionLimits, MemoryResolver,
};

/// How a document came out: `Ok` when it is valid, otherwise what refused it.
fn outcome(limits: ExpansionLimits, document: &str, external: Option<&str>) -> Result<(), String> {
    let mut validator = DocumentValidator::new().with_limits(limits);
    if let Some(text) = external {
        validator = validator.with_resolver(Box::new(MemoryResolver::new().with("ext.dtd", text)));
    }
    match validator.validate_str(document) {
        Ok(report) if report.is_valid() => Ok(()),
        Ok(report) => Err(format!("invalid: {:?}", report.errors())),
        Err(Error::Dtd(error)) => Err(format!("{:?}", error.kind())),
        Err(other) => Err(format!("{other}")),
    }
}

/// The refusal for reaching `limit`.
fn refused(limit: ExpansionLimit) -> Result<(), String> {
    Err(format!("{:?}", DtdErrorKind::EntityExpansionLimit(limit)))
}

/// Entities `e1` to `e{count}`, each referring to the next, the last holding `x`; or parameter
/// entities `p1` to `p{count}`, the last declaring the element `r`.
fn chain(count: usize, parameter: bool) -> String {
    let mut out = String::new();
    for i in (1..=count).rev() {
        out.push_str(&match (parameter, i == count) {
            (false, true) => format!("<!ENTITY e{i} 'x'>"),
            (false, false) => format!("<!ENTITY e{i} '&e{};'>", i + 1),
            (true, true) => format!("<!ENTITY % p{i} '<!ELEMENT r (#PCDATA)>'>"),
            // `&#37;` becomes `%` when the value is read, so the reference is made, and nests,
            // where the entity is referred to.
            (true, false) => format!("<!ENTITY % p{i} '&#37;p{};'>", i + 1),
        });
    }
    out
}

/// A document whose references nest `depth` entities deep, in `place`.
fn nested(place: &str, depth: usize) -> (String, Option<String>) {
    let entities = chain(depth, false);
    match place {
        "content" => (
            format!("<!DOCTYPE r [<!ELEMENT r (#PCDATA)>{entities}]><r>&e1;</r>"),
            None,
        ),
        "attribute" => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r EMPTY><!ATTLIST r a CDATA #IMPLIED>{entities}]>\
                 <r a='&e1;'/>"
            ),
            None,
        ),
        "default" => (
            format!("<!DOCTYPE r [<!ELEMENT r EMPTY>{entities}<!ATTLIST r a CDATA '&e1;'>]><r/>"),
            None,
        ),
        _ => (
            "<!DOCTYPE r SYSTEM 'ext.dtd'><r/>".to_owned(),
            Some(format!("{}%p1;", chain(depth, true))),
        ),
    }
}

/// A document that refers to `entity`, declared with `value`, `count` times in `place`.
fn repeated(place: &str, value: &str, count: usize) -> (String, Option<String>) {
    let references = "&e;".repeat(count);
    match place {
        "content" => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r (#PCDATA)><!ENTITY e '{value}'>]><r>{references}</r>"
            ),
            None,
        ),
        "attribute" => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r EMPTY><!ATTLIST r a CDATA #IMPLIED>\
                 <!ENTITY e '{value}'>]><r a='{references}'/>"
            ),
            None,
        ),
        "default" => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r EMPTY><!ENTITY e '{value}'>\
                 <!ATTLIST r a CDATA '{references}'>]><r/>"
            ),
            None,
        ),
        _ => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r EMPTY><!ENTITY % p '{}'>{}]><r/>",
                " ".repeat(value.chars().count()),
                "%p;".repeat(count)
            ),
            None,
        ),
    }
}

/// A document whose references in `place` expand to `total` characters `unit`: ten references
/// to an entity of a tenth of them and one to an entity of the rest, so that the declarations
/// stay small however large the expansion (a long literal costs a debug build more to read than
/// to expand).
fn sized(place: &str, unit: char, total: usize) -> (String, Option<String>) {
    let tenth = total / 10;
    let rest = total - 10 * tenth;
    let text = |count: usize| -> String { std::iter::repeat_n(unit, count).collect() };
    let spaces = |count: usize| " ".repeat(count);
    let general = format!("<!ENTITY e '{}'><!ENTITY f '{}'>", text(tenth), text(rest));
    let references = format!("{}&f;", "&e;".repeat(10));
    match place {
        "content" => (
            format!("<!DOCTYPE r [<!ELEMENT r (#PCDATA)>{general}]><r>{references}</r>"),
            None,
        ),
        "attribute" => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r EMPTY><!ATTLIST r a CDATA #IMPLIED>{general}]>\
                 <r a='{references}'/>"
            ),
            None,
        ),
        "default" => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r EMPTY>{general}<!ATTLIST r a CDATA '{references}'>]><r/>"
            ),
            None,
        ),
        _ => (
            format!(
                "<!DOCTYPE r [<!ELEMENT r EMPTY><!ENTITY % p '{}'><!ENTITY % q '{}'>{}%q;]><r/>",
                spaces(tenth),
                spaces(rest),
                "%p;".repeat(10)
            ),
            None,
        ),
    }
}

const PLACES: [&str; 4] = ["content", "attribute", "default", "parameter"];

/// Characters of one and of three bytes in UTF-8, in which the expanded size is checked: the
/// validator counts characters, the reader's check bytes.
const UNITS: [char; 2] = ['a', '\u{65e5}'];

/// Checks the depth and the expansion count of `limits` from both sides in every place, and the
/// expanded size from both sides in `size_places`, written with `size_units`.
fn check_from_both_sides(limits: ExpansionLimits, size_places: &[&str], size_units: &[char]) {
    for place in PLACES {
        let (under, external) = nested(place, limits.max_depth);
        assert_eq!(
            outcome(limits, &under, external.as_deref()),
            Ok(()),
            "{place}"
        );
        let (over, external) = nested(place, limits.max_depth + 1);
        assert_eq!(
            outcome(limits, &over, external.as_deref()),
            refused(ExpansionLimit::Depth(limits.max_depth)),
            "{place}"
        );

        let (under, external) = repeated(place, "x", limits.max_expansions);
        assert_eq!(
            outcome(limits, &under, external.as_deref()),
            Ok(()),
            "{place}"
        );
        let (over, external) = repeated(place, "x", limits.max_expansions + 1);
        assert_eq!(
            outcome(limits, &over, external.as_deref()),
            refused(ExpansionLimit::Count(limits.max_expansions)),
            "{place}"
        );

        if !size_places.contains(&place) {
            continue;
        }
        for &unit in size_units {
            let size = limits.max_expanded_size;
            let (under, external) = sized(place, unit, size);
            assert_eq!(
                outcome(limits, &under, external.as_deref()),
                Ok(()),
                "{place} {unit}"
            );
            let (over, external) = sized(place, unit, size + 1);
            assert_eq!(
                outcome(limits, &over, external.as_deref()),
                refused(ExpansionLimit::TotalSize(size)),
                "{place} {unit}"
            );
        }
    }
}

#[test]
fn the_default_limits_hold_from_both_sides() {
    // The depth and the count from both sides in every place; the 10 MiB of the expanded size
    // from both sides in content, in characters of one byte and of three, which keeps the test
    // to seconds in a debug build. That the size is counted alike in every place, the strict
    // set and the caller's own set below show at sizes of their own.
    check_from_both_sides(ExpansionLimits::DEFAULT, &["content"], &UNITS);
}

#[test]
fn the_strict_limits_hold_from_both_sides_everywhere() {
    check_from_both_sides(ExpansionLimits::STRICT, &PLACES, &UNITS);
}

#[test]
fn limits_of_the_callers_own_hold_from_both_sides() {
    check_from_both_sides(
        ExpansionLimits {
            max_depth: 12,
            max_expansions: 500,
            max_expanded_size: 5_000,
        },
        &PLACES,
        &UNITS,
    );
    // Above the reader's own defaults (40 levels, 10 000 expansions, 10 MiB) on every count: the
    // depth and the count in every place, the 11 MiB of the size in content.
    check_from_both_sides(
        ExpansionLimits {
            max_depth: 50,
            max_expansions: 12_000,
            max_expanded_size: 11 * 1024 * 1024,
        },
        &["content"],
        &UNITS,
    );
}

#[test]
fn the_relaxed_limits_lift_what_the_defaults_refuse() {
    let relaxed = ExpansionLimits::RELAXED;
    for place in PLACES {
        // Sixty levels and twenty thousand expansions are beyond the defaults, not the relaxed
        // limits: they are refused, as such, only by the former.
        let (sixty, external) = nested(place, 60);
        assert_eq!(
            outcome(relaxed, &sixty, external.as_deref()),
            Ok(()),
            "{place}"
        );
        assert_eq!(
            outcome(ExpansionLimits::DEFAULT, &sixty, external.as_deref()),
            refused(ExpansionLimit::Depth(40)),
            "{place}"
        );
        let (many, external) = repeated(place, "x", 20_000);
        assert_eq!(
            outcome(relaxed, &many, external.as_deref()),
            Ok(()),
            "{place}"
        );
        assert_eq!(
            outcome(ExpansionLimits::DEFAULT, &many, external.as_deref()),
            refused(ExpansionLimit::Count(10_000)),
            "{place}"
        );
        // The depth of the relaxed limits, from both sides.
        let (under, external) = nested(place, relaxed.max_depth);
        assert_eq!(
            outcome(relaxed, &under, external.as_deref()),
            Ok(()),
            "{place}"
        );
        let (over, external) = nested(place, relaxed.max_depth + 1);
        assert_eq!(
            outcome(relaxed, &over, external.as_deref()),
            refused(ExpansionLimit::Depth(relaxed.max_depth)),
            "{place}"
        );
    }
}

#[test]
fn the_parser_limit_on_nested_groups_is_the_readers() {
    assert_eq!(
        oxixml_dtd::MAX_CONTENT_MODEL_DEPTH,
        oxixml_xml::reader::MAX_CONTENT_MODEL_DEPTH
    );
}
