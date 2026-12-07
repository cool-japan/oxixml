//! Conditional element inclusion: the elements of a stylesheet that `[xsl:]use-when` leaves out.
//!
//! [XSLT 3.0 §3.13.1](https://www.w3.org/TR/xslt-30/#conditional-inclusion) evaluates the
//! `use-when` attribute of an element in the XSLT namespace, and the `xsl:use-when` attribute of
//! any other element, as a static expression. When its effective boolean value is false the
//! element is *effectively excluded*, together with everything below it, and "the stylesheet
//! module has the same effect as if the node were not there. Among other things this means that
//! no static or dynamic errors will be reported in respect of the element and its contents, other
//! than errors in the use-when attribute itself."
//!
//! The decisions are taken while the module tree is expanded, one top-level element at a time in
//! stylesheet tree order, because [§9.7](https://www.w3.org/TR/xslt-30/#static-expression) puts
//! exactly the static variables declared before an element into the context of its static
//! expressions. They hold for the rest of the compilation: everything that reads the stylesheet —
//! validation, the expansion, the scans for functions and keys, the declaration and instruction
//! compilers — asks for an element's children through [`children`], which leaves the excluded
//! ones out.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};

use super::env::StaticEnv;
use crate::error::{XsltError, XsltResult};
use crate::names::{XSLT_NAMESPACE, is_xslt};

thread_local! {
    /// The elements each compilation running on this thread has excluded, innermost last: a
    /// static expression may call `fn:transform`, which compiles another stylesheet before the
    /// one it belongs to is finished.
    static EXCLUDED: RefCell<Vec<HashSet<NodeRef>>> = const { RefCell::new(Vec::new()) };
    /// How many elements the innermost of those compilations has excluded. It is zero for almost
    /// every stylesheet, and reading it costs no borrow, so [`children`] — which every reader of
    /// the stylesheet calls for every element — then hands the children over as they are.
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

/// The exclusions of one compilation, which last as long as this guard does.
pub(crate) struct Scope {
    /// The count of the compilation this one interrupted, restored when it ends.
    outer: usize,
}

impl Drop for Scope {
    fn drop(&mut self) {
        EXCLUDED.with(|frames| {
            frames.borrow_mut().pop();
        });
        COUNT.with(|count| count.set(self.outer));
    }
}

/// Starts recording the exclusions of a compilation.
#[must_use]
pub(crate) fn enter() -> Scope {
    EXCLUDED.with(|frames| frames.borrow_mut().push(HashSet::new()));
    Scope {
        outer: COUNT.with(|count| count.replace(0)),
    }
}

/// Excludes `element`, and with it everything below it.
pub(crate) fn exclude(element: &NodeRef) {
    EXCLUDED.with(|frames| {
        if let Some(excluded) = frames.borrow_mut().last_mut() {
            excluded.insert(element.clone());
            COUNT.with(|count| count.set(excluded.len()));
        }
    });
}

/// Whether `element` itself was excluded — not whether one of its ancestors was.
pub(crate) fn is_excluded(element: &NodeRef) -> bool {
    COUNT.with(Cell::get) > 0
        && EXCLUDED.with(|frames| {
            frames
                .borrow()
                .last()
                .is_some_and(|excluded| excluded.contains(element))
        })
}

/// The children of `node`, without the elements the compilation running on this thread excluded.
///
/// An excluded element's own children are never asked for, so leaving out the element is
/// leaving out its whole subtree.
pub(crate) fn children(node: &NodeRef) -> Vec<NodeRef> {
    let mut children = node.children();
    if COUNT.with(Cell::get) == 0 {
        return children;
    }
    EXCLUDED.with(|frames| {
        if let Some(excluded) = frames.borrow().last() {
            children.retain(|child| !excluded.contains(child));
        }
    });
    children
}

/// Whether the attribute `name` of `element` is the one that decides whether the element is
/// included: `use-when` — or its shadow attribute `_use-when`
/// ([§3.13.2](https://www.w3.org/TR/xslt-30/#shadow-attributes)) — on an element in the XSLT
/// namespace, `xsl:use-when` on any other element.
///
/// The two spellings are not interchangeable. `xsl:use-when` on an XSLT element is an attribute
/// the element may not carry (`use-when-0412` expects `XTSE0090` for it), and a `use-when` with no
/// namespace on a literal result element is an attribute to copy to the result (`use-when-0431`
/// expects the element it is written on to stay).
pub(crate) fn is_condition(element: &NodeRef, name: &ExpandedName) -> bool {
    match (name.namespace(), name.local_name()) {
        (None, "use-when" | "_use-when") => is_xslt(element),
        (Some(XSLT_NAMESPACE), "use-when") => !is_xslt(element),
        _ => false,
    }
}

/// Whether `element` carries the attribute [`is_condition`] describes.
fn is_conditional(element: &NodeRef) -> bool {
    element.attributes().iter().any(|attribute| {
        attribute
            .node_name()
            .is_some_and(|name| is_condition(element, &name))
    })
}

/// Appends every element below `element` that carries `[xsl:]use-when` to `conditional`, in
/// document order.
pub(crate) fn collect_within(element: &NodeRef, conditional: &mut Vec<NodeRef>) {
    let mut stack: Vec<NodeRef> = element.children().into_iter().rev().collect();
    while let Some(node) = stack.pop() {
        if node.node_kind() != NodeKind::Element {
            continue;
        }
        if is_conditional(&node) {
            conditional.push(node.clone());
        }
        stack.extend(node.children().into_iter().rev());
    }
}

/// Every element of the module rooted at `module` that carries `[xsl:]use-when`, the module
/// element included, in document order.
pub(crate) fn conditional_elements(module: &NodeRef) -> Vec<NodeRef> {
    let mut conditional = Vec::new();
    if is_conditional(module) {
        conditional.push(module.clone());
    }
    collect_within(module, &mut conditional);
    conditional
}

/// The elements of one module that carry `[xsl:]use-when`, in document order, handed out one
/// top-level element at a time as the module is expanded.
pub(crate) struct Conditions {
    elements: Vec<NodeRef>,
    next: usize,
}

impl Conditions {
    /// Starts handing out `elements`, which must be in document order.
    pub(crate) fn new(elements: Vec<NodeRef>) -> Self {
        Self { elements, next: 0 }
    }

    /// Whether `element` — the next element of the module in document order that could carry
    /// one — carries `[xsl:]use-when`, and which of the elements below it do.
    ///
    /// Every element whose subtree precedes `element` must have been passed in already, so that
    /// the next entry is either `element`, below it, or after it.
    pub(crate) fn take(&mut self, element: &NodeRef) -> (bool, Vec<NodeRef>) {
        let own = self.elements.get(self.next) == Some(element);
        if own {
            self.next += 1;
        }
        let start = self.next;
        while self
            .elements
            .get(self.next)
            .is_some_and(|candidate| is_below(candidate, element))
        {
            self.next += 1;
        }
        let within = self
            .elements
            .get(start..self.next)
            .map(<[NodeRef]>::to_vec)
            .unwrap_or_default();
        (own, within)
    }
}

/// Whether `node` is a proper descendant of `ancestor`.
fn is_below(node: &NodeRef, ancestor: &NodeRef) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent == *ancestor {
            return true;
        }
        current = parent.parent();
    }
    false
}

/// Decides, in document order, which of the elements `within` — the elements below the top-level
/// element `top` that carry `[xsl:]use-when` — are excluded, returning how many are.
///
/// `env` is the environment `top` is read in. An element inside a subtree already excluded is
/// not looked at, since "the effect is as if the node were not there": its expression is not
/// evaluated, and so cannot be an error either. Each other element's expression is evaluated in
/// the environment its own position gives it — the namespaces, `[xsl:]version`,
/// `[xsl:]xpath-default-namespace` and `xml:base` in force there, which are read before
/// `use-when` is — and with the static variables bound so far, which, while `top` is being
/// expanded, are exactly those declared before it.
///
/// # Errors
///
/// Whatever reading those attributes or evaluating the expressions raises.
pub(crate) fn decide_within(
    top: &NodeRef,
    env: &StaticEnv,
    within: &[NodeRef],
) -> XsltResult<usize> {
    decide(top, env, within, false)
}

/// [`decide_within`], leaving in every element whose expression, or whose environment, raises
/// an error — for a module whose expansion has stopped, whose validation can only be judged on
/// what can still be decided.
pub(crate) fn decide_leniently(top: &NodeRef, env: &StaticEnv, within: &[NodeRef]) -> usize {
    decide(top, env, within, true).unwrap_or_default()
}

/// What [`decide_within`] and [`decide_leniently`] share.
///
/// The environment of each element is derived once from its parent's, the parents' own derived
/// on the way down, so that a deep nest of conditional elements costs one environment per
/// element rather than one per element and ancestor.
fn decide(top: &NodeRef, env: &StaticEnv, within: &[NodeRef], lenient: bool) -> XsltResult<usize> {
    let mut excluded = 0;
    let mut scopes: std::collections::HashMap<NodeRef, StaticEnv> =
        std::collections::HashMap::new();
    for element in within {
        let mut path = Vec::new();
        let mut current = element.parent();
        let mut inside_excluded = false;
        let mut base = env.clone();
        while let Some(node) = current {
            if node == *top {
                break;
            }
            if is_excluded(&node) {
                inside_excluded = true;
                break;
            }
            if let Some(known) = scopes.get(&node) {
                base = known.clone();
                break;
            }
            current = node.parent();
            path.push(node);
        }
        if inside_excluded {
            continue;
        }
        let mut scope = base;
        let mut failed = false;
        for ancestor in path.iter().rev() {
            match super::scope_env(ancestor, &scope) {
                Ok(next) => {
                    scopes.insert(ancestor.clone(), next.clone());
                    scope = next;
                }
                Err(error) if !lenient => return Err(error),
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            continue;
        }
        let scope = match super::scope_env(element, &scope) {
            Ok(scope) => scope,
            Err(error) if !lenient => return Err(error),
            Err(_) => continue,
        };
        let holds = match use_when_holds(element, &scope) {
            Ok(holds) => holds,
            Err(error) if !lenient => return Err(error),
            Err(_) => true,
        };
        if holds {
            scopes.insert(element.clone(), scope);
        } else {
            exclude(element);
            excluded += 1;
        }
    }
    Ok(excluded)
}

/// Evaluates the `[xsl:]use-when` attribute of `element`, which decides whether the element is
/// part of the stylesheet at all; an element without one is.
///
/// "No static or dynamic errors will be reported in respect of the element and its contents,
/// **other than errors in the `use-when` attribute itself**" — so an error the expression raises
/// is reported, not swallowed, and the restricted context of §9.7
/// ([`StaticEnv::compile_static_expression`]) is what makes several of them raise at all.
///
/// # Errors
///
/// Every error the expression raises, statically or on evaluation.
pub(crate) fn use_when_holds(element: &NodeRef, env: &StaticEnv) -> XsltResult<bool> {
    let text = if is_xslt(element) {
        env.shadowed_attribute(element, "use-when")?
    } else {
        super::xslt_attribute(element, "use-when")
    };
    let Some(text) = text else {
        return Ok(true);
    };
    let compiled = env.compile_static_expression(&text)?;
    // §9.7 puts the static variables declared before this element into the expression's
    // context, and nothing else.
    let dynamic = env.bind_statics(compiled.context());
    // The availability functions expand their argument against the namespaces in scope for the
    // expression, which is the only place they can be read from before a transformation exists.
    let _scope =
        crate::run::enter_static_expression(std::sync::Arc::clone(compiled.static_context()));
    compiled
        .evaluate_to_boolean_in(&dynamic)
        .map_err(|error| XsltError::from(error).as_static())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::Tree;

    fn elements(tree: &Tree) -> Vec<NodeRef> {
        let mut found = Vec::new();
        let mut stack = vec![tree.root()];
        while let Some(node) = stack.pop() {
            if node.node_kind() == NodeKind::Element {
                found.push(node.clone());
            }
            stack.extend(node.children().into_iter().rev());
        }
        found
    }

    fn named(tree: &Tree, local: &str) -> Vec<NodeRef> {
        elements(tree)
            .into_iter()
            .filter(|element| {
                element
                    .node_name()
                    .is_some_and(|name| name.local_name() == local)
            })
            .collect()
    }

    const MODULE: &str = r#"<xsl:stylesheet xmlns:xsl="http://www.w3.org/1999/XSL/Transform" version="3.0">
        <xsl:template name="a" use-when="true()"><out xsl:use-when="false()" use-when="x"/></xsl:template>
        <xsl:template name="b"><xsl:sequence select="1" xsl:use-when="1"/></xsl:template>
        <xsl:template name="c" _use-when="{true()}"/>
    </xsl:stylesheet>"#;

    #[test]
    fn only_the_attribute_the_element_kind_reads_makes_it_conditional() {
        let tree = Tree::parse_str(MODULE).expect("well-formed");
        let module = tree.document_element().expect("an element");
        let found: Vec<String> = conditional_elements(&module)
            .iter()
            .map(|element| {
                element
                    .node_name()
                    .map(|name| name.local_name().to_owned())
                    .unwrap_or_default()
                    + &super::super::attribute(element, "name").unwrap_or_default()
            })
            .collect();
        // The template's `use-when`, the result element's `xsl:use-when` and the shadow
        // `_use-when` — but not the result element's own `use-when` attribute, nor an
        // `xsl:use-when` on an element in the XSLT namespace.
        assert_eq!(found, ["templatea", "out", "templatec"]);
    }

    #[test]
    fn the_conditions_are_handed_out_per_top_level_element() {
        let tree = Tree::parse_str(MODULE).expect("well-formed");
        let module = tree.document_element().expect("an element");
        let mut conditions = Conditions::new(conditional_elements(&module));
        let templates = named(&tree, "template");
        let (own, within) = conditions.take(&templates[0]);
        assert!(own);
        assert_eq!(within, named(&tree, "out"));
        assert_eq!(conditions.take(&templates[1]), (false, Vec::new()));
        assert_eq!(conditions.take(&templates[2]), (true, Vec::new()));
    }

    #[test]
    fn an_excluded_element_drops_out_of_its_parents_children_for_one_compilation() {
        let tree = Tree::parse_str(MODULE).expect("well-formed");
        let module = tree.document_element().expect("an element");
        let first = named(&tree, "template").remove(0);
        let all = children(&module).len();
        {
            let _outer = enter();
            exclude(&first);
            assert!(is_excluded(&first));
            assert_eq!(children(&module).len(), all - 1);
            {
                // A compilation started from inside this one sees its own exclusions only.
                let _inner = enter();
                assert!(!is_excluded(&first));
                assert_eq!(children(&module).len(), all);
            }
            assert_eq!(children(&module).len(), all - 1);
        }
        assert!(!is_excluded(&first));
        assert_eq!(children(&module).len(), all);
    }
}
