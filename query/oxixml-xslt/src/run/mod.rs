//! The transformation engine: the run-time half of the crate.

mod analyze;
mod context_item;
mod emit;
mod exec;
pub(crate) mod functions;
mod group;
mod keys;
mod maps;
mod number;
mod populated;
mod sort;

pub(crate) use emit::Emitter;

use crate::compile::{Instruction, ModeKey, StylesheetIr};
use crate::error::{XsltError, XsltResult};
use crate::output::OutputProperties;
use crate::resolve::{DocumentStripper, Resolver, XPathResolver};
use crate::tree::ResultTree;
use oxixml_fn::FnContext;
use oxixml_infoset::{ExpandedName, Item, NodeKind, NodeRef, Sequence, XdmNode};
use oxixml_xpath::{CompiledXPath, DocumentResolver, DynamicContext, Focus, XpathValue};
use oxixml_xsd::TimezoneOffset;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

thread_local! {
    /// The transformation whose XSLT-specific functions — `current()`, `key()`,
    /// `current-group()` — are in scope on this thread.
    ///
    /// The function library is a set of plain closures with no place to hang a transformation
    /// on, so the engine publishes itself here for the duration of a run. The value is only
    /// ever read while the engine is on the stack.
    static ACTIVE: RefCell<Vec<Rc<Runtime>>> = const { RefCell::new(Vec::new()) };
}

/// The transformation currently running on this thread.
pub(crate) fn current_runtime() -> Option<Rc<Runtime>> {
    ACTIVE.with(|stack| stack.borrow().last().map(Rc::clone))
}

/// Runs `body` with `runtime` published as the active transformation.
pub(crate) fn with_runtime<R>(runtime: Rc<Runtime>, body: impl FnOnce() -> R) -> R {
    ACTIVE.with(|stack| stack.borrow_mut().push(runtime));
    let result = body();
    ACTIVE.with(|stack| {
        stack.borrow_mut().pop();
    });
    result
}

/// A chain of variable bindings, cheap to extend and to clone.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bindings(Option<Rc<Binding>>);

#[derive(Debug)]
struct Binding {
    name: ExpandedName,
    value: XpathValue,
    parent: Option<Rc<Binding>>,
}

impl Bindings {
    /// Extends the chain, shadowing any earlier binding of the same name.
    pub(crate) fn bind(&self, name: ExpandedName, value: XpathValue) -> Self {
        Self(Some(Rc::new(Binding {
            name,
            value,
            parent: self.0.clone(),
        })))
    }

    /// The value bound to `name`, if any.
    pub(crate) fn get(&self, name: &ExpandedName) -> Option<&XpathValue> {
        let mut current = self.0.as_deref();
        while let Some(binding) = current {
            if &binding.name == name {
                return Some(&binding.value);
            }
            current = binding.parent.as_deref();
        }
        None
    }

    /// Every binding, innermost first, with shadowed names dropped.
    pub(crate) fn visible(&self) -> Vec<(&ExpandedName, &XpathValue)> {
        let mut out: Vec<(&ExpandedName, &XpathValue)> = Vec::new();
        let mut current = self.0.as_deref();
        while let Some(binding) = current {
            if !out.iter().any(|(name, _)| *name == &binding.name) {
                out.push((&binding.name, &binding.value));
            }
            current = binding.parent.as_deref();
        }
        out
    }
}

/// The evaluation context one instruction sees.
#[derive(Debug, Clone)]
pub(crate) struct Context {
    /// The context item — the *current node* when it is a node.
    pub(crate) item: Option<Item>,
    /// `position()`.
    pub(crate) position: usize,
    /// `last()`.
    pub(crate) size: usize,
    /// The variables in scope.
    pub(crate) bindings: Bindings,
    /// The tunnel parameters in scope.
    pub(crate) tunnel: Bindings,
    /// The mode in force.
    pub(crate) mode: ModeKey,
    /// The template rule currently being applied, for `xsl:next-match` and `xsl:apply-imports`.
    pub(crate) rule: Option<usize>,
}

impl Context {
    /// A context with `item` in focus and nothing bound.
    pub(crate) fn new(item: Option<Item>) -> Self {
        Self {
            item,
            position: 1,
            size: 1,
            bindings: Bindings::default(),
            tunnel: Bindings::default(),
            mode: ModeKey::Default,
            rule: None,
        }
    }

    /// The same context with a new focus.
    ///
    /// [XSLT 3.0 §6.7](https://www.w3.org/TR/xslt-30/#current-template-rule): "The current
    /// template rule is cleared (becomes absent) by any instruction that evaluates an operand
    /// with changed focus" — the spec then lists `xsl:for-each`, `xsl:for-each-group`,
    /// `xsl:analyze-string`, `xsl:iterate`, `xsl:sort`, `xsl:key` and `xsl:copy` with a
    /// `select`, which are exactly this constructor's callers. Changing the focus and clearing
    /// the rule therefore happen together, so that an `xsl:next-match` written inside any of
    /// them is `XTDE0560` rather than a recursive re-match of the new focus.
    pub(crate) fn with_focus(&self, item: Item, position: usize, size: usize) -> Self {
        let mut next = self.clone();
        next.item = Some(item);
        next.position = position;
        next.size = size;
        next.rule = None;
        next
    }
}

pub(crate) use keys::KeyIndex;

/// The mutable state one transformation carries.
pub(crate) struct Runtime {
    pub(crate) ir: Arc<StylesheetIr>,
    pub(crate) resolver: Option<Arc<dyn Resolver>>,
    pub(crate) xpath_resolver: Option<Arc<dyn DocumentResolver>>,
    /// Applies `xsl:strip-space` to documents loaded during the run.
    pub(crate) stripper: Arc<DocumentStripper>,
    pub(crate) fn_context: FnContext,
    /// The static context pattern predicates are compiled and evaluated against, built once so
    /// that matching a rule does not rebuild the function library.
    pub(crate) pattern_static: Arc<oxixml_xpath::StaticContext>,
    pub(crate) base_uri: Option<String>,
    pub(crate) globals: RefCell<Vec<(ExpandedName, XpathValue)>>,
    pub(crate) current: RefCell<Vec<Option<Item>>>,
    pub(crate) groups: RefCell<Vec<(Vec<Item>, Sequence)>>,
    pub(crate) regex_groups: RefCell<Vec<Vec<String>>>,
    pub(crate) keys: RefCell<HashMap<(ExpandedName, u64), Rc<KeyIndex>>>,
    /// The key indexes currently being built, so that a key whose pattern or `use` expression
    /// calls the key itself is reported rather than recursing without end.
    pub(crate) keys_in_progress: RefCell<Vec<(ExpandedName, u64)>>,
    pub(crate) messages: RefCell<Vec<String>>,
    pub(crate) result_documents: RefCell<Vec<(String, String)>>,
    /// Serialization properties an `xsl:result-document` without an `href` imposed on the
    /// principal result, which [XSLT 3.0 §23.1](https://www.w3.org/TR/xslt-30/#result-document)
    /// says apply to that destination.
    pub(crate) principal_output: RefCell<Option<std::sync::Arc<OutputProperties>>>,
    /// The resolved `href` of every `xsl:result-document` instruction currently being
    /// evaluated, innermost last — what `fn:current-output-uri()` reports while it is not in
    /// *temporary output state*. [XSLT 3.0 §18.9](https://www.w3.org/TR/xslt-30/#func-current-output-uri).
    pub(crate) open_result_document_uris: RefCell<Vec<String>>,
    pub(crate) recursion: RefCell<usize>,
    /// How deeply the engine is inside *temporary output state* — the content of a variable,
    /// a function, an attribute or a message — where `xsl:result-document` is `XTDE1480`.
    pub(crate) temporary_output: std::cell::Cell<usize>,
    /// Instructions executed so far, against [`Runtime::step_limit`].
    pub(crate) steps: std::cell::Cell<u64>,
    /// The budget a caller set, or `None` for an unlimited transformation.
    pub(crate) step_limit: Option<u64>,
    /// The template-instantiation depth at which the engine stops, from
    /// [`Parameters::with_recursion_limit`](crate::Parameters::with_recursion_limit) or
    /// [`MAX_RECURSION`].
    pub(crate) recursion_limit: usize,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime")
            .field("templates", &self.ir.templates.len())
            .finish_non_exhaustive()
    }
}

impl Runtime {
    /// The innermost current node, which `current()` reports.
    pub(crate) fn current_item(&self) -> Option<Item> {
        self.current.borrow().last().cloned().flatten()
    }

    /// The innermost group, which `current-group()` reports.
    pub(crate) fn current_group(&self) -> Option<Vec<Item>> {
        self.groups.borrow().last().map(|(group, _)| group.clone())
    }

    /// The innermost grouping key, which `current-grouping-key()` reports.
    pub(crate) fn current_grouping_key(&self) -> Option<Sequence> {
        self.groups.borrow().last().map(|(_, key)| key.clone())
    }

    /// The innermost regular-expression capture groups, which `regex-group()` reports.
    pub(crate) fn regex_group(&self, index: usize) -> Option<String> {
        self.regex_groups
            .borrow()
            .last()
            .and_then(|groups| groups.get(index).cloned())
    }

    /// What `fn:current-output-uri()` reports.
    ///
    /// [XSLT 3.0 §18.9](https://www.w3.org/TR/xslt-30/#func-current-output-uri): the URI of the
    /// innermost `xsl:result-document` instruction currently being evaluated; the empty
    /// sequence in *temporary output state* (constructing a variable, a parameter, a
    /// stylesheet function's result, an attribute and the like — never a final result tree),
    /// and the empty sequence for the principal output destination too, since this processor
    /// has no notion of a URI the principal result is ultimately written to.
    pub(crate) fn current_output_uri(&self) -> Option<String> {
        if self.temporary_output.get() > 0 {
            return None;
        }
        self.open_result_document_uris.borrow().last().cloned()
    }
}

/// The default maximum depth of template instantiation, which turns unbounded recursion into an
/// error rather than a stack overflow.
///
/// The figure is a compromise, and it is bounded from above by the *native* stack, not by
/// taste. Measured on this workspace (macOS/aarch64, release profile, one thread with an 8 MiB
/// stack — the default for a process's main thread), one level of template instantiation costs
/// roughly 6.5–7 KiB of native stack: a chain of `xsl:call-template` survives depth 1 200 and
/// overflows at 1 300, and the heavier `xsl:apply-templates`-inside-`xsl:for-each` chain
/// survives 1 100 and overflows at 1 200. On a thread with Rust's default 2 MiB stack, even
/// depth 1 000 overflows. Raising this constant would therefore trade a diagnosable error for
/// an abort, so it stays where it is.
///
/// Recursion is also how XSLT expresses iteration over a list, so a stylesheet that walks 500
/// items with a non-tail-recursive named template is ordinary rather than runaway —
/// `call-template-1001` in the W3C suite does exactly that. A caller that knows it is running
/// on a larger stack (the conformance harness gives its worker thread 256 MiB precisely because
/// suite stylesheets recurse deeply on purpose) can raise the ceiling with
/// [`Parameters::with_recursion_limit`](crate::Parameters::with_recursion_limit); a caller that
/// simply wants to bound the work should use
/// [`Parameters::with_step_limit`](crate::Parameters::with_step_limit) instead.
pub(crate) const MAX_RECURSION: usize = 1_000;

/// The engine.
pub(crate) struct Transformer {
    pub(crate) runtime: Rc<Runtime>,
}

impl Transformer {
    pub(crate) fn new(
        ir: Arc<StylesheetIr>,
        resolver: Option<Arc<dyn Resolver>>,
        base_uri: Option<String>,
        step_limit: Option<u64>,
        recursion_limit: Option<usize>,
        implicit_timezone: Option<TimezoneOffset>,
    ) -> Self {
        let mut fn_context = FnContext::new();
        if let Some(base) = &base_uri {
            fn_context = fn_context.with_static_base_uri(base.clone());
        }
        if let Some(timezone) = implicit_timezone {
            fn_context = fn_context.with_implicit_timezone(timezone);
        }
        for (name, format) in &ir.decimal_formats {
            fn_context = match name {
                None => fn_context.with_default_decimal_format(format.clone()),
                Some(name) => fn_context.with_decimal_format(name.clone(), format.clone()),
            };
        }
        if let Some(collation) = &ir.default_collation
            && let Ok(updated) = fn_context.clone().with_default_collation(collation)
        {
            fn_context = updated;
        }
        // A pattern predicate may call an `xsl:function`, so the static context patterns are
        // evaluated against needs the same stylesheet functions the compiler saw; without them
        // a call such as `match="A[my:test(.)]"` reports `XPST0017` at match time.
        let user_functions: Vec<(ExpandedName, usize)> = ir
            .functions
            .keys()
            .map(|(name, arity)| (name.clone(), *arity))
            .collect();
        let stripper = Arc::new(DocumentStripper::new(Arc::clone(&ir)));
        let xpath_resolver: Option<Arc<dyn DocumentResolver>> = resolver.as_ref().map(|resolver| {
            Arc::new(XPathResolver {
                inner: Arc::clone(resolver),
                base: base_uri.clone(),
                stripper: Arc::clone(&stripper),
            }) as Arc<dyn DocumentResolver>
        });
        Self {
            runtime: Rc::new(Runtime {
                ir,
                resolver,
                xpath_resolver,
                stripper,
                fn_context,
                pattern_static: Arc::new(
                    oxixml_xpath::StaticContext::new()
                        .with_functions(functions::registry_with(&user_functions))
                        .with_undeclared_variables()
                        .with_xslt_functions(),
                ),
                base_uri,
                globals: RefCell::new(Vec::new()),
                current: RefCell::new(Vec::new()),
                groups: RefCell::new(Vec::new()),
                regex_groups: RefCell::new(Vec::new()),
                keys: RefCell::new(HashMap::new()),
                keys_in_progress: RefCell::new(Vec::new()),
                messages: RefCell::new(Vec::new()),
                result_documents: RefCell::new(Vec::new()),
                principal_output: RefCell::new(None),
                open_result_document_uris: RefCell::new(Vec::new()),
                recursion: RefCell::new(0),
                temporary_output: std::cell::Cell::new(0),
                steps: std::cell::Cell::new(0),
                step_limit,
                recursion_limit: recursion_limit.unwrap_or(MAX_RECURSION),
            }),
        }
    }

    pub(crate) fn ir(&self) -> &StylesheetIr {
        &self.runtime.ir
    }

    /// Builds the dynamic context an expression is evaluated in.
    pub(crate) fn dynamic_context(
        &self,
        compiled: &CompiledXPath,
        context: &Context,
    ) -> DynamicContext {
        let mut dynamic = compiled.context();
        if let Some(item) = &context.item {
            dynamic = dynamic.with_focus(Focus::new(item.clone(), context.position, context.size));
        }
        dynamic = dynamic.with_fn_context(self.runtime.fn_context.clone());
        if let Some(resolver) = &self.runtime.xpath_resolver {
            dynamic = dynamic.with_document_resolver(Arc::clone(resolver));
        }
        for (name, value) in self.runtime.globals.borrow().iter() {
            dynamic = dynamic.with_variable_name(name.clone(), value.clone());
        }
        for (name, value) in context.bindings.visible().into_iter().rev() {
            dynamic = dynamic.with_variable_name(name.clone(), value.clone());
        }
        dynamic
    }

    /// Evaluates an expression, keeping function items.
    ///
    /// # Errors
    ///
    /// Any dynamic error the expression raises.
    pub(crate) fn evaluate(
        &self,
        compiled: &CompiledXPath,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        let dynamic = self.dynamic_context(compiled, context);
        self.runtime.current.borrow_mut().push(context.item.clone());
        let result = compiled.evaluate_value_in(&dynamic);
        self.runtime.current.borrow_mut().pop();
        Ok(result?)
    }

    /// Evaluates an expression to its string value, following the version's rules.
    ///
    /// # Errors
    ///
    /// Any dynamic error the expression raises.
    pub(crate) fn evaluate_string(
        &self,
        compiled: &CompiledXPath,
        context: &Context,
        separator: &str,
    ) -> XsltResult<String> {
        let value = self.evaluate(compiled, context)?;
        if self.ir().version == crate::compile::XsltVersion::V10 {
            return Ok(match value.first() {
                Some(item) => item.string_value()?,
                None => String::new(),
            });
        }
        let mut parts = Vec::with_capacity(value.len());
        for item in value.iter() {
            // XSLT 3.0 §5.8.2: constructing simple content discards zero-length text nodes
            // before the remaining items are atomized and joined, so such a node contributes
            // neither a string nor a separator.
            if let Some(node) = item.as_node()
                && node.node_kind() == NodeKind::Text
                && node.string_value().is_empty()
            {
                continue;
            }
            parts.push(item.string_value()?);
        }
        Ok(parts.join(separator))
    }

    /// Evaluates an expression to its effective boolean value.
    ///
    /// # Errors
    ///
    /// Any dynamic error the expression raises, plus `FORG0006`.
    pub(crate) fn evaluate_boolean(
        &self,
        compiled: &CompiledXPath,
        context: &Context,
    ) -> XsltResult<bool> {
        Ok(self
            .evaluate(compiled, context)?
            .effective_boolean_value()?)
    }

    /// Evaluates an attribute value template.
    ///
    /// # Errors
    ///
    /// Any dynamic error an embedded expression raises.
    pub(crate) fn evaluate_avt(
        &self,
        template: &crate::compile::Avt,
        context: &Context,
    ) -> XsltResult<String> {
        if let Some(constant) = template.constant() {
            return Ok(constant.to_owned());
        }
        let mut out = String::new();
        for part in template.parts() {
            match part {
                crate::compile::AvtPart::Literal(text) => out.push_str(text),
                crate::compile::AvtPart::Expression(compiled) => {
                    out.push_str(&self.evaluate_string(compiled, context, " ")?);
                }
            }
        }
        Ok(out)
    }

    /// Runs a sequence constructor into a fresh tree.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_tree(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
    ) -> XsltResult<ResultTree> {
        let mut emitter = Emitter::tree();
        self.runtime
            .temporary_output
            .set(self.runtime.temporary_output.get() + 1);
        let outcome = self.run_sequence(instructions, context, &mut emitter);
        self.runtime
            .temporary_output
            .set(self.runtime.temporary_output.get().saturating_sub(1));
        outcome?;
        Ok(emitter.finish()?.0)
    }

    /// Runs a sequence constructor into a fresh tree in *final* output state, which is what
    /// the body of an `xsl:result-document` with an `href` is in.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_final_tree(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
    ) -> XsltResult<ResultTree> {
        let saved = self.runtime.temporary_output.replace(0);
        let mut emitter = Emitter::final_result();
        let outcome = self.run_sequence(instructions, context, &mut emitter);
        self.runtime.temporary_output.set(saved);
        outcome?;
        Ok(emitter.finish()?.0)
    }

    /// Runs a sequence constructor into a fresh sequence.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_sequence(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
    ) -> XsltResult<(ResultTree, Sequence)> {
        let mut emitter = Emitter::sequence();
        self.runtime
            .temporary_output
            .set(self.runtime.temporary_output.get() + 1);
        let outcome = self.run_sequence(instructions, context, &mut emitter);
        self.runtime
            .temporary_output
            .set(self.runtime.temporary_output.get().saturating_sub(1));
        outcome?;
        let (tree, items) = emitter.finish()?;
        Ok((tree, Sequence::from_items(items)))
    }

    /// Runs a sequence constructor and reduces its result to a string the way XSLT 3.0
    /// §5.7.2 *Constructing simple content* prescribes.
    ///
    /// The steps the specification lists are, in order: discard zero-length text nodes,
    /// merge adjacent text nodes, atomize what is left, cast each value to a string, and
    /// concatenate the strings with `separator` between adjacent ones. Taking the string
    /// value of a temporary tree — which is what a naive implementation does — skips the
    /// separator entirely and merges *every* item rather than only adjacent text nodes.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise, plus any error atomization raises.
    pub(crate) fn run_to_simple_content(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        separator: &str,
    ) -> XsltResult<String> {
        let (_tree, sequence) = self.run_to_sequence(instructions, context)?;
        let mut parts: Vec<String> = Vec::with_capacity(sequence.len());
        let mut previous_was_text = false;
        for item in sequence.iter() {
            let text_value = item
                .as_node()
                .and_then(|node| (node.node_kind() == NodeKind::Text).then(|| node.string_value()));
            match text_value {
                Some(text) => {
                    if text.is_empty() {
                        continue;
                    }
                    match parts.last_mut() {
                        Some(last) if previous_was_text => last.push_str(&text),
                        _ => parts.push(text),
                    }
                    previous_was_text = true;
                }
                None => {
                    parts.push(item.string_value()?);
                    previous_was_text = false;
                }
            }
        }
        Ok(parts.join(separator))
    }

    /// Guards against unbounded template recursion.
    ///
    /// # Errors
    ///
    /// `XTDE0640` when the nesting limit is reached.
    pub(crate) fn enter(&self) -> XsltResult<()> {
        let mut depth = self.runtime.recursion.borrow_mut();
        *depth += 1;
        if *depth > self.runtime.recursion_limit {
            return Err(XsltError::dynamic(
                "XTDE0640",
                "template instantiation nested too deeply; the stylesheet is probably recursive",
            ));
        }
        Ok(())
    }

    /// Charges one instruction against the step budget.
    ///
    /// # Errors
    ///
    /// `OXIXML0001` when the budget a caller set is exhausted. The code is not one the
    /// specification defines: a step limit is an implementation-defined resource limit, which
    /// [XSLT 3.0 §2.9](https://www.w3.org/TR/xslt-30/#conformance) explicitly permits.
    pub(crate) fn charge(&self) -> XsltResult<()> {
        let Some(limit) = self.runtime.step_limit else {
            return Ok(());
        };
        let steps = self.runtime.steps.get() + 1;
        self.runtime.steps.set(steps);
        if steps > limit {
            return Err(XsltError::dynamic(
                "OXIXML0001",
                format!("the transformation exceeded its budget of {limit} instructions"),
            ));
        }
        Ok(())
    }

    /// Leaves a template instantiation.
    pub(crate) fn leave(&self) {
        let mut depth = self.runtime.recursion.borrow_mut();
        *depth = depth.saturating_sub(1);
    }

    /// Evaluates every global variable, deferring the ones whose dependencies are not ready.
    ///
    /// # Errors
    ///
    /// `XTDE0640` when the declarations are circular, plus any dynamic error they raise.
    pub(crate) fn evaluate_globals(
        &mut self,
        supplied: &[(ExpandedName, XpathValue)],
        initial: Option<Item>,
    ) -> XsltResult<()> {
        for (name, value) in supplied {
            self.runtime
                .globals
                .borrow_mut()
                .push((name.clone(), value.clone()));
        }
        let mut pending: Vec<usize> = (0..self.runtime.ir.globals.len()).collect();
        let context = Context::new(initial);
        while !pending.is_empty() {
            let mut deferred = Vec::new();
            let mut progressed = false;
            let mut last_error = None;
            let mut unresolved_reference = false;
            let pending_names: Vec<ExpandedName> = pending
                .iter()
                .filter_map(|index| self.runtime.ir.globals.get(*index))
                .filter(|global| !global.is_static)
                .map(|global| global.name.clone())
                .collect();
            for index in pending {
                let ir = Arc::clone(&self.runtime.ir);
                let Some(global) = ir.globals.get(index) else {
                    continue;
                };
                let already_supplied = self
                    .runtime
                    .globals
                    .borrow()
                    .iter()
                    .any(|(name, _)| *name == global.name);
                if already_supplied && global.is_parameter {
                    progressed = true;
                    continue;
                }
                if global.is_parameter && global.required && !already_supplied {
                    return Err(XsltError::dynamic(
                        "XTDE0050",
                        format!(
                            "the stylesheet parameter `{}` is required but was not supplied",
                            global.name
                        ),
                    ));
                }
                // A stylesheet parameter that is only *implicitly* mandatory (XSLT 3.0 §9.3: no
                // explicit default, and an `as` that does not admit the empty sequence) is
                // reported under `XTDE0700`, the missing-value code the suite's error-0610d
                // asks for, rather than as a failed conversion of a default that the spec says
                // does not exist. `XTDE0050` stays for `required="yes"`, which is the only
                // shape any other case in the suite exercises.
                if global.is_implicitly_mandatory() && !already_supplied {
                    return Err(XsltError::dynamic(
                        "XTDE0700",
                        format!(
                            "no value was supplied for the stylesheet parameter `{}`, whose \
                             declared type does not admit the empty sequence",
                            global.name
                        ),
                    ));
                }
                match self.global_value(global, &context) {
                    Ok(value) => {
                        let mut globals = self.runtime.globals.borrow_mut();
                        globals.retain(|(name, _)| *name != global.name);
                        globals.push((global.name.clone(), value));
                        progressed = true;
                    }
                    Err(error) => {
                        // A declaration that refers to its own name never reaches here:
                        // `Compiler::check_global_self_reference` has already rejected it as
                        // the static error `XPST0008` (XSLT 3.0 §9.9). What is left is a
                        // genuine dependency on another declaration.
                        //
                        // A reference to a global that is still waiting its turn is what a
                        // cycle looks like from inside the fixpoint loop; a reference to a
                        // name the stylesheet never declares stays `XPST0008`.
                        unresolved_reference |= error.is("XPST0008")
                            && pending_names.iter().any(|name: &ExpandedName| {
                                error.message().contains(&format!("${name}"))
                            });
                        last_error = Some(error);
                        deferred.push(index);
                    }
                }
            }
            if deferred.is_empty() {
                break;
            }
            if !progressed {
                if unresolved_reference {
                    return Err(XsltError::dynamic(
                        "XTDE0640",
                        "the global variable declarations are circular",
                    ));
                }
                return Err(last_error.unwrap_or_else(|| {
                    XsltError::dynamic("XTDE0640", "the global variable declarations are circular")
                }));
            }
            pending = deferred;
        }
        Ok(())
    }

    fn global_value(
        &mut self,
        global: &crate::compile::GlobalVariable,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        let value = self.global_raw_value(global, context)?;
        match &global.as_type {
            // XSLT 3.0 §9.1: a global variable's value is `XTTE0570`; the default value of a
            // stylesheet parameter that does not match is `XTTE0600`.
            Some(required) if global.is_parameter => required.convert(
                value,
                "XTTE0600",
                &format!("the default value of the parameter `{}`", global.name),
            ),
            Some(required) => required.convert(
                value,
                "XTTE0570",
                &format!("the value of the variable `{}`", global.name),
            ),
            None => Ok(value),
        }
    }

    fn global_raw_value(
        &mut self,
        global: &crate::compile::GlobalVariable,
        context: &Context,
    ) -> XsltResult<XpathValue> {
        match &global.select {
            Some(select) => self.evaluate(select, context),
            None if global.content.is_empty() && global.is_parameter => {
                Ok(XpathValue::from(Sequence::empty()))
            }
            None if global.as_type.is_some() => {
                let (_, sequence) = self.run_to_sequence(&global.content, context)?;
                Ok(XpathValue::from(sequence))
            }
            None => {
                let tree = self.run_to_tree(&global.content, context)?;
                Ok(XpathValue::from(Sequence::from(tree.root())))
            }
        }
    }

    /// The messages `xsl:message` produced.
    pub(crate) fn messages(&self) -> Vec<String> {
        self.runtime.messages.borrow().clone()
    }

    /// The secondary result documents, as `(href, serialized text)` pairs.
    pub(crate) fn result_documents(&self) -> Vec<(String, String)> {
        self.runtime.result_documents.borrow().clone()
    }

    /// The serialization properties the principal result must use, when an
    /// `xsl:result-document` overrode them.
    pub(crate) fn principal_output(&self) -> Option<std::sync::Arc<OutputProperties>> {
        self.runtime.principal_output.borrow().clone()
    }
}

/// Whether the processor recognizes `uri` as a collation.
///
/// [XSLT 3.0 §5.4.4](https://www.w3.org/TR/xslt-30/#collations) makes an unrecognized
/// collation URI a static error wherever a collation is named, so the compiler asks the
/// function library — the one authority on which URIs resolve — before accepting one.
pub(crate) fn is_recognized_collation(uri: &str) -> bool {
    FnContext::new().with_default_collation(uri).is_ok()
}

/// Whether whitespace-only text under `parent` is stripped, per `xsl:strip-space`.
pub(crate) fn strips_whitespace(ir: &StylesheetIr, element: &NodeRef) -> bool {
    let Some(name) = element.node_name() else {
        return false;
    };
    let mut best: Option<(usize, f64, bool)> = None;
    for control in &ir.space_controls {
        let matched = match &control.test {
            crate::compile::SpaceTest::Any => true,
            crate::compile::SpaceTest::AnyLocal(namespace) => {
                name.namespace() == Some(namespace.as_str())
            }
            crate::compile::SpaceTest::AnyNamespace(local) => name.local_name() == local,
            crate::compile::SpaceTest::Name(wanted) => *wanted == name,
        };
        if !matched {
            continue;
        }
        let candidate = (control.import_precedence, control.priority, control.strip);
        best = match best {
            Some(current) if (current.0, current.1) >= (candidate.0, candidate.1) => Some(current),
            _ => Some(candidate),
        };
    }
    best.is_some_and(|(_, _, strip)| strip)
}

/// Applies the whitespace-stripping rules to a source tree, producing a stripped copy.
///
/// [XSLT 3.0 §4.4](https://www.w3.org/TR/xslt-30/#strip) removes a whitespace-only text node
/// unless its parent preserves space, `xml:space="preserve"` is in force, or the node is the
/// only text in an element that `xsl:preserve-space` names.
///
/// # Errors
///
/// `XTDE0001` when the copy cannot be built.
pub(crate) fn strip_whitespace(ir: &StylesheetIr, root: &NodeRef) -> XsltResult<ResultTree> {
    let mut builder = crate::tree::ResultBuilder::new();
    builder.set_document_uri(root.document_uri());
    copy_stripped(ir, root, &mut builder, false)?;
    Ok(builder.build()?.0)
}

fn copy_stripped(
    ir: &StylesheetIr,
    node: &NodeRef,
    builder: &mut crate::tree::ResultBuilder,
    preserve: bool,
) -> XsltResult<()> {
    match node.node_kind() {
        NodeKind::Document => {
            for child in node.children() {
                copy_stripped(ir, &child, builder, preserve)?;
            }
        }
        NodeKind::Element => {
            let name = node
                .node_name()
                .unwrap_or_else(|| ExpandedName::new(None::<&str>, "element"));
            let prefix = node.namespaces().into_iter().find_map(|binding| {
                (Some(binding.string_value().as_str()) == name.namespace())
                    .then(|| binding.node_name().map(|n| n.local_name().to_owned()))
                    .flatten()
            });
            builder.start_element(name, prefix);
            for binding in node.namespaces() {
                let prefix = binding.node_name().map(|n| n.local_name().to_owned());
                if prefix.as_deref() == Some("xml") {
                    continue;
                }
                builder.namespace(prefix, &binding.string_value())?;
            }
            let mut preserve_here = preserve;
            for attribute in node.attributes() {
                let attribute_name = attribute
                    .node_name()
                    .unwrap_or_else(|| ExpandedName::new(None::<&str>, "attribute"));
                if attribute_name.namespace() == Some(oxixml_qname::XML_NAMESPACE)
                    && attribute_name.local_name() == "space"
                {
                    preserve_here = attribute.string_value() == "preserve";
                }
                builder.attribute(attribute_name, None, attribute.string_value())?;
            }
            let strip = !preserve_here && strips_whitespace(ir, node);
            for child in node.children() {
                if strip
                    && child.node_kind() == NodeKind::Text
                    && child.string_value().trim().is_empty()
                {
                    continue;
                }
                copy_stripped(ir, &child, builder, preserve_here)?;
            }
            builder.end_element()?;
        }
        NodeKind::Text => builder.text(&node.string_value(), false),
        NodeKind::Comment => builder.comment(&node.string_value()),
        NodeKind::ProcessingInstruction => {
            let target = node
                .node_name()
                .map(|name| name.local_name().to_owned())
                .unwrap_or_default();
            builder.processing_instruction(&target, &node.string_value())?;
        }
        NodeKind::Attribute | NodeKind::Namespace => {}
    }
    Ok(())
}

/// Serializes a result tree.
#[must_use]
pub(crate) fn serialize(tree: &ResultTree, properties: &OutputProperties) -> String {
    crate::serialize::serialize(tree, properties)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::AtomicValue;

    #[test]
    fn bindings_shadow_and_enumerate() {
        let name = ExpandedName::new(None::<&str>, "x");
        let other = ExpandedName::new(None::<&str>, "y");
        let bindings = Bindings::default()
            .bind(name.clone(), XpathValue::from(AtomicValue::integer(1_i64)))
            .bind(other.clone(), XpathValue::from(AtomicValue::integer(2_i64)))
            .bind(name.clone(), XpathValue::from(AtomicValue::integer(3_i64)));
        assert_eq!(
            bindings
                .get(&name)
                .and_then(|value| value.first())
                .and_then(oxixml_xpath::XpathItem::as_atomic)
                .map(oxixml_infoset::AtomicValue::string_value),
            Some("3".to_owned())
        );
        assert_eq!(bindings.visible().len(), 2);
        assert!(Bindings::default().visible().is_empty());
        assert!(
            bindings
                .get(&ExpandedName::new(None::<&str>, "z"))
                .is_none()
        );
    }
}
