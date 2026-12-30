//! [`FileResolver`] serves one directory and nothing outside it.
//!
//! XSLT 3.0 §2.3.3 and F&O 3.1 §14.6 leave the available documents, texts and stylesheet
//! modules to the implementation, so *which* files a stylesheet can reach is the resolver's
//! decision alone: a stylesheet from an untrusted source must not read `/etc/passwd` through a
//! resolver that was given a directory of its own.

use oxixml_xslt::{
    FileResolver, MemoryResolver, Resolver, ResourceError, StaticOptions, Stylesheet, XsltError,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const SECRET: &str = "TOP-SECRET";

/// A directory of its own for one test, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    /// Lays out `allowed/`, which a resolver is rooted at, and the files next to it that no
    /// reference may reach.
    fn new() -> Self {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "oxixml-xslt-file-resolver-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("allowed/sub")).expect("a scratch directory");
        let scratch = Self(root.canonicalize().expect("the scratch directory exists"));
        scratch.write("secret.xml", &format!("<s>{SECRET}</s>"));
        scratch.write("secret.txt", SECRET);
        scratch.write("secret.xsl", &module(SECRET));
        scratch.write("allowed-twin/secret.xml", &format!("<s>{SECRET}</s>"));
        scratch.write("allowed/data.xml", "<s>public</s>");
        scratch.write("allowed/data.txt", "public");
        scratch.write("allowed/module.xsl", &module("public"));
        scratch.write("allowed/sub/inner.xml", "<s>inner</s>");
        scratch.write("allowed/a b%c.xml", "<s>spaced</s>");
        scratch
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("a scratch directory");
        }
        std::fs::write(path, text).expect("a scratch file");
    }

    fn allowed(&self) -> PathBuf {
        self.0.join("allowed")
    }

    fn display(&self) -> String {
        self.0.display().to_string()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A stylesheet module whose `shared` template writes `text`.
fn module(text: &str) -> String {
    format!(
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:template name='shared'>{text}</xsl:template></xsl:stylesheet>"
    )
}

/// Runs a stylesheet with `declarations` and `body` against a resolver rooted at `allowed/`,
/// with the stylesheet's own base URI there.
fn run(root: &Path, declarations: &str, body: &str) -> Result<String, XsltError> {
    let xsl = format!(
        "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         {declarations}<xsl:output method='text'/>\
         <xsl:template match='/'>{body}</xsl:template></xsl:stylesheet>"
    );
    let options = StaticOptions::new()
        .with_resolver(Arc::new(FileResolver::new(root)))
        .with_base_uri(format!("file://{}/main.xsl", root.display()));
    let compiled = Stylesheet::compile_str_with(&xsl, options)?;
    let source = oxixml_infoset::Tree::parse_str("<d/>").expect("a source document");
    compiled.transform_to_string(&source.root())
}

/// Every spelling of `../NAME` this resolver could be asked for, relative to `allowed/`.
fn escapes(scratch: &Scratch, name: &str) -> Vec<String> {
    let base = scratch.display();
    vec![
        format!("{base}/{name}"),
        format!("file://{base}/{name}"),
        format!("file:{base}/{name}"),
        format!("file://localhost{base}/{name}"),
        format!("FILE://{base}/{name}"),
        format!("file://{base}/allowed/../{name}"),
        format!("file://{base}/allowed/%2e%2e/{name}"),
        format!("../{name}"),
        format!("sub/../../{name}"),
        format!("%2e%2e/{name}"),
        format!("%2E%2E%2F{name}"),
        format!("sub/%2e%2e/.%2e/{name}"),
    ]
}

fn assert_refused(outcome: Result<String, XsltError>, code: &str, reference: &str) {
    match outcome {
        Ok(text) => panic!("`{reference}` was read: {text:?}"),
        Err(error) => assert_eq!(error.code(), Some(code), "`{reference}`: {error}"),
    }
}

#[test]
fn documents_outside_the_directory_are_not_read() {
    let scratch = Scratch::new();
    let mut references = escapes(&scratch, "secret.xml");
    // A sibling whose name merely *begins* with the directory's is outside it as well.
    references.push(format!(
        "file://{}-twin/secret.xml",
        scratch.allowed().display()
    ));
    for reference in references {
        for function in ["document", "doc"] {
            assert_refused(
                run(
                    &scratch.allowed(),
                    "",
                    &format!("<xsl:value-of select=\"{function}('{reference}')\"/>"),
                ),
                "FODC0002",
                &reference,
            );
        }
        let available = run(
            &scratch.allowed(),
            "",
            &format!("<xsl:value-of select=\"doc-available('{reference}')\"/>"),
        );
        assert_eq!(available.expect("a boolean"), "false", "{reference}");
    }
}

#[test]
fn texts_outside_the_directory_are_not_read() {
    let scratch = Scratch::new();
    for reference in escapes(&scratch, "secret.txt") {
        assert_refused(
            run(
                &scratch.allowed(),
                "",
                &format!("<xsl:value-of select=\"unparsed-text('{reference}')\"/>"),
            ),
            "FOUT1170",
            &reference,
        );
    }
}

#[test]
fn modules_outside_the_directory_are_not_read() {
    let scratch = Scratch::new();
    for reference in escapes(&scratch, "secret.xsl") {
        for element in ["include", "import"] {
            assert_refused(
                run(
                    &scratch.allowed(),
                    &format!("<xsl:{element} href='{reference}'/>"),
                    "<xsl:call-template name='shared'/>",
                ),
                "XTSE0165",
                &reference,
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_does_not_lead_out_of_the_directory() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    for name in ["secret.xml", "secret.txt", "secret.xsl"] {
        symlink(scratch.0.join(name), allowed.join(name)).expect("a symbolic link");
    }
    symlink(&scratch.0, allowed.join("up")).expect("a symbolic link");
    symlink(allowed.join("data.xml"), allowed.join("alias.xml")).expect("a symbolic link");

    for prefix in ["", "up/"] {
        assert_refused(
            run(
                &allowed,
                "",
                &format!("<xsl:value-of select=\"document('{prefix}secret.xml')\"/>"),
            ),
            "FODC0002",
            prefix,
        );
        assert_refused(
            run(
                &allowed,
                "",
                &format!("<xsl:value-of select=\"unparsed-text('{prefix}secret.txt')\"/>"),
            ),
            "FOUT1170",
            prefix,
        );
        assert_refused(
            run(
                &allowed,
                &format!("<xsl:include href='{prefix}secret.xsl'/>"),
                "<xsl:call-template name='shared'/>",
            ),
            "XTSE0165",
            prefix,
        );
    }
    // A link that stays inside is an ordinary name.
    let alias = run(
        &allowed,
        "",
        "<xsl:value-of select=\"document('alias.xml')\"/>",
    );
    assert_eq!(alias.expect("inside"), "public");
}

/// The answer for a name outside the directory does not tell whether there is a file of that name,
/// whichever way the name leads out.
#[cfg(unix)]
#[test]
fn a_symbolic_link_does_not_tell_what_is_behind_it() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    symlink(&scratch.0, allowed.join("up")).expect("a symbolic link");
    symlink(scratch.0.join("secret.xml"), allowed.join("there.xml")).expect("a symbolic link");
    symlink(scratch.0.join("nope.xml"), allowed.join("dangling.xml")).expect("a symbolic link");

    let resolver = FileResolver::new(&allowed);
    for (existing, missing) in [
        ("up/secret.xml", "up/nope.xml"),
        ("up/secret.xml", "up/no/such/directory.xml"),
        ("there.xml", "dangling.xml"),
        ("../secret.xml", "../nope.xml"),
    ] {
        let one = resolver.document_result(existing).expect_err(existing);
        let other = resolver.document_result(missing).expect_err(missing);
        assert!(matches!(one, ResourceError::Refused { .. }), "{one}");
        assert_eq!(one.to_string(), other.to_string(), "{missing}");
    }
    // Inside the directory a stylesheet may know.
    for missing in ["nope.xml", "sub/nope.xml", "no/such/directory.xml"] {
        let error = resolver.document_result(missing).expect_err(missing);
        assert!(matches!(error, ResourceError::NotFound), "{error}");
    }
}

/// `Path::parent` of a bare file name is the empty path, and means the current directory.
#[test]
fn an_empty_directory_is_the_current_one() {
    let here = FileResolver::new("");
    // A test runs in the directory of its package.
    assert!(
        here.document_result("Cargo.toml")
            .is_err_and(|error| { matches!(error, ResourceError::NotWellFormed { .. }) })
    );
    assert!(here.unparsed_text("Cargo.toml", None).is_some());
    assert!(matches!(
        here.document_result("../oxixml-xpath/Cargo.toml"),
        Err(ResourceError::Refused { .. })
    ));
}

// Elsewhere a file of that length may take the space.
#[cfg(unix)]
#[test]
fn an_external_entity_is_read_up_to_the_limit_only() {
    let scratch = Scratch::new();
    let limit = oxixml_infoset::DEFAULT_MAX_ENTITY_BYTES;
    // A sparse file, larger than could be read into memory.
    let huge = std::fs::File::create(scratch.allowed().join("huge.ent")).expect("a scratch file");
    huge.set_len(1 << 40).expect("a sparse file");
    scratch.write(
        "allowed/uses.xml",
        "<!DOCTYPE s [<!ENTITY e SYSTEM 'huge.ent'>]><s>&e;</s>",
    );
    let resolver = FileResolver::new(scratch.allowed()).with_external_entities();
    let error = resolver.document_result("uses.xml").expect_err("too large");
    assert!(error.to_string().contains(&limit.to_string()), "{error}");
}

/// A resolver given its directory through a symbolic link serves what is behind the link, under
/// either name: the base URI of a stylesheet may be spelled one way and the directory the other.
#[cfg(unix)]
#[test]
fn the_directory_itself_may_be_a_symbolic_link() {
    let scratch = Scratch::new();
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(scratch.allowed(), &link).expect("a symbolic link");
    let body = "<xsl:value-of select=\"document('data.xml')\"/>";
    assert_eq!(run(&link, "", body).expect("inside"), "public");
    let resolver = FileResolver::new(&link);
    for spelled in [&link, &scratch.allowed()] {
        let uri = format!("file://{}/data.xml", spelled.display());
        assert!(resolver.document(&uri).is_some(), "{uri}");
    }
}

#[test]
fn everything_inside_the_directory_is_served() {
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    let base = allowed.display().to_string();
    for (reference, expected) in [
        ("data.xml".to_owned(), "public"),
        ("sub/inner.xml".to_owned(), "inner"),
        ("sub/../data.xml".to_owned(), "public"),
        ("./data.xml".to_owned(), "public"),
        ("a%20b%25c.xml".to_owned(), "spaced"),
        (format!("{base}/data.xml"), "public"),
        (format!("file://{base}/data.xml"), "public"),
        (format!("file:{base}/data.xml"), "public"),
        (format!("file://localhost{base}/data.xml"), "public"),
    ] {
        let body = format!("<xsl:value-of select=\"document('{reference}')\"/>");
        assert_eq!(run(&allowed, "", &body).expect(&reference), expected);
    }
    let text = run(
        &allowed,
        "",
        "<xsl:value-of select=\"unparsed-text('data.txt')\"/>",
    );
    assert_eq!(text.expect("inside"), "public");
    for element in ["include", "import"] {
        let shared = run(
            &allowed,
            &format!("<xsl:{element} href='module.xsl'/>"),
            "<xsl:call-template name='shared'/>",
        );
        assert_eq!(shared.expect("inside"), "public");
    }
}

/// RFC 8089 §2 builds a `file:` URI from percent-encoded segments, so the document URI of a file
/// whose name holds a space or a `%` has to encode them for `document-uri()` to name it again.
#[test]
fn the_document_uri_is_a_uri_that_names_the_file_again() {
    let scratch = Scratch::new();
    let resolver = FileResolver::new(scratch.allowed());
    let node = resolver.document("a%20b%25c.xml").expect("inside");
    let uri = oxixml_infoset::XdmNode::document_uri(&node).expect("a document URI");
    assert_eq!(
        uri,
        format!("file://{}/a%20b%25c.xml", scratch.allowed().display())
    );
    assert!(resolver.document(&uri).is_some());
}

/// A command that runs with the authority of the person who typed it may opt out by name.
#[test]
fn an_unconfined_resolver_has_to_be_asked_for() {
    let scratch = Scratch::new();
    let resolver = FileResolver::unconfined(scratch.allowed());
    for reference in escapes(&scratch, "secret.xml") {
        let node = resolver.document(&reference).expect(&reference);
        assert_eq!(oxixml_infoset::XdmNode::string_value(&node), SECRET);
    }
}

/// The three failures a user has to tell apart, by the message each one ends up in.
#[test]
fn a_missing_a_refused_and_a_malformed_resource_are_told_apart() {
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    // The end tag on line 3, column 3 does not match (XML 1.0 §3, Element Type Match).
    scratch.write("allowed/broken.xml", "<a>\n <b>\n  </c>\n</a>");
    let broken = format!("file://{}/broken.xml:3:3: ", allowed.display());
    for (reference, expected) in [
        ("missing.xml", "it was not found"),
        ("../missing.xml", "access was refused: "),
        ("../secret.xml", "access was refused: "),
        ("http://example.com/a.xml", "access was refused: "),
        ("sub", "it was not found"),
        ("broken.xml", "it is not well-formed XML at "),
    ] {
        let failures = [
            (
                run(
                    &allowed,
                    "",
                    &format!("<xsl:value-of select=\"document('{reference}')\"/>"),
                ),
                "FODC0002",
            ),
            (
                run(
                    &allowed,
                    "",
                    &format!("<xsl:value-of select=\"doc('{reference}')\"/>"),
                ),
                "FODC0002",
            ),
            (
                run(&allowed, &format!("<xsl:include href='{reference}'/>"), ""),
                "XTSE0165",
            ),
            (
                run(&allowed, &format!("<xsl:import href='{reference}'/>"), ""),
                "XTSE0165",
            ),
        ];
        for (outcome, code) in failures {
            let error = outcome.expect_err(reference);
            assert_eq!(error.code(), Some(code));
            assert!(
                error.message().contains(expected),
                "`{reference}` should report {expected:?}: {error}"
            );
            if reference == "broken.xml" {
                assert!(error.message().contains(&broken), "{error}");
            }
        }
    }
}

/// F&O 3.1 §14.8.2: `FOUT1170` for a resource that cannot be retrieved; `FOUT1190` for an
/// encoding that is not supported, or one that is named and cannot decode the octets; `FOUT1200`
/// if none is named and it is not UTF-8.
#[test]
fn a_text_is_decoded_in_the_encoding_the_caller_names() {
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    std::fs::write(allowed.join("latin.txt"), b"caf\xE9").expect("a scratch file");
    std::fs::write(allowed.join("marked.txt"), b"\xFE\xFF\x00h\x00i").expect("a scratch file");
    let read = |arguments: &str| {
        run(
            &allowed,
            "",
            &format!("<xsl:value-of select=\"unparsed-text({arguments})\"/>"),
        )
    };
    assert_eq!(read("'latin.txt', 'iso-8859-1'").expect("decoded"), "café");
    assert_eq!(read("'marked.txt'").expect("decoded"), "hi");
    for (arguments, code) in [
        ("'latin.txt'", "FOUT1200"),
        ("'latin.txt', 'utf-8'", "FOUT1190"),
        ("'data.txt', 'x-nonesuch'", "FOUT1190"),
        ("'missing.txt'", "FOUT1170"),
    ] {
        assert_eq!(
            read(arguments).expect_err(arguments).code(),
            Some(code),
            "{arguments}"
        );
    }
}

/// XML 1.0 §4.3.3: the declaration names the encoding of the entity it is in.
#[test]
fn a_document_is_decoded_in_the_encoding_it_declares() {
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    std::fs::write(
        allowed.join("latin.xml"),
        b"<?xml version='1.0' encoding='ISO-8859-1'?><s>caf\xE9</s>",
    )
    .expect("a scratch file");
    let body = "<xsl:value-of select=\"document('latin.xml')\"/>";
    assert_eq!(run(&allowed, "", body).expect("decoded"), "café");
}

/// An external entity is one more way to name a file, so it is confined like the others.
#[test]
fn external_entities_are_read_on_request_and_inside_the_directory() {
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    let declaring =
        |system_id: &str| format!("<!DOCTYPE s [<!ENTITY e SYSTEM '{system_id}'>]><s>[&e;]</s>");
    scratch.write("allowed/sub/part.ent", "<i>part</i>");
    scratch.write("allowed/sub/uses.xml", &declaring("part.ent"));
    scratch.write("allowed/sub/climbs.xml", &declaring("../../secret.txt"));

    let closed = FileResolver::new(&allowed);
    assert!(matches!(
        closed.document_result("sub/uses.xml"),
        Err(ResourceError::NotWellFormed { .. })
    ));

    let open = FileResolver::new(&allowed).with_external_entities();
    let node = open.document_result("sub/uses.xml").expect("inside");
    assert_eq!(oxixml_infoset::XdmNode::string_value(&node), "[part]");
    let refused = open.document_result("sub/climbs.xml").expect_err("outside");
    assert!(
        refused.to_string().contains("access was refused"),
        "{refused}"
    );
}

/// XML 1.0 §4.2.2: a system identifier is relative to the resource its declaration is in, which
/// for one in the external subset or in an external parameter entity is not the document. Those
/// files are confined like any other.
#[test]
fn system_identifiers_are_relative_to_the_entity_that_declares_them() {
    let scratch = Scratch::new();
    let allowed = scratch.allowed();
    scratch.write(
        "allowed/book.xml",
        "<!DOCTYPE s SYSTEM 'sub/main.dtd'><s>[&word;][&part;]</s>",
    );
    scratch.write(
        "allowed/sub/main.dtd",
        "<!ENTITY % names SYSTEM 'deeper/names.mod'>%names;",
    );
    scratch.write(
        "allowed/sub/deeper/names.mod",
        "<!ENTITY word 'w'><!ENTITY part SYSTEM 'part.ent'>",
    );
    scratch.write("allowed/sub/deeper/part.ent", "<i>right</i>");
    scratch.write("allowed/part.ent", "<i>beside the document</i>");
    let resolver = FileResolver::new(&allowed).with_external_entities();
    let node = resolver.document_result("book.xml").expect("inside");
    assert_eq!(oxixml_infoset::XdmNode::string_value(&node), "[w][right]");

    scratch.write("secret.mod", "<!ENTITY word 'secret'>");
    scratch.write(
        "allowed/climbs.xml",
        "<!DOCTYPE s SYSTEM 'sub/climbs.dtd'><s>&word;</s>",
    );
    scratch.write(
        "allowed/sub/climbs.dtd",
        "<!ENTITY % names SYSTEM '../../secret.mod'>%names;",
    );
    let refused = resolver.document_result("climbs.xml").expect_err("outside");
    assert!(
        refused.to_string().contains("access was refused"),
        "{refused}"
    );
}

#[test]
fn a_memory_resolver_reports_a_document_that_does_not_parse() {
    let resolver = MemoryResolver::new().with_document("urn:broken", "<a>\n<b></a>");
    let error = resolver
        .document_result("urn:broken")
        .expect_err("malformed");
    let ResourceError::NotWellFormed {
        system_id,
        position,
        ..
    } = &error
    else {
        panic!("{error:?}");
    };
    assert_eq!(system_id.as_deref(), Some("urn:broken"));
    assert_eq!(position.map(|at| (at.line, at.column)), Some((2, 4)));
    assert_eq!(
        resolver.document_result("urn:absent").expect_err("absent"),
        ResourceError::NotFound
    );
}

/// XSLT 3.0 §5.4.3 makes the static base URI of an expression the base URI of the element it is
/// written on, and XML 1.0 §4.2.2 makes that of an element an external entity contributes the
/// entity's, in the static expressions that decide on it as well. An `xml:base` in the entity is
/// relative to the entity.
#[test]
fn the_static_base_uri_within_an_external_entity_is_that_of_the_entity() {
    let scratch = Scratch::new();
    std::fs::create_dir_all(scratch.allowed().join("sub")).expect("a scratch directory");
    scratch.write(
        "allowed/module.xsl",
        r#"<!DOCTYPE xsl:stylesheet [<!ENTITY e SYSTEM "sub/part.ent">]>
<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:template match="/"><o><xsl:value-of select="tokenize(static-base-uri(), '/')[last()]"/>;<xsl:call-template name="t"/></o></xsl:template>&e;</xsl:stylesheet>"#,
    );
    scratch.write(
        "allowed/sub/part.ent",
        r#"<xsl:template name="t" use-when="ends-with(static-base-uri(), '/sub/part.ent')" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:value-of select="tokenize(static-base-uri(), '/')[position() ge last() - 1]"/>;<b xml:base="deeper/"><xsl:value-of select="tokenize(static-base-uri(), '/')[position() ge last() - 2]"/></b></xsl:template>"#,
    );
    let resolver = FileResolver::new(scratch.allowed()).with_external_entities();
    let including = r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:output omit-xml-declaration="yes"/><xsl:include href="module.xsl"/></xsl:stylesheet>"#;
    let compiled = Stylesheet::compile_str_with(
        including,
        StaticOptions::new().with_resolver(Arc::new(resolver)),
    )
    .expect("compiles");
    let source = oxixml_infoset::Tree::parse_str("<r/>").expect("well-formed");
    let result = compiled.transform(&source.root()).expect("runs");
    assert_eq!(
        result.as_str(),
        r#"<o>module.xsl;sub part.ent;<b xml:base="deeper/">sub deeper </b></o>"#
    );
}
