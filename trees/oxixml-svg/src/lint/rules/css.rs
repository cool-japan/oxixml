//! The part of CSS that the typed values have no room for.
//!
//! [`crate::values`] reads a length, a color or a paint into a type of its
//! own, and those types hold what has a value by itself. `ButtonFace`,
//! `calc(100% - 2em)`, `lab(50% 40 59)` and `var(--accent)` have none before
//! a style system has looked at them, but they are valid SVG: SVG 1.1 (§4.2)
//! has the system colors, and SVG 2 (§4.2) reads attributes with the grammar
//! of CSS. So the linter asks this module about a value that the typed
//! parser has refused, and reports it only if it is wrong here too.
//!
//! Every function takes a whole attribute or declaration value and returns
//! the place of the first mistake in it; nothing is computed. Comments are
//! read as CSS has them, escapes (`\70 x`) are not.

use std::ops::RangeInclusive;

use crate::error::ValueError;
use crate::values::color::Color;
use crate::values::iri::{self, FuncIri};
use crate::values::lex::Cursor;
use crate::values::path::PathData;

/// How deep functions and parentheses may be nested in a math function. CSS
/// Values 4 (§10.8) asks for 32 levels and has more treated as invalid.
const MAX_DEPTH: usize = 64;

/// The system colors: those of CSS Color 4 (§6.2) and the ones of CSS 2
/// (§18.2) that it deprecates in its appendix A.
const SYSTEM_COLORS: &[&str] = &[
    "AccentColor",
    "AccentColorText",
    "ActiveText",
    "ButtonBorder",
    "ButtonFace",
    "ButtonText",
    "Canvas",
    "CanvasText",
    "Field",
    "FieldText",
    "GrayText",
    "Highlight",
    "HighlightText",
    "LinkText",
    "Mark",
    "MarkText",
    "SelectedItem",
    "SelectedItemText",
    "VisitedText",
    "ActiveBorder",
    "ActiveCaption",
    "AppWorkspace",
    "Background",
    "ButtonHighlight",
    "ButtonShadow",
    "CaptionText",
    "InactiveBorder",
    "InactiveCaption",
    "InactiveCaptionText",
    "InfoBackground",
    "InfoText",
    "Menu",
    "MenuText",
    "Scrollbar",
    "ThreeDDarkShadow",
    "ThreeDFace",
    "ThreeDHighlight",
    "ThreeDLightShadow",
    "ThreeDShadow",
    "Window",
    "WindowFrame",
    "WindowText",
];

/// The color spaces of `color()` (CSS Color 4 §10.1).
const COLOR_SPACES: &[&str] = &[
    "srgb",
    "srgb-linear",
    "display-p3",
    "display-p3-linear",
    "a98-rgb",
    "prophoto-rgb",
    "rec2020",
    "xyz",
    "xyz-d50",
    "xyz-d65",
];

/// The functions of the `transform` property (CSS Transforms 1 §9.1, and the
/// three-dimensional ones of CSS Transforms 2).
const TRANSFORM_FUNCTIONS: &[&str] = &[
    "matrix",
    "matrix3d",
    "perspective",
    "rotate",
    "rotate3d",
    "rotateX",
    "rotateY",
    "rotateZ",
    "scale",
    "scale3d",
    "scaleX",
    "scaleY",
    "scaleZ",
    "skew",
    "skewX",
    "skewY",
    "translate",
    "translate3d",
    "translateX",
    "translateY",
    "translateZ",
];

/// Checks one `<length-percentage> | <number>`.
pub(super) fn length(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::LENGTH).whole(|reader| reader.component(LENGTHS).map(|_| ()))
}

/// Checks a list of [`length`]s with white space, a comma, or both between
/// them: the positions of the text elements.
pub(super) fn length_list(value: &str) -> Result<(), ValueError> {
    check_list(value, false)
}

/// Checks the list of `stroke-dasharray`: a [`length_list`] without a
/// negative number.
pub(super) fn dash_array(value: &str) -> Result<(), ValueError> {
    check_list(value, true)
}

/// Checks one `<number>`.
pub(super) fn number(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::PERCENTAGE).whole(|reader| reader.component(NUMBERS).map(|_| ()))
}

/// Checks one `<number> | <percentage>`: an opacity, or the offset of a
/// gradient stop.
pub(super) fn number_or_percentage(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::PERCENTAGE).whole(|reader| reader.component(CHANNELS).map(|_| ()))
}

/// Checks a `<number-optional-number>`.
pub(super) fn number_optional_number(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::PERCENTAGE).whole(|reader| {
        reader.component(NUMBERS)?;
        if reader.separator()? {
            reader.component(NUMBERS)?;
        }
        Ok(())
    })
}

/// Checks a `<color>`, with the `<icccolor>` of SVG 1.1 after it.
pub(super) fn color(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::PERCENTAGE).whole(Reader::color)
}

/// Checks a `<paint>`.
pub(super) fn paint(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::PERCENTAGE).whole(Reader::paint)
}

/// The paint server that a valid paint starts with, whatever its fallback:
/// `url(#a) ButtonText`.
pub(super) fn paint_server(value: &str) -> Option<FuncIri> {
    if paint(value).is_err() && substitution(value) != Some(Ok(())) {
        return None;
    }
    let mut cursor = Cursor::new(value);
    cursor.skip_wsp();
    iri::parse_from_cursor(&mut cursor).ok()
}

/// Checks a value of the `transform` property, whose grammar is not that of
/// the attribute: `translateX(10px) rotate(0.5turn)`.
pub(super) fn transform(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::LENGTH).whole(|reader| {
        if reader.keyword("none") {
            return Ok(());
        }
        loop {
            let at = reader.cursor.pos();
            let name = reader.function_name()?;
            if !is_one_of(name, TRANSFORM_FUNCTIONS) {
                return Err(unknown(at, name));
            }
            loop {
                reader.space();
                reader.component(&[Kind::NUMBER, Kind::LENGTH, Kind::ANGLE])?;
                reader.space();
                if !reader.cursor.eat(',') {
                    break;
                }
            }
            reader.cursor.expect_char(')')?;
            reader.space();
            if reader.cursor.is_at_end() {
                return Ok(());
            }
        }
    })
}

/// Checks a value of the `d` property (SVG 2 §9.3.2): `none` or
/// `path("M 0 0 ...")`.
pub(super) fn path(value: &str) -> Result<(), ValueError> {
    Reader::new(value, Kind::PERCENTAGE).whole(|reader| {
        if reader.keyword("none") {
            return Ok(());
        }
        let at = reader.cursor.pos();
        let name = reader.function_name()?;
        if !name.eq_ignore_ascii_case("path") {
            return Err(unknown(at, name));
        }
        reader.space();
        let start = reader.cursor.pos();
        let Some(quote @ ('"' | '\'')) = reader.cursor.bump() else {
            return Err(ValueError::OutOfRange {
                offset: start,
                what: "path() takes a string",
            });
        };
        let data = reader.string(quote)?;
        PathData::parse(data)?;
        reader.space();
        reader.cursor.expect_char(')')
    })
}

/// Checks a value with a `var()` or an `env()` in it, `None` if there is
/// none.
///
/// What stands for such a function is not known before the cascade, so the
/// value has to be taken as valid (CSS Variables 1 §3) as long as the
/// function itself is well-formed, brackets and strings are closed, and no
/// `;` or `!` stands outside of them.
pub(super) fn substitution(value: &str) -> Option<Result<(), ValueError>> {
    let mentions = |name: &str| {
        value
            .as_bytes()
            .windows(name.len())
            .any(|window| window.eq_ignore_ascii_case(name.as_bytes()))
    };
    if !mentions("var(") && !mentions("env(") {
        return None;
    }
    match Reader::new(value, Kind::PERCENTAGE).anything(Vec::new()) {
        Ok(true) => Some(Ok(())),
        Ok(false) => None,
        Err(error) => Some(Err(error)),
    }
}

fn check_list(value: &str, non_negative: bool) -> Result<(), ValueError> {
    Reader::new(value, Kind::LENGTH).whole(|reader| {
        loop {
            if non_negative && reader.cursor.peek() == Some('-') {
                return Err(ValueError::OutOfRange {
                    offset: reader.cursor.pos(),
                    what: "a dash length must not be negative",
                });
            }
            reader.component(LENGTHS)?;
            if !reader.separator()? {
                return Ok(());
            }
        }
    })
}

/// The type of a value or an expression (CSS Values 4 §10.9): the power of
/// each kind of unit in it, in the order of the constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kind([i8; 6]);

/// What may stand for a length in SVG. A percentage counts as one here.
const LENGTHS: &[Kind] = &[Kind::NUMBER, Kind::LENGTH];
/// A plain number and nothing else.
const NUMBERS: &[Kind] = &[Kind::NUMBER];
/// An opacity, or a channel of a color.
const CHANNELS: &[Kind] = &[Kind::NUMBER, Kind::PERCENTAGE];
/// The hue of a color.
const HUES: &[Kind] = &[Kind::NUMBER, Kind::ANGLE];

impl Kind {
    const NUMBER: Self = Self([0; 6]);
    const LENGTH: Self = Self([1, 0, 0, 0, 0, 0]);
    const PERCENTAGE: Self = Self([0, 1, 0, 0, 0, 0]);
    const ANGLE: Self = Self([0, 0, 1, 0, 0, 0]);
    const TIME: Self = Self([0, 0, 0, 1, 0, 0]);
    const FREQUENCY: Self = Self([0, 0, 0, 0, 1, 0]);
    const RESOLUTION: Self = Self([0, 0, 0, 0, 0, 1]);

    /// The kind of a unit (CSS Values 4 §6 and §7, and the container query
    /// lengths of CSS Conditional 5).
    fn of_unit(unit: &str) -> Option<Self> {
        Some(match unit.to_ascii_lowercase().as_str() {
            "px" | "cm" | "mm" | "q" | "in" | "pt" | "pc" | "em" | "rem" | "ex" | "rex" | "cap"
            | "rcap" | "ch" | "rch" | "ic" | "ric" | "lh" | "rlh" | "vw" | "svw" | "lvw"
            | "dvw" | "vh" | "svh" | "lvh" | "dvh" | "vi" | "svi" | "lvi" | "dvi" | "vb"
            | "svb" | "lvb" | "dvb" | "vmin" | "svmin" | "lvmin" | "dvmin" | "vmax" | "svmax"
            | "lvmax" | "dvmax" | "cqw" | "cqh" | "cqi" | "cqb" | "cqmin" | "cqmax" => Self::LENGTH,
            "deg" | "grad" | "rad" | "turn" => Self::ANGLE,
            "s" | "ms" => Self::TIME,
            "hz" | "khz" => Self::FREQUENCY,
            "dpi" | "dpcm" | "dppx" | "x" => Self::RESOLUTION,
            _ => return None,
        })
    }

    fn times(self, other: Self) -> Self {
        Self(std::array::from_fn(|unit| {
            self.0[unit].saturating_add(other.0[unit])
        }))
    }

    fn per(self, other: Self) -> Self {
        Self(std::array::from_fn(|unit| {
            self.0[unit].saturating_sub(other.0[unit])
        }))
    }
}

fn is_one_of(name: &str, names: &[&str]) -> bool {
    names.iter().any(|known| known.eq_ignore_ascii_case(name))
}

fn unknown(offset: usize, keyword: &str) -> ValueError {
    ValueError::UnknownKeyword {
        offset,
        keyword: keyword.into(),
    }
}

const fn wrong_type(offset: usize) -> ValueError {
    ValueError::OutOfRange {
        offset,
        what: "a value of this type cannot stand here",
    }
}

/// Reads CSS tokens with the [`Cursor`] of the typed parsers.
struct Reader<'a> {
    cursor: Cursor<'a>,
    /// The math functions and parentheses around the cursor.
    depth: usize,
    /// What a percentage counts as where the value stands.
    percentage: Kind,
}

impl<'a> Reader<'a> {
    fn new(value: &'a str, percentage: Kind) -> Self {
        Self {
            cursor: Cursor::new(value),
            depth: 0,
            percentage,
        }
    }

    /// Reads a value with `read`, and white space around it.
    fn whole(
        mut self,
        read: impl FnOnce(&mut Self) -> Result<(), ValueError>,
    ) -> Result<(), ValueError> {
        self.space();
        if self.cursor.is_at_end() {
            return Err(ValueError::Empty);
        }
        read(&mut self)?;
        self.space();
        self.cursor.done()
    }

    /// Skips white space and comments. True if there was white space.
    fn space(&mut self) -> bool {
        let mut any = false;
        loop {
            let before = self.cursor.pos();
            self.cursor.skip_wsp();
            any |= self.cursor.pos() != before;
            let rest = self.cursor.rest();
            let Some(end) = rest
                .strip_prefix("/*")
                .and_then(|comment| comment.find("*/"))
            else {
                return any;
            };
            self.cursor.eat_str(&rest[..end + 4]);
        }
    }

    /// Reads what separates two values of a list: white space, a comma, or
    /// both, and nothing after a `)`. False at the end of the input.
    fn separator(&mut self) -> Result<bool, ValueError> {
        let end = self.cursor.pos();
        let mut separated = self.cursor.input()[..end].ends_with(')');
        separated |= self.space();
        if self.cursor.is_at_end() {
            return Ok(false);
        }
        if self.cursor.eat(',') {
            self.space();
            separated = true;
        }
        if separated {
            Ok(true)
        } else {
            Err(ValueError::TrailingData { offset: end })
        }
    }

    /// The error for a character that cannot stand here.
    fn unexpected(&self) -> ValueError {
        let offset = self.cursor.pos();
        self.cursor
            .peek()
            .map_or(ValueError::UnexpectedEnd { offset }, |found| {
                ValueError::UnexpectedChar { offset, found }
            })
    }

    /// Reads an identifier, empty if there is none.
    fn name(&mut self) -> &'a str {
        let rest = self.cursor.rest();
        let letters = rest.strip_prefix('-').unwrap_or(rest);
        if !letters.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii())
            && !rest.starts_with("--")
        {
            return "";
        }
        let end = rest
            .find(|c: char| c.is_ascii() && !(c.is_ascii_alphanumeric() || "-_".contains(c)))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        self.cursor.eat_str(name);
        name
    }

    /// Reads `keyword` if it stands here as a whole word.
    fn keyword(&mut self, keyword: &str) -> bool {
        let before = self.cursor.clone();
        if self.name().eq_ignore_ascii_case(keyword) && self.cursor.peek() != Some('(') {
            return true;
        }
        self.cursor = before;
        false
    }

    /// Reads the name of a function with the `(` after it.
    fn function_name(&mut self) -> Result<&'a str, ValueError> {
        let at = self.cursor.pos();
        let name = self.name();
        if name.is_empty() {
            Err(self.unexpected())
        } else if self.cursor.eat('(') {
            Ok(name)
        } else {
            Err(unknown(at, name))
        }
    }

    /// Reads a string up to and with its closing `quote`.
    fn string(&mut self, quote: char) -> Result<&'a str, ValueError> {
        let start = self.cursor.pos();
        loop {
            let end = self.cursor.pos();
            match self.cursor.bump() {
                Some(c) if c == quote => return Ok(&self.cursor.input()[start..end]),
                Some('\\') => {
                    self.cursor.bump();
                }
                Some(_) => {}
                None => return Err(ValueError::UnexpectedEnd { offset: end }),
            }
        }
    }

    // ---- numbers and math functions (CSS Values 4 §10) ----

    fn at_number(&self) -> bool {
        let rest = self.cursor.rest();
        let digits = rest.strip_prefix(['+', '-']).unwrap_or(rest);
        digits
            .strip_prefix('.')
            .unwrap_or(digits)
            .starts_with(|c: char| c.is_ascii_digit())
    }

    /// Reads a number with the unit or the `%` after it.
    fn quantity(&mut self) -> Result<Kind, ValueError> {
        self.cursor.number()?;
        if self.cursor.eat('%') {
            return Ok(self.percentage);
        }
        let at = self.cursor.pos();
        let unit = self.name();
        if unit.is_empty() {
            return Ok(Kind::NUMBER);
        }
        Kind::of_unit(unit).ok_or_else(|| unknown(at, unit))
    }

    /// Reads one value outside of an expression: a [`Self::quantity`] or a
    /// math function, of one of the `accepted` kinds.
    fn component(&mut self, accepted: &[Kind]) -> Result<Kind, ValueError> {
        let at = self.cursor.pos();
        let kind = if self.at_number() {
            self.quantity()?
        } else {
            let name = self.function_name()?;
            self.math(name, at)?
        };
        if accepted.contains(&kind) {
            Ok(kind)
        } else {
            Err(wrong_type(at))
        }
    }

    /// Reads the arguments of the math function `name`, whose `(` has been
    /// read, and returns the kind of its result.
    fn math(&mut self, name: &str, at: usize) -> Result<Kind, ValueError> {
        if self.depth == MAX_DEPTH {
            return Err(ValueError::OutOfRange {
                offset: at,
                what: "a math function must not be nested deeper than 64 levels",
            });
        }
        self.depth += 1;
        let kind = match name.to_ascii_lowercase().as_str() {
            "calc" | "abs" => self.arguments(1..=1, &[])?,
            "min" | "max" | "hypot" => self.arguments(1..=usize::MAX, &[])?,
            "clamp" => self.arguments(3..=3, &[0, 2])?,
            "mod" | "rem" => self.arguments(2..=2, &[])?,
            "round" => {
                self.space();
                let before = self.cursor.clone();
                if is_one_of(self.name(), &["nearest", "up", "down", "to-zero"]) {
                    self.space();
                    self.cursor.expect_char(',')?;
                } else {
                    self.cursor = before;
                }
                self.arguments(1..=2, &[])?
            }
            "sign" => {
                self.arguments(1..=1, &[])?;
                Kind::NUMBER
            }
            "sin" | "cos" | "tan" => {
                if !HUES.contains(&self.arguments(1..=1, &[])?) {
                    return Err(wrong_type(at));
                }
                Kind::NUMBER
            }
            "atan2" => {
                self.arguments(2..=2, &[])?;
                Kind::ANGLE
            }
            function => {
                let (count, result) = match function {
                    "asin" | "acos" | "atan" => (1..=1, Kind::ANGLE),
                    "sqrt" | "exp" => (1..=1, Kind::NUMBER),
                    "log" => (1..=2, Kind::NUMBER),
                    "pow" => (2..=2, Kind::NUMBER),
                    _ => return Err(unknown(at, name)),
                };
                if self.arguments(count, &[])? != Kind::NUMBER {
                    return Err(wrong_type(at));
                }
                result
            }
        };
        self.depth -= 1;
        Ok(kind)
    }

    /// Reads `count` expressions of one kind with commas between them, and
    /// the `)` after them. `none` may stand instead of those at `optional`.
    fn arguments(
        &mut self,
        count: RangeInclusive<usize>,
        optional: &[usize],
    ) -> Result<Kind, ValueError> {
        let mut kind = None;
        let mut seen = 0;
        loop {
            self.space();
            let at = self.cursor.pos();
            if !(optional.contains(&seen) && self.keyword("none")) {
                let found = self.sum()?;
                if *kind.get_or_insert(found) != found {
                    return Err(ValueError::OutOfRange {
                        offset: at,
                        what: "the arguments of a math function must have one type",
                    });
                }
            }
            seen += 1;
            self.space();
            let after = self.unexpected();
            if seen < *count.end() && self.cursor.eat(',') {
                continue;
            }
            self.cursor.expect_char(')')?;
            return match kind {
                Some(kind) if count.contains(&seen) => Ok(kind),
                _ => Err(after),
            };
        }
    }

    /// `<calc-product> [ ['+' | '-'] <calc-product> ]*`, with white space on
    /// both sides of the sign.
    fn sum(&mut self) -> Result<Kind, ValueError> {
        let kind = self.product()?;
        loop {
            let spaced = self.space();
            if !matches!(self.cursor.peek(), Some('+' | '-')) {
                return Ok(kind);
            }
            let at = self.cursor.pos();
            let sign = self.unexpected();
            self.cursor.bump();
            if !spaced || !self.space() {
                return Err(sign);
            }
            if self.product()? != kind {
                return Err(ValueError::OutOfRange {
                    offset: at,
                    what: "both sides of a + or - must have one type",
                });
            }
        }
    }

    /// `<calc-value> [ ['*' | '/'] <calc-value> ]*`.
    fn product(&mut self) -> Result<Kind, ValueError> {
        let mut kind = self.operand()?;
        loop {
            let before = self.cursor.clone();
            self.space();
            let combine = if self.cursor.eat('*') {
                Kind::times
            } else if self.cursor.eat('/') {
                Kind::per
            } else {
                // The white space belongs to the sum around this product.
                self.cursor = before;
                return Ok(kind);
            };
            self.space();
            kind = combine(kind, self.operand()?);
        }
    }

    /// `<calc-value>`: a number, a function, a constant, or a sum in
    /// parentheses.
    fn operand(&mut self) -> Result<Kind, ValueError> {
        let at = self.cursor.pos();
        if self.at_number() {
            return self.quantity();
        }
        if self.cursor.eat('(') {
            return self.math("calc", at);
        }
        let name = self.name();
        if name.is_empty() {
            Err(self.unexpected())
        } else if self.cursor.eat('(') {
            self.math(name, at)
        } else if is_one_of(name, &["e", "pi", "infinity", "-infinity", "NaN"]) {
            Ok(Kind::NUMBER)
        } else {
            Err(unknown(at, name))
        }
    }

    // ---- colors and paints ----

    fn paint(&mut self) -> Result<(), ValueError> {
        if iri::looks_like_url(&self.cursor) {
            iri::parse_from_cursor(&mut self.cursor)?;
            self.space();
            if self.cursor.is_at_end() {
                return Ok(());
            }
        } else if self.keyword("context-fill") || self.keyword("context-stroke") {
            return Ok(());
        }
        if self.keyword("none") {
            return Ok(());
        }
        self.color()
    }

    fn color(&mut self) -> Result<(), ValueError> {
        let at = self.cursor.pos();
        if self.cursor.eat('#') {
            let rest = self.cursor.rest();
            let digits = rest
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(rest.len());
            if !matches!(digits, 3 | 4 | 6 | 8) {
                return Err(ValueError::OutOfRange {
                    offset: at,
                    what: "a hex color has 3, 4, 6 or 8 digits",
                });
            }
            self.cursor.eat_str(&rest[..digits]);
        } else {
            let name = self.name();
            if name.is_empty() {
                return Err(self.unexpected());
            }
            if self.cursor.eat('(') {
                self.color_function(name, at)?;
            } else if Color::named(name).is_none()
                && !is_one_of(name, &["transparent", "currentColor"])
                && !is_one_of(name, SYSTEM_COLORS)
            {
                return Err(unknown(at, name));
            }
        }
        self.icc_color()
    }

    /// Reads the `icc-color(name, number, ...)` that SVG 1.1 (§4.2) lets
    /// follow a color, if there is one.
    fn icc_color(&mut self) -> Result<(), ValueError> {
        let before = self.cursor.clone();
        self.space();
        if !self.name().eq_ignore_ascii_case("icc-color") || !self.cursor.eat('(') {
            self.cursor = before;
            return Ok(());
        }
        self.space();
        if self.name().is_empty() {
            return Err(self.unexpected());
        }
        while self.cursor.skip_comma_wsp() && self.cursor.peek() != Some(')') {
            self.cursor.number()?;
        }
        self.cursor.expect_char(')')
    }

    /// Reads the arguments of a color function (CSS Color 4 §4.1) and the
    /// `)` after them.
    ///
    /// The functions of CSS Color 5, and in the others its `from` and its
    /// color spaces with a profile (`color(--cmyk ...)`), are taken as they
    /// are if their brackets are closed.
    fn color_function(&mut self, name: &str, at: usize) -> Result<(), ValueError> {
        let (hue, may_have_commas) = match name.to_ascii_lowercase().as_str() {
            "rgb" | "rgba" => (None, true),
            "hsl" | "hsla" => (Some(0), true),
            "hwb" => (Some(0), false),
            "lab" | "oklab" => (None, false),
            "lch" | "oklch" => (Some(2), false),
            "color" => (None, false),
            "color-mix" | "contrast-color" | "device-cmyk" | "light-dark" => {
                return self.anything(vec![')']).map(|_| ());
            }
            _ => return Err(unknown(at, name)),
        };
        self.space();
        if self.keyword("from") {
            return self.anything(vec![')']).map(|_| ());
        }
        if name.eq_ignore_ascii_case("color") {
            let at = self.cursor.pos();
            let space = self.name();
            if space.is_empty() {
                return Err(self.unexpected());
            }
            if space.starts_with("--") {
                return self.anything(vec![')']).map(|_| ());
            }
            if !is_one_of(space, COLOR_SPACES) {
                return Err(unknown(at, space));
            }
        }
        let mut commas = false;
        let mut first = None;
        for channel in 0..3 {
            self.space();
            if commas {
                self.cursor.expect_char(',')?;
                self.space();
            }
            let at = self.cursor.pos();
            let is_hue = hue == Some(channel);
            let kind = if self.keyword("none") {
                None
            } else {
                Some(self.component(if is_hue { HUES } else { CHANNELS })?)
            };
            if channel == 0 {
                first = kind;
                self.space();
                commas = may_have_commas && self.cursor.peek() == Some(',');
            }
            // The syntax with commas is the older one: no `none`, the three
            // channels of rgb() alike, and percentages beside a hue.
            let is_old = match (kind, hue) {
                (None, _) => false,
                (Some(_), Some(_)) if is_hue => true,
                (Some(kind), Some(_)) => kind == Kind::PERCENTAGE,
                (kind, None) => kind == first,
            };
            if commas && !is_old {
                return Err(wrong_type(at));
            }
        }
        self.space();
        if self.cursor.eat(if commas { ',' } else { '/' }) {
            self.space();
            if commas || !self.keyword("none") {
                self.component(CHANNELS)?;
            }
            self.space();
        }
        self.cursor.expect_char(')')
    }

    // ---- values that cannot be judged ----

    /// Reads anything up to the last of the brackets that `open` expects to
    /// be closed, or to the end of the input if it is empty. True if there
    /// is a `var()` or an `env()` in it.
    fn anything(&mut self, mut open: Vec<char>) -> Result<bool, ValueError> {
        let inside = !open.is_empty();
        let mut substituted = false;
        loop {
            self.space();
            let at = self.cursor.pos();
            if iri::looks_like_url(&self.cursor) {
                iri::parse_from_cursor(&mut self.cursor)?;
                continue;
            }
            let name = self.name();
            if !name.is_empty() {
                if self.cursor.eat('(') {
                    open.push(')');
                    let is_var = name.eq_ignore_ascii_case("var");
                    if is_var || name.eq_ignore_ascii_case("env") {
                        self.substitution_name(is_var)?;
                        substituted = true;
                    }
                }
                continue;
            }
            let found = self.unexpected();
            let Some(c) = self.cursor.bump() else {
                return if open.is_empty() {
                    Ok(substituted)
                } else {
                    Err(found)
                };
            };
            match c {
                '"' | '\'' => {
                    self.string(c)?;
                }
                '\\' => {
                    self.cursor.bump();
                }
                '(' => open.push(')'),
                '[' => open.push(']'),
                '{' => open.push('}'),
                ')' | ']' | '}' => {
                    if open.pop() != Some(c) {
                        return Err(found);
                    }
                    if inside && open.is_empty() {
                        return Ok(substituted);
                    }
                }
                ';' | '!' if open.is_empty() => return Err(found),
                '/' if self.cursor.peek() == Some('*') => {
                    return Err(ValueError::OutOfRange {
                        offset: at,
                        what: "the comment is not closed",
                    });
                }
                _ => {}
            }
        }
    }

    /// Reads the first argument of `var()`, a name that starts with two
    /// hyphens and goes on after them (CSS Variables 1 §2), or of `env()`,
    /// any name.
    fn substitution_name(&mut self, is_var: bool) -> Result<(), ValueError> {
        self.space();
        let at = self.cursor.pos();
        let name = self.name();
        if name.is_empty() {
            return Err(self.unexpected());
        }
        if !is_var {
            return Ok(());
        }
        if name.len() < 3 || !name.starts_with("--") {
            return Err(unknown(at, name));
        }
        self.space();
        if matches!(self.cursor.peek(), Some(',' | ')')) {
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Check = fn(&str) -> Result<(), ValueError>;

    #[track_caller]
    fn assert_valid(check: Check, values: &[&str]) {
        for value in values {
            assert_eq!(check(value), Ok(()), "{value:?}");
        }
    }

    #[track_caller]
    fn assert_invalid(check: Check, values: &[&str]) {
        for value in values {
            assert!(check(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn a_math_function_may_stand_for_a_length() {
        assert_valid(
            length,
            &[
                "calc(100% - 20px)",
                "calc( 1em + 2 * ( 3px - 10% ) / 4 )",
                "CALC(1PX + 2Q)",
                "calc(2*3)",
                "calc(-1 * 2px)",
                "calc(1px + -2px)",
                "calc(10px * 10px / 1px)",
                "calc(100% / (3 - 1))",
                "calc(1px * pi)",
                "calc(infinity * 1px)",
                "min(100%, 20em)",
                "max(1px, 2vw, 3%)",
                "clamp(1rem, 2.5vw, 2rem)",
                "clamp(none, 5px, 10px)",
                "calc(min(1px, 2px) + max(1%, 2%))",
                "round(up, 13px, 5px)",
                "round(2.5)",
                "mod(18px, 5px)",
                "calc(sin(45deg) * 10px)",
                "calc(sqrt(pow(3, 2) + pow(4, 2)) * 1px)",
                "hypot(3px, 4px)",
                "abs(-5px)",
                "calc(sign(-5px) * 1em)",
                " calc(1px + 1px) ",
                "calc(1px /* one */ + 1px)",
                "10svw",
                "2lh",
                "50cqi",
            ],
        );
    }

    #[test]
    fn a_wrong_expression_is_an_error() {
        assert_invalid(
            length,
            &[
                "calc(100% -",
                "calc(100% - )",
                "calc(10px 5px)",
                "calc()",
                "calc",
                "calc(1px",
                "calc(1px))",
                "calc(1px+2px)",
                "calc(1px +2px)",
                "calc(1px+ 2px)",
                "calc(1px + + 2px)",
                "calc(* 2px)",
                "calc(1px * )",
                "calc(1px + 2)",
                "calc(1px + 1deg)",
                "calc(1px * 2px)",
                "calc(1 / 2px)",
                "calc(1px, 2px)",
                "calc(1foo)",
                "calc(foo)",
                "calc(- 1px)",
                "calc(-(1px))",
                "calc (1px)",
                "min()",
                "min(1px,)",
                "min(1px 2px)",
                "min(1px, 2deg)",
                "clamp(1px, 2px)",
                "clamp(1px, none, 2px)",
                "clamp(1px, 2px, 3px, 4px)",
                "round(sideways, 1px, 2px)",
                "sin(45deg) px",
                "sin(1px)",
                "pow(2px, 2)",
                "foo(1px)",
                "45deg",
                "10furlong",
                "1px 2px",
                "pi",
                "",
                "calc(1px /* 2px)",
            ],
        );
    }

    #[test]
    fn the_error_points_at_the_mistake() {
        assert_eq!(
            length("calc(100% -"),
            Err(ValueError::UnexpectedChar {
                offset: 10,
                found: '-',
            })
        );
        assert_eq!(
            length("calc(100% - "),
            Err(ValueError::UnexpectedEnd { offset: 12 })
        );
        assert_eq!(
            length("calc(10px 5px)"),
            Err(ValueError::UnexpectedChar {
                offset: 10,
                found: '5',
            })
        );
    }

    #[test]
    fn nesting_has_a_limit() {
        let nested = |levels: usize| format!("{}1px{}", "calc(".repeat(levels), ")".repeat(levels));
        assert_eq!(length(&nested(MAX_DEPTH)), Ok(()));
        assert!(length(&nested(MAX_DEPTH + 1)).is_err());
        assert!(length(&"calc(".repeat(1_000_000)).is_err());
        assert!(length(&"(".repeat(1_000_000)).is_err());
    }

    #[test]
    fn a_list_is_split_outside_of_functions_only() {
        assert_valid(
            length_list,
            &[
                "calc(1px + 2px) 10 5%",
                "10, max(1px, 2px), -3em",
                "min(1px, 2px)max(3px, 4px)",
            ],
        );
        assert_invalid(
            length_list,
            &[
                "calc(1px + 2px),",
                "calc(1px),,2",
                "calc(1px) 2foo",
                "1-2",
                "calc(1px) - 2px",
            ],
        );
        assert_valid(dash_array, &["calc(1px + 2px) 3", "calc(0px - 1px)"]);
        assert_invalid(dash_array, &["calc(1px) -3", "-1"]);
    }

    #[test]
    fn a_number_takes_expressions_without_a_unit() {
        assert_valid(number, &["calc(1 + 2)", "calc(10px / 2px)"]);
        assert_invalid(number, &["calc(1px)", "calc(50%)", "calc(1 +"]);
        assert_valid(number_or_percentage, &["calc(1 / 3)", "calc(50% + 10%)"]);
        assert_invalid(number_or_percentage, &["calc(50% + 0.1)", "calc(1px)"]);
        assert_valid(number_optional_number, &["calc(1 + 2) 3", "calc(1), 2"]);
        assert_invalid(
            number_optional_number,
            &["calc(1) 2 3", "calc(1),", "calc(1px)"],
        );
    }

    #[test]
    fn there_are_28_system_colors_in_css_2_and_19_in_css_color_4() {
        assert_eq!(SYSTEM_COLORS.len(), 42, "5 names are in both");
        for name in SYSTEM_COLORS {
            assert_eq!(color(name), Ok(()));
            assert_eq!(color(&name.to_ascii_lowercase()), Ok(()));
            assert_eq!(paint(name), Ok(()));
            assert!(Color::named(name).is_none(), "{name}");
        }
        assert_invalid(color, &["ButtonFac", "Window Text", "none", "window()"]);
    }

    #[test]
    fn the_functions_of_css_color_4_are_colors() {
        assert_valid(
            color,
            &[
                "rgb(255 0 0)",
                "rgb(100% 50 none / 50%)",
                "rgba(1, 2, 3, calc(1 / 2))",
                "hsl(120deg 100% 50%)",
                "hsl(0.5turn, 100%, 50%, 0.5)",
                "hwb(150 20% 10%)",
                "lab(50% 40 59.5)",
                "lch(52.2% 72.2 50 / 0.5)",
                "oklab(59% 0.1 0.1)",
                "oklch(60% 0.15 50deg)",
                "color(display-p3 1 0.5 0)",
                "color(xyz-d50 0.2 none 30% / none)",
                "color(--cmyk 0 81% 81% 30%)",
                "color-mix(in lab, red 40%, ButtonFace)",
                "light-dark(white, black)",
                "rgb(from red r g calc(b * 2))",
                "red /* not blue */",
                "transparent",
                "currentcolor",
            ],
        );
        assert_invalid(
            color,
            &[
                "rgb(255 0)",
                "rgb(255 0 0 0)",
                "rgb(255, 10%, 0)",
                "rgb(none, 0, 0)",
                "rgb(255, 0 0)",
                "rgb(255 0 0",
                "rgb(1px 0 0)",
                "hsl(120, 100, 50)",
                "hwb(150, 20%, 10%)",
                "lab(50% 40)",
                "lch(50% 40 59%)",
                "color(1 0.5 0)",
                "color(cmyk 1 0.5 0)",
                "color(--cmyk 0 81% 81% 30%",
                "color-mix(in lab, red",
                "colour(srgb 1 1 1)",
                "#ff",
                "#12345",
            ],
        );
    }

    #[test]
    fn a_color_may_have_the_icc_color_of_svg_1_1() {
        assert_valid(
            color,
            &[
                "#CD853F icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)",
                "red icc-color(p 1 2 3)",
            ],
        );
        assert_invalid(
            color,
            &[
                "icc-color(p, 1)",
                "red icc-color()",
                "red icc-color(p, 1",
                "red blue",
            ],
        );
    }

    #[test]
    fn a_paint_is_a_color_or_a_server_with_a_fallback() {
        assert_valid(
            paint,
            &[
                "Canvas",
                "url(#a) ButtonText",
                "url(#a) lab(50% 40 59.5)",
                "url('#a') none",
                "url(#a)",
                "context-stroke",
                "none",
            ],
        );
        assert_invalid(
            paint,
            &[
                "url(#a) url(#b)",
                "url(#a",
                "none red",
                "url(#a) foo",
                "none Menu",
            ],
        );
        let server = |value| paint_server(value).map(FuncIri::into_reference);
        assert_eq!(server("url(#a) ButtonText").as_deref(), Some("#a"));
        assert_eq!(server("url(#a) var(--b)").as_deref(), Some("#a"));
        assert_eq!(server("url(#a) foo"), None);
        assert_eq!(server("ButtonText"), None);
    }

    #[test]
    fn a_value_with_a_variable_cannot_be_judged() {
        for value in [
            "var(--x)",
            "VAR( --x )",
            "var(--x,)",
            "var(--x, red)",
            "var(--x, var(--y, #fff))",
            "calc(var(--a) * 2",
            "calc(1px + var(--a))",
            "url(#a) var(--b)",
            "env(safe-area-inset-top, 20px)",
            "var(--größe)",
            "\"a;b\" var(--x)",
        ] {
            let closed = value.matches('(').count() == value.matches(')').count();
            assert_eq!(
                substitution(value).map(|result| result.is_ok()),
                Some(closed),
                "{value:?}"
            );
        }
        for value in [
            "var(red)",
            "var()",
            "var(--)",
            "var(-x)",
            "var(--x",
            "var(--x red)",
            "var(--x))",
            "var(--x) !important",
            "var(--x); fill: red",
            "var(--x, (])",
            "var(--x) 'a",
            "var(--x) /* a",
            "env()",
        ] {
            assert!(
                matches!(substitution(value), Some(Err(_))),
                "{value:?}: {:?}",
                substitution(value)
            );
        }
        for value in ["red", "calc(1px)", "'var(--x)'", "bar(--x)", "--x"] {
            assert_eq!(substitution(value), None, "{value:?}");
        }
    }

    #[test]
    fn the_transform_property_has_the_functions_of_css() {
        assert_valid(
            transform,
            &[
                "none",
                "translateX(10px) rotate(0.5turn)",
                "translate(50%, calc(1em + 2px))scale(2)",
                "rotate3d(1, 1, 1, 45deg)",
                "skew(10deg, 5deg)",
            ],
        );
        assert_invalid(
            transform,
            &[
                "translateW(10px)",
                "rotate()",
                "rotate(45deg",
                "translate(10px 20px)",
                "rotate(45foo)",
                "none none",
                "translate",
            ],
        );
    }

    #[test]
    fn the_d_property_is_a_function_with_path_data() {
        assert_valid(path, &["none", "path(\"M 0 0 L 1 1\")", "path( 'M0 0h1' )"]);
        assert_invalid(
            path,
            &[
                "path(M 0 0)",
                "path(\"M 0 0 X\")",
                "path(\"M 0 0\"",
                "circle(1px)",
                "foo",
            ],
        );
    }
}
