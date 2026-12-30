//! Integration tests for `oxixml validate`, covering all five schema kinds it supports.

mod support;

use support::{Directory, TempFile, run, run_no_stdin};

const XSD_FIXTURE: &str = r#"<?xml version="1.0"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
  <xs:element name="root" type="xs:string"/>
</xs:schema>
"#;

const DTD_FIXTURE: &str = "<!ELEMENT root (#PCDATA)>\n";

const RNG_FIXTURE: &str = r#"<element name="root" xmlns="http://relaxng.org/ns/structure/1.0">
  <text/>
</element>
"#;

const RNC_FIXTURE: &str = "element root { text }\n";

const SCHEMATRON_FIXTURE: &str = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
  <pattern id="p1">
    <rule context="root">
      <assert test="item">a root must have an item</assert>
    </rule>
  </pattern>
</schema>
"#;

#[test]
fn help_is_rendered() {
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--help"]);
    assert_eq!(status, 0);
    assert!(stdout.contains("oxixml validate"));
    assert!(stderr.is_empty());
}

#[test]
fn xsd_happy_path_and_validation_failure() {
    let schema = TempFile::new("validate-xsd", "xsd", XSD_FIXTURE);
    let valid = TempFile::new("validate-xsd-valid", "xml", "<root>hello</root>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--xsd", schema.path(), valid.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("valid"));

    let invalid = TempFile::new("validate-xsd-invalid", "xml", "<other/>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--xsd", schema.path(), invalid.path()]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("error"));
}

#[test]
fn xsd_errors_name_the_line_and_column_of_the_instance_and_of_the_schema() {
    let schema = TempFile::new(
        "validate-xsd-located",
        "xsd",
        "<xs:schema xmlns:xs='http://www.w3.org/2001/XMLSchema'>
           <xs:element name='root'><xs:complexType>
             <xs:attribute name='n' type='xs:date'/>
           </xs:complexType></xs:element>
         </xs:schema>",
    );
    let (status, stdout, stderr) = run(
        &["validate", "--xsd", schema.path(), "-"],
        b"<!-- c -->\n<root\n  n='x'/>",
    );
    assert_eq!(status, 3, "{stderr}");
    assert!(
        stdout.starts_with("<stdin>:3:3: error: [cvc-datatype-valid.1.2.1] /root[1]/@n: "),
        "{stdout}"
    );

    let bad = TempFile::new(
        "validate-xsd-bad",
        "xsd",
        "<xs:schema xmlns:xs='http://www.w3.org/2001/XMLSchema'>\n  <xs:element name='root' type='nope'/>\n</xs:schema>",
    );
    let (status, _, stderr) = run(&["validate", "--xsd", bad.path(), "-"], b"<root/>");
    assert_eq!(status, 2, "{stderr}");
    assert!(
        stderr.contains(&format!("line 2, column 3 of `{}`", bad.path())),
        "{stderr}"
    );
}

#[test]
fn xsd_instance_can_be_read_from_stdin() {
    let schema = TempFile::new("validate-xsd-stdin", "xsd", XSD_FIXTURE);
    let (status, stdout, stderr) = run(
        &["validate", "--xsd", schema.path(), "-"],
        b"<root>hi</root>",
    );
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("valid"));
}

#[test]
fn dtd_happy_path_and_validation_failure() {
    let dtd = TempFile::new("validate-dtd", "dtd", DTD_FIXTURE);
    let valid = TempFile::new("validate-dtd-valid", "xml", "<root>hello</root>");
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", dtd.path(), valid.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("valid"));

    let invalid = TempFile::new("validate-dtd-invalid", "xml", "<root><child/></root>");
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", dtd.path(), invalid.path()]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("error"));
}

#[test]
fn rng_happy_path_and_validation_failure() {
    let schema = TempFile::new("validate-rng", "rng", RNG_FIXTURE);
    let valid = TempFile::new("validate-rng-valid", "xml", "<root>hello</root>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--rng", schema.path(), valid.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("valid"));

    let invalid = TempFile::new("validate-rng-invalid", "xml", "<root><child/></root>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--rng", schema.path(), invalid.path()]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("error"));
}

#[test]
fn rnc_happy_path_and_validation_failure() {
    let schema = TempFile::new("validate-rnc", "rnc", RNC_FIXTURE);
    let valid = TempFile::new("validate-rnc-valid", "xml", "<root>hello</root>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--rnc", schema.path(), valid.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("valid"));

    let invalid = TempFile::new("validate-rnc-invalid", "xml", "<other/>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--rnc", schema.path(), invalid.path()]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("error"));
}

// Regression test for cool-japan/oxixml#8: RELAX NG diagnostics name the line and column of the
// node where validation failed, for both schema syntaxes.
#[test]
fn issue_8_relaxng_diagnostics_carry_line_and_column() {
    let rng = TempFile::new("validate-rng-position", "rng", RNG_FIXTURE);
    let rnc = TempFile::new("validate-rnc-position", "rnc", RNC_FIXTURE);
    let invalid = TempFile::new(
        "validate-relaxng-position-invalid",
        "xml",
        "<?xml version=\"1.0\"?>\n<root>\n  <child/>\n</root>\n",
    );
    for (flag, schema) in [("--rng", &rng), ("--rnc", &rnc)] {
        let (status, stdout, stderr) =
            run_no_stdin(&["validate", flag, schema.path(), invalid.path()]);
        assert_eq!(status, 3, "{flag}: {stderr}");
        let expected = format!(
            "{}:3:3: error: element `child` is not allowed here",
            invalid.path()
        );
        assert!(stdout.contains(&expected), "{flag}: {stdout}");
    }
}

// Regression test for cool-japan/oxixml#8: an error in a RELAX NG schema written in the XML
// syntax names the line and column of the schema element it was found at, whether the schema
// is read from a file or from standard input.
#[test]
fn issue_8_relaxng_schema_errors_carry_line_and_column() {
    let text = "<element name=\"root\" xmlns=\"http://relaxng.org/ns/structure/1.0\">\n  <txt/>\n</element>\n";
    let schema = TempFile::new("validate-rng-schema-position", "rng", text);
    let instance = TempFile::new("validate-rng-schema-position-instance", "xml", "<root/>");
    let expected = "schema error: line 2, column 3: [RELAX NG \u{a7}3] `txt` is not a pattern";

    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--rng", schema.path(), instance.path()]);
    assert_eq!(status, 2, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains(expected), "{stderr}");

    let (status, stdout, stderr) = run(
        &["validate", "--rng", "-", instance.path()],
        text.as_bytes(),
    );
    assert_eq!(status, 2, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains(expected), "{stderr}");
}

#[test]
fn schematron_happy_path_and_validation_failure() {
    let schema = TempFile::new("validate-sch", "sch", SCHEMATRON_FIXTURE);
    let valid = TempFile::new("validate-sch-valid", "xml", "<root><item/></root>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--schematron", schema.path(), valid.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("valid"));

    let invalid = TempFile::new("validate-sch-invalid", "xml", "<root/>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--schematron", schema.path(), invalid.path()]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("a root must have an item"), "{stdout}");
}

/// ISO/IEC 19757-3:2016 gives a pattern a `documents` attribute, an expression whose value names the
/// documents the pattern applies to. They are relative to the instance, and `doc()` to the schema.
#[test]
fn schematron_reads_the_documents_a_schema_names() {
    let files = Directory::new("schematron-documents");
    let schema = files.file(
        "rules/book.sch",
        "<schema xmlns='http://purl.oclc.org/dsdl/schematron' queryBinding='xslt2'>\
           <pattern documents='/book/chapter/@href'><rule context='chapter'>\
             <assert test='title'>needs a title</assert>\
             <assert test=\"@kind = doc('kinds.xml')/kinds/kind\">unknown kind</assert>\
           </rule></pattern></schema>",
    );
    files.file("rules/kinds.xml", "<kinds><kind>plain</kind></kinds>");
    let book = "<book><chapter href='ch 1.xml'/><chapter href='ch2.xml'/></book>";
    let instance = files.file("text/book.xml", &book.replace("ch 1", "ch%201"));
    files.file("text/ch 1.xml", "<chapter kind='plain'><title/></chapter>");
    files.file("text/ch2.xml", "<chapter kind='plain'><title/></chapter>");
    let arguments = ["validate", "--schematron", &schema, &instance];
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!((status, stderr.as_str()), (0, ""), "{stdout}");

    // The document a problem is in is the one named, not the instance.
    files.file("text/ch2.xml", "<chapter kind='odd'/>");
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("/text/ch2.xml: error"), "{stdout}");
    assert!(stdout.contains("needs a title") && stdout.contains("unknown kind"));
    assert!(!stdout.contains("ch%201.xml"), "{stdout}");

    // A document that is not there is an error of the run, not of the instance.
    let absent = files.file("text/absent.xml", "<book><chapter href='no.xml'/></book>");
    let (status, _, stderr) = run_no_stdin(&["validate", "--schematron", &schema, &absent]);
    assert_eq!(status, 2);
    assert!(stderr.contains("no.xml"), "{stderr}");

    // The catalog is asked first.
    let catalog = files.file(
        "catalog.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
           <uri name='urn:example:chapter' uri='text/ch2.xml'/></catalog>",
    );
    let named = files.file(
        "text/named.xml",
        "<book><chapter href='urn:example:chapter'/></book>",
    );
    let (status, stdout, stderr) = run_no_stdin(&[
        "validate",
        "--schematron",
        &schema,
        "--catalog",
        &catalog,
        &named,
    ]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("unknown kind"), "{stdout}");
}

/// A rule whose context has no node for a value never fires: the schema is in use, and the author is
/// told. The instance is as valid as it is.
#[test]
fn schematron_warns_of_a_context_that_matches_nothing() {
    let schema = TempFile::new(
        "validate-sch-warning",
        "sch",
        "<schema xmlns='http://purl.oclc.org/dsdl/schematron'><pattern>\
           <rule context=\"root = 'x'\"><assert test='false()'>never</assert></rule>\
         </pattern></schema>",
    );
    let instance = TempFile::new("validate-sch-warned", "xml", "<root>x</root>");
    let arguments = ["validate", "--schematron", schema.path(), instance.path()];
    let (status, _, stderr) = run_no_stdin(&arguments);
    assert_eq!(status, 0, "{stderr}");
    assert!(stderr.starts_with("oxixml validate: warning: schema"));
    assert!(stderr.contains("`root = 'x'`"), "{stderr}");

    let (status, _, stderr) = run_no_stdin(&[&arguments[..], &["--quiet"]].concat());
    assert_eq!((status, stderr.as_str()), (0, ""));
}

/// The documents of a schema are looked up in the catalogs that the one of `--catalog` leads to, as
/// those of a stylesheet are, and what there is to warn about is told once the run is over.
#[test]
fn schematron_documents_are_looked_up_in_further_catalogs() {
    let files = Directory::new("schematron-next-catalog");
    let schema = files.file(
        "book.sch",
        "<schema xmlns='http://purl.oclc.org/dsdl/schematron' queryBinding='xslt2'>\
           <pattern documents='/book/chapter/@href'><rule context='chapter'>\
             <assert test='title'>needs a title</assert></rule>\
             <rule context=\"b = 'x'\"><assert test='false()'>never</assert></rule></pattern></schema>",
    );
    files.file("chapter.xml", "<chapter/>");
    files.file("broken.xml", "<chapter>");
    let entries = |entries: &str| {
        format!("<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>{entries}</catalog>")
    };
    files.file(
        "next.xml",
        &entries(
            "<uri name='urn:chapter' uri='chapter.xml'/><uri name='urn:broken' uri='broken.xml'/>",
        ),
    );
    let catalog = files.file(
        "catalog.xml",
        &entries("<nextCatalog catalog='absent.xml'/><nextCatalog catalog='next.xml'/>"),
    );
    let validate = |chapter: &str, more: &[&str]| {
        let instance = format!("<book><chapter href='{chapter}'/></book>");
        let instance = files.file("book.xml", &instance);
        let arguments = ["validate", "--catalog", &catalog, "--schematron", &schema];
        run_no_stdin(&[&arguments[..], more, &[instance.as_str()]].concat())
    };
    let (status, stdout, stderr) = validate("urn:chapter", &[]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("needs a title"), "{stdout}");
    let warnings: Vec<&str> = stderr.lines().collect();
    assert_eq!(warnings.len(), 2, "{stderr}");
    assert!(warnings[0].starts_with("oxixml validate: warning: schema"));
    assert!(warnings[1].contains("absent.xml` cannot be read"));

    let (status, _, stderr) = validate("urn:chapter", &["--quiet"]);
    assert_eq!((status, stderr.as_str()), (3, ""));

    // Why a document cannot be had is told as it is for a stylesheet.
    let (status, _, stderr) = validate("urn:broken", &["--quiet"]);
    assert_eq!(status, 2, "{stderr}");
    assert!(stderr.contains("not well-formed"), "{stderr}");
}

#[test]
fn no_schema_kind_flag_is_a_usage_error() {
    let (status, stdout, stderr) = run_no_stdin(&["validate", "a.xml"]);
    assert_eq!(status, 1);
    assert!(stdout.is_empty());
    assert!(stderr.contains("--xsd"));
}

#[test]
fn two_schema_kind_flags_together_is_a_usage_error() {
    let (status, _stdout, stderr) =
        run_no_stdin(&["validate", "--xsd", "a.xsd", "--dtd", "a.dtd", "a.xml"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("only one"));
}

#[test]
fn phase_without_schematron_is_a_usage_error() {
    let (status, _stdout, stderr) =
        run_no_stdin(&["validate", "--xsd", "a.xsd", "--phase", "p1", "a.xml"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("--phase"));
}

#[test]
fn missing_input_path_is_a_usage_error() {
    let (status, _stdout, stderr) = run_no_stdin(&["validate", "--xsd", "a.xsd"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("input path"));
}

#[test]
fn a_missing_schema_file_is_a_processing_error() {
    let instance = TempFile::new("validate-missing-schema", "xml", "<root/>");
    let (status, stdout, stderr) = run_no_stdin(&[
        "validate",
        "--xsd",
        "/no/such/oxixml-cli-validate.xsd",
        instance.path(),
    ]);
    assert_eq!(status, 2);
    assert!(stdout.is_empty());
    assert!(!stderr.is_empty());
}

/// The `<path>:<line>:<col>` with which `report` locates a problem in `path`, for comparing
/// where two subcommands locate the same problem.
fn location_of<'a>(report: &'a str, path: &str) -> Option<&'a str> {
    let located = report.get(report.find(path)?..)?;
    // The path is followed by `:<line>:<col>:`.
    let (end, _) = located.get(path.len()..)?.match_indices(':').nth(2)?;
    located.get(..path.len() + end)
}

#[test]
fn an_instance_that_is_not_well_formed_is_reported_at_its_line_and_column() {
    let rng = TempFile::new("validate-malformed-rng", "rng", RNG_FIXTURE);
    let rnc = TempFile::new("validate-malformed-rnc", "rnc", RNC_FIXTURE);
    let xsd = TempFile::new("validate-malformed-xsd", "xsd", XSD_FIXTURE);
    let cases = [
        (
            "<?xml version=\"1.0\"?>\n<root>\n  <child>\n</root>\n",
            "4:1: XML parse error: ill-formed document: expected `</child>`, but `</root>` was \
             found",
        ),
        (
            "<root>\n  <a/>\n</root",
            "3:1: XML parse error: syntax error: tag not closed: `>` not found before end of input",
        ),
        (
            "<?se:choice x?><root/>\n",
            "1:1: XML parse error: not well-formed document: `se:choice` does not match the \
             `NCName` production",
        ),
    ];
    for (text, expected) in cases {
        let instance = TempFile::new("validate-malformed-instance", "xml", text);
        for (flag, schema) in [("--rng", &rng), ("--rnc", &rnc), ("--xsd", &xsd)] {
            let (status, stdout, stderr) =
                run_no_stdin(&["validate", flag, schema.path(), instance.path()]);
            assert_eq!(status, 2, "{flag}: {stderr}");
            assert!(stdout.is_empty(), "{flag}: {stdout}");
            let expected = format!("oxixml validate: error: {}:{expected}", instance.path());
            assert!(stderr.contains(&expected), "{flag}: {stderr}");
            assert_eq!(stderr.matches(" (at line").count(), 0, "{flag}: {stderr}");
        }
    }
}

#[test]
fn validate_and_lint_locate_a_well_formedness_error_alike() {
    let rng = TempFile::new("validate-lint-rng", "rng", RNG_FIXTURE);
    for text in [
        "<?xml version=\"1.0\"?>\n<root>\n  <child>\n</root>\n",
        "<root>\n  <a/>\n</root",
        "<root>\n  <a b=\"1\" b=\"2\"/>\n</root>\n",
        "<root>\n  <!-- a -- b -->\n</root>\n",
    ] {
        let instance = TempFile::new("validate-lint-instance", "xml", text);
        let (lint_status, lint_stdout, lint_stderr) = run_no_stdin(&["lint", instance.path()]);
        assert_eq!(lint_status, 3, "{text:?}: {lint_stderr}");
        let (status, _stdout, stderr) =
            run_no_stdin(&["validate", "--rng", rng.path(), instance.path()]);
        assert_eq!(status, 2, "{text:?}: {stderr}");
        let linted = location_of(&lint_stdout, instance.path());
        assert!(linted.is_some(), "{text:?}: {lint_stdout}");
        assert_eq!(
            location_of(&stderr, instance.path()),
            linted,
            "{text:?}: lint {lint_stdout}, validate {stderr}"
        );
    }
}

#[test]
fn validate_and_lint_locate_an_error_after_a_byte_order_mark_alike() {
    // A byte order mark is an encoding signature, not part of the document, so
    // it moves no column of the first line.
    let rng = TempFile::new("validate-lint-mark-rng", "rng", RNG_FIXTURE);
    let xsd = TempFile::new("validate-lint-mark-xsd", "xsd", XSD_FIXTURE);
    for (text, line_and_column) in [
        ("\u{feff}<root><a></b></root>\n", "1:10"),
        ("\u{feff}<?xml version=\"1.0\"?><root><a></root>\n", "1:31"),
        ("\u{feff}<root><a>", "1:10"),
    ] {
        let instance = TempFile::new("validate-lint-mark-instance", "xml", text);
        let path = instance.path();
        let expected = format!("{path}:{line_and_column}");
        let (lint_status, lint_stdout, lint_stderr) = run_no_stdin(&["lint", path]);
        assert_eq!(lint_status, 3, "{text:?}: {lint_stderr}");
        assert_eq!(
            location_of(&lint_stdout, path),
            Some(expected.as_str()),
            "{text:?}: {lint_stdout}"
        );
        for (option, schema) in [("--rng", rng.path()), ("--xsd", xsd.path())] {
            let (status, _stdout, stderr) = run_no_stdin(&["validate", option, schema, path]);
            assert_eq!(status, 2, "{text:?} {option}: {stderr}");
            assert_eq!(
                location_of(&stderr, path),
                Some(expected.as_str()),
                "{text:?} {option}: {stderr}"
            );
        }
    }
}

#[test]
fn a_relaxng_schema_that_is_not_well_formed_is_reported_at_its_line_and_column() {
    let schema = TempFile::new(
        "validate-malformed-schema",
        "rng",
        "<element name=\"root\" xmlns=\"http://relaxng.org/ns/structure/1.0\">\n  <text/>\n</elemen>\n",
    );
    let instance = TempFile::new("validate-malformed-schema-instance", "xml", "<root/>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--rng", schema.path(), instance.path()]);
    assert_eq!(status, 2, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    let expected = "schema error: line 3, column 1: [RELAX NG \u{a7}2] the schema is not \
                    well-formed XML: XML parse error: ill-formed document: expected `</element>`, \
                    but `</elemen>` was found";
    assert!(stderr.contains(expected), "{stderr}");
    assert_eq!(stderr.matches("line 3").count(), 1, "{stderr}");
}

#[test]
fn an_xsd_schema_that_is_not_well_formed_is_reported_at_its_line_and_column() {
    let schema = TempFile::new(
        "validate-malformed-xsd-schema",
        "xsd",
        "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\">\n  <xs:element name=\"root\"/>\n</xs:schem>\n",
    );
    let instance = TempFile::new("validate-malformed-xsd-schema-instance", "xml", "<root/>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--xsd", schema.path(), instance.path()]);
    assert_eq!(status, 2, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    let expected = "is not well-formed: XML parse error: ill-formed document: expected \
                    `</xs:schema>`, but `</xs:schem>` was found (at line 3, column 1)";
    assert!(stderr.contains(expected), "{stderr}");
    assert_eq!(stderr.matches("line 3").count(), 1, "{stderr}");
}

#[test]
fn an_xsd_instance_that_is_not_well_formed_is_located_as_with_relaxng_from_stdin_too() {
    // XML Schema validation records no positions for a document that parses, and
    // parses the input again only to locate one that does not: the report is the
    // same as with RELAX NG, which records them, whether the input is a file or
    // standard input.
    let rng = TempFile::new("validate-xsd-locating-rng", "rng", RNG_FIXTURE);
    let xsd = TempFile::new("validate-xsd-locating-xsd", "xsd", XSD_FIXTURE);
    for text in [
        "<?xml version=\"1.0\"?>\n<root>\n  <child>\n</root>\n",
        "<root>\n  <a b=\"1\" b=\"2\"/>\n</root>\n",
        "\u{feff}<root>\n  x\u{1}y\n</root>\n",
        "<root>\n  &undeclared;\n</root>\n",
    ] {
        let instance = TempFile::new("validate-xsd-locating-instance", "xml", text);
        let (rng_status, _, rng_stderr) =
            run_no_stdin(&["validate", "--rng", rng.path(), instance.path()]);
        let (xsd_status, xsd_stdout, xsd_stderr) =
            run_no_stdin(&["validate", "--xsd", xsd.path(), instance.path()]);
        assert_eq!((rng_status, xsd_status), (2, 2), "{text:?}: {xsd_stderr}");
        assert!(xsd_stdout.is_empty(), "{text:?}: {xsd_stdout}");
        assert!(
            location_of(&xsd_stderr, instance.path()).is_some(),
            "{text:?}: {xsd_stderr}"
        );
        assert_eq!(xsd_stderr, rng_stderr, "{text:?}");

        let (rng_status, _, rng_stderr) =
            run(&["validate", "--rng", rng.path(), "-"], text.as_bytes());
        let (xsd_status, _, xsd_stderr) =
            run(&["validate", "--xsd", xsd.path(), "-"], text.as_bytes());
        assert_eq!(
            (rng_status, xsd_status),
            (2, 2),
            "{text:?} on stdin: {xsd_stderr}"
        );
        assert!(
            location_of(&xsd_stderr, "<stdin>").is_some(),
            "{text:?} on stdin: {xsd_stderr}"
        );
        assert_eq!(xsd_stderr, rng_stderr, "{text:?} on stdin");
    }
}

#[test]
fn a_control_character_in_an_xsd_schema_is_located_where_its_text_begins() {
    // The text of `xs:documentation` begins on line 2, column 36; the end tag
    // that closes it is three lines further on.
    let schema = TempFile::new(
        "validate-xsd-control-character",
        "xsd",
        "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\">\n  \
         <xs:annotation><xs:documentation>bad \u{1} here\n\n\n  \
         </xs:documentation></xs:annotation>\n  <xs:element name=\"root\"/>\n</xs:schema>\n",
    );
    let instance = TempFile::new("validate-xsd-control-character-instance", "xml", "<root/>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--xsd", schema.path(), instance.path()]);
    assert_eq!(status, 2, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    // XML 1.0, production 2; in the words `lint` has for it.
    assert!(
        stderr.contains("character U+0001 is not allowed by the `Char` production"),
        "{stderr}"
    );
    assert!(stderr.contains("(at line 2, column 36)"), "{stderr}");
}

#[test]
fn a_dtd_is_applied_to_a_document_that_starts_with_a_byte_order_mark() {
    let dtd = TempFile::new("validate-dtd-mark", "dtd", "<!ELEMENT root ANY>\n");
    for body in ["<?xml version=\"1.0\"?>\n<root/>", "\n<root/>", "<root/>"] {
        let marked = format!("\u{feff}{body}");
        for text in [body, marked.as_str()] {
            let instance = TempFile::new("validate-dtd-mark-instance", "xml", text);
            let (status, stdout, stderr) =
                run_no_stdin(&["validate", "--dtd", dtd.path(), instance.path()]);
            assert_eq!(status, 0, "{text:?}: {stdout}{stderr}");
            assert!(stdout.contains("valid"), "{text:?}: {stdout}");
        }
    }
    // And a document that is not valid is reported alike with the mark and without it.
    let strict = TempFile::new("validate-dtd-mark-strict", "dtd", DTD_FIXTURE);
    let body = "<?xml version=\"1.0\"?>\n<root><child/></root>";
    let plain = TempFile::new("validate-dtd-mark-plain", "xml", body);
    let marked = TempFile::new(
        "validate-dtd-mark-marked",
        "xml",
        &format!("\u{feff}{body}"),
    );
    let (plain_status, plain_stdout, _) =
        run_no_stdin(&["validate", "--dtd", strict.path(), plain.path()]);
    let (marked_status, marked_stdout, marked_stderr) =
        run_no_stdin(&["validate", "--dtd", strict.path(), marked.path()]);
    assert_eq!((plain_status, marked_status), (3, 3), "{marked_stderr}");
    assert_eq!(
        marked_stdout.replace(marked.path(), "FILE"),
        plain_stdout.replace(plain.path(), "FILE")
    );
}

#[test]
fn a_schema_error_in_an_included_relaxng_schema_names_the_included_file() {
    let broken = TempFile::new(
        "validate-rng-included-broken",
        "rng",
        "<element name=\"root\" xmlns=\"http://relaxng.org/ns/structure/1.0\">\n  \
         <text/>\n</elemen>\n",
    );
    let file_name = std::path::Path::new(broken.path())
        .file_name()
        .and_then(|name| name.to_str())
        .expect("the fixture has a file name");
    let including = TempFile::new(
        "validate-rng-including",
        "rng",
        &format!(
            "<grammar xmlns=\"http://relaxng.org/ns/structure/1.0\">\n  \
             <include href=\"{file_name}\"/>\n  <start><ref name=\"x\"/></start>\n</grammar>\n"
        ),
    );
    let instance = TempFile::new("validate-rng-included-instance", "xml", "<root/>");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--rng", including.path(), instance.path()]);
    assert_eq!(status, 2, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    // Located within the included file, which the message names.
    assert!(stderr.contains("line 3, column 1: "), "{stderr}");
    assert!(stderr.contains("in `file:"), "{stderr}");
    assert!(stderr.contains(&format!("{file_name}`: ")), "{stderr}");
    assert!(stderr.contains("is not well-formed XML"), "{stderr}");
}
