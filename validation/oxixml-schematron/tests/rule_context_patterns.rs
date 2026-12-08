//! Integration tests for a rule's `context` as the XSLT pattern of the query binding's XSLT
//! version: `current()` and variables in it, what an error raised while matching it means, and the
//! pattern forms beyond a path, through the public API only.

use oxixml_infoset::{ExpandedName, TreeBuilder};
use oxixml_schematron::{Schematron, SchematronError, SchematronReport};
use oxixml_xpath::{XPathError, XPathErrorCode};

type TestResult = Result<(), SchematronError>;

/// The code of the XPath error that failed a schema's compilation.
fn compile_error_code(error: &SchematronError) -> Option<XPathErrorCode> {
    compile_error(error).and_then(XPathError::code)
}

/// The XPath error that failed a schema's compilation.
fn compile_error(error: &SchematronError) -> Option<&XPathError> {
    match error {
        SchematronError::XPath { source, .. } => Some(source),
        _ => None,
    }
}

/// The XPath error that failed a validation.
fn evaluation_error(error: &SchematronError) -> Option<&XPathError> {
    match error {
        SchematronError::Evaluation(source) => Some(source),
        _ => None,
    }
}

// --- `current()` in a rule context: the node being matched under `xslt2` and `xslt3` -----------

/// A schema with one pattern holding `rules`, under `binding`.
fn schema_with_rules(binding: Option<&str>, rules: &str) -> String {
    let attribute = binding
        .map(|value| format!(r#" queryBinding="{value}""#))
        .unwrap_or_default();
    format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{attribute}>
             <pattern>{rules}</pattern>
           </schema>"#
    )
}

/// Where each rule fired, in document order.
fn fired_locations(report: &SchematronReport) -> Vec<&str> {
    report
        .active_patterns
        .iter()
        .flat_map(|pattern| &pattern.fired_rules)
        .map(|rule| rule.location.as_str())
        .collect()
}

/// The canonical use: inside the inner predicate `.` is the inner `item`, while `current()` is the
/// `item` being matched, so the rule fires for exactly the `item`s whose key is duplicated.
const DUPLICATED_KEY_RULE: &str = r#"<rule context="item[count(//item[@k = current()/@k]) &gt; 1]">
       <report test="true()">duplicate <value-of select="@k"/></report>
     </rule>"#;

const KEYED_ITEMS: &str =
    r#"<list><item k="a"/><item k="b"/><item k="a"/><item k="c"/><item k="b"/></list>"#;

#[test]
fn current_in_an_xslt3_rule_context_is_the_node_being_matched() -> TestResult {
    // XSLT 3.0 §20.4.1: "If the current function is used within a pattern, its value is the item
    // that is being matched against the pattern."
    let compiled =
        Schematron::compile(&schema_with_rules(Some("xslt3"), DUPLICATED_KEY_RULE), None)?;

    let report = compiled.validate(KEYED_ITEMS)?;
    assert_eq!(
        fired_locations(&report),
        [
            "/list[1]/item[1]",
            "/list[1]/item[2]",
            "/list[1]/item[3]",
            "/list[1]/item[5]"
        ]
    );
    let messages: Vec<_> = report
        .successful_reports()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(
        messages,
        ["duplicate a", "duplicate b", "duplicate a", "duplicate b"]
    );

    let unique = compiled.validate(r#"<list><item k="a"/><item k="b"/></list>"#)?;
    assert!(fired_locations(&unique).is_empty());
    Ok(())
}

#[test]
fn current_in_an_xslt2_rule_context_is_the_node_being_matched() -> TestResult {
    // XSLT 2.0 §16.6.1 already allows it: "If the current function is used within a pattern, its
    // value is the node that is being matched against the pattern." (`XTSE1060` is the error for
    // `current-group()` in a pattern, §14.1, not for `current()`.)
    let compiled =
        Schematron::compile(&schema_with_rules(Some("xslt2"), DUPLICATED_KEY_RULE), None)?;
    let report = compiled.validate(KEYED_ITEMS)?;
    assert_eq!(
        fired_locations(&report),
        [
            "/list[1]/item[1]",
            "/list[1]/item[2]",
            "/list[1]/item[3]",
            "/list[1]/item[5]"
        ]
    );
    Ok(())
}

#[test]
fn current_in_a_rule_context_and_in_its_assertions_name_the_same_node() -> TestResult {
    // In the context `current()` is the node being matched; in the rule's `let`, `assert`,
    // `report` and `value-of` it is the rule's context node. For a node the rule fires on, the two
    // are the same node.
    let compiled = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="item[count(//item[@k = current()/@k]) &gt; 1]">
                 <let name="twins" value="//item[@k = current()/@k][not(. is current())]"/>
                 <assert test="current() is .">current() moved</assert>
                 <assert test="current()/@k != 'a'">key <value-of select="current()/@k"/> is reserved</assert>
                 <report test="count($twins) = 1">item <value-of select="count(current()/preceding-sibling::item) + 1"/> has its twin at <value-of select="count($twins/preceding-sibling::item) + 1"/></report>
               </rule>"#,
        ),
        None,
    )?;
    let report = compiled
        .validate(r#"<list><item k="a"/><item k="b"/><item k="a"/><item k="c"/></list>"#)?;

    let failures: Vec<_> = report
        .failed_asserts()
        .map(|check| (check.location.as_str(), check.message.as_str()))
        .collect();
    assert_eq!(
        failures,
        [
            ("/list[1]/item[1]", "key a is reserved"),
            ("/list[1]/item[3]", "key a is reserved")
        ]
    );
    let reports: Vec<_> = report
        .successful_reports()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(
        reports,
        ["item 1 has its twin at 3", "item 3 has its twin at 1"]
    );
    Ok(())
}

#[test]
fn current_in_a_rule_context_is_rejected_under_the_xslt_1_0_bindings() {
    // XSLT 1.0 §12.4: "It is an error to use the current function in a pattern." XSLT 1.0 names no
    // error codes, so the code is the one the pattern's static context gives an unknown function,
    // `XPST0017`; the message says why.
    for (binding, named) in [
        (None, "default `xslt`"),
        (Some("xslt"), "`xslt`"),
        (Some("xslt1"), "`xslt1`"),
    ] {
        let error = Schematron::compile(&schema_with_rules(binding, DUPLICATED_KEY_RULE), None)
            .expect_err("XSLT 1.0 forbids `current()` in a pattern");
        let SchematronError::XPath { expression, source } = &error else {
            panic!("expected an XPath compile error, got {error:?}");
        };
        assert_eq!(source.code(), Some(XPathErrorCode::Xpst0017), "{binding:?}");
        // The context as written, which is what is checked before it is rewritten.
        assert_eq!(expression, "item[count(//item[@k = current()/@k]) > 1]");
        // The offset of the call, in the expression the error quotes.
        assert_eq!(source.offset(), expression.find("current"), "{binding:?}");
        let message = source.message();
        assert!(
            message.contains(&format!("under the {named} query binding")),
            "{message}"
        );
        assert!(message.contains("XSLT 1.0 §12.4"), "{message}");
        assert!(
            message.contains("an error to use the current function in a pattern"),
            "{message}"
        );
        assert!(
            message.contains("`xslt2` and `xslt3` bindings allow it"),
            "{message}"
        );
    }
}

#[test]
fn current_in_a_rule_context_is_unknown_under_the_xpath_only_bindings() {
    // No `current()` anywhere: the engine's own error for an unknown function stands.
    for binding in ["xpath", "xpath2", "xpath3", "xpath31"] {
        let error =
            Schematron::compile(&schema_with_rules(Some(binding), DUPLICATED_KEY_RULE), None)
                .expect_err("`current()` is an XSLT function, not an XPath one");
        assert_eq!(
            compile_error_code(&error),
            Some(XPathErrorCode::Xpst0017),
            "queryBinding={binding}"
        );
        assert!(
            !error.to_string().contains("XSLT 1.0"),
            "queryBinding={binding}: {error}"
        );
    }
}

#[test]
fn a_rule_context_without_current_matches_the_same_nodes_under_every_binding() -> TestResult {
    let rules =
        r#"<rule context="item[@k = 'a'] | note"><report test="true()">seen</report></rule>"#;
    let document = r#"<list><item k="a"/><item k="b"/><note/><item k="a"/></list>"#;
    for binding in [
        None,
        Some("xslt"),
        Some("xslt2"),
        Some("xslt3"),
        Some("xpath31"),
    ] {
        let compiled = Schematron::compile(&schema_with_rules(binding, rules), None)?;
        let report = compiled.validate(document)?;
        assert_eq!(
            fired_locations(&report),
            ["/list[1]/item[1]", "/list[1]/note[1]", "/list[1]/item[3]"],
            "queryBinding={binding:?}"
        );
    }
    Ok(())
}

#[test]
fn current_in_a_positional_rule_context_counts_positions_per_parent() -> TestResult {
    let document = r#"<r>
        <list><item k="a"/><item k="b"/><item k="a"/></list>
        <list><item k="c"/><item k="a"/></list>
      </r>"#;

    // The second `item` of its parent, if its key occurs more than once in the document.
    let second = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="item[2][count(//item[@k = current()/@k]) &gt; 1]">
                 <report test="true()">second</report>
               </rule>"#,
        ),
        None,
    )?;
    assert_eq!(
        fired_locations(&second.validate(document)?),
        ["/r[1]/list[2]/item[2]"]
    );

    // The first `item` of its parent with the key of the node being matched: the first occurrence
    // of each key within each parent.
    let first_of_its_key = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="item[@k = current()/@k][1]">
                 <report test="true()">first</report>
               </rule>"#,
        ),
        None,
    )?;
    assert_eq!(
        fired_locations(&first_of_its_key.validate(document)?),
        [
            "/r[1]/list[1]/item[1]",
            "/r[1]/list[1]/item[2]",
            "/r[1]/list[2]/item[1]",
            "/r[1]/list[2]/item[2]"
        ]
    );
    Ok(())
}

#[test]
fn a_rule_context_unions_a_current_alternative_with_a_plain_one() -> TestResult {
    let compiled = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="item[count(//item[@k = current()/@k]) &gt; 1] | note">
                 <report test="true()">seen</report>
               </rule>"#,
        ),
        None,
    )?;
    let report = compiled
        .validate(r#"<list><item k="a"/><note/><item k="b"/><item k="a"/><note/></list>"#)?;
    assert_eq!(
        fired_locations(&report),
        [
            "/list[1]/item[1]",
            "/list[1]/note[1]",
            "/list[1]/item[3]",
            "/list[1]/note[2]"
        ]
    );
    Ok(())
}

#[test]
fn current_in_an_attribute_rule_context_is_the_attribute_being_matched() -> TestResult {
    let compiled = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="@k[count(//@k[. = current()]) &gt; 1]">
                 <report test="true()">shared <value-of select="."/></report>
               </rule>"#,
        ),
        None,
    )?;
    let report = compiled.validate(KEYED_ITEMS)?;
    let reports: Vec<_> = report
        .successful_reports()
        .map(|check| (check.location.as_str(), check.message.as_str()))
        .collect();
    assert_eq!(
        reports,
        [
            ("/list[1]/item[1]/@k", "shared a"),
            ("/list[1]/item[2]/@k", "shared b"),
            ("/list[1]/item[3]/@k", "shared a"),
            ("/list[1]/item[5]/@k", "shared b")
        ]
    );
    Ok(())
}

#[test]
fn current_in_an_abstract_pattern_rule_context_survives_param_substitution() -> TestResult {
    // The parameters are substituted into the context's text before it is compiled.
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt3">
             <pattern abstract="true" id="unique">
               <rule context="$element[count(//$element[@$key = current()/@$key]) &gt; 1]">
                 <report test="true()">duplicate <name/> <value-of select="@$key"/></report>
               </rule>
             </pattern>
             <pattern is-a="unique" id="unique-items">
               <param name="element" value="item"/>
               <param name="key" value="k"/>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate(KEYED_ITEMS)?;
    let messages: Vec<_> = report
        .successful_reports()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            "duplicate item a",
            "duplicate item b",
            "duplicate item a",
            "duplicate item b"
        ]
    );
    Ok(())
}

#[test]
fn a_rule_context_with_current_still_gives_each_node_to_the_first_rule_that_matches_it()
-> TestResult {
    // A `current()` rule first: the duplicated `item`s are its, the rest fall to the plain rule.
    let current_first = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="item[count(//item[@k = current()/@k]) &gt; 1]"><report test="true()">duplicate</report></rule>
               <rule context="item"><report test="true()">single</report></rule>"#,
        ),
        None,
    )?;
    let messages: Vec<_> = current_first
        .validate(KEYED_ITEMS)?
        .successful_reports()
        .map(|check| check.message.clone())
        .collect();
    assert_eq!(
        messages,
        ["duplicate", "duplicate", "duplicate", "single", "duplicate"]
    );

    // A plain rule first: what it matched is no longer the `current()` rule's to take.
    let plain_first = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="item[@k = 'a']"><report test="true()">a</report></rule>
               <rule context="item[count(//item[@k = current()/@k]) &gt; 1]"><report test="true()">duplicate</report></rule>"#,
        ),
        None,
    )?;
    let messages: Vec<_> = plain_first
        .validate(KEYED_ITEMS)?
        .successful_reports()
        .map(|check| check.message.clone())
        .collect();
    assert_eq!(messages, ["a", "duplicate", "a", "duplicate"]);
    Ok(())
}

#[test]
fn a_rule_context_with_current_works_with_lets_and_phases() -> TestResult {
    let compiled = Schematron::compile(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt3" defaultPhase="keys">
             <let name="most" value="1"/>
             <phase id="keys"><active pattern="duplicates"/></phase>
             <phase id="other"><active pattern="unused"/></phase>
             <pattern id="duplicates">
               <let name="total" value="count(//item)"/>
               <rule context="item[count(//item[@k = current()/@k]) &gt; 1]">
                 <let name="uses" value="count(//item[@k = current()/@k])"/>
                 <assert test="$uses &lt;= $most">key <value-of select="@k"/> used <value-of select="$uses"/> of <value-of select="$total"/> times</assert>
               </rule>
             </pattern>
             <pattern id="unused">
               <rule context="item"><report test="true()">unused</report></rule>
             </pattern>
           </schema>"#,
        None,
    )?;
    let report = compiled.validate(KEYED_ITEMS)?;
    assert_eq!(report.phase.as_deref(), Some("keys"));
    let messages: Vec<_> = report
        .failed_asserts()
        .map(|check| check.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            "key a used 2 of 5 times",
            "key b used 2 of 5 times",
            "key a used 2 of 5 times",
            "key b used 2 of 5 times"
        ]
    );
    assert_eq!(report.successful_reports().count(), 0);
    Ok(())
}

#[test]
fn a_rule_context_with_current_matches_every_duplicate_of_a_larger_document() -> TestResult {
    // The canonical pattern is matched right to left: its predicate is evaluated once per `item`,
    // as the same test written as an assertion would be, rather than once per pair of `item`s.
    let mut document = String::from("<list>");
    for index in 0..300 {
        document.push_str(&format!(r#"<item k="{}"/>"#, index % 200));
    }
    document.push_str("</list>");
    let compiled =
        Schematron::compile(&schema_with_rules(Some("xslt3"), DUPLICATED_KEY_RULE), None)?;
    let report = compiled.validate(&document)?;
    // Keys 0 to 99 occur twice, the other hundred once.
    let fired = fired_locations(&report);
    assert_eq!(fired.len(), 200);
    assert_eq!(fired.first().copied(), Some("/list[1]/item[1]"));
    assert_eq!(fired.get(100).copied(), Some("/list[1]/item[201]"));
    Ok(())
}

/// Where each rule fired, in document order, with the rule's context.
fn firings(report: &SchematronReport) -> Vec<(&str, &str)> {
    report
        .active_patterns
        .iter()
        .flat_map(|pattern| &pattern.fired_rules)
        .map(|rule| (rule.location.as_str(), rule.context.as_str()))
        .collect()
}

// --- variables in a rule context ---------------------------------------------------------------

/// The three ways the Schematron conformance suite's `rule-context-variable-01`, `-02` and `-03`
/// put a variable in scope for a rule context — a pattern's, a phase's and the schema's `let` —
/// each with the phase to compile under; `None` stands for the binding.
fn rule_context_variable_cases() -> [(&'static str, String, Option<&'static str>); 3] {
    let rules = r#"<sch:rule context="*[local-name() = $local-name]"><sch:assert test="true()"/></sch:rule>
                   <sch:rule context="*"><sch:assert test="false()"/></sch:rule>"#;
    [
        (
            "pattern",
            format!(
                r#"<sch:schema xmlns:sch="http://purl.oclc.org/dsdl/schematron" BINDING>
                     <sch:pattern><sch:let name="local-name" value="'document'"/>{rules}</sch:pattern>
                   </sch:schema>"#
            ),
            None,
        ),
        (
            "phase",
            format!(
                r#"<sch:schema xmlns:sch="http://purl.oclc.org/dsdl/schematron" BINDING>
                     <sch:phase id="phase"><sch:let name="local-name" value="'document'"/><sch:active pattern="pattern"/></sch:phase>
                     <sch:pattern id="pattern">{rules}</sch:pattern>
                   </sch:schema>"#
            ),
            Some("phase"),
        ),
        (
            "schema",
            format!(
                r#"<sch:schema xmlns:sch="http://purl.oclc.org/dsdl/schematron" BINDING>
                     <sch:let name="local-name" value="'document'"/>
                     <sch:pattern>{rules}</sch:pattern>
                   </sch:schema>"#
            ),
            None,
        ),
    ]
}

fn with_binding(schema: &str, binding: Option<&str>) -> String {
    schema.replace(
        "BINDING",
        &binding
            .map(|value| format!(r#"queryBinding="{value}""#))
            .unwrap_or_default(),
    )
}

/// Every binding: the default, the XSLT bindings and the XPath-only ones.
const EVERY_BINDING: [Option<&str>; 9] = [
    None,
    Some("xslt"),
    Some("xslt1"),
    Some("xslt2"),
    Some("xslt3"),
    Some("xpath"),
    Some("xpath2"),
    Some("xpath3"),
    Some("xpath31"),
];

#[test]
fn a_rule_context_refers_to_a_pattern_a_phase_or_a_schema_variable() -> TestResult {
    // ISO/IEC 19757-3 §5.4.5: the `let`s of the schema, of the active phase and of the pattern
    // are in scope for the pattern's rules — their contexts included, under every binding.
    for binding in EVERY_BINDING {
        for (scope, schema, phase) in rule_context_variable_cases() {
            let compiled = Schematron::compile(&with_binding(&schema, binding), phase)?;
            let report = compiled.validate("<document/>")?;
            assert!(report.is_valid(), "{scope} variable under {binding:?}");
            assert_eq!(
                firings(&report),
                [("/document[1]", "*[local-name() = $local-name]")],
                "{scope} variable under {binding:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_rule_context_variable_is_allowed_under_the_xslt_1_0_bindings() -> TestResult {
    // XSLT 1.0 §5.2: "Predicates in a pattern can use arbitrary expressions just like predicates
    // in a location path." Its only bans on a VariableReference are in the `match` attribute of
    // `xsl:template` (§5.3) and the `match` and `use` attributes of `xsl:key` (§12.2); the `count`
    // and `from` patterns of `xsl:number` (§7.7) have none. Its ban on `current()` (§12.4) is on
    // every pattern, and stays.
    let rules = r#"<let name="wanted" value="'a'"/>
                   <rule context="item[@k = $wanted]"><report test="true()">wanted</report></rule>"#;
    for binding in [None, Some("xslt"), Some("xslt1")] {
        let report =
            Schematron::compile(&schema_with_rules(binding, rules), None)?.validate(KEYED_ITEMS)?;
        assert_eq!(
            fired_locations(&report),
            ["/list[1]/item[1]", "/list[1]/item[3]"],
            "{binding:?}"
        );
        let with_current = rules.replace("$wanted", "current()/@k");
        let error = Schematron::compile(&schema_with_rules(binding, &with_current), None)
            .expect_err("XSLT 1.0 §12.4 forbids `current()` in a pattern");
        assert_eq!(
            compile_error_code(&error),
            Some(XPathErrorCode::Xpst0017),
            "{binding:?}"
        );
    }
    Ok(())
}

#[test]
fn an_undefined_rule_context_variable_is_a_compile_error() {
    // The conformance suite's `let-reference-undefined-01`, under every binding: once at compile
    // time, rather than when a document is validated, with the reason.
    let schema = r#"<sch:schema xmlns:sch="http://purl.oclc.org/dsdl/schematron" BINDING>
                      <sch:pattern>
                        <sch:rule context="*[local-name() = $localname]"><sch:assert test="true()"/></sch:rule>
                      </sch:pattern>
                    </sch:schema>"#;
    for binding in EVERY_BINDING {
        let error = Schematron::compile(&with_binding(schema, binding), None)
            .expect_err("no `let` named `localname`");
        let source = compile_error(&error).expect("an XPath compile error");
        assert_eq!(source.code(), Some(XPathErrorCode::Xpst0008), "{binding:?}");
        let message = source.message();
        assert!(message.contains("`$localname`"), "{binding:?}: {message}");
        assert!(
            message.contains("a rule context sees the `let`s of the schema"),
            "{binding:?}: {message}"
        );
    }
}

#[test]
fn a_rule_context_does_not_see_its_rule_s_own_lets() {
    // A rule's own `let`s are evaluated with its context node in focus, so its context, which
    // decides what that node is, cannot see them.
    let error = Schematron::compile(
        &schema_with_rules(
            Some("xslt3"),
            r#"<rule context="item[@k = $wanted]"><let name="wanted" value="'a'"/><assert test="true()"/></rule>"#,
        ),
        None,
    )
    .expect_err("a rule's own `let` in its context");
    let source = compile_error(&error).expect("an XPath compile error");
    assert_eq!(source.code(), Some(XPathErrorCode::Xpst0008));
    assert!(
        source.message().contains("not those of its rule"),
        "{}",
        source.message()
    );
}

#[test]
fn a_rule_context_variable_follows_let_dependencies_and_the_active_phase() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt3">
          <let name="stem" value="'it'"/>
          <phase id="items"><let name="name" value="concat($stem, 'em')"/><active pattern="p"/></phase>
          <pattern id="p">
            <let name="wanted" value="$name"/>
            <rule context="*[local-name() = $wanted]"><report test="true()">found</report></rule>
          </pattern>
        </schema>"#;
    let report = Schematron::compile(schema, Some("items"))?
        .validate("<list><item/><note/><item/></list>")?;
    assert_eq!(
        fired_locations(&report),
        ["/list[1]/item[1]", "/list[1]/item[2]"]
    );
    // Without the phase, its `let` is not in scope for a context.
    let direct = schema.replace("$wanted]", "$name]");
    Schematron::compile(&direct, Some("items"))?;
    let error = Schematron::compile(&direct, None).expect_err("`$name` is the phase's");
    assert_eq!(compile_error_code(&error), Some(XPathErrorCode::Xpst0008));
    Ok(())
}

#[test]
fn a_rule_context_sees_an_instantiated_abstract_pattern_s_lets() -> TestResult {
    let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt3">
          <pattern abstract="true" id="keyed">
            <let name="wanted" value="'$key'"/>
            <rule context="$element[@k = $wanted]"><report test="true()">keyed</report></rule>
          </pattern>
          <pattern is-a="keyed" id="items"><param name="element" value="item"/><param name="key" value="a"/></pattern>
        </schema>"#;
    let report = Schematron::compile(schema, None)?
        .validate(r#"<list><item k="a"/><item k="b"/><note k="a"/><item k="a"/></list>"#)?;
    assert_eq!(
        firings(&report),
        [
            ("/list[1]/item[1]", "item[@k = $wanted]"),
            ("/list[1]/item[3]", "item[@k = $wanted]")
        ]
    );
    Ok(())
}

#[test]
fn a_rooted_variable_pattern_matches_the_nodes_of_the_variable() -> TestResult {
    // XSLT 3.0 §5.5.1: "$xyz matches any node that is present in the value of the variable
    // $xyz", and "$xyz//* matches any element that is a descendant of" one.
    let document = r#"<list><item k="a"><sub/></item><item k="b"><sub/></item><item k="a"><sub><sub/></sub></item></list>"#;
    for (binding, context, expected) in [
        (
            Some("xslt3"),
            "$keyed",
            &["/list[1]/item[1]", "/list[1]/item[3]"][..],
        ),
        (
            Some("xslt3"),
            "$keyed/sub",
            &["/list[1]/item[1]/sub[1]", "/list[1]/item[3]/sub[1]"][..],
        ),
        (
            Some("xslt3"),
            "$keyed//sub",
            &[
                "/list[1]/item[1]/sub[1]",
                "/list[1]/item[3]/sub[1]",
                "/list[1]/item[3]/sub[1]/sub[1]",
            ][..],
        ),
        (
            Some("xslt3"),
            "$keyed[. is current()]",
            &["/list[1]/item[1]", "/list[1]/item[3]"][..],
        ),
        // XSLT 1.0 and 2.0 have no pattern that starts with a variable — XSLT 1.0 §5.2's
        // `IdKeyPattern` is only `id(Literal)` or `key(Literal, Literal)` — but one is evaluated
        // as written under their bindings too, as under the XPath-only ones.
        (
            None,
            "$keyed",
            &["/list[1]/item[1]", "/list[1]/item[3]"][..],
        ),
        (
            Some("xslt"),
            "$keyed//sub",
            &[
                "/list[1]/item[1]/sub[1]",
                "/list[1]/item[3]/sub[1]",
                "/list[1]/item[3]/sub[1]/sub[1]",
            ][..],
        ),
        (
            Some("xslt1"),
            "$keyed/sub | item[@k = 'b']",
            &[
                "/list[1]/item[1]/sub[1]",
                "/list[1]/item[2]",
                "/list[1]/item[3]/sub[1]",
            ][..],
        ),
        (
            Some("xslt2"),
            "$keyed/sub",
            &["/list[1]/item[1]/sub[1]", "/list[1]/item[3]/sub[1]"][..],
        ),
        (
            Some("xpath"),
            "$keyed/sub",
            &["/list[1]/item[1]/sub[1]", "/list[1]/item[3]/sub[1]"][..],
        ),
        (
            Some("xpath31"),
            "$keyed",
            &["/list[1]/item[1]", "/list[1]/item[3]"][..],
        ),
    ] {
        let rules = format!(
            r#"<let name="keyed" value="//item[@k = 'a']"/>
               <rule context="{context}"><report test="true()">keyed</report></rule>"#
        );
        let report =
            Schematron::compile(&schema_with_rules(binding, &rules), None)?.validate(document)?;
        assert_eq!(
            fired_locations(&report),
            expected,
            "{context} under {binding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_rule_context_with_a_variable_and_current_matches_node_by_node() -> TestResult {
    let rules = r#"<let name="k" value="'b'"/>
                   <rule context="item[@k = $k][count(//item[@k = current()/@k]) &gt; 1]"><report test="true()">dup</report></rule>"#;
    let report = Schematron::compile(&schema_with_rules(Some("xslt3"), rules), None)?
        .validate(KEYED_ITEMS)?;
    assert_eq!(
        fired_locations(&report),
        ["/list[1]/item[2]", "/list[1]/item[5]"]
    );
    Ok(())
}

#[test]
fn a_pattern_s_lets_are_evaluated_before_matching_when_a_context_refers_to_them() -> TestResult {
    // The pattern's second `let` fails whenever it is evaluated.
    let lets = r#"<let name="k" value="'a'"/><let name="broken" value="xs:integer('x')"/>"#;
    // Its rules match nothing here, and their contexts do not refer to its `let`s, so the pattern
    // does not fire and its `let`s are never evaluated.
    let quiet = format!(r#"{lets}<rule context="item"><report test="$k">k</report></rule>"#);
    let compiled = Schematron::compile(&schema_with_rules(Some("xslt3"), &quiet), None)?;
    assert!(compiled.validate("<list/>")?.is_valid());
    // A context that refers to one needs them before anything is matched.
    let needed =
        format!(r#"{lets}<rule context="item[@k = $k]"><report test="true()">k</report></rule>"#);
    let compiled = Schematron::compile(&schema_with_rules(Some("xslt3"), &needed), None)?;
    let error = compiled
        .validate("<list/>")
        .expect_err("the broken `let` is evaluated");
    assert!(evaluation_error(&error).is_some(), "{error}");
    Ok(())
}

#[test]
fn an_undefined_variable_in_an_assertion_still_fails_only_when_it_is_evaluated() -> TestResult {
    // An assertion compiles with any variable, since which `let`s are bound is only settled when
    // it is evaluated (the conformance suite's `let-reference-undefined-02`).
    let compiled = Schematron::compile(
        r#"<sch:schema xmlns:sch="http://purl.oclc.org/dsdl/schematron">
             <sch:pattern><sch:rule context="element"><sch:assert test="$variable = 1"/></sch:rule></sch:pattern>
           </sch:schema>"#,
        None,
    )?;
    let error = compiled
        .validate("<element/>")
        .expect_err("`$variable` is not bound");
    assert_eq!(
        evaluation_error(&error).and_then(XPathError::code),
        Some(XPathErrorCode::Xpst0008)
    );
    assert!(compiled.validate("<other/>")?.is_valid());
    Ok(())
}

// --- `current()` through a function item -------------------------------------------------------

#[test]
fn current_called_through_a_function_item_is_xtde1360() -> TestResult {
    // XSLT 3.0 §20.4.1: "When the current is called by means of a dynamic function call (for
    // example, current#0()), it is evaluated as if the context item is absent" — `XTDE1360`.
    for call in [
        "current#0()",
        "function-lookup(xs:QName('fn:current'), 0)()",
        "let $current := current#0 return $current()",
    ] {
        let rules = format!(r#"<rule context="item"><assert test="{call} is .">m</assert></rule>"#);
        let compiled = Schematron::compile(&schema_with_rules(Some("xslt3"), &rules), None)?;
        let error = compiled
            .validate("<list><item/></list>")
            .expect_err("a dynamic call to `current()`");
        let source = evaluation_error(&error).expect("an evaluation error");
        assert_eq!(source.name().local_name(), "XTDE1360", "{call}");
    }
    Ok(())
}

#[test]
fn current_called_by_name_still_names_the_context_node_everywhere() -> TestResult {
    for test in [
        "count(//item[@k = current()/@k]) = 1",
        "(function() { current() })() is .",
        "for-each(1, function($n) { current() }) is .",
        "every $i in //item satisfies ($i is current() or $i/@k != current()/@k)",
    ] {
        let rules = format!(r#"<rule context="item"><assert test="{test}">m</assert></rule>"#);
        let compiled = Schematron::compile(&schema_with_rules(Some("xslt3"), &rules), None)?;
        assert!(
            compiled
                .validate(r#"<list><item k="a"/><item k="b"/></list>"#)?
                .is_valid(),
            "{test}"
        );
    }
    Ok(())
}

#[test]
fn current_called_through_a_function_item_in_a_rule_context_matches_nothing() -> TestResult {
    // Under `xslt3` the `XTDE1360` is an error raised while matching, so no node matches the first
    // rule, and every `item` goes to the second.
    let rules = r#"<rule context="item[current#0() is .]"><report test="true()">first</report></rule>
                   <rule context="item"><report test="true()">second</report></rule>"#;
    let report = Schematron::compile(&schema_with_rules(Some("xslt3"), rules), None)?
        .validate("<list><item/><item/></list>")?;
    assert_eq!(
        firings(&report),
        [("/list[1]/item[1]", "item"), ("/list[1]/item[2]", "item")]
    );
    Ok(())
}

// --- errors raised while matching a rule context ------------------------------------------------

/// Lists with numbered items, one item and one list numbered with something that is not a
/// number.
const NUMBERED: &str = r#"<r><list n="1"><item n="1"/><item n="x"/><item n="3"/></list><list n="y"><item n="4"/></list></r>"#;

#[test]
fn an_error_matching_a_rule_context_drops_the_node_under_xslt2_and_xslt3() -> TestResult {
    // XSLT 3.0 §5.5.4: the item being tested "is treated as not matching the pattern"; XSLT 2.0
    // §5.5.4's optional recovery action is "to treat the pattern as not matching that node". The
    // node the error was raised for goes to the next rule instead.
    let rules = r#"<rule context="item[xs:integer(@n) &gt; 0]"><report test="true()">numbered</report></rule>
                   <rule context="item"><report test="true()">other</report></rule>"#;
    for binding in ["xslt2", "xslt3"] {
        let report = Schematron::compile(&schema_with_rules(Some(binding), rules), None)?
            .validate(NUMBERED)?;
        assert_eq!(
            firings(&report),
            [
                ("/r[1]/list[1]/item[1]", "item[xs:integer(@n) > 0]"),
                ("/r[1]/list[1]/item[2]", "item"),
                ("/r[1]/list[1]/item[3]", "item[xs:integer(@n) > 0]"),
                ("/r[1]/list[2]/item[1]", "item[xs:integer(@n) > 0]"),
            ],
            "{binding}"
        );
    }
    Ok(())
}

#[test]
fn an_error_in_an_earlier_step_drops_the_nodes_below_it() -> TestResult {
    let rules = r#"<rule context="list[xs:integer(@n) &gt; 0]/item"><report test="true()">m</report></rule>"#;
    let report =
        Schematron::compile(&schema_with_rules(Some("xslt3"), rules), None)?.validate(NUMBERED)?;
    assert_eq!(
        fired_locations(&report),
        [
            "/r[1]/list[1]/item[1]",
            "/r[1]/list[1]/item[2]",
            "/r[1]/list[1]/item[3]"
        ]
    );
    Ok(())
}

#[test]
fn an_error_matching_a_rule_context_is_reported_under_the_xpath_only_bindings() -> TestResult {
    let rules =
        r#"<rule context="item[xs:integer(@n) &gt; 0]"><report test="true()">m</report></rule>"#;
    for binding in ["xpath2", "xpath3", "xpath31"] {
        let compiled = Schematron::compile(&schema_with_rules(Some(binding), rules), None)?;
        let error = compiled
            .validate(NUMBERED)
            .expect_err("`n=\"x\"` is no integer");
        assert!(evaluation_error(&error).is_some(), "{binding}: {error}");
    }
    Ok(())
}

#[test]
fn an_error_in_an_assertion_is_still_reported_under_xslt3() -> TestResult {
    let rules = r#"<rule context="item"><assert test="xs:integer(@n) &gt; 0">m</assert></rule>"#;
    let compiled = Schematron::compile(&schema_with_rules(Some("xslt3"), rules), None)?;
    let error = compiled
        .validate(NUMBERED)
        .expect_err("`n=\"x\"` is no integer");
    assert_eq!(
        evaluation_error(&error).map(|source| source.name().local_name().to_owned()),
        Some("FORG0001".to_owned()),
        "{error}"
    );
    Ok(())
}

#[test]
fn a_tree_not_rooted_at_a_document_node_reports_xpdy0050_under_every_binding() -> TestResult {
    // A rule context is matched as a path from the document root, which such a tree does not
    // have; that is reported rather than taken for a node that does not match.
    let mut builder = TreeBuilder::new_element_rooted();
    builder
        .start_element(ExpandedName::new(None::<String>, "item"))?
        .end_element()?;
    let tree = builder.build()?;
    for binding in [None, Some("xslt2"), Some("xslt3"), Some("xpath31")] {
        let compiled = Schematron::compile(
            &schema_with_rules(
                binding,
                r#"<rule context="item"><report test="true()">m</report></rule>"#,
            ),
            None,
        )?;
        let error = compiled
            .validate_tree(&tree)
            .expect_err("no document node to start from");
        assert_eq!(
            evaluation_error(&error).and_then(XPathError::code),
            Some(XPathErrorCode::Xpdy0050),
            "{binding:?}"
        );
    }
    Ok(())
}

// --- predicate patterns and `document-node()` ---------------------------------------------------

#[test]
fn a_predicate_pattern_matches_every_node_its_predicates_keep_under_xslt3() -> TestResult {
    // XSLT 3.0 §5.5.3: a predicate pattern "matches an item J if the XPath expression taking the
    // same form as PP returns a non-empty sequence when evaluated with a singleton focus based on
    // J". Namespace nodes are not visited.
    let document = r#"<r xmlns:p="urn:p" k="a"><item k="a"/><!--c--><item k="b">text</item></r>"#;
    let compile = |context: &str| {
        Schematron::compile(
            &schema_with_rules(
                Some("xslt3"),
                &format!(r#"<rule context="{context}"><report test="true()">m</report></rule>"#),
            ),
            None,
        )
    };
    assert_eq!(
        fired_locations(&compile(".[@k = 'a']")?.validate(document)?),
        ["/r[1]", "/r[1]/item[1]"]
    );
    assert_eq!(
        fired_locations(&compile(".")?.validate(document)?),
        [
            "/",
            "/r[1]",
            "/r[1]/@k",
            "/r[1]/item[1]",
            "/r[1]/item[1]/@k",
            "/r[1]/comment()[1]",
            "/r[1]/item[2]",
            "/r[1]/item[2]/@k",
            "/r[1]/item[2]/text()[1]",
        ]
    );
    Ok(())
}

#[test]
fn dot_is_still_the_root_under_the_other_bindings() -> TestResult {
    for binding in [None, Some("xslt2"), Some("xpath31")] {
        let report = Schematron::compile(
            &schema_with_rules(
                binding,
                r#"<rule context="."><report test="true()">m</report></rule>"#,
            ),
            None,
        )?
        .validate(r#"<r k="a"><item/></r>"#)?;
        assert_eq!(fired_locations(&report), ["/"], "{binding:?}");
    }
    Ok(())
}

#[test]
fn a_document_node_rule_context_fires_on_the_document_node() -> TestResult {
    // XSLT 2.0 and 3.0 §5.5.3: a leading `document-node()` test with no explicit axis is "taken
    // as self rather than child", so that the pattern matches a document node.
    for binding in ["xslt2", "xslt3", "xpath2", "xpath31"] {
        for (context, expected) in [
            ("document-node()", &["/"][..]),
            ("document-node(element(list))", &["/"][..]),
            ("document-node(element(other))", &[][..]),
            ("document-node()/list", &["/list[1]"][..]),
        ] {
            let rules =
                format!(r#"<rule context="{context}"><report test="true()">m</report></rule>"#);
            let report = Schematron::compile(&schema_with_rules(Some(binding), &rules), None)?
                .validate("<list><item/></list>")?;
            assert_eq!(
                fired_locations(&report),
                expected,
                "{context} under {binding}"
            );
        }
    }
    Ok(())
}

// --- `union`, `intersect` and `except` in a rule context -----------------------------------------

/// The bindings whose XPath has the `union`, `intersect` and `except` operators.
const SET_OPERATOR_BINDINGS: [&str; 5] = ["xslt2", "xslt3", "xpath2", "xpath3", "xpath31"];

/// `a` and `b` elements at three depths, some of them with an `x` attribute.
const SET_OPERANDS: &str = r#"<r><a/><b/><x><a x="1"/><b/><y><b x="1"/><a/></y></x><a x="2"/></r>"#;

/// Where a rule whose context is `context` fires on `document` under `binding`, with a schema
/// `let` named `v` holding every element with an `x` attribute and one named `union` holding every
/// `intersect` element.
fn set_operator_firings(
    binding: Option<&str>,
    context: &str,
    document: &str,
) -> Result<Vec<String>, SchematronError> {
    let attribute = binding
        .map(|value| format!(r#" queryBinding="{value}""#))
        .unwrap_or_default();
    let schema = format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron"{attribute}>
             <let name="v" value="//*[@x]"/>
             <let name="union" value="//intersect"/>
             <pattern><rule context="{context}"><report test="true()">m</report></rule></pattern>
           </schema>"#
    );
    let report = Schematron::compile(&schema, None)?.validate(document)?;
    Ok(fired_locations(&report)
        .into_iter()
        .map(str::to_owned)
        .collect())
}

/// Checks each of `cases` — a context and where its rule must fire on `document` — under each of
/// `bindings`, and reports every one that fires elsewhere.
fn check_set_operator_cases(
    bindings: &[&str],
    document: &str,
    cases: &[(&str, &[&str])],
) -> TestResult {
    let mut wrong = Vec::new();
    for binding in bindings {
        for (context, expected) in cases {
            let fired = set_operator_firings(Some(binding), context, document)?;
            if fired != *expected {
                wrong.push(format!(
                    "{context} under {binding}: fired on {fired:?}, expected {expected:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    Ok(())
}

#[test]
fn a_set_operator_in_a_rule_context_applies_to_its_operands_from_every_node() -> TestResult {
    // XSLT 3.0 §5.5.2 puts `union`, `intersect` and `except` in the pattern grammar, and §5.5.3
    // matches a node N if "the result of evaluating the expression root(.)//(EE) with a singleton
    // focus based on N is a sequence that includes the node N": the operator applies to what its
    // operands select from each node of the tree in turn.
    let a_or_b: &[&str] = &[
        "/r[1]/a[1]",
        "/r[1]/b[1]",
        "/r[1]/x[1]/a[1]",
        "/r[1]/x[1]/b[1]",
        "/r[1]/x[1]/y[1]/b[1]",
        "/r[1]/x[1]/y[1]/a[1]",
        "/r[1]/a[2]",
    ];
    let not_b: &[&str] = &[
        "/r[1]",
        "/r[1]/a[1]",
        "/r[1]/x[1]",
        "/r[1]/x[1]/a[1]",
        "/r[1]/x[1]/y[1]",
        "/r[1]/x[1]/y[1]/a[1]",
        "/r[1]/a[2]",
    ];
    let every_element: &[&str] = &[
        "/r[1]",
        "/r[1]/a[1]",
        "/r[1]/b[1]",
        "/r[1]/x[1]",
        "/r[1]/x[1]/a[1]",
        "/r[1]/x[1]/b[1]",
        "/r[1]/x[1]/y[1]",
        "/r[1]/x[1]/y[1]/b[1]",
        "/r[1]/x[1]/y[1]/a[1]",
        "/r[1]/a[2]",
    ];
    let a_with_x: &[&str] = &["/r[1]/x[1]/a[1]", "/r[1]/a[2]"];
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        SET_OPERANDS,
        &[
            ("a union b", a_or_b),
            ("//a union b", a_or_b),
            ("a union //b", a_or_b),
            ("//a union //b", a_or_b),
            ("* except b", not_b),
            ("* except //b", not_b),
            ("//* except //b", not_b),
            // A `b` is left out only from what `//*` selects from its own parent, and every other
            // node puts it back.
            ("//* except b", every_element),
            ("a intersect *[@x]", a_with_x),
            ("//a intersect *[@x]", a_with_x),
            ("a intersect //*[@x]", a_with_x),
            ("//a intersect //*[@x]", a_with_x),
            (
                "(a union b) except *[@x]",
                &[
                    "/r[1]/a[1]",
                    "/r[1]/b[1]",
                    "/r[1]/x[1]/b[1]",
                    "/r[1]/x[1]/y[1]/a[1]",
                ],
            ),
            (
                "a | b except *[@x]",
                &[
                    "/r[1]/a[1]",
                    "/r[1]/b[1]",
                    "/r[1]/x[1]/a[1]",
                    "/r[1]/x[1]/b[1]",
                    "/r[1]/x[1]/y[1]/a[1]",
                    "/r[1]/a[2]",
                ],
            ),
        ],
    )
}

#[test]
fn a_set_operator_with_a_variable_operand_follows_the_definition() -> TestResult {
    // `$v` selects the same nodes from every node, so `$v except b` keeps a `b` of `$v` whenever
    // some node has no such `b` child: every node of `$v` matches, the `b` included.
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        SET_OPERANDS,
        &[
            (
                "$v",
                &["/r[1]/x[1]/a[1]", "/r[1]/x[1]/y[1]/b[1]", "/r[1]/a[2]"],
            ),
            (
                "$v except b",
                &["/r[1]/x[1]/a[1]", "/r[1]/x[1]/y[1]/b[1]", "/r[1]/a[2]"],
            ),
            ("b except $v", &["/r[1]/b[1]", "/r[1]/x[1]/b[1]"]),
            ("$v intersect b", &["/r[1]/x[1]/y[1]/b[1]"]),
            (
                "$v union b",
                &[
                    "/r[1]/b[1]",
                    "/r[1]/x[1]/a[1]",
                    "/r[1]/x[1]/b[1]",
                    "/r[1]/x[1]/y[1]/b[1]",
                    "/r[1]/a[2]",
                ],
            ),
            ("$v except //b", &["/r[1]/x[1]/a[1]", "/r[1]/a[2]"]),
        ],
    )
}

#[test]
fn an_element_named_like_a_set_operator_is_still_an_element() -> TestResult {
    let document = r#"<r><union/><except/><intersect/><union><except/></union></r>"#;
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        document,
        &[
            ("union", &["/r[1]/union[1]", "/r[1]/union[2]"]),
            (
                "union union except",
                &[
                    "/r[1]/union[1]",
                    "/r[1]/except[1]",
                    "/r[1]/union[2]",
                    "/r[1]/union[2]/except[1]",
                ],
            ),
            (
                "r/union union except",
                &[
                    "/r[1]/union[1]",
                    "/r[1]/except[1]",
                    "/r[1]/union[2]",
                    "/r[1]/union[2]/except[1]",
                ],
            ),
            ("union union union", &["/r[1]/union[1]", "/r[1]/union[2]"]),
            (
                "* except except",
                &[
                    "/r[1]",
                    "/r[1]/union[1]",
                    "/r[1]/intersect[1]",
                    "/r[1]/union[2]",
                ],
            ),
            ("union intersect *[except]", &["/r[1]/union[2]"]),
            ("except except except", &[]),
            (
                "$union union except",
                &[
                    "/r[1]/except[1]",
                    "/r[1]/intersect[1]",
                    "/r[1]/union[2]/except[1]",
                ],
            ),
        ],
    )?;
    // XSLT 3.0 §5.5.2: "the pattern / union /* can be parsed in two different ways, and the
    // chosen interpretation is to treat union as an element name rather than as an operator."
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        "<union><except/></union>",
        &[
            ("/ union /*", &["/union[1]/except[1]"]),
            ("(/) union (/*)", &["/", "/union[1]"]),
        ],
    )
}

#[test]
fn a_word_is_an_operator_only_where_the_xpath_parser_reads_one() -> TestResult {
    let document = r#"<r><union><a/><b/></union><a><union/><current/></a><intersect><except/></intersect><b except="1"/><current><current/></current><x-union/></r>"#;
    // A name is a name under every binding, wherever it stands in a step.
    let unions: &[&str] = &["/r[1]/union[1]", "/r[1]/a[1]/union[1]"];
    let currents: &[&str] = &[
        "/r[1]/a[1]/current[1]",
        "/r[1]/current[1]",
        "/r[1]/current[1]/current[1]",
    ];
    for binding in EVERY_BINDING {
        for (context, expected) in [
            ("union", unions),
            ("a/union", &["/r[1]/a[1]/union[1]"]),
            ("union/a", &["/r[1]/union[1]/a[1]"]),
            ("@except", &["/r[1]/b[1]/@except"]),
            ("intersect[except]", &["/r[1]/intersect[1]"]),
            ("current", currents),
            ("current/current", &["/r[1]/current[1]/current[1]"]),
            ("/ union /*", &[]),
            ("/r/union/a", &["/r[1]/union[1]/a[1]"]),
        ] {
            assert_eq!(
                set_operator_firings(binding, context, document)?,
                expected,
                "{context} under {binding:?}"
            );
        }
    }
    // Where the parser reads an operator, each operand is matched from every node; `.` is the
    // document node, as elsewhere.
    let bs: &[&str] = &["/r[1]/union[1]/b[1]", "/r[1]/b[1]"];
    let dot_or_b: &[&str] = &["/", "/r[1]/union[1]/b[1]", "/r[1]/b[1]"];
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        document,
        &[
            ("union union union", unions),
            (". union b", dot_or_b),
            (".union b", dot_or_b),
            (
                "..union b",
                &[
                    "/",
                    "/r[1]",
                    "/r[1]/union[1]",
                    "/r[1]/union[1]/b[1]",
                    "/r[1]/a[1]",
                    "/r[1]/intersect[1]",
                    "/r[1]/b[1]",
                    "/r[1]/current[1]",
                ],
            ),
            (
                "x-union union b",
                &["/r[1]/union[1]/b[1]", "/r[1]/b[1]", "/r[1]/x-union[1]"],
            ),
            ("union.x union b", bs),
            (
                "@except union current",
                &[
                    "/r[1]/a[1]/current[1]",
                    "/r[1]/b[1]/@except",
                    "/r[1]/current[1]",
                    "/r[1]/current[1]/current[1]",
                ],
            ),
            ("current intersect //a/*", &["/r[1]/a[1]/current[1]"]),
            // From each node, its `current` children less its `current` grandchildren: every
            // `current`, the one inside another included.
            ("current except current/current", currents),
        ],
    )
}

#[test]
fn a_context_that_is_not_a_path_is_matched_as_the_definition_reads_it() -> TestResult {
    let document = "<r><a/><a/><b/><x><a/><b/><a/></x></r>";
    let every_a: &[&str] = &[
        "/r[1]/a[1]",
        "/r[1]/a[2]",
        "/r[1]/x[1]/a[1]",
        "/r[1]/x[1]/a[2]",
    ];
    let every_a_or_b: &[&str] = &[
        "/r[1]/a[1]",
        "/r[1]/a[2]",
        "/r[1]/b[1]",
        "/r[1]/x[1]/a[1]",
        "/r[1]/x[1]/b[1]",
        "/r[1]/x[1]/a[2]",
    ];
    let first_a: &[&str] = &["/r[1]/a[1]", "/r[1]/x[1]/a[1]"];
    // `root(.)//(a => head())` selects the first `a` child of every node; what selects the same
    // nodes from every node, as `//a => head()` does, is evaluated as written.
    check_set_operator_cases(
        &["xslt3", "xpath3", "xpath31"],
        document,
        &[
            ("a => head()", first_a),
            ("//a => head()", &["/r[1]/a[1]"]),
            ("head(//a)", &["/r[1]/a[1]"]),
            ("//a ! .", every_a),
            ("/ ! r", &["/r[1]"]),
            (". ! r", &["/r[1]"]),
            ("x/a ! .", &["/r[1]/x[1]/a[1]", "/r[1]/x[1]/a[2]"]),
        ],
    )?;
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        document,
        &[
            ("a, b", every_a_or_b),
            ("(a, b)", every_a_or_b),
            ("//a, //b", every_a_or_b),
            ("/r treat as element()", &["/r[1]"]),
            (". treat as node()", &["/"]),
            ("(a | b)[1]", first_a),
            (
                "exactly-one(//x)/a",
                &["/r[1]/x[1]/a[1]", "/r[1]/x[1]/a[2]"],
            ),
        ],
    )?;
    // From a node without an `a` child, `a treat as element()+` raises `XPDY0050`: under `xslt2`
    // and `xslt3` nothing matches, and under the other bindings the error is reported.
    check_set_operator_cases(
        &["xslt2", "xslt3"],
        document,
        &[("a treat as element()+", &[])],
    )?;
    // A context whose value cannot hold a node is read as before: `- a` gets `//` in front of it,
    // and `//- a` does not compile, as it never has.
    for binding in EVERY_BINDING {
        let error = set_operator_firings(binding, "- a", document).expect_err("`//- a`");
        assert_eq!(
            compile_error_code(&error),
            Some(XPathErrorCode::Xpst0003),
            "{binding:?}: {error}"
        );
    }
    for binding in ["xpath2", "xpath3", "xpath31"] {
        let error = set_operator_firings(Some(binding), "a treat as element()+", document)
            .expect_err("an `a` from every node");
        assert_eq!(
            evaluation_error(&error).and_then(XPathError::code),
            Some(XPathErrorCode::Xpdy0050),
            "{binding}: {error}"
        );
    }
    Ok(())
}

#[test]
fn a_document_node_operand_of_a_set_operator_is_on_the_self_axis() -> TestResult {
    // XSLT 3.0 §5.5.3 adjusts the first step of every relative path in the pattern: a
    // `document-node()` test with no explicit axis is "taken as self rather than child".
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        "<r><a/><r/></r>",
        &[
            ("document-node() union a", &["/", "/r[1]/a[1]"]),
            ("a union document-node(element(r))", &["/", "/r[1]/a[1]"]),
            ("document-node() except a", &["/"]),
            ("document-node(element(r)) intersect /", &["/"]),
            ("document-node(element(a)) intersect /", &[]),
            ("* except document-node()/r", &["/r[1]/a[1]", "/r[1]/r[1]"]),
            ("child::document-node() union a", &["/r[1]/a[1]"]),
        ],
    )
}

#[test]
fn the_xpath_1_0_bindings_read_set_operators_as_before() -> TestResult {
    for binding in [None, Some("xslt"), Some("xslt1"), Some("xpath")] {
        // XPath 1.0 has no `intersect` or `except`.
        for context in ["* except b", "a intersect *[@x]"] {
            let error = set_operator_firings(binding, context, SET_OPERANDS)
                .expect_err("XPath 1.0 has no `intersect` or `except`");
            assert_eq!(
                compile_error_code(&error),
                Some(XPathErrorCode::Xpst0003),
                "{context} under {binding:?}: {error}"
            );
        }
        // Nor a `union` keyword, which the XPath parser accepts as `|` all the same; only `|`
        // separates alternatives here, so `a union b` is `//a union b`, whose `b` is evaluated from
        // the document node and selects the document element only if it is a `b`, which `r` is not.
        assert_eq!(
            set_operator_firings(binding, "a union b", SET_OPERANDS)?,
            [
                "/r[1]/a[1]",
                "/r[1]/x[1]/a[1]",
                "/r[1]/x[1]/y[1]/a[1]",
                "/r[1]/a[2]"
            ],
            "{binding:?}"
        );
    }
    Ok(())
}

// --- comments, deep contexts, other documents, the head of a path ------------------------------

/// Runs `test` on a thread with a stack large enough for the evaluator, which follows the nesting
/// of an expression, to evaluate the deep expressions of the test.
fn with_a_large_stack(test: fn() -> TestResult) -> TestResult {
    let joined = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(test)
        .map(std::thread::JoinHandle::join);
    match joined {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => panic!("the test thread panicked"),
        Err(error) => panic!("the test thread did not start: {error}"),
    }
}

/// `a` elements at two depths, and `b` elements around them.
const NESTED: &str = "<r><a/><b><a/><b/></b><c><d/></c></r>";

#[test]
fn a_comment_in_a_rule_context_is_white_space_wherever_it_stands() -> TestResult {
    // XSLT 3.0 §5.5.2: "Comments are permitted between tokens" — whatever such a comment holds,
    // it changes nothing.
    let a: &[&str] = &["/r[1]/a[1]", "/r[1]/b[1]/a[1]"];
    let a_and_b: &[&str] = &[
        "/r[1]/a[1]",
        "/r[1]/b[1]",
        "/r[1]/b[1]/a[1]",
        "/r[1]/b[1]/b[1]",
    ];
    let root_and_a: &[&str] = &["/", "/r[1]/a[1]", "/r[1]/b[1]/a[1]"];
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        NESTED,
        &[
            ("a union (: every b :) //b", a_and_b),
            ("a union (: c :) ./b", a),
            ("a union (: c :) .", root_and_a),
            ("a (: it's :) | b", a_and_b),
            ("a(: ) :)[b | c]", &[]),
            ("a[(: it's [ | :) not(*)] (: ] :)", a),
            ("(: | :) /r/a | (: ' :) b/a", a),
            ("a union (: c :) document-node()", root_and_a),
            ("(: c :) document-node()/r/c", &["/r[1]/c[1]"]),
            ("b intersect (: (: nested :) :) //b[a]", &["/r[1]/b[1]"]),
            ("b except (: ) :) b/b", &["/r[1]/b[1]", "/r[1]/b[1]/b[1]"]),
        ],
    )?;
    // With `current()`, the node being matched.
    check_set_operator_cases(
        &["xslt2", "xslt3"],
        r#"<r k="1"><a k="2" j="3"/></r>"#,
        &[(
            "@k intersect @*(: ] ) :)[. is current()(: | :)]",
            &["/r[1]/@k", "/r[1]/a[1]/@k"],
        )],
    )
}

#[test]
fn a_deep_rule_context_costs_what_its_shape_does() -> TestResult {
    // A context deeper than the matchers compare is still read whole: one that neither calls
    // `current()` nor names a variable is evaluated once, and no `let` is evaluated for it.
    with_a_large_stack(|| {
        let terms: Vec<String> = (0..300).map(|index| format!("@key = 'x{index}'")).collect();
        let context = format!("item[{}]", terms.join(" or "));
        for binding in EVERY_BINDING {
            // Nothing matches, so the pattern does not fire, and its `let` — which fails if it is
            // ever evaluated — is not.
            let rules = format!(
                r#"<let name="broken" value="$nowhere"/><rule context="{context}"><report test="true()">k</report></rule>"#
            );
            let compiled = Schematron::compile(&schema_with_rules(binding, &rules), None)?;
            assert!(
                compiled
                    .validate(r#"<list><item key="y"/></list>"#)?
                    .is_valid(),
                "{binding:?}"
            );
            let rules =
                format!(r#"<rule context="{context}"><report test="true()">k</report></rule>"#);
            let report = Schematron::compile(&schema_with_rules(binding, &rules), None)?
                .validate(r#"<list><item key="x5"/><item key="y"/><item key="x299"/></list>"#)?;
            assert_eq!(
                fired_locations(&report),
                ["/list[1]/item[1]", "/list[1]/item[3]"],
                "{binding:?}"
            );
        }
        Ok(())
    })
}

#[test]
fn many_patterns_match_beside_large_global_values() -> TestResult {
    // The rules of every pattern are matched in the one context that holds the schema's
    // variables, rather than in one that binds them again for each pattern: two globals that
    // hold every `item` and every `key` of the document leave the hundreds of patterns that name
    // no variable as cheap as they are without them, a context that names a global still sees
    // it, and a pattern whose contexts name no variable leaves its `let`s alone until it fires.
    let mut patterns = String::new();
    for index in 0..300 {
        patterns.push_str(&format!(
            r#"<pattern><rule context="/nosuch{index}"><assert test="false()">m</assert></rule></pattern>"#
        ));
    }
    let mut document = String::from("<list>");
    for index in 0..5000 {
        document.push_str(&format!(r#"<item key="k{}"/>"#, index % 97));
    }
    document.push_str("</list>");
    let schema = format!(
        r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" BINDING>
             <let name="all" value="//item"/>
             <let name="keys" value="//@key"/>
             {patterns}
             <pattern>
               <let name="broken" value="$nowhere"/>
               <rule context="/nosuch"><assert test="false()">m</assert></rule>
             </pattern>
             <pattern>
               <rule context="$all[@key = 'k1']"><report test="count($keys) = 5000">k1</report></rule>
             </pattern>
           </schema>"#
    );
    // The `item`s whose index leaves 1 when divided by 97.
    let expected: Vec<String> = (0..5000)
        .filter(|index| index % 97 == 1)
        .map(|index| format!("/list[1]/item[{}]", index + 1))
        .collect();
    for binding in EVERY_BINDING {
        let report =
            Schematron::compile(&with_binding(&schema, binding), None)?.validate(&document)?;
        assert_eq!(fired_locations(&report), expected, "{binding:?}");
        assert_eq!(
            report.successful_reports().count(),
            expected.len(),
            "{binding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_long_union_fires_on_each_of_its_operands() -> TestResult {
    with_a_large_stack(|| {
        let names: Vec<String> = (0..3000).map(|index| format!("a{index}")).collect();
        let document = "<r><a17/><b/><x><a2999/></x></r>";
        let expected = ["/r[1]/a17[1]", "/r[1]/x[1]/a2999[1]"];
        let mut cases = Vec::new();
        for binding in [None, Some("xslt2"), Some("xslt3"), Some("xpath31")] {
            cases.push((binding, names.join(" | ")));
        }
        for binding in ["xslt2", "xslt3", "xpath31"] {
            cases.push((Some(binding), names.join(" union ")));
        }
        for (binding, context) in cases {
            let rules =
                format!(r#"<rule context="{context}"><report test="true()">m</report></rule>"#);
            let report = Schematron::compile(&schema_with_rules(binding, &rules), None)?
                .validate(document)?;
            assert_eq!(fired_locations(&report), expected, "{binding:?}");
        }
        Ok(())
    })
}

#[test]
fn a_rule_context_fires_only_on_nodes_of_the_validated_document() -> TestResult {
    // A variable may hold the nodes of another document; the definition only ever tests the nodes
    // of the one validated, so a rule never fires on the others.
    let rules = |first: &str| {
        format!(
            r#"<let name="other" value="parse-xml('&lt;r&gt;&lt;item n=&quot;9&quot;/&gt;&lt;/r&gt;')"/>
               <rule context="{first}"><report test="true()">other</report></rule>
               <rule context="item"><report test="true()">item</report></rule>"#
        )
    };
    let mut cases = vec![("xslt3", "$other//item[current()]")];
    for binding in ["xslt3", "xpath3", "xpath31"] {
        cases.push((binding, "$other//item"));
        cases.push((binding, "$other | $other//item"));
    }
    for (binding, first) in cases {
        let report = Schematron::compile(&schema_with_rules(Some(binding), &rules(first)), None)?
            .validate(r#"<r><item n="1"/><list><item n="2"/></list></r>"#)?;
        assert_eq!(
            firings(&report),
            [("/r[1]/item[1]", "item"), ("/r[1]/list[1]/item[1]", "item")],
            "{first} under {binding}"
        );
    }
    Ok(())
}

#[test]
fn a_set_operation_on_a_tree_not_rooted_at_a_document_node_reports_xpdy0050() -> TestResult {
    // `<item x="1"><b/></item>`, rooted at the element.
    let mut builder = TreeBuilder::new_element_rooted();
    builder
        .start_element(ExpandedName::new(None::<String>, "item"))?
        .attribute(ExpandedName::new(None::<String>, "x"), "1")?
        .start_element(ExpandedName::new(None::<String>, "b"))?
        .end_element()?
        .end_element()?;
    let tree = builder.build()?;
    let rules = |context: &str| {
        format!(
            r#"<let name="v" value="descendant-or-self::*"/>
               <rule context="{context}"><report test="true()">m</report></rule>"#
        )
    };
    for binding in SET_OPERATOR_BINDINGS {
        for context in [
            "$v intersect item",
            "$v except //b/item",
            "$v except b",
            "item union (: c :) //b",
        ] {
            let error =
                Schematron::compile(&schema_with_rules(Some(binding), &rules(context)), None)?
                    .validate_tree(&tree)
                    .expect_err("no document node to start from");
            assert_eq!(
                evaluation_error(&error).and_then(XPathError::code),
                Some(XPathErrorCode::Xpdy0050),
                "{context} under {binding}"
            );
        }
    }
    // An `XPDY0050` the pattern raises itself, here by `treat as`, is the pattern's own error:
    // under `xslt2` and `xslt3` the node does not match; elsewhere it is reported.
    let treated = "$v[(@x treat as xs:integer) &gt; 0]";
    for binding in SET_OPERATOR_BINDINGS {
        let outcome =
            Schematron::compile(&schema_with_rules(Some(binding), &rules(treated)), None)?
                .validate_tree(&tree);
        match binding {
            "xslt2" | "xslt3" => assert!(fired_locations(&outcome?).is_empty(), "{binding}"),
            _ => assert_eq!(
                outcome
                    .err()
                    .as_ref()
                    .and_then(evaluation_error)
                    .and_then(XPathError::code),
                Some(XPathErrorCode::Xpdy0050),
                "{binding}"
            ),
        }
    }
    Ok(())
}

#[test]
fn a_path_from_a_call_a_pattern_may_start_with_is_matched_step_by_step() -> TestResult {
    let document = r#"<r><list xml:id="a"><item n="1"/><item n="x"/><item n="3"/></list><list xml:id="b"/></r>"#;
    let good: &[&str] = &["/r[1]/list[1]/item[1]", "/r[1]/list[1]/item[3]"];
    // An error matching one `item` drops only that `item`.
    check_set_operator_cases(
        &["xslt2", "xslt3"],
        document,
        &[
            ("id('a')/item[xs:integer(@n) > 0]", good),
            ("id('a')/item[xs:integer(@n) > 0][. is current()]", good),
        ],
    )?;
    check_set_operator_cases(
        &["xslt3"],
        document,
        &[
            ("element-with-id('a')/item[xs:integer(@n) > 0]", good),
            ("root()/r/list/item[xs:integer(@n) > 0]", good),
        ],
    )?;
    // Any other call is evaluated from every node, and an error drops every node it selects.
    check_set_operator_cases(
        &["xslt2", "xslt3"],
        document,
        &[("exactly-one(//list[1])/item[xs:integer(@n) > 0]", &[])],
    )?;
    // Under the XSLT 1.0 bindings, `id()` starts a path too.
    for binding in [None, Some("xslt"), Some("xpath")] {
        assert_eq!(
            set_operator_firings(binding, "id('a')/item", document)?,
            [
                "/r[1]/list[1]/item[1]",
                "/r[1]/list[1]/item[2]",
                "/r[1]/list[1]/item[3]"
            ],
            "{binding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_dot_alternative_is_the_root_under_every_binding() -> TestResult {
    // A predicate pattern is a whole pattern (XSLT 3.0 §5.5.2), so a `.` beside another
    // alternative is not one: it is the root, as everywhere else.
    for binding in EVERY_BINDING {
        let report = Schematron::compile(
            &schema_with_rules(
                binding,
                r#"<rule context=". | item"><report test="true()">m</report></rule>"#,
            ),
            None,
        )?
        .validate("<r><item/><item/></r>")?;
        assert_eq!(
            fired_locations(&report),
            ["/", "/r[1]/item[1]", "/r[1]/item[2]"],
            "{binding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_rooted_operand_less_one_that_goes_down_fires_on_the_rooted_operand() -> TestResult {
    let every_a: &[&str] = &[
        "/r[1]/a[1]",
        "/r[1]/x[1]/a[1]",
        "/r[1]/x[1]/y[1]/a[1]",
        "/r[1]/a[2]",
    ];
    let v: &[&str] = &["/r[1]/x[1]/a[1]", "/r[1]/x[1]/y[1]/b[1]", "/r[1]/a[2]"];
    check_set_operator_cases(
        &SET_OPERATOR_BINDINGS,
        SET_OPERANDS,
        &[
            ("//a except a", every_a),
            ("//a except */a", every_a),
            ("$v except @x", v),
            ("a union (//a)", every_a),
            // The operand left out is never evaluated, so an error it would raise is not raised.
            ("$v except b[xs:integer(name()) > 0]", v),
        ],
    )
}
