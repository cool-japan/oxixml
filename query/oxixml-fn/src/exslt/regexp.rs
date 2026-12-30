//! [EXSLT Regular Expressions](http://exslt.org/regexp/).
//!
//! The patterns are those of JavaScript. They are translated for the engine of
//! [`oxixml_regex`], which has no lookahead and no word boundaries: a pattern using one of these
//! is refused with [`FnErrorCode::Forx0002`].

use super::{REGULAR_EXPRESSIONS_NAMESPACE, boolean_result, elements, string_result, text};
use crate::error::{FnError, FnErrorCode, FnResult};
use crate::registry::FunctionRegistry;
use crate::strings::regexes_within_memory;
use oxixml_infoset::Sequence;
use oxixml_infoset::memory::{self, List, TextBuffer};
use oxixml_regex::{Match, Regex};
use std::iter::Peekable;
use std::str::Chars;

pub(super) fn register(registry: &mut FunctionRegistry) {
    for arity in [2, 3] {
        registry.add(
            REGULAR_EXPRESSIONS_NAMESPACE,
            "test",
            arity,
            |_, arguments| {
                let _memory = regexes_within_memory();
                let (regex, _) = compile(&text(arguments, 1)?, &text(arguments, 2)?)?;
                Ok(boolean_result(regex.try_is_match(&text(arguments, 0)?)?))
            },
        );
        registry.add(
            REGULAR_EXPRESSIONS_NAMESPACE,
            "match",
            arity,
            |_, arguments| {
                let input = text(arguments, 0)?;
                let _memory = regexes_within_memory();
                let (regex, global) = compile(&text(arguments, 1)?, &text(arguments, 2)?)?;
                if global {
                    let all = matches(&regex, &input, true)?;
                    return elements("match", all.iter().map(Match::as_str));
                }
                // Without `g`, the match is followed by what each group matched.
                let Some(found) = regex.find(&input)? else {
                    return Ok(Sequence::empty());
                };
                elements(
                    "match",
                    std::iter::once(found.as_str()).chain(
                        (1..=found.group_count())
                            .map(|group| found.group_str(group).unwrap_or_default()),
                    ),
                )
            },
        );
    }
    registry.add(
        REGULAR_EXPRESSIONS_NAMESPACE,
        "replace",
        4,
        |_, arguments| {
            let input = text(arguments, 0)?;
            let _memory = regexes_within_memory();
            let (regex, global) = compile(&text(arguments, 1)?, &text(arguments, 2)?)?;
            let replacement = text(arguments, 3)?;
            let mut out = TextBuffer::new();
            let mut done = 0;
            for found in matches(&regex, &input, global)? {
                out.push_str(input.get(done..found.start()).unwrap_or_default())?;
                out.push_str(&replacement)?;
                done = found.end();
            }
            out.push_str(input.get(done..).unwrap_or_default())?;
            Ok(string_result(out.into_string()))
        },
    );
}

/// The matches in `input`: all of them, or the first.
fn matches<'t>(regex: &Regex, input: &'t str, global: bool) -> FnResult<Vec<Match<'t>>> {
    if !global {
        return Ok(regex.find(input)?.into_iter().collect());
    }
    let mut found = List::new();
    for one in regex.find_iter(input) {
        // Each keeps where all of the groups are.
        memory::reserve((found.len() + 1) * regex.group_count() * size_of::<Option<usize>>() * 2)?;
        found.push(one?);
    }
    Ok(found.into_vec())
}

/// The compiled pattern, and whether the flags ask for all matches.
fn compile(pattern: &str, flags: &str) -> FnResult<(Regex, bool)> {
    if let Some(unknown) = flags.chars().find(|flag| !matches!(flag, 'g' | 'i' | 'm')) {
        return Err(FnError::new(
            FnErrorCode::Forx0001,
            format!("`{unknown}` is not a flag of an EXSLT regular expression"),
        ));
    }
    let passed: String = flags.chars().filter(|flag| *flag != 'g').collect();
    let regex = Regex::xpath(&translate(pattern)?, &passed)?;
    Ok((regex, flags.contains('g')))
}

fn unsupported(what: &str) -> FnError {
    FnError::new(
        FnErrorCode::Forx0002,
        format!("{what} is not supported in an EXSLT regular expression"),
    )
}

/// White space as ECMAScript §15.10.2.12 has it, as members of a character class.
const WHITE_SPACE: &str = "\\t\\n\\r\u{b}\u{c}\\p{Z}\u{feff}";
const WORD: &str = "A-Za-z0-9_";
const DIGIT: &str = "0-9";

/// Writes a JavaScript pattern (ECMA-262 §15.10) in the syntax of XPath.
fn translate(pattern: &str) -> FnResult<String> {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern.chars().peekable();
    while let Some(character) = rest.next() {
        match character {
            '\\' => {
                let escaped = rest
                    .next()
                    .ok_or_else(|| unsupported("a `\\` at the end of the pattern"))?;
                match escaped {
                    'd' => out.push_str(&format!("[{DIGIT}]")),
                    'D' => out.push_str(&format!("[^{DIGIT}]")),
                    'w' => out.push_str(&format!("[{WORD}]")),
                    'W' => out.push_str(&format!("[^{WORD}]")),
                    's' => out.push_str(&format!("[{WHITE_SPACE}]")),
                    'S' => out.push_str(&format!("[^{WHITE_SPACE}]")),
                    'b' | 'B' => return Err(unsupported("the word boundary `\\b`")),
                    '1'..='9' => out.extend(['\\', escaped]),
                    _ => literal(&mut out, escape(escaped, &mut rest)),
                }
            }
            '(' => {
                out.push('(');
                if rest.peek() == Some(&'?') {
                    let mut ahead = rest.clone();
                    ahead.next();
                    if ahead.next() != Some(':') {
                        return Err(unsupported("a lookahead or lookbehind group"));
                    }
                }
            }
            '[' => class(&mut out, &mut rest)?,
            // Outside a quantifier JavaScript takes a brace for itself, as it does a `]`.
            '{' if !opens_quantifier(rest.clone()) => out.push_str("\\{"),
            '{' => {
                out.push('{');
                for digit in rest.by_ref() {
                    out.push(digit);
                    if digit == '}' {
                        break;
                    }
                }
            }
            '}' | ']' => literal(&mut out, character),
            _ => out.push(character),
        }
    }
    Ok(out)
}

/// The character class whose `[` has been read.
///
/// A `-` is the operator of a range only between two single characters. Next to a class escape, at
/// either end of the class and after a complete range it stands for itself
/// ([ECMA-262 §B.1.4](https://262.ecma-international.org/6.0/#sec-regular-expressions-patterns)),
/// where XPath would have it escaped, or read `-[` as a subtraction.
fn class(out: &mut String, rest: &mut Peekable<Chars<'_>>) -> FnResult<()> {
    let negated = rest.next_if_eq(&'^').is_some();
    if rest.next_if_eq(&']').is_some() {
        // `[]` matches nothing, and `[^]` everything.
        if !negated {
            return Err(unsupported("the empty class `[]`"));
        }
        out.push_str("[\\s\\S]");
        return Ok(());
    }
    out.push_str(if negated { "[^" } else { "[" });
    // Whether the last thing written is a character that a range may begin with, and whether the
    // operator of that range follows it.
    let mut begins = false;
    let mut in_range = false;
    loop {
        let next = rest.next();
        if next == Some('-') && !in_range {
            in_range = begins && !ends_or_is_class_escape(rest);
            begins = false;
            out.push_str(if in_range { "-" } else { "\\-" });
            continue;
        }
        begins = !in_range && !matches!(next, Some('\\') if is_class_escape(rest));
        in_range = false;
        match next {
            None => return Err(unsupported("a character class without its `]`")),
            Some(']') => break,
            Some('[') => out.push_str("\\["),
            Some('\\') => match rest.next() {
                Some('d') => out.push_str(DIGIT),
                Some('w') => out.push_str(WORD),
                Some('s') => out.push_str(WHITE_SPACE),
                Some('D' | 'W' | 'S') => {
                    return Err(unsupported("`\\D`, `\\W` or `\\S` in a character class"));
                }
                Some('b') => out.push('\u{8}'),
                Some(escaped) => literal(out, escape(escaped, rest)),
                None => return Err(unsupported("a `\\` at the end of the pattern")),
            },
            // A `^` that is not the first character is an ordinary one.
            Some('^') => out.push_str("\\^"),
            Some('-') => out.push_str("\\-"),
            Some(character) => out.push(character),
        }
    }
    out.push(']');
    Ok(())
}

/// Whether the character after a `\` makes it a class of characters.
fn is_class_escape(rest: &mut Peekable<Chars<'_>>) -> bool {
    matches!(rest.peek(), Some('d' | 'D' | 'w' | 'W' | 's' | 'S'))
}

/// Whether nothing a range could end with follows its `-`.
fn ends_or_is_class_escape(rest: &Peekable<Chars<'_>>) -> bool {
    let mut ahead = rest.clone();
    match ahead.next() {
        Some('\\') => is_class_escape(&mut ahead),
        next => matches!(next, None | Some(']')),
    }
}

/// Whether what follows a `{` makes it a quantifier: `n}`, `n,}` or `n,m}`.
fn opens_quantifier(mut rest: Peekable<Chars<'_>>) -> bool {
    let mut digits = 0;
    while rest.next_if(char::is_ascii_digit).is_some() {
        digits += 1;
    }
    if rest.next_if_eq(&',').is_some() {
        while rest.next_if(char::is_ascii_digit).is_some() {}
    }
    digits > 0 && rest.next() == Some('}')
}

/// The character `\escaped` stands for.
fn escape(escaped: char, rest: &mut Peekable<Chars<'_>>) -> char {
    match escaped {
        't' => '\t',
        'n' => '\n',
        'r' => '\r',
        'v' => '\u{b}',
        'f' => '\u{c}',
        '0' => '\0',
        'x' => hexadecimal(rest, 2).unwrap_or('x'),
        'u' => hexadecimal(rest, 4).unwrap_or('u'),
        'c' => match rest.next_if(char::is_ascii_alphabetic) {
            Some(letter) => char::from(letter as u8 % 32),
            None => 'c',
        },
        other => other,
    }
}

fn hexadecimal(rest: &mut Peekable<Chars<'_>>, digits: usize) -> Option<char> {
    let mut ahead = rest.clone();
    let mut value = 0;
    for _ in 0..digits {
        value = value * 16 + ahead.next()?.to_digit(16)?;
    }
    *rest = ahead;
    char::from_u32(value)
}

/// Appends a character that stands for itself.
fn literal(out: &mut String, character: char) {
    if "\\|.?*+(){}$-[]^".contains(character) {
        out.push('\\');
    }
    out.push(character);
}
