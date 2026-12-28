//! Character-class predicates from the XML 1.0 grammar.
//!
//! These are the productions the DTD scanner needs in order to know where a
//! token ends. Whole tokens are then validated with
//! [`oxixml_qname::is_name`] / [`oxixml_qname::is_nmtoken`], so the two agree by
//! construction.

use std::borrow::Cow;

use oxixml_xml::XmlVersion;

/// The `S` production, XML 1.0 §2.3 `[3]`.
#[must_use]
pub(crate) const fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The `NameStartChar` production, XML 1.0 §2.3 `[4]`.
#[must_use]
pub(crate) const fn is_name_start_char(c: char) -> bool {
    matches!(c,
        ':' | 'A'..='Z' | '_' | 'a'..='z'
        | '\u{C0}'..='\u{D6}'
        | '\u{D8}'..='\u{F6}'
        | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}'
        | '\u{37F}'..='\u{1FFF}'
        | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}'
        | '\u{2C00}'..='\u{2FEF}'
        | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}'
        | '\u{FDF0}'..='\u{FFFD}'
        | '\u{10000}'..='\u{EFFFF}')
}

/// The `NameChar` production, XML 1.0 §2.3 `[4a]`.
#[must_use]
pub(crate) const fn is_name_char(c: char) -> bool {
    is_name_start_char(c)
        || matches!(c,
            '-' | '.' | '0'..='9'
            | '\u{B7}'
            | '\u{300}'..='\u{36F}'
            | '\u{203F}'..='\u{2040}')
}

/// The `PubidChar` production, XML 1.0 §2.3 `[13]`.
#[must_use]
pub(crate) const fn is_pubid_char(c: char) -> bool {
    matches!(c,
        ' ' | '\r' | '\n'
        | 'a'..='z' | 'A'..='Z' | '0'..='9'
        | '-' | '\'' | '(' | ')' | '+' | ',' | '.' | '/' | ':' | '=' | '?'
        | ';' | '!' | '*' | '#' | '@' | '$' | '_' | '%')
}

/// Whether `version` is XML 1.1, whose characters and line ends differ from those of XML 1.0.
pub(crate) const fn is_xml11(version: XmlVersion) -> bool {
    matches!(version, XmlVersion::Explicit1_1)
}

/// Whether `c` may be written as itself in a document of `version`: it matches `Char` and, in
/// XML 1.1, not `RestrictedChar` (XML 1.1 §2.2 `[2a]`), whose characters may be written as a
/// character reference only.
pub(crate) fn is_literal_char(c: char, version: XmlVersion) -> bool {
    match c {
        '\t' | '\n' | '\r' | '\u{85}' => true,
        '\u{0}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => false,
        '\u{7F}'..='\u{9F}' => !is_xml11(version),
        _ => true,
    }
}

/// The first character of `text` that may not be written as itself in a document of `version`,
/// and its offset.
pub(crate) fn find_restricted_char(text: &str, version: XmlVersion) -> Option<(usize, char)> {
    // Few texts hold a byte that such a character has or begins with, which takes no decoding
    // to tell.
    let xml11 = is_xml11(version);
    let suspicious = |byte: u8| {
        (byte < b' ' && !matches!(byte, b'\t' | b'\n' | b'\r'))
            || byte == 0xEF
            || (xml11 && matches!(byte, 0x7F | 0xC2))
    };
    if !text.bytes().any(suspicious) {
        return None;
    }
    text.char_indices()
        .find(|(_, c)| !is_literal_char(*c, version))
}

/// The line ends of `text` that are not a line feed already, each by its first byte and its
/// length.
///
/// XML 1.0 §2.11 has `CR LF` and `CR` translated to a line feed, XML 1.1 §2.11 `CR NEL`, `NEL`
/// and U+2028 as well.
pub(crate) fn foreign_line_ends(
    text: &str,
    version: XmlVersion,
) -> impl Iterator<Item = (usize, usize)> {
    let xml11 = is_xml11(version);
    let starts = move |c: char| c == '\r' || (xml11 && matches!(c, '\u{85}' | '\u{2028}'));
    let mut from = 0;
    std::iter::from_fn(move || {
        let rest = text.get(from..)?;
        let start = rest.find(starts)?;
        let line_end = rest.get(start..)?;
        let length = if line_end.starts_with("\r\n") {
            2
        } else if xml11 && (line_end.starts_with("\r\u{85}") || line_end.starts_with('\u{2028}')) {
            3
        } else {
            line_end.chars().next()?.len_utf8()
        };
        let found = (from + start, length);
        from += start + length;
        Some(found)
    })
}

/// Normalizes line ends to `\n`, as §2.11 of either version of XML requires before parsing.
#[must_use]
pub(crate) fn normalize_line_ends(text: &str, version: XmlVersion) -> Cow<'_, str> {
    // A search for one byte is much quicker than the search below.
    let more_line_ends = is_xml11(version) && text.contains(['\u{85}', '\u{2028}']);
    if !more_line_ends && !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut done = 0;
    for (start, length) in foreign_line_ends(text, version) {
        out.push_str(text.get(done..start).unwrap_or_default());
        out.push('\n');
        done = start + length;
    }
    out.push_str(text.get(done..).unwrap_or_default());
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_predicates_agree_with_oxixml_qname() {
        for name in ["a", "_x", ":q", "élan", "a-b.c0", "\u{4E2D}\u{6587}"] {
            assert!(oxixml_qname::is_name(name), "{name}");
            let mut chars = name.chars();
            let Some(first) = chars.next() else {
                continue;
            };
            assert!(is_name_start_char(first), "{name}");
            assert!(chars.all(is_name_char), "{name}");
        }
        assert!(!is_name_start_char('-'));
        assert!(!is_name_start_char('0'));
        assert!(is_name_char('-'));
        assert!(is_name_char('0'));
    }

    #[test]
    fn a_restricted_character_is_found_by_its_bytes_and_by_itself_alike() {
        for version in [XmlVersion::Explicit1_0, XmlVersion::Explicit1_1] {
            for c in ('\u{0}'..='\u{3000}').chain('\u{E000}'..='\u{10FFFF}') {
                let found = find_restricted_char(c.encode_utf8(&mut [0; 4]), version);
                assert_eq!(found.is_none(), is_literal_char(c, version), "{c:?}");
            }
        }
    }

    #[test]
    fn line_ends_normalize_to_line_feed() {
        let mixed = "a\r\nb\rc\nd\u{85}e\u{2028}f\r\u{85}g\r";
        for (version, normalized) in [
            (
                XmlVersion::Explicit1_0,
                "a\nb\nc\nd\u{85}e\u{2028}f\n\u{85}g\n",
            ),
            (XmlVersion::Explicit1_1, "a\nb\nc\nd\ne\nf\ng\n"),
        ] {
            assert_eq!(normalize_line_ends(mixed, version), normalized);
            assert_eq!(normalize_line_ends("plain\n", version), "plain\n");
            assert_eq!(normalize_line_ends("\r", version), "\n");
        }
    }

    #[test]
    fn pubid_chars_exclude_double_quote_and_angle_brackets() {
        assert!(is_pubid_char('a'));
        assert!(is_pubid_char('/'));
        assert!(!is_pubid_char('"'));
        assert!(!is_pubid_char('<'));
        assert!(!is_pubid_char('\t'));
    }
}
