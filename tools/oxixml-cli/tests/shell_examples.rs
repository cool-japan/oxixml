//! What the documentation shows for a shell, run with the program of this build: the audit with all
//! ten subcommands, `examples/oxixml-10way.sh`, and the recipes in the README of this crate.
//!
//! The published crate comes without the script, and the tests of it do nothing there.

#![cfg(unix)]

mod support;

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use support::Directory;

const DOCUMENT: &str = "<?xml version=\"1.0\"?>\n<r><a x=\"1\"/><b>t</b></r>\n";

/// What the self-test prints below its heading; the README of the workspace shows some of these lines.
const SELF_TEST: &str = r#"status_bitmask   : 0 (0=ok, bit0=command line, bit1=processing, bit2=invalid)
stage_rcs        : canon_c14n11=0 canon_exc=0 canon_rdfc_direct=0 fmt_indent2=0 fmt_preserve=0 hdt_dump_rdfc=0 hdt_stats=0 lint=0 query_xpath31=0 sparql_parse=0 svg_lint=0 svg_min=0 svg_stats=0 validate_rnc=0 validate_schematron=0 xquery_results_tsv=0 xsl_rdf_hdt_build=0
utf8_xml_decl    : <?xml version="1.0" encoding="UTF-8"?>
fmt_bytes        : indent2=289B  preserve_space=300B
xpath_3_1        : bundle|3|6
xml_c14n11_sha   : 16810c0a7b274ed87c1ee565... (with comments)
xml_excc14n_sha  : ddeb76fd052eb846d27ccc45... (without comments)
rdfc10_direct    : 78c5efc03ed660d372afdd1f...
rdfc10_via_hdt   : 78c5efc03ed660d372afdd1f...
rdfc10_proof     : MATCH (blank-node isomorphic)
"#;

/// Whether the system has `program`; says on standard error what is skipped without it.
fn has(program: &str) -> bool {
    let found = Command::new(program)
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_ok();
    if !found {
        eprintln!("SKIPPED: this test needs {program}");
    }
    found
}

/// Runs the script with `arguments` in `directory`, or returns `None` where there is no script or
/// no bash.
fn audit(directory: &Directory, arguments: &[&str]) -> Option<Output> {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/oxixml-10way.sh");
    let script = script.canonicalize().ok()?;
    if !has("bash") {
        return None;
    }
    let output = Command::new("bash")
        .arg(script)
        .args(arguments)
        .current_dir(directory.name(""))
        .env("OXI", env!("CARGO_BIN_EXE_oxixml"))
        .env("TMPDIR", directory.name(""))
        .env_remove("RUN_ID")
        .stdin(Stdio::null())
        .output()
        .expect("bash runs the script");
    Some(output)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[track_caller]
fn assert_status(output: &Output, expected: i32) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{}{}",
        text(&output.stdout),
        text(&output.stderr)
    );
}

#[test]
fn the_self_test_passes_and_always_gives_the_same_hashes() {
    let directory = Directory::new("example-self-test");
    let Some(output) = audit(&directory, &[]) else {
        return;
    };
    assert_status(&output, 0);
    let report = text(&output.stdout);
    let (heading, rest) = report.split_once('\n').expect("a report of several lines");
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        heading,
        format!("=== oxixml {version}: ten subcommands, one audit ===")
    );
    assert!(rest.starts_with(SELF_TEST), "{report}");
    assert!(rest.contains(" balanced=yes ops=project,"), "{report}");
    assert!(rest.contains("\n\"item\"\t1\t3\n"), "{report}");
    assert!(rest.contains("\ntriples: 6\n"), "{report}");
    let left = std::fs::read_dir(directory.name("")).expect("reads the directory");
    assert_eq!(left.count(), 0, "the script leaves nothing behind");
}

/// Without `-s` the list of schemas is empty, which the bash of macOS takes for an unset variable.
#[test]
fn a_document_needs_no_schema() {
    let directory = Directory::new("example-no-schema");
    directory.file("doc.xml", DOCUMENT);
    let Some(output) = audit(&directory, &["doc.xml"]) else {
        return;
    };
    assert_status(&output, 0);
    let report = text(&output.stdout);
    assert!(report.contains("\nxpath_3_1        : r|3|1\n"), "{report}");
    assert!(report.contains("\nrdfc10_proof     : MATCH "), "{report}");
}

#[test]
fn an_invalid_document_and_a_malformed_one_end_with_3() {
    let directory = Directory::new("example-invalid");
    directory.file("doc.xml", DOCUMENT);
    directory.file("rule.rnc", "start = element r { element c { empty } }");
    directory.file("malformed.xml", "<r><a></r>");
    let Some(output) = audit(&directory, &["doc.xml", "-s", "rule.rnc"]) else {
        return;
    };
    assert_status(&output, 3);
    assert!(text(&output.stdout).contains(" validate_rnc=3 "));
    let diagnostics = text(&output.stderr);
    assert!(
        diagnostics.contains(":2:4: error: element `a` is not allowed here"),
        "{diagnostics}"
    );
    if let Some(output) = audit(&directory, &["malformed.xml"]) {
        assert_status(&output, 3);
        assert!(text(&output.stderr).contains(":1:7: error: ill-formed document"));
    }
}

#[test]
fn an_include_is_found_next_to_a_document_whose_path_needs_escaping() {
    let directory = Directory::new("example-include");
    directory.file("a b/Ünï 100%/part.xml", "<part/>");
    let document = directory.file(
        "a b/Ünï 100%/doc.xml",
        "<r xmlns:xi=\"http://www.w3.org/2001/XInclude\"><xi:include href=\"part.xml\"/></r>",
    );
    let Some(output) = audit(&directory, &[&document, "-x"]) else {
        return;
    };
    assert_status(&output, 0);
    let report = text(&output.stdout);
    assert!(report.contains("\nxpath_3_1        : r|2|1\n"), "{report}");
}

/// Only a document whose root is an `svg` goes to `oxixml svg` itself.
#[test]
fn a_drawing_inside_another_document_does_not_make_it_an_svg() {
    let directory = Directory::new("example-svg");
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>";
    directory.file("drawing.svg", svg);
    directory.file("page.xml", &format!("<html><body>{svg}</body></html>"));
    for (name, source) in [("drawing.svg", "input"), ("page.xml", "synthesized")] {
        let Some(output) = audit(&directory, &[name]) else {
            return;
        };
        assert_status(&output, 0);
        let report = text(&output.stdout);
        let expected = format!("\nsvg_audit        : src={source} ");
        assert!(report.contains(&expected), "{name}: {report}");
    }
}

/// The shell code of one recipe in the README: the block after the text `lead`.
fn recipe(lead: &str) -> &'static str {
    let readme = include_str!("../README.md");
    let (_, rest) = readme
        .split_once(lead)
        .expect("the recipe is in the README");
    let (_, rest) = rest.split_once("```sh\n").expect("the recipe has a block");
    let (code, _) = rest.split_once("```").expect("the block ends");
    code
}

/// Runs a recipe as a reader would, with the program of this build as `oxixml`.
fn cook(directory: &Directory, code: &str) -> (Option<i32>, String) {
    let program = PathBuf::from(env!("CARGO_BIN_EXE_oxixml"));
    let own = program.parent().map(PathBuf::from).unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(own).chain(std::env::split_paths(&path)))
        .expect("the directories form a PATH");
    let output = Command::new("bash")
        .args(["-o", "pipefail", "-c", code])
        .current_dir(directory.name(""))
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .expect("bash runs the recipe");
    assert!(output.stderr.is_empty(), "{code}\n{}", text(&output.stderr));
    (output.status.code(), text(&output.stdout))
}

#[test]
fn the_recipe_for_xml_shows_changes_of_content_and_none_of_layout() {
    if !has("bash") {
        return;
    }
    let code = recipe("content of an XML document");
    let old = "<a xmlns:p=\"urn:x\"><p:b y=\"2\" x=\"1\">t &lt; u</p:b><c/></a>\n";
    // Attribute order, quotes, a character reference, CDATA, a comment, an empty element, indentation
    let layout = "<?xml version='1.0'?>\n<a xmlns:p='urn:x'>\n    <p:b x='1'   y='&#50;'>\
                  <![CDATA[t < u]]></p:b>\n    <!-- note -->\n    <c></c>\n</a>\n";
    let directory = Directory::new("recipe-xml");
    directory.file("old.xml", old);
    directory.file("new.xml", layout);
    assert_eq!(cook(&directory, code), (Some(0), String::new()));

    directory.file("new.xml", &layout.replace("&#50;", "3"));
    let (status, shown) = cook(&directory, code);
    assert_eq!(status, Some(1));
    assert!(
        shown.contains("\n-  <p:b xmlns:p=\"urn:x\" x=\"1\" y=\"2\">t &lt; u</p:b>\n+  <p:b"),
        "{shown}"
    );

    // A blank between words is content
    directory.file("old.xml", "<p>one <b>two</b> three</p>");
    directory.file("new.xml", "<p>one <b>two</b>three</p>");
    assert_eq!(cook(&directory, code).0, Some(1));
}

#[test]
fn the_recipe_for_rdf_compares_graphs_over_formats() {
    if !has("bash") {
        return;
    }
    let code = recipe("same RDF graph");
    let jsonld = r#"{"@context": {"f": "http://xmlns.com/foaf/0.1/"}, "@id": "http://e.org/a",
        "f:knows": {"@id": "_:zz9", "f:age": 3, "f:name": "B"}, "f:name": "A"}"#;
    let directory = Directory::new("recipe-rdf");
    directory.file(
        "old.ttl",
        "@prefix f: <http://xmlns.com/foaf/0.1/> .\n\
         <http://e.org/a> f:name \"A\" ; f:knows [ f:name \"B\" ; f:age 3 ] .\n",
    );
    directory.file("new.jsonld", jsonld);
    assert_eq!(cook(&directory, code), (Some(0), String::new()));

    directory.file("new.jsonld", &jsonld.replace("\"B\"", "\"C\""));
    let (status, shown) = cook(&directory, code);
    assert_eq!(status, Some(1));
    assert!(shown.contains("foaf/0.1/name> \"C\" ."), "{shown}");
}

#[test]
fn the_recipe_for_a_gate_ends_with_the_first_file_that_is_wrong() {
    if !has("bash") {
        return;
    }
    let code = recipe("A gate for files");
    let directory = Directory::new("recipe-gate");
    directory.file("feed.rnc", "start = element feed { element n { text }* }");
    let icon = |attribute: &str| {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><rect {attribute}=\"1\"/></svg>")
    };
    for (feed, attribute, expected) in [
        ("<feed><n>1</n></feed>", "width", (0, "feed.xml: valid\n")),
        ("<feed><n>1</feed>", "width", (3, "feed.xml:1:11: error: ")),
        ("<feed><n>1</n></feed>", "widht", (3, "`widht`")),
        ("<feed><m>1</m></feed>", "width", (3, "`m` is not allowed")),
    ] {
        directory.file("feed.xml", feed);
        directory.file("icon.svg", &icon(attribute));
        let (status, shown) = cook(&directory, code);
        assert_eq!(status, Some(expected.0), "{shown}");
        assert!(shown.contains(expected.1), "{shown}");
    }
}

#[test]
fn the_recipe_for_jq_gives_it_json() {
    if !has("bash") || !has("jq") {
        return;
    }
    let directory = Directory::new("recipe-jq");
    directory.file(
        "doc.xml",
        "<stock><item id=\"a1\" n=\"3\"/><item id=\"b2\" n=\"12\"/></stock>",
    );
    assert_eq!(
        cook(&directory, recipe("XML for `jq`")),
        (Some(0), "{\"id\":\"b2\",\"count\":12}\n".to_owned())
    );
}
