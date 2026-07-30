//! The *attribute value* grammars of the schema for schemas.
//!
//! [XML Schema Part 1 §3.2](https://www.w3.org/TR/xmlschema-1/#normative-schemaSchema)
//! gives every attribute of the schema vocabulary a datatype: `id` is
//! `xs:ID`, `name` is `xs:NCName`, `type` is `xs:QName`, `schemaLocation` is
//! `xs:anyURI`, `minOccurs` is `xs:nonNegativeInteger`, and so on. A schema
//! document whose attribute values are not in those lexical spaces is not a
//! schema document at all, so the values are checked here — before any
//! component is built — and the builders may then read them without
//! re-checking.

use oxixml_qname::is_ncname;

use crate::names::XsdVersion;
use crate::value::{collapse, is_any_uri};

/// The datatype the schema for schemas gives one attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AttrType {
    /// `xs:ID` — an `NCName`, unique across the schema document.
    Id,
    /// `xs:NCName`.
    NcName,
    /// `xs:QName` (checked lexically; the prefix is bound later).
    QName,
    /// A whitespace-separated list of `xs:QName`, as `memberTypes` is.
    QNameList,
    /// `xs:anyURI`.
    AnyUri,
    /// `xs:token` — anything, once collapsed.
    Token,
    /// `xs:boolean`.
    Boolean,
    /// `xs:nonNegativeInteger`.
    NonNegativeInteger,
    /// `xs:positiveInteger`.
    PositiveInteger,
    /// `unbounded` or `xs:nonNegativeInteger`.
    MaxOccurs,
    /// The `namespaceList` of `xs:any`/`xs:anyAttribute`.
    NamespaceList,
    /// The 1.1 `notNamespace` list: no `##any`/`##other`, at least one item.
    NotNamespaceList,
    /// The 1.1 `notQName` list: `##defined`, `##definedSibling` or a `QName`.
    NotQNameList,
    /// A `#all`-or-list derivation set over the given tokens.
    DerivationSet(&'static [&'static str]),
    /// One of a fixed set of tokens.
    Enum(&'static [&'static str]),
    /// An XPath expression — unconstrained here; the subset is checked when
    /// the selector or field is compiled.
    XPath,
    /// `xs:string` — every value is legal, including the empty one.
    Text,
}

/// Checks one attribute value against its declared type.
///
/// Returns the reason the value is not in the lexical space, or [`None`] when
/// it is.
pub(super) fn check(kind: AttrType, raw: &str, version: XsdVersion) -> Option<String> {
    let token = collapse(raw);
    match kind {
        AttrType::Id | AttrType::NcName => {
            if is_ncname(&token) {
                None
            } else {
                Some(format!("`{raw}` is not an NCName"))
            }
        }
        AttrType::QName => (!is_qname(&token)).then(|| format!("`{raw}` is not a QName")),
        AttrType::QNameList => token
            .split(' ')
            .filter(|item| !item.is_empty())
            .find(|item| !is_qname(item))
            .map(|item| format!("`{item}` is not a QName")),
        AttrType::AnyUri => {
            if is_schema_uri(&token) {
                None
            } else {
                Some(format!("`{raw}` is not a URI reference"))
            }
        }
        AttrType::Token | AttrType::Text | AttrType::XPath => None,
        AttrType::Boolean => match token.as_str() {
            "true" | "false" | "0" | "1" => None,
            _ => Some(format!("`{raw}` is not a boolean")),
        },
        AttrType::NonNegativeInteger => is_unsigned(&token, false),
        AttrType::PositiveInteger => is_unsigned(&token, true),
        AttrType::MaxOccurs => {
            if token == "unbounded" {
                None
            } else {
                is_unsigned(&token, false)
            }
        }
        AttrType::NamespaceList => {
            if token == "##any" || token == "##other" {
                return None;
            }
            namespace_items(&token)
        }
        AttrType::NotNamespaceList => {
            if token.is_empty() {
                return Some("`notNamespace` needs at least one namespace".to_owned());
            }
            namespace_items(&token)
        }
        AttrType::NotQNameList => token
            .split(' ')
            .filter(|item| !item.is_empty())
            .find(|item| !matches!(*item, "##defined" | "##definedSibling") && !is_qname(item))
            .map(|item| format!("`{item}` is not a QName")),
        AttrType::DerivationSet(allowed) => {
            if token == "#all" {
                return None;
            }
            token
                .split(' ')
                .filter(|item| !item.is_empty())
                .find(|item| !allowed.contains(item))
                .map(|item| format!("`{item}` is not allowed here"))
        }
        AttrType::Enum(allowed) => {
            let _ = version;
            if allowed.contains(&token.as_str()) {
                None
            } else {
                Some(format!("`{raw}` is not one of {}", allowed.join(", ")))
            }
        }
    }
}

/// `xs:QName`: an optionally prefixed `NCName`.
#[must_use]
pub(super) fn is_qname(value: &str) -> bool {
    match value.split_once(':') {
        Some((prefix, local)) => is_ncname(prefix) && is_ncname(local),
        None => is_ncname(value),
    }
}

fn is_unsigned(token: &str, positive: bool) -> Option<String> {
    let digits = token.strip_prefix('+').unwrap_or(token);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(format!("`{token}` is not a non-negative integer"));
    }
    if positive && digits.bytes().all(|byte| byte == b'0') {
        return Some(format!("`{token}` is not a positive integer"));
    }
    None
}

fn namespace_items(token: &str) -> Option<String> {
    token
        .split(' ')
        .filter(|item| !item.is_empty())
        .find(|item| match *item {
            "##targetNamespace" | "##local" => false,
            "##any" | "##other" => true,
            other => !is_schema_uri(other),
        })
        .map(|item| format!("`{item}` is not allowed in a namespace list"))
}

/// The `xs:anyURI` lexical space, as the schema for schemas needs it.
///
/// [`crate::value::is_any_uri`] applies the permissive reading the
/// Recommendation asks for: a string is an `anyURI` when percent-escaping the
/// characters a URI may not carry turns it into a legal URI reference, so
/// `foo>bar` — which escapes to `foo%3Ebar` — is perfectly good, and the test
/// suite says so (`msData/datatypes/Facets/anyURI/anyURI_a005`).
///
/// What escaping cannot repair, and what is therefore rejected on top of the
/// shared check, is the *reverse solidus*: [RFC 3986] gives `\` no meaning at
/// all and no processor introduces it by escaping, so `//a\b` and `\\` are not
/// URI references — which is what
/// `msData/datatypes/Facets/anyURI/anyURI_b006` asserts. Whitespace inside the
/// value is likewise excluded: `anyURI` is `whiteSpace="collapse"`, so an
/// interior space survives collapsing and separates two references.
///
/// [RFC 3986]: https://www.rfc-editor.org/rfc/rfc3986#section-2
#[must_use]
pub(super) fn is_schema_uri(value: &str) -> bool {
    if !is_any_uri(value) {
        return false;
    }
    !value
        .chars()
        .any(|character| character.is_ascii_control() || matches!(character, ' ' | '\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_must_be_ncnames() {
        assert!(check(AttrType::Id, "foo", XsdVersion::V1_0).is_none());
        assert!(check(AttrType::Id, "", XsdVersion::V1_0).is_some());
        assert!(check(AttrType::Id, "25", XsdVersion::V1_0).is_some());
        assert!(check(AttrType::NcName, "a:b", XsdVersion::V1_0).is_some());
    }

    #[test]
    fn namespace_lists_reject_hash_tokens_in_lists() {
        assert!(check(AttrType::NamespaceList, "##any", XsdVersion::V1_0).is_none());
        assert!(check(AttrType::NamespaceList, "##anyAttribute", XsdVersion::V1_0).is_some());
        assert!(check(AttrType::NamespaceList, "urn:a ##local", XsdVersion::V1_0).is_none());
        assert!(check(AttrType::NamespaceList, "urn:a ##other", XsdVersion::V1_0).is_some());
    }

    #[test]
    fn uris_reject_the_unwise_characters() {
        assert!(is_schema_uri("http://example.org/a?b#c"));
        assert!(is_schema_uri("foo>bar"));
        assert!(!is_schema_uri("//a\\b"));
        assert!(!is_schema_uri("a b"));
        assert!(!is_schema_uri("a#b#c"));
    }

    #[test]
    fn occurrences_are_unsigned() {
        assert!(check(AttrType::MaxOccurs, "unbounded", XsdVersion::V1_0).is_none());
        assert!(check(AttrType::MaxOccurs, "3", XsdVersion::V1_0).is_none());
        assert!(check(AttrType::MaxOccurs, "-1", XsdVersion::V1_0).is_some());
        assert!(check(AttrType::PositiveInteger, "0", XsdVersion::V1_0).is_some());
    }
}
