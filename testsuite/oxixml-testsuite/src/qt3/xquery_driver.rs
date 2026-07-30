//! The QT3 catalogue driven against [`oxixml_xquery`].
//!
//! Every `<test-case>` whose dependencies name only an XQuery (`XQ…`) specification version and
//! a feature this engine implements is compiled as XQuery 3.1 and executed; the outcome is
//! checked with [`crate::assertions::check`].
//!
//! **Scope**: this driver reproduces the environment (sources, namespaces, static base URI,
//! parameters, collections, decimal formats, `<source role="$name">` variables) exactly as
//! [`super::xpath_driver`] does, and additionally resolves `moduleImport` by reading each test
//! case's own `<module uri file>` children into an in-memory module library (see
//! `read_modules`). It does not resolve a `<test file="...">` case whose query body itself
//! lives in an external file, nor a custom UCA collation — cases needing either are skipped as an
//! unsupported dependency/environment, not attempted.
//!
//! **Version pinning**: unlike [`super::xpath_driver`], `oxixml_xquery::XQuery::compile` has no
//! per-version compile mode — this engine implements XQuery 3.1 throughout (the same "3.0+" core
//! `query/oxixml-xquery/tests/qt3.rs`'s own gate documents), so a version this engine does not
//! implement cannot be compiled *at* the way `super::xpath_driver::most_restrictive_version`
//! compiles an XPath case at an exact-pinned `XPathVersion`. A case whose (or whose test-set's)
//! own `<dependency type="spec">` pins an *exact* — never `"+"`-suffixed — spec version other
//! than `"XQ31"` is therefore exercising behaviour this engine does not implement at all (most
//! visibly XQuery 1.0's *static* circularity check, relaxed to a dynamic one from 3.0 on, and
//! the smaller pre-3.0 reserved-function-name list), not behaviour it gets wrong, and is skipped
//! as an unsupported dependency rather than attempted — the same honest "not attempted" this
//! driver already gives an unsupported `<dependency type="feature">`. See
//! `most_restrictive_version`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use oxixml_fn::{CollectingTrace, FnContext};
use oxixml_infoset::{NodeRef, Tree, XdmNode};
use oxixml_xpath::{StaticContext, XPath, XPathVersion};
use oxixml_xquery::{
    DynamicQueryContext, InMemoryModules, StaticQueryContext, XQuery, XQueryError,
};

use super::budget::{CaseRunner, progress, timeout_message};
use super::{
    Environment, dependencies_supported, parse_file, qt3_root, read_environment,
    resolve_environment, shared_environments, unavailable_reason,
};
use crate::assertions::{ErrorInfo, Verdict, check};
use crate::report::SuiteReport;
use crate::xdm_util::{attribute, children_named, element_children, find_child};

/// The features of the suite this engine implements; see the module documentation for what is
/// deliberately not on this list.
const SUPPORTED_FEATURES: &[&str] = &["higherOrderFunctions", "namespace-axis"];

/// Runs the whole catalogue against the XQuery engine.
#[must_use]
pub fn run() -> SuiteReport {
    let Some(root) = qt3_root() else {
        return SuiteReport::unavailable("qt3-xquery", unavailable_reason());
    };
    let mut report = SuiteReport::new("qt3-xquery");
    let Some(catalog) = parse_file(&root.join("catalog.xml")) else {
        report.record_skip("catalog.xml did not parse");
        return report;
    };
    let Some(catalog_root) = catalog.document_element() else {
        return report;
    };
    let shared = shared_environments(&catalog_root, &root);
    let mut runner = CaseRunner::new();
    for entry in children_named(&catalog_root, "test-set") {
        let Some(file) = attribute(&entry, "file") else {
            continue;
        };
        run_test_set(&root.join(&file), &shared, &mut report, &mut runner);
    }
    report
}

fn run_test_set(
    path: &Path,
    shared: &BTreeMap<String, Environment>,
    report: &mut SuiteReport,
    runner: &mut CaseRunner,
) {
    let Some(tree) = parse_file(path) else {
        report.record_skip(format!("{}: did not parse", path.display()));
        return;
    };
    let Some(root) = tree.document_element() else {
        return;
    };
    let directory = path.parent().unwrap_or(Path::new("."));
    let set_name = attribute(&root, "name").unwrap_or_default();
    progress("qt3-xquery", &set_name);

    let mut environments = shared.clone();
    environments.entry("empty".to_owned()).or_default();
    for definition in children_named(&root, "environment") {
        if let Some(name) = attribute(&definition, "name") {
            environments.insert(name, read_environment(&definition));
        }
    }
    let set_supported = dependencies_supported(&root, "XQ", SUPPORTED_FEATURES);
    let root_versions = exact_versions(&root);

    for case in children_named(&root, "test-case") {
        let case_name = attribute(&case, "name").unwrap_or_default();
        let id = format!("{set_name}/{case_name}");
        if !set_supported || !dependencies_supported(&case, "XQ", SUPPORTED_FEATURES) {
            report.record_skip("unsupported dependency");
            continue;
        }
        // See the module documentation: an exact pin to a version other than the one this
        // engine implements is not attempted, not compiled-and-scored.
        if !matches!(
            most_restrictive_version(&case, &root_versions),
            None | Some(XQueryVersion::Xq31)
        ) {
            report.record_skip("unsupported dependency");
            continue;
        }
        let Some(test) = find_child(&case, "test") else {
            report.record_skip("no <test>");
            continue;
        };
        if attribute(&test, "file").is_some() {
            report.record_skip("external module file");
            continue;
        }
        let query = test.string_value();
        if query.trim().is_empty() {
            report.record_skip("empty <test>");
            continue;
        }

        let environment = match find_child(&case, "environment") {
            Some(node) => match attribute(&node, "ref") {
                Some(reference) => match environments.get(&reference) {
                    Some(environment) => environment.clone(),
                    None => {
                        report.record_skip("environment reference outside this test-set");
                        continue;
                    }
                },
                None => read_environment(&node),
            },
            None => Environment::default(),
        };

        let Some(result) = find_child(&case, "result") else {
            report.record_skip("no <result>");
            continue;
        };
        let Some(assertion) = element_children(&result).into_iter().next() else {
            report.record_skip("empty <result>");
            continue;
        };

        let modules = read_modules(&case, directory);
        // The whole case — compilation, evaluation *and* assertion checking — runs on the
        // runner's worker thread under a wall-clock budget; nothing but the verdict crosses back.
        let directory = directory.to_path_buf();
        let body = query.clone();
        let job = Box::new(move || {
            evaluate_case(&body, &environment, &directory, modules)
                .map(|outcome| check(&assertion, &outcome))
        });
        let Some(verdict) = runner.run(job) else {
            report.record_fail(&id, timeout_message(runner.budget(), &query));
            continue;
        };
        match verdict {
            None => report.record_skip("environment could not be reproduced"),
            Some(Verdict::Pass) => report.record_pass(),
            Some(Verdict::Fail(reason)) => report.record_fail(&id, reason),
            Some(Verdict::Skip) => report.record_skip("unsupported assertion kind"),
        }
    }
}

/// The exact XQuery spec versions the catalogue's `XQ`-prefixed dependency tokens can name.
///
/// There is no `Xq20`: XQuery went straight from 1.0 to 3.0 (the catalogue's own tokens are
/// exactly `XQ10`, `XQ30` and `XQ31`, each optionally `"+"`-suffixed for "this version or
/// later").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum XQueryVersion {
    Xq10,
    Xq30,
    Xq31,
}

/// Parses one `XQ`-prefixed spec token, e.g. `"XQ10"`, into the exact [`XQueryVersion`] it pins —
/// `None` for anything else, including a `"+"`-suffixed (open-ended) token, which pins nothing.
/// Mirrors [`super::xpath_driver::exact_xpath_version`].
fn exact_xquery_version(token: &str) -> Option<XQueryVersion> {
    match token.strip_suffix('+') {
        Some(_) => None,
        None => match token.strip_prefix("XQ")? {
            "10" => Some(XQueryVersion::Xq10),
            "30" => Some(XQueryVersion::Xq30),
            "31" => Some(XQueryVersion::Xq31),
            _ => None,
        },
    }
}

/// Every exact `XQ`-prefixed version `node`'s own `<dependency type="spec">` children pin, across
/// however many such elements it has (space-separated tokens within one are alternatives; an
/// unsatisfied — `satisfied="false"` — dependency contributes nothing, since it is a *negative*
/// constraint the coarse [`dependencies_supported`] family-prefix gate has already acted on).
/// Mirrors [`super::xpath_driver::exact_versions`].
fn exact_versions(node: &NodeRef) -> Vec<XQueryVersion> {
    let mut versions = Vec::new();
    for dependency in children_named(node, "dependency") {
        if attribute(&dependency, "type").as_deref() != Some("spec") {
            continue;
        }
        if attribute(&dependency, "satisfied").as_deref() == Some("false") {
            continue;
        }
        let value = attribute(&dependency, "value").unwrap_or_default();
        versions.extend(value.split_whitespace().filter_map(exact_xquery_version));
    }
    versions
}

/// The most restrictive exact version `case` pins: the minimum of whatever exact versions it
/// pins itself, or — when the case pins none of its own — the minimum of whatever the test-set
/// root pins; `None` when neither pins anything at all. Mirrors
/// [`super::xpath_driver::most_restrictive_version`], except this driver has no version to
/// *compile at* — see the module documentation — so the result is only ever compared against
/// [`XQueryVersion::Xq31`], the one version this engine implements.
fn most_restrictive_version(
    case: &NodeRef,
    root_versions: &[XQueryVersion],
) -> Option<XQueryVersion> {
    let case_versions = exact_versions(case);
    let versions: &[XQueryVersion] = if case_versions.is_empty() {
        root_versions
    } else {
        &case_versions
    };
    versions.iter().copied().min()
}

/// Reads a test-case's own `<module uri="..." file="...">` children — library modules an `import
/// module` inside the query may reach — into an [`InMemoryModules`] resolver.
///
/// `None` when the case declares no `<module>` at all, so [`build_context`] installs no resolver
/// rather than an empty one: the two are equivalent in outcome (an unresolvable `import module`
/// raises `XQST0059` either way), but installing nothing is the more honest reflection of what
/// this case actually needs.
fn read_modules(case: &NodeRef, directory: &Path) -> Option<InMemoryModules> {
    let mut modules = InMemoryModules::new();
    let mut any = false;
    for module in children_named(case, "module") {
        let (Some(target_namespace), Some(file)) =
            (attribute(&module, "uri"), attribute(&module, "file"))
        else {
            continue;
        };
        let Ok(source) = std::fs::read_to_string(directory.join(&file)) else {
            continue;
        };
        modules.insert(target_namespace, source);
        any = true;
    }
    any.then_some(modules)
}

struct Prepared {
    statik: StaticQueryContext,
    context_item: Option<NodeRef>,
    parameters: Vec<(String, String)>,
    source_variables: Vec<(String, NodeRef)>,
    documents: Arc<super::Documents>,
    trees: Vec<Tree>,
}

fn build_context(
    environment: &Environment,
    directory: &Path,
    modules: Option<InMemoryModules>,
) -> Option<Prepared> {
    let resolved = resolve_environment(environment, directory)?;
    let mut statik = StaticQueryContext::new();
    for (prefix, uri) in &environment.namespaces {
        statik = statik.with_namespace(prefix.clone(), uri.clone());
    }
    if let Some(base) = &environment.base_uri {
        statik = statik.with_base_uri(base.clone());
    }
    for (name, _) in &environment.parameters {
        statik = statik.with_variable(name.clone());
    }
    for (name, _) in &resolved.source_variables {
        statik = statik.with_variable(name.clone());
    }
    if let Some(modules) = modules {
        statik = statik.with_module_resolver(Arc::new(modules));
    }
    Some(Prepared {
        statik,
        context_item: resolved.context_item,
        parameters: environment.parameters.clone(),
        source_variables: resolved.source_variables,
        documents: resolved.documents,
        trees: resolved.trees,
    })
}

fn evaluate_case(
    query: &str,
    environment: &Environment,
    directory: &Path,
    modules: Option<InMemoryModules>,
) -> Option<Result<oxixml_xpath::XpathValue, ErrorInfo>> {
    let Prepared {
        statik,
        context_item,
        parameters,
        source_variables,
        documents,
        trees,
    } = build_context(environment, directory, modules)?;

    // Parameter `select` expressions share the query's namespace bindings but are themselves
    // plain XPath, evaluated once up front (the suite's `<param>` values do not reference the
    // query's own variables).
    let mut param_context = StaticContext::new();
    for (prefix, uri) in statik.namespaces() {
        param_context = param_context.with_namespace(prefix.to_owned(), uri.to_owned());
    }

    let compiled = match XQuery::compile(query, statik) {
        Ok(compiled) => compiled,
        Err(error) => return Some(Err(normalize_error(&error))),
    };
    let fn_context = FnContext::new().with_trace_sink(Arc::new(CollectingTrace::new()));
    let mut context = DynamicQueryContext::new()
        .with_fn_context(fn_context)
        .with_document_resolver(documents);
    for (name, format) in &environment.decimal_formats {
        context = context.with_decimal_format(name.clone(), format.clone());
    }
    if let Some(item) = context_item {
        context = context.with_context_item(item);
    }
    for (name, node) in &source_variables {
        context = context.with_variable(name.clone(), node.clone());
    }
    for (name, select) in &parameters {
        let bound = match XPath::compile(select, XPathVersion::XPath31, param_context.clone())
            .and_then(|compiled| {
                let inner = compiled.context();
                compiled.evaluate_value_in(&inner)
            }) {
            Ok(value) => value,
            Err(error) => {
                return Some(Err(ErrorInfo::bare(
                    error.name().local_name().to_owned(),
                    error.to_string(),
                )));
            }
        };
        context = context.with_variable(name.clone(), bound);
    }
    let outcome = compiled
        .execute_value(&context)
        .map_err(|error| normalize_error(&error));
    drop(trees);
    Some(outcome)
}

fn normalize_error(error: &XQueryError) -> ErrorInfo {
    ErrorInfo::bare(error.name().local_name().to_owned(), error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evaluate(
        query: &str,
        environment: &Environment,
    ) -> Option<Result<oxixml_xpath::XpathValue, ErrorInfo>> {
        evaluate_case(query, environment, Path::new("."), None)
    }

    #[test]
    fn evaluate_case_runs_a_simple_query_without_an_environment() {
        let environment = Environment::default();
        let outcome = evaluate("1 + 1", &environment);
        let value = outcome
            .expect("no environment reproduction is needed")
            .expect("no compile/execute error");
        assert_eq!(value.to_string(), "2");
    }

    #[test]
    fn evaluate_case_reports_a_static_error() {
        let environment = Environment::default();
        let outcome =
            evaluate("let $x := ", &environment).expect("no environment reproduction is needed");
        assert!(outcome.is_err());
    }

    #[test]
    fn a_schema_environment_is_not_reproduced() {
        let environment = Environment {
            needs_schema: true,
            ..Environment::default()
        };
        assert!(evaluate("1", &environment).is_none());
    }

    #[test]
    fn exact_xquery_version_pins_only_a_plain_version_token() {
        assert_eq!(exact_xquery_version("XQ10"), Some(XQueryVersion::Xq10));
        assert_eq!(exact_xquery_version("XQ30"), Some(XQueryVersion::Xq30));
        assert_eq!(exact_xquery_version("XQ31"), Some(XQueryVersion::Xq31));
        assert_eq!(
            exact_xquery_version("XQ10+"),
            None,
            "open-ended pins nothing"
        );
        assert_eq!(exact_xquery_version("XP20"), None, "wrong family");
        assert_eq!(exact_xquery_version("XQ20"), None, "no such spec version");
    }

    #[test]
    fn most_restrictive_version_prefers_the_case_over_the_root() {
        let tree =
            Tree::parse_str(r#"<test-case><dependency type="spec" value="XQ10"/></test-case>"#)
                .expect("well-formed fixture");
        let case = tree.document_element().expect("a document element");
        let root_versions = [XQueryVersion::Xq31];
        assert_eq!(
            most_restrictive_version(&case, &root_versions),
            Some(XQueryVersion::Xq10)
        );
    }

    #[test]
    fn most_restrictive_version_falls_back_to_the_root_when_the_case_pins_nothing() {
        let tree = Tree::parse_str(r#"<test-case/>"#).expect("well-formed fixture");
        let case = tree.document_element().expect("a document element");
        assert_eq!(
            most_restrictive_version(&case, &[XQueryVersion::Xq10]),
            Some(XQueryVersion::Xq10)
        );
        assert_eq!(most_restrictive_version(&case, &[]), None);
    }

    /// The two-case shape `prod/FunctionDecl.xml` actually uses for
    /// `function-decl-reserved-function-names-001`/`-002`: the exact-`XQ10` twin pins a version
    /// this engine cannot honor and must be treated as unsupported; the open-ended-`XQ30+` twin
    /// (this engine's own version, 3.1, satisfies "3.0 or later") pins nothing and is attempted.
    #[test]
    fn only_the_exact_pre_31_pin_is_unsupported() {
        let exact =
            Tree::parse_str(r#"<test-case><dependency type="spec" value="XQ10"/></test-case>"#)
                .expect("well-formed fixture");
        let exact_case = exact.document_element().expect("a document element");
        assert_eq!(
            most_restrictive_version(&exact_case, &[]),
            Some(XQueryVersion::Xq10)
        );

        let open_ended =
            Tree::parse_str(r#"<test-case><dependency type="spec" value="XQ30+"/></test-case>"#)
                .expect("well-formed fixture");
        let open_ended_case = open_ended.document_element().expect("a document element");
        assert_eq!(most_restrictive_version(&open_ended_case, &[]), None);
    }

    #[test]
    fn unavailable_when_env_is_unset() {
        if std::env::var_os(crate::env::XML_SUITES_DIR_VAR).is_some() {
            return;
        }
        assert!(!run().is_available());
    }

    #[test]
    fn a_module_import_resolves_through_a_case_declared_module() {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-xquery-module-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&directory).expect("scratch directory");
        std::fs::write(
            directory.join("lib.xq"),
            r#"module namespace test1="http://example.com/test1";
               declare function test1:ok() { "ok" };"#,
        )
        .expect("fixture module file");
        let tree = Tree::parse_str(
            r#"<test-case>
                <module uri="http://example.com/test1" file="lib.xq"/>
            </test-case>"#,
        )
        .expect("well-formed fixture");
        let case = tree.document_element().expect("a document element");
        let modules = read_modules(&case, &directory).expect("one <module> child");
        let environment = Environment::default();
        let outcome = evaluate_case(
            r#"import module namespace test1="http://example.com/test1";
               test1:ok()"#,
            &environment,
            &directory,
            Some(modules),
        )
        .expect("no environment reproduction is needed")
        .expect("the import resolves");
        assert_eq!(outcome.to_string(), "ok");
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn without_a_module_declaration_an_import_is_unresolvable() {
        let environment = Environment::default();
        let outcome = evaluate(
            r#"import module namespace test1="http://example.com/test1";
               test1:ok()"#,
            &environment,
        )
        .expect("no environment reproduction is needed");
        assert!(outcome.is_err(), "nothing resolves the import");
    }

    #[test]
    fn a_dollar_role_source_is_reachable_as_a_bound_variable() {
        let directory = std::env::temp_dir().join(format!(
            "oxixml-qt3-xquery-role-var-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&directory).expect("scratch directory");
        std::fs::write(directory.join("in.xml"), "<a><b/></a>").expect("fixture file");
        let mut environment = Environment::default();
        environment.sources.push(super::super::Source {
            role: "$doc".to_owned(),
            file: "in.xml".to_owned(),
            uri: None,
        });
        let outcome = evaluate_case("count($doc/a/b)", &environment, &directory, None)
            .expect("the source reproduces")
            .expect("no evaluation error");
        assert_eq!(outcome.to_string(), "1");
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn a_default_decimal_format_from_the_environment_is_used() {
        let mut environment = Environment::default();
        environment.decimal_formats.push((
            None,
            oxixml_fn::numeric::DecimalFormat::default()
                .with_decimal_separator(',')
                .with_grouping_separator('.'),
        ));
        let outcome = evaluate("format-number(1.5, '0,0')", &environment)
            .expect("no environment reproduction is needed")
            .expect("no evaluation error");
        assert_eq!(outcome.to_string(), "1,5");
    }
}
