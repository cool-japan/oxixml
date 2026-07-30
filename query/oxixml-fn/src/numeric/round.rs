//! The numeric functions of [F&O 3.1 §4.4](https://www.w3.org/TR/xpath-functions-31/#numeric-value-functions):
//! `fn:abs`, `fn:ceiling`, `fn:floor`, `fn:round` and `fn:round-half-to-even`.
//!
//! Every one of them returns a value of the *same primitive numeric type* as its argument:
//! `xs:integer` in, `xs:integer` out (including for the `xs:integer` restrictions such as
//! `xs:short`), `xs:decimal` in, `xs:decimal` out, and likewise for `xs:float` and `xs:double`.

use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_infoset::{AtomicData, AtomicType, AtomicValue};
use oxixml_xsd::{Decimal, Double, Float, Integer};

/// The largest scale factor an `xs:decimal` can be shifted by in one step: the type carries
/// eighteen fractional digits.
const DECIMAL_SCALE_LIMIT: i32 = 18;

fn overflow(what: &str) -> FnError {
    FnError::new(FnErrorCode::Foar0002, format!("numeric overflow in {what}"))
}

fn not_numeric(value: &AtomicValue, what: &str) -> FnError {
    FnError::new(
        FnErrorCode::Xpty0004,
        format!(
            "{what} expects a numeric argument, not {}",
            value.atomic_type()
        ),
    )
}

/// The type label the numeric functions give their result, given the argument's payload.
fn result_type(data: &AtomicData) -> Option<AtomicType> {
    Some(match data {
        AtomicData::Integer(_) => AtomicType::Integer,
        AtomicData::Decimal(_) => AtomicType::Decimal,
        AtomicData::Float(_) => AtomicType::Float,
        AtomicData::Double(_) => AtomicType::Double,
        _ => return None,
    })
}

/// [`fn:abs`](https://www.w3.org/TR/xpath-functions-31/#func-abs).
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] for a non-numeric argument, [`FnErrorCode::Foar0002`] when the
/// magnitude of the most negative `xs:integer` or `xs:decimal` cannot be represented.
///
/// # Examples
///
/// ```
/// use oxixml_fn::numeric::abs;
/// use oxixml_infoset::AtomicValue;
///
/// assert_eq!(abs(&AtomicValue::integer(10_i64))?.string_value(), "10");
/// assert_eq!(abs(&AtomicValue::integer(-10_i64))?.string_value(), "10");
/// assert_eq!(abs(&AtomicValue::double(-1.0e-2))?.string_value(), "0.01");
/// assert_eq!(abs(&AtomicValue::double(f64::NEG_INFINITY))?.string_value(), "INF");
/// # Ok::<(), oxixml_fn::FnError>(())
/// ```
pub fn abs(value: &AtomicValue) -> FnResult<AtomicValue> {
    let data = match value.data() {
        AtomicData::Integer(number) => {
            AtomicData::Integer(number.checked_abs().ok_or_else(|| overflow("fn:abs"))?)
        }
        AtomicData::Decimal(number) => {
            AtomicData::Decimal(number.checked_abs().ok_or_else(|| overflow("fn:abs"))?)
        }
        AtomicData::Float(number) => AtomicData::Float(number.abs()),
        AtomicData::Double(number) => AtomicData::Double(number.abs()),
        _ => return Err(not_numeric(value, "fn:abs")),
    };
    relabel(&data)
}

/// [`fn:ceiling`](https://www.w3.org/TR/xpath-functions-31/#func-ceiling).
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] for a non-numeric argument, [`FnErrorCode::Foar0002`] on overflow.
///
/// # Examples
///
/// ```
/// use oxixml_fn::numeric::ceiling;
/// use oxixml_infoset::{AtomicType, AtomicValue};
///
/// assert_eq!(ceiling(&AtomicValue::parse(AtomicType::Decimal, "10.5")?)?.string_value(), "11");
/// assert_eq!(ceiling(&AtomicValue::parse(AtomicType::Decimal, "-10.5")?)?.string_value(), "-10");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn ceiling(value: &AtomicValue) -> FnResult<AtomicValue> {
    let data = match value.data() {
        AtomicData::Integer(number) => AtomicData::Integer(*number),
        AtomicData::Decimal(number) => AtomicData::Decimal(
            number
                .checked_ceil()
                .ok_or_else(|| overflow("fn:ceiling"))?,
        ),
        AtomicData::Float(number) => AtomicData::Float(number.ceil()),
        AtomicData::Double(number) => AtomicData::Double(number.ceil()),
        _ => return Err(not_numeric(value, "fn:ceiling")),
    };
    relabel(&data)
}

/// [`fn:floor`](https://www.w3.org/TR/xpath-functions-31/#func-floor).
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] for a non-numeric argument, [`FnErrorCode::Foar0002`] on overflow.
///
/// # Examples
///
/// ```
/// use oxixml_fn::numeric::floor;
/// use oxixml_infoset::{AtomicType, AtomicValue};
///
/// assert_eq!(floor(&AtomicValue::parse(AtomicType::Decimal, "10.5")?)?.string_value(), "10");
/// assert_eq!(floor(&AtomicValue::parse(AtomicType::Decimal, "-10.5")?)?.string_value(), "-11");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn floor(value: &AtomicValue) -> FnResult<AtomicValue> {
    let data = match value.data() {
        AtomicData::Integer(number) => AtomicData::Integer(*number),
        AtomicData::Decimal(number) => {
            AtomicData::Decimal(number.checked_floor().ok_or_else(|| overflow("fn:floor"))?)
        }
        AtomicData::Float(number) => AtomicData::Float(number.floor()),
        AtomicData::Double(number) => AtomicData::Double(number.floor()),
        _ => return Err(not_numeric(value, "fn:floor")),
    };
    relabel(&data)
}

/// [`fn:round`](https://www.w3.org/TR/xpath-functions-31/#func-round): rounds to a multiple of
/// `10^-precision`, resolving a tie by choosing the value closer to positive infinity.
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] for a non-numeric argument, [`FnErrorCode::Foar0002`] on overflow.
///
/// # Examples
///
/// ```
/// use oxixml_fn::numeric::round;
/// use oxixml_infoset::{AtomicType, AtomicValue};
///
/// assert_eq!(round(&AtomicValue::parse(AtomicType::Decimal, "2.5")?, 0)?.string_value(), "3");
/// assert_eq!(round(&AtomicValue::parse(AtomicType::Decimal, "2.4999")?, 0)?.string_value(), "2");
/// assert_eq!(round(&AtomicValue::parse(AtomicType::Decimal, "-2.5")?, 0)?.string_value(), "-2");
/// assert_eq!(round(&AtomicValue::double(1.125), 2)?.string_value(), "1.13");
/// assert_eq!(round(&AtomicValue::double(8452.0), -2)?.string_value(), "8500");
/// assert_eq!(round(&AtomicValue::double(3.1415e0), 2)?.string_value(), "3.14");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn round(value: &AtomicValue, precision: i32) -> FnResult<AtomicValue> {
    rounded(value, precision, Tie::TowardsPositiveInfinity, "fn:round")
}

/// [`fn:round-half-to-even`](https://www.w3.org/TR/xpath-functions-31/#func-round-half-to-even):
/// rounds to a multiple of `10^-precision`, resolving a tie by choosing the even multiple.
///
/// # Errors
///
/// [`FnErrorCode::Xpty0004`] for a non-numeric argument, [`FnErrorCode::Foar0002`] on overflow.
///
/// # Examples
///
/// ```
/// use oxixml_fn::numeric::round_half_to_even;
/// use oxixml_infoset::{AtomicType, AtomicValue};
///
/// let decimal = |lexical| AtomicValue::parse(AtomicType::Decimal, lexical);
/// assert_eq!(round_half_to_even(&decimal("0.5")?, 0)?.string_value(), "0");
/// assert_eq!(round_half_to_even(&decimal("1.5")?, 0)?.string_value(), "2");
/// assert_eq!(round_half_to_even(&decimal("2.5")?, 0)?.string_value(), "2");
/// assert_eq!(round_half_to_even(&AtomicValue::double(35_612.25), -2)?.string_value(), "35600");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn round_half_to_even(value: &AtomicValue, precision: i32) -> FnResult<AtomicValue> {
    rounded(value, precision, Tie::TowardsEven, "fn:round-half-to-even")
}

/// How a value exactly half way between two multiples is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tie {
    /// `fn:round`: pick the multiple closer to positive infinity.
    TowardsPositiveInfinity,
    /// `fn:round-half-to-even`: pick the even multiple.
    TowardsEven,
}

fn rounded(value: &AtomicValue, precision: i32, tie: Tie, what: &str) -> FnResult<AtomicValue> {
    let data = match value.data() {
        AtomicData::Integer(number) => {
            if precision >= 0 {
                AtomicData::Integer(*number)
            } else {
                let scaled = round_decimal(Decimal::from(*number), precision, tie)
                    .ok_or_else(|| overflow(what))?;
                AtomicData::Integer(Integer::try_from(scaled).map_err(|_| overflow(what))?)
            }
        }
        AtomicData::Decimal(number) => AtomicData::Decimal(
            round_decimal(*number, precision, tie).ok_or_else(|| overflow(what))?,
        ),
        AtomicData::Float(number) => AtomicData::Float(Float::from(Double::from(round_f64(
            f64::from(*number),
            precision,
            tie,
        )))),
        AtomicData::Double(number) => {
            AtomicData::Double(Double::from(round_f64(f64::from(*number), precision, tie)))
        }
        _ => return Err(not_numeric(value, what)),
    };
    relabel(&data)
}

fn relabel(data: &AtomicData) -> FnResult<AtomicValue> {
    let atomic_type = result_type(data)
        .ok_or_else(|| FnError::new(FnErrorCode::Xpty0004, "the argument is not numeric"))?;
    Ok(AtomicValue::new(atomic_type, data.clone())?)
}

/// Rounds `value` to a multiple of `10^-precision`.
///
/// Precisions whose magnitude exceeds eighteen — the number of fractional digits an
/// `xs:decimal` carries — are applied by scaling in steps of `10^18`, because a single scale
/// factor would not be representable.
fn round_decimal(value: Decimal, precision: i32, tie: Tie) -> Option<Decimal> {
    if precision >= DECIMAL_SCALE_LIMIT {
        // An xs:decimal has at most eighteen fractional digits, so it is already rounded.
        return Some(value);
    }
    let mut scaled = value;
    let mut applied = 0_i32;
    while applied != precision {
        let step = (precision - applied).clamp(-DECIMAL_SCALE_LIMIT, DECIMAL_SCALE_LIMIT);
        let factor = decimal_power_of_ten(step.unsigned_abs())?;
        scaled = if step > 0 {
            scaled.checked_mul(factor)?
        } else {
            scaled.checked_div(factor)?
        };
        applied += step;
    }

    let rounded = round_decimal_to_integer(scaled, tie)?;

    let mut result = rounded;
    let mut undone = 0_i32;
    while undone != precision {
        let step = (precision - undone).clamp(-DECIMAL_SCALE_LIMIT, DECIMAL_SCALE_LIMIT);
        let factor = decimal_power_of_ten(step.unsigned_abs())?;
        result = if step > 0 {
            result.checked_div(factor)?
        } else {
            result.checked_mul(factor)?
        };
        undone += step;
    }
    Some(result)
}

fn decimal_power_of_ten(exponent: u32) -> Option<Decimal> {
    let power = 10_i64.checked_pow(exponent)?;
    Some(Decimal::from(power))
}

fn round_decimal_to_integer(value: Decimal, tie: Tie) -> Option<Decimal> {
    let floor = value.checked_floor()?;
    let fraction = value.checked_sub(floor)?;
    let half = Decimal::new(5, 1).ok()?;
    let one = Decimal::from(1_i64);
    match fraction.cmp(&half) {
        std::cmp::Ordering::Less => Some(floor),
        std::cmp::Ordering::Greater => floor.checked_add(one),
        std::cmp::Ordering::Equal => match tie {
            Tie::TowardsPositiveInfinity => floor.checked_add(one),
            Tie::TowardsEven => {
                let two = Decimal::from(2_i64);
                let remainder = floor.checked_rem_euclid(two)?;
                if remainder == Decimal::from(0_i64) {
                    Some(floor)
                } else {
                    floor.checked_add(one)
                }
            }
        },
    }
}

fn round_f64(value: f64, precision: i32, tie: Tie) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let scale = 10_f64.powi(precision);
    let scaled = value * scale;
    if !scaled.is_finite() {
        return value;
    }
    let rounded = round_f64_to_integer(scaled, tie);
    let result = rounded / scale;
    if result == 0.0 && value.is_sign_negative() {
        // fn:round(-0.2) is -0.0E0, not 0.0E0.
        -0.0
    } else {
        result
    }
}

fn round_f64_to_integer(value: f64, tie: Tie) -> f64 {
    let floor = value.floor();
    let fraction = value - floor;
    if fraction < 0.5 {
        floor
    } else if fraction > 0.5 {
        floor + 1.0
    } else {
        match tie {
            Tie::TowardsPositiveInfinity => floor + 1.0,
            Tie::TowardsEven => {
                if floor.rem_euclid(2.0) == 0.0 {
                    floor
                } else {
                    floor + 1.0
                }
            }
        }
    }
}

/// Rounds `value` to the nearest integer exactly as `fn:round` does, resolving a tie towards
/// positive infinity. This is the rule the duration scaling operators of F&O §8.4 apply.
#[must_use]
pub(crate) fn round_f64_half_up(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    round_f64_to_integer(value, Tie::TowardsPositiveInfinity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(lexical: &str) -> AtomicValue {
        AtomicValue::parse(AtomicType::Decimal, lexical).expect("a valid xs:decimal")
    }

    #[test]
    fn abs_examples_from_the_specification() -> FnResult<()> {
        assert_eq!(abs(&AtomicValue::integer(10_i64))?.string_value(), "10");
        assert_eq!(abs(&AtomicValue::integer(-10_i64))?.string_value(), "10");
        assert_eq!(abs(&AtomicValue::double(-1.0e-2))?.string_value(), "0.01");
        assert_eq!(
            abs(&AtomicValue::double(f64::NEG_INFINITY))?.string_value(),
            "INF"
        );
        assert!(abs(&AtomicValue::double(f64::NAN))?.is_nan());
        assert!(abs(&AtomicValue::string("x")).is_err());
        Ok(())
    }

    #[test]
    fn ceiling_and_floor_examples_from_the_specification() -> FnResult<()> {
        assert_eq!(ceiling(&decimal("10.5"))?.string_value(), "11");
        assert_eq!(ceiling(&decimal("-10.5"))?.string_value(), "-10");
        assert_eq!(floor(&decimal("10.5"))?.string_value(), "10");
        assert_eq!(floor(&decimal("-10.5"))?.string_value(), "-11");
        assert_eq!(ceiling(&AtomicValue::integer(7_i64))?.string_value(), "7");
        assert_eq!(floor(&AtomicValue::integer(7_i64))?.string_value(), "7");
        Ok(())
    }

    #[test]
    #[expect(
        clippy::approx_constant,
        reason = "the specification's fn:round example is literally 3.1415e0"
    )]
    fn round_examples_from_the_specification() -> FnResult<()> {
        assert_eq!(round(&decimal("2.5"), 0)?.string_value(), "3");
        assert_eq!(round(&decimal("2.4999"), 0)?.string_value(), "2");
        assert_eq!(round(&decimal("-2.5"), 0)?.string_value(), "-2");
        assert_eq!(round(&AtomicValue::integer(1_i64), 0)?.string_value(), "1");
        assert_eq!(
            round(&AtomicValue::double(1.125), 2)?.string_value(),
            "1.13"
        );
        assert_eq!(
            round(&AtomicValue::double(8452.0), -2)?.string_value(),
            "8500"
        );
        assert_eq!(
            round(&AtomicValue::double(3.1415e0), 2)?.string_value(),
            "3.14"
        );
        Ok(())
    }

    #[test]
    fn round_preserves_negative_zero() -> FnResult<()> {
        let rounded = round(&AtomicValue::double(-0.2), 0)?;
        assert_eq!(rounded.string_value(), "-0");
        Ok(())
    }

    #[test]
    fn round_half_to_even_examples_from_the_specification() -> FnResult<()> {
        assert_eq!(round_half_to_even(&decimal("0.5"), 0)?.string_value(), "0");
        assert_eq!(round_half_to_even(&decimal("1.5"), 0)?.string_value(), "2");
        assert_eq!(round_half_to_even(&decimal("2.5"), 0)?.string_value(), "2");
        assert_eq!(
            round_half_to_even(&AtomicValue::double(3.567_812_e3), 2)?.string_value(),
            "3567.81"
        );
        assert_eq!(
            round_half_to_even(&AtomicValue::double(4.7564e-3), 2)?.string_value(),
            "0"
        );
        assert_eq!(
            round_half_to_even(&AtomicValue::double(35_612.25), -2)?.string_value(),
            "35600"
        );
        Ok(())
    }

    #[test]
    fn integers_round_at_negative_precision() -> FnResult<()> {
        assert_eq!(
            round(&AtomicValue::integer(8452_i64), -2)?.string_value(),
            "8500"
        );
        assert_eq!(
            round_half_to_even(&AtomicValue::integer(8450_i64), -2)?.string_value(),
            "8400"
        );
        Ok(())
    }

    #[test]
    fn results_keep_the_primitive_type_of_the_argument() -> FnResult<()> {
        let short = AtomicValue::parse(AtomicType::Short, "-5")?;
        assert_eq!(abs(&short)?.atomic_type(), AtomicType::Integer);
        assert_eq!(ceiling(&decimal("1.5"))?.atomic_type(), AtomicType::Decimal);
        assert_eq!(
            floor(&AtomicValue::float(1.5_f32))?.atomic_type(),
            AtomicType::Float
        );
        Ok(())
    }
}
