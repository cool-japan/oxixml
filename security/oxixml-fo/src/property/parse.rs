//! Turning the text of a property specification into a computed [`Value`].
//!
//! This is the second half of *refinement*: the attribute text has already had
//! any shorthand expanded (see [`shorthand`](crate::property::shorthand)), so
//! what arrives here is the specification of a single property — or of a single
//! component of a compound one — which is evaluated as an expression and then
//! converted into the datatype the property expects.

use std::sync::LazyLock;

use crate::error::{FoError, Result};
use crate::property::constraint::constrain;
use crate::property::datatype::{
    Color, Conditionality, Keep, KeepValue, Length, LengthBpIp, LengthConditional, LengthRange,
    Linear, Measure, Precedence, Shape, Space,
};
use crate::property::expr::{Eval, EvalContext, evaluate_text};
use crate::property::id::PropertyId;
use crate::property::key::PropertyKey;
use crate::property::lexer::{is_core_function, is_name, parenthesized};
use crate::property::spec::{Compound, PercentBase, PropertySpec, forms};
use crate::property::value::Value;

/// The outcome of parsing one property specification.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Specified {
    /// The literal keyword `inherit`.
    Inherit,
    /// A computed value.
    Value(Value),
}

/// How the items of a list-valued property are separated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Separator {
    /// Items are separated by commas, e.g. `font-family`.
    Comma,
    /// Items are separated by whitespace, e.g. `text-decoration`.
    Whitespace,
}

fn list_kind(id: PropertyId) -> Option<Separator> {
    match id {
        PropertyId::FontFamily | PropertyId::VoiceFamily => Some(Separator::Comma),
        PropertyId::SourceDocument
        | PropertyId::SwitchTo
        | PropertyId::TextDecoration
        | PropertyId::AllowedHeightScale
        | PropertyId::AllowedWidthScale => Some(Separator::Whitespace),
        _ => None,
    }
}

/// Border widths named by the `thin`, `medium` and `thick` keywords.
///
/// XSL 1.1 §7.8.9 leaves these to the implementation; the values below are the
/// ones Apache FOP uses, so that documents render identically.
#[must_use]
pub(crate) fn border_width_keyword(keyword: &str) -> Option<Length> {
    Some(Length::from_points(match keyword {
        "thin" => 0.5,
        "medium" => 1.0,
        "thick" => 2.0,
        _ => return None,
    }))
}

/// The length that a keyword of a `<border-width>` stands for, §7.8.9.
fn border_width(spec: &PropertySpec, value: &Value) -> Option<Length> {
    // Not `font-size`, `volume` and others with a `medium` of their own.
    spec.accepts_keyword("thin")
        .then(|| border_width_keyword(value.as_keyword()?))?
}

/// The `<absolute-size>` scale of CSS2, with the recommended scaling factor of
/// 1.2 between neighbours, starting from the length `medium` stands for.
#[must_use]
pub(crate) fn absolute_font_size(keyword: &str, medium: Length) -> Option<Length> {
    let steps = match keyword {
        "xx-small" => -3,
        "x-small" => -2,
        "small" => -1,
        "medium" => 0,
        "large" => 1,
        "x-large" => 2,
        "xx-large" => 3,
        _ => return None,
    };
    Some(medium * 1.2_f64.powi(steps))
}

/// Splits `input` at top-level commas, ignoring those inside parentheses or
/// quotes. Parts may be empty.
pub(crate) fn split_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    scan_top_level(input, |index, character| {
        if character == ',' {
            parts.push(input[start..index].trim());
            start = index + 1;
        }
    });
    parts.push(input[start..].trim());
    parts
}

/// Calls `visit` with every character that is outside parentheses and quotes.
fn scan_top_level(input: &str, mut visit: impl FnMut(usize, char)) {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (index, character) in input.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(character),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            _ if depth == 0 => visit(index, character),
            _ => {}
        }
    }
}

/// Splits `input` at top-level separators, ignoring anything inside parentheses
/// or quotes, and drops empty parts.
///
/// Whitespace around a binary operator does not separate two values:
/// `3mm + 1mm` is one of them.
pub(crate) fn split_top_level(input: &str, separator: Separator) -> Vec<&str> {
    if separator == Separator::Comma {
        let mut parts = split_commas(input);
        parts.retain(|part| !part.is_empty());
        return parts;
    }
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    scan_top_level(input, |index, character| {
        if character.is_whitespace() {
            if start < index {
                words.push((start, index));
            }
            start = index + character.len_utf8();
        }
    });
    if start < input.len() {
        words.push((start, input.len()));
    }

    let mut parts: Vec<(usize, usize)> = Vec::with_capacity(words.len());
    let mut open = false;
    for (start, end) in words {
        let operator = matches!(&input[start..end], "+" | "-" | "*" | "div" | "mod");
        match parts.last_mut() {
            Some(previous) if operator || open => previous.1 = end,
            _ => parts.push((start, end)),
        }
        open = operator;
    }
    parts
        .into_iter()
        .map(|(start, end)| &input[start..end])
        .collect()
}

/// The name and the arguments of a function call, if `input` is nothing else.
pub(crate) fn whole_call(input: &str) -> Option<(&str, &str)> {
    if !input.ends_with(')') {
        return None;
    }
    let open = input.find('(')?;
    let name = input[..open].trim_end();
    let is_name = name.starts_with(|c: char| c.is_alphabetic())
        && name.chars().all(|c| c.is_alphanumeric() || c == '-');
    let (arguments, length) = parenthesized(&input[open..])?;
    (is_name && open + length == input.len()).then_some((name, arguments))
}

/// The value of a call of a function that is not in the core library, if
/// `input` is such a call and the caller of refinement knows the function.
///
/// It has to be asked before anything else is made of the text, because what
/// is not an expression may still be a URI or a string.
fn foreign_value(input: &str, context: &dyn EvalContext) -> Option<Result<Value>> {
    let (name, arguments) = whole_call(input)?;
    if matches!(name, "url" | "rect") || is_core_function(name, context.extensions()) {
        return None;
    }
    context.foreign_function(name, arguments)
}

/// Extracts the IRI from a `url( … )` specification.
///
/// ```text
/// <uri-specification> ::= "url(" S? ("'" | '"')? IRI ("'" | '"')? S? ")"
/// ```
#[must_use]
pub(crate) fn parse_uri_specification(input: &str) -> Option<&str> {
    let trimmed = input.trim();
    let rest = trimmed.strip_prefix("url(")?;
    let inner = rest.strip_suffix(')')?.trim();
    let unquoted = if let Some(stripped) = inner.strip_prefix('"') {
        stripped.strip_suffix('"')?
    } else if let Some(stripped) = inner.strip_prefix('\'') {
        stripped.strip_suffix('\'')?
    } else {
        inner
    };
    Some(unquoted)
}

fn parse_measure(raw: &str, context: &dyn EvalContext) -> Result<Measure> {
    let trimmed = raw.trim();
    if trimmed == "auto" {
        return Ok(Measure::Auto);
    }
    match evaluate_text(trimmed, context)? {
        Eval::Numeric { value, power: 1 } => Ok(Measure::Length(Length::from_points(value))),
        Eval::Numeric {
            value: 0.0,
            power: 0,
        } => Ok(Measure::ZERO),
        Eval::Percent(percent) => Ok(Measure::Percent(percent)),
        Eval::Partial { linear, share: 0.0 } => Ok(Measure::Linear(linear)),
        Eval::Token("auto") => Ok(Measure::Auto),
        Eval::Value(Value::Length(length)) => Ok(Measure::Length(length)),
        Eval::Value(Value::Percent(percent)) => Ok(Measure::Percent(percent)),
        Eval::Value(value) => value.as_measure().ok_or_else(|| {
            FoError::invalid_value(context.property_name(), trimmed, "expected a length")
        }),
        other => Err(FoError::invalid_value(
            context.property_name(),
            trimmed,
            format!("expected a length, got {other}"),
        )),
    }
}

fn parse_integer(raw: &str, context: &dyn EvalContext) -> Result<i64> {
    match evaluate_text(raw.trim(), context)? {
        Eval::Numeric { value, power: 0 } => Ok(value.round() as i64),
        other => Err(FoError::invalid_value(
            context.property_name(),
            raw,
            format!("expected an integer, got {other}"),
        )),
    }
}

/// Parses the value of one component of a compound property.
fn parse_component(
    spec: &PropertySpec,
    component: &str,
    raw: &str,
    context: &dyn EvalContext,
) -> Result<Value> {
    let trimmed = raw.trim();
    if let Some(value) = component_from_function(spec.compound, component, trimmed, context) {
        return Ok(value);
    }
    match (spec.compound, component) {
        (Compound::Space | Compound::LengthConditional, "conditionality") => {
            match Conditionality::parse(trimmed) {
                Some(conditionality) => Ok(Value::keyword(conditionality.name())),
                None => Err(FoError::invalid_value(
                    spec.name,
                    trimmed,
                    "expected discard or retain",
                )),
            }
        }
        (Compound::Space, "precedence") => {
            if trimmed == "force" {
                return Ok(Value::keyword("force"));
            }
            Ok(Value::Integer(parse_integer(trimmed, context)?))
        }
        (Compound::Keep, _) => match KeepValue::parse(trimmed) {
            Some(KeepValue::Auto) => Ok(Value::keyword("auto")),
            Some(KeepValue::Always) => Ok(Value::keyword("always")),
            Some(KeepValue::Strength(strength)) => Ok(Value::Integer(i64::from(strength))),
            None => Ok(Value::Integer(parse_integer(trimmed, context)?)),
        },
        (Compound::None, _) => Err(FoError::UnknownComponent {
            property: spec.name.to_owned(),
            component: component.to_owned(),
        }),
        _ => {
            if spec.accepts_keyword(trimmed)
                && let Some(length) = border_width_keyword(trimmed)
            {
                return Ok(Value::Length(length));
            }
            parse_measure(trimmed, context).map(measure_value)
        }
    }
}

/// The scalar value that a measure is.
fn measure_value(measure: Measure) -> Value {
    match measure {
        Measure::Length(length) => Value::Length(length),
        Measure::Percent(percent) => Value::Percent(percent),
        Measure::Linear(linear) => Value::Linear(linear),
        Measure::Auto => Value::keyword("auto"),
    }
}

/// The value of a component that is no length, if it is given by a property
/// value function: `space-after.precedence="from-parent()"`.
fn component_from_function(
    compound: Compound,
    component: &str,
    input: &str,
    context: &dyn EvalContext,
) -> Option<Value> {
    let (name, _) = input.split_once('(')?;
    if !is_property_value_function(name.trim_end()) {
        return None;
    }
    let Eval::Value(value) = evaluate_text(input, context).ok()? else {
        return None;
    };
    let is_value = match (compound, component) {
        (Compound::Space | Compound::LengthConditional, "conditionality") => {
            value.is_keyword("discard") || value.is_keyword("retain")
        }
        (Compound::Space, "precedence") => {
            value.is_keyword("force") || matches!(value, Value::Integer(_))
        }
        (Compound::Keep, _) => {
            value.is_keyword("auto")
                || value.is_keyword("always")
                || matches!(value, Value::Integer(_))
        }
        _ => false,
    };
    is_value.then_some(value)
}

/// Reads a component of a compound value: the opposite of [`set_component`].
pub(crate) fn component_of(value: &Value, component: &str) -> Value {
    let conditionality = |value: Conditionality| Value::keyword(value.name());
    match (value, component) {
        (Value::Space(space), "minimum") => measure_value(space.minimum),
        (Value::Space(space), "optimum") => measure_value(space.optimum),
        (Value::Space(space), "maximum") => measure_value(space.maximum),
        (Value::Space(space), "precedence") => match space.precedence {
            Precedence::Force => Value::keyword("force"),
            Precedence::Value(number) => Value::Integer(i64::from(number)),
        },
        (Value::Space(space), "conditionality") => conditionality(space.conditionality),
        (Value::LengthRange(range), "minimum") => measure_value(range.minimum),
        (Value::LengthRange(range), "optimum") => measure_value(range.optimum),
        (Value::LengthRange(range), "maximum") => measure_value(range.maximum),
        (Value::LengthConditional(value), "length") => measure_value(value.length),
        (Value::LengthConditional(value), "conditionality") => conditionality(value.conditionality),
        (Value::LengthBpIp(value), "block-progression-direction") => {
            measure_value(value.block_progression_direction)
        }
        (Value::LengthBpIp(value), "inline-progression-direction") => {
            measure_value(value.inline_progression_direction)
        }
        (Value::Keep(keep), _) => {
            let strength = match component {
                "within-line" => keep.within_line,
                "within-column" => keep.within_column,
                _ => keep.within_page,
            };
            match strength {
                KeepValue::Auto => Value::keyword("auto"),
                KeepValue::Always => Value::keyword("always"),
                KeepValue::Strength(strength) => Value::Integer(i64::from(strength)),
            }
        }
        _ => Value::Absent,
    }
}

/// The nearest number that a precedence or the strength of a keep can have.
fn saturate(number: i64) -> i32 {
    i32::try_from(number).unwrap_or(if number < 0 { i32::MIN } else { i32::MAX })
}

fn measure_of(value: &Value) -> Measure {
    value.as_measure().unwrap_or(Measure::Auto)
}

/// Applies a component value onto an existing compound value.
pub(crate) fn set_component(base: &mut Value, compound: Compound, component: &str, value: &Value) {
    match (compound, base) {
        (Compound::Space, Value::Space(space)) => match component {
            "minimum" => space.minimum = measure_of(value),
            "optimum" => space.optimum = measure_of(value),
            "maximum" => space.maximum = measure_of(value),
            "precedence" => {
                space.precedence = match value {
                    Value::Keyword(keyword) if &**keyword == "force" => Precedence::Force,
                    other => Precedence::Value(saturate(other.as_integer().unwrap_or(0))),
                }
            }
            "conditionality" => {
                space.conditionality = value
                    .as_str()
                    .and_then(Conditionality::parse)
                    .unwrap_or_default();
            }
            _ => {}
        },
        (Compound::LengthRange, Value::LengthRange(range)) => match component {
            "minimum" => range.minimum = measure_of(value),
            "optimum" => range.optimum = measure_of(value),
            "maximum" => range.maximum = measure_of(value),
            _ => {}
        },
        (Compound::LengthConditional, Value::LengthConditional(conditional)) => match component {
            "length" => conditional.length = measure_of(value),
            "conditionality" => {
                conditional.conditionality = value
                    .as_str()
                    .and_then(Conditionality::parse)
                    .unwrap_or_default();
            }
            _ => {}
        },
        (Compound::LengthBpIp, Value::LengthBpIp(bp_ip)) => match component {
            "block-progression-direction" => bp_ip.block_progression_direction = measure_of(value),
            "inline-progression-direction" => {
                bp_ip.inline_progression_direction = measure_of(value)
            }
            _ => {}
        },
        (Compound::Keep, Value::Keep(keep)) => {
            let keep_value = match value {
                Value::Keyword(keyword) if &**keyword == "always" => KeepValue::Always,
                Value::Keyword(_) => KeepValue::Auto,
                other => other.as_integer().map_or(KeepValue::Auto, |strength| {
                    KeepValue::Strength(saturate(strength))
                }),
            };
            match component {
                "within-line" => keep.within_line = keep_value,
                "within-column" => keep.within_column = keep_value,
                "within-page" => keep.within_page = keep_value,
                _ => {}
            }
        }
        _ => {}
    }
}

fn parse_shape(spec: &PropertySpec, raw: &str, context: &dyn EvalContext) -> Result<Value> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix("rect")
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
        .ok_or_else(|| {
            FoError::invalid_value(
                spec.name,
                trimmed,
                "expected `rect(<top> <right> <bottom> <left>)`",
            )
        })?;
    let inner = inner.replace(',', " ");
    let parts = split_top_level(&inner, Separator::Whitespace);
    let [top, right, bottom, left] = parts.as_slice() else {
        return Err(FoError::invalid_value(
            spec.name,
            trimmed,
            "`rect()` takes exactly four offsets",
        ));
    };
    Ok(Value::Shape(Shape {
        top: parse_measure(top, context)?,
        right: parse_measure(right, context)?,
        bottom: parse_measure(bottom, context)?,
        left: parse_measure(left, context)?,
    }))
}

/// Why `found` is not a value of a property that has no such keyword.
fn wrong_keyword(spec: &PropertySpec, found: &str) -> String {
    let expected = [
        (forms::COLOR, "a colour"),
        (forms::LENGTH, "a length"),
        (forms::PERCENT, "a percentage"),
        (forms::INTEGER, "an integer"),
        (forms::NUMBER, "a number"),
        (forms::CHARACTER, "a single character"),
        (forms::ANGLE, "an angle"),
    ];
    let expected = expected.iter().find(|(form, _)| spec.accepts(*form));
    let keywords = spec.keywords.join(", ");
    match (expected, spec.keywords) {
        (Some((_, name)), []) => format!("`{found}` is not {name}"),
        (Some((_, name)), _) => {
            format!("`{found}` is not {name}, and it is not one of [{keywords}]")
        }
        (None, []) => format!("`{found}` is not a value of this property"),
        (None, _) => format!("`{found}` is not one of [{keywords}]"),
    }
}

fn color_name(token: &str, context: &dyn EvalContext) -> Option<Color> {
    Color::from_keyword(token).or_else(|| {
        (context.extensions().color_notations && token.contains(|c: char| c.is_ascii_uppercase()))
            .then(|| Color::from_keyword(&token.to_ascii_lowercase()))
            .flatten()
    })
}

/// The properties with a `<string>` or `<name>` that cannot be empty.
fn is_never_empty(id: PropertyId) -> bool {
    matches!(
        id,
        PropertyId::FontFamily
            | PropertyId::VoiceFamily
            | PropertyId::Country
            | PropertyId::Language
            | PropertyId::Script
            | PropertyId::TextAlign
    )
}

fn convert(
    spec: &PropertySpec,
    raw: &str,
    value: Eval<'_>,
    context: &dyn EvalContext,
) -> Result<Value> {
    let accepts = |mask: u32| spec.forms & mask != 0;
    match value {
        Eval::Token(token) => {
            if spec.accepts_keyword(token) {
                return Ok(Value::keyword(token));
            }
            if accepts(forms::COLOR)
                && let Some(color) = color_name(token, context)
            {
                return Ok(Value::Color(color));
            }
            if accepts(forms::CHARACTER)
                && let Some(character) = single_character(token)
            {
                return Ok(Value::Character(character));
            }
            if accepts(forms::NAME) {
                return Ok(Value::Name(token.into()));
            }
            // §5.11: a <string> is "a quoted value, an NCName, or a expression
            // that evaluates to a <string>".
            if accepts(forms::STRING) {
                return Ok(Value::Text(token.into()));
            }
            Err(FoError::invalid_value(
                spec.name,
                raw,
                wrong_keyword(spec, token),
            ))
        }
        Eval::Literal(text) => {
            if accepts(forms::STRING) {
                Ok(Value::Text(text.into()))
            } else if accepts(forms::URI) {
                Ok(Value::Uri(text.into()))
            } else if accepts(forms::NAME) {
                Ok(Value::Name(text.into()))
            } else {
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    "a string literal is not allowed here",
                ))
            }
        }
        Eval::Numeric { value, power: 0 } => {
            if accepts(forms::INTEGER) && value.fract() == 0.0 {
                Ok(Value::Integer(value as i64))
            } else if accepts(forms::NUMBER) {
                Ok(Value::Number(value))
            } else if accepts(forms::INTEGER) {
                Ok(Value::Integer(value.round() as i64))
            } else if accepts(forms::LENGTH) && value == 0.0 {
                // A bare `0` is universally written for a zero length.
                Ok(Value::Length(Length::ZERO))
            } else if accepts(forms::ANGLE) {
                Ok(Value::Angle(value.rem_euclid(360.0)))
            } else if accepts(forms::STRING) {
                Ok(Value::Text(raw.trim().into()))
            } else if spec.forms == forms::NAME {
                Ok(Value::Name(raw.trim().into()))
            } else {
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    "a unit-less number is not allowed here",
                ))
            }
        }
        Eval::Numeric { value, power: 1 } => {
            if accepts(forms::LENGTH) {
                Ok(Value::Length(Length::from_points(value)))
            } else {
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    "a length is not allowed here",
                ))
            }
        }
        Eval::Numeric { power, .. } => Err(FoError::invalid_value(
            spec.name,
            raw,
            format!("the value of a property must have unit power 0 or 1, got {power}"),
        )),
        Eval::Percent(percent) => {
            if accepts(forms::PERCENT) {
                Ok(Value::Percent(percent))
            } else {
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    "a percentage is not allowed here",
                ))
            }
        }
        Eval::Partial { linear, share } => {
            if !accepts(forms::PERCENT) {
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    "a percentage is not allowed here",
                ))
            } else if share == 0.0 {
                Ok(Value::Linear(linear))
            } else if spec.id != PropertyId::ColumnWidth {
                // §5.10.4
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    "`proportional-column-width()` is only for the width of a column",
                ))
            } else if linear == Linear::fixed(Length::ZERO) {
                Ok(Value::ProportionalColumnWidth(share))
            } else {
                Ok(Value::ColumnWidth {
                    fixed: linear,
                    share,
                })
            }
        }
        Eval::Color(color) => {
            if accepts(forms::COLOR) {
                Ok(Value::Color(color))
            } else {
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    "a colour is not allowed here",
                ))
            }
        }
        Eval::Value(value) => {
            // The computed value of these is a length, so a percentage that
            // another property still has is one of the font size.
            let is_relative = spec.id == PropertyId::FontSize || spec.id == PropertyId::LineHeight;
            if let (true, Value::Percent(percent), Some(reference)) =
                (is_relative, &value, context.percent_reference())
            {
                return Ok(Value::Length(Length::from_points(
                    reference.points() * percent / 100.0,
                )));
            }
            if is_value_of(spec, &value) && !(is_relative && matches!(value, Value::Linear(_))) {
                Ok(value)
            } else {
                Err(FoError::invalid_value(
                    spec.name,
                    raw,
                    format!("`{value}` is not a value of this property"),
                ))
            }
        }
    }
}

/// Whether `value`, which a function took from another property, is of a type
/// that the property has. §5.9.12: "If the expression value cannot be converted
/// to the necessary type for the property value, it is an error."
fn is_value_of(spec: &PropertySpec, value: &Value) -> bool {
    let accepts = |mask: u32| spec.accepts(mask);
    match value {
        Value::Absent => true,
        Value::Keyword(keyword) => {
            spec.accepts_keyword(keyword) || accepts(forms::NAME | forms::STRING)
        }
        Value::Length(_) => accepts(forms::LENGTH),
        Value::Percent(_) | Value::Linear(_) => accepts(forms::PERCENT),
        Value::Number(_) | Value::Integer(_) => accepts(forms::NUMBER | forms::INTEGER),
        Value::Color(_) => accepts(forms::COLOR),
        Value::Text(_) => accepts(forms::STRING | forms::NAME | forms::TIME | forms::FREQUENCY),
        Value::Name(_) => accepts(forms::NAME | forms::STRING),
        Value::Uri(_) => accepts(forms::URI),
        Value::Character(_) => accepts(forms::CHARACTER),
        Value::Angle(_) => accepts(forms::ANGLE),
        Value::Shape(_) => accepts(forms::SHAPE),
        Value::ProportionalColumnWidth(_) | Value::ColumnWidth { .. } => {
            spec.id == PropertyId::ColumnWidth
        }
        Value::List(items) => {
            (list_kind(spec.id).is_some() || spec.id == PropertyId::TextShadow)
                && items.iter().all(|item| is_value_of(spec, item))
        }
        // §5.9.12: "Conversions of compound property values are not allowed".
        Value::Space(_)
        | Value::Keep(_)
        | Value::LengthRange(_)
        | Value::LengthConditional(_)
        | Value::LengthBpIp(_) => false,
    }
}

/// The character of a text that has only one.
fn single_character(text: &str) -> Option<char> {
    let mut characters = text.chars();
    let first = characters.next()?;
    characters.next().is_none().then_some(first)
}

fn parse_atom(spec: &PropertySpec, raw: &str, context: &dyn EvalContext) -> Result<Value> {
    let trimmed = raw.trim();
    let accepts = |mask: u32| spec.forms & mask != 0;

    // Most values are a keyword.
    if is_name(trimmed) && !accepts(forms::URI | forms::TIME | forms::FREQUENCY) {
        return convert(spec, trimmed, Eval::Token(trimmed), context);
    }
    if let Some(value) = foreign_value(trimmed, context) {
        return value;
    }
    if trimmed.is_empty() && is_never_empty(spec.id) {
        return Err(FoError::expression(spec.name, "empty expression"));
    }

    if accepts(forms::URI)
        && let Some(uri) = parse_uri_specification(trimmed)
    {
        return Ok(Value::Uri(uri.into()));
    }
    // A bare URI is not a <uri-specification>, but Apache FOP reads one and
    // older stylesheets write one.
    if accepts(forms::URI)
        && !accepts(forms::STRING)
        && !trimmed.is_empty()
        && !trimmed.starts_with(['"', '\''])
        && !starts_with_function(trimmed, context)
        && !spec.accepts_keyword(trimmed)
    {
        return Ok(Value::Uri(trimmed.into()));
    }
    if accepts(forms::SHAPE) && trimmed.starts_with("rect") {
        return parse_shape(spec, trimmed, context);
    }
    if accepts(forms::CHARACTER)
        && let Some(character) = single_character(raw)
    {
        return Ok(Value::Character(character));
    }
    if accepts(forms::ANGLE)
        && let Some(angle) = parse_angle(trimmed)
    {
        return Ok(Value::Angle(angle));
    }
    if accepts(forms::TIME | forms::FREQUENCY) && !spec.accepts_keyword(trimmed) {
        // <time> and <frequency> have no arithmetic in the expression language
        // (XSL 1.1 §5.9 note); they are carried through as strings.
        if trimmed.ends_with("ms")
            || trimmed.ends_with('s')
            || trimmed.ends_with("Hz")
            || trimmed.ends_with("kHz")
        {
            return Ok(Value::Text(trimmed.into()));
        }
    }

    match evaluate_text(trimmed, context) {
        Ok(value) => convert(spec, trimmed, value, context),
        Err(error) => {
            if spec.forms == forms::NAME && !trimmed.is_empty() && !trimmed.contains('(') {
                // Names such as `Body Page` are not NCNames, yet they work as
                // identifiers in every formatter.
                Ok(Value::Name(trimmed.into()))
            } else if accepts(forms::STRING) {
                // §5.11 note: an implementation may recover from an
                // unevaluatable <string> by using the unevaluated text.
                Ok(Value::Text(trimmed.into()))
            } else {
                Err(error)
            }
        }
    }
}

/// Whether `input` begins with a call of one of the functions that can yield a
/// URI, which a file name with parentheses does not.
fn starts_with_function(input: &str, context: &dyn EvalContext) -> bool {
    let Some(open) = input.find('(') else {
        return false;
    };
    let name = input[..open].trim_end();
    if name == "url" || is_property_value_function(name) {
        return true;
    }
    // One the caller knows, with something wrong after it or without an end.
    let arguments = parenthesized(&input[open..]).map_or(&input[open + 1..], |(inside, _)| inside);
    is_name(name)
        && !is_core_function(name, context.extensions())
        && context.foreign_function(name, arguments).is_some()
}

/// The functions of §5.10.4 that return a value of any property.
pub(crate) fn is_property_value_function(name: &str) -> bool {
    matches!(
        name,
        "from-parent"
            | "from-nearest-specified-value"
            | "from-page-master-region"
            | "from-table-column"
            | "inherited-property-value"
            | "merge-property-values"
    )
}

/// The value of a compound property given by a property value function, which
/// stands for all of the components (§5.10.4).
fn compound_from_function(
    compound: Compound,
    input: &str,
    context: &dyn EvalContext,
) -> Option<Value> {
    let (name, _) = input.split_once('(')?;
    if !is_property_value_function(name.trim_end()) {
        return None;
    }
    let Eval::Value(value) = evaluate_text(input, context).ok()? else {
        return None;
    };
    let matches = matches!(
        (compound, &value),
        (Compound::Space, Value::Space(_))
            | (Compound::Keep, Value::Keep(_))
            | (Compound::LengthRange, Value::LengthRange(_))
            | (Compound::LengthConditional, Value::LengthConditional(_))
            | (Compound::LengthBpIp, Value::LengthBpIp(_))
    );
    matches.then_some(value)
}

fn parse_angle(input: &str) -> Option<f64> {
    for (suffix, factor) in [
        ("deg", 1.0),
        ("grad", 360.0 / 400.0),
        ("rad", 180.0 / core::f64::consts::PI),
    ] {
        if let Some(number) = input.strip_suffix(suffix)
            && let number = number.trim()
            // Rust reads `inf` and `1e9` as well.
            && !number.contains(|c: char| c.is_alphabetic())
            && let Ok(value) = number.parse::<f64>()
            && value.is_finite()
        {
            return Some((value * factor).rem_euclid(360.0));
        }
    }
    None
}

/// Parses `text-shadow`, §7.17.5:
/// `none | [<color> || <length> <length> <length>? ,]* …`.
///
/// Each shadow becomes a [`Value::List`] of its colour, if it has one, the two
/// offsets, and the blur radius, if it has one. The property is the list of
/// them.
fn parse_text_shadow(spec: &PropertySpec, raw: &str, context: &dyn EvalContext) -> Result<Value> {
    if raw.is_empty() {
        return Err(FoError::expression(spec.name, "empty expression"));
    }
    let shadows: Vec<Vec<&str>> = split_commas(raw)
        .into_iter()
        .map(|shadow| split_top_level(shadow, Separator::Whitespace))
        .collect();
    if let [only] = shadows.as_slice()
        && only.len() == 1
        && !only[0].starts_with(|c: char| c.is_ascii_digit())
    {
        // A keyword, or a function that stands for the whole value.
        let value = parse_atom(spec, raw, context)?;
        return match value {
            Value::Color(_) | Value::Length(_) => Err(incomplete_shadow(spec, raw)),
            value => Ok(value),
        };
    }
    if shadows.len() > 1 && shadows.iter().all(|shadow| shadow.len() == 1) {
        // Not a value of XSL. Commas between the parts of one shadow used to be
        // the only notation that was read, so there are callers that put them
        // there.
        let parts = shadows.iter().flatten();
        let parts = parts.map(|part| parse_atom(spec, part, context));
        return parts.collect::<Result<_>>().map(Value::List);
    }
    let shadows = shadows.iter().map(|shadow| {
        let mut color = None;
        let mut lengths = Vec::with_capacity(4);
        for (index, part) in shadow.iter().enumerate() {
            // "A color value may optionally be specified before or after the
            // length values", not between them.
            let is_outside = index == 0 || index + 1 == shadow.len();
            match parse_atom(spec, part, context)? {
                value @ Value::Color(_) if color.is_none() && is_outside => color = Some(value),
                value @ Value::Length(_) => lengths.push(value),
                _ => {
                    return Err(FoError::invalid_value(
                        spec.name,
                        raw,
                        format!("`{part}` is not a colour or length of a shadow"),
                    ));
                }
            }
        }
        if !matches!(lengths.len(), 2 | 3) {
            return Err(incomplete_shadow(spec, raw));
        }
        Ok(Value::List(color.into_iter().chain(lengths).collect()))
    });
    shadows.collect::<Result<_>>().map(Value::List)
}

fn incomplete_shadow(spec: &PropertySpec, raw: &str) -> FoError {
    FoError::invalid_value(
        spec.name,
        raw,
        "a shadow has two or three lengths and at most one colour",
    )
}

/// Parses `line-height`, §7.16.4.
///
/// A number stays one, because it is the number that is inherited.
fn parse_line_height(spec: &PropertySpec, raw: &str, context: &dyn EvalContext) -> Result<Value> {
    if spec.accepts_keyword(raw) {
        return Ok(Value::keyword(raw));
    }
    let value = match evaluate_text(raw, context)? {
        // As for every other length.
        Eval::Numeric {
            value: 0.0,
            power: 0,
        } => Value::Length(Length::ZERO),
        value => convert(spec, raw, value, context)?,
    };
    Ok(match value.as_measure() {
        Some(measure) => Value::Space(Space::line_height(measure)),
        None => value,
    })
}

/// Parses the whole (short-form) specification of a property.
fn parse_whole(spec: &PropertySpec, raw: &str, context: &dyn EvalContext) -> Result<Value> {
    let trimmed = raw.trim();
    if let Some(kind) = list_kind(spec.id) {
        let items = split_top_level(trimmed, kind);
        if items.len() > 1 {
            let mut values = Vec::with_capacity(items.len());
            for item in &items {
                values.push(parse_atom(spec, item, context)?);
            }
            return Ok(Value::List(values));
        }
    }

    if spec.id == PropertyId::TextShadow {
        return parse_text_shadow(spec, trimmed, context);
    }
    if spec.compound != Compound::None
        && let Some(value) = compound_from_function(spec.compound, trimmed, context)
    {
        return Ok(value);
    }

    match spec.compound {
        // `raw`, because `character=" "` is a value.
        Compound::None => {
            let value = parse_atom(spec, raw, context)?;
            Ok(border_width(spec, &value).map_or(value, Value::Length))
        }
        Compound::Keep => {
            let keep = KeepValue::parse(trimmed).map_or_else(
                || {
                    parse_integer(trimmed, context)
                        .map(|value| KeepValue::Strength(saturate(value)))
                },
                Ok,
            )?;
            Ok(Value::Keep(Keep::uniform(keep)))
        }
        Compound::Space => {
            if spec.accepts_keyword(trimmed) {
                return Ok(Value::keyword(trimmed));
            }
            if spec.id == PropertyId::LineHeight {
                return parse_line_height(spec, trimmed, context);
            }
            match parse_measure(trimmed, context) {
                Ok(measure) => Ok(Value::Space(Space::uniform(measure))),
                // `letter-spacing="from-parent()"` may be `normal`.
                Err(error) => match parse_atom(spec, trimmed, context) {
                    Ok(Value::Keyword(keyword)) if spec.accepts_keyword(&keyword) => {
                        Ok(Value::Keyword(keyword))
                    }
                    _ => Err(error),
                },
            }
        }
        Compound::LengthRange => {
            if trimmed != "auto" && spec.accepts_keyword(trimmed) {
                return Ok(Value::keyword(trimmed));
            }
            let measure = parse_measure(trimmed, context)?;
            Ok(Value::LengthRange(LengthRange::uniform(measure)))
        }
        Compound::LengthConditional => {
            if spec.accepts_keyword(trimmed)
                && let Some(length) = border_width_keyword(trimmed)
            {
                return Ok(Value::LengthConditional(LengthConditional::new(
                    Measure::Length(length),
                )));
            }
            let measure = parse_measure(trimmed, context)?;
            Ok(Value::LengthConditional(LengthConditional::new(measure)))
        }
        Compound::LengthBpIp => {
            let measure = parse_measure(trimmed, context)?;
            Ok(Value::LengthBpIp(LengthBpIp::uniform(measure)))
        }
    }
}

/// Parses one property specification into a computed value.
///
/// `key` may address a whole property or a single component of a compound one.
pub(crate) fn parse_specified(
    key: PropertyKey,
    raw: &str,
    context: &dyn EvalContext,
) -> Result<Specified> {
    let spec = key.id.spec();
    if raw.trim() == "inherit" {
        return Ok(Specified::Inherit);
    }
    let mut value = match key.component {
        Some(component) => parse_component(spec, component, raw, context)?,
        None => parse_whole(spec, raw, context)?,
    };
    constrain(key, &mut value)
        .map_err(|message| FoError::invalid_value(spec.name, raw.trim(), message))?;
    Ok(Specified::Value(value))
}

/// The context of the initial values in the property table, which are
/// constants: none of them refers to an object.
struct Nowhere(PropertyId);

impl Nowhere {
    fn no_object<T>(&self) -> Result<T> {
        Err(FoError::expression(self.0.name(), "no formatting object"))
    }
}

impl EvalContext for Nowhere {
    fn property_name(&self) -> &str {
        self.0.name()
    }
    fn font_size(&self) -> f64 {
        12.0
    }
    fn pixels_per_inch(&self) -> f64 {
        72.0
    }
    fn percent_reference(&self) -> Option<Length> {
        None
    }
    fn percent_base(&self) -> PercentBase {
        self.0.spec().percent_base
    }
    fn from_parent(&self, _property: Option<&str>) -> Result<Value> {
        self.no_object()
    }
    fn inherited_property_value(&self, _property: Option<&str>) -> Result<Value> {
        self.no_object()
    }
    fn from_nearest_specified_value(&self, _property: Option<&str>) -> Result<Value> {
        self.no_object()
    }
    fn from_page_master_region(&self, _property: Option<&str>) -> Result<Value> {
        self.no_object()
    }
    fn from_table_column(&self, _property: Option<&str>) -> Result<Value> {
        self.no_object()
    }
    fn merge_property_values(&self, _property: Option<&str>) -> Result<Value> {
        self.no_object()
    }
    fn label_end(&self) -> Result<Value> {
        self.no_object()
    }
    fn body_start(&self) -> Result<Value> {
        self.no_object()
    }
    fn system_font(&self, _font: &str, _property: Option<&str>) -> Result<Value> {
        self.no_object()
    }
    fn system_color(&self, _name: &str) -> Result<Color> {
        self.no_object()
    }
}

/// The initial value of a property as the property table has it.
///
/// It is [`Value::Absent`] for properties without an initial value and for the
/// internal markers, which refinement resolves itself. A percentage stays one,
/// even if its reference value is known; see [`initial_value_in`].
pub(crate) fn initial_value(id: PropertyId) -> &'static Value {
    static VALUES: LazyLock<Vec<Value>> = LazyLock::new(|| {
        let all = PropertyId::all().iter();
        all.map(|id| table_value(id.spec(), &Nowhere(*id)))
            .collect()
    });
    &VALUES[id as usize]
}

/// Whether the initial value of a property is a percentage.
pub(crate) fn has_relative_initial(id: PropertyId) -> bool {
    let initial = id.spec().initial;
    initial.contains('%') && !initial.starts_with('#')
}

/// The initial value in a context that may know what percentages refer to.
pub(crate) fn initial_value_in(id: PropertyId, context: &dyn EvalContext) -> Value {
    if has_relative_initial(id) {
        table_value(id.spec(), context)
    } else {
        initial_value(id).clone()
    }
}

fn table_value(spec: &PropertySpec, context: &dyn EvalContext) -> Value {
    if spec.initial.is_empty() || spec.initial.starts_with('#') {
        return match spec.compound {
            Compound::Space => Value::Space(Space::zero()),
            Compound::Keep => Value::Keep(Keep::default()),
            Compound::LengthRange if spec.initial == "#leader-length" => {
                Value::LengthRange(LengthRange {
                    minimum: Measure::ZERO,
                    optimum: Measure::Length(Length::from_points(12.0)),
                    maximum: Measure::Percent(100.0),
                })
            }
            _ => Value::Absent,
        };
    }
    parse_whole(spec, spec.initial, context).unwrap_or(Value::Absent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_splitting_respects_parentheses_and_quotes() {
        assert_eq!(
            split_top_level("rgb(1, 2, 3), serif", Separator::Comma),
            vec!["rgb(1, 2, 3)", "serif"]
        );
        assert_eq!(
            split_top_level("underline  overline", Separator::Whitespace),
            vec!["underline", "overline"]
        );
        assert_eq!(
            split_top_level("\"a b\", c", Separator::Comma),
            vec!["\"a b\"", "c"]
        );
        assert_eq!(
            split_top_level(" 3mm + 1mm  4mm\n", Separator::Whitespace),
            vec!["3mm + 1mm", "4mm"]
        );
        assert_eq!(split_commas("a, 'b,c',,"), vec!["a", "'b,c'", "", ""]);
    }

    #[test]
    fn uri_specifications_are_unwrapped() {
        assert_eq!(parse_uri_specification("url('logo.png')"), Some("logo.png"));
        assert_eq!(
            parse_uri_specification("url( \"http://example.org/a b\" )"),
            Some("http://example.org/a b")
        );
        assert_eq!(parse_uri_specification("logo.png"), None);
    }

    #[test]
    fn angles_normalize_to_degrees() {
        assert_eq!(parse_angle("90deg"), Some(90.0));
        assert_eq!(parse_angle("400grad"), Some(0.0));
        assert_eq!(parse_angle("-90deg"), Some(270.0));
        for endless in ["infdeg", "nandeg", "-infinityrad"] {
            assert_eq!(parse_angle(endless), None, "{endless}");
        }
    }

    #[test]
    fn border_and_font_keyword_lengths() {
        assert_eq!(
            border_width_keyword("medium"),
            Some(Length::from_points(1.0))
        );
        assert_eq!(
            absolute_font_size("medium", Length::from_points(12.0)),
            Some(Length::from_points(12.0))
        );
        assert!(absolute_font_size("large", Length::from_points(12.0)).is_some());
    }
}
