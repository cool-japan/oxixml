//! The html5lib-tests tree construction conformance harness.
//!
//! The HTML standard's tree construction tests are `.dat` files that lived in
//! [html5lib-tests](https://github.com/html5lib/html5lib-tests) until 26 June
//! 2026 and are kept since then in `html/syntax/parsing/resources` of
//! [web-platform-tests](https://github.com/web-platform-tests/wpt) alone. They
//! are not vendored into this workspace, so this harness **discovers them
//! through environment variables and skips, with a `SKIPPED` line, when neither
//! names them**:
//!
//! * `OXIXML_HTML5LIB_TESTS_DIR` — a checkout of web-platform-tests, one of
//!   html5lib-tests from before that date, or the directory with the `.dat`
//!   files itself.
//! * `OXIXML_XML_SUITES_DIR` — a directory of vendored conformance suites,
//!   searched for a `wpt` or an `html5lib-tests` checkout. This is the variable
//!   the rest of this workspace's conformance harnesses share.
//!
//! Run them with, for example:
//!
//! ```sh
//! OXIXML_XML_SUITES_DIR=/path/to/suites \
//!   cargo test -p oxixml-html --test html5lib -- --nocapture
//! ```
//!
//! A second test in this file reuses the same corpus for a different
//! question: `streaming_matches_one_shot_over_the_suite` feeds every one of
//! these documents to [`oxixml_html::StreamingParser`] a few bytes at a time
//! and requires the tree to come out identical to the one-shot parse of the
//! same bytes. It compares the parser against itself rather than against the
//! suite's expected trees, so it runs the `scripted/` blocks too.
//!
//! The harness prints a per-file pass count so that a regression is visible
//! even when the overall assertion still passes, and prints every skipped
//! group with the justification that permits the skip. A file with an
//! `#encoding` heading is none of these: the `encoding/` files of html5lib-tests
//! use the same `#data` framing but assert the encoding sniffing algorithm of
//! HTML § 13.2.3 rather than a document tree, and are covered by
//! `tests/encoding_suite.rs`.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use oxixml_html::{
    Namespace, ParseOptions, StreamingParser, dump_tree, parse_document_with, parse_fragment_with,
};

/// Where the tree construction files are in a checkout of web-platform-tests.
const WPT_RESOURCES: &str = "html/syntax/parsing/resources";

/// Resolves one candidate root to the directory that actually holds the
/// tree construction `.dat` files.
///
/// The `encoding/` directory of html5lib-tests holds `.dat` files too, so
/// neither a root above it nor that directory itself may be taken for them.
fn resolve_suite_dir(root: &Path) -> Option<PathBuf> {
    [
        root.join(WPT_RESOURCES),
        root.join("wpt").join(WPT_RESOURCES),
        root.join("tree-construction"),
        root.join("html5lib-tests").join("tree-construction"),
        root.to_path_buf(),
    ]
    .into_iter()
    .find(|dir| holds_tree_construction_files(dir))
}

/// Whether `dir` itself, not a directory below it, has `.dat` files whose
/// blocks expect a tree.
fn holds_tree_construction_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.extension().is_some_and(|extension| extension == "dat")
            && fs::read_to_string(path)
                .is_ok_and(|text| text.lines().any(|line| line == "#document"))
    })
}

/// Says that the tests of this file do not run, and where they could be found.
fn report_absent_suite() {
    let _ = writeln!(
        std::io::stderr(),
        "SKIPPED: neither OXIXML_HTML5LIB_TESTS_DIR nor OXIXML_XML_SUITES_DIR leads to the HTML \
         tree construction tests, which since 26 June 2026 are in {WPT_RESOURCES} of \
         web-platform-tests and no longer in html5lib-tests"
    );
}

/// Locates the directory holding the `.dat` files, if the environment names
/// one.
fn suite_dir() -> Option<PathBuf> {
    for variable in ["OXIXML_HTML5LIB_TESTS_DIR", "OXIXML_XML_SUITES_DIR"] {
        let Some(raw) = env::var_os(variable) else {
            continue;
        };
        if let Some(dir) = resolve_suite_dir(Path::new(&raw)) {
            return Some(dir);
        }
    }
    None
}

fn dat_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = BTreeSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "dat") {
                files.insert(path);
            }
        }
    }
    files.into_iter().collect()
}

/// Whether `path` is one of the files whose trees a script produces: those of
/// `scripted/` in html5lib-tests, `scripted_*.dat` in web-platform-tests.
fn is_scripted(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "scripted")
        || path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("scripted_"))
}

/// One `.dat` test case.
#[derive(Debug, Default)]
struct Case {
    data: String,
    document: String,
    fragment_context: Option<String>,
    scripting: Option<bool>,
}

/// Splits a `.dat` file into its test cases.
fn parse_dat(text: &str) -> Vec<Case> {
    const HEADINGS: [&str; 8] = [
        "#description",
        "#data",
        "#errors",
        "#new-errors",
        "#document-fragment",
        "#script-on",
        "#script-off",
        "#document",
    ];

    let mut cases = Vec::new();
    let mut current: Option<Case> = None;
    let mut section = String::new();
    let mut buffer = String::new();

    let flush = |case: &mut Case, section: &str, buffer: &mut String| {
        let content = std::mem::take(buffer);
        match section {
            "#data" => {
                // "the test data ... with the final newline (on the last line)
                // removed" — exactly one, so that a test whose input really
                // ends in a newline keeps it.
                let mut content = content;
                content.pop();
                case.data = content;
            }
            "#document-fragment" => {
                case.fragment_context = Some(content.trim().to_owned());
            }
            "#document" => {
                let mut content = content;
                if content.ends_with("\n\n") {
                    content.pop();
                }
                case.document = content;
            }
            _ => {}
        }
    };

    for line in text.split('\n') {
        if HEADINGS.contains(&line) {
            if let Some(case) = current.as_mut() {
                flush(case, &section, &mut buffer);
            }
            // A block starts with its `#description`, if it has one.
            if line == "#description" || (line == "#data" && section != "#description") {
                if let Some(case) = current.take() {
                    cases.push(case);
                }
                current = Some(Case::default());
            }
            if let Some(case) = current.as_mut() {
                match line {
                    "#script-on" => case.scripting = Some(true),
                    "#script-off" => case.scripting = Some(false),
                    _ => {}
                }
            }
            section = line.to_owned();
            buffer.clear();
        } else {
            buffer.push_str(line);
            buffer.push('\n');
        }
    }
    if let Some(mut case) = current {
        flush(&mut case, &section, &mut buffer);
        cases.push(case);
    }
    cases
}

impl Case {
    /// The values of the scripting flag the block applies to: the one its
    /// `#script-on` or `#script-off` heading names, or both without one.
    fn scripting_modes(&self) -> &'static [bool] {
        match self.scripting {
            None => &[false, true],
            Some(false) => &[false],
            Some(true) => &[true],
        }
    }
}

/// Runs one case with the scripting flag given and returns the actual dump.
fn run_case(case: &Case, scripting: bool) -> String {
    let options = ParseOptions::new().with_scripting(scripting);
    match &case.fragment_context {
        None => dump_tree(&parse_document_with(&case.data, &options)),
        Some(context) => {
            let (namespace, name) = match context.split_once(' ') {
                Some(("svg", name)) => (Namespace::Svg, name),
                Some(("math", name)) => (Namespace::MathMl, name),
                _ => (Namespace::Html, context.as_str()),
            };
            dump_tree(&parse_fragment_with(&case.data, namespace, name, &options))
        }
    }
}

/// Runs one case through the chunk-fed parser, `size` bytes at a time.
fn run_case_streamed(case: &Case, size: usize) -> String {
    let options = ParseOptions::new().with_scripting(case.scripting.unwrap_or(false));
    let mut parser = match &case.fragment_context {
        None => StreamingParser::with_options(&options),
        Some(context) => {
            let (namespace, name) = match context.split_once(' ') {
                Some(("svg", name)) => (Namespace::Svg, name),
                Some(("math", name)) => (Namespace::MathMl, name),
                _ => (Namespace::Html, context.as_str()),
            };
            StreamingParser::fragment(namespace, name, &options)
        }
    };
    for chunk in case.data.as_bytes().chunks(size) {
        parser.write(chunk);
    }
    dump_tree(&parser.finish())
}

/// A skipped group of cases, with the justification that permits the skip.
struct Skip {
    reason: &'static str,
    cases: usize,
}

#[test]
fn tree_construction_suite() {
    let Some(dir) = suite_dir() else {
        report_absent_suite();
        return;
    };

    let files = dat_files(&dir);
    assert!(!files.is_empty(), "no .dat files under {}", dir.display());

    let mut total = 0_usize;
    let mut passed = 0_usize;
    let mut failures: Vec<String> = Vec::new();
    let mut skips: Vec<Skip> = Vec::new();

    for file in &files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        let name = file.file_name().map_or_else(
            || file.display().to_string(),
            |n| n.to_string_lossy().into(),
        );
        let cases = parse_dat(&text);

        // DOCUMENTED SCOPE GAP. The suite's `scripted/` directory, or its
        // `scripted_*.dat` files, are the blocks it marks as requiring an implementation that
        // *executes* scripts: every one of them is `#script-on`, and every one
        // asserts a tree only `document.write` or a DOM mutation performed by
        // the script itself can produce (HTML § 13.2.6.4 hands a `script`
        // element to § 4.12.1's execution steps, which need a JavaScript
        // engine). This crate is a parser, not a user agent, and says so in its
        // crate documentation; these blocks are counted as skips, never passes.
        if is_scripted(file) {
            skips.push(Skip {
                reason: "scripted tests: blocks whose expected tree is produced by \
                         executing a script (document.write, or a script-driven DOM mutation), \
                         which needs the JavaScript engine this crate deliberately does not have",
                cases: cases.len(),
            });
            eprintln!("{name} (scripted): {} case(s) skipped", cases.len());
            continue;
        }

        let mut file_passed = 0_usize;
        for case in &cases {
            total += 1;
            // The dump of the first mode whose tree is not the expected one.
            let wrong = case.scripting_modes().iter().find_map(|&scripting| {
                let actual = run_case(case, scripting);
                (actual.trim_end_matches('\n') != case.document.trim_end_matches('\n'))
                    .then_some(actual)
            });
            let Some(actual) = wrong else {
                passed += 1;
                file_passed += 1;
                continue;
            };
            if failures.len() < 40 {
                failures.push(format!(
                    "{name}: input {:?}{}\n--- expected ---\n{}--- actual ---\n{}",
                    case.data,
                    case.fragment_context
                        .as_ref()
                        .map_or(String::new(), |context| format!(" (fragment: {context})")),
                    case.document,
                    actual
                ));
            }
        }
        eprintln!("{name}: {file_passed}/{} passed", cases.len());
    }

    eprintln!("html5lib tree construction: {passed}/{total} passed");
    for skip in &skips {
        eprintln!("  skipped {} case(s): {}", skip.cases, skip.reason);
    }
    for failure in &failures {
        eprintln!("{failure}");
    }

    // The bar is deliberately expressed as a ratio so that adding new upstream
    // tests cannot turn into a spurious failure, while a real regression in the
    // parser still trips it.
    //
    // At the time of writing the parser passes all 1967 runnable blocks,
    // including the four `<selectedcontent>` blocks of `webkit02.dat` that
    // used to be a known gap: the content they expect inside
    // `<selectedcontent>` is produced by HTML's "clone an option into a
    // selectedcontent" algorithm, which the `option` and `selectedcontent`
    // elements run from their own insertion/connection/pop reactions — DOM
    // behaviour that the tree builder now reproduces (see
    // `trees/oxixml-html/src/tree/select.rs`) even though it happens
    // logically *alongside* rather than inside § 13.2.6 tree construction
    // proper. The floor is ratcheted to the full ratio to lock that in: any
    // regression at all should trip this assertion.
    let ratio = passed as f64 / total as f64;
    assert!(
        ratio >= 1.0,
        "html5lib tree construction pass rate dropped to {passed}/{total}"
    );
}

/// A checkout of html5lib-tests from after 26 June 2026 has `encoding/*.dat` but no
/// tree construction tests, and those files must not be run as if they were.
#[test]
fn only_files_that_expect_a_tree_are_taken_for_the_suite() -> std::io::Result<()> {
    let root = env::temp_dir().join(format!("oxixml-html-html5lib-{}", std::process::id()));
    let encoding = root.join("html5lib-tests").join("encoding");
    fs::create_dir_all(&encoding)?;
    fs::write(encoding.join("a.dat"), "#data\n<p>\n#encoding\nutf-8\n")?;
    let without =
        [&root, &root.join("html5lib-tests"), &encoding].map(|dir| resolve_suite_dir(dir));

    let block = "#description\nwhat it is about\n#data\n<p>\n#errors\n#document\n| <p>\n";
    let mut found = Vec::new();
    for (checkout, directory) in [
        ("html5lib-tests", "tree-construction"),
        ("wpt", WPT_RESOURCES),
    ] {
        let tree = root.join(checkout).join(directory);
        fs::create_dir_all(&tree)?;
        fs::write(tree.join("b.dat"), format!("{block}\n{block}"))?;
        for dir in [&root, &root.join(checkout), &tree] {
            found.push((resolve_suite_dir(dir), tree.clone()));
        }
    }
    fs::remove_dir_all(&root)?;

    assert_eq!(without, [None, None, None]);
    for (actual, expected) in found {
        assert_eq!(actual, Some(expected));
    }
    let cases = parse_dat(&format!("{block}\n{block}"));
    assert_eq!(cases.len(), 2);
    for case in cases {
        assert_eq!(
            (case.data.as_str(), case.document.trim_end()),
            ("<p>", "| <p>")
        );
    }
    assert!(is_scripted(Path::new("resources/scripted_ark.dat")));
    assert!(is_scripted(Path::new("tree-construction/scripted/ark.dat")));
    assert!(!is_scripted(Path::new("resources/scriptdata01.dat")));
    Ok(())
}

/// Every document in the suite, fed to the parser in chunks, has to produce
/// the same tree as the same document parsed in one piece.
///
/// The conformance test above proves the parser is right about two thousand
/// documents; this one proves that being handed those documents a few bytes at
/// a time changes nothing at all — which is the whole promise of
/// [`StreamingParser`], and the only way to be sure that neither the
/// tokenizer's resumption points nor the insertion modes' handling of a
/// character run depend on where a chunk happens to end. The suite is the
/// right corpus for it precisely because it is a catalogue of the constructs
/// the two stages find hard.
#[test]
fn streaming_matches_one_shot_over_the_suite() {
    let Some(dir) = suite_dir() else {
        report_absent_suite();
        return;
    };

    let files = dat_files(&dir);
    assert!(!files.is_empty(), "no .dat files under {}", dir.display());

    let mut compared = 0_usize;
    let mut failures: Vec<String> = Vec::new();

    for file in &files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        let name = file.file_name().map_or_else(
            || file.display().to_string(),
            |n| n.to_string_lossy().into(),
        );
        // Unlike the conformance walk, the `scripted/` blocks are worth
        // running here: nothing is compared against an expected tree, only the
        // chunked parse against the one-shot parse of the same bytes, and
        // whatever those blocks make the parser do it has to do identically
        // either way.
        for case in parse_dat(&text) {
            let expected = run_case(&case, case.scripting.unwrap_or(false));
            // One byte at a time is the extreme, where every character
            // reaches tree construction in a token of its own; the others
            // land chunk boundaries on a different offset of every construct.
            for size in [1, 2, 3, 7] {
                compared += 1;
                let actual = run_case_streamed(&case, size);
                if actual != expected && failures.len() < 20 {
                    failures.push(format!(
                        "{name}: {size} byte chunks diverged for {:?}\n\
                         --- one shot ---\n{expected}--- streamed ---\n{actual}",
                        case.data
                    ));
                }
            }
        }
    }

    eprintln!("html5lib streaming differential: {compared} chunked parses compared");
    for failure in &failures {
        eprintln!("{failure}");
    }
    assert!(
        failures.is_empty(),
        "{} chunked parse(s) did not match the one-shot parse",
        failures.len()
    );
}
