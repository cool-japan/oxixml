//! Schema assembly: loading schema documents, registering their global names,
//! and turning them into the component model.

mod checks;
mod particles;
mod restriction;
mod subsume;
mod types;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use oxixml_dom::{Document, NodeId};
use oxixml_qname::ExpandedName;

use crate::components::{
    AttrGroupId, AttributeDeclaration, AttributeGroupDefinition, AttributeId, DerivationSet,
    ElementDeclaration, ElementId, Facets, GroupId, ModelGroupDefinition, NotationDeclaration,
    NotationId, SimpleTypeInfo, TypeDefinition, TypeId, TypeKind, ValueConstraint, Variety,
};
use crate::error::SchemaError;
use crate::names::XsdVersion;
use crate::parse::{
    attr, attr_token, child_elements, derivation_set, node_path, resolve_qname, xsd_name,
};
use crate::resolver::{FileSystemResolver, SchemaResolver};
use crate::schema::Schema;
use crate::{builtins, simple};

/// How far a component has got through assembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuildState {
    /// Registered, body not built yet.
    NotBuilt,
    /// Currently being built (a cycle would come back here).
    Building,
    /// Finished.
    Built,
}

/// What a `redefine` replaced, so that a self-reference inside it resolves to
/// the original component rather than to the replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RedefineKind {
    /// `xs:simpleType` or `xs:complexType`.
    Type,
    /// `xs:group`.
    Group,
    /// `xs:attributeGroup`.
    AttributeGroup,
}

/// The self-reference remapping in force inside one `xs:redefine` child.
#[derive(Debug, Clone)]
pub(crate) struct Redefine {
    pub kind: RedefineKind,
    pub real: ExpandedName,
    pub hidden: ExpandedName,
}

/// Where a component's definition is written.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub doc: usize,
    pub node: NodeId,
    pub redefine: Option<Redefine>,
}

/// A loaded schema document together with the defaults its `xs:schema` element
/// establishes.
#[derive(Debug, Clone)]
pub(crate) struct DocInfo {
    pub uri: String,
    pub doc: Rc<Document>,
    pub root: NodeId,
    pub target_namespace: Option<String>,
    /// Set when the document was pulled in by a *chameleon* include: it has no
    /// `targetNamespace` of its own, so unqualified references inside it name
    /// components of the including namespace.
    pub chameleon: bool,
    /// Set when an `xs:import` named a namespace the document does not have:
    /// the reference is in error and the document contributes nothing.
    pub disabled: bool,
    pub element_form_qualified: bool,
    pub attribute_form_qualified: bool,
    pub block_default: DerivationSet,
    pub final_default: DerivationSet,
}

/// A set of schema documents that assemble into one [`Schema`].
///
/// # Examples
///
/// ```
/// use oxixml_schema::SchemaSet;
///
/// let mut set = SchemaSet::new();
/// set.add_document(None, r#"
///   <xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
///     <xs:element name="greeting" type="xs:string"/>
///   </xs:schema>"#)?;
/// let schema = set.compile()?;
/// assert!(schema.validate_str("<greeting>hello</greeting>").valid);
/// assert!(!schema.validate_str("<greeting><b/></greeting>").valid);
/// # Ok::<(), oxixml_schema::SchemaError>(())
/// ```
#[derive(Debug)]
pub struct SchemaSet {
    version: XsdVersion,
    resolver: Box<dyn SchemaResolver>,
    docs: Vec<DocInfo>,
    seen: HashSet<String>,
    inline_count: usize,
    /// Where every `xs:include`, `xs:redefine` and `xs:override` resolved to,
    /// keyed by the document it is written in and the element itself. The
    /// resolver runs once, at load time, and *src-redefine.1* reads the answer
    /// back here rather than resolving a second time.
    locations: HashMap<(usize, NodeId), String>,
}

impl Default for SchemaSet {
    fn default() -> Self {
        Self::new()
    }
}

impl SchemaSet {
    /// A new, empty set targeting XML Schema 1.0 and resolving
    /// `schemaLocation`s against the file system.
    #[must_use]
    pub fn new() -> Self {
        Self {
            version: XsdVersion::V1_0,
            resolver: Box::new(FileSystemResolver::new()),
            docs: Vec::new(),
            seen: HashSet::new(),
            inline_count: 0,
            locations: HashMap::new(),
        }
    }

    /// Selects the version of XML Schema to assemble under.
    #[must_use]
    pub fn with_version(mut self, version: XsdVersion) -> Self {
        self.version = version;
        self
    }

    /// Installs a custom resolver for `schemaLocation`s.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Box<dyn SchemaResolver>) -> Self {
        self.resolver = resolver;
        self
    }

    /// The version this set assembles under.
    #[must_use]
    pub fn version(&self) -> XsdVersion {
        self.version
    }

    /// Adds a schema document, given its text and (optionally) the URI it came
    /// from — which becomes the base for the `schemaLocation`s inside it.
    ///
    /// References the document makes are followed immediately through the
    /// resolver.
    ///
    /// # Errors
    ///
    /// Returns a `src-…` error when the text is not well-formed XML or its
    /// document element is not `xs:schema`.
    pub fn add_document(&mut self, uri: Option<&str>, text: &str) -> Result<(), SchemaError> {
        let uri = match uri {
            Some(uri) => uri.to_owned(),
            None => {
                self.inline_count += 1;
                format!("#inline{}", self.inline_count)
            }
        };
        if let Some(index) = self.push_document(uri, text, None)? {
            self.load_references(index)?;
        }
        Ok(())
    }

    /// Adds a schema document read from the file system.
    ///
    /// # Errors
    ///
    /// Returns `src-include` when the file cannot be read, and the same errors
    /// as [`add_document`](Self::add_document) otherwise.
    pub fn add_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<(), SchemaError> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|error| {
            SchemaError::new(
                "src-include",
                format!("cannot read `{}`: {error}", path.display()),
            )
        })?;
        // A schema document is an XML document, so its encoding is whatever
        // XML 1.0 Appendix F says it is — not necessarily UTF-8.
        let text = crate::source::decode(&bytes).map_err(|reason| {
            SchemaError::new(
                "src-include",
                format!("cannot read `{}`: {reason}", path.display()),
            )
        })?;
        self.add_document(Some(&path.to_string_lossy()), &text)
    }

    /// Whether any schema document has been added.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// The URIs of the loaded documents, in load order.
    pub fn document_uris(&self) -> impl Iterator<Item = &str> {
        self.docs.iter().map(|info| info.uri.as_str())
    }

    /// Assembles every document into one compiled [`Schema`].
    ///
    /// # Errors
    ///
    /// Returns the first schema-representation or schema-component constraint
    /// that the documents break.
    pub fn compile(self) -> Result<Schema, SchemaError> {
        let schema = builtins::build(self.version)?;
        let mut compiler = Compiler {
            schema,
            docs: self.docs,
            type_source: HashMap::new(),
            type_state: Vec::new(),
            element_source: HashMap::new(),
            element_state: HashMap::new(),
            attribute_source: HashMap::new(),
            group_source: HashMap::new(),
            group_state: Vec::new(),
            attr_group_source: HashMap::new(),
            attr_group_state: Vec::new(),
            notation_source: HashMap::new(),
            keyref_pending: Vec::new(),
            hidden_counter: 0,
            overridden: HashSet::new(),
            redefine_restrictions: Vec::new(),
            locations: self.locations,
            idc_ref_pending: Vec::new(),
        };
        // The built-in components occupy the first slots of every arena and are
        // finished before assembly starts.
        compiler.type_state = vec![BuildState::Built; compiler.schema.types.len()];
        compiler.group_state = vec![BuildState::Built; compiler.schema.groups.len()];
        compiler.attr_group_state = vec![BuildState::Built; compiler.schema.attribute_groups.len()];
        compiler.run()?;
        Ok(compiler.schema)
    }

    fn push_document(
        &mut self,
        uri: String,
        text: &str,
        chameleon_namespace: Option<String>,
    ) -> Result<Option<usize>, SchemaError> {
        if !self.seen.insert(uri.clone()) {
            return Ok(None);
        }
        let mut doc = oxixml_dom::build::parse_str(text).map_err(|error| {
            SchemaError::new("src-schema", format!("`{uri}` is not well-formed: {error}"))
        })?;
        // Conditional inclusion runs before anything else looks at the
        // document: a guarded element that this version does not want must not
        // even be checked against the schema for schemas.
        let mut disabled = false;
        if let Some(root) = doc.document_element() {
            disabled = !crate::versioning::prune(&mut doc, root, self.version)?;
        }
        let doc = doc;
        let root = doc.document_element().ok_or_else(|| {
            SchemaError::new("src-schema", format!("`{uri}` has no document element"))
        })?;
        if xsd_name(&doc, root) != Some("schema") {
            return Err(SchemaError::new(
                "src-schema",
                format!("the document element of `{uri}` is not `xs:schema`"),
            ));
        }
        let declared_namespace = attr(&doc, root, "targetNamespace").map(str::to_owned);
        let chameleon = declared_namespace.is_none() && chameleon_namespace.is_some();
        let target_namespace = declared_namespace.or(chameleon_namespace);
        let block_default = match attr(&doc, root, "blockDefault") {
            Some(text) => derivation_set(
                text,
                &["extension", "restriction", "substitution"],
                "blockDefault",
            )?,
            None => DerivationSet::empty(),
        };
        let final_default = match attr(&doc, root, "finalDefault") {
            Some(text) => derivation_set(
                text,
                &["extension", "restriction", "list", "union"],
                "finalDefault",
            )?,
            None => DerivationSet::empty(),
        };
        crate::represent::check_document(&doc, root, self.version)?;
        let element_form_qualified =
            attr_token(&doc, root, "elementFormDefault").as_deref() == Some("qualified");
        let attribute_form_qualified =
            attr_token(&doc, root, "attributeFormDefault").as_deref() == Some("qualified");
        self.docs.push(DocInfo {
            uri,
            doc: Rc::new(doc),
            root,
            target_namespace,
            chameleon,
            disabled,
            element_form_qualified,
            attribute_form_qualified,
            block_default,
            final_default,
        });
        Ok(Some(self.docs.len() - 1))
    }

    fn load_references(&mut self, index: usize) -> Result<(), SchemaError> {
        let mut queue = vec![index];
        while let Some(current) = queue.pop() {
            let info = self.docs[current].clone();
            if info.disabled {
                continue;
            }
            for child in child_elements(&info.doc, info.root) {
                let Some(name) = xsd_name(&info.doc, child) else {
                    continue;
                };
                let importing = name == "import";
                let chameleon = match name {
                    "include" | "redefine" | "override" => info.target_namespace.clone(),
                    "import" => None,
                    _ => continue,
                };
                let imported_namespace = attr(&info.doc, child, "namespace").map(str::to_owned);
                // §4.2.3 *src-import.1.2*: an `xs:import` that names no
                // namespace may only appear in a schema document that has a
                // `targetNamespace` of its own
                // (`msData/additional/test65472`).
                if importing && imported_namespace.is_none() && info.target_namespace.is_none() {
                    return Err(SchemaError::new(
                        "src-import.1.2",
                        "an `xs:import` without a `namespace` needs the importing document to                          have a `targetNamespace`",
                    )
                    .at(node_path(&info.doc, child)));
                }
                if importing && imported_namespace.as_deref() == info.target_namespace.as_deref() {
                    return Err(SchemaError::new(
                        "src-import.1.1",
                        "an `xs:import` may not name the importing document's own target                          namespace",
                    )
                    .at(node_path(&info.doc, child)));
                }
                let Some(location) = attr_token(&info.doc, child, "schemaLocation") else {
                    continue;
                };
                let base = if info.uri.starts_with('#') {
                    None
                } else {
                    Some(info.uri.as_str())
                };
                let Some(resolved) = self.resolver.resolve(&location, base)? else {
                    continue;
                };
                if !importing {
                    self.locations
                        .insert((current, child), resolved.uri.clone());
                }
                if let Some(added) = self.push_document(resolved.uri, &resolved.text, chameleon)? {
                    // §4.2.3 *src-import.3.1/3.2*: what an `xs:import` finds
                    // must carry exactly the `namespace` the import names —
                    // and no `targetNamespace` at all when the import names
                    // none.
                    if importing && self.docs[added].target_namespace != imported_namespace {
                        return Err(SchemaError::new(
                            "src-import.3.1",
                            format!(
                                "`{}` has target namespace {} but is imported for {}",
                                self.docs[added].uri,
                                describe_namespace(self.docs[added].target_namespace.as_deref()),
                                describe_namespace(imported_namespace.as_deref())
                            ),
                        ));
                    }
                    // §4.2.1 *src-include.2.1*: what an `xs:include`,
                    // `xs:redefine` or `xs:override` finds must have either the
                    // including document's target namespace or none at all —
                    // the *chameleon* case (`msData/schema/schC2`).
                    if !importing
                        && !self.docs[added].chameleon
                        && self.docs[added].target_namespace != info.target_namespace
                    {
                        return Err(SchemaError::new(
                            "src-include.2.1",
                            format!(
                                "`{}` has target namespace {}, which is not the including \
                                 document's {}",
                                self.docs[added].uri,
                                describe_namespace(self.docs[added].target_namespace.as_deref()),
                                describe_namespace(info.target_namespace.as_deref())
                            ),
                        ));
                    }
                    queue.push(added);
                }
            }
        }
        Ok(())
    }
}

/// The assembly driver: owns the growing [`Schema`] and every component's
/// source location.
pub(crate) struct Compiler {
    pub schema: Schema,
    pub docs: Vec<DocInfo>,
    pub type_source: HashMap<u32, Source>,
    pub type_state: Vec<BuildState>,
    pub element_source: HashMap<u32, Source>,
    pub element_state: HashMap<u32, BuildState>,
    pub attribute_source: HashMap<u32, Source>,
    pub group_source: HashMap<u32, Source>,
    pub group_state: Vec<BuildState>,
    pub attr_group_source: HashMap<u32, Source>,
    pub attr_group_state: Vec<BuildState>,
    pub notation_source: HashMap<u32, Source>,
    pub keyref_pending: Vec<(crate::components::IdcId, ExpandedName)>,
    pub hidden_counter: usize,
    /// The `xs:redefine` children that contained no reference to themselves,
    /// as `(kind, redefinition, original)`. §4.2.2 *src-redefine.6.2.2* and
    /// *7.2.2* make each of them a restriction of the component it replaces,
    /// which can only be checked once both have been built.
    pub redefine_restrictions: Vec<(RedefineKind, ExpandedName, ExpandedName)>,
    /// See [`SchemaSet::locations`].
    pub locations: HashMap<(usize, NodeId), String>,
    /// `<xs:key ref="…"/>` and its siblings, as `(element, name, location)`.
    /// The referent may be written after the reference, so they are resolved
    /// once every declaration is built.
    pub idc_ref_pending: Vec<(
        ElementId,
        ExpandedName,
        crate::components::IdcCategory,
        String,
    )>,
    /// The components an `xs:override` has already replaced, as
    /// `(element type, expanded name)`.
    ///
    /// §F.2 clause 4 lets an `xs:override` reach *through* an `xs:override` of
    /// the document it names, and clause 4.1 says the outer one wins: "if a
    /// child of `E2` and a child of `O1` match …, then `E2′` has a child which
    /// is a copy of the child of **`O1`**". Documents are visited overriding
    /// document first, so the first replacement seen is the outer one and any
    /// later one for the same component is discarded
    /// (`saxonData/Override/over009`, `over026.bad`).
    pub overridden: HashSet<(String, ExpandedName)>,
}

impl Compiler {
    fn run(&mut self) -> Result<(), SchemaError> {
        self.register_globals()?;
        self.register_redefinitions()?;

        let type_ids: Vec<u32> = self.type_source.keys().copied().collect();
        for raw in type_ids {
            self.ensure_type(TypeId(raw))?;
        }
        let group_ids: Vec<u32> = self.group_source.keys().copied().collect();
        for raw in group_ids {
            self.ensure_group(GroupId(raw))?;
        }
        let attr_group_ids: Vec<u32> = self.attr_group_source.keys().copied().collect();
        for raw in attr_group_ids {
            self.ensure_attribute_group(AttrGroupId(raw))?;
        }
        let attribute_ids: Vec<u32> = self.attribute_source.keys().copied().collect();
        for raw in attribute_ids {
            self.build_global_attribute(AttributeId(raw))?;
        }
        let element_ids: Vec<u32> = self.element_source.keys().copied().collect();
        for raw in element_ids {
            self.build_global_element(ElementId(raw))?;
        }
        let notation_ids: Vec<u32> = self.notation_source.keys().copied().collect();
        for raw in notation_ids {
            self.build_notation(NotationId(raw))?;
        }

        self.resolve_keyrefs()?;
        self.resolve_value_constraints()?;
        self.compute_substitution_groups()?;
        self.resolve_idc_references()?;
        self.check_redefine_restrictions()?;
        self.check_all()?;
        Ok(())
    }

    /// The document a source belongs to.
    pub(crate) fn info(&self, index: usize) -> DocInfo {
        self.docs[index].clone()
    }

    /// Resolves a `QName` reference written at `node` in document `index`,
    /// honouring both chameleon inclusion and a `redefine` self-reference.
    pub(crate) fn reference(
        &self,
        info: &DocInfo,
        node: NodeId,
        value: &str,
        redefine: Option<&Redefine>,
        kind: RedefineKind,
    ) -> Result<ExpandedName, SchemaError> {
        let mut name = resolve_qname(&info.doc, node, value)?;
        if name.namespace().is_none()
            && info.chameleon
            && let Some(target) = &info.target_namespace
        {
            name = ExpandedName::new(Some(target.as_str()), name.local_name());
        }
        if let Some(redefine) = redefine
            && redefine.kind == kind
            && redefine.real == name
        {
            return Ok(redefine.hidden.clone());
        }
        Ok(name)
    }

    fn register_globals(&mut self) -> Result<(), SchemaError> {
        for index in 0..self.docs.len() {
            let info = self.info(index);
            if info.disabled {
                continue;
            }
            for child in child_elements(&info.doc, info.root) {
                let Some(name) = xsd_name(&info.doc, child) else {
                    continue;
                };
                match name {
                    "simpleType" | "complexType" => {
                        self.register_type(&info, index, child, None)?;
                    }
                    "element" => self.register_element(&info, index, child)?,
                    "attribute" => self.register_attribute(&info, index, child)?,
                    "group" => {
                        self.register_group(&info, index, child, None)?;
                    }
                    "attributeGroup" => {
                        self.register_attribute_group(&info, index, child, None)?;
                    }
                    "notation" => self.register_notation(&info, index, child)?,
                    "annotation" | "include" | "import" | "redefine" | "override"
                    | "defaultOpenContent" => {}
                    other => {
                        return Err(SchemaError::new(
                            "src-schema",
                            format!("`xs:{other}` may not appear at the top level"),
                        )
                        .at(node_path(&info.doc, child)));
                    }
                }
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
                .at(node_path(doc, node))
        })?;
        if !crate::value::is_xml_ncname(&local) {
            return Err(
                SchemaError::new("src-element", format!("`{local}` is not an NCName"))
                    .at(node_path(doc, node)),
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
            .at(node_path(&doc, node)));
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
            .at(node_path(&doc, node)));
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
            .at(node_path(&doc, node)));
        }
        if let Some(existing) = self.schema.global_attributes.get(&name).copied() {
            // A schema may re-declare the attributes of the XML namespace that
            // this crate provides out of the box; its declaration wins.
            if self.attribute_source.contains_key(&existing.0) {
                return Err(SchemaError::new(
                    "sch-props-correct.2",
                    format!("the attribute `{name}` is declared more than once"),
                )
                .at(node_path(&doc, node)));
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
            .at(node_path(&doc, node)));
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
        if redefine.is_none() && self.schema.global_attribute_groups.contains_key(&name) {
            return Err(SchemaError::new(
                "sch-props-correct.2",
                format!("the attribute group `{name}` is defined more than once"),
            )
            .at(node_path(&doc, node)));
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
            .at(node_path(&doc, node)));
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

    /// Processes `xs:redefine` (and, in 1.1, `xs:override`) once every ordinary
    /// global name is registered: the original component is re-registered under
    /// a hidden name so that the redefinition can refer to it as its base.
    fn register_redefinitions(&mut self) -> Result<(), SchemaError> {
        for index in 0..self.docs.len() {
            let info = self.info(index);
            if info.disabled {
                continue;
            }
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
                        .at(node_path(&info.doc, member)));
                    }
                    if !overriding
                        && matches!(
                            kind_name,
                            "simpleType" | "complexType" | "group" | "attributeGroup"
                        )
                    {
                        let name = self.global_name(&info, &Rc::clone(&info.doc), member)?;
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
                            .at(node_path(&info.doc, member)));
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
                            .at(node_path(&info.doc, member)));
                        }
                        if !self.check_redefinition_shape(&info, member, kind_name)? {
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
                                &info,
                                index,
                                member,
                                RedefineKind::Type,
                                overriding,
                            )?;
                        }
                        "group" => {
                            let hidden = self.redefine_component(
                                &info,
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
                                &info,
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
                            self.override_declaration(&info, index, member, kind_name)?;
                        }
                        other => {
                            return Err(SchemaError::new(
                                "src-redefine",
                                format!("`xs:{other}` may not appear inside `xs:redefine`"),
                            )
                            .at(node_path(&info.doc, member)));
                        }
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
                    .at(node_path(&doc, node)));
                };
                let base = attr(&doc, derivation, "base").unwrap_or_default();
                let resolved = self.reference(info, derivation, base, None, RedefineKind::Type)?;
                if resolved != name {
                    return Err(SchemaError::new(
                        "src-redefine.5",
                        format!(
                            "the redefinition of `{name}` derives from `{resolved}` rather than \
                             from `{name}` itself"
                        ),
                    )
                    .at(node_path(&doc, derivation)));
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
                    if self.reference(info, reference, text, None, kind)? != name {
                        continue;
                    }
                    count += 1;
                    if count > 1 {
                        return Err(SchemaError::new(
                            "src-redefine.6.1.1",
                            format!("the redefinition of `{name}` refers to itself twice"),
                        )
                        .at(node_path(&doc, reference)));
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
                        .at(node_path(&doc, reference)));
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
                    .at(node_path(&doc, node)));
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
                    .at(node_path(&doc, node)));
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
                    .at(node_path(&doc, node)));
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

    pub(crate) fn push_type_stub(&mut self, name: Option<ExpandedName>) -> TypeId {
        let id = TypeId(
            self.next_index(self.schema.types.len())
                .unwrap_or(TypeId(u32::MAX).0),
        );
        self.schema.types.push(TypeDefinition {
            name,
            base: Some(self.schema.any_type),
            derivation: crate::components::Derivation::Restriction,
            final_: DerivationSet::empty(),
            block: DerivationSet::empty(),
            kind: TypeKind::Simple(Box::new(SimpleTypeInfo {
                variety: Variety::Absent,
                primitive: None,
                facets: Facets::default(),
            })),
        });
        self.type_state.push(BuildState::Built);
        id
    }

    fn next_index(&self, length: usize) -> Result<u32, SchemaError> {
        u32::try_from(length)
            .map_err(|_| SchemaError::new("src-schema", "the schema has too many components"))
    }

    fn build_notation(&mut self, id: NotationId) -> Result<(), SchemaError> {
        let Some(source) = self.notation_source.get(&id.0).cloned() else {
            return Ok(());
        };
        let info = self.info(source.doc);
        let public_id = attr(&info.doc, source.node, "public").map(str::to_owned);
        let system_id = attr(&info.doc, source.node, "system").map(str::to_owned);
        let notation = &mut self.schema.notations[id.index()];
        notation.public_id = public_id;
        notation.system_id = system_id;
        Ok(())
    }

    /// Attaches every `<xs:key ref="…"/>` to its element declaration.
    fn resolve_idc_references(&mut self) -> Result<(), SchemaError> {
        let pending = std::mem::take(&mut self.idc_ref_pending);
        for (element, name, category, location) in pending {
            let target = self
                .schema
                .global_identity_constraints
                .get(&name)
                .copied()
                .ok_or_else(|| {
                    SchemaError::new(
                        "src-resolve",
                        format!("the identity constraint `{name}` is not defined"),
                    )
                    .at(location.clone())
                })?;
            // §3.11.3 clause 5: "If `ref` is present, then the
            // {identity-constraint category} of the identity-constraint
            // definition ·resolved· to by the ·actual value· of the `ref`
            // [attribute] **matches the name of the element information
            // item**" — an `xs:key ref="…"` may not point at an `xs:unique`
            // (`saxonData/Id/id041`, `ibmData/schema_invalid/S2_2_4/
            // s2_2_4si02`).
            let target_category = self.schema.identity_constraints[target.index()].category;
            if target_category != category {
                return Err(SchemaError::new(
                    "src-identity-constraint.5",
                    format!("`{name}` is not the kind of identity constraint this reference names"),
                )
                .at(location));
            }
            let constraints = &mut self.schema.elements[element.index()].identity_constraints;
            if !constraints.contains(&target) {
                constraints.push(target);
            }
        }
        Ok(())
    }

    fn resolve_keyrefs(&mut self) -> Result<(), SchemaError> {
        let pending = std::mem::take(&mut self.keyref_pending);
        for (id, name) in pending {
            let target = self
                .schema
                .global_identity_constraints
                .get(&name)
                .copied()
                .ok_or_else(|| {
                    SchemaError::new(
                        "src-resolve",
                        format!("the key `{name}` referred to by a `keyref` is not defined"),
                    )
                })?;
            let target_category = self.schema.identity_constraints[target.index()].category;
            if target_category == crate::components::IdcCategory::KeyRef {
                return Err(SchemaError::new(
                    "c-props-correct.1",
                    format!("`{name}` is a `keyref`, so a `keyref` may not refer to it"),
                ));
            }
            let expected = self.schema.identity_constraints[target.index()]
                .fields
                .len();
            let actual = self.schema.identity_constraints[id.index()].fields.len();
            if expected != actual {
                return Err(SchemaError::new(
                    "c-props-correct.2",
                    format!("the `keyref` has {actual} fields but `{name}` has {expected}"),
                ));
            }
            self.schema.identity_constraints[id.index()].refer = Some(target);
        }
        Ok(())
    }

    /// *e-props-correct.4* and *a-props-correct.3* of XML Schema 1.0 §3.3.6
    /// and §3.2.6: a declaration whose type is or is derived from `xs:ID` may
    /// carry no value constraint, because a DTD `ID` attribute may have no
    /// default. XML Schema 1.1 dropped both clauses, which is why the check is
    /// version-dependent — `sunData/ElemDecl/valueConstraint/valueConstraint01001m`
    /// is invalid under 1.0 and valid under 1.1.
    fn is_id_typed(&self, type_id: TypeId) -> bool {
        !self.schema.version().is_1_1()
            && self
                .schema
                .builtin("ID")
                .is_some_and(|id| self.schema.is_derived_from(type_id, id))
    }

    fn resolve_value_constraints(&mut self) -> Result<(), SchemaError> {
        for index in 0..self.schema.elements.len() {
            if self.schema.elements[index].value_constraint.is_some()
                && self.is_id_typed(self.schema.elements[index].type_id)
            {
                return Err(SchemaError::new(
                    "e-props-correct.4",
                    format!(
                        "`{}` is of type `xs:ID`, so it may have no `default` or `fixed`",
                        self.schema.elements[index].name
                    ),
                ));
            }
        }
        for index in 0..self.schema.attributes.len() {
            if self.schema.attributes[index].value_constraint.is_some()
                && self.is_id_typed(self.schema.attributes[index].type_id)
            {
                return Err(SchemaError::new(
                    "a-props-correct.3",
                    format!(
                        "`{}` is of type `xs:ID`, so it may have no `default` or `fixed`",
                        self.schema.attributes[index].name
                    ),
                ));
            }
        }
        for index in 0..self.schema.elements.len() {
            let Some(constraint) = self.schema.elements[index].value_constraint.clone() else {
                continue;
            };
            let type_id = self.schema.elements[index].type_id;
            let resolved = self.evaluate_constraint(type_id, constraint, "e-props-correct.2")?;
            self.schema.elements[index].value_constraint = Some(resolved);
        }
        for index in 0..self.schema.attributes.len() {
            let Some(constraint) = self.schema.attributes[index].value_constraint.clone() else {
                continue;
            };
            let type_id = self.schema.attributes[index].type_id;
            let resolved = self.evaluate_constraint(type_id, constraint, "a-props-correct.2")?;
            self.schema.attributes[index].value_constraint = Some(resolved);
        }
        for index in 0..self.schema.types.len() {
            let TypeKind::Complex(complex) = &self.schema.types[index].kind else {
                continue;
            };
            let uses = complex.attribute_uses.clone();
            let mut resolved_uses = Vec::with_capacity(uses.len());
            for mut use_ in uses {
                if let Some(constraint) = use_.value_constraint.take() {
                    let type_id = self.schema.attributes[use_.attribute.index()].type_id;
                    use_.value_constraint =
                        Some(self.evaluate_constraint(type_id, constraint, "a-props-correct.2")?);
                }
                resolved_uses.push(use_);
            }
            if let TypeKind::Complex(complex) = &mut self.schema.types[index].kind {
                complex.attribute_uses = resolved_uses;
            }
        }
        Ok(())
    }

    fn evaluate_constraint(
        &self,
        type_id: TypeId,
        mut constraint: ValueConstraint,
        code: &str,
    ) -> Result<ValueConstraint, SchemaError> {
        let simple_id = match &self.schema.types[type_id.index()].kind {
            TypeKind::Simple(_) => Some(type_id),
            TypeKind::Complex(complex) => match &complex.content {
                crate::components::ContentType::Simple(inner) => Some(*inner),
                crate::components::ContentType::Mixed(_) => None,
                _ => {
                    return Err(SchemaError::new(
                        code,
                        format!(
                            "a `default` or `fixed` value needs simple or mixed content, but \
                             `{}` has neither",
                            self.schema.type_name(type_id)
                        ),
                    ));
                }
            },
        };
        match simple_id {
            Some(id) => {
                let value = simple::validate(
                    &self.schema,
                    id,
                    &constraint.lexical,
                    &constraint.namespaces,
                )
                .map_err(|error| {
                    SchemaError::new(
                        code,
                        format!(
                            "the value `{}` is not valid for `{}`: {error}",
                            constraint.lexical,
                            self.schema.type_name(id)
                        ),
                    )
                })?;
                constraint.normalized = value.normalized;
                constraint.value = Some(value.value);
            }
            None => {
                constraint.normalized = constraint.lexical.clone();
            }
        }
        Ok(constraint)
    }

    fn compute_substitution_groups(&mut self) -> Result<(), SchemaError> {
        // Direct members first…
        let mut direct: HashMap<u32, Vec<ElementId>> = HashMap::new();
        for (index, element) in self.schema.elements.iter().enumerate() {
            let member = ElementId(u32::try_from(index).unwrap_or(u32::MAX));
            for head in &element.substitution_group {
                direct.entry(head.0).or_default().push(member);
            }
        }
        // …then the transitive closure, breadth-first with a visited set so
        // that a cyclic `substitutionGroup` cannot loop.
        for index in 0..self.schema.elements.len() {
            let head = ElementId(u32::try_from(index).unwrap_or(u32::MAX));
            let mut seen: HashSet<u32> = HashSet::new();
            let mut queue: Vec<ElementId> = direct.get(&head.0).cloned().unwrap_or_default();
            let mut members = Vec::new();
            while let Some(member) = queue.pop() {
                if member == head || !seen.insert(member.0) {
                    continue;
                }
                members.push(member);
                if let Some(next) = direct.get(&member.0) {
                    queue.extend(next.iter().copied());
                }
            }
            self.schema.elements[index].substitutable_by = members;
        }
        Ok(())
    }
}

/// Names a target namespace for a diagnostic.
fn describe_namespace(namespace: Option<&str>) -> String {
    match namespace {
        Some(uri) => format!("`{uri}`"),
        None => "none".to_owned(),
    }
}

/// The `<restriction>` or `<extension>` element that gives a redefinition its
/// base, wherever it sits under a `<simpleType>` or `<complexType>`.
fn find_self_derivation(doc: &Document, node: NodeId) -> Option<NodeId> {
    for child in child_elements(doc, node) {
        match xsd_name(doc, child) {
            Some("restriction" | "extension") => return Some(child),
            Some("simpleContent" | "complexContent") => {
                return find_self_derivation(doc, child);
            }
            _ => {}
        }
    }
    None
}

/// Every `<group ref>` (or `<attributeGroup ref>`) anywhere below `node`.
fn self_references(doc: &Document, node: NodeId, wanted: &str) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut stack = child_elements(doc, node);
    while let Some(current) = stack.pop() {
        if xsd_name(doc, current) == Some(wanted)
            && doc.get_attribute_ns(current, None, "ref").is_some()
        {
            found.push(current);
        }
        stack.extend(child_elements(doc, current));
    }
    found
}

/// Remembers a redefinition that has no self-reference, so that
/// *src-redefine.6.2.2* / *7.2.2* can be checked once both components exist.
fn record_pending(
    out: &mut Vec<(RedefineKind, ExpandedName, ExpandedName)>,
    pending: &[(RedefineKind, ExpandedName)],
    kind: RedefineKind,
    names: Option<(ExpandedName, ExpandedName)>,
) {
    let Some((real, hidden)) = names else {
        return;
    };
    if pending
        .iter()
        .any(|(candidate, name)| *candidate == kind && *name == real)
    {
        out.push((kind, real, hidden));
    }
}
