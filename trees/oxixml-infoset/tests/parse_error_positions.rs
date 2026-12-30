//! An error parsing a document says where in the document it was found.

use oxixml_infoset::{
    ExternalEntity, ExternalEntityError, ExternalEntityResolver, ParseOptions, SourcePosition, Tree,
};

fn position_of(xml: &str) -> Option<(u32, u32)> {
    let error = Tree::parse_str(xml).expect_err("the document is not namespace-well-formed");
    error
        .position()
        .map(|SourcePosition { line, column }| (line, column))
}

#[test]
fn an_error_is_placed_at_the_markup_that_violates_the_rule() {
    // XML 1.0 §3 [WFC: Element Type Match]: the end tag is the one that does not match.
    assert_eq!(position_of("<a>\n  <b></c>\n</a>"), Some((2, 6)));
    // §2.1: markup that never ends is reported where it begins.
    assert_eq!(position_of("<a>\n <b"), Some((2, 2)));
    assert_eq!(position_of("<a>\r\n<!-- x"), Some((2, 1)));
    // §4.1 [WFC: Entity Declared]: the reference.
    assert_eq!(position_of("<a>\n  xy&nope;</a>"), Some((2, 5)));
    // Namespaces in XML §5 [NSC: Prefix Declared]: the tag that uses the prefix.
    assert_eq!(position_of("<a>\n\n <p:b/></a>"), Some((3, 2)));
}

#[test]
fn columns_count_characters_after_the_byte_order_mark() {
    assert_eq!(position_of("\u{feff}<é>ü&nope;</é>"), Some((1, 5)));
}

#[test]
fn a_document_without_an_element_ends_where_it_ends() {
    assert_eq!(position_of("<!-- only -->\n"), Some((2, 1)));
    assert_eq!(position_of(""), Some((1, 1)));
}

/// An offset into replacement text is no place in the document, so the reference stands for it.
#[test]
fn an_error_in_an_entity_is_placed_at_the_reference() {
    #[derive(Debug)]
    struct Broken;
    impl ExternalEntityResolver for Broken {
        fn resolve(
            &mut self,
            _entity: &ExternalEntity<'_>,
        ) -> Result<Option<String>, ExternalEntityError> {
            Ok(Some("\n\n\n<x></y>".to_owned()))
        }
    }
    let xml = "<!DOCTYPE a [<!ENTITY e SYSTEM 'e.xml'>]>\n<a>&e;</a>";
    let error = Tree::parse_str_with_resolver(xml, ParseOptions::default(), &mut Broken)
        .expect_err("the entity is not well-formed");
    assert_eq!(
        error.position(),
        Some(SourcePosition { line: 2, column: 4 })
    );
}

#[test]
fn an_error_that_is_not_about_a_document_has_no_position() {
    let error = oxixml_infoset::XdmError::new(oxixml_infoset::ErrorCode::Xpty0004, "a type");
    assert_eq!(error.position(), None);
}
