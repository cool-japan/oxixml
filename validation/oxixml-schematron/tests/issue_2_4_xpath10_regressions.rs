//! Regression tests for cool-japan/oxixml#2 and #4 through Schematron.
//!
//! A schema with no `queryBinding` — or `queryBinding="xslt"` — gets the ISO default binding, whose
//! `test`, `context` and `select` expressions are XPath 1.0. The two XPath 1.0 rules those issues
//! are about therefore reach rule authors directly:
//!
//! * #2 — `@attr != "…"` is false for an element that has no `@attr`
//!   ([XPath 1.0 §3.4](https://www.w3.org/TR/xpath-10/#booleans)), so a rule written that way
//!   (S1000D business rules are) stays silent on a missing attribute instead of firing;
//! * #4 — `processing-instruction(Literal)` takes any literal
//!   ([§2.3](https://www.w3.org/TR/xpath-10/#NT-NodeTest)), so a schema may name a target that is
//!   not an `NCName` without failing to compile.

use oxixml_schematron::{Schematron, SchematronError};

type TestResult = Result<(), SchematronError>;

/// A one-rule schema over `a` elements, under the given `queryBinding` attribute (or none).
fn schema(query_binding: Option<&str>, rule_body: &str) -> String {
    let binding = query_binding
        .map(|binding| format!(r#" queryBinding="{binding}""#))
        .unwrap_or_default();
    format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{binding}>
             <pattern>
               <rule context="a">{rule_body}</rule>
             </pattern>
           </schema>"#
    )
}

/// How many `report` elements fire for `document` under `schema`.
fn fired_reports(schema: &str, document: &str) -> Result<usize, SchematronError> {
    let compiled = Schematron::compile(schema, None)?;
    Ok(compiled.validate(document)?.successful_reports().count())
}

#[test]
fn issue_2_schematron_a_not_equal_report_stays_silent_on_a_missing_attribute() -> TestResult {
    // The BREX shape: report whatever is not the permitted value. In XPath 1.0 and in XPath 2.0
    // and later alike an element with no `@x` has no value that differs from `y`.
    for binding in [None, Some("xslt"), Some("xslt2")] {
        let schema = schema(binding, r#"<report test="@x != 'y'">x is not y</report>"#);
        assert_eq!(fired_reports(&schema, "<a/>")?, 0, "{binding:?}: no @x");
        assert_eq!(
            fired_reports(&schema, r#"<a x="z"/>"#)?,
            1,
            "{binding:?}: @x differs"
        );
        assert_eq!(
            fired_reports(&schema, r#"<a x="y"/>"#)?,
            0,
            "{binding:?}: @x is y"
        );
    }
    Ok(())
}

#[test]
fn issue_2_schematron_an_assert_over_a_not_equal_test_fails_on_a_missing_attribute() -> TestResult {
    // The mirror image: `assert` fires when its test is false, and `@x != 'y'` is false for an
    // element without `@x` — the rule author asked for an `@x` that is not `y`.
    let schema = schema(
        None,
        r#"<assert test="@x != 'y'">needs an x other than y</assert>"#,
    );
    let compiled = Schematron::compile(&schema, None)?;
    assert!(!compiled.validate("<a/>")?.is_valid());
    assert!(compiled.validate(r#"<a x="z"/>"#)?.is_valid());
    assert!(!compiled.validate(r#"<a x="y"/>"#)?.is_valid());
    Ok(())
}

#[test]
fn issue_2_schematron_a_missing_attribute_compared_with_a_boolean_is_the_boolean_of_the_set()
-> TestResult {
    // The one comparison that is not existential: a boolean converts the node-set with
    // `boolean()`, and a missing attribute is the empty — false — node-set.
    let schema = schema(None, r#"<report test="@x = false()">no x</report>"#);
    assert_eq!(fired_reports(&schema, "<a/>")?, 1);
    assert_eq!(fired_reports(&schema, r#"<a x="y"/>"#)?, 0);
    Ok(())
}

#[test]
fn issue_2_schematron_a_let_bound_to_a_missing_attribute_is_an_empty_node_set() -> TestResult {
    // A variable keeps the empty node-set that `@x` evaluates to, so comparing `$v` with a string
    // is as false as comparing `@x` itself — under the XPath 1.0 binding and under XPath 2.0 alike.
    for binding in [None, Some("xslt"), Some("xslt2")] {
        let schema = schema(
            binding,
            r#"<let name="v" value="@x"/><report test="$v != 'y'">v is not y</report>"#,
        );
        assert_eq!(fired_reports(&schema, "<a/>")?, 0, "{binding:?}: no @x");
        assert_eq!(
            fired_reports(&schema, r#"<a x="z"/>"#)?,
            1,
            "{binding:?}: @x differs"
        );
    }
    Ok(())
}

#[test]
fn issue_2_schematron_a_schema_level_let_bound_to_a_missing_attribute_is_an_empty_node_set()
-> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
         <let name="g" value="/a/@x"/>
         <pattern>
           <rule context="a"><report test="$g != 'y'">g is not y</report></rule>
         </pattern>
       </schema>"#;
    assert_eq!(fired_reports(schema, "<a/>")?, 0);
    assert_eq!(fired_reports(schema, r#"<a x="z"/>"#)?, 1);
    Ok(())
}

#[test]
fn issue_4_schematron_a_non_ncname_processing_instruction_literal_compiles() -> TestResult {
    // Both a rule `context` and a `test` go through the XPath 1.0 parser under the default
    // binding; neither is a compile error any more, and neither selects anything here.
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
         <pattern>
           <rule context="processing-instruction('se:choice')">
             <report test="true()">found a se:choice instruction</report>
           </rule>
           <rule context="a">
             <report test="processing-instruction('se:choice')">has a se:choice child</report>
           </rule>
         </pattern>
       </schema>"#;
    assert_eq!(fired_reports(schema, "<a><?foo bar?></a>")?, 0);
    assert_eq!(fired_reports(schema, "<a/>")?, 0);
    Ok(())
}

#[test]
fn issue_4_schematron_the_ncname_form_of_the_test_still_selects() -> TestResult {
    let schema = schema(
        None,
        r#"<report test="processing-instruction('foo')">has a foo instruction</report>"#,
    );
    assert_eq!(fired_reports(&schema, "<a><?foo bar?></a>")?, 1);
    assert_eq!(fired_reports(&schema, "<a><?other bar?></a>")?, 0);
    Ok(())
}
