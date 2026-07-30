//! Attribute assessment: `cvc-attribute`, `cvc-complex-type.3` and
//! `cvc-complex-type.4`.

use oxixml_dom::NodeId;

use crate::components::{AttributeUse, AttributeUseKind, ProcessContents, TypeId, TypeKind};
use crate::names::{XSD_NS, XSI_NS};
use crate::simple;

use super::{AttributePsvi, Validator, Validity, qualified};

/// The namespace that namespace declarations themselves live in.
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

/// The four attributes an instance may carry from the XSI namespace.
const XSI_ATTRIBUTES: &[&str] = &["type", "nil", "schemaLocation", "noNamespaceSchemaLocation"];

impl<'a> Validator<'a> {
    pub(crate) fn assess_attributes(&mut self, node: NodeId, type_id: TypeId) {
        let path = self.path(node);
        let instance: Vec<NodeId> = self.doc.attributes(node).collect();

        let (uses, wildcard) = match &self.schema.type_definition(type_id).kind {
            TypeKind::Simple(_) => (Vec::new(), None),
            TypeKind::Complex(complex) => (
                complex.attribute_uses.clone(),
                complex.attribute_wildcard.clone(),
            ),
        };
        let is_simple = self.schema.type_definition(type_id).is_simple();

        let mut matched = vec![false; uses.len()];
        for attribute in instance {
            let Some(data) = self.doc.attr(attribute) else {
                continue;
            };
            let namespace = data.namespace_uri().map(str::to_owned);
            let local = data.local_name().to_owned();
            let value = data.value().to_owned();
            if namespace.as_deref() == Some(XMLNS_NS) || local == "xmlns" {
                continue;
            }
            if namespace.as_deref() == Some(XSI_NS) {
                self.check_xsi_attribute(attribute, &local);
                // The four `xsi:` attributes are exempt from the attribute
                // rules, but a type may still *declare* one — `<xs:attribute
                // ref="xsi:type" use="required"/>` — and then the requirement
                // is satisfied by the attribute being here
                // (`saxonData/Complex/complex009`, `complex010`).
                if let Some(position) = uses.iter().position(|use_| {
                    let declaration = self.schema.attribute_declaration(use_.attribute);
                    declaration.name.namespace() == Some(XSI_NS)
                        && declaration.name.local_name() == local
                }) {
                    matched[position] = true;
                }
                continue;
            }
            let attribute_path = self.path(attribute);
            if is_simple {
                self.error(
                    "cvc-type.3.1.1",
                    &attribute_path,
                    "an element with a simple type may not carry attributes",
                );
                continue;
            }

            // §3.4.1: an attribute use with `use="prohibited"` contributes no
            // *attribute declaration* to `{attribute uses}`, so it does not
            // match the attribute at all — the attribute wildcard, if there is
            // one, gets its turn (`msData/attribute/attZ002`), and only when
            // there is none does *cvc-complex-type.3.2.2* apply.
            let position = uses.iter().position(|use_| {
                if use_.kind == AttributeUseKind::Prohibited {
                    return false;
                }
                let declaration = self.schema.attribute_declaration(use_.attribute);
                declaration.name.namespace() == namespace.as_deref()
                    && declaration.name.local_name() == local
            });
            match position {
                Some(position) => {
                    matched[position] = true;
                    self.validate_attribute_use(
                        attribute,
                        &uses[position],
                        &value,
                        &attribute_path,
                    );
                }
                None => match &wildcard {
                    Some(wildcard)
                        if wildcard.matches(
                            namespace.as_deref(),
                            &local,
                            wildcard.disallowed.defined
                                && self.is_declared_attribute(namespace.as_deref(), &local),
                        ) =>
                    {
                        self.validate_wildcard_attribute(
                            attribute,
                            wildcard.process_contents,
                            namespace.as_deref(),
                            &local,
                            &value,
                            &attribute_path,
                        );
                    }
                    _ => self.error(
                        "cvc-complex-type.3.2.2",
                        &attribute_path,
                        format!(
                            "the attribute `{}` is not allowed here",
                            qualified(namespace.as_deref(), &local)
                        ),
                    ),
                },
            }
        }

        for (position, use_) in uses.iter().enumerate() {
            if matched[position] {
                continue;
            }
            let declaration = self.schema.attribute_declaration(use_.attribute);
            if use_.kind == AttributeUseKind::Required {
                self.error(
                    "cvc-complex-type.4",
                    &path,
                    format!("the required attribute `{}` is missing", declaration.name),
                );
                continue;
            }
            let constraint = use_
                .value_constraint
                .as_ref()
                .or(declaration.value_constraint.as_ref());
            if let Some(constraint) = constraint {
                self.defaulted.entry(node).or_default().push((
                    declaration.name.local_name().to_owned(),
                    constraint.normalized.clone(),
                ));
                // §3.3.4 *cvc-id*: a defaulted attribute contributes its value
                // to the ID/IDREF table exactly as a written one does, so a
                // `default` of type `xs:ID` can clash with a real one
                // (`saxonData/Id/id010`).
                let type_id = declaration.type_id;
                let normalized = constraint.normalized.clone();
                self.note_identifier(type_id, &normalized, Some(node), &path);
            }
        }
    }

    /// Whether an attribute of this name is *declared* by the schema, for
    /// `notQName="##defined"` (XSD 1.1 §3.10.1).
    ///
    /// The `xml:` and `xsi:` attributes this crate makes available to every
    /// schema are not declared *by* a schema document, so `##defined` does not
    /// exclude them (`saxonData/Wild/wild054`).
    fn is_declared_attribute(&self, namespace: Option<&str>, local: &str) -> bool {
        if matches!(namespace, Some(crate::names::XML_NS | XSI_NS)) {
            return false;
        }
        self.schema.find_attribute(namespace, local).is_some()
    }

    /// The four `xsi:` attributes are exempt from the attribute rules of a
    /// complex type (§3.4.4.2, *cvc-complex-type.3*).
    ///
    /// XSD 1.0 §3.2.7 also makes *any other* attribute in that namespace an
    /// error; 1.1 dropped that clause, so under 1.1 an unrecognized `xsi:`
    /// attribute is simply not one of the exempt four and is otherwise ignored
    /// (`saxonData/Wild/wild042`).
    fn check_xsi_attribute(&mut self, attribute: NodeId, local: &str) {
        if self.schema.version().is_1_1() {
            return;
        }
        if !XSI_ATTRIBUTES.contains(&local) {
            let path = self.path(attribute);
            self.error(
                "cvc-complex-type.3.2.2",
                &path,
                format!("`xsi:{local}` is not one of the four instance attributes"),
            );
        }
    }

    fn validate_attribute_use(
        &mut self,
        attribute: NodeId,
        use_: &AttributeUse,
        value: &str,
        path: &str,
    ) {
        if use_.kind == AttributeUseKind::Prohibited {
            self.error(
                "cvc-complex-type.3.2.1",
                path,
                "this attribute is prohibited by the type",
            );
            return;
        }
        let declaration = self.schema.attribute_declaration(use_.attribute).clone();
        let context = crate::parse::namespace_context(self.doc, attribute);
        let outcome = simple::validate(self.schema, declaration.type_id, value, &context);
        match outcome {
            Ok(result) => {
                // §3.3.4 binds an ID to the *element* that carries the
                // attribute, not to the attribute node.
                let owner = self.doc.owner_element(attribute).unwrap_or(attribute);
                self.note_identifier(declaration.type_id, &result.normalized, Some(owner), path);
                let constraint = use_
                    .value_constraint
                    .as_ref()
                    .or(declaration.value_constraint.as_ref());
                if let Some(constraint) = constraint
                    && constraint.fixed
                {
                    let expected = simple::validate(
                        self.schema,
                        declaration.type_id,
                        &constraint.lexical,
                        &constraint.namespaces,
                    );
                    let equal = match expected {
                        Ok(expected) => expected.value == result.value,
                        Err(_) => false,
                    };
                    if !equal {
                        self.error(
                            "cvc-attribute.4",
                            path,
                            format!(
                                "the attribute must equal its fixed value `{}`",
                                constraint.lexical
                            ),
                        );
                    }
                }
                self.attributes.insert(
                    attribute,
                    AttributePsvi {
                        declaration: Some(use_.attribute),
                        type_definition: Some(declaration.type_id),
                        validity: Validity::Valid,
                        normalized_value: Some(result.normalized),
                        value: Some(result.value),
                        inheritable: use_.inheritable,
                    },
                );
            }
            Err(violation) => {
                self.error(violation.code, path, violation.message);
                self.attributes.insert(
                    attribute,
                    AttributePsvi {
                        declaration: Some(use_.attribute),
                        type_definition: Some(declaration.type_id),
                        validity: Validity::Invalid,
                        normalized_value: Some(value.to_owned()),
                        value: None,
                        inheritable: use_.inheritable,
                    },
                );
            }
        }
    }

    fn validate_wildcard_attribute(
        &mut self,
        attribute: NodeId,
        process: ProcessContents,
        namespace: Option<&str>,
        local: &str,
        value: &str,
        path: &str,
    ) {
        match process {
            ProcessContents::Skip => {
                self.attributes.insert(
                    attribute,
                    AttributePsvi {
                        declaration: None,
                        type_definition: None,
                        validity: Validity::NotKnown,
                        normalized_value: Some(value.to_owned()),
                        value: None,
                        inheritable: false,
                    },
                );
            }
            ProcessContents::Lax | ProcessContents::Strict => {
                match self.schema.find_attribute(namespace, local) {
                    Some(id) => {
                        // A wildcard has no `xs:attribute` particle of its own
                        // to carry an `inheritable` override, so the use
                        // simply takes the declaration's own `{inheritable}`.
                        let use_ = AttributeUse {
                            attribute: id,
                            kind: AttributeUseKind::Optional,
                            value_constraint: None,
                            inheritable: self.schema.attribute_declaration(id).inheritable,
                        };
                        self.validate_attribute_use(attribute, &use_, value, path);
                    }
                    None => {
                        if process == ProcessContents::Strict && namespace != Some(XSD_NS) {
                            self.error(
                                "cvc-complex-type.3.2.2",
                                path,
                                format!(
                                    "`{}` is matched by a strict wildcard but has no declaration",
                                    qualified(namespace, local)
                                ),
                            );
                        }
                        self.attributes.insert(
                            attribute,
                            AttributePsvi {
                                declaration: None,
                                type_definition: None,
                                validity: Validity::NotKnown,
                                normalized_value: Some(value.to_owned()),
                                value: None,
                                inheritable: false,
                            },
                        );
                    }
                }
            }
        }
    }
}
