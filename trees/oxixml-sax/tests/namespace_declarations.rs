//! The limit on the namespace declarations of one start tag, and the
//! declarations a document type declaration supplies.

use oxixml_sax::{Attributes, ContentHandler, Handlers, SaxError, XMLReader};
use oxixml_xml::errors::Error;
use oxixml_xml::name::NamespaceError;

/// The namespace of each element, and each prefix mapping as `prefix=uri`.
#[derive(Default)]
struct Seen {
    elements: Vec<Option<String>>,
    mappings: Vec<String>,
}

impl ContentHandler for Seen {
    fn start_prefix_mapping(&mut self, prefix: Option<&str>, uri: &str) -> Result<(), SaxError> {
        let prefix = prefix.unwrap_or_default();
        self.mappings.push(format!("{prefix}={uri}"));
        Ok(())
    }

    fn start_element(
        &mut self,
        uri: Option<&str>,
        _local_name: &str,
        _qname: &str,
        _attributes: &Attributes,
    ) -> Result<(), SaxError> {
        self.elements.push(uri.map(str::to_owned));
        Ok(())
    }
}

fn parse(reader: &XMLReader, xml: &str) -> Result<Seen, SaxError> {
    let mut seen = Seen::default();
    reader.parse_str(xml, &mut Handlers::new().with_content(&mut seen))?;
    Ok(seen)
}

#[test]
fn the_limit_on_the_declarations_of_a_tag_can_be_raised() -> Result<(), SaxError> {
    let declarations: String = (0..300).map(|n| format!(" xmlns:p{n}='urn:{n}'")).collect();
    let xml = format!("<a{declarations}/>");
    let mut reader = XMLReader::new();
    assert_eq!(reader.max_namespace_declarations(), 256);
    let refused = parse(&reader, &xml).map(|seen| seen.mappings.len());
    assert!(
        matches!(
            &refused,
            Err(SaxError::Xml(Error::Namespace(
                NamespaceError::TooManyDeclarations(256)
            )))
        ),
        "{refused:?}"
    );
    reader.set_max_namespace_declarations(300);
    assert_eq!(parse(&reader, &xml)?.mappings.len(), 300);
    Ok(())
}

/// Namespaces in XML §3: a declaration can be "provided directly or by default".
#[test]
fn a_declaration_of_the_internal_subset_binds_its_prefix() -> Result<(), SaxError> {
    let xml = "<!DOCTYPE p:a [<!ATTLIST p:a xmlns:p CDATA #FIXED 'urn:p'>]><p:a/>";
    let mut reader = XMLReader::new();
    reader.xml_config_mut().check_well_formedness = true;
    let seen = parse(&reader, xml)?;
    assert_eq!(seen.elements, [Some("urn:p".to_owned())]);
    assert_eq!(seen.mappings, ["p=urn:p"]);
    // The mapping a tag declares itself is reported in its place, once.
    let seen = parse(
        &reader,
        &xml.replace("<p:a/>", "<p:a xmlns='' xmlns:p='urn:w'/>"),
    )?;
    assert_eq!(seen.elements, [Some("urn:w".to_owned())]);
    assert_eq!(seen.mappings, ["=", "p=urn:w"]);
    Ok(())
}
