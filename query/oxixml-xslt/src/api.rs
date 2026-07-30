//! The public entry points: [`Stylesheet`], [`CompiledStylesheet`] and [`Transformation`].

use crate::compile::{Compiler, ModeKey, StylesheetIr};
use crate::error::{XsltError, XsltResult};
use crate::output::OutputProperties;
use crate::resolve::Resolver;
use crate::run::{Context, Emitter, Transformer, with_runtime};
use crate::tree::ResultTree;
use oxixml_infoset::{ExpandedName, Item, NodeRef, Sequence, Tree, XdmNode};
use oxixml_xpath::XpathValue;
use oxixml_xsd::TimezoneOffset;
use std::sync::Arc;

/// What a stylesheet needs to know before it sees a source document.
///
/// # Examples
///
/// ```
/// use oxixml_xslt::{MemoryResolver, StaticOptions};
/// use std::sync::Arc;
///
/// let options = StaticOptions::new()
///     .with_base_uri("http://example.com/style.xsl")
///     .with_resolver(Arc::new(MemoryResolver::new().with_document("urn:x", "<a/>")));
/// assert_eq!(options.base_uri(), Some("http://example.com/style.xsl"));
/// ```
#[derive(Debug, Clone, Default)]
pub struct StaticOptions {
    resolver: Option<Arc<dyn Resolver>>,
    base_uri: Option<String>,
    backwards_compatibility: Option<bool>,
}

impl StaticOptions {
    /// Options with no resolver and no base URI.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs the resolver `xsl:include`, `xsl:import` and `document()` consult.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Arc<dyn Resolver>) -> Self {
        self.resolver = Some(resolver);
        self
    }

    /// Sets the static base URI of the principal stylesheet module.
    #[must_use]
    pub fn with_base_uri(mut self, uri: impl Into<String>) -> Self {
        self.base_uri = Some(uri.into());
        self
    }

    /// The base URI, if one was set.
    #[must_use]
    pub fn base_uri(&self) -> Option<&str> {
        self.base_uri.as_deref()
    }

    /// The resolver, if one was installed.
    #[must_use]
    pub fn resolver(&self) -> Option<&Arc<dyn Resolver>> {
        self.resolver.as_ref()
    }

    /// Whether a stylesheet element whose *effective version* is 1.0 may be evaluated.
    ///
    /// [XSLT 3.0 §3.9](https://www.w3.org/TR/xslt-30/#backwards) makes an element's effective
    /// version the nearest `[xsl:]version` attribute, and
    /// [§27.4](https://www.w3.org/TR/xslt-30/#conformance-compat) says a processor that does not
    /// claim the *XSLT 1.0 compatibility feature* "must raise a dynamic error if an instruction
    /// is evaluated whose effective version is 1.0" — `XTDE0160`. Whether a processor claims
    /// that feature is implementation-defined, so this option says which of the two conforming
    /// readings applies.
    ///
    /// The default is `true`, which is the useful reading rather than the strict one: this
    /// processor *accepts* a `version="1.0"` stylesheet — the commonest kind in the wild — and
    /// evaluates it, but it implements only the grammar half of XSLT 1.0 behaviour (XPath
    /// expressions compile at the 1.0 language level); the value-space differences of
    /// [§3.9.1](https://www.w3.org/TR/xslt-30/#backwards-1-0), such as reducing a multi-item
    /// sequence to its first item, are not implemented. Set it to `false` for the strict
    /// reading, where evaluating any such element is `XTDE0160` and nothing is silently
    /// processed under the wrong semantics.
    #[must_use]
    pub const fn with_backwards_compatibility(mut self, enabled: bool) -> Self {
        self.backwards_compatibility = Some(enabled);
        self
    }

    /// Whether elements with an effective version of 1.0 are accepted; `true` unless
    /// [`StaticOptions::with_backwards_compatibility`] said otherwise.
    #[must_use]
    pub const fn backwards_compatibility(&self) -> bool {
        match self.backwards_compatibility {
            Some(enabled) => enabled,
            None => true,
        }
    }
}

/// The compiler.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::Tree;
/// use oxixml_xslt::Stylesheet;
///
/// let stylesheet = Stylesheet::compile_str(
///     r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
///          <xsl:output omit-xml-declaration="yes"/>
///          <xsl:template match="/"><out><xsl:value-of select="/a/@n"/></out></xsl:template>
///        </xsl:stylesheet>"#,
/// )?;
/// let source = Tree::parse_str(r#"<a n="7"/>"#)?;
/// assert_eq!(stylesheet.transform_to_string(&source.root())?, "<out>7</out>");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct Stylesheet;

impl Stylesheet {
    /// Compiles the stylesheet rooted at `root`.
    ///
    /// # Errors
    ///
    /// Every static error the stylesheet raises, starting with `XTSE0165` when `root` is not a
    /// stylesheet at all.
    pub fn compile(root: &NodeRef) -> XsltResult<CompiledStylesheet> {
        Self::compile_with(root, StaticOptions::new())
    }

    /// Compiles the stylesheet rooted at `root` under `options`.
    ///
    /// # Errors
    ///
    /// As [`Stylesheet::compile`].
    pub fn compile_with(root: &NodeRef, options: StaticOptions) -> XsltResult<CompiledStylesheet> {
        let base_uri = options
            .base_uri
            .clone()
            .or_else(|| root.document_uri())
            .or_else(|| root.base_uri());
        let mut compiler = Compiler::new(options.resolver.clone());
        compiler.backwards_compatibility = options.backwards_compatibility();
        compiler.compile(root, base_uri.clone())?;
        Ok(CompiledStylesheet {
            ir: Arc::new(compiler.ir),
            resolver: options.resolver,
            base_uri,
        })
    }

    /// Parses `xml` and compiles it.
    ///
    /// # Errors
    ///
    /// `XTSE0165` when the text is not well-formed XML, plus every static error the stylesheet
    /// raises.
    pub fn compile_str(xml: &str) -> XsltResult<CompiledStylesheet> {
        let tree = Tree::parse_str(xml)
            .map_err(|error| XsltError::stat1c("XTSE0165", error.message().to_owned()))?;
        Self::compile(&tree.root())
    }

    /// Parses `xml` and compiles it under `options`.
    ///
    /// # Errors
    ///
    /// As [`Stylesheet::compile_str`].
    pub fn compile_str_with(xml: &str, options: StaticOptions) -> XsltResult<CompiledStylesheet> {
        let tree = Tree::parse_str(xml)
            .map_err(|error| XsltError::stat1c("XTSE0165", error.message().to_owned()))?;
        Self::compile_with(&tree.root(), options)
    }
}

/// How a transformation is started and what it is given.
///
/// # Examples
///
/// ```
/// use oxixml_infoset::AtomicValue;
/// use oxixml_xslt::Parameters;
///
/// let parameters = Parameters::new()
///     .with_parameter("who", AtomicValue::string("world"))
///     .with_initial_mode("m");
/// assert_eq!(parameters.initial_mode(), Some("m"));
/// ```
#[derive(Debug, Clone, Default)]
pub struct Parameters {
    values: Vec<(ExpandedName, XpathValue)>,
    initial_mode: Option<String>,
    initial_template: Option<String>,
    step_limit: Option<u64>,
    recursion_limit: Option<usize>,
    implicit_timezone: Option<TimezoneOffset>,
}

impl Parameters {
    /// No parameters, the unnamed mode, and the ordinary `apply-templates` entry point.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Supplies a stylesheet parameter in no namespace.
    #[must_use]
    pub fn with_parameter(mut self, name: impl Into<String>, value: impl Into<XpathValue>) -> Self {
        self.values
            .push((ExpandedName::new(None::<String>, name.into()), value.into()));
        self
    }

    /// Supplies a stylesheet parameter by expanded name.
    #[must_use]
    pub fn with_parameter_name(mut self, name: ExpandedName, value: impl Into<XpathValue>) -> Self {
        self.values.push((name, value.into()));
        self
    }

    /// Starts in a named mode rather than the unnamed one.
    #[must_use]
    pub fn with_initial_mode(mut self, name: impl Into<String>) -> Self {
        self.initial_mode = Some(name.into());
        self
    }

    /// Starts by calling a named template — the XSLT 3.0 `-it` entry point.
    #[must_use]
    pub fn with_initial_template(mut self, name: impl Into<String>) -> Self {
        self.initial_template = Some(name.into());
        self
    }

    /// The initial mode, if one was named.
    #[must_use]
    pub fn initial_mode(&self) -> Option<&str> {
        self.initial_mode.as_deref()
    }

    /// The initial template, if one was named.
    #[must_use]
    pub fn initial_template(&self) -> Option<&str> {
        self.initial_template.as_deref()
    }

    /// Caps the number of instructions the transformation may execute.
    ///
    /// A stylesheet can loop or recurse without bound — the specification has no halting
    /// guarantee — so an application that runs stylesheets it did not write can bound the work
    /// instead. Exceeding the budget raises the implementation-defined error `OXIXML0001`.
    #[must_use]
    pub const fn with_step_limit(mut self, steps: u64) -> Self {
        self.step_limit = Some(steps);
        self
    }

    /// The instruction budget, if one was set.
    #[must_use]
    pub const fn step_limit(&self) -> Option<u64> {
        self.step_limit
    }

    /// Raises (or lowers) the depth of template instantiation the engine allows before it
    /// reports `XTDE0640`.
    ///
    /// The default is deliberately conservative, because the ceiling is imposed by the *native*
    /// stack rather than by the specification: one level of template instantiation costs
    /// several kilobytes of it, so a chain much deeper than a thousand levels overflows a
    /// process's ordinary 8 MiB main-thread stack and aborts instead of raising an error.
    /// A caller that runs the transformation on a thread with a much larger stack — as a
    /// conformance harness driving stylesheets that recurse a thousand times on purpose must —
    /// can say so here.
    ///
    /// This is a resource limit, not a language feature:
    /// [XSLT 3.0 §2.9](https://www.w3.org/TR/xslt-30/#conformance) leaves such limits
    /// implementation-defined. Setting it far beyond what the thread's stack can carry trades a
    /// diagnosable `XTDE0640` for an abort, so raise it only alongside a bigger stack.
    #[must_use]
    pub const fn with_recursion_limit(mut self, depth: usize) -> Self {
        self.recursion_limit = Some(depth);
        self
    }

    /// The template-instantiation depth limit, if one was set.
    #[must_use]
    pub const fn recursion_limit(&self) -> Option<usize> {
        self.recursion_limit
    }

    /// Sets the dynamic context's [implicit
    /// timezone](https://www.w3.org/TR/xpath-functions-31/#dt-implicit-timezone), which every
    /// date/time comparison and `fn:adjust-*-to-timezone` call reads a timezone-less operand in.
    ///
    /// Left unset, the transformation uses the implementation-defined default of UTC.
    #[must_use]
    pub const fn with_implicit_timezone(mut self, timezone: TimezoneOffset) -> Self {
        self.implicit_timezone = Some(timezone);
        self
    }

    /// The implicit timezone, if one was set.
    #[must_use]
    pub const fn implicit_timezone(&self) -> Option<TimezoneOffset> {
        self.implicit_timezone
    }
}

/// A stylesheet, compiled and ready to transform any number of documents.
#[derive(Debug, Clone)]
pub struct CompiledStylesheet {
    ir: Arc<StylesheetIr>,
    resolver: Option<Arc<dyn Resolver>>,
    base_uri: Option<String>,
}

impl CompiledStylesheet {
    /// The serialization properties `xsl:output` set.
    #[must_use]
    pub fn output_properties(&self) -> &OutputProperties {
        &self.ir.output
    }

    /// The number of template rules the stylesheet declares, counting one per union
    /// alternative.
    #[must_use]
    pub fn template_count(&self) -> usize {
        self.ir.templates.len()
    }

    /// Whether the stylesheet declares a template with this name.
    #[must_use]
    pub fn has_named_template(&self, name: &ExpandedName) -> bool {
        self.ir.named_templates.contains_key(name)
    }

    /// Transforms `source`.
    ///
    /// # Errors
    ///
    /// Every dynamic error the stylesheet raises.
    pub fn transform(&self, source: &NodeRef) -> XsltResult<Transformation> {
        self.transform_with(source, &Parameters::new())
    }

    /// Transforms `source` and serializes the result.
    ///
    /// # Errors
    ///
    /// As [`CompiledStylesheet::transform`].
    pub fn transform_to_string(&self, source: &NodeRef) -> XsltResult<String> {
        Ok(self.transform(source)?.into_string())
    }

    /// Transforms `source` under `parameters`.
    ///
    /// # Errors
    ///
    /// Every dynamic error the stylesheet raises, plus `XTDE0040` when the initial template or
    /// mode does not exist.
    pub fn transform_with(
        &self,
        source: &NodeRef,
        parameters: &Parameters,
    ) -> XsltResult<Transformation> {
        self.transform_optional(Some(source), parameters)
    }

    /// Transforms `source` under `parameters`, or runs with an **absent** global context item
    /// when `source` is `None`.
    ///
    /// [XSLT 3.0 §2.3.4](https://www.w3.org/TR/xslt-30/#initiating-transformation) allows an
    /// invocation to have no initial context item at all — the general case
    /// [`CompiledStylesheet::transform_with`] specializes by always supplying one. This is most
    /// useful with [`Parameters::with_initial_template`]: a call-template-style invocation whose
    /// named template declares its own `xsl:context-item` (or none at all) does not need a
    /// source document to start from, and fabricating one would be observable — a template
    /// declaring `<xsl:context-item as="…" use="optional"/>` sees a real, typed item instead of
    /// the absent focus the specification requires.
    ///
    /// # Errors
    ///
    /// As [`CompiledStylesheet::transform_with`].
    pub fn transform_optional(
        &self,
        source: Option<&NodeRef>,
        parameters: &Parameters,
    ) -> XsltResult<Transformation> {
        let mut transformer = Transformer::new(
            Arc::clone(&self.ir),
            self.resolver.clone(),
            self.base_uri.clone(),
            parameters.step_limit,
            parameters.recursion_limit,
            parameters.implicit_timezone,
        );
        let runtime = std::rc::Rc::clone(&transformer.runtime);
        with_runtime(runtime, || self.run(&mut transformer, source, parameters))
    }

    fn run(
        &self,
        transformer: &mut Transformer,
        source: Option<&NodeRef>,
        parameters: &Parameters,
    ) -> XsltResult<Transformation> {
        let stripped;
        let root: Option<NodeRef> = match source {
            Some(source) if self.ir.strips_any_space => {
                stripped = crate::run::strip_whitespace(&self.ir, &source.root())?;
                Some(stripped.root())
            }
            Some(source) => Some(source.clone()),
            None => None,
        };

        transformer.evaluate_globals(&parameters.values, root.clone().map(Item::Node))?;

        let mode = match parameters.initial_mode.as_deref() {
            None | Some("#default") | Some("#unnamed") | Some("") => ModeKey::Default,
            Some(name) => {
                let key = ModeKey::Named(parse_name(name));
                // XSLT 3.0 §2.3: it is a dynamic error if the invocation names an initial mode
                // other than the default that no template rule and no `xsl:mode` declaration
                // uses.
                if !self.ir.modes.contains_key(&key) {
                    return Err(XsltError::dynamic(
                        "XTDE0045",
                        format!("no template rule is in the mode `{name}`"),
                    ));
                }
                key
            }
        };
        let mut context = Context::new(root.clone().map(Item::Node));
        context.mode = mode;

        // The principal result is a *final* result tree on its way to the serializer, so an
        // item no output method can write is `SENR0001` rather than `XTDE0450`.
        let mut emitter = Emitter::final_result();
        emitter.set_document_uri(self.base_uri.clone());
        match parameters.initial_template.as_deref() {
            Some(name) => {
                let name = parse_name(name);
                let Some(index) = self.ir.named_templates.get(&name).copied() else {
                    return Err(XsltError::dynamic(
                        "XTDE0040",
                        format!("no template named `{name}` is declared"),
                    ));
                };
                let mut supplied = crate::run::Bindings::default();
                for (name, value) in &parameters.values {
                    supplied = supplied.bind(name.clone(), value.clone());
                }
                transformer.instantiate(index, &context, &supplied, &mut emitter)?;
            }
            None => {
                // With no template named by the caller, `xsl:initial-template` is the default
                // entry point ([XSLT 3.0 §2.3.4](https://www.w3.org/TR/xslt-30/#invoking-initial-template):
                // "If no template name is supplied, the default template name is
                // xsl:initial-template"), and the effect "is analogous to … an
                // xsl:call-template instruction" — so the current template rule stays absent.
                //
                // A template that is *also* a template rule is a different matter: the caller
                // did supply an initial match selection, so apply-templates invocation
                // (§2.3.3) applies, the same template is chosen by matching, and it becomes
                // the current template rule — which is what an `xsl:next-match` written inside
                // it needs (the suite's where-populated/coco-102). Naming a rule
                // `xsl:initial-template` asks for both readings; only this one satisfies both.
                let default_entry_point = self
                    .ir
                    .named_templates
                    .get(&ExpandedName::new(
                        Some(crate::names::XSLT_NAMESPACE),
                        "initial-template",
                    ))
                    .copied()
                    .filter(|index| {
                        self.ir
                            .templates
                            .get(*index)
                            .is_some_and(|template| template.pattern.is_none())
                    });
                match default_entry_point {
                    Some(index) => {
                        transformer.instantiate(
                            index,
                            &context,
                            &crate::run::Bindings::default(),
                            &mut emitter,
                        )?;
                    }
                    None => transformer.apply_to_initial(&context, &mut emitter)?,
                }
            }
        }

        let (tree, _) = emitter.finish()?;
        let properties = match transformer.principal_output() {
            Some(overridden) => (*overridden).clone(),
            None => self.ir.output.clone(),
        };
        let text = crate::serialize::serialize(&tree, &properties);
        Ok(Transformation {
            tree,
            text,
            messages: transformer.messages(),
            secondary: transformer.result_documents(),
            properties,
        })
    }
}

/// Parses a lexical name of the form `local` or `{uri}local`.
fn parse_name(lexical: &str) -> ExpandedName {
    let lexical = lexical.trim();
    if let Some(rest) = lexical.strip_prefix('{')
        && let Some((namespace, local)) = rest.split_once('}')
    {
        return ExpandedName::new(Some(namespace), local);
    }
    ExpandedName::new(None::<&str>, lexical)
}

/// The result of one transformation.
#[derive(Debug, Clone)]
pub struct Transformation {
    tree: ResultTree,
    text: String,
    messages: Vec<String>,
    secondary: Vec<(String, String)>,
    properties: OutputProperties,
}

impl Transformation {
    /// The principal result tree, navigable as an XDM document.
    #[must_use]
    pub fn tree(&self) -> &ResultTree {
        &self.tree
    }

    /// The root node of the principal result tree.
    #[must_use]
    pub fn root(&self) -> NodeRef {
        self.tree.root()
    }

    /// The serialized principal result.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The serialized principal result, consuming the transformation.
    #[must_use]
    pub fn into_string(self) -> String {
        self.text
    }

    /// The messages `xsl:message` produced, in order.
    #[must_use]
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    /// The secondary results `xsl:result-document` produced, as `(href, text)` pairs.
    #[must_use]
    pub fn secondary_results(&self) -> &[(String, String)] {
        &self.secondary
    }

    /// The serialization properties the principal result was written with.
    #[must_use]
    pub fn output_properties(&self) -> &OutputProperties {
        &self.properties
    }

    /// The result as a sequence of one item — the document node — for a caller that wants to
    /// keep querying it.
    #[must_use]
    pub fn as_sequence(&self) -> Sequence {
        Sequence::from(self.tree.root())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse_in_both_spellings() {
        assert_eq!(parse_name("a"), ExpandedName::new(None::<&str>, "a"));
        assert_eq!(
            parse_name("{urn:x}a"),
            ExpandedName::new(Some("urn:x"), "a")
        );
    }

    #[test]
    fn options_and_parameters_are_builders() {
        let options = StaticOptions::new().with_base_uri("urn:base");
        assert_eq!(options.base_uri(), Some("urn:base"));
        assert!(options.resolver().is_none());

        let parameters = Parameters::new()
            .with_initial_template("main")
            .with_step_limit(1_000);
        assert_eq!(parameters.initial_template(), Some("main"));
        assert_eq!(parameters.initial_mode(), None);
        assert_eq!(parameters.step_limit(), Some(1_000));
    }
}
