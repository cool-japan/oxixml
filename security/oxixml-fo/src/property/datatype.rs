//! The property datatypes of [XSL 1.1 §5.11].
//!
//! Every datatype that a formatting property can take is represented here: the
//! scalar ones ([`Length`], [`Color`], [`Measure`]) and the *compound* ones
//! ([`Space`], [`Keep`], [`LengthRange`], [`LengthConditional`],
//! [`LengthBpIp`]) whose components are addressed in a stylesheet by appending
//! `.component` to the property name.
//!
//! [XSL 1.1 §5.11]: https://www.w3.org/TR/xsl11/#datatype

use core::fmt;

use crate::property::spec::PercentBase;

/// A unit of measure, as defined by [XSL 1.1 §5.9.13].
///
/// `em` is the only *relative* unit; it is resolved against the font size in
/// force for the formatting object being refined.
///
/// [XSL 1.1 §5.9.13]: https://www.w3.org/TR/xsl11/#d0e5752
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// Centimetres.
    Cm,
    /// Millimetres.
    Mm,
    /// Inches, defined as `2.54cm`.
    In,
    /// Points, defined as `1/72in`.
    Pt,
    /// Picas, defined as `12pt`.
    Pc,
    /// Pixels; device dependent, see [`Length::from_unit_with`].
    Px,
    /// Ems; relative to the current font size.
    Em,
}

impl Unit {
    /// Parses a unit name as written in a stylesheet.
    ///
    /// ```
    /// use oxixml_fo::property::Unit;
    ///
    /// assert_eq!(Unit::parse("mm"), Some(Unit::Mm));
    /// assert_eq!(Unit::parse("furlong"), None);
    /// ```
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "cm" => Self::Cm,
            "mm" => Self::Mm,
            "in" => Self::In,
            "pt" => Self::Pt,
            "pc" => Self::Pc,
            "px" => Self::Px,
            "em" => Self::Em,
            _ => return None,
        })
    }

    /// The unit name as written in a stylesheet.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cm => "cm",
            Self::Mm => "mm",
            Self::In => "in",
            Self::Pt => "pt",
            Self::Pc => "pc",
            Self::Px => "px",
            Self::Em => "em",
        }
    }

    /// Whether this unit is relative and therefore needs a context to resolve.
    #[must_use]
    pub const fn is_relative(self) -> bool {
        matches!(self, Self::Em)
    }
}

/// An absolute length, stored in points (`1pt = 1/72in`).
///
/// Lengths are computed values: relative units have already been resolved, so a
/// `Length` can be compared and added without a context.
///
/// ```
/// use oxixml_fo::property::{Length, Unit};
///
/// let inch = Length::from_unit(1.0, Unit::In);
/// assert!((inch.points() - 72.0).abs() < 1e-9);
/// assert_eq!(inch + Length::from_points(6.0), Length::from_points(78.0));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Length(f64);

impl Length {
    /// The zero length.
    pub const ZERO: Self = Self(0.0);

    /// The largest length a property value may have, in either direction.
    ///
    /// It is the largest number of millipoints in 32 bits, about 757 metres and
    /// the limit of Apache FOP. Refinement rejects a specification beyond it, so
    /// that a formatter can add up lengths without looking for infinities.
    pub const MAX: Self = Self(i32::MAX as f64 / 1000.0);

    /// Creates a length from a measurement in points.
    #[must_use]
    pub const fn from_points(points: f64) -> Self {
        Self(points)
    }

    /// Creates a length from `value` expressed in `unit`, assuming the default
    /// resolution of 72 pixels per inch and a font size of 12pt.
    ///
    /// Use [`Length::from_unit_with`] to supply the real values.
    #[must_use]
    pub fn from_unit(value: f64, unit: Unit) -> Self {
        Self::from_unit_with(value, unit, 12.0, 72.0)
    }

    /// Creates a length from `value` expressed in `unit`.
    ///
    /// `font_size` (in points) resolves the `em` unit and `pixels_per_inch`
    /// resolves the `px` unit; XSL 1.1 §5.9.13.1 leaves the latter to the
    /// implementation and explicitly permits treating `px` as a fixed
    /// conversion factor.
    #[must_use]
    pub fn from_unit_with(value: f64, unit: Unit, font_size: f64, pixels_per_inch: f64) -> Self {
        let points = match unit {
            Unit::Cm => value * 72.0 / 2.54,
            Unit::Mm => value * 72.0 / 25.4,
            Unit::In => value * 72.0,
            Unit::Pt => value,
            Unit::Pc => value * 12.0,
            Unit::Px => {
                if pixels_per_inch == 0.0 {
                    value
                } else {
                    value * 72.0 / pixels_per_inch
                }
            }
            Unit::Em => value * font_size,
        };
        Self(points)
    }

    /// The length in points.
    #[must_use]
    pub const fn points(self) -> f64 {
        self.0
    }

    /// The length in millipoints, the integral unit used by renderers.
    #[must_use]
    pub fn millipoints(self) -> i64 {
        (self.0 * 1000.0).round() as i64
    }

    /// Returns the smaller of two lengths.
    #[must_use]
    pub fn min(self, other: Self) -> Self {
        if other.0 < self.0 { other } else { self }
    }

    /// Returns the larger of two lengths.
    #[must_use]
    pub fn max(self, other: Self) -> Self {
        if other.0 > self.0 { other } else { self }
    }
}

impl core::ops::Add for Length {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}

impl core::ops::Sub for Length {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}

impl core::ops::Neg for Length {
    type Output = Self;
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl core::ops::Mul<f64> for Length {
    type Output = Self;
    fn mul(self, rhs: f64) -> Self {
        Self(self.0 * rhs)
    }
}

impl core::iter::Sum for Length {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        Self(iter.map(|l| l.0).sum())
    }
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}pt", self.0)
    }
}

/// `length + percent% of base`: a sum that refinement cannot finish because the
/// base is a layout result.
///
/// Unlike a plain percentage, whose base follows from the property it was
/// written on, the base is part of the value: a `margin-left` percentage that
/// ends up in `start-indent` still refers to the containing block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Linear {
    /// The absolute part.
    pub length: Length,
    /// The percentage part, `100.0` meaning 100%.
    ///
    /// Single precision keeps a [`Measure`], and with it every
    /// [`Value`](crate::property::Value), as small as it is without this type.
    pub percent: f32,
    /// What the percentage refers to.
    pub base: PercentBase,
}

impl Linear {
    /// A sum without a percentage part.
    #[must_use]
    pub const fn fixed(length: Length) -> Self {
        Self {
            length,
            percent: 0.0,
            base: PercentBase::None,
        }
    }

    /// `self + factor * other`, or `None` when the two percentages refer to
    /// different things.
    #[must_use]
    pub fn add_scaled(self, other: Self, factor: f64) -> Option<Self> {
        let base = match (self.percent == 0.0, other.percent == 0.0) {
            (_, true) => self.base,
            (true, false) => other.base,
            (false, false) if self.base == other.base => self.base,
            (false, false) => return None,
        };
        Some(Self {
            length: self.length + other.length * factor,
            percent: self.percent + other.percent * factor as f32,
            base,
        })
    }

    /// The length this stands for once the base is known.
    #[must_use]
    pub fn resolve(self, reference: Length) -> Length {
        self.length + reference * (f64::from(self.percent) / 100.0)
    }
}

impl fmt::Display for Linear {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} + {}% of {:?}", self.length, self.percent, self.base)
    }
}

/// A length that may still be relative to something the formatter has not
/// determined yet.
///
/// A percentage whose reference value is unknown at refinement time (the width
/// of a containing block, say) is *preserved* rather than guessed at; the
/// downstream formatter resolves it once the area geometry is known.
///
/// More forms may follow, so a `match` outside of this crate needs an arm `_`.
/// [`resolve`](Self::resolve) covers every form:
///
/// ```
/// use oxixml_fo::property::{Length, Measure};
///
/// let width = Length::from_points(200.0);
/// let points = |measure: Measure| match measure {
///     Measure::Auto => None,
///     Measure::Length(length) => Some(length.points()),
///     other => other.resolve(width).map(Length::points),
/// };
/// assert_eq!(points(Measure::Percent(25.0)), Some(50.0));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub enum Measure {
    /// An absolute length.
    Length(Length),
    /// A percentage of the property-specific reference value, `100.0` meaning
    /// 100%.
    Percent(f64),
    /// The sum of a length and a percentage.
    Linear(Linear),
    /// The `auto` keyword.
    #[default]
    Auto,
}

impl Measure {
    /// A zero-length measure.
    pub const ZERO: Self = Self::Length(Length::ZERO);

    /// Returns the absolute length, if this measure is one.
    #[must_use]
    pub const fn length(self) -> Option<Length> {
        match self {
            Self::Length(length) => Some(length),
            _ => None,
        }
    }

    /// Resolves this measure against `reference`, returning `None` when the
    /// measure is `auto`.
    #[must_use]
    pub fn resolve(self, reference: Length) -> Option<Length> {
        match self {
            Self::Length(length) => Some(length),
            Self::Percent(pct) => Some(Length::from_points(reference.points() * pct / 100.0)),
            Self::Linear(linear) => Some(linear.resolve(reference)),
            Self::Auto => None,
        }
    }
}

impl fmt::Display for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length(length) => write!(f, "{length}"),
            Self::Percent(pct) => write!(f, "{pct}%"),
            Self::Linear(linear) => write!(f, "{linear}"),
            Self::Auto => f.write_str("auto"),
        }
    }
}

/// The `.conditionality` component of a `<space>` or `<length-conditional>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Conditionality {
    /// The space or border is discarded at a leading or trailing edge.
    #[default]
    Discard,
    /// The space or border is retained at a leading or trailing edge.
    Retain,
}

impl Conditionality {
    /// Parses the keyword form.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "discard" => Some(Self::Discard),
            "retain" => Some(Self::Retain),
            _ => None,
        }
    }

    /// The keyword as written in a stylesheet.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Discard => "discard",
            Self::Retain => "retain",
        }
    }
}

/// The `.precedence` component of a `<space>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precedence {
    /// The `force` keyword: this space is never discarded by the space
    /// resolution of XSL 1.1 §4.3.
    Force,
    /// A numeric precedence; the initial value is `0`.
    Value(i32),
}

impl Precedence {
    /// The initial value, `0`.
    pub const INITIAL: Self = Self::Value(0);
}

impl Default for Precedence {
    fn default() -> Self {
        Self::INITIAL
    }
}

/// The `<space>` compound datatype of XSL 1.1 §5.11.
///
/// Its five components are addressed in a stylesheet as `space-before.minimum`,
/// `space-before.optimum`, and so on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Space {
    /// The `.minimum` component.
    pub minimum: Measure,
    /// The `.optimum` component.
    pub optimum: Measure,
    /// The `.maximum` component.
    pub maximum: Measure,
    /// The `.precedence` component.
    pub precedence: Precedence,
    /// The `.conditionality` component.
    pub conditionality: Conditionality,
}

impl Space {
    /// The initial value of the `space-*` properties: all lengths zero,
    /// precedence `0`, conditionality `discard`.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            minimum: Measure::ZERO,
            optimum: Measure::ZERO,
            maximum: Measure::ZERO,
            precedence: Precedence::INITIAL,
            conditionality: Conditionality::Discard,
        }
    }

    /// Builds the short form: every `<length>` component takes `measure` and the
    /// remaining components keep their initial values (XSL 1.1 §5.11).
    #[must_use]
    pub fn uniform(measure: Measure) -> Self {
        Self {
            minimum: measure,
            optimum: measure,
            maximum: measure,
            precedence: Precedence::INITIAL,
            conditionality: Conditionality::Discard,
        }
    }

    /// Builds the short form of `line-height`: the three lengths take
    /// `measure`, the precedence is `force` and the conditionality `retain`
    /// (XSL 1.1 §7.16.4).
    #[must_use]
    pub fn line_height(measure: Measure) -> Self {
        Self {
            precedence: Precedence::Force,
            conditionality: Conditionality::Retain,
            ..Self::uniform(measure)
        }
    }

    /// Clamps `minimum` and `maximum` around `optimum`, as XSL 1.1 §5.11
    /// requires when the specified range is inconsistent.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        if let (Measure::Length(min), Measure::Length(opt)) = (self.minimum, self.optimum)
            && min > opt
        {
            self.minimum = Measure::Length(opt);
        }
        if let (Measure::Length(max), Measure::Length(opt)) = (self.maximum, self.optimum)
            && max < opt
        {
            self.maximum = Measure::Length(opt);
        }
        self
    }
}

/// The `<length-range>` compound datatype of XSL 1.1 §5.11.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthRange {
    /// The `.minimum` component.
    pub minimum: Measure,
    /// The `.optimum` component.
    pub optimum: Measure,
    /// The `.maximum` component.
    pub maximum: Measure,
}

impl LengthRange {
    /// A range whose three components are all `auto`.
    #[must_use]
    pub fn auto() -> Self {
        Self::default()
    }

    /// Builds the short form: every component takes `measure`.
    #[must_use]
    pub fn uniform(measure: Measure) -> Self {
        Self {
            minimum: measure,
            optimum: measure,
            maximum: measure,
        }
    }

    /// Clamps `minimum` and `maximum` around `optimum`.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        if let (Measure::Length(min), Measure::Length(opt)) = (self.minimum, self.optimum)
            && min > opt
        {
            self.minimum = Measure::Length(opt);
        }
        if let (Measure::Length(max), Measure::Length(opt)) = (self.maximum, self.optimum)
            && max < opt
        {
            self.maximum = Measure::Length(opt);
        }
        self
    }
}

/// The `<length-conditional>` compound datatype of XSL 1.1 §5.11.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthConditional {
    /// The `.length` component.
    pub length: Measure,
    /// The `.conditionality` component.
    pub conditionality: Conditionality,
}

impl LengthConditional {
    /// Builds the short form: `.length` takes `measure`, `.conditionality`
    /// keeps its initial value of `discard`.
    #[must_use]
    pub fn new(measure: Measure) -> Self {
        Self {
            length: measure,
            conditionality: Conditionality::Discard,
        }
    }
}

/// The `<length-bp-ip-direction>` compound datatype of XSL 1.1 §5.11.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthBpIp {
    /// The `.block-progression-direction` component.
    pub block_progression_direction: Measure,
    /// The `.inline-progression-direction` component.
    pub inline_progression_direction: Measure,
}

impl LengthBpIp {
    /// Builds the short form: both components take `measure`.
    #[must_use]
    pub fn uniform(measure: Measure) -> Self {
        Self {
            block_progression_direction: measure,
            inline_progression_direction: measure,
        }
    }
}

/// The value of one component of the `<keep>` compound datatype.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeepValue {
    /// `auto`: no keep constraint.
    #[default]
    Auto,
    /// `always`: an infinitely strong keep constraint.
    Always,
    /// A numeric keep strength.
    Strength(i32),
}

impl KeepValue {
    /// Parses a keep component value.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "always" => Some(Self::Always),
            other => other.parse::<i32>().ok().map(Self::Strength),
        }
    }
}

/// The `<keep>` compound datatype of XSL 1.1 §5.11.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Keep {
    /// The `.within-line` component.
    pub within_line: KeepValue,
    /// The `.within-column` component.
    pub within_column: KeepValue,
    /// The `.within-page` component.
    pub within_page: KeepValue,
}

impl Keep {
    /// Builds the short form: every component takes `value` (XSL 1.1 §5.11).
    #[must_use]
    pub fn uniform(value: KeepValue) -> Self {
        Self {
            within_line: value,
            within_column: value,
            within_page: value,
        }
    }
}

/// The `<shape>` datatype, `rect(<top> <right> <bottom> <left>)`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Shape {
    /// Offset from the top edge of the content rectangle.
    pub top: Measure,
    /// Offset from the right edge of the content rectangle.
    pub right: Measure,
    /// Offset from the bottom edge of the content rectangle.
    pub bottom: Measure,
    /// Offset from the left edge of the content rectangle.
    pub left: Measure,
}

/// A colour, as produced by the `<color>` datatype and the colour functions of
/// XSL 1.1 §5.10.2.
#[derive(Debug, Clone, PartialEq)]
pub enum Color {
    /// An sRGB colour.
    Rgb {
        /// Red component.
        red: u8,
        /// Green component.
        green: u8,
        /// Blue component.
        blue: u8,
    },
    /// An ICC colour with its sRGB fallback, from `rgb-icc()`.
    RgbIcc {
        /// Red component of the sRGB fallback.
        red: u8,
        /// Green component of the sRGB fallback.
        green: u8,
        /// Blue component of the sRGB fallback.
        blue: u8,
        /// Name of the colour profile declared with `fo:color-profile`.
        profile: String,
        /// Profile-specific colour values.
        components: Vec<f64>,
    },
    /// A system colour, from `system-color()`.
    System(String),
    /// The `transparent` keyword.
    Transparent,
}

impl Color {
    /// The `black` colour.
    pub const BLACK: Self = Self::Rgb {
        red: 0,
        green: 0,
        blue: 0,
    };

    /// The profile name of an uncalibrated CMYK colour in `rgb-icc()`.
    ///
    /// It is not in XSL 1.1, where a profile has to be declared, but an
    /// extension of Apache FOP.
    pub const CMYK_PROFILE: &'static str = "#CMYK";

    /// Builds an uncalibrated CMYK colour from components between 0 and 1.
    ///
    /// The result is a [`Color::RgbIcc`] of the profile
    /// [`CMYK_PROFILE`](Self::CMYK_PROFILE), whose sRGB fallback is the plain
    /// conversion `(1 - c)(1 - k)`.
    ///
    /// ```
    /// use oxixml_fo::property::Color;
    ///
    /// assert_eq!(Color::cmyk(0.0, 1.0, 1.0, 0.0).to_string(), "#ff0000");
    /// ```
    #[must_use]
    pub fn cmyk(cyan: f64, magenta: f64, yellow: f64, black: f64) -> Self {
        let channel = |ink: f64| ((1.0 - ink) * (1.0 - black) * 255.0).round() as u8;
        Self::RgbIcc {
            red: channel(cyan),
            green: channel(magenta),
            blue: channel(yellow),
            profile: Self::CMYK_PROFILE.to_owned(),
            components: vec![cyan, magenta, yellow, black],
        }
    }

    /// The profile name of an sRGB colour with an alpha value.
    ///
    /// XSL 1.1 has no such colours. They are read if
    /// [`Extensions::color_notations`](crate::property::Extensions::color_notations)
    /// is set.
    pub const ALPHA_PROFILE: &'static str = "#alpha";

    /// Builds an sRGB colour that is `alpha` opaque, from 0 to 1.
    ///
    /// Unless it is opaque, the result is a [`Color::RgbIcc`] of the profile
    /// [`ALPHA_PROFILE`](Self::ALPHA_PROFILE) with the alpha value as its only
    /// component, so code that knows nothing about transparency falls back to
    /// the opaque colour. [`Color::alpha`] reads the value.
    ///
    /// ```
    /// use oxixml_fo::property::Color;
    ///
    /// let color = Color::rgba(0xff, 0x00, 0x00, 0.5);
    /// assert_eq!(color.alpha(), 0.5);
    /// assert_eq!(color.to_string(), "#ff000080");
    /// assert_eq!(Color::rgba(1, 2, 3, 1.0), Color::rgb(1, 2, 3));
    /// ```
    #[must_use]
    pub fn rgba(red: u8, green: u8, blue: u8, alpha: f64) -> Self {
        if alpha >= 1.0 {
            return Self::rgb(red, green, blue);
        }
        Self::RgbIcc {
            red,
            green,
            blue,
            profile: Self::ALPHA_PROFILE.to_owned(),
            components: vec![alpha.max(0.0)],
        }
    }

    /// How opaque the colour is: 1 for every colour of XSL 1.1 but
    /// `transparent`, for which it is 0.
    #[must_use]
    pub fn alpha(&self) -> f64 {
        match self {
            Self::Transparent => 0.0,
            Self::RgbIcc {
                profile,
                components,
                ..
            } if profile == Self::ALPHA_PROFILE => components.first().copied().unwrap_or(1.0),
            _ => 1.0,
        }
    }

    /// Builds an sRGB colour from three channel values.
    #[must_use]
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self::Rgb { red, green, blue }
    }

    /// Resolves a colour keyword: the sixteen of XSL 1.1 §5.11, `transparent`,
    /// and, as an extension, the other colour names of SVG 1.1 §4.2.
    ///
    /// ```
    /// use oxixml_fo::property::Color;
    ///
    /// assert_eq!(Color::from_keyword("navy"), Some(Color::rgb(0x00, 0x00, 0x80)));
    /// assert_eq!(Color::from_keyword("chartreuse"), Some(Color::rgb(0x7f, 0xff, 0x00)));
    /// assert_eq!(Color::from_keyword("nonesuch"), None);
    /// ```
    #[must_use]
    pub fn from_keyword(name: &str) -> Option<Self> {
        let (red, green, blue) = match name {
            "aqua" => (0x00, 0xff, 0xff),
            "black" => (0x00, 0x00, 0x00),
            "blue" => (0x00, 0x00, 0xff),
            "fuchsia" => (0xff, 0x00, 0xff),
            "gray" => (0x80, 0x80, 0x80),
            "green" => (0x00, 0x80, 0x00),
            "lime" => (0x00, 0xff, 0x00),
            "maroon" => (0x80, 0x00, 0x00),
            "navy" => (0x00, 0x00, 0x80),
            "olive" => (0x80, 0x80, 0x00),
            "purple" => (0x80, 0x00, 0x80),
            "red" => (0xff, 0x00, 0x00),
            "silver" => (0xc0, 0xc0, 0xc0),
            "teal" => (0x00, 0x80, 0x80),
            "white" => (0xff, 0xff, 0xff),
            "yellow" => (0xff, 0xff, 0x00),
            "transparent" => return Some(Self::Transparent),
            // Not in XSL 1.1, but written by every major stylesheet family.
            other => return crate::property::svg_colors::lookup(other),
        };
        Some(Self::Rgb { red, green, blue })
    }

    /// Parses the `#rgb` and `#rrggbb` hexadecimal notations.
    ///
    /// ```
    /// use oxixml_fo::property::Color;
    ///
    /// assert_eq!(Color::from_hex("#0f8"), Some(Color::rgb(0x00, 0xff, 0x88)));
    /// assert_eq!(Color::from_hex("#00ff88"), Some(Color::rgb(0x00, 0xff, 0x88)));
    /// ```
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let nibble = |c: char| c.to_digit(16).map(|d| d as u8);
        let mut chars = digits.chars();
        match digits.len() {
            3 => {
                let red = nibble(chars.next()?)?;
                let green = nibble(chars.next()?)?;
                let blue = nibble(chars.next()?)?;
                Some(Self::Rgb {
                    red: red * 17,
                    green: green * 17,
                    blue: blue * 17,
                })
            }
            6 => {
                let mut byte = || -> Option<u8> {
                    let high = nibble(chars.next()?)?;
                    let low = nibble(chars.next()?)?;
                    Some(high * 16 + low)
                };
                let red = byte()?;
                let green = byte()?;
                let blue = byte()?;
                Some(Self::Rgb { red, green, blue })
            }
            _ => None,
        }
    }

    /// Parses the notations of [`Color::from_hex`], and `#rgba` and
    /// `#rrggbbaa` of CSS Color 4.
    ///
    /// ```
    /// use oxixml_fo::property::Color;
    ///
    /// assert_eq!(Color::from_hex_with_alpha("#f00"), Color::from_hex("#f00"));
    /// assert_eq!(Color::from_hex_with_alpha("#f003"), Some(Color::rgba(255, 0, 0, 0.2)));
    /// assert_eq!(Color::from_hex_with_alpha("#ff000033"), Some(Color::rgba(255, 0, 0, 0.2)));
    /// ```
    #[must_use]
    pub fn from_hex_with_alpha(text: &str) -> Option<Self> {
        let split = match text.len() {
            5 => 4,
            9 => 7,
            _ => return Self::from_hex(text),
        };
        let (color, alpha) = text.split_at_checked(split)?;
        if !alpha.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        let largest = if alpha.len() == 1 { 15.0 } else { 255.0 };
        let alpha = f64::from(u8::from_str_radix(alpha, 16).ok()?) / largest;
        match Self::from_hex(color)? {
            Self::Rgb { red, green, blue } => Some(Self::rgba(red, green, blue, alpha)),
            _ => None,
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RgbIcc {
                red,
                green,
                blue,
                profile,
                ..
            } if profile == Self::ALPHA_PROFILE => {
                let alpha = (self.alpha() * 255.0).round() as u8;
                write!(f, "#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
            }
            Self::Rgb { red, green, blue }
            | Self::RgbIcc {
                red, green, blue, ..
            } => write!(f, "#{red:02x}{green:02x}{blue:02x}"),
            Self::System(name) => write!(f, "system-color({name})"),
            Self::Transparent => f.write_str("transparent"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_conversions_match_the_recommendation() {
        assert!((Length::from_unit(1.0, Unit::In).points() - 72.0).abs() < 1e-9);
        assert!((Length::from_unit(2.54, Unit::Cm).points() - 72.0).abs() < 1e-9);
        assert!((Length::from_unit(25.4, Unit::Mm).points() - 72.0).abs() < 1e-9);
        assert!((Length::from_unit(1.0, Unit::Pc).points() - 12.0).abs() < 1e-9);
        assert!((Length::from_unit_with(2.0, Unit::Em, 10.0, 72.0).points() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn space_normalization_clamps_to_optimum() {
        let space = Space {
            minimum: Measure::Length(Length::from_points(10.0)),
            optimum: Measure::Length(Length::from_points(5.0)),
            maximum: Measure::Length(Length::from_points(1.0)),
            ..Space::zero()
        }
        .normalized();
        assert_eq!(space.minimum, Measure::Length(Length::from_points(5.0)));
        assert_eq!(space.maximum, Measure::Length(Length::from_points(5.0)));
    }

    #[test]
    fn hex_colors_round_trip() {
        assert_eq!(Color::from_hex("#fff"), Some(Color::rgb(255, 255, 255)));
        assert_eq!(Color::from_hex("#zzz"), None);
        assert_eq!(Color::from_hex("fff"), None);
        // Alpha values are an extension that has to be asked for.
        assert_eq!(Color::from_hex("#ffff"), None);
        for text in ["#zfff", "#fffz", "ffff", "#fffff", "#ffffff+f", "#\u{e9}ab"] {
            assert_eq!(Color::from_hex_with_alpha(text), None, "{text}");
        }
    }
}
