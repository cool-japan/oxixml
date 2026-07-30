//! Simple case mappings and Unicode case folding.
//!
//! Two related but distinct operations live here:
//!
//! * **Simple case mapping** — the one-to-one
//!   [`simple_uppercase`] / [`simple_lowercase`] / [`simple_titlecase`]
//!   mappings taken from fields 12–14 of `UnicodeData.txt`. Each maps a
//!   character to a single character.
//! * **Case folding** — [`simple_fold`] and [`fold_str`], from
//!   `CaseFolding.txt`, used for caseless matching. [`simple_fold`] applies the
//!   `C` and `S` (common and simple) mappings and stays one-to-one, while
//!   [`fold_str`] applies the `C` and `F` (common and full) mappings, which may
//!   expand one character into several (for example `ß` folds to `ss`).
//!
//! The locale- and context-sensitive full case *mappings* of
//! `SpecialCasing.txt` (for example the Turkic dotless `i`, or German `ß` →
//! `SS` uppercasing) are **out of scope** for this crate; only the
//! locale-independent default folding is provided.

use crate::tables::folding::{FULL_FOLD, SIMPLE_FOLD};
use crate::tables::simple_case::{SIMPLE_LOWERCASE, SIMPLE_TITLECASE, SIMPLE_UPPERCASE};

/// Binary-searches a sorted `(char, char)` mapping table, returning the mapped
/// value or `key` itself when the table has no entry.
fn map_single(table: &[(char, char)], key: char) -> char {
    match table.binary_search_by(|&(from, _)| from.cmp(&key)) {
        Ok(i) => table[i].1,
        Err(_) => key,
    }
}

/// Returns the simple uppercase mapping of `c`, or `c` itself if it has none.
///
/// This is a one-to-one mapping (`UnicodeData.txt` field 12) and does **not**
/// perform the full uppercasing of `SpecialCasing.txt` (so `ß` maps to itself,
/// not to `SS`).
///
/// # Examples
///
/// ```
/// use oxixml_unicode::case::simple_uppercase;
///
/// assert_eq!(simple_uppercase('a'), 'A');
/// assert_eq!(simple_uppercase('é'), 'É');
/// assert_eq!(simple_uppercase('5'), '5');
/// ```
#[must_use]
pub fn simple_uppercase(c: char) -> char {
    map_single(SIMPLE_UPPERCASE, c)
}

/// Returns the simple lowercase mapping of `c`, or `c` itself if it has none.
///
/// This is a one-to-one mapping (`UnicodeData.txt` field 13).
///
/// # Examples
///
/// ```
/// use oxixml_unicode::case::simple_lowercase;
///
/// assert_eq!(simple_lowercase('A'), 'a');
/// assert_eq!(simple_lowercase('É'), 'é');
/// assert_eq!(simple_lowercase('5'), '5');
/// ```
#[must_use]
pub fn simple_lowercase(c: char) -> char {
    map_single(SIMPLE_LOWERCASE, c)
}

/// Returns the simple titlecase mapping of `c`, or `c` itself if it has none.
///
/// This is a one-to-one mapping (`UnicodeData.txt` field 14); it differs from
/// [`simple_uppercase`] only for the handful of digraph characters such as
/// `ǳ` (`U+01F3`).
///
/// # Examples
///
/// ```
/// use oxixml_unicode::case::simple_titlecase;
///
/// assert_eq!(simple_titlecase('a'), 'A');
/// assert_eq!(simple_titlecase('\u{01F3}'), '\u{01F2}'); // ǳ -> ǲ
/// ```
#[must_use]
pub fn simple_titlecase(c: char) -> char {
    map_single(SIMPLE_TITLECASE, c)
}

/// Returns the simple case fold of `c`, or `c` itself if it has none.
///
/// Simple folding (`CaseFolding.txt` statuses `C` and `S`) is one-to-one and is
/// used for caseless comparison when preserving string length matters.
///
/// # Examples
///
/// ```
/// use oxixml_unicode::case::simple_fold;
///
/// assert_eq!(simple_fold('A'), 'a');
/// assert_eq!(simple_fold('Σ'), 'σ');
/// assert_eq!(simple_fold('ẞ'), 'ß'); // capital sharp s -> sharp s (simple)
/// assert_eq!(simple_fold('5'), '5');
/// ```
#[must_use]
pub fn simple_fold(c: char) -> char {
    map_single(SIMPLE_FOLD, c)
}

/// Returns the full case fold of a single character as a slice of characters,
/// or `None` if the character folds to itself.
fn full_fold_char(c: char) -> Option<&'static [char]> {
    match FULL_FOLD.binary_search_by(|&(from, _)| from.cmp(&c)) {
        Ok(i) => Some(FULL_FOLD[i].1),
        Err(_) => None,
    }
}

/// Returns the full case fold of `s`, for locale-independent caseless string
/// comparison.
///
/// Full folding (`CaseFolding.txt` statuses `C` and `F`) may lengthen the
/// string: `ß` folds to `ss`, and `ﬁ` (`U+FB01`) folds to `fi`. Two strings are
/// *caselessly equal* (the default, non-canonical form) when their
/// [`fold_str`] results are equal.
///
/// # Examples
///
/// ```
/// use oxixml_unicode::case::fold_str;
///
/// assert_eq!(fold_str("HELLO"), "hello");
/// assert_eq!(fold_str("Straße"), "strasse");
/// assert_eq!(fold_str("ﬁle"), "file"); // U+FB01 ligature
/// assert_eq!(fold_str("HELLO"), fold_str("hello"));
/// ```
#[must_use]
pub fn fold_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match full_fold_char(c) {
            Some(mapping) => out.extend(mapping.iter().copied()),
            None => out.push(c),
        }
    }
    out
}
