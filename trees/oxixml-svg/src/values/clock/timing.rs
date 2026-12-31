//! The timing specifiers of `begin` and `end`. Their grammar is in the
//! documentation of [`crate::values::clock`], which re-exports them.

use std::fmt::{self, Write as _};

use super::{SignedClockValue, shift_offset};
use crate::error::ValueError;
use crate::values::lex::is_wsp;

/// Which edge of a referenced element's timeline a
/// [`TimingSpecifier::Syncbase`] synchronizes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncbaseEdge {
    /// Synchronizes with the referenced element's begin.
    Begin,
    /// Synchronizes with the referenced element's end.
    End,
}

impl fmt::Display for SyncbaseEdge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Begin => "begin",
            Self::End => "end",
        })
    }
}

/// One item of a `begin` or `end` attribute's semicolon-separated value
/// list — the `begin-value`/`end-value` grammar specification catalog
/// §3.13 gives, which the two attributes share structurally.
///
/// See the [module documentation](crate::values::clock) for how the `id.begin` /
/// `id.end` / `id.repeat(n)` / `id.event` forms are told apart.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum TimingSpecifier {
    /// A plain, optionally signed offset from the document's (or
    /// containing time container's) begin: `"5s"`, `"+5s"`, `"-2s"`.
    Offset(SignedClockValue),
    /// A reference to another element's begin or end, optionally offset:
    /// `"otherElement.begin"`, `"otherElement.end+2s"`.
    Syncbase {
        /// The referenced element's id.
        id: Box<str>,
        /// Which of the referenced element's instance times this
        /// synchronizes with.
        edge: SyncbaseEdge,
        /// An offset applied after the synchronization point, if any.
        offset: Option<SignedClockValue>,
    },
    /// An event-based time, optionally scoped to a specific element and
    /// optionally offset: `"click"`, `"otherElement.load"`, `"click+2s"`.
    Event {
        /// The element the event must occur on, or [`None`] for the
        /// element the timed attribute itself belongs to.
        id: Option<Box<str>>,
        /// The event name, validated only loosely — see the [module
        /// documentation](crate::values::clock).
        event: Box<str>,
        /// An offset applied after the event fires, if any.
        offset: Option<SignedClockValue>,
    },
    /// A repeat event of a (possibly implicit) element's timed animation:
    /// `"repeat(2)"`, `"otherElement.repeat(3)+1s"`.
    Repeat {
        /// The element whose repeat event this is, or [`None`] for the
        /// element the timed attribute itself belongs to.
        id: Option<Box<str>>,
        /// Which repeat iteration triggers this time.
        iteration: u32,
        /// An offset applied after the repeat fires, if any.
        offset: Option<SignedClockValue>,
    },
    /// An access-key time: `"accessKey(a)"`, optionally offset.
    AccessKey {
        /// The access key character.
        key: char,
        /// An offset applied after the key is pressed, if any.
        offset: Option<SignedClockValue>,
    },
    /// A wall-clock time, `"wallclock(...)"`: the parenthesized payload,
    /// preserved verbatim rather than parsed as an ISO 8601 date-time —
    /// see the [module documentation](crate::values::clock) for why that is deferred.
    Wallclock(Box<str>),
    /// `"indefinite"`: unresolved until something else (e.g. a
    /// `beginElement()` call) resolves it.
    Indefinite,
}

/// Strips `prefix` from the start of `text` and finds the first `)` in
/// what remains, returning `(payload, remainder-after-the-close-paren)`.
/// Neither `wallclock(...)`'s nor `repeat(...)`'s payload can itself contain
/// a `)`, so a first-match, non-nesting search is exact for both.
fn strip_call<'a>(text: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    text.strip_prefix(prefix)?.split_once(')')
}

/// The characters of `text` that no backslash escapes, with their positions.
fn unescaped(text: &str) -> impl Iterator<Item = (usize, char)> {
    let mut is_escaped = false;
    text.char_indices().filter(move |&(_, c)| {
        let is_plain = !is_escaped && c != '\\';
        is_escaped = !is_escaped && c == '\\';
        is_plain
    })
}

/// The position of the last character of `text` that `wanted` accepts and
/// that no backslash escapes.
fn last_unescaped(text: &str, wanted: impl Fn(char) -> bool) -> Option<usize> {
    unescaped(text)
        .filter(|&(_, c)| wanted(c))
        .last()
        .map(|(at, _)| at)
}

/// Takes the backslashes out of `text`, each of which stands for the
/// character after it. `position` is the offset of `text` in the input.
fn unescape(text: &str, position: usize) -> Result<Box<str>, ValueError> {
    if !text.contains('\\') {
        return Ok(text.into());
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
        } else if let Some(escaped) = chars.next() {
            out.push(escaped);
        } else {
            return Err(ValueError::UnexpectedEnd {
                offset: position + text.len(),
            });
        }
    }
    Ok(out.into_boxed_str())
}

/// Splits `S? ("+"|"-") S? Clock-value` off the end of `text`.
///
/// The sign is the last one that is not escaped, and what follows it has to
/// be a whole clock value. So the hyphen of `my-id.end` separates nothing,
/// and that of `end-2s` does.
fn split_offset(text: &str) -> (&str, Option<SignedClockValue>) {
    let split = last_unescaped(text, |c| matches!(c, '+' | '-'))
        .and_then(|at| Some((&text[..at], SignedClockValue::parse(&text[at..]).ok()?)));
    match split {
        Some((head, offset)) => (head.trim_end_matches(is_wsp), Some(offset)),
        None => (text, None),
    }
}

/// Reads `text` as an event name: ASCII letters, digits, `_`, and any
/// character that a backslash escapes. `position` is the offset of `text` in
/// the input.
///
/// A digit cannot stand first, so that `5sec` is a wrong clock value and not
/// an event.
fn parse_event_name(text: &str, position: usize) -> Result<Box<str>, ValueError> {
    let Some(first) = text.chars().next() else {
        return Err(ValueError::OutOfRange {
            offset: position,
            what: "event name must not be empty",
        });
    };
    if first.is_ascii_digit() {
        return Err(ValueError::UnexpectedChar {
            offset: position,
            found: first,
        });
    }
    for (at, c) in unescaped(text) {
        if !(c.is_ascii_alphanumeric() || c == '_') {
            // After a sign it is the offset that is wrong, not the name.
            let error = match SignedClockValue::parse(&text[at..]) {
                Err(error) if matches!(c, '+' | '-') => error,
                _ => ValueError::UnexpectedChar {
                    offset: 0,
                    found: c,
                },
            };
            return Err(shift_offset(error, position + at));
        }
    }
    unescape(text, position)
}

/// Reads `text` as the id before the `.`, which stands at the start of the
/// input. Any character may stand in it but white space, unless a backslash
/// escapes that too.
fn parse_id(text: &str) -> Result<Box<str>, ValueError> {
    if text.is_empty() {
        return Err(ValueError::OutOfRange {
            offset: 0,
            what: "a syncbase, repeat, or event reference needs a non-empty id before the '.'",
        });
    }
    if let Some((offset, found)) = unescaped(text).find(|&(_, c)| is_wsp(c)) {
        return Err(ValueError::UnexpectedChar { offset, found });
    }
    unescape(text, 0)
}

/// Parses `payload` (the text between `repeat(` and `)`) as the iteration
/// number a [`TimingSpecifier::Repeat`] fires on.
fn parse_repeat_iteration(payload: &str, offset: usize) -> Result<u32, ValueError> {
    if payload.is_empty() || !payload.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ValueError::InvalidNumber { offset });
    }
    payload.parse::<u32>().map_err(|_| ValueError::OutOfRange {
        offset,
        what: "repeat() iteration must fit in a 32-bit unsigned integer",
    })
}

impl TimingSpecifier {
    /// Parses one item of a `begin` or `end` attribute's value list — not
    /// the whole semicolon-separated list; see [`parse_timing_list`] for
    /// that. Surrounding white space is allowed.
    ///
    /// ```
    /// use oxixml_svg::values::clock::{SyncbaseEdge, TimingSpecifier};
    ///
    /// assert_eq!(TimingSpecifier::parse("indefinite"), Ok(TimingSpecifier::Indefinite));
    /// assert!(matches!(
    ///     TimingSpecifier::parse("click").expect("valid"),
    ///     TimingSpecifier::Event { id: None, .. }
    /// ));
    /// let syncbase = TimingSpecifier::parse("box1.end+2s").expect("valid");
    /// match syncbase {
    ///     TimingSpecifier::Syncbase { id, edge, offset } => {
    ///         assert_eq!(&*id, "box1");
    ///         assert_eq!(edge, SyncbaseEdge::End);
    ///         assert_eq!(offset.expect("has an offset").as_seconds(), 2.0);
    ///     }
    ///     other => panic!("expected a Syncbase, got {other:?}"),
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a [`ValueError`] if `input` (after trimming white space) is
    /// empty or does not match any alternative of the `begin-value`
    /// grammar.
    pub fn parse(input: &str) -> Result<Self, ValueError> {
        let leading = input.len() - input.trim_start_matches(is_wsp).len();
        let text = input.trim_matches(is_wsp);
        if text.is_empty() {
            return Err(ValueError::Empty);
        }
        if text == "indefinite" {
            return Ok(Self::Indefinite);
        }
        // What starts like a number is an offset, before any `.` in it is
        // taken for the one after an id. The exception is an id that starts
        // with a digit, which is no XML name but is written.
        let is_signed = text.starts_with(['+', '-']);
        let not_an_offset = if is_signed || text.starts_with(|c: char| c.is_ascii_digit()) {
            match SignedClockValue::parse(text) {
                Ok(offset) => return Ok(Self::Offset(offset)),
                Err(error) if is_signed => return Err(shift_offset(error, leading)),
                Err(error) => Some(error),
            }
        } else {
            None
        };
        Self::parse_reference(text)
            .map_err(|error| shift_offset(not_an_offset.unwrap_or(error), leading))
    }

    /// Every form but `offset-value` and `indefinite`. `text` has no white
    /// space around it.
    fn parse_reference(text: &str) -> Result<Self, ValueError> {
        const WALLCLOCK: &str = "wallclock(";
        const ACCESS_KEY: &str = "accessKey(";
        const REPEAT: &str = "repeat(";

        if let Some((payload, remainder)) = strip_call(text, WALLCLOCK) {
            if !remainder.is_empty() {
                return Err(ValueError::TrailingData {
                    offset: text.len() - remainder.len(),
                });
            }
            if payload.is_empty() {
                return Err(ValueError::OutOfRange {
                    offset: WALLCLOCK.len(),
                    what: "wallclock() requires a date-time payload",
                });
            }
            return Ok(Self::Wallclock(payload.into()));
        }

        let (head, offset) = split_offset(text);
        if let Some(call) = head.strip_prefix(ACCESS_KEY) {
            // The key is whatever stands first, a `)` or a `;` too.
            let mut chars = call.chars();
            return match (chars.next(), chars.as_str()) {
                (Some(key), ")") => Ok(Self::AccessKey { key, offset }),
                (Some(_), rest) if rest.starts_with(')') => Err(ValueError::TrailingData {
                    offset: text.len() - rest.len() + 1,
                }),
                _ => Err(ValueError::OutOfRange {
                    offset: ACCESS_KEY.len(),
                    what: "accessKey() requires exactly one character",
                }),
            };
        }

        let (id, suffix, position) = match last_unescaped(head, |c| c == '.') {
            Some(dot) => (Some(parse_id(&head[..dot])?), &head[dot + 1..], dot + 1),
            None => (None, head, 0),
        };
        let edge = match suffix {
            "begin" => Some(SyncbaseEdge::Begin),
            "end" => Some(SyncbaseEdge::End),
            _ => None,
        };
        match (id, edge) {
            (Some(id), Some(edge)) => Ok(Self::Syncbase { id, edge, offset }),
            (id, _) => {
                if let Some((payload, remainder)) = strip_call(suffix, REPEAT) {
                    let iteration = parse_repeat_iteration(payload, position + REPEAT.len())?;
                    if let Some(found) = remainder.chars().next() {
                        return Err(ValueError::UnexpectedChar {
                            offset: position + suffix.len() - remainder.len(),
                            found,
                        });
                    }
                    return Ok(Self::Repeat {
                        id,
                        iteration,
                        offset,
                    });
                }
                let event = parse_event_name(suffix, position)?;
                Ok(Self::Event { id, event, offset })
            }
        }
    }
}

/// Writes `offset` as a signed suffix (`"+5s"` or `"-2s"`) when present, or
/// nothing at all when `None`. Unlike a top-level [`SignedClockValue`]
/// [`Display`](fmt::Display), the sign is **never** omitted for a positive
/// value here, because an offset suffix's sign is not optional in the
/// grammar it appears in (`(("+"|"-") Clock-value)?` — the whole suffix is
/// optional, but a sign is mandatory whenever the suffix is present).
fn write_offset_suffix(
    f: &mut fmt::Formatter<'_>,
    offset: Option<&SignedClockValue>,
) -> fmt::Result {
    match offset {
        Some(offset) if offset.is_negative() => write!(f, "{offset}"),
        Some(offset) => write!(f, "+{offset}"),
        None => Ok(()),
    }
}

/// Writes `text` with a backslash before each character that `special`
/// accepts, and before a backslash.
fn write_escaped(
    f: &mut fmt::Formatter<'_>,
    text: &str,
    special: impl Fn(char) -> bool,
) -> fmt::Result {
    for c in text.chars() {
        if c == '\\' || special(c) {
            f.write_char('\\')?;
        }
        f.write_char(c)?;
    }
    Ok(())
}

/// Writes `id` and the dot after it.
fn write_id(f: &mut fmt::Formatter<'_>, id: &str) -> fmt::Result {
    if id.starts_with(['+', '-']) || id.starts_with("accessKey(") || id.starts_with("wallclock(") {
        f.write_char('\\')?;
    }
    write_escaped(f, id, is_wsp)?;
    f.write_char('.')
}

impl fmt::Display for TimingSpecifier {
    /// Writes a backslash only where the text would otherwise be read as
    /// something else: `my-id.end` stays as it is, an event whose name is
    /// `begin` becomes `a.\begin`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offset(signed) => write!(f, "{signed}"),
            Self::Syncbase { id, edge, offset } => {
                write_id(f, id)?;
                write!(f, "{edge}")?;
                write_offset_suffix(f, offset.as_ref())
            }
            Self::Event { id, event, offset } => {
                let is_keyword = if let Some(id) = id {
                    write_id(f, id)?;
                    matches!(&**event, "begin" | "end")
                } else {
                    &**event == "indefinite"
                };
                if is_keyword || event.starts_with(|c: char| c.is_ascii_digit()) {
                    f.write_char('\\')?;
                }
                write_escaped(f, event, |c| !(c.is_ascii_alphanumeric() || c == '_'))?;
                write_offset_suffix(f, offset.as_ref())
            }
            Self::Repeat {
                id,
                iteration,
                offset,
            } => {
                if let Some(id) = id {
                    write_id(f, id)?;
                }
                write!(f, "repeat({iteration})")?;
                write_offset_suffix(f, offset.as_ref())
            }
            Self::AccessKey { key, offset } => {
                write!(f, "accessKey({key})")?;
                write_offset_suffix(f, offset.as_ref())
            }
            Self::Wallclock(payload) => write!(f, "wallclock({payload})"),
            Self::Indefinite => f.write_str("indefinite"),
        }
    }
}

/// Parses a whole `begin` or `end` attribute value: a semicolon-separated
/// list of [`TimingSpecifier`]s (`end` reuses the identical grammar `begin`
/// uses). White space around each item is trimmed before that item is
/// parsed. The list must have at least one item — an empty (or
/// white-space-only) item, including the whole input being blank, is an
/// error, matching the grammar (`begin-value-list` has no "empty list"
/// production, unlike, say, [`crate::style::attr::parse_style_attribute`]'s
/// declaration list).
///
/// ```
/// use oxixml_svg::values::clock::{TimingSpecifier, parse_timing_list};
///
/// let specifiers = parse_timing_list("0s; click; box1.end+2s").expect("valid list");
/// assert_eq!(specifiers.len(), 3);
/// assert!(matches!(specifiers[0], TimingSpecifier::Offset(_)));
/// assert!(matches!(specifiers[1], TimingSpecifier::Event { id: None, .. }));
/// assert!(matches!(specifiers[2], TimingSpecifier::Syncbase { .. }));
/// ```
///
/// # Errors
///
/// Returns the first item's [`ValueError`] (with an offset into the whole
/// `input`, not just that item) if any item is empty or fails to parse.
pub fn parse_timing_list(input: &str) -> Result<Vec<TimingSpecifier>, ValueError> {
    let mut specifiers = Vec::new();
    let mut start = 0;
    loop {
        let rest = &input[start..];
        let end = item_len(rest);
        let specifier =
            TimingSpecifier::parse(&rest[..end]).map_err(|error| shift_offset(error, start))?;
        specifiers.push(specifier);
        if end == rest.len() {
            return Ok(specifiers);
        }
        start += end + 1;
    }
}

/// The length of the first item of `list`, up to the `;` after it. The one in
/// `accessKey(;)` is a key.
fn item_len(list: &str) -> usize {
    let blank = list.len() - list.trim_start_matches(is_wsp).len();
    let key = list[blank..]
        .strip_prefix("accessKey(")
        .and_then(|call| call.chars().next().map(|key| (call, key.len_utf8())))
        .map_or(0, |(call, key)| list.len() - call.len() + key);
    list[key..].find(';').map_or(list.len(), |at| key + at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_specifier_parses_offset_forms() {
        for (input, expected) in [("5s", 5.0), ("+5s", 5.0), ("-2s", -2.0)] {
            match TimingSpecifier::parse(input).unwrap_or_else(|e| panic!("{input:?}: {e}")) {
                TimingSpecifier::Offset(signed) => {
                    assert_eq!(signed.as_seconds(), expected, "input {input:?}");
                }
                other => panic!("input {input:?}: expected Offset, got {other:?}"),
            }
        }
    }

    #[test]
    fn timing_specifier_indefinite_wins_over_an_event_named_indefinite() {
        assert_eq!(
            TimingSpecifier::parse("indefinite"),
            Ok(TimingSpecifier::Indefinite)
        );
    }

    #[test]
    fn timing_specifier_parses_syncbase_forms_including_the_hyphen_offset_trap() {
        let cases = [
            ("box1.begin", SyncbaseEdge::Begin, None),
            ("box1.end", SyncbaseEdge::End, None),
            ("box1.begin+5s", SyncbaseEdge::Begin, Some(5.0)),
            // The classic trap: `keyword()`-style scanning that includes
            // hyphens would misread "end-2s" as one token. This must
            // parse as edge `End` with a `-2s` offset.
            ("box1.end-2s", SyncbaseEdge::End, Some(-2.0)),
        ];
        for (input, expected_edge, expected_offset) in cases {
            match TimingSpecifier::parse(input).unwrap_or_else(|e| panic!("{input:?}: {e}")) {
                TimingSpecifier::Syncbase { id, edge, offset } => {
                    assert_eq!(&*id, "box1", "input {input:?}");
                    assert_eq!(edge, expected_edge, "input {input:?}");
                    assert_eq!(
                        offset.map(|o| o.as_seconds()),
                        expected_offset,
                        "input {input:?}"
                    );
                }
                other => panic!("input {input:?}: expected Syncbase, got {other:?}"),
            }
        }
    }

    #[test]
    fn timing_specifier_parses_event_forms_bare_and_scoped() {
        assert_eq!(
            TimingSpecifier::parse("click"),
            Ok(TimingSpecifier::Event {
                id: None,
                event: "click".into(),
                offset: None,
            })
        );
        assert_eq!(
            TimingSpecifier::parse("box1.load"),
            Ok(TimingSpecifier::Event {
                id: Some("box1".into()),
                event: "load".into(),
                offset: None,
            })
        );
        match TimingSpecifier::parse("click+2s").expect("valid") {
            TimingSpecifier::Event {
                id: None,
                event,
                offset,
            } => {
                assert_eq!(&*event, "click");
                assert_eq!(offset.expect("has an offset").as_seconds(), 2.0);
            }
            other => panic!("expected Event, got {other:?}"),
        }
    }

    #[test]
    fn timing_specifier_parses_repeat_forms_bare_and_scoped() {
        assert_eq!(
            TimingSpecifier::parse("repeat(2)"),
            Ok(TimingSpecifier::Repeat {
                id: None,
                iteration: 2,
                offset: None,
            })
        );
        assert_eq!(
            TimingSpecifier::parse("box1.repeat(4)"),
            Ok(TimingSpecifier::Repeat {
                id: Some("box1".into()),
                iteration: 4,
                offset: None,
            })
        );
        match TimingSpecifier::parse("repeat(3)+1s").expect("valid") {
            TimingSpecifier::Repeat {
                id: None,
                iteration: 3,
                offset,
            } => {
                assert_eq!(offset.expect("has an offset").as_seconds(), 1.0);
            }
            other => panic!("expected Repeat, got {other:?}"),
        }
    }

    #[test]
    fn timing_specifier_a_bare_repeat_suffix_without_parens_is_an_event_not_a_repeat() {
        assert_eq!(
            TimingSpecifier::parse("box1.repeat"),
            Ok(TimingSpecifier::Event {
                id: Some("box1".into()),
                event: "repeat".into(),
                offset: None,
            }),
            "no '(' means this is the event named \"repeat\", not a repeat-value"
        );
    }

    #[test]
    fn timing_specifier_splits_a_dotted_id_at_the_last_dot() {
        assert_eq!(
            TimingSpecifier::parse("a.b.begin"),
            Ok(TimingSpecifier::Syncbase {
                id: "a.b".into(),
                edge: SyncbaseEdge::Begin,
                offset: None,
            })
        );
    }

    #[test]
    fn timing_specifier_parses_access_key_forms() {
        assert_eq!(
            TimingSpecifier::parse("accessKey(a)"),
            Ok(TimingSpecifier::AccessKey {
                key: 'a',
                offset: None,
            })
        );
        assert_eq!(
            TimingSpecifier::parse("accessKey(\u{e9})"),
            Ok(TimingSpecifier::AccessKey {
                key: '\u{e9}',
                offset: None,
            }),
            "a single non-ASCII character is still exactly one character"
        );
        match TimingSpecifier::parse("accessKey(b)+1s").expect("valid") {
            TimingSpecifier::AccessKey { key: 'b', offset } => {
                assert_eq!(offset.expect("has an offset").as_seconds(), 1.0);
            }
            other => panic!("expected AccessKey, got {other:?}"),
        }
    }

    #[test]
    fn timing_specifier_parses_wallclock_preserving_the_raw_payload() {
        assert_eq!(
            TimingSpecifier::parse("wallclock(20040101T000000Z)"),
            Ok(TimingSpecifier::Wallclock("20040101T000000Z".into()))
        );
    }

    #[test]
    fn timing_specifier_rejects_empty_input() {
        assert_eq!(TimingSpecifier::parse(""), Err(ValueError::Empty));
        assert_eq!(TimingSpecifier::parse("   "), Err(ValueError::Empty));
    }

    #[test]
    fn timing_specifier_rejects_malformed_wallclock_and_access_key_payloads() {
        assert!(matches!(
            TimingSpecifier::parse("wallclock()"),
            Err(ValueError::OutOfRange { .. })
        ));
        assert!(matches!(
            TimingSpecifier::parse("wallclock(x)y"),
            Err(ValueError::TrailingData { .. })
        ));
        assert!(matches!(
            TimingSpecifier::parse("accessKey()"),
            Err(ValueError::OutOfRange { .. })
        ));
        assert!(matches!(
            TimingSpecifier::parse("accessKey(ab)"),
            Err(ValueError::OutOfRange { .. })
        ));
    }

    #[test]
    fn timing_specifier_rejects_an_empty_id_or_empty_suffix_around_the_dot() {
        assert!(
            TimingSpecifier::parse(".begin").is_err(),
            "empty id before the dot"
        );
        assert!(
            TimingSpecifier::parse("box1.").is_err(),
            "empty suffix after the dot"
        );
    }

    #[test]
    fn timing_specifier_rejects_bad_repeat_iterations() {
        assert!(matches!(
            TimingSpecifier::parse("repeat(x)"),
            Err(ValueError::InvalidNumber { .. })
        ));
        assert!(matches!(
            TimingSpecifier::parse("repeat(99999999999)"),
            Err(ValueError::OutOfRange { .. })
        ));
    }

    #[test]
    fn timing_specifier_rejects_a_token_starting_with_an_unusable_character() {
        assert!(matches!(
            TimingSpecifier::parse("@foo"),
            Err(ValueError::UnexpectedChar { found: '@', .. })
        ));
    }

    #[test]
    fn timing_specifier_display_round_trips_through_reparse() {
        for input in [
            "indefinite",
            "5s",
            "-2s",
            "box1.begin",
            "box1.end-2s",
            "click",
            "click+2s",
            "box1.load",
            "repeat(2)",
            "box1.repeat(4)+1s",
            "accessKey(a)",
            "wallclock(20040101T000000Z)",
        ] {
            let original =
                TimingSpecifier::parse(input).unwrap_or_else(|e| panic!("{input:?}: {e}"));
            let rendered = original.to_string();
            let reparsed = TimingSpecifier::parse(&rendered)
                .unwrap_or_else(|e| panic!("re-parsing {rendered:?} (from {input:?}) failed: {e}"));
            assert_eq!(
                reparsed, original,
                "input {input:?} rendered as {rendered:?}"
            );
        }
    }

    #[test]
    fn parse_timing_list_parses_a_realistic_multi_item_list() {
        let specifiers = parse_timing_list("0s; click; box1.end+2s").expect("valid list");
        assert_eq!(specifiers.len(), 3);
        assert!(matches!(specifiers[0], TimingSpecifier::Offset(_)));
        assert!(matches!(
            specifiers[1],
            TimingSpecifier::Event { id: None, .. }
        ));
        assert!(matches!(specifiers[2], TimingSpecifier::Syncbase { .. }));
    }

    #[test]
    fn parse_timing_list_trims_white_space_around_each_item() {
        let specifiers = parse_timing_list(" click ; load ").expect("valid list");
        assert_eq!(specifiers.len(), 2);
        assert_eq!(
            specifiers[0],
            TimingSpecifier::Event {
                id: None,
                event: "click".into(),
                offset: None,
            }
        );
    }

    #[test]
    fn parse_timing_list_rejects_an_empty_list_or_a_blank_item() {
        assert_eq!(parse_timing_list(""), Err(ValueError::Empty));
        assert_eq!(parse_timing_list("click;;load"), Err(ValueError::Empty));
    }

    #[test]
    fn parse_timing_list_reports_an_error_offset_into_the_whole_list_not_just_the_item() {
        // "click; bad@id; load": the second item is " bad@id" (offset 6
        // within the whole list); within that item, '@' is at relative
        // offset 4, so the shifted offset must be 10.
        assert_eq!(
            parse_timing_list("click; bad@id; load"),
            Err(ValueError::UnexpectedChar {
                offset: 10,
                found: '@',
            })
        );
    }

    fn offset_seconds(input: &str) -> Option<f64> {
        match TimingSpecifier::parse(input).unwrap_or_else(|e| panic!("{input:?}: {e}")) {
            TimingSpecifier::Syncbase { offset, .. }
            | TimingSpecifier::Event { offset, .. }
            | TimingSpecifier::Repeat { offset, .. }
            | TimingSpecifier::AccessKey { offset, .. } => offset.map(|o| o.as_seconds()),
            other => panic!("{input:?}: no form with an offset: {other:?}"),
        }
    }

    #[test]
    fn white_space_may_stand_on_both_sides_of_the_sign() {
        for (input, seconds) in [
            ("a.begin + 1s", 1.0),
            ("a.begin +1s", 1.0),
            ("a.begin+ 1s", 1.0),
            ("a.end\t-\n2s", -2.0),
            ("click + 00:03", 3.0),
            ("a.click - 1.5s", -1.5),
            ("repeat(2) + 1s", 1.0),
            ("a.repeat(2) - 1min", -60.0),
            ("accessKey(a) + 1s", 1.0),
        ] {
            assert_eq!(offset_seconds(input), Some(seconds), "{input:?}");
        }
        for (input, seconds) in [("+ 5s", 5.0), ("- 5s", -5.0)] {
            assert!(
                matches!(
                    TimingSpecifier::parse(input),
                    Ok(TimingSpecifier::Offset(offset)) if offset.as_seconds() == seconds
                ),
                "{input:?}"
            );
        }
    }

    #[test]
    fn a_sign_without_a_clock_value_is_an_error() {
        for input in [
            "a.begin +",
            "a.begin + ",
            "a.begin + x",
            "a.begin + 1 s",
            "a.begin 1s",
            "a.begin ++ 1s",
            "a.begin + 1s + 2s",
            "click + 1x",
            "click 1s",
            "+",
            "wallclock(2004-01-01) + 1s",
            "accessKey(a) 1s",
            "accessKey(a)b",
            "repeat(2)x",
        ] {
            assert!(TimingSpecifier::parse(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn a_sign_that_starts_no_offset_is_reported_with_the_error_of_the_clock_value() {
        assert_eq!(
            TimingSpecifier::parse("click+5x"),
            Err(ValueError::TrailingData { offset: 7 })
        );
    }

    #[test]
    fn the_dot_of_a_clock_value_is_not_the_one_after_an_id() {
        for (input, seconds) in [("0.5s", 0.5), ("+1.25s", 1.25), ("-00:01.5", -1.5)] {
            assert!(
                matches!(
                    TimingSpecifier::parse(input),
                    Ok(TimingSpecifier::Offset(offset)) if offset.as_seconds() == seconds
                ),
                "{input:?}"
            );
        }
        assert_eq!(
            TimingSpecifier::parse("a.begin+1.5s")
                .expect("valid")
                .to_string(),
            "a.begin+1.5s"
        );
        assert!(matches!(
            TimingSpecifier::parse("click+1.5s"),
            Ok(TimingSpecifier::Event { id: None, event, .. }) if &*event == "click"
        ));
        assert!(matches!(
            TimingSpecifier::parse("1box.begin"),
            Ok(TimingSpecifier::Syncbase { id, .. }) if &*id == "1box"
        ));
    }

    #[test]
    fn an_id_has_no_white_space() {
        for (input, offset) in [
            ("a.end a.end", 5),
            ("a.end - 2s a.end - 2s", 5),
            ("click a.click", 5),
            ("a .end", 1),
        ] {
            assert_eq!(
                TimingSpecifier::parse(input),
                Err(ValueError::UnexpectedChar { offset, found: ' ' }),
                "{input:?}"
            );
        }
        assert!(TimingSpecifier::parse("a. end").is_err());
    }

    #[test]
    fn a_wrong_clock_value_is_not_an_event() {
        for (input, offset) in [
            ("5sec", 2),
            ("1.5sec", 4),
            ("-5sec", 3),
            ("2 + 1s", 1),
            ("2s2", 2),
            ("5.5.5", 3),
        ] {
            assert_eq!(
                TimingSpecifier::parse(input),
                Err(ValueError::TrailingData { offset }),
                "{input:?}"
            );
        }
        for input in ["-a.end", "-a.end - 2s", "+a.click"] {
            assert!(TimingSpecifier::parse(input).is_err(), "{input:?}");
        }
        assert_eq!(
            TimingSpecifier::parse("a.5sec"),
            Err(ValueError::UnexpectedChar {
                offset: 2,
                found: '5',
            })
        );
    }

    #[test]
    fn a_hyphen_in_an_id_needs_no_escape_but_may_have_one() {
        for input in ["my-id.end", "my\\-id.end"] {
            assert_eq!(
                TimingSpecifier::parse(input),
                Ok(TimingSpecifier::Syncbase {
                    id: "my-id".into(),
                    edge: SyncbaseEdge::End,
                    offset: None,
                }),
                "{input:?}"
            );
        }
        for input in [
            "my-id.end - 1.5s",
            "my\\-id.end-1.5s",
            "item-1.click - 1.5s",
        ] {
            assert_eq!(offset_seconds(input), Some(-1.5), "{input:?}");
        }
    }

    #[test]
    fn a_backslash_takes_the_meaning_from_the_next_character() {
        for (input, id, event) in [
            ("a\\.b.click", Some("a.b"), "click"),
            ("a.\\begin", Some("a"), "begin"),
            ("\\indefinite", None, "indefinite"),
            ("a.my\\-event", Some("a"), "my-event"),
            ("a.b\\.c", Some("a"), "b.c"),
            ("a-5.\\5", Some("a-5"), "5"),
            ("\\-a.click", Some("-a"), "click"),
            ("1.\\5s", Some("1"), "5s"),
            ("\\5sec", None, "5sec"),
            ("\\accessKey(a.b", Some("accessKey(a"), "b"),
            ("\\ a\\ b.c", Some(" a b"), "c"),
        ] {
            let parsed = TimingSpecifier::parse(input).unwrap_or_else(|e| panic!("{input:?}: {e}"));
            assert_eq!(
                parsed,
                TimingSpecifier::Event {
                    id: id.map(Into::into),
                    event: event.into(),
                    offset: None,
                },
                "{input:?}"
            );
            assert_eq!(
                TimingSpecifier::parse(&parsed.to_string()),
                Ok(parsed.clone()),
                "{parsed}"
            );
        }
        for input in ["a\\", "a.b\\", "a.my-event"] {
            assert!(TimingSpecifier::parse(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn a_wallclock_value_keeps_the_sign_of_its_time_zone() {
        assert_eq!(
            TimingSpecifier::parse("wallclock(2004-01-01T00:00:00.5-07:00)"),
            Ok(TimingSpecifier::Wallclock(
                "2004-01-01T00:00:00.5-07:00".into()
            ))
        );
    }

    #[test]
    fn an_access_key_may_be_a_separator() {
        let list = parse_timing_list("accessKey(;) + 1s; accessKey());a.begin").expect("valid");
        assert_eq!(list.len(), 3);
        for (item, wanted) in list.iter().zip([';', ')']) {
            assert!(
                matches!(item, TimingSpecifier::AccessKey { key, .. } if *key == wanted),
                "{item:?}"
            );
        }
        assert!(parse_timing_list("accessKey(;").is_err());
        assert!(parse_timing_list("accessKey(").is_err());
        assert!(parse_timing_list("accessKey(;);").is_err());
    }
}
