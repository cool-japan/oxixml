//! Registration: giving every global component of the loaded documents its
//! identifier, and `xs:redefine` and `xs:override` their effect on them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use oxixml_dom::{Document, NodeId};
use oxixml_qname::ExpandedName;

use crate::components::{
    AttrGroupId, AttributeDeclaration, AttributeGroupDefinition, AttributeId, DerivationSet,
    ElementDeclaration, ElementId, GroupId, ModelGroupDefinition, NotationDeclaration, NotationId,
    TypeId,
};
use crate::error::SchemaError;
use crate::parse::{attr, attr_token, child_elements, node_path, xsd_name};

use super::{
    BuildState, Compiler, DocInfo, Redefine, RedefineKind, Source, find_self_derivation,
    record_pending, self_references,
};

impl Compiler {
    pub(super) fn register_globals(&mut self) -> Result<(), SchemaError> {
        for index in 0..self.docs.len() {
            let info = self.info(index);
            if info.disabled {
                continue;
            }
            for child in child_elements(&info.doc, info.root) {
                let Some(name) = xsd_name(&info.doc, child) else {
                    continue;
                };
                self.register_global(&info, index, child, name)
                    .map_err(|error| info.locate(error, child))?;
            }
        }
        Ok(())
    }

    /// Registers the component the top-level element `child`, an `xs:{name}`,
    /// of the document `info` defines.
    fn register_global(
        &mut self,
        info: &DocInfo,
        index: usize,
        child: NodeId,
        name: &str,
    ) -> Result<(), SchemaError> {
        match name {
            "simpleType" | "complexType" => {
                self.register_type(info, index, child, None)?;
            }
            "element" => self.register_element(info, index, child)?,
            "attribute" => self.register_attribute(info, index, child)?,
            "group" => {
                self.register_group(info, index, child, None)?;
            }
            "attributeGroup" => {
                self.register_attribute_group(info, index, child, None)?;
            }
            "notation" => self.register_notation(info, index, child)?,
            "annotation" | "include" | "import" | "redefine" | "override"
            | "defaultOpenContent" => {}
            other => {
                return Err(SchemaError::new(
                    "src-schema",
                    format!("`xs:{other}` may not appear at the top level"),
                )
                .at_node(node_path(&info.doc, child)));
            }
        }
        Ok(())
    }

    fn global_name(
        &self,
        info: &DocInfo,
        doc: &Document,
        node: NodeId,
    ) -> Result<ExpandedName, SchemaError> {
        let local = attr_token(doc, node, "name").ok_or_else(|| {
            SchemaError::new("src-element", "a top-level definition needs a `name`")
                .at_node(node_path(doc, node))
        })?;
        if !crate::value::is_xml_ncname(&local) {
            return Err(
                SchemaError::new("src-element", format!("`{local}` is not an NCName"))
                    .at_node(node_path(doc, node)),
            );
        }
        Ok(ExpandedName::new(info.target_namespace.as_deref(), local))
    }

    fn register_type(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
        redefine: Option<Redefine>,
    ) -> Result<TypeId, SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        if redefine.is_none() && self.schema.global_types.contains_key(&name) {
            return Err(SchemaError::new(
                "sch-props-correct.2",
                format!("`{name}` is defined more than once"),
            )
            .at_node(node_path(&doc, node)));
        }
        let id = self.push_type_stub(Some(name.clone()));
        self.schema.global_types.insert(name, id);
        self.type_source.insert(
            id.0,
            Source {
                doc: index,
                node,
                redefine,
            },
        );
        self.type_state[id.index()] = BuildState::NotBuilt;
        Ok(id)
    }

    fn register_element(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
    ) -> Result<(), SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        if self.schema.global_elements.contains_key(&name) {
            return Err(SchemaError::new(
                "sch-props-correct.2",
                format!("the element `{name}` is declared more than once"),
            )
            .at_node(node_path(&doc, node)));
        }
        let id = ElementId(self.next_index(self.schema.elements.len())?);
        self.schema.elements.push(ElementDeclaration {
            name: name.clone(),
            type_id: self.schema.any_type,
            global: true,
            nillable: false,
            abstract_: false,
            value_constraint: None,
            identity_constraints: Vec::new(),
            substitution_group: Vec::new(),
            block: DerivationSet::empty(),
            final_: DerivationSet::empty(),
            substitutable_by: Vec::new(),
            alternatives: Vec::new(),
        });
        self.schema.global_elements.insert(name, id);
        self.element_source.insert(
            id.0,
            Source {
                doc: index,
                node,
                redefine: None,
            },
        );
        Ok(())
    }

    fn register_attribute(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
    ) -> Result<(), SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        // §3.2.6 *no-xsi*: the XSI namespace is reserved for the four
        // attributes the Recommendation itself defines, so a schema document
        // may not declare an attribute in it
        // (`saxonData/Wild/wild041.bad`).
        if name.namespace() == Some(crate::names::XSI_NS) {
            return Err(SchemaError::new(
                "no-xsi",
                format!("`{name}` is in the XSI namespace, which is reserved"),
            )
            .at_node(node_path(&doc, node)));
        }
        if let Some(existing) = self.schema.global_attributes.get(&name).copied() {
            // A schema may re-declare the attributes of the XML namespace that
            // this crate provides out of the box; its declaration wins.
            if self.attribute_source.contains_key(&existing.0) {
                return Err(SchemaError::new(
                    "sch-props-correct.2",
                    format!("the attribute `{name}` is declared more than once"),
                )
                .at_node(node_path(&doc, node)));
            }
        }
        let id = AttributeId(self.next_index(self.schema.attributes.len())?);
        self.schema.attributes.push(AttributeDeclaration {
            name: name.clone(),
            type_id: self.schema.any_simple_type,
            global: true,
            value_constraint: None,
            inheritable: false,
        });
        self.schema.global_attributes.insert(name, id);
        self.attribute_source.insert(
            id.0,
            Source {
                doc: index,
                node,
                redefine: None,
            },
        );
        Ok(())
    }

    fn register_group(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
        redefine: Option<Redefine>,
    ) -> Result<GroupId, SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        if redefine.is_none() && self.schema.global_groups.contains_key(&name) {
            return Err(SchemaError::new(
                "sch-props-correct.2",
                format!("the group `{name}` is defined more than once"),
            )
            .at_node(node_path(&doc, node)));
        }
        let id = GroupId(self.next_index(self.schema.groups.len())?);
        self.schema.groups.push(ModelGroupDefinition {
            name: name.clone(),
            model_group: None,
        });
        self.group_state.push(BuildState::NotBuilt);
        self.schema.global_groups.insert(name, id);
        self.group_source.insert(
            id.0,
            Source {
                doc: index,
                node,
                redefine,
            },
        );
        Ok(id)
    }

    fn register_attribute_group(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
        redefine: Option<Redefine>,
    ) -> Result<AttrGroupId, SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        if redefine.is_none()
            && let Some(existing) = self.schema.global_attribute_groups.get(&name).copied()
        {
            // A schema may supply its own definitions for the XML namespace,
            // whose components — `xml:lang`, `xml:space`, `xml:base`, `xml:id`
            // and the `xml:specialAttrs` group — this crate provides out of the
            // box so that a schema referring to them need not import anything.
            // Those built-ins have no source document, and a real declaration
            // replaces them rather than colliding with them
            // (`msData/additional/addB187`, `addB188`, where the user's schema
            // for the XML namespace adds `xml:blah` to `xml:specialAttrs`).
            // `register_attribute` says the same thing about the attributes.
            if self.attr_group_source.contains_key(&existing.0) {
                return Err(SchemaError::new(
                    "sch-props-correct.2",
                    format!("the attribute group `{name}` is defined more than once"),
                )
                .at_node(node_path(&doc, node)));
            }
        }
        let id = AttrGroupId(self.next_index(self.schema.attribute_groups.len())?);
        self.schema.attribute_groups.push(AttributeGroupDefinition {
            name: Some(name.clone()),
            ..AttributeGroupDefinition::default()
        });
        self.attr_group_state.push(BuildState::NotBuilt);
        self.schema.global_attribute_groups.insert(name, id);
        self.attr_group_source.insert(
            id.0,
            Source {
                doc: index,
                node,
                redefine,
            },
        );
        Ok(id)
    }

    fn register_notation(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
    ) -> Result<(), SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        if self.schema.global_notations.contains_key(&name) {
            return Err(SchemaError::new(
                "sch-props-correct.2",
                format!("the notation `{name}` is declared more than once"),
            )
            .at_node(node_path(&doc, node)));
        }
        let id = NotationId(self.next_index(self.schema.notations.len())?);
        self.schema.notations.push(NotationDeclaration {
            name: name.clone(),
            public_id: None,
            system_id: None,
        });
        self.schema.global_notations.insert(name, id);
        self.notation_source.insert(
            id.0,
            Source {
                doc: index,
                node,
                redefine: None,
            },
        );
        Ok(())
    }

    /// The order [`register_redefinitions`](Self::register_redefinitions)
    /// visits the documents in.
    ///
    /// §4.2.2 gives an `xs:redefine` the components of *the document its
    /// `schemaLocation` names*, so when redefinitions are chained — a document
    /// redefining a document that itself redefines a third — each level must
    /// see the level below it already redefined. Load order is the opposite of
    /// that: the outermost document is read first and the document it names
    /// second, so processing in load order would give the outer redefinition
    /// the *original* component and the inner one the outer's replacement, and
    /// the chain would come out inside-out
    /// (`msData/simpleType/stZ033`, `stZ034`, where three documents redefine
    /// one enumeration in turn).
    ///
    /// The visit order is therefore a topological sort over the `xs:redefine`
    /// edges, so that a redefined document is always visited before the
    /// document redefining it, with ties broken by load order so that
    /// everything else is visited exactly as before. A cycle among redefines
    /// leaves its documents unordered, and they are appended in load order
    /// rather than dropped.
    ///
    /// `xs:override` is deliberately not an edge here: §F.2 clause 4.1 wants
    /// the *outer* override applied first, which is what load order already
    /// gives.
    fn redefinition_order(&self) -> Vec<usize> {
        let count = self.docs.len();
        let mut by_uri: HashMap<&str, usize> = HashMap::new();
        for (index, info) in self.docs.iter().enumerate() {
            by_uri.entry(info.uri.as_str()).or_insert(index);
        }
        let mut successors: Vec<Vec<usize>> = vec![Vec::new(); count];
        let mut waiting = vec![0_usize; count];
        for ((source, node), uri) in &self.locations {
            let Some(&target) = by_uri.get(uri.as_str()) else {
                continue;
            };
            if target == *source || *source >= count {
                continue;
            }
            let info = &self.docs[*source];
            if xsd_name(&info.doc, *node) != Some("redefine") {
                continue;
            }
            successors[target].push(*source);
            waiting[*source] += 1;
        }
        let mut ready: Vec<usize> = (0..count).filter(|index| waiting[*index] == 0).collect();
        let mut order = Vec::with_capacity(count);
        while !ready.is_empty() {
            ready.sort_unstable();
            let next = ready.remove(0);
            order.push(next);
            for successor in successors[next].clone() {
                waiting[successor] -= 1;
                if waiting[successor] == 0 {
                    ready.push(successor);
                }
            }
        }
        // Whatever a cycle left behind, in load order.
        let leftover: Vec<usize> = (0..count).filter(|index| !order.contains(index)).collect();
        order.extend(leftover);
        order
    }

    /// Processes `xs:redefine` (and, in 1.1, `xs:override`) once every ordinary
    /// global name is registered: the original component is re-registered under
    /// a hidden name so that the redefinition can refer to it as its base.
    pub(super) fn register_redefinitions(&mut self) -> Result<(), SchemaError> {
        for index in self.redefinition_order() {
            let info = self.info(index);
            if info.disabled {
                continue;
            }
            self.register_redefinitions_of(&info, index)
                .map_err(|error| info.locate(error, info.root))?;
        }
        Ok(())
    }

    /// Registers what the `xs:redefine` and `xs:override` children of the
    /// document `info` define.
    fn register_redefinitions_of(
        &mut self,
        info: &DocInfo,
        index: usize,
    ) -> Result<(), SchemaError> {
        // §4.2.5 *src-override.1*: one schema document may not override the
        // same component twice — neither twice inside one `xs:override`
        // nor from two of them — because the result would depend on the
        // order they were read in (`saxonData/Override/over021.bad`,
        // `over022.bad`).
        let mut overridden: HashSet<(String, String)> = HashSet::new();
        for child in child_elements(&info.doc, info.root) {
            let overriding = match xsd_name(&info.doc, child) {
                Some("redefine") => false,
                Some("override") => true,
                _ => continue,
            };
            let mut redefined: Vec<(&str, ExpandedName)> = Vec::new();
            let mut pending_restrictions: Vec<(RedefineKind, ExpandedName)> = Vec::new();
            // §4.2.2 *src-redefine.1*: what a redefinition redefines must
            // be a component of the document the `schemaLocation` points
            // at — or of one that document includes — and not merely a
            // component of the same namespace
            // (`msData/schema/schS1`).
            let provenance = self.redefine_provenance(index, child);
            for member in child_elements(&info.doc, child) {
                let Some(kind_name) = xsd_name(&info.doc, member) else {
                    continue;
                };
                if overriding
                    && kind_name != "annotation"
                    && let Some(local) = attr(&info.doc, member, "name")
                    && !overridden.insert((kind_name.to_owned(), local.to_owned()))
                {
                    return Err(SchemaError::new(
                        "src-override.1",
                        format!("`{local}` is overridden more than once"),
                    )
                    .at_node(node_path(&info.doc, member)));
                }
                if !overriding
                    && matches!(
                        kind_name,
                        "simpleType" | "complexType" | "group" | "attributeGroup"
                    )
                {
                    let name = self.global_name(info, &Rc::clone(&info.doc), member)?;
                    let family = if kind_name.ends_with("Type") {
                        "type"
                    } else {
                        kind_name
                    };
                    // §4.2.2 *src-redefine.2*: one `xs:redefine` may hold
                    // at most one redefinition of any one component
                    // (`msData/schema/schT2`).
                    if redefined
                        .iter()
                        .any(|(seen, seen_name)| *seen == family && *seen_name == name)
                    {
                        return Err(SchemaError::new(
                            "src-redefine.2",
                            format!("`{name}` is redefined twice in one `xs:redefine`"),
                        )
                        .at_node(node_path(&info.doc, member)));
                    }
                    redefined.push((family, name.clone()));
                    if let Some(provenance) = &provenance
                        && !provenance
                            .iter()
                            .any(|(seen, seen_name)| seen == family && *seen_name == name)
                    {
                        return Err(SchemaError::new(
                            "src-redefine.1",
                            format!(
                                "`{name}` is redefined, but the document the `xs:redefine` \
                                     names does not define it"
                            ),
                        )
                        .at_node(node_path(&info.doc, member)));
                    }
                    if !self.check_redefinition_shape(info, member, kind_name)? {
                        let kind = if kind_name == "group" {
                            RedefineKind::Group
                        } else {
                            RedefineKind::AttributeGroup
                        };
                        pending_restrictions.push((kind, name));
                    }
                }
                match kind_name {
                    "simpleType" | "complexType" => {
                        self.redefine_component(
                            info,
                            index,
                            member,
                            RedefineKind::Type,
                            overriding,
                        )?;
                    }
                    "group" => {
                        let hidden = self.redefine_component(
                            info,
                            index,
                            member,
                            RedefineKind::Group,
                            overriding,
                        )?;
                        record_pending(
                            &mut self.redefine_restrictions,
                            &pending_restrictions,
                            RedefineKind::Group,
                            hidden,
                        );
                    }
                    "attributeGroup" => {
                        let hidden = self.redefine_component(
                            info,
                            index,
                            member,
                            RedefineKind::AttributeGroup,
                            overriding,
                        )?;
                        record_pending(
                            &mut self.redefine_restrictions,
                            &pending_restrictions,
                            RedefineKind::AttributeGroup,
                            hidden,
                        );
                    }
                    "annotation" => {}
                    "element" | "attribute" | "notation" if overriding => {
                        // 1.1 `override` may replace these outright; the
                        // original was registered already, so replace its
                        // source and rebuild it from here.
                        self.override_declaration(info, index, member, kind_name)?;
                    }
                    other => {
                        return Err(SchemaError::new(
                            "src-redefine",
                            format!("`xs:{other}` may not appear inside `xs:redefine`"),
                        )
                        .at_node(node_path(&info.doc, member)));
                    }
                }
            }
        }
        Ok(())
    }

    /// The top-level `(family, name)` pairs the document an `xs:redefine`
    /// points at defines, transitively through its own `xs:include`s.
    ///
    /// Returns [`None`] when the document cannot be identified — an
    /// `xs:redefine` with no `schemaLocation`, or one whose resolver returned
    /// nothing — in which case *src-redefine.1* is not checked rather than
    /// guessed at.
    fn redefine_provenance(
        &self,
        index: usize,
        node: NodeId,
    ) -> Option<Vec<(String, ExpandedName)>> {
        let start = self.document_at(index, node)?;
        let mut names: Vec<(String, ExpandedName)> = Vec::new();
        let mut seen = vec![start];
        let mut queue = vec![start];
        while let Some(current) = queue.pop() {
            let doc = &self.docs[current];
            for child in child_elements(&doc.doc, doc.root) {
                match xsd_name(&doc.doc, child) {
                    Some(kind @ ("simpleType" | "complexType" | "group" | "attributeGroup")) => {
                        let Some(local) = attr_token(&doc.doc, child, "name") else {
                            continue;
                        };
                        let family = if kind.ends_with("Type") { "type" } else { kind };
                        names.push((
                            family.to_owned(),
                            ExpandedName::new(doc.target_namespace.as_deref(), local),
                        ));
                    }
                    // An `xs:include` brings the included document's names in,
                    // and a nested `xs:redefine` both includes and defines.
                    Some("include" | "redefine" | "override") => {
                        if let Some(next) = self.document_at(current, child)
                            && !seen.contains(&next)
                        {
                            seen.push(next);
                            queue.push(next);
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(names)
    }

    /// The document index the `xs:include`/`xs:redefine`/`xs:override` written
    /// at `node` of document `index` resolved to.
    fn document_at(&self, index: usize, node: NodeId) -> Option<usize> {
        let uri = self.locations.get(&(index, node))?;
        self.docs.iter().position(|doc| doc.uri == *uri)
    }

    /// The shape rules a redefinition must have, from §4.2.2.
    ///
    /// * *src-redefine.5*: a `<simpleType>` or `<complexType>` inside an
    ///   `xs:redefine` must derive from *itself* — its `<restriction>` or
    ///   `<extension>` must name the very component being redefined
    ///   (`msData/schema/schJ2`, `msData/schema/schP3`).
    /// * *src-redefine.6.1.1* and *6.1.2*: a `<group>` may contain at most one
    ///   reference to itself, and that reference must have
    ///   `minOccurs = maxOccurs = 1` (`msData/schema/schR3`).
    /// * *src-redefine.7.1*: an `<attributeGroup>` may likewise contain at
    ///   most one reference to itself.
    fn check_redefinition_shape(
        &self,
        info: &DocInfo,
        node: NodeId,
        kind_name: &str,
    ) -> Result<bool, SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        match kind_name {
            "simpleType" | "complexType" => {
                let derivation = find_self_derivation(&doc, node);
                let Some(derivation) = derivation else {
                    return Err(SchemaError::new(
                        "src-redefine.5",
                        format!("the redefinition of `{name}` does not derive from anything"),
                    )
                    .at_node(node_path(&doc, node)));
                };
                let base = attr(&doc, derivation, "base").unwrap_or_default();
                let resolved =
                    self.unchecked_reference(info, derivation, base, None, RedefineKind::Type)?;
                if resolved != name {
                    return Err(SchemaError::new(
                        "src-redefine.5",
                        format!(
                            "the redefinition of `{name}` derives from `{resolved}` rather than \
                             from `{name}` itself"
                        ),
                    )
                    .at_node(node_path(&doc, derivation)));
                }
                return Ok(true);
            }
            "group" | "attributeGroup" => {
                let kind = if kind_name == "group" {
                    RedefineKind::Group
                } else {
                    RedefineKind::AttributeGroup
                };
                let mut count = 0;
                for reference in self_references(&doc, node, kind_name) {
                    let Some(text) = attr(&doc, reference, "ref") else {
                        continue;
                    };
                    if self.unchecked_reference(info, reference, text, None, kind)? != name {
                        continue;
                    }
                    count += 1;
                    if count > 1 {
                        return Err(SchemaError::new(
                            "src-redefine.6.1.1",
                            format!("the redefinition of `{name}` refers to itself twice"),
                        )
                        .at_node(node_path(&doc, reference)));
                    }
                    if kind == RedefineKind::Group
                        && (attr_token(&doc, reference, "minOccurs")
                            .as_deref()
                            .unwrap_or("1")
                            != "1"
                            || attr_token(&doc, reference, "maxOccurs")
                                .as_deref()
                                .unwrap_or("1")
                                != "1")
                    {
                        return Err(SchemaError::new(
                            "src-redefine.6.1.2",
                            format!(
                                "the self-reference in the redefinition of `{name}` must occur \
                                 exactly once"
                            ),
                        )
                        .at_node(node_path(&doc, reference)));
                    }
                }
                return Ok(count > 0);
            }
            _ => {}
        }
        Ok(true)
    }

    fn redefine_component(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
        kind: RedefineKind,
        overriding: bool,
    ) -> Result<Option<(ExpandedName, ExpandedName)>, SchemaError> {
        let doc = Rc::clone(&info.doc);
        let real = self.global_name(info, &doc, node)?;
        // §F.2 clause 4.1: an outer `xs:override` wins over one nested in the
        // document it names, and the outer document is visited first.
        if overriding && !self.overridden.insert((format!("{kind:?}"), real.clone())) {
            return Ok(None);
        }
        self.hidden_counter += 1;
        let hidden = ExpandedName::new(
            real.namespace(),
            format!("{}#redefined{}", real.local_name(), self.hidden_counter),
        );
        let redefine = if overriding {
            None
        } else {
            Some(Redefine {
                kind,
                real: real.clone(),
                hidden: hidden.clone(),
            })
        };
        // §F.2 (*Transformation for xs:override*) replaces an element of the
        // overridden document only when `O1` has "a child … with the same
        // element type and the same value for its `name` attribute"; a child
        // of the `xs:override` that matches nothing is copied nowhere, so it
        // simply has no effect. That is what `saxonData/Override/over007`'s
        // own comment says of its second group: "the following declaration
        // overrides nothing, so it is ignored". `xs:redefine` is the
        // opposite — §4.2.2 *src-redefine.1* requires the redefined component
        // to exist.
        match kind {
            RedefineKind::Type => {
                let Some(original) = self.schema.global_types.remove(&real) else {
                    if overriding {
                        return Ok(None);
                    }
                    return Err(SchemaError::new(
                        "src-redefine.1",
                        format!("`{real}` is redefined but never defined"),
                    )
                    .at_node(node_path(&doc, node)));
                };
                if !overriding {
                    self.schema.global_types.insert(hidden.clone(), original);
                }
                self.register_type(info, index, node, redefine)?;
            }
            RedefineKind::Group => {
                let Some(original) = self.schema.global_groups.remove(&real) else {
                    if overriding {
                        return Ok(None);
                    }
                    return Err(SchemaError::new(
                        "src-redefine.1",
                        format!("the group `{real}` is redefined but never defined"),
                    )
                    .at_node(node_path(&doc, node)));
                };
                if !overriding {
                    self.schema.global_groups.insert(hidden.clone(), original);
                }
                self.register_group(info, index, node, redefine)?;
            }
            RedefineKind::AttributeGroup => {
                let Some(original) = self.schema.global_attribute_groups.remove(&real) else {
                    if overriding {
                        return Ok(None);
                    }
                    return Err(SchemaError::new(
                        "src-redefine.1",
                        format!("the attribute group `{real}` is redefined but never defined"),
                    )
                    .at_node(node_path(&doc, node)));
                };
                if !overriding {
                    self.schema
                        .global_attribute_groups
                        .insert(hidden.clone(), original);
                }
                self.register_attribute_group(info, index, node, redefine)?;
            }
        }
        Ok(if overriding {
            None
        } else {
            Some((real, hidden))
        })
    }

    fn override_declaration(
        &mut self,
        info: &DocInfo,
        index: usize,
        node: NodeId,
        kind: &str,
    ) -> Result<(), SchemaError> {
        let doc = Rc::clone(&info.doc);
        let name = self.global_name(info, &doc, node)?;
        // §F.2 clause 4.1, as in `redefine_component`: the first override of a
        // component is the outermost one, and it wins.
        if !self.overridden.insert((kind.to_owned(), name.clone())) {
            return Ok(());
        }
        let source = Source {
            doc: index,
            node,
            redefine: None,
        };
        match kind {
            "element" => {
                if let Some(id) = self.schema.global_elements.get(&name).copied() {
                    self.element_source.insert(id.0, source);
                } else {
                    self.register_element(info, index, node)?;
                }
            }
            "attribute" => {
                if let Some(id) = self.schema.global_attributes.get(&name).copied() {
                    self.attribute_source.insert(id.0, source);
                } else {
                    self.register_attribute(info, index, node)?;
                }
            }
            _ => {
                if let Some(id) = self.schema.global_notations.get(&name).copied() {
                    self.notation_source.insert(id.0, source);
                } else {
                    self.register_notation(info, index, node)?;
                }
            }
        }
        Ok(())
    }
}
