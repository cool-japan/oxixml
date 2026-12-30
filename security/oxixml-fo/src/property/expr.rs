//! The XSL property value expression language of
//! [XSL 1.1 §5.9](https://www.w3.org/TR/xsl11/#d0e5032) and the core function
//! library of [§5.10](https://www.w3.org/TR/xsl11/#d0e5857).
//!
//! Expressions are parsed into an [`Expr`] tree and evaluated against an
//! [`EvalContext`] that supplies the *property context*: the current font size,
//! the reference value for percentages and the values needed by the property
//! value functions (`from-parent()`, `inherited-property-value()`,
//! `from-nearest-specified-value()`, …).

use core::fmt;

use crate::error::{FoError, Result};
use crate::property::datatype::{Color, Length, Linear, Unit};
use crate::property::extensions::Extensions;
use crate::property::lexer::{Lexeme, Operator, Token, tokenize};
use crate::property::parse::split_commas;
use crate::property::spec::PercentBase;
use crate::property::value::Value;

/// A parsed property value expression, borrowed from its text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr<'a> {
    /// A number with an optional unit name.
    Numeric(f64, Option<&'a str>),
    /// A percentage.
    Percent(f64),
    /// A hexadecimal colour literal.
    Color(&'a str),
    /// A quoted string.
    Literal(&'a str),
    /// A keyword or enumeration token.
    Name(&'a str),
    /// A function call.
    Call(&'a str, Vec<Expr<'a>>),
    /// A call of a function outside the core library: its name and the text of
    /// its arguments.
    Foreign(&'a str, &'a str),
    /// Unary negation.
    Negate(Box<Expr<'a>>),
    /// Operands joined by left-associative operators of the same precedence.
    ///
    /// A chain is flat, so that a long one, `1pt + 1pt + …`, is evaluated and
    /// dropped by a loop; a tree of binary operations would be as deep as the
    /// chain is long.
    Chain(Box<Expr<'a>>, Vec<(Operator, Expr<'a>)>),
}

/// The result of evaluating an expression, before it is converted into the
/// datatype the property expects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Eval<'a> {
    /// An absolute numeric: `value` expressed in points raised to `power`.
    /// A unit-less number has a power of zero.
    Numeric {
        /// The magnitude.
        value: f64,
        /// The unit power.
        power: i32,
    },
    /// A percentage that no conversion was available for.
    Percent(f64),
    /// A sum with a part that only layout can resolve: a percentage, or a share
    /// of the space left over between table columns.
    Partial {
        /// The length and percentage part.
        linear: Linear,
        /// The `proportional-column-width()` part.
        share: f64,
    },
    /// An enumeration token.
    Token(&'a str),
    /// A string literal.
    Literal(&'a str),
    /// A colour.
    Color(Color),
    /// A complete property value, produced by the property value functions.
    Value(Value),
}

impl Eval<'_> {
    /// A dimensionless number.
    pub(crate) const fn number(value: f64) -> Self {
        Self::Numeric { value, power: 0 }
    }

    /// A length in points.
    pub(crate) const fn length(points: f64) -> Self {
        Self::Numeric {
            value: points,
            power: 1,
        }
    }

    /// Whether no number in this is infinite or NaN.
    fn is_finite(&self) -> bool {
        match self {
            Self::Numeric { value, .. } | Self::Percent(value) => value.is_finite(),
            Self::Partial { linear, share } => {
                linear.length.points().is_finite()
                    && linear.percent.is_finite()
                    && share.is_finite()
            }
            Self::Value(Value::ProportionalColumnWidth(share)) => share.is_finite(),
            _ => true,
        }
    }
}

/// The value in the notation of a stylesheet, for error messages.
impl fmt::Display for Eval<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Numeric { value, power: 0 } => write!(f, "`{value}`"),
            Self::Numeric { value, power: 1 } => write!(f, "`{value}pt`"),
            Self::Numeric { value, power } => write!(f, "`{value}` of unit power {power}"),
            Self::Percent(percent) => write!(f, "`{percent}%`"),
            Self::Partial { linear, share } => {
                write!(f, "`{} + {}%`", linear.length, linear.percent)?;
                if *share != 0.0 {
                    write!(f, " and {share} shares")?;
                }
                Ok(())
            }
            Self::Token(text) => write!(f, "`{text}`"),
            Self::Literal(text) => write!(f, "`'{text}'`"),
            Self::Color(color) => write!(f, "`{color}`"),
            Self::Value(Value::Absent) => f.write_str("a property without a value"),
            Self::Value(value) => write!(f, "`{value}`"),
        }
    }
}

/// Everything an expression needs from the formatting object it is evaluated
/// on.
///
/// The method names are the function names of XSL 1.1 §5.10, so several of them
/// start with `from_` without being constructors.
#[allow(
    clippy::wrong_self_convention,
    reason = "method names mirror the XSL core function library"
)]
pub(crate) trait EvalContext {
    /// The name of the property whose value is being computed, for diagnostics
    /// and for the no-argument form of the property value functions.
    fn property_name(&self) -> &str;

    /// The font size in force, in points; resolves the `em` unit.
    fn font_size(&self) -> f64;

    /// Device resolution used to resolve the `px` unit.
    fn pixels_per_inch(&self) -> f64;

    /// The reference value a percentage refers to, when refinement knows it.
    fn percent_reference(&self) -> Option<Length>;

    /// What a percentage written for this property refers to.
    fn percent_base(&self) -> PercentBase {
        PercentBase::None
    }

    /// Whether the property takes percentages and lengths in `em`.
    fn allows_relative_lengths(&self) -> bool {
        true
    }

    /// `from-parent()`.
    fn from_parent(&self, property: Option<&str>) -> Result<Value>;

    /// `inherited-property-value()`.
    fn inherited_property_value(&self, property: Option<&str>) -> Result<Value>;

    /// `from-nearest-specified-value()`.
    fn from_nearest_specified_value(&self, property: Option<&str>) -> Result<Value>;

    /// `from-page-master-region()`.
    fn from_page_master_region(&self, property: Option<&str>) -> Result<Value>;

    /// `from-table-column()`.
    fn from_table_column(&self, property: Option<&str>) -> Result<Value>;

    /// `merge-property-values()`.
    fn merge_property_values(&self, property: Option<&str>) -> Result<Value>;

    /// `label-end()`.
    fn label_end(&self) -> Result<Value>;

    /// `body-start()`.
    fn body_start(&self) -> Result<Value>;

    /// `system-font()`.
    fn system_font(&self, font: &str, property: Option<&str>) -> Result<Value>;

    /// `system-color()`.
    fn system_color(&self, name: &str) -> Result<Color>;

    /// A function that is not in the core library. `None` if the caller of
    /// refinement does not know it either.
    fn foreign_function(&self, _name: &str, _arguments: &str) -> Option<Result<Value>> {
        None
    }

    /// The notations beyond XSL 1.1 that are in force.
    fn extensions(&self) -> Extensions {
        Extensions::default()
    }
}

// --------------------------------------------------------------------- parse

/// How deeply a property expression may nest before the parser gives up.
///
/// The grammar is parsed by recursive descent, so `((((…))))` costs a run of
/// stack frames per level. A stylesheet is input like any other, and an
/// unbounded descent turns a kilobyte of parentheses into a stack overflow,
/// which aborts the process rather than raising a [`FoError`]. No property
/// value in XSL 1.1 nests anywhere near this deep.
const MAX_DEPTH: usize = 128;

struct Parser<'p, 'a> {
    property: &'p str,
    tokens: Vec<Lexeme<'a>>,
    position: usize,
    /// How many nested productions are currently on the stack.
    depth: usize,
}

impl<'a> Parser<'_, 'a> {
    /// Runs `descend` one level deeper, refusing to go past [`MAX_DEPTH`].
    fn nested<T>(&mut self, descend: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth >= MAX_DEPTH {
            return Err(FoError::expression(
                self.property,
                format!("the expression nests more than {MAX_DEPTH} levels deep"),
            ));
        }
        self.depth += 1;
        let result = descend(self);
        self.depth -= 1;
        result
    }

    fn peek(&self) -> Option<Token<'a>> {
        self.tokens.get(self.position).map(|lexeme| lexeme.token)
    }

    /// The next token in the words of an error message.
    fn found(&self) -> String {
        self.tokens
            .get(self.position)
            .map_or_else(|| "the end of the expression".to_owned(), Lexeme::to_string)
    }

    fn expect(&mut self, expected: Token<'_>, text: &str) -> Result<()> {
        if self.peek() == Some(expected) {
            self.position += 1;
            Ok(())
        } else {
            Err(FoError::expression(
                self.property,
                format!("expected `{text}`, found {}", self.found()),
            ))
        }
    }

    /// `Expr ::= AdditiveExpr`
    fn expr(&mut self) -> Result<Expr<'a>> {
        self.nested(Self::additive)
    }

    fn additive(&mut self) -> Result<Expr<'a>> {
        self.chain(Self::multiplicative, |op| {
            matches!(op, Operator::Add | Operator::Subtract)
        })
    }

    fn multiplicative(&mut self) -> Result<Expr<'a>> {
        self.chain(Self::unary, |op| {
            matches!(op, Operator::Multiply | Operator::Divide | Operator::Modulo)
        })
    }

    /// Operands read by `operand`, joined by the operators `accept` selects.
    fn chain(
        &mut self,
        operand: fn(&mut Self) -> Result<Expr<'a>>,
        accept: fn(Operator) -> bool,
    ) -> Result<Expr<'a>> {
        let first = operand(self)?;
        let mut rest = Vec::new();
        while let Some(Token::Operator(op)) = self.peek()
            && accept(op)
        {
            self.position += 1;
            rest.push((op, operand(self)?));
        }
        Ok(if rest.is_empty() {
            first
        } else {
            Expr::Chain(Box::new(first), rest)
        })
    }

    fn unary(&mut self) -> Result<Expr<'a>> {
        // A `- - - …` or `+ + + …` chain recurses on itself, so it is bounded
        // by the same counter.
        if self.peek() == Some(Token::Operator(Operator::Subtract)) {
            self.position += 1;
            let inner = self.nested(Self::unary)?;
            return Ok(Expr::Negate(Box::new(inner)));
        }
        if self.peek() == Some(Token::Operator(Operator::Add)) {
            self.position += 1;
            return self.nested(Self::unary);
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr<'a>> {
        let Some(token) = self.peek() else {
            return Err(FoError::expression(
                self.property,
                "unexpected end of the expression",
            ));
        };
        let atom = match token {
            Token::LeftParen => {
                self.position += 1;
                let inner = self.expr()?;
                self.expect(Token::RightParen, ")")?;
                return Ok(inner);
            }
            Token::Function(name) => {
                self.position += 1;
                return self.call(name);
            }
            Token::Numeric(value, unit) => Expr::Numeric(value, unit),
            Token::Percent(value) => Expr::Percent(value),
            Token::Color(text) => Expr::Color(text),
            Token::Literal(text) => Expr::Literal(text),
            Token::Name(text) => Expr::Name(text),
            Token::Foreign(name, arguments) => Expr::Foreign(name, arguments),
            Token::RightParen | Token::Comma | Token::Operator(_) => {
                return Err(FoError::expression(
                    self.property,
                    format!("unexpected {}", self.found()),
                ));
            }
        };
        self.position += 1;
        Ok(atom)
    }

    /// The arguments of `name`, whose parenthesis comes next.
    fn call(&mut self, name: &'a str) -> Result<Expr<'a>> {
        self.expect(Token::LeftParen, "(")?;
        let mut arguments = Vec::new();
        if self.peek() != Some(Token::RightParen) {
            loop {
                arguments.push(self.expr()?);
                if self.peek() == Some(Token::Comma) {
                    self.position += 1;
                } else {
                    break;
                }
            }
        }
        self.expect(Token::RightParen, ")")?;
        Ok(Expr::Call(name, arguments))
    }
}

/// Parses a complete property value expression.
pub(crate) fn parse<'a>(
    property: &str,
    input: &'a str,
    extensions: Extensions,
) -> Result<Expr<'a>> {
    let tokens = tokenize(property, input, extensions)?;
    if tokens.is_empty() {
        return Err(FoError::expression(property, "empty expression"));
    }
    let mut parser = Parser {
        property,
        tokens,
        position: 0,
        depth: 0,
    };
    let expr = parser.expr()?;
    if parser.position != parser.tokens.len() {
        return Err(FoError::expression(
            property,
            format!("trailing {}", parser.found()),
        ));
    }
    Ok(expr)
}

// ------------------------------------------------------------------ evaluate

/// Parses and evaluates the value of a property.
///
/// The arithmetic is that of IEEE 754 (§5.9.5), so an expression may go through
/// an infinity or NaN, but no property has a value that is one.
pub(crate) fn evaluate_text<'a>(input: &'a str, context: &dyn EvalContext) -> Result<Eval<'a>> {
    let expr = parse(context.property_name(), input, context.extensions())?;
    let value = evaluate(&expr, context)?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(FoError::expression(
            context.property_name(),
            "the expression has no finite value",
        ))
    }
}

/// Evaluates a parsed expression against a property context.
pub(crate) fn evaluate<'a>(expr: &Expr<'a>, context: &dyn EvalContext) -> Result<Eval<'a>> {
    match expr {
        Expr::Numeric(value, unit) => match unit {
            None => Ok(Eval::number(*value)),
            Some("em" | "ex") if !context.allows_relative_lengths() => Err(FoError::expression(
                context.property_name(),
                "a length relative to the font size is not allowed here",
            )),
            Some("ex") if context.extensions().unit_ex => {
                Ok(Eval::length(value * context.font_size() * EX_PER_EM))
            }
            Some(name) => {
                let unit = Unit::parse(name).ok_or_else(|| {
                    FoError::expression(
                        context.property_name(),
                        format!("`{name}` is not a unit of measure"),
                    )
                })?;
                Ok(Eval::length(
                    Length::from_unit_with(
                        *value,
                        unit,
                        context.font_size(),
                        context.pixels_per_inch(),
                    )
                    .points(),
                ))
            }
        },
        Expr::Percent(_) if !context.allows_relative_lengths() => Err(FoError::expression(
            context.property_name(),
            "a percentage is not allowed here",
        )),
        Expr::Percent(value) => match context.percent_reference() {
            Some(reference) => Ok(Eval::length(reference.points() * value / 100.0)),
            None => Ok(Eval::Percent(*value)),
        },
        Expr::Color(text) => {
            let color = if context.extensions().color_notations {
                Color::from_hex_with_alpha(text)
            } else {
                Color::from_hex(text)
            };
            color.map(Eval::Color).ok_or_else(|| {
                FoError::expression(
                    context.property_name(),
                    format!("`{text}` is not an RGB colour"),
                )
            })
        }
        Expr::Literal(text) => Ok(Eval::Literal(text)),
        Expr::Name(text) => Ok(Eval::Token(text)),
        Expr::Negate(inner) => match evaluate(inner, context)? {
            Eval::Numeric { value, power } => Ok(Eval::Numeric {
                value: -value,
                power,
            }),
            Eval::Percent(value) => Ok(Eval::Percent(-value)),
            Eval::Partial { linear, share } => Ok(partial(
                Linear::fixed(Length::ZERO).add_scaled(linear, -1.0),
                -share,
                context,
            )?),
            Eval::Value(Value::Percent(value)) => Ok(Eval::Percent(-value)),
            // What a property value function yields, as in every other operation.
            value @ Eval::Value(Value::Length(_) | Value::Number(_) | Value::Integer(_)) => {
                let (value, power) = numeric(&value, context)?;
                Ok(Eval::Numeric {
                    value: -value,
                    power,
                })
            }
            other => Err(FoError::expression(
                context.property_name(),
                format!("cannot negate {other}"),
            )),
        },
        Expr::Chain(first, rest) => {
            let mut value = evaluate(first, context)?;
            for (op, operand) in rest {
                let operand = evaluate(operand, context)?;
                value = apply(*op, &value, &operand, context)?;
            }
            Ok(value)
        }
        Expr::Call(name, arguments) => call(name, arguments, context),
        Expr::Foreign("fop-rgb-icc", arguments) if context.extensions().color_notations => {
            fop_rgb_icc(arguments, context).map(Eval::Color)
        }
        Expr::Foreign(name, arguments) => context
            .foreign_function(name, arguments)
            .unwrap_or_else(|| Err(unknown_function(name, context)))
            .map(Eval::Value),
    }
}

fn numeric(value: &Eval<'_>, context: &dyn EvalContext) -> Result<(f64, i32)> {
    match value {
        Eval::Numeric { value, power } => Ok((*value, *power)),
        // A property value function may yield a scalar, which then takes part
        // in arithmetic like any other numeric (XSL 1.1 §5.10.4).
        Eval::Value(Value::Length(length)) => Ok((length.points(), 1)),
        Eval::Value(Value::Number(number)) => Ok((*number, 0)),
        Eval::Value(Value::Integer(integer)) => Ok((*integer as f64, 0)),
        Eval::Value(Value::Percent(percent)) | Eval::Percent(percent) => {
            match context.percent_reference() {
                Some(reference) => Ok((reference.points() * percent / 100.0, 1)),
                None => Err(FoError::expression(
                    context.property_name(),
                    "a percentage cannot take part in arithmetic here: \
                     the reference value is not known during refinement",
                )),
            }
        }
        other => Err(FoError::expression(
            context.property_name(),
            format!("{other} is not a numeric"),
        )),
    }
}

/// Splits a value of unit power one into the parts of [`Eval::Partial`].
fn as_partial(value: &Eval<'_>, context: &dyn EvalContext) -> Option<(Linear, f64)> {
    let fixed = |points: f64| Some((Linear::fixed(Length::from_points(points)), 0.0));
    match value {
        Eval::Numeric { value, power: 1 } => fixed(*value),
        Eval::Value(Value::Length(length)) => fixed(length.points()),
        Eval::Percent(percent) | Eval::Value(Value::Percent(percent)) => {
            match context.percent_reference() {
                Some(reference) => fixed(reference.points() * percent / 100.0),
                None => Some((
                    Linear {
                        length: Length::ZERO,
                        percent: *percent as f32,
                        base: context.percent_base(),
                    },
                    0.0,
                )),
            }
        }
        Eval::Value(Value::Linear(linear)) => Some((*linear, 0.0)),
        Eval::Value(Value::ProportionalColumnWidth(share)) => {
            Some((Linear::fixed(Length::ZERO), *share))
        }
        Eval::Value(Value::ColumnWidth { fixed, share }) => Some((*fixed, *share)),
        Eval::Partial { linear, share } => Some((*linear, *share)),
        _ => None,
    }
}

fn partial<'a>(linear: Option<Linear>, share: f64, context: &dyn EvalContext) -> Result<Eval<'a>> {
    let linear = linear.ok_or_else(|| {
        FoError::expression(
            context.property_name(),
            "percentages of different reference values cannot be added",
        )
    })?;
    Ok(if linear.percent == 0.0 && share == 0.0 {
        Eval::length(linear.length.points())
    } else if share == 0.0 && linear.length == Length::ZERO && linear.base == context.percent_base()
    {
        // `50% * 2` is a plain percentage of what the property prescribes.
        Eval::Percent(f64::from(linear.percent))
    } else {
        Eval::Partial { linear, share }
    })
}

/// Arithmetic with an operand only layout can resolve. Sums and scaling stay
/// linear and can be carried along; `None` means the operands are ordinary.
fn apply_partial<'a>(
    op: Operator,
    left: &Eval<'_>,
    right: &Eval<'_>,
    context: &dyn EvalContext,
) -> Option<Result<Eval<'a>>> {
    let open = |value: &Eval<'_>| {
        as_partial(value, context)
            .is_some_and(|(linear, share)| linear.percent != 0.0 || share != 0.0)
    };
    if !open(left) && !open(right) {
        return None;
    }
    let scalar = |value: &Eval<'_>| match numeric(value, context) {
        Ok((value, 0)) => Some(value),
        _ => None,
    };
    let scaled = |value: &Eval<'_>, factor: f64| {
        let (linear, share) = as_partial(value, context)?;
        let linear = Linear::fixed(Length::ZERO).add_scaled(linear, factor);
        Some(partial(linear, share * factor, context))
    };
    match op {
        Operator::Add | Operator::Subtract => {
            let sign = if op == Operator::Add { 1.0 } else { -1.0 };
            let (left, left_share) = as_partial(left, context)?;
            let (right, right_share) = as_partial(right, context)?;
            Some(partial(
                left.add_scaled(right, sign),
                left_share + sign * right_share,
                context,
            ))
        }
        Operator::Multiply => match (scalar(left), scalar(right)) {
            (Some(factor), _) => scaled(right, factor),
            (_, Some(factor)) => scaled(left, factor),
            _ => None,
        },
        Operator::Divide => scaled(left, 1.0 / scalar(right)?),
        Operator::Modulo => None,
    }
}

fn apply<'a>(
    op: Operator,
    left: &Eval<'_>,
    right: &Eval<'_>,
    context: &dyn EvalContext,
) -> Result<Eval<'a>> {
    if let Some(result) = apply_partial(op, left, right, context) {
        return result;
    }
    let (left_value, left_power) = numeric(left, context)?;
    let (right_value, right_power) = numeric(right, context)?;
    match op {
        Operator::Add | Operator::Subtract | Operator::Modulo => {
            if left_power != right_power {
                return Err(FoError::expression(
                    context.property_name(),
                    format!(
                        "`{}` requires operands of the same unit power, got {left_power} and {right_power}",
                        op.name()
                    ),
                ));
            }
            let value = match op {
                Operator::Add => left_value + right_value,
                Operator::Subtract => left_value - right_value,
                _ => left_value % right_value,
            };
            Ok(Eval::Numeric {
                value,
                power: left_power,
            })
        }
        Operator::Multiply => Ok(Eval::Numeric {
            value: left_value * right_value,
            power: left_power + right_power,
        }),
        Operator::Divide => Ok(Eval::Numeric {
            value: left_value / right_value,
            power: left_power - right_power,
        }),
    }
}

fn argument_name<'a>(arguments: &[Expr<'a>]) -> Option<&'a str> {
    match arguments.first() {
        Some(Expr::Name(name)) => Some(name),
        Some(Expr::Literal(name)) => Some(name),
        _ => None,
    }
}

/// The colour profile of `rgb-icc()`: a name, or Apache FOP's `#CMYK`.
fn profile_name<'a>(arguments: &[Expr<'a>]) -> Option<&'a str> {
    match arguments.first() {
        Some(Expr::Color(name)) if *name == Color::CMYK_PROFILE => Some(name),
        _ => argument_name(arguments),
    }
}

/// Evaluates the four components of a CMYK colour: numbers from 0 to 1 or
/// percentages.
fn cmyk_components(
    function: &str,
    arguments: &[Expr<'_>],
    context: &dyn EvalContext,
) -> Result<[f64; 4]> {
    arity(function, arguments, 4, context)?;
    let mut components = [0.0; 4];
    for (slot, argument) in components.iter_mut().zip(arguments) {
        let value = match evaluate(argument, context)? {
            Eval::Percent(percent) => percent / 100.0,
            other => zero_power(&other, context, function)?,
        };
        if !(0.0..=1.0).contains(&value) {
            return Err(FoError::expression(
                context.property_name(),
                format!("the CMYK component {value} is not between 0 and 1"),
            ));
        }
        *slot = value;
    }
    Ok(components)
}

fn zero_power(value: &Eval<'_>, context: &dyn EvalContext, function: &str) -> Result<f64> {
    let (value, power) = numeric(value, context)?;
    if power != 0 {
        return Err(FoError::expression(
            context.property_name(),
            format!("the argument of `{function}()` must have unit power zero"),
        ));
    }
    Ok(value)
}

fn same_power(
    left: &Eval<'_>,
    right: &Eval<'_>,
    context: &dyn EvalContext,
    f: &str,
) -> Result<(f64, f64, i32)> {
    let (left_value, left_power) = numeric(left, context)?;
    let (right_value, right_power) = numeric(right, context)?;
    if left_power != right_power {
        return Err(FoError::expression(
            context.property_name(),
            format!("the arguments of `{f}()` must have the same unit power"),
        ));
    }
    Ok((left_value, right_value, left_power))
}

fn arity(
    name: &str,
    arguments: &[Expr<'_>],
    expected: usize,
    context: &dyn EvalContext,
) -> Result<()> {
    if arguments.len() == expected {
        Ok(())
    } else {
        Err(FoError::expression(
            context.property_name(),
            format!(
                "`{name}()` takes {expected} argument(s), got {}",
                arguments.len()
            ),
        ))
    }
}

/// What `ex` is without a font to measure, CSS 2 §4.3.2.
const EX_PER_EM: f64 = 0.5;

fn unknown_function(name: &str, context: &dyn EvalContext) -> FoError {
    FoError::expression(
        context.property_name(),
        format!("unknown function `{name}()`"),
    )
}

/// `fop-rgb-icc(red, green, blue, name, uri, …)` of Apache FOP, whose arguments
/// are no expressions: the URI may be missing between its two commas.
fn fop_rgb_icc(arguments: &str, context: &dyn EvalContext) -> Result<Color> {
    let fail = |message: String| FoError::expression(context.property_name(), message);
    let number = |text: &str| {
        let (text, scale) = match text.strip_suffix('%') {
            Some(percent) => (percent.trim_end(), 100.0),
            None => (text, 1.0),
        };
        let number = text.parse::<f64>().ok().filter(|number| number.is_finite());
        number.map(|number| number / scale)
    };
    let arguments = split_commas(arguments);
    let [red, green, blue, name, _uri, components @ ..] = arguments.as_slice() else {
        return Err(fail(
            "`fop-rgb-icc()` takes at least five arguments".to_owned(),
        ));
    };
    let mut fallback = [0u8; 3];
    for (slot, text) in fallback.iter_mut().zip([red, green, blue]) {
        let value = number(text)
            .filter(|value| (0.0..=1.0).contains(value))
            .ok_or_else(|| {
                fail(format!(
                    "the colour component `{text}` is not between 0 and 1"
                ))
            })?;
        *slot = channel(value * 255.0);
    }
    let name = name.trim_matches(['"', '\'']);
    if name.is_empty() {
        return Err(fail(
            "the fourth argument of `fop-rgb-icc()` must be a colour profile name".to_owned(),
        ));
    }
    let components = components
        .iter()
        .map(|text| number(text).ok_or_else(|| fail(format!("`{text}` is not a number"))))
        .collect::<Result<_>>()?;
    Ok(Color::RgbIcc {
        red: fallback[0],
        green: fallback[1],
        blue: fallback[2],
        profile: name.to_owned(),
        components,
    })
}

/// The alpha value of a colour: a number from 0 to 1 or a percentage. Values
/// out of range are clamped, as CSS Color has it.
fn alpha(value: &Eval<'_>, context: &dyn EvalContext, function: &str) -> Result<f64> {
    let alpha = match value {
        Eval::Percent(percent) => percent / 100.0,
        other => zero_power(other, context, function)?,
    };
    finite(alpha, context).map(|alpha| alpha.clamp(0.0, 1.0))
}

fn finite(value: f64, context: &dyn EvalContext) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(FoError::expression(
            context.property_name(),
            "a component of the colour is not a finite number",
        ))
    }
}

fn channel(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// A colour component: a number up to 255 or, as in CSS, a percentage of it.
fn color_channel(value: &Eval<'_>, context: &dyn EvalContext, function: &str) -> Result<u8> {
    let value = match value {
        Eval::Percent(percent) => percent * 255.0 / 100.0,
        other => zero_power(other, context, function)?,
    };
    finite(value, context).map(channel)
}

fn call<'a>(name: &str, arguments: &[Expr<'a>], context: &dyn EvalContext) -> Result<Eval<'a>> {
    let extensions = context.extensions();
    match name {
        // 5.10.1 Number functions.
        "floor" | "ceiling" | "round" | "abs" => {
            arity(name, arguments, 1, context)?;
            let argument = evaluate(&arguments[0], context)?;
            if name == "abs" {
                let (value, power) = numeric(&argument, context)?;
                return Ok(Eval::Numeric {
                    value: value.abs(),
                    power,
                });
            }
            let value = zero_power(&argument, context, name)?;
            let value = match name {
                "floor" => value.floor(),
                "ceiling" => value.ceil(),
                _ => (value + 0.5).floor(),
            };
            Ok(Eval::number(value))
        }
        "min" | "max" => {
            arity(name, arguments, 2, context)?;
            let left = evaluate(&arguments[0], context)?;
            let right = evaluate(&arguments[1], context)?;
            let (left, right, power) = same_power(&left, &right, context, name)?;
            let value = if name == "min" {
                left.min(right)
            } else {
                left.max(right)
            };
            Ok(Eval::Numeric { value, power })
        }
        // 5.10.2 Colour functions.
        "rgb" | "rgba" => {
            // CSS Color 4 makes the two names aliases of each other.
            if !(extensions.color_notations && arguments.len() == 4) {
                arity(name, arguments, 3, context)?;
            }
            let mut channels = [0u8; 3];
            for (slot, argument) in channels.iter_mut().zip(arguments) {
                let value = evaluate(argument, context)?;
                *slot = color_channel(&value, context, name)?;
            }
            let [red, green, blue] = channels;
            Ok(Eval::Color(match arguments.get(3) {
                None => Color::rgb(red, green, blue),
                Some(argument) => {
                    let value = evaluate(argument, context)?;
                    Color::rgba(red, green, blue, alpha(&value, context, name)?)
                }
            }))
        }
        "rgb-icc" => {
            if arguments.len() < 4 {
                return Err(FoError::expression(
                    context.property_name(),
                    "`rgb-icc()` takes at least four arguments",
                ));
            }
            let mut fallback = [0u8; 3];
            for (slot, argument) in fallback.iter_mut().zip(&arguments[..3]) {
                let value = evaluate(argument, context)?;
                *slot = color_channel(&value, context, "rgb-icc")?;
            }
            let profile = profile_name(&arguments[3..]).ok_or_else(|| {
                FoError::expression(
                    context.property_name(),
                    "the fourth argument of `rgb-icc()` must be a colour profile name",
                )
            })?;
            let mut components = Vec::new();
            if profile == Color::CMYK_PROFILE {
                components.extend(cmyk_components("#CMYK", &arguments[4..], context)?);
            } else {
                for argument in &arguments[4..] {
                    let value = evaluate(argument, context)?;
                    components.push(finite(zero_power(&value, context, "rgb-icc")?, context)?);
                }
            }
            Ok(Eval::Color(Color::RgbIcc {
                red: fallback[0],
                green: fallback[1],
                blue: fallback[2],
                profile: profile.to_owned(),
                components,
            }))
        }
        // Not in XSL 1.1; an extension of Apache FOP.
        "cmyk" => cmyk_components("cmyk", arguments, context)
            .map(|[cyan, magenta, yellow, black]| Color::cmyk(cyan, magenta, yellow, black))
            .map(Eval::Color),
        "system-color" => {
            arity(name, arguments, 1, context)?;
            let color = argument_name(arguments).ok_or_else(|| {
                FoError::expression(
                    context.property_name(),
                    "`system-color()` takes a colour name",
                )
            })?;
            context.system_color(color).map(Eval::Color)
        }
        // 5.10.3 Font functions.
        "system-font" => {
            if arguments.is_empty() || arguments.len() > 2 {
                return Err(FoError::expression(
                    context.property_name(),
                    "`system-font()` takes one or two arguments",
                ));
            }
            let font = argument_name(arguments).ok_or_else(|| {
                FoError::expression(context.property_name(), "`system-font()` takes a font name")
            })?;
            let property = argument_name(&arguments[1..]);
            context.system_font(font, property).map(Eval::Value)
        }
        // 5.10.4 Property value functions.
        "from-parent" => context
            .from_parent(argument_name(arguments))
            .map(Eval::Value),
        "inherited-property-value" => context
            .inherited_property_value(argument_name(arguments))
            .map(Eval::Value),
        "from-nearest-specified-value" => context
            .from_nearest_specified_value(argument_name(arguments))
            .map(Eval::Value),
        "from-page-master-region" => context
            .from_page_master_region(argument_name(arguments))
            .map(Eval::Value),
        "from-table-column" => context
            .from_table_column(argument_name(arguments))
            .map(Eval::Value),
        "merge-property-values" => context
            .merge_property_values(argument_name(arguments))
            .map(Eval::Value),
        "label-end" => {
            arity(name, arguments, 0, context)?;
            context.label_end().map(Eval::Value)
        }
        "body-start" => {
            arity(name, arguments, 0, context)?;
            context.body_start().map(Eval::Value)
        }
        "proportional-column-width" => {
            arity(name, arguments, 1, context)?;
            let value = evaluate(&arguments[0], context)?;
            let share = zero_power(&value, context, "proportional-column-width")?;
            Ok(Eval::Value(Value::ProportionalColumnWidth(share)))
        }
        // An extension: the expressions of XSL need no function around them.
        "calc" => {
            arity(name, arguments, 1, context)?;
            evaluate(&arguments[0], context)
        }
        other => Err(unknown_function(other, context)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bare {
        font_size: f64,
        reference: Option<Length>,
    }

    impl EvalContext for Bare {
        fn property_name(&self) -> &str {
            "test"
        }
        fn font_size(&self) -> f64 {
            self.font_size
        }
        fn pixels_per_inch(&self) -> f64 {
            72.0
        }
        fn percent_reference(&self) -> Option<Length> {
            self.reference
        }
        fn from_parent(&self, _: Option<&str>) -> Result<Value> {
            Ok(Value::Length(Length::from_points(3.0)))
        }
        fn inherited_property_value(&self, _: Option<&str>) -> Result<Value> {
            Ok(Value::Length(Length::from_points(5.0)))
        }
        fn from_nearest_specified_value(&self, _: Option<&str>) -> Result<Value> {
            Ok(Value::Absent)
        }
        fn from_page_master_region(&self, _: Option<&str>) -> Result<Value> {
            Ok(Value::Absent)
        }
        fn from_table_column(&self, _: Option<&str>) -> Result<Value> {
            Ok(Value::Absent)
        }
        fn merge_property_values(&self, _: Option<&str>) -> Result<Value> {
            Ok(Value::Absent)
        }
        fn label_end(&self) -> Result<Value> {
            Ok(Value::Absent)
        }
        fn body_start(&self) -> Result<Value> {
            Ok(Value::Absent)
        }
        fn system_font(&self, _: &str, _: Option<&str>) -> Result<Value> {
            Ok(Value::Absent)
        }
        fn system_color(&self, name: &str) -> Result<Color> {
            Ok(Color::System(name.to_owned()))
        }
    }

    fn eval(input: &str) -> Eval<'_> {
        let context = Bare {
            font_size: 10.0,
            reference: None,
        };
        let expr = parse("test", input, Extensions::default()).expect("parses");
        evaluate(&expr, &context).expect("evaluates")
    }

    /// A property value comes from a document, so a parenthesis chain has to
    /// come back as an error rather than as a stack overflow, which would abort
    /// the process instead of failing the property.
    #[test]
    fn deeply_nested_parentheses_are_rejected_instead_of_overflowing() {
        for levels in [700_usize, 10_000, 100_000] {
            let input = format!("{}1pt{}", "(".repeat(levels), ")".repeat(levels));
            let error = parse("test", &input, Extensions::default())
                .expect_err("a chain that deep must be refused");
            assert!(
                error.to_string().contains("nests more than"),
                "unexpected error: {error}"
            );
        }
        assert!(
            parse(
                "test",
                &format!("{}1pt", "-".repeat(100_000)),
                Extensions::default()
            )
            .is_err()
        );
        let arguments = format!("{}1pt{}", "round(".repeat(1000), ")".repeat(1000));
        assert!(parse("test", &arguments, Extensions::default()).is_err());
    }

    #[test]
    fn nesting_just_inside_the_bound_still_parses() {
        let levels = MAX_DEPTH - 8;
        let input = format!("{}1pt{}", "(".repeat(levels), ")".repeat(levels));
        assert_eq!(eval(&input), Eval::length(1.0));
    }

    #[test]
    fn operator_precedence_matches_the_grammar() {
        assert_eq!(eval("2*3 + 4 div 5"), Eval::number(6.8));
        assert_eq!(eval("2 + 3 * 4"), Eval::number(14.0));
        assert_eq!(eval("(2 + 3) * 4"), Eval::number(20.0));
    }

    #[test]
    fn unit_arithmetic_tracks_the_unit_power() {
        assert_eq!(eval("10pt + 2pt"), Eval::length(12.0));
        assert_eq!(eval("2 * 3pt"), Eval::length(6.0));
        assert_eq!(
            eval("3pt * 4pt"),
            Eval::Numeric {
                value: 12.0,
                power: 2
            }
        );
        assert_eq!(eval("1in div 1pt"), Eval::number(72.0));
        assert!(parse("test", "1pt + 1", Extensions::default()).is_ok());
        let context = Bare {
            font_size: 10.0,
            reference: None,
        };
        let expr = parse("test", "1pt + 1", Extensions::default()).expect("parses");
        assert!(evaluate(&expr, &context).is_err(), "mixed unit powers");
    }

    #[test]
    fn em_resolves_against_the_current_font_size() {
        assert_eq!(eval("1.5em"), Eval::length(15.0));
    }

    #[test]
    fn mod_follows_the_java_semantics_of_the_note() {
        assert_eq!(eval("5 mod 2"), Eval::number(1.0));
        assert_eq!(eval("5 mod -2"), Eval::number(1.0));
        assert_eq!(eval("-5 mod 2"), Eval::number(-1.0));
        assert_eq!(eval("-5 mod -2"), Eval::number(-1.0));
    }

    #[test]
    fn number_functions() {
        assert_eq!(eval("floor(1.7)"), Eval::number(1.0));
        assert_eq!(eval("ceiling(1.2)"), Eval::number(2.0));
        assert_eq!(eval("round(1.5)"), Eval::number(2.0));
        assert_eq!(eval("round(-1.5)"), Eval::number(-1.0));
        assert_eq!(eval("abs(-3pt)"), Eval::length(3.0));
        assert_eq!(eval("min(3pt, 4pt)"), Eval::length(3.0));
        assert_eq!(eval("max(3pt, 4pt)"), Eval::length(4.0));
        assert_eq!(eval("floor(1.4in div 1.0in) * 1.0in"), Eval::length(72.0));
    }

    #[test]
    fn colour_functions() {
        assert_eq!(eval("rgb(255, 0, 0)"), Eval::Color(Color::rgb(255, 0, 0)));
        assert_eq!(eval("#00ff00"), Eval::Color(Color::rgb(0, 255, 0)));
        assert_eq!(
            eval("rgb(100%, 0%, 40% + 10%)"),
            Eval::Color(Color::rgb(255, 0, 128))
        );
    }

    #[test]
    fn percentages_resolve_when_a_reference_is_available() {
        let context = Bare {
            font_size: 10.0,
            reference: Some(Length::from_points(200.0)),
        };
        let expr = parse("test", "50% + 5pt", Extensions::default()).expect("parses");
        assert_eq!(
            evaluate(&expr, &context).expect("evaluates"),
            Eval::length(105.0)
        );
    }

    #[test]
    fn percentages_survive_when_no_reference_is_available() {
        assert_eq!(eval("50%"), Eval::Percent(50.0));
    }

    #[test]
    fn property_value_functions_reach_the_context() {
        assert_eq!(
            eval("from-parent(start-indent)"),
            Eval::Value(Value::Length(Length::from_points(3.0)))
        );
        assert_eq!(
            eval("inherited-property-value()"),
            Eval::Value(Value::Length(Length::from_points(5.0)))
        );
    }

    #[test]
    fn linear_arithmetic_keeps_what_only_layout_can_resolve() {
        assert_eq!(eval("50% * 2"), Eval::Percent(100.0));
        assert_eq!(eval("50% - 50% + 3pt"), Eval::length(3.0));
        assert_eq!(
            eval("-(50% - 4pt) div 2"),
            Eval::Partial {
                linear: Linear {
                    length: Length::from_points(2.0),
                    percent: -25.0,
                    base: PercentBase::None,
                },
                share: 0.0,
            }
        );
        assert_eq!(
            eval("2 * (1in + proportional-column-width(3)) - 10%"),
            Eval::Partial {
                linear: Linear {
                    length: Length::from_points(144.0),
                    percent: -10.0,
                    base: PercentBase::None,
                },
                share: 6.0,
            }
        );
    }

    #[test]
    fn percentages_of_different_reference_values_do_not_add_up() {
        let of = |base| Linear {
            length: Length::ZERO,
            percent: 10.0,
            base,
        };
        let width = of(PercentBase::ContainingBlockWidth);
        let area = of(PercentBase::InlineProgressionDimension);
        assert_eq!(width.add_scaled(area, 1.0), None);
        let context = Bare {
            font_size: 10.0,
            reference: None,
        };
        let left = Eval::Value(Value::Linear(width));
        assert!(apply(Operator::Add, &left, &Eval::Percent(1.0), &context).is_err());
    }

    #[test]
    fn unknown_functions_are_errors() {
        let context = Bare {
            font_size: 10.0,
            reference: None,
        };
        let expr = parse("test", "nonesuch(1)", Extensions::default()).expect("parses");
        assert!(evaluate(&expr, &context).is_err());
    }
}
