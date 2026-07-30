//! The [W3C XML Schema Test Suite][xsts] (`xsdtests`).
//!
//! The suite is discovered through the `OXIXML_XML_SUITES_DIR` environment
//! variable, which must point at a directory containing an `xsdtests`
//! directory (the W3C distribution). When the variable is unset — as it is on a
//! machine that has not downloaded the suites — every test here is skipped
//! silently, so the crate still builds and tests green anywhere.
//!
//! The harness reads `suite.xml`, follows every `ts:testSetRef`, and for each
//! `testGroup` runs
//!
//! * the **schema test** — assembling the listed schema documents and comparing
//!   success against `<expected validity="…"/>`; and
//! * every **instance test** — validating the instance document against that
//!   schema, when the schema was expected to assemble and did.
//!
//! The suite is walked **twice**: once obeying the `version="1.0"` selectors
//! and assembling under [`XsdVersion::V1_0`], and once obeying `version="1.1"`
//! and assembling under [`XsdVersion::V1_1`]. A `testGroup` with no `version`
//! attribute applies to both. Groups whose expected validity is
//! `indeterminate` are skipped, as the suite itself intends, and groups
//! selecting a feature that is neither version — `full-xpath-in-CTA`, say —
//! apply to neither pass.
//!
//! Nothing is skipped for using an XSD 1.1 feature: `SKIP_REASONS` — the table
//! that used to hold `xs:assert`, the `assertion` facet and `xs:alternative` —
//! is empty now that all three are evaluated. It and the code that reads it
//! are kept so that a future scope gap is recorded next to the clause it
//! belongs to instead of disappearing into a pass rate.
//!
//! [xsts]: https://www.w3.org/XML/2004/xml-schema-test-suite/

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use oxixml_dom::{Document, NodeId, NodeKind};
use oxixml_schema::{SchemaSet, XsdVersion};

const TS_NS: &str = "http://www.w3.org/XML/2004/xml-schema-test-suite/";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// A pass/fail/skip tally.
#[derive(Debug, Default, Clone, Copy)]
struct Tally {
    passed: usize,
    failed: usize,
    skipped: usize,
}

/// The XSD 1.1 features this crate deliberately does not evaluate, each with
/// the reason it is a documented scope gap rather than a failure.
///
/// The table is **empty**: `xs:assert`, the `assertion` facet and conditional
/// type assignment are all evaluated now, so nothing is skipped for using
/// them. It is kept — with the mechanism that reads it — so that a future
/// scope gap can be recorded here, next to the clause it belongs to, instead
/// of being hidden in a pass rate.
const SKIP_REASONS: &[(&str, &str)] = &[];

/// Whether the schema documents of a group use a feature that is a documented
/// scope gap; returns the reason when they do.
fn skip_reason(documents: &[PathBuf]) -> Option<&'static str> {
    for document in documents {
        let Ok(text) = std::fs::read_to_string(document) else {
            continue;
        };
        for (needle, reason) in SKIP_REASONS {
            // The suite writes the schema namespace under several prefixes, so
            // the local name is matched after any prefix.
            let local = needle.trim_start_matches("<xs:");
            if text.contains(&format!(":{local} "))
                || text.contains(&format!(":{local}/"))
                || text.contains(&format!(":{local}>"))
            {
                return Some(reason);
            }
        }
    }
    None
}

impl Tally {
    fn record(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Pass => self.passed += 1,
            Outcome::Fail => self.failed += 1,
            Outcome::Skip => self.skipped += 1,
        }
    }

    fn merge(&mut self, other: Tally) {
        self.passed += other.passed;
        self.failed += other.failed;
        self.skipped += other.skipped;
    }

    fn ratio(self) -> f64 {
        let run = self.passed + self.failed;
        if run == 0 {
            100.0
        } else {
            self.passed as f64 * 100.0 / run as f64
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Pass,
    Fail,
    Skip,
}

/// Test-set names whose failures are tolerated, with the reason.
///
/// These are the three XSD 1.1 *contributions*: their groups are overwhelmingly
/// `version="1.1"`, so they say nothing about 1.0 conformance, and the handful
/// of 1.0-versioned groups in them exercise 1.1 syntax anyway. They are counted
/// separately — see `THRESHOLD_1_1_CONTRIBUTED`, which is the floor that
/// actually measures the 1.1 machinery — rather than folded into the 1.0 rate.
const ALLOWLISTED_SETS: &[&str] = &[
    // XSD 1.1 contributions: the great majority of their groups are
    // `version="1.1"` and therefore skipped outright, but the handful of
    // 1.0-versioned groups in them exercise 1.1 syntax anyway.
    "saxonMeta",
    "ibmMeta",
    "oracleMeta",
];

fn suites_root() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("OXIXML_XML_SUITES_DIR")?);
    // The directory is spelled `xsdtests` in the W3C distribution; accept any
    // `xsdtests*` sibling so that a dated snapshot works too.
    let direct = root.join("xsdtests");
    if direct.join("suite.xml").is_file() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(&root).ok()?.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("xsdtests"))
            && path.join("suite.xml").is_file()
        {
            return Some(path);
        }
    }
    None
}

/// Reads an XML document, honouring the encoding it announces.
///
/// The suite ships a good number of UTF-16 documents (`ibmData/valid/S3_3_4`,
/// `ibmData/valid/S3_2_3`, …), so reading them as UTF-8 would report them as
/// not well-formed and count a conformance failure that is the harness's own.
fn parse(path: &Path) -> Option<Document> {
    let bytes = std::fs::read(path).ok()?;
    let sniffed = oxixml_encoding::sniff_xml_encoding(&bytes);
    let mut text = String::with_capacity(bytes.len());
    let mut decoder = sniffed.best_effort_encoding().new_decoder();
    decoder
        .decode_to_string(bytes.get(sniffed.bom_len..)?, &mut text, true)
        .ok()?;
    oxixml_dom::build::parse_str(&text).ok()
}

fn elements(doc: &Document, node: NodeId) -> Vec<NodeId> {
    doc.children(node)
        .filter(|child| doc.kind(*child) == Some(NodeKind::Element))
        .collect()
}

fn local_name(doc: &Document, node: NodeId) -> String {
    doc.element(node)
        .map(|element| element.local_name().to_owned())
        .unwrap_or_default()
}

fn is_ts(doc: &Document, node: NodeId, name: &str) -> bool {
    match doc.element(node) {
        Some(element) => {
            element.local_name() == name && matches!(element.namespace_uri(), None | Some(TS_NS))
        }
        None => false,
    }
}

fn href(doc: &Document, node: NodeId) -> Option<String> {
    doc.get_attribute_ns(node, Some(XLINK_NS), "href")
        .or_else(|| doc.get_attribute_ns(node, None, "href"))
        .map(str::to_owned)
}

/// Resolves `location` against the directory of `base`.
fn resolve(base: &Path, location: &str) -> PathBuf {
    let directory = base.parent().unwrap_or(Path::new(""));
    let mut out = PathBuf::new();
    for component in directory.join(location).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The `validity` this group expects for `version`, or [`None`] when the group
/// does not apply.
fn expectation(doc: &Document, node: NodeId, version: &str) -> Option<String> {
    let mut fallback = None;
    for child in elements(doc, node) {
        if !is_ts(doc, child, "expected") {
            continue;
        }
        let validity = doc.get_attribute_ns(child, None, "validity")?.to_owned();
        match doc.get_attribute_ns(child, None, "version") {
            Some(selector) if selector.split_whitespace().any(|token| token == version) => {
                return Some(validity);
            }
            Some(_) => {}
            None => fallback = Some(validity),
        }
    }
    fallback
}

/// Whether the group applies to `version`.
///
/// The suite writes the selector as a whitespace-separated list, and adds
/// tokens such as `full-xpath-in-CTA` that name an optional feature rather than
/// a version; a group carrying only such a token applies to neither run.
fn applies_to(doc: &Document, node: NodeId, version: &str) -> bool {
    match doc.get_attribute_ns(node, None, "version") {
        None => true,
        Some(selector) => selector.split_whitespace().any(|token| token == version),
    }
}

struct GroupResult {
    schema: Outcome,
    instances: Vec<Outcome>,
    /// Human-readable notes about what failed, printed when
    /// `OXIXML_XSTS_TRACE` is set.
    notes: Vec<String>,
}

fn tracing() -> bool {
    std::env::var_os("OXIXML_XSTS_TRACE").is_some()
}

fn run_group(doc: &Document, set_path: &Path, group: NodeId, run: Run) -> GroupResult {
    let mut result = GroupResult {
        schema: Outcome::Skip,
        instances: Vec::new(),
        notes: Vec::new(),
    };
    let group_name = doc
        .get_attribute_ns(group, None, "name")
        .unwrap_or("?")
        .to_owned();
    if !applies_to(doc, group, run.selector) {
        return result;
    }

    let mut compiled = None;
    for child in elements(doc, group) {
        if !is_ts(doc, child, "schemaTest") {
            continue;
        }
        if !applies_to(doc, child, run.selector) {
            return result;
        }
        let Some(expected) = expectation(doc, child, run.selector) else {
            return result;
        };
        if expected == "indeterminate" {
            return result;
        }
        let documents: Vec<PathBuf> = elements(doc, child)
            .into_iter()
            .filter(|member| is_ts(doc, *member, "schemaDocument"))
            .filter_map(|member| href(doc, member))
            .map(|location| resolve(set_path, &location))
            .collect();
        if let Some(reason) = run
            .version
            .is_1_1()
            .then(|| skip_reason(&documents))
            .flatten()
        {
            if tracing() {
                eprintln!("SKIP {group_name}: {reason}");
            }
            return result;
        }
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let mut set = SchemaSet::new().with_version(run.version);
            for document in &documents {
                set.add_file(document)?;
            }
            set.compile()
        }));
        let (schema, reason) = match outcome {
            Ok(Ok(schema)) => (Some(schema), String::new()),
            Ok(Err(error)) => (None, error.to_string()),
            Err(_) => (None, "panicked".to_owned()),
        };
        result.schema = if (expected == "valid") == schema.is_some() {
            Outcome::Pass
        } else {
            Outcome::Fail
        };
        if result.schema == Outcome::Fail && tracing() {
            result.notes.push(format!(
                "SCHEMA[{}] {group_name} expected {expected}: {}",
                run.selector,
                if reason.is_empty() {
                    "assembled without error".to_owned()
                } else {
                    reason
                }
            ));
        }
        compiled = schema;
        break;
    }

    let Some(schema) = compiled else {
        return result;
    };
    for child in elements(doc, group) {
        if !is_ts(doc, child, "instanceTest") {
            continue;
        }
        if !applies_to(doc, child, run.selector) {
            result.instances.push(Outcome::Skip);
            continue;
        }
        let Some(expected) = expectation(doc, child, run.selector) else {
            result.instances.push(Outcome::Skip);
            continue;
        };
        if expected == "indeterminate" {
            result.instances.push(Outcome::Skip);
            continue;
        }
        let instance = elements(doc, child)
            .into_iter()
            .find(|member| is_ts(doc, *member, "instanceDocument"))
            .and_then(|member| href(doc, member))
            .map(|location| resolve(set_path, &location));
        let Some(instance) = instance else {
            result.instances.push(Outcome::Skip);
            continue;
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| match parse(&instance) {
            Some(document) => {
                let assessment = schema.validate_document(&document);
                (
                    assessment.valid,
                    assessment
                        .first_error()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                )
            }
            None => (false, "not well-formed".to_owned()),
        }));
        let (valid, reason) = outcome.unwrap_or((false, "panicked".to_owned()));
        let instance_outcome = if (expected == "valid") == valid {
            Outcome::Pass
        } else {
            Outcome::Fail
        };
        if instance_outcome == Outcome::Fail && tracing() {
            result.notes.push(format!(
                "INSTANCE[{}] {group_name} expected {expected}: {}",
                run.selector,
                if reason.is_empty() {
                    "accepted".to_owned()
                } else {
                    reason
                }
            ));
        }
        result.instances.push(instance_outcome);
    }
    result
}

/// One pass over the suite: which version selector to obey and which
/// [`XsdVersion`] to assemble under.
#[derive(Debug, Clone, Copy)]
struct Run {
    selector: &'static str,
    version: XsdVersion,
}

const RUN_1_0: Run = Run {
    selector: "1.0",
    version: XsdVersion::V1_0,
};

const RUN_1_1: Run = Run {
    selector: "1.1",
    version: XsdVersion::V1_1,
};

fn run_test_set(path: &Path, run: Run) -> Option<(String, Tally)> {
    let doc = parse(path)?;
    let root = doc.document_element()?;
    let name = doc
        .get_attribute_ns(root, None, "name")
        .map(str::to_owned)
        .or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "?".to_owned());
    let total = elements(&doc, root)
        .into_iter()
        .filter(|group| is_ts(&doc, *group, "testGroup"))
        .count();
    drop(doc);

    // The regular-expression test sets alone hold several thousand groups, so
    // the groups of one test set are shared out over the available cores. Each
    // worker re-reads the (small) catalogue: nothing schema-shaped crosses a
    // thread boundary.
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
        .min(total.max(1));
    let tally = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| scope.spawn(move || run_stripe(path, worker, workers, run)))
            .collect();
        let mut tally = Tally::default();
        for handle in handles {
            if let Ok(partial) = handle.join() {
                tally.merge(partial);
            }
        }
        tally
    });
    Some((name, tally))
}

/// Runs every `groups[index] where index % stride == offset` of one test set.
fn run_stripe(path: &Path, offset: usize, stride: usize, run: Run) -> Tally {
    let Some(doc) = parse(path) else {
        return Tally::default();
    };
    let Some(root) = doc.document_element() else {
        return Tally::default();
    };
    let mut tally = Tally::default();
    for (index, group) in elements(&doc, root)
        .into_iter()
        .filter(|group| is_ts(&doc, *group, "testGroup"))
        .enumerate()
    {
        if index % stride != offset {
            continue;
        }
        let result = run_group(&doc, path, group, run);
        for note in &result.notes {
            eprintln!("{}: {note}", path.display());
        }
        tally.record(result.schema);
        for instance in result.instances {
            tally.record(instance);
        }
    }
    tally
}

#[test]
fn w3c_xml_schema_test_suite() {
    let Some(root) = suites_root() else {
        eprintln!(
            "skipping: set OXIXML_XML_SUITES_DIR to the directory holding the W3C `xsdtests` suite"
        );
        return;
    };
    let suite_path = root.join("suite.xml");
    let Some(suite) = parse(&suite_path) else {
        panic!("cannot read {}", suite_path.display());
    };
    let suite_root = suite
        .document_element()
        .expect("the suite has a document element");

    let mut per_set: BTreeMap<String, Tally> = BTreeMap::new();
    let mut total = Tally::default();
    let mut allowlisted = Tally::default();
    let mut modern = Tally::default();
    let mut modern_contributed = Tally::default();

    for reference in elements(&suite, suite_root) {
        if local_name(&suite, reference) != "testSetRef" {
            continue;
        }
        let Some(location) = href(&suite, reference) else {
            continue;
        };
        let path = resolve(&suite_path, &location);
        let directory = path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_owned();
        let started = std::time::Instant::now();
        let Some((name, tally)) = run_test_set(&path, RUN_1_0) else {
            eprintln!("cannot read test set {}", path.display());
            continue;
        };
        let label = format!("{directory}/{name}");
        if std::env::var_os("OXIXML_XSTS_TRACE").is_some() {
            eprintln!("{label}: {:?}", started.elapsed());
        }
        if ALLOWLISTED_SETS.contains(&directory.as_str()) {
            allowlisted.merge(tally);
        } else {
            total.merge(tally);
        }
        per_set.insert(label, tally);
        if let Some((_, tally)) = run_test_set(&path, RUN_1_1) {
            modern.merge(tally);
            if ALLOWLISTED_SETS.contains(&directory.as_str()) {
                modern_contributed.merge(tally);
            }
        }
    }

    println!("\nW3C XML Schema Test Suite — XSD 1.0 results per testSet");
    println!(
        "{:<44} {:>7} {:>7} {:>7} {:>8}",
        "testSet", "pass", "fail", "skip", "%"
    );
    for (name, tally) in &per_set {
        println!(
            "{:<44} {:>7} {:>7} {:>7} {:>7.1}%",
            name,
            tally.passed,
            tally.failed,
            tally.skipped,
            tally.ratio()
        );
    }
    println!(
        "\nXSD 1.0 testSets:  {} passed, {} failed, {} skipped — {:.1}%",
        total.passed,
        total.failed,
        total.skipped,
        total.ratio()
    );
    println!(
        "XSD 1.0-versioned groups of the 1.1 test sets (not counted above): {} passed, {} \
         failed, {} skipped — {:.1}%",
        allowlisted.passed,
        allowlisted.failed,
        allowlisted.skipped,
        allowlisted.ratio()
    );
    println!(
        "XSD 1.1 (whole suite): {} passed, {} failed, {} skipped — {:.1}%",
        modern.passed,
        modern.failed,
        modern.skipped,
        modern.ratio()
    );
    println!(
        "XSD 1.1 (the 1.1 contributions — Saxonica, IBM, Oracle): {} passed, {} failed, {} \
         skipped — {:.1}%",
        modern_contributed.passed,
        modern_contributed.failed,
        modern_contributed.skipped,
        modern_contributed.ratio()
    );

    assert!(
        total.passed + total.failed > 10_000,
        "the suite should have run at least ten thousand assertions, ran {}",
        total.passed + total.failed
    );
    assert!(
        total.ratio() >= THRESHOLD_1_0,
        "XSD 1.0 conformance regressed to {:.2}% (threshold {THRESHOLD_1_0:.2}%)",
        total.ratio()
    );
    assert!(
        modern.passed + modern.failed > 500,
        "the XSD 1.1 run should exercise at least five hundred assertions, ran {}",
        modern.passed + modern.failed
    );
    assert!(
        modern.ratio() >= THRESHOLD_1_1,
        "XSD 1.1 conformance regressed to {:.2}% (threshold {THRESHOLD_1_1:.2}%)",
        modern.ratio()
    );
    assert!(
        modern_contributed.ratio() >= THRESHOLD_1_1_CONTRIBUTED,
        "XSD 1.1 conformance on the 1.1 contributions regressed to {:.2}% (threshold \
         {THRESHOLD_1_1_CONTRIBUTED:.2}%)",
        modern_contributed.ratio()
    );
}

/// The XSD 1.0 conformance floor this crate must not fall below.
///
/// Each floor is set just under the rate the suite actually reaches, so that
/// any regression — here or in a sibling crate — turns the build red instead
/// of quietly eroding conformance.
///
/// Measured: 39 007 passed, 124 failed — 99.683%. (XSTS uplift: `gMonth`'s
/// withdrawn `--MM--` trailing form, the facet-restriction bound off-by-one,
/// union-member `xsi:type` substitution, local `targetNamespace`, CTA/
/// assertion-visible inheritable attributes, open-content extension
/// inheritance, the `Recurse`/`RecurseAsIfGroup`/`Occurrence Range OK`
/// particle-restriction relaxations, and the §3.17.5.2 ID/IDREF table,
/// §3.4.2.3.3 content-type mapping, §3.4.6.2 clause 1.4.3.2.2.1,
/// §3.10.6.3 wildcard union and §3.16.6.3 clause 2.2.4.3 work — see
/// `compile::restriction`, `compile::types`, `compile::particles`,
/// `compile::checks`, `simple`, `schema::is_derived_from`, `xdm`,
/// `validate::identity`, `validate::content`.)
const THRESHOLD_1_0: f64 = 99.68;

/// The same floor for the XSD 1.1 run over the whole suite.
///
/// Measured: 41 275 passed, 152 failed — 99.633%. (Same uplift as
/// `THRESHOLD_1_0`.)
const THRESHOLD_1_1: f64 = 99.63;

/// The same floor for the XSD 1.1 run over the three 1.1 contributions, which
/// is where the 1.1-only machinery is actually exercised.
///
/// Measured: 2 247 passed, 20 failed — 99.118% (up from 2 197/67 — 97.040%,
/// and from 2 141/105 — 95.325% — before the first XSTS uplift). The residue
/// is: XML 1.1 C0 characters in an instance (`XmlVersions/xv003`, `xv006`,
/// `xv008` — a parser-level gap outside this crate), the `xs:duration`
/// seconds-fraction lexical rule (`Simple/simple086`, in `oxixml-xsd`),
/// `xs:all`-to-`xs:all` subsumption and extension (`All/all244`, `all308`,
/// `all313`, `Wild/wild069`), cyclic `xs:redefine` detection
/// (`ibmMeta` `s4_2_4si01`), per-document `xs:import` licensing
/// (`s4_2_6si01`), the parentless assertion root (`ibmMeta` `d4_3_15ii31`,
/// `ii32`), `xs:openContent` in an `xs:all` under `mode="suffix"`
/// (`Open/open009`), two `xs:defaultOpenContent` applicability cases
/// (`Open/open046`, `open048`), `CTA/cta0001`, `cta0043` and
/// `Assert/assert024` — all recorded rather than silently dropped.
const THRESHOLD_1_1_CONTRIBUTED: f64 = 99.11;
