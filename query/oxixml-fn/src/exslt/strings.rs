//! [EXSLT Strings](http://exslt.org/str/).

use super::{
    STRINGS_NAMESPACE, argument, boolean, copy_into, elements, nodes, nodes_result, number,
    siblings, string_result, text,
};
use crate::error::{FnError, FnErrorCode, FnResult};
use crate::registry::FunctionRegistry;
use oxixml_infoset::memory::{self, TextBuffer};
use oxixml_infoset::{Item, NodeKind, NodeRef, Sequence, XdmNode};

/// The most characters `str:padding` makes. A stylesheet asks for lines or pages of them; a
/// number read from a document must not be able to ask for all the memory there is.
const LONGEST_PADDING: f64 = 16_777_216.0;

pub(super) fn register(registry: &mut FunctionRegistry) {
    for arity in [1, 2] {
        registry.add(STRINGS_NAMESPACE, "tokenize", arity, move |_, arguments| {
            let delimiters = match arity {
                1 => "\t\n\r ".to_owned(),
                _ => text(arguments, 1)?,
            };
            tokenize(&text(arguments, 0)?, &delimiters)
        });
        registry.add(STRINGS_NAMESPACE, "split", arity, move |_, arguments| {
            let pattern = match arity {
                1 => " ".to_owned(),
                _ => text(arguments, 1)?,
            };
            split(&text(arguments, 0)?, &pattern)
        });
        registry.add(STRINGS_NAMESPACE, "padding", arity, move |_, arguments| {
            let characters = match arity {
                1 => " ".to_owned(),
                _ => text(arguments, 1)?,
            };
            padding(number(arguments, 0)?, &characters).map(string_result)
        });
        registry.add(
            STRINGS_NAMESPACE,
            "decode-uri",
            arity,
            move |_, arguments| {
                Ok(string_result(
                    match arity == 1 || is_utf8(&text(arguments, 1)?) {
                        true => decode_uri(&text(arguments, 0)?),
                        false => String::new(),
                    },
                ))
            },
        );
    }
    for arity in [2, 3] {
        registry.add(STRINGS_NAMESPACE, "align", arity, |_, arguments| {
            Ok(string_result(align(
                &text(arguments, 0)?,
                &text(arguments, 1)?,
                &text(arguments, 2)?,
            )))
        });
        registry.add(
            STRINGS_NAMESPACE,
            "encode-uri",
            arity,
            move |_, arguments| {
                Ok(string_result(
                    match arity == 2 || is_utf8(&text(arguments, 2)?) {
                        true => encode_uri(&text(arguments, 0)?, boolean(arguments, 1)?),
                        false => String::new(),
                    },
                ))
            },
        );
    }
    registry.add(STRINGS_NAMESPACE, "replace", 3, |_, arguments| {
        replace(
            &text(arguments, 0)?,
            argument(arguments, 1),
            argument(arguments, 2),
        )
    });
    registry.add(STRINGS_NAMESPACE, "concat", 1, |_, arguments| {
        Ok(string_result(
            nodes(arguments, 0, "str:concat")?
                .iter()
                .try_fold(TextBuffer::new(), |mut all, node| {
                    all.push_str(&node.string_value())?;
                    Ok::<_, FnError>(all)
                })?
                .into_string(),
        ))
    });
}

/// [`str:tokenize`](http://exslt.org/str/functions/tokenize/): every character of `delimiters`
/// ends a token, and without any, every character is one.
fn tokenize(input: &str, delimiters: &str) -> FnResult<Sequence> {
    if delimiters.is_empty() {
        return characters(input);
    }
    elements(
        "token",
        input
            .split(|character| delimiters.contains(character))
            .filter(|token| !token.is_empty()),
    )
}

/// [`str:split`](http://exslt.org/str/functions/split/): the whole of `pattern` ends a token.
fn split(input: &str, pattern: &str) -> FnResult<Sequence> {
    if pattern.is_empty() {
        return characters(input);
    }
    elements(
        "token",
        input.split(pattern).filter(|token| !token.is_empty()),
    )
}

fn characters(input: &str) -> FnResult<Sequence> {
    elements("token", input.chars().map(String::from))
}

/// [`str:padding`](http://exslt.org/str/functions/padding/).
fn padding(length: f64, characters: &str) -> FnResult<String> {
    if length.is_nan() || length < 1.0 || characters.is_empty() {
        return Ok(String::new());
    }
    if length > LONGEST_PADDING {
        return Err(FnError::new(
            FnErrorCode::Foar0002,
            format!("str:padding makes at most {LONGEST_PADDING} characters, not {length}"),
        ));
    }
    let length = length as usize;
    memory::reserve(length)?;
    Ok(characters.chars().cycle().take(length).collect())
}

/// [`str:align`](http://exslt.org/str/functions/align/): `input` laid over `padding`, which
/// determines the length of the result.
fn align(input: &str, padding: &str, alignment: &str) -> String {
    let length = input.chars().count();
    let width = padding.chars().count();
    if length >= width {
        return input.chars().take(width).collect();
    }
    let before = match alignment {
        "right" => width - length,
        "center" => (width - length) / 2,
        _ => 0,
    };
    let mut out: String = padding.chars().take(before).collect();
    out.push_str(input);
    out.extend(padding.chars().skip(before + length));
    out
}

/// The characters RFC 2396 §2.3 calls marks, which are never escaped.
const MARKS: &str = "-_.!~*'()";
/// The characters RFC 2396 §2.2 and RFC 2732 §3 reserve.
const RESERVED: &str = ";/?:@&=+$,[]";

/// [`str:encode-uri`](http://exslt.org/str/functions/encode-uri/).
fn encode_uri(input: &str, escape_reserved: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for character in input.chars() {
        if character.is_ascii_alphanumeric()
            || MARKS.contains(character)
            || (!escape_reserved && RESERVED.contains(character))
        {
            out.push(character);
            continue;
        }
        let mut octets = [0_u8; 4];
        for octet in character.encode_utf8(&mut octets).bytes() {
            out.push_str(&format!("%{octet:02X}"));
        }
    }
    out
}

/// [`str:decode-uri`](http://exslt.org/str/functions/decode-uri/): `""` when the octets are not
/// UTF-8.
fn decode_uri(input: &str) -> String {
    let octets = input.as_bytes();
    let mut out = Vec::with_capacity(octets.len());
    let mut at = 0;
    while let Some(&octet) = octets.get(at) {
        let escaped = (octet == b'%')
            .then(|| octets.get(at + 1..at + 3))
            .flatten()
            .filter(|digits| digits.iter().all(u8::is_ascii_hexdigit))
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        out.push(escaped.unwrap_or(octet));
        at += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Whether the encoding is one the URI functions support; for another one EXSLT has them return
/// an empty string.
fn is_utf8(encoding: &str) -> bool {
    encoding.eq_ignore_ascii_case("utf-8")
}

/// What a search string is replaced by.
enum Replacement {
    Text(String),
    Node(NodeRef),
}

/// [`str:replace`](http://exslt.org/str/functions/replace/).
///
/// The string becomes a node-set, in which the first search string is replaced by the first
/// replacement and so on; one without a counterpart is removed. Where two of them occur at the same
/// place the longer one wins.
fn replace(input: &str, search: &[Item], replacements: &[Item]) -> FnResult<Sequence> {
    let mut pairs = Vec::with_capacity(search.len());
    for (index, item) in search.iter().enumerate() {
        let wanted = item.string_value()?;
        let replacement = match replacements.get(index) {
            Some(Item::Node(node)) if !matches!(node.node_kind(), NodeKind::Text) => {
                Replacement::Node(node.clone())
            }
            Some(item) => Replacement::Text(item.string_value()?),
            None => Replacement::Text(String::new()),
        };
        if !wanted.is_empty() {
            pairs.push((wanted, replacement));
        }
    }
    // The sort is stable, so the first of two equal search strings is the one that counts.
    pairs.sort_by_key(|(wanted, _)| std::cmp::Reverse(wanted.len()));
    let nodes = siblings(|builder| {
        let mut rest = input;
        let mut plain = TextBuffer::new();
        while let Some(character) = rest.chars().next() {
            let found = pairs.iter().find_map(|(wanted, replacement)| {
                Some((rest.strip_prefix(&**wanted)?, replacement))
            });
            match found {
                Some((after, Replacement::Text(replacement))) => {
                    plain.push_str(replacement)?;
                    rest = after;
                }
                Some((after, Replacement::Node(node))) => {
                    builder.text(std::mem::take(&mut plain).into_string())?;
                    memory::check()?;
                    copy_into(builder, node)?;
                    rest = after;
                }
                None => {
                    plain.push(character)?;
                    rest = &rest[character.len_utf8()..];
                }
            }
        }
        builder.text(plain.into_string())?;
        Ok(())
    })?;
    Ok(nodes_result(nodes))
}
