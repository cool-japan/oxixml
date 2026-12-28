//! Integration tests exercising every major ISO Schematron feature end to end, through the
//! public API only.

use std::collections::HashMap;
use std::sync::Arc;

use oxixml_infoset::{NodeRef, Tree};
use oxixml_xpath::DocumentResolver;

use oxixml_schematron::parse::IncludeResolver;
use oxixml_schematron::{Schematron, SchematronError};
use oxixml_xpath::XPathErrorCode;

type TestResult = Result<(), SchematronError>;

#[test]
fn assert_fires_when_the_test_is_false() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern id="p1">
               <rule context="book">
                 <assert test="title" id="needs-title">a book needs a title</assert>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;

    let report = compiled.validate("<book/>")?;
    assert!(!report.is_valid());
    let failure = report.failed_asserts().next().expect("one failure");
    assert_eq!(failure.id.as_deref(), Some("needs-title"));
    assert_eq!(failure.message, "a book needs a title");
    assert_eq!(failure.location, "/book[1]");

    let report = compiled.validate("<book><title>Dune</title></book>")?;
    assert!(report.is_valid());
    Ok(())
}

#[test]
fn report_fires_when_the_test_is_true_and_never_invalidates() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern id="p1">
               <rule context="book">
                 <report test="@out-of-print = 'true'" role="warning">out of print</report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;

    let report = compiled.validate(r#"<book out-of-print="true"/>"#)?;
    assert!(
        report.is_valid(),
        "a successful report never invalidates a document"
    );
    let fired = report.successful_reports().next().expect("one report");
    assert_eq!(fired.role.as_deref(), Some("warning"));
    assert_eq!(fired.message, "out of print");
    Ok(())
}

#[test]
fn value_of_and_name_interpolate_the_message() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern>
               <rule context="item">
                 <report test="true()">
                   <name/> costs <value-of select="@price"/>
                 </report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate(r#"<item price="9.99"/>"#)?;
    let fired = report.successful_reports().next().expect("one report");
    assert_eq!(fired.message.trim(), "item costs 9.99");
    Ok(())
}

#[test]
fn let_variables_shadow_from_schema_to_rule() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <let name="threshold" value="10"/>
             <pattern>
               <let name="threshold" value="20"/>
               <rule context="item">
                 <let name="threshold" value="30"/>
                 <report test="@n = $threshold">at the rule-scoped threshold</report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    assert!(
        compiled
            .validate(r#"<item n="10"/>"#)?
            .successful_reports()
            .next()
            .is_none()
    );
    assert!(
        compiled
            .validate(r#"<item n="20"/>"#)?
            .successful_reports()
            .next()
            .is_none()
    );
    assert!(
        compiled
            .validate(r#"<item n="30"/>"#)?
            .successful_reports()
            .next()
            .is_some()
    );
    Ok(())
}

#[test]
fn the_first_matching_rule_wins() -> TestResult {
    // Both rules' contexts match `item`; the pattern-order-first rule fires, and the second
    // never gets a chance to.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern>
               <rule context="item">
                 <report test="true()" id="first">first rule fired</report>
               </rule>
               <rule context="item">
                 <report test="true()" id="second">second rule fired</report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<item/>")?;
    let fired: Vec<_> = report.successful_reports().collect();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].id.as_deref(), Some("first"));
    Ok(())
}

#[test]
fn phases_activate_only_their_own_patterns() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" defaultPhase="strict">
        <phase id="strict">
          <active pattern="required-title"/>
        </phase>
        <phase id="lenient">
          <active pattern="warn-only"/>
        </phase>
        <pattern id="required-title">
          <rule context="book">
            <assert test="title">needs a title</assert>
          </rule>
        </pattern>
        <pattern id="warn-only">
          <rule context="book">
            <report test="not(title)">missing a title</report>
          </rule>
        </pattern>
      </schema>"#;

    let strict = Schematron::compile(schema, None)?; // defaultPhase
    assert!(!strict.validate("<book/>")?.is_valid());

    let lenient = Schematron::compile(schema, Some("lenient"))?;
    let report = lenient.validate("<book/>")?;
    assert!(report.is_valid());
    assert_eq!(report.successful_reports().count(), 1);

    let all = Schematron::compile(schema, Some("#ALL"))?;
    let report = all.validate("<book/>")?;
    assert_eq!(report.active_patterns.len(), 2);
    Ok(())
}

#[test]
fn unknown_phase_is_reported() {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern id="p1"><rule context="a"><assert test="b">x</assert></rule></pattern>
      </schema>"#;
    let error = Schematron::compile(schema, Some("nope")).expect_err("no such phase");
    assert!(matches!(
        error,
        SchematronError::UnknownReference { kind: "phase", .. }
    ));
}

#[test]
fn abstract_patterns_instantiate_with_param_substitution() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern id="unique-abstract" abstract="true">
          <rule context="$element">
            <let name="selfId" value="@id"/>
            <assert test="count(//$element[@id = $selfId]) = 1">
              duplicate <name/> id
            </assert>
          </rule>
        </pattern>
        <pattern id="unique-books" is-a="unique-abstract">
          <param name="element" value="book"/>
        </pattern>
      </schema>"#;
    let compiled = Schematron::compile(schema, None)?;
    assert_eq!(
        compiled.active_pattern_ids().collect::<Vec<_>>(),
        vec![Some("unique-books")]
    );

    let good = r#"<r><book id="a"/><book id="b"/></r>"#;
    assert!(compiled.validate(good)?.is_valid());

    let bad = r#"<r><book id="a"/><book id="a"/></r>"#;
    let report = compiled.validate(bad)?;
    assert!(!report.is_valid());
    assert_eq!(report.failed_asserts().count(), 2);
    Ok(())
}

#[test]
fn rule_extends_splices_in_lets_and_checks() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern>
          <rule abstract="true" id="has-id">
            <assert test="@id" id="needs-id">every element needs an id</assert>
          </rule>
          <rule context="book">
            <extends rule="has-id"/>
            <assert test="title">a book needs a title too</assert>
          </rule>
        </pattern>
      </schema>"#;
    let compiled = Schematron::compile(schema, None)?;
    let report = compiled.validate("<book/>")?;
    let ids: Vec<_> = report
        .failed_asserts()
        .map(|check| check.id.as_deref())
        .collect();
    assert_eq!(ids, vec![Some("needs-id"), None]);
    Ok(())
}

#[test]
fn extends_cycles_are_rejected() {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern>
          <rule context="a" id="r1"><extends rule="r2"/></rule>
          <rule abstract="true" id="r2"><extends rule="r1"/></rule>
        </pattern>
      </schema>"#;
    let error = Schematron::compile(schema, None).expect_err("a cycle");
    assert!(matches!(error, SchematronError::ExtendsCycle { .. }));
}

#[test]
fn a_long_non_repeating_extends_chain_is_rejected_not_a_stack_overflow() {
    // `r0` extends `r1` extends `r2` … each one a *different*, never-before-seen id, so the
    // cycle detector — which only catches a rule extending itself, directly or through
    // intermediaries — has nothing to reject here; only a separate depth guard does. Without
    // one, this recurses the native call stack without bound.
    let count = 300;
    let mut rules = String::from(r#"<rule context="a" id="r0"><extends rule="r1"/></rule>"#);
    for i in 1..count {
        if i + 1 < count {
            rules.push_str(&format!(
                r#"<rule abstract="true" id="r{i}"><extends rule="r{}"/></rule>"#,
                i + 1
            ));
        } else {
            rules.push_str(&format!(
                r#"<rule abstract="true" id="r{i}"><assert test="true()">ok</assert></rule>"#
            ));
        }
    }
    let schema = format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"><pattern>{rules}</pattern></schema>"#
    );
    let error = Schematron::compile(&schema, None).expect_err("a chain this deep must be rejected");
    assert!(
        matches!(error, SchematronError::ExtendsDepth { limit: 256 }),
        "{error:?}"
    );
}

#[test]
fn an_extends_chain_within_the_depth_cap_still_compiles() -> TestResult {
    // The guard must track how deeply `extends` nests, not how many rules a schema declares in
    // total, and must not reject a chain that lands exactly on the cap.
    let count = 256;
    let mut rules = String::from(r#"<rule context="a" id="r0"><extends rule="r1"/></rule>"#);
    for i in 1..count {
        if i + 1 < count {
            rules.push_str(&format!(
                r#"<rule abstract="true" id="r{i}"><extends rule="r{}"/></rule>"#,
                i + 1
            ));
        } else {
            rules.push_str(&format!(
                r#"<rule abstract="true" id="r{i}"><assert test="true()" id="deepest">ok</assert></rule>"#
            ));
        }
    }
    let schema = format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"><pattern>{rules}</pattern></schema>"#
    );
    let compiled = Schematron::compile(&schema, None)?;
    let report = compiled.validate("<a/>")?;
    assert!(report.is_valid());
    Ok(())
}

#[test]
fn diagnostics_are_attached_to_a_firing_check() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern>
          <rule context="item">
            <assert test="@price" diagnostics="no-price-diag">needs a price</assert>
          </rule>
        </pattern>
        <diagnostics>
          <diagnostic id="no-price-diag">the item id was "<value-of select="@id"/>"</diagnostic>
        </diagnostics>
      </schema>"#;
    let compiled = Schematron::compile(schema, None)?;
    let report = compiled.validate(r#"<item id="x9"/>"#)?;
    let failure = report.failed_asserts().next().expect("one failure");
    assert_eq!(failure.diagnostics, vec!["the item id was \"x9\""]);
    Ok(())
}

#[test]
fn subject_relocates_the_reported_location() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern>
          <rule context="book">
            <assert test="price" subject="@id">this book is missing a price</assert>
          </rule>
        </pattern>
      </schema>"#;
    let compiled = Schematron::compile(schema, None)?;
    let report = compiled.validate(r#"<book id="b1"/>"#)?;
    let failure = report.failed_asserts().next().expect("one failure");
    assert_eq!(failure.location, "/book[1]/@id");
    Ok(())
}

#[test]
fn query_binding_selects_the_xpath_version() {
    let xpath2_only = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt2">
        <pattern><rule context="a"><assert test="(1 to 3) = 2">present</assert></rule></pattern>
      </schema>"#;
    assert!(Schematron::compile(xpath2_only, None).is_ok());

    let under_xpath1 = xpath2_only.replace("queryBinding=\"xslt2\"", "");
    let error = Schematron::compile(&under_xpath1, None).expect_err("`to` needs XPath 2.0+");
    assert!(matches!(error, SchematronError::XPath { .. }));
}

#[test]
fn context_unions_match_either_alternative() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern>
          <rule context="book | cd">
            <report test="true()">seen</report>
          </rule>
        </pattern>
      </schema>"#;
    let compiled = Schematron::compile(schema, None)?;
    let report = compiled.validate("<catalog><book/><cd/><dvd/></catalog>")?;
    assert_eq!(report.successful_reports().count(), 2);
    Ok(())
}

#[test]
fn to_svrl_contains_the_expected_structure() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern id="p1">
               <rule context="book">
                 <assert test="title" id="needs-title">needs a title</assert>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let svrl = compiled.validate("<book/>")?.to_svrl();
    assert!(svrl.contains("svrl:schematron-output"));
    assert!(svrl.contains("xmlns:svrl=\"http://purl.oclc.org/dsdl/svrl\""));
    assert!(svrl.contains("svrl:active-pattern"));
    assert!(svrl.contains("svrl:fired-rule"));
    assert!(svrl.contains("svrl:failed-assert"));
    assert!(svrl.contains("needs-title"));
    assert!(svrl.contains("needs a title"));
    Ok(())
}

#[derive(Debug)]
struct MapResolver(HashMap<&'static str, &'static str>);

impl IncludeResolver for MapResolver {
    fn resolve(&self, href: &str) -> Result<String, SchematronError> {
        self.0
            .get(href)
            .map(|text| (*text).to_owned())
            .ok_or_else(|| SchematronError::UnresolvedInclude {
                href: href.to_owned(),
            })
    }
}

#[test]
fn include_splices_in_the_referenced_element() -> TestResult {
    let mut fragments = HashMap::new();
    fragments.insert(
        "shared-pattern.xml",
        r#"<pattern xmlns="http://purl.oclc.org/dsdl/schematron" id="shared">
             <rule context="book"><assert test="title">needs a title</assert></rule>
           </pattern>"#,
    );
    let resolver = MapResolver(fragments);

    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <include href="shared-pattern.xml"/>
      </schema>"#;
    let compiled = Schematron::compile_with(schema, None, Some(&resolver))?;
    assert_eq!(
        compiled.active_pattern_ids().collect::<Vec<_>>(),
        vec![Some("shared")]
    );
    assert!(!compiled.validate("<book/>")?.is_valid());
    Ok(())
}

#[test]
fn an_include_without_a_resolver_is_an_error() {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <include href="anywhere.xml"/>
      </schema>"#;
    let error = Schematron::compile(schema, None).expect_err("no resolver was supplied");
    assert!(matches!(error, SchematronError::UnresolvedInclude { .. }));
}

#[test]
fn a_missing_required_context_is_reported() {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <pattern><rule><assert test="true()">no context</assert></rule></pattern>
      </schema>"#;
    let error = Schematron::compile(schema, None).expect_err("the rule has no context");
    assert!(matches!(
        error,
        SchematronError::MissingAttribute {
            name: "context",
            ..
        }
    ));
}

#[test]
fn namespaces_bind_prefixes_used_in_expressions() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <ns prefix="c" uri="urn:example:catalog"/>
        <pattern>
          <rule context="c:book">
            <assert test="c:title">needs a title</assert>
          </rule>
        </pattern>
      </schema>"#;
    let compiled = Schematron::compile(schema, None)?;
    let document = r#"<c:catalog xmlns:c="urn:example:catalog"><c:book/></c:catalog>"#;
    assert!(!compiled.validate(document)?.is_valid());
    Ok(())
}

#[test]
fn schema_level_let_is_a_global_evaluated_once_at_the_document_root() -> TestResult {
    // ISO/IEC 19757-3 §5.4.5: a schema-level `sch:let` is a *global* XSLT variable, so its
    // value is computed once with the document root as the context node — not once per rule
    // firing with the firing node in focus. `name(.)` on the root node is the empty string and
    // `count(../*)` is zero, and both rule firings must see exactly that.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <let name="ctx" value="name(.)"/>
             <let name="sibs" value="count(../*)"/>
             <pattern>
               <rule context="item">
                 <report test="true()">ctx=<value-of select="$ctx"/> sibs=<value-of select="$sibs"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<doc><item/><item/></doc>")?;
    let fired: Vec<_> = report.successful_reports().collect();
    assert_eq!(fired.len(), 2);
    for result in fired {
        assert_eq!(result.message, "ctx= sibs=0");
    }
    Ok(())
}

#[test]
fn a_global_let_may_refer_to_an_earlier_global_let() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <let name="items" value="count(//item)"/>
             <let name="doubled" value="$items * 2"/>
             <pattern>
               <rule context="doc">
                 <report test="true()">n=<value-of select="$doubled"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<doc><item/><item/><item/></doc>")?;
    let fired = report.successful_reports().next().expect("one report");
    assert_eq!(fired.message, "n=6");
    Ok(())
}

#[test]
fn phase_level_let_is_global_too() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" defaultPhase="only">
             <phase id="only">
               <let name="root" value="name(/*)"/>
               <active pattern="p"/>
             </phase>
             <pattern id="p">
               <rule context="item">
                 <report test="true()">root=<value-of select="$root"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<doc><item/><item/></doc>")?;
    let fired: Vec<_> = report.successful_reports().collect();
    assert_eq!(fired.len(), 2);
    for result in fired {
        assert_eq!(result.message, "root=doc");
    }
    Ok(())
}

// --- cool-japan/oxixml#6, part 1: `current()` under the `xslt` query bindings -----------------

/// The XPath error code of a schema that failed to compile because of an expression, if any.
fn compile_error_code(error: &SchematronError) -> Option<XPathErrorCode> {
    match error {
        SchematronError::XPath { source, .. } => source.code(),
        _ => None,
    }
}

/// A one-rule schema whose assert is the reporter's `current()/@k = 'v'`, under `binding`.
fn current_schema(binding: Option<&str>) -> String {
    let attribute = binding
        .map(|value| format!(r#" queryBinding="{value}""#))
        .unwrap_or_default();
    format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{attribute}>
             <pattern><rule context="item"><assert test="current()/@k = 'v'">m</assert></rule></pattern>
           </schema>"#
    )
}

#[test]
fn issue_6_current_is_available_under_the_xslt_binding() -> TestResult {
    // The reporter's schema, verbatim.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt">
             <pattern><rule context="item"><assert test="current()/@k = 'v'">m</assert></rule></pattern>
           </schema>"#,
        None,
    )?;

    assert!(
        compiled
            .validate(r#"<list><item k="v"/></list>"#)?
            .is_valid()
    );

    let report = compiled.validate(r#"<list><item k="w"/></list>"#)?;
    let failures: Vec<_> = report.failed_asserts().collect();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].message, "m");
    assert_eq!(failures[0].location, "/list[1]/item[1]");
    Ok(())
}

#[test]
fn issue_6_current_is_available_without_a_query_binding() -> TestResult {
    // ISO/IEC 19757-3: an absent `queryBinding` means `xslt`.
    let compiled = Schematron::compile(&current_schema(None), None)?;
    assert!(
        compiled
            .validate(r#"<list><item k="v"/></list>"#)?
            .is_valid()
    );
    let report = compiled.validate(r#"<list><item k="w"/></list>"#)?;
    assert_eq!(report.failed_asserts().count(), 1);
    Ok(())
}

#[test]
fn issue_6_current_is_available_under_every_xslt_binding() -> TestResult {
    for binding in ["xslt", "xslt1", "xslt2", "xslt3"] {
        let compiled = Schematron::compile(&current_schema(Some(binding)), None)?;
        assert!(
            compiled
                .validate(r#"<list><item k="v"/></list>"#)?
                .is_valid(),
            "queryBinding={binding}"
        );
        let report = compiled.validate(r#"<list><item k="w"/></list>"#)?;
        assert_eq!(report.failed_asserts().count(), 1, "queryBinding={binding}");
    }
    Ok(())
}

#[test]
fn issue_6_current_inside_a_predicate_is_the_rule_context_node() -> TestResult {
    // Inside the predicate `.` is each candidate `item`; `current()` is still the `item` the
    // rule fired on — which is what makes this the idiomatic duplicate-key check.
    let schema = |binding: Option<&str>| {
        let attribute = binding
            .map(|value| format!(r#" queryBinding="{value}""#))
            .unwrap_or_default();
        format!(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{attribute}>
                 <pattern>
                   <rule context="item">
                     <assert test="count(//item[@k = current()/@k]) = 1">duplicate key <value-of select="@k"/></assert>
                   </rule>
                 </pattern>
               </schema>"#
        )
    };
    for binding in [None, Some("xslt"), Some("xslt2"), Some("xslt3")] {
        let compiled = Schematron::compile(&schema(binding), None)?;

        let unique = compiled.validate(r#"<list><item k="a"/><item k="b"/></list>"#)?;
        assert!(unique.is_valid(), "queryBinding={binding:?}");

        let duplicated =
            compiled.validate(r#"<list><item k="a"/><item k="b"/><item k="a"/></list>"#)?;
        let failures: Vec<_> = duplicated.failed_asserts().collect();
        assert_eq!(failures.len(), 2, "queryBinding={binding:?}");
        assert_eq!(failures[0].location, "/list[1]/item[1]");
        assert_eq!(failures[1].location, "/list[1]/item[3]");
        assert_eq!(failures[0].message, "duplicate key a");
        assert_eq!(failures[1].message, "duplicate key a");
    }
    Ok(())
}

#[test]
fn issue_6_current_is_the_rule_context_node_in_every_per_rule_expression() -> TestResult {
    // `test`, a rule-level `let`, `subject`, `value-of`, `name/@path` and a diagnostic are all
    // evaluated with the rule's context node as XSLT's current node.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt">
             <pattern>
               <rule context="item">
                 <let name="mine" value="string(current()/@k)"/>
                 <assert test="$mine = 'ok'" subject="current()/@k" diagnostics="d1">
                   <name path="current()"/> has k=<value-of select="current()/@k"/>
                 </assert>
               </rule>
             </pattern>
             <diagnostics>
               <diagnostic id="d1">k is <value-of select="current()/@k"/></diagnostic>
             </diagnostics>
           </schema>"#,
        None,
    )?;

    assert!(
        compiled
            .validate(r#"<list><item k="ok"/></list>"#)?
            .is_valid()
    );

    let report = compiled.validate(r#"<list><item k="bad"/></list>"#)?;
    let failure = report.failed_asserts().next().expect("one failure");
    assert_eq!(failure.message.trim(), "item has k=bad");
    assert_eq!(failure.location, "/list[1]/item[1]/@k");
    assert_eq!(failure.diagnostics, vec!["k is bad".to_owned()]);
    Ok(())
}

#[test]
fn issue_6_current_in_a_global_let_is_the_document_node() -> TestResult {
    // A `let` outside a rule is evaluated on the document node, which is therefore also what
    // `current()` is there; only a rule-level `let` sees the rule's context node.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt">
             <let name="from_schema" value="count(current()/*)"/>
             <pattern>
               <let name="from_pattern" value="count(current()/*)"/>
               <rule context="item">
                 <let name="from_rule" value="name(current())"/>
                 <report test="true()">schema=<value-of select="$from_schema"/> pattern=<value-of select="$from_pattern"/> rule=<value-of select="$from_rule"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<list><item/></list>")?;
    let fired = report.successful_reports().next().expect("one report");
    assert_eq!(fired.message, "schema=1 pattern=1 rule=item");
    Ok(())
}

#[test]
fn issue_6_current_is_not_available_under_the_xpath_only_bindings() {
    for binding in [
        "xpath", "xpath2", "xpath20", "xpath3", "xpath30", "xpath31", "xpath3.1",
    ] {
        let error = Schematron::compile(&current_schema(Some(binding)), None)
            .expect_err("`current()` is an XSLT function, not an XPath one");
        assert_eq!(
            compile_error_code(&error),
            Some(XPathErrorCode::Xpst0017),
            "queryBinding={binding}"
        );
    }
}

#[test]
fn issue_6_current_is_rejected_in_an_xslt_1_0_rule_context() {
    // Under `xslt` a rule's `context` is an XSLT 1.0 pattern, and XSLT 1.0 §12.4 makes it an
    // error to use the current function in a pattern. (`xslt2` and `xslt3` allow it, as the node
    // being matched: see `tests/rule_context_patterns.rs`.)
    let error = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt">
             <pattern><rule context="item[@k = current()/@k]"><assert test="true()">m</assert></rule></pattern>
           </schema>"#,
        None,
    )
    .expect_err("XSLT 1.0 forbids `current()` in a pattern");
    assert_eq!(compile_error_code(&error), Some(XPathErrorCode::Xpst0017));
}

// --- cool-japan/oxixml#6, part 2: only a rule-level `let` uses the rule's context -------------

#[test]
fn issue_6_pattern_level_let_is_evaluated_on_the_document_root() -> TestResult {
    // The reporter's schema, verbatim: on `<list><item/></list>` the pattern's `count(*)` counts
    // the *root's* children (1), not the firing `item`'s (0).
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt">
             <pattern><let name="n" value="count(*)"/>
               <rule context="item"><assert test="$n = 1">n is <value-of select="$n"/></assert></rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<list><item/></list>")?;
    assert!(
        report.is_valid(),
        "expected no finding, got {:?}",
        report
            .failed_asserts()
            .map(|check| check.message.as_str())
            .collect::<Vec<_>>()
    );

    // The same expression in a *rule* keeps the rule's context: it counts the `item`'s children.
    let in_rule = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt">
             <pattern>
               <rule context="item">
                 <let name="n" value="count(*)"/>
                 <assert test="$n = 1">n is <value-of select="$n"/></assert>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = in_rule.validate("<list><item/></list>")?;
    let failure = report.failed_asserts().next().expect("one failure");
    assert_eq!(failure.message, "n is 0");
    Ok(())
}

#[test]
fn issue_6_pattern_level_let_is_the_same_for_every_firing() -> TestResult {
    // `name(.)` is the empty string on the document node and `item` on the firing node, so the
    // value tells which one the `let` was evaluated on.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern>
               <let name="ctx" value="concat('[', name(.), ']')"/>
               <rule context="item">
                 <report test="true()">ctx=<value-of select="$ctx"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<list><item/><item/><item/></list>")?;
    let messages: Vec<_> = report
        .successful_reports()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(messages, ["ctx=[]", "ctx=[]", "ctx=[]"]);
    Ok(())
}

#[test]
fn issue_6_a_rule_level_let_is_still_evaluated_on_the_rule_context_node() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern>
               <rule context="item">
                 <let name="k" value="@k"/>
                 <report test="true()">k=<value-of select="$k"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate(r#"<list><item k="a"/><item k="b"/></list>"#)?;
    let messages: Vec<_> = report
        .successful_reports()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(messages, ["k=a", "k=b"]);
    Ok(())
}

#[test]
fn issue_6_a_let_spliced_in_by_extends_is_a_rule_level_let() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern>
               <rule abstract="true" id="keyed">
                 <let name="k" value="@k"/>
               </rule>
               <rule context="item">
                 <extends rule="keyed"/>
                 <report test="true()">k=<value-of select="$k"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate(r#"<list><item k="a"/><item k="b"/></list>"#)?;
    let messages: Vec<_> = report
        .successful_reports()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(messages, ["k=a", "k=b"]);
    Ok(())
}

#[test]
fn issue_6_pattern_level_let_may_refer_to_a_schema_level_let() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <let name="base" value="count(//item)"/>
             <pattern>
               <let name="double" value="$base * 2"/>
               <rule context="item">
                 <report test="true()">double=<value-of select="$double"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<list><item/><item/><item/></list>")?;
    assert!(
        report
            .successful_reports()
            .all(|check| check.message == "double=6")
    );
    assert_eq!(report.successful_reports().count(), 3);
    Ok(())
}

#[test]
fn issue_6_pattern_level_let_may_refer_to_an_earlier_pattern_level_let() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern>
               <let name="first" value="count(//item)"/>
               <let name="second" value="$first + 1"/>
               <rule context="item">
                 <let name="third" value="$second + 1"/>
                 <report test="true()">third=<value-of select="$third"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<list><item/><item/><item/></list>")?;
    let fired = report.successful_reports().next().expect("a report");
    assert_eq!(fired.message, "third=5");
    Ok(())
}

#[test]
fn issue_6_pattern_level_let_survives_abstract_pattern_instantiation() -> TestResult {
    // The abstract pattern's `let` is parameterised textually, then evaluated like any other
    // pattern-level `let`: once, on the document root.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern abstract="true" id="counted">
               <let name="total" value="count(//$element)"/>
               <let name="kids" value="count(*)"/>
               <rule context="$element">
                 <report test="true()">total=<value-of select="$total"/> kids=<value-of select="$kids"/></report>
               </rule>
             </pattern>
             <pattern is-a="counted" id="counted-items">
               <param name="element" value="item"/>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<list><item/><item/></list>")?;
    let messages: Vec<_> = report
        .successful_reports()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(messages, ["total=2 kids=1", "total=2 kids=1"]);
    Ok(())
}

#[test]
fn issue_6_phase_level_let_is_evaluated_on_the_document_root_when_its_phase_is_active() -> TestResult
{
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
        <phase id="first">
          <let name="kids" value="count(*)"/>
          <active pattern="p"/>
        </phase>
        <phase id="second">
          <let name="kids" value="'the other phase'"/>
          <active pattern="p"/>
        </phase>
        <pattern id="p">
          <rule context="item">
            <report test="true()">kids=<value-of select="$kids"/></report>
          </rule>
        </pattern>
      </schema>"#;
    let document = "<list><item/></list>";

    // `count(*)` on the document node is 1; on the firing `item` it would be 0.
    let first = Schematron::compile(schema, Some("first"))?.validate(document)?;
    assert_eq!(
        first
            .successful_reports()
            .next()
            .map(|c| c.message.as_str()),
        Some("kids=1")
    );

    // Only the active phase's `let` is in scope.
    let second = Schematron::compile(schema, Some("second"))?.validate(document)?;
    assert_eq!(
        second
            .successful_reports()
            .next()
            .map(|c| c.message.as_str()),
        Some("kids=the other phase")
    );
    Ok(())
}

#[test]
fn issue_6_pattern_level_let_may_refer_to_a_phase_level_let() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" defaultPhase="only">
             <phase id="only">
               <let name="items" value="count(//item)"/>
               <active pattern="p"/>
             </phase>
             <pattern id="p">
               <let name="next" value="$items + 1"/>
               <rule context="item">
                 <report test="true()">next=<value-of select="$next"/></report>
               </rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate("<list><item/><item/></list>")?;
    assert!(
        report
            .successful_reports()
            .all(|check| check.message == "next=3")
    );
    assert_eq!(report.successful_reports().count(), 2);
    Ok(())
}

#[test]
fn issue_6_pattern_level_let_is_evaluated_only_for_a_pattern_that_fires() -> TestResult {
    // `xs:integer('abc')` is a dynamic error (FORG0001). The pattern's rules match nothing in
    // the document, so its `let` is never needed, and never raises it.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt2">
             <pattern>
               <let name="broken" value="xs:integer('abc')"/>
               <rule context="absent"><report test="$broken">never</report></rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    assert!(compiled.validate("<list><item/></list>")?.is_valid());
    Ok(())
}

/// Documents by IRI.
#[derive(Debug)]
struct Library(HashMap<&'static str, Tree>);

impl DocumentResolver for Library {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.0.get(uri).map(Tree::root)
    }
}

fn library(documents: &[(&'static str, &str)]) -> Result<Arc<Library>, Box<dyn std::error::Error>> {
    documents
        .iter()
        .map(|&(uri, text)| Ok((uri, Tree::parse_str(text)?)))
        .collect::<Result<_, Box<dyn std::error::Error>>>()
        .map(|documents| Arc::new(Library(documents)))
}

/// ISO/IEC 19757-3:2016: the `documents` attribute of a pattern gives the IRIs of the documents
/// its rules apply to.
#[test]
fn a_pattern_with_documents_applies_to_each_of_them() -> Result<(), Box<dyn std::error::Error>> {
    let schema = |binding: &str| {
        format!(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="{binding}">
                 <let name="limit" value="/book/@limit"/>
                 <pattern id="chapters" documents="/book/chapter/@href">
                   <let name="parts" value="count(/book/chapter)"/>
                   <rule context="para[@n &gt; $limit]">
                     <report test="true()">para <value-of select="@n"/> of <value-of select="/*/@name"/>, <value-of select="$parts"/> chapters</report>
                   </rule>
                 </pattern>
                 <pattern id="book"><rule context="para"><report test="true()">in the book</report></rule></pattern>
               </schema>"#
        )
    };
    let documents = library(&[
        ("one.xml", r#"<c name="one"><para n="1"/><para n="3"/></c>"#),
        ("two.xml", r#"<c name="two"><para n="4"/></c>"#),
    ])?;
    let book =
        r#"<book limit="2"><chapter href="two.xml"/><chapter href="one.xml"/><para n="9"/></book>"#;
    for binding in ["xslt", "xslt2", "xslt3", "xpath", "xpath31"] {
        let compiled = Schematron::compile(&schema(binding), None)?
            .with_document_resolver(Arc::clone(&documents) as Arc<dyn DocumentResolver>);
        let report = compiled.validate(book)?;
        let found: Vec<(Option<&str>, &str, &str)> = report
            .active_patterns
            .iter()
            .flat_map(|pattern| {
                pattern
                    .fired_rules
                    .iter()
                    .flat_map(|rule| &rule.checks)
                    .map(|check| {
                        (
                            pattern.document.as_deref(),
                            check.location.as_str(),
                            check.message.as_str(),
                        )
                    })
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    Some("two.xml"),
                    "/c[1]/para[1]",
                    "para 4 of two, 2 chapters"
                ),
                (
                    Some("one.xml"),
                    "/c[1]/para[2]",
                    "para 3 of one, 2 chapters"
                ),
                (None, "/book[1]/para[1]", "in the book"),
            ],
            "{binding}"
        );
        let svrl = report.to_svrl();
        assert!(
            svrl.contains(r#"<svrl:active-pattern id="chapters" documents="two.xml">"#),
            "{svrl}"
        );
    }
    Ok(())
}

#[test]
fn the_documents_of_an_abstract_pattern_take_its_parameters()
-> Result<(), Box<dyn std::error::Error>> {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern id="base" abstract="true" documents="$where">
               <rule context="a"><assert test="b">no b</assert></rule>
             </pattern>
             <pattern id="p" is-a="base"><param name="where" value="//link"/></pattern>
           </schema>"#,
        None,
    )?
    .with_document_resolver(library(&[("urn:x:a", "<a/>")])?);
    let report = compiled.validate("<r><link>urn:x:a</link></r>")?;
    assert_eq!(report.failed_asserts().count(), 1);
    assert_eq!(report.active_patterns.len(), 1);
    // No document is named, so there is nothing to apply the pattern to.
    let report = compiled.validate("<r/>")?;
    assert!(report.active_patterns.is_empty());
    Ok(())
}

#[test]
fn a_document_of_a_pattern_that_cannot_be_had_is_an_error() -> Result<(), Box<dyn std::error::Error>>
{
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
             <pattern documents="'missing.xml'"><rule context="a"><assert test="b">m</assert></rule></pattern>
           </schema>"#;
    let without = Schematron::compile(schema, None)?;
    let with = without.clone().with_document_resolver(library(&[])?);
    for compiled in [without, with] {
        match compiled.validate("<a/>") {
            Err(SchematronError::Document { uri, .. }) => assert_eq!(uri, "missing.xml"),
            other => return Err(format!("{other:?}").into()),
        }
    }
    Ok(())
}

/// A comparison, arithmetic or a literal is never a node, so a context or an alternative that is
/// one matches nothing in any document.
#[test]
fn a_context_that_can_match_no_node_is_a_warning() -> Result<(), Box<dyn std::error::Error>> {
    let rule = |id: &str, context: &str| {
        format!(r#"<rule id="{id}" context="{context}"><assert test="true()">m</assert></rule>"#)
    };
    let compiled = Schematron::compile(
        &format!(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt2"><pattern id="p">{}{}{}{}{}</pattern></schema>"#,
            rule("r1", "a = 'x'"),
            rule("r2", "a[. = 'x'] | b"),
            rule("r3", "a | 'b' | c | -1"),
            rule("r4", "a | b = 1"),
            rule("r5", "$v | ."),
        )
        .replace("<pattern", r#"<let name="v" value="/a"/><pattern"#),
        None,
    )?;
    let found: Vec<(Option<&str>, &str)> = compiled
        .warnings()
        .iter()
        .map(|warning| (warning.rule_id.as_deref(), warning.alternative.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            (Some("r1"), "a = 'x'"),
            (Some("r3"), "'b'"),
            (Some("r3"), "-1"),
            (Some("r4"), "a | b = 1"),
        ]
    );
    let first = &compiled.warnings()[0];
    assert_eq!(first.pattern_id.as_deref(), Some("p"));
    assert_eq!(
        first.to_string(),
        "`a = 'x'` in the rule context `a = 'x'` matches no node: its value is never a node"
    );
    Ok(())
}
