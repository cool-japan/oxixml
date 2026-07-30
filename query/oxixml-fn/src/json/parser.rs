//! A conforming JSON scanner and parser for the JSON functions of
//! [F&O 3.1 §17.5](https://www.w3.org/TR/xpath-functions-31/#json-functions).
//!
//! The grammar is [RFC 7159](https://www.rfc-editor.org/rfc/rfc7159): any value may appear at the
//! top level, numbers are `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][-+]?[0-9]+)?`, strings admit exactly
//! the eight backslash escapes plus `\uXXXX`, and an unescaped control character is an error.
//!
//! The scanner is deliberately *not* a general-purpose JSON reader: it exists to produce the
//! [`JsonValue`] tree that `fn:parse-json`, `fn:json-doc` and `fn:json-to-xml` share, with the
//! string handling those functions' `escape`, `fallback` and `duplicates` options prescribe.

use crate::error::{FnError, FnErrorCode, FnResult};

/// The `duplicates` option of the JSON parsing functions,
/// [F&O 3.1 §17.5.1](https://www.w3.org/TR/xpath-functions-31/#func-parse-json).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duplicates {
    /// `reject` — a repeated key raises `FOJS0003`.
    Reject,
    /// `use-first` — the first entry with a given key wins.
    UseFirst,
    /// `use-last` — the last entry with a given key wins.
    UseLast,
    /// `retain` — every entry is kept, which only `fn:json-to-xml` can represent.
    Retain,
}

impl Duplicates {
    /// Reads the option's lexical value.
    ///
    /// # Errors
    ///
    /// [`FnErrorCode::Fojs0005`] for a value outside the four the specification defines.
    pub fn parse(value: &str) -> FnResult<Self> {
        match value {
            "reject" => Ok(Self::Reject),
            "use-first" => Ok(Self::UseFirst),
            "use-last" => Ok(Self::UseLast),
            "retain" => Ok(Self::Retain),
            other => Err(FnError::new(
                FnErrorCode::Fojs0005,
                format!("`{other}` is not a valid value for the `duplicates` option"),
            )),
        }
    }
}

/// The `fallback` option: what an unescapable character is replaced by.
///
/// It is a *function* in the specification, and the data model has no item for one, so an
/// evaluator that owns function items passes its own closure through this borrow.
pub type Fallback<'a> = &'a dyn Fn(&str) -> FnResult<String>;

/// How a JSON string is turned into an XDM string: the `escape` and `fallback` options.
#[derive(Default)]
pub struct StringPolicy<'a> {
    /// The `escape` option: keep characters that JSON escapes in their escaped form.
    pub escape: bool,
    /// The `fallback` option: what an unescapable character is replaced by when `escape` is false.
    pub fallback: Option<Fallback<'a>>,
}

impl std::fmt::Debug for StringPolicy<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StringPolicy")
            .field("escape", &self.escape)
            .field("fallback", &self.fallback.is_some())
            .finish()
    }
}

/// The tree a JSON text parses to.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number, carrying both its double value and the lexical form it was written in.
    Number(f64, String),
    /// A string, already processed according to the [`StringPolicy`] in force.
    String(String),
    /// An array.
    Array(Vec<JsonValue>),
    /// An object, whose entries are in document order after the `duplicates` policy was applied.
    Object(Vec<(String, JsonValue)>),
}

/// Parses `input` as a complete JSON text.
///
/// # Errors
///
/// [`FnErrorCode::Fojs0001`] for any syntax error and
/// [`FnErrorCode::Fojs0003`] for a duplicate key under `duplicates=reject`.
pub fn parse(
    input: &str,
    duplicates: Duplicates,
    policy: &StringPolicy<'_>,
) -> FnResult<JsonValue> {
    let mut parser = Parser {
        chars: input.chars().collect(),
        position: 0,
        duplicates,
        policy,
    };
    parser.skip_whitespace();
    let value = parser.value()?;
    parser.skip_whitespace();
    if parser.position < parser.chars.len() {
        return Err(syntax("unexpected content after the top-level JSON value"));
    }
    Ok(value)
}

fn syntax(what: impl Into<String>) -> FnError {
    FnError::new(FnErrorCode::Fojs0001, what.into())
}

struct Parser<'a> {
    chars: Vec<char>,
    position: usize,
    duplicates: Duplicates,
    policy: &'a StringPolicy<'a>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let next = self.peek();
        if next.is_some() {
            self.position += 1;
        }
        next
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.position += 1;
        }
    }

    fn expect(&mut self, wanted: char) -> FnResult<()> {
        if self.peek() == Some(wanted) {
            self.position += 1;
            Ok(())
        } else {
            Err(syntax(format!("expected `{wanted}`")))
        }
    }

    fn value(&mut self) -> FnResult<JsonValue> {
        match self.peek() {
            Some('{') => self.object(),
            Some('[') => self.array(),
            Some('"') => Ok(JsonValue::String(self.string()?)),
            Some('t') => self.keyword("true").map(|()| JsonValue::Bool(true)),
            Some('f') => self.keyword("false").map(|()| JsonValue::Bool(false)),
            Some('n') => self.keyword("null").map(|()| JsonValue::Null),
            Some(c) if c == '-' || c.is_ascii_digit() => self.number(),
            Some(c) => Err(syntax(format!("`{c}` cannot start a JSON value"))),
            None => Err(syntax("the JSON text is empty")),
        }
    }

    fn keyword(&mut self, word: &str) -> FnResult<()> {
        for wanted in word.chars() {
            if self.bump() != Some(wanted) {
                return Err(syntax(format!("expected the keyword `{word}`")));
            }
        }
        Ok(())
    }

    fn array(&mut self) -> FnResult<JsonValue> {
        self.expect('[')?;
        let mut members = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(']') {
            self.position += 1;
            return Ok(JsonValue::Array(members));
        }
        loop {
            self.skip_whitespace();
            members.push(self.value()?);
            self.skip_whitespace();
            match self.bump() {
                Some(',') => {}
                Some(']') => return Ok(JsonValue::Array(members)),
                _ => return Err(syntax("expected `,` or `]` in a JSON array")),
            }
        }
    }

    fn object(&mut self) -> FnResult<JsonValue> {
        self.expect('{')?;
        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some('}') {
            self.position += 1;
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_whitespace();
            if self.peek() != Some('"') {
                return Err(syntax("a JSON object key must be a string"));
            }
            let key = self.string()?;
            self.skip_whitespace();
            self.expect(':')
                .map_err(|_| syntax("expected `:` after a JSON object key"))?;
            self.skip_whitespace();
            let value = self.value()?;
            self.record(&mut entries, key, value)?;
            self.skip_whitespace();
            match self.bump() {
                Some(',') => {}
                Some('}') => return Ok(JsonValue::Object(entries)),
                _ => return Err(syntax("expected `,` or `}` in a JSON object")),
            }
        }
    }

    /// Applies the `duplicates` policy as each entry arrives.
    fn record(
        &self,
        entries: &mut Vec<(String, JsonValue)>,
        key: String,
        value: JsonValue,
    ) -> FnResult<()> {
        let existing = entries.iter().position(|(seen, _)| *seen == key);
        match (self.duplicates, existing) {
            (_, None) | (Duplicates::Retain, _) => entries.push((key, value)),
            (Duplicates::Reject, Some(_)) => {
                return Err(FnError::new(
                    FnErrorCode::Fojs0003,
                    format!("the key `{key}` appears more than once in a JSON object"),
                ));
            }
            (Duplicates::UseFirst, Some(_)) => {}
            (Duplicates::UseLast, Some(index)) => entries[index] = (key, value),
        }
        Ok(())
    }

    fn number(&mut self) -> FnResult<JsonValue> {
        let start = self.position;
        if self.peek() == Some('-') {
            self.position += 1;
        }
        match self.peek() {
            Some('0') => self.position += 1,
            Some(c) if c.is_ascii_digit() => {
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.position += 1;
                }
            }
            _ => return Err(syntax("a JSON number needs at least one digit")),
        }
        if self.peek() == Some('.') {
            self.position += 1;
            if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                return Err(syntax("a JSON fraction needs at least one digit"));
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.position += 1;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.position += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.position += 1;
            }
            if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                return Err(syntax("a JSON exponent needs at least one digit"));
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.position += 1;
            }
        }
        // A number may only be followed by structure, whitespace or the end of the text.
        if self
            .peek()
            .is_some_and(|c| c.is_alphanumeric() || c == '.' || c == '+' || c == '-')
        {
            return Err(syntax("trailing characters after a JSON number"));
        }
        let lexical: String = self.chars[start..self.position].iter().collect();
        let value = lexical
            .parse::<f64>()
            .map_err(|_| syntax(format!("`{lexical}` is not a JSON number")))?;
        Ok(JsonValue::Number(value, lexical))
    }

    /// Scans a JSON string literal and applies the [`StringPolicy`].
    fn string(&mut self) -> FnResult<String> {
        self.expect('"')?;
        let mut out = String::new();
        loop {
            let Some(next) = self.bump() else {
                return Err(syntax("an unterminated JSON string"));
            };
            match next {
                '"' => return Ok(out),
                '\\' => self.escape_sequence(&mut out)?,
                c if (c as u32) < 0x20 => {
                    return Err(syntax(
                        "an unescaped control character in a JSON string literal",
                    ));
                }
                c => self.emit(&mut out, c as u32, None)?,
            }
        }
    }

    /// Reads one backslash escape and appends its effect to `out`.
    fn escape_sequence(&mut self, out: &mut String) -> FnResult<()> {
        let Some(marker) = self.bump() else {
            return Err(syntax("a JSON string ends in a backslash"));
        };
        let simple = match marker {
            '"' => Some('"'),
            '\\' => Some('\\'),
            '/' => Some('/'),
            'b' => Some('\u{8}'),
            'f' => Some('\u{c}'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'u' => None,
            other => {
                return Err(syntax(format!("`\\{other}` is not a JSON escape sequence")));
            }
        };
        if let Some(character) = simple {
            let written = format!("\\{marker}");
            return self.emit(out, character as u32, Some(&written));
        }
        let high = self.hex4()?;
        if (0xD800..0xDC00).contains(&high) {
            // A high surrogate: a following low surrogate completes a supplementary character.
            if self.peek() == Some('\\') && self.chars.get(self.position + 1) == Some(&'u') {
                let saved = self.position;
                self.position += 2;
                let low = self.hex4()?;
                if (0xDC00..0xE000).contains(&low) {
                    let combined = 0x1_0000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                    let written = format!("\\u{high:04X}\\u{low:04X}");
                    return self.emit(out, combined, Some(&written));
                }
                self.position = saved;
            }
        }
        let written = format!("\\u{high:04X}");
        self.emit(out, high, Some(&written))
    }

    fn hex4(&mut self) -> FnResult<u32> {
        let mut value = 0_u32;
        for _ in 0..4 {
            let Some(digit) = self.bump().and_then(|c| c.to_digit(16)) else {
                return Err(syntax("`\\u` must be followed by four hexadecimal digits"));
            };
            value = value * 16 + digit;
        }
        Ok(value)
    }

    /// Appends one source character to the string being built, honouring `escape` and `fallback`.
    ///
    /// `written` is the escape sequence the character was spelled with, which the `fallback`
    /// function receives and which `escape=true` reproduces.
    fn emit(&self, out: &mut String, codepoint: u32, written: Option<&str>) -> FnResult<()> {
        if self.policy.escape {
            out.push_str(&escaped_form(codepoint));
            return Ok(());
        }
        match char::from_u32(codepoint).filter(|c| is_xml_character(*c)) {
            Some(character) => out.push(character),
            None => {
                let sequence = match written {
                    Some(written) => written.to_owned(),
                    None => format!("\\u{codepoint:04X}"),
                };
                match self.policy.fallback {
                    Some(fallback) => out.push_str(&fallback(&sequence)?),
                    None => out.push('\u{FFFD}'),
                }
            }
        }
        Ok(())
    }
}

/// The form `escape=true` gives a character: an escape sequence for what JSON or XML cannot
/// spell directly, and the character itself otherwise.
fn escaped_form(codepoint: u32) -> String {
    match codepoint {
        // The quotation mark is *not* re-escaped: it needs an escape only inside a JSON literal,
        // and what is being built here is an XDM string. W3C bug #28995 settled this, and
        // `json-to-xml-049` pins it — `"\\\/\"\r\t "` becomes `\\/"\r\t `.
        0x5C => "\\\\".to_owned(),
        0x08 => "\\b".to_owned(),
        0x0C => "\\f".to_owned(),
        0x0A => "\\n".to_owned(),
        0x0D => "\\r".to_owned(),
        0x09 => "\\t".to_owned(),
        _ => match char::from_u32(codepoint).filter(|c| is_xml_character(*c)) {
            Some(character) => character.to_string(),
            // Unpaired surrogates and the characters XML forbids keep their `\uXXXX` spelling.
            None => format!("\\u{codepoint:04X}"),
        },
    }
}

/// Whether `character` is one XML 1.0 permits in character data.
#[must_use]
pub fn is_xml_character(character: char) -> bool {
    matches!(character,
        '\u{9}' | '\u{A}' | '\u{D}'
        | '\u{20}'..='\u{D7FF}'
        | '\u{E000}'..='\u{FFFD}'
        | '\u{10000}'..='\u{10FFFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(input: &str) -> FnResult<JsonValue> {
        parse(input, Duplicates::UseFirst, &StringPolicy::default())
    }

    #[test]
    fn the_four_scalar_forms_parse() -> FnResult<()> {
        assert_eq!(value("null")?, JsonValue::Null);
        assert_eq!(value("true")?, JsonValue::Bool(true));
        assert_eq!(value("93.7")?, JsonValue::Number(93.7, "93.7".to_owned()));
        assert_eq!(value("\"a\"")?, JsonValue::String("a".to_owned()));
        Ok(())
    }

    #[test]
    fn structures_nest() -> FnResult<()> {
        let parsed = value("{\"a\":[1,{}]}")?;
        let JsonValue::Object(entries) = parsed else {
            panic!("an object");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "a");
        Ok(())
    }

    #[test]
    fn malformed_texts_raise_fojs0001() {
        for bad in [
            "",
            "[",
            "[1,]",
            "{x:1}",
            "'a'",
            "[01]",
            "[.3]",
            "[+23]",
            "[1.234f0]",
            "[1,2,3,]",
            "{\"a\":=13}",
            "{}}",
            "[\"\\s\"]",
            "[\"\\u2\"]",
            "[\"\\x20\"]",
        ] {
            let error = value(bad).expect_err(bad);
            assert!(error.is(FnErrorCode::Fojs0001), "{bad}");
        }
    }

    #[test]
    fn surrogate_pairs_combine_and_lone_surrogates_fall_back() -> FnResult<()> {
        assert_eq!(
            value("\"\\uD834\\uDD1E\"")?,
            JsonValue::String("\u{1D11E}".to_owned())
        );
        assert_eq!(
            value("\"\\uDEAD\"")?,
            JsonValue::String("\u{FFFD}".to_owned())
        );
        Ok(())
    }

    #[test]
    fn the_escape_option_keeps_special_characters_escaped() -> FnResult<()> {
        let policy = StringPolicy {
            escape: true,
            fallback: None,
        };
        assert_eq!(
            parse("[\"\\r\"]", Duplicates::UseFirst, &policy)?,
            JsonValue::Array(vec![JsonValue::String("\\r".to_owned())])
        );
        assert_eq!(
            parse("[\"\\u0025\"]", Duplicates::UseFirst, &policy)?,
            JsonValue::Array(vec![JsonValue::String("%".to_owned())])
        );
        Ok(())
    }

    #[test]
    fn duplicate_keys_follow_the_option() -> FnResult<()> {
        let source = "{\"a\":1,\"b\":2,\"a\":3}";
        let policy = StringPolicy::default();
        let JsonValue::Object(first) = parse(source, Duplicates::UseFirst, &policy)? else {
            panic!("an object");
        };
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].1, JsonValue::Number(1.0, "1".to_owned()));
        let JsonValue::Object(last) = parse(source, Duplicates::UseLast, &policy)? else {
            panic!("an object");
        };
        assert_eq!(last[0].1, JsonValue::Number(3.0, "3".to_owned()));
        let JsonValue::Object(all) = parse(source, Duplicates::Retain, &policy)? else {
            panic!("an object");
        };
        assert_eq!(all.len(), 3);
        assert!(parse(source, Duplicates::Reject, &policy).is_err());
        Ok(())
    }
}
