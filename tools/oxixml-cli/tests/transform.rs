//! Integration tests for `oxixml transform`.

mod support;

use support::{TempFile, run, run_no_stdin};

const IDENTITY_LIKE_XSL: &str = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:template match="/">out=<xsl:value-of select="/a/b"/></xsl:template>
</xsl:stylesheet>
"#;

const PARAMETERIZED_XSL: &str = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:param name="who" select="'world'"/>
  <xsl:template match="/">hello <xsl:value-of select="$who"/></xsl:template>
</xsl:stylesheet>
"#;

#[test]
fn help_is_rendered() {
    let (status, stdout, stderr) = run_no_stdin(&["transform", "--help"]);
    assert_eq!(status, 0);
    assert!(stdout.contains("oxixml transform"));
    assert!(stderr.is_empty());
}

#[test]
fn happy_path_applies_a_stylesheet_to_a_file() {
    let xsl = TempFile::new("transform-happy", "xsl", IDENTITY_LIKE_XSL);
    let source = TempFile::new("transform-happy", "xml", "<a><b>hello</b></a>");
    let (status, stdout, stderr) = run_no_stdin(&["transform", "--xsl", xsl.path(), source.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "out=hello");
}

/// Issue 9: the default of `indent` is "yes" for a page (XSLT 1.0 §16.2, XSLT 3.0 §26).
#[test]
fn a_page_is_indented_unless_the_stylesheet_says_otherwise() {
    let source = TempFile::new("transform-page", "xml", "<a><b>one</b><b>two</b></a>");
    for (indent, expected) in [
        ("", "<ul>\n   <li>one</li>\n   <li>two</li>\n</ul>\n"),
        (r#"indent="no""#, "<ul><li>one</li><li>two</li></ul>"),
    ] {
        let xsl = TempFile::new(
            "transform-page",
            "xsl",
            &format!(
                r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                     <xsl:output method="html" {indent}/>
                     <xsl:template match="a"><ul><xsl:apply-templates/></ul></xsl:template>
                     <xsl:template match="b"><li><xsl:value-of select="."/></li></xsl:template>
                   </xsl:stylesheet>"#
            ),
        );
        let (status, stdout, stderr) =
            run_no_stdin(&["transform", "--xsl", xsl.path(), source.path()]);
        assert_eq!(status, 0, "{stderr}");
        assert_eq!(stdout, expected);
    }
}

#[test]
fn stdin_supplies_the_source_document_when_the_path_is_a_dash() {
    let xsl = TempFile::new("transform-stdin", "xsl", IDENTITY_LIKE_XSL);
    let (status, stdout, stderr) = run(
        &["transform", "--xsl", xsl.path(), "-"],
        b"<a><b>from stdin</b></a>",
    );
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "out=from stdin");
}

#[test]
fn the_stylesheet_itself_can_be_read_from_stdin() {
    let source = TempFile::new("transform-xsl-stdin", "xml", "<a><b>hi</b></a>");
    let (status, stdout, stderr) = run(
        &["transform", "--xsl", "-", source.path()],
        IDENTITY_LIKE_XSL.as_bytes(),
    );
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "out=hi");
}

#[test]
fn a_stylesheet_parameter_is_bound() {
    let xsl = TempFile::new("transform-param", "xsl", PARAMETERIZED_XSL);
    let source = TempFile::new("transform-param", "xml", "<a/>");
    let (status, stdout, stderr) = run_no_stdin(&[
        "transform",
        "--xsl",
        xsl.path(),
        "--param",
        "who=oxixml",
        source.path(),
    ]);
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "hello oxixml");
}

#[test]
fn output_can_be_written_to_a_file() {
    let xsl = TempFile::new("transform-output", "xsl", IDENTITY_LIKE_XSL);
    let source = TempFile::new("transform-output", "xml", "<a><b>to a file</b></a>");
    let output_path = format!("{}.out", source.path());
    let (status, stdout, stderr) = run_no_stdin(&[
        "transform",
        "--xsl",
        xsl.path(),
        "--output",
        &output_path,
        source.path(),
    ]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.is_empty());
    let written = std::fs::read_to_string(&output_path).expect("read the --output file");
    assert_eq!(written, "out=to a file");
    let _ = std::fs::remove_file(&output_path);
}

#[test]
fn missing_xsl_flag_is_a_usage_error() {
    let (status, stdout, stderr) = run_no_stdin(&["transform", "a.xml"]);
    assert_eq!(status, 1);
    assert!(stdout.is_empty());
    assert!(stderr.contains("--xsl"));
}

#[test]
fn missing_input_path_is_a_usage_error() {
    let (status, _stdout, stderr) = run_no_stdin(&["transform", "--xsl", "a.xsl"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("input path"));
}

#[test]
fn a_malformed_param_is_a_usage_error() {
    let xsl = TempFile::new("transform-bad-param", "xsl", IDENTITY_LIKE_XSL);
    let (status, _stdout, stderr) = run_no_stdin(&[
        "transform",
        "--xsl",
        xsl.path(),
        "--param",
        "no-equals-sign",
        "a.xml",
    ]);
    assert_eq!(status, 1);
    assert!(stderr.contains("--param"));
}

#[test]
fn a_missing_stylesheet_file_is_a_processing_error() {
    let source = TempFile::new("transform-missing-xsl", "xml", "<a/>");
    let (status, stdout, stderr) = run_no_stdin(&[
        "transform",
        "--xsl",
        "/no/such/oxixml-cli-transform.xsl",
        source.path(),
    ]);
    assert_eq!(status, 2);
    assert!(stdout.is_empty());
    assert!(!stderr.is_empty());
}

/// The reason a resource cannot be had selects the error code of `unparsed-text` (F&O 3.1
/// §14.6.5), and is in the message, with and without a catalog.
#[test]
fn the_reason_why_a_resource_cannot_be_read_is_told() {
    let source = TempFile::new("transform-reason", "xml", "<a/>");
    let latin = TempFile::new("transform-reason", "txt", b"caf\xE9");
    let broken = TempFile::new("transform-reason-broken", "xml", "<a><b></a>");
    let catalog = TempFile::new(
        "transform-reason-catalog",
        "xml",
        &format!(
            "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
             <uri name='urn:latin' uri='{}'/><uri name='urn:broken' uri='{}'/>\
             <uri name='urn:missing' uri='no-such-file.txt'/></catalog>",
            latin.path(),
            broken.path()
        ),
    );
    let run_with = |body: &str| {
        let xsl = TempFile::new(
            "transform-reason",
            "xsl",
            &format!(
                "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
                 {body}</xsl:stylesheet>"
            ),
        );
        let (status, _, stderr) = run_no_stdin(&[
            "transform",
            "--catalog",
            catalog.path(),
            "--xsl",
            xsl.path(),
            source.path(),
        ]);
        assert_eq!(status, 2, "{stderr}");
        stderr
    };
    for (expression, expected) in [
        ("unparsed-text('urn:latin', 'utf-8')", "FOUT1190"),
        ("unparsed-text('urn:latin')", "FOUT1200"),
        ("unparsed-text('urn:latin', 'no-such-encoding')", "FOUT1190"),
        ("unparsed-text('urn:missing')", "FOUT1170"),
        ("doc('urn:broken')", "it is not well-formed XML at file://"),
        ("doc('urn:missing')", "no-such-file.txt"),
    ] {
        for expression in [
            expression.to_owned(),
            expression
                .replace("urn:latin", latin.path())
                .replace("urn:broken", broken.path()),
        ] {
            let stderr = run_with(&format!(
                "<xsl:template match='/'><xsl:value-of select=\"{expression}\"/></xsl:template>"
            ));
            assert!(stderr.contains(expected), "{expression}: {stderr}");
        }
    }
    let stderr = run_with("<xsl:include href='urn:broken'/>");
    assert!(stderr.contains("it is not well-formed XML"), "{stderr}");
}

/// A catalog leads on to others, and one that is broken does not go unnoticed.
#[test]
fn catalogs_that_a_catalog_names_are_read_or_warned_about() {
    let source = TempFile::new("transform-next", "xml", "<a><b>hello</b></a>");
    let module = TempFile::new("transform-next-module", "xsl", IDENTITY_LIKE_XSL);
    let entries = |entries: &str| {
        format!("<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>{entries}</catalog>")
    };
    let next = TempFile::new(
        "transform-next-good",
        "xml",
        &entries(&format!("<uri name='urn:module' uri='{}'/>", module.path())),
    );
    let broken = TempFile::new("transform-next-broken", "xml", "<catalog");
    let catalog = TempFile::new(
        "transform-next-root",
        "xml",
        &entries(&format!(
            "<nextCatalog catalog='{}'/><nextCatalog catalog='no-such-catalog.xml'/>\
             <nextCatalog catalog='{}'/>",
            broken.path(),
            next.path()
        )),
    );
    let xsl = TempFile::new(
        "transform-next",
        "xsl",
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:import href='urn:module'/></xsl:stylesheet>",
    );
    let arguments = [
        "transform",
        "--catalog",
        catalog.path(),
        "--xsl",
        xsl.path(),
        source.path(),
    ];
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!((status, stdout.as_str()), (0, "out=hello"), "{stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    assert!(lines[0].starts_with("oxixml transform: warning: the catalog `file://"));
    assert!(lines[0].contains("is not used: it is not a catalog"));
    assert!(lines[1].contains("no-such-catalog.xml` cannot be read"));

    let (status, stdout, stderr) = run_no_stdin(&[&arguments[..], &["--quiet"]].concat());
    assert_eq!(
        (status, stdout.as_str(), stderr.as_str()),
        (0, "out=hello", "")
    );
}
