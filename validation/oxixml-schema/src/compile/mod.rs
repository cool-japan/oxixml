//! Schema assembly: loading schema documents, registering their global names,
//! and turning them into the component model.

mod checks;
mod document;
mod licensing;
mod locate;
mod particles;
mod register;
mod restriction;
mod subsume;
mod types;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use oxixml_dom::{Document, NodeId};
use oxixml_qname::ExpandedName;

use crate::components::{
    AttrGroupId, AttributeId, DerivationSet, ElementId, Facets, GroupId, NotationId,
    SimpleTypeInfo, TypeDefinition, TypeId, TypeKind, ValueConstraint, Variety,
};
use crate::error::SchemaError;
use crate::names::XsdVersion;
use crate::parse::{
    NodePath, attr, attr_token, child_elements, derivation_set, node_path, parse_document,
    resolve_qname, xsd_name,
};
use crate::resolver::{FileSystemResolver, NullResolver, SchemaResolver};
use crate::schema::Schema;
use crate::{builtins, simple};

use locate::Component;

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
    /// Where the document sits in [`Compiler::docs`], so that a component
    /// reached through it can record a [`Source`] pointing back at it.
    pub index: usize,
    pub uri: String,
    pub doc: Rc<Document>,
    pub root: NodeId,
    pub target_namespace: Option<String>,
    /// Which namespaces this document may name in a `QName` reference — see
    /// [`licensing`]. Shared rather than copied, because [`Compiler::info`]
    /// clones a whole `DocInfo` for every component it builds.
    pub licence: Rc<licensing::Licence>,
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
    /// What the host has installed. Without one, only a document read by
    /// [`add_file`](Self::add_file) has its references followed.
    resolver: Option<Box<dyn SchemaResolver>>,
    docs: Vec<DocInfo>,
    seen: HashSet<String>,
    /// The text of every schema document taken in so far, paired with the
    /// namespace a *chameleon* include would absorb it into, so that a second
    /// `xs:import` reaching the same document under a different spelling of
    /// its location is recognised as the document it already has.
    contents: HashSet<(Option<String>, String)>,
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
    /// How deeply the elements of a schema document may nest before assembly
    /// refuses to read it.
    ///
    /// Everything that reads a schema document — conditional inclusion, the
    /// schema representation constraints, the particle and type builders —
    /// walks its element tree by recursion, so an arbitrarily deep document
    /// would otherwise consume an arbitrary amount of stack and abort the
    /// process. Checking the depth once, as the document is taken in, bounds
    /// every one of those walks at the door; a document that nests deeper is
    /// reported as a `src-max-depth` error like any other malformed one.
    ///
    /// The ceiling is far beyond what a schema document written by hand or by a
    /// tool reaches — the deepest in the W3C XML Schema Test Suite nests
    /// sixteen elements — and is deliberately the same as the one instance
    /// assessment observes,
    /// [`validate::MAX_DEPTH`](crate::validate::MAX_DEPTH).
    pub const MAX_DEPTH: usize = 256;

    /// How long a chain of named definitions may get before assembly refuses to
    /// follow it.
    ///
    /// A type whose base is a type whose base is a type, or a model group
    /// referring to a model group referring to a model group, is built by
    /// recursion: one turn for each link. A *cycle* among them is already
    /// caught — the component half-built when the chain comes back to it is
    /// still marked as being built — but a chain is perfectly legal and as long
    /// as the document cares to make it, and 20 000 `xs:group` definitions fit
    /// comfortably in a megabyte.
    ///
    /// The ceiling is half of [`MAX_DEPTH`](Self::MAX_DEPTH) because a link
    /// costs far more stack than an element of the document tree does: each one
    /// carries a whole particle and the definition it is being read into, over
    /// several frames, and an unoptimized build overflows an ordinary thread
    /// stack somewhere under two hundred links. Schemas written to be read
    /// nest a handful of links deep, so the ceiling is out of their way.
    pub const MAX_DEFINITION_CHAIN: usize = Self::MAX_DEPTH / 2;

    /// A new, empty set targeting XML Schema 1.0.
    ///
    /// Without [`with_resolver`](Self::with_resolver) the `schemaLocation`s of
    /// a document given as text are ignored, as those that lead nowhere are:
    /// the text chooses them, and nothing has said that it may read files.
    #[must_use]
    pub fn new() -> Self {
        Self {
            version: XsdVersion::V1_0,
            resolver: None,
            docs: Vec::new(),
            seen: HashSet::new(),
            contents: HashSet::new(),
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

    /// Installs the resolver of every `schemaLocation`, whichever way the
    /// document that carries it is added.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Box<dyn SchemaResolver>) -> Self {
        self.resolver = Some(resolver);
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
    /// resolver of the set, and ignored where it has none: the URI is a name,
    /// not a permission to read what lies beside it.
    ///
    /// # Errors
    ///
    /// Returns a `src-…` error when the text is not well-formed XML — located,
    /// through [`SchemaError::location`], at the line and column where the
    /// parser found the problem — or its document element is not `xs:schema`.
    pub fn add_document(&mut self, uri: Option<&str>, text: &str) -> Result<(), SchemaError> {
        self.add(uri, text, &mut NullResolver)
    }

    /// Adds a document whose references are followed through the resolver of
    /// the set, or else through `fallback`.
    fn add(
        &mut self,
        uri: Option<&str>,
        text: &str,
        fallback: &mut dyn SchemaResolver,
    ) -> Result<(), SchemaError> {
        let uri = match uri {
            Some(uri) => uri.to_owned(),
            None => {
                self.inline_count += 1;
                format!("#inline{}", self.inline_count)
            }
        };
        if let Some(index) = self.push_document(uri, text, None, false)? {
            self.load_references(index, fallback)?;
        }
        Ok(())
    }

    /// Adds the document that the resolver of the set finds at `location`, if
    /// it finds one.
    pub(crate) fn add_location(&mut self, location: &str, base: &str) -> Result<(), SchemaError> {
        let found = match &mut self.resolver {
            Some(resolver) => resolver.resolve(location, Some(base))?,
            None => None,
        };
        match found {
            Some(found) => self.add_document(Some(&found.uri), &found.text),
            None => Ok(()),
        }
    }

    /// Adds a schema document read from the file system.
    ///
    /// The references it makes are followed through the resolver of the set.
    /// Without one they are read from the file system as well, wherever they
    /// point.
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
        self.add(
            Some(&path.to_string_lossy()),
            &text,
            &mut FileSystemResolver::new(),
        )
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
            attribute_state: HashMap::new(),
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
            origins: locate::Origins::default(),
            idc_ref_pending: Vec::new(),
            chain_depth: 0,
            attr_group_edges: Vec::new(),
            current_attr_group: None,
            pending_element_types: Vec::new(),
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
        deduplicate: bool,
    ) -> Result<Option<usize>, SchemaError> {
        // A document reached a second time contributes nothing new, whichever
        // of `xs:include`, `xs:import`, `xs:redefine` or `xs:override` led back
        // to it, so the load simply stops here rather than going round again.
        //
        // Circularity is not by itself an error — `saxonData/Override/over023`
        // is titled "A permissible circular `xs:override`" — and for the one
        // shape where it might be, a circular `xs:redefine`, the test suite
        // contradicts itself: `msData/schema/schU1` is a pair of documents that
        // redefine each other and is expected **valid** (as a test the working
        // group recorded as disputed, W3C bug 4135), while
        // `ibmData/schema_invalid/S4_2_4/s4_2_4si01` is the same shape and is
        // expected **invalid**. Closing the cycle silently answers the first
        // and not the second; that is the trade, recorded here rather than
        // hidden.
        if !self.seen.insert(uri.clone()) {
            return Ok(None);
        }
        // §4.2.6.2: the `schemaLocation` of an `xs:import` is a *hint*, and a
        // processor that already has the schema components the import asks for
        // is free to ignore it. Two spellings of one location — `Schz012_b.xsd`
        // beside `schZ012_b.xsd`, which name the same file on a case-folding
        // file system — otherwise read the same document twice and collide with
        // themselves over every global it declares
        // (`msData/schema/schZ012_b`, `schZ012_c`). Identical text means
        // identical `targetNamespace` and identical components, so the second
        // reading contributes nothing; `xs:include`, `xs:redefine` and
        // `xs:override` are left alone, since what they bring in depends on the
        // document that names them rather than only on the text.
        //
        // The namespace a *chameleon* include would absorb the document into is
        // part of the key, because the same text read into two namespaces is
        // two different sets of components.
        let known = !self
            .contents
            .insert((chameleon_namespace.clone(), text.to_owned()));
        if deduplicate && known {
            return Ok(None);
        }
        let mut doc = parse_document(&uri, text)?;
        // The depth is checked before anything walks the tree, so that every
        // recursion below this point is bounded by construction.
        if let Some(root) = doc.document_element()
            && nesting_exceeds(&doc, root, Self::MAX_DEPTH)
        {
            return Err(SchemaError::new(
                "src-max-depth",
                format!(
                    "the elements of `{uri}` nest deeper than the maximum of {} elements",
                    Self::MAX_DEPTH
                ),
            )
            .within(&doc, root, &uri));
        }
        // Conditional inclusion runs before anything else looks at the
        // document: a guarded element that this version does not want must not
        // even be checked against the schema for schemas.
        let mut disabled = false;
        if let Some(root) = doc.document_element() {
            disabled = !crate::versioning::prune(&mut doc, root, self.version)
                .map_err(|error| error.within(&doc, root, &uri))?;
        }
        let doc = doc;
        let root = doc.document_element().ok_or_else(|| {
            SchemaError::new("src-schema", format!("`{uri}` has no document element"))
        })?;
        let locate = |error: SchemaError| error.within(&doc, root, &uri);
        if xsd_name(&doc, root) != Some("schema") {
            return Err(locate(SchemaError::new(
                "src-schema",
                format!("the document element of `{uri}` is not `xs:schema`"),
            )));
        }
        let declared_namespace = attr(&doc, root, "targetNamespace").map(str::to_owned);
        let chameleon = declared_namespace.is_none() && chameleon_namespace.is_some();
        let target_namespace = declared_namespace.or(chameleon_namespace);
        let block_default = match attr(&doc, root, "blockDefault") {
            Some(text) => derivation_set(
                text,
                &["extension", "restriction", "substitution"],
                "blockDefault",
            )
            .map_err(locate)?,
            None => DerivationSet::empty(),
        };
        let final_default = match attr(&doc, root, "finalDefault") {
            Some(text) => derivation_set(
                text,
                &["extension", "restriction", "list", "union"],
                "finalDefault",
            )
            .map_err(locate)?,
            None => DerivationSet::empty(),
        };
        crate::represent::check_document(&doc, root, self.version).map_err(locate)?;
        document::check(&doc, root).map_err(locate)?;
        let element_form_qualified =
            attr_token(&doc, root, "elementFormDefault").as_deref() == Some("qualified");
        let attribute_form_qualified =
            attr_token(&doc, root, "attributeFormDefault").as_deref() == Some("qualified");
        let licence = Rc::new(licensing::Licence::of(
            &doc,
            root,
            target_namespace.as_deref(),
        ));
        self.docs.push(DocInfo {
            index: self.docs.len(),
            uri,
            doc: Rc::new(doc),
            root,
            target_namespace,
            licence,
            chameleon,
            disabled,
            element_form_qualified,
            attribute_form_qualified,
            block_default,
            final_default,
        });
        Ok(Some(self.docs.len() - 1))
    }

    fn load_references(
        &mut self,
        index: usize,
        fallback: &mut dyn SchemaResolver,
    ) -> Result<(), SchemaError> {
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
                let locate = |error: SchemaError| info.locate(error, child);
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
                    return Err(locate(SchemaError::new(
                        "src-import.1.2",
                        "an `xs:import` without a `namespace` needs the importing document to have a `targetNamespace`",
                    )));
                }
                if importing && imported_namespace.as_deref() == info.target_namespace.as_deref() {
                    return Err(locate(SchemaError::new(
                        "src-import.1.1",
                        "an `xs:import` may not name the importing document's own target namespace",
                    )));
                }
                let Some(location) = attr_token(&info.doc, child, "schemaLocation") else {
                    continue;
                };
                let base = if info.uri.starts_with('#') {
                    None
                } else {
                    Some(info.uri.as_str())
                };
                let resolved = match &mut self.resolver {
                    Some(resolver) => resolver.resolve(&location, base),
                    None => fallback.resolve(&location, base),
                };
                let Some(resolved) = resolved.map_err(locate)? else {
                    continue;
                };
                if !importing {
                    self.locations
                        .insert((current, child), resolved.uri.clone());
                }
                if let Some(added) =
                    self.push_document(resolved.uri, &resolved.text, chameleon, importing)?
                {
                    // §4.2.3 *src-import.3.1/3.2*: what an `xs:import` finds
                    // must carry exactly the `namespace` the import names —
                    // and no `targetNamespace` at all when the import names
                    // none.
                    if importing && self.docs[added].target_namespace != imported_namespace {
                        return Err(locate(SchemaError::new(
                            "src-import.3.1",
                            format!(
                                "`{}` has target namespace {} but is imported for {}",
                                self.docs[added].uri,
                                describe_namespace(self.docs[added].target_namespace.as_deref()),
                                describe_namespace(imported_namespace.as_deref())
                            ),
                        )));
                    }
                    // §4.2.1 *src-include.2.1*: what an `xs:include`,
                    // `xs:redefine` or `xs:override` finds must have either the
                    // including document's target namespace or none at all —
                    // the *chameleon* case (`msData/schema/schC2`).
                    if !importing
                        && !self.docs[added].chameleon
                        && self.docs[added].target_namespace != info.target_namespace
                    {
                        return Err(locate(SchemaError::new(
                            "src-include.2.1",
                            format!(
                                "`{}` has target namespace {}, which is not the including \
                                 document's {}",
                                self.docs[added].uri,
                                describe_namespace(self.docs[added].target_namespace.as_deref()),
                                describe_namespace(info.target_namespace.as_deref())
                            ),
                        )));
                    }
                    queue.push(added);
                }
            }
        }
        Ok(())
    }
}

/// The identifier of the component at `index` of its arena.
fn as_id(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// The keys of a source map in identifier order — which, since identifiers are
/// handed out as globals are registered, is document order.
fn sorted_keys(sources: &HashMap<u32, Source>) -> Vec<u32> {
    let mut keys: Vec<u32> = sources.keys().copied().collect();
    keys.sort_unstable();
    keys
}

/// Whether the element tree rooted at `root` nests deeper than `limit`.
///
/// Walked with an explicit stack, so that measuring a hostile document cannot
/// itself do what the measurement is there to prevent, and stopped as soon as
/// the answer is known rather than walking the whole tree for a depth nobody
/// asked for.
fn nesting_exceeds(doc: &Document, root: NodeId, limit: usize) -> bool {
    let mut stack = vec![(root, 1usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > limit {
            return true;
        }
        stack.extend(
            doc.children(node)
                .filter(|child| doc.kind(*child) == Some(oxixml_dom::NodeKind::Element))
                .map(|child| (child, depth + 1)),
        );
    }
    false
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
    pub attribute_state: HashMap<u32, BuildState>,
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
    /// Where the components that no source map lists are written.
    pub origins: locate::Origins,
    /// `<xs:key ref="…"/>` and its siblings, as `(element, name, location)`.
    /// The referent may be written after the reference, so they are resolved
    /// once every declaration is built.
    pub idc_ref_pending: Vec<(
        ElementId,
        ExpandedName,
        crate::components::IdcCategory,
        NodePath,
    )>,
    /// How many named definitions are being built inside one another right
    /// now — the length of the chain of `ref`s and `base`s that reached the
    /// one currently in hand.
    ///
    /// A *cycle* is already caught by [`BuildState::Building`], but a chain is
    /// perfectly legal and as long as the document cares to make it: a group
    /// referring to a group referring to a group is built by recursion, one
    /// turn per link, so a document holding tens of thousands of links would
    /// exhaust the stack. The chain is therefore bounded like everything else
    /// that reads a schema document, at [`SchemaSet::MAX_DEFINITION_CHAIN`].
    pub chain_depth: usize,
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
    /// Direct references between attribute groups, as `(from, to)` pairs,
    /// recorded while each group's definition is built. XSD 1.1 §3.6.6 permits
    /// an attribute group to refer to itself directly or through a cycle; its
    /// {attribute uses} are then the least fixed point over these edges, which
    /// [`Compiler::close_attribute_group_cycles`] computes once every group has
    /// been built, so a group reached only through the far side of a cycle still
    /// contributes its attributes.
    pub attr_group_edges: Vec<(AttrGroupId, AttrGroupId)>,
    /// The attribute group whose definition is being built right now, so a
    /// reference it makes can be recorded in [`Compiler::attr_group_edges`].
    pub current_attr_group: Option<AttrGroupId>,
    /// Anonymous type definitions written inside an element declaration whose
    /// construction has been put off until every named component is built.
    ///
    /// An element declaration is a component in its own right: the model group
    /// or type definition it is written inside reaches it, but what its *type*
    /// is written in terms of belongs to the element, not to them. §3.8.6
    /// *Model Group Correct* clause 2 forbids a group that contains itself
    /// "within the {particles} of the group", and §3.4.6 *ct-props-correct*
    /// clause 3 forbids a type reachable from itself by {base type
    /// definition}s — neither of which a reference made from inside an element
    /// declaration's own type takes part in. Building that type eagerly would
    /// walk straight back into the definition still in hand and report a cycle
    /// that is not there (`msData/additional/addB077`,
    /// `msData/particles/particlesZ010`, `particlesEb041`). Naming the type
    /// instead of writing it inline was always allowed for the same reason, so
    /// deferring gives the inline spelling the behaviour the named one has.
    pub pending_element_types: Vec<TypeId>,
}

impl Compiler {
    fn run(&mut self) -> Result<(), SchemaError> {
        self.register_globals()?;
        self.register_redefinitions()?;

        // The sources are held in hash maps, whose iteration order varies from
        // run to run. Components are built in identifier order — which is the
        // order they were registered in, and so document order — so that a
        // schema document with more than one thing wrong with it reports the
        // *same* one every time. Whether assembly succeeds does not depend on
        // the order; which of several errors it reports otherwise would.
        // Attribute groups are built — and their XSD 1.1 reference cycles closed
        // to a fixed point — before the complex types that reference them, so a
        // type inlines a group's *complete* {attribute uses} rather than the
        // partial set a group entered second in a cycle would otherwise hold.
        // An attribute group depends only on simple types (an attribute cannot
        // carry a complex type) and other attribute groups, so nothing it needs
        // is left unbuilt by taking it first.
        for raw in sorted_keys(&self.attr_group_source) {
            self.ensure_attribute_group(AttrGroupId(raw))?;
        }
        self.close_attribute_group_cycles();
        for raw in sorted_keys(&self.type_source) {
            self.ensure_type(TypeId(raw))?;
        }
        for raw in sorted_keys(&self.group_source) {
            self.ensure_group(GroupId(raw))?;
        }
        for raw in sorted_keys(&self.attribute_source) {
            self.build_global_attribute(AttributeId(raw))?;
        }
        for raw in sorted_keys(&self.element_source) {
            self.build_global_element(ElementId(raw))?;
        }
        for raw in sorted_keys(&self.notation_source) {
            self.build_notation(NotationId(raw))?;
        }
        self.build_deferred_element_types()?;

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

    /// Enters one more link of a chain of named definitions, refusing to go
    /// past [`SchemaSet::MAX_DEFINITION_CHAIN`] of them.
    ///
    /// `what` names the kind of definition, for the message.
    pub(crate) fn enter_definition(&mut self, what: &str) -> Result<(), SchemaError> {
        if self.chain_depth >= SchemaSet::MAX_DEFINITION_CHAIN {
            return Err(SchemaError::new(
                "src-max-depth",
                format!(
                    "the chain of definitions reaching this {what} is longer than the maximum of \
                     {} links",
                    SchemaSet::MAX_DEFINITION_CHAIN
                ),
            ));
        }
        self.chain_depth += 1;
        Ok(())
    }

    /// Leaves the link [`Compiler::enter_definition`] entered.
    ///
    /// Called on the way out whether the definition was built or not, so that
    /// one failure cannot leave the count permanently raised.
    pub(crate) fn leave_definition(&mut self) {
        self.chain_depth = self.chain_depth.saturating_sub(1);
    }

    /// Resolves a `QName` reference written at `node` in document `index`,
    /// honouring both chameleon inclusion and a `redefine` self-reference, and
    /// refusing a namespace the referring document was never licensed to name.
    ///
    /// # Errors
    ///
    /// Reports `src-resolve` when the `QName` does not resolve at all, and
    /// when it resolves into a namespace the document neither declares as its
    /// target namespace nor imports ([`licensing`]).
    pub(crate) fn reference(
        &self,
        info: &DocInfo,
        node: NodeId,
        value: &str,
        redefine: Option<&Redefine>,
        kind: RedefineKind,
    ) -> Result<ExpandedName, SchemaError> {
        let name = self.unchecked_reference(info, node, value, redefine, kind)?;
        // A `redefine` self-reference is remapped to a hidden name in the very
        // same namespace, so checking the licence after the remapping asks the
        // same question as checking it before.
        if !info.licence.allows(name.namespace()) {
            return Err(SchemaError::new(
                "src-resolve",
                licensing::message(name.namespace(), &info.uri),
            )
            .at_node(node_path(&info.doc, node)));
        }
        Ok(name)
    }

    /// Resolves a `QName` reference **without** the licence check.
    ///
    /// Two places only compare a resolved name against another rather than
    /// looking a component up, and both belong to
    /// `check_redefinition_shape`: the search for the self-reference that
    /// makes a redefinition well-formed. A
    /// name written there that no document may name is not a use of a foreign
    /// component; it simply is not the self-reference being looked for, and
    /// reporting it as an unlicensed reference would replace the
    /// `src-redefine` diagnosis the reader wants with an unrelated one.
    pub(crate) fn unchecked_reference(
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

    /// Reserves an identifier for the anonymous type written at `node` inside
    /// an element declaration, and puts its construction off until every named
    /// component is built — see [`Compiler::pending_element_types`].
    ///
    /// The identifier is usable straight away: the element declaration keeps
    /// it as its {type definition}, and everything that looks the type up does
    /// so once assembly is over.
    pub(crate) fn defer_element_type(
        &mut self,
        info: &DocInfo,
        node: NodeId,
        redefine: Option<&Redefine>,
    ) -> TypeId {
        let id = self.push_type_stub(None);
        self.type_state[id.index()] = BuildState::NotBuilt;
        self.type_source.insert(
            id.0,
            Source {
                doc: info.index,
                node,
                redefine: redefine.cloned(),
            },
        );
        self.pending_element_types.push(id);
        id
    }

    /// Builds every type [`Compiler::defer_element_type`] put off, including
    /// the ones deferred while building them.
    fn build_deferred_element_types(&mut self) -> Result<(), SchemaError> {
        while !self.pending_element_types.is_empty() {
            for id in std::mem::take(&mut self.pending_element_types) {
                self.ensure_type(id)?;
            }
        }
        Ok(())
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
                    .at_node(location.clone())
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
                .at_node(location));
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
            let locate = |error| self.locate(error, Component::Constraint(id));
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
                })
                .map_err(locate)?;
            let target_category = self.schema.identity_constraints[target.index()].category;
            if target_category == crate::components::IdcCategory::KeyRef {
                return Err(locate(SchemaError::new(
                    "c-props-correct.1",
                    format!("`{name}` is a `keyref`, so a `keyref` may not refer to it"),
                )));
            }
            let expected = self.schema.identity_constraints[target.index()]
                .fields
                .len();
            let actual = self.schema.identity_constraints[id.index()].fields.len();
            if expected != actual {
                return Err(locate(SchemaError::new(
                    "c-props-correct.2",
                    format!("the `keyref` has {actual} fields but `{name}` has {expected}"),
                )));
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
                let error = SchemaError::new(
                    "e-props-correct.4",
                    format!(
                        "`{}` is of type `xs:ID`, so it may have no `default` or `fixed`",
                        self.schema.elements[index].name
                    ),
                );
                return Err(self.locate(error, Component::Element(ElementId(as_id(index)))));
            }
        }
        for index in 0..self.schema.attributes.len() {
            if self.schema.attributes[index].value_constraint.is_some()
                && self.is_id_typed(self.schema.attributes[index].type_id)
            {
                let error = SchemaError::new(
                    "a-props-correct.3",
                    format!(
                        "`{}` is of type `xs:ID`, so it may have no `default` or `fixed`",
                        self.schema.attributes[index].name
                    ),
                );
                return Err(self.locate(error, Component::Attribute(AttributeId(as_id(index)))));
            }
        }
        for index in 0..self.schema.elements.len() {
            let Some(constraint) = self.schema.elements[index].value_constraint.clone() else {
                continue;
            };
            let type_id = self.schema.elements[index].type_id;
            let resolved = self
                .evaluate_constraint(type_id, constraint, "e-props-correct.2")
                .map_err(|error| self.locate(error, Component::Element(ElementId(as_id(index)))))?;
            self.schema.elements[index].value_constraint = Some(resolved);
        }
        for index in 0..self.schema.attributes.len() {
            let Some(constraint) = self.schema.attributes[index].value_constraint.clone() else {
                continue;
            };
            let type_id = self.schema.attributes[index].type_id;
            let resolved = self
                .evaluate_constraint(type_id, constraint, "a-props-correct.2")
                .map_err(|error| {
                    self.locate(error, Component::Attribute(AttributeId(as_id(index))))
                })?;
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
                    use_.value_constraint = Some(
                        self.evaluate_constraint(type_id, constraint, "a-props-correct.2")
                            .map_err(|error| {
                                self.locate(error, Component::Attribute(use_.attribute))
                            })?,
                    );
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
