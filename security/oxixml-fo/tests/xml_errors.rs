//! What the XML of an XSL-FO document may not be, and where an error is reported.

use oxixml_fo::{FoDocument, FoError};

const FO: &str = r#"xmlns:fo="http://www.w3.org/1999/XSL/Format""#;

/// A document with `prolog` before its root element and `block` in a block.
fn document(prolog: &str, block: &str) -> String {
    format!(
        r#"{prolog}<fo:root {FO}><fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body"><fo:block>{block}</fo:block></fo:flow></fo:page-sequence></fo:root>"#
    )
}

/// The offset and the message of the XML error of `text`.
fn xml_error(text: &str) -> Result<(usize, String), String> {
    match FoDocument::parse(text) {
        Err(FoError::Xml { message, position }) => Ok((position.offset, message)),
        other => Err(format!("{text}: {other:?}")),
    }
}

/// Namespaces in XML 1.0 §6 and XML 1.0 §4.3.2: replacement text is content like that of the
/// document, with the same constraints.
#[test]
fn the_replacement_text_of_an_entity_is_held_to_the_constraints_of_a_document() -> Result<(), String>
{
    for (declarations, content, expected) in [
        ("", "<p:a/>", r#"unknown namespace prefix "p""#),
        (
            "",
            "<fo:inline p:a='1'/>",
            r#"unknown namespace prefix "p""#,
        ),
        (
            // Namespaces in XML 1.0 §6.3: `a:x` and `b:x` are the same attribute.
            "",
            "<fo:inline xmlns:a='urn:n' xmlns:b='urn:n' a:x='1' b:x='2'/>",
            "the attribute `b:x` is specified more than once",
        ),
        (
            // The same, inside an entity the entity refers to.
            "<!ENTITY inner \"<p:a/>\">",
            "&inner;",
            r#"unknown namespace prefix "p""#,
        ),
    ] {
        let prolog = format!("<!DOCTYPE fo:root [{declarations}<!ENTITY e \"{content}\">]>");
        let text = document(&prolog, "&e;");
        let (offset, message) = xml_error(&text)?;
        assert_eq!(Some(offset), text.find("&e;</fo:block>"), "{text}");
        assert!(message.contains(expected), "{message}");
    }
    // A prefix bound where the entity is referred to applies in it.
    let text = document(
        "<!DOCTYPE fo:root [<!ENTITY e \"<fo:inline p:a='1'>x</fo:inline>\">]>",
        "<fo:wrapper xmlns:p='urn:p'>&e;</fo:wrapper>",
    );
    FoDocument::parse(&text).map_err(|error| error.to_string())?;
    Ok(())
}

/// Each document has `¦` where its declaration is wrong.
#[test]
fn an_error_inside_a_declaration_is_reported_where_it_is() -> Result<(), String> {
    for prolog in [
        "<?xml version='1.0' encoding='¦?'?>",
        "<!DOCTYPE fo:root [\r\n<!ELEMENT a ¦wrong>]>",
        "<!DOCTYPE fo:root [<!ENTITY e 'a¦&#0;'>]>",
        // In the text of a parameter entity, which has no place in the document.
        "¦<!DOCTYPE fo:root [<!ENTITY % p '<!ELEMENT a wrong>'>%p;]>",
    ] {
        for mark in ["", "\u{feff}"] {
            let marked = document(&format!("{mark}{prolog}"), "x");
            let (offset, message) = xml_error(&marked.replace('¦', ""))?;
            assert_eq!(Some(offset), marked.find('¦'), "{marked}: {message}");
        }
    }
    Ok(())
}

#[test]
fn offsets_count_a_byte_order_mark() -> Result<(), String> {
    for mark in ["", "\u{feff}"] {
        let text = document(mark, "a<fo:inline b='1' b='2'/>");
        let (offset, message) = xml_error(&text)?;
        assert_eq!(Some(offset), text.find("<fo:inline"));
        assert_eq!(
            message,
            "not well-formed document: the attribute `b` is specified more than once"
        );

        let text = document(mark, "<fo:nonsense/>");
        let Err(FoError::UnknownFormattingObject { position, .. }) = FoDocument::parse(&text)
        else {
            return Err("fo:nonsense is no formatting object".to_owned());
        };
        assert_eq!(Some(position.offset), text.find("<fo:nonsense"));
    }
    Ok(())
}

/// The limit on expansions is reached in the declaration, at a reference whose offset is counted in
/// the text as written: with `CRLF` as two bytes and `é` as two.
#[test]
fn reaching_the_limit_on_expansions_is_reported_at_the_reference() -> Result<(), String> {
    let prolog = format!(
        "<!DOCTYPE fo:root [\r\n<!-- é -->\r\n<!ENTITY % p ''>{}]>",
        "\r\n%p;".repeat(200_000)
    );
    let text = document(&prolog, "x");
    let (offset, message) = xml_error(&text).map_err(|_| "the limit is not reached")?;
    assert!(message.contains("expan"), "{message}");
    // Whichever reference it is, the offset is that of its `%` or of what follows its `;`.
    let rest = text.get(offset..).unwrap_or_default();
    assert!(
        offset > 100 && (rest.starts_with("%p;") || rest.starts_with("\r\n%p;")),
        "{offset}"
    );
    Ok(())
}

/// XML 1.0 §2.8: "When an XML 1.0 processor encounters a document that specifies a 1.x version number
/// other than '1.0', it will process it as a 1.0 document."
#[test]
fn a_document_of_another_version_1_x_is_read_as_1_0() {
    let declared = |version: &str| document(&format!("<?xml version='{version}'?>"), "x");
    assert!(FoDocument::parse(&declared("1.5")).is_ok());
    let error = xml_error(&declared("2.0"));
    assert_eq!(error.map(|(offset, _)| offset), Ok("<?xml version='".len()));
}
