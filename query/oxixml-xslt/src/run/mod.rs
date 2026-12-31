//! The transformation engine: the run-time half of the crate.

mod analyze;
mod context_item;
#[cfg(test)]
mod cost_tests;
mod emit;
mod exec;
pub(crate) mod functions;
mod globals;
mod group;
mod keys;
mod maps;
mod messages;
mod number;
mod populated;
mod simple;
mod sort;
mod strip;
mod transform;

pub(crate) use context_item::apply_global_context_item;
pub(crate) use emit::Emitter;
pub(crate) use strip::{strip_whitespace, strips_whitespace};

use crate::compile::{Instruction, ModeKey, StylesheetIr};
use crate::error::{XsltError, XsltResult};
use crate::origin::Origins;
use crate::output::{OutputDefinition, OutputProperties};
use crate::resolve::{DocumentStripper, Resolver, XPathResolver};
use crate::run::exec::Flow;
use crate::tree::ResultTree;
use globals::Globals;
pub(crate) use globals::global_failure;
use messages::Messages;
use oxixml_fn::FnContext;
use oxixml_infoset::memory::{Held, List, TextBuffer};
use oxixml_infoset::{AtomicValue, ExpandedName, ExternalEntity, Item, NodeRef, Sequence, XdmNode};
use oxixml_xpath::{
    CompiledXPath, DocumentResolver, DynamicContext, Focus, ResourceError, TextRetrievalError,
    XpathValue,
};
use oxixml_xsd::TimezoneOffset;
use simple::simple_content;
pub(crate) use simple::simple_content_of;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use strip::locate_in_stripped;

thread_local! {
    /// What is being evaluated on this thread, innermost last: a transformation in progress, or
    /// a *static expression* the compiler is evaluating — an `[xsl:]use-when` attribute, the
    /// `select` of a static variable or parameter, an expression in a shadow attribute.
    ///
    /// The function library is a set of plain closures with no place to hang a transformation
    /// on, so the engine publishes itself here for the duration of a run, and the compiler
    /// publishes the static context of a static expression for the duration of its evaluation.
    /// One stack holds both because the two nest: `fn:transform` compiles a stylesheet while a
    /// transformation is running, and a static expression of that stylesheet is evaluated
    /// against its own static context — its namespaces, its function library, the version of
    /// XSLT the processor implements — exactly as it would be had the compilation been started
    /// on its own ([XSLT 3.0 §9.7](https://www.w3.org/TR/xslt-30/#static-expression)), not
    /// against the transformation that happens to be running around it. A static-expression
    /// frame therefore hides every frame below it, and a transformation that the expression
    /// itself starts is pushed above it in turn.
    static ACTIVE: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
}

/// One entry of [`ACTIVE`].
enum Frame {
    /// A transformation in progress, whose XSLT-specific functions — `current()`, `key()`,
    /// `current-group()` — are in scope.
    Runtime(Rc<Runtime>),
    /// A static expression being evaluated, with the static context it was compiled against.
    StaticExpression(Arc<oxixml_xpath::StaticContext>),
}

/// The transformation currently running on this thread — `None` outside a transformation, and
/// while a static expression is evaluated, even one of a stylesheet that `fn:transform` is
/// compiling in the middle of a transformation.
pub(crate) fn current_runtime() -> Option<Rc<Runtime>> {
    ACTIVE.with(|stack| match stack.borrow().last() {
        Some(Frame::Runtime(runtime)) => Some(Rc::clone(runtime)),
        Some(Frame::StaticExpression(_)) | None => None,
    })
}

/// What records the origins of result nodes, when the running transformation keeps them.
pub(crate) fn current_origins() -> Option<Rc<Origins>> {
    ACTIVE.with(|stack| match stack.borrow().last() {
        Some(Frame::Runtime(runtime)) => runtime.origins.get().map(Rc::clone),
        Some(Frame::StaticExpression(_)) | None => None,
    })
}

/// The static context of the expression the function now running was called from: the one the
/// running transformation published for the expression it is evaluating, or that of the static
/// expression the compiler is evaluating — whichever is innermost. A function item keeps the one
/// of the expression it was made in, which the evaluator knows.
pub(crate) fn calling_static_context() -> Option<Arc<oxixml_xpath::StaticContext>> {
    if let Some(context) = oxixml_xpath::calling_static_context() {
        return Some(context);
    }
    ACTIVE.with(|stack| match stack.borrow().last() {
        Some(Frame::Runtime(runtime)) => runtime.calling_static_context(),
        Some(Frame::StaticExpression(context)) => Some(Arc::clone(context)),
        None => None,
    })
}

/// The transformation, among those in progress on this thread, that `globals` belong to.
fn runtime_of(globals: &Globals) -> Option<Rc<Runtime>> {
    ACTIVE.with(|stack| {
        stack.borrow().iter().rev().find_map(|frame| match frame {
            Frame::Runtime(runtime)
                if std::ptr::eq(Arc::as_ptr(&runtime.globals.borrow()), globals) =>
            {
                Some(Rc::clone(runtime))
            }
            _ => None,
        })
    })
}

/// Fails when the caller has cancelled the transformation or its deadline has passed.
///
/// # Errors
///
/// `OXIXML0004` or `XPDY0130`.
pub(crate) fn check_time() -> XsltResult<()> {
    oxixml_fn::function::CallLimits::check_deadline().map_err(|error| {
        match oxixml_fn::function::CallLimits::is_cancelled() {
            true => cancelled(),
            false => error.into(),
        }
    })
}

/// The error of a transformation that its caller has cancelled.
pub(crate) fn cancelled() -> XsltError {
    XsltError::dynamic(
        crate::error::CANCELLED,
        "the transformation was cancelled by its caller",
    )
}

/// Runs `body` with `runtime` published as the active transformation.
pub(crate) fn with_runtime<R>(runtime: Rc<Runtime>, body: impl FnOnce() -> R) -> R {
    ACTIVE.with(|stack| stack.borrow_mut().push(Frame::Runtime(runtime)));
    // A guard, because a function or a message sink of the host may panic, and the host may catch
    // that: the next transformation on this thread must not find this one running.
    let _published = Published;
    body()
}

/// Publishes `context` as the static context of the static expression about to be evaluated,
/// until the returned guard is dropped.
///
/// While the guard lives, the expression's calls see that static context and no transformation
/// ([`ACTIVE`]): the availability functions expand a name against its namespaces, and
/// `system-property` reports the properties of the processor rather than those of a
/// transformation that may be running around the compilation.
pub(crate) fn enter_static_expression(context: Arc<oxixml_xpath::StaticContext>) -> Published {
    ACTIVE.with(|stack| stack.borrow_mut().push(Frame::StaticExpression(context)));
    Published
}

/// The guard of the innermost entry of [`ACTIVE`], which is withdrawn when the guard is dropped.
pub(crate) struct Published;

impl Drop for Published {
    fn drop(&mut self) {
        ACTIVE.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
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

/// Frees a chain with a loop: a template body binds one variable after another without limit, and
/// the drop glue would recurse once for each.
impl Drop for Binding {
    fn drop(&mut self) {
        let mut parent = self.parent.take();
        while let Some(mut binding) = parent.and_then(Rc::into_inner) {
            parent = binding.parent.take();
        }
    }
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

    /// The chain with `name` bound to `value` *instead of* what it is bound to.
    ///
    /// For a chain that is handed on from call to call: a million last calls that each pass the
    /// same tunnel parameter would otherwise keep a million values.
    pub(crate) fn rebind(&self, name: ExpandedName, value: XpathValue) -> Self {
        if self.get(&name).is_none() {
            return self.bind(name, value);
        }
        self.visible()
            .into_iter()
            .rev()
            .filter(|(bound, _)| **bound != name)
            .fold(Self::default(), |chain, (bound, value)| {
                chain.bind(bound.clone(), value.clone())
            })
            .bind(name, value)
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
        let mut seen: HashSet<&ExpandedName> = HashSet::new();
        let mut current = self.0.as_deref();
        while let Some(binding) = current {
            if seen.insert(&binding.name) {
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
    /// [XSLT 3.0 §6.8](https://www.w3.org/TR/xslt-30/#apply-imports): "The current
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
/// The memoization key for one `cache="yes"` `xsl:function` call: the whole argument list, each
/// argument the sequence of atomic values it holds. A call with a node, map, array or function
/// argument is never cached, so this always describes the call completely.
pub(crate) type FunctionCacheKey = Vec<Vec<AtomicValue>>;

/// The absolute URIs a transformation has read a document from.
///
/// [XSLT 3.0 §25.2](https://www.w3.org/TR/xslt-30/#result-document-restrictions) forbids writing a
/// final result tree to a URI the same transformation also reads (`XTDE1500`), so every resolution
/// `fn:doc` and `fn:document` perform is recorded here. A [`oxixml_xpath::DocumentResolver`]
/// has to be `Send + Sync`, hence the mutex rather than a `RefCell`.
#[derive(Debug, Default)]
pub(crate) struct DocumentLog(std::sync::Mutex<Vec<String>>);

impl DocumentLog {
    /// Records that `uri` was read.
    fn record(&self, uri: &str) {
        if let Ok(mut read) = self.0.lock()
            && !read.iter().any(|seen| seen == uri)
        {
            read.push(uri.to_owned());
        }
    }

    /// Whether `uri` has been read. A poisoned lock reports "not read", which loses an error
    /// report rather than inventing one.
    pub(crate) fn was_read(&self, uri: &str) -> bool {
        self.0
            .lock()
            .is_ok_and(|read| read.iter().any(|seen| seen == uri))
    }
}

/// A [`oxixml_xpath::DocumentResolver`] that notes every URI it is asked for in a
/// [`DocumentLog`] before delegating.
#[derive(Debug)]
struct RecordingResolver {
    inner: Arc<dyn DocumentResolver>,
    resolver: Arc<dyn Resolver>,
    base: Option<String>,
    log: Arc<DocumentLog>,
}

impl DocumentResolver for RecordingResolver {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.log
            .record(&self.resolver.resolve_uri(uri, self.base.as_deref()));
        self.inner.document(uri)
    }

    fn document_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        self.log
            .record(&self.resolver.resolve_uri(uri, self.base.as_deref()));
        self.inner.document_result(uri)
    }

    fn collection(&self, uri: Option<&str>) -> Option<Vec<NodeRef>> {
        self.inner.collection(uri)
    }

    fn collection_items(&self, uri: Option<&str>) -> Option<Vec<Item>> {
        self.inner.collection_items(uri)
    }

    fn unparsed_text(&self, uri: &str, encoding: Option<&str>) -> Option<String> {
        self.log
            .record(&self.resolver.resolve_uri(uri, self.base.as_deref()));
        self.inner.unparsed_text(uri, encoding)
    }

    fn unparsed_text_result(
        &self,
        uri: &str,
        encoding: Option<&str>,
    ) -> Result<String, TextRetrievalError> {
        self.log
            .record(&self.resolver.resolve_uri(uri, self.base.as_deref()));
        self.inner.unparsed_text_result(uri, encoding)
    }

    fn external_entity(
        &self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ResourceError> {
        self.inner.external_entity(entity)
    }
}

pub(crate) struct Runtime {
    pub(crate) ir: Arc<StylesheetIr>,
    pub(crate) resolver: Option<Arc<dyn Resolver>>,
    pub(crate) xpath_resolver: Option<Arc<dyn DocumentResolver>>,
    /// Applies `xsl:strip-space` to documents loaded during the run.
    pub(crate) stripper: Arc<DocumentStripper>,
    pub(crate) fn_context: FnContext,
    /// The static context [`Runtime::globals_context`] is built on, which carries the whole
    /// function library — the stylesheet's functions and the host's included — and is built once
    /// per transformation. Every expression, and every pattern that holds one, puts its own
    /// static context over it before it is evaluated; a pattern that holds none is matched under
    /// this one.
    pub(crate) pattern_static: Arc<oxixml_xpath::StaticContext>,
    pub(crate) base_uri: Option<String>,
    /// The base output URI the invocation declared — see
    /// [`crate::Parameters::with_base_output_uri`].
    base_output_uri: RefCell<Option<String>>,
    /// The root of the tree the *global context item* belongs to, recorded when the global
    /// variables were evaluated. A node the invocation supplies as its initial match selection
    /// is space-stripped before the rules are applied to it, and this is what tells a node that
    /// still needs stripping from one that has already been through it.
    pub(crate) global_root: RefCell<Option<NodeRef>>,
    /// The stripped counterpart of every tree an initial match selection reached into, so that
    /// a selection of many nodes from one document strips that document once.
    pub(crate) stripped_selections: RefCell<Vec<(NodeRef, NodeRef)>>,
    /// The global variables and parameters, each evaluated when it is first referred to.
    globals: RefCell<Arc<Globals>>,
    /// The globals being evaluated, one within the other: a reference to one of them is circular.
    pub(crate) globals_in_progress: RefCell<HashSet<ExpandedName>>,
    /// The global context item, which every global is evaluated with.
    pub(crate) global_item: RefCell<Option<Item>>,
    /// The error the last reference to a global raised, until something has caught it. A pattern
    /// tells by it that an error is that of a global rather than of the item it is matched with.
    pub(crate) global_failure: RefCell<Option<XsltError>>,
    /// Whether the globals that one of them refers to are being evaluated ahead of it, in the
    /// order of their references.
    pub(crate) settling_in_order: std::cell::Cell<bool>,
    /// How many times something came to a circle of globals or to the end of what recursion may
    /// take, whether or not the error was caught.
    pub(crate) dead_ends: std::cell::Cell<usize>,
    /// The dynamic context every expression and every pattern starts from, which resolves
    /// variables in [`Runtime::globals`]. Each site puts its own static context and XPath version
    /// over it, both of which are properties of the expression.
    globals_context: RefCell<Option<DynamicContext>>,
    /// The dynamic context the patterns written under one static context are matched in, keyed by
    /// the address of that static context — which the entry holds, so the address cannot be
    /// reused while the entry exists. See [`Runtime::pattern_base_context`].
    pub(crate) pattern_contexts: RefCell<HashMap<usize, DynamicContext>>,
    /// What the patterns matched as expressions select from each tree — see `pattern::selections`.
    pub(crate) pattern_selections: RefCell<crate::pattern::Selections>,
    /// How far the counts have come that the predicates of pattern steps ask for, by step and
    /// context node.
    pub(crate) pattern_positions: RefCell<crate::pattern::Positions>,
    pub(crate) current: RefCell<Vec<Option<Item>>>,
    /// The static context of every expression being evaluated, innermost last.
    ///
    /// `fn:function-available`, `fn:element-available` and `fn:type-available` expand the
    /// lexical name they are handed "using the namespace declarations in scope for the
    /// expression" ([XSLT 3.0 §24.1.1](https://www.w3.org/TR/xslt-30/#func-function-available)),
    /// which is a property of the call site rather than of the transformation — two expressions
    /// in one stylesheet may bind the same prefix differently. A registered function is handed
    /// nothing but its arguments, so the evaluator publishes the static context here for the
    /// duration of the call: [`Transformer::evaluate`] for an ordinary expression, and
    /// [`PublishedStaticContext`] for the predicates of a pattern.
    pub(crate) static_contexts: RefCell<Vec<Arc<oxixml_xpath::StaticContext>>>,
    /// The `(current group, current grouping key)` of every `xsl:for-each-group` in force,
    /// innermost last. The key is absent when the grouping was positional.
    pub(crate) groups: RefCell<Vec<(List<Item>, Option<Sequence>)>>,
    pub(crate) regex_groups: RefCell<Vec<Vec<String>>>,
    pub(crate) keys: RefCell<HashMap<(ExpandedName, u64), Rc<KeyIndex>>>,
    /// The key indexes currently being built, so that a key whose pattern or `use` expression
    /// calls the key itself is reported rather than recursing without end.
    pub(crate) keys_in_progress: RefCell<Vec<(ExpandedName, u64)>>,
    /// Memoized results of `xsl:function`s declared `cache="yes"`, one map per `(name, arity)`.
    ///
    /// The table lives for a single transformation and is discarded with the [`Runtime`], which
    /// is what makes the memoization sound: everything a stylesheet function may read beyond its
    /// arguments — `current-dateTime()`, a global variable, `doc()`, node identity — is stable
    /// for the duration of one transformation, so a value cached under an argument list stays the
    /// value the body would recompute for it. Only calls whose every argument is a sequence of
    /// atomic values are cached, so a [`FunctionCacheKey`] captures the call completely.
    pub(crate) function_cache:
        RefCell<HashMap<(ExpandedName, usize), HashMap<FunctionCacheKey, Sequence>>>,
    pub(crate) messages: Messages,
    /// What the function results that are kept take beside the values, and the secondary
    /// results.
    pub(crate) held: RefCell<Held>,
    /// Set when the transformation keeps the origins of the nodes it makes.
    pub(crate) origins: std::cell::OnceCell<Rc<Origins>>,
    /// The error a stylesheet function, or a key, last raised into the expression calling it.
    ///
    /// The function library knows an error by its name and description alone; this keeps the
    /// rest — where it is written, the value it carries — for [`Transformer::evaluate`], which
    /// takes it up again when the expression fails with that same error.
    pub(crate) escaped: RefCell<Option<XsltError>>,
    pub(crate) result_documents: RefCell<Vec<(String, String)>>,
    /// The serialization properties that each of them was written with.
    pub(crate) secondary_properties: RefCell<Vec<OutputProperties>>,
    /// The tree of each of these, where the instruction built one, if they are kept.
    pub(crate) secondary_trees: RefCell<Vec<Option<ResultTree>>>,
    /// Whether they are, see
    /// [`Parameters::with_secondary_trees`](crate::Parameters::with_secondary_trees).
    pub(crate) keeps_secondary_trees: std::cell::Cell<bool>,
    /// The output definition an `xsl:result-document` without an `href` imposed on the
    /// principal result, which [XSLT 3.0
    /// §25.1](https://www.w3.org/TR/xslt-30/#creating-result-trees) says apply to that destination.
    pub(crate) principal_output: RefCell<Option<std::sync::Arc<OutputDefinition>>>,
    /// The final result tree an `xsl:result-document` without an `href` built for the principal
    /// result destination, which [XSLT 3.0
    /// §25.1](https://www.w3.org/TR/xslt-30/#creating-result-trees) makes a result tree of its own
    /// rather than content of the tree in force around it.
    pub(crate) principal_result: RefCell<Option<ResultTree>>,
    /// Whether an `xsl:result-document` has already claimed the principal result destination,
    /// so that a second one is the `XTDE1490` two-trees-one-URI error.
    pub(crate) principal_claimed: std::cell::Cell<bool>,
    /// The absolute URI of every document this transformation has *read*, against which a
    /// destination it later writes is checked for `XTDE1500`.
    pub(crate) documents_read: Arc<DocumentLog>,
    /// The resolved `href` of every `xsl:result-document` instruction currently being
    /// evaluated, innermost last — what `fn:current-output-uri()` reports while it is not in
    /// *temporary output state*. [XSLT 3.0
    /// §25.3.1](https://www.w3.org/TR/xslt-30/#func-current-output-uri). `None` stands for the
    /// principal result destination, whose URI this processor does not publish.
    pub(crate) open_result_document_uris: RefCell<Vec<Option<String>>>,
    pub(crate) recursion: RefCell<usize>,
    /// How deeply the engine is inside *temporary output state* — the content of a variable,
    /// a function, an attribute or a message — where `xsl:result-document` is `XTDE1480`.
    pub(crate) temporary_output: std::cell::Cell<usize>,
    /// How deeply the engine is inside a construct that *clears the current output URI* without
    /// changing the output state.
    ///
    /// [XSLT 3.0 §25.3](https://www.w3.org/TR/xslt-30/#current-output-uri) clears the current
    /// output URI "while evaluating stylesheet functions, dynamic function calls, evaluation of
    /// global variables, stylesheet parameters, and patterns". The first three of those are
    /// already temporary output state, which is not; a pattern is evaluated in whatever state
    /// the instruction that matches it was running in, and `disable-output-escaping` and
    /// `XTDE1480` are decided by that state rather than by this. Keeping the two counts apart is
    /// what keeps each rule readable at its own site.
    pub(crate) output_uri_cleared: std::cell::Cell<usize>,
    /// How many calls of function items were running when the transformation started.
    dynamic_calls_around: usize,
    /// Instructions executed so far, against [`Runtime::step_limit`].
    ///
    /// A transformation that `fn:transform` starts counts on where the one around it is.
    pub(crate) steps: Rc<std::cell::Cell<u64>>,
    /// The budget a caller set, or `None` for an unlimited transformation.
    pub(crate) step_limit: Option<u64>,
    /// The template-instantiation depth at which the engine stops, from
    /// [`Parameters::with_recursion_limit`](crate::Parameters::with_recursion_limit) or
    /// [`MAX_RECURSION`].
    pub(crate) recursion_limit: usize,
    /// The same, where the host has set it: it holds for a transformation within this one too.
    declared_recursion_limit: Option<usize>,
    /// How many templates one after the other may end in a call of the next, see
    /// [`MAX_TAIL_CALLS`].
    pub(crate) tail_call_limit: usize,
    /// The stack of the thread the transformation runs on, from
    /// [`Parameters::with_stack_size`](crate::Parameters::with_stack_size) or
    /// [`DEFAULT_STACK_SIZE`].
    pub(crate) stack_size: usize,
    /// A mark taken on the native stack when the transformation started, against which the
    /// stack it has consumed since is measured.
    pub(crate) stack_base: usize,
    /// How much native stack the transformation may consume before it stops.
    pub(crate) stack_budget: usize,
}

/// The stack a transformation assumes the thread it runs on has, when the caller does not say.
///
/// `std::thread::spawn` gives a new thread 2 MiB unless it is told otherwise, and that is the
/// shape a thread pool or an async executor's worker hands a library, so it is the figure the
/// engine has to stay inside by default. A caller running on a bigger stack — a process's main
/// thread, or a thread it spawned with room for deep recursion on purpose — says so with
/// [`Parameters::with_stack_size`](crate::Parameters::with_stack_size).
///
/// On `wasm32` it is 1 MiB, which is what the linker sets aside unless it is told otherwise.
pub const DEFAULT_STACK_SIZE: usize = oxixml_xpath::DEFAULT_STACK_SIZE;

/// The share of the thread's stack a transformation may consume.
///
/// Two thirds of it: the remaining third is what the caller's own frames below the engine, and
/// the work done between two depth checks, are left to live in.
const STACK_SHARE: usize = 3;

/// A mark on the native stack, taken as the address of a local.
///
/// Stacks grow downwards on every target this library builds for, but the direction does not
/// matter: what is compared is the distance between two marks.
fn stack_mark() -> usize {
    let marker = 0_u8;
    std::ptr::addr_of!(marker) as usize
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

    /// The static context of the expression currently being evaluated, which the availability
    /// functions expand a lexical name against.
    pub(crate) fn calling_static_context(&self) -> Option<Arc<oxixml_xpath::StaticContext>> {
        self.static_contexts.borrow().last().map(Arc::clone)
    }

    /// The innermost group, which `current-group()` reports.
    pub(crate) fn current_group(&self) -> Option<Vec<Item>> {
        self.groups.borrow().last().map(|(group, _)| group.to_vec())
    }

    /// The innermost grouping key, which `current-grouping-key()` reports.
    pub(crate) fn current_grouping_key(&self) -> Option<Sequence> {
        self.groups.borrow().last().and_then(|(_, key)| key.clone())
    }

    /// The innermost regular-expression capture groups, which `regex-group()` reports.
    pub(crate) fn regex_group(&self, index: usize) -> Option<String> {
        self.regex_groups
            .borrow()
            .last()
            .and_then(|groups| groups.get(index).cloned())
    }

    /// The global variables and parameters.
    pub(crate) fn globals(&self) -> Arc<Globals> {
        Arc::clone(&self.globals.borrow())
    }

    /// Installs the global variables and parameters.
    pub(crate) fn set_globals(&self, globals: Arc<Globals>) {
        *self.globals.borrow_mut() = globals;
        *self.globals_context.borrow_mut() = None;
        self.pattern_contexts.borrow_mut().clear();
    }

    /// A dynamic context that resolves the global variables, and nothing else.
    ///
    /// It is built once and handed out by value: a [`DynamicContext`] is a handful of
    /// reference-counted handles. See [`Runtime::globals_context`].
    pub(crate) fn globals_bound_context(&self) -> DynamicContext {
        self.globals_context
            .borrow_mut()
            .get_or_insert_with(|| {
                DynamicContext::new(Arc::clone(&self.pattern_static))
                    .with_variable_resolver(self.globals())
            })
            .clone()
    }

    /// The function context an expression compiled under `static_context` is evaluated with.
    ///
    /// Everything in the function context but the collation and the base URI belongs to the
    /// transformation as a whole — the decimal formats, the implicit timezone, the pinned
    /// current dateTime, the message sink — so the runtime's is the one to carry. Two properties
    /// are the exception, and both are *static*, so the one the expression compiled under is put
    /// back rather than the transformation's:
    ///
    /// * the default collation, because
    ///   [XSLT 3.0 §3.7.1](https://www.w3.org/TR/xslt-30/#default-collation-attribute) lets
    ///   `[xsl:]default-collation` on any ancestor of the expression override the
    ///   stylesheet-wide one;
    /// * the static base URI, because
    ///   [XSLT 3.0 §5.3.1](https://www.w3.org/TR/xslt-30/#static-context) makes it the base URI
    ///   of the *element containing the expression*, which `xml:base` and an included module
    ///   both move away from the principal module's URI.
    pub(crate) fn fn_context_under(
        &self,
        static_context: &oxixml_xpath::StaticContext,
    ) -> FnContext {
        let mut fn_context = self.fn_context.clone();
        let declared = static_context.default_collation();
        if declared != fn_context.default_collation().uri()
            && let Ok(updated) = fn_context.clone().with_default_collation(declared)
        {
            fn_context = updated;
        }
        if let Some(base) = static_context.base_uri() {
            fn_context = fn_context.with_static_base_uri(base);
        }
        fn_context
    }

    /// The dynamic context a pattern compiled under `static_context` is matched in, before the
    /// focus and the local variables of the instruction that matches it are added.
    ///
    /// A pattern's predicates are expressions of the element the pattern is written on, and
    /// [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) defines matching by
    /// evaluating them: so a predicate sees the static context an expression of that element
    /// sees — the namespaces a runtime cast to `xs:QName` resolves a prefix with, the default
    /// collation a comparison uses, the static base URI — and not the stylesheet's. A pattern
    /// that holds no expression evaluates nothing, holds no static context, and passes `None`:
    /// it is matched under the transformation's shared [`Runtime::pattern_static`].
    ///
    /// The context is the shared globals context ([`Runtime::globals_bound_context`]) put under
    /// the static context, with [`Runtime::fn_context_under`] as its function context and the
    /// transformation's document resolver. Building the function context copies the
    /// transformation's, which matching a template rule used to do once per rule it tried; the
    /// result is cached per static context instead, so a match now costs a lookup and a
    /// handful of reference-count increments. A pattern holds the static context the
    /// environment of its element caches, so patterns written under the same environment share
    /// one, and every pattern that holds none shares the entry for `pattern_static`: the cache
    /// holds at most one entry per pattern, and usually far fewer.
    pub(crate) fn pattern_base_context(
        &self,
        static_context: Option<&Arc<oxixml_xpath::StaticContext>>,
    ) -> DynamicContext {
        let static_context = static_context.unwrap_or(&self.pattern_static);
        let key = Arc::as_ptr(static_context) as usize;
        if let Some(context) = self.pattern_contexts.borrow().get(&key) {
            return context.clone();
        }
        let mut context = self
            .globals_bound_context()
            .with_static_context(Arc::clone(static_context))
            .with_fn_context(self.fn_context_under(static_context));
        if let Some(resolver) = &self.xpath_resolver {
            context = context.with_document_resolver(Arc::clone(resolver));
        }
        self.pattern_contexts
            .borrow_mut()
            .insert(key, context.clone());
        context
    }

    /// Declares the base output URI — see [`crate::Parameters::with_base_output_uri`].
    pub(crate) fn set_base_output_uri(&self, uri: Option<String>) {
        *self.base_output_uri.borrow_mut() = uri;
    }

    /// The base output URI, when the invocation declared one.
    pub(crate) fn base_output_uri(&self) -> Option<String> {
        self.base_output_uri.borrow().clone()
    }

    /// What `fn:current-output-uri()` reports.
    ///
    /// [XSLT 3.0 §25.3.1](https://www.w3.org/TR/xslt-30/#func-current-output-uri): the URI of the
    /// innermost `xsl:result-document` instruction currently being evaluated; the empty
    /// sequence in *temporary output state* (constructing a variable, a parameter, a
    /// stylesheet function's result, an attribute and the like — never a final result tree),
    /// and — for the principal output destination — the *base output URI* the invocation
    /// declared, which is the URI the principal result is notionally written to (§23.1). A
    /// caller that declared none leaves the principal destination with no URI to report.
    ///
    /// [§25.3](https://www.w3.org/TR/xslt-30/#current-output-uri) adds one construct that is not
    /// an output state of its own: while a **pattern** is evaluated the URI is cleared, so that
    /// a rule may be selected by whether the transformation has one — see
    /// [`Runtime::output_uri_cleared`].
    pub(crate) fn current_output_uri(&self) -> Option<String> {
        // "The current output URI is cleared … while evaluating … dynamic function calls": those
        // of this transformation, which `fn:transform` may have started within another.
        if self.temporary_output.get() > 0
            || self.output_uri_cleared.get() > 0
            || oxixml_xpath::dynamic_call_depth() > self.dynamic_calls_around
        {
            return None;
        }
        match self.open_result_document_uris.borrow().last() {
            // Inside an `xsl:result-document`, its own destination.
            Some(open) => open.clone(),
            // The principal destination, which is the base output URI when the invocation
            // declared one and nothing at all when it did not.
            None => self.base_output_uri(),
        }
    }
}

/// Enters *temporary output state* for as long as it is held.
///
/// The tree-building helpers of [`Transformer`] bracket their own bodies, so this is for the one
/// caller that fills an [`Emitter`] it made itself: the built-in `shallow-copy` rule, whose
/// "instructions" are a walk over the source rather than a sequence constructor.
pub(crate) struct TemporaryOutput(Rc<Runtime>);

impl TemporaryOutput {
    /// Enters temporary output state on `runtime`.
    pub(crate) fn enter(runtime: &Rc<Runtime>) -> Self {
        runtime
            .temporary_output
            .set(runtime.temporary_output.get() + 1);
        Self(Rc::clone(runtime))
    }
}

impl Drop for TemporaryOutput {
    fn drop(&mut self) {
        self.0
            .temporary_output
            .set(self.0.temporary_output.get().saturating_sub(1));
    }
}

/// Clears the current output URI for as long as it is held.
///
/// [XSLT 3.0 §25.3](https://www.w3.org/TR/xslt-30/#current-output-uri) clears the URI while a
/// **pattern** is evaluated, which is not a change of output state: the instruction that is
/// matching the pattern goes on writing to the destination it was writing to, so
/// `disable-output-escaping` and the `XTDE1480` prohibition on `xsl:result-document` are decided
/// as they were. `current-output-uri-008` matches on the distinction from both sides — one
/// template rule is chosen by `empty(current-output-uri())` and its twin by
/// `current-output-uri()`, and an `xsl:for-each-group` starts a group where an item equals
/// `count(current-output-uri())`.
///
/// Holding nothing when there is no transformation in progress is what lets a pattern be matched
/// from outside one, which the compiler does while it checks a `match` attribute.
pub(crate) struct ClearedOutputUri(Option<Rc<Runtime>>);

impl ClearedOutputUri {
    /// Enters a scope in which `fn:current-output-uri()` answers the empty sequence.
    pub(crate) fn enter() -> Self {
        let runtime = current_runtime();
        if let Some(runtime) = &runtime {
            runtime
                .output_uri_cleared
                .set(runtime.output_uri_cleared.get() + 1);
        }
        Self(runtime)
    }
}

impl Drop for ClearedOutputUri {
    fn drop(&mut self) {
        if let Some(runtime) = &self.0 {
            runtime
                .output_uri_cleared
                .set(runtime.output_uri_cleared.get().saturating_sub(1));
        }
    }
}

/// Publishes a static context on [`Runtime::static_contexts`] for as long as it is held.
///
/// [`Transformer::evaluate`] publishes the static context of every expression it evaluates. The
/// predicates of a pattern are evaluated by the matcher instead, against the dynamic context
/// [`Runtime::pattern_base_context`] builds, so the pattern publishes the static context of the
/// element it is written on through this guard while it is matched. A call such as
/// `function-available('p:f')` in a predicate then expands `p` with the namespace declarations in
/// scope for the pattern, as
/// [XSLT 3.0 §24.1.1](https://www.w3.org/TR/xslt-30/#func-function-available) requires of any
/// expression — not with those of whatever expression happens to be running around the match,
/// and not by its local name alone when none is.
///
/// Like [`ClearedOutputUri`], it holds nothing when there is no transformation in progress.
pub(crate) struct PublishedStaticContext(Option<Rc<Runtime>>);

impl PublishedStaticContext {
    /// Publishes `context` until the returned guard is dropped.
    pub(crate) fn enter(context: &Arc<oxixml_xpath::StaticContext>) -> Self {
        let runtime = current_runtime();
        if let Some(runtime) = &runtime {
            runtime
                .static_contexts
                .borrow_mut()
                .push(Arc::clone(context));
        }
        Self(runtime)
    }
}

impl Drop for PublishedStaticContext {
    fn drop(&mut self) {
        if let Some(runtime) = &self.0 {
            runtime.static_contexts.borrow_mut().pop();
        }
    }
}

/// The default maximum depth of template instantiation, which turns unbounded recursion into an
/// error rather than a stack overflow.
///
/// Recursion is how XSLT expresses iteration over a list, so a stylesheet that walks 500 items
/// with a non-tail-recursive named template is ordinary rather than runaway —
/// `call-template-1001` in the W3C suite does exactly that — and the figure is set well above
/// that shape. A caller that simply wants to bound the work should use
/// [`Parameters::with_step_limit`](crate::Parameters::with_step_limit) instead.
///
/// The depth a *thread* can carry is a separate question, and a smaller number. One level of a
/// template that calls itself, and has something left to do afterwards, costs about 2.5 KiB of
/// native stack in an optimized build of this workspace, 5 KiB when the call is in a variable or
/// comes from `xsl:apply-templates`, and 20 to 40 KiB in a build without optimization; so a
/// thread with Rust's default 2 MiB stack carries some hundreds of levels, and some dozens while
/// debugging. That ceiling belongs to [`Runtime::stack_budget`], which measures the stack
/// actually consumed instead of guessing a depth from it, and which a caller adjusts by declaring
/// the thread it runs on with
/// [`Parameters::with_stack_size`](crate::Parameters::with_stack_size).
///
/// A template whose last instruction is the call is not nested in this sense at all, see
/// [`MAX_TAIL_CALLS`].
pub(crate) const MAX_RECURSION: usize = 1_000;

/// How many times, by default, a template may end in calling the next one.
///
/// Such calls take no stack, so [`MAX_RECURSION`] says nothing about them; this is what ends a
/// template that calls itself for ever. It allows for a call per character of a long text. A
/// caller that sets [`Parameters::with_recursion_limit`](crate::Parameters::with_recursion_limit)
/// has named the depth it wants, and these calls count towards that as any others do.
pub(crate) const MAX_TAIL_CALLS: usize = 1_000_000;

/// The engine.
pub(crate) struct Transformer {
    pub(crate) runtime: Rc<Runtime>,
}

impl Runtime {
    /// Counts one more of [`Runtime::dead_ends`].
    pub(crate) fn note_dead_end(&self) {
        self.dead_ends.set(self.dead_ends.get() + 1);
    }
}

impl Transformer {
    pub(crate) fn new(
        ir: Arc<StylesheetIr>,
        resolver: Option<Arc<dyn Resolver>>,
        base_uri: Option<String>,
        step_limit: Option<u64>,
        recursion_limit: Option<usize>,
        stack_size: Option<usize>,
        implicit_timezone: Option<TimezoneOffset>,
    ) -> Self {
        let stack_size = stack_size.unwrap_or_else(oxixml_xpath::EvaluationLimits::stack_size);
        // F&O 3.1 §5.7.1 ties `fn:codepoints-to-string`'s character check to the version of XML
        // the host processor uses, and this engine works over XML 1.1 documents, so the C0
        // controls XML 1.1 admits are characters here. XPath and XQuery entry points build
        // their own `FnContext` and keep the 1.0 default.
        let mut fn_context =
            FnContext::new().with_xml_version(oxixml_unicode::xml::XmlVersion::V11);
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
        // The static context under the shared globals context (`Runtime::globals_bound_context`).
        // Every expression and every pattern puts its own static context over it before it is
        // evaluated, and that context already holds the functions its compilation resolved, so
        // nothing is looked up in this one during a transformation. It carries the complete
        // library all the same, so that the shared context is a complete one by itself: the
        // stylesheet's functions, the host's extension functions, and the XSLT 1.0 fallback for
        // a call to an unavailable one.
        let user_functions: Vec<crate::compile::FunctionSignature> = ir
            .functions
            .iter()
            .map(
                |((name, arity), function)| crate::compile::FunctionSignature {
                    name: name.clone(),
                    arity: *arity,
                    declared: function.declared_signature(),
                    overrides_extension: function.overrides_extension,
                },
            )
            .collect();
        let pattern_static = Arc::new(
            oxixml_xpath::StaticContext::new()
                .with_functions(functions::registry_with(
                    &user_functions,
                    ir.host_functions.as_deref(),
                ))
                .with_undeclared_variables()
                .with_xslt_functions()
                .with_unknown_function_fallback(functions::unavailable_extension_function()),
        );
        let stripper = Arc::new(DocumentStripper::new(Arc::clone(&ir)));
        let documents_read = Arc::new(DocumentLog::default());
        let xpath_resolver: Option<Arc<dyn DocumentResolver>> = resolver.as_ref().map(|resolver| {
            let inner = Arc::new(XPathResolver {
                inner: Arc::clone(resolver),
                base: base_uri.clone(),
                stripper: Arc::clone(&stripper),
            }) as Arc<dyn DocumentResolver>;
            Arc::new(RecordingResolver {
                inner,
                resolver: Arc::clone(resolver),
                base: base_uri.clone(),
                log: Arc::clone(&documents_read),
            }) as Arc<dyn DocumentResolver>
        });
        // One within another, as `fn:transform` starts it, is on the same stack and bound by the
        // same limit.
        let around = current_runtime();
        let (steps, step_limit) = match (&around, step_limit) {
            (Some(around), None) => (Rc::clone(&around.steps), around.step_limit),
            _ => (Rc::default(), step_limit),
        };
        let (depth, recursion_limit) = match (&around, recursion_limit) {
            (Some(around), None) if around.declared_recursion_limit.is_some() => {
                (*around.recursion.borrow(), around.declared_recursion_limit)
            }
            _ => (0, recursion_limit),
        };
        Self {
            runtime: Rc::new(Runtime {
                ir,
                resolver,
                xpath_resolver,
                stripper,
                fn_context,
                pattern_static,
                base_uri,
                base_output_uri: RefCell::new(None),
                global_root: RefCell::new(None),
                stripped_selections: RefCell::new(Vec::new()),
                globals: RefCell::default(),
                globals_in_progress: RefCell::default(),
                global_item: RefCell::new(None),
                global_failure: RefCell::new(None),
                settling_in_order: std::cell::Cell::new(false),
                dead_ends: std::cell::Cell::new(0),
                globals_context: RefCell::new(None),
                pattern_contexts: RefCell::new(HashMap::new()),
                pattern_selections: RefCell::default(),
                pattern_positions: RefCell::default(),
                current: RefCell::new(Vec::new()),
                static_contexts: RefCell::new(Vec::new()),
                groups: RefCell::new(Vec::new()),
                regex_groups: RefCell::new(Vec::new()),
                keys: RefCell::new(HashMap::new()),
                keys_in_progress: RefCell::new(Vec::new()),
                function_cache: RefCell::new(HashMap::new()),
                messages: Messages::default(),
                held: RefCell::default(),
                origins: std::cell::OnceCell::new(),
                escaped: RefCell::new(None),
                result_documents: RefCell::new(Vec::new()),
                secondary_properties: RefCell::new(Vec::new()),
                secondary_trees: RefCell::new(Vec::new()),
                keeps_secondary_trees: std::cell::Cell::new(false),
                principal_output: RefCell::new(None),
                principal_result: RefCell::new(None),
                principal_claimed: std::cell::Cell::new(false),
                documents_read,
                open_result_document_uris: RefCell::new(Vec::new()),
                recursion: RefCell::new(depth),
                temporary_output: std::cell::Cell::new(0),
                output_uri_cleared: std::cell::Cell::new(0),
                dynamic_calls_around: oxixml_xpath::dynamic_call_depth(),
                steps,
                step_limit,
                declared_recursion_limit: recursion_limit,
                recursion_limit: recursion_limit.unwrap_or(MAX_RECURSION),
                tail_call_limit: recursion_limit.unwrap_or(MAX_TAIL_CALLS),
                stack_size,
                // The mark is taken here, one frame below the caller that is about to run the
                // transformation, which is as close to its start as the engine can stand.
                stack_base: around.map_or_else(stack_mark, |around| around.stack_base),
                stack_budget: stack_size / STACK_SHARE * (STACK_SHARE - 1),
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
        // The globals are already resolved by the context the runtime shares;
        // the static context and the XPath version are the expression's own, so they are put back
        // over it. See [`Runtime::globals_context`].
        let mut dynamic = self
            .runtime
            .globals_bound_context()
            .with_static_context(Arc::clone(compiled.static_context()))
            .with_version(compiled.version());
        if let Some(item) = &context.item {
            dynamic = dynamic.with_focus(Focus::new(item.clone(), context.position, context.size));
        }
        // The default collation and the static base URI are the expression's own; see
        // [`Runtime::fn_context_under`].
        dynamic = dynamic.with_fn_context(self.runtime.fn_context_under(compiled.static_context()));
        if let Some(resolver) = &self.runtime.xpath_resolver {
            dynamic = dynamic.with_document_resolver(Arc::clone(resolver));
        }
        // Only the local variables the expression names: a sequence constructor may bind any number
        // of them, and each of its expressions would pay for all.
        let declared = compiled.static_context().variables();
        for name in compiled.undeclared_variables().iter().chain(declared) {
            if let Some(value) = context.bindings.get(name) {
                #[cfg(test)]
                cost_tests::note_local_bound();
                dynamic = dynamic.with_variable_name(name.clone(), value.clone());
            }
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
        // An instruction may evaluate an expression for each of any number of items.
        check_time()?;
        let dynamic = self.dynamic_context(compiled, context);
        self.runtime.current.borrow_mut().push(context.item.clone());
        self.runtime
            .static_contexts
            .borrow_mut()
            .push(Arc::clone(compiled.static_context()));
        let result = compiled.evaluate_value_in(&dynamic);
        self.runtime.static_contexts.borrow_mut().pop();
        self.runtime.current.borrow_mut().pop();
        let escaped = self.runtime.escaped.borrow_mut().take();
        result.map_err(|error| {
            let error = XsltError::from(error);
            escaped
                .filter(|escaped| escaped.is_same_failure(&error))
                .unwrap_or(error)
        })
    }

    /// Evaluates an expression to the string its items make, with `separator` between them.
    ///
    /// # Errors
    ///
    /// Any dynamic error the expression raises, and whatever atomizing an item raises.
    pub(crate) fn evaluate_string(
        &self,
        compiled: &CompiledXPath,
        context: &Context,
        separator: &str,
    ) -> XsltResult<String> {
        let value = self.evaluate(compiled, context)?;
        simple_content_of(compiled, value, separator)
    }

    /// Evaluates an expression to the string of its first item alone, or to a zero-length string
    /// when it selects nothing.
    ///
    /// This is what an attribute value template and `xsl:value-of/@select` have with XSLT 1.0
    /// behavior: "all items other than the first item in the resulting sequence are discarded"
    /// ([XSLT 3.0 §5.6.1](https://www.w3.org/TR/xslt-30/#attribute-value-templates)).
    ///
    /// # Errors
    ///
    /// As [`Transformer::evaluate_string`].
    pub(crate) fn evaluate_first_string(
        &self,
        compiled: &CompiledXPath,
        context: &Context,
    ) -> XsltResult<String> {
        let value = self.evaluate(compiled, context)?;
        for item in value.iter() {
            if let Some(node) = item.as_node() {
                return Ok(node.string_value());
            }
            if let Some(first) = item.atomize()?.first() {
                return Ok(compiled.atomic_string(first));
            }
        }
        Ok(String::new())
    }

    /// The item an initial match selection contributes, space-stripped.
    ///
    /// [XSLT 3.0 §4.4](https://www.w3.org/TR/xslt-30/#preprocessing-source-docs) applies
    /// `xsl:strip-space` and `xsl:preserve-space` to "all documents used as input to a
    /// transformation", the initial match selection among them — the caller has already stripped
    /// the global context item, but a node the invocation names separately arrives from a tree the
    /// engine has never seen. The tree is stripped once and remembered, so a selection of many
    /// nodes from one document still yields nodes of one tree; a node whose counterpart cannot be
    /// located is left as it came, which matches on the unstripped tree rather than failing the
    /// transformation.
    ///
    /// # Errors
    ///
    /// Those of building the stripped tree.
    pub(crate) fn stripped_selection_item(&self, item: &Item) -> XsltResult<Item> {
        if !self.runtime.ir.strips_any_space {
            return Ok(item.clone());
        }
        let Some(node) = item.as_node() else {
            return Ok(item.clone());
        };
        let root = node.root();
        // The global context item's tree has already been through the stripper; stripping it
        // again would build a second tree and break its identity with the one the global
        // variables were evaluated against.
        if self.runtime.global_root.borrow().as_ref() == Some(&root) {
            return Ok(item.clone());
        }
        let stripped = {
            let known = self
                .runtime
                .stripped_selections
                .borrow()
                .iter()
                .find(|(source, _)| source == &root)
                .map(|(_, stripped)| stripped.clone());
            match known {
                Some(stripped) => stripped,
                None => {
                    let stripped = strip_whitespace(&self.runtime.ir, &root)?.root();
                    self.runtime
                        .stripped_selections
                        .borrow_mut()
                        .push((root.clone(), stripped.clone()));
                    stripped
                }
            }
        };
        Ok(
            match locate_in_stripped(&self.runtime.ir, &root, &stripped, node) {
                Some(found) => Item::Node(found),
                None => item.clone(),
            },
        )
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
        Self::expand(template, |compiled| {
            if compiled.version().is_xpath_10() {
                self.evaluate_first_string(compiled, context)
            } else {
                self.evaluate_string(compiled, context, " ")
            }
        })
    }

    /// Evaluates a text value template, which XSLT 1.0 behavior does not reach
    /// ([XSLT 3.0 §3.9.1](https://www.w3.org/TR/xslt-30/#backwards-1.0)): every item counts, and
    /// not the first alone.
    ///
    /// # Errors
    ///
    /// Any dynamic error an embedded expression raises.
    pub(crate) fn evaluate_text_template(
        &self,
        template: &crate::compile::Avt,
        context: &Context,
    ) -> XsltResult<String> {
        Self::expand(template, |compiled| {
            self.evaluate_string(compiled, context, " ")
        })
    }

    /// The text of `template`, with what `value` gives for each of its expressions.
    fn expand(
        template: &crate::compile::Avt,
        value: impl Fn(&CompiledXPath) -> XsltResult<String>,
    ) -> XsltResult<String> {
        if let Some(constant) = template.constant() {
            return Ok(constant.to_owned());
        }
        let mut out = TextBuffer::new();
        for part in template.parts() {
            match part {
                crate::compile::AvtPart::Literal(text) => out.push_str(text)?,
                crate::compile::AvtPart::Expression(compiled) => out.push_str(&value(compiled)?)?,
            }
        }
        Ok(out.into_string())
    }

    /// Runs a sequence constructor into a fresh tree.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_tree(
        &mut self,
        instructions: &[Instruction],
        base: Option<&str>,
        context: &Context,
    ) -> XsltResult<ResultTree> {
        let mut emitter = Emitter::tree();
        emitter.set_base_uri(base.map(str::to_owned));
        self.run_into_tree(instructions, context, emitter, true)
    }

    /// Runs `xsl:copy`'s body into a new document node carrying the properties of the document
    /// node in focus — see [`Emitter::carry_document_properties`].
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_document_copy(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        source: &oxixml_infoset::NodeRef,
    ) -> XsltResult<ResultTree> {
        let mut emitter = Emitter::tree();
        emitter.carry_document_properties(source);
        self.run_into_tree(instructions, context, emitter, true)
    }

    /// Runs a sequence constructor into `emitter`, entering temporary output state around it
    /// when `temporary`.
    fn run_into_tree(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        mut emitter: Emitter,
        temporary: bool,
    ) -> XsltResult<ResultTree> {
        if temporary {
            self.runtime
                .temporary_output
                .set(self.runtime.temporary_output.get() + 1);
        }
        let outcome = self.run_sequence(instructions, context, &mut emitter);
        if temporary {
            self.runtime
                .temporary_output
                .set(self.runtime.temporary_output.get().saturating_sub(1));
        }
        outcome?;
        Ok(emitter.finish()?.0)
    }

    /// Runs a sequence constructor into a fresh tree in *final* output state, which is what
    /// the body of an `xsl:result-document` with an `href` is in. `base_uri` is what that says:
    /// [XSLT 3.0 §25.1](https://www.w3.org/TR/xslt-30/#creating-result-trees) has it "used as the
    /// base URI of the document node at the root of the final result tree".
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_final_tree(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        item_separator: Option<&str>,
        base_uri: Option<String>,
    ) -> XsltResult<ResultTree> {
        let saved = self.runtime.temporary_output.replace(0);
        let mut emitter = Emitter::final_result();
        emitter.set_base_uri(base_uri);
        emitter.set_item_separator(item_separator);
        let outcome = self.run_sequence(instructions, context, &mut emitter);
        self.runtime.temporary_output.set(saved);
        outcome?;
        Ok(emitter.finish()?.0)
    }

    /// Runs a sequence constructor into a *raw result*: the sequence a destination whose
    /// serialization method builds no final result tree is serialized from.
    ///
    /// [XSLT 3.0 §26](https://www.w3.org/TR/xslt-30/#serialization) gives `build-tree` the
    /// default `no` for a method that writes items rather than nodes, so the body's result stays
    /// a sequence — a map or an array could not be put into a tree at all. Like
    /// [`Transformer::run_to_final_tree`] this is *final* output state, not temporary: the
    /// instruction is a destination of its own.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_raw_result(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        item_separator: Option<&str>,
    ) -> XsltResult<Sequence> {
        let saved = self.runtime.temporary_output.replace(0);
        let mut emitter = Emitter::sequence();
        emitter.set_item_separator(item_separator);
        let outcome = self.run_sequence(instructions, context, &mut emitter);
        self.runtime.temporary_output.set(saved);
        outcome?;
        Ok(Sequence::from_items(emitter.finish()?.1))
    }

    /// Runs a sequence constructor into a fresh sequence.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_sequence(
        &mut self,
        instructions: &[Instruction],
        base: Option<&str>,
        context: &Context,
    ) -> XsltResult<(ResultTree, Sequence)> {
        let mut emitter = Emitter::sequence();
        emitter.set_base_uri(base.map(str::to_owned));
        self.run_into_sequence(instructions, context, emitter)
    }

    /// Runs a sequence constructor into `emitter`, which collects a sequence.
    fn run_into_sequence(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
        mut emitter: Emitter,
    ) -> XsltResult<(ResultTree, Sequence)> {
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

    /// Runs a sequence constructor into a fresh document node *without* entering temporary
    /// output state.
    ///
    /// `xsl:copy` applied to a document node builds a new document node, so its content is
    /// governed by the rules for the content of a document node — an attribute or a namespace
    /// node among it is `XTDE0420` (`error-0420a`, `copy-1210`) — but the tree it builds is on
    /// its way to the caller's destination rather than into a variable, so the output state
    /// does not change.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_tree_in_place(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
    ) -> XsltResult<ResultTree> {
        self.run_into_tree(instructions, context, Emitter::tree(), false)
    }

    /// Runs a sequence constructor into a fresh sequence *without* entering temporary output
    /// state.
    ///
    /// Two constructs collect their body as a sequence for reasons of their own rather than
    /// because the body is building a value: a template rule declared `as` has to type-check its
    /// result before writing it, and `xsl:try` has to be able to discard its result if the body
    /// fails. Neither is temporary output state — the body still writes to the destination its
    /// caller was writing to — and the difference is observable, because
    /// [XSLT 3.0 §26.2](https://www.w3.org/TR/xslt-30/#disable-output-escaping) ignores
    /// `disable-output-escaping` exactly in temporary output state. `doe-0184` pins the
    /// distinction from the other side: a *stylesheet function* body genuinely is temporary
    /// output state, and there the request is ignored.
    ///
    /// The [`Flow`] the body ended on is answered along with the sequence: an `xsl:break` inside
    /// an `xsl:try` inside an `xsl:iterate` still ends the iteration
    /// ([XSLT 3.0 §7.2](https://www.w3.org/TR/xslt-30/#iterate)), so a caller that collects a
    /// body has to hand the outcome on rather than settle it.
    ///
    /// # Errors
    ///
    /// Any dynamic error the instructions raise.
    pub(crate) fn run_to_sequence_in_place(
        &mut self,
        instructions: &[Instruction],
        context: &Context,
    ) -> XsltResult<(Flow, ResultTree, Sequence)> {
        let mut emitter = Emitter::sequence();
        let flow = self.run_sequence(instructions, context, &mut emitter)?;
        let (tree, items) = emitter.finish()?;
        Ok((flow, tree, Sequence::from_items(items)))
    }

    /// Whether a `disable-output-escaping` request written on the instruction now being
    /// evaluated has any effect.
    ///
    /// [XSLT 3.0 §26.2](https://www.w3.org/TR/xslt-30/#disable-output-escaping) ignores the
    /// attribute in temporary output state: the text node is not on its way to a serializer, so
    /// there is no escaping to disable, and a copy of it made later must not resurrect the
    /// request either.
    pub(crate) fn escaping_may_be_disabled(&self) -> bool {
        self.runtime.temporary_output.get() == 0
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
        let (_tree, sequence) =
            self.run_into_sequence(instructions, context, Emitter::simple_content())?;
        simple_content(sequence.iter(), separator)
    }

    /// Guards against unbounded template recursion.
    ///
    /// Two ceilings apply, and either one stops the transformation with a diagnosable error
    /// rather than letting it run the thread out of stack — an outcome no caller can catch,
    /// because exhausting the native stack aborts the whole process. The first is the
    /// instantiation depth, which is what a stylesheet author thinks in. The second is the
    /// native stack itself: one level of template instantiation costs several kilobytes of it,
    /// and tens of kilobytes in a build without optimization, so the depth that fits depends on
    /// the thread far more than on the stylesheet. Measuring what has actually been consumed
    /// covers both.
    ///
    /// A level that is refused is not entered, so the depth is given back before the error
    /// leaves: `XTDE0640` is an ordinary dynamic error that an `xsl:try` may catch and carry on
    /// from, and a level left charged would make every later instantiation start deeper than it
    /// really is.
    ///
    /// # Errors
    ///
    /// `XTDE0640` when either ceiling is reached.
    pub(crate) fn enter(&self) -> XsltResult<()> {
        let mut depth = self.runtime.recursion.borrow_mut();
        *depth += 1;
        if *depth > self.runtime.recursion_limit {
            *depth -= 1;
            self.runtime.note_dead_end();
            return Err(XsltError::dynamic(
                "XTDE0640",
                "template instantiation nested too deeply; the stylesheet is probably recursive",
            ));
        }
        if let Err(error) = self.check_stack() {
            *depth -= 1;
            self.runtime.note_dead_end();
            return Err(error);
        }
        Ok(())
    }

    /// Fails when the transformation has used what it may of the native stack, which nested
    /// instructions take as well as nested calls do.
    ///
    /// # Errors
    ///
    /// `XTDE0640`.
    #[inline]
    pub(crate) fn check_stack(&self) -> XsltResult<()> {
        let used = self.runtime.stack_base.abs_diff(stack_mark());
        if used <= self.runtime.stack_budget {
            return Ok(());
        }
        Err(self.out_of_stack(used))
    }

    #[cold]
    #[inline(never)]
    fn out_of_stack(&self, used: usize) -> XsltError {
        XsltError::dynamic(
            "XTDE0640",
            format!(
                "the transformation has used {used} bytes of native stack, more than the {} it \
                 may take on a thread of {} bytes; a stylesheet that recurses this deeply needs a \
                 larger stack, declared with `Parameters::with_stack_size`",
                self.runtime.stack_budget, self.runtime.stack_size,
            ),
        )
    }

    /// Charges one instruction against the step budget.
    ///
    /// # Errors
    ///
    /// `OXIXML0002` when the budget a caller set is exhausted, and the errors of
    /// [`check_time`]. The code is not one the specification defines: a step limit is a resource
    /// limit, which [XPath 3.1 §2.3.1](https://www.w3.org/TR/xpath-31/#id-kinds-of-errors) lets
    /// an implementation impose.
    pub(crate) fn charge(&self) -> XsltResult<()> {
        // A caller-supplied deadline stops the transformation between instructions, which is the
        // only place a running transformation can be stopped without leaving a half-built result
        // behind. The expression evaluator checks the same deadline at its own checkpoints
        // ([`oxixml_xpath::EvaluationLimits::declare_deadline`]), so an instruction loop that
        // evaluates nothing — a deep sequence of `xsl:for-each` over a large tree — is bounded
        // here and a runaway expression is bounded there. The clock is read only when a deadline
        // was declared.
        check_time()?;
        let Some(limit) = self.runtime.step_limit else {
            return Ok(());
        };
        let steps = self.runtime.steps.get() + 1;
        self.runtime.steps.set(steps);
        if steps > limit {
            return Err(XsltError::dynamic(
                crate::error::STEP_LIMIT,
                format!("the transformation exceeded its budget of {limit} instructions"),
            ));
        }
        Ok(())
    }

    /// Guards against a template that ends in calling itself for ever, `made` calls so far.
    ///
    /// # Errors
    ///
    /// `XTDE0640` when that is more than the limit allows.
    pub(crate) fn check_tail_calls(&self, made: usize) -> XsltResult<()> {
        let limit = self.runtime.tail_call_limit;
        if made.saturating_add(*self.runtime.recursion.borrow()) <= limit {
            return Ok(());
        }
        Err(XsltError::dynamic(
            "XTDE0640",
            format!(
                "the stylesheet made {limit} template calls one inside the other, each the last \
                 instruction of the template before; it is probably recursive"
            ),
        ))
    }

    /// Leaves a template instantiation.
    pub(crate) fn leave(&self) {
        let mut depth = self.runtime.recursion.borrow_mut();
        *depth = depth.saturating_sub(1);
    }

    /// Runs `body` with the captured substrings of `fn:regex-group` empty.
    ///
    /// [XSLT 3.0 §17.2](https://www.w3.org/TR/xslt-30/#func-regex-group): the set of captured
    /// substrings is "set to an empty sequence" while a pattern or the body of a stylesheet
    /// function is evaluated, so a `regex-group()` call reached from either — even from inside
    /// an `xsl:matching-substring` — reports nothing rather than the enclosing match's groups.
    pub(crate) fn without_regex_groups<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> R {
        self.runtime.regex_groups.borrow_mut().push(Vec::new());
        let result = body(self);
        self.runtime.regex_groups.borrow_mut().pop();
        result
    }

    /// The secondary result documents, as `(href, serialized text)` pairs.
    pub(crate) fn take_result_documents(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.runtime.result_documents.borrow_mut())
    }

    /// The serialization properties of the secondary result documents.
    pub(crate) fn take_secondary_properties(&self) -> Vec<OutputProperties> {
        std::mem::take(&mut *self.runtime.secondary_properties.borrow_mut())
    }

    /// The trees of the secondary result documents, which are only there if they were kept.
    pub(crate) fn take_secondary_trees(&self) -> Vec<Option<ResultTree>> {
        std::mem::take(&mut *self.runtime.secondary_trees.borrow_mut())
    }

    /// The output definition the principal result must use, when an `xsl:result-document`
    /// overrode the unnamed one.
    pub(crate) fn principal_output(&self) -> Option<std::sync::Arc<OutputDefinition>> {
        self.runtime.principal_output.borrow().clone()
    }

    /// The result tree an `xsl:result-document` built for the principal destination, if one did.
    pub(crate) fn take_principal_result(&self) -> Option<ResultTree> {
        self.runtime.principal_result.borrow_mut().take()
    }
}

/// Whether the processor recognizes `uri` as a collation.
///
/// [XSLT 3.0 §3.7.1](https://www.w3.org/TR/xslt-30/#default-collation-attribute) makes an unrecognized
/// collation URI a static error wherever a collation is named, so the compiler asks the
/// function library — the one authority on which URIs resolve — before accepting one.
pub(crate) fn is_recognized_collation(uri: &str) -> bool {
    FnContext::new().with_default_collation(uri).is_ok()
}

/// Serializes a result tree, after the serialization errors its parameter set can raise.
///
/// # Errors
///
/// Whatever [`crate::serialize::check`] reports for the parameters and the tree's shape.
pub(crate) fn serialize(tree: &ResultTree, definition: &OutputDefinition) -> XsltResult<String> {
    crate::serialize::check(tree, &definition.properties)?;
    Ok(crate::serialize::serialize_as(tree, definition))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::AtomicValue;

    /// A sequence constructor may declare any number of variables, and a test thread has 2 MiB of
    /// stack to free them on.
    #[test]
    fn a_long_chain_of_bindings_is_freed_without_recursion() {
        let name = ExpandedName::new(None::<&str>, "x");
        let value = XpathValue::from(AtomicValue::integer(1_i64));
        let mut bindings = Bindings::default();
        for _ in 0..200_000 {
            bindings = bindings.bind(name.clone(), value.clone());
        }
        let shared = bindings.clone();
        drop(bindings);
        // Another holder keeps the whole chain.
        let mut length = 0;
        let mut current = shared.0.as_deref();
        while let Some(binding) = current {
            length += 1;
            current = binding.parent.as_deref();
        }
        assert_eq!(length, 200_000);
    }

    /// The tunnel parameters go from call to call, so passing one again must not keep the value it
    /// had: a last call may be made a million times.
    #[test]
    fn a_name_bound_again_replaces_its_value() {
        let name = |local: &str| ExpandedName::new(None::<&str>, local);
        let value = |number: i64| XpathValue::from(AtomicValue::integer(number));
        let mut bindings = Bindings::default()
            .rebind(name("before"), value(1))
            .rebind(name("again"), value(0))
            .rebind(name("after"), value(2));
        for number in 1..=1_000 {
            bindings = bindings.rebind(name("again"), value(number));
        }
        let mut chain = Vec::new();
        let mut current = bindings.0.as_deref();
        while let Some(binding) = current {
            chain.push((binding.name.to_string(), binding.value.clone()));
            current = binding.parent.as_deref();
        }
        let expected = [("again", 1_000), ("after", 2), ("before", 1)];
        assert_eq!(
            chain,
            expected.map(|(name, number)| (name.to_owned(), value(number)))
        );
    }

    /// A host may catch the panic of its own message sink and go on.
    #[test]
    fn a_sink_that_panics_leaves_no_transformation_running() {
        let compiled = crate::Stylesheet::compile_str(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
                 <xsl:template match="/"><xsl:message>one</xsl:message></xsl:template>
               </xsl:stylesheet>"#,
        )
        .expect("compiles");
        let source = oxixml_infoset::Tree::parse_str("<in/>").expect("well-formed");
        let parameters = crate::Parameters::new()
            .with_message_sink(|_| std::panic::resume_unwind(Box::new("the sink failed")));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            compiled.transform_with(&source.root(), &parameters).is_ok()
        }));
        assert!(caught.is_err());
        assert!(current_runtime().is_none());
    }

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
