//! Matching a rule's `context` pattern.
//!
//! [ISO/IEC 19757-3](https://www.iso.org/standard/55982.html) makes a rule's `context` an XSLT
//! pattern under the XSLT query bindings, and
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) defines which nodes a
//! selection pattern matches, as [XSLT 2.0 §5.5.3](https://www.w3.org/TR/xslt20/#pattern-semantics)
//! does a pattern: a node *N* matches if evaluating `root(.)//(EE)`, where *EE* is the pattern
//! read as an expression, with a singleton focus based on *N* yields a sequence that includes *N*.
//! What a `context` may contain, and what an error in it means, depends on the binding
//! ([`ContextRules`]):
//!
//! | | default, `xslt`, `xslt1` | `xslt2` | `xslt3` | XPath-only |
//! |---|---|---|---|---|
//! | `current()` | an error | the node being matched | the node being matched | not in scope |
//! | `$variable` | in scope | in scope | in scope | in scope |
//! | a dynamic error matching a node | reported | the node does not match | the node does not match | reported |
//! | a `context` that is `.` followed by predicates | `.` is the root | `.` is the root | a predicate pattern | `.` is the root |
//!
//! The variables in scope are the `let`s of the schema, of the active phase and of the rule's
//! pattern; a rule's own `let`s are evaluated with its context node in focus, so they are not.
//!
//! **Compiled once, as written.** A `context` is compiled as written, once, against the schema's
//! own static context — its namespaces, its default element namespace and the function library
//! the binding gives a context ([`AsWrittenContext`]) — and that compile is where its static
//! errors come from, wherever they stand: a part the rewriting leaves out, such as the `D` of
//! `I except D`, is checked as well as any other. The variables the pattern refers to without
//! binding them itself are read off that compile's syntax tree ([`syntax::free_variables`]); one
//! that names no `let` the context sees is an error, `XPST0008`. Two other static errors do not
//! come from that compile: a `||` outside brackets is an error before it, and a part read as 0.1.2
//! read it, whose value cannot hold a node, is written as 0.1.2 wrote it, and that text may not
//! compile where the context as written does — the `- a` of `- a | b` is written `//- a` — which is
//! then the context's error, as it was 0.1.2's.
//!
//! **Selecting expressions.** The pattern is then rewritten into the selecting expressions of its
//! alternatives, which, evaluated from the root of a tree rooted at a document node, select what
//! `root(.)//(EE)` matches ([`rewrite`]). A *rooted* alternative — one whose first step is `/`, a
//! variable reference or a call to a function such as `id()` that a pattern may start a path with,
//! one whose first token is `.`, which is the root there wherever the syntax tree puts it, or an
//! expression no pattern grammar admits whose value is the same from every node, such as `//a ! b`
//! — selects the same nodes from every node, and is evaluated as written, once. Any other
//! alternative is prefixed with `//`, with `self::` before a leading `document-node()` test, if
//! `//` in front of it applies to the whole of it — a relative path, or a parenthesized
//! expression — and is evaluated from every node of the tree otherwise, as `a => head()` is under
//! XPath 2.0 and later ([`Alternative::EveryNode`]). One whose value cannot hold a node, such as
//! a comparison, matches nothing, and is read as before: as written if it starts with `/` or `.`,
//! after `//` otherwise; and a whole pattern whose value cannot hold a node is read as before,
//! split at every top-level `|`. Which alternative is which is read off the pattern's syntax tree,
//! and for a leading `.` off its first token, so a comment, which may stand wherever white space
//! may, changes nothing.
//!
//! **Each part on its own.** Each part of the rewriting is compiled from its text against the
//! schema's default element namespace and the schema's binding of the prefixes its text writes
//! ([`PatternCompiler::compile_part`]). A syntax tree holds the namespace of each name, not the
//! prefix it was written with, so the namespaces of the names of the subtrees of the pattern the
//! part was taken from ([`rewrite::Shape::namespaces`]) settle the prefix where the schema binds
//! one to the namespace; where it binds several, the XPath parser's report of a prefix it cannot
//! resolve, or the names of a compile against a context that binds each such prefix to a
//! namespace of its own, tell which the text writes. Every binding is the schema's, so the part
//! reads every name as the pattern as written does. Its compiled tree is then checked to have the
//! shape the rewriting gives it, in terms of those subtrees ([`rewrite::Shape`]): should one not,
//! the pattern's text was split where its grammar does not split it, and the whole pattern is
//! matched from every node, as the definition does.
//!
//! **Evaluated once.** An alternative that does not call `current()` selects the same nodes
//! whichever node it is matched against, so its selecting expression is evaluated once, from the
//! root, and every node of the tree it selects matches. An alternative evaluated from every node
//! is evaluated on its own, from one node of the tree after another ([`Plan::select`]). An
//! alternative of several still raises the type error of the union that joins it to the others,
//! `XPTY0004`, if what it selects is not all nodes ([`nodes_of`]).
//!
//! **Set operations.** Under the bindings whose XPath has `union`, `intersect` and `except` —
//! `xslt2`, `xslt3`, `xpath2`, `xpath3` and `xpath31` — an alternative whose outermost operator is
//! one of them is rewritten so that the operator applies to what its operands select from every
//! node, as `root(.)//(EE)` does: each operand of a `union` becomes an alternative of its own, as
//! after `|`, and operands joined by `intersect` and `except` are evaluated together from every
//! node, but for the rooted operands that can be evaluated once, and `I except D` with a rooted `I`
//! and a `D` that starts by going down, which is `I` (see [`PatternCompiler::push_run`]). Such an
//! alternative is not taken apart into steps; one that calls `current()` is matched by the
//! definition. A word is one of these operators only where the XPath parser reads one, which the
//! pattern's syntax tree confirms: in `/ union /*`, a path through an element named `union`, it is
//! not.
//!
//! **Node by node.** Under `xslt2` and `xslt3`, an alternative that calls `current()` is matched
//! one node at a time, and so is one whose single evaluation raised a dynamic error. A path is
//! taken apart into its origin and steps by [`steps::StepMatcher`] and matched right to left, as
//! an XSLT processor matches a pattern: a node is selected by the last step if it passes the
//! step's axis and node test and its predicates, and if the node the axis reaches it from is
//! selected by the steps before — or, for the first step, by the origin. The pattern
//!
//! ```text
//! <rule context="item[count(//item[@k = current()/@k]) &gt; 1]">
//! ```
//!
//! then costs one evaluation of its predicate per `item`, as the same test written as an
//! assertion does, and an error in one `item`'s predicate leaves the other `item`s matching. Any
//! other shape is matched by the definition ([`ByDefinition`]): every node the alternative could
//! select is a candidate, and it matches if the alternative's selecting expression, evaluated from
//! the root with `current()` bound to it, selects it. Under `xslt3`, a `context` that is `.`
//! followed by zero or more predicates — the whole `context`, as XSLT 3.0 §5.5.2 makes a predicate
//! pattern the whole pattern — is a predicate pattern ([`PredicatePattern`]), which matches a node
//! if the predicates, applied to it alone, keep it.
//!
//! **Other trees.** Only nodes of the tree being validated match. A node of another tree — one
//! that a variable holds, parsed by `parse-xml()` or read by `doc()` — is never a candidate for
//! the alternatives matched node by node, and is left out of what one evaluated once selects.
//!
//! **Errors.** "A dynamic error or type error that occurs during the evaluation of a pattern
//! against a particular item has the effect that the item being tested is treated as not matching
//! the pattern" ([XSLT 3.0 §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors)); XSLT 2.0 makes
//! such an error recoverable, with the optional recovery action "to treat the pattern as not
//! matching that node" ([XSLT 2.0 §5.5.4](https://www.w3.org/TR/xslt20/#pattern-errors)), which
//! is the one taken here. Under `xslt2` and `xslt3`, then, such an error drops the node being
//! matched — or, raised by a part of the pattern every node depends on, every node — and nothing
//! is reported. A static error is still reported, and so is `XPDY0130`, an implementation limit,
//! which says nothing about the node. So, under every binding, is the `XPDY0050` of a pattern
//! with an alternative whose selecting expression starts with `/` or `//` at its top level —
//! written in the pattern, or put there by the rewriting — or that is evaluated from every node,
//! on a tree whose root is not a document node: such a tree cannot be matched this way at all
//! ([`rewrite::Part::needs_document_root`]). Any other error is the pattern's own, an `XPDY0050`
//! raised by `treat as` included. Under the other bindings every error is reported, and so is
//! every error in an assertion, `let` or message under every binding.
//!
//! **Cost.** With the exceptions named below, compiling a `context` costs in proportion to its
//! text, whatever the size of the schema: it is compiled as written once, against the schema's
//! static context, which is lent to
//! the compile rather than copied ([`AsWrittenContext`]); each part is compiled against a static
//! context that holds the schema's bindings of the prefixes its text writes, however many prefixes
//! the schema binds, to one namespace or to many; a part that writes prefixes sharing a namespace
//! with others costs a compile of its text for each the parser reports, and one more against a
//! context lent to it that shows the rest — but prefixes of XML Schema's namespace and prefixes a
//! function reference is written through are found only by reports, so a part that writes many of
//! them costs a compile of its text for each, and binding every prefix of such a namespace at once,
//! which spares that, copies over the whole schema at most four times the prefixes it declares
//! ([`PatternCompiler::compile_part`]); what the parts of a pattern's contexts compile against is
//! made once for the schema and shared ([`RuleContextScope`]); and the syntax trees of the parts
//! are read off the pattern's own. No syntax tree is copied, and none is compared or taken apart
//! further than a fixed depth (see [`syntax::MAX_DEPTH`]); the XPath parser itself follows a
//! pattern's nesting on the native stack (see the crate documentation).
//!
//! A node that an earlier rule of the same pattern matches is not tested again by an alternative
//! matched node by node: a node goes to the first rule of the pattern whose context matches it
//! (see [`crate::validate`]), so a later rule's verdict on it cannot change the report.

#[cfg(test)]
mod counted;
#[cfg(test)]
mod differential;
mod rewrite;
mod steps;
mod syntax;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::ops::Deref;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use oxixml_infoset::{Axis, ExpandedName, NodeKind, NodeRef, XdmNode, descendant_or_self};
use oxixml_xpath::ast::{AxisStep, BinaryOp, Expr, NodeTest};
use oxixml_xpath::{
    CompiledXPath, DynamicContext, Focus, StaticContext, UnknownFunctionFallback, XPath,
    XPathError, XPathErrorCode, XPathVersion, XSD_NAMESPACE, XpathValue,
};

use crate::current;
use crate::error::{SchematronError, SchematronResult};
use rewrite::{Edit, Evaluation, EveryNode, Part, Shape};
use steps::StepMatcher;

/// How a schema's query binding reads a rule's `context`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ContextRules {
    /// An XPath-only binding: the context is an XPath expression whose nodes are selected from the
    /// document root. There is no `current()`, the variables in scope may be referred to, and an
    /// error is reported.
    XPath,
    /// An XSLT 1.0 binding — the default, `xslt`, `xslt1` or a name read as `xslt`: the context is
    /// an XSLT 1.0 pattern. Calling `current()` is an error there
    /// ([XSLT 1.0 §12.4](https://www.w3.org/TR/1999/REC-xslt-19991116#misc-func)), the variables
    /// in scope may be referred to (see [`crate::compile`]), and XSLT 1.0 says nothing to make an
    /// error in a pattern anything but an error. Holds the binding as the error messages name it.
    Xslt1(String),
    /// `xslt2`: an XSLT 2.0 pattern. `current()` is the node being matched, the variables in scope
    /// may be referred to, and a dynamic error raised while matching a node means the node does
    /// not match.
    Xslt2,
    /// `xslt3`: as [`ContextRules::Xslt2`], and a context that is `.` followed by predicates is a
    /// predicate pattern.
    Xslt3,
}

impl ContextRules {
    /// Whether a context may call `current()`, as the node being matched.
    pub(crate) fn offers_current(&self) -> bool {
        matches!(self, Self::Xslt2 | Self::Xslt3)
    }

    fn errors(&self) -> PatternErrors {
        if self.offers_current() {
            PatternErrors::MeanNoMatch
        } else {
            PatternErrors::Reported
        }
    }
}

/// What a dynamic error raised while a context is matched against a node means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatternErrors {
    /// It is reported, and the validation fails.
    Reported,
    /// The node does not match ([XSLT 3.0 §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors)).
    MeanNoMatch,
}

/// A compiled part of a rule's `context`, shared rather than copied.
///
/// A syntax tree nests as deep as the text of the pattern lets it, and copying one, comparing it
/// or printing it as the tree derives those follows that nesting on the native stack, so every
/// compiled part a matcher keeps is held behind an [`Arc`], and printed as its text.
#[derive(Clone)]
pub(super) struct Expression(Arc<CompiledXPath>);

impl Expression {
    fn new(compiled: CompiledXPath) -> Self {
        Self(Arc::new(compiled))
    }
}

impl Deref for Expression {
    type Target = CompiledXPath;

    fn deref(&self) -> &CompiledXPath {
        &self.0
    }
}

impl fmt::Debug for Expression {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Expression")
            .field(&self.0.expression())
            .finish()
    }
}

/// A rule's compiled `context`.
#[derive(Debug, Clone)]
pub(crate) struct RuleContext {
    alternatives: Vec<Alternative>,
    errors: PatternErrors,
    /// Whether the pattern has several alternatives, each then an operand of a union, whose
    /// value XPath requires to hold nodes only (see [`nodes_of`]).
    union: bool,
    /// Whether the pattern can be matched only on a tree rooted at a document node: whether one
    /// of its parts needs one (see [`Part::needs_document_root`]).
    needs_document_root: bool,
    /// The names of the variables the pattern refers to without binding them itself (see
    /// [`syntax::free_variables`]), each once.
    variables: Vec<String>,
}

/// One alternative of a [`RuleContext`]: one part of its selecting expression.
#[derive(Debug, Clone)]
enum Alternative {
    /// Evaluated once, from the document root.
    Selecting {
        expression: Expression,
        /// How its nodes are matched one at a time when that evaluation raises a dynamic error
        /// that means no match: `None` where errors are reported.
        fallback: Option<Box<Fallback>>,
    },
    /// Evaluated from every node of the tree (see [`rewrite::EveryNode`]).
    EveryNode { plan: Plan },
    /// An alternative matched one node at a time.
    NodeByNode { matcher: NodeByNode },
}

/// How the nodes of an [`Alternative::Selecting`] are matched one at a time once its single
/// evaluation has raised a dynamic error that means no match: by a [`StepMatcher`], made when
/// first needed — `None` when the alternative is not a path one takes apart, and the evaluation
/// then raises the same error whichever node is matched, so no node matches.
#[derive(Debug, Clone)]
struct Fallback {
    /// The alternative's selecting expression, as text.
    text: String,
    scope: RuleContextScope,
    version: XPathVersion,
    rules: ContextRules,
    steps: OnceLock<Option<StepMatcher>>,
}

impl Fallback {
    /// The matcher, made the first time it is asked for, for `expression`, the alternative's
    /// selecting expression compiled.
    fn steps(&self, expression: &Expression) -> Option<&StepMatcher> {
        self.steps
            .get_or_init(|| {
                let compiler = PatternCompiler {
                    scope: &self.scope,
                    version: self.version,
                    rules: &self.rules,
                };
                StepMatcher::build(&self.text, expression, &compiler)
            })
            .as_ref()
    }
}

/// How an alternative matched one node at a time is matched.
#[derive(Debug, Clone)]
enum NodeByNode {
    /// See [`StepMatcher`].
    Steps(StepMatcher),
    /// See [`PredicatePattern`].
    Predicate(PredicatePattern),
    /// See [`ByDefinition`].
    ByDefinition(ByDefinition),
}

/// An XSLT 3.0 predicate pattern: a whole `context` that is `.` followed by zero or more
/// predicates.
///
/// "If the pattern is a PredicatePattern PP, then it matches an item J if the XPath expression
/// taking the same form as PP returns a non-empty sequence when evaluated with a singleton focus
/// based on J" ([XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics)). Every node
/// of the document is a candidate but a namespace node — no Schematron implementation visits one
/// for a pattern that does not reach it through the namespace axis, and `.` would otherwise fire
/// on every in-scope namespace of every element, `xml` included.
#[derive(Debug, Clone)]
struct PredicatePattern {
    expression: Expression,
    /// Whether the pattern is `.` alone, which matches every candidate.
    every_node: bool,
}

/// An alternative matched by the definition: once per candidate node, from the root, with
/// `current()` bound to the candidate.
#[derive(Debug, Clone)]
struct ByDefinition {
    /// What the alternative selects.
    selection: Selection,
    /// The axis and node test of a step every node the alternative selects passes (see
    /// [`syntax::last_step`]); `None` when there is none.
    last_step: Option<(Axis, NodeTest)>,
}

/// What an alternative matched by the definition selects, from the root.
#[derive(Debug, Clone)]
enum Selection {
    /// Its selecting expression, evaluated once.
    Expression(Expression),
    /// See [`Plan`].
    EveryNode(Plan),
}

/// A part evaluated from every node of the tree, compiled (see [`rewrite::EveryNode`]).
#[derive(Debug, Clone)]
struct Plan {
    left: Option<Expression>,
    body: Expression,
    right: Vec<(BinaryOp, Expression)>,
}

/// What a prefix that shares its namespace with another prefix of the schema is bound to in the
/// context that shows which of them a text writes ([`SchemaScope::reveal`]): the prefix itself,
/// after a character that no namespace name of a schema can hold, as XML does not allow it.
const REVEALED: char = '\u{0}';

/// How many prefixes the compiles of one part may report unbound, one after another, before the
/// part is compiled against [`SchemaScope::reveal`]'s context to find the others at once.
const FEW_UNBOUND: usize = 2;

/// How many times, whatever the number of a schema's parts, [`SchemaScope::reveal`]'s context may
/// be made for it — once, and again after a compile that failed took it — and how many times the
/// prefixes the schema binds beyond [`SchemaScope::part_base`] may be copied, all together, into
/// the contexts parts get with every prefix of the namespaces they share
/// ([`SchemaScope::sharing`]): a part keeps the context it is compiled against, so that context
/// cannot be lent to it and taken back.
const SCHEMA_COPIES: usize = 4;

/// What the parts of a schema's rule `context`s compile against, made once for the schema and
/// shared by the [`RuleContextScope`] of every pattern.
#[derive(Debug)]
pub(crate) struct SchemaScope {
    /// What a part of a context compiles against before the schema's bindings of the prefixes it
    /// writes are added ([`PatternCompiler::compile_part`]): the function library the binding
    /// gives a context, the schema's default element namespace, the schema's binding of each
    /// prefix every XPath expression has — `xs`, `fn`, `math` and the others, which a schema may
    /// bind to other namespaces — and any variable allowed, since whether one is in scope is
    /// checked once, on the context as written.
    part_base: StaticContext,
    /// For each namespace, the prefixes the schema binds to it that `part_base` does not.
    others: HashMap<String, Vec<String>>,
    /// The namespace the schema binds each prefix to.
    bindings: HashMap<String, String>,
    /// Whether two prefixes among `others` share a namespace other than XML Schema's, so that the
    /// names of a part's syntax tree cannot say which of them its text writes and
    /// [`Self::reveal`] can.
    shared: bool,
    /// While it is not lent to a compile ([`Self::reveal`]): `part_base` with each prefix among
    /// `others` bound — one that shares a namespace other than XML Schema's with another to a
    /// namespace of its own ([`REVEALED`]), any other one as the schema binds it — and a call to
    /// a function that is not in scope taken as declared, so that a call through such a prefix
    /// compiles there too. It is made when first needed, and only a schema with `shared` prefixes
    /// needs it.
    revealing: Mutex<Option<StaticContext>>,
    /// How many more times `revealing` may be made: [`SCHEMA_COPIES`] in all.
    builds: AtomicUsize,
    /// How many more of the prefixes among `others` may be copied into contexts parts keep, with
    /// every prefix of the namespaces they share: [`SCHEMA_COPIES`] times their number in all.
    copies: AtomicUsize,
    /// The names of the schema's and the active phase's `let`s.
    globals: HashSet<String>,
}

impl SchemaScope {
    /// The scope of a schema whose rule contexts compile as written against `schema`, which is
    /// `bare` — the plain function library under the binding, with `fn:current#0` if it offers
    /// it — with the schema's namespaces; `globals` are the names of the schema's and the active
    /// phase's `let`s.
    pub(crate) fn new(
        schema: &StaticContext,
        bare: StaticContext,
        globals: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut part_base = bare;
        if let Some(uri) = schema.default_element_namespace() {
            part_base = part_base.with_default_element_namespace(uri);
        }
        let rebound: Vec<(String, String)> = part_base
            .namespaces()
            .filter_map(|(prefix, uri)| {
                schema
                    .namespace(prefix)
                    .filter(|bound| *bound != uri)
                    .map(|bound| (prefix.to_owned(), bound.to_owned()))
            })
            .collect();
        for (prefix, uri) in rebound {
            part_base = part_base.with_namespace(prefix, uri);
        }
        let mut others: HashMap<String, Vec<String>> = HashMap::new();
        let mut bindings = HashMap::new();
        for (prefix, uri) in schema.namespaces() {
            if part_base.namespace(prefix) != Some(uri) {
                others
                    .entry(uri.to_owned())
                    .or_default()
                    .push(prefix.to_owned());
            }
            bindings.insert(prefix.to_owned(), uri.to_owned());
        }
        let shared = others
            .iter()
            .any(|(uri, prefixes)| prefixes.len() > 1 && uri != XSD_NAMESPACE);
        let count: usize = others.values().map(Vec::len).sum();
        Self {
            part_base: part_base.with_undeclared_variables(),
            others,
            bindings,
            shared,
            revealing: Mutex::new(None),
            builds: AtomicUsize::new(SCHEMA_COPIES),
            copies: AtomicUsize::new(SCHEMA_COPIES * count.max(1)),
            globals: globals.into_iter().collect(),
        }
    }

    /// Whether `count` more of `budget` may be spent, which is then taken from it.
    fn spend(budget: &AtomicUsize, count: usize) -> bool {
        budget
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(count)
            })
            .is_ok()
    }

    /// Whether `count` more prefixes may be copied into a context a part keeps (see
    /// [`Self::copies`]), which are then counted.
    fn copy(&self, count: usize) -> bool {
        Self::spend(&self.copies, count)
    }

    /// The schema's binding of each prefix among `others` that is the only one the schema binds
    /// to a namespace in `names`: of a namespace that several share, the names cannot say which
    /// prefix wrote them.
    fn settled<'s>(&'s self, names: &BTreeSet<String>) -> BTreeMap<&'s str, &'s str> {
        let mut bound = BTreeMap::new();
        for name in names {
            if let Some((uri, prefixes)) = self.others.get_key_value(name.as_str()) {
                if let [prefix] = prefixes.as_slice() {
                    bound.insert(prefix.as_str(), uri.as_str());
                }
            }
        }
        bound
    }

    /// `part_base` with the bindings `bound`, each the schema's.
    fn part_context(&self, bound: &BTreeMap<&str, &str>) -> StaticContext {
        #[cfg(test)]
        counted::copied(self.part_base.namespaces().count() + bound.len());
        bound
            .iter()
            .fold(self.part_base.clone(), |context, (prefix, uri)| {
                context.with_namespace(*prefix, *uri)
            })
    }

    /// The schema's binding of the prefix that `error`, an `XPST0081` the XPath parser raised,
    /// reports unbound: it names the prefix it could not resolve as "the namespace prefix `p` is
    /// not bound".
    fn reported<'s>(&'s self, error: &XPathError) -> Option<(&'s str, &'s str)> {
        let message = error.message();
        let start = message.find('`')? + 1;
        let length = message.get(start..)?.find('`')?;
        let prefix = message.get(start..start + length)?;
        self.bindings
            .get_key_value(prefix)
            .map(|(prefix, uri)| (prefix.as_str(), uri.as_str()))
    }

    /// The schema's binding of each prefix that `text` writes and that shares a namespace other
    /// than XML Schema's with another prefix: `text` compiled under `version` against a context
    /// that binds each such prefix to a namespace of its own and every other prefix as the schema
    /// does, whose names then say which of those prefixes wrote them. The context is lent to the
    /// compile and taken back, so that it is made for the schema, not for each text. `None` when
    /// the schema has no such prefixes, when `text` does not compile there — a function reference
    /// or partial application through such a prefix does not, and a compile that fails takes the
    /// context with it — or when it would have to be made more often than [`Self::builds`] allows.
    fn reveal<'s>(&'s self, text: &str, version: XPathVersion) -> Option<Vec<(&'s str, &'s str)>> {
        if !self.shared {
            return None;
        }
        let lent = self.revealing.lock().ok().and_then(|mut slot| slot.take());
        let context = match lent {
            Some(context) => context,
            None if Self::spend(&self.builds, 1) => self.revealing_context(),
            None => return None,
        };
        #[cfg(test)]
        counted::compiled(text.len());
        let compiled = XPath::compile(text, version, context).ok()?;
        let mut names = BTreeSet::new();
        syntax::namespaces_in(compiled.syntax_tree(), &mut names);
        let found = names
            .iter()
            .filter_map(|name| name.strip_prefix(REVEALED))
            .filter_map(|prefix| self.bindings.get_key_value(prefix))
            .map(|(prefix, uri)| (prefix.as_str(), uri.as_str()))
            .collect();
        let shared = Arc::clone(compiled.static_context());
        drop(compiled);
        if let (Ok(context), Ok(mut slot)) = (Arc::try_unwrap(shared), self.revealing.lock()) {
            if slot.is_none() {
                *slot = Some(context);
            }
        }
        Some(found)
    }

    /// How many prefixes among `others` share a namespace in `names` with another.
    fn sharing_count(&self, names: &BTreeSet<String>) -> usize {
        names
            .iter()
            .filter_map(|name| self.others.get(name.as_str()))
            .filter(|prefixes| prefixes.len() > 1)
            .map(Vec::len)
            .sum()
    }

    /// Every prefix among `others` that shares a namespace in `names` with another, with the
    /// schema's binding of it.
    fn sharing<'s>(&'s self, names: &BTreeSet<String>) -> Vec<(&'s str, &'s str)> {
        names
            .iter()
            .filter_map(|name| self.others.get_key_value(name.as_str()))
            .filter(|(_, prefixes)| prefixes.len() > 1)
            .flat_map(|(uri, prefixes)| {
                prefixes
                    .iter()
                    .map(move |prefix| (prefix.as_str(), uri.as_str()))
            })
            .collect()
    }

    /// The context [`Self::reveal`] compiles against (see [`Self::revealing`]).
    fn revealing_context(&self) -> StaticContext {
        let taken: UnknownFunctionFallback = Arc::new(|_: &ExpandedName, _: usize| {
            Some(XPathError::new(
                XPathErrorCode::Xpst0017,
                "a call taken as declared, to read which prefixes a text writes",
            ))
        });
        let mut context = self.part_base.clone().with_unknown_function_fallback(taken);
        for (uri, prefixes) in &self.others {
            let shares = prefixes.len() > 1 && uri != XSD_NAMESPACE;
            for prefix in prefixes {
                context = if shares {
                    context.with_namespace(prefix.clone(), format!("{REVEALED}{prefix}"))
                } else {
                    context.with_namespace(prefix.clone(), uri.clone())
                };
            }
        }
        #[cfg(test)]
        counted::copied(context.namespaces().count());
        context
    }
}

/// What the `context`s of one pattern's rules compile against: the schema's [`SchemaScope`],
/// shared, and the names of the pattern's own `let`s, which its rules' contexts may refer to
/// beside those of the schema and of the active phase.
///
/// It is made once for the pattern, and copying it copies no static context.
#[derive(Debug, Clone)]
pub(crate) struct RuleContextScope {
    schema: Arc<SchemaScope>,
    pattern: Arc<HashSet<String>>,
}

impl RuleContextScope {
    /// The scope of a pattern of the schema whose scope is `schema`, whose `let`s are named
    /// `pattern`.
    pub(crate) fn new(schema: Arc<SchemaScope>, pattern: impl IntoIterator<Item = String>) -> Self {
        Self {
            schema,
            pattern: Arc::new(pattern.into_iter().collect()),
        }
    }

    /// Whether a rule's `context` sees a `let` named `name`.
    fn sees(&self, name: &str) -> bool {
        self.schema.globals.contains(name) || self.pattern.contains(name)
    }
}

/// The static context a rule's `context` is compiled against as written: the schema's own — its
/// namespaces, its default element namespace and the function library the binding gives a
/// context — with any variable allowed, since the variables a context refers to are checked on
/// its syntax tree (see [`compile_rule_context`]).
///
/// The context is lent to each compile and taken back from the compiled expression once that is
/// done with, rather than copied for each, so what compiling a `context` copies is in proportion
/// to its text however many namespaces the schema binds.
pub(crate) struct AsWrittenContext {
    /// The context as the schema has it, no variable declared.
    schema: StaticContext,
    /// The same with any variable allowed, while it is not lent.
    lent: Option<StaticContext>,
}

impl AsWrittenContext {
    /// The context for a schema whose rule contexts see `schema`.
    pub(crate) fn new(schema: StaticContext) -> Self {
        let lent = Some(schema.clone().with_undeclared_variables());
        Self { schema, lent }
    }

    /// `source` compiled against the context, lent to the compile.
    fn compile(
        &mut self,
        source: &str,
        version: XPathVersion,
    ) -> Result<CompiledXPath, XPathError> {
        let context = self.lent.take().unwrap_or_else(|| {
            #[cfg(test)]
            counted::copied(self.schema.namespaces().count());
            self.schema.clone().with_undeclared_variables()
        });
        #[cfg(test)]
        counted::compiled(source.len());
        XPath::compile(source, version, context)
    }

    /// Takes the context back from `compiled`, which [`Self::compile`] made: once `compiled` is
    /// dropped, nothing else holds it. Should something still hold it, the next compile is given
    /// a copy.
    fn give_back(&mut self, compiled: CompiledXPath) {
        let shared = Arc::clone(compiled.static_context());
        drop(compiled);
        if let Ok(context) = Arc::try_unwrap(shared) {
            self.lent = Some(context);
        }
    }
}

/// Compiles a rule's `context` attribute, `source`, against `scope`, as written against the
/// schema's static context, `as_written`.
///
/// The pattern is compiled once, as written, against the schema's own static context, and that
/// compile is the source of its static errors, wherever they stand — in a part of the pattern the
/// rewriting leaves out, such as the `D` of `I except D`, too — but for two: a `||` at its top
/// level, which is an error before it is compiled ([`concatenation_error`]), and the text 0.1.2
/// wrote for a part it reads as 0.1.2 did, which may not compile, as `//- a` for the `- a` of
/// `- a | b` does not: that is then the pattern's error, as it was 0.1.2's. A variable it refers
/// to without binding it itself must name a `let` the context sees
/// ([`PatternCompiler::rule_context`]). It is then rewritten into the selecting expressions of
/// its alternatives ([`PatternCompiler::selecting_parts`]), read off that compile's syntax tree,
/// and each is compiled on its own ([`PatternCompiler::alternatives`]).
///
/// # Errors
///
/// [`SchematronError::XPath`] when the pattern does not compile — including, under an XSLT 1.0
/// binding, the `XPST0017` of a pattern that calls `current()`, and under any binding the
/// `XPST0008` of a variable not in scope.
pub(crate) fn compile_rule_context(
    source: &str,
    scope: &RuleContextScope,
    as_written: &mut AsWrittenContext,
    version: XPathVersion,
    rules: &ContextRules,
) -> SchematronResult<RuleContext> {
    if let Some(offset) = syntax::top_level_concatenation(source) {
        return Err(rejected(source, concatenation_error(offset)));
    }
    let compiler = PatternCompiler {
        scope,
        version,
        rules,
    };
    let whole = match as_written.compile(source, version) {
        Ok(whole) => whole,
        Err(failure) => {
            return Err(rejected(
                source,
                compiler.explained(source, failure, as_written),
            ));
        }
    };
    let compiled = compiler.rule_context(source, whole.syntax_tree(), as_written);
    as_written.give_back(whole);
    compiled
}

/// The error for `error`, raised by compiling `expression`, a rule's `context` or a part of it.
fn rejected(expression: &str, error: XPathError) -> SchematronError {
    SchematronError::XPath {
        expression: expression.to_owned(),
        source: Box::new(error),
    }
}

/// The error for a `||` at byte offset `offset` of a rule's `context`, outside every bracket.
///
/// The alternatives of a pattern are separated by `|`, and two with nothing between them are an
/// error under every binding. XPath 3.0 reads `||` as string concatenation, which selects no node
/// and is in no pattern grammar; a `context` that has one where an alternative could end has
/// always been rejected, under every binding, and still is.
fn concatenation_error(offset: usize) -> XPathError {
    XPathError::new(
        XPathErrorCode::Xpst0003,
        "`||` in a rule context: the alternatives of a pattern are separated by `|`, and string \
         concatenation, which selects no node, is in no pattern grammar",
    )
    .at(offset)
}

/// The selecting expression of a whole pattern: the selecting expressions of its `parts`, joined
/// by `|`.
fn joined_parts(parts: &[Part<'_>]) -> String {
    let texts: Vec<&str> = parts.iter().map(|part| part.text.as_str()).collect();
    texts.join(" | ")
}

/// The selecting expression of the pattern `source` under the `xslt3` binding, rewritten without a
/// schema, as a schema that binds each prefix the pattern writes to a namespace of its own would
/// have it rewritten: by the same rewriting, with each part checked to have the shape the
/// rewriting gives it, as a schema's is (see [`compile_rule_context`]) — all at once, in the one
/// compile of the text returned ([`PatternCompiler::joined_conforms`]), and one by one should
/// that compile not read them. Every variable and every function the pattern calls is taken as
/// declared. See [`crate::compile::context_selecting_expression`].
///
/// The prefixes bound are those a scan of the text proposes ([`syntax::prefixes`]) and any the
/// XPath parser then finds unbound, at the offset of the name it was written in. A pattern that
/// still does not compile is split at its top-level `|` and left as written.
pub(crate) fn standalone_selecting_expression(source: &str) -> String {
    let bare = current::with_current(StaticContext::new().with_unknown_function_fallback(
        Arc::new(|name: &ExpandedName, _arity: usize| {
            Some(XPathError::new(
                XPathErrorCode::Xpst0017,
                format!("`{name}` is only taken as declared, to read the pattern"),
            ))
        }),
    ));
    let mut schema = bare.clone();
    for prefix in syntax::prefixes(source) {
        if schema.namespace(prefix).is_none() {
            schema = schema.with_namespace(prefix, format!("urn:x-prefix:{prefix}"));
        }
    }
    let whole = loop {
        match XPath::compile(
            source,
            XPathVersion::XPath30,
            schema.clone().with_undeclared_variables(),
        ) {
            Ok(whole) => break Some(whole),
            Err(error) if error.code() == Some(XPathErrorCode::Xpst0081) => {
                match error
                    .offset()
                    .and_then(|offset| syntax::prefix_at(source, offset))
                {
                    Some(prefix) if schema.namespace(prefix).is_none() => {
                        schema = schema.with_namespace(prefix, format!("urn:x-prefix:{prefix}"));
                    }
                    _ => break None,
                }
            }
            Err(_) => break None,
        }
    };
    let Some(whole) = whole else {
        return syntax::split_alternatives(source).map_or_else(
            || source.trim().to_owned(),
            |pieces| {
                pieces
                    .iter()
                    .map(|piece| piece.trim())
                    .collect::<Vec<_>>()
                    .join(" | ")
            },
        );
    };
    let scope = RuleContextScope::new(Arc::new(SchemaScope::new(&schema, bare, [])), []);
    let compiler = PatternCompiler {
        scope: &scope,
        version: XPathVersion::XPath30,
        rules: &ContextRules::Xslt3,
    };
    let tree = whole.syntax_tree();
    let parts = compiler.selecting_parts(source, tree);
    let joined = joined_parts(&parts);
    if compiler.joined_conforms(&joined, &parts, schema.with_undeclared_variables()) {
        return joined;
    }
    if matches!(compiler.alternatives(&parts, true), Err(Unsettled::Misread)) {
        return joined_parts(&[compiler.whole_part(source, tree)]);
    }
    joined
}

/// The error for a pattern that calls `current()` under an XSLT 1.0 binding.
///
/// XSLT 1.0 names no error codes. The code is the one the pattern's static context already
/// produced — `XPST0017`, a function that is not in scope, which is what `current()` is in an
/// XSLT 1.0 pattern and what it is everywhere under the XPath-only bindings — so only the message
/// changes, to say why, and the offset of the call is kept.
fn current_forbidden_in_pattern(binding: &str, failure: &XPathError) -> XPathError {
    let error = XPathError::new(
        XPathErrorCode::Xpst0017,
        format!(
            "`current()` may not be called in a rule context under the {binding} query binding: \
             the context is an XSLT 1.0 pattern there, and XSLT 1.0 §12.4 makes it an error to \
             use the current function in a pattern (the `xslt2` and `xslt3` bindings allow it, \
             as the node being matched)"
        ),
    );
    match failure.offset() {
        Some(offset) => error.at(offset),
        None => error,
    }
}

/// `error`, the `XPST0008` of a variable that is not in scope for a rule's context, with a message
/// saying which variables a context sees.
fn variable_not_in_scope(error: &XPathError) -> XPathError {
    let explained = XPathError::new(
        XPathErrorCode::Xpst0008,
        format!(
            "{}: a rule context sees the `let`s of the schema, of the active phase and of its \
             pattern, but not those of its rule, which are evaluated with the rule's context \
             node in focus",
            error.message()
        ),
    );
    match error.offset() {
        Some(offset) => explained.at(offset),
        None => explained,
    }
}

/// Why the parts of a pattern did not all compile to alternatives.
enum Unsettled {
    /// A part does not compile to the shape the rewriting gives it, or does not compile when it
    /// should: the text was split where the grammar does not split it.
    Misread,
    /// A part that may fail to compile, read as before, does not: the pattern's own error, with
    /// the text that raised it.
    Rejected(String, Box<XPathError>),
}

/// Compiles a rule's `context` and the parts of it that are matched on their own.
struct PatternCompiler<'a> {
    /// See [`compile_rule_context`].
    scope: &'a RuleContextScope,
    version: XPathVersion,
    rules: &'a ContextRules,
}

impl PatternCompiler<'_> {
    /// `failure`, raised by compiling the pattern `source` as written — with a message saying why
    /// for a call to `current()` under an XSLT 1.0 binding, where the pattern compiles with
    /// `current()` in scope.
    fn explained(
        &self,
        source: &str,
        failure: XPathError,
        as_written: &AsWrittenContext,
    ) -> XPathError {
        if failure.code() == Some(XPathErrorCode::Xpst0017) {
            if let ContextRules::Xslt1(binding) = self.rules {
                let with_current =
                    current::with_current(as_written.schema.clone()).with_undeclared_variables();
                if XPath::compile(source, self.version, with_current).is_ok() {
                    return current_forbidden_in_pattern(binding, &failure);
                }
            }
        }
        failure
    }

    /// The pattern `source`, whose syntax tree as written is `tree`, compiled to a [`RuleContext`].
    ///
    /// A variable the pattern refers to without binding it itself ([`syntax::free_variables`])
    /// must name a `let` the context sees, or the pattern is rejected with `XPST0008`. Each part
    /// of its rewriting is then compiled; should one not have the shape the rewriting gives it,
    /// the pattern is matched whole, from every node, as the definition matches it
    /// ([`PatternCompiler::whole_part`]).
    fn rule_context(
        &self,
        source: &str,
        tree: &Expr,
        as_written: &AsWrittenContext,
    ) -> SchematronResult<RuleContext> {
        let free = syntax::free_variables(tree);
        if let Some(&missing) = free
            .iter()
            .find(|name| name.namespace().is_some() || !self.scope.sees(name.local_name()))
        {
            return Err(rejected(
                source,
                self.variable_error(source, &free, missing, as_written),
            ));
        }
        let variables: Vec<String> = free
            .iter()
            .map(|name| name.local_name().to_owned())
            .collect();
        let errors = self.rules.errors();
        // A predicate pattern is a whole pattern, never one alternative of a union.
        if errors == PatternErrors::MeanNoMatch
            && *self.rules == ContextRules::Xslt3
            && syntax::is_predicate_pattern(source, tree)
        {
            let expression = self
                .compile_shaped(
                    source.trim(),
                    &Shape::Edited(tree, Edit::AsWritten),
                    false,
                    true,
                )
                .map_err(|unsettled| unsettled.into_error(source))?;
            return Ok(RuleContext {
                alternatives: vec![Alternative::NodeByNode {
                    matcher: NodeByNode::Predicate(PredicatePattern::new(expression)),
                }],
                errors,
                union: false,
                needs_document_root: false,
                variables,
            });
        }
        let mut parts = self.selecting_parts(source, tree);
        let alternatives = match self.alternatives(&parts, true) {
            Ok(alternatives) => alternatives,
            Err(Unsettled::Rejected(text, error)) => return Err(rejected(&text, *error)),
            Err(Unsettled::Misread) => {
                parts = vec![self.whole_part(source, tree)];
                self.alternatives(&parts, false)
                    .map_err(|unsettled| unsettled.into_error(source))?
            }
        };
        Ok(RuleContext {
            alternatives,
            errors,
            union: parts.len() > 1,
            needs_document_root: parts.iter().any(|part| part.needs_document_root),
            variables,
        })
    }

    /// The `XPST0008` of `missing`, a variable the pattern `source` refers to without binding it
    /// itself and that names no `let` the context sees: the error the pattern, compiled as written
    /// with only the variables in scope among `free` declared, raises — with a message saying
    /// which `let`s a context sees.
    fn variable_error(
        &self,
        source: &str,
        free: &[&ExpandedName],
        missing: &ExpandedName,
        as_written: &AsWrittenContext,
    ) -> XPathError {
        let strict = free
            .iter()
            .filter(|name| name.namespace().is_none() && self.scope.sees(name.local_name()))
            .fold(as_written.schema.clone(), |context, name| {
                context.with_variable(name.local_name())
            });
        match XPath::compile(source, self.version, strict) {
            Err(error) if error.code() == Some(XPathErrorCode::Xpst0008) => {
                variable_not_in_scope(&error)
            }
            _ => variable_not_in_scope(&XPathError::new(
                XPathErrorCode::Xpst0008,
                format!("the variable `${}` is not declared", missing.local_name()),
            )),
        }
    }

    /// `text`, a part of a pattern whose names are in the namespaces `names`, compiled against
    /// [`SchemaScope::part_base`] with the schema's binding of each prefix the part writes.
    ///
    /// A part's syntax tree holds the namespace of each name, not the prefix it was written with.
    /// Where the schema binds one prefix to a namespace in `names`, that is the prefix, and it is
    /// bound from the start ([`SchemaScope::settled`]). Where it binds several, the XPath parser
    /// says which: it reports a prefix of the text that is not bound, `XPST0081`, naming it, and
    /// the part is compiled again with the schema's binding of that prefix added. From the second
    /// such report on, once the reports have taken as much text as there are prefixes of the
    /// namespaces in `names` that several share, all of those are bound at once
    /// ([`SchemaScope::sharing`]) — while the schema's budget of such copies lasts
    /// ([`SchemaScope::copy`]): all the parts of a schema together copy that way at most
    /// [`SCHEMA_COPIES`] times the prefixes it declares. Otherwise, at the second report, the text
    /// is compiled once against a context made for the schema and lent, which binds each prefix
    /// sharing a namespace with another to a namespace of its own, so that its names show every
    /// such prefix the text writes at once ([`SchemaScope::reveal`]) — but for those of XML
    /// Schema's namespace, as a type name in any other namespace does not compile, and those a
    /// function reference or partial application is written through, which do not compile there
    /// either: those are found one report at a time. Every binding the part sees is the schema's,
    /// so it reads each name as the pattern as written does; what its static context holds is in
    /// proportion to its own text, but for the budgeted copies, and what it costs is one compile of
    /// its text for each prefix the parser reports.
    fn compile_part(
        &self,
        text: &str,
        names: &BTreeSet<String>,
    ) -> Result<CompiledXPath, XPathError> {
        let schema = &self.scope.schema;
        let mut bound = schema.settled(names);
        let mut reported = 0usize;
        // How many prefixes binding all of those of the namespaces `names` shares would add.
        let mut sharing = Some(schema.sharing_count(names));
        loop {
            #[cfg(test)]
            counted::compiled(text.len());
            let error = match XPath::compile(text, self.version, schema.part_context(&bound)) {
                Err(error) if error.code() == Some(XPathErrorCode::Xpst0081) => error,
                compiled => return compiled,
            };
            // A prefix the schema does not bind, or one bound already, cannot be bound now: the
            // error is the part's own.
            let Some((prefix, uri)) = schema
                .reported(&error)
                .filter(|(prefix, _)| !bound.contains_key(prefix))
            else {
                return Err(error);
            };
            bound.insert(prefix, uri);
            reported += 1;
            if reported < FEW_UNBOUND {
                continue;
            }
            // Binding every prefix of the shared namespaces, where the reports have already cost
            // as much and the schema's budget allows it; otherwise, once, the revealing compile.
            if let Some(count) = sharing.filter(|count| reported * text.len() >= *count) {
                sharing = None;
                if schema.copy(count) {
                    bound.extend(schema.sharing(names));
                    continue;
                }
            }
            if reported == FEW_UNBOUND {
                bound.extend(schema.reveal(text, self.version).unwrap_or_default());
            }
        }
    }

    /// `text`, a piece of a part of a pattern whose syntax tree should be `tree`, compiled with
    /// the schema's binding of the prefixes it writes, the namespaces of `tree`'s names settling
    /// those they can (see [`Self::compile_part`]). A piece taken from text that does not hold
    /// that tree compiles to another, or fails, and is then not taken apart.
    pub(super) fn compile_for(&self, text: &str, tree: &Expr) -> Result<CompiledXPath, XPathError> {
        let mut names = BTreeSet::new();
        syntax::namespaces_in(tree, &mut names);
        self.compile_part(text, &names)
    }

    /// The same for a piece that should be the axis step `step`.
    pub(super) fn compile_for_step(
        &self,
        text: &str,
        step: &AxisStep,
    ) -> Result<CompiledXPath, XPathError> {
        let mut names = BTreeSet::new();
        syntax::namespaces_in_step(step, &mut names);
        self.compile_part(text, &names)
    }

    /// `text`, a part of a pattern of the shape `shape`, compiled with the schema's binding of the
    /// prefixes it writes ([`Self::compile_part`]) — and, when `check` says so, checked to have
    /// that shape. A part that does not
    /// compile, or has another shape, was misread, but for one that may fail to compile, as one
    /// read as before may (`may_fail`), whose error is the pattern's.
    fn compile_shaped(
        &self,
        text: &str,
        shape: &Shape<'_>,
        check: bool,
        may_fail: bool,
    ) -> Result<Expression, Unsettled> {
        let mut names = BTreeSet::new();
        shape.namespaces(&mut names);
        match self.compile_part(text, &names) {
            Ok(compiled) if !check || shape.conforms(compiled.syntax_tree()) => {
                Ok(Expression::new(compiled))
            }
            Ok(_) => Err(Unsettled::Misread),
            Err(error) if may_fail || !check => {
                Err(Unsettled::Rejected(text.to_owned(), Box::new(error)))
            }
            Err(_) => Err(Unsettled::Misread),
        }
    }

    /// The alternatives of a pattern whose selecting expression is the union of `parts`, each
    /// compiled on its own and — when `check` says so — checked to have the shape the rewriting
    /// gives it.
    ///
    /// Under the bindings that report errors a part evaluated once is an alternative evaluated
    /// once; under `xslt2` and `xslt3` it is one that is matched node by node should that
    /// evaluation raise an error, or from the start if it calls `current()`
    /// ([`Self::compiled_alternative`]). A part evaluated from every node is one too.
    fn alternatives(&self, parts: &[Part<'_>], check: bool) -> Result<Vec<Alternative>, Unsettled> {
        let errors = self.rules.errors();
        let mut alternatives = Vec::with_capacity(parts.len());
        for part in parts {
            let expression = match &part.evaluation {
                Evaluation::Once(shape) => self.compile_shaped(&part.text, shape, check, false)?,
                Evaluation::AsBefore(shape, checked) => {
                    self.compile_shaped(&part.text, shape, check && *checked, true)?
                }
                Evaluation::EveryNode(every) => {
                    let plan = self.plan(every, check)?;
                    alternatives.push(
                        if errors == PatternErrors::MeanNoMatch && plan.calls_current() {
                            Alternative::NodeByNode {
                                matcher: NodeByNode::ByDefinition(ByDefinition::new(
                                    Selection::EveryNode(plan),
                                )),
                            }
                        } else {
                            Alternative::EveryNode { plan }
                        },
                    );
                    continue;
                }
            };
            alternatives.push(match errors {
                PatternErrors::Reported => Alternative::Selecting {
                    expression,
                    fallback: None,
                },
                PatternErrors::MeanNoMatch => self.compiled_alternative(&part.text, expression),
            });
        }
        Ok(alternatives)
    }

    /// Whether `joined`, the selecting expression of `parts` joined by `|`, compiles against
    /// `context` to the union of the parts, each with the shape the rewriting gives it: what
    /// compiling each part on its own and checking its shape finds, in one compile of the text
    /// for the whole pattern. The unions down the left side of its syntax tree, one per `|`
    /// joining two parts, give the parts' trees right to left. Only parts compiled whole — those
    /// evaluated once or read as before — are read this way; a pattern with another is not.
    fn joined_conforms(&self, joined: &str, parts: &[Part<'_>], context: StaticContext) -> bool {
        let mut shapes = Vec::with_capacity(parts.len());
        for part in parts {
            match &part.evaluation {
                Evaluation::Once(shape) => shapes.push(Some(shape)),
                // One read as before is checked only where its part's is (see `alternatives`).
                Evaluation::AsBefore(shape, checked) => shapes.push(checked.then_some(shape)),
                Evaluation::EveryNode(_) => return false,
            }
        }
        let Ok(compiled) = XPath::compile(joined, self.version, context) else {
            return false;
        };
        let mut trees: Vec<&Expr> = Vec::with_capacity(shapes.len());
        let mut node = compiled.syntax_tree();
        for _ in 1..shapes.len() {
            let Expr::Binary {
                op: BinaryOp::Union,
                left,
                right,
            } = node
            else {
                return false;
            };
            trees.push(right);
            node = left;
        }
        trees.push(node);
        trees.reverse();
        shapes
            .iter()
            .zip(trees)
            .all(|(shape, tree)| shape.is_none_or(|shape| shape.conforms(tree)))
    }

    /// `every`, a part evaluated from every node, compiled.
    fn plan(&self, every: &EveryNode<'_>, check: bool) -> Result<Plan, Unsettled> {
        let compile =
            |text: &str, shape: &Shape<'_>| self.compile_shaped(text, shape, check, false);
        Ok(Plan {
            left: every
                .left
                .as_ref()
                .map(|(text, shape)| compile(text, shape))
                .transpose()?,
            body: compile(&every.body.0, &every.body.1)?,
            right: every
                .right
                .iter()
                .map(|(operator, text, shape)| Ok((*operator, compile(text, shape)?)))
                .collect::<Result<_, Unsettled>>()?,
        })
    }

    /// The alternative for a part evaluated once whose text is `text`, compiled to `compiled`,
    /// under the bindings where an error means no match: one evaluated once, with the steps to
    /// fall back on made when first needed — or, when it calls `current()`, one matched node by
    /// node from the start.
    fn compiled_alternative(&self, text: &str, compiled: Expression) -> Alternative {
        if !syntax::calls_current(compiled.syntax_tree()) {
            return Alternative::Selecting {
                expression: compiled,
                fallback: Some(Box::new(Fallback {
                    text: text.to_owned(),
                    scope: self.scope.clone(),
                    version: self.version,
                    rules: self.rules.clone(),
                    steps: OnceLock::new(),
                })),
            };
        }
        Alternative::NodeByNode {
            matcher: match StepMatcher::build(text, &compiled, self) {
                Some(steps) => NodeByNode::Steps(steps),
                None => {
                    NodeByNode::ByDefinition(ByDefinition::new(Selection::Expression(compiled)))
                }
            },
        }
    }
}

impl Unsettled {
    /// The error for the pattern `source` when even its reading as one part does not compile.
    fn into_error(self, source: &str) -> SchematronError {
        match self {
            Unsettled::Rejected(text, error) => rejected(&text, *error),
            Unsettled::Misread => rejected(
                source,
                XPathError::new(
                    XPathErrorCode::Xpst0003,
                    "the rule context could not be compiled again on its own",
                ),
            ),
        }
    }
}

impl RuleContext {
    /// Every node this context matches in the document whose root is `root` — only nodes of that
    /// tree, whatever the pattern selects elsewhere.
    ///
    /// `base` is the context the pattern is evaluated in: `root` in focus, with the variables
    /// the pattern may refer to bound. A node in `claimed` — one an earlier rule of the pattern
    /// matches — is not tested by an alternative matched node by node, and is left out of what
    /// that alternative reports.
    ///
    /// # Errors
    ///
    /// [`SchematronError::Evaluation`] for an error the binding reports: see the module
    /// documentation.
    pub(crate) fn matched_nodes(
        &self,
        root: &NodeRef,
        base: &DynamicContext,
        claimed: &HashMap<NodeRef, usize>,
    ) -> SchematronResult<Vec<NodeRef>> {
        let matching = Matching {
            root,
            base,
            errors: self.errors,
            union: self.union,
        };
        matching.require_document_root(self.needs_document_root)?;
        let mut matched: HashSet<NodeRef> = HashSet::new();
        for alternative in &self.alternatives {
            alternative.match_into(&matching, claimed, &mut matched)?;
        }
        Ok(matched.into_iter().collect())
    }

    /// Whether the pattern refers to a variable named in `names` that it does not bind itself.
    pub(crate) fn may_refer_to(&self, names: &HashSet<String>) -> bool {
        self.variables
            .iter()
            .any(|variable| names.contains(variable))
    }
}

impl Alternative {
    /// Adds to `matched` the nodes of the document the alternative matches (see
    /// [`RuleContext::matched_nodes`]).
    fn match_into(
        &self,
        matching: &Matching<'_>,
        claimed: &HashMap<NodeRef, usize>,
        matched: &mut HashSet<NodeRef>,
    ) -> SchematronResult<()> {
        match self {
            Alternative::Selecting {
                expression,
                fallback,
            } => {
                let value = expression.evaluate_value_in(matching.base);
                match value.and_then(|value| nodes_of(value, matching.union)) {
                    Ok(nodes) => matching.keep_own(nodes, matched),
                    Err(error) => {
                        matching.no_match(error)?;
                        if let Some(steps) = fallback
                            .as_ref()
                            .and_then(|fallback| fallback.steps(expression))
                        {
                            steps.match_into(matching, claimed, matched)?;
                        }
                    }
                }
            }
            Alternative::EveryNode { plan } => match plan.select(matching, matching.root) {
                Ok(nodes) => matching.keep_own(nodes, matched),
                Err(error) => matching.no_match(error)?,
            },
            Alternative::NodeByNode { matcher } => match matcher {
                NodeByNode::Steps(steps) => steps.match_into(matching, claimed, matched)?,
                NodeByNode::Predicate(predicate) => {
                    predicate.match_into(matching, claimed, matched)?;
                }
                NodeByNode::ByDefinition(by_definition) => {
                    by_definition.match_into(matching, claimed, matched)?;
                }
            },
        }
        Ok(())
    }
}

/// A rule context being matched against one document.
struct Matching<'m> {
    root: &'m NodeRef,
    /// See [`RuleContext::matched_nodes`].
    base: &'m DynamicContext,
    errors: PatternErrors,
    /// As [`RuleContext`]'s.
    union: bool,
}

/// The nodes of `value`, what a part of a pattern selects — or, when `operand` says the part is an
/// operand of a union, an intersection or a difference, the type error XPath raises for such an
/// operand that holds anything but nodes. A part matched apart from the other alternatives, as one
/// evaluated from every node is, so raises the error the union would.
fn nodes_of(value: XpathValue, operand: bool) -> Result<Vec<NodeRef>, XPathError> {
    if operand && !value.is_all_nodes() {
        return Err(not_a_node());
    }
    Ok(value.nodes())
}

/// The `XPTY0004` of an operand of `|`, `union`, `intersect` or `except` that holds a value that is
/// not a node.
fn not_a_node() -> XPathError {
    XPathError::new(
        XPathErrorCode::Xpty0004,
        "an operand of `|`, `union`, `intersect` or `except` in a rule context holds a value that \
         is not a node",
    )
}

impl Matching<'_> {
    /// `Ok` when `error`, raised while matching a node, means that the node does not match; the
    /// error, to report, otherwise.
    fn no_match(&self, error: XPathError) -> SchematronResult<()> {
        let reported = self.errors == PatternErrors::Reported
            || error.is_static()
            || error.code() == Some(XPathErrorCode::Xpdy0130);
        if reported {
            Err(SchematronError::Evaluation(Box::new(error)))
        } else {
            Ok(())
        }
    }

    /// The error a leading `/` raises on a tree whose root is not a document node, when
    /// `needs_document_root` says the pattern can be matched only on a tree rooted at one (see
    /// [`Part::needs_document_root`]) — reported before any part of it is evaluated, under every
    /// binding, rather than taken for a node that does not match. An `XPDY0050` raised anywhere
    /// else, such as by `treat as`, is the pattern's own error.
    fn require_document_root(&self, needs_document_root: bool) -> SchematronResult<()> {
        if needs_document_root && self.root.node_kind() != NodeKind::Document {
            return Err(SchematronError::Evaluation(Box::new(XPathError::new(
                XPathErrorCode::Xpdy0050,
                "a leading `/` requires the context node to be in a tree rooted at a document node",
            ))));
        }
        Ok(())
    }

    /// Adds to `matched` the nodes of `nodes`, evaluated once from the root, that are in the tree
    /// being matched. A node of another tree — one a variable holds, say — is not matched while
    /// this one is validated: the definition tests the nodes of this tree, as the strategies that
    /// match node by node do.
    fn keep_own(&self, nodes: impl IntoIterator<Item = NodeRef>, matched: &mut HashSet<NodeRef>) {
        matched.extend(nodes.into_iter().filter(|node| node.root() == *self.root));
    }

    /// The context to evaluate a part of the pattern in: `focus` as the context item, at position
    /// 1 of 1, and `current` as `current()`.
    fn focus(&self, focus: &NodeRef, current: &NodeRef) -> DynamicContext {
        current::refocus(self.base, focus, current)
    }
}

impl Plan {
    /// Whether a part of the plan calls `current()`.
    fn calls_current(&self) -> bool {
        self.left
            .iter()
            .chain(std::iter::once(&self.body))
            .chain(self.right.iter().map(|(_, operand)| operand))
            .any(|expression| syntax::calls_current(expression.syntax_tree()))
    }

    /// What the part selects, with `current` as `current()`: what `body` selects from every node
    /// of the tree being matched — each in turn the context item, at its position among them in
    /// document order, as `//(body)` evaluates it — intersected with what `left` selects, then
    /// combined with what each of `right` selects, `left` and `right` evaluated from the root.
    ///
    /// The type errors are those of `//(body)` and of the operations around it: `XPTY0018` when the
    /// evaluations of `body` give both nodes and values that are not nodes, and `XPTY0004` when an
    /// operand of `intersect` or `except`, or of the union that joins the pattern's alternatives,
    /// holds a value that is not a node.
    fn select(
        &self,
        matching: &Matching<'_>,
        current: &NodeRef,
    ) -> Result<HashSet<NodeRef>, XPathError> {
        let at_root = matching.focus(matching.root, current);
        let left: Option<HashSet<NodeRef>> = match &self.left {
            Some(left) => Some(
                nodes_of(left.evaluate_value_in(&at_root)?, true)?
                    .into_iter()
                    .collect(),
            ),
            None => None,
        };
        let nodes = descendant_or_self(matching.root);
        let size = nodes.len();
        let mut selected: HashSet<NodeRef> = HashSet::new();
        let (mut any_node, mut any_other) = (false, false);
        for (index, node) in nodes.iter().enumerate() {
            let focus = Focus::new(node.clone(), index + 1, size);
            let context = at_root.clone().with_focus(focus);
            let value = self.body.evaluate_value_in(&context)?;
            for item in value.iter() {
                if item.as_node().is_some() {
                    any_node = true;
                } else {
                    any_other = true;
                }
            }
            selected.extend(value.nodes());
        }
        if any_node && any_other {
            return Err(XPathError::new(
                XPathErrorCode::Xpty0018,
                "the last step of a path in a rule context gives both nodes and values that are \
                 not nodes",
            ));
        }
        if any_other && (matching.union || self.left.is_some() || !self.right.is_empty()) {
            return Err(not_a_node());
        }
        if let Some(left) = left {
            selected.retain(|node| left.contains(node));
        }
        for (operator, operand) in &self.right {
            let other: HashSet<NodeRef> = nodes_of(operand.evaluate_value_in(&at_root)?, true)?
                .into_iter()
                .collect();
            if *operator == BinaryOp::Intersect {
                selected.retain(|node| other.contains(node));
            } else {
                selected.retain(|node| !other.contains(node));
            }
        }
        Ok(selected)
    }
}

/// Every node of `root`'s tree that `admits` lets through, in document order: the root and its
/// descendants, with each element's namespace nodes when `namespaces` and its attributes when
/// `attributes`.
fn candidates(
    root: &NodeRef,
    attributes: bool,
    namespaces: bool,
    admits: impl Fn(&NodeRef) -> bool,
) -> Vec<NodeRef> {
    let mut found = Vec::new();
    for node in descendant_or_self(root) {
        if admits(&node) {
            found.push(node.clone());
        }
        if node.node_kind() != NodeKind::Element {
            continue;
        }
        if namespaces {
            found.extend(node.namespaces().into_iter().filter(|other| admits(other)));
        }
        if attributes {
            found.extend(node.attributes().into_iter().filter(|other| admits(other)));
        }
    }
    found
}

impl PredicatePattern {
    fn new(expression: Expression) -> Self {
        let every_node = matches!(expression.syntax_tree(), Expr::ContextItem);
        Self {
            expression,
            every_node,
        }
    }

    fn match_into(
        &self,
        matching: &Matching<'_>,
        claimed: &HashMap<NodeRef, usize>,
        matched: &mut HashSet<NodeRef>,
    ) -> SchematronResult<()> {
        for candidate in candidates(matching.root, true, false, |_| true) {
            if claimed.contains_key(&candidate) || matched.contains(&candidate) {
                continue;
            }
            if self.every_node || self.keeps(&candidate, matching)? {
                matched.insert(candidate);
            }
        }
        Ok(())
    }

    /// Whether the predicates keep `candidate`, as the singleton focus and as `current()`.
    fn keeps(&self, candidate: &NodeRef, matching: &Matching<'_>) -> SchematronResult<bool> {
        match self
            .expression
            .evaluate_to_nodes_in(&matching.focus(candidate, candidate))
        {
            Ok(kept) => Ok(!kept.is_empty()),
            Err(error) => matching.no_match(error).map(|()| false),
        }
    }
}

impl ByDefinition {
    fn new(selection: Selection) -> Self {
        let tree = match &selection {
            Selection::Expression(expression) => expression.syntax_tree(),
            Selection::EveryNode(plan) => plan.body.syntax_tree(),
        };
        let last_step = syntax::last_step(tree).map(|step| (step.axis, step.node_test.clone()));
        Self {
            selection,
            last_step,
        }
    }

    fn match_into(
        &self,
        matching: &Matching<'_>,
        claimed: &HashMap<NodeRef, usize>,
        matched: &mut HashSet<NodeRef>,
    ) -> SchematronResult<()> {
        let may_be = |kind: NodeKind| match &self.last_step {
            None => true,
            Some((axis, NodeTest::Name(_))) => axis.principal_node_kind() == kind,
            Some((_, NodeTest::Kind(test))) => test.node_kind().is_none_or(|only| only == kind),
        };
        let found = candidates(
            matching.root,
            may_be(NodeKind::Attribute),
            may_be(NodeKind::Namespace),
            |node| self.passes(node),
        );
        for candidate in found {
            if claimed.contains_key(&candidate) || matched.contains(&candidate) {
                continue;
            }
            let selected = match &self.selection {
                Selection::Expression(expression) => expression
                    .evaluate_value_in(&matching.focus(matching.root, &candidate))
                    .and_then(|value| nodes_of(value, matching.union))
                    .map(|selected| selected.contains(&candidate)),
                Selection::EveryNode(plan) => plan
                    .select(matching, &candidate)
                    .map(|selected| selected.contains(&candidate)),
            };
            match selected {
                Ok(true) => {
                    matched.insert(candidate);
                }
                Ok(false) => {}
                Err(error) => matching.no_match(error)?,
            }
        }
        Ok(())
    }

    /// Whether `node` passes the last step's node test, the way the step itself applies it: a
    /// name test only to nodes of the axis's principal node kind.
    fn passes(&self, node: &NodeRef) -> bool {
        match &self.last_step {
            None => true,
            Some((axis, NodeTest::Name(name))) => {
                node.node_kind() == axis.principal_node_kind() && name.matches(node)
            }
            Some((_, NodeTest::Kind(test))) => test.matches(node),
        }
    }
}
