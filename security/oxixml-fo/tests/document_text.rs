//! Character data: references, CDATA sections, comments and entities
//! ([XML 1.0](https://www.w3.org/TR/xml/) §2.4 to §2.7 and §4.4).

use oxixml_fo::{FO_NAMESPACE, FoDocument, FoError, FoTree, ParseOptions, PropertyId};

fn parse(subset: &str, content: &str) -> Result<FoTree, FoError> {
    let options = ParseOptions {
        validate_content_model: false,
        ..ParseOptions::default()
    };
    let doctype = if subset.is_empty() {
        String::new()
    } else {
        format!("<!DOCTYPE fo:root [{subset}]>")
    };
    let source = format!(
        r#"{doctype}<fo:root xmlns:fo="{FO_NAMESPACE}"><fo:flow>{content}</fo:flow></fo:root>"#
    );
    FoDocument::parse_with(&source, &options)
}

/// Every text node of the document.
fn texts(subset: &str, content: &str) -> Vec<String> {
    let tree = parse(subset, content).expect("a document this crate reads");
    tree.descendants(tree.root())
        .filter_map(|id| tree.node(id).text().map(str::to_owned))
        .collect()
}

fn error(subset: &str, content: &str) -> String {
    parse(subset, content)
        .expect_err("a document with an error")
        .to_string()
}

#[test]
fn references_are_character_data() {
    assert_eq!(
        texts(
            "",
            "<fo:block>a&amp;b&#xA0;c&#8364; &lt;&gt;&quot;&apos;</fo:block>"
        ),
        ["a&b\u{a0}c\u{20ac} <>\"'"]
    );
}

#[test]
fn comments_cdata_and_instructions_do_not_divide_text() {
    assert_eq!(
        texts(
            "",
            "<fo:block>a<!-- - -->b<?pi x?>c<![CDATA[<d>&amp;]]>e</fo:block>"
        ),
        ["abc<d>&amp;e"]
    );
    // Elements do.
    assert_eq!(
        texts("", "<fo:block>a<fo:inline>b</fo:inline>c</fo:block>"),
        ["a", "b", "c"]
    );
}

#[test]
fn a_no_break_space_is_content() {
    assert_eq!(texts("", "<fo:block>&#xA0;</fo:block>"), ["\u{a0}"]);
    // `fo:flow` has no #PCDATA; only XML white space is ignored there.
    assert_eq!(texts("", " <!-- --> \n<fo:block>a</fo:block>"), ["a"]);
    assert!(error("", "&#xA0;<fo:block/>").contains("character data is not allowed in `fo:flow`"));
}

#[test]
fn internal_entities_are_replaced() {
    let subset = r#"<!ENTITY co "ACME &amp; Co"><!ENTITY both "[&co;]"><!ENTITY nbsp "&#160;">"#;
    assert_eq!(
        texts(subset, "<fo:block>x&nbsp;&both;y</fo:block>"),
        ["x\u{a0}[ACME & Co]y"]
    );
}

#[test]
fn entities_in_attributes_are_replaced() {
    let subset = r#"<!ENTITY size "20"><!ENTITY unit "pt">"#;
    let tree = parse(
        subset,
        r#"<fo:block font-size="&size;&unit;" id="a&#45;b"/>"#,
    )
    .expect("a document this crate reads");
    let block = tree.properties(tree.elements()[2]);
    assert_eq!(block.value(PropertyId::FontSize).to_string(), "20pt");
    assert_eq!(block.value(PropertyId::Id).as_str(), Some("a-b"));
}

#[test]
fn an_entity_may_contain_markup() {
    let subset = r#"<!ENTITY mark "a<fo:inline color='red'>b&amp;</fo:inline>c">"#;
    let tree = parse(subset, "<fo:block>x&mark;y</fo:block>").expect("a document this crate reads");
    let texts: Vec<_> = tree
        .descendants(tree.root())
        .filter_map(|id| tree.node(id).text())
        .collect();
    // The prefix `fo` has the binding it has at the reference.
    assert_eq!(texts, ["xa", "b&", "cy"]);
    assert_eq!(
        tree.properties(tree.elements()[3])
            .value(PropertyId::Color)
            .to_string(),
        "#ff0000"
    );
}

#[test]
fn what_an_entity_stands_for_is_never_lost_silently() {
    let external = r#"<!ENTITY e SYSTEM "file:///nonesuch">"#;
    assert!(
        error(external, "<fo:block>&e;</fo:block>").contains("external entity `e` is not read")
    );
    assert!(parse("", "<fo:block>&nonesuch;</fo:block>").is_err());
    // With an external subset the reader cannot tell whether it is declared.
    let source = format!(
        r#"<!DOCTYPE fo:root SYSTEM "fo.dtd"><fo:root xmlns:fo="{FO_NAMESPACE}"><fo:flow><fo:block>&e;</fo:block></fo:flow></fo:root>"#
    );
    let options = ParseOptions {
        validate_content_model: false,
        ..ParseOptions::default()
    };
    let error = FoDocument::parse_with(&source, &options)
        .expect_err("an unknown entity")
        .to_string();
    assert!(
        error.contains("`e` is not declared in the document"),
        "{error}"
    );
}

#[test]
fn an_external_subset_is_not_an_error() {
    let source = format!(
        r#"<!DOCTYPE fo:root SYSTEM "fo.dtd" [<!ENTITY e "E">]><fo:root xmlns:fo="{FO_NAMESPACE}"><fo:flow><fo:block>&e;</fo:block></fo:flow></fo:root>"#
    );
    let options = ParseOptions {
        validate_content_model: false,
        ..ParseOptions::default()
    };
    let tree = FoDocument::parse_with(&source, &options).expect("a document this crate reads");
    assert_eq!(tree.text_content(tree.root()), "E");
}

#[test]
fn entity_expansion_is_bounded() {
    let mut subset = String::from(r#"<!ENTITY e0 "aaaaaaaaaa">"#);
    for level in 1..12 {
        let inner = format!("&e{};", level - 1).repeat(10);
        subset.push_str(&format!(r#"<!ENTITY e{level} "{inner}">"#));
    }
    assert!(parse(&subset, "<fo:block>&e11;</fo:block>").is_err());
    assert!(parse(&subset, r#"<fo:block id="&e11;"/>"#).is_err());
    let recursive = r#"<!ENTITY a "&b;"><!ENTITY b "&a;">"#;
    assert!(parse(recursive, "<fo:block>&a;</fo:block>").is_err());
}
