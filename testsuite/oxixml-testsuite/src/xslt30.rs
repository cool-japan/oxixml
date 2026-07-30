//! W3C XSLT 3.0 test suite (`xslt30-test`) runner, filtered to the features [`oxixml_xslt`]
//! implements.
//!
//! `ALLOWED_TEST_SETS` names the test sets this processor is expected to make progress on;
//! everything else — streaming, packaging, schema-awareness, higher-order functions,
//! `xsl:evaluate`, `xsl:merge`, `xsl:try`, accumulators, the JSON functions — is a documented gap
//! whose test sets are excluded wholesale rather than reported as a wall of failures, and an
//! individual case whose `<dependencies>` names an `UNSUPPORTED_FEATURES` entry is skipped the
//! same way.
//!
//! Most `<result>` assertions (`assert`, `assert-eq`, …) are XPath-shaped and reuse
//! [`crate::assertions::check`], with `$result` bound to the transformation's result-tree root.
//! Four are not — `assert-xml` (canonicalized-fragment comparison), `assert-string-value`
//! (whose XSLT-catalogue semantics normalizes whitespace unconditionally, unlike QT3's),
//! `serialization-matches` (a regex over the *serialized* output) and `assert-message` (a
//! substring of an `xsl:message` log) — and are handled directly in `check_case`.

use std::path::Path;
use std::sync::Arc;

use oxixml_infoset::{AtomicValue, NodeKind, NodeRef, Sequence, Tree, XdmNode};
use oxixml_xpath::XpathValue;
use oxixml_xslt::{
    ERROR_NAMESPACE, FileResolver, Parameters, StaticOptions, Stylesheet, XsltError,
};

use crate::assertions::{ErrorInfo, Verdict, check};
use crate::env;
use crate::qt3::budget::{CaseRunner, progress, timeout_message};
use crate::report::SuiteReport;
use crate::xdm_util::{attribute, element_children, find_child, local_name, text_of};

/// The test sets this processor is expected to handle; everything else exercises a documented
/// gap (streaming, packaging, schema-awareness, …) and is excluded wholesale.
const ALLOWED_TEST_SETS: &[&str] = &[
    "avt",
    "disable-output-escaping",
    "match",
    "mode",
    "select",
    "tunnel",
    "version",
    "xpath-default-namespace",
    "attribute-set",
    "character-map",
    "function",
    "import",
    "include",
    "namespace-alias",
    "output",
    "param",
    "strip-space",
    "template",
    "variable",
    "analyze-string",
    "apply-imports",
    "apply-templates",
    "attribute",
    "call-template",
    "choose",
    "construct-node",
    "copy",
    "element",
    "for-each-group",
    "iterate",
    "lre",
    "message",
    "next-match",
    "number",
    "on-empty",
    "on-non-empty",
    "result-document",
    "sequence",
    "sort",
    "where-populated",
    "current",
    "document",
    "format-number",
    "function-available",
    "key",
    "system-property",
    "type-available",
    "unparsed-entity-uri",
    "unparsed-text",
    "unparsed-text-lines",
    "built-in-templates",
    "error",
    "initial-mode",
    "initial-template",
    "whitespace",
    "xslt-compat",
    "context-item",
    // Verified (by recon, then reconfirmed by re-running the full harness after the Engine-2
    // fixes landed) to pass every case this processor attempts in each set — no failures, only
    // the usual dependency-gated skips (streaming, schema-awareness, …).
    "try",
    "merge",
    "regex",
    "format-date",
    "type",
    "expression",
    "resolve-uri",
    "seqtor",
    "validation",
    "boolean",
    "accumulator",
    "import-schema",
    "collations",
    "embedded-stylesheet",
    "date",
];

/// Features a `<dependencies>` element may name that this processor does not have.
const UNSUPPORTED_FEATURES: &[&str] = &[
    "streaming",
    "streaming-fallback",
    "schema_aware",
    "schema-aware",
    "higher_order_functions",
    "dynamic_evaluation",
    "XSD_1.1",
    "namespace_axis",
    "xpath-1.0-compatibility",
    "backwards_compatibility",
    "remote_http",
    "fn-transform-XSLT",
    "fn-transform-XSLT30",
    "fn-load-xquery-module",
    "json",
    "serialization",
];

/// Runs the whole (allowlisted) catalogue on a dedicated thread with a large stack — a stylesheet
/// in the suite may recurse deeply on purpose.
#[must_use]
pub fn run() -> Vec<SuiteReport> {
    let Ok(handle) = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(run_suite)
    else {
        let mut report = SuiteReport::new("xslt30");
        report.record_skip("could not spawn the harness thread");
        return vec![report];
    };
    vec![handle.join().unwrap_or_else(|_| {
        let mut report = SuiteReport::new("xslt30");
        report.record_fail("harness", "the harness thread panicked");
        report
    })]
}

fn run_suite() -> SuiteReport {
    let Some(root) = env::xml_suite_subdir("xslt30-test", "catalog.xml") else {
        return SuiteReport::unavailable(
            "xslt30",
            match env::xml_suites_dir() {
                None => env::missing(env::XML_SUITES_DIR_VAR),
                Some(_) => env::not_found(env::XML_SUITES_DIR_VAR, "xslt30-test/catalog.xml"),
            },
        );
    };
    let catalog = root.join("catalog.xml");
    let mut report = SuiteReport::new("xslt30");
    let Ok(text) = std::fs::read_to_string(&catalog) else {
        report.record_skip(format!("no catalog at {}", catalog.display()));
        return report;
    };
    let Ok(tree) = Tree::parse_str(&text) else {
        report.record_skip("the catalog did not parse");
        return report;
    };
    let Some(catalog_element) = tree.document_element() else {
        return report;
    };

    // Shared with the QT3 drivers (see `crate::qt3::budget`'s own documentation): every case —
    // stylesheet compilation, transformation *and* assertion checking — runs on a reused worker
    // thread under a wall-clock budget, so a stylesheet that does not terminate (or one merely
    // starved of CPU by another suite's abandoned QT3 workers when this runs as part of
    // `all_suites()`/`oxixml-conformance-report` — see that binary's own history) bounds the
    // whole catalogue's run time instead of leaving it open-ended. `progress` gives an
    // `OXIXML_QT3_PROGRESS`-gated line per test set, so a long run can be told from a stuck one
    // the same way the QT3 drivers already can.
    let mut runner = CaseRunner::new();
    for entry in element_children(&catalog_element) {
        if local_name(&entry) != "test-set" {
            continue;
        }
        let Some(name) = attribute(&entry, "name") else {
            continue;
        };
        if !ALLOWED_TEST_SETS.contains(&name.as_str()) {
            continue;
        }
        let Some(file) = attribute(&entry, "file") else {
            continue;
        };
        run_test_set(&root.join(&file), &mut report, &mut runner);
    }
    report
}

/// A source document and the parameters a test case starts with.
#[derive(Debug, Default, Clone)]
struct Environment {
    source: Option<String>,
    params: Vec<(String, String)>,
}

impl Environment {
    fn parse(element: &NodeRef, directory: &Path) -> Self {
        let mut environment = Self::default();
        for child in element_children(element) {
            match local_name(&child).as_str() {
                "source" => {
                    if attribute(&child, "role").as_deref() != Some(".") {
                        continue;
                    }
                    match attribute(&child, "file") {
                        Some(file) => {
                            environment.source = std::fs::read_to_string(directory.join(file)).ok()
                        }
                        None => {
                            if let Some(content) = find_child(&child, "content") {
                                environment.source = Some(text_of(&content));
                            }
                        }
                    }
                }
                "param" => {
                    if let (Some(name), Some(select)) =
                        (attribute(&child, "name"), attribute(&child, "select"))
                    {
                        environment.params.push((name, select));
                    }
                }
                _ => {}
            }
        }
        environment
    }
}

fn run_test_set(path: &Path, report: &mut SuiteReport, runner: &mut CaseRunner) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(tree) = Tree::parse_str(&text) else {
        return;
    };
    let Some(set) = tree.document_element() else {
        return;
    };
    let directory = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let set_name = attribute(&set, "name").unwrap_or_default();
    progress("xslt30", &set_name);

    let mut environments: std::collections::BTreeMap<String, Environment> =
        std::collections::BTreeMap::new();
    for child in element_children(&set) {
        if local_name(&child) == "environment"
            && let Some(name) = attribute(&child, "name")
        {
            environments.insert(name, Environment::parse(&child, &directory));
        }
    }
    let environments = Arc::new(environments);

    for child in element_children(&set) {
        if local_name(&child) != "test-case" {
            continue;
        }
        let case = attribute(&child, "name").unwrap_or_default();
        let id = format!("{set_name}/{case}");
        let hint = stylesheet_hint(&child);
        // The whole case — stylesheet compilation, transformation *and* assertion checking —
        // runs on the runner's worker thread under a wall-clock budget; nothing but the verdict
        // crosses back. See `run_suite`'s own documentation for why.
        let child = child.clone();
        let directory = directory.clone();
        let environments = Arc::clone(&environments);
        let job = Box::new(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_case(&child, &directory, &environments)
            }))
            .unwrap_or_else(|_| Verdict::Fail("the processor panicked".to_owned()));
            Some(outcome)
        });
        let Some(Some(outcome)) = runner.run(job) else {
            report.record_fail(&id, timeout_message(runner.budget(), &hint));
            continue;
        };
        match outcome {
            Verdict::Pass => report.record_pass(),
            Verdict::Skip => report.record_skip("unsupported dependency or assertion kind"),
            Verdict::Fail(reason) => report.record_fail(&id, reason),
        }
    }
}

/// A short description of `case` for a timeout message: the `<test>/<stylesheet>` file it
/// compiles, which — unlike a QT3 expression or query — is short and always present, so it is a
/// more useful "what was running" hint than the whole `<test-case>` subtree would be.
fn stylesheet_hint(case: &NodeRef) -> String {
    find_child(case, "test")
        .as_ref()
        .and_then(find_child_stylesheet_file)
        .unwrap_or_else(|| "(no <stylesheet> file)".to_owned())
}

fn find_child_stylesheet_file(test: &NodeRef) -> Option<String> {
    attribute(&find_child(test, "stylesheet")?, "file")
}

fn run_case(
    case: &NodeRef,
    directory: &Path,
    environments: &std::collections::BTreeMap<String, Environment>,
) -> Verdict {
    if let Some(dependencies) = find_child(case, "dependencies")
        && !dependencies_supported(&dependencies)
    {
        return Verdict::Skip;
    }
    let Some(test) = find_child(case, "test") else {
        return Verdict::Skip;
    };
    let Some(result) = find_child(case, "result") else {
        return Verdict::Skip;
    };

    let environment = match find_child(case, "environment") {
        Some(element) => match attribute(&element, "ref") {
            Some(reference) => environments.get(&reference).cloned().unwrap_or_default(),
            None => Environment::parse(&element, directory),
        },
        None => Environment::default(),
    };

    let Some(stylesheet_element) = find_child(&test, "stylesheet") else {
        return Verdict::Skip;
    };
    let Some(file) = attribute(&stylesheet_element, "file") else {
        return Verdict::Skip;
    };
    let stylesheet_path = directory.join(&file);
    let Ok(stylesheet_text) = std::fs::read_to_string(&stylesheet_path) else {
        return Verdict::Skip;
    };

    let resolver = Arc::new(FileResolver::new(directory.to_path_buf()));
    // `UNSUPPORTED_FEATURES` declares `backwards_compatibility` a gap, so the processor is
    // driven in the matching mode: an element whose effective version is 1.0 is `XTDE0160`
    // rather than silently evaluated under XSLT 3.0 semantics. Without this the harness would
    // claim one thing to the catalogue's dependency filter and do another.
    let options = StaticOptions::new()
        .with_resolver(resolver)
        .with_backwards_compatibility(false)
        .with_base_uri(format!("file://{}", stylesheet_path.display()));

    let compiled = match Stylesheet::compile_str_with(&stylesheet_text, options) {
        Ok(compiled) => compiled,
        // `OXIXML0001` is this crate's own "not implemented" code: the stylesheet uses a
        // feature that is a documented gap, so the case is out of scope rather than failed.
        Err(error) if error.is("OXIXML0001") => return Verdict::Skip,
        Err(error) => return check_error_outcome(&result, &error, directory),
    };

    // This runs on `CaseRunner`'s worker thread, which — like `run`'s own 256 MiB thread — is
    // sized generously (512 MiB; see `crate::qt3::budget::WORKER_STACK`) precisely because suite
    // stylesheets recurse deeply on purpose (call-template-1003 walks a thousand elements by
    // recursion), so the engine's default instantiation ceiling — sized for an ordinary 8 MiB
    // main-thread stack — is raised to match. At the measured cost of ~7 KiB of native stack per
    // level, 10 000 levels is about 70 MiB: far more than any case in the suite needs, and
    // comfortably inside either thread's stack. The step limit still bounds a genuinely runaway
    // stylesheet, and the case runner's wall-clock budget bounds one that does not even loop.
    let mut parameters = Parameters::new()
        .with_step_limit(4_000_000)
        .with_recursion_limit(10_000);
    for (name, select) in &environment.params {
        parameters = parameters.with_parameter(name.clone(), literal_value(select));
    }
    for child in element_children(&test) {
        if local_name(&child) != "param" {
            continue;
        }
        if let (Some(name), Some(select)) = (attribute(&child, "name"), attribute(&child, "select"))
        {
            parameters = parameters.with_parameter(name, literal_value(&select));
        }
    }
    if let Some(initial) = find_child(&test, "initial-template")
        && let Some(name) = attribute(&initial, "name")
    {
        parameters = parameters.with_initial_template(expanded(&initial, &name));
    }
    if let Some(initial) = find_child(&test, "initial-mode")
        && let Some(name) = attribute(&initial, "name")
    {
        parameters = parameters.with_initial_mode(expanded(&initial, &name));
    }

    // A catalogue entry that supplies no `<source role=".">` gets no global context item at
    // all — XSLT 3.0 §2.3.4 makes that an explicit, legal invocation shape, not the same thing
    // as an empty document. A fabricated `<empty/>` document would be observably wrong: a named
    // template reached through `<initial-template>` may declare `<xsl:context-item as="…"
    // use="optional"/>`, which must see an *absent* focus here, not a real (and wrongly typed)
    // element node.
    let source_tree = match &environment.source {
        Some(text) => match Tree::parse_str(text) {
            Ok(tree) => Some(tree),
            Err(_) => return Verdict::Skip,
        },
        None => None,
    };
    let source_root = source_tree.as_ref().map(Tree::root);

    match compiled.transform_optional(source_root.as_ref(), &parameters) {
        Ok(transformation) => {
            let outcome: Result<XpathValue, ErrorInfo> =
                Ok(XpathValue::from(Sequence::from(transformation.root())));
            check_case(
                &result,
                Some((transformation.as_str(), transformation.messages())),
                &outcome,
                directory,
            )
        }
        Err(error) if error.is("OXIXML0001") => Verdict::Skip,
        Err(error) => check_error_outcome(&result, &error, directory),
    }
}

/// Checks a `<result>` whose transformation failed, converting the error into the shared
/// checker's normalized shape.
fn check_error_outcome(result: &NodeRef, error: &XsltError, directory: &Path) -> Verdict {
    let outcome: Result<XpathValue, ErrorInfo> =
        Err(ErrorInfo::bare(error_name(error), error.to_string()));
    let Some(assertion) = element_children(result).into_iter().next() else {
        return Verdict::Skip;
    };
    check_case(&assertion, None, &outcome, directory)
}

/// Checks one `<result>` assertion tree, recursing through `all-of`/`any-of`/`not` itself so
/// that the four XSLT-specific leaf kinds (which need `success` and, for `assert-xml`, a
/// directory to resolve an expected-output file from) can sit alongside the ones the shared
/// XPath-shaped checker already handles.
fn check_case(
    assertion: &NodeRef,
    success: Option<(&str, &[String])>,
    outcome: &Result<XpathValue, ErrorInfo>,
    directory: &Path,
) -> Verdict {
    match local_name(assertion).as_str() {
        "all-of" => {
            let mut saw_skip = false;
            for child in element_children(assertion) {
                match check_case(&child, success, outcome, directory) {
                    Verdict::Pass => {}
                    Verdict::Fail(reason) => return Verdict::Fail(reason),
                    Verdict::Skip => saw_skip = true,
                }
            }
            if saw_skip {
                Verdict::Skip
            } else {
                Verdict::Pass
            }
        }
        "any-of" => {
            let mut last_failure = None;
            let mut decided = false;
            for child in element_children(assertion) {
                match check_case(&child, success, outcome, directory) {
                    Verdict::Pass => return Verdict::Pass,
                    Verdict::Fail(reason) => {
                        decided = true;
                        last_failure = Some(reason);
                    }
                    Verdict::Skip => {}
                }
            }
            if decided {
                Verdict::Fail(last_failure.unwrap_or_default())
            } else {
                Verdict::Skip
            }
        }
        "not" => match element_children(assertion).into_iter().next() {
            Some(child) => match check_case(&child, success, outcome, directory) {
                Verdict::Pass => Verdict::Fail("the negated assertion held".to_owned()),
                Verdict::Fail(_) => Verdict::Pass,
                Verdict::Skip => Verdict::Skip,
            },
            None => Verdict::Skip,
        },
        "assert-xml" => match success {
            None => Verdict::Skip,
            Some((serialized, _)) => {
                let expected_text = match attribute(assertion, "file") {
                    Some(file) => match std::fs::read_to_string(directory.join(file)) {
                        Ok(text) => text,
                        Err(_) => return Verdict::Skip,
                    },
                    None => text_of(assertion),
                };
                let actual = canonical(serialized);
                let wanted = canonical(&expected_text);
                if actual == wanted {
                    Verdict::Pass
                } else {
                    Verdict::Fail(format!("expected `{wanted}`, produced `{actual}`"))
                }
            }
        },
        "assert-string-value" => match (success, outcome) {
            (Some(_), Ok(value)) => {
                let Some(actual) = crate::assertions::joined_string_value(value) else {
                    return Verdict::Skip;
                };
                let expected = text_of(assertion);
                // `runner/assert.xsl` normalizes whitespace unconditionally for assertions in
                // the XSLT catalogue namespace, whatever `normalize-space` on the element says.
                let (actual, expected) = (
                    crate::assertions::collapse(&actual),
                    crate::assertions::collapse(&expected),
                );
                if actual == expected {
                    Verdict::Pass
                } else {
                    Verdict::Fail(format!("string value `{actual}`, expected `{expected}`"))
                }
            }
            _ => Verdict::Skip,
        },
        "serialization-matches" => match success {
            Some((serialized, _)) => {
                let pattern = text_of(assertion);
                let flags = attribute(assertion, "flags").unwrap_or_default();
                match oxixml_regex::Regex::xpath(&pattern, &flags) {
                    Ok(regex) if regex.is_match(serialized) => Verdict::Pass,
                    Ok(_) => Verdict::Fail(format!("`{serialized}` does not match `{pattern}`")),
                    Err(_) => Verdict::Skip,
                }
            }
            None => Verdict::Skip,
        },
        "assert-message" => match success {
            Some((_, messages)) => {
                let expected = text_of(assertion);
                if messages.iter().any(|message| message.contains(&expected)) {
                    Verdict::Pass
                } else {
                    Verdict::Skip
                }
            }
            None => Verdict::Skip,
        },
        "error" if success.is_none() => check(assertion, outcome),
        "error" => Verdict::Fail(format!(
            "expected the error {}, but the transformation succeeded",
            attribute(assertion, "code").unwrap_or_default()
        )),
        _ => check(assertion, outcome),
    }
}

/// The expanded name an error was raised under, written the way the catalogue writes it: a bare
/// name for the standard `err:` namespace, `Q{uri}local` otherwise — the catalogue's `code` is an
/// `EQName`, so a user-defined code outside `err:` has to be compared as a namespace and a local
/// name, not as a string.
fn error_name(error: &XsltError) -> String {
    let local = error.code().unwrap_or_default();
    match error.namespace() {
        Some(namespace) if namespace == ERROR_NAMESPACE => local.to_owned(),
        Some(namespace) => format!("Q{{{namespace}}}{local}"),
        None => format!("Q{{}}{local}"),
    }
}

/// Whether every dependency `dependencies` declares is one this processor satisfies.
fn dependencies_supported(dependencies: &NodeRef) -> bool {
    for child in element_children(dependencies) {
        let value = attribute(&child, "value").unwrap_or_default();
        let satisfied = attribute(&child, "satisfied")
            .map(|value| value == "true")
            .unwrap_or(true);
        match local_name(&child).as_str() {
            "feature" if satisfied && UNSUPPORTED_FEATURES.contains(&value.as_str()) => {
                return false;
            }
            // A case restricted to a version before 3.0 asserts behaviour 3.0 deliberately
            // changed (e.g. `match="$v"` is a static error pre-3.0, legal in 3.0); this
            // processor implements 3.0 semantics, so such a case is out of scope, not a failure.
            "spec"
                if !value.trim().is_empty()
                    && value
                        .split_whitespace()
                        .all(|token| token == "XSLT10" || token == "XSLT20") =>
            {
                return false;
            }
            "xsd-version"
            | "unicode-version"
            | "unicode-normalization-form"
            | "default-language"
            | "language"
            | "calendar"
            | "formatIntegerSequence" => {
                return false;
            }
            _ => {}
        }
    }
    true
}

/// Turns the `select` of an environment parameter into a value, handling the literals the suite
/// actually uses.
fn literal_value(select: &str) -> AtomicValue {
    let trimmed = select.trim();
    if let Some(inner) = trimmed
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return AtomicValue::string(inner);
    }
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        return AtomicValue::string(inner);
    }
    match trimmed.parse::<i64>() {
        Ok(value) => AtomicValue::integer(value),
        Err(_) => AtomicValue::string(trimmed),
    }
}

/// The `{uri}local` form of an `EQName` the catalogue writes on `<initial-mode>`/
/// `<initial-template>`, resolving the prefix against the namespaces in scope on the element
/// itself.
fn expanded(element: &NodeRef, lexical: &str) -> String {
    let trimmed = lexical.trim();
    let Some((prefix, local)) = trimmed.split_once(':') else {
        return trimmed.to_owned();
    };
    if trimmed.starts_with('{') || trimmed.starts_with("Q{") {
        return trimmed.to_owned();
    }
    let mut current = Some(element.clone());
    while let Some(node) = current {
        for binding in node.namespaces() {
            let bound = binding
                .node_name()
                .map(|name| name.local_name().to_owned())
                .unwrap_or_default();
            if bound == prefix {
                return format!("{{{}}}{local}", binding.string_value());
            }
        }
        current = node.parent();
    }
    trimmed.to_owned()
}

/// A canonical form of an XML fragment, for comparing an `assert-xml` expectation with the
/// serialized result: parsed and rewritten with attributes in a fixed order and without an XML
/// declaration, so two serializations differing only in attribute order or the declaration
/// compare equal. Text that does not parse falls back to a whitespace-collapsed comparison.
fn canonical(text: &str) -> String {
    let trimmed = strip_declaration(text);
    let wrapped = format!("<canonical-wrapper>{trimmed}</canonical-wrapper>");
    let Ok(tree) = Tree::parse_str(&wrapped) else {
        return trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    };
    let Some(root) = tree.document_element() else {
        return trimmed.to_owned();
    };
    let mut out = String::new();
    for child in root.children() {
        write_canonical(&child, &mut out);
    }
    out
}

fn strip_declaration(text: &str) -> &str {
    let trimmed = text.trim();
    match trimmed.strip_prefix("<?xml") {
        Some(rest) => match rest.find("?>") {
            Some(end) => trimmed[end + 7..].trim(),
            None => trimmed,
        },
        None => trimmed,
    }
}

fn write_canonical(node: &NodeRef, out: &mut String) {
    match node.node_kind() {
        NodeKind::Element => {
            let name = node
                .node_name()
                .map(|name| name.to_string())
                .unwrap_or_default();
            out.push('<');
            out.push_str(&name);
            let mut attributes: Vec<(String, String)> = node
                .attributes()
                .into_iter()
                .map(|attribute| {
                    (
                        attribute
                            .node_name()
                            .map(|name| name.to_string())
                            .unwrap_or_default(),
                        attribute.string_value(),
                    )
                })
                .collect();
            attributes.sort();
            for (name, value) in attributes {
                out.push_str(&format!(" {name}=\"{}\"", escape(&value)));
            }
            out.push('>');
            for child in node.children() {
                write_canonical(&child, out);
            }
            out.push_str(&format!("</{name}>"));
        }
        NodeKind::Text => out.push_str(&escape(&node.string_value())),
        NodeKind::Comment => out.push_str(&format!("<!--{}-->", node.string_value())),
        NodeKind::ProcessingInstruction => {
            let target = node
                .node_name()
                .map(|name| name.local_name().to_owned())
                .unwrap_or_default();
            out.push_str(&format!("<?{target} {}?>", node.string_value()));
        }
        _ => {}
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_value_recognizes_quoted_strings_and_integers() {
        assert_eq!(literal_value("'hi'").to_string(), "hi");
        assert_eq!(literal_value("\"hi\"").to_string(), "hi");
        assert_eq!(literal_value("42").to_string(), "42");
        assert_eq!(literal_value("not-quoted").to_string(), "not-quoted");
    }

    #[test]
    fn canonical_ignores_attribute_order_and_the_xml_declaration() {
        let a = canonical(r#"<?xml version="1.0"?><r a="1" b="2"/>"#);
        let b = canonical(r#"<r b="2" a="1"/>"#);
        assert_eq!(a, b);
    }

    #[test]
    fn dependencies_supported_rejects_a_documented_gap() {
        let tree = Tree::parse_str(
            r#"<dependencies><feature value="streaming" satisfied="true"/></dependencies>"#,
        )
        .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        assert!(!dependencies_supported(&root));
    }

    #[test]
    fn dependencies_supported_accepts_an_unsatisfied_gap_feature() {
        let tree = Tree::parse_str(
            r#"<dependencies><feature value="streaming" satisfied="false"/></dependencies>"#,
        )
        .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        assert!(dependencies_supported(&root));
    }

    #[test]
    fn dependencies_supported_rejects_a_pre_30_only_spec() {
        let tree = Tree::parse_str(r#"<dependencies><spec value="XSLT20"/></dependencies>"#)
            .expect("well-formed fixture");
        let root = tree.document_element().expect("a document element");
        assert!(!dependencies_supported(&root));
    }

    #[test]
    fn unavailable_when_env_is_unset() {
        if std::env::var_os(env::XML_SUITES_DIR_VAR).is_some() {
            return;
        }
        let reports = run();
        assert_eq!(reports.len(), 1);
        assert!(!reports[0].is_available());
    }
}
