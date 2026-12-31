//! Integration tests for the results of `oxixml transform`: the documents of
//! `xsl:result-document`, the encodings, and the messages.

mod support;

use std::path::Path;
use support::{Directory, run_bytes, run_no_stdin};

/// Writes `ok.xml` and then a document to the address `$href`.
const TWO_DOCUMENTS: &str = r#"
<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:param name="href"/>
  <xsl:template match="/">
    <xsl:result-document href="ok.xml"><first/></xsl:result-document>
    <xsl:result-document href="{$href}"><second/></xsl:result-document>
    <principal/>
  </xsl:template>
</xsl:stylesheet>"#;

/// The files below `directory`, by their paths in it.
fn files(directory: &Path) -> Vec<String> {
    fn collect(directory: &Path, before: &str, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(directory).expect("reads the directory") {
            let entry = entry.expect("reads the entry");
            let name = format!("{before}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                collect(&entry.path(), &format!("{name}/"), found);
            } else {
                found.push(name);
            }
        }
    }
    let mut found = Vec::new();
    collect(directory, "", &mut found);
    found.sort();
    found
}

#[test]
fn each_result_is_written_in_its_own_encoding() {
    let work = Directory::new("each-result");
    let source = work.file("in.xml", "<book><ch id='1'>caf\u{e9} \u{20ac}</ch></book>");
    let xsl = work.file(
        "split.xsl",
        r#"<xsl:stylesheet version="2.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:output encoding="ISO-8859-1" omit-xml-declaration="yes"/>
             <xsl:template match="ch">
               <xsl:result-document href="ch/{@id}.xml"><c><xsl:value-of select="."/></c></xsl:result-document>
               <xsl:result-document href="ch/{@id}.txt" method="text" encoding="windows-1252"><xsl:value-of select="."/></xsl:result-document>
               <xsl:result-document href="ch/{@id}-16.xml" encoding="UTF-16" omit-xml-declaration="no"><c/></xsl:result-document>
               <i><xsl:value-of select="."/></i>
             </xsl:template>
           </xsl:stylesheet>"#,
    );
    let site = work.name("new/site");
    let arguments = ["transform", "--result-documents", &site, "--xsl", &xsl];
    let (status, stdout, stderr) = run_bytes(&[&arguments[..], &[&source]].concat(), &[]);
    assert_eq!((status, stderr.as_str()), (0, ""));
    assert_eq!(stdout, b"<i>caf\xE9 &#8364;</i>");
    let read = |name: &str| std::fs::read(Path::new(&site).join(name)).expect("was written");
    assert_eq!(
        files(Path::new(&site)),
        ["ch/1-16.xml", "ch/1.txt", "ch/1.xml"]
    );
    assert_eq!(read("ch/1.xml"), b"<c>caf\xE9 &#8364;</c>");
    assert_eq!(read("ch/1.txt"), b"caf\xE9 \x80");
    assert!(read("ch/1-16.xml").starts_with(b"\xFF\xFE<\0?\0"));
    // A parser reads back what the declaration says.
    let (status, _, stderr) = run_no_stdin(&["lint", &work.name("new/site/ch/1-16.xml")]);
    assert_eq!(status, 0, "{stderr}");

    // `--output` takes the principal result, and all files are replaced.
    let output = work.name("new/site/index.xml");
    let (status, stdout, stderr) = run_bytes(
        &[&arguments[..], &["--verbose", "--output", &output, &source]].concat(),
        &[],
    );
    assert_eq!((status, stdout.as_slice()), (0, &b""[..]), "{stderr}");
    assert!(stderr.contains("wrote 3 result document(s)"), "{stderr}");
    assert_eq!(read("index.xml"), b"<i>caf\xE9 &#8364;</i>");
    assert_eq!(files(Path::new(&site)).len(), 4);
}

#[test]
fn a_document_that_is_not_written_is_a_warning() {
    let work = Directory::new("not-written");
    let source = work.file("in.xml", "<a/>");
    let xsl = work.file("two.xsl", TWO_DOCUMENTS);
    let arguments = ["transform", "--param", "href=b.xml", "--xsl", &xsl, &source];
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.ends_with("<principal/>"), "{stdout}");
    let warnings: Vec<&str> = stderr.lines().collect();
    assert_eq!(warnings.len(), 2, "{stderr}");
    for (warning, name) in warnings.iter().zip(["/ok.xml`", "/b.xml`"]) {
        assert!(warning.contains("warning: the result document `file:"));
        assert!(warning.contains(name) && warning.contains("--result-documents"));
    }
    assert_eq!(files(Path::new(&work.name(""))), ["in.xml", "two.xsl"]);

    let (status, _, stderr) = run_no_stdin(&[&arguments[..], &["--quiet"]].concat());
    assert_eq!((status, stderr.as_str()), (0, ""));

    // Of many documents only the first are named.
    let many = work.file(
        "many.xsl",
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:template match="/">
               <xsl:for-each select="1 to 25"><xsl:result-document href="{.}.xml"/></xsl:for-each>
             </xsl:template>
           </xsl:stylesheet>"#,
    );
    let (status, _, stderr) = run_no_stdin(&["transform", "--xsl", &many, &source]);
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stderr.lines().count(), 11, "{stderr}");
    assert!(stderr.ends_with("15 more result documents are not written\n"));
}

#[test]
fn an_address_is_that_of_a_file_below_the_directory_or_nothing_is_written() {
    let work = Directory::new("addresses");
    let source = work.file("in.xml", "<a/>");
    let xsl = work.file("two.xsl", TWO_DOCUMENTS);
    let run_with = |href: &str, site: &str| {
        run_no_stdin(&[
            "transform",
            "--param",
            &format!("href={href}"),
            "--result-documents",
            site,
            "--xsl",
            &xsl,
            &source,
        ])
    };
    let elsewhere = work.name("elsewhere.xml");
    for href in [
        "../out.xml",
        "sub/../../out.xml",
        "%2E%2E/out.xml",
        "sub/%2e%2e/%2e%2e/out.xml",
        "a%2F..%2F..%2Fout.xml",
        "..\\out.xml",
        "..%5Cout.xml",
        "/out.xml",
        "//host/out.xml",
        &elsewhere,
        &format!("file://{elsewhere}"),
        "http://example.org/out.xml",
        "out.xml?query",
        "out.xml#fragment",
        ".",
        "sub/",
        "sub//out.xml",
        "%00",
        "%FF.xml",
        "100%.xml",
        "../with a space.xml",
        // Twice the same file, and a file that would have to be a directory.
        "ok.xml",
        "o%6B.xml",
        "ok.xml/out.xml",
    ] {
        let site = work.name("refused");
        let (status, stdout, stderr) = run_with(href, &site);
        assert_eq!((status, stdout.as_str()), (2, ""), "{href}: {stderr}");
        assert_eq!(files(Path::new(&site)), [""; 0], "{href}: {stderr}");
    }
    assert_eq!(files(Path::new(&work.name(""))), ["in.xml", "two.xsl"]);

    for (position, (href, name)) in [
        ("sub/deep/out.xml", "sub/deep/out.xml"),
        ("./sub/../out.xml", "out.xml"),
        ("with%20a%20space.xml", "with a space.xml"),
        ("with a space.xml", "with a space.xml"),
        ("%E6%97%A5.xml", "\u{65e5}.xml"),
        ("\u{65e5}.xml", "\u{65e5}.xml"),
        ("what%3F%23.xml", "what?#.xml"),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, (_, name))| !(cfg!(windows) && name.contains('?')))
    {
        // The directory has a name that its URI spells differently, and is reached by `..`.
        let site = work.name(&format!("in.xml.d/../\u{e9} {position}"));
        std::fs::create_dir_all(work.name("in.xml.d")).expect("creates the directory");
        let (status, _, stderr) = run_with(href, &site);
        assert_eq!((status, stderr.as_str()), (0, ""), "{href}");
        let mut expected = ["ok.xml".to_owned(), name.to_owned()];
        expected.sort();
        assert_eq!(files(Path::new(&site)), expected, "{href}");
    }
}

#[test]
fn a_result_replaces_no_input_and_no_other_result() {
    let work = Directory::new("replaces");
    let source = work.file("in.xml", "<a/>");
    let xsl = work.file("two.xsl", TWO_DOCUMENTS);
    let here = work.name("");
    let output = work.name("out.xml");
    for href in ["in.xml", "two.xsl", "out.xml"] {
        let (status, stdout, stderr) = run_no_stdin(&[
            "transform",
            "--param",
            &format!("href={href}"),
            "--result-documents",
            &here,
            "--output",
            &output,
            "--xsl",
            &xsl,
            &source,
        ]);
        assert_eq!((status, stdout.as_str()), (2, ""), "{href}: {stderr}");
        assert_eq!(files(Path::new(&here)), ["in.xml", "two.xsl"], "{href}");
    }
    assert_eq!(std::fs::read(&source).expect("is there"), b"<a/>");

    // What the run has read without being told on the command line is no less an input.
    let read = [
        (
            "part.xml",
            work.file("part.xml", "<part/>"),
        ),
        ("data.xml", work.file("data.xml", "<data/>")),
        ("text.txt", work.file("text.txt", "text")),
        (
            "module.xsl",
            work.file(
                "module.xsl",
                r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"/>"#,
            ),
        ),
        (
            "next.xml",
            work.file(
                "next.xml",
                r#"<catalog xmlns="urn:oasis:names:tc:entity:xmlns:xml:catalog"/>"#,
            ),
        ),
    ];
    let before = read
        .each_ref()
        .map(|(_, path)| std::fs::read(path).expect("is there"));
    let whole = work.file(
        "whole.xml",
        r#"<a xmlns:xi="http://www.w3.org/2001/XInclude"><xi:include href="part.xml"/></a>"#,
    );
    let catalog = work.file(
        "catalog.xml",
        r#"<catalog xmlns="urn:oasis:names:tc:entity:xmlns:xml:catalog">
             <nextCatalog catalog="next.xml"/>
           </catalog>"#,
    );
    let xsl = work.file(
        "reads.xsl",
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:import href="module.xsl"/>
             <xsl:param name="href"/>
             <xsl:template match="/">
               <xsl:copy-of select="doc('data.xml')"/>
               <xsl:value-of select="unparsed-text('text.txt')"/>
               <xsl:result-document href="new.xml"><first/></xsl:result-document>
               <xsl:result-document href="{$href}"><second/></xsl:result-document>
             </xsl:template>
           </xsl:stylesheet>"#,
    );
    for href in read.each_ref().map(|(name, _)| *name) {
        let (status, _, stderr) = run_no_stdin(&[
            "transform",
            "--param",
            &format!("href={href}"),
            "--result-documents",
            &here,
            "--catalog",
            &catalog,
            "--xinclude",
            "--xsl",
            &xsl,
            &whole,
        ]);
        assert_eq!(status, 2, "{href}: {stderr}");
        assert!(stderr.contains(href), "{href}: {stderr}");
        assert!(!Path::new(&here).join("new.xml").exists(), "{href}");
    }
    let after = read
        .each_ref()
        .map(|(_, path)| std::fs::read(path).expect("is there"));
    assert_eq!(before, after);

    // Names that differ in case are two files, or an error where the file system has one.
    let xsl = work.file("two.xsl", TWO_DOCUMENTS);
    let site = work.name("site");
    let (status, _, stderr) = run_no_stdin(&[
        "transform",
        "--param",
        "href=OK.xml",
        "--result-documents",
        &site,
        "--xsl",
        &xsl,
        &source,
    ]);
    match status {
        0 => assert_eq!(files(Path::new(&site)), ["OK.xml", "ok.xml"]),
        _ => assert!(stderr.contains("the same file on this file system")),
    }
    let kept = std::fs::read_to_string(Path::new(&site).join("ok.xml")).expect("is there");
    assert!(kept.ends_with("<first/>"), "{kept}");
}

#[cfg(unix)]
#[test]
fn a_file_read_by_any_form_of_its_uri_is_not_replaced() {
    let work = Directory::new("forms");
    let source = work.file("in.xml", "<a/>");
    let data = work.file("out/data.xml", "<data/>");
    let xsl = work.file(
        "reads.xsl",
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:param name="address"/>
             <xsl:template match="/">
               <xsl:copy-of select="doc($address)"/>
               <xsl:result-document href="data.xml"><new/></xsl:result-document>
             </xsl:template>
           </xsl:stylesheet>"#,
    );
    // A path on Windows starts with its drive, and has separators of its own.
    let path = data.replace('\\', "/");
    let path = path.trim_start_matches('/');
    for start in [
        "file:/",
        "file:///",
        "FILE:///",
        "file://localhost/",
        "File://LocalHost/",
    ] {
        let (status, _, stderr) = run_no_stdin(&[
            "transform",
            "--param",
            &format!("address={start}{path}"),
            "--result-documents",
            &work.name("out"),
            "--xsl",
            &xsl,
            &source,
        ]);
        // The processor itself finds it where both addresses are written alike.
        assert_eq!(status, 2, "{start}: {stderr}");
        assert!(
            stderr.contains("replace a file that has been read") || stderr.contains("XTDE1500"),
            "{start}: {stderr}"
        );
        let kept = std::fs::read(&data).expect("is there");
        assert_eq!(kept, b"<data/>", "{start}");
    }
}

#[test]
fn a_symbolic_link_does_not_lead_out_of_the_directory() {
    use std::os::unix::fs::symlink;

    let work = Directory::new("links");
    let source = work.file("in.xml", "<a/>");
    let xsl = work.file("two.xsl", TWO_DOCUMENTS);
    let secret = work.file("outside/secret.xml", "<secret/>");
    work.file("real/sub/there.xml", "<old/>");
    let site = work.name("site");
    symlink(work.name("real"), &site).expect("links");
    let link = |target: &str, name: &str| {
        symlink(target, Path::new(&site).join(name)).expect("links");
    };
    link(&work.name("outside"), "out");
    link(&secret, "file.xml");
    link(&work.name("outside/new.xml"), "nowhere.xml");
    link("sub", "inside");
    let run_with = |href: &str| {
        run_no_stdin(&[
            "transform",
            "--param",
            &format!("href={href}"),
            "--result-documents",
            &site,
            "--xsl",
            &xsl,
            &source,
        ])
    };
    for href in ["out/new.xml", "out/secret.xml", "file.xml", "nowhere.xml"] {
        let (status, _, stderr) = run_with(href);
        assert_eq!(status, 2, "{href}: {stderr}");
        assert!(!Path::new(&site).join("ok.xml").exists(), "{href}");
    }
    assert_eq!(files(Path::new(&work.name("outside"))), ["secret.xml"]);
    assert_eq!(std::fs::read(&secret).expect("is there"), b"<secret/>");

    // The directory itself may be a link, and so may be a part of it.
    let (status, _, stderr) = run_with("inside/there.xml");
    assert_eq!((status, stderr.as_str()), (0, ""));
    let written = std::fs::read_to_string(work.name("real/sub/there.xml")).expect("is there");
    assert!(written.ends_with("<second/>"), "{written}");
}

#[test]
fn the_directory_has_to_be_one() {
    let work = Directory::new("directory");
    let source = work.file("in.xml", "<a/>");
    let xsl = work.file("two.xsl", TWO_DOCUMENTS);
    for (site, expected) in [("-", 1), (source.as_str(), 2), ("", 2)] {
        let (status, _, stderr) = run_no_stdin(&[
            "transform",
            "--result-documents",
            site,
            "--xsl",
            &xsl,
            &source,
        ]);
        assert_eq!(status, expected, "{site}: {stderr}");
    }
    assert_eq!(std::fs::read(&source).expect("is there"), b"<a/>");
}

#[test]
fn a_result_that_its_encoding_cannot_hold_is_not_written() {
    let work = Directory::new("encoding");
    let source = work.file("in.xml", "<a>\u{20ac}</a>");
    let output = work.name("out.txt");
    for (declaration, content) in [
        (r#"method="text" encoding="ISO-8859-1""#, ""),
        (
            r#"encoding="US-ASCII""#,
            "<xsl:comment>\u{e9}</xsl:comment>",
        ),
    ] {
        let xsl = work.file(
            "s.xsl",
            &format!(
                r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                     <xsl:output {declaration}/>
                     <xsl:template match="/a">{content}<xsl:value-of select="."/></xsl:template>
                   </xsl:stylesheet>"#
            ),
        );
        let (status, stdout, stderr) =
            run_no_stdin(&["transform", "--output", &output, "--xsl", &xsl, &source]);
        assert_eq!((status, stdout.as_str()), (2, ""), "{stderr}");
        assert!(stderr.contains("SERE0008"), "{stderr}");
        assert!(!Path::new(&output).exists());
    }
}

#[test]
fn messages_are_printed_once() {
    let work = Directory::new("messages");
    let source = work.file("in.xml", "<a/>");
    let xsl = work.file(
        "s.xsl",
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:param name="fail"/>
             <xsl:template match="/">
               <xsl:message>careful</xsl:message>
               <xsl:if test="$fail"><xsl:message terminate="yes">too late</xsl:message></xsl:if>
               <done/>
             </xsl:template>
           </xsl:stylesheet>"#,
    );
    let arguments = ["transform", "--xsl", &xsl, &source];
    let (status, stdout, stderr) = run_no_stdin(&arguments);
    assert_eq!((status, stderr.as_str()), (0, "careful\n"));
    assert!(stdout.ends_with("<done/>"), "{stdout}");
    let (status, _, stderr) = run_no_stdin(&[&arguments[..], &["--quiet"]].concat());
    assert_eq!((status, stderr.as_str()), (0, ""));

    let (status, _, stderr) = run_no_stdin(&[&arguments[..], &["--param", "fail=yes"]].concat());
    assert_eq!(status, 2);
    assert!(stderr.starts_with("careful\n"), "{stderr}");
    assert_eq!(stderr.matches("too late").count(), 1, "{stderr}");
}
