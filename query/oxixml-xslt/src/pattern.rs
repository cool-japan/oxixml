//! XSLT match patterns: the little language `xsl:template/@match`, `xsl:key/@match` and
//! `xsl:number/@from` are written in.
//!
//! [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) defines a pattern as a
//! restricted path expression, and [§5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics)
//! defines matching by reference to *expression* semantics: a node `N` matches a selection
//! pattern when it is a member of `root(N)//(EE)`, `EE` being the pattern read as an expression
//! with the first step of every relative path widened to take in a parentless node. Evaluating
//! that definition literally is quadratic, so this module compiles each alternative of a pattern
//! into one of three forms:
//!
//! * a **path** of axis steps, the overwhelmingly common form, which is matched **right to
//!   left** ([`path`]): test the node against the last step, then find the context nodes the
//!   step's axis selects it from — its parent, itself, or an ancestor — and continue to the left
//!   from each;
//! * a **predicate pattern**, `.` followed by predicates, which matches any item for which each
//!   predicate holds with that item as a singleton focus;
//! * an **expression**, for an alternative using `intersect`, `except` or a parenthesized step,
//!   which is matched by evaluating its equivalent expression ([`equivalent`]).
//!
//! Predicates keep their full generality — each one is compiled as an ordinary XPath expression
//! and evaluated with the focus the specification prescribes, so `para[1]` means "the first
//! `para` child of its parent" and not "any `para`".

use crate::compile::{StaticEnv, is_xml_whitespace_char, trim_xml_whitespace};
use crate::error::{XsltError, XsltResult};
use crate::run::PublishedStaticContext;
use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};
use oxixml_xpath::{CompiledXPath, DynamicContext, KindTest, StaticContext};
use std::sync::Arc;

mod calls;
#[cfg(test)]
mod cost_tests;
mod equivalent;
mod focus;
mod kind;
mod path;
mod priority;
mod scanner;
mod selections;

use equivalent::Domain;
use scanner::Scanner;
pub(crate) use selections::Selections;

/// How one step of a pattern connects to the step on its left — or, for the first step of a
/// path rooted at `/`, `//`, a variable or a call, to that root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Connector {
    /// `/` — the step's context node is a node the left side selects.
    Parent,
    /// `//` — the step's context node is a node the left side selects or a descendant of one.
    Ancestor,
}

/// What anchors the left end of a path pattern.
#[derive(Debug)]
enum Anchor {
    /// A relative path, evaluated from every node of `root(N)//.`.
    Relative,
    /// A leading `/` or `//`: the path starts at the document node at the root of the tree.
    Root,
    /// A leading variable reference or call to `id`, `key`, `doc`, `root` or `element-with-id`,
    /// with any predicates written after it: the path starts at a node the expression selects.
    Selection(Box<CompiledXPath>),
}

/// A node test inside a pattern step.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PatternTest {
    /// `*` — any node of the axis's principal kind.
    AnyName,
    /// A fully resolved `QName`.
    Name(ExpandedName),
    /// `prefix:*`.
    AnyLocal(String),
    /// `*:local`.
    AnyNamespace(String),
    /// `node()`.
    AnyNode,
    /// `text()`.
    Text,
    /// `comment()`.
    Comment,
    /// `processing-instruction()`, optionally with a target.
    ProcessingInstruction(Option<String>),
    /// `namespace-node()`.
    Namespace,
    /// `element(…)`, held as the [`KindTest::Element`] an expression holds.
    Element(Box<KindTest>),
    /// `attribute(…)`, held as the [`KindTest::Attribute`] an expression holds.
    Attribute(Box<KindTest>),
    /// `document-node(…)`, held as the [`KindTest::Document`] an expression holds.
    DocumentNode(Box<KindTest>),
}

/// The axis a pattern step takes: one of the six forward axes a pattern may write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatternAxis {
    Child,
    Descendant,
    Attribute,
    SelfAxis,
    DescendantOrSelf,
    Namespace,
}

impl PatternAxis {
    /// The axis's principal node kind, which a name test and `*` select: attribute on the
    /// attribute axis, namespace on the namespace axis, element on every other.
    const fn principal(self) -> NodeKind {
        match self {
            Self::Attribute => NodeKind::Attribute,
            Self::Namespace => NodeKind::Namespace,
            Self::Child | Self::Descendant | Self::SelfAxis | Self::DescendantOrSelf => {
                NodeKind::Element
            }
        }
    }
}

#[derive(Debug)]
struct PatternStep {
    axis: PatternAxis,
    test: PatternTest,
    predicates: Box<[StepPredicate]>,
    /// How this step connects to whatever is on its left.
    connector: Connector,
}

/// A predicate of a pattern step.
#[derive(Debug)]
struct StepPredicate {
    expression: CompiledXPath,
    /// How the predicate's outcome depends on the position of the node among those the step
    /// selects ([`focus::reading`]).
    reading: focus::Reading,
}

impl StepPredicate {
    fn new(expression: CompiledXPath, env: &StaticEnv) -> Self {
        let reading = focus::reading(&expression, &|name, arity| {
            env.calls_stylesheet_function(name, arity)
        });
        Self {
            expression,
            reading,
        }
    }

    /// Whether the predicate keeps or drops a node whatever its position, so that it can be
    /// applied to the node being matched alone.
    fn is_alone(&self) -> bool {
        self.reading == focus::Reading::Alone
    }
}

/// A path of axis steps and what it is anchored at.
#[derive(Debug)]
struct PathPattern {
    steps: Box<[PatternStep]>,
    anchor: Anchor,
    /// Whether every step leads to one context node at most — no `descendant` or
    /// `descendant-or-self` axis, and no `//` between two steps — so that a match is a walk up
    /// the tree with nothing to go back to.
    linear: bool,
}

/// An alternative matched by evaluating its equivalent expression.
#[derive(Debug)]
struct ExpressionPattern {
    expression: Selecting,
    /// The expression to evaluate instead when the root of the tree is a parentless attribute,
    /// and when it is a parentless namespace node ([`equivalent::Equivalent`]).
    for_attribute: Option<Selecting>,
    for_namespace: Option<Selecting>,
    domain: Domain,
    /// What the expression reads besides the tree, which decides whether what it selects from
    /// a tree can be kept from one match to the next ([`selections`]).
    reads: focus::Reads,
}

/// An equivalent expression, compiled.
#[derive(Debug)]
struct Selecting {
    expression: CompiledXPath,
    /// For [`Domain::Whole`]: the union of what the steps of the expression that start from `X`
    /// select ([`equivalent::Text::from_x`]).
    from_x: Option<CompiledXPath>,
}

/// How an alternative is matched.
#[derive(Debug)]
enum Matcher {
    /// A path of axis steps, matched right to left.
    Path(PathPattern),
    /// A predicate pattern: the item matches when each predicate holds with the item as a
    /// singleton focus. A bare `.` has none, and matches every item.
    Predicates(Box<[CompiledXPath]>),
    /// An alternative held as its equivalent expression.
    Expression(Box<ExpressionPattern>),
}

#[derive(Debug)]
struct Alternative {
    matcher: Matcher,
    priority: f64,
}

impl Alternative {
    /// Whether matching the alternative evaluates an expression: a predicate, the call or
    /// variable a path is rooted at, or the alternative itself when it is matched as an
    /// expression.
    fn evaluates_expressions(&self) -> bool {
        match &self.matcher {
            Matcher::Path(path) => {
                matches!(path.anchor, Anchor::Selection(_))
                    || path.steps.iter().any(|step| !step.predicates.is_empty())
            }
            Matcher::Predicates(predicates) => !predicates.is_empty(),
            Matcher::Expression(_) => true,
        }
    }
}

/// A compiled match pattern.
///
/// # Examples
///
/// A pattern is compiled through [`Stylesheet`](crate::Stylesheet); the type is exposed so that
/// the default priority a template gets can be inspected.
#[derive(Debug)]
pub struct Pattern {
    source: String,
    /// The alternatives, held without spare capacity: a stylesheet holds one pattern per
    /// template rule, key and numbering instruction, and most patterns have one alternative.
    alternatives: Box<[Alternative]>,
    /// Whether the alternatives are one template rule rather than several.
    ///
    /// [XSLT 3.0 §6.5](https://www.w3.org/TR/xslt-30/#default-priority) splits a union pattern
    /// into one template rule per alternative so that each can carry its own default priority —
    /// and notes that "the splitting of a template rule into multiple rules occurs only if there
    /// is no explicit `priority` attribute". A declared priority governs the whole pattern, so
    /// the rule stays single: the alternatives are then tried together, and an `xsl:next-match`
    /// written inside the template moves on to another template rather than back into the same
    /// one through a second alternative.
    single_rule: bool,
    /// The static context of the element the pattern is written on, which every expression the
    /// pattern holds — a predicate, the call or variable it is rooted at, an alternative matched
    /// as an expression — was compiled against; `None` for a pattern that holds no expression,
    /// and so evaluates nothing when it is matched.
    ///
    /// It is the very context the environment of that element caches
    /// ([`StaticEnv::xpath_context`]) and that element's own expressions are compiled from, so a
    /// pattern adds no static context of its own: two patterns written under one environment
    /// hold the same one, and a pattern that needs none, such as `para` or `chapter/title`, does
    /// not cause one to be built.
    ///
    /// The expressions are evaluated under it as well: the caller builds the dynamic context a
    /// pattern is matched in on this static context
    /// ([`Transformer::pattern_context_for`](crate::run::Transformer::pattern_context_for)), so a
    /// runtime cast to `xs:QName`, the default collation and the static base URI are the ones in
    /// scope where the pattern is written, as they are for any other expression of that element.
    /// The matcher also publishes it for the duration of a match: an availability function called
    /// in a predicate expands a prefix with the namespace declarations in scope for the pattern.
    static_context: Option<Arc<StaticContext>>,
}

impl Pattern {
    /// Compiles `source` in `env`.
    ///
    /// # Errors
    ///
    /// `XTSE0340` when the text is not a legal pattern, plus any static error the predicates
    /// raise.
    pub(crate) fn compile(source: &str, env: &StaticEnv) -> XsltResult<Self> {
        let written = crate::pattern30::collapse_parentheses(source);
        Self::compile_collapsed(source, &written, env)
    }

    /// [`Pattern::compile`], for `text`, which is `source` with the parentheses taken out that
    /// mean nothing.
    fn compile_collapsed(source: &str, text: &str, env: &StaticEnv) -> XsltResult<Self> {
        crate::pattern30::check(text)?;
        // Before anything tries to compile a predicate: a call to a function that is barred
        // from patterns is a static error in its own right, and reporting the XPath parser's
        // `XPST0017` instead would hide it.
        check_pattern_functions(text)?;
        // Every kind test the pattern holds outside its predicates is read here, whichever way
        // its alternative is compiled below, so that a test's own error — an `XPST0008` for an
        // unknown type, say — is reported as itself and not as the step-chain grammar's
        // `XTSE0340`.
        for (keyword, argument) in crate::pattern30::kind_tests(text) {
            kind::kind_test(&keyword, &argument, env)?;
        }
        // The calls a path may start at are checked wherever they stand, and from here on each
        // is written without a prefix.
        let written = calls::check_calls(text, env)?;
        let mut alternatives = Vec::new();
        for text in pattern_alternatives(&written) {
            let trimmed = trim_xml_whitespace(&text);
            if trimmed.is_empty() {
                return Err(XsltError::stat1c(
                    "XTSE0340",
                    format!("`{source}` has an empty alternative"),
                ));
            }
            alternatives.push(compile_alternative(trimmed, env)?);
        }
        if alternatives.is_empty() {
            return Err(XsltError::stat1c("XTSE0340", "a pattern may not be empty"));
        }
        // Only a pattern that evaluates something holds the element's static context. Compiling
        // its expressions has already built and cached that context, so taking it costs a
        // reference count; a pattern of steps and node tests alone must not build one.
        let static_context = alternatives
            .iter()
            .any(Alternative::evaluates_expressions)
            .then(|| env.xpath_context());
        Ok(Self {
            source: source.to_owned(),
            alternatives: alternatives.into_boxed_slice(),
            single_rule: false,
            static_context,
        })
    }

    /// Makes the pattern one template rule over all its alternatives, as §6.5 requires when the
    /// `xsl:template` declares a `priority` of its own.
    pub(crate) fn into_single_rule(mut self) -> Self {
        self.single_rule = true;
        self
    }

    /// Marks the pattern as one an instruction holds — `xsl:number`, `xsl:for-each-group` — where
    /// local variables are in scope, so that a variable it reads may hold another value at the
    /// next match.
    pub(crate) fn in_local_scope(mut self) -> Self {
        for alternative in &mut self.alternatives {
            if let Matcher::Expression(expression) = &mut alternative.matcher
                && expression.reads == focus::Reads::Variables
            {
                expression.reads = focus::Reads::More;
            }
        }
        self
    }

    /// The pattern's source text.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The static context of the element the pattern is written on, under which its expressions
    /// are evaluated — `None` when it holds no expression to evaluate.
    pub(crate) fn static_context(&self) -> Option<&Arc<StaticContext>> {
        self.static_context.as_ref()
    }

    /// The highest default priority of the pattern's alternatives.
    #[must_use]
    pub fn default_priority(&self) -> f64 {
        self.alternatives
            .iter()
            .map(|alternative| alternative.priority)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// The default priority of each alternative, in order — a union pattern behaves as several
    /// templates, one per alternative — or one entry when a declared priority keeps the rule
    /// single.
    pub(crate) fn alternative_priorities(&self) -> Vec<f64> {
        if self.single_rule {
            return vec![self.default_priority()];
        }
        self.alternatives
            .iter()
            .map(|alternative| alternative.priority)
            .collect()
    }

    /// Whether `node` matches any alternative.
    ///
    /// A dynamic error or type error raised while the pattern is evaluated against the node makes
    /// the node a non-match, as [XSLT 3.0 §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors)
    /// requires — the `FORG0001` that `match="*[.=117]"` provokes on an element whose untyped
    /// content is not a number, and the `XTDE1400` of a name whose prefix is not in scope, alike.
    /// Each alternative is tried on its own, so an error in one leaves the others to match.
    ///
    /// # Errors
    ///
    /// The errors §5.5.4 leaves standing: `XTDE0640` for a circularity, such as a circular
    /// `xsl:key`, a static error, and a limit of this processor (`XPDY0130`, `OXIXML0001`).
    pub(crate) fn matches(&self, node: &NodeRef, context: &DynamicContext) -> XsltResult<bool> {
        let _current = CurrentNode::push(node);
        let _output_uri = crate::run::ClearedOutputUri::enter();
        let _static_context = self
            .static_context
            .as_ref()
            .map(PublishedStaticContext::enter);
        for alternative in &self.alternatives {
            if non_match_on_error(match_alternative(alternative, node, context))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether an item that is not a node matches the alternative at `index`.
    ///
    /// # Errors
    ///
    /// The errors [`Pattern::matches`] reports; any other error is a non-match.
    pub(crate) fn matches_item_alternative(
        &self,
        index: usize,
        item: &oxixml_infoset::Item,
        context: &DynamicContext,
    ) -> XsltResult<bool> {
        // A rule a declared priority keeps single is matched against every alternative at once,
        // whichever of them the caller happens to name.
        if self.single_rule {
            return self.matches_item(item, context);
        }
        self.item_alternative_matches(index, item, context)
    }

    /// Whether an item that is not a node matches any alternative — the XSLT 3.0 pattern forms
    /// such as `.[. instance of xs:string]` or `.[. instance of map(*)]` that match items rather
    /// than nodes.
    ///
    /// # Errors
    ///
    /// The errors [`Pattern::matches`] reports; any other error is a non-match.
    pub(crate) fn matches_item(
        &self,
        item: &oxixml_infoset::Item,
        context: &DynamicContext,
    ) -> XsltResult<bool> {
        for index in 0..self.alternatives.len() {
            if self.item_alternative_matches(index, item, context)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the alternative at `index` matches an item that is not a node, taking no notice of
    /// whether the alternatives are one rule or several.
    ///
    /// Only a *predicate pattern* can match such an item, and the predicates are evaluated with
    /// the item itself as a singleton focus — which is as true of a map, an array or any other
    /// function item as it is of an atomic value. An error the predicates raise is judged as it
    /// is for a node ([`is_non_match_error`]).
    fn item_alternative_matches(
        &self,
        index: usize,
        item: &oxixml_infoset::Item,
        context: &DynamicContext,
    ) -> XsltResult<bool> {
        let Some(alternative) = self.alternatives.get(index) else {
            return Ok(false);
        };
        let Matcher::Predicates(predicates) = &alternative.matcher else {
            return Ok(false);
        };
        let _output_uri = crate::run::ClearedOutputUri::enter();
        let _static_context = self
            .static_context
            .as_ref()
            .map(PublishedStaticContext::enter);
        non_match_on_error(predicates_hold_for(predicates, item.clone(), context))
    }

    /// Whether `node` matches the alternative at `index`.
    ///
    /// # Errors
    ///
    /// The errors [`Pattern::matches`] reports; any other error is a non-match.
    pub(crate) fn matches_alternative(
        &self,
        index: usize,
        node: &NodeRef,
        context: &DynamicContext,
    ) -> XsltResult<bool> {
        if self.single_rule {
            return self.matches(node, context);
        }
        let _current = CurrentNode::push(node);
        let _output_uri = crate::run::ClearedOutputUri::enter();
        let _static_context = self
            .static_context
            .as_ref()
            .map(PublishedStaticContext::enter);
        match self.alternatives.get(index) {
            // An error is a non-match here as in [`Pattern::matches`] (XSLT 3.0 §5.5.4).
            Some(alternative) => non_match_on_error(match_alternative(alternative, node, context)),
            None => Ok(false),
        }
    }
}

/// Publishes the node being matched as the *current node* for the duration of the match, so
/// that `current()` inside a predicate means what
/// [XSLT 3.0 §20.4.1](https://www.w3.org/TR/xslt-30/#func-current) says it means.
struct CurrentNode(bool);

impl CurrentNode {
    fn push(node: &NodeRef) -> Self {
        match crate::run::current_runtime() {
            Some(runtime) => {
                runtime
                    .current
                    .borrow_mut()
                    .push(Some(oxixml_infoset::Item::Node(node.clone())));
                Self(true)
            }
            None => Self(false),
        }
    }
}

impl Drop for CurrentNode {
    fn drop(&mut self) {
        if self.0
            && let Some(runtime) = crate::run::current_runtime()
        {
            runtime.current.borrow_mut().pop();
        }
    }
}

// --- matching ---------------------------------------------------------------------------

/// Whether an error raised while a pattern is matched against an item makes the item a non-match
/// instead of failing the transformation.
///
/// [XSLT 3.0 §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors): "A dynamic error or type
/// error that occurs during the evaluation of a pattern against a particular item has the effect
/// that the item being tested is treated as not matching the pattern. The error does not cause
/// the transformation to fail, and cannot be caught by a try/catch expression surrounding the
/// instruction that causes the pattern to be evaluated." The rule holds wherever a pattern is
/// matched — a template rule, `xsl:key/@match`, `xsl:number/@count` and `@from`, and
/// `group-starting-with` and `group-ending-with` — and for every part of the pattern: a
/// predicate, the `key()` or `id()` call it is rooted at, and the expression an alternative the
/// step compiler does not model is matched as.
///
/// Three kinds of failure stay errors, and are reported as raised:
///
/// * a circularity, `XTDE0640`, which the same section puts above the rule: "The requirement to
///   detect and report a circularity as a dynamic error overrides this rule". This processor
///   reports runaway recursion under that code too, so the ceilings on template depth and on
///   native stack are kept with it;
/// * a static error, which the note in §5.5.4 has "reported in the normal way" however it comes
///   to light: one whose code is in the `err` namespace and names a static error (`XPST…`,
///   `XQST…`, `XTSE…`), or one the compiler built as static;
/// * a limit of this processor, which says nothing about the item being matched: `XPDY0130`,
///   under which the evaluator reports its ceiling on nested function calls, a deadline the host
///   declared, and values nested deeper than `deep-equal` compares; `OXIXML0001`, the
///   instruction budget a caller set; and an error with no code at all.
///
/// Everything else is a non-match: an `FO…` error a function raises, an `XPTY…` or `XTTE…` type
/// error, an `XTDE…` dynamic error such as the `XTDE1260` of a key that is not declared or the
/// `XTDE1400` of a name whose prefix is not in scope, an error the stylesheet raises itself with
/// `fn:error`, and the `XTMM9000` of an `xsl:message` with `terminate="yes"` or the `XTMM9001` of
/// a failed `xsl:assert` in a function the pattern calls.
fn is_non_match_error(error: &XsltError) -> bool {
    let Some(code) = error.code() else {
        return false;
    };
    if error.phase() == crate::error::ErrorPhase::Static {
        return false;
    }
    if error.namespace() != Some(crate::error::ERROR_NAMESPACE) {
        return true;
    }
    let static_error = ["XPST", "XQST", "XTSE"]
        .iter()
        .any(|category| code.starts_with(category));
    !static_error && !matches!(code, "XTDE0640" | "XPDY0130" | "OXIXML0001")
}

/// Turns an error that [`is_non_match_error`] admits into a non-match, and passes any other
/// outcome through.
fn non_match_on_error(outcome: XsltResult<bool>) -> XsltResult<bool> {
    match outcome {
        Err(error) if is_non_match_error(&error) => Ok(false),
        other => other,
    }
}

fn match_alternative(
    alternative: &Alternative,
    node: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<bool> {
    match &alternative.matcher {
        Matcher::Path(path) => path::matches(path, node, context),
        Matcher::Predicates(predicates) => predicates_hold_for(
            predicates,
            oxixml_infoset::Item::Node(node.clone()),
            context,
        ),
        Matcher::Expression(expression) => expression_matches(expression, node, context),
    }
}

/// Whether every predicate of a predicate pattern holds for `item`.
///
/// [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) has a predicate pattern
/// match an item "if the XPath expression taking the same form as PP returns a non-empty sequence
/// when evaluated with a singleton focus based on J". `.[P1][P2]` filters the one-item sequence
/// `.`, and then what is left of it, so every predicate sees the item at position 1 of 1, whether
/// the item is a node or not: "A predicate with the numeric value 1 (one) always matches, and a
/// predicate with any other numeric value never matches." `position()` and `last()` are 1 in
/// each of them, and the siblings of a node have nothing to do with it.
fn predicates_hold_for(
    predicates: &[CompiledXPath],
    item: oxixml_infoset::Item,
    context: &DynamicContext,
) -> XsltResult<bool> {
    if predicates.is_empty() {
        return Ok(true);
    }
    let focus = context.clone().with_context_item(item);
    for predicate in predicates {
        if !predicate_holds(predicate, &focus, 1)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `node` matches an alternative held as its equivalent expression: whether the
/// expression selects `node` from some node of `root(node)//.`, looked for where
/// [`Domain`] says.
///
/// When the expression is evaluated over the whole tree ([`tree_selection`]) — within a
/// transformation, and unless it reads more than the tree ([`focus::Reads`]) — what it selects
/// is kept for the next node of the same tree ([`selections`]).
fn expression_matches(
    pattern: &ExpressionPattern,
    node: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<bool> {
    let root = node.root();
    let selecting = match root.node_kind() {
        NodeKind::Attribute => pattern.for_attribute.as_ref(),
        NodeKind::Namespace => pattern.for_namespace.as_ref(),
        _ => None,
    }
    .unwrap_or(&pattern.expression);
    let Domain::AncestorsOrSelf { outside } = pattern.domain else {
        let runtime = crate::run::current_runtime().filter(|_| pattern.reads != focus::Reads::More);
        let Some(runtime) = runtime else {
            return Ok(tree_selection(selecting, &root, context)?.contains(node));
        };
        let alternative = std::ptr::from_ref(pattern) as usize;
        let generation = runtime.globals_generation.get();
        let kept = runtime
            .pattern_selections
            .borrow()
            .get(alternative, &root, generation);
        if let Some(nodes) = kept {
            return Ok(nodes.contains(&node.id()));
        }
        // Nothing is borrowed while the expression is evaluated: a function it calls may apply
        // templates, and so match this very pattern.
        let selected = tree_selection(selecting, &root, context)?;
        let nodes =
            runtime
                .pattern_selections
                .borrow_mut()
                .keep(alternative, &root, generation, &selected);
        return Ok(nodes.contains(&node.id()));
    };
    let expression = &selecting.expression;
    let mut anchor = Some(node.clone());
    while let Some(candidate) = anchor {
        if !path::is_parented_attribute_or_namespace(&candidate) {
            let focus = context.clone().with_context_item(candidate.clone());
            if selection_contains(expression, node, &focus)? {
                return Ok(true);
            }
        }
        anchor = candidate.parent();
    }
    match outside.then(|| outside_ancestry(node)).flatten() {
        Some(elsewhere) => selection_contains(
            expression,
            node,
            &context.clone().with_context_item(elsewhere),
        ),
        None => Ok(false),
    }
}

/// What an expression matched over the whole tree rooted at `root` selects from the nodes of
/// `root//.`: from the root alone when it selects the same nodes from every one of them
/// ([`Domain::Anywhere`], or a [`Domain::Whole`] expression no step of which starts from `X`);
/// otherwise from each node where one of the steps that start from `X` selects something, and
/// from the first node where none does, which stands for every other such node
/// ([`Domain::Whole`]). The steps are tested once per node, and the expression — which reads the
/// whole tree through its rooted paths — is evaluated from the few nodes they leave.
fn tree_selection(
    selecting: &Selecting,
    root: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<Vec<NodeRef>> {
    #[cfg(test)]
    cost_tests::note(cost_tests::Counted::Evaluation);
    let from = |node: &NodeRef| context.clone().with_context_item(node.clone());
    let Some(from_x) = &selecting.from_x else {
        #[cfg(test)]
        cost_tests::note(cost_tests::Counted::Start);
        return Ok(selecting.expression.evaluate_to_nodes_in(&from(root))?);
    };
    let mut selected = Vec::new();
    let mut stood_for = false;
    let mut pending = vec![root.clone()];
    while let Some(start) = pending.pop() {
        let focus = from(&start);
        let selects = !from_x.evaluate_to_nodes_in(&focus)?.is_empty();
        if selects || !stood_for {
            #[cfg(test)]
            cost_tests::note(cost_tests::Counted::Start);
            selected.extend(selecting.expression.evaluate_to_nodes_in(&focus)?);
            stood_for |= !selects;
        }
        pending.extend(start.children().into_iter().rev());
    }
    Ok(selected)
}

/// A node of `root(node)//.` that is not an ancestor-or-self of `node`, when the tree has one:
/// a child of `node`, or else a child of an ancestor that is not on the way down to `node`.
fn outside_ancestry(node: &NodeRef) -> Option<NodeRef> {
    if !path::is_attribute_or_namespace(node)
        && let Some(child) = node.children().into_iter().next()
    {
        return Some(child);
    }
    let mut current = node.clone();
    while let Some(parent) = current.parent() {
        if let Some(other) = parent
            .children()
            .into_iter()
            .find(|child| *child != current)
        {
            return Some(other);
        }
        current = parent;
    }
    None
}

fn selection_contains(
    selection: &CompiledXPath,
    node: &NodeRef,
    context: &DynamicContext,
) -> XsltResult<bool> {
    #[cfg(test)]
    cost_tests::note(cost_tests::Counted::Evaluation);
    let nodes = selection.evaluate_to_nodes_in(context)?;
    Ok(nodes.iter().any(|candidate| candidate == node))
}

/// A predicate is positional when it evaluates to a single number, and a truth value otherwise.
pub(crate) fn predicate_holds(
    predicate: &CompiledXPath,
    context: &DynamicContext,
    position: usize,
) -> XsltResult<bool> {
    let value = predicate.evaluate_value_in(context)?;
    if value.is_singleton()
        && let Some(atomic) = value.first().and_then(oxixml_xpath::XpathItem::as_atomic)
        && atomic.atomic_type().is_numeric()
    {
        let wanted = atomic.as_f64().unwrap_or(f64::NAN);
        return Ok((wanted - position as f64).abs() < f64::EPSILON);
    }
    Ok(value.effective_boolean_value()?)
}

// --- compiling --------------------------------------------------------------------------

/// Compiles one alternative of a pattern: as a predicate pattern, as a path, or — when the path
/// grammar has no branch for what it holds — as its equivalent expression.
fn compile_alternative(source: &str, env: &StaticEnv) -> XsltResult<Alternative> {
    if let Some(arity) = predicate_pattern_arity(source) {
        return compile_predicate_pattern(source, arity, env);
    }
    match compile_path(source, env) {
        Ok(alternative) => Ok(alternative),
        // The path grammar has no branch for `intersect`, `except` or a parenthesized step, so
        // the alternative is retried as its equivalent expression. The original diagnosis
        // stands if that fails too.
        Err(error) if error.is("XTSE0340") || error.is("XTSE0280") => {
            match compile_expression_alternative(source, env) {
                Ok(Some(alternative)) => Ok(alternative),
                Ok(None) | Err(_) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// Compiles a *predicate pattern* — `.` followed by zero or more predicates, which is the one
/// pattern form that can match an item that is not a node — and gives it its default priority.
///
/// [XSLT 3.0 §6.5](https://www.w3.org/TR/xslt-30/#default-priority): "If the pattern is a
/// PredicatePattern then its priority is 1 (one), unless the PredicateListXP30 is empty, in which
/// case the priority is −1 (minus one)." The number of predicates does not matter, and a bare
/// `.` — which matches every item there is, and so is the least selective pattern the language
/// has — ranks below every kind test. The specification's own reference implementation of
/// `fn:snapshot`, the `snapshot-equivalent.xsl` stylesheet the W3C suite carries, turns on that:
/// it dispatches nodes with `match="node()"`, `match="@*"` and `match="namespace-node()"`, whose
/// priority is −0.5, and keeps `match="."` for "atomic values and function items".
///
/// # Errors
///
/// Every static error a predicate raises.
fn compile_predicate_pattern(
    source: &str,
    arity: usize,
    env: &StaticEnv,
) -> XsltResult<Alternative> {
    let mut scanner = Scanner::new(source);
    scanner.skip_whitespace();
    let predicates = if scanner.eat(".") {
        scanner.predicates(env)?
    } else {
        Box::default()
    };
    scanner.skip_whitespace();
    if !scanner.at_end() || predicates.len() != arity {
        return Err(XsltError::stat1c(
            "XTSE0340",
            format!("`{source}` is not a valid pattern"),
        ));
    }
    Ok(Alternative {
        matcher: Matcher::Predicates(predicates),
        priority: if arity > 0 { 1.0 } else { -1.0 },
    })
}

/// Compiles an alternative that is a path of axis steps, perhaps rooted at `/`, `//`, a variable
/// or a call.
///
/// # Errors
///
/// `XTSE0340` (or `XTSE0280`, for a name test whose prefix is not bound) when the text is not
/// such a path, which the caller retries as an expression, plus every static error a predicate
/// or the rooting expression raises.
fn compile_path(source: &str, env: &StaticEnv) -> XsltResult<Alternative> {
    let mut scanner = Scanner::new(source);
    let mut anchor = Anchor::Relative;
    let mut connector = Connector::Parent;
    let mut rooted = false;

    scanner.skip_whitespace();
    if scanner.eat("//") {
        anchor = Anchor::Root;
        rooted = true;
        connector = Connector::Ancestor;
    } else if scanner.eat("/") {
        anchor = Anchor::Root;
        rooted = true;
        scanner.skip_whitespace();
        if scanner.at_end() {
            return Ok(Alternative {
                matcher: Matcher::Path(PathPattern {
                    steps: Box::default(),
                    anchor,
                    linear: true,
                }),
                // "If the pattern is a PathExprP taking the form `/`, then the priority is
                // −0.5" ([XSLT 3.0 §6.5](https://www.w3.org/TR/xslt-30/#default-priority)): the
                // lone slash matches one node per document and is the least selective pattern
                // there is, not the most. `conflict-resolution-1601` writes three rules for `/`
                // and expects the one declaring −0.4 to outrank the one taking the default.
                priority: -0.5,
            });
        }
    } else if let Some(call) = scanner.rooted_expression() {
        let compiled = env.compile_expression(&call)?;
        anchor = Anchor::Selection(Box::new(compiled));
        scanner.skip_whitespace();
        if scanner.at_end() {
            return Ok(Alternative {
                matcher: Matcher::Path(PathPattern {
                    steps: Box::default(),
                    anchor,
                    linear: true,
                }),
                priority: 0.5,
            });
        }
        if scanner.eat("//") {
            connector = Connector::Ancestor;
        } else if !scanner.eat("/") {
            return Err(XsltError::stat1c(
                "XTSE0340",
                format!("`{source}` is not a valid pattern"),
            ));
        }
    }

    let relative = matches!(anchor, Anchor::Relative);
    let mut steps = Vec::new();
    loop {
        scanner.skip_whitespace();
        let (mut step, written) = scanner.step(env, connector)?;
        // XSLT 3.0 §5.5.3: "If the NodeTest in PS is document-node() (optionally with
        // arguments), and if no explicit axis is specified, then the axis in step PS is taken as
        // self rather than child." Only the first step of a relative path is so adjusted. Written
        // anywhere else `document-node()` takes the child axis, as `child::document-node()`
        // written out does everywhere, and selects nothing, since a document node is no node's
        // child — `match-048` writes `child::document-node()` and expects the rule never to fire.
        if relative
            && steps.is_empty()
            && !written
            && matches!(step.test, PatternTest::DocumentNode(_))
        {
            step.axis = PatternAxis::SelfAxis;
        }
        steps.push(step);
        scanner.skip_whitespace();
        if scanner.eat("//") {
            connector = Connector::Ancestor;
        } else if scanner.eat("/") {
            connector = Connector::Parent;
        } else {
            break;
        }
    }
    scanner.skip_whitespace();
    if !scanner.at_end() {
        return Err(XsltError::stat1c(
            "XTSE0340",
            format!("`{source}` is not a valid pattern"),
        ));
    }

    let priority = priority::step_priority(&steps, rooted, &anchor);
    let linear = steps.iter().enumerate().all(|(index, step)| {
        !matches!(
            step.axis,
            PatternAxis::Descendant | PatternAxis::DescendantOrSelf
        ) && (index == 0 || step.connector == Connector::Parent)
    });
    Ok(Alternative {
        matcher: Matcher::Path(PathPattern {
            steps: steps.into_boxed_slice(),
            anchor,
            linear,
        }),
        priority,
    })
}

/// Compiles an alternative the path grammar does not cover as its equivalent expression, to be
/// matched by the specification's own definition — or `None` when the text does not have the
/// shape of a pattern. Its default priority is read off its syntax as any other alternative's is
/// ([`priority::expression_priority`]).
///
/// # Errors
///
/// Whatever compiling the equivalent expression raises; the caller reports its own diagnosis of
/// the pattern instead.
fn compile_expression_alternative(
    source: &str,
    env: &StaticEnv,
) -> XsltResult<Option<Alternative>> {
    let Some(equivalent) = equivalent::equivalent(source, env)? else {
        return Ok(None);
    };
    let compile = |text: &equivalent::Text| -> XsltResult<Selecting> {
        Ok(Selecting {
            expression: env.compile_expression(&text.text)?,
            from_x: text
                .from_x
                .as_ref()
                .map(|from_x| env.compile_expression(from_x))
                .transpose()?,
        })
    };
    let expression = compile(&equivalent.text)?;
    let reads = focus::reads(expression.expression.syntax_tree(), &|name, arity| {
        env.calls_stylesheet_function(name, arity)
    });
    Ok(Some(Alternative {
        matcher: Matcher::Expression(Box::new(ExpressionPattern {
            for_attribute: equivalent.for_attribute.as_ref().map(compile).transpose()?,
            for_namespace: equivalent.for_namespace.as_ref().map(compile).transpose()?,
            expression,
            domain: equivalent.domain,
            reads,
        })),
        priority: priority::expression_priority(source, env),
    }))
}

/// `(function, error code)` for the functions a pattern may not call —
/// [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax).
const FUNCTIONS_BARRED_FROM_PATTERNS: &[(&str, &str)] = &[
    ("current-group", "XTSE1060"),
    ("current-grouping-key", "XTSE1070"),
    ("current-merge-group", "XTSE3470"),
    ("current-merge-key", "XTSE3500"),
];

/// Rejects a pattern that calls a function whose value depends on where it is evaluated.
///
/// # Errors
///
/// `XTSE1060`, `XTSE1070`, `XTSE3470` or `XTSE3500`, one per barred function.
fn check_pattern_functions(source: &str) -> XsltResult<()> {
    let stripped = strip_xpath_comments(source);
    for (function, code) in FUNCTIONS_BARRED_FROM_PATTERNS {
        let mut rest = stripped.as_str();
        while let Some(position) = rest.find(function) {
            let after =
                rest[position + function.len()..].trim_start_matches(is_xml_whitespace_char);
            let before = rest[..position].chars().next_back();
            let boundary = before.is_none_or(|c| !c.is_alphanumeric() && c != '-' && c != '_');
            if boundary && after.starts_with('(') {
                return Err(XsltError::stat1c(
                    *code,
                    format!("`{function}()` may not be called in a pattern"),
                ));
            }
            rest = &rest[position + function.len()..];
        }
    }
    Ok(())
}

/// The number of predicates in a pattern of the form `.[…][…]`, or `None` when the pattern is
/// not of that form.
///
/// [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) spells the production as
/// `PredicatePattern ::= "." PredicateList` with `PredicateList ::= Predicate*`, so a bare `.` is
/// a predicate pattern of arity zero — one that every item matches — rather than no predicate
/// pattern at all.
fn predicate_pattern_arity(source: &str) -> Option<usize> {
    let stripped = strip_xpath_comments(source);
    let rest = trim_xml_whitespace(&stripped).strip_prefix('.')?;
    let rest = rest.trim_start_matches(is_xml_whitespace_char);
    if rest.is_empty() {
        return Some(0);
    }
    if !rest.starts_with('[') {
        return None;
    }
    let mut depth = 0_usize;
    let mut quote: Option<char> = None;
    let mut count = 0_usize;
    for character in rest.chars() {
        match quote {
            Some(open) => {
                if character == open {
                    quote = None;
                }
            }
            None => match character {
                '\'' | '"' => quote = Some(character),
                '[' | '(' => depth += 1,
                ']' | ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && character == ']' {
                        count += 1;
                    }
                }
                _ => {}
            },
        }
    }
    (count > 0).then_some(count)
}

/// Removes the `(: … :)` comments XPath allows, so that a pattern's shape can be recognized.
fn strip_xpath_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let characters: Vec<char> = source.chars().collect();
    let mut index = 0;
    let mut depth = 0_usize;
    while index < characters.len() {
        if characters[index] == '(' && characters.get(index + 1) == Some(&':') {
            depth += 1;
            index += 2;
            continue;
        }
        if depth > 0 && characters[index] == ':' && characters.get(index + 1) == Some(&')') {
            depth -= 1;
            index += 2;
            continue;
        }
        if depth == 0 {
            out.push(characters[index]);
        }
        index += 1;
    }
    out
}

/// The alternatives a pattern is treated as, which each become a template rule of their own.
///
/// [XSLT 3.0 §6.5](https://www.w3.org/TR/xslt-30/#default-priority) begins its default-priority
/// rules with the parentheses: "If the top-level pattern is a ParenthesizedExprP then the outer
/// parentheses are effectively stripped; these rules are applied recursively to the UnionExprP
/// contained in the ParenthesizedExprP." So `(doc|cod)` is two rules of priority 0, exactly as
/// `doc|cod` is, and not one rule of the 0.5 that everything else takes — which is what
/// `match-082a` and `-082c` are written to catch.
///
/// The alternatives are the operands of the outermost `UnionExprP`, separated by `|` or by the
/// operator `union` ([`crate::pattern30::layout`]). The word `union` is that operator only where
/// an operator can stand, after a complete operand; where an operand starts it is a name test, so
/// `union | e` is two alternatives, the elements named `union` and those named `e`, and
/// `/ union /*` one, the path `/union/*`.
fn pattern_alternatives(source: &str) -> Vec<String> {
    let trimmed = trim_xml_whitespace(source);
    let unions = crate::pattern30::layout(trimmed)
        .map(|layout| layout.unions)
        .unwrap_or_default();
    if unions.is_empty() {
        return match strip_outer_parentheses(trimmed) {
            Some(inner) => pattern_alternatives(inner),
            None => vec![trimmed.to_owned()],
        };
    }
    let mut alternatives = Vec::new();
    let mut start = 0;
    for operator in unions
        .iter()
        .chain(std::iter::once(&(trimmed.len()..trimmed.len())))
    {
        alternatives.extend(pattern_alternatives(
            trimmed.get(start..operator.start).unwrap_or_default(),
        ));
        start = operator.end;
    }
    alternatives
}

/// The text inside `source`'s outer parentheses, when a single pair encloses the whole of it.
fn strip_outer_parentheses(source: &str) -> Option<&str> {
    let inner = source.strip_prefix('(')?.strip_suffix(')')?;
    // Only a pair that encloses everything may go: in `(a|b)/c` and `(a)|(b)` the outer
    // characters are parentheses too, and neither is a parenthesized pattern.
    let mut depth = 0_usize;
    let mut quote: Option<char> = None;
    for character in inner.chars() {
        match quote {
            Some(open) => {
                if character == open {
                    quote = None;
                }
            }
            None => match character {
                '\'' | '"' => quote = Some(character),
                '(' | '[' => depth += 1,
                ')' | ']' => match depth {
                    0 => return None,
                    _ => depth -= 1,
                },
                _ => {}
            },
        }
    }
    Some(inner)
}

/// Splits `source` on `separator`, ignoring occurrences inside brackets, parentheses and
/// string literals.
fn split_top_level(source: &str, separator: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0_usize;
    let mut quote: Option<char> = None;
    for character in source.chars() {
        match quote {
            Some(open) => {
                current.push(character);
                if character == open {
                    quote = None;
                }
            }
            None => match character {
                '\'' | '"' => {
                    quote = Some(character);
                    current.push(character);
                }
                '(' | '[' => {
                    depth += 1;
                    current.push(character);
                }
                ')' | ']' => {
                    depth = depth.saturating_sub(1);
                    current.push(character);
                }
                other if other == separator && depth == 0 => {
                    parts.push(std::mem::take(&mut current));
                }
                other => current.push(other),
            },
        }
    }
    parts.push(current);
    parts
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod differential;
