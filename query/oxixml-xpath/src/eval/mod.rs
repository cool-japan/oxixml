//! The evaluator: an [`Expr`] and a [`DynamicContext`] in, an [`XpathValue`] out.
//!
//! The dispatcher lives here, together with the constructs that are pure control flow —
//! sequences, conditionals, `for`, `let` and the quantified expressions — and the two conversions
//! that XPath 1.0 and XPath 2.0 disagree about most sharply, [`effective_boolean_value`] and
//! [`number_of`].
//!
//! Everything else is one module per family:
//!
//! | Module | Handles |
//! |---|---|
//! | [`path`] | `/`, `//`, axis steps, predicates, `!` |
//! | [`compare`] | general, value and node comparisons, in both 1.0 and 2.0 semantics |
//! | [`operators`] | arithmetic, `to`, `union`/`intersect`/`except`, `\|\|`, unary sign |
//! | [`typing`] | `instance of`, `treat as`, `cast as`, `castable as`, function conversion |
//! | [`functions`] | static and dynamic calls, inline functions, maps, arrays, lookup |

pub(crate) mod compare;
pub(crate) mod functions;
pub(crate) mod operators;
pub(crate) mod path;
pub(crate) mod typing;

use crate::ast::Expr;
use crate::context::DynamicContext;
use crate::error::{XPathError, XPathResult};
use crate::value::XpathValue;
use oxixml_infoset::{AtomicType, AtomicValue, Item};

pub(crate) use compare::compare_atomic_values;

/// Evaluates `expression` against `context`.
///
/// # Errors
///
/// Any dynamic error the expression raises.
pub(crate) fn evaluate(expression: &Expr, context: &DynamicContext) -> XPathResult<XpathValue> {
    match expression {
        Expr::Literal(value) => Ok(XpathValue::from(value.clone())),
        Expr::Deferred { code, message } => Err(XPathError::new(*code, message.clone())),
        Expr::VarRef(name) => Ok(context.require_variable(name)?.clone()),
        Expr::ContextItem => Ok(XpathValue::singleton(context.context_item()?.clone())),
        Expr::Root | Expr::Path(_, _) | Expr::Step(_) | Expr::SimpleMap(_, _) => {
            path::evaluate(expression, context)
        }
        Expr::Filter(base, predicate) => path::filter(base, predicate, context),
        Expr::Sequence(items) => {
            let mut out = XpathValue::empty();
            for item in items {
                out.append(evaluate(item, context)?);
            }
            Ok(out)
        }
        Expr::Unary { negate, operand } => {
            operators::unary(*negate, &evaluate(operand, context)?, context)
        }
        Expr::Binary { op, left, right } => operators::binary(*op, left, right, context),
        Expr::And(left, right) => {
            // XPath allows either operand to be evaluated first and permits short-circuiting;
            // evaluating left first and stopping on `false` is the conventional choice.
            if !effective_boolean_value(&evaluate(left, context)?)? {
                return Ok(boolean(false));
            }
            Ok(boolean(effective_boolean_value(&evaluate(
                right, context,
            )?)?))
        }
        Expr::Or(left, right) => {
            if effective_boolean_value(&evaluate(left, context)?)? {
                return Ok(boolean(true));
            }
            Ok(boolean(effective_boolean_value(&evaluate(
                right, context,
            )?)?))
        }
        Expr::General { op, left, right } => compare::general(*op, left, right, context),
        Expr::Value { op, left, right } => compare::value(*op, left, right, context),
        Expr::Node { op, left, right } => compare::node(*op, left, right, context),
        Expr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            if effective_boolean_value(&evaluate(condition, context)?)? {
                evaluate(then_branch, context)
            } else {
                evaluate(else_branch, context)
            }
        }
        Expr::For { bindings, body } => for_expression(bindings, body, context),
        Expr::Let { bindings, body } => {
            let mut scoped = context.clone();
            for binding in bindings {
                let value = evaluate(&binding.value, &scoped)?;
                scoped = scoped.with_variable_name(binding.name.clone(), value);
            }
            evaluate(body, &scoped)
        }
        Expr::Quantified {
            every,
            bindings,
            satisfies,
        } => quantified(*every, bindings, satisfies, context),
        Expr::InstanceOf(operand, required) => {
            let value = evaluate(operand, context)?;
            Ok(boolean(required.matches(&value)))
        }
        Expr::TreatAs(operand, required) => {
            let value = evaluate(operand, context)?;
            required.treat(value)
        }
        Expr::Castable(operand, target) => typing::castable(operand, target, context),
        Expr::Cast(operand, target) => typing::cast(operand, target, context),
        Expr::FunctionCall { .. }
        | Expr::PartialCall { .. }
        | Expr::NamedFunctionRef { .. }
        | Expr::InlineFunction(_)
        | Expr::DynamicCall { .. }
        | Expr::MapConstructor(_)
        | Expr::ArrayConstructor { .. }
        | Expr::Lookup { .. } => functions::evaluate(expression, context),
    }
}

fn for_expression(
    bindings: &[crate::ast::VarBinding],
    body: &Expr,
    context: &DynamicContext,
) -> XPathResult<XpathValue> {
    let Some((first, rest)) = bindings.split_first() else {
        return evaluate(body, context);
    };
    let source = evaluate(&first.value, context)?;
    let mut out = XpathValue::empty();
    for item in source {
        let scoped = context
            .clone()
            .with_variable_name(first.name.clone(), XpathValue::singleton(item));
        out.append(for_expression(rest, body, &scoped)?);
    }
    Ok(out)
}

fn quantified(
    every: bool,
    bindings: &[crate::ast::VarBinding],
    satisfies: &Expr,
    context: &DynamicContext,
) -> XPathResult<XpathValue> {
    let Some((first, rest)) = bindings.split_first() else {
        return Ok(boolean(effective_boolean_value(&evaluate(
            satisfies, context,
        )?)?));
    };
    let source = evaluate(&first.value, context)?;
    for item in source {
        let scoped = context
            .clone()
            .with_variable_name(first.name.clone(), XpathValue::singleton(item));
        let verdict = effective_boolean_value(&quantified(every, rest, satisfies, &scoped)?)?;
        if verdict != every {
            return Ok(boolean(verdict));
        }
    }
    Ok(boolean(every))
}

/// `fn:boolean`, the [effective boolean value](https://www.w3.org/TR/xpath-31/#id-ebv).
///
/// XPath 1.0 and XPath 2.0 agree here for every value XPath 1.0 can produce — a node-set is true
/// when it is non-empty, a string when it is non-empty, and a number when it is neither zero nor
/// `NaN` — so one implementation serves both.
///
/// # Errors
///
/// `FORG0006` for a sequence of several atomic values, a singleton of a type with no boolean
/// reading, or a function item.
pub(crate) fn effective_boolean_value(value: &XpathValue) -> XPathResult<bool> {
    value.effective_boolean_value()
}

/// `fn:number`, whose meaning genuinely differs between the versions.
///
/// * **XPath 1.0** converts a node-set by taking the *first node in document order* and reading
///   its string value; a boolean becomes `1` or `0`; anything unparseable becomes `NaN`.
/// * **XPath 2.0 and later** atomize, require at most one value, and cast it to `xs:double`,
///   yielding `NaN` when the cast fails.
///
/// # Errors
///
/// `XPTY0004` under XPath 2.0 semantics when atomization yields more than one value.
pub(crate) fn number_of(value: &XpathValue, context: &DynamicContext) -> XPathResult<f64> {
    if context.version().is_xpath_10() {
        return Ok(compare::number_10(value));
    }
    let Some(atomic) = value.atomize_at_most_one("the argument of fn:number")? else {
        return Ok(f64::NAN);
    };
    Ok(oxixml_fn::numeric::cast_to_double(&atomic))
}

/// Wraps a Rust `bool` as the singleton `xs:boolean` sequence.
pub(crate) fn boolean(value: bool) -> XpathValue {
    XpathValue::from(AtomicValue::boolean(value))
}

/// Atomizes `value`, replacing `xs:untypedAtomic` with `xs:double` — the promotion arithmetic
/// and `fn:number` apply.
pub(crate) fn atomize_for_arithmetic(value: &XpathValue) -> XPathResult<Vec<AtomicValue>> {
    let mut atomized = value.atomize()?;
    for entry in &mut atomized {
        if entry.atomic_type() == AtomicType::UntypedAtomic {
            // The promotion is a *cast*, so a lexical form that is not a number is `FORG0001`,
            // not the `NaN` that `fn:number` would produce.
            *entry = oxixml_fn::numeric::promote_untyped(entry)?;
        }
    }
    Ok(atomized)
}

/// `fn:string` of a whole value.
///
/// XPath 1.0 reads the string value of the *first node in document order* of a node-set; XPath
/// 2.0 and later require a sequence of at most one item.
///
/// # Errors
///
/// `XPTY0004` under XPath 2.0 semantics when the value holds more than one item.
pub(crate) fn string_of(value: &XpathValue, context: &DynamicContext) -> XPathResult<String> {
    if context.version().is_xpath_10() {
        return compare::string_10(value);
    }
    match value.as_slice() {
        [] => Ok(String::new()),
        [item] => item.string_value(),
        _ => Err(crate::error::XPathError::type_error(
            "a string is required, but the value holds more than one item",
        )),
    }
}

/// Whether every item is a node, which the set operators require.
pub(crate) fn require_nodes(
    value: &XpathValue,
    what: &str,
) -> XPathResult<Vec<oxixml_infoset::NodeRef>> {
    let mut nodes = Vec::with_capacity(value.len());
    for item in value.iter() {
        match item.as_item() {
            Some(Item::Node(node)) => nodes.push(node.clone()),
            _ => {
                return Err(crate::error::XPathError::type_error(format!(
                    "{what} requires node sequences, but was given {}",
                    item.describe()
                )));
            }
        }
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::StaticContext;
    use crate::version::XPathVersion;
    use oxixml_infoset::{Tree, XdmNode};
    use std::sync::Arc;

    fn context() -> DynamicContext {
        DynamicContext::new(Arc::new(StaticContext::new()))
    }

    #[test]
    fn effective_boolean_values_follow_the_specification() -> XPathResult<()> {
        assert!(!effective_boolean_value(&XpathValue::empty())?);
        assert!(effective_boolean_value(&XpathValue::from(
            AtomicValue::string("x")
        ))?);
        assert!(!effective_boolean_value(&XpathValue::from(
            AtomicValue::string("")
        ))?);
        assert!(!effective_boolean_value(&XpathValue::from(
            AtomicValue::double(f64::NAN)
        ))?);
        let tree = Tree::parse_str("<a/>")?;
        assert!(effective_boolean_value(&XpathValue::from(tree.root()))?);
        Ok(())
    }

    #[test]
    fn fn_number_differs_between_the_versions() -> XPathResult<()> {
        let tree = Tree::parse_str("<r><a>1</a><a>2</a></r>")?;
        let root = tree.document_element().expect("a document element");
        let nodes = XpathValue::from_iter(root.children());

        let ten = context().with_version(XPathVersion::XPath10);
        assert_eq!(number_of(&nodes, &ten)?, 1.0);

        let thirty_one = context().with_version(XPathVersion::XPath31);
        assert!(number_of(&nodes, &thirty_one).is_err());
        Ok(())
    }
}
