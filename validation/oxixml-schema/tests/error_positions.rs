//! Where errors are reported: the line and the column, and the document.
//!
//! In the tables, `#` marks the place an error is expected at, which is the `<`
//! of the start tag of an element or the first character of the name of an
//! attribute, and is not part of the document.

use std::collections::HashMap;

use oxixml_dom::{BuilderOptions, TextPosition, build};
use oxixml_schema::{
    ResolvedSchema, Schema, SchemaError, SchemaResolver, SchemaSet, ValidationError, XsdVersion,
};

/// `text` without its mark, and where that is.
fn marked(text: &str) -> (String, TextPosition) {
    let (before, after) = text.split_once('#').expect("a mark");
    let count = |count: usize| u64::try_from(count).expect("a short text");
    let line = before.rsplit('\n').next().unwrap_or_default();
    let position = TextPosition::new(
        count(before.matches('\n').count()),
        count(line.chars().count()),
        count(before.len()),
    );
    (format!("{before}{after}"), position)
}

fn schema(content: &str) -> String {
    format!("<xs:schema xmlns:xs='http://www.w3.org/2001/XMLSchema'>\n{content}\n</xs:schema>")
}

fn compile(version: XsdVersion, text: &str) -> Result<Schema, SchemaError> {
    let mut set = SchemaSet::new().with_version(version);
    set.add_document(Some("main.xsd"), text)?;
    set.compile()
}

#[test]
fn a_schema_error_is_located_at_the_element_that_breaks_the_rule() {
    for (code, content) in [
        // Found when the document is read.
        (
            "src-element.1",
            "#<xs:element name='a' default='x' fixed='y'/>",
        ),
        // Found when the components are built.
        (
            "src-resolve",
            "<xs:element name='é'/>\n  <xs:element name='a'>\n <xs:complexType>#<xs:attribute ref='b'/></xs:complexType></xs:element>",
        ),
        (
            "cos-applicable-facets",
            "<xs:simpleType name='t'>#<xs:restriction base='xs:int'>\n<xs:length value='1'/></xs:restriction></xs:simpleType>",
        ),
        // Found on the finished components, both global and local.
        (
            "e-props-correct.2",
            "#<xs:element name='a' type='xs:int' default='x'/>",
        ),
        (
            "e-props-correct.2",
            "<xs:element name='a'><xs:complexType><xs:sequence>\n #<xs:element name='b' type='xs:int' default='x'/></xs:sequence></xs:complexType></xs:element>",
        ),
        (
            "a-props-correct.2",
            "#<xs:attribute name='a' type='xs:int' fixed='x'/>",
        ),
        (
            "a-props-correct.2",
            "<xs:complexType name='t'>\n #<xs:attribute name='a' type='xs:int' fixed='x'/></xs:complexType>",
        ),
        (
            "e-props-correct.4",
            "#<xs:element name='a' type='xs:ID' default='x'/>",
        ),
        (
            "a-props-correct.3",
            "#<xs:attribute name='a' type='xs:ID' default='x'/>",
        ),
        (
            "ct-props-correct.5",
            "<xs:element name='a'>\n  #<xs:complexType><xs:attribute name='b' type='xs:ID'/><xs:attribute name='c' type='xs:ID'/></xs:complexType></xs:element>",
        ),
        (
            "ag-props-correct.3",
            "#<xs:attributeGroup name='t'><xs:attribute name='b' type='xs:ID'/><xs:attribute name='c' type='xs:ID'/></xs:attributeGroup>",
        ),
        (
            "enumeration-required-notation",
            "#<xs:element name='a' type='xs:NOTATION'/>",
        ),
        (
            "e-props-correct.6",
            "#<xs:element name='a' substitutionGroup='b'/>\n<xs:element name='b' substitutionGroup='a'/>",
        ),
        (
            "cos-equiv-derived-ok-rec.3",
            "<xs:element name='a' type='xs:int' final='restriction'/>\n#<xs:element name='b' type='xs:byte' substitutionGroup='a'/>",
        ),
        (
            "cos-element-consistent",
            "#<xs:complexType name='t'><xs:sequence><xs:element name='b' type='xs:int'/><xs:element name='b' type='xs:date'/></xs:sequence></xs:complexType>",
        ),
        (
            "cos-nonambig",
            "<xs:group name='g'><xs:choice><xs:element name='b'/><xs:element name='b'/></xs:choice></xs:group>\n<xs:element name='a'>\n#<xs:complexType><xs:group ref='g'/></xs:complexType></xs:element>",
        ),
        (
            "derivation-ok-restriction.2.1.1",
            "<xs:complexType name='t'><xs:attribute name='a' use='required'/></xs:complexType>\n#<xs:complexType name='u'><xs:complexContent><xs:restriction base='t'><xs:attribute name='a' use='optional'/></xs:restriction></xs:complexContent></xs:complexType>",
        ),
        (
            "c-props-correct.2",
            "<xs:element name='a'><xs:key name='k'><xs:selector xpath='.'/><xs:field xpath='@b'/></xs:key>\n  #<xs:keyref name='r' refer='k'><xs:selector xpath='.'/><xs:field xpath='@b'/><xs:field xpath='@c'/></xs:keyref></xs:element>",
        ),
        (
            "src-type-cycle",
            "<xs:simpleType name='t'><xs:union memberTypes='u'/></xs:simpleType>\n#<xs:simpleType name='u'><xs:union memberTypes='t'/></xs:simpleType>",
        ),
    ] {
        let text = schema(content);
        let (text, position) = marked(&text);
        let error = compile(XsdVersion::V1_0, &text).expect_err(content);
        assert_eq!(error.code(), code, "{content}\n{error}");
        assert_eq!(error.position(), Some(position), "{content}\n{error}");
        assert_eq!(error.document_uri(), Some("main.xsd"), "{content}");
    }
}

#[test]
fn a_schema_error_says_where_it_is() {
    let text = schema("  <xs:element name='a' type='xs:int' default='x'/>");
    let error = compile(XsdVersion::V1_0, &text).expect_err("no integer");
    let message = error.to_string();
    assert!(
        message.ends_with(" (at /xs:schema[1]/xs:element[1], line 2, column 3 of `main.xsd`)"),
        "{message}"
    );
}

#[derive(Debug, Default)]
struct Documents(HashMap<&'static str, String>);

impl SchemaResolver for Documents {
    fn resolve(
        &mut self,
        location: &str,
        _base: Option<&str>,
    ) -> Result<Option<ResolvedSchema>, SchemaError> {
        if location == "refused.xsd" {
            return Err(SchemaError::new("src-include", "refused"));
        }
        Ok(self.0.get(location).map(|text| ResolvedSchema {
            uri: location.to_owned(),
            text: text.clone(),
        }))
    }
}

/// An error is in the document that breaks the rule, whichever one led to it.
#[test]
fn a_schema_error_names_the_document_it_is_in() {
    for (code, main, part, document) in [
        // The type that is built for the sake of `a` is at fault.
        (
            "src-resolve",
            "<xs:include schemaLocation='part.xsd'/><xs:element name='a' type='t'/>",
            "<xs:simpleType name='t'>\n\n#<xs:restriction base='nope'/></xs:simpleType>",
            "part.xsd",
        ),
        (
            "src-resolve",
            "<xs:include schemaLocation='part.xsd'/>\n\n#<xs:element name='a' type='nope'/>",
            "<xs:simpleType name='t'><xs:restriction base='xs:int'/></xs:simpleType>",
            "main.xsd",
        ),
        (
            "sch-props-correct.2",
            "<xs:include schemaLocation='part.xsd'/>\n<xs:element name='a'/>",
            "\n\n#<xs:element name='a'/>",
            "part.xsd",
        ),
        (
            "src-schema",
            "<xs:include schemaLocation='part.xsd'/>",
            "<xs:element name='a'>\n#</xs:elemen>",
            "part.xsd",
        ),
        (
            "src-import.3.1",
            "\n #<xs:import namespace='urn:a' schemaLocation='part.xsd'/>",
            "<xs:element name='b'/>",
            "main.xsd",
        ),
        (
            "src-include",
            "\n #<xs:include schemaLocation='refused.xsd'/>",
            "",
            "main.xsd",
        ),
        (
            "src-redefine.1",
            "<xs:redefine schemaLocation='part.xsd'>\n#<xs:simpleType name='t'><xs:restriction base='t'/></xs:simpleType></xs:redefine>",
            "<xs:element name='b'/>",
            "main.xsd",
        ),
    ] {
        let (main, part) = (schema(main), schema(part));
        let (main, part, position) = if document == "main.xsd" {
            let (main, position) = marked(&main);
            (main, part, position)
        } else {
            let (part, position) = marked(&part);
            (main, part, position)
        };
        let mut set = SchemaSet::new()
            .with_resolver(Box::new(Documents(HashMap::from([("part.xsd", part)]))));
        let error = match set.add_document(Some("main.xsd"), &main) {
            Ok(()) => set.compile().expect_err(code),
            Err(error) => error,
        };
        assert_eq!(error.code(), code, "{main}\n{error}");
        assert_eq!(error.document_uri(), Some(document), "{main}\n{error}");
        assert_eq!(error.position(), Some(position), "{main}\n{error}");
    }
}

/// A caller that reports errors as text gets the place as well.
#[test]
fn an_instance_error_is_located_at_its_node() -> Result<(), SchemaError> {
    let schema = compile(
        XsdVersion::V1_0,
        &schema(
            "<xs:element name='a'><xs:complexType><xs:sequence>
               <xs:element name='n' type='xs:int' maxOccurs='9'/>
               <xs:element name='r' type='xs:IDREF' minOccurs='0'/>
             </xs:sequence><xs:attribute name='d' type='xs:date'/></xs:complexType>
             <xs:unique name='u'><xs:selector xpath='n'/><xs:field xpath='.'/></xs:unique></xs:element>",
        ),
    )?;
    for (code, instance) in [
        ("cvc-elt.1", "<?xml version='1.0'?>\n#<b/>"),
        ("cvc-complex-type.2.4.b", "<!-- é -->#<a/>"),
        ("cvc-complex-type.2.4.a", "\n #<a>\n<n>1</n>\n  <m/></a>"),
        ("cvc-pattern-valid", "<a>\r\n<n>1</n>\r\n#<n>x</n></a>"),
        ("cvc-datatype-valid.1.2.1", "<a\n  #d='x'><n>1</n></a>"),
        (
            "cvc-complex-type.3.2.2",
            "<a\n  d='2026-12-28' #e=''><n>1</n></a>",
        ),
        ("cvc-id.1", "<a><n>1</n>\n#<r>x</r></a>"),
        ("cvc-identity-constraint.4.1", "<a><n>1</n>\n#<n>01</n></a>"),
        ("cvc-document", "<a>\n  <n>1</n>\n#</b>"),
    ] {
        let (instance, position) = marked(instance);
        let outcome = schema.validate_str(&instance);
        let error = outcome.first_error().expect(code);
        assert_eq!(error.code(), code, "{instance}\n{error}");
        assert_eq!(error.position(), Some(position), "{instance}\n{error}");
        assert!(
            error.to_string().starts_with(&format!("{position}: ")),
            "{error}"
        );

        // A tree has positions when it was built with them.
        let options = BuilderOptions::new().with_source_positions(true);
        let Ok(document) = build::parse_str_with(&instance, &options) else {
            continue;
        };
        assert_eq!(
            schema.validate_document(&document).errors,
            outcome.errors,
            "{instance}"
        );
        let document = build::parse_str(&instance).expect("well-formed");
        let outcome = schema.validate_document(&document);
        let error = outcome.first_error().expect(code);
        assert_eq!(error.position(), None, "{instance}");
        assert!(error.to_string().starts_with(error.path()), "{error}");
    }
    let path = std::env::temp_dir().join(format!(
        "oxixml-schema-error-positions-{}.xml",
        std::process::id()
    ));
    std::fs::write(&path, "<a>\n <n>x</n></a>").expect("the file is written");
    let errors = schema.validate_file(&path).errors;
    std::fs::remove_file(&path).expect("the file is removed");
    let positions: Vec<_> = errors.iter().map(ValidationError::position).collect();
    assert_eq!(positions, [Some(TextPosition::new(1, 1, 5))]);
    Ok(())
}

/// XML 1.0 §1.2: a violation of a well-formedness constraint is a fatal error, of a schema document
/// and of an instance.
#[test]
fn what_is_not_well_formed_is_no_schema_and_not_valid() {
    let declaration = "<xs:element name='a' type='xs:string'/>";
    let valid = compile(XsdVersion::V1_0, &schema(declaration)).expect("compiles");
    for text in ["#&nope;", "a #]]> b", "#\u{1}"] {
        let (content, _) = marked(text);
        let document = schema(&format!(
            "<xs:annotation><xs:documentation>{content}</xs:documentation></xs:annotation>{declaration}"
        ));
        let error = compile(XsdVersion::V1_0, &document).expect_err(&document);
        assert!(error.to_string().contains("not well-formed"), "{error}");
        assert_eq!(error.position().map(|position| position.line), Some(1));
        assert!(
            !valid.validate_str(&format!("<a>{content}</a>")).valid,
            "{content:?}"
        );
    }
    assert!(valid.validate_str("<a>text</a>").valid);
}
