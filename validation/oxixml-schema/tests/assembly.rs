//! Schema assembly: the component model, cross-document composition, and the
//! schema component constraints.

use std::collections::HashMap;

use oxixml_schema::components::{ContentType, Derivation, TypeKind, Variety};
use oxixml_schema::{
    ResolvedSchema, Schema, SchemaError, SchemaResolver, SchemaSet, XSD_NS, XsdVersion,
};

/// A resolver that serves schema documents from a map, so that `include`,
/// `import` and `redefine` can be exercised without touching the file system.
#[derive(Debug, Default)]
struct MemoryResolver {
    documents: HashMap<String, String>,
}

impl MemoryResolver {
    fn with(mut self, location: &str, text: &str) -> Self {
        self.documents.insert(location.to_owned(), text.to_owned());
        self
    }
}

impl SchemaResolver for MemoryResolver {
    fn resolve(
        &mut self,
        location: &str,
        _base: Option<&str>,
    ) -> Result<Option<ResolvedSchema>, SchemaError> {
        Ok(self.documents.get(location).map(|text| ResolvedSchema {
            uri: location.to_owned(),
            text: text.clone(),
        }))
    }
}

fn compile(text: &str) -> Result<Schema, SchemaError> {
    let mut set = SchemaSet::new();
    set.add_document(None, text)?;
    set.compile()
}

fn compile_with(resolver: MemoryResolver, text: &str) -> Result<Schema, SchemaError> {
    let mut set = SchemaSet::new().with_resolver(Box::new(resolver));
    set.add_document(None, text)?;
    set.compile()
}

#[test]
fn an_empty_set_yields_the_builtin_hierarchy() -> Result<(), SchemaError> {
    let schema = SchemaSet::new().compile()?;
    for name in ["string", "decimal", "byte", "NCName", "IDREFS", "anyType"] {
        assert!(
            schema.find_type(Some(XSD_NS), name).is_some(),
            "the built-in `{name}` is missing"
        );
    }
    assert!(schema.find_type(Some(XSD_NS), "dateTimeStamp").is_none());
    let one_one = SchemaSet::new().with_version(XsdVersion::V1_1).compile()?;
    assert!(one_one.find_type(Some(XSD_NS), "dateTimeStamp").is_some());
    Ok(())
}

#[test]
fn the_component_model_records_what_the_document_said() -> Result<(), SchemaError> {
    let schema = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"
                      targetNamespace="urn:x" xmlns="urn:x"
                      elementFormDefault="qualified">
             <xs:complexType name="Base">
               <xs:sequence>
                 <xs:element name="a" type="xs:string"/>
               </xs:sequence>
               <xs:attribute name="id" type="xs:ID"/>
             </xs:complexType>
             <xs:complexType name="Derived">
               <xs:complexContent>
                 <xs:extension base="Base">
                   <xs:sequence><xs:element name="b" type="xs:int"/></xs:sequence>
                 </xs:extension>
               </xs:complexContent>
             </xs:complexType>
             <xs:element name="root" type="Derived" nillable="true"/>
           </xs:schema>"#,
    )?;

    let base = schema.find_type(Some("urn:x"), "Base").expect("Base");
    let derived = schema.find_type(Some("urn:x"), "Derived").expect("Derived");
    assert!(schema.is_derived_from(derived, base));
    assert_eq!(
        schema.type_definition(derived).derivation,
        Derivation::Extension
    );
    let complex = schema.complex_type(derived).expect("a complex type");
    assert!(matches!(complex.content, ContentType::ElementOnly(_)));
    // The extension inherits the base's attribute use.
    assert_eq!(complex.attribute_uses.len(), 1);

    let root = schema.find_element(Some("urn:x"), "root").expect("root");
    assert!(schema.element_declaration(root).nillable);
    Ok(())
}

#[test]
fn simple_type_varieties_and_facets() -> Result<(), SchemaError> {
    let schema = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:simpleType name="Digit">
               <xs:restriction base="xs:int">
                 <xs:minInclusive value="0"/>
                 <xs:maxInclusive value="9"/>
               </xs:restriction>
             </xs:simpleType>
             <xs:simpleType name="Digits"><xs:list itemType="Digit"/></xs:simpleType>
             <xs:simpleType name="Either">
               <xs:union memberTypes="Digit xs:string"/>
             </xs:simpleType>
           </xs:schema>"#,
    )?;
    let digit = schema.find_type(None, "Digit").expect("Digit");
    let digits = schema.find_type(None, "Digits").expect("Digits");
    let either = schema.find_type(None, "Either").expect("Either");
    assert!(matches!(
        schema.simple_type(digit).map(|info| &info.variety),
        Some(Variety::Atomic(_))
    ));
    assert_eq!(schema.list_item_type(digits), Some(digit));
    match schema.simple_type(either).map(|info| &info.variety) {
        Some(Variety::Union(members)) => assert_eq!(members.len(), 2),
        other => panic!("expected a union, got {other:?}"),
    }
    // The bounds are merged onto the inherited ones.
    let facets = &schema.simple_type(digit).expect("Digit").facets;
    assert!(facets.min_inclusive.is_some() && facets.max_inclusive.is_some());
    Ok(())
}

#[test]
fn include_composes_one_namespace() -> Result<(), SchemaError> {
    let resolver = MemoryResolver::default().with(
        "part.xsd",
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:x">
             <xs:simpleType name="Code">
               <xs:restriction base="xs:string"><xs:length value="3"/></xs:restriction>
             </xs:simpleType>
           </xs:schema>"#,
    );
    let schema = compile_with(
        resolver,
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"
                      targetNamespace="urn:x" xmlns="urn:x">
             <xs:include schemaLocation="part.xsd"/>
             <xs:element name="code" type="Code"/>
           </xs:schema>"#,
    )?;
    assert!(schema.find_type(Some("urn:x"), "Code").is_some());
    assert!(
        schema
            .validate_str(r#"<code xmlns="urn:x">abc</code>"#)
            .valid
    );
    assert!(
        !schema
            .validate_str(r#"<code xmlns="urn:x">abcd</code>"#)
            .valid
    );
    Ok(())
}

#[test]
fn a_chameleon_include_adopts_the_including_namespace() -> Result<(), SchemaError> {
    let resolver = MemoryResolver::default().with(
        "free.xsd",
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:simpleType name="Code">
               <xs:restriction base="xs:string"><xs:length value="2"/></xs:restriction>
             </xs:simpleType>
           </xs:schema>"#,
    );
    let schema = compile_with(
        resolver,
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"
                      targetNamespace="urn:y" xmlns="urn:y">
             <xs:include schemaLocation="free.xsd"/>
             <xs:element name="code" type="Code"/>
           </xs:schema>"#,
    )?;
    assert!(schema.find_type(Some("urn:y"), "Code").is_some());
    assert!(
        schema
            .validate_str(r#"<code xmlns="urn:y">ab</code>"#)
            .valid
    );
    Ok(())
}

#[test]
fn import_crosses_namespaces() -> Result<(), SchemaError> {
    let resolver = MemoryResolver::default().with(
        "other.xsd",
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:other">
             <xs:element name="note" type="xs:string"/>
           </xs:schema>"#,
    );
    let schema = compile_with(
        resolver,
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"
                      xmlns:o="urn:other" targetNamespace="urn:x" xmlns="urn:x">
             <xs:import namespace="urn:other" schemaLocation="other.xsd"/>
             <xs:element name="root">
               <xs:complexType><xs:sequence><xs:element ref="o:note"/></xs:sequence></xs:complexType>
             </xs:element>
           </xs:schema>"#,
    )?;
    assert!(
        schema
            .validate_str(r#"<root xmlns="urn:x" xmlns:o="urn:other"><o:note>hi</o:note></root>"#)
            .valid
    );
    Ok(())
}

#[test]
fn redefine_rewrites_a_type_in_terms_of_itself() -> Result<(), SchemaError> {
    let resolver = MemoryResolver::default().with(
        "base.xsd",
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:x">
             <xs:simpleType name="Code">
               <xs:restriction base="xs:string"><xs:maxLength value="8"/></xs:restriction>
             </xs:simpleType>
           </xs:schema>"#,
    );
    let schema = compile_with(
        resolver,
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"
                      targetNamespace="urn:x" xmlns="urn:x">
             <xs:redefine schemaLocation="base.xsd">
               <xs:simpleType name="Code">
                 <xs:restriction base="Code"><xs:maxLength value="3"/></xs:restriction>
               </xs:simpleType>
             </xs:redefine>
             <xs:element name="code" type="Code"/>
           </xs:schema>"#,
    )?;
    assert!(
        schema
            .validate_str(r#"<code xmlns="urn:x">abc</code>"#)
            .valid
    );
    assert!(
        !schema
            .validate_str(r#"<code xmlns="urn:x">abcd</code>"#)
            .valid
    );
    Ok(())
}

#[test]
fn unique_particle_attribution_is_enforced() {
    let error = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:element name="root">
               <xs:complexType>
                 <xs:sequence>
                   <xs:choice>
                     <xs:element name="a" type="xs:string"/>
                     <xs:element name="a" type="xs:string"/>
                   </xs:choice>
                 </xs:sequence>
               </xs:complexType>
             </xs:element>
           </xs:schema>"#,
    )
    .expect_err("an ambiguous content model");
    assert_eq!(error.code(), "cos-nonambig");
}

#[test]
fn repeating_one_particle_is_not_ambiguous() -> Result<(), SchemaError> {
    // `maxOccurs` unrolls into several automaton positions, but they all belong
    // to the same particle, so attribution stays unique.
    compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:element name="root">
               <xs:complexType>
                 <xs:choice minOccurs="0" maxOccurs="unbounded">
                   <xs:element name="a" minOccurs="3" maxOccurs="5" type="xs:string"/>
                   <xs:element name="b" minOccurs="3" maxOccurs="5" type="xs:string"/>
                 </xs:choice>
               </xs:complexType>
             </xs:element>
           </xs:schema>"#,
    )?;
    Ok(())
}

#[test]
fn element_declarations_must_be_consistent() {
    let error = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:element name="root">
               <xs:complexType>
                 <xs:sequence>
                   <xs:element name="a" type="xs:string"/>
                   <xs:element name="b" minOccurs="0">
                     <xs:complexType>
                       <xs:sequence><xs:element name="c" type="xs:int"/></xs:sequence>
                     </xs:complexType>
                   </xs:element>
                   <xs:element name="a" type="xs:int"/>
                 </xs:sequence>
               </xs:complexType>
             </xs:element>
           </xs:schema>"#,
    )
    .expect_err("two `a` declarations with different types");
    assert_eq!(error.code(), "cos-element-consistent");
}

#[test]
fn a_recursive_type_is_not_a_cycle() -> Result<(), SchemaError> {
    // An element declaration may name the type it is nested in.
    let schema = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:element name="node" type="Node"/>
             <xs:complexType name="Node">
               <xs:sequence>
                 <xs:element name="child" type="Node" minOccurs="0" maxOccurs="unbounded"/>
               </xs:sequence>
             </xs:complexType>
           </xs:schema>"#,
    )?;
    assert!(
        schema
            .validate_str("<node><child><child/></child></node>")
            .valid
    );
    Ok(())
}

#[test]
fn a_circular_type_definition_is_rejected() {
    let error = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:simpleType name="A"><xs:restriction base="B"/></xs:simpleType>
             <xs:simpleType name="B"><xs:restriction base="A"/></xs:simpleType>
           </xs:schema>"#,
    )
    .expect_err("a cycle");
    assert_eq!(error.code(), "src-type-cycle");
}

#[test]
fn representation_constraints_are_checked() {
    for (text, code) in [
        (
            r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                 <xs:element name="a" bogus="1"/>
               </xs:schema>"#,
            "src-element",
        ),
        (
            r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                 <xs:element minOccurs="0" name="a"/>
               </xs:schema>"#,
            "src-element",
        ),
        (
            r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                 <xs:simpleType name="s"><xs:restriction base="xs:string"/></xs:simpleType>
                 <xs:simpleType name="s"><xs:restriction base="xs:string"/></xs:simpleType>
               </xs:schema>"#,
            "sch-props-correct.2",
        ),
        (
            r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                 <xs:element name="a" type="xs:nosuchtype"/>
               </xs:schema>"#,
            "src-resolve",
        ),
    ] {
        let error = compile(text).expect_err("an invalid schema document");
        assert_eq!(error.code(), code, "for {text}");
    }
}

#[test]
fn a_restriction_must_narrow_its_base() {
    let error = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:complexType name="Base">
               <xs:sequence><xs:element name="a" type="xs:string"/></xs:sequence>
             </xs:complexType>
             <xs:complexType name="Bad">
               <xs:complexContent>
                 <xs:restriction base="Base">
                   <xs:sequence><xs:element name="z" type="xs:string"/></xs:sequence>
                 </xs:restriction>
               </xs:complexContent>
             </xs:complexType>
           </xs:schema>"#,
    )
    .expect_err("`z` does not restrict `a`");
    assert!(
        error.code().starts_with("rcase-"),
        "unexpected code {}",
        error.code()
    );
}

#[test]
fn final_blocks_derivation() {
    let error = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:simpleType name="Closed" final="restriction">
               <xs:restriction base="xs:string"/>
             </xs:simpleType>
             <xs:simpleType name="Open">
               <xs:restriction base="Closed"><xs:length value="2"/></xs:restriction>
             </xs:simpleType>
           </xs:schema>"#,
    )
    .expect_err("`final=\"restriction\"`");
    assert_eq!(error.code(), "st-props-correct.3");
}

#[test]
fn the_xml_namespace_attributes_are_available() -> Result<(), SchemaError> {
    let schema = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"
                      xmlns:xml="http://www.w3.org/XML/1998/namespace">
             <xs:element name="a">
               <xs:complexType><xs:attribute ref="xml:lang"/></xs:complexType>
             </xs:element>
           </xs:schema>"#,
    )?;
    assert!(schema.validate_str(r#"<a xml:lang="en"/>"#).valid);
    Ok(())
}

#[test]
fn anonymous_types_are_reachable_through_their_declarations() -> Result<(), SchemaError> {
    let schema = compile(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:element name="a">
               <xs:simpleType><xs:restriction base="xs:string"/></xs:simpleType>
             </xs:element>
           </xs:schema>"#,
    )?;
    let element = schema.find_element(None, "a").expect("a");
    let type_id = schema.element_declaration(element).type_id;
    assert!(schema.type_definition(type_id).name.is_none());
    assert!(matches!(
        schema.type_definition(type_id).kind,
        TypeKind::Simple(_)
    ));
    Ok(())
}

#[test]
fn a_fixed_facet_may_not_be_overridden_by_a_restriction() {
    // XSD Part 2 §4.1.3 / Part 1 §3.16.6.4 (*Simple Type Restriction (Facets)*): a facet the
    // base type marked `fixed="true"` may be restated, but never given a different value.
    for (facet, base_value, new_value) in [
        ("maxLength", "5", "3"),
        ("minLength", "2", "4"),
        ("length", "5", "3"),
    ] {
        let text = format!(
            r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                 <xs:simpleType name="b">
                   <xs:restriction base="xs:string">
                     <xs:{facet} value="{base_value}" fixed="true"/>
                   </xs:restriction>
                 </xs:simpleType>
                 <xs:simpleType name="d">
                   <xs:restriction base="b">
                     <xs:{facet} value="{new_value}"/>
                   </xs:restriction>
                 </xs:simpleType>
               </xs:schema>"#
        );
        let error = compile(&text)
            .err()
            .unwrap_or_else(|| panic!("overriding a fixed `{facet}` must be rejected"));
        assert_eq!(error.code(), format!("{facet}-valid-restriction"));
    }
}

#[test]
fn a_fixed_bound_facet_may_not_be_overridden_by_a_restriction() {
    let text = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                    <xs:simpleType name="b">
                      <xs:restriction base="xs:int">
                        <xs:minInclusive value="1" fixed="true"/>
                      </xs:restriction>
                    </xs:simpleType>
                    <xs:simpleType name="d">
                      <xs:restriction base="b">
                        <xs:minInclusive value="2"/>
                      </xs:restriction>
                    </xs:simpleType>
                  </xs:schema>"#;
    let error = compile(text).expect_err("overriding a fixed `minInclusive` must be rejected");
    assert_eq!(error.code(), "minInclusive-valid-restriction");
}

#[test]
fn a_fixed_facet_may_be_restated_with_an_equal_value() {
    // Equality is in the *value* space: `01` and `1` are the same `xs:int`.
    let text = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                    <xs:simpleType name="b">
                      <xs:restriction base="xs:int">
                        <xs:minInclusive value="1" fixed="true"/>
                      </xs:restriction>
                    </xs:simpleType>
                    <xs:simpleType name="d">
                      <xs:restriction base="b">
                        <xs:minInclusive value="01"/>
                      </xs:restriction>
                    </xs:simpleType>
                  </xs:schema>"#;
    assert!(compile(text).is_ok(), "restating the same value is legal");
}

#[test]
fn an_unfixed_facet_may_still_be_narrowed() {
    let text = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                    <xs:simpleType name="b">
                      <xs:restriction base="xs:string">
                        <xs:maxLength value="5"/>
                      </xs:restriction>
                    </xs:simpleType>
                    <xs:simpleType name="d">
                      <xs:restriction base="b">
                        <xs:maxLength value="3"/>
                      </xs:restriction>
                    </xs:simpleType>
                  </xs:schema>"#;
    assert!(compile(text).is_ok());
}

#[test]
fn a_fixed_facet_stays_fixed_through_an_intervening_restriction() {
    let text = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                    <xs:simpleType name="b">
                      <xs:restriction base="xs:string">
                        <xs:maxLength value="5" fixed="true"/>
                      </xs:restriction>
                    </xs:simpleType>
                    <xs:simpleType name="mid">
                      <xs:restriction base="b">
                        <xs:minLength value="1"/>
                      </xs:restriction>
                    </xs:simpleType>
                    <xs:simpleType name="d">
                      <xs:restriction base="mid">
                        <xs:maxLength value="3"/>
                      </xs:restriction>
                    </xs:simpleType>
                  </xs:schema>"#;
    let error = compile(text).expect_err("the `fixed` flag is inherited down the chain");
    assert_eq!(error.code(), "maxLength-valid-restriction");
}

/// A `<xs:group ref="…"/>` gives the group's own particles no wrapping of
/// their own beyond the reference itself, so a base `sequence` that merely
/// factors part of itself out into a named group can still be restricted
/// particle-for-particle, as if it had been written out in full
/// (`Group_w3c/groupB003v`).
#[test]
fn a_group_reference_does_not_block_restricting_the_particles_it_stands_for() {
    let text = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                    <xs:complexType name="base">
                      <xs:sequence>
                        <xs:group ref="required"/>
                        <xs:group ref="optional" minOccurs="0"/>
                      </xs:sequence>
                    </xs:complexType>
                    <xs:complexType name="derived">
                      <xs:complexContent>
                        <xs:restriction base="base">
                          <xs:sequence>
                            <xs:group ref="required"/>
                          </xs:sequence>
                        </xs:restriction>
                      </xs:complexContent>
                    </xs:complexType>
                    <xs:group name="required">
                      <xs:sequence>
                        <xs:element name="r1"/>
                        <xs:element name="r2"/>
                      </xs:sequence>
                    </xs:group>
                    <xs:group name="optional">
                      <xs:sequence>
                        <xs:element name="o1"/>
                        <xs:element name="o2"/>
                      </xs:sequence>
                    </xs:group>
                  </xs:schema>"#;
    assert!(compile(text).is_ok());
}

/// §3.9.6 *Occurrence Range OK*: a particle restricted to occur exactly zero
/// times is always a valid restriction of any occurrence range, however
/// narrow — the standard way to prohibit a particle the base requires
/// outright (`ModelGroups_w3c/mgH014`).
#[test]
fn a_zero_occurs_particle_prohibits_a_base_particle_outright() {
    let text = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                    <xs:complexType name="base">
                      <xs:choice>
                        <xs:element name="e1"/>
                        <xs:element name="e2"/>
                      </xs:choice>
                    </xs:complexType>
                    <xs:complexType name="derived">
                      <xs:complexContent>
                        <xs:restriction base="base">
                          <xs:choice>
                            <xs:element name="e1" minOccurs="0" maxOccurs="0"/>
                            <xs:element name="e2"/>
                          </xs:choice>
                        </xs:restriction>
                      </xs:complexContent>
                    </xs:complexType>
                  </xs:schema>"#;
    assert!(compile(text).is_ok());
}

/// `RecurseAsIfGroup` (an element particle restricting a group particle) was
/// ambiguous enough in the XSD 1.0 Recommendation that the W3C test suite
/// documents specific cases by name as "invalid restriction[s] which
/// become valid in XSD 1.1" (`Particles_w3c/particlesHa161`,
/// `Additional_w3c/addB118`) — 1.1 clarified the wording in a way this
/// implementation follows only under `XsdVersion::V1_1`, keeping the older,
/// stricter reading under `V1_0` so as not to regress a 1.0 conformance
/// case that already passed under it.
#[test]
fn recurse_as_if_group_is_stricter_under_xsd_1_0_than_1_1() {
    let text = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
                    <xs:complexType name="base">
                      <xs:sequence>
                        <xs:choice minOccurs="0">
                          <xs:element name="a" type="xs:string"/>
                          <xs:element name="b" type="xs:string"/>
                        </xs:choice>
                      </xs:sequence>
                    </xs:complexType>
                    <xs:complexType name="derived">
                      <xs:complexContent>
                        <xs:restriction base="base">
                          <xs:sequence>
                            <xs:element name="a" type="xs:string" minOccurs="0"/>
                          </xs:sequence>
                        </xs:restriction>
                      </xs:complexContent>
                    </xs:complexType>
                  </xs:schema>"#;
    let mut under_1_0 = SchemaSet::new().with_version(XsdVersion::V1_0);
    under_1_0
        .add_document(None, text)
        .expect("well-formed schema document");
    assert!(
        under_1_0.compile().is_err(),
        "XSD 1.0's un-clarified RecurseAsIfGroup must still reject this restriction"
    );

    let mut under_1_1 = SchemaSet::new().with_version(XsdVersion::V1_1);
    under_1_1
        .add_document(None, text)
        .expect("well-formed schema document");
    assert!(
        under_1_1.compile().is_ok(),
        "XSD 1.1's clarified RecurseAsIfGroup accepts the very same schema"
    );
}

/// A two-level restriction chain from `xs:integer`: `based` carries
/// `base_facet`, `derived` restricts `based` with `derived_facet`. Each level
/// carries exactly one facet, so no `xs:restriction` co-occurrence rule
/// (`maxInclusive`+`maxExclusive`, `minInclusive`+`minExclusive`) is at
/// stake — only the `…-valid-restriction` bound-vs-bound comparison.
fn facet_restriction_chain(base_facet: &str, derived_facet: &str) -> String {
    format!(
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
             <xs:simpleType name="based">
               <xs:restriction base="xs:integer">
                 {base_facet}
               </xs:restriction>
             </xs:simpleType>
             <xs:simpleType name="derived">
               <xs:restriction base="based">
                 {derived_facet}
               </xs:restriction>
             </xs:simpleType>
           </xs:schema>"#
    )
}

/// A restriction facet equal to the base's own same-kind exclusive bound is
/// not a widening — `{v : v < x}` restricted to itself is still
/// `{v : v < x}` — but the ordinary instance check (which enforces the
/// *strict* inequality an instance value must satisfy) wrongly rejects a new
/// facet **declaration** that merely restates the base's own `maxExclusive`
/// or `minExclusive` (`dateTimeStamp/d3_4_28v09`); a `minInclusive`/
/// `maxInclusive` restatement needs no such relaxation, since the ordinary
/// `<=`/`>=` instance check already accepts equality.
#[test]
fn a_bound_facet_equal_to_the_bases_own_same_kind_bound_is_accepted() {
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:minInclusive value="0"/>"#,
            r#"<xs:minInclusive value="0"/>"#
        ))
        .is_ok()
    );
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:maxInclusive value="100"/>"#,
            r#"<xs:maxInclusive value="100"/>"#
        ))
        .is_ok()
    );
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:minExclusive value="-1"/>"#,
            r#"<xs:minExclusive value="-1"/>"#
        ))
        .is_ok()
    );
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:maxExclusive value="101"/>"#,
            r#"<xs:maxExclusive value="101"/>"#
        ))
        .is_ok()
    );
}

/// The relaxation above must not turn the bound-vs-bound check into a no-op:
/// a same-kind bound that actually *widens* past the base's own bound is
/// still rejected, and so is a cross-kind restatement (a new `minInclusive`
/// equal to the base's own `minExclusive`, say) that would admit the
/// excluded boundary value.
#[test]
fn a_bound_facet_that_actually_widens_the_base_is_still_rejected() {
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:maxExclusive value="101"/>"#,
            r#"<xs:maxExclusive value="102"/>"#
        ))
        .is_err()
    );
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:minExclusive value="-1"/>"#,
            r#"<xs:minExclusive value="-2"/>"#
        ))
        .is_err()
    );
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:minExclusive value="-1"/>"#,
            r#"<xs:minInclusive value="-1"/>"#
        ))
        .is_err()
    );
    assert!(
        compile(&facet_restriction_chain(
            r#"<xs:maxExclusive value="101"/>"#,
            r#"<xs:maxInclusive value="101"/>"#
        ))
        .is_err()
    );
}
