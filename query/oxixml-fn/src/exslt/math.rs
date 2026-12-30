//! [EXSLT Math](http://exslt.org/math/).

use super::{MATH_NAMESPACE, item_number, nodes, nodes_result, number, number_result, text};
use crate::error::FnResult;
use crate::registry::FunctionRegistry;
use oxixml_infoset::{Item, NodeRef, Sequence};
use std::hash::{BuildHasher, RandomState};

pub(super) fn register(registry: &mut FunctionRegistry) {
    registry.add(MATH_NAMESPACE, "min", 1, |_, arguments| {
        Ok(number_result(extreme(arguments, "math:min", f64::lt)?.0))
    });
    registry.add(MATH_NAMESPACE, "max", 1, |_, arguments| {
        Ok(number_result(extreme(arguments, "math:max", f64::gt)?.0))
    });
    registry.add(MATH_NAMESPACE, "lowest", 1, |_, arguments| {
        Ok(nodes_result(extreme(arguments, "math:lowest", f64::lt)?.1))
    });
    registry.add(MATH_NAMESPACE, "highest", 1, |_, arguments| {
        Ok(nodes_result(extreme(arguments, "math:highest", f64::gt)?.1))
    });
    for (local, function) in [
        ("abs", f64::abs as fn(f64) -> f64),
        ("sqrt", f64::sqrt),
        ("log", f64::ln),
        ("exp", f64::exp),
        ("sin", f64::sin),
        ("cos", f64::cos),
        ("tan", f64::tan),
        ("asin", f64::asin),
        ("acos", f64::acos),
        ("atan", f64::atan),
    ] {
        registry.add(MATH_NAMESPACE, local, 1, move |_, arguments| {
            Ok(number_result(function(number(arguments, 0)?)))
        });
    }
    registry.add(MATH_NAMESPACE, "power", 2, |_, arguments| {
        Ok(number_result(
            number(arguments, 0)?.powf(number(arguments, 1)?),
        ))
    });
    // The first argument is the y value.
    registry.add(MATH_NAMESPACE, "atan2", 2, |_, arguments| {
        Ok(number_result(
            number(arguments, 0)?.atan2(number(arguments, 1)?),
        ))
    });
    registry.add(MATH_NAMESPACE, "constant", 2, |_, arguments| {
        Ok(number_result(constant(
            &text(arguments, 0)?,
            number(arguments, 1)?,
        )))
    });
    registry.add(MATH_NAMESPACE, "random", 0, |_, _| {
        Ok(number_result(random()))
    });
}

/// The extreme value of a node-set and the nodes that have it: `NaN` and none when the set is
/// empty or a node in it is not a number.
fn extreme(
    arguments: &[Sequence],
    what: &str,
    beats: fn(&f64, &f64) -> bool,
) -> FnResult<(f64, Vec<NodeRef>)> {
    let mut best = f64::NAN;
    let mut holders = Vec::new();
    for node in nodes(arguments, 0, what)? {
        let value = item_number(&Item::Node(node.clone()))?;
        if value.is_nan() {
            return Ok((f64::NAN, Vec::new()));
        }
        if holders.is_empty() || beats(&value, &best) {
            best = value;
            holders.clear();
        }
        if value == best {
            holders.push(node);
        }
    }
    Ok((best, holders))
}

/// [`math:constant`](http://exslt.org/math/functions/constant/). EXSLT asks for "a set precision"
/// without saying of what; it is the number of decimal places here.
fn constant(name: &str, precision: f64) -> f64 {
    use std::f64::consts;
    let value = match name {
        "PI" => consts::PI,
        "E" => consts::E,
        // The name EXSLT gives it.
        "SQRRT2" | "SQRT2" => consts::SQRT_2,
        "LN2" => consts::LN_2,
        "LN10" => consts::LN_10,
        "LOG2E" => consts::LOG2_E,
        "SQRT1_2" => consts::FRAC_1_SQRT_2,
        _ => return f64::NAN,
    };
    if !(0.0..16.0).contains(&precision) {
        return if precision >= 16.0 { value } else { f64::NAN };
    }
    let places = precision as usize;
    format!("{value:.places$}").parse().unwrap_or(value)
}

/// A number from 0 to below 1, from the randomness the standard library keys its hash tables with.
fn random() -> f64 {
    let bits = RandomState::new().hash_one(0_u8);
    // The 53 bits a double holds exactly.
    (bits >> 11) as f64 / (1_u64 << 53) as f64
}
