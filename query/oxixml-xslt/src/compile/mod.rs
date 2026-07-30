//! Compiling a stylesheet module tree into the executable form the engine runs.

mod decl;
mod env;
mod instr;
mod ir;

pub(crate) use env::{Avt, AvtPart};
pub use env::{StaticEnv, XsltVersion};
pub(crate) use ir::*;

use crate::error::{XsltError, XsltResult};
use crate::names::{XSLT_NAMESPACE, is_xslt};
use crate::resolve::Resolver;
use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};
use oxixml_qname::XML_NAMESPACE;
use std::collections::HashSet;
use std::sync::Arc;

/// A stylesheet module flattened into its top-level declarations.
struct Module {
    declarations: Vec<(NodeRef, StaticEnv)>,
}

/// A `character` to `string` table declared by `xsl:character-map`.
pub(crate) type CharacterMap = std::collections::BTreeMap<char, String>;

/// The compiler's working state.
pub(crate) struct Compiler {
    pub(crate) ir: StylesheetIr,
    pub(crate) resolver: Option<Arc<dyn Resolver>>,
    pub(crate) precedence: usize,
    pub(crate) order: usize,
    /// Every `xsl:character-map`, by name.
    pub(crate) character_maps: std::collections::HashMap<ExpandedName, CharacterMap>,
    /// `(output format, character map names)` pairs, resolved once every map is known.
    pub(crate) pending_character_maps: Vec<(Option<ExpandedName>, Vec<ExpandedName>)>,
    /// `use-character-maps` written on a character map itself.
    pub(crate) pending_character_map_uses: Vec<(ExpandedName, Vec<ExpandedName>)>,
    /// The template rules written with `mode="#all"`, which every mode the package uses
    /// picks up once they are all known.
    pub(crate) all_mode_rules: Vec<usize>,
    /// `(mode, import precedence)` for every `xsl:mode` declaration, so that two at the same
    /// precedence can be reported as `XTSE0545`.
    pub(crate) mode_declarations: Vec<(ModeKey, usize)>,
    /// `(error code, kind, key, import precedence)` for every declaration whose name must be
    /// unique at the highest import precedence that declares it.
    pub(crate) declarations: Vec<(&'static str, &'static str, String, usize)>,
    /// Every `use-attribute-sets` reference, checked once all the sets are known.
    pub(crate) attribute_set_references: Vec<ExpandedName>,
    /// `(format, attribute, value, import precedence)` for every attribute written on an
    /// `xsl:decimal-format`, so that a conflict at the winning precedence can be reported.
    pub(crate) decimal_format_attributes: Vec<(Option<ExpandedName>, String, String, usize)>,
    /// The same, for `xsl:output`.
    pub(crate) output_attributes: Vec<(Option<ExpandedName>, String, String, usize)>,
    /// `(template, parameters)` for every `xsl:call-template`: the name it calls, and every
    /// non-tunnel `xsl:with-param` name *that one call site* supplies — kept per call site,
    /// rather than flattened across every call to the same template, so that one call site's
    /// missing `required="yes"` parameter is not masked by a sibling call site that does
    /// supply it.
    pub(crate) call_template_params: Vec<(ExpandedName, Vec<ExpandedName>)>,
    /// The `input-type-annotations` value each module declares, for `XTSE0265`.
    pub(crate) input_type_annotations: Vec<String>,
    /// Whether an element whose effective version is 1.0 may be evaluated at all, from
    /// [`StaticOptions::with_backwards_compatibility`](crate::StaticOptions::with_backwards_compatibility).
    pub(crate) backwards_compatibility: bool,
    /// `(name, select text, the environment it was written in)` for every global variable or
    /// parameter with a `select` attribute, so that `check_global_self_reference` can re-read
    /// each one once every global name is known.
    pub(crate) global_selects: Vec<(ExpandedName, String, StaticEnv)>,
    /// `(name, as written)` for every `xsl:result-document/@format` that named no output
    /// definition yet, checked once every declaration has been compiled.
    pub(crate) result_document_formats: Vec<(ExpandedName, String)>,
}

impl Compiler {
    pub(crate) fn new(resolver: Option<Arc<dyn Resolver>>) -> Self {
        Self {
            ir: StylesheetIr::default(),
            resolver,
            precedence: 0,
            order: 0,
            character_maps: std::collections::HashMap::new(),
            pending_character_maps: Vec::new(),
            pending_character_map_uses: Vec::new(),
            all_mode_rules: Vec::new(),
            mode_declarations: Vec::new(),
            declarations: Vec::new(),
            attribute_set_references: Vec::new(),
            decimal_format_attributes: Vec::new(),
            output_attributes: Vec::new(),
            call_template_params: Vec::new(),
            input_type_annotations: Vec::new(),
            backwards_compatibility: true,
            global_selects: Vec::new(),
            result_document_formats: Vec::new(),
        }
    }

    /// Records every namespace prefix declared anywhere in a module, and the module's
    /// `input-type-annotations`.
    fn record_module(&mut self, element: &NodeRef) {
        if let Some(value) = attribute(element, "input-type-annotations") {
            let value = value.trim().to_owned();
            if value == "strip" || value == "preserve" {
                self.input_type_annotations.push(value);
            }
        }
        let mut stack = vec![element.clone()];
        while let Some(node) = stack.pop() {
            for binding in node.namespaces() {
                if let Some(name) = binding.node_name() {
                    self.ir
                        .declared_prefixes
                        .insert(name.local_name().to_owned());
                }
            }
            for child in node.children() {
                if child.node_kind() == NodeKind::Element {
                    stack.push(child);
                }
            }
        }
    }

    /// Records a declaration whose name must be unique at its highest import precedence.
    pub(crate) fn declare(
        &mut self,
        code: &'static str,
        kind: &'static str,
        key: impl Into<String>,
    ) {
        let precedence = self.precedence;
        self.declarations.push((code, kind, key.into(), precedence));
    }

    /// Compiles a whole stylesheet, starting from the document node or document element of the
    /// principal module.
    ///
    /// # Errors
    ///
    /// `XTSE0165` when the root is not a stylesheet, plus every static error the declarations
    /// raise.
    pub(crate) fn compile(&mut self, root: &NodeRef, base_uri: Option<String>) -> XsltResult<()> {
        let element = document_element(root).ok_or_else(|| {
            XsltError::stat1c("XTSE0165", "a stylesheet must have a document element")
        })?;
        // A stylesheet packaged as `xsl:package` needs the whole packaging model, a documented
        // gap; it is reported under this crate's own code rather than mis-compiled as a
        // simplified stylesheet.
        if xslt_local_name(&element) == Some("package") {
            return Err(XsltError::stat1c(
                "OXIXML0001",
                "`xsl:package` is not implemented",
            ));
        }
        let mut env = StaticEnv::new(XsltVersion::V10);
        env.set_base_uri(base_uri.or_else(|| element.base_uri()));
        let env = element_env(&element, &env)?;
        self.ir.version = env.version();
        self.ir.default_collation = env.default_collation().map(str::to_owned);

        crate::validate::validate_module(&element, env.version())?;
        self.record_module(&element);
        let mut modules = Vec::new();
        let mut visited = HashSet::new();
        let principal = self.expand(&element, &env, &mut modules, &mut visited)?;
        modules.push(principal);

        // A call to a stylesheet function must compile wherever it is written, so every
        // `xsl:function` is discovered before any expression is.
        let user_functions = Arc::new(scan_user_functions(&modules)?);
        // `xsl:output` is compiled first, whatever order the declarations were written in, so
        // that an `xsl:result-document` can be resolved against the named output definitions
        // however late they were declared.
        for (precedence, module) in modules.iter().enumerate() {
            self.precedence = precedence;
            for (node, env) in &module.declarations {
                if xslt_local_name(node) == Some("output") {
                    decl::compile_declaration(self, node, env)?;
                }
            }
        }
        for (precedence, mut module) in modules.into_iter().enumerate() {
            self.precedence = precedence;
            for (node, env) in &mut module.declarations {
                if xslt_local_name(node) == Some("output") {
                    continue;
                }
                env.set_user_functions(Arc::clone(&user_functions));
                self.order += 1;
                decl::compile_declaration(self, node, env)?;
            }
        }
        self.finish()
    }

    /// Expands one module: its imports become separate modules of lower precedence, its
    /// includes are folded into it.
    fn expand(
        &mut self,
        element: &NodeRef,
        env: &StaticEnv,
        imports: &mut Vec<Module>,
        visited: &mut HashSet<String>,
    ) -> XsltResult<Module> {
        let mut declarations = Vec::new();
        if !is_stylesheet_element(element) {
            // A simplified stylesheet: the whole literal result element is one template.
            declarations.push((element.clone(), env.clone()));
            return Ok(Module { declarations });
        }
        if let Some(version) = attribute(element, "version") {
            let mut env = env.clone();
            env.set_version_text(&version);
            return self.expand_children(element, &env, imports, visited, declarations);
        }
        self.expand_children(element, env, imports, visited, declarations)
    }

    fn expand_children(
        &mut self,
        element: &NodeRef,
        env: &StaticEnv,
        imports: &mut Vec<Module>,
        visited: &mut HashSet<String>,
        mut declarations: Vec<(NodeRef, StaticEnv)>,
    ) -> XsltResult<Module> {
        for child in element.children() {
            if child.node_kind() != NodeKind::Element {
                continue;
            }
            let child_env = element_env(&child, env)?;
            match xslt_local_name(&child) {
                Some("import") | Some("include") => {
                    let importing = xslt_local_name(&child) == Some("import");
                    let Some(href) = attribute(&child, "href") else {
                        return Err(XsltError::stat1c(
                            "XTSE0165",
                            "xsl:import and xsl:include require an href attribute",
                        ));
                    };
                    let module = self.load_module(&href, &child_env, visited, importing)?;
                    let Some((root, module_env)) = module else {
                        return Err(XsltError::stat1c(
                            "XTSE0165",
                            format!("the stylesheet module `{href}` could not be retrieved"),
                        ));
                    };
                    let Some(module_element) = document_element(&root) else {
                        return Err(XsltError::stat1c(
                            "XTSE0165",
                            format!("the stylesheet module `{href}` has no document element"),
                        ));
                    };
                    crate::validate::validate_module(&module_element, module_env.version())?;
                    self.record_module(&module_element);
                    let loaded = module_env.base_uri().map(str::to_owned);
                    let expanded = self.expand(&module_element, &module_env, imports, visited)?;
                    // `visited` records the chain currently being expanded, not every module
                    // ever loaded: XSLT 3.0 §3.10 forbids a module that *contains itself*, and
                    // says nothing against two modules that each import a third. Dropping the
                    // entry on the way back out keeps a diamond legal while a cycle is still
                    // caught on the way in.
                    if let Some(loaded) = loaded {
                        visited.remove(&loaded);
                    }
                    if importing {
                        imports.push(expanded);
                    } else {
                        declarations.extend(expanded.declarations);
                    }
                }
                _ => declarations.push((child, child_env)),
            }
        }
        Ok(Module { declarations })
    }

    fn load_module(
        &self,
        href: &str,
        env: &StaticEnv,
        visited: &mut HashSet<String>,
        importing: bool,
    ) -> XsltResult<Option<(NodeRef, StaticEnv)>> {
        let Some(resolver) = &self.resolver else {
            return Ok(None);
        };
        let resolved = resolver.resolve_uri(href, env.base_uri());
        if !visited.insert(resolved.clone()) {
            // XSLT 3.0 §3.10 gives the two directions separate codes: `XTSE0180` for a module
            // that includes itself, `XTSE0210` for one that imports itself.
            let code = if importing { "XTSE0210" } else { "XTSE0180" };
            return Err(XsltError::stat1c(
                code,
                format!("the stylesheet module `{resolved}` refers to itself"),
            ));
        }
        let Some(node) = resolver.stylesheet(&resolved) else {
            return Ok(None);
        };
        let mut module_env = StaticEnv::new(env.version());
        module_env.set_base_uri(Some(resolved));
        Ok(Some((node, module_env)))
    }

    /// Applies the finishing touches: resolving character maps, sorting the template rules and
    /// recording whether any whitespace stripping is in force.
    fn finish(&mut self) -> XsltResult<()> {
        // XSLT 3.0 §4.3: two modules of one package may not disagree about whether the type
        // annotations of the source are stripped.
        if self
            .input_type_annotations
            .iter()
            .any(|value| value == "strip")
            && self
                .input_type_annotations
                .iter()
                .any(|value| value == "preserve")
        {
            return Err(XsltError::stat1c(
                "XTSE0265",
                "one module specifies input-type-annotations=\"strip\" and another \"preserve\"",
            ));
        }
        for (name, written) in std::mem::take(&mut self.result_document_formats) {
            if !self.ir.named_outputs.contains_key(&name) {
                return Err(XsltError::stat1c(
                    "XTDE1460",
                    format!("`{written}` names no xsl:output declaration"),
                ));
            }
        }
        self.check_character_maps()?;
        // A character map may itself use other character maps.
        for (owner, used) in std::mem::take(&mut self.pending_character_map_uses) {
            let mut merged = CharacterMap::new();
            for name in used {
                if let Some(map) = self.character_maps.get(&name) {
                    merged.extend(map.iter().map(|(key, value)| (*key, value.clone())));
                }
            }
            if let Some(map) = self.character_maps.get(&owner) {
                merged.extend(map.iter().map(|(key, value)| (*key, value.clone())));
            }
            self.character_maps.insert(owner, merged);
        }
        for (format, names) in std::mem::take(&mut self.pending_character_maps) {
            let mut merged = CharacterMap::new();
            for name in names {
                if let Some(map) = self.character_maps.get(&name) {
                    merged.extend(map.iter().map(|(key, value)| (*key, value.clone())));
                }
            }
            match format {
                None => self.ir.output.character_map = merged,
                Some(name) => {
                    if let Some(properties) = self.ir.named_outputs.get(&name) {
                        let mut updated = (**properties).clone();
                        updated.character_map = merged;
                        self.ir.named_outputs.insert(name, Arc::new(updated));
                    }
                }
            }
        }
        // A rule written with `mode="#all"` belongs to every mode the package uses, which is
        // only known once every declaration has been compiled (XSLT 3.0 §6.4).
        if !self.all_mode_rules.is_empty() {
            self.ir.modes.entry(ModeKey::Default).or_default();
            let rules = std::mem::take(&mut self.all_mode_rules);
            for mode in self.ir.modes.values_mut() {
                mode.rules.extend(rules.iter().copied());
            }
        }
        self.ir.strips_any_space = self.ir.space_controls.iter().any(|control| control.strip);
        let precedence: Vec<(usize, f64, usize)> = self
            .ir
            .templates
            .iter()
            .map(|template| {
                (
                    template.import_precedence,
                    template.priority,
                    template.declaration_order,
                )
            })
            .collect();
        self.check_attribute_set_cycles()?;
        self.check_mode_declarations()?;
        self.check_unique_declarations()?;
        self.check_attribute_set_references()?;
        self.check_namespace_aliases()?;
        self.check_decimal_formats()?;
        self.check_output_declarations()?;
        self.check_call_template_params()?;
        self.check_global_self_reference()?;
        for mode in self.ir.modes.values_mut() {
            mode.rules.sort_by(|left, right| {
                let a = precedence.get(*left).copied().unwrap_or_default();
                let b = precedence.get(*right).copied().unwrap_or_default();
                b.0.cmp(&a.0)
                    .then(b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
                    .then(b.2.cmp(&a.2))
            });
        }
        Ok(())
    }

    /// Rejects two `xsl:output` declarations that give one serialization parameter different
    /// values at the winning import precedence.
    ///
    /// # Errors
    ///
    /// `XTSE1560`, from [XSLT 3.0 §26.1](https://www.w3.org/TR/xslt-30/#serialization).
    fn check_output_declarations(&self) -> XsltResult<()> {
        for (index, (name, attribute, value, precedence)) in
            self.output_attributes.iter().enumerate()
        {
            // These two accumulate rather than conflict.
            if matches!(
                attribute.as_str(),
                "cdata-section-elements" | "use-character-maps"
            ) {
                continue;
            }
            let overridden = self.output_attributes.iter().any(
                |(other, other_attribute, _, other_precedence)| {
                    other == name && other_attribute == attribute && other_precedence > precedence
                },
            );
            if overridden {
                continue;
            }
            let conflict = self.output_attributes[..index].iter().any(
                |(other, other_attribute, other_value, other_precedence)| {
                    other == name
                        && other_attribute == attribute
                        && other_precedence == precedence
                        && other_value != value
                },
            );
            if conflict {
                return Err(XsltError::stat1c(
                    "XTSE1560",
                    format!("two `xsl:output` declarations disagree about `{attribute}`"),
                ));
            }
        }
        Ok(())
    }

    /// Rejects an `xsl:with-param` of `xsl:call-template` that names no parameter of the
    /// template it calls, and — statically knowable exactly because `xsl:call-template` names
    /// its target — that every `required="yes"` non-tunnel parameter of that template is among
    /// them.
    ///
    /// A *tunnel* parameter is not checked here: it need not appear as a sibling `with-param`
    /// at all, since it can instead be inherited from an enclosing `xsl:apply-templates` or
    /// `xsl:call-template`'s own tunnel set, which this per-call-site view cannot see.
    ///
    /// # Errors
    ///
    /// `XTSE0680` for a supplied name the template does not declare, `XTSE0690` for a
    /// `required="yes"` parameter no `xsl:with-param` at the call site supplies — both
    /// [XSLT 3.0 §10.1.1](https://www.w3.org/TR/xslt-30/#passing-parameters).
    fn check_call_template_params(&self) -> XsltResult<()> {
        for (template, supplied) in &self.call_template_params {
            let Some(index) = self.ir.named_templates.get(template) else {
                continue;
            };
            let Some(declared) = self.ir.templates.get(*index) else {
                continue;
            };
            for parameter in supplied {
                let known = declared
                    .params
                    .iter()
                    .any(|param| !param.tunnel && param.name == *parameter);
                if !known {
                    return Err(XsltError::stat1c(
                        "XTSE0680",
                        format!("the template `{template}` has no parameter named `{parameter}`"),
                    ));
                }
            }
            for param in declared.params.iter() {
                if param.required && !param.tunnel && !supplied.contains(&param.name) {
                    return Err(XsltError::stat1c(
                        "XTSE0690",
                        format!(
                            "the call to template `{template}` does not supply its required \
                             parameter `{}`",
                            param.name
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Rejects a global variable or parameter whose own `select` refers to itself.
    ///
    /// [XSLT 3.0 §9.9](https://www.w3.org/TR/xslt-30/#variable-scope): "A global variable
    /// binding element is visible everywhere in the containing package (including other
    /// stylesheet modules) **except within the `xsl:variable` or `xsl:param` element itself**
    /// and any region where it is shadowed by another variable binding." A declaration that
    /// names itself therefore refers to a variable that is not in scope, which is the *static*
    /// error `XPST0008` — not the dynamic circularity `XTDE0640`, which §9.11 reserves for a
    /// dependency that genuinely runs through other declarations. The suite settles the same
    /// question twice: variable-0120 (an overriding global that tries to read the one it
    /// overrides) requires `XPST0008`, and error-0640b accepts either code for the plain
    /// self-reference, its catalogue entry calling `XPST0008` "arguably preferable".
    ///
    /// The judgement is left to the XPath parser rather than made by inspecting the syntax
    /// tree here: each `select` is re-compiled with every *other* global name in scope and its
    /// own name out of scope, so range variables that rebind the name (`for $v in … return $v`)
    /// are handled by the same code that handles them everywhere else. Only an `XPST0008`
    /// naming the declaration's own variable is reported; anything else the strict scope
    /// rejects is left to the run-time behaviour the engine already has.
    ///
    /// # Errors
    ///
    /// `XPST0008` when a global declaration's `select` refers to the variable it declares.
    fn check_global_self_reference(&self) -> XsltResult<()> {
        let names: Vec<ExpandedName> = self
            .ir
            .globals
            .iter()
            .map(|global| global.name.clone())
            .collect();
        for (name, text, env) in &self.global_selects {
            let visible: Vec<ExpandedName> = names
                .iter()
                .filter(|declared| *declared != name)
                .cloned()
                .collect();
            let Err(error) = env.compile_expression_in_scope(text, &visible) else {
                continue;
            };
            if error.is("XPST0008") && error.message().contains(&format!("${name}")) {
                return Err(XsltError::stat1c(
                    "XPST0008",
                    format!(
                        "the global variable `${name}` is not in scope within its own \
                         declaration, so `{}` cannot refer to it",
                        text.trim()
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Rejects a `use-character-maps` naming a map the stylesheet does not declare, or a
    /// character map that uses itself.
    ///
    /// # Errors
    ///
    /// `XTSE1590` for a dangling reference, `XTSE1600` for a cycle
    /// ([XSLT 3.0 §20.1](https://www.w3.org/TR/xslt-30/#character-maps)).
    fn check_character_maps(&self) -> XsltResult<()> {
        for (_, used) in &self.pending_character_map_uses {
            for name in used {
                if !self.character_maps.contains_key(name) {
                    return Err(XsltError::stat1c(
                        "XTSE1590",
                        format!("no `xsl:character-map` is named `{name}`"),
                    ));
                }
            }
        }
        for (_, used) in &self.pending_character_maps {
            for name in used {
                if !self.character_maps.contains_key(name) {
                    return Err(XsltError::stat1c(
                        "XTSE1590",
                        format!("no `xsl:character-map` is named `{name}`"),
                    ));
                }
            }
        }
        fn visit(
            compiler: &Compiler,
            name: &ExpandedName,
            path: &mut Vec<ExpandedName>,
        ) -> XsltResult<()> {
            if path.contains(name) {
                return Err(XsltError::stat1c(
                    "XTSE1600",
                    format!("the character map `{name}` references itself"),
                ));
            }
            path.push(name.clone());
            for (owner, used) in &compiler.pending_character_map_uses {
                if owner != name {
                    continue;
                }
                for next in used {
                    visit(compiler, next, path)?;
                }
            }
            path.pop();
            Ok(())
        }
        for (owner, _) in &self.pending_character_map_uses {
            visit(self, owner, &mut Vec::new())?;
        }
        Ok(())
    }

    /// Rejects a decimal format whose declarations disagree, or whose characters overlap.
    ///
    /// # Errors
    ///
    /// `XTSE1290` when two declarations at the winning import precedence give one attribute
    /// different values, `XTSE1295` and `XTSE1300` from the format's own consistency rules.
    fn check_decimal_formats(&self) -> XsltResult<()> {
        for (index, (name, attribute, value, precedence)) in
            self.decimal_format_attributes.iter().enumerate()
        {
            let overridden = self.decimal_format_attributes.iter().any(
                |(other, other_attribute, _, other_precedence)| {
                    other == name && other_attribute == attribute && other_precedence > precedence
                },
            );
            if overridden {
                continue;
            }
            let conflict = self.decimal_format_attributes[..index].iter().any(
                |(other, other_attribute, other_value, other_precedence)| {
                    other == name
                        && other_attribute == attribute
                        && other_precedence == precedence
                        && other_value != value
                },
            );
            if conflict {
                return Err(XsltError::stat1c(
                    "XTSE1290",
                    format!("two `xsl:decimal-format` declarations disagree about `{attribute}`"),
                ));
            }
        }
        for format in self.ir.decimal_formats.values() {
            decl::check_decimal_format(format)?;
        }
        Ok(())
    }

    /// Rejects a name declared twice at the highest import precedence that declares it.
    ///
    /// # Errors
    ///
    /// The code each declaration recorded: `XTSE0630` for a global variable, `XTSE0660` for a
    /// named template, `XTSE0770` for a stylesheet function, `XTSE1580` for a character map.
    /// A conflict at a lower precedence is resolved by the higher one and is not an error.
    fn check_unique_declarations(&self) -> XsltResult<()> {
        let mut seen: Vec<(&str, &str, usize, usize)> = Vec::new();
        for (code, kind, key, precedence) in &self.declarations {
            match seen
                .iter_mut()
                .find(|(seen_kind, seen_key, _, _)| seen_kind == kind && seen_key == key)
            {
                Some(entry) if entry.2 == *precedence => entry.3 += 1,
                Some(entry) if entry.2 < *precedence => {
                    entry.2 = *precedence;
                    entry.3 = 1;
                }
                Some(_) => {}
                None => seen.push((kind, key, *precedence, 1)),
            }
            if let Some((_, key, _, _)) = seen.iter().find(|(_, _, _, count)| *count > 1) {
                return Err(XsltError::stat1c(
                    *code,
                    format!("`{key}` is declared twice at the same import precedence"),
                ));
            }
        }
        Ok(())
    }

    /// Rejects a `use-attribute-sets` naming a set the stylesheet does not declare.
    ///
    /// # Errors
    ///
    /// `XTSE0710`, which [XSLT 3.0 §10.2](https://www.w3.org/TR/xslt-30/#attribute-sets)
    /// raises for a dangling reference.
    fn check_attribute_set_references(&self) -> XsltResult<()> {
        for name in &self.attribute_set_references {
            if !self.ir.attribute_sets.contains_key(name) {
                return Err(XsltError::stat1c(
                    "XTSE0710",
                    format!("no `xsl:attribute-set` is named `{name}`"),
                ));
            }
        }
        Ok(())
    }

    /// Rejects two `xsl:namespace-alias` declarations that map the same namespace to different
    /// targets at the same import precedence.
    ///
    /// # Errors
    ///
    /// `XTSE0810`, from [XSLT 3.0 §11.1.5](https://www.w3.org/TR/xslt-30/#literal-result-element).
    fn check_namespace_aliases(&self) -> XsltResult<()> {
        for (index, (literal, target, precedence)) in self.ir.namespace_aliases.iter().enumerate() {
            let overridden =
                self.ir
                    .namespace_aliases
                    .iter()
                    .any(|(other, _, other_precedence)| {
                        other == literal && other_precedence > precedence
                    });
            if overridden {
                continue;
            }
            let conflict = self.ir.namespace_aliases[..index].iter().any(
                |(other, other_target, other_precedence)| {
                    other == literal && other_precedence == precedence && other_target != target
                },
            );
            if conflict {
                return Err(XsltError::stat1c(
                    "XTSE0810",
                    format!("`{literal}` is aliased to two namespaces at the same precedence"),
                ));
            }
        }
        Ok(())
    }

    /// Rejects a mode with two `xsl:mode` declarations at its highest import precedence.
    ///
    /// # Errors
    ///
    /// `XTSE0545`, which [XSLT 3.0 §6.6.1](https://www.w3.org/TR/xslt-30/#declaring-modes)
    /// raises when the declaration that wins on import precedence is not unique. A conflict at
    /// a lower precedence is resolved by the higher one and is not an error.
    fn check_mode_declarations(&self) -> XsltResult<()> {
        let mut seen: Vec<(ModeKey, usize, usize)> = Vec::new();
        for (mode, precedence) in &self.mode_declarations {
            match seen.iter_mut().find(|(key, _, _)| key == mode) {
                Some(entry) if entry.1 == *precedence => entry.2 += 1,
                Some(entry) if entry.1 < *precedence => {
                    entry.1 = *precedence;
                    entry.2 = 1;
                }
                Some(_) => {}
                None => seen.push((mode.clone(), *precedence, 1)),
            }
        }
        if seen.iter().any(|(_, _, count)| *count > 1) {
            return Err(XsltError::stat1c(
                "XTSE0545",
                "a mode has two `xsl:mode` declarations at the same import precedence",
            ));
        }
        Ok(())
    }

    /// Rejects an `xsl:attribute-set` that uses itself, directly or through others.
    ///
    /// # Errors
    ///
    /// `XTSE0720`, which [XSLT 3.0 §10.2](https://www.w3.org/TR/xslt-30/#attribute-sets) makes
    /// a static error.
    fn check_attribute_set_cycles(&self) -> XsltResult<()> {
        fn visit(
            compiler: &Compiler,
            name: &ExpandedName,
            path: &mut Vec<ExpandedName>,
        ) -> XsltResult<()> {
            if path.contains(name) {
                return Err(XsltError::stat1c(
                    "XTSE0720",
                    format!("the attribute set `{name}` references itself"),
                ));
            }
            path.push(name.clone());
            if let Some(definitions) = compiler.ir.attribute_sets.get(name) {
                for definition in definitions {
                    for used in &definition.uses {
                        visit(compiler, used, path)?;
                    }
                }
            }
            path.pop();
            Ok(())
        }
        for name in self.ir.attribute_sets.keys() {
            visit(self, name, &mut Vec::new())?;
        }
        Ok(())
    }
}

/// Collects the name and arity of every `xsl:function` the modules declare.
fn scan_user_functions(modules: &[Module]) -> XsltResult<Vec<(ExpandedName, usize)>> {
    let mut out = Vec::new();
    for module in modules {
        for (node, env) in &module.declarations {
            if xslt_local_name(node) != Some("function") {
                continue;
            }
            let Some(lexical) = attribute(node, "name") else {
                continue;
            };
            let name = env.resolve_attribute_name(&lexical)?;
            let arity = node
                .children()
                .into_iter()
                .filter(|child| {
                    child.node_kind() == NodeKind::Element
                        && xslt_local_name(child) == Some("param")
                })
                .count();
            if !out.iter().any(|entry| *entry == (name.clone(), arity)) {
                out.push((name, arity));
            }
        }
    }
    Ok(out)
}

/// The document element of `root`, which may itself already be an element.
pub(crate) fn document_element(root: &NodeRef) -> Option<NodeRef> {
    match root.node_kind() {
        NodeKind::Element => Some(root.clone()),
        NodeKind::Document => root
            .children()
            .into_iter()
            .find(|child| child.node_kind() == NodeKind::Element),
        _ => None,
    }
}

/// Whether `element` is `xsl:stylesheet` or `xsl:transform`.
pub(crate) fn is_stylesheet_element(element: &NodeRef) -> bool {
    matches!(
        xslt_local_name(element),
        Some("stylesheet") | Some("transform")
    )
}

/// The local name of an element in the XSLT namespace.
pub(crate) fn xslt_local_name(element: &NodeRef) -> Option<&'static str> {
    let name = element.node_name()?;
    if name.namespace() != Some(XSLT_NAMESPACE) {
        return None;
    }
    crate::names::xslt_element(name.local_name())
}

/// The value of an unprefixed attribute.
pub(crate) fn attribute(element: &NodeRef, name: &str) -> Option<String> {
    element.attributes().into_iter().find_map(|attribute| {
        let attribute_name = attribute.node_name()?;
        (attribute_name.namespace().is_none() && attribute_name.local_name() == name)
            .then(|| attribute.string_value())
    })
}

/// The value of an attribute in the XSLT namespace, such as `xsl:version` on a literal result
/// element.
pub(crate) fn xslt_attribute(element: &NodeRef, name: &str) -> Option<String> {
    element.attributes().into_iter().find_map(|attribute| {
        let attribute_name = attribute.node_name()?;
        (attribute_name.namespace() == Some(XSLT_NAMESPACE) && attribute_name.local_name() == name)
            .then(|| attribute.string_value())
    })
}

/// Builds the static environment an element sees, from `parent` plus everything the element
/// itself declares.
///
/// # Errors
///
/// Any static error the attributes raise.
pub(crate) fn element_env(element: &NodeRef, parent: &StaticEnv) -> XsltResult<StaticEnv> {
    let mut env = parent.clone();
    let bindings: Vec<(Option<String>, String)> = element
        .namespaces()
        .into_iter()
        .map(|namespace| {
            (
                namespace.node_name().map(|n| n.local_name().to_owned()),
                namespace.string_value(),
            )
        })
        .collect();
    env.declare_namespaces(
        bindings
            .iter()
            .map(|(prefix, uri)| (prefix.as_deref(), uri.as_str())),
    );
    // XSLT 3.0 §3.9: the effective version comes from the `[xsl:]version` attribute, "excluding
    // the version attribute on an xsl:output element", whose value names a version of the
    // *output method* and has nothing to do with the XSLT language level.
    if let Some(version) = attribute(element, "version")
        .filter(|_| is_xslt(element) && xslt_local_name(element) != Some("output"))
    {
        env.set_version_text(&version);
    }
    if let Some(version) = xslt_attribute(element, "version") {
        env.set_version_text(&version);
    }
    if let Some(uri) = attribute(element, "xpath-default-namespace")
        .or_else(|| xslt_attribute(element, "xpath-default-namespace"))
    {
        env.set_default_element_namespace((!uri.is_empty()).then_some(uri));
    }
    if let Some(collation) = attribute(element, "default-collation")
        .or_else(|| xslt_attribute(element, "default-collation"))
    {
        // XSLT 3.0 §5.4.4: the attribute holds a list of collation URIs and the first the
        // processor recognizes wins; it is `XTSE0125` if it recognizes none of them.
        let chosen = collation
            .split_whitespace()
            .find(|uri| crate::run::is_recognized_collation(uri));
        let Some(chosen) = chosen else {
            return Err(XsltError::stat1c(
                "XTSE0125",
                format!("`{collation}` names no collation this processor recognizes"),
            ));
        };
        env.set_default_collation(Some(chosen.to_owned()));
    }
    if let Some(expand) = attribute(element, "expand-text")
        .filter(|_| is_xslt(element))
        .or_else(|| xslt_attribute(element, "expand-text"))
    {
        env.set_expand_text(matches!(expand.trim(), "yes" | "true" | "1"));
    }
    if let Some(mode) = attribute(element, "default-mode")
        .filter(|_| is_xslt(element))
        .or_else(|| xslt_attribute(element, "default-mode"))
    {
        let trimmed = mode.trim();
        env.set_default_mode(match trimmed {
            "#unnamed" | "#default" => None,
            name => Some(env.resolve_attribute_name(name)?),
        });
    }
    let base = element.attributes().into_iter().find_map(|attribute| {
        let name = attribute.node_name()?;
        (name.namespace() == Some(XML_NAMESPACE) && name.local_name() == "base")
            .then(|| attribute.string_value())
    });
    if let Some(base) = base {
        env.set_base_uri(Some(base));
    } else if env.base_uri().is_none()
        && let Some(uri) = element.base_uri()
    {
        env.set_base_uri(Some(uri));
    }
    Ok(env)
}

/// The mode reference an absent `mode` attribute stands for, given the `default-mode` in
/// scope — [XSLT 3.0 §6.6.1](https://www.w3.org/TR/xslt-30/#default-mode).
pub(crate) fn default_mode_reference(env: &StaticEnv) -> ModeRef {
    match env.default_mode() {
        Some(name) => ModeRef::Named(name.clone()),
        None => ModeRef::Default,
    }
}

/// The mode key an absent `mode` attribute stands for.
pub(crate) fn default_mode_key(env: &StaticEnv) -> ModeKey {
    match env.default_mode() {
        Some(name) => ModeKey::Named(name.clone()),
        None => ModeKey::Default,
    }
}

/// Splits an attribute on whitespace.
pub(crate) fn tokens(value: &str) -> Vec<&str> {
    value.split_whitespace().collect()
}

/// Resolves a whitespace-separated list of `QName`s.
///
/// # Errors
///
/// `XTSE0280` when a prefix is not bound.
pub(crate) fn resolve_names(value: &str, env: &StaticEnv) -> XsltResult<Vec<ExpandedName>> {
    tokens(value)
        .into_iter()
        .map(|token| env.resolve_element_name(token))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::Tree;

    #[test]
    fn attributes_are_read_by_local_name() -> XsltResult<()> {
        let tree = Tree::parse_str(r#"<e a="1" xmlns:x="urn:x" x:b="2"/>"#)?;
        let element = tree.document_element().expect("an element");
        assert_eq!(attribute(&element, "a").as_deref(), Some("1"));
        assert_eq!(attribute(&element, "b"), None);
        Ok(())
    }

    #[test]
    fn the_document_element_is_found_from_either_end() -> XsltResult<()> {
        let tree = Tree::parse_str("<a/>")?;
        let root = tree.root();
        let element = tree.document_element().expect("an element");
        assert_eq!(document_element(&root), Some(element.clone()));
        assert_eq!(document_element(&element), Some(element));
        Ok(())
    }

    #[test]
    fn tokens_split_on_whitespace() {
        assert_eq!(tokens(" a  b\nc "), ["a", "b", "c"]);
        assert!(tokens("   ").is_empty());
    }
}
