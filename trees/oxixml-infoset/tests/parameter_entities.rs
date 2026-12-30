//! Parameter entities in the internal and the external subset.
//!
//! [XML 1.0 §4.4](https://www.w3.org/TR/xml/#entproc) says where a parameter entity reference is
//! recognized and what takes its place, and
//! [§4.2.2](https://www.w3.org/TR/xml/#sec-external-ent) what the system identifiers inside an
//! external one are relative to. An internal parameter entity is expanded in every parse; an
//! external one is retrieved only under [`ParseOptions::read_external_subset`] and through the
//! resolver the caller supplies.

use std::collections::HashMap;

use oxixml_infoset::{
    ErrorCode, ExternalEntity, ExternalEntityError, ExternalEntityResolver, FileEntityResolver,
    ParseOptions, Tree, XdmError, XdmNode,
};

/// A resolver backed by a table keyed on the location of each entity, which remembers what it
/// was asked for.
#[derive(Default)]
struct Files {
    files: HashMap<String, String>,
    requests: Vec<(String, String, Option<String>)>,
}

impl Files {
    fn new(files: &[(&str, &str)]) -> Self {
        Self {
            files: files
                .iter()
                .map(|&(location, text)| (location.to_owned(), text.to_owned()))
                .collect(),
            requests: Vec::new(),
        }
    }
}

impl ExternalEntityResolver for Files {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        self.requests.push((
            entity.name.to_owned(),
            entity.system_id.to_owned(),
            entity.base_uri.map(str::to_owned),
        ));
        Ok(self.files.get(&entity.location()).cloned())
    }
}

fn options() -> ParseOptions {
    ParseOptions::default().read_external_subset(true)
}

fn text_of(tree: &Tree) -> String {
    tree.document_element()
        .expect("a document element")
        .string_value()
}

/// Parses `<r>&e;</r>` with `dtd` as its external subset, and returns what `&e;` stands for.
fn entity_in(dtd: &str) -> Result<String, XdmError> {
    let mut files = Files::new(&[("r.dtd", dtd)]);
    Tree::parse_str_with_resolver(
        r#"<!DOCTYPE r SYSTEM "r.dtd"><r>&e;</r>"#,
        options(),
        &mut files,
    )
    .map(|tree| text_of(&tree))
}

/// The attributes of the document element of `<r/>` with `dtd` as its external subset.
fn attributes_in(dtd: &str) -> Result<Vec<(String, String)>, XdmError> {
    let mut files = Files::new(&[("r.dtd", dtd)]);
    let tree =
        Tree::parse_str_with_resolver(r#"<!DOCTYPE r SYSTEM "r.dtd"><r/>"#, options(), &mut files)?;
    Ok(tree
        .document_element()
        .expect("a document element")
        .attributes()
        .iter()
        .map(|attribute| {
            (
                attribute
                    .node_name()
                    .map_or_else(String::new, |name| name.to_string()),
                attribute.string_value(),
            )
        })
        .collect())
}

#[test]
fn an_internal_parameter_entity_declares_what_its_text_says() -> Result<(), XdmError> {
    // The example of XML 1.0 Appendix D: `%xx;` is replaced by `%zz;`, whose replacement text is
    // the declaration of `tricky`.
    let tree = Tree::parse_str(
        "<?xml version='1.0'?>\n\
         <!DOCTYPE test [\n\
         <!ELEMENT test (#PCDATA) >\n\
         <!ENTITY % xx '&#37;zz;'>\n\
         <!ENTITY % zz '&#60;!ENTITY tricky \"error-prone\" >' >\n\
         %xx;\n\
         ]>\n\
         <test>This sample shows a &tricky; method.</test>",
    )?;
    assert_eq!(text_of(&tree), "This sample shows a error-prone method.");
    Ok(())
}

#[test]
fn a_declaration_before_the_reference_binds() -> Result<(), XdmError> {
    // XML 1.0 §4.2: the first declaration encountered binds, and the entity's text is
    // encountered where the reference stands.
    let subset = r#"<!ENTITY % p '<!ENTITY a "from p"><!ENTITY b "from p">'>
                    <!ENTITY a "document"> %p; <!ENTITY b "document">"#;
    let tree = Tree::parse_str(&format!("<!DOCTYPE r [{subset}]><r>&a;, &b;</r>"))?;
    assert_eq!(text_of(&tree), "document, from p");
    Ok(())
}

/// The shape of the DocBook XSL modules: every one of them opens with this declaration.
const MODULE: &str = r#"<!DOCTYPE xsl:stylesheet [
<!ENTITY % common.entities SYSTEM "../common/entities.ent">
%common.entities;
]>
<xsl:stylesheet xmlns:xsl="http://www.w3.org/1999/XSL/Transform">&primary;</xsl:stylesheet>"#;

#[test]
fn an_external_parameter_entity_is_read_through_the_resolver() -> Result<(), XdmError> {
    let mut files = Files::new(&[
        (
            "file:///xsl/common/entities.ent",
            "<?xml version='1.0' encoding='utf-8'?>\n\
             <!ENTITY primary 'normalize-space(concat(primary/@sortas, primary))'>\n\
             <!ENTITY % more SYSTEM 'more.ent'>\n%more;",
        ),
        ("file:///xsl/common/more.ent", "<!ENTITY primary 'late'>"),
    ]);
    let tree = Tree::parse_str_with_resolver(
        MODULE,
        options().document_uri("file:///xsl/fo/autoidx.xsl"),
        &mut files,
    )?;
    assert_eq!(
        text_of(&tree),
        "normalize-space(concat(primary/@sortas, primary))"
    );
    // XML 1.0 §4.2.2: the second identifier is relative to the entity it is declared in.
    assert_eq!(
        files.requests,
        [
            (
                "%common.entities".to_owned(),
                "../common/entities.ent".to_owned(),
                Some("file:///xsl/fo/autoidx.xsl".to_owned())
            ),
            (
                "%more".to_owned(),
                "more.ent".to_owned(),
                Some("file:///xsl/common/entities.ent".to_owned())
            ),
        ]
    );
    Ok(())
}

#[test]
fn the_file_resolver_reads_a_module_beside_its_common_directory() -> Result<(), XdmError> {
    let root = std::env::temp_dir().join(format!("oxixml-infoset-pe-{}", std::process::id()));
    std::fs::create_dir_all(root.join("common")).expect("a writable temporary directory");
    std::fs::write(
        root.join("common/entities.ent"),
        "<!ENTITY % inner SYSTEM 'inner.ent'>%inner;",
    )
    .expect("a writable temporary file");
    std::fs::write(root.join("common/inner.ent"), "<!ENTITY primary 'p'>")
        .expect("a writable temporary file");

    let mut resolver = FileEntityResolver::new(&root).with_document_directory("fo");
    for options in [
        options(),
        options().document_uri("http://example.com/xsl/fo/index.xsl"),
    ] {
        let tree = Tree::parse_str_with_resolver(MODULE, options, &mut resolver)?;
        assert_eq!(text_of(&tree), "p");
    }

    // With the directory of the module as the base, the same reference climbs out of it.
    let error =
        Tree::parse_str_with_resolver(MODULE, options(), &mut FileEntityResolver::new(&root))
            .expect_err("`..` leaves the base directory");
    assert!(
        error.to_string().contains("climbs out of the base"),
        "{error}"
    );
    std::fs::remove_dir_all(&root).expect("the directory was created above");
    Ok(())
}

#[test]
fn an_external_parameter_entity_is_not_read_unless_that_was_asked_for() {
    // `&primary;` is then not declared, which is what makes the difference visible.
    let undeclared = |result: Result<Tree, XdmError>| {
        let error = result.expect_err("the entity was not read");
        assert_eq!(error.code(), ErrorCode::Fodc0006);
        assert!(
            error.to_string().contains("`primary` is not declared"),
            "{error}"
        );
    };
    undeclared(Tree::parse_str(MODULE));
    undeclared(Tree::parse_str_with(MODULE, options()));
    let mut files = Files::new(&[("../common/entities.ent", "<!ENTITY primary 'p'>")]);
    undeclared(Tree::parse_str_with_resolver(
        MODULE,
        ParseOptions::default(),
        &mut files,
    ));
    assert!(files.requests.is_empty(), "{:?}", files.requests);
    // A resolver that declines leaves the entity unread, and is not asked again.
    let twice = MODULE.replace(
        "%common.entities;\n]",
        "%common.entities;%common.entities;]",
    );
    let mut none = Files::default();
    undeclared(Tree::parse_str_with_resolver(&twice, options(), &mut none));
    assert_eq!(none.requests.len(), 1);
}

#[test]
fn a_failure_to_retrieve_a_parameter_entity_rejects_the_document() {
    let error = Tree::parse_str_with_resolver(
        r#"<!DOCTYPE r [<!ENTITY % x SYSTEM "http://example.com/x.ent">%x;]><r/>"#,
        options(),
        &mut FileEntityResolver::new(std::env::temp_dir()),
    )
    .expect_err("only files are read");
    assert!(error.to_string().contains("`%x;`"), "{error}");
}

#[test]
fn a_parameter_entity_in_an_entity_value_is_included_in_literal() -> Result<(), XdmError> {
    // The example of XML 1.0 §4.5, whose replacement text the specification spells out.
    assert_eq!(
        entity_in(
            r#"<!ENTITY % pub "&#xc9;ditions Gallimard" >
               <!ENTITY rights "All rights reserved" >
               <!ENTITY e "La Peste: Albert Camus,
&#xA9; 1947 %pub;. &rights;" >"#
        )?,
        "La Peste: Albert Camus,\n\u{a9} 1947 \u{c9}ditions Gallimard. All rights reserved"
    );
    // §4.4.5: a quotation mark in the included text does not end the literal, and its spaces are
    // the only ones there are.
    assert_eq!(
        entity_in(r#"<!ENTITY % YN '"Yes"' ><!ENTITY e "He said %YN;" >"#)?,
        "He said \"Yes\""
    );
    Ok(())
}

#[test]
fn a_parameter_entity_inside_a_declaration_is_included_as_pe() -> Result<(), XdmError> {
    let expected = [
        ("a".to_owned(), "1".to_owned()),
        ("b".to_owned(), "50%x;".to_owned()),
    ];
    // §4.4.8: the replacement text is enlarged by a space on either side, so `CDATA` and `'1'`
    // are separate tokens although nothing separates the references. In an attribute default `%`
    // has no significance (§4.4.1).
    assert_eq!(
        attributes_in(
            r#"<!ENTITY % name "r"><!ENTITY % type "CDATA"><!ENTITY % x "no">
               <!ENTITY % b "b %type; '50&#37;x;'"><!ENTITY % one "'1'">
               <!ATTLIST %name; a %type;%one; %b;>"#
        )?,
        expected
    );
    // A content model given by a parameter entity makes the white space between the children
    // element content white space.
    let mut files = Files::new(&[(
        "r.dtd",
        "<!ENTITY % blocks 'p|q'><!ENTITY % text '#PCDATA|p'>\
         <!ELEMENT r (%blocks;)*><!ELEMENT q (%text;)*><!ELEMENT p EMPTY>",
    )]);
    let tree = Tree::parse_str_with_resolver(
        r#"<!DOCTYPE r SYSTEM "r.dtd"><r> <q> <p/></q> </r>"#,
        options(),
        &mut files,
    )?;
    let r = tree.document_element().expect("a document element");
    assert_eq!(r.children().len(), 1);
    assert_eq!(r.children()[0].children().len(), 2);
    Ok(())
}

#[test]
fn a_parameter_entity_decides_a_conditional_section() -> Result<(), XdmError> {
    // The example of XML 1.0 §3.4.
    let dtd = "<!ENTITY % draft 'INCLUDE' ><!ENTITY % final 'IGNORE' >\
               <![%draft;[<!ATTLIST r book CDATA 'draft'>]]>\
               <![%final;[<!ATTLIST r book CDATA 'final'>]]>\
               <!ATTLIST r book CDATA 'neither'>";
    let book = |value: &str| [("book".to_owned(), value.to_owned())];
    assert_eq!(attributes_in(dtd)?, book("draft"));
    let mut files = Files::new(&[("r.dtd", dtd)]);
    let tree = Tree::parse_str_with_resolver(
        r#"<!DOCTYPE r SYSTEM "r.dtd" [<!ENTITY % draft 'IGNORE'><!ENTITY % final 'INCLUDE'>]><r/>"#,
        options(),
        &mut files,
    )?;
    let root = tree.document_element().expect("a document element");
    assert_eq!(root.attributes()[0].string_value(), "final");
    Ok(())
}

#[test]
fn a_declaration_that_needs_an_unread_entity_is_not_guessed() -> Result<(), XdmError> {
    assert_eq!(
        attributes_in("<!ATTLIST r a CDATA '1' %gone; b CDATA '2'><!ATTLIST r c CDATA '3'>")?,
        [("c".to_owned(), "3".to_owned())]
    );
    Ok(())
}

#[test]
fn system_identifiers_are_relative_to_the_entity_they_are_declared_in() -> Result<(), XdmError> {
    let mut files = Files::new(&[
        (
            "http://h/dtd/r.dtd",
            "<!NOTATION n SYSTEM 'n.exe'><!ENTITY pic SYSTEM 'pic.gif' NDATA n>\
             <!ENTITY body SYSTEM 'body/b.xml'>",
        ),
        ("http://h/dtd/body/b.xml", "<b/>"),
    ]);
    let tree = Tree::parse_str_with_resolver(
        r#"<!DOCTYPE r SYSTEM "../dtd/r.dtd" [
             <!ENTITY own SYSTEM "pic.gif" NDATA n>]><r>&body;</r>"#,
        options().document_uri("http://h/doc/r.xml"),
        &mut files,
    )?;
    let uri = |name: &str| tree.unparsed_entity(name).and_then(|e| e.uri.clone());
    assert_eq!(uri("pic").as_deref(), Some("http://h/dtd/pic.gif"));
    assert_eq!(uri("own").as_deref(), Some("http://h/doc/pic.gif"));
    assert_eq!(
        tree.notation("n").and_then(|n| n.uri.clone()).as_deref(),
        Some("http://h/dtd/n.exe")
    );
    let b = tree
        .document_element()
        .and_then(|r| r.children().first().cloned())
        .expect("the content of the external entity");
    assert_eq!(b.base_uri().as_deref(), Some("http://h/dtd/body/b.xml"));
    Ok(())
}

#[test]
fn the_first_declaration_binds_whatever_kind_it_is() -> Result<(), XdmError> {
    let tree = Tree::parse_str(
        r#"<!DOCTYPE r [<!NOTATION n SYSTEM "n"><!ENTITY e "text">
             <!ENTITY e SYSTEM "e.gif" NDATA n>]><r>&e;</r>"#,
    )?;
    assert_eq!(text_of(&tree), "text");
    assert!(tree.unparsed_entity("e").is_none());
    Ok(())
}

/// The message of the error `subset`, as an external subset, is refused with, on a thread with
/// the 2 MiB stack a spawned thread has by default.
fn refusal(subset: String) -> String {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            entity_in(&subset)
                .expect_err("the subset must be refused")
                .to_string()
        })
        .expect("a thread can be spawned")
        .join()
        .expect("the parser returns an error rather than overflowing the stack")
}

#[test]
fn recursion_and_amplification_through_parameter_entities_are_bounded() {
    // WFC: No Recursion, between declarations, in a declaration and in a literal.
    for subset in [
        "<!ENTITY % a '&#37;b;'><!ENTITY % b '&#37;a;'>%a;",
        "<!ENTITY % a '&#37;a;'><!ATTLIST r %a;>",
        "<!ENTITY % a '&#37;a;'><!ENTITY e '%a;'>",
    ] {
        let message = refusal(subset.to_owned());
        assert!(message.contains("refers to itself"), "{message}");
    }
    // A chain of entities, each of which only names the next.
    let mut chain: String = (0..10_000)
        .map(|i| format!("<!ENTITY % p{i} '&#37;p{};'>", i + 1))
        .collect();
    chain.push_str("<!ENTITY % p10000 ''>%p0;");
    assert!(refusal(chain).contains("nesting depth of 16"));
    // A billion laughs, for each of the three places a reference is recognized in.
    let mut laughs = String::from("<!ENTITY % l0 'lololololololololol'>");
    for level in 1..10 {
        let text = format!("&#37;l{};", level - 1).repeat(10);
        laughs.push_str(&format!("<!ENTITY % l{level} '{text}'>"));
    }
    for reference in ["%l9;", "<!ELEMENT r (%l9;)>", "<!ENTITY e '%l9;'>"] {
        let message = refusal(format!("{laughs}{reference}"));
        assert!(message.contains("would exceed the maximum"), "{message}");
    }
    // The budget is the document's: what the subset spends is not there for the content.
    let wide = format!(
        "<!ENTITY % w '{}'><!ENTITY big '{}'>{}<!ENTITY e '&big;&big;&big;'>",
        " ".repeat(1 << 20),
        "x".repeat(1 << 20),
        "%w;".repeat(9)
    );
    assert!(refusal(wide).contains("10485760 bytes"));
}
