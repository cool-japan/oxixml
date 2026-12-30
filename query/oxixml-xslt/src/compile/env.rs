//! [`StaticEnv`] — the compile-time environment one stylesheet element sees.
//!
//! Every XPath expression in a stylesheet is compiled against the namespaces in scope *at the
//! element it is written on*, the `xpath-default-namespace` in force there, the stylesheet's
//! version, and the default collation. [XSLT 3.0
//! §5.3.1](https://www.w3.org/TR/xslt-30/#static-context) calls that the *static context of the
//! XPath expression*, and this type is it.

use super::contexts::{ContextKey, Contexts, Namespaces};
use super::scope::{Referent, VariableScope};
use crate::avt;
use crate::error::{XsltError, XsltResult};
use crate::location::Location;
use crate::names::XmlText as _;
use crate::run::functions;
use oxixml_infoset::memory::{self, Held};
use oxixml_infoset::{ExpandedName, XdmNode};
use oxixml_qname::XML_NAMESPACE;
use oxixml_xpath::{
    CompiledXPath, FN_NAMESPACE, StaticContext, XPath, XPathError, XPathErrorCode, XPathVersion,
};
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The XSLT version a stylesheet declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum XsltVersion {
    /// `version="1.0"`.
    #[default]
    V10,
    /// `version="2.0"`.
    V20,
    /// `version="3.0"` — and anything higher, which is processed in forwards-compatible mode.
    V30,
}

impl XsltVersion {
    /// Parses the `version` attribute, defaulting to 1.0 for anything unrecognized below 2.0
    /// and to 3.0 for anything above.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        let number: f64 = value.xml_trim().parse().unwrap_or(1.0);
        if number >= 3.0 {
            Self::V30
        } else if number >= 2.0 {
            Self::V20
        } else {
            Self::V10
        }
    }

    /// The XPath language level this XSLT version implies.
    ///
    /// [XSLT 3.0 §3.9](https://www.w3.org/TR/xslt-30/#backwards) reserves grammar-restricting
    /// *backwards-compatible behavior* for `version="1.0"` alone — XPath 2.0, 3.0 and 3.1 "share
    /// the XDM semantics and differ only in which grammar productions are accepted"
    /// ([`XPathVersion`] top-level docs), so a module that declares `version="2.0"` or
    /// `version="3.0"` is compiled at this processor's full implemented level rather than capped
    /// to the language the declared number happens to name; only `version="1.0"` switches to the
    /// genuinely different XPath 1.0 value model.
    #[must_use]
    pub const fn xpath_version(self) -> XPathVersion {
        match self {
            Self::V10 => XPathVersion::XPath10,
            Self::V20 | Self::V30 => XPathVersion::XPath31,
        }
    }

    /// Whether XSLT 2.0 and later constructs are available.
    #[must_use]
    pub const fn is_at_least_20(self) -> bool {
        !matches!(self, Self::V10)
    }

    /// The value `system-property('xsl:version')` reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V10 => "1.0",
            Self::V20 => "2.0",
            Self::V30 => "3.0",
        }
    }
}

/// One part of a compiled attribute value template.
#[derive(Debug)]
pub(crate) enum AvtPart {
    /// Literal text.
    Literal(String),
    /// An embedded expression.
    Expression(CompiledXPath),
}

/// A compiled attribute value template.
#[derive(Debug)]
pub(crate) struct Avt {
    parts: Vec<AvtPart>,
    constant: Option<String>,
}

impl Avt {
    /// A template that is just literal text.
    pub(crate) fn literal(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            parts: vec![AvtPart::Literal(text.clone())],
            constant: Some(text),
        }
    }

    /// The parts, for evaluation.
    pub(crate) fn parts(&self) -> &[AvtPart] {
        &self.parts
    }

    /// The value, when the template has no expressions at all.
    pub(crate) fn constant(&self) -> Option<&str> {
        self.constant.as_deref()
    }
}

/// The static context one stylesheet element compiles against.
///
/// The XPath static context is built lazily and cached: an environment that is derived and
/// then discarded — which happens for every element of a stylesheet — never pays for one.
#[derive(Debug)]
pub struct StaticEnv {
    namespaces: Namespaces,
    default_element_namespace: Option<Arc<str>>,
    default_collation: Option<Arc<str>>,
    version: XsltVersion,
    /// Whether the outermost element of the module says `version="1.0"`, see
    /// [`StaticEnv::set_module_version`].
    module_is_xslt10: bool,
    base_uri: Option<Arc<str>>,
    /// The URI of the module the environment belongs to, which `xml:base` does not change.
    module: Option<Arc<str>>,
    /// The mode `default-mode` puts in force, `None` for the unnamed mode.
    default_mode: Option<ExpandedName>,
    /// Whether `expand-text` makes text nodes *text value templates*.
    expand_text: bool,
    /// Whether the stated version is later than the one this processor implements, which puts
    /// forwards-compatible processing in force.
    forwards_compatible: bool,
    /// The `xsl:function` declarations the stylesheet makes, discovered before anything is
    /// compiled so that a call can be resolved wherever it is written.
    user_functions: Arc<Vec<crate::compile::FunctionSignature>>,
    /// The host's extension functions, from
    /// [`StaticOptions::with_functions`](crate::StaticOptions::with_functions).
    host_functions: Option<Arc<oxixml_fn::FunctionRegistry>>,
    /// The static variables and parameters of the whole stylesheet, shared by every environment
    /// derived from the one the compilation started with.
    ///
    /// A static variable is a property of the *package*, not of the element it happens to be
    /// written on ([XSLT 3.0 §9.6](https://www.w3.org/TR/xslt-30/#static-params)), and it is
    /// bound as the module tree is expanded — long before most environments that need to read it
    /// exist. Sharing one cell rather than copying the table into each derived environment is
    /// what lets a shadow attribute deep inside a template see a static parameter declared at
    /// the top of an imported module.
    statics: Rc<RefCell<super::statics::StaticBindings>>,
    /// How many of [`StaticEnv::statics`] a static expression written here can see, or `None`
    /// for all bound so far.
    visible_statics: Option<usize>,
    /// The variables in scope of expressions other than static ones.
    variables: VariableScope,
    /// The expanded name of every `xsl:key` the stylesheet declares, once the compilation has
    /// collected them — `None` before then, and in an environment built outside a compilation —
    /// so that a pattern rooted at a `key()` call can name a key nothing declares while it is
    /// compiled.
    declared_keys: Option<Arc<Vec<ExpandedName>>>,
    context: RefCell<Option<Arc<StaticContext>>>,
    /// The static contexts of the compilation, one for each distinct set of settings.
    contexts: Rc<RefCell<Contexts>>,
}

impl Clone for StaticEnv {
    fn clone(&self) -> Self {
        Self {
            namespaces: Arc::clone(&self.namespaces),
            default_element_namespace: self.default_element_namespace.clone(),
            default_collation: self.default_collation.clone(),
            version: self.version,
            module_is_xslt10: self.module_is_xslt10,
            base_uri: self.base_uri.clone(),
            module: self.module.clone(),
            default_mode: self.default_mode.clone(),
            expand_text: self.expand_text,
            forwards_compatible: self.forwards_compatible,
            user_functions: Arc::clone(&self.user_functions),
            host_functions: self.host_functions.clone(),
            statics: Rc::clone(&self.statics),
            visible_statics: self.visible_statics,
            variables: self.variables.clone(),
            declared_keys: self.declared_keys.clone(),
            context: RefCell::new(self.context.borrow().clone()),
            contexts: Rc::clone(&self.contexts),
        }
    }
}

impl StaticEnv {
    /// The environment of a stylesheet with no namespace bindings beyond the built-in ones.
    #[must_use]
    pub fn new(version: XsltVersion) -> Self {
        Self {
            namespaces: Namespaces::default(),
            default_element_namespace: None,
            default_collation: None,
            version,
            module_is_xslt10: matches!(version, XsltVersion::V10),
            base_uri: None,
            module: None,
            default_mode: None,
            expand_text: false,
            forwards_compatible: false,
            user_functions: Arc::new(Vec::new()),
            host_functions: None,
            statics: Rc::new(RefCell::new(super::statics::StaticBindings::default())),
            visible_statics: None,
            variables: VariableScope::default(),
            declared_keys: None,
            context: RefCell::new(None),
            contexts: Rc::default(),
        }
    }

    /// A fresh environment for a separately loaded stylesheet module.
    ///
    /// An imported or included module starts from its own namespaces, base URI and defaults;
    /// nothing of the referring module's environment carries over except the table of static
    /// variables, which [XSLT 3.0 §9.6](https://www.w3.org/TR/xslt-30/#static-params) makes a
    /// property of the *package* rather than of one module — a static parameter declared in the
    /// principal module is in scope in everything it imports afterwards, and a declaration in an
    /// imported module has to be visible to the importing one for `XTSE3450` to be detectable at
    /// all. The host's extension functions carry over too: they belong to the compilation, not
    /// to one module.
    pub(crate) fn for_module(&self, version: XsltVersion) -> Self {
        let mut env = Self::new(version);
        env.statics = Rc::clone(&self.statics);
        env.contexts = Rc::clone(&self.contexts);
        env.host_functions = self.host_functions.clone();
        env
    }

    /// The static variables and parameters the whole stylesheet declares.
    ///
    /// Every environment derived from one shares the table, so a binding made while a module is
    /// expanded is visible from every element compiled afterwards.
    pub(crate) fn statics(&self) -> &Rc<RefCell<super::statics::StaticBindings>> {
        &self.statics
    }

    /// Leaves in scope the static variables bound first, `count` of them.
    ///
    /// A declaration is compiled long after the module tree was expanded, when every static
    /// variable of the package is bound; [XSLT 3.0 §9.6](https://www.w3.org/TR/xslt-30/#static-params)
    /// puts in scope of the static expressions within it only those "whose declarations occur prior
    /// to the element containing the static expression in stylesheet tree order".
    pub(crate) fn set_visible_statics(&mut self, count: usize) {
        self.visible_statics = Some(count);
    }

    /// The variables in scope of expressions other than static ones.
    pub(crate) const fn variables(&self) -> &VariableScope {
        &self.variables
    }

    /// The variables in scope of expressions other than static ones, for a change to them.
    pub(crate) fn variables_mut(&mut self) -> &mut VariableScope {
        &mut self.variables
    }

    /// This environment with one more local variable in scope.
    pub(crate) fn with_local(&self, name: ExpandedName) -> Self {
        let mut env = self.clone();
        env.variables.bind(name);
        env
    }

    /// Checks that every variable `compiled` refers to is in scope.
    ///
    /// # Errors
    ///
    /// `XPST0008` for one that is not ([XPath 3.1 §3.1.2](https://www.w3.org/TR/xpath-31/#id-variables)).
    fn check_variables(&self, compiled: CompiledXPath, text: &str) -> XsltResult<CompiledXPath> {
        match compiled
            .undeclared_variables()
            .iter()
            .find(|name| !self.variables.admits(name))
        {
            None => {
                self.record_calls(&compiled);
                Ok(compiled)
            }
            Some(name) => Err(in_expression(
                XPathError::new(
                    XPathErrorCode::Xpst0008,
                    format!("the variable `${name}` is not in scope"),
                ),
                text,
            )),
        }
    }

    /// Records the functions `compiled` names, for the declaration it is a part of.
    fn record_calls(&self, compiled: &CompiledXPath) {
        if self.user_functions.is_empty() || !self.variables.records_references() {
            return;
        }
        for (name, arity) in crate::pattern::functions_named(compiled.syntax_tree()) {
            if !matches!(name.namespace(), None | Some(FN_NAMESPACE)) {
                self.variables
                    .refer_to(Referent::Function(name.clone(), arity));
            }
        }
    }

    /// The names of the static variables and parameters in scope here.
    pub(crate) fn visible_static_names(&self) -> Vec<ExpandedName> {
        self.statics.borrow().names(self.visible_statics)
    }

    /// Binds every static variable in scope into `context`, so that an expression evaluated at compile
    /// time can read them.
    pub(crate) fn bind_statics(
        &self,
        mut context: oxixml_xpath::DynamicContext,
    ) -> oxixml_xpath::DynamicContext {
        for name in self.visible_static_names() {
            let value = self.statics.borrow().value(&name, self.visible_statics);
            if let Some(value) = value {
                context = context.with_variable_name(name, value);
            }
        }
        context
    }

    /// The value of `name` on `element`, with a shadow attribute — `_name="{$STATIC}"` — taking
    /// the place of the attribute it names.
    ///
    /// # Errors
    ///
    /// Every static error expanding the shadow attribute raises.
    pub(crate) fn shadowed_attribute(
        &self,
        element: &oxixml_infoset::NodeRef,
        name: &str,
    ) -> XsltResult<Option<String>> {
        super::statics::shadowed_attribute(element, name, self)
    }

    /// Whether a call to `name` with `arity` arguments goes to one of the stylesheet's
    /// `xsl:function`s, and not to a host function that displaces it.
    pub(crate) fn calls_stylesheet_function(&self, name: &ExpandedName, arity: usize) -> bool {
        self.user_functions.iter().any(|signature| {
            signature.name == *name
                && signature.arity == arity
                && !signature.displaced_by(self.host_functions.as_deref())
        })
    }

    /// Publishes the stylesheet's `xsl:function` declarations, so that calls to them compile.
    pub(crate) fn set_user_functions(
        &mut self,
        functions: Arc<Vec<crate::compile::FunctionSignature>>,
    ) {
        self.user_functions = functions;
        self.invalidate();
    }

    /// Publishes the expanded names of the stylesheet's `xsl:key` declarations.
    pub(crate) fn set_declared_keys(&mut self, keys: Arc<Vec<ExpandedName>>) {
        self.declared_keys = Some(keys);
    }

    /// The expanded names of the stylesheet's `xsl:key` declarations, or `None` when this
    /// environment has not been told them.
    pub(crate) fn declared_keys(&self) -> Option<&[ExpandedName]> {
        self.declared_keys.as_deref().map(Vec::as_slice)
    }

    /// Publishes the host's extension functions, so that calls to them compile.
    pub(crate) fn set_host_functions(
        &mut self,
        functions: Option<Arc<oxixml_fn::FunctionRegistry>>,
    ) {
        self.host_functions = functions;
        self.invalidate();
    }

    /// The XSLT version in force.
    #[must_use]
    pub const fn version(&self) -> XsltVersion {
        self.version
    }

    /// Whether an element compiled in this environment is processed with *XSLT 1.0 behavior*:
    /// [XSLT 3.0 §3.9](https://www.w3.org/TR/xslt-30/#backwards) makes that the case when its
    /// effective version — the nearest `[xsl:]version` attribute — is 1.0, which this processor
    /// reads, as XSLT 2.0 required, as any value below 2.0.
    #[must_use]
    pub(crate) const fn xslt10_behavior(&self) -> bool {
        matches!(self.version, XsltVersion::V10)
    }

    /// The static base URI in force.
    #[must_use]
    pub fn base_uri(&self) -> Option<&str> {
        self.base_uri.as_deref()
    }

    /// The default collation in force.
    #[must_use]
    pub fn default_collation(&self) -> Option<&str> {
        self.default_collation.as_deref()
    }

    /// The mode `default-mode` puts in force — `None` for the unnamed mode.
    ///
    /// [XSLT 3.0 §3.7.2](https://www.w3.org/TR/xslt-30/#default-mode) makes the attribute
    /// apply to every `xsl:template` and `xsl:apply-templates` in its scope, including the
    /// element that carries it.
    #[must_use]
    pub(crate) fn default_mode(&self) -> Option<&ExpandedName> {
        self.default_mode.as_ref()
    }

    /// Sets the mode `default-mode` puts in force.
    pub(crate) fn set_default_mode(&mut self, mode: Option<ExpandedName>) {
        self.default_mode = mode;
    }

    /// Whether `expand-text` is in force, making every text node a *text value template* —
    /// [XSLT 3.0 §5.6.2](https://www.w3.org/TR/xslt-30/#text-value-templates).
    #[must_use]
    pub(crate) fn expands_text(&self) -> bool {
        self.expand_text
    }

    /// Sets whether `expand-text` is in force.
    pub(crate) fn set_expand_text(&mut self, expand: bool) {
        self.expand_text = expand;
    }

    /// Every namespace binding in scope, as `(prefix, uri)` pairs. The empty prefix is the
    /// default namespace.
    pub(crate) fn namespaces(&self) -> impl Iterator<Item = (&str, &str)> {
        self.namespaces
            .iter()
            .map(|(prefix, uri)| (prefix.as_str(), uri.as_str()))
    }

    /// Replaces the version, which `xsl:stylesheet/@version` and a literal result element's
    /// `xsl:version` both do.
    pub(crate) fn set_version(&mut self, version: XsltVersion) {
        if self.version != version {
            self.version = version;
            self.invalidate();
        }
    }

    /// Takes the version in force, that of the outermost element, for the version the module is
    /// written in.
    ///
    /// A module that says `version="1.0"` is one of XSLT 1.0, whose expressions convert a number
    /// to a string as [XPath 1.0 §4.2](https://www.w3.org/TR/xpath-10/#function-string) has it.
    /// XSLT 1.0 has no `version` attribute on any other element of its own, so one there belongs
    /// to a stylesheet of a later version, and asks for the XPath 1.0 compatibility mode of
    /// [XSLT 3.0 §3.9.1](https://www.w3.org/TR/xslt-30/#backwards-1.0), which leaves that
    /// conversion as it is (`xpath-compat-0109`, `xslt-compat-012`).
    pub(crate) fn set_module_version(&mut self) {
        self.module_is_xslt10 = self.xslt10_behavior();
        self.invalidate();
    }

    /// Whether the module is one of XSLT 1.0, see [`Self::set_module_version`].
    pub(crate) const fn module_is_xslt10(&self) -> bool {
        self.module_is_xslt10
    }

    /// This environment for an expression that XSLT 1.0 behavior does not reach: a static
    /// expression, whose "XPath 1.0 compatibility mode" is "false"
    /// ([XSLT 3.0 §9.7](https://www.w3.org/TR/xslt-30/#static-expression)), or one in a text value
    /// template, "since this construct was not available in XSLT 1.0"
    /// ([§3.9.1](https://www.w3.org/TR/xslt-30/#backwards-1.0)).
    pub(crate) fn without_xslt10_behavior(&self) -> Cow<'_, Self> {
        if !self.xslt10_behavior() {
            return Cow::Borrowed(self);
        }
        let mut env = self.clone();
        env.set_version(XsltVersion::V30);
        Cow::Owned(env)
    }

    /// Records the version exactly as it was written, so that
    /// [XSLT 3.0 §3.10](https://www.w3.org/TR/xslt-30/#forwards) *forwards-compatible
    /// processing* can be told apart from plain 3.0. `XsltVersion` deliberately folds every
    /// version at or above 3.0 into one value, which is right for language level and wrong for
    /// this question.
    pub(crate) fn set_version_text(&mut self, text: &str) {
        self.set_version(XsltVersion::parse(text));
        self.forwards_compatible = text
            .xml_trim()
            .parse::<f64>()
            .is_ok_and(|stated| stated > 3.0);
    }

    /// Whether this element is read in forwards-compatible mode, where an XSLT element the
    /// processor does not recognize is ignored rather than rejected.
    #[must_use]
    pub(crate) const fn forwards_compatible(&self) -> bool {
        self.forwards_compatible
    }

    /// Adds namespace bindings. An empty URI undeclares the prefix.
    pub(crate) fn declare_namespaces<'a>(
        &mut self,
        bindings: impl IntoIterator<Item = (Option<&'a str>, &'a str)>,
    ) {
        let mut changed = false;
        for (prefix, uri) in bindings {
            let key = prefix.unwrap_or("");
            let bound = self.namespaces.get(key).map(String::as_str);
            // The table is shared until a binding really changes.
            if bound == (!uri.is_empty()).then_some(uri) {
                continue;
            }
            let namespaces = Arc::make_mut(&mut self.namespaces);
            if uri.is_empty() {
                namespaces.remove(key);
            } else {
                namespaces.insert(key.to_owned(), uri.to_owned());
            }
            changed = true;
        }
        if changed {
            // The table was copied. As in `shared_context`, being over the limit is told later.
            let _ = self.count(self.settings_size());
            self.invalidate();
        }
    }

    /// Drops every binding whose prefix is not among `in_scope`.
    ///
    /// A namespace *undeclaration* is invisible in a list of declarations — it is the absence of
    /// a binding, not a binding to nothing — so an environment built by accumulating
    /// declarations has to be told which prefixes survived. `in_scope` is the element's whole
    /// namespace axis, which is exactly that list.
    pub(crate) fn undeclare_namespaces_absent_from<'a>(
        &mut self,
        in_scope: impl IntoIterator<Item = Option<&'a str>>,
    ) {
        let kept: Vec<&str> = in_scope
            .into_iter()
            .map(|prefix| prefix.unwrap_or(""))
            .collect();
        let dropped: Vec<String> = self
            .namespaces
            .keys()
            .filter(|prefix| !kept.contains(&prefix.as_str()))
            .cloned()
            .collect();
        if dropped.is_empty() {
            return;
        }
        let namespaces = Arc::make_mut(&mut self.namespaces);
        for prefix in dropped {
            namespaces.remove(&prefix);
        }
        self.invalidate();
    }

    /// Sets `xpath-default-namespace`.
    pub(crate) fn set_default_element_namespace(&mut self, uri: Option<String>) {
        if self.default_element_namespace.as_deref() != uri.as_deref() {
            self.default_element_namespace = uri.map(Arc::from);
            self.invalidate();
        }
    }

    /// Sets `default-collation`.
    pub(crate) fn set_default_collation(&mut self, uri: Option<String>) {
        if self.default_collation.as_deref() != uri.as_deref() {
            self.default_collation = uri.map(Arc::from);
            self.invalidate();
        }
    }

    /// Sets the static base URI, which `xml:base` and the module's own location supply.
    pub(crate) fn set_base_uri(&mut self, uri: Option<String>) {
        if self.base_uri.as_deref() != uri.as_deref() {
            self.base_uri = uri.map(Arc::from);
            self.invalidate();
        }
    }

    /// Starts reading the module retrieved from `uri`, whose base URI that is.
    pub(crate) fn set_module(&mut self, uri: Option<String>) {
        self.module = uri.as_deref().map(Arc::from);
        self.set_base_uri(uri);
    }

    /// Where `element`, an element of this module, is written.
    pub(crate) fn locate(&self, element: &oxixml_infoset::NodeRef) -> Option<Location> {
        Location::new(self.module.clone(), element.source_position())
    }

    /// Counts `bytes` that the compiled stylesheet takes, or that it takes to compile it.
    ///
    /// # Errors
    ///
    /// The code for a limit, when the host does not allow for them.
    pub(crate) fn count(&self, bytes: usize) -> XsltResult<()> {
        self.contexts.borrow_mut().held.add(bytes);
        Ok(memory::check()?)
    }

    /// What was counted, for the compiled stylesheet to keep.
    pub(crate) fn take_held(&self) -> Held {
        std::mem::take(&mut self.contexts.borrow_mut().held)
    }

    /// What the settings take that every context has a copy of.
    fn settings_size(&self) -> usize {
        self.base_uri.as_ref().map_or(0, |uri| uri.len())
            + self
                .namespaces
                .iter()
                .map(|(prefix, uri)| prefix.len() + uri.len() + size_of::<(String, String)>())
                .sum::<usize>()
    }

    fn invalidate(&mut self) {
        *self.context.borrow_mut() = None;
    }

    /// Whether the XPath static context has been built and cached — for the tests that check
    /// which compilations build one.
    #[cfg(test)]
    pub(crate) fn has_cached_context(&self) -> bool {
        self.context.borrow().is_some()
    }

    /// The static context with every variable reference allowed: the one an environment with the
    /// same settings built before, or a new one.
    fn shared_context(&self) -> Arc<StaticContext> {
        let library = self
            .contexts
            .borrow_mut()
            .library(&self.user_functions, self.host_functions.as_ref())
            .index;
        let key = ContextKey {
            namespaces: Arc::clone(&self.namespaces),
            default_element_namespace: self.default_element_namespace.clone(),
            default_collation: self.default_collation.clone(),
            base_uri: self.base_uri.clone(),
            xslt10_behavior: self.xslt10_behavior(),
            module_is_xslt10: self.module_is_xslt10,
            library,
        };
        if let Some(context) = self.contexts.borrow().get(&key) {
            return context;
        }
        // The key and the context have the bindings, and the tables of the prefixes. What is over
        // the limit is told when something is counted the next time.
        let size = size_of::<StaticContext>() + 3 * self.settings_size();
        let _ = self.count(size);
        let built = self.build_context(None);
        self.contexts.borrow_mut().insert(key, Arc::clone(&built));
        built
    }

    /// The namespace bindings in scope, for resolving a `QName` computed at run time.
    pub(crate) fn prefixes(&self) -> Arc<Vec<(String, String)>> {
        self.contexts.borrow_mut().prefixes(&self.namespaces)
    }

    /// How many static contexts the compilation this environment belongs to has built and kept.
    #[cfg(test)]
    pub(crate) fn shared_contexts(&self) -> usize {
        self.contexts.borrow().len()
    }

    /// Builds the static context, either with every variable reference allowed (`None`) or with
    /// exactly `declared` in scope, so that a reference to anything else is `XPST0008`.
    fn build_context(&self, declared: Option<&[ExpandedName]>) -> Arc<StaticContext> {
        self.build_context_with(declared, false)
    }

    /// Builds the static context, optionally restricted to what a *static expression* may see.
    fn build_context_with(
        &self,
        declared: Option<&[ExpandedName]>,
        restricted: bool,
    ) -> Arc<StaticContext> {
        // XSLT 1.0 §12 defines `format-number` and `generate-id` itself, independently of
        // whichever XPath version the stylesheet's declared version compiles as — see
        // `StaticContext::with_xslt_functions`. Every XSLT version needs this: a `version="1.0"`
        // module compiles its expressions as XPath 1.0, which predates both functions in F&O.
        // A static expression sees neither library: §9.7 gives it F&O plus the four availability
        // functions and nothing else, `format-number` and `generate-id` included only in as far
        // as F&O itself defines them — plus "the set of extension functions that are present in
        // the static context of every XPath expression", which are the host's.
        let host = self.host_functions.as_deref();
        let mut context = if restricted {
            StaticContext::new().with_functions(functions::static_registry_with(host))
        } else {
            let mut contexts = self.contexts.borrow_mut();
            let library = contexts.library(&self.user_functions, self.host_functions.as_ref());
            let context = StaticContext::new()
                .with_shared_functions(Arc::clone(&library.full))
                .with_xslt_functions()
                .with_host_signatures(Arc::clone(&library.signatures));
            // XSLT 3.0 §3.9.1: with XSLT 1.0 behavior, a call to an extension function this
            // processor has no implementation of compiles, and is `XTDE1425` only if evaluated.
            let context = if self.module_is_xslt10 {
                context
            } else {
                context.with_exponent_numbers()
            };
            if self.xslt10_behavior() {
                context.with_unknown_function_fallback(functions::unavailable_extension_function())
            } else {
                context
            }
        };
        context = match declared {
            None => context.with_undeclared_variables(),
            Some(names) => names.iter().fold(context, |context, name| {
                context.with_variable_name(name.clone())
            }),
        };
        for (prefix, uri) in self.namespaces.iter() {
            // Binding the empty prefix would set the XPath *default element namespace*, which in
            // a stylesheet is `[xsl:]xpath-default-namespace` and not this at all. The default
            // namespace declaration still has to reach the runtime, because
            // [XSLT 3.0 §5.1.1](https://www.w3.org/TR/xslt-30/#qname) expands the
            // argument of `element-available` with it, so it travels under its own key.
            if prefix.is_empty() {
                context = context.with_namespace(crate::names::DEFAULT_NAMESPACE_KEY, uri.clone());
                continue;
            }
            context = context.with_namespace(prefix.clone(), uri.clone());
        }
        if let Some(uri) = &self.default_element_namespace {
            context = context.with_default_element_namespace(uri.as_ref());
        }
        if let Some(collation) = &self.default_collation {
            context = context.with_default_collation(collation.as_ref());
        }
        if let Some(base) = &self.base_uri {
            context = context.with_base_uri(base.as_ref());
        }
        Arc::new(context)
    }

    /// The XPath static context this environment produces.
    #[must_use]
    pub fn xpath_context(&self) -> Arc<StaticContext> {
        if let Some(context) = self.context.borrow().as_ref() {
            return Arc::clone(context);
        }
        let built = self.shared_context();
        *self.context.borrow_mut() = Some(Arc::clone(&built));
        built
    }

    /// Re-compiles an expression with exactly `declared` in scope instead of the usual
    /// "anything goes" variable scope, so that the XPath parser itself decides — range
    /// variables, shadowing and all — whether the expression refers to a name that is not in
    /// scope.
    ///
    /// The engine normally compiles with [`StaticContext::with_undeclared_variables`], because
    /// a stylesheet may refer to a global that is declared later in the module or in another
    /// one; this is the one place that needs the strict reading.
    ///
    /// # Errors
    ///
    /// `XPST0008` when the expression refers to a variable outside `declared`, plus whatever
    /// else the expression fails to compile with.
    pub(crate) fn compile_expression_in_scope(
        &self,
        text: &str,
        declared: &[ExpandedName],
    ) -> XsltResult<CompiledXPath> {
        let env = self.without_xslt10_behavior();
        XPath::compile_shared(
            text,
            env.version.xpath_version(),
            env.build_context(Some(declared)),
        )
        .map_err(|error| XsltError::from(error).as_static())
    }

    /// Compiles a *static expression* — the value of a `[xsl:]use-when` attribute, or the
    /// `select` of a `static="yes"` variable — against the restricted context
    /// [XSLT 3.0 §9.7](https://www.w3.org/TR/xslt-30/#static-expression) gives it.
    ///
    /// Three of that section's constraints are visible here, and each of them is what a whole
    /// group of the suite's cases asks about. The in-scope variables are the *static* variables
    /// declared before this element and nothing else, so a reference to an ordinary stylesheet
    /// variable is `XPST0008`. The function library is F&O plus the four availability functions,
    /// so a call to a stylesheet function — or to `current()`, or to `key()` — is `XPST0017`.
    /// And the context item is absent, so a path expression that needs one is `XPDY0002` when
    /// the expression is evaluated.
    ///
    /// # Errors
    ///
    /// `XPST0003`, `XPST0008`, `XPST0017` and friends, re-labelled as static XSLT errors.
    pub(crate) fn compile_static_expression(&self, text: &str) -> XsltResult<CompiledXPath> {
        let declared = self.visible_static_names();
        let env = self.without_xslt10_behavior();
        XPath::compile_shared(
            text,
            env.version.xpath_version(),
            env.build_context_with(Some(&declared), true),
        )
        .map_err(|error| in_expression(error, text))
    }

    /// Compiles an XPath expression.
    ///
    /// # Errors
    ///
    /// `XPST0003` and friends, re-labelled as static XSLT errors, and `XPST0008` for a variable
    /// that is not in scope here.
    pub(crate) fn compile_expression(&self, text: &str) -> XsltResult<CompiledXPath> {
        XPath::compile_shared(text, self.version.xpath_version(), self.xpath_context())
            .map_err(|error| in_expression(error, text))
            .and_then(|compiled| self.check_variables(compiled, text))
    }

    /// Compiles an expression written for a pattern: the one it is equivalent to, or the call it
    /// starts at. A pattern has the grammar of XSLT 3.0 in every stylesheet, so with
    /// `version="1.0"` these need forms that XPath 1.0 does not have. An error quotes `pattern`,
    /// which is what the stylesheet says.
    ///
    /// # Errors
    ///
    /// As [`StaticEnv::compile_expression`].
    pub(crate) fn compile_for_pattern(
        &self,
        text: &str,
        pattern: &str,
    ) -> XsltResult<CompiledXPath> {
        XPath::compile_derived(text, self.version.xpath_version(), self.xpath_context())
            .map_err(|error| in_expression(error, pattern))
            .and_then(|compiled| self.check_variables(compiled, pattern))
    }

    /// Compiles an attribute value template.
    ///
    /// # Errors
    ///
    /// `XTSE0350`, `XTSE0370` or any static error an embedded expression raises.
    pub(crate) fn compile_avt(&self, text: &str) -> XsltResult<Avt> {
        self.count(2 * text.len())?;
        let pieces = avt::parse(text)?;
        self.count(pieces.len() * size_of::<AvtPart>())?;
        if avt::is_constant(&pieces) {
            return Ok(Avt::literal(avt::literal_text(&pieces)));
        }
        let mut parts = Vec::with_capacity(pieces.len());
        for piece in pieces {
            parts.push(match piece {
                avt::AvtPiece::Literal(text) => AvtPart::Literal(text),
                avt::AvtPiece::Expression(text) => {
                    AvtPart::Expression(self.compile_expression(&text)?)
                }
            });
        }
        Ok(Avt {
            parts,
            constant: None,
        })
    }

    /// Resolves a prefix to a namespace URI.
    ///
    /// # Errors
    ///
    /// `XTSE0280` when the prefix is not bound.
    pub(crate) fn resolve_prefix(&self, prefix: &str) -> XsltResult<String> {
        if prefix == "xml" {
            return Ok(XML_NAMESPACE.to_owned());
        }
        self.namespaces.get(prefix).cloned().ok_or_else(|| {
            XsltError::stat1c("XTSE0280", format!("the prefix `{prefix}` is not bound"))
        })
    }

    /// Resolves a lexical `QName` in the element and type namespace: an unprefixed name takes
    /// `xpath-default-namespace`.
    ///
    /// # Errors
    ///
    /// `XTSE0020` when the value is not an `EQName`, `XTSE0280` when the prefix is not bound.
    pub(crate) fn resolve_element_name(&self, lexical: &str) -> XsltResult<ExpandedName> {
        self.resolve(lexical, self.default_element_namespace.as_deref())
    }

    /// Resolves a lexical `QName` written on a serialization parameter, where an unprefixed
    /// name takes the default namespace declaration (`xmlns="…"`) in scope.
    ///
    /// # Errors
    ///
    /// `XTSE0020` when the value is not an `EQName`, `XTSE0280` when the prefix is not bound.
    pub(crate) fn resolve_output_name(&self, lexical: &str) -> XsltResult<ExpandedName> {
        let default = self
            .namespaces
            .get("")
            .map(String::as_str)
            .filter(|uri| !uri.is_empty());
        self.resolve(lexical, default)
    }

    /// Resolves a lexical `QName` in the attribute and variable namespace: an unprefixed name is
    /// in no namespace.
    ///
    /// # Errors
    ///
    /// `XTSE0020` when the value is not an `EQName`, `XTSE0280` when the prefix is not bound.
    pub(crate) fn resolve_attribute_name(&self, lexical: &str) -> XsltResult<ExpandedName> {
        self.resolve(lexical, None)
    }

    /// Expands the `EQName` an attribute holds, an unprefixed name taking `default`.
    ///
    /// An attribute typed `xs:QName` or `EQName` has the `collapse` white-space facet, which
    /// removes XML white space at either end and nothing else: a name padded with a no-break
    /// space or an ideographic space is not a name at all. A value that is not an `EQName` is
    /// not one of the values the attribute permits, which
    /// [XSLT 3.0 §2.2](https://www.w3.org/TR/xslt-30/#notation) makes `XTSE0020`; only a
    /// well-formed name gets as far as having its prefix looked up.
    fn resolve(&self, lexical: &str, default: Option<&str>) -> XsltResult<ExpandedName> {
        let lexical = super::trim_xml_whitespace(lexical);
        if !super::is_eqname(lexical) {
            return Err(XsltError::stat1c(
                "XTSE0020",
                format!("`{lexical}` is not an EQName"),
            ));
        }
        // The `EQName` production of XPath 3.0 admits `Q{uri}local`, which XSLT 3.0 §5.1.1
        // allows wherever a name is written. Its URI may contain colons, so it has to be split
        // on the brace before anything looks for a prefix.
        if let Some(rest) = lexical.strip_prefix("Q{")
            && let Some((namespace, local)) = rest.split_once('}')
        {
            let namespace = super::collapse_xml_whitespace(namespace);
            return Ok(ExpandedName::new(
                (!namespace.is_empty()).then_some(namespace),
                local,
            ));
        }
        match lexical.split_once(':') {
            None => Ok(ExpandedName::new(default, lexical)),
            Some((prefix, local)) => {
                let namespace = self.resolve_prefix(prefix)?;
                Ok(ExpandedName::new(Some(namespace), local))
            }
        }
    }
}

/// Checks the value an `[xsl:]version` attribute states.
///
/// # Errors
///
/// `XTSE0110`, which [XSLT 3.0 §3.7](https://www.w3.org/TR/xslt-30/#stylesheet-element) makes a
/// static error for a value outside the lexical space of `xs:decimal`: the exponent in
/// `error-0110a`'s `2.0e3` makes it a number to `f64` but not to `xs:decimal`.
pub(crate) fn check_version_text(text: &str) -> XsltResult<()> {
    if is_decimal_literal(text.xml_trim()) {
        return Ok(());
    }
    Err(XsltError::stat1c(
        "XTSE0110",
        format!("`{text}` is not a version number"),
    ))
}

/// Whether `text` is in the lexical space of `xs:decimal`: an optional sign, then digits with
/// at most one decimal point among them and at least one digit in all.
fn is_decimal_literal(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (digits, ""),
    };
    !(whole.is_empty() && fraction.is_empty())
        && whole.chars().all(|digit| digit.is_ascii_digit())
        && fraction.chars().all(|digit| digit.is_ascii_digit())
}

/// `error`, raised by compiling `text`, as the static error of a stylesheet.
fn in_expression(error: XPathError, text: &str) -> XsltError {
    XsltError::from(error)
        .contextualize(&format!("in the XPath expression `{}`", text.xml_trim()))
        .as_static()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_map_onto_xpath_levels() {
        assert_eq!(XsltVersion::parse("1.0"), XsltVersion::V10);
        assert_eq!(XsltVersion::parse("2.0"), XsltVersion::V20);
        assert_eq!(XsltVersion::parse("3.0"), XsltVersion::V30);
        assert_eq!(XsltVersion::parse("4.0"), XsltVersion::V30);
        assert_eq!(XsltVersion::parse("nonsense"), XsltVersion::V10);
        assert_eq!(XsltVersion::V10.xpath_version(), XPathVersion::XPath10);
        // XSLT 3.0 §3.9 reserves grammar-restricting backwards-compatible behavior for
        // version="1.0" alone; a 2.0-declared module compiles at the implemented level.
        assert_eq!(XsltVersion::V20.xpath_version(), XPathVersion::XPath31);
        assert_eq!(XsltVersion::V30.xpath_version(), XPathVersion::XPath31);
        assert!(XsltVersion::V20.is_at_least_20());
    }

    #[test]
    fn names_resolve_per_namespace() -> XsltResult<()> {
        let mut env = StaticEnv::new(XsltVersion::V20);
        env.declare_namespaces([(Some("p"), "urn:p"), (None, "urn:default")]);
        env.set_default_element_namespace(Some("urn:xpath".to_owned()));

        assert_eq!(
            env.resolve_element_name("a")?,
            ExpandedName::new(Some("urn:xpath"), "a")
        );
        assert_eq!(
            env.resolve_attribute_name("a")?,
            ExpandedName::new(None::<&str>, "a")
        );
        assert_eq!(
            env.resolve_element_name("p:a")?,
            ExpandedName::new(Some("urn:p"), "a")
        );
        assert!(env.resolve_element_name("q:a").is_err());
        Ok(())
    }

    #[test]
    fn expressions_and_templates_compile() -> XsltResult<()> {
        let env = StaticEnv::new(XsltVersion::V20);
        assert!(env.compile_expression("1 + 1").is_ok());
        assert!(env.compile_expression("1 +").is_err());

        let constant = env.compile_avt("plain")?;
        assert_eq!(constant.constant(), Some("plain"));
        let dynamic = env.compile_avt("a{1}")?;
        assert_eq!(dynamic.constant(), None);
        assert_eq!(dynamic.parts().len(), 2);
        Ok(())
    }
}
