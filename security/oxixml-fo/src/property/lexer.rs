//! Tokenizer for the XSL property value expression language.
//!
//! The token set and the disambiguation rules follow
//! [XSL 1.1 §5.9.11](https://www.w3.org/TR/xsl11/#d0e5490) exactly:
//!
//! * an NCName immediately (or after whitespace) followed by `(` is a function
//!   name;
//! * a number ends at the first character that is neither a digit nor `.`, so a
//!   unit name can follow without intervening whitespace;
//! * an NCName immediately following a number is a unit name;
//! * an NCName following a *numeric* is an operator name (`div` or `mod`).

use core::fmt;

use crate::error::{FoError, Result};
use crate::property::extensions::Extensions;

/// A binary operator of the expression language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operator {
    /// `+`
    Add,
    /// `-`
    Subtract,
    /// `*`
    Multiply,
    /// `div`
    Divide,
    /// `mod`
    Modulo,
}

impl Operator {
    /// The operator as written in a stylesheet.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "div",
            Self::Modulo => "mod",
        }
    }
}

/// A single token of a property value expression.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Token<'a> {
    /// `(`
    LeftParen,
    /// `)`
    RightParen,
    /// `,`
    Comma,
    /// An operator.
    Operator(Operator),
    /// A number with an optional unit name, e.g. `12` or `1.5em`.
    Numeric(f64, Option<&'a str>),
    /// A percentage, e.g. `110%`.
    Percent(f64),
    /// A `#` with the letters and digits after it: a hexadecimal colour such as
    /// `#f0f0f0`, or the pseudo profile name `#CMYK`.
    Color(&'a str),
    /// A quoted string literal.
    Literal(&'a str),
    /// An NCName used as a function name (it is followed by `(`).
    Function(&'a str),
    /// A complete call of a function that is not in the core library: its name
    /// and the text between the parentheses, which need not be an expression.
    Foreign(&'a str, &'a str),
    /// An NCName used as a keyword or enumeration token.
    Name(&'a str),
}

/// A token and the text it was read from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Lexeme<'a> {
    pub(crate) token: Token<'a>,
    pub(crate) text: &'a str,
}

impl fmt::Display for Lexeme<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`", self.text)
    }
}

fn is_ncname_start(c: char) -> bool {
    c == '_'
        || c.is_alphabetic()
        || matches!(c as u32,
            0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2FF | 0x370..=0x37D | 0x37F..=0x1FFF
            | 0x200C..=0x200D | 0x2070..=0x218F | 0x2C00..=0x2FEF | 0x3001..=0xD7FF
            | 0xF900..=0xFDCF | 0xFDF0..=0xFFFD | 0x10000..=0xEFFFF)
}

fn is_ncname_char(c: char) -> bool {
    is_ncname_start(c)
        || c == '-'
        || c == '.'
        || c.is_ascii_digit()
        || matches!(c as u32, 0xB7 | 0x300..=0x36F | 0x203F..=0x2040)
}

/// Whether the whole of `text` is an NCName.
pub(crate) fn is_name(text: &str) -> bool {
    text.starts_with(is_ncname_start) && text.chars().all(is_ncname_char)
}

/// The length of the longest prefix whose characters all satisfy `accept`.
fn span(text: &str, accept: impl Fn(char) -> bool) -> usize {
    text.find(|c| !accept(c)).unwrap_or(text.len())
}

/// Whether the parser evaluates the arguments of `name` as expressions.
pub(crate) fn is_core_function(name: &str, extensions: Extensions) -> bool {
    matches!(
        name,
        "floor"
            | "ceiling"
            | "round"
            | "min"
            | "max"
            | "abs"
            | "rgb"
            | "rgb-icc"
            | "cmyk"
            | "system-color"
            | "system-font"
            | "inherited-property-value"
            | "label-end"
            | "body-start"
            | "from-parent"
            | "from-nearest-specified-value"
            | "from-page-master-region"
            | "from-table-column"
            | "proportional-column-width"
            | "merge-property-values"
    ) || extensions.calc && name == "calc"
        || extensions.color_notations && name == "rgba"
}

/// Splits text that starts with `(` into what is inside this parenthesis and
/// the length up to the end of it. `None` if it is not closed.
pub(crate) fn parenthesized(text: &str) -> Option<(&str, usize)> {
    let mut depth = 0usize;
    let mut quote = None;
    for (index, character) in text.char_indices() {
        match (quote, character) {
            (Some(open), _) if open == character => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(character),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some((&text[1..index], index + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// Tokenizes a property value expression.
///
/// `property` is used only for error reporting.
pub(crate) fn tokenize<'a>(
    property: &str,
    input: &'a str,
    extensions: Extensions,
) -> Result<Vec<Lexeme<'a>>> {
    let mut tokens: Vec<Lexeme<'a>> = Vec::new();
    let mut index = 0usize;
    // The parentheses that are open, and how many were when the outermost
    // `calc()` began.
    let mut depth = 0usize;
    let mut calc: Option<usize> = None;
    // Whether a parenthesis is never closed. That is an error whatever comes
    // next, so nothing has to look for the end of a call again.
    let mut unclosed = false;

    while let Some(current) = input[index..].chars().next() {
        let rest = &input[index..];
        let (token, length) = match current {
            c if c.is_whitespace() => {
                index += c.len_utf8();
                continue;
            }
            '(' => {
                depth += 1;
                (Token::LeftParen, 1)
            }
            ')' => {
                depth = depth.saturating_sub(1);
                if calc == Some(depth) {
                    calc = None;
                }
                (Token::RightParen, 1)
            }
            ',' => (Token::Comma, 1),
            '+' => (Token::Operator(Operator::Add), 1),
            '-' => (Token::Operator(Operator::Subtract), 1),
            '*' => (Token::Operator(Operator::Multiply), 1),
            '/' if calc.is_some() => (Token::Operator(Operator::Divide), 1),
            '#' => {
                let length = 1 + span(&rest[1..], |c| c.is_ascii_alphanumeric());
                if length == 1 {
                    return Err(FoError::expression(property, "empty colour literal `#`"));
                }
                (Token::Color(&rest[..length]), length)
            }
            '"' | '\'' => {
                let Some(end) = rest[1..].find(current) else {
                    return Err(FoError::expression(property, "unterminated string literal"));
                };
                (Token::Literal(&rest[1..=end]), end + 2)
            }
            '.' | '0'..='9' => {
                let digits = span(rest, |c| c.is_ascii_digit() || c == '.');
                let (text, after) = rest.split_at(digits);
                let number: f64 = text.parse().map_err(|_| {
                    FoError::expression(property, format!("`{text}` is not a number"))
                })?;
                if after.starts_with('%') {
                    (Token::Percent(number), digits + 1)
                } else if after.starts_with(is_ncname_start) {
                    let unit = span(after, is_ncname_char);
                    (Token::Numeric(number, Some(&after[..unit])), digits + unit)
                } else {
                    (Token::Numeric(number, None), digits)
                }
            }
            c if is_ncname_start(c) => {
                let length = span(rest, is_ncname_char);
                let (name, after) = rest.split_at(length);
                let open = after.trim_start();
                if open.starts_with('(') {
                    if is_core_function(name, extensions) {
                        if name == "calc" && calc.is_none() {
                            calc = Some(depth);
                        }
                        (Token::Function(name), length)
                    } else if unclosed {
                        (Token::Function(name), length)
                    } else if let Some((arguments, end)) = parenthesized(open) {
                        let start = rest.len() - open.len();
                        (Token::Foreign(name, arguments), start + end)
                    } else {
                        unclosed = true;
                        (Token::Function(name), length)
                    }
                } else if name == "div" && follows_operand(&tokens) {
                    (Token::Operator(Operator::Divide), length)
                } else if name == "mod" && follows_operand(&tokens) {
                    (Token::Operator(Operator::Modulo), length)
                } else {
                    (Token::Name(name), length)
                }
            }
            other => {
                return Err(FoError::expression(
                    property,
                    format!("unexpected character `{other}`"),
                ));
            }
        };
        tokens.push(Lexeme {
            token,
            text: &rest[..length],
        });
        index += length;
    }
    Ok(tokens)
}

/// Whether the previous token can end an operand, which decides whether `div`
/// and `mod` are operator names or enumeration tokens.
fn follows_operand(tokens: &[Lexeme<'_>]) -> bool {
    matches!(
        tokens.last().map(|lexeme| lexeme.token),
        Some(
            Token::Numeric(..)
                | Token::Percent(_)
                | Token::RightParen
                | Token::Name(_)
                | Token::Color(_)
                | Token::Literal(_)
                | Token::Foreign(..)
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(input: &str) -> Vec<Token<'_>> {
        tokenize("test", input, Extensions::default())
            .expect("tokenizes")
            .into_iter()
            .map(|lexeme| lexeme.token)
            .collect()
    }

    #[test]
    fn numbers_terminate_before_unit_names() {
        assert_eq!(lex("10pt"), vec![Token::Numeric(10.0, Some("pt"))]);
        assert_eq!(
            lex("10pt-2pt"),
            vec![Token::Numeric(10.0, Some("pt-2pt"))],
            "XSL 1.1 §5.9.5 note: `10pt-2pt` lexes as a single unit name"
        );
        assert_eq!(
            lex("10pt - 2pt"),
            vec![
                Token::Numeric(10.0, Some("pt")),
                Token::Operator(Operator::Subtract),
                Token::Numeric(2.0, Some("pt")),
            ]
        );
    }

    #[test]
    fn function_names_are_recognised_by_the_following_paren() {
        assert_eq!(
            lex("from-parent(start-indent)"),
            vec![
                Token::Function("from-parent"),
                Token::LeftParen,
                Token::Name("start-indent"),
                Token::RightParen,
            ]
        );
    }

    #[test]
    fn div_and_mod_are_operators_only_after_an_operand() {
        assert_eq!(
            lex("5 div 2"),
            vec![
                Token::Numeric(5.0, None),
                Token::Operator(Operator::Divide),
                Token::Numeric(2.0, None),
            ]
        );
        assert_eq!(lex("mod"), vec![Token::Name("mod")]);
    }

    #[test]
    fn percentages_and_colours() {
        assert_eq!(lex("110%"), vec![Token::Percent(110.0)]);
        assert_eq!(lex("#f0f"), vec![Token::Color("#f0f")]);
    }

    #[test]
    fn unterminated_literals_are_rejected() {
        assert!(tokenize("test", "\"abc", Extensions::default()).is_err());
        assert!(tokenize("test", "#", Extensions::default()).is_err());
        assert!(tokenize("test", "@", Extensions::default()).is_err());
    }

    #[test]
    fn other_functions_keep_the_text_of_their_arguments() {
        assert_eq!(
            lex("2 * linear-gradient (to right, ')', red)"),
            vec![
                Token::Numeric(2.0, None),
                Token::Operator(Operator::Multiply),
                Token::Foreign("linear-gradient", "to right, ')', red"),
            ]
        );
        // One that is not closed is a function name, so that the parser can say
        // what is missing.
        assert_eq!(lex("f(1")[0], Token::Function("f"));
    }

    #[test]
    fn a_slash_divides_in_calc_only() {
        let extensions = Extensions {
            calc: true,
            ..Extensions::default()
        };
        let slashes = |input| {
            let lexemes = tokenize("test", input, extensions)?;
            let slash = |lexeme: &&Lexeme<'_>| lexeme.token == Token::Operator(Operator::Divide);
            Ok::<_, FoError>(lexemes.iter().filter(slash).count())
        };
        assert_eq!(slashes("calc((1pt / 2) / 3)"), Ok(2));
        assert!(slashes("calc(1pt) / 2").is_err());
        assert!(slashes("(1pt / 2)").is_err());
    }
}
