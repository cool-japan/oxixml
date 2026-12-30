//! Shorthand expansion, [XSL 1.1 §5.2] and [§7.31].
//!
//! A shorthand never takes part in inheritance itself; it is rewritten into the
//! individual properties it stands for, which then go through ordinary
//! refinement. XSL fixes a *precedence order* for the interrelated shorthands
//! because XML attributes are unordered:
//!
//! 1. the least precise shorthands (`border`, `margin`, `font`, …);
//! 2. `border-style`, `border-color`, `border-width` (and `border-spacing`,
//!    `background-position`);
//! 3. `border-top`, `border-bottom`, `border-left`, `border-right`;
//! 4. the individual properties, which always win.
//!
//! [XSL 1.1 §5.2]: https://www.w3.org/TR/xsl11/#shortexpan
//! [§7.31]: https://www.w3.org/TR/xsl11/#d0e33965

use std::borrow::Cow;

use crate::error::{FoError, Result};
use crate::property::datatype::Color;
use crate::property::id::PropertyId;
use crate::property::key::PropertyKey;
use crate::property::lexer::is_core_function;
use crate::property::parse::{
    Separator, border_width_keyword, is_property_value_function, parse_uri_specification,
    split_top_level, whole_call,
};
use crate::property::resolve::RefineOptions;
use crate::property::scope::StyleScope;
use crate::property::spec::forms;
use crate::property::value::Value;

/// The precedence class of a shorthand: lower expands first, so later, more
/// precise specifications overwrite earlier ones.
///
/// Individual (non-shorthand) properties are class `3` and are applied last.
#[must_use]
pub(crate) fn precedence(id: PropertyId) -> u8 {
    match id {
        PropertyId::BorderStyle
        | PropertyId::BorderColor
        | PropertyId::BorderWidth
        | PropertyId::BorderSpacing
        | PropertyId::BackgroundPosition => 1,
        PropertyId::BorderTop
        | PropertyId::BorderBottom
        | PropertyId::BorderLeft
        | PropertyId::BorderRight => 2,
        other if other.is_shorthand() => 0,
        _ => 3,
    }
}

/// Every property a shorthand can set, used for `shorthand="inherit"` and for
/// deciding whether a shorthand applies to a formatting object.
#[must_use]
pub fn expansion_targets(id: PropertyId) -> &'static [PropertyId] {
    use PropertyId as P;
    match id {
        P::Background => &[
            P::BackgroundColor,
            P::BackgroundImage,
            P::BackgroundRepeat,
            P::BackgroundAttachment,
            P::BackgroundPositionHorizontal,
            P::BackgroundPositionVertical,
        ],
        P::BackgroundPosition => &[
            P::BackgroundPositionHorizontal,
            P::BackgroundPositionVertical,
        ],
        P::Border => &[
            P::BorderTopWidth,
            P::BorderTopStyle,
            P::BorderTopColor,
            P::BorderBottomWidth,
            P::BorderBottomStyle,
            P::BorderBottomColor,
            P::BorderLeftWidth,
            P::BorderLeftStyle,
            P::BorderLeftColor,
            P::BorderRightWidth,
            P::BorderRightStyle,
            P::BorderRightColor,
        ],
        P::BorderTop => &[P::BorderTopWidth, P::BorderTopStyle, P::BorderTopColor],
        P::BorderBottom => &[
            P::BorderBottomWidth,
            P::BorderBottomStyle,
            P::BorderBottomColor,
        ],
        P::BorderLeft => &[P::BorderLeftWidth, P::BorderLeftStyle, P::BorderLeftColor],
        P::BorderRight => &[
            P::BorderRightWidth,
            P::BorderRightStyle,
            P::BorderRightColor,
        ],
        P::BorderColor => &[
            P::BorderTopColor,
            P::BorderRightColor,
            P::BorderBottomColor,
            P::BorderLeftColor,
        ],
        P::BorderStyle => &[
            P::BorderTopStyle,
            P::BorderRightStyle,
            P::BorderBottomStyle,
            P::BorderLeftStyle,
        ],
        P::BorderWidth => &[
            P::BorderTopWidth,
            P::BorderRightWidth,
            P::BorderBottomWidth,
            P::BorderLeftWidth,
        ],
        P::BorderSpacing => &[P::BorderSeparation],
        P::Cue => &[P::CueBefore, P::CueAfter],
        P::Font => &[
            P::FontStyle,
            P::FontVariant,
            P::FontWeight,
            P::FontSize,
            P::LineHeight,
            P::FontFamily,
            P::FontStretch,
            P::FontSizeAdjust,
        ],
        P::Margin => &[P::MarginTop, P::MarginRight, P::MarginBottom, P::MarginLeft],
        P::Padding => &[
            P::PaddingTop,
            P::PaddingRight,
            P::PaddingBottom,
            P::PaddingLeft,
        ],
        P::PageBreakAfter => &[P::BreakAfter, P::KeepWithNext],
        P::PageBreakBefore => &[P::BreakBefore, P::KeepWithPrevious],
        P::PageBreakInside => &[P::KeepTogether],
        P::Pause => &[P::PauseBefore, P::PauseAfter],
        P::Position => &[P::RelativePosition, P::AbsolutePosition],
        P::Size => &[P::PageHeight, P::PageWidth],
        P::VerticalAlign => &[
            P::AlignmentBaseline,
            P::AlignmentAdjust,
            P::BaselineShift,
            P::DominantBaseline,
        ],
        P::WhiteSpace => &[
            P::LinefeedTreatment,
            P::WhiteSpaceCollapse,
            P::WhiteSpaceTreatment,
            P::WrapOption,
        ],
        P::XmlLang => &[P::Country, P::Language],
        _ => &[],
    }
}

/// What the parts of a shorthand may look like.
pub(crate) struct Notation<'a> {
    pub(crate) scope: &'a dyn StyleScope,
    pub(crate) options: &'a RefineOptions,
}

/// The specifications that a shorthand stands for. Most are parts of its text.
type Expansion<'a> = Vec<(PropertyKey, Cow<'a, str>)>;

fn assign<'a>(target: PropertyId, value: impl Into<Cow<'a, str>>) -> (PropertyKey, Cow<'a, str>) {
    (PropertyKey::whole(target), value.into())
}

fn component<'a>(
    target: PropertyId,
    name: &str,
    value: &'a str,
) -> Result<(PropertyKey, Cow<'a, str>)> {
    let key = PropertyKey::component(target, name).ok_or_else(|| FoError::UnknownComponent {
        property: target.name().to_owned(),
        component: name.to_owned(),
    })?;
    Ok((key, value.into()))
}

/// Splits a shorthand at its whitespace.
fn words(input: &str) -> Vec<&str> {
    split_top_level(input, Separator::Whitespace)
}

fn is_border_style(token: &str) -> bool {
    matches!(
        token,
        "none"
            | "hidden"
            | "dotted"
            | "dashed"
            | "solid"
            | "double"
            | "groove"
            | "ridge"
            | "inset"
            | "outset"
    )
}

/// Whether a part of a shorthand is a number, or an expression that can only be
/// one.
fn is_length_like(token: &str) -> bool {
    let unsigned = token.trim_start_matches(['+', '-']);
    unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '(')
        || unsigned.split_once('(').is_some_and(|(name, _)| {
            matches!(
                name.trim_end(),
                "abs" | "min" | "max" | "floor" | "ceiling" | "round" | "calc"
            )
        })
}

/// What a part of a shorthand is that takes its value from a property by a
/// function of §5.10.4, `from-parent(border-top-color)`: that property, or a
/// numeric if something is calculated with it.
///
/// Without an argument the function names the property that is evaluated, and
/// the part of a shorthand does not say which one that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    From(PropertyId),
    Numeric,
}

impl Taken {
    fn parse(token: &str) -> Option<Self> {
        let unsigned = token.trim_start_matches(|c: char| c.is_whitespace() || "+-".contains(c));
        let (name, _) = unsigned.split_once('(')?;
        let name = name.trim_end();
        if matches!(name, "label-end" | "body-start") {
            return Some(Self::Numeric);
        }
        if !is_property_value_function(name) {
            return None;
        }
        let Some((_, argument)) = whole_call(token) else {
            return Some(Self::Numeric);
        };
        let argument = argument.trim().trim_matches(['"', '\'']);
        PropertyKey::parse(argument)
            .filter(|key| !key.id.is_shorthand())
            .map(|key| Self::From(key.id))
    }

    /// Whether a value of the form `form` is what this is good for.
    fn has(self, form: u32) -> bool {
        match self {
            Self::From(id) => id.spec().accepts(form),
            Self::Numeric => form == forms::LENGTH,
        }
    }

    /// The part of `background` that this is, unless it is a position.
    fn background(self) -> Option<PropertyId> {
        if self.has(forms::COLOR) {
            Some(PropertyId::BackgroundColor)
        } else if self.has(forms::URI) {
            Some(PropertyId::BackgroundImage)
        } else if self.has_keywords(&["repeat", "repeat-x"]) {
            Some(PropertyId::BackgroundRepeat)
        } else if self.has_keywords(&["scroll", "fixed"]) {
            Some(PropertyId::BackgroundAttachment)
        } else {
            None
        }
    }

    /// Whether the property has all of `keywords`.
    fn has_keywords(self, keywords: &[&str]) -> bool {
        match self {
            Self::From(id) => keywords.iter().all(|word| id.spec().accepts_keyword(word)),
            Self::Numeric => false,
        }
    }
}

impl Notation<'_> {
    fn is_color(&self, token: &str) -> bool {
        let extended = self.options.extensions.color_notations;
        if let Some((name, _)) = token.split_once('(') {
            return match name.trim_end() {
                "rgb" | "rgb-icc" | "cmyk" | "system-color" => true,
                "rgba" | "fop-rgb-icc" => extended,
                _ => false,
            };
        }
        token.starts_with('#')
            || Color::from_keyword(token).is_some()
            || extended && Color::from_keyword(&token.to_ascii_lowercase()).is_some()
    }

    /// What a function is good for that refinement does not know itself.
    fn foreign(&self, token: &str, property: PropertyId) -> Option<Foreign> {
        let (name, arguments) = whole_call(token)?;
        if name == "url" || is_core_function(name, self.options.extensions) {
            return None;
        }
        Some(match self.scope.function(name, arguments, property)? {
            Ok(Value::Color(_)) => Foreign::Color,
            Ok(Value::Length(_) | Value::LengthConditional(_)) => Foreign::Length,
            Ok(_) => Foreign::Other,
            // The message is the one the property gives.
            Err(_) => Foreign::Invalid,
        })
    }
}

/// The kind of value a function of the caller returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Foreign {
    Color,
    Length,
    Other,
    Invalid,
}

/// Distributes one to four values over the top, right, bottom and left edges,
/// as CSS2 (and hence XSL 1.1 §7.31.11) specifies.
fn box_sides(id: PropertyId, raw: &str) -> Result<[&str; 4]> {
    Ok(match words(raw).as_slice() {
        [all] => [all, all, all, all],
        [block, inline] => [block, inline, block, inline],
        [top, inline, bottom] => [top, inline, bottom, inline],
        [top, right, bottom, left] => [top, right, bottom, left],
        _ => {
            return Err(FoError::invalid_value(
                id.name(),
                raw,
                "expected one to four values",
            ));
        }
    })
}

/// The width, style and colour of `border` or one of its edges.
struct Edge<'a> {
    width: &'a str,
    style: &'a str,
    /// The initial value, that of `color`, has no notation.
    color: Option<&'a str>,
}

impl<'a> Edge<'a> {
    fn parse(id: PropertyId, raw: &'a str, notation: &Notation<'_>) -> Result<Self> {
        let mut width = None;
        let mut style = None;
        let mut color = None;
        for token in words(raw) {
            let foreign = || notation.foreign(token, PropertyId::BorderTopColor);
            let taken = Taken::parse(token);
            let slot = if is_border_style(token)
                || taken.is_some_and(|taken| taken.has_keywords(&["none", "solid"]))
            {
                &mut style
            } else if taken.is_some_and(|taken| taken.has(forms::COLOR)) {
                &mut color
            } else if border_width_keyword(token).is_some()
                || is_length_like(token)
                || taken.is_some_and(|taken| taken.has(forms::LENGTH))
            {
                &mut width
            } else if notation.is_color(token) {
                &mut color
            } else {
                match foreign() {
                    Some(Foreign::Color | Foreign::Invalid) => &mut color,
                    Some(Foreign::Length) => &mut width,
                    Some(Foreign::Other) | None => {
                        return Err(FoError::invalid_value(
                            id.name(),
                            raw,
                            format!("`{token}` is not a border width, style or colour"),
                        ));
                    }
                }
            };
            if slot.replace(token).is_some() {
                return Err(FoError::invalid_value(
                    id.name(),
                    raw,
                    format!("`{token}` is a second border width, style or colour"),
                ));
            }
        }
        Ok(Self {
            width: width.unwrap_or("medium"),
            style: style.unwrap_or("none"),
            color,
        })
    }

    /// Adds the specifications for the edge with these three properties.
    fn assign(&self, targets: &[PropertyId], out: &mut Expansion<'a>) {
        let values = [Some(self.width), Some(self.style), self.color];
        for (target, value) in targets.iter().zip(values) {
            out.extend(value.map(|value| assign(*target, value)));
        }
    }
}

/// The `background-position` keyword table of XSL 1.1 §7.31.2.
fn background_position<'a>(values: &[&'a str], raw: &str) -> Result<(&'a str, &'a str)> {
    let keyword_position = |token: &str| -> Option<(Option<&'static str>, Option<&'static str>)> {
        Some(match token {
            "left" => (Some("0%"), None),
            "right" => (Some("100%"), None),
            "top" => (None, Some("0%")),
            "bottom" => (None, Some("100%")),
            "center" => (None, None),
            _ => return None,
        })
    };
    match values {
        [token] => Ok(match keyword_position(token) {
            Some((horizontal, vertical)) => {
                (horizontal.unwrap_or("50%"), vertical.unwrap_or("50%"))
            }
            None => (token, "50%"),
        }),
        [first, second] => Ok(match (keyword_position(first), keyword_position(second)) {
            (Some(a), Some(b)) => (a.0.or(b.0).unwrap_or("50%"), a.1.or(b.1).unwrap_or("50%")),
            _ => (first, second),
        }),
        _ => Err(FoError::invalid_value(
            "background-position",
            raw,
            "expected one or two values",
        )),
    }
}

/// The function name when `raw` is nothing but a property value function of the
/// shorthand itself, such as `border="from-table-column()"`. §5.10.4 has it
/// expanded into the same function of each individual property.
fn own_value_function(id: PropertyId, raw: &str) -> Option<&str> {
    let (function, argument) = raw.strip_suffix(')')?.split_once('(')?;
    let function = function.trim_end();
    let argument = argument.trim();
    (is_property_value_function(function) && (argument.is_empty() || argument == id.name()))
        .then_some(function)
}

/// The place of the first `/` that is not in an expression.
fn split_slash(input: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let slash = input.find(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == '/' && depth == 0
    })?;
    Some((&input[..slash], &input[slash + 1..]))
}

fn expand_font(raw: &str) -> Result<Expansion<'_>> {
    use PropertyId as P;
    if matches!(
        raw,
        "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
    ) {
        // XSL 1.1 §7.31.13: system fonts are reached through `system-font()`.
        return Ok(expansion_targets(P::Font)
            .iter()
            .map(|target| assign(*target, format!("system-font({raw}, {})", target.name())))
            .collect());
    }

    let words = words(raw);
    let mut out = vec![
        assign(P::FontStyle, "normal"),
        assign(P::FontVariant, "normal"),
        assign(P::FontWeight, "normal"),
        assign(P::FontStretch, "normal"),
        assign(P::FontSizeAdjust, "none"),
        assign(P::LineHeight, "normal"),
    ];
    let mut rest = words.as_slice();
    while let [word, after @ ..] = rest {
        match *word {
            "italic" | "oblique" | "backslant" => out.push(assign(P::FontStyle, *word)),
            "small-caps" => out.push(assign(P::FontVariant, *word)),
            "bold" | "bolder" | "lighter" | "100" | "200" | "300" | "400" | "500" | "600"
            | "700" | "800" | "900" => out.push(assign(P::FontWeight, *word)),
            "normal" => {}
            _ => break,
        }
        rest = after;
    }
    let [size, family @ ..] = rest else {
        return Err(FoError::invalid_value(
            "font",
            raw,
            "the `font` shorthand requires a font size",
        ));
    };
    let mut family = family;
    // The slash may have white space around it.
    let (size, mut line_height) = match split_slash(size) {
        Some((size, line_height)) => (size, Some(line_height)),
        None => (*size, None),
    };
    if line_height.is_none()
        && let [next, after @ ..] = family
        && let Some(next) = next.strip_prefix('/')
    {
        line_height = Some(next);
        family = after;
    }
    if line_height == Some("")
        && let [next, after @ ..] = family
    {
        line_height = Some(next);
        family = after;
    }
    out.push(assign(P::FontSize, size));
    out.extend(line_height.map(|line_height| assign(P::LineHeight, line_height)));
    if family.is_empty() {
        return Err(FoError::invalid_value(
            "font",
            raw,
            "the `font` shorthand requires a font family",
        ));
    }
    out.push(assign(P::FontFamily, family.join(" ")));
    Ok(out)
}

fn expand_background<'a>(raw: &'a str, notation: &Notation<'_>) -> Result<Expansion<'a>> {
    use PropertyId as P;
    let mut out = vec![
        assign(P::BackgroundColor, "transparent"),
        assign(P::BackgroundImage, "none"),
        assign(P::BackgroundRepeat, "repeat"),
        assign(P::BackgroundAttachment, "scroll"),
        assign(P::BackgroundPositionHorizontal, "0%"),
        assign(P::BackgroundPositionVertical, "0%"),
    ];
    let mut position = Vec::new();
    for token in words(raw) {
        let target = match token {
            "none" => P::BackgroundImage,
            "repeat" | "repeat-x" | "repeat-y" | "no-repeat" => P::BackgroundRepeat,
            "scroll" | "fixed" => P::BackgroundAttachment,
            _ if parse_uri_specification(token).is_some() => P::BackgroundImage,
            _ if notation.is_color(token) => P::BackgroundColor,
            _ => match Taken::parse(token).and_then(Taken::background) {
                Some(taken) => taken,
                None => match notation.foreign(token, P::BackgroundImage) {
                    Some(Foreign::Color) => P::BackgroundColor,
                    Some(Foreign::Other | Foreign::Invalid) => P::BackgroundImage,
                    Some(Foreign::Length) | None => {
                        position.push(token);
                        continue;
                    }
                },
            },
        };
        out.push(assign(target, token));
    }
    if !position.is_empty() {
        let (horizontal, vertical) = background_position(&position, raw)?;
        out.push(assign(P::BackgroundPositionHorizontal, horizontal));
        out.push(assign(P::BackgroundPositionVertical, vertical));
    }
    Ok(out)
}

/// The language and the country that `xml:lang` sets, §7.31.24, and the script
/// in it. The syntax of a language tag is that of BCP 47.
fn language_tag(tag: &str) -> (&str, Option<&str>, Option<&str>) {
    let mut subtags = tag.split('-');
    let language = subtags.next().unwrap_or(tag);
    if language.len() == 1 {
        // `x-…` is private and `i-…` registered as a whole: neither has parts.
        return ("none", None, None);
    }
    let mut country = None;
    let mut script = None;
    for subtag in subtags {
        let is_alphabetic = subtag.bytes().all(|b| b.is_ascii_alphabetic());
        let is_numeric = subtag.bytes().all(|b| b.is_ascii_digit());
        match subtag.len() {
            // An extension or a private part begins.
            0 | 1 => break,
            4 if is_alphabetic && script.is_none() && country.is_none() => script = Some(subtag),
            2 if is_alphabetic && country.is_none() => country = Some(subtag),
            3 if is_numeric && country.is_none() => country = Some(subtag),
            // An extended language, such as `yue` in `zh-yue`, or a variant.
            _ => {}
        }
    }
    (language, country, script)
}

/// Two values, of which the second may be left out if it is the same.
fn one_or_two<'a>(id: PropertyId, raw: &'a str, expected: &str) -> Result<(&'a str, &'a str)> {
    match words(raw).as_slice() {
        [both] => Ok((both, both)),
        [first, second] => Ok((first, second)),
        _ => Err(FoError::invalid_value(id.name(), raw, expected)),
    }
}

/// Expands one shorthand specification into the individual properties it sets.
///
/// The returned pairs are in application order: later pairs overwrite earlier
/// ones.
pub(crate) fn expand<'a>(
    id: PropertyId,
    raw: &'a str,
    notation: &Notation<'_>,
) -> Result<Expansion<'a>> {
    use PropertyId as P;
    let trimmed = raw.trim();
    // XML itself has `xml:lang=""`: nothing is known about the language.
    if trimmed.is_empty() && id != P::XmlLang {
        return Err(FoError::expression(id.name(), "empty expression"));
    }
    if trimmed == "inherit" {
        return Ok(expansion_targets(id)
            .iter()
            .map(|target| assign(*target, "inherit"))
            .collect());
    }
    if let Some(function) = own_value_function(id, trimmed) {
        return Ok(expansion_targets(id)
            .iter()
            .map(|target| assign(*target, format!("{function}({})", target.name())))
            .collect());
    }

    match id {
        P::Background => expand_background(trimmed, notation),
        P::BackgroundPosition => {
            let (horizontal, vertical) = background_position(&words(trimmed), trimmed)?;
            Ok(vec![
                assign(P::BackgroundPositionHorizontal, horizontal),
                assign(P::BackgroundPositionVertical, vertical),
            ])
        }
        P::Border | P::BorderTop | P::BorderBottom | P::BorderLeft | P::BorderRight => {
            let edge = Edge::parse(id, trimmed, notation)?;
            let targets = expansion_targets(id);
            let mut out = Vec::with_capacity(targets.len());
            for targets in targets.chunks(3) {
                edge.assign(targets, &mut out);
            }
            Ok(out)
        }
        P::BorderColor | P::BorderStyle | P::BorderWidth | P::Margin | P::Padding => {
            let sides = box_sides(id, trimmed)?;
            Ok(expansion_targets(id)
                .iter()
                .zip(sides)
                .map(|(target, value)| assign(*target, value))
                .collect())
        }
        P::BorderSpacing => {
            let (inline, block) = one_or_two(id, trimmed, "expected one or two lengths")?;
            Ok(vec![
                component(P::BorderSeparation, "inline-progression-direction", inline)?,
                component(P::BorderSeparation, "block-progression-direction", block)?,
            ])
        }
        P::Cue | P::Pause => {
            let (before, after) = one_or_two(id, trimmed, "expected one or two values")?;
            let targets = expansion_targets(id);
            Ok(vec![assign(targets[0], before), assign(targets[1], after)])
        }
        P::Font => expand_font(trimmed),
        P::PageBreakAfter | P::PageBreakBefore => {
            let after = id == P::PageBreakAfter;
            let (break_value, keep) = match trimmed {
                "auto" => ("auto", "auto"),
                "always" => ("page", "auto"),
                "avoid" => ("auto", "always"),
                "left" => ("even-page", "auto"),
                "right" => ("odd-page", "auto"),
                other => {
                    return Err(FoError::invalid_value(
                        id.name(),
                        other,
                        "expected auto, always, avoid, left or right",
                    ));
                }
            };
            Ok(if after {
                vec![
                    assign(P::BreakAfter, break_value),
                    assign(P::KeepWithNext, keep),
                ]
            } else {
                vec![
                    assign(P::BreakBefore, break_value),
                    assign(P::KeepWithPrevious, keep),
                ]
            })
        }
        P::PageBreakInside => {
            let keep = match trimmed {
                "auto" => "auto",
                "avoid" => "always",
                other => {
                    return Err(FoError::invalid_value(
                        id.name(),
                        other,
                        "expected auto or avoid",
                    ));
                }
            };
            Ok(vec![assign(P::KeepTogether, keep)])
        }
        P::Position => {
            let (relative, absolute) = match trimmed {
                "static" => ("static", "auto"),
                "relative" => ("relative", "auto"),
                "absolute" => ("static", "absolute"),
                "fixed" => ("static", "fixed"),
                other => {
                    return Err(FoError::invalid_value(
                        id.name(),
                        other,
                        "expected static, relative, absolute or fixed",
                    ));
                }
            };
            Ok(vec![
                assign(P::RelativePosition, relative),
                assign(P::AbsolutePosition, absolute),
            ])
        }
        P::Size => {
            // §7.31.21: the longer sides of the target are horizontal for
            // `landscape`, and the shorter ones for `portrait`.
            let (width, height) = (notation.options.sheet_width, notation.options.sheet_height);
            let (longer, shorter) = (width.max(height), width.min(height));
            let (width, height) = match trimmed {
                "auto" => ("auto".into(), "auto".into()),
                "landscape" => (longer.to_string().into(), shorter.to_string().into()),
                "portrait" => (shorter.to_string().into(), longer.to_string().into()),
                _ => {
                    let (width, height) = one_or_two(id, trimmed, "expected one or two lengths")?;
                    (Cow::Borrowed(width), Cow::Borrowed(height))
                }
            };
            Ok(vec![
                assign(P::PageWidth, width),
                assign(P::PageHeight, height),
            ])
        }
        P::VerticalAlign => {
            let (baseline, adjust, shift) = match trimmed {
                "baseline" => ("baseline", "auto", "baseline"),
                "top" => ("before-edge", "auto", "baseline"),
                "text-top" => ("text-before-edge", "auto", "baseline"),
                "middle" => ("middle", "auto", "baseline"),
                "bottom" => ("after-edge", "auto", "baseline"),
                "text-bottom" => ("text-after-edge", "auto", "baseline"),
                "sub" => ("baseline", "auto", "sub"),
                "super" => ("baseline", "auto", "super"),
                other => ("baseline", other, "baseline"),
            };
            Ok(vec![
                assign(P::AlignmentBaseline, baseline),
                assign(P::AlignmentAdjust, adjust),
                assign(P::BaselineShift, shift),
                assign(P::DominantBaseline, "auto"),
            ])
        }
        P::WhiteSpace => {
            let (linefeed, collapse, treatment, wrap) = match trimmed {
                "normal" => (
                    "treat-as-space",
                    "true",
                    "ignore-if-surrounding-linefeed",
                    "wrap",
                ),
                "pre" => ("preserve", "false", "preserve", "no-wrap"),
                "nowrap" => (
                    "treat-as-space",
                    "true",
                    "ignore-if-surrounding-linefeed",
                    "no-wrap",
                ),
                other => {
                    return Err(FoError::invalid_value(
                        id.name(),
                        other,
                        "expected normal, pre or nowrap",
                    ));
                }
            };
            Ok(vec![
                assign(P::LinefeedTreatment, linefeed),
                assign(P::WhiteSpaceCollapse, collapse),
                assign(P::WhiteSpaceTreatment, treatment),
                assign(P::WrapOption, wrap),
            ])
        }
        P::XmlLang => {
            let (language, country, script) = language_tag(trimmed);
            let language = if language.is_empty() {
                "none"
            } else {
                language
            };
            let mut out = vec![
                assign(P::Language, language),
                // The country of an ancestor has nothing to do with this
                // language.
                assign(P::Country, country.unwrap_or("none")),
            ];
            if notation.options.extensions.script_from_xml_lang {
                out.push(assign(P::Script, script.unwrap_or("auto")));
            }
            Ok(out)
        }
        other => Err(FoError::invalid_value(
            other.name(),
            trimmed,
            "not a shorthand property",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Root;

    impl StyleScope for Root {
        fn parent(&self) -> Option<&crate::tree::ResolvedProperties> {
            None
        }
    }

    fn expand_with<'a>(
        id: PropertyId,
        value: &'a str,
        options: &RefineOptions,
    ) -> Result<Expansion<'a>> {
        let scope = &Root;
        expand(id, value, &Notation { scope, options })
    }

    fn expanded(name: &str, value: &str) -> Vec<(String, String)> {
        let id = PropertyId::parse(name).expect("a property");
        expand_with(id, value, &RefineOptions::default())
            .expect("expands")
            .into_iter()
            .map(|(key, value)| (key.to_string(), value.into_owned()))
            .collect()
    }

    fn lookup(pairs: &[(String, String)], name: &str) -> Option<String> {
        pairs
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    }

    #[test]
    fn margin_distributes_over_four_sides() {
        let pairs = expanded("margin", "1pt 2pt 3pt 4pt");
        assert_eq!(lookup(&pairs, "margin-top").as_deref(), Some("1pt"));
        assert_eq!(lookup(&pairs, "margin-right").as_deref(), Some("2pt"));
        assert_eq!(lookup(&pairs, "margin-bottom").as_deref(), Some("3pt"));
        assert_eq!(lookup(&pairs, "margin-left").as_deref(), Some("4pt"));

        let pairs = expanded("padding", "1pt 2pt");
        assert_eq!(lookup(&pairs, "padding-top").as_deref(), Some("1pt"));
        assert_eq!(lookup(&pairs, "padding-right").as_deref(), Some("2pt"));
        assert_eq!(lookup(&pairs, "padding-bottom").as_deref(), Some("1pt"));
        assert_eq!(lookup(&pairs, "padding-left").as_deref(), Some("2pt"));
    }

    #[test]
    fn border_sets_all_four_edges() {
        let pairs = expanded("border", "1pt solid red");
        for edge in ["top", "bottom", "left", "right"] {
            assert_eq!(
                lookup(&pairs, &format!("border-{edge}-width")).as_deref(),
                Some("1pt")
            );
            assert_eq!(
                lookup(&pairs, &format!("border-{edge}-style")).as_deref(),
                Some("solid")
            );
            assert_eq!(
                lookup(&pairs, &format!("border-{edge}-color")).as_deref(),
                Some("red")
            );
        }
    }

    #[test]
    fn font_shorthand_follows_the_css_grammar() {
        let pairs = expanded("font", "italic bold 12pt/14pt Times New Roman, serif");
        assert_eq!(lookup(&pairs, "font-style").as_deref(), Some("italic"));
        assert_eq!(lookup(&pairs, "font-weight").as_deref(), Some("bold"));
        assert_eq!(lookup(&pairs, "font-size").as_deref(), Some("12pt"));
        assert_eq!(lookup(&pairs, "line-height").as_deref(), Some("14pt"));
        assert_eq!(
            lookup(&pairs, "font-family").as_deref(),
            Some("Times New Roman, serif")
        );
        // Properties the shorthand always resets.
        assert_eq!(lookup(&pairs, "font-stretch").as_deref(), Some("normal"));
        assert_eq!(lookup(&pairs, "font-size-adjust").as_deref(), Some("none"));
    }

    #[test]
    fn css_compatibility_shorthands_map_to_xsl_properties() {
        let pairs = expanded("page-break-before", "always");
        assert_eq!(lookup(&pairs, "break-before").as_deref(), Some("page"));
        assert_eq!(
            lookup(&pairs, "keep-with-previous").as_deref(),
            Some("auto")
        );

        let pairs = expanded("page-break-inside", "avoid");
        assert_eq!(lookup(&pairs, "keep-together").as_deref(), Some("always"));

        let pairs = expanded("position", "absolute");
        assert_eq!(
            lookup(&pairs, "relative-position").as_deref(),
            Some("static")
        );
        assert_eq!(
            lookup(&pairs, "absolute-position").as_deref(),
            Some("absolute")
        );

        let pairs = expanded("white-space", "pre");
        assert_eq!(
            lookup(&pairs, "linefeed-treatment").as_deref(),
            Some("preserve")
        );
        assert_eq!(
            lookup(&pairs, "white-space-collapse").as_deref(),
            Some("false")
        );
        assert_eq!(lookup(&pairs, "wrap-option").as_deref(), Some("no-wrap"));

        let pairs = expanded("xml:lang", "en-GB");
        assert_eq!(lookup(&pairs, "language").as_deref(), Some("en"));
        assert_eq!(lookup(&pairs, "country").as_deref(), Some("GB"));
    }

    #[test]
    fn background_position_keyword_table() {
        for (raw, expected) in [
            ("top", ("50%", "0%")),
            ("bottom right", ("100%", "100%")),
            ("2cm", ("2cm", "50%")),
        ] {
            let position = background_position(&words(raw), raw).expect("maps");
            assert_eq!(position, expected, "{raw}");
        }
    }

    #[test]
    fn border_spacing_maps_to_border_separation_components() {
        let pairs = expanded("border-spacing", "2pt 4pt");
        assert_eq!(
            lookup(&pairs, "border-separation.inline-progression-direction").as_deref(),
            Some("2pt")
        );
        assert_eq!(
            lookup(&pairs, "border-separation.block-progression-direction").as_deref(),
            Some("4pt")
        );
    }

    #[test]
    fn inherit_propagates_to_every_expansion_target() {
        let pairs = expanded("border", "inherit");
        assert_eq!(pairs.len(), expansion_targets(PropertyId::Border).len());
        assert!(pairs.iter().all(|(_, value)| value == "inherit"));
    }

    #[test]
    fn precedence_orders_the_interrelated_shorthands() {
        assert!(precedence(PropertyId::Border) < precedence(PropertyId::BorderWidth));
        assert!(precedence(PropertyId::BorderWidth) < precedence(PropertyId::BorderTop));
        assert!(precedence(PropertyId::BorderTop) < precedence(PropertyId::BorderTopWidth));
    }
}
