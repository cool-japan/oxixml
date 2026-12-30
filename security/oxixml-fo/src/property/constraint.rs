//! The ranges of property values.
//!
//! The definitions of the properties treat a value that is out of range in
//! three ways: it is an error, it stands for zero, or it is rounded to the
//! nearest one that is in range. In addition no value is infinite, and no length
//! is larger than [`Length::MAX`].

use crate::property::datatype::{Length, Linear, Measure};
use crate::property::id::PropertyId;
use crate::property::key::PropertyKey;
use crate::property::value::Value;

/// What a negative length or percentage means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Negative {
    /// It is a value like any other, or the specification does not say.
    Allowed,
    /// "Negative values are not permitted" or "are illegal".
    Error,
    /// "If a negative value is specified, it is treated as zero."
    Zero,
}

fn negative(key: PropertyKey) -> Negative {
    use PropertyId as P;
    match key.id {
        // §7.16.4: a negative component is "interpreted as 0pt", but a negative
        // value of the property itself is illegal.
        P::LineHeight if key.component.is_some() => Negative::Zero,
        P::LineHeight
        | P::FontSize
        | P::BorderBeforeWidth
        | P::BorderAfterWidth
        | P::BorderStartWidth
        | P::BorderEndWidth
        | P::BorderTopWidth
        | P::BorderBottomWidth
        | P::BorderLeftWidth
        | P::BorderRightWidth
        | P::BorderSeparation
        | P::ChangeBarWidth
        | P::PaddingBefore
        | P::PaddingAfter
        | P::PaddingStart
        | P::PaddingEnd
        | P::PaddingTop
        | P::PaddingBottom
        | P::PaddingLeft
        | P::PaddingRight
        | P::Height
        | P::Width => Negative::Error,
        // §5.3.3 makes components of the progression dimensions of the four
        // `min-` and `max-` properties, whose definitions do not say more.
        P::MinHeight
        | P::MaxHeight
        | P::MinWidth
        | P::MaxWidth
        | P::BlockProgressionDimension
        | P::InlineProgressionDimension
        | P::ColumnGap
        | P::Extent => Negative::Zero,
        _ => Negative::Allowed,
    }
}

/// The smallest count for the properties whose definitions say "If a
/// non-positive or non-integer value is provided, the value will be rounded to
/// the nearest integer value greater than or equal to 1", or 0.
fn smallest_count(id: PropertyId) -> Option<i64> {
    use PropertyId as P;
    match id {
        P::ColumnCount
        | P::ColumnNumber
        | P::NumberColumnsRepeated
        | P::NumberColumnsSpanned
        | P::NumberRowsSpanned
        | P::HyphenationPushCharacterCount
        | P::HyphenationRemainCharacterCount
        | P::HyphenationLadderCount
        | P::InitialPageNumber => Some(1),
        P::MaximumRepeats => Some(0),
        _ => None,
    }
}

/// Whether a sum is negative whatever its percentage refers to.
fn is_negative(linear: Linear) -> bool {
    let length = linear.length.points();
    length <= 0.0 && linear.percent <= 0.0 && (length < 0.0 || linear.percent < 0.0)
}

fn is_negative_measure(measure: Measure) -> bool {
    match measure {
        Measure::Length(length) => length.points() < 0.0,
        Measure::Percent(percent) => percent < 0.0,
        Measure::Linear(linear) => is_negative(linear),
        Measure::Auto => false,
    }
}

/// Every length and percentage of a value.
fn for_each_measure(value: &mut Value, visit: &mut dyn FnMut(&mut Measure)) {
    // A scalar is visited as the measure it is; `visit` sets one to zero or
    // leaves it alone.
    let mut scalar = |measure: Measure| {
        let mut visited = measure;
        visit(&mut visited);
        (visited != measure).then_some(Value::Length(Length::ZERO))
    };
    let replacement = match value {
        Value::Length(length) => scalar(Measure::Length(*length)),
        Value::Percent(percent) => scalar(Measure::Percent(*percent)),
        Value::Linear(linear) | Value::ColumnWidth { fixed: linear, .. } => {
            scalar(Measure::Linear(*linear))
        }
        Value::Space(space) => {
            visit(&mut space.minimum);
            visit(&mut space.optimum);
            visit(&mut space.maximum);
            None
        }
        Value::LengthRange(range) => {
            visit(&mut range.minimum);
            visit(&mut range.optimum);
            visit(&mut range.maximum);
            None
        }
        Value::LengthConditional(conditional) => {
            visit(&mut conditional.length);
            None
        }
        Value::LengthBpIp(value) => {
            visit(&mut value.block_progression_direction);
            visit(&mut value.inline_progression_direction);
            None
        }
        Value::Shape(shape) => {
            visit(&mut shape.top);
            visit(&mut shape.right);
            visit(&mut shape.bottom);
            visit(&mut shape.left);
            None
        }
        Value::List(items) => {
            for item in items {
                for_each_measure(item, visit);
            }
            None
        }
        _ => None,
    };
    if let Some(replacement) = replacement {
        *value = replacement;
    }
}

/// Whether a measure is finite and no larger than [`Length::MAX`]. Percentages
/// have the same bound, in percent.
fn is_bounded(measure: Measure) -> bool {
    let within = |number: f64| number.abs() <= Length::MAX.points();
    match measure {
        Measure::Length(length) => within(length.points()),
        Measure::Percent(percent) => within(percent),
        Measure::Linear(linear) => {
            within(linear.length.points()) && within(f64::from(linear.percent))
        }
        Measure::Auto => true,
    }
}

/// Brings the value specified for `key` into its range.
///
/// # Errors
///
/// Says what is wrong with a value that the property must not have.
pub(crate) fn constrain(key: PropertyKey, value: &mut Value) -> Result<(), &'static str> {
    if matches!(value, Value::Keyword(_) | Value::Color(_) | Value::Text(_)) {
        return Ok(());
    }

    let mut bounded = true;
    for_each_measure(value, &mut |measure| bounded &= is_bounded(*measure));
    match value {
        Value::Number(number) | Value::Angle(number) | Value::ProportionalColumnWidth(number) => {
            bounded &= number.is_finite();
        }
        Value::ColumnWidth { share, .. } => bounded &= share.is_finite(),
        _ => {}
    }
    if !bounded {
        return Err("the value is too large");
    }

    let rule = negative(key);
    if rule != Negative::Allowed {
        let mut found = false;
        for_each_measure(value, &mut |measure| {
            if is_negative_measure(*measure) {
                found = true;
                if rule == Negative::Zero {
                    *measure = Measure::ZERO;
                }
            }
        });
        // The `<number>` of `line-height`.
        found |= matches!(value, Value::Number(number) if *number < 0.0)
            || matches!(value, Value::Integer(number) if *number < 0 && key.component.is_none());
        if found && rule == Negative::Error {
            return Err("a negative value is not allowed here");
        }
    }

    if let Some(smallest) = smallest_count(key.id) {
        match value {
            // `round()` of §5.10.1 takes a half towards positive infinity.
            Value::Number(number) => *number = (*number + 0.5).floor().max(smallest as f64),
            Value::Integer(number) => *number = (*number).max(smallest),
            _ => {}
        }
    }
    match (key.id, &*value) {
        // §7.9.9 has the hundreds only. The numbers between them have been
        // accepted all along; CSS Fonts 4 gives them a meaning.
        (PropertyId::FontWeight, Value::Integer(..100 | 901..)) => {
            Err("a font weight is between 100 and 900")
        }
        _ => Ok(()),
    }
}
