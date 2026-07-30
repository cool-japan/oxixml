//! Arithmetic, the range operator, the sequence operators and string concatenation.
//!
//! # Arithmetic, in two dialects
//!
//! XPath 1.0 has one numeric type. `+ - * div mod` put *both* operands through `number()` and
//! compute in IEEE doubles, so `"3" + 4` is `7`, `@n * 2` reads the attribute's text as a
//! number, and division by zero yields `INF`, `-INF` or `NaN` rather than an error.
//!
//! XPath 2.0 and later atomize instead: `xs:untypedAtomic` is promoted to `xs:double` (which is
//! what keeps `@n * 2` working on unvalidated input), the numeric tower promotes
//! `xs:integer` → `xs:decimal` → `xs:float` → `xs:double`, `xs:string` is a type error, an empty
//! operand yields the empty sequence, and `xs:decimal`/`xs:integer` division by zero raises
//! `FOAR0001`. Dates, times and durations take part in arithmetic here too, through
//! [`oxixml_fn::numeric`].
//!
//! # Sequence operators
//!
//! `union`, `intersect` and `except` require node sequences and produce node sequences in
//! document order with duplicates removed. `to` builds an ascending run of `xs:integer`s, empty
//! when the first bound exceeds the second.

use super::{atomize_for_arithmetic, evaluate, require_nodes};
use crate::ast::{BinaryOp, Expr};
use crate::context::DynamicContext;
use crate::error::{XPathError, XPathErrorCode, XPathResult};
use crate::value::XpathValue;
use oxixml_fn::numeric::{ArithOp, arithmetic, unary_minus};
use oxixml_infoset::{AtomicValue, NodeRef};
use std::collections::BTreeSet;

/// The largest sequence the range operator will materialize.
///
/// XPath does not bound `to`, but a `1 to 1000000000` in a hostile or careless expression must
/// not take the process down with it. Exceeding the limit raises `XPDY0130`, the code the
/// specification reserves for an implementation-defined limit.
const MAX_RANGE: i64 = 1_000_000;

/// Evaluates a binary operator.
///
/// # Errors
///
/// `XPTY0004` for a wrongly typed operand, `FOAR0001` for an exact division by zero.
pub(crate) fn binary(
    op: BinaryOp,
    left: &Expr,
    right: &Expr,
    context: &DynamicContext,
) -> XPathResult<XpathValue> {
    match op {
        BinaryOp::Union | BinaryOp::Intersect | BinaryOp::Except => {
            set_operation(op, left, right, context)
        }
        BinaryOp::Range => range(left, right, context),
        BinaryOp::Concat => {
            let left = concat_operand(&evaluate(left, context)?)?;
            let right = concat_operand(&evaluate(right, context)?)?;
            Ok(XpathValue::from(AtomicValue::string(format!(
                "{left}{right}"
            ))))
        }
        _ => arithmetic_operation(op, left, right, context),
    }
}

fn arithmetic_operation(
    op: BinaryOp,
    left: &Expr,
    right: &Expr,
    context: &DynamicContext,
) -> XPathResult<XpathValue> {
    let left = evaluate(left, context)?;
    let right = evaluate(right, context)?;
    if context.version().is_xpath_10() {
        let a = super::compare::number_10(&left);
        let b = super::compare::number_10(&right);
        return Ok(XpathValue::from(AtomicValue::double(arithmetic_10(
            op, a, b,
        ))));
    }
    let Some(a) = single_operand(&left, "the left operand of an arithmetic operator")? else {
        return Ok(XpathValue::empty());
    };
    let Some(b) = single_operand(&right, "the right operand of an arithmetic operator")? else {
        return Ok(XpathValue::empty());
    };
    let operation = match op {
        BinaryOp::Add => ArithOp::Add,
        BinaryOp::Subtract => ArithOp::Subtract,
        BinaryOp::Multiply => ArithOp::Multiply,
        BinaryOp::Divide => ArithOp::Divide,
        BinaryOp::IntegerDivide => ArithOp::IntegerDivide,
        BinaryOp::Modulus => ArithOp::Modulus,
        other => {
            return Err(XPathError::type_error(format!(
                "`{}` is not an arithmetic operator",
                other.as_str()
            )));
        }
    };
    Ok(XpathValue::from(arithmetic(operation, &a, &b)?))
}

/// XPath 1.0 arithmetic: IEEE doubles throughout, with no error cases at all.
fn arithmetic_10(op: BinaryOp, left: f64, right: f64) -> f64 {
    match op {
        BinaryOp::Add => left + right,
        BinaryOp::Subtract => left - right,
        BinaryOp::Multiply => left * right,
        BinaryOp::Divide => left / right,
        BinaryOp::Modulus => left % right,
        _ => f64::NAN,
    }
}

fn single_operand(value: &XpathValue, what: &str) -> XPathResult<Option<AtomicValue>> {
    let atomized = atomize_for_arithmetic(value)?;
    match atomized.len() {
        0 => Ok(None),
        1 => Ok(atomized.into_iter().next()),
        other => Err(XPathError::type_error(format!(
            "{what} must be at most one value but atomizes to {other}"
        ))),
    }
}

/// Unary `-` and `+`.
///
/// # Errors
///
/// `XPTY0004` when the operand atomizes to more than one value or to a non-numeric value.
pub(crate) fn unary(
    negate: bool,
    operand: &XpathValue,
    context: &DynamicContext,
) -> XPathResult<XpathValue> {
    if context.version().is_xpath_10() {
        let number = super::compare::number_10(operand);
        return Ok(XpathValue::from(AtomicValue::double(if negate {
            -number
        } else {
            number
        })));
    }
    let Some(value) = single_operand(operand, "the operand of a unary sign")? else {
        return Ok(XpathValue::empty());
    };
    if !negate {
        return Ok(XpathValue::from(oxixml_fn::numeric::unary_plus(&value)?));
    }
    Ok(XpathValue::from(unary_minus(&value)?))
}

fn range(left: &Expr, right: &Expr, context: &DynamicContext) -> XPathResult<XpathValue> {
    let Some(from) = bound(&evaluate(left, context)?, "the left operand of `to`")? else {
        return Ok(XpathValue::empty());
    };
    let Some(to) = bound(&evaluate(right, context)?, "the right operand of `to`")? else {
        return Ok(XpathValue::empty());
    };
    if from > to {
        return Ok(XpathValue::empty());
    }
    let count = to
        .checked_sub(from)
        .and_then(|span| span.checked_add(1))
        .ok_or_else(|| XPathError::type_error("the range operator overflows"))?;
    if count > MAX_RANGE {
        return Err(XPathError::new(
            XPathErrorCode::Xpdy0130,
            format!(
                "`{from} to {to}` would materialize {count} items, beyond this implementation's limit of {MAX_RANGE}"
            ),
        ));
    }
    let mut out = Vec::with_capacity(usize::try_from(count.min(4096)).unwrap_or(0));
    let mut current = from;
    loop {
        out.push(AtomicValue::integer(current));
        if current == to {
            break;
        }
        current += 1;
    }
    Ok(XpathValue::from_iter(out))
}

fn bound(value: &XpathValue, what: &str) -> XPathResult<Option<i64>> {
    let Some(atomic) = value.atomize_at_most_one(what)? else {
        return Ok(None);
    };
    let promoted = if atomic.atomic_type() == oxixml_infoset::AtomicType::UntypedAtomic {
        AtomicValue::parse(oxixml_infoset::AtomicType::Integer, &atomic.string_value())?
    } else {
        atomic
    };
    match promoted.data() {
        oxixml_infoset::AtomicData::Integer(value) => Ok(Some(i64::from(*value))),
        _ => Err(XPathError::type_error(format!(
            "{what} must be an xs:integer"
        ))),
    }
}

fn concat_operand(value: &XpathValue) -> XPathResult<String> {
    Ok(value
        .atomize_at_most_one("an operand of `||`")?
        .map(|value| value.string_value())
        .unwrap_or_default())
}

fn set_operation(
    op: BinaryOp,
    left: &Expr,
    right: &Expr,
    context: &DynamicContext,
) -> XPathResult<XpathValue> {
    let label = op.as_str();
    let left = require_nodes(&evaluate(left, context)?, label)?;
    let right = require_nodes(&evaluate(right, context)?, label)?;
    let mut result: Vec<NodeRef> = match op {
        BinaryOp::Union => {
            let mut all = left;
            all.extend(right);
            all
        }
        BinaryOp::Intersect => {
            let keys: BTreeSet<_> = right.iter().map(XdmOrder::key).collect();
            left.into_iter()
                .filter(|node| keys.contains(&XdmOrder::key(node)))
                .collect()
        }
        _ => {
            let keys: BTreeSet<_> = right.iter().map(XdmOrder::key).collect();
            left.into_iter()
                .filter(|node| !keys.contains(&XdmOrder::key(node)))
                .collect()
        }
    };
    result.sort();
    result.dedup();
    Ok(XpathValue::from_iter(result))
}

/// A tiny helper so that the set operators can build a lookup set from document-order keys.
trait XdmOrder {
    fn key(&self) -> oxixml_infoset::DocumentOrderKey;
}

impl XdmOrder for NodeRef {
    fn key(&self) -> oxixml_infoset::DocumentOrderKey {
        oxixml_infoset::XdmNode::document_order_key(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::StaticContext;
    use crate::version::XPathVersion;
    use std::sync::Arc;

    fn context(version: XPathVersion) -> DynamicContext {
        DynamicContext::new(Arc::new(StaticContext::new())).with_version(version)
    }

    fn literal(value: AtomicValue) -> Expr {
        Expr::Literal(value)
    }

    #[test]
    fn xpath_10_arithmetic_coerces_everything_to_doubles() -> XPathResult<()> {
        let context = context(XPathVersion::XPath10);
        let result = binary(
            BinaryOp::Add,
            &literal(AtomicValue::string("3")),
            &literal(AtomicValue::double(4.0)),
            &context,
        )?;
        assert_eq!(result.to_string(), "7");

        let divided = binary(
            BinaryOp::Divide,
            &literal(AtomicValue::double(1.0)),
            &literal(AtomicValue::double(0.0)),
            &context,
        )?;
        assert_eq!(divided.to_string(), "INF");
        Ok(())
    }

    #[test]
    fn xpath_20_arithmetic_is_typed() -> XPathResult<()> {
        let context = context(XPathVersion::XPath31);
        assert!(
            binary(
                BinaryOp::Add,
                &literal(AtomicValue::string("3")),
                &literal(AtomicValue::integer(4_i64)),
                &context,
            )
            .is_err()
        );
        let promoted = binary(
            BinaryOp::Add,
            &literal(AtomicValue::untyped_atomic("3")),
            &literal(AtomicValue::integer(4_i64)),
            &context,
        )?;
        assert_eq!(promoted.to_string(), "7");
        assert!(
            binary(
                BinaryOp::IntegerDivide,
                &literal(AtomicValue::integer(1_i64)),
                &literal(AtomicValue::integer(0_i64)),
                &context,
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn an_empty_operand_makes_the_result_empty() -> XPathResult<()> {
        let context = context(XPathVersion::XPath31);
        let result = binary(
            BinaryOp::Add,
            &Expr::Sequence(Vec::new()),
            &literal(AtomicValue::integer(1_i64)),
            &context,
        )?;
        assert!(result.is_empty());
        Ok(())
    }

    #[test]
    fn ranges_ascend_and_collapse() -> XPathResult<()> {
        let context = context(XPathVersion::XPath31);
        let ascending = binary(
            BinaryOp::Range,
            &literal(AtomicValue::integer(1_i64)),
            &literal(AtomicValue::integer(4_i64)),
            &context,
        )?;
        assert_eq!(ascending.to_string(), "1 2 3 4");
        let empty = binary(
            BinaryOp::Range,
            &literal(AtomicValue::integer(4_i64)),
            &literal(AtomicValue::integer(1_i64)),
            &context,
        )?;
        assert!(empty.is_empty());
        Ok(())
    }

    #[test]
    fn concatenation_treats_the_empty_sequence_as_the_empty_string() -> XPathResult<()> {
        let context = context(XPathVersion::XPath31);
        let joined = binary(
            BinaryOp::Concat,
            &literal(AtomicValue::string("a")),
            &Expr::Sequence(Vec::new()),
            &context,
        )?;
        assert_eq!(joined.to_string(), "a");
        Ok(())
    }

    #[test]
    fn set_operators_require_nodes() {
        let context = context(XPathVersion::XPath31);
        assert!(
            binary(
                BinaryOp::Union,
                &literal(AtomicValue::integer(1_i64)),
                &literal(AtomicValue::integer(2_i64)),
                &context,
            )
            .is_err()
        );
    }
}
