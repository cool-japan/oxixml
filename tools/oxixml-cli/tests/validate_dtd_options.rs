//! The options of `oxixml validate --dtd` that say where its files are and what it validates:
//! `--catalog`, `--base`, `--xinclude` and `--dtd-root`; and the root element type constraint.

mod support;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use support::{run, run_no_stdin};

/// A fresh directory under [`std::env::temp_dir`], removed when dropped.
struct Directory {
    path: PathBuf,
}

impl Directory {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "oxixml-cli-it-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("creates the directory");
        Self { path }
    }

    /// Writes `contents` to `name` in this directory, and returns its path.
    fn file(&self, name: &str, contents: &str) -> String {
        let path = self.path.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("creates the directory");
        }
        std::fs::write(&path, contents).expect("writes the file");
        path.to_string_lossy().into_owned()
    }

    fn name(&self, name: &str) -> String {
        self.path.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// XML 1.0 §2.8, "Validity constraint: Root Element Type: The Name in the document type declaration
/// must match the element type of the root element."
#[test]
fn the_document_element_must_be_the_one_the_doctype_names() {
    let files = Directory::new("dtd-root-name");
    let dtd = files.file("a.dtd", "<!ELEMENT a EMPTY>\n<!ELEMENT b EMPTY>\n");
    for (text, status) in [
        ("<!DOCTYPE a>\n<b/>", 3),
        ("<!DOCTYPE a SYSTEM 'other.dtd'>\n<b/>", 3),
        ("<!DOCTYPE b>\n<b/>", 0),
        ("<b/>", 0),
    ] {
        let (actual, stdout, stderr) = run(&["validate", "--dtd", &dtd, "-"], text.as_bytes());
        assert_eq!(actual, status, "{text}: {stdout} {stderr}");
        if status == 3 {
            assert!(
                stdout.starts_with(
                    "<stdin>: error: the document element is `b` but the document type declaration \
                     names `a` (at line 2, column 1)\n"
                ),
                "{stdout}"
            );
        }
    }
}

/// W3C XML Conformance Test Suite, `sun/valid/ext02`: an entity in a directory beside.
#[test]
fn a_root_widens_what_is_read_to_all_below_it() {
    let files = Directory::new("dtd-root");
    let dtd = files.file(
        "schemas/a.dtd",
        "<!ENTITY % common SYSTEM '../common/common.ent'>%common;\n",
    );
    files.file("common/common.ent", "<!ELEMENT a (#PCDATA)>");
    files.file("text.ent", "text");
    let instance = files.file(
        "documents/a.xml",
        "<!DOCTYPE a [<!ENTITY e SYSTEM '../text.ent'>]><a>&e;</a>",
    );
    let root = files.name("");

    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", &dtd, &instance]);
    assert_eq!(status, 2, "{stdout}");
    assert!(stderr.contains("outside the resolver root"), "{stderr}");

    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--dtd", &dtd, "--dtd-root", &root, &instance]);
    assert_eq!(status, 0, "{stdout} {stderr}");

    // Nothing above the root is read, and an instance elsewhere reads from its own directory.
    let schemas = files.name("schemas");
    let (status, _, stderr) =
        run_no_stdin(&["validate", "--dtd", &dtd, "--dtd-root", &schemas, &instance]);
    assert_eq!(status, 2);
    assert!(stderr.contains("outside the resolver root"), "{stderr}");
    let elsewhere = Directory::new("dtd-root-elsewhere");
    elsewhere.file("text.ent", "text");
    let instance = elsewhere.file(
        "a.xml",
        "<!DOCTYPE a [<!ENTITY e SYSTEM 'text.ent'>]><a>&e;</a>",
    );
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--dtd", &dtd, "--dtd-root", &root, &instance]);
    assert_eq!(status, 0, "{stdout} {stderr}");
}

#[test]
fn a_root_that_does_not_hold_the_dtd_is_refused() {
    let files = Directory::new("dtd-root-wrong");
    let dtd = files.file("schemas/a.dtd", "<!ELEMENT a EMPTY>");
    let instance = files.file("documents/a.xml", "<a/>");
    for (root, message) in [
        ("documents", "is not below the directory --dtd-root names"),
        ("missing", "is not a directory"),
    ] {
        let root = files.name(root);
        let (status, _, stderr) =
            run_no_stdin(&["validate", "--dtd", &dtd, "--dtd-root", &root, &instance]);
        assert_eq!(status, 2, "{stderr}");
        assert!(stderr.contains(message), "{stderr}");
    }
    let (status, _, stderr) =
        run_no_stdin(&["validate", "--rng", &dtd, "--dtd-root", ".", &instance]);
    assert_eq!(status, 1);
    assert!(
        stderr.contains("--dtd-root may only be used with --dtd"),
        "{stderr}"
    );
}

/// XML Catalogs 1.1 §7.1: external identifiers of the DTD and of the internal subset, by public
/// identifier, by system identifier in absolute form, and as written.
#[test]
fn a_catalog_names_the_files_of_external_identifiers() {
    let files = Directory::new("dtd-catalog");
    let dtd = files.file(
        "schemas/a.dtd",
        "<!ENTITY % common PUBLIC '-//E//Common//EN' 'http://e.example/common.ent'>%common;\n",
    );
    files.file(
        "library/common.ent",
        "<!ENTITY % more SYSTEM 'more.ent'>%more;<!ELEMENT a (b, b)>",
    );
    files.file("library/more.ent", "<!ELEMENT b (#PCDATA)>");
    files.file("library/text.ent", "text");
    let instance = files.file(
        "documents/a.xml",
        "<!DOCTYPE a [<!ENTITY e SYSTEM '../x/text.ent'><!ENTITY f SYSTEM 'urn:f'>]>\
         <a><b>&e;</b><b>&f;</b></a>",
    );
    let catalog = files.file(
        "catalog.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
         <public publicId='-//E//Common//EN' uri='library/common.ent'/>\
         <systemSuffix systemIdSuffix='/x/text.ent' uri='library/text.ent'/>\
         <system systemId='urn:f' uri='library/text.ent'/></catalog>",
    );
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", &dtd, &instance]);
    assert_eq!(status, 2, "{stdout} {stderr}");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--dtd", &dtd, "--catalog", &catalog, &instance]);
    assert_eq!(status, 0, "{stdout} {stderr}");

    // Nothing is fetched.
    let catalog = files.file(
        "remote.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
         <public publicId='-//E//Common//EN' uri='http://e.example/x'/></catalog>",
    );
    let (status, _, stderr) =
        run_no_stdin(&["validate", "--dtd", &dtd, "--catalog", &catalog, &instance]);
    assert_eq!(status, 2);
    assert!(
        stderr.contains("the catalog gives `http://e.example/x` for it, which is not a file"),
        "{stderr}"
    );
}

#[test]
fn a_base_gives_the_instance_its_directory() {
    let files = Directory::new("dtd-base");
    let dtd = files.file("schemas/a.dtd", "<!ELEMENT a (#PCDATA)>");
    files.file("entities/text.ent", "text");
    let text = "<!DOCTYPE a [<!ENTITY e SYSTEM 'text.ent'>]><a>&e;</a>";
    let instance = files.file("documents/a.xml", text);
    let path = files.name("entities");
    let separator = if path.starts_with('/') { "" } else { "/" };
    let entities = format!("file://{separator}{}", path.replace('\\', "/"));
    for base in [format!("{entities}/"), format!("{entities}/a.xml")] {
        for input in [instance.as_str(), "-"] {
            let (status, stdout, stderr) = run(
                &["validate", "--dtd", &dtd, "--base", &base, input],
                text.as_bytes(),
            );
            assert_eq!(status, 0, "{base} {input}: {stdout} {stderr}");
        }
    }

    // Another base is good for a catalog only.
    let args = ["validate", "--dtd", &dtd, "--base", "http://e.example/d/"];
    let (status, _, stderr) = run_no_stdin(&[&args[..], &[&instance]].concat());
    assert_eq!(status, 2);
    assert!(stderr.contains("no `file:` IRI"), "{stderr}");
    let catalog = files.file(
        "catalog.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
         <rewriteSystem systemIdStartString='http://e.example/d/' rewritePrefix='entities/'/>\
         </catalog>",
    );
    let (status, stdout, stderr) =
        run_no_stdin(&[&args[..], &["--catalog", &catalog, &instance]].concat());
    assert_eq!(status, 0, "{stdout} {stderr}");

    let (status, _, stderr) =
        run_no_stdin(&["validate", "--dtd", &dtd, "--base", "entities/", &instance]);
    assert_eq!(status, 2);
    assert!(stderr.contains("--base: "), "{stderr}");
}

/// The document that XInclude processing makes is what is validated (XInclude 1.0 §4), with the
/// `xml:base` attribute of §4.7.5 in it.
#[test]
fn inclusions_are_made_before_the_instance_is_validated() {
    let files = Directory::new("dtd-xinclude");
    files.file("part.xml", "<b><c/></b>");
    let instance = files.file(
        "a.xml",
        "<!DOCTYPE a>\n<a xmlns:xi='http://www.w3.org/2001/XInclude'><xi:include href='part.xml'/></a>",
    );
    let declarations = "<!ELEMENT a (b)><!ATTLIST a xmlns:xi CDATA #IMPLIED>\
                        <!ELEMENT c EMPTY><!ATTLIST b xml:base CDATA #IMPLIED>";
    let valid = files.file("valid.dtd", &format!("{declarations}<!ELEMENT b (c)>"));
    let invalid = files.file("invalid.dtd", &format!("{declarations}<!ELEMENT b EMPTY>"));

    let (status, _, _) = run_no_stdin(&["validate", "--dtd", &valid, &instance]);
    assert_eq!(status, 3, "xi:include is not declared");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--dtd", &valid, "--xinclude", &instance]);
    assert_eq!(status, 0, "{stdout} {stderr}");
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--dtd", &invalid, "--xinclude", &instance]);
    assert_eq!(status, 3, "{stderr}");
    // The lines are not those of the file, so none is named.
    assert_eq!(
        stdout,
        format!(
            "{instance}: error: element `b` is declared EMPTY but has content\n\
             {instance}: 1 error(s)\n"
        )
    );
}

#[test]
fn schematron_sees_the_inclusions_too() {
    let files = Directory::new("schematron-xinclude");
    files.file("part.xml", "<b/>");
    let instance = files.file(
        "a.xml",
        "<a xmlns:xi='http://www.w3.org/2001/XInclude'><xi:include href='part.xml'/></a>",
    );
    let schema = files.file(
        "a.sch",
        "<schema xmlns='http://purl.oclc.org/dsdl/schematron'><pattern><rule context='/a'>\
         <assert test='b'>no b</assert></rule></pattern></schema>",
    );
    let (status, _, _) = run_no_stdin(&["validate", "--schematron", &schema, &instance]);
    assert_eq!(status, 3);
    let (status, stdout, stderr) =
        run_no_stdin(&["validate", "--schematron", &schema, "--xinclude", &instance]);
    assert_eq!(status, 0, "{stdout} {stderr}");
}

/// An entry that rewrites a prefix (XML Catalogs 1.1 §7.1.1, `rewriteSystem`) keeps the rest of the
/// system identifier, which the document chose. The rest must not lead out of the directory the
/// catalog names: RFC 3986 §5.2.4 removes a segment `..`, but not one that is percent-encoded.
#[test]
fn a_rewritten_identifier_does_not_leave_the_directory_of_the_catalog_entry() {
    let files = Directory::new("dtd-catalog-escape");
    let dtd = files.file("schemas/a.dtd", "<!ELEMENT a (#PCDATA)>");
    files.file("library/dtds/in.ent", "text");
    files.file("secret.ent", "secret");
    let catalog = files.file(
        "catalog.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
         <rewriteSystem systemIdStartString='http://e.example/' rewritePrefix='library/dtds/'/>\
         </catalog>",
    );
    let validate = |system_id: &str| {
        let instance = files.file(
            "documents/a.xml",
            &format!("<!DOCTYPE a [<!ENTITY e SYSTEM '{system_id}'>]><a>&e;</a>"),
        );
        run_no_stdin(&["validate", "--dtd", &dtd, "--catalog", &catalog, &instance])
    };
    let (status, stdout, stderr) = validate("http://e.example/in.ent");
    assert_eq!(status, 0, "{stdout} {stderr}");
    for system_id in [
        "http://e.example/%2e%2e/%2E%2E/secret.ent",
        "http://e.example/.%2e/%2e./secret.ent",
        "http://e.example/..%2f..%2Fsecret.ent",
        "http://e.example/x%2f..%2F..%2f..%2fsecret.ent",
        // Not an IRI, and so looked up as written.
        "http://e.example/a b/../../../secret.ent",
    ] {
        let (status, stdout, stderr) = validate(system_id);
        assert_eq!(status, 2, "{system_id}: {stdout} {stderr}");
        assert!(
            stderr.contains("for it, which has a `..` in its path"),
            "{system_id}: {stderr}"
        );
    }
}
