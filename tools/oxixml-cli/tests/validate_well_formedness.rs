//! `oxixml validate --dtd` and `--schematron` never call valid an instance that is not
//! well-formed, and locate the problem as `oxixml lint` and the other schema languages do.

mod support;

use support::{TempFile, run, run_no_stdin};

/// Declares every element and attribute the instances below use, so that only a
/// well-formedness error can keep one from being valid.
const DTD: &str = "<!ELEMENT doc ANY>\n<!ELEMENT item ANY>\n<!ATTLIST item n CDATA #IMPLIED>\n\
                   <!ELEMENT p:item ANY>\n<!ATTLIST item p:n CDATA #IMPLIED>\n";

const RNG: &str = r#"<grammar xmlns="http://relaxng.org/ns/structure/1.0">
  <start><ref name="any"/></start>
  <define name="any">
    <element><anyName/>
      <zeroOrMore><choice><attribute><anyName/></attribute><text/><ref name="any"/></choice></zeroOrMore>
    </element>
  </define>
</grammar>
"#;

/// Instances `oxixml lint` rejects, each as a file would hold it.
const NOT_WELL_FORMED: [&str; 12] = [
    "<doc>\n  <item n=\"a<b\">1</item>\n</doc>\n",
    "<doc>\n  <item>\u{1}</item>\n</doc>\n",
    "<doc>\n  <item>1</item>\n</doc>\ntrailing\n",
    "x<doc>\n  <item>1</item>\n</doc>\n",
    "<doc/>\n<doc/>\n",
    "<doc>\n  <item n=\"1\" n=\"2\">1</item>\n</doc>\n",
    "<doc>\n  <item>1</doc>\n</item>\n",
    "<doc>\n  <p:item>1</p:item>\n</doc>\n",
    "<doc>\n  <item p:n=\"1\">1</item>\n</doc>\n",
    "<?xml version=\"1.0\"?>\n<!-- a -- b -->\n<doc/>\n",
    "\u{feff}\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<doc/>\n",
    "",
];

/// The `<path>:<line>:<col>` with which `report` locates a problem in `path`.
fn location_of<'a>(report: &'a str, path: &str) -> Option<&'a str> {
    let located = report.get(report.find(path)?..)?;
    let (end, _) = located.get(path.len()..)?.match_indices(':').nth(2)?;
    located.get(..path.len() + end)
}

#[test]
fn an_instance_lint_rejects_is_never_valid_and_is_located_where_lint_locates_it() {
    let dtd = TempFile::new("wf-dtd", "dtd", DTD);
    let rng = TempFile::new("wf-rng", "rng", RNG);
    for text in NOT_WELL_FORMED {
        let instance = TempFile::new("wf-instance", "xml", text);
        let path = instance.path();
        let (lint_status, lint_stdout, lint_stderr) = run_no_stdin(&["lint", path]);
        assert_eq!(lint_status, 3, "{text:?}: {lint_stderr}");
        let linted = location_of(&lint_stdout, path);
        assert!(linted.is_some(), "{text:?}: {lint_stdout}");

        let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", dtd.path(), path]);
        assert_eq!(status, 2, "{text:?}: {stdout} {stderr}");
        assert!(stdout.is_empty(), "{text:?}: {stdout}");
        assert!(
            stderr.starts_with(&format!("oxixml validate: error: {path}:")),
            "{text:?}: {stderr}"
        );
        assert_eq!(location_of(&stderr, path), linted, "{text:?}: {stderr}");

        // Reported word for word as the other schema languages report it.
        let (rng_status, _rng_stdout, rng_stderr) =
            run_no_stdin(&["validate", "--rng", rng.path(), path]);
        assert_eq!(rng_status, 2, "{text:?}: {rng_stderr}");
        assert_eq!(stderr, rng_stderr, "{text:?}");
    }
}

#[test]
fn an_instance_read_from_stdin_is_checked_too() {
    let dtd = TempFile::new("wf-stdin-dtd", "dtd", DTD);
    for text in NOT_WELL_FORMED {
        let (status, stdout, stderr) =
            run(&["validate", "--dtd", dtd.path(), "-"], text.as_bytes());
        assert_eq!(status, 2, "{text:?}: {stdout} {stderr}");
        assert!(stdout.is_empty(), "{text:?}: {stdout}");
        assert!(
            stderr.starts_with("oxixml validate: error: <stdin>:"),
            "{text:?}: {stderr}"
        );
    }
    let (status, stdout, stderr) = run(
        &["validate", "--dtd", dtd.path(), "-"],
        b"<doc>\n  <item n=\"1\">1</item>\n</doc>\n",
    );
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "<stdin>: valid\n");
}

#[test]
fn schematron_checks_the_instance_as_the_other_schema_languages_do() {
    let schema = TempFile::new(
        "wf-sch",
        "sch",
        "<schema xmlns=\"http://purl.oclc.org/dsdl/schematron\"/>\n",
    );
    let rng = TempFile::new("wf-sch-rng", "rng", RNG);
    for text in [
        "<doc>\n  <?p:q x?>\n</doc>\n",
        "<!DOCTYPE doc [<!ENTITY a:b \"x\">]>\n<doc>&a:b;</doc>\n",
        "<doc>\n  <item>\u{1}</item>\n</doc>\n",
    ] {
        let instance = TempFile::new("wf-sch-instance", "xml", text);
        let path = instance.path();
        let (status, stdout, stderr) =
            run_no_stdin(&["validate", "--schematron", schema.path(), path]);
        assert_eq!(status, 2, "{text:?}: {stdout} {stderr}");
        let (_rng_status, _rng_stdout, rng_stderr) =
            run_no_stdin(&["validate", "--rng", rng.path(), path]);
        assert_eq!(stderr, rng_stderr, "{text:?}");
    }
}

#[test]
fn what_the_dtd_takes_the_place_of_is_checked_as_well() {
    // The external DTD takes the place of the external subset the instance names, and the
    // comments and processing instructions of the prolog are dropped, so a problem there is
    // found in the instance as given.
    let dtd = TempFile::new("wf-prolog-dtd", "dtd", DTD);
    for (text, line_and_column) in [
        ("<!DOCTYPE doc [<!ELEMENT doc ANY]>\n<doc/>\n", "1:1"),
        ("<?xml version=\"1.0\"?>\n<?pi x?>\njunk\n<doc/>\n", "2:9"),
        (
            "<!DOCTYPE doc [\n<!ENTITY e \"<item>\">\n]>\n<doc>&e;</doc>\n",
            "4:6",
        ),
    ] {
        let instance = TempFile::new("wf-prolog-instance", "xml", text);
        let path = instance.path();
        let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", dtd.path(), path]);
        assert_eq!(status, 2, "{text:?}: {stdout} {stderr}");
        assert_eq!(
            location_of(&stderr, path),
            Some(format!("{path}:{line_and_column}").as_str()),
            "{text:?}: {stderr}"
        );
    }
    // What the DTD declares is there to be used, even in an attribute value, where a parser
    // that does not read the DTD cannot expand it: that is no well-formedness error (XML 1.0
    // §4.1), and the DTD validator expands it.
    let entities = TempFile::new(
        "wf-entities-dtd",
        "dtd",
        &format!("{DTD}<!ENTITY nbsp \"&#160;\">\n"),
    );
    let instance = TempFile::new(
        "wf-entities-instance",
        "xml",
        "<!DOCTYPE doc SYSTEM \"elsewhere.dtd\">\n<doc><item n=\"a&nbsp;b\">a&nbsp;b</item></doc>\n",
    );
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--dtd", entities.path(), instance.path()]);
    assert_eq!(status, 0, "{stdout} {stderr}");
    assert!(stdout.ends_with(": valid\n"), "{stdout}");
}

#[test]
fn a_document_type_declaration_nested_too_deeply_to_check_is_refused_cleanly() {
    // The parser bounds the nesting of the groups of a content model, so a declaration nested
    // this deeply is refused as not well-formed, where the declaration is, by every command
    // that reads it, rather than followed off the stack.
    let dtd = TempFile::new("wf-deep-dtd", "dtd", DTD);
    let rng = TempFile::new("wf-deep-rng", "rng", RNG);
    let rnc = TempFile::new(
        "wf-deep-rnc",
        "rnc",
        "start = any\nany = element * { (attribute * { text } | text | any)* }\n",
    );
    let xsd = TempFile::new(
        "wf-deep-xsd",
        "xsd",
        "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\"><xs:element name=\"doc\"/>\
         </xs:schema>\n",
    );
    let schematron = TempFile::new(
        "wf-deep-sch",
        "sch",
        "<schema xmlns=\"http://purl.oclc.org/dsdl/schematron\"/>\n",
    );
    let depth = 100_000;
    let text = format!(
        "<!DOCTYPE doc [<!ELEMENT doc {}item{}>]>\n<doc/>\n",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let instance = TempFile::new("wf-deep-instance", "xml", &text);
    let path = instance.path();
    let message = "1:16: XML parse error: not well-formed document: the content model of the \
                   element type `doc` nests its groups more than 256 deep";
    for flag in ["--dtd", "--rng", "--rnc", "--xsd", "--schematron"] {
        let schema = match flag {
            "--dtd" => dtd.path(),
            "--rng" => rng.path(),
            "--rnc" => rnc.path(),
            "--xsd" => xsd.path(),
            _ => schematron.path(),
        };
        let (status, stdout, stderr) = run_no_stdin(&["validate", flag, schema, path]);
        assert_eq!(status, 2, "{flag}: {stdout} {stderr}");
        assert!(stdout.is_empty(), "{flag}: {stdout}");
        assert!(
            stderr.starts_with(&format!("oxixml validate: error: {path}:{message}")),
            "{flag}: {stderr}"
        );
    }
    let (status, stdout, stderr) = run_no_stdin(&["lint", path]);
    assert_eq!(status, 3, "{stdout} {stderr}");
    assert!(
        stdout.starts_with(&format!(
            "{path}:1:16: error: not well-formed document: the content model of the element \
             type `doc` nests its groups more than 256 deep"
        )),
        "{stdout}"
    );
}
