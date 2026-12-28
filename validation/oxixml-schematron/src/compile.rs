//! Turns a `RawSchema` into a [`Compiled`] schema: `is-a` pattern instantiation, `extends`
//! rule flattening, phase filtering and query-binding compilation all happen here, once, so that
//! the validator only ever walks already-compiled [`oxixml_xpath::CompiledXPath`]s.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use oxixml_xpath::{CompiledXPath, DocumentResolver, StaticContext, XPath, XPathVersion};

use crate::current;
use crate::error::{SchematronError, SchematronResult};
use crate::model::{
    CheckDecl, CheckKind, LetDecl, MessagePart, PatternDecl, RawSchema, RuleDecl, RuleItem,
};
use crate::parse::{IncludeResolver, parse_schema};
use crate::pattern::{self, ContextRules, RuleContext, RuleContextScope};

/// The entry point: compiles a Schematron schema document.
///
/// # Examples
///
/// ```
/// use oxixml_schematron::Schematron;
///
/// let compiled = Schematron::compile(
///     r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
///          <pattern id="p1">
///            <rule context="doc">
///              <assert test="item">a doc must have an item</assert>
///            </rule>
///          </pattern>
///        </schema>"#,
///     None,
/// )?;
/// let report = compiled.validate("<doc/>")?;
/// assert!(!report.is_valid());
/// # Ok::<(), oxixml_schematron::SchematronError>(())
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct Schematron;

impl Schematron {
    /// Compiles `schema`, activating `phase` (or the schema's `defaultPhase`, or every pattern
    /// when neither is set — the same as naming the reserved phase `#ALL`).
    ///
    /// `sch:include` in `schema` is left unresolved; use [`Schematron::compile_with`] to supply
    /// an [`IncludeResolver`].
    ///
    /// # Errors
    ///
    /// [`SchematronError`] for any well-formedness, structural, reference-resolution or
    /// XPath-compilation failure. See [`SchematronError`]'s variants.
    pub fn compile(schema: &str, phase: Option<&str>) -> SchematronResult<Compiled> {
        Self::compile_with(schema, phase, None)
    }

    /// As [`Schematron::compile`], resolving `sch:include` (and `sch:extends/@href`) through
    /// `resolver`.
    ///
    /// # Errors
    ///
    /// As [`Schematron::compile`], plus [`SchematronError::UnresolvedInclude`] when the schema
    /// contains an `include` and `resolver` cannot answer it.
    pub fn compile_with(
        schema: &str,
        phase: Option<&str>,
        resolver: Option<&dyn IncludeResolver>,
    ) -> SchematronResult<Compiled> {
        let raw = parse_schema(schema, resolver)?;
        compile_raw(raw, phase)
    }
}

/// The [`oxixml_xpath::XPathVersion`] a schema's `queryBinding` selects.
///
/// The ISO default query binding, `"xslt"` (and its historical spellings `"xslt1"`), matches
/// the XPath 1.0 semantics XSLT 1.0 evaluates `select`/`test`/`context` under. `"xslt2"` and
/// `"xslt3"` select the corresponding XDM-sequence semantics of XPath 2.0 and XPath 3.1, which
/// [XSLT 3.0 §27.7](https://www.w3.org/TR/xslt-30/#xpath31-feature) lets a processor use and `oxixml-xslt`
/// does. `"xpath3"` is XPath 3.0, which has no maps, arrays or `=>`; `"xpath31"` is XPath 3.1.
/// Executing an embedded XSLT sequence constructor — as opposed to compiling its query-binding
/// expressions as XPath — is out of scope for this crate; see the crate documentation.
///
/// The `xslt` bindings (and the default, which is `xslt`) also put XSLT's `current()` function
/// in scope, which the XPath-only bindings (`xpath`, `xpath2`, `xpath3`, `xpath31` and their
/// variant spellings) do not. A rule's `context` follows the pattern rules of the binding's XSLT
/// version — inside one only `xslt2` and `xslt3` have `current()`, as the node being matched; see
/// the crate documentation.
#[must_use]
pub fn query_binding_version(binding: Option<&str>) -> XPathVersion {
    match binding.map(str::trim) {
        Some("xslt2") | Some("xpath2") | Some("xpath20") => XPathVersion::XPath20,
        Some("xpath3") | Some("xpath30") => XPathVersion::XPath30,
        Some("xslt3") | Some("xpath31") | Some("xpath3.1") => XPathVersion::XPath31,
        _ => XPathVersion::XPath10,
    }
}

/// Whether `binding` puts XSLT's `current()` in scope — in every expression but a rule's
/// `context`, which [`context_rules`] answers for.
///
/// Every binding does but the XPath-only ones. The ISO default, used when `queryBinding` is
/// absent, is `xslt`, and a value this crate does not recognise is read as that default — the
/// same fallback [`query_binding_version`] applies — so the question is asked of the XPath-only
/// spellings, which are the ones that must stay without it. The decision is made on the binding
/// name rather than on the [`XPathVersion`] it maps to, because the two do not line up:
/// `xslt2` and `xpath2` are both XPath 2.0.
fn binding_offers_current(binding: Option<&str>) -> bool {
    !matches!(
        binding.map(str::trim),
        Some("xpath" | "xpath2" | "xpath20" | "xpath3" | "xpath30" | "xpath31" | "xpath3.1")
    )
}

/// How `binding` reads a rule's `context`, naming the binding for the errors an XSLT 1.0 binding
/// reports.
///
/// ISO/IEC 19757-3 makes a rule's `context` an XSLT pattern under the XSLT query bindings, and the
/// XSLT versions disagree about what a pattern may contain.
/// [XSLT 1.0 §12.4](https://www.w3.org/TR/1999/REC-xslt-19991116#misc-func): "It is an error to
/// use the current function in a pattern." [XSLT 2.0
/// §16.6.1](https://www.w3.org/TR/xslt20/#function-current) allows it: "If the current function
/// is used within a pattern, its value is the node that is being matched against the pattern",
/// and [XSLT 3.0 §20.4.1](https://www.w3.org/TR/xslt-30/#func-current) says the same of the item
/// being matched. So the default, `xslt`, `xslt1` and a name read as the default — the bindings
/// [`query_binding_version`] maps to XPath 1.0 — follow XSLT 1.0, `xslt2` and `xslt3` follow
/// their versions, and the XPath-only bindings, under which a `context` is an XPath expression
/// rather than an XSLT pattern, have no `current()` anywhere.
///
/// Every binding lets a `context` refer to the variables in scope. XSLT 2.0 and 3.0 let a
/// pattern's predicates refer to variables, and so does the `Pattern` production of
/// [XSLT 1.0 §5.2](https://www.w3.org/TR/1999/REC-xslt-19991116#patterns): "Predicates in a
/// pattern can use arbitrary expressions just like predicates in a location path." XSLT 1.0
/// forbids a variable reference only in particular attributes that hold a pattern: "It is an
/// error for the value of the match attribute to contain a VariableReference", of `xsl:template`
/// ([§5.3](https://www.w3.org/TR/1999/REC-xslt-19991116#section-Defining-Template-Rules)), and
/// "for the value of either the use attribute or the match attribute to contain a
/// VariableReference", of `xsl:key` ([§12.2](https://www.w3.org/TR/1999/REC-xslt-19991116#key)),
/// while the `count` and `from` patterns of `xsl:number`
/// ([§7.7](https://www.w3.org/TR/1999/REC-xslt-19991116#number)) may hold one.
fn context_rules(binding: Option<&str>) -> ContextRules {
    match binding.map(str::trim) {
        Some("xslt2") => ContextRules::Xslt2,
        Some("xslt3") => ContextRules::Xslt3,
        _ if !binding_offers_current(binding) => ContextRules::XPath,
        None | Some("") => ContextRules::Xslt1("default `xslt`".to_owned()),
        Some(name @ ("xslt" | "xslt1")) => ContextRules::Xslt1(format!("`{name}`")),
        Some(name) => ContextRules::Xslt1(format!("`{name}` (read as `xslt`)")),
    }
}

/// A compiled `sch:let`, `sch:param`-substituted or not: a name paired with the compiled
/// expression its value comes from.
pub(crate) type CompiledLet = (String, CompiledXPath);

/// A registry of rule declarations by id, used to resolve `sch:extends`. Borrowed from the
/// original, pre-`is-a` [`RawSchema::patterns`] so that `extends` can reach rules inside
/// abstract patterns.
type RuleRegistry<'a> = HashMap<&'a str, &'a RuleDecl>;

/// One interpolated message part, compiled.
#[derive(Debug, Clone)]
pub(crate) enum CompiledMessagePart {
    /// Literal text.
    Text(String),
    /// `sch:value-of`.
    ValueOf(CompiledXPath),
    /// `sch:name`, with its optional `path`.
    Name(Option<CompiledXPath>),
}

/// A compiled `sch:diagnostic`.
#[derive(Debug, Clone)]
pub(crate) struct CompiledDiagnostic {
    pub(crate) message: Vec<CompiledMessagePart>,
}

/// A compiled `sch:assert` or `sch:report`, with `sch:extends`, role/flag inheritance and its
/// visible rule-level `let` bindings all already resolved.
#[derive(Debug, Clone)]
pub(crate) struct CompiledCheck {
    pub(crate) kind: CheckKind,
    pub(crate) id: Option<String>,
    pub(crate) role: Option<String>,
    pub(crate) flag: Option<String>,
    pub(crate) subject: Option<CompiledXPath>,
    pub(crate) test_source: String,
    pub(crate) test: CompiledXPath,
    pub(crate) diagnostics: Vec<String>,
    pub(crate) message: Vec<CompiledMessagePart>,
    /// Every rule-level `let` visible at this check's position — the rule's own, and those
    /// spliced in by `sch:extends` — in the order they must be bound so that later ones shadow
    /// earlier ones of the same name.
    ///
    /// These are the only `let`s evaluated per rule firing, with the rule's context node in
    /// focus. The schema's, the phase's and the pattern's are evaluated once per validated
    /// document instead ([`Compiled::globals`], [`CompiledPattern::lets`]), and bound before
    /// these.
    pub(crate) lets: Vec<CompiledLet>,
}

/// A compiled `sch:rule`: a concrete rule, with every `sch:extends` already spliced in.
#[derive(Debug, Clone)]
pub(crate) struct CompiledRule {
    pub(crate) id: Option<String>,
    pub(crate) role: Option<String>,
    pub(crate) flag: Option<String>,
    pub(crate) context_source: String,
    /// The rule's context: rewritten to a selecting expression evaluated from the document root
    /// (see [`context_selecting_expression`] and [`crate::pattern`]), or, under `xslt2` and
    /// `xslt3`, matched one alternative at a time, and node by node where the alternative calls
    /// `current()` or raises a dynamic error.
    pub(crate) context: RuleContext,
    pub(crate) checks: Vec<CompiledCheck>,
}

/// A compiled `sch:pattern`, `is-a`-instantiated if it was abstract.
#[derive(Debug, Clone)]
pub(crate) struct CompiledPattern {
    pub(crate) id: Option<String>,
    /// The `documents` attribute: what the IRIs of the pattern's documents are computed from.
    pub(crate) documents: Option<CompiledXPath>,
    pub(crate) title: Option<String>,
    /// The pattern's own `sch:let` declarations, in declaration order.
    ///
    /// Like the schema's and the phase's, a pattern's `let`s are evaluated **once per validated
    /// document, with the document node as the context item** — not once per rule firing with
    /// the firing rule's context node, which is what only a `let` *inside a rule* gets
    /// ([ISO/IEC 19757-3 §5.4.5](https://www.iso.org/standard/55982.html)). They are in scope
    /// for the rules of this pattern — their contexts included — and may refer to the schema's
    /// and the active phase's `let`s and to the pattern's earlier ones.
    pub(crate) lets: Vec<CompiledLet>,
    pub(crate) rules: Vec<CompiledRule>,
    /// Whether a rule's context refers to one of [`CompiledPattern::lets`] without binding a
    /// variable of that name itself; they are then evaluated before the rules are matched rather
    /// than only once the pattern is known to fire.
    pub(crate) lets_needed_for_matching: bool,
}

/// A schema, compiled and ready to validate any number of documents.
///
/// Build one with [`Schematron::compile`]; validate a document with [`Compiled::validate`] or
/// [`Compiled::validate_tree`].
#[derive(Debug, Clone)]
pub struct Compiled {
    pub(crate) title: Option<String>,
    pub(crate) schema_version: Option<String>,
    pub(crate) phase: Option<String>,
    pub(crate) diagnostics: HashMap<String, CompiledDiagnostic>,
    /// The schema-level and phase-level `sch:let` declarations, in that order.
    ///
    /// [ISO/IEC 19757-3 §5.4.5](https://www.iso.org/standard/55982.html) makes every `let` that
    /// is not inside a rule a *global* XSLT variable, so — unlike a rule's `let` — these are
    /// evaluated once per validation run, with the document root as the context node, and every
    /// rule firing then sees the same value. They are therefore kept out of
    /// [`CompiledRule::checks`] and bound by [`Compiled::validate_tree`] instead. A pattern's
    /// `let`s are the same kind of variable, scoped to the pattern: see
    /// [`CompiledPattern::lets`].
    pub(crate) globals: Vec<CompiledLet>,
    pub(crate) patterns: Vec<CompiledPattern>,
    /// The static context every expression but a rule `context` was compiled against — the one
    /// whose function library holds `current()` under the `xslt` query bindings — shared by the
    /// dynamic contexts a validation run evaluates every expression in, rule contexts included.
    pub(crate) static_context: Arc<StaticContext>,
    /// The XPath version the schema's `queryBinding` selected.
    pub(crate) xpath_version: XPathVersion,
    pub(crate) warnings: Vec<SchemaWarning>,
    /// What supplies the documents of `fn:doc` and of the patterns' `documents` attributes.
    pub(crate) documents: Option<Arc<dyn DocumentResolver>>,
}

/// Something in a schema that compiles but cannot be meant: a rule that never fires.
///
/// [`Compiled::warnings`] lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SchemaWarning {
    /// The `id` of the pattern, if it has one.
    pub pattern_id: Option<String>,
    /// The `id` of the rule, if it has one.
    pub rule_id: Option<String>,
    /// The rule's `context`, as written.
    pub context: String,
    /// The alternative of the `context` that matches no node, whatever the document: an
    /// expression whose value is never a node, such as a comparison. It is the whole `context` if
    /// that has no other alternative.
    pub alternative: String,
}

impl fmt::Display for SchemaWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` in the rule context `{}` matches no node: its value is never a node",
            self.alternative, self.context
        )
    }
}

impl Compiled {
    /// The schema's `sch:title`, if it had one.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The `schemaVersion` attribute, if it had one.
    #[must_use]
    pub fn schema_version(&self) -> Option<&str> {
        self.schema_version.as_deref()
    }

    /// The phase this schema was compiled with — `None` for `#ALL`/every pattern.
    #[must_use]
    pub fn phase(&self) -> Option<&str> {
        self.phase.as_deref()
    }

    /// The rule contexts that compile but match no node in any document, or have an alternative
    /// that does not: `a = 'x'`, where `a[. = 'x']` may have been meant. In schema order.
    #[must_use]
    pub fn warnings(&self) -> &[SchemaWarning] {
        &self.warnings
    }

    /// This schema with `resolver` as the source of documents: of those the `documents` attribute
    /// of a pattern names, and of those its expressions ask for with `doc()`. There is none until
    /// an application installs one, as a library does not read files or the network by itself.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::sync::Arc;
    /// use oxixml_infoset::{NodeRef, Tree};
    /// use oxixml_schematron::Schematron;
    /// use oxixml_xpath::DocumentResolver;
    ///
    /// #[derive(Debug)]
    /// struct Chapter(Tree);
    ///
    /// impl DocumentResolver for Chapter {
    ///     fn document(&self, uri: &str) -> Option<NodeRef> {
    ///         (uri == "ch1.xml").then(|| self.0.root())
    ///     }
    /// }
    ///
    /// let schema = Schematron::compile(
    ///     r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
    ///          <pattern documents="/book/chapter/@href">
    ///            <rule context="chapter"><assert test="title">needs a title</assert></rule>
    ///          </pattern>
    ///        </schema>"#,
    ///     None,
    /// )?
    /// .with_document_resolver(Arc::new(Chapter(Tree::parse_str("<chapter/>")?)));
    /// let report = schema.validate(r#"<book><chapter href="ch1.xml"/></book>"#)?;
    /// assert_eq!(report.failed_asserts().count(), 1);
    /// assert_eq!(report.active_patterns[0].document.as_deref(), Some("ch1.xml"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_document_resolver(mut self, resolver: Arc<dyn DocumentResolver>) -> Self {
        self.documents = Some(resolver);
        self
    }

    /// The ids of the patterns active in this compilation, in the order they will be validated.
    pub fn active_pattern_ids(&self) -> impl Iterator<Item = Option<&str>> {
        self.patterns.iter().map(|pattern| pattern.id.as_deref())
    }
}

fn compile_raw(raw: RawSchema, phase: Option<&str>) -> SchematronResult<Compiled> {
    let contexts = build_static_contexts(&raw);
    let static_context = &contexts.expression;
    let version = query_binding_version(raw.query_binding.as_deref());

    let mut rule_registry: RuleRegistry<'_> = HashMap::new();
    let mut pattern_registry: HashMap<&str, &PatternDecl> = HashMap::new();
    for pattern in &raw.patterns {
        if let Some(id) = pattern.id.as_deref() {
            pattern_registry.insert(id, pattern);
        }
        for rule in &pattern.rules {
            if let Some(id) = rule.id.as_deref() {
                rule_registry.insert(id, rule);
            }
        }
    }

    let mut resolved_patterns: Vec<PatternDecl> = Vec::new();
    for pattern in &raw.patterns {
        if let Some(base) = pattern.is_a.as_deref() {
            resolved_patterns.push(instantiate_pattern(pattern, base, &pattern_registry)?);
        } else if !pattern.is_abstract {
            resolved_patterns.push(pattern.clone());
        }
    }

    let phase_name = phase.or(raw.default_phase.as_deref()).map(str::trim);
    let (active_ids, phase_lets_raw): (Option<Vec<String>>, Vec<LetDecl>) = match phase_name {
        None | Some("#ALL") | Some("") => (None, Vec::new()),
        Some(name) => {
            let decl = raw
                .phases
                .iter()
                .find(|candidate| candidate.id == name)
                .ok_or_else(|| SchematronError::UnknownReference {
                    kind: "phase",
                    id: name.to_owned(),
                })?;
            (Some(decl.active.clone()), decl.lets.clone())
        }
    };

    let active_patterns_raw: Vec<PatternDecl> = match &active_ids {
        None => resolved_patterns,
        Some(ids) => ids
            .iter()
            .map(|id| {
                resolved_patterns
                    .iter()
                    .find(|pattern| pattern.id.as_deref() == Some(id.as_str()))
                    .cloned()
                    .ok_or_else(|| SchematronError::UnknownReference {
                        kind: "pattern",
                        id: id.clone(),
                    })
            })
            .collect::<SchematronResult<Vec<_>>>()?,
    };

    // Schema- and phase-level `let`s are global variables (§5.4.5): they are *not* folded into
    // the per-rule bindings, because those are evaluated with the firing rule's context node in
    // focus and once per firing. A pattern's `let`s are global in the same way, and are kept on
    // the compiled pattern for the same reason.
    let mut globals = compile_lets(&raw.lets, static_context, version)?;
    globals.extend(compile_lets(&phase_lets_raw, static_context, version)?);
    let global_names: Vec<String> = globals.iter().map(|(name, _)| name.clone()).collect();

    let mut diagnostics = HashMap::new();
    for diagnostic in &raw.diagnostics {
        diagnostics.insert(
            diagnostic.id.clone(),
            CompiledDiagnostic {
                message: compile_message(&diagnostic.message, static_context, version)?,
            },
        );
    }

    let schema_scope = RuleContextScope::new(contexts.rule_context, global_names);
    let mut patterns = Vec::new();
    let mut warnings = Vec::new();
    for pattern in &active_patterns_raw {
        patterns.push(compile_pattern(
            pattern,
            &rule_registry,
            static_context,
            version,
            &schema_scope,
            &contexts.context_rules,
            &mut warnings,
        )?);
    }

    Ok(Compiled {
        title: raw.title,
        schema_version: raw.schema_version,
        phase: phase_name.filter(|name| *name != "#ALL").map(str::to_owned),
        diagnostics,
        globals,
        patterns,
        static_context: contexts.expression,
        xpath_version: version,
        warnings,
        documents: None,
    })
}

/// The static contexts a schema's XPath expressions compile against.
struct StaticContexts {
    /// For a rule's `context`: the schema's namespaces, its default element namespace among them,
    /// with `current()` under the bindings that offer it there.
    rule_context: StaticContext,
    /// For every other expression — `test`, `let`, `select`, `path`, `subject`: the schema's
    /// namespaces, with `current()` under the `xslt` query bindings (see [`crate::current`]) and
    /// any variable allowed to compile, since which `let`s are bound is only settled when the
    /// expression is evaluated. All of them share it.
    expression: Arc<StaticContext>,
    /// How the schema's query binding reads a rule's `context`.
    context_rules: ContextRules,
}

fn build_static_contexts(raw: &RawSchema) -> StaticContexts {
    let mut plain = StaticContext::new();
    for binding in &raw.namespaces {
        plain = plain.with_namespace(binding.prefix.clone(), binding.uri.clone());
    }
    let query_binding = raw.query_binding.as_deref();
    let context_rules = context_rules(query_binding);
    let with_current =
        binding_offers_current(query_binding).then(|| current::with_current(plain.clone()));
    let rule_context = match &with_current {
        Some(context) if context_rules.offers_current() => context.clone(),
        _ => plain.clone(),
    };
    StaticContexts {
        rule_context,
        expression: Arc::new(with_current.unwrap_or(plain).with_undeclared_variables()),
        context_rules,
    }
}

fn compile_lets(
    lets: &[LetDecl],
    context: &Arc<StaticContext>,
    version: XPathVersion,
) -> SchematronResult<Vec<CompiledLet>> {
    lets.iter()
        .map(|decl| {
            let expr = compile_expression(&decl.value, context, version)?;
            Ok((decl.name.clone(), expr))
        })
        .collect()
}

/// Compiles `source`, wrapping any failure with the source text for a useful error message.
fn compile_expression(
    source: &str,
    context: &Arc<StaticContext>,
    version: XPathVersion,
) -> SchematronResult<CompiledXPath> {
    XPath::compile_shared(source, version, Arc::clone(context)).map_err(|error| {
        SchematronError::XPath {
            expression: source.to_owned(),
            source: Box::new(error),
        }
    })
}

fn compile_message(
    parts: &[MessagePart],
    context: &Arc<StaticContext>,
    version: XPathVersion,
) -> SchematronResult<Vec<CompiledMessagePart>> {
    parts
        .iter()
        .map(|part| {
            Ok(match part {
                MessagePart::Text(text) => CompiledMessagePart::Text(text.clone()),
                MessagePart::ValueOf(select) => {
                    CompiledMessagePart::ValueOf(compile_expression(select, context, version)?)
                }
                MessagePart::Name(path) => CompiledMessagePart::Name(
                    path.as_deref()
                        .map(|path| compile_expression(path, context, version))
                        .transpose()?,
                ),
            })
        })
        .collect()
}

/// `schema_scope` is what the rule contexts of every pattern of the schema see, and
/// `context_rules` how its query binding reads them. Contexts that match nothing are added to
/// `warnings`.
fn compile_pattern(
    pattern: &PatternDecl,
    registry: &RuleRegistry<'_>,
    context: &Arc<StaticContext>,
    version: XPathVersion,
    schema_scope: &RuleContextScope,
    context_rules: &ContextRules,
    warnings: &mut Vec<SchemaWarning>,
) -> SchematronResult<CompiledPattern> {
    let pattern_lets = compile_lets(&pattern.lets, context, version)?;
    let let_names: Vec<String> = pattern.lets.iter().map(|decl| decl.name.clone()).collect();
    let rule_context_scope = schema_scope.for_pattern(let_names.clone());

    let mut rules = Vec::new();
    for rule in &pattern.rules {
        if rule.is_abstract {
            continue;
        }
        let context_source =
            rule.context
                .clone()
                .ok_or_else(|| SchematronError::MissingAttribute {
                    name: "context",
                    context: format!("rule id={:?}", rule.id.as_deref().unwrap_or("?")),
                })?;
        let rule_context = pattern::compile_rule_context(
            &context_source,
            &rule_context_scope,
            version,
            context_rules,
        )?;
        warnings.extend(
            rule_context
                .unmatchable()
                .iter()
                .map(|alternative| SchemaWarning {
                    pattern_id: pattern.id.clone(),
                    rule_id: rule.id.clone(),
                    context: context_source.clone(),
                    alternative: alternative.clone(),
                }),
        );

        // Only the rule's own `let`s (and those `extends` splices in) are bound per firing; the
        // pattern's are evaluated once per document, see `CompiledPattern::lets`.
        let mut running = Vec::new();
        let mut checks = Vec::new();
        let mut chain = Vec::new();
        flatten_rule_body(
            &rule.body,
            rule.role.as_deref(),
            rule.flag.as_deref(),
            registry,
            context,
            version,
            &mut running,
            &mut checks,
            &mut chain,
            0,
        )?;

        rules.push(CompiledRule {
            id: rule.id.clone(),
            role: rule.role.clone(),
            flag: rule.flag.clone(),
            context_source,
            context: rule_context,
            checks,
        });
    }

    let let_names: HashSet<String> = let_names.into_iter().collect();
    let lets_needed_for_matching = rules
        .iter()
        .any(|rule| rule.context.may_refer_to(&let_names));
    Ok(CompiledPattern {
        id: pattern.id.clone(),
        documents: pattern
            .documents
            .as_deref()
            .map(|documents| compile_expression(documents, context, version))
            .transpose()?,
        title: pattern.title.clone(),
        lets: pattern_lets,
        rules,
        lets_needed_for_matching,
    })
}

/// The greatest depth of `extends`/inline-`extends` nesting [`flatten_rule_body`] will follow
/// before reporting a clean error instead of recursing without bound.
///
/// `chain` detects a rule that `extends` back into itself (directly or through
/// intermediaries) and rejects it as [`SchematronError::ExtendsCycle`], but that alone does
/// nothing to bound a chain of `extends` references that only ever move on to a *new* rule id —
/// a schema with `r0` extending `r1` extending `r2` … thousands of rules deep, none of them
/// repeated, would otherwise recurse the native call stack without bound. This mirrors the
/// depth guard [`crate::parse`] already places on nested `sch:include`, for the same reason.
const MAX_EXTENDS_DEPTH: usize = 256;

#[allow(clippy::too_many_arguments)]
fn flatten_rule_body(
    body: &[RuleItem],
    default_role: Option<&str>,
    default_flag: Option<&str>,
    registry: &RuleRegistry<'_>,
    context: &Arc<StaticContext>,
    version: XPathVersion,
    running: &mut Vec<CompiledLet>,
    checks_out: &mut Vec<CompiledCheck>,
    chain: &mut Vec<String>,
    depth: usize,
) -> SchematronResult<()> {
    if depth >= MAX_EXTENDS_DEPTH {
        return Err(SchematronError::ExtendsDepth {
            limit: MAX_EXTENDS_DEPTH,
        });
    }
    for item in body {
        match item {
            RuleItem::Let(decl) => {
                running.push((
                    decl.name.clone(),
                    compile_expression(&decl.value, context, version)?,
                ));
            }
            RuleItem::Check(decl) => {
                checks_out.push(compile_check(
                    decl,
                    default_role,
                    default_flag,
                    running.clone(),
                    context,
                    version,
                )?);
            }
            RuleItem::Extends(id) => {
                if chain.iter().any(|open| open == id) {
                    return Err(SchematronError::ExtendsCycle { id: id.clone() });
                }
                let target: &RuleDecl = *registry.get(id.as_str()).ok_or_else(|| {
                    SchematronError::UnknownReference {
                        kind: "rule",
                        id: id.clone(),
                    }
                })?;
                chain.push(id.clone());
                flatten_rule_body(
                    &target.body,
                    target.role.as_deref(),
                    target.flag.as_deref(),
                    registry,
                    context,
                    version,
                    running,
                    checks_out,
                    chain,
                    depth + 1,
                )?;
                chain.pop();
            }
            RuleItem::InlineExtends(inline) => {
                flatten_rule_body(
                    &inline.body,
                    inline.role.as_deref(),
                    inline.flag.as_deref(),
                    registry,
                    context,
                    version,
                    running,
                    checks_out,
                    chain,
                    depth + 1,
                )?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn compile_check(
    decl: &CheckDecl,
    default_role: Option<&str>,
    default_flag: Option<&str>,
    lets: Vec<CompiledLet>,
    context: &Arc<StaticContext>,
    version: XPathVersion,
) -> SchematronResult<CompiledCheck> {
    Ok(CompiledCheck {
        kind: decl.kind,
        id: decl.id.clone(),
        role: decl
            .role
            .clone()
            .or_else(|| default_role.map(str::to_owned)),
        flag: decl
            .flag
            .clone()
            .or_else(|| default_flag.map(str::to_owned)),
        subject: decl
            .subject
            .as_deref()
            .map(|s| compile_expression(s, context, version))
            .transpose()?,
        test_source: decl.test.clone(),
        test: compile_expression(&decl.test, context, version)?,
        diagnostics: decl.diagnostics.clone(),
        message: compile_message(&decl.message, context, version)?,
        lets,
    })
}

/// Rewrites a rule's `context` into the expression that stands for what this crate evaluates for
/// it under the `xslt3` query binding, in a schema that binds each prefix the pattern writes: the
/// union of the selecting expressions of its alternatives, each of which this crate evaluates on
/// its own, and which, evaluated once from the root of a tree rooted at a document node, selects
/// the nodes the pattern matches there — if the pattern does not call `current()`, is not a
/// predicate pattern, and raises no error — along with any node of another tree that it reaches
/// through a variable or a call such as `doc()`, which is never matched.
///
/// [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) matches a node *N*
/// against a pattern if `root(.)//(EE)`, evaluated with a singleton focus based on *N*, includes
/// *N*, where *EE* is the pattern read as an expression. Each top-level alternative — an operand
/// of `|` or of `union` — is kept as written if it is *rooted*: if its first step is the root, a
/// variable reference, or a call to `doc`, `id`, `element-with-id`, `key` or `root` (with no
/// argument) whose arguments are literals or variable references, if its first token is `.`,
/// which is the root there, or if it is a parenthesized expression whose operands all are rooted.
/// So is an expression no pattern grammar admits whose value is the same from every node, such as
/// `//a ! b`, `/r treat as element()` or `//a => head()`. Any other alternative is prefixed with
/// `//` if that applies to the whole of it — a relative path, or a parenthesized expression, as
/// in `//(/doc | section)` — with `//self::` when its first step is a `document-node()` test with
/// no axis written before it, a step [XSLT 2.0](https://www.w3.org/TR/xslt20/#pattern-semantics)
/// and XSLT 3.0 §5.5.3 take "as self rather than child"; and written `//(…)` if it is not, as
/// `a => head()` is, which becomes `//(a => head())`, with `root(.)` in place of a leading `.`, as
/// `./b, c` becomes `//(root(.)/b, c)`. Operands joined by `intersect` and `except` are written
/// `//(…)` too, but for those that can be evaluated once: `* except b` becomes `//(* except b)`,
/// `$v intersect b` becomes `$v intersect //b`, `//item except b` becomes `//item`. An alternative
/// whose value cannot hold a node, such as `a = b`, matches nothing and is written as 0.1.2 wrote
/// every alternative: as written if it starts with `/` or `.`, after `//` otherwise; and a pattern
/// whose value cannot hold a node is written as 0.1.2 wrote every pattern, each piece between two
/// top-level `|` so written, as `a | b = 1` becomes `//a | //b = 1`. See the crate documentation.
///
/// What is written `//(…)` here is evaluated from one node of the tree after another rather than
/// as written, so that it needs no more nesting than the pattern itself: the text this returns
/// can nest one level deeper than the XPath parser allows where the pattern nests as deep as it
/// allows.
///
/// The pattern is read through its syntax tree, compiled with each prefix it uses bound to a
/// namespace of its own — those the XPath parser reports unbound — and every variable and
/// function it calls taken as declared; each alternative is then kept only if it compiles to the
/// part of that tree it stands for, as a schema's is — checked in one compile of the text
/// returned, and alternative by alternative should that compile not read them — so a comment,
/// which may stand wherever white space may, changes nothing; and a word is an operator only
/// where the XPath parser reads one, so `/ union /*` is a path through an element named `union`.
/// A pattern that does not compile is split at its top-level `|` and left as written.
///
/// Under the other query bindings a rule's `context` is rewritten the same way, as far as their
/// XPath goes: under those that compile to XPath 1.0 or 2.0 only `id()` and `key()` start a
/// rooted path, and under those that compile to XPath 1.0 there is no `union`, `intersect` or
/// `except`.
///
/// This is the same practical translation essentially every non-XSLT Schematron engine uses in
/// place of a full XSLT match-pattern implementation — see the crate documentation for why an
/// engine built only on [`oxixml_xpath`] cannot do better without also being an XSLT processor.
#[must_use]
pub fn context_selecting_expression(context: &str) -> String {
    pattern::standalone_selecting_expression(context)
}

/// The concrete pattern `instantiating` declares with `is-a="base_id"`.
fn instantiate_pattern(
    instantiating: &PatternDecl,
    base_id: &str,
    patterns: &HashMap<&str, &PatternDecl>,
) -> SchematronResult<PatternDecl> {
    let base = *patterns
        .get(base_id)
        .ok_or_else(|| SchematronError::UnknownReference {
            kind: "pattern",
            id: base_id.to_owned(),
        })?;
    let params: BTreeMap<String, String> = instantiating
        .params
        .iter()
        .map(|param| (param.name.clone(), param.value.clone()))
        .collect();

    Ok(PatternDecl {
        id: instantiating.id.clone(),
        is_abstract: false,
        is_a: None,
        documents: instantiating.documents.clone().or_else(|| {
            base.documents
                .as_deref()
                .map(|documents| substitute(documents, &params))
        }),
        title: instantiating.title.clone().or_else(|| base.title.clone()),
        lets: base
            .lets
            .iter()
            .map(|decl| substitute_let(decl, &params))
            .collect(),
        rules: base
            .rules
            .iter()
            .map(|rule| substitute_rule(rule, &params))
            .collect(),
        params: Vec::new(),
    })
}

fn substitute_let(decl: &LetDecl, params: &BTreeMap<String, String>) -> LetDecl {
    LetDecl {
        name: decl.name.clone(),
        value: substitute(&decl.value, params),
    }
}

fn substitute_rule(rule: &RuleDecl, params: &BTreeMap<String, String>) -> RuleDecl {
    RuleDecl {
        id: rule.id.clone(),
        context: rule
            .context
            .as_deref()
            .map(|context| substitute(context, params)),
        is_abstract: rule.is_abstract,
        role: rule.role.clone(),
        flag: rule.flag.clone(),
        body: rule
            .body
            .iter()
            .map(|item| substitute_rule_item(item, params))
            .collect(),
    }
}

fn substitute_rule_item(item: &RuleItem, params: &BTreeMap<String, String>) -> RuleItem {
    match item {
        RuleItem::Let(decl) => RuleItem::Let(substitute_let(decl, params)),
        RuleItem::Check(decl) => RuleItem::Check(substitute_check(decl, params)),
        RuleItem::Extends(id) => RuleItem::Extends(id.clone()),
        RuleItem::InlineExtends(rule) => {
            RuleItem::InlineExtends(Box::new(substitute_rule(rule, params)))
        }
    }
}

fn substitute_check(decl: &CheckDecl, params: &BTreeMap<String, String>) -> CheckDecl {
    CheckDecl {
        kind: decl.kind,
        test: substitute(&decl.test, params),
        id: decl.id.clone(),
        role: decl.role.clone(),
        flag: decl.flag.clone(),
        subject: decl
            .subject
            .as_deref()
            .map(|subject| substitute(subject, params)),
        diagnostics: decl.diagnostics.clone(),
        message: decl
            .message
            .iter()
            .map(|part| substitute_message_part(part, params))
            .collect(),
    }
}

fn substitute_message_part(part: &MessagePart, params: &BTreeMap<String, String>) -> MessagePart {
    match part {
        MessagePart::Text(text) => MessagePart::Text(text.clone()),
        MessagePart::ValueOf(select) => MessagePart::ValueOf(substitute(select, params)),
        MessagePart::Name(path) => {
            MessagePart::Name(path.as_deref().map(|path| substitute(path, params)))
        }
    }
}

/// Replaces every `$name` token in `text` whose name is a key of `params` with its literal value —
/// the textual macro-substitution [ISO/IEC 19757-3 §5.4](https://www.iso.org/standard/55982.html)
/// abstract patterns use, distinct from (and evaluated before) XPath variable binding.
fn substitute(text: &str, params: &BTreeMap<String, String>) -> String {
    if params.is_empty() || !text.contains('$') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if ch != '$' {
            out.push(ch);
            continue;
        }
        let name_start = index + 1;
        let mut name_end = name_start;
        while let Some(&(next_index, next_char)) = chars.peek() {
            if next_char.is_alphanumeric()
                || next_char == '_'
                || next_char == '-'
                || next_char == '.'
            {
                name_end = next_index + next_char.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let name = &text[name_start..name_end];
        match params.get(name) {
            Some(value) => out.push_str(value),
            None => {
                out.push('$');
                out.push_str(name);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_binding_selects_the_right_version() {
        assert_eq!(query_binding_version(None), XPathVersion::XPath10);
        assert_eq!(query_binding_version(Some("xslt")), XPathVersion::XPath10);
        assert_eq!(query_binding_version(Some("xslt2")), XPathVersion::XPath20);
        assert_eq!(query_binding_version(Some("xslt3")), XPathVersion::XPath31);
        assert_eq!(query_binding_version(Some("xpath3")), XPathVersion::XPath30);
    }

    #[test]
    fn every_expression_of_a_schema_shares_one_static_context() -> SchematronResult<()> {
        // The namespaces of the schema are held once, not once per assertion, `let` and message.
        let compiled = Schematron::compile(
            r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt2">
                 <ns prefix="p" uri="urn:p"/>
                 <let name="g" value="1"/>
                 <pattern>
                   <let name="v" value="p:a"/>
                   <rule context="p:a">
                     <let name="w" value="p:b"/>
                     <assert test="p:b" subject="p:c"><value-of select="p:d"/><name path="p:e"/></assert>
                     <report test="p:f">m</report>
                   </rule>
                 </pattern>
               </schema>"#,
            None,
        )?;
        let mut expressions: Vec<&CompiledXPath> =
            compiled.globals.iter().map(|(_, value)| value).collect();
        for pattern in &compiled.patterns {
            expressions.extend(pattern.lets.iter().map(|(_, value)| value));
            for check in pattern.rules.iter().flat_map(|rule| &rule.checks) {
                expressions.push(&check.test);
                expressions.extend(check.subject.as_ref());
                expressions.extend(check.lets.iter().map(|(_, value)| value));
                expressions.extend(check.message.iter().filter_map(|part| match part {
                    CompiledMessagePart::ValueOf(select) => Some(select),
                    CompiledMessagePart::Name(path) => path.as_ref(),
                    CompiledMessagePart::Text(_) => None,
                }));
            }
        }
        assert_eq!(expressions.len(), 9);
        for expression in expressions {
            assert!(
                Arc::ptr_eq(expression.static_context(), &compiled.static_context),
                "{}",
                expression.expression()
            );
        }
        Ok(())
    }

    #[test]
    fn issue_6_only_the_xpath_only_bindings_lack_current() {
        // The default binding is `xslt`, so an absent `queryBinding` has `current()`.
        for binding in [
            None,
            Some("xslt"),
            Some("xslt1"),
            Some("xslt2"),
            Some("xslt3"),
            Some(" xslt "),
        ] {
            assert!(
                binding_offers_current(binding),
                "{binding:?} is an `xslt` binding"
            );
        }
        for binding in [
            "xpath", "xpath2", "xpath20", "xpath3", "xpath30", "xpath31", "xpath3.1",
        ] {
            assert!(
                !binding_offers_current(Some(binding)),
                "{binding:?} is an XPath-only binding"
            );
        }
        // `xslt2` and `xpath2` are both XPath 2.0: the version cannot tell them apart.
        assert_eq!(
            query_binding_version(Some("xslt2")),
            query_binding_version(Some("xpath2"))
        );
    }

    #[test]
    fn each_binding_reads_a_rule_context_by_its_own_rules() {
        // XSLT 2.0 §16.6.1 and XSLT 3.0 §20.4.1: `current()` is the node being matched.
        assert_eq!(context_rules(Some("xslt2")), ContextRules::Xslt2);
        assert_eq!(context_rules(Some("xslt3")), ContextRules::Xslt3);
        assert_eq!(context_rules(Some(" xslt3 ")), ContextRules::Xslt3);
        for rules in [ContextRules::Xslt2, ContextRules::Xslt3] {
            assert!(rules.offers_current(), "{rules:?}");
        }
        // XSLT 1.0 §12.4: an error. These are the bindings that select XPath 1.0.
        for (binding, named) in [
            (None, "default `xslt`"),
            (Some(""), "default `xslt`"),
            (Some("xslt"), "`xslt`"),
            (Some("xslt1"), "`xslt1`"),
            (Some("xslt30"), "`xslt30` (read as `xslt`)"),
        ] {
            assert_eq!(query_binding_version(binding), XPathVersion::XPath10);
            let rules = context_rules(binding);
            assert_eq!(rules, ContextRules::Xslt1(named.to_owned()));
            assert!(!rules.offers_current(), "{binding:?}");
        }
        // No `current()` anywhere.
        for binding in [
            "xpath", "xpath2", "xpath20", "xpath3", "xpath30", "xpath31", "xpath3.1",
        ] {
            let rules = context_rules(Some(binding));
            assert_eq!(rules, ContextRules::XPath);
            assert!(!rules.offers_current(), "{binding:?}");
        }
    }

    #[test]
    fn context_becomes_a_selecting_union() {
        for (context, selecting) in [
            ("book", "//book"),
            ("book | cd", "//book | //cd"),
            ("/root", "/root"),
            ("a[b='|']", "//a[b='|']"),
            // A rooted path is already where it means to be: one starting with a variable, `.`,
            // or a call a pattern may start a path with.
            ("$items", "$items"),
            ("$items/sub | item", "$items/sub | //item"),
            (". | item", ". | //item"),
            ("id('a')/item", "id('a')/item"),
            ("doc('d.xml')//item", "doc('d.xml')//item"),
            ("(/r | $items)/sub", "(/r | $items)/sub"),
            // Any other call is evaluated from every node.
            ("exactly-one(a)/b", "//exactly-one(a)/b"),
            ("id(@ref)/item", "//id(@ref)/item"),
            // XSLT 2.0 and 3.0 §5.5.3: a leading `document-node()` test is on the self axis.
            ("document-node()", "//self::document-node()"),
            (
                "document-node (element(list))/list",
                "//self::document-node (element(list))/list",
            ),
            // Not a kind test, or not without an axis.
            ("document-node-list", "//document-node-list"),
            ("child::document-node()", "//child::document-node()"),
            // A comment is white space, wherever it stands and whatever it holds.
            ("(: c :) document-node()", "//(: c :) self::document-node()"),
            ("a (: it's :) | b", "//a (: it's :) | //b"),
            ("a(: ) :)[b | c]", "//a(: ) :)[b | c]"),
            ("(: | :) $items", "(: | :) $items"),
            // Set operators.
            ("a union (: every b :) //b", "//a | (: every b :) //b"),
            ("a | b union c", "//a | //b | //c"),
            ("item except b", "//(item except b)"),
            ("//item except b", "//item"),
            ("$items except b", "$items"),
            ("$items intersect b", "$items intersect //b"),
            // A word is an operator only where the XPath parser reads one.
            ("/ union /*", "/ union /*"),
            ("(/) union (/*)", "(/) | (/*)"),
            (".union b", ". | //b"),
            // An expression that is no path: as written if it selects the same nodes from every
            // node, and wrapped otherwise.
            ("//a ! b", "//a ! b"),
            ("//a => head()", "//a => head()"),
            ("a => head()", "//(a => head())"),
            // A prefix the function knows nothing about is still a prefix.
            ("ext:item | ext:*", "//ext:item | //ext:*"),
            // Left as written: it does not compile.
            ("book[", "book["),
        ] {
            assert_eq!(
                context_selecting_expression(context),
                selecting,
                "{context}"
            );
        }
    }

    #[test]
    fn param_substitution_respects_word_boundaries() {
        let mut params = BTreeMap::new();
        params.insert("name".to_owned(), "title".to_owned());
        assert_eq!(substitute("book/$name", &params), "book/title");
        assert_eq!(substitute("$namespace", &params), "$namespace");
        assert_eq!(substitute("no dollars here", &params), "no dollars here");
    }
}
