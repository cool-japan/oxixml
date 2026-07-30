//! `xsl:number`: computing a sequence of numbers from a node's position, and formatting it.
//!
//! [XSLT 3.0 §12](https://www.w3.org/TR/xslt-30/#number) splits the instruction in two. The
//! *place marker* is the list of integers the `level`, `count` and `from` attributes select —
//! one integer for `single` and `any`, one per ancestor level for `multiple`. The *format* then
//! turns that list into a string, alternating format tokens (`1`, `01`, `a`, `A`, `i`, `I`,
//! `w`, `W`, `Ww`) with the separators written between them.

use super::{Context, Transformer};
use crate::compile::{NumberLevel, NumberSpec};
use crate::error::XsltResult;
use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};

impl Transformer {
    /// Runs one `xsl:number`.
    ///
    /// # Errors
    ///
    /// Any dynamic error the `value`, `count` or `from` expressions raise.
    pub(crate) fn format_number_instruction(
        &mut self,
        spec: &NumberSpec,
        context: &Context,
    ) -> XsltResult<String> {
        let numbers = match &spec.value {
            Some(value) => {
                let sequence = self.evaluate(value, context)?.into_sequence()?.atomize()?;
                let backwards = self.ir().version == crate::compile::XsltVersion::V10;
                let mut out = Vec::with_capacity(sequence.len());
                for item in sequence.iter() {
                    let number = item
                        .as_atomic()
                        .and_then(oxixml_infoset::AtomicValue::as_f64)
                        .or_else(|| item.string_value().ok()?.trim().parse::<f64>().ok())
                        .unwrap_or(f64::NAN);
                    // XSLT 3.0 §12.3: an item that cannot be converted to a non-negative
                    // integer is `XTDE0980`. XSLT 1.0 behaviour instead formats the value as
                    // it stands, which is why the version decides.
                    if number.is_nan() || number.round() < 0.0 {
                        if backwards {
                            return Ok(item.string_value()?);
                        }
                        return Err(crate::error::XsltError::dynamic(
                            "XTDE0980",
                            format!(
                                "`{}` is not a non-negative integer",
                                item.string_value().unwrap_or_default()
                            ),
                        ));
                    }
                    out.push(number.round() as i64);
                }
                out
            }
            None => {
                let node = match &spec.select {
                    Some(select) => {
                        // XSLT 3.0 §12.1: the `select` expression must select exactly one node.
                        let value = self.evaluate(select, context)?;
                        let nodes = value.nodes();
                        if nodes.len() != 1 || nodes.len() != value.len() {
                            return Err(crate::error::XsltError::dynamic(
                                "XTTE1000",
                                "the select expression of xsl:number must select a single node",
                            ));
                        }
                        nodes.into_iter().next()
                    }
                    None => {
                        // XSLT 3.0 §12.1: without `value` or `select` the context item must be
                        // a node.
                        let node = context
                            .item
                            .as_ref()
                            .and_then(|item| item.as_node().cloned());
                        if node.is_none() {
                            return Err(crate::error::XsltError::dynamic(
                                "XTTE0990",
                                "xsl:number has no value or select attribute and the context item is not a node",
                            ));
                        }
                        node
                    }
                };
                match node {
                    Some(node) => self.place_marker(spec, &node, context)?,
                    None => Vec::new(),
                }
            }
        };

        if let Some(avt) = &spec.language {
            let language = self.evaluate_avt(avt, context)?;
            if !crate::names::is_language(language.trim()) {
                return Err(crate::error::XsltError::dynamic(
                    "XTDE0030",
                    format!("`{language}` is not a value for the `lang` attribute"),
                ));
            }
        }
        let format = self.evaluate_avt(&spec.format, context)?;
        let letter_value = match &spec.letter_value {
            Some(avt) => Some(self.evaluate_avt(avt, context)?),
            None => None,
        };
        let grouping_separator = match &spec.grouping_separator {
            Some(avt) => self.evaluate_avt(avt, context)?.chars().next(),
            None => None,
        };
        let grouping_size = match &spec.grouping_size {
            Some(avt) => self
                .evaluate_avt(avt, context)?
                .trim()
                .parse::<usize>()
                .ok(),
            None => None,
        };
        let ordinal = match &spec.ordinal {
            Some(avt) => Some(self.evaluate_avt(avt, context)?),
            None => None,
        };
        // `start-at` shifts the whole place marker, so that `start-at="0"` numbers from zero.
        let numbers = match &spec.start_at {
            Some(avt) => {
                let starts: Vec<i64> = self
                    .evaluate_avt(avt, context)?
                    .split_whitespace()
                    .map(|token| token.parse::<i64>().unwrap_or(1))
                    .collect();
                numbers
                    .into_iter()
                    .enumerate()
                    .map(|(level, value)| {
                        let start = starts
                            .get(level)
                            .copied()
                            .or_else(|| starts.last().copied())
                            .unwrap_or(1);
                        value + start - 1
                    })
                    .collect()
            }
            None => numbers,
        };
        Ok(format_numbers(
            &numbers,
            &format,
            letter_value.as_deref(),
            grouping_separator,
            grouping_size,
            ordinal.as_deref(),
        ))
    }

    /// The list of integers `level`, `count` and `from` select.
    fn place_marker(
        &mut self,
        spec: &NumberSpec,
        node: &NodeRef,
        context: &Context,
    ) -> XsltResult<Vec<i64>> {
        let dynamic = self.pattern_context_for(context);
        let default = default_count_pattern(node);
        let matches_count = |candidate: &NodeRef| -> XsltResult<bool> {
            match &spec.count {
                Some(pattern) => pattern.matches(candidate, &dynamic),
                None => Ok(default.as_ref().is_some_and(|wanted| {
                    candidate.node_kind() == wanted.0 && candidate.node_name() == wanted.1
                })),
            }
        };
        let matches_from = |candidate: &NodeRef| -> XsltResult<bool> {
            match &spec.from {
                Some(pattern) => pattern.matches(candidate, &dynamic),
                None => Ok(false),
            }
        };

        match spec.level {
            NumberLevel::Single => {
                let Some(target) =
                    nearest_counted(node, &matches_count, &matches_from, spec.from.is_some())?
                else {
                    return Ok(Vec::new());
                };
                Ok(vec![sibling_position(&target, &matches_count)?])
            }
            NumberLevel::Multiple => {
                let mut levels = Vec::new();
                let mut current = Some(node.clone());
                while let Some(candidate) = current {
                    if matches_from(&candidate)? {
                        break;
                    }
                    if matches_count(&candidate)? {
                        levels.push(sibling_position(&candidate, &matches_count)?);
                    }
                    current = candidate.parent();
                }
                levels.reverse();
                Ok(levels)
            }
            NumberLevel::Any => {
                // [XSLT 3.0 §12.2](https://www.w3.org/TR/xslt-30/#number-level-any): the
                // candidate set is the union of the `preceding` and `ancestor-or-self` axes —
                // so attribute and namespace nodes other than the node being numbered are not
                // considered. `from` truncates the set at the *last* preceding node that it
                // matches; when nothing matches, the whole set counts.
                let root = node.root();
                let mut count = 0_i64;
                let mut found = false;
                walk(&root, &mut |candidate: &NodeRef| -> XsltResult<bool> {
                    if found {
                        return Ok(false);
                    }
                    let is_self = candidate == node;
                    let usable = is_self || !matches!(candidate.node_kind(), NodeKind::Attribute);
                    if usable {
                        if matches_from(candidate)? {
                            count = 0;
                        }
                        if matches_count(candidate)? {
                            count += 1;
                        }
                    }
                    if is_self {
                        found = true;
                        return Ok(false);
                    }
                    Ok(true)
                })?;
                Ok(if count == 0 { Vec::new() } else { vec![count] })
            }
        }
    }
}

/// The node kind and name a missing `count` attribute implies.
fn default_count_pattern(node: &NodeRef) -> Option<(NodeKind, Option<ExpandedName>)> {
    Some((node.node_kind(), node.node_name()))
}

/// Walks a tree in document order, stopping when the visitor returns `false`.
fn walk(node: &NodeRef, visit: &mut dyn FnMut(&NodeRef) -> XsltResult<bool>) -> XsltResult<bool> {
    if !visit(node)? {
        return Ok(false);
    }
    for attribute in node.attributes() {
        if !visit(&attribute)? {
            return Ok(false);
        }
    }
    for child in node.children() {
        if !walk(&child, visit)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The nearest ancestor-or-self that the `count` pattern matches, bounded by `from`.
fn nearest_counted(
    node: &NodeRef,
    matches_count: &dyn Fn(&NodeRef) -> XsltResult<bool>,
    matches_from: &dyn Fn(&NodeRef) -> XsltResult<bool>,
    bounded: bool,
) -> XsltResult<Option<NodeRef>> {
    let mut current = Some(node.clone());
    while let Some(candidate) = current {
        if bounded && matches_from(&candidate)? {
            return Ok(None);
        }
        if matches_count(&candidate)? {
            return Ok(Some(candidate));
        }
        current = candidate.parent();
    }
    Ok(None)
}

/// One more than the number of preceding siblings the `count` pattern matches.
fn sibling_position(
    node: &NodeRef,
    matches_count: &dyn Fn(&NodeRef) -> XsltResult<bool>,
) -> XsltResult<i64> {
    let Some(parent) = node.parent() else {
        return Ok(1);
    };
    let mut position = 0_i64;
    for sibling in parent.children() {
        if matches_count(&sibling)? {
            position += 1;
        }
        if &sibling == node {
            return Ok(position.max(1));
        }
    }
    Ok(position.max(1))
}

/// One token of a `format` attribute.
#[derive(Debug, PartialEq, Eq)]
enum Token {
    /// A run of separator characters.
    Separator(String),
    /// A numbering token, such as `1`, `01`, `a`, `I` or `Ww`.
    Format(String),
}

/// Splits a `format` attribute into alternating separator and format tokens.
fn tokenize(format: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut current_is_format = None;
    for character in format.chars() {
        let is_format = character.is_alphanumeric();
        if current_is_format != Some(is_format) && !current.is_empty() {
            tokens.push(match current_is_format {
                Some(true) => Token::Format(std::mem::take(&mut current)),
                _ => Token::Separator(std::mem::take(&mut current)),
            });
        }
        current_is_format = Some(is_format);
        current.push(character);
    }
    if !current.is_empty() {
        tokens.push(match current_is_format {
            Some(true) => Token::Format(current),
            _ => Token::Separator(current),
        });
    }
    tokens
}

/// Formats a place marker under a `format` attribute.
#[must_use]
pub(crate) fn format_numbers(
    numbers: &[i64],
    format: &str,
    letter_value: Option<&str>,
    grouping_separator: Option<char>,
    grouping_size: Option<usize>,
    ordinal: Option<&str>,
) -> String {
    let tokens = tokenize(if format.is_empty() { "1" } else { format });
    // [XSLT 3.0 §12.3](https://www.w3.org/TR/xslt-30/#number-formats): the characters before
    // the first format token are the prefix and those after the last are the suffix. When the
    // format contains no format token at all the whole string is *both*, and the default
    // token `1` supplies the numbering.
    let default_token = "1".to_owned();
    let formats: Vec<&String> = tokens
        .iter()
        .filter_map(|token| match token {
            Token::Format(text) => Some(text),
            Token::Separator(_) => None,
        })
        .collect();
    let (prefix, suffix, formats) = if formats.is_empty() {
        let whole = match tokens.first() {
            Some(Token::Separator(text)) => text.clone(),
            _ => String::new(),
        };
        (whole.clone(), whole, vec![&default_token])
    } else {
        let prefix = match tokens.first() {
            Some(Token::Separator(text)) => text.clone(),
            _ => String::new(),
        };
        let suffix = match tokens.last() {
            Some(Token::Separator(text)) if tokens.len() > 1 => text.clone(),
            _ => String::new(),
        };
        (prefix, suffix, formats)
    };
    // An empty place marker still contributes the prefix and the suffix: `format="A."` on a
    // node that matches nothing produces `.`, as the suite's `number-32xx` cases require.
    if numbers.is_empty() {
        return format!("{prefix}{suffix}");
    }
    let separators: Vec<String> = tokens
        .iter()
        .enumerate()
        .filter_map(|(index, token)| match token {
            Token::Separator(text)
                if index != 0 && !(index + 1 == tokens.len() && tokens.len() > 1) =>
            {
                Some(text.clone())
            }
            _ => None,
        })
        .collect();

    let mut out = prefix;
    for (index, number) in numbers.iter().enumerate() {
        if index > 0 {
            let separator = separators
                .get(index - 1)
                .cloned()
                .or_else(|| separators.last().cloned())
                .unwrap_or_else(|| ".".to_owned());
            out.push_str(&separator);
        }
        let token = formats
            .get(index)
            .copied()
            .or_else(|| formats.last().copied())
            .map_or("1", String::as_str);
        out.push_str(&format_one(
            *number,
            token,
            letter_value,
            grouping_separator,
            grouping_size,
            ordinal,
        ));
    }
    out.push_str(&suffix);
    out
}

fn format_one(
    number: i64,
    token: &str,
    letter_value: Option<&str>,
    grouping_separator: Option<char>,
    grouping_size: Option<usize>,
    ordinal: Option<&str>,
) -> String {
    let alphabetic = letter_value == Some("alphabetic");
    let first = token.chars().next().unwrap_or('1');
    match first {
        'i' if !alphabetic => roman(number, false),
        'I' if !alphabetic => roman(number, true),
        'w' => words(number, WordCase::Lower, ordinal.is_some()),
        'W' if token == "Ww" => words(number, WordCase::Title, ordinal.is_some()),
        'W' => words(number, WordCase::Upper, ordinal.is_some()),
        'a' => alphabetic_number(number, false),
        'A' => alphabetic_number(number, true),
        _ if numbering_sequence(first).is_some() => {
            let Some(sequence) = numbering_sequence(first) else {
                return number.to_string();
            };
            sequence.format(number)
        }
        _ if digit_family(first).is_some_and(|zero| zero != u32::from(b'0')) => {
            // A digit from another Unicode decimal family: the whole number is written in that
            // family, keeping the token's width.
            let Some(zero) = digit_family(first).and_then(char::from_u32) else {
                return number.to_string();
            };
            let width = token.chars().count();
            let digits = format!("{:0>width$}", number.abs(), width = width.max(1));
            let mapped: String = digits
                .chars()
                .map(|digit| {
                    digit
                        .to_digit(10)
                        .and_then(|value| char::from_u32(zero as u32 + value))
                        .unwrap_or(digit)
                })
                .collect();
            if number < 0 {
                return format!("-{mapped}");
            }
            mapped
        }
        _ if first.is_ascii_digit() => {
            let width = token.chars().count();
            let digits = decimal(number, width, grouping_separator, grouping_size);
            match ordinal {
                Some(spec) if !spec.is_empty() && spec != "no" => {
                    format!("{digits}{}", ordinal_suffix(number))
                }
                _ => digits,
            }
        }
        _ => number.to_string(),
    }
}

fn decimal(
    number: i64,
    width: usize,
    grouping_separator: Option<char>,
    grouping_size: Option<usize>,
) -> String {
    let digits = format!("{:0>width$}", number.abs(), width = width.max(1));
    let grouped = match (grouping_separator, grouping_size) {
        (Some(separator), Some(size)) if size > 0 => {
            let characters: Vec<char> = digits.chars().collect();
            let mut out = String::with_capacity(characters.len() * 2);
            for (index, character) in characters.iter().enumerate() {
                if index > 0 && (characters.len() - index) % size == 0 {
                    out.push(separator);
                }
                out.push(*character);
            }
            out
        }
        _ => digits,
    };
    if number < 0 {
        return format!("-{grouped}");
    }
    grouped
}

fn ordinal_suffix(number: i64) -> &'static str {
    match (number % 100, number % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    }
}

/// A family of code points that spells out consecutive integers — the *numbering sequences* of
/// [XSLT 3.0 §12.3](https://www.w3.org/TR/xslt-30/#number-formats).
///
/// A family is not always one contiguous block: the circled digits run `①`–`⑳` at `U+2460`,
/// continue with `㉑`–`㉟` at `U+3251` and finish with `㊱`–`㊿` at `U+32B1`, so a sequence is
/// described by a list of runs. Values outside every run fall back to decimal, which is what
/// the "overflowing range" cases of the suite expect.
struct NumberingSequence {
    /// `(first code point, first integer, last integer)` for each contiguous run.
    runs: &'static [(u32, i64, i64)],
    /// The code point for zero, when the family has one.
    zero: Option<u32>,
}

impl NumberingSequence {
    fn format(&self, number: i64) -> String {
        if number == 0
            && let Some(zero) = self.zero
            && let Some(character) = char::from_u32(zero)
        {
            return character.to_string();
        }
        for (start, first_value, last_value) in self.runs.iter().copied() {
            if number < first_value || number > last_value {
                continue;
            }
            let offset = (number - first_value) as u32;
            return char::from_u32(start + offset).map_or_else(|| number.to_string(), String::from);
        }
        number.to_string()
    }
}

/// The zero of the Unicode decimal digit family `first` belongs to, if any.
///
/// [`char::to_digit`] only understands ASCII, so the families a `format` attribute may name are
/// listed here; each is a run of ten consecutive code points starting at its zero.
fn digit_family(first: char) -> Option<u32> {
    const ZEROS: &[u32] = &[
        0x0030, // ASCII
        0x0660, // Arabic-Indic
        0x06F0, // Extended Arabic-Indic
        0x0966, // Devanagari
        0x09E6, // Bengali
        0x0A66, // Gurmukhi
        0x0AE6, // Gujarati
        0x0B66, // Oriya
        0x0BE6, // Tamil
        0x0C66, // Telugu
        0x0CE6, // Kannada
        0x0D66, // Malayalam
        0x0E50, // Thai
        0x0ED0, // Lao
        0x0F20, // Tibetan
        0x1040, // Myanmar
        0x17E0, // Khmer
        0x1810, // Mongolian
        0xFF10, // Fullwidth
    ];
    let code = first as u32;
    ZEROS
        .iter()
        .copied()
        .find(|zero| code >= *zero && code < zero + 10)
}

/// The `(first code point, first integer, last integer)` runs a numbering sequence is made of.
type SequenceRuns = &'static [(u32, i64, i64)];

/// Every numbering sequence this processor recognizes, as `(runs, zero)`.
const NUMBERING_SEQUENCES: &[(SequenceRuns, Option<u32>)] = &[
    // ①..⑳, ㉑..㉟, ㊱..㊿, with ⓪ for zero.
    (
        &[(0x2460, 1, 20), (0x3251, 21, 35), (0x32B1, 36, 50)],
        Some(0x24EA),
    ),
    // ⑴..⒇ — parenthesized digits, which have no zero.
    (&[(0x2474, 1, 20)], None),
    // ⒈..⒛ — digits followed by a full stop, with 🄀 for zero.
    (&[(0x2488, 1, 20)], Some(0x1F100)),
    // ⑴..⒵ — parenthesized Latin small letters.
    (&[(0x249C, 1, 26)], None),
    // Ⓐ..Ⓩ.
    (&[(0x24B6, 1, 26)], None),
    // ⓐ..ⓩ.
    (&[(0x24D0, 1, 26)], None),
    // ❶..❿ continuing with ⓫..⓴, with ⓿ for zero.
    (&[(0x2776, 1, 10), (0x24EB, 11, 20)], Some(0x24FF)),
    // ⓵..⓾ — double circled digits.
    (&[(0x24F5, 1, 10)], None),
    // ➀..➉ — dingbat circled sans-serif digits, with 🄋 for zero.
    (&[(0x2780, 1, 10)], Some(0x1F10B)),
    // ➊..➓ — dingbat negative circled sans-serif digits, with 🄌 for zero.
    (&[(0x278A, 1, 10)], Some(0x1F10C)),
    // ㈠..㈩ — parenthesized ideographs.
    (&[(0x3220, 1, 10)], None),
    // ㊀..㊉ — circled ideographs.
    (&[(0x3280, 1, 10)], None),
    // 𐄇..𐄐 — Aegean numbers.
    (&[(0x10107, 1, 10)], None),
    // 𐋡..𐋪 — Coptic epact digits.
    (&[(0x102E1, 1, 10)], None),
    // 𐹠..𐹩 — Rumi digits.
    (&[(0x10E60, 1, 10)], None),
    // 𑁒..𑁛 — Brahmi numbers.
    (&[(0x11052, 1, 10)], None),
    // 𑇡..𑇪 — Sinhala archaic numbers.
    (&[(0x111E1, 1, 10)], None),
    // 𝍠..𝍨 — counting rod unit digits.
    (&[(0x1D360, 1, 9)], None),
    // 𞣇..𞣏 — Mende Kikakui digits.
    (&[(0x1E8C7, 1, 9)], None),
    // 🄂..🄊 — digits followed by a comma, with 🄁 for zero.
    (&[(0x1F102, 1, 9)], Some(0x1F101)),
];

/// The numbering sequence a format token belongs to, if it belongs to one.
fn numbering_sequence(first: char) -> Option<NumberingSequence> {
    let code = first as u32;
    for (runs, zero) in NUMBERING_SEQUENCES.iter().copied() {
        let inside = runs.iter().any(|(start, first_value, last_value)| {
            let length = (last_value - first_value + 1) as u32;
            code >= *start && code < start + length
        });
        if inside || zero == Some(code) {
            return Some(NumberingSequence { runs, zero });
        }
    }
    None
}

const ROMAN: &[(i64, &str)] = &[
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

fn roman(number: i64, upper: bool) -> String {
    if number <= 0 || number > 100_000 {
        return number.to_string();
    }
    let mut remaining = number;
    let mut out = String::new();
    for (value, numeral) in ROMAN {
        while remaining >= *value {
            out.push_str(numeral);
            remaining -= value;
        }
    }
    if upper { out.to_uppercase() } else { out }
}

fn alphabetic_number(number: i64, upper: bool) -> String {
    if number <= 0 {
        return number.to_string();
    }
    let mut remaining = number;
    let mut out = Vec::new();
    while remaining > 0 {
        remaining -= 1;
        let digit = (remaining % 26) as u8;
        out.push(if upper { b'A' + digit } else { b'a' + digit });
        remaining /= 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_else(|_| number.to_string())
}

#[derive(Clone, Copy)]
enum WordCase {
    Lower,
    Upper,
    Title,
}

const UNITS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];

const TENS: &[&str] = &[
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

const ORDINAL_UNITS: &[&str] = &[
    "zeroth",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
];

const ORDINAL_TENS: &[&str] = &[
    "",
    "",
    "twentieth",
    "thirtieth",
    "fortieth",
    "fiftieth",
    "sixtieth",
    "seventieth",
    "eightieth",
    "ninetieth",
];

fn words(number: i64, case: WordCase, ordinal: bool) -> String {
    let spelled = spell(number, ordinal);
    match case {
        WordCase::Lower => spelled,
        WordCase::Upper => spelled.to_uppercase(),
        WordCase::Title => title_case(&spelled),
    }
}

fn title_case(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut at_start = true;
    for character in value.chars() {
        if at_start && character.is_alphabetic() {
            out.extend(character.to_uppercase());
            at_start = false;
        } else {
            out.push(character);
            if !character.is_alphabetic() {
                at_start = true;
            }
        }
    }
    out
}

fn spell(number: i64, ordinal: bool) -> String {
    if number < 0 {
        return format!("minus {}", spell(-number, ordinal));
    }
    let cardinal = |value: i64| spell(value, false);
    match number {
        0..=19 => {
            let table = if ordinal { ORDINAL_UNITS } else { UNITS };
            table.get(number as usize).copied().unwrap_or("").to_owned()
        }
        20..=99 => {
            let tens = (number / 10) as usize;
            let units = number % 10;
            if units == 0 {
                let table = if ordinal { ORDINAL_TENS } else { TENS };
                return table.get(tens).copied().unwrap_or("").to_owned();
            }
            format!(
                "{}-{}",
                TENS.get(tens).copied().unwrap_or(""),
                spell(units, ordinal)
            )
        }
        100..=999 => {
            let hundreds = number / 100;
            let rest = number % 100;
            if rest == 0 {
                return format!(
                    "{} hundred{}",
                    cardinal(hundreds),
                    if ordinal { "th" } else { "" }
                );
            }
            format!(
                "{} hundred and {}",
                cardinal(hundreds),
                spell(rest, ordinal)
            )
        }
        1_000..=999_999 => scaled(number, 1_000, "thousand", ordinal),
        1_000_000..=999_999_999 => scaled(number, 1_000_000, "million", ordinal),
        _ => scaled(number, 1_000_000_000, "billion", ordinal),
    }
}

fn scaled(number: i64, unit: i64, name: &str, ordinal: bool) -> String {
    let count = number / unit;
    let rest = number % unit;
    let head = format!("{} {name}", spell(count, false));
    if rest == 0 {
        return if ordinal { format!("{head}th") } else { head };
    }
    format!("{head} {}", spell(rest, ordinal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_alternate() {
        assert_eq!(
            tokenize("1.1"),
            vec![
                Token::Format("1".to_owned()),
                Token::Separator(".".to_owned()),
                Token::Format("1".to_owned())
            ]
        );
        assert_eq!(
            tokenize("(a)"),
            vec![
                Token::Separator("(".to_owned()),
                Token::Format("a".to_owned()),
                Token::Separator(")".to_owned())
            ]
        );
    }

    #[test]
    fn decimal_tokens_pad_and_group() {
        assert_eq!(format_numbers(&[7], "001", None, None, None, None), "007");
        assert_eq!(
            format_numbers(&[1234567], "1", None, Some(','), Some(3), None),
            "1,234,567"
        );
    }

    #[test]
    fn alphabetic_and_roman_tokens() {
        assert_eq!(format_numbers(&[1], "a", None, None, None, None), "a");
        assert_eq!(format_numbers(&[27], "a", None, None, None, None), "aa");
        assert_eq!(format_numbers(&[4], "i", None, None, None, None), "iv");
        assert_eq!(
            format_numbers(&[1990], "I", None, None, None, None),
            "MCMXC"
        );
    }

    #[test]
    fn multi_level_numbers_use_the_separators() {
        assert_eq!(
            format_numbers(&[1, 2, 3], "1.1.1", None, None, None, None),
            "1.2.3"
        );
        assert_eq!(
            format_numbers(&[2, 3], "(1)-a", None, None, None, None),
            "(2)-c"
        );
    }

    #[test]
    fn words_and_ordinals() {
        assert_eq!(
            format_numbers(&[21], "w", None, None, None, None),
            "twenty-one"
        );
        assert_eq!(format_numbers(&[3], "Ww", None, None, None, None), "Three");
        assert_eq!(
            format_numbers(&[1], "1", None, None, None, Some("yes")),
            "1st"
        );
        assert_eq!(
            format_numbers(&[112], "1", None, None, None, Some("yes")),
            "112th"
        );
    }

    #[test]
    fn other_unicode_digit_families_are_used() {
        // Fullwidth digits, U+FF10 onwards.
        assert_eq!(
            format_numbers(&[42], "\u{ff11}", None, None, None, None),
            "\u{ff14}\u{ff12}"
        );
    }

    #[test]
    fn numbering_sequences_are_recognized() {
        assert_eq!(
            format_numbers(&[3], "\u{2460}", None, None, None, None),
            "\u{2462}"
        );
        assert_eq!(
            format_numbers(&[0], "\u{2460}", None, None, None, None),
            "\u{24ea}"
        );
        assert_eq!(
            format_numbers(&[2], "\u{2474}", None, None, None, None),
            "\u{2475}"
        );
    }

    #[test]
    fn an_empty_place_marker_formats_to_nothing() {
        assert_eq!(format_numbers(&[], "1", None, None, None, None), "");
    }
}
