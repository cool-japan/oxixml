//! `current()` for the `xslt` query bindings.
//!
//! [ISO/IEC 19757-3](https://www.iso.org/standard/55982.html) defines the default query
//! binding, `xslt`, as XSLT: the reference implementation compiles a schema into a stylesheet
//! with one template per `sch:rule`, and evaluates every `assert`/`report` test, `let` value,
//! `value-of`, `name` path, `subject` and diagnostic as an XSLT expression inside that
//! template. The rule's context node is therefore the XSLT *current node*, and a schema may
//! call `current()` to name it from anywhere in an expression — in particular from inside a
//! predicate, where `.` has already moved on:
//!
//! ```text
//! <rule context="item">
//!   <assert test="count(//item[@key = current()/@key]) = 1">duplicate key</assert>
//! </rule>
//! ```
//!
//! XPath itself has no such function, and the one the XSLT crate provides reads a running
//! transformation that a schema validation does not have. This module supplies the
//! Schematron-side half: `fn:current#0` in the function library, reading the node an
//! evaluation was focused on from the host state of its [`FnContext`] — state that travels
//! with the dynamic context, so a call nested arbitrarily deep in predicates, `for` bindings or
//! inline functions still reaches it.
//!
//! Only `current()` is supplied. The rest of XSLT's function library — `key`, `document`,
//! `system-property`, the availability tests and the functions XSLT adds to XPath's own, such as
//! `format-number` and `generate-id` — is not offered: it either needs a stylesheet to consult
//! or has nothing to do with naming the rule's context node.
//!
//! The "current node" of a global `let` — a schema's, an active phase's or a pattern's — is the
//! document node, because that is the node those variables are evaluated on.

use std::sync::Arc;

use oxixml_fn::{ERROR_NAMESPACE, FN_NAMESPACE, FnContext, FnError, FunctionRegistry};
use oxixml_infoset::{ExpandedName, Item, NodeRef, Sequence};
use oxixml_xpath::{DynamicContext, StaticContext, XPathVersion};

/// The node `current()` reports, carried in the host state of an evaluation's [`FnContext`].
#[derive(Debug)]
struct CurrentNode(NodeRef);

/// `static_context`, with `fn:current#0` in scope.
///
/// A [`focus_on`] context answers it; any other dynamic context over the result reports the
/// XSLT error for a missing context item.
pub(crate) fn with_current(static_context: StaticContext) -> StaticContext {
    let mut functions: FunctionRegistry = static_context.functions().clone();
    functions.add(FN_NAMESPACE, "current", 0, |fn_context, _arguments| {
        match fn_context.host_state_as::<CurrentNode>() {
            Some(CurrentNode(node)) => Ok(Sequence::singleton(Item::Node(node.clone()))),
            // Every evaluation this crate runs is focused through `focus_on`, so this is only
            // reachable by evaluating a compiled expression against a context of one's own.
            None => Err(FnError::with_name(
                ExpandedName::new(Some(ERROR_NAMESPACE), "XTDE1360"),
                "fn:current was called where the context item is absent",
            )),
        }
    });
    static_context.with_functions(functions)
}

/// A dynamic context over `static_context` with `node` as the context item.
///
/// When `static_context` offers `current()`, `node` is also what it reports, whatever the focus
/// has become by the time it is called.
pub(crate) fn focus_on(
    static_context: &Arc<StaticContext>,
    version: XPathVersion,
    node: &NodeRef,
) -> DynamicContext {
    let focused = DynamicContext::new(Arc::clone(static_context))
        .with_version(version)
        .with_context_item(node.clone());
    if !static_context
        .functions()
        .contains(&ExpandedName::new(Some(FN_NAMESPACE), "current"), 0)
    {
        return focused;
    }
    let fn_context =
        FnContext::clone(focused.fn_context()).with_host_state(Arc::new(CurrentNode(node.clone())));
    focused.with_fn_context(fn_context)
}
