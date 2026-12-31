//! SMIL clock values and animation timing specifiers.
//!
//! This module covers the microsyntaxes specification catalog §3.13
//! transcribes: the `Clock-value` grammar shared by `dur`, `min`, `max`,
//! and every `begin`/`end` offset, `repeatCount`, and the `begin-value` /
//! `end-value` timing-specifier grammar that `begin` and `end` lists are
//! built from.
//!
//! # Clock values
//!
//! ```text
//! Clock-value         ::= Full-clock-value | Partial-clock-value | Timecount-value
//! Full-clock-value    ::= Hours ":" Minutes ":" Seconds ("." Fraction)?
//! Partial-clock-value ::= Minutes ":" Seconds ("." Fraction)?
//! Timecount-value     ::= Timecount ("." Fraction)? Metric?
//! Metric              ::= "h" | "min" | "s" | "ms"
//! ```
//!
//! [`ClockValue::parse`] accepts all three forms (`"01:30:05.5"`,
//! `"30:05"`, `"3.5s"`, `"90min"`, `"250ms"`, and a bare `"5"` — which the
//! grammar defines as seconds). `Hours` and `Minutes` accept any number of
//! leading digits (not just two), and `Minutes`/`Seconds` are *not*
//! range-checked against 0–59, matching the grammar's own tolerance
//! ("conventionally 2-digit but grammar doesn't hard-require it"). A
//! leading sign is **never** accepted here — only the timing grammar's
//! `offset-value` is signed (see [`SignedClockValue`]), never a bare clock
//! value.
//!
//! [`ClockValue`] stores the value's total seconds (as an `f64`, via
//! [`ClockValue::as_seconds`]) plus just enough information to
//! [`Display`](fmt::Display) it back out reasonably — which of the three
//! forms it was written in, and (for the timecount form) which metric.
//! This is **canonical re-emission, not exact round-tripping**: `"90min"`
//! re-renders as `"90min"`, but the partial form `"1:2"` (`Partial-clock-value`,
//! one minute two seconds) re-renders in full `Full-clock-value` form as
//! `"0:01:02"` — no crate policy requires byte-for-byte fidelity, only
//! that re-parsing the rendered text yields an equal value
//! (`ClockValue::parse(&v.to_string())?.as_seconds() == v.as_seconds()`,
//! up to ordinary floating-point unit-conversion rounding — converting
//! `250ms` to seconds and back to milliseconds for display is not
//! guaranteed to be bit-exact, since neither `1000.0` nor `0.001` is a
//! power of two).
//!
//! # `repeatCount` and `dur`
//!
//! [`RepeatCount::parse`] accepts `"indefinite"` or a plain `<number>`
//! (reusing [`crate::values::lex::parse_number`]) that must be strictly
//! greater than zero. [`ClockDuration::parse`] (also reachable as the free
//! function [`parse_repeat_dur`], matching the name this module's mission
//! used) accepts a [`ClockValue`], `"indefinite"`, or `"media"`.
//! `"media"` is not in the mission that commissioned this module, but is
//! in the grammar the catalog transcribes for `dur` (`Clock-value |
//! "media" | "indefinite"`); it is included here as a deliberate,
//! documented deviation toward matching the specification.
//!
//! # Timing specifiers: `begin` and `end`
//!
//! ```text
//! begin-value-list     ::= begin-value (S? ";" S? begin-value-list)?
//! begin-value          ::= offset-value | syncbase-value | event-value | repeat-value
//!                         | accessKey-value | wallclock-sync-value | "indefinite"
//! offset-value         ::= (S? ("+"|"-") S?)? Clock-value
//! syncbase-value       ::= Id-value "." ("begin"|"end") offset?
//! event-value          ::= (Id-value ".")? event-ref offset?
//! repeat-value         ::= (Id-value ".")? "repeat(" integer ")" offset?
//! accessKey-value      ::= "accessKey(" character ")" offset?
//! wallclock-sync-value ::= "wallclock(" wallclock-value ")"
//! offset               ::= S? ("+"|"-") S? Clock-value
//! ```
//!
//! (SVG 1.1 §19.2.8, SVG Animations 2.) [`TimingSpecifier::parse`] parses one
//! item of this grammar (`end` reuses the identical `begin-value-list`
//! grammar); [`parse_timing_list`] parses a whole semicolon-separated
//! `begin`/`end` attribute value, trimming white space around each item.
//!
//! ## Disambiguating `id.begin` / `id.end` / `id.repeat(n)` / `id.event`
//!
//! A value that starts with a sign is an offset, and one that starts with a
//! digit is an offset if it can be read as one, so that the dot of `0.5s`
//! belongs to the number. From any other value the offset at the end is taken
//! first: a sign, and after it a whole clock value. A hyphen without a clock
//! value after it belongs to the name: `my-id.end` is the end of `my-id`,
//! although SMIL Animation wants such a hyphen escaped.
//!
//! What is left has the shape `id "." suffix`. It is split at the **last**
//! `.` (XML ids may themselves legitimately contain `.`). Then `suffix` is
//! exactly `"begin"`, exactly `"end"`, a `"repeat(" integer ")"` call, or
//! the name of an event. This is the one place the grammar is genuinely
//! ambiguous when *both* an id and an event name contain dots (`"a.b.c.d"`
//! could be `id="a.b.c"` on event `"d"`, or `id="a.b"` on event `"c.d"`,
//! or...); this module always resolves it as "the last dot separates id from
//! suffix," documented here rather than silently guessed at per call site.
//! `"indefinite"` always wins over an event coincidentally named
//! `"indefinite"`, since it is checked first and matched as a whole token.
//!
//! ## Escapes
//!
//! A backslash takes the meaning from the character after it (SMIL Animation
//! §3.6.7, "Parsing timing specifiers"): `a\.b.click` is a click on `a.b`,
//! `my\-id.end` the end of `my-id`, and `a.\begin` an event named `begin`.
//! The typed value holds the names without the backslashes.
//!
//! ## What is not checked
//!
//! Event names ([`TimingSpecifier::Event::event`]) are validated only
//! loosely: any run of ASCII letters, digits, and `_` is accepted, with
//! other characters if they are escaped (no fixed list of DOM event names is
//! enforced), matching what the mission that commissioned this module asked
//! for. An unescaped `-` is not among them, which keeps `"id.end-2s"`
//! unambiguous (`end` then a `-2s` offset, not an event literally named
//! `"end-2s"`), and a digit cannot stand first, so that `"5sec"` and
//! `"1.5sec"` are wrong clock values rather than events.
//!
//! [`TimingSpecifier::Wallclock`] preserves its parenthesized payload
//! verbatim as text, without attempting to parse it as an ISO 8601
//! date-time — wall-clock synchronization needs a real calendar/timezone
//! implementation this crate does not have yet, so that parsing is
//! deferred to a future release; the raw payload is still there for a
//! caller that wants to parse it itself.

mod timing;

pub use timing::{SyncbaseEdge, TimingSpecifier, parse_timing_list};

use crate::error::ValueError;
use crate::values::lex::{is_wsp, parse_number};
use std::fmt;

/// The metric suffix (if any) a [`ClockValue`] was written with in its
/// `Timecount-value` form. `None` is the bare, unit-less form (`"5"`),
/// which the grammar defines as seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Metric {
    /// No metric suffix: a bare number, meaning seconds.
    None,
    /// `h`: hours.
    Hours,
    /// `min`: minutes.
    Minutes,
    /// `s`: seconds, written explicitly.
    Seconds,
    /// `ms`: milliseconds.
    Milliseconds,
}

impl Metric {
    /// The number of seconds one unit of this metric represents.
    const fn scale(self) -> f64 {
        match self {
            Self::None | Self::Seconds => 1.0,
            Self::Milliseconds => 0.001,
            Self::Minutes => 60.0,
            Self::Hours => 3600.0,
        }
    }

    /// The literal suffix text this metric renders as.
    const fn suffix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Hours => "h",
            Self::Minutes => "min",
            Self::Seconds => "s",
            Self::Milliseconds => "ms",
        }
    }
}

/// Which of the three `Clock-value` forms a [`ClockValue`] was parsed from,
/// kept only so [`Display`](fmt::Display) can re-render it reasonably.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClockForm {
    /// `Full-clock-value` or `Partial-clock-value`: `hh:mm:ss(.frac)?` or
    /// `mm:ss(.frac)?`. Always re-rendered in full `h:mm:ss(.frac)?` form.
    Clock,
    /// `Timecount-value`, with the metric it was written with.
    Timecount(Metric),
}

/// A parsed SMIL clock value: a non-negative duration in seconds.
///
/// See the [module documentation](self) for the grammar this accepts and
/// this type's canonical-re-emission `Display` policy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockValue {
    seconds: f64,
    form: ClockForm,
}

impl ClockValue {
    /// Parses one clock value: `hh:mm:ss(.frac)?`, `mm:ss(.frac)?`, or a
    /// timecount with an optional `h`/`min`/`s`/`ms` metric (bare, with no
    /// metric, means seconds). Surrounding white space is allowed. Never
    /// accepts a leading sign — see [`SignedClockValue::parse`] for that.
    ///
    /// ```
    /// use oxixml_svg::values::clock::ClockValue;
    ///
    /// assert_eq!(ClockValue::parse("3.5s").expect("valid").as_seconds(), 3.5);
    /// assert_eq!(ClockValue::parse("90min").expect("valid").as_seconds(), 5400.0);
    /// assert_eq!(ClockValue::parse("250ms").expect("valid").as_seconds(), 0.25);
    /// assert_eq!(ClockValue::parse("5").expect("bare number is seconds").as_seconds(), 5.0);
    /// assert_eq!(ClockValue::parse("01:30:05").expect("full form").as_seconds(), 5405.0);
    /// assert!(ClockValue::parse("-5s").is_err(), "a bare clock value is never signed");
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a [`ValueError`] if `input` (after trimming white space) is
    /// empty, does not match any of the three forms, or has trailing
    /// content after a complete value.
    pub fn parse(input: &str) -> Result<Self, ValueError> {
        let leading_trim = input.len() - input.trim_start_matches(is_wsp).len();
        let trimmed = input.trim_matches(is_wsp);
        if trimmed.is_empty() {
            return Err(ValueError::Empty);
        }
        if trimmed.contains(':') {
            let seconds = parse_clock_form(trimmed, leading_trim)?;
            Ok(Self {
                seconds,
                form: ClockForm::Clock,
            })
        } else {
            let (seconds, metric) = parse_timecount_form(trimmed, leading_trim)?;
            Ok(Self {
                seconds,
                form: ClockForm::Timecount(metric),
            })
        }
    }

    /// Creates a clock value directly from a number of seconds, rendering
    /// it in explicit `"<seconds>s"` timecount form.
    #[must_use]
    pub const fn from_seconds(seconds: f64) -> Self {
        Self {
            seconds,
            form: ClockForm::Timecount(Metric::Seconds),
        }
    }

    /// The value in seconds.
    #[must_use]
    pub const fn as_seconds(&self) -> f64 {
        self.seconds
    }
}

impl fmt::Display for ClockValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.form {
            ClockForm::Clock => {
                let total_seconds = self.seconds.max(0.0);
                let whole_minutes = (total_seconds / 60.0).floor();
                // Kept in `[0, 60)`: rendered with plain `{}` `f64` Display
                // (shortest round-trip form) rather than a fixed decimal
                // precision, so this cannot introduce its own rounding
                // artifact the way truncating to N decimal places could.
                let seconds_component = total_seconds - whole_minutes * 60.0;
                let whole_minutes = whole_minutes as u64;
                let hours = whole_minutes / 60;
                let minutes = whole_minutes % 60;
                write!(f, "{hours}:{minutes:02}:")?;
                if seconds_component < 10.0 {
                    write!(f, "0{seconds_component}")
                } else {
                    write!(f, "{seconds_component}")
                }
            }
            ClockForm::Timecount(metric) => {
                let value = self.seconds / metric.scale();
                write!(f, "{value}{}", metric.suffix())
            }
        }
    }
}

/// Parses `s` (already validated as a non-empty run of ASCII digits, or
/// digits, a `.`, and more digits) as `f64`, rejecting a result that
/// overflowed to infinity.
///
/// `str::parse::<f64>` never errors on overflow, it only saturates (a long
/// enough all-digit run parses to `f64::INFINITY`), so without this check an
/// overlong `Hours`/`Minutes`/`Timecount` digit run would silently produce a
/// [`ClockValue`] whose `Display` renders the bare string `"inf"` — not a
/// valid SMIL clock-value token under any grammar production, and one that
/// fails to re-parse.
fn parse_finite_digits(s: &str, offset: usize) -> Result<f64, ValueError> {
    let value: f64 = s
        .parse()
        .expect("validated as an ASCII digit run, or digits '.' digits");
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValueError::OutOfRange {
            offset,
            what: "clock value is too large to represent as a finite number of seconds",
        })
    }
}

/// Parses the digit run `s` as a plain non-negative integer, requiring
/// every byte to be an ASCII digit. Used for `Hours`, `Minutes`, and
/// `Timecount`, none of which accept a sign, a fraction, or an exponent.
fn parse_plain_digits(s: &str, offset: usize) -> Result<f64, ValueError> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ValueError::InvalidNumber { offset });
    }
    parse_finite_digits(s, offset)
}

/// Parses `s` as `Seconds ("." Fraction)?` or `Timecount ("." Fraction)?`:
/// a plain digit run, optionally followed by a `.` and *another*
/// non-empty plain digit run (the grammar's `Fraction` production requires
/// at least one digit — `"5."` is not a valid clock-value fraction, unlike
/// the more permissive SVG `<number>` grammar in [`crate::values::lex`]).
fn parse_digits_with_optional_fraction(s: &str, offset: usize) -> Result<f64, ValueError> {
    match s.split_once('.') {
        None => parse_plain_digits(s, offset),
        Some((int_part, frac_part)) => {
            if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ValueError::InvalidNumber { offset });
            }
            if frac_part.is_empty() || !frac_part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ValueError::InvalidNumber {
                    offset: offset + int_part.len() + 1,
                });
            }
            parse_finite_digits(s, offset)
        }
    }
}

/// Parses the `Full-clock-value | Partial-clock-value` forms of `text`
/// (which is known to contain at least one `:`), returning the total
/// number of seconds. `offset` is the byte offset of `text` within the
/// original input the caller was given, so every error this returns is
/// already relative to that original input.
fn parse_clock_form(text: &str, offset: usize) -> Result<f64, ValueError> {
    let first_colon = text.find(':').expect("caller checked text contains ':'");
    let after_first = &text[first_colon + 1..];
    match after_first.find(':') {
        None => {
            // Partial-clock-value: "mm:ss(.frac)?"
            let minutes = parse_plain_digits(&text[..first_colon], offset)?;
            let seconds =
                parse_digits_with_optional_fraction(after_first, offset + first_colon + 1)?;
            Ok(minutes * 60.0 + seconds)
        }
        Some(second_colon_rel) => {
            let second_colon = first_colon + 1 + second_colon_rel;
            let minutes_str = &text[first_colon + 1..second_colon];
            let seconds_str = &text[second_colon + 1..];
            if seconds_str.contains(':') {
                return Err(ValueError::TrailingData {
                    offset: offset + second_colon + 1,
                });
            }
            let hours = parse_plain_digits(&text[..first_colon], offset)?;
            let minutes = parse_plain_digits(minutes_str, offset + first_colon + 1)?;
            let seconds =
                parse_digits_with_optional_fraction(seconds_str, offset + second_colon + 1)?;
            Ok(hours * 3600.0 + minutes * 60.0 + seconds)
        }
    }
}

/// Parses the `Timecount-value` form of `text` (known to contain no `:`),
/// returning the total number of seconds and the [`Metric`] `text` was
/// written with. `offset` is `text`'s byte offset within the original
/// input, exactly as in [`parse_clock_form`].
fn parse_timecount_form(text: &str, offset: usize) -> Result<(f64, Metric), ValueError> {
    let digit_len = text.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len == 0 {
        return Err(ValueError::InvalidNumber { offset });
    }
    let mut number_len = digit_len;
    if text.as_bytes().get(digit_len) == Some(&b'.') {
        let frac_len = text.as_bytes()[digit_len + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if frac_len == 0 {
            return Err(ValueError::InvalidNumber {
                offset: offset + digit_len,
            });
        }
        number_len = digit_len + 1 + frac_len;
    }
    let value = parse_finite_digits(&text[..number_len], offset)?;
    let suffix = &text[number_len..];
    let (metric, consumed) = if suffix.starts_with("ms") {
        (Metric::Milliseconds, 2)
    } else if suffix.starts_with("min") {
        (Metric::Minutes, 3)
    } else if suffix.starts_with('h') {
        (Metric::Hours, 1)
    } else if suffix.starts_with('s') {
        (Metric::Seconds, 1)
    } else if suffix.is_empty() {
        (Metric::None, 0)
    } else {
        return Err(ValueError::TrailingData {
            offset: offset + number_len,
        });
    };
    if consumed != suffix.len() {
        return Err(ValueError::TrailingData {
            offset: offset + number_len + consumed,
        });
    }
    Ok((value * metric.scale(), metric))
}

/// Shifts every offset a [`ValueError`] carries by `by` bytes. Used
/// throughout this module to re-report an inner parser's error (which is
/// relative to the sub-slice it was handed) relative to a larger input a
/// caller is assembling that sub-slice from.
fn shift_offset(error: ValueError, by: usize) -> ValueError {
    match error {
        ValueError::UnexpectedEnd { offset } => ValueError::UnexpectedEnd {
            offset: offset + by,
        },
        ValueError::UnexpectedChar { offset, found } => ValueError::UnexpectedChar {
            offset: offset + by,
            found,
        },
        ValueError::InvalidNumber { offset } => ValueError::InvalidNumber {
            offset: offset + by,
        },
        ValueError::OutOfRange { offset, what } => ValueError::OutOfRange {
            offset: offset + by,
            what,
        },
        ValueError::UnknownKeyword { offset, keyword } => ValueError::UnknownKeyword {
            offset: offset + by,
            keyword,
        },
        ValueError::Empty => ValueError::Empty,
        ValueError::TrailingData { offset } => ValueError::TrailingData {
            offset: offset + by,
        },
    }
}

/// A [`ClockValue`] together with an optional sign: the timing grammar's
/// `offset-value ::= ("+"|"-")? Clock-value`, the only place a signed
/// clock value appears. [`ClockValue`] itself is always non-negative; a
/// leading sign is rejected there and modeled here instead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignedClockValue {
    magnitude: ClockValue,
    negative: bool,
}

impl SignedClockValue {
    /// Parses an optionally-signed clock value: an optional leading `+` or
    /// `-`, then a [`ClockValue`]. Surrounding white space is allowed.
    ///
    /// ```
    /// use oxixml_svg::values::clock::SignedClockValue;
    ///
    /// assert_eq!(SignedClockValue::parse("5s").expect("valid").as_seconds(), 5.0);
    /// assert_eq!(SignedClockValue::parse("+5s").expect("valid").as_seconds(), 5.0);
    /// assert_eq!(SignedClockValue::parse("-5s").expect("valid").as_seconds(), -5.0);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a [`ValueError`] under the same conditions as
    /// [`ClockValue::parse`] applied to the text after the sign.
    pub fn parse(input: &str) -> Result<Self, ValueError> {
        let leading_trim = input.len() - input.trim_start_matches(is_wsp).len();
        let trimmed = input.trim_matches(is_wsp);
        if trimmed.is_empty() {
            return Err(ValueError::Empty);
        }
        let (negative, rest) = match trimmed.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
        };
        let sign_len = trimmed.len() - rest.len();
        let magnitude = ClockValue::parse(rest)
            .map_err(|error| shift_offset(error, leading_trim + sign_len))?;
        Ok(Self {
            magnitude,
            negative,
        })
    }

    /// The signed value in seconds: negative when the value carried a
    /// leading `-`.
    #[must_use]
    pub const fn as_seconds(&self) -> f64 {
        if self.negative {
            -self.magnitude.seconds
        } else {
            self.magnitude.seconds
        }
    }

    /// The magnitude, ignoring the sign.
    #[must_use]
    pub const fn magnitude(&self) -> ClockValue {
        self.magnitude
    }

    /// True when the value carried a leading `-`.
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.negative
    }
}

impl fmt::Display for SignedClockValue {
    /// Renders the sign only when negative (`"5s"`, not `"+5s"`) — see the
    /// [module documentation](self)'s canonical-re-emission policy.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            write!(f, "-{}", self.magnitude)
        } else {
            write!(f, "{}", self.magnitude)
        }
    }
}

/// A `repeatCount` attribute's value: how many times a timed element
/// repeats, or that it repeats forever.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RepeatCount {
    /// A finite repeat count, always strictly greater than zero — see
    /// [`RepeatCount::parse`].
    Count(f64),
    /// `"indefinite"`: repeats without end.
    Indefinite,
}

impl RepeatCount {
    /// Parses a `repeatCount` value: `"indefinite"`, or a plain
    /// [`crate::values::lex::parse_number`] value that must be strictly
    /// greater than zero (a fractional repeat count, e.g. `"2.5"`, is
    /// valid SMIL: the element repeats twice, then plays half again).
    ///
    /// # Errors
    ///
    /// Returns a [`ValueError`] if `input` is not `"indefinite"` and does
    /// not parse as an SVG `<number>`, parses to a value that is zero or
    /// negative, or overflows to infinity (see [`Self::Count`]'s
    /// documentation).
    pub fn parse(input: &str) -> Result<Self, ValueError> {
        let trimmed = input.trim_matches(is_wsp);
        if trimmed == "indefinite" {
            return Ok(Self::Indefinite);
        }
        let value = parse_number(input)?;
        let leading_trim = input.len() - input.trim_start_matches(is_wsp).len();
        if !value.is_finite() {
            // `parse_number` documents that an overlong digit run saturates
            // to infinity rather than erroring; left unchecked, that would
            // produce a `RepeatCount` whose `Display` renders the bare
            // string `"inf"`, which is neither `"indefinite"` nor a valid
            // `<number>` and so cannot be re-parsed.
            return Err(ValueError::OutOfRange {
                offset: leading_trim,
                what: "repeatCount is too large to represent as a finite number",
            });
        }
        if value <= 0.0 {
            return Err(ValueError::OutOfRange {
                offset: leading_trim,
                what: "repeatCount must be greater than zero",
            });
        }
        Ok(Self::Count(value))
    }
}

impl fmt::Display for RepeatCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Count(value) => write!(f, "{value}"),
            Self::Indefinite => f.write_str("indefinite"),
        }
    }
}

/// A `dur` attribute's value: a specific [`ClockValue`], `"media"` (the
/// referenced media's own intrinsic duration), or `"indefinite"`.
///
/// See the [module documentation](self) for why `Media` is present even
/// though it is not in the exact shape this module's originating mission
/// described.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClockDuration {
    /// A specific duration.
    Clock(ClockValue),
    /// `"media"`: the intrinsic duration of the referenced media.
    Media,
    /// `"indefinite"`: no natural duration; lasts until explicitly ended.
    Indefinite,
}

impl ClockDuration {
    /// Parses a `dur` value: `"indefinite"`, `"media"`, or a
    /// [`ClockValue`].
    ///
    /// # Errors
    ///
    /// Returns a [`ValueError`] under the same conditions as
    /// [`ClockValue::parse`] when `input` is neither `"indefinite"` nor
    /// `"media"`.
    pub fn parse(input: &str) -> Result<Self, ValueError> {
        let trimmed = input.trim_matches(is_wsp);
        match trimmed {
            "indefinite" => Ok(Self::Indefinite),
            "media" => Ok(Self::Media),
            _ => Ok(Self::Clock(ClockValue::parse(input)?)),
        }
    }
}

impl fmt::Display for ClockDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clock(clock) => write!(f, "{clock}"),
            Self::Media => f.write_str("media"),
            Self::Indefinite => f.write_str("indefinite"),
        }
    }
}

/// Parses a `dur` attribute value. A free function under the name this
/// module's originating mission specified; identical to
/// [`ClockDuration::parse`].
///
/// # Errors
///
/// See [`ClockDuration::parse`].
pub fn parse_repeat_dur(input: &str) -> Result<ClockDuration, ValueError> {
    ClockDuration::parse(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(input: &str) -> f64 {
        ClockValue::parse(input)
            .unwrap_or_else(|e| panic!("{input:?} should parse as a clock value: {e}"))
            .as_seconds()
    }

    #[test]
    fn clock_value_parses_every_grammar_form() {
        let cases = [
            ("0", 0.0),
            ("5", 5.0),
            (" 5s ", 5.0),
            ("3.5s", 3.5),
            ("90min", 5400.0),
            ("250ms", 0.25),
            ("2h", 7200.0),
            ("01:30:05", 5405.0),
            ("1:30:05.5", 5405.5),
            ("90:00", 5400.0),
            ("2:3:4", 7384.0),
            ("1:2", 62.0),
        ];
        for (input, expected) in cases {
            assert_eq!(seconds(input), expected, "input {input:?}");
        }
    }

    #[test]
    fn clock_value_rejects_an_overlong_digit_run_that_would_overflow_to_infinity() {
        // `str::parse::<f64>` never errors on overflow, it only saturates: an
        // unusually long digit run must be rejected explicitly here, or the
        // parsed value would be `f64::INFINITY`, whose `Display` renders the
        // bare string `"inf"` -- not a valid clock-value token under any
        // grammar production, and one `ClockValue::parse` itself rejects.
        let overlong = "9".repeat(400);
        assert!(
            overlong.parse::<f64>().is_ok_and(f64::is_infinite),
            "test premise: an all-9s run this long must overflow f64"
        );

        // Timecount-value: the bare digit run itself overflows.
        assert!(matches!(
            ClockValue::parse(&overlong),
            Err(ValueError::OutOfRange { .. })
        ));
        // Timecount-value with an explicit metric.
        assert!(matches!(
            ClockValue::parse(&format!("{overlong}s")),
            Err(ValueError::OutOfRange { .. })
        ));
        // Full-clock-value: the Hours component overflows.
        assert!(matches!(
            ClockValue::parse(&format!("{overlong}:00:00")),
            Err(ValueError::OutOfRange { .. })
        ));
        // Full-clock-value: the Seconds component's integer part overflows
        // even though a fraction follows it.
        assert!(matches!(
            ClockValue::parse(&format!("00:00:{overlong}.5")),
            Err(ValueError::OutOfRange { .. })
        ));
    }

    #[test]
    fn clock_value_rejects_a_leading_sign() {
        assert!(
            ClockValue::parse("-5s").is_err(),
            "bare clock values are never signed"
        );
        assert!(
            ClockValue::parse("+5s").is_err(),
            "bare clock values are never signed"
        );
    }

    #[test]
    fn clock_value_rejects_empty_or_blank_input() {
        assert_eq!(ClockValue::parse(""), Err(ValueError::Empty));
        assert_eq!(ClockValue::parse("   "), Err(ValueError::Empty));
    }

    #[test]
    fn clock_value_rejects_trailing_garbage_and_unknown_metrics() {
        assert_eq!(
            ClockValue::parse("5sx"),
            Err(ValueError::TrailingData { offset: 2 })
        );
        assert!(
            ClockValue::parse("5m").is_err(),
            "'m' alone is not a metric"
        );
        assert!(ClockValue::parse("5x").is_err());
    }

    #[test]
    fn clock_value_rejects_a_missing_clock_form_component() {
        assert_eq!(
            ClockValue::parse("1:30:"),
            Err(ValueError::InvalidNumber { offset: 5 }),
            "seconds component is missing"
        );
        assert!(
            ClockValue::parse(":30:00").is_err(),
            "hours component is missing"
        );
        assert!(
            ClockValue::parse("1::00").is_err(),
            "minutes component is missing"
        );
    }

    #[test]
    fn clock_value_rejects_an_empty_fraction() {
        assert_eq!(
            ClockValue::parse("1:30:05."),
            Err(ValueError::InvalidNumber { offset: 8 }),
            "a '.' with no digits after it is not a valid Fraction"
        );
        assert!(
            ClockValue::parse("5.").is_err(),
            "same rule for the timecount form"
        );
    }

    #[test]
    fn clock_value_rejects_too_many_colon_segments() {
        assert_eq!(
            ClockValue::parse("1:2:3:4"),
            Err(ValueError::TrailingData { offset: 4 })
        );
    }

    #[test]
    fn clock_value_display_round_trips_through_reparse() {
        for input in ["0", "5s", "90min", "2h", "01:30:00", "1:2", "3.5s"] {
            let original = ClockValue::parse(input).expect("valid clock value");
            let rendered = original.to_string();
            let reparsed = ClockValue::parse(&rendered)
                .unwrap_or_else(|e| panic!("re-parsing {rendered:?} (from {input:?}) failed: {e}"));
            assert!(
                (reparsed.as_seconds() - original.as_seconds()).abs() < 1e-9,
                "input {input:?} rendered as {rendered:?}, which reparsed to {} instead of {}",
                reparsed.as_seconds(),
                original.as_seconds()
            );
        }
    }

    #[test]
    fn clock_value_from_seconds_displays_in_explicit_seconds_form() {
        assert_eq!(ClockValue::from_seconds(5.0).to_string(), "5s");
        assert_eq!(ClockValue::from_seconds(5.0).as_seconds(), 5.0);
    }

    #[test]
    fn signed_clock_value_handles_sign_and_magnitude() {
        assert_eq!(
            SignedClockValue::parse("5s").expect("valid").as_seconds(),
            5.0
        );
        assert_eq!(
            SignedClockValue::parse("+5s").expect("valid").as_seconds(),
            5.0
        );
        assert_eq!(
            SignedClockValue::parse("-5s").expect("valid").as_seconds(),
            -5.0
        );
        assert!(!SignedClockValue::parse("5s").expect("valid").is_negative());
        assert!(SignedClockValue::parse("-5s").expect("valid").is_negative());
        assert_eq!(
            SignedClockValue::parse("-5s")
                .expect("valid")
                .magnitude()
                .as_seconds(),
            5.0,
            "magnitude() never carries the sign"
        );
    }

    #[test]
    fn signed_clock_value_display_omits_a_positive_sign_but_keeps_a_negative_one() {
        assert_eq!(
            SignedClockValue::parse("5s").expect("valid").to_string(),
            "5s"
        );
        assert_eq!(
            SignedClockValue::parse("+5s").expect("valid").to_string(),
            "5s"
        );
        assert_eq!(
            SignedClockValue::parse("-5s").expect("valid").to_string(),
            "-5s"
        );
    }

    #[test]
    fn signed_clock_value_shifts_inner_errors_past_the_sign_byte() {
        assert_eq!(
            SignedClockValue::parse("-5sx"),
            Err(ValueError::TrailingData { offset: 3 }),
            "the inner ClockValue error offset (2, for '5sx') must shift by the 1-byte '-'"
        );
    }

    #[test]
    fn repeat_count_parses_indefinite_and_positive_numbers() {
        assert_eq!(
            RepeatCount::parse("indefinite"),
            Ok(RepeatCount::Indefinite)
        );
        assert_eq!(RepeatCount::parse("3"), Ok(RepeatCount::Count(3.0)));
        assert_eq!(RepeatCount::parse("2.5"), Ok(RepeatCount::Count(2.5)));
    }

    #[test]
    fn repeat_count_rejects_zero_and_negative_values() {
        assert!(matches!(
            RepeatCount::parse("0"),
            Err(ValueError::OutOfRange { .. })
        ));
        assert!(matches!(
            RepeatCount::parse("-1"),
            Err(ValueError::OutOfRange { .. })
        ));
    }

    #[test]
    fn repeat_count_rejects_an_overlong_digit_run_that_would_overflow_to_infinity() {
        // Same hazard as ClockValue: `parse_number` saturates an overlong
        // digit run to `f64::INFINITY` rather than erroring, which would
        // otherwise slip past the `value <= 0.0` check (infinity is not
        // `<= 0.0`) and produce a `RepeatCount` whose `Display` renders the
        // bare string `"inf"`, which cannot be re-parsed as either
        // `"indefinite"` or a valid `<number>`.
        let overlong = "9".repeat(400);
        assert!(matches!(
            RepeatCount::parse(&overlong),
            Err(ValueError::OutOfRange { .. })
        ));
    }

    #[test]
    fn repeat_count_display() {
        assert_eq!(RepeatCount::Count(3.0).to_string(), "3");
        assert_eq!(RepeatCount::Indefinite.to_string(), "indefinite");
    }

    #[test]
    fn clock_duration_parses_all_three_forms() {
        assert_eq!(
            ClockDuration::parse("indefinite"),
            Ok(ClockDuration::Indefinite)
        );
        assert_eq!(ClockDuration::parse("media"), Ok(ClockDuration::Media));
        assert_eq!(
            ClockDuration::parse("5s").expect("valid"),
            ClockDuration::Clock(ClockValue::parse("5s").expect("valid"))
        );
    }

    #[test]
    fn parse_repeat_dur_matches_clock_duration_parse() {
        for input in ["indefinite", "media", "5s", ""] {
            assert_eq!(
                parse_repeat_dur(input),
                ClockDuration::parse(input),
                "input {input:?}"
            );
        }
    }

    #[test]
    fn clock_duration_display() {
        assert_eq!(ClockDuration::Media.to_string(), "media");
        assert_eq!(ClockDuration::Indefinite.to_string(), "indefinite");
        assert_eq!(
            ClockDuration::Clock(ClockValue::from_seconds(5.0)).to_string(),
            "5s"
        );
    }

    #[test]
    fn shift_offset_shifts_every_offset_carrying_variant_and_leaves_empty_alone() {
        assert_eq!(
            shift_offset(ValueError::UnexpectedEnd { offset: 1 }, 10),
            ValueError::UnexpectedEnd { offset: 11 }
        );
        assert_eq!(
            shift_offset(
                ValueError::UnexpectedChar {
                    offset: 1,
                    found: 'x',
                },
                10
            ),
            ValueError::UnexpectedChar {
                offset: 11,
                found: 'x',
            }
        );
        assert_eq!(
            shift_offset(ValueError::InvalidNumber { offset: 1 }, 10),
            ValueError::InvalidNumber { offset: 11 }
        );
        assert_eq!(
            shift_offset(
                ValueError::OutOfRange {
                    offset: 1,
                    what: "reason",
                },
                10
            ),
            ValueError::OutOfRange {
                offset: 11,
                what: "reason",
            }
        );
        assert_eq!(
            shift_offset(
                ValueError::UnknownKeyword {
                    offset: 1,
                    keyword: "kw".into(),
                },
                10
            ),
            ValueError::UnknownKeyword {
                offset: 11,
                keyword: "kw".into(),
            }
        );
        assert_eq!(shift_offset(ValueError::Empty, 10), ValueError::Empty);
        assert_eq!(
            shift_offset(ValueError::TrailingData { offset: 1 }, 10),
            ValueError::TrailingData { offset: 11 }
        );
    }
}
