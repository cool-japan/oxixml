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
//! A call that reaches the function through a function item — `current#0()`,
//! `function-lookup(xs:QName('fn:current'), 0)()`, `apply(current#0, [])` — does not: "When the
//! current is called by means of a dynamic function call (for example, current#0()), it is
//! evaluated as if the context item is absent"
//! ([XSLT 3.0 §20.4.1](https://www.w3.org/TR/xslt-30/#func-current)), which is the dynamic error
//! `XTDE1360`, as in the XSLT crate.
//!
//! Only `current()` is supplied. The rest of XSLT's function library — `key`, `document`,
//! `system-property`, the availability tests and the functions XSLT adds to XPath's own, such as
//! `format-number` and `generate-id` — is not offered: it either needs a stylesheet to consult
//! or has nothing to do with naming the rule's context node.
//!
//! The "current node" of a global `let` — a schema's, an active phase's or a pattern's — is the
//! document node, because that is the node those variables are evaluated on.
//!
//! A rule's `context` is an XSLT pattern rather than an expression evaluated with a focus, and
//! the XSLT versions disagree about `current()` there. Under `xslt2` and `xslt3` it is the node
//! being matched against the pattern
//! ([XSLT 2.0 §16.6.1](https://www.w3.org/TR/xslt20/#function-current),
//! [XSLT 3.0 §20.4.1](https://www.w3.org/TR/xslt-30/#func-current)): [`crate::pattern`] evaluates
//! each part of such a pattern through [`refocus`], with the focus wherever that part needs it and
//! `current()` bound to the node being matched. Under `xslt` and `xslt1`, and when `queryBinding`
//! is absent, it is an error ([XSLT 1.0
//! §12.4](https://www.w3.org/TR/1999/REC-xslt-19991116#misc-func): "It is an error to use the
//! current function in a pattern"), reported when the schema is compiled.

use std::sync::Arc;

use oxixml_fn::{ERROR_NAMESPACE, FN_NAMESPACE, FnContext, FnError, FunctionRegistry};
use oxixml_infoset::{ExpandedName, Item, NodeRef, Sequence};
use oxixml_xpath::{DynamicContext, StaticContext};

/// The node `current()` reports, carried in the host state of an evaluation's [`FnContext`].
#[derive(Debug)]
struct CurrentNode(NodeRef);

/// `static_context`, with `fn:current#0` in scope.
///
/// A context made by [`refocus`] answers it; any other dynamic context over the
/// result reports the XSLT error for a missing context item.
pub(crate) fn with_current(static_context: StaticContext) -> StaticContext {
    let mut functions: FunctionRegistry = static_context.functions().clone();
    functions.add(FN_NAMESPACE, "current", 0, |fn_context, _arguments| {
        // XSLT 3.0 §20.4.1: "When the current is called by means of a dynamic function call
        // (for example, current#0()), it is evaluated as if the context item is absent" — which
        // is `XTDE1360`. A static call, however deeply nested, is untouched.
        if oxixml_xpath::invoked_through_function_item() {
            return Err(FnError::with_name(
                ExpandedName::new(Some(ERROR_NAMESPACE), "XTDE1360"),
                "fn:current was called through a function item, where XSLT 3.0 §20.4.1 \
                 evaluates it as if the context item were absent",
            ));
        }
        match fn_context.host_state_as::<CurrentNode>() {
            Some(CurrentNode(node)) => Ok(Sequence::singleton(Item::Node(node.clone()))),
            // Every evaluation this crate runs over this function library is focused through
            // `refocus`, so this is only reachable by evaluating a compiled expression against
            // a context of one's own.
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
#[cfg(test)]
pub(crate) fn focus_on(
    static_context: &Arc<StaticContext>,
    version: oxixml_xpath::XPathVersion,
    node: &NodeRef,
) -> DynamicContext {
    let unfocused = DynamicContext::new(Arc::clone(static_context)).with_version(version);
    refocus(&unfocused, node, node)
}

/// `base`, with its variables and everything else kept, but with `focus` as the context item —
/// at position 1 of a sequence of 1 — and, when its static context offers `current()`,
/// `current` as what that reports.
///
/// The two nodes are the same everywhere but in a rule's `context` pattern: there a part of the
/// pattern may be evaluated from the document root, or from a node the pattern steps through,
/// while `current()` is the node being matched — see [`crate::pattern`].
pub(crate) fn refocus(base: &DynamicContext, focus: &NodeRef, current: &NodeRef) -> DynamicContext {
    let focused = base.clone().with_context_item(focus.clone());
    if !focused
        .static_context()
        .functions()
        .contains(&ExpandedName::new(Some(FN_NAMESPACE), "current"), 0)
    {
        return focused;
    }
    let fn_context = FnContext::clone(focused.fn_context())
        .with_host_state(Arc::new(CurrentNode(current.clone())));
    focused.with_fn_context(fn_context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::{Tree, XdmNode};
    use oxixml_xpath::{XPath, XPathVersion};

    #[test]
    fn only_a_call_by_name_reaches_the_current_node() -> Result<(), Box<dyn std::error::Error>> {
        let tree = Tree::parse_str("<list><item/></list>")?;
        let item = tree
            .root()
            .children()
            .into_iter()
            .flat_map(|list| list.children())
            .next()
            .ok_or("no item")?;
        let static_context = Arc::new(with_current(StaticContext::new()));
        let focus = focus_on(&static_context, XPathVersion::XPath31, &item);
        let evaluate = |source: &str| {
            XPath::compile(source, XPathVersion::XPath31, (*static_context).clone())
                .and_then(|compiled| compiled.evaluate_to_nodes_in(&focus))
        };
        // A static call, however deeply nested, names the node.
        for source in [
            "current()",
            "//item[. is current()]",
            "(function() { current() })()",
            "for-each(1, function($n) { current() })",
        ] {
            assert_eq!(evaluate(source)?, std::slice::from_ref(&item), "{source}");
        }
        // XSLT 3.0 §20.4.1: a dynamic call is evaluated as if the context item were absent.
        for source in [
            "current#0()",
            "function-lookup(xs:QName('fn:current'), 0)()",
            "apply(current#0, [])",
            "let $current := current#0 return $current()",
        ] {
            let error = evaluate(source).err().ok_or(source)?;
            assert_eq!(error.name().local_name(), "XTDE1360", "{source}");
        }
        Ok(())
    }
}
