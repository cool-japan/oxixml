//! What the document says applies in the external entities it refers to: its namespace scope, the
//! defaults and the entities its document type declaration declares, and its version.

use oxixml_dom::build::{self, BuilderOptions};
use oxixml_dom::external::{
    ExternalEntity, ExternalEntityError, ExternalEntityResolver, FileEntityResolver,
};
use oxixml_dom::{BuildError, Document};

/// The entity `x` has this text, and `y` is `<fo:y/>`.
struct Texts<'a>(&'a str);

impl ExternalEntityResolver for Texts<'_> {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        Ok(Some(match entity.system_id {
            "y" => "<fo:y/>".to_owned(),
            _ => self.0.to_owned(),
        }))
    }
}

/// Builds `<fo:root>&x;</fo:root>`, whose prefix only the internal subset declares, with `text` as
/// the entity `x` and the well-formedness checks on.
fn build(version: &str, text: &str) -> Result<Document, BuildError> {
    let source = format!(
        r#"<?xml version="{version}"?><!DOCTYPE fo:root [
        <!ATTLIST fo:root xmlns:fo CDATA #FIXED "urn:fo">
        <!ATTLIST q:own xmlns:q CDATA "urn:q">
        <!ENTITY i "int"><!ENTITY x SYSTEM "x"><!ENTITY y SYSTEM "y">]><fo:root>&x;</fo:root>"#
    );
    let options = BuilderOptions::new().with_well_formedness_checks(true);
    build::parse_str_with_resolver(&source, &options, &mut Texts(text))
}

/// The namespace names of the elements in the document element, in document order.
fn namespaces(document: &Document) -> Vec<Option<String>> {
    document
        .descendants(document.root())
        .filter_map(|node| document.element(node))
        .skip(1)
        .map(|element| element.namespace_uri().map(str::to_owned))
        .collect()
}

#[test]
fn a_prefix_the_dtd_declares_is_in_scope_in_the_entity() {
    // XML 1.0 3.3.2 has the processor treat the start tag as if it had the defaulted attribute,
    // so `fo` is bound where the reference is; `q` is bound by the element of the entity itself.
    let document = build("1.0", "<fo:a/><q:own/>").expect("the prefixes are declared");
    assert_eq!(
        namespaces(&document),
        [Some("urn:fo".to_owned()), Some("urn:q".to_owned())]
    );
    // Its declaration is for `q:own` only.
    assert!(build("1.0", "<q:other/>").is_err());
}

#[test]
fn an_entity_the_document_declares_is_declared_in_the_entity() {
    // XML 1.0 4.1, WFC: Entity Declared.
    for (text, expected) in [
        ("&i;", ">int<"),
        ("<a b='&i;'/>", r#"<a b="int"/>"#),
        ("<b>&y;</b>", "<b><fo:y/></b>"),
    ] {
        let document = build("1.0", text).unwrap_or_else(|error| panic!("{text}: {error}"));
        assert!(
            document.to_xml().contains(expected),
            "{}",
            document.to_xml()
        );
    }
    let error = build("1.0", "&nope;").expect_err("it is not declared");
    assert!(
        error.to_string().contains("undeclared entity `nope`"),
        "{error}"
    );
}

#[test]
fn the_version_of_the_document_holds_in_the_entity() {
    // XML 1.1 2.2 allows a reference to U+0007, XML 1.0 does not (4.1, WFC: Legal Character).
    assert!(build("1.1", "a&#7;b").is_ok());
    assert!(build("1.0", "a&#7;b").is_err());
    // Neither allows the character itself in an entity of an XML 1.1 document.
    assert!(build("1.1", "a\u{7}b").is_err());
}

#[test]
fn more_bindings_may_be_in_scope_than_one_tag_may_declare() {
    let mut source = String::from(r#"<!DOCTYPE a [<!ENTITY x SYSTEM "x">]>"#);
    for i in 0..300 {
        source += &format!(r#"<a xmlns:p{i}="urn:{i}">"#);
    }
    source += "&x;";
    source += &"</a>".repeat(300);
    let document =
        build::parse_str_with_resolver(&source, &BuilderOptions::new(), &mut Texts("<p7:b/>"))
            .expect("each tag declares one namespace");
    assert_eq!(
        namespaces(&document).last(),
        Some(&Some("urn:7".to_owned()))
    );
}

#[test]
#[cfg(unix)]
fn a_symbolic_link_does_not_lead_out_of_the_base_directory() {
    let base = std::env::temp_dir().join(format!("oxixml-dom-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("documents")).expect("a writable temporary directory");
    std::fs::write(base.join("secret"), "secret").expect("a writable temporary directory");
    std::os::unix::fs::symlink(base.join("secret"), base.join("documents/link"))
        .expect("a symbolic link");
    let error = build::parse_str_with_resolver(
        r#"<!DOCTYPE a [<!ENTITY x SYSTEM "link">]><a>&x;</a>"#,
        &BuilderOptions::new(),
        &mut FileEntityResolver::new(base.join("documents")),
    )
    .expect_err("the link leads out");
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        error
            .to_string()
            .contains("leads out of the base directory"),
        "{error}"
    );
}
