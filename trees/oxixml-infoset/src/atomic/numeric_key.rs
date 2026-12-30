//! The exact form in which a numeric map key reaches the hasher.
//!
//! [`same_key`](super::same_key) treats two numeric keys as one exactly when they denote the
//! same number, whichever representation of the numeric tower holds them: a fixed-width or
//! arbitrary-precision `xs:integer`, a fixed-width or arbitrary-precision `xs:decimal`, an
//! `xs:float` or an `xs:double`. Every finite value any of these can hold is a fraction whose
//! denominator divides a power of ten — a decimal's by definition, a binary float's because it is
//! a power of two — so it has exactly one spelling as `±p / (2^a · 5^b)` in lowest terms. That
//! spelling is what [`feed`] writes, so that
//!
//! * equal values write identical input, whatever their types: `1`, `1.0` and `1.0E0`, the two
//!   zeros, and the `xs:float` and `xs:double` infinities;
//! * distinct values write distinct input, so no choice of keys shares a hash other than by
//!   chance. Hashing a coarser image of the value instead — its `xs:float` rounding, say — would
//!   give every integer from `2^40` to `2^40 + 65535` the same input, and so the same hash under
//!   any key.
//!
//! The common keys never leave machine arithmetic: an `xs:integer` is its own numerator, a binary
//! float only sheds the trailing zero bits of its significand, and a fixed-width `xs:decimal`
//! takes a few trial divisions of its `i128`. Only an arbitrary-precision decimal is reduced
//! digit by digit, by [`Digits`]. Every path ends in [`feed_finite`], which makes one write, so
//! one value makes the same write however it is represented.
//!
//! # The input
//!
//! A number is written as one byte string, starting with a tag byte:
//!
//! * a whole number, `[WHOLE | sign] p`, with `p` big-endian and without leading zero bytes, so
//!   that zero is the tag alone;
//! * any other finite value, `[FRACTION | sign] p a b`, with `a` and `b` big-endian `u32`s;
//! * `[NAN]`, `[POSITIVE_INFINITY]` or `[NEGATIVE_INFINITY]`.
//!
//! The length of `p` is what is left of the string's length, which the hasher takes in, so the
//! string determines the value. The tags start at `0x80`, which keeps a number's input apart from
//! that of every other kind of key: theirs starts with a zero byte or a variant number below 32.

use super::value::AtomicData;
use oxixml_support::bigint::BigUint;
use std::hash::Hasher;

/// The tag of a whole number; [`NEGATIVE`] is added for one below zero.
const WHOLE: u8 = 0x80;
/// The tag of a finite value that is not a whole number; [`NEGATIVE`] is added for one below
/// zero.
const FRACTION: u8 = 0x82;
/// Added to [`WHOLE`] or [`FRACTION`] for a negative value.
const NEGATIVE: u8 = 0x01;
/// The input of `NaN`, which is one key however it is spelled.
const NAN: u8 = 0x84;
/// The input of positive infinity.
const POSITIVE_INFINITY: u8 = 0x85;
/// The input of negative infinity.
const NEGATIVE_INFINITY: u8 = 0x86;

/// The longest input assembled on the stack: a tag, a numerator of up to sixteen bytes, and two
/// exponents. Anything longer — only a number beyond `2^128` can be — is assembled on the heap.
const INLINE: usize = 1 + 16 + 8;

/// The number of fractional decimal digits a fixed-width `xs:decimal` carries: its value is its
/// scaled `i128` divided by `10^18 = 2^18 · 5^18`.
const FIXED_DECIMAL_DIGITS: u32 = 18;

/// Writes the canonical form of the numeric payload `data` to `state`. A payload that is not
/// numeric writes nothing; the caller only passes numeric ones.
pub(super) fn feed(data: &AtomicData, state: &mut impl Hasher) {
    match data {
        AtomicData::Integer(value) => {
            let value = i64::from(*value);
            feed_machine(value < 0, u128::from(value.unsigned_abs()), 0, 0, state);
        }
        AtomicData::Decimal(value) => {
            feed_fixed_decimal(i128::from_be_bytes(value.to_be_bytes()), state);
        }
        AtomicData::Double(value) => feed_double(f64::from(*value), state),
        // Widening an `f32` to an `f64` is exact, so a float and the double it equals agree.
        AtomicData::Float(value) => feed_double(f64::from(f32::from(*value)), state),
        AtomicData::BigInteger(value) => {
            feed_big(value.is_negative(), value.magnitude(), 0, state);
        }
        AtomicData::BigDecimal(value) => feed_big(
            value.is_negative(),
            value.unscaled().magnitude(),
            value.scale(),
            state,
        ),
        _ => {}
    }
}

/// Whether two numeric payloads denote the same number: whether [`feed`] writes the same input
/// for both. `NaN` is the same as `NaN`.
pub(super) fn same(a: &AtomicData, b: &AtomicData) -> bool {
    /// Keeps what is written, which is the number's canonical form.
    #[derive(PartialEq, Default)]
    struct Written(Vec<u8>);

    impl Hasher for Written {
        fn finish(&self) -> u64 {
            0
        }

        fn write(&mut self, bytes: &[u8]) {
            self.0.extend_from_slice(bytes);
        }
    }

    let written = |data| {
        let mut written = Written::default();
        feed(data, &mut written);
        written
    };
    written(a) == written(b)
}

/// Writes the finite value `±numerator / (2^twos · 5^fives)` as one write.
///
/// The fraction must be in lowest terms, `numerator` must be big-endian without leading zero
/// bytes (empty for zero), and zero is never `negative`. A fraction has one such spelling, so
/// distinct values make distinct writes; every representation ends here, so equal values make
/// the same one.
fn feed_finite(negative: bool, numerator: &[u8], twos: u32, fives: u32, state: &mut impl Hasher) {
    let whole = twos == 0 && fives == 0;
    let tag = if whole { WHOLE } else { FRACTION } | if negative { NEGATIVE } else { 0 };
    // `twos` then `fives`, each as a big-endian `u32`.
    let exponents = ((u64::from(twos) << 32) | u64::from(fives)).to_be_bytes();
    let parts: [&[u8]; 3] = [&[tag], numerator, if whole { &[] } else { &exponents }];
    let length = parts.iter().map(|part| part.len()).sum();
    if length <= INLINE {
        let mut input = [0_u8; INLINE];
        assemble(&parts, &mut input);
        state.write(input.get(..length).unwrap_or_default());
    } else {
        let mut input = vec![0_u8; length];
        assemble(&parts, &mut input);
        state.write(&input);
    }
}

/// Copies `parts` one after another to the start of `out`, as far as it reaches.
fn assemble(parts: &[&[u8]], out: &mut [u8]) {
    let mut at = 0;
    for part in parts {
        if let Some(slot) = out.get_mut(at..at + part.len()) {
            slot.copy_from_slice(part);
        }
        at += part.len();
    }
}

/// `bytes` without its leading zero bytes.
fn significant(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte != 0) {
        Some(start) => bytes.get(start..).unwrap_or_default(),
        None => &[],
    }
}

/// Writes `±numerator / (2^twos · 5^fives)` for a numerator that fits a machine word, which
/// must already be in lowest terms.
fn feed_machine(negative: bool, numerator: u128, twos: u32, fives: u32, state: &mut impl Hasher) {
    let bytes = numerator.to_be_bytes();
    let start = (numerator.leading_zeros() / 8) as usize;
    feed_finite(
        negative && numerator != 0,
        bytes.get(start..).unwrap_or_default(),
        twos,
        fives,
        state,
    );
}

/// Writes a fixed-width `xs:decimal`, whose value is `scaled / 10^18`.
fn feed_fixed_decimal(scaled: i128, state: &mut impl Hasher) {
    let mut magnitude = scaled.unsigned_abs();
    if magnitude == 0 {
        feed_finite(false, &[], 0, 0, state);
        return;
    }
    // Cancel the factors of two and of five the numerator shares with `10^18`.
    let twos = magnitude.trailing_zeros().min(FIXED_DECIMAL_DIGITS);
    magnitude >>= twos;
    let fives = cancel_fives(&mut magnitude, FIXED_DECIMAL_DIGITS);
    feed_machine(
        scaled < 0,
        magnitude,
        FIXED_DECIMAL_DIGITS - twos,
        FIXED_DECIMAL_DIGITS - fives,
        state,
    );
}

/// Divides the largest power of five that divides `value` out of it, but no more than
/// `5^limit`, and returns the exponent divided out. `limit` must be below 32.
///
/// The exponent is settled one bit at a time from the top, so this costs five trial divisions
/// however many fives there are.
fn cancel_fives(value: &mut u128, limit: u32) -> u32 {
    const STEPS: [(u32, u128); 5] = [
        (16, 152_587_890_625),
        (8, 390_625),
        (4, 625),
        (2, 25),
        (1, 5),
    ];
    let mut cancelled = 0;
    for (exponent, power) in STEPS {
        if cancelled + exponent <= limit && (*value).is_multiple_of(power) {
            *value /= power;
            cancelled += exponent;
        }
    }
    cancelled
}

/// Writes an `xs:double`, or an `xs:float` widened to one.
fn feed_double(value: f64, state: &mut impl Hasher) {
    if value.is_nan() {
        state.write(&[NAN]);
        return;
    }
    if value.is_infinite() {
        let tag = if value > 0.0 {
            POSITIVE_INFINITY
        } else {
            NEGATIVE_INFINITY
        };
        state.write(&[tag]);
        return;
    }
    if value == 0.0 {
        // `-0.0` too: the two zeros are one key.
        feed_finite(false, &[], 0, 0, state);
        return;
    }
    let bits = value.to_bits();
    let negative = bits >> 63 == 1;
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & 0x000f_ffff_ffff_ffff;
    // The value is exactly `significand · 2^exponent`.
    let (significand, exponent) = if biased == 0 {
        (fraction, -1074)
    } else {
        (fraction | 0x0010_0000_0000_0000, biased - 1075)
    };
    // With the significand made odd, `odd / 2^k` is in lowest terms.
    let zeros = significand.trailing_zeros();
    let odd = significand >> zeros;
    let exponent = exponent + zeros as i32;
    match u32::try_from(exponent) {
        Ok(shift) => feed_shifted(negative, odd, shift, state),
        Err(_) => feed_machine(negative, u128::from(odd), exponent.unsigned_abs(), 0, state),
    }
}

/// Writes the whole number `±odd · 2^shift`, which a double holds when its exponent is not
/// negative. `odd` has at most 53 bits.
fn feed_shifted(negative: bool, odd: u64, shift: u32, state: &mut impl Hasher) {
    let width = u64::BITS - odd.leading_zeros();
    if width + shift <= u128::BITS {
        feed_machine(negative, u128::from(odd) << shift, 0, 0, state);
        return;
    }
    // Past `2^128` the numerator is the significand moved left by the shift's remainder modulo
    // eight, followed by one zero byte for each whole byte of the shift.
    let lead = (odd << (shift % 8)).to_be_bytes();
    let mut numerator = significant(&lead).to_vec();
    numerator.resize(numerator.len() + (shift / 8) as usize, 0);
    feed_finite(negative, &numerator, 0, 0, state);
}

/// Writes an arbitrary-precision value, `±magnitude / 10^scale`.
fn feed_big(negative: bool, magnitude: &BigUint, scale: u32, state: &mut impl Hasher) {
    let bytes = magnitude.to_be_bytes();
    let numerator = significant(&bytes);
    if numerator.is_empty() {
        feed_finite(false, &[], 0, 0, state);
        return;
    }
    if scale == 0 {
        feed_finite(negative, numerator, 0, 0, state);
        return;
    }
    let mut digits = Digits::from_be_bytes(numerator);
    let twos = digits.cancel_twos(scale);
    let fives = digits.cancel_fives(scale);
    feed_finite(
        negative,
        significant(&digits.to_be_bytes()),
        scale - twos,
        scale - fives,
        state,
    );
}

/// A whole number as big-endian base-`2^32` digits, most significant first and without leading
/// zero digits, with just what reducing `n / 10^scale` needs, to lowest terms here and to the
/// smallest scale in [`BigDecimal`](super::bignum::BigDecimal). Each operation is linear in the
/// number of digits.
pub(super) struct Digits(Vec<u32>);

impl Digits {
    /// The number whose big-endian bytes are `bytes`.
    pub(super) fn from_be_bytes(bytes: &[u8]) -> Self {
        let mut digits = Vec::with_capacity(bytes.len() / 4 + 1);
        let (head, tail) = bytes.split_at(bytes.len() % 4);
        if !head.is_empty() {
            digits.push(be_digit(head));
        }
        digits.extend(tail.chunks_exact(4).map(be_digit));
        let mut value = Self(digits);
        value.trim();
        value
    }

    /// The big-endian bytes of the number, with leading zero bytes.
    pub(super) fn to_be_bytes(&self) -> Vec<u8> {
        self.0
            .iter()
            .flat_map(|digit| digit.to_be_bytes())
            .collect()
    }

    /// Drops leading zero digits.
    fn trim(&mut self) {
        let leading = self.0.iter().take_while(|&&digit| digit == 0).count();
        self.0.drain(..leading);
    }

    /// Divides out the largest power of two that divides the number, but no more than
    /// `2^limit`, and returns the exponent divided out.
    fn cancel_twos(&mut self, limit: u32) -> u32 {
        let mut zeros = 0_u32;
        for &digit in self.0.iter().rev() {
            if digit != 0 {
                zeros = zeros.saturating_add(digit.trailing_zeros());
                break;
            }
            zeros = zeros.saturating_add(u32::BITS);
        }
        let shift = zeros.min(limit);
        self.shift_right(shift);
        shift
    }

    /// Divides the number by `2^shift`, which must divide it.
    fn shift_right(&mut self, shift: u32) {
        let whole_digits = (shift / u32::BITS) as usize;
        self.0.truncate(self.0.len().saturating_sub(whole_digits));
        let bits = shift % u32::BITS;
        if bits > 0 {
            let mut carry = 0_u32;
            for digit in &mut self.0 {
                let low = *digit << (u32::BITS - bits);
                *digit = (*digit >> bits) | carry;
                carry = low;
            }
        }
        self.trim();
    }

    /// Divides out the largest power of ten that divides the number, but no more than
    /// `10^limit`, and returns the exponent divided out.
    pub(super) fn cancel_tens(&mut self, limit: u32) -> u32 {
        /// `10^9`, the largest power of ten a digit holds.
        const TEN_TO_THE_9: u32 = 1_000_000_000;
        if self.0.is_empty() {
            return 0;
        }
        let mut cancelled = 0_u32;
        while limit - cancelled >= 9 && self.remainder(TEN_TO_THE_9) == 0 {
            self.divide(TEN_TO_THE_9);
            cancelled += 9;
        }
        while cancelled < limit && self.remainder(10) == 0 {
            self.divide(10);
            cancelled += 1;
        }
        cancelled
    }

    /// Divides out the largest power of five that divides the number, but no more than
    /// `5^limit`, and returns the exponent divided out.
    fn cancel_fives(&mut self, limit: u32) -> u32 {
        /// `5^13`, the largest power of five a digit holds.
        const FIVE_TO_THE_13: u32 = 1_220_703_125;
        if self.0.is_empty() {
            return 0;
        }
        let mut cancelled = 0_u32;
        while limit - cancelled >= 13 && self.remainder(FIVE_TO_THE_13) == 0 {
            self.divide(FIVE_TO_THE_13);
            cancelled += 13;
        }
        while cancelled < limit && self.remainder(5) == 0 {
            self.divide(5);
            cancelled += 1;
        }
        cancelled
    }

    /// The number modulo `divisor`, which must not be zero.
    fn remainder(&self, divisor: u32) -> u32 {
        let divisor = u64::from(divisor);
        let remainder = self.0.iter().fold(0_u64, |remainder, &digit| {
            ((remainder << u32::BITS) | u64::from(digit)) % divisor
        });
        remainder as u32
    }

    /// Divides the number by `divisor`, which must not be zero, dropping the remainder.
    fn divide(&mut self, divisor: u32) {
        let divisor = u64::from(divisor);
        let mut remainder = 0_u64;
        for digit in &mut self.0 {
            let current = (remainder << u32::BITS) | u64::from(*digit);
            *digit = (current / divisor) as u32;
            remainder = current % divisor;
        }
        self.trim();
    }
}

/// The digit whose big-endian bytes are `bytes`, at most four of them.
fn be_digit(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(0_u32, |digit, &byte| (digit << 8) | u32::from(byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every write, so that two values can be checked to make the same ones.
    #[derive(Default, PartialEq, Debug)]
    struct Recorder(Vec<Vec<u8>>);

    impl Hasher for Recorder {
        fn finish(&self) -> u64 {
            0
        }

        fn write(&mut self, bytes: &[u8]) {
            self.0.push(bytes.to_vec());
        }
    }

    fn writes(data: &AtomicData) -> Recorder {
        let mut recorder = Recorder::default();
        feed(data, &mut recorder);
        recorder
    }

    /// The single write of `±numerator / (2^twos · 5^fives)`.
    fn input(negative: bool, numerator: u128, twos: u32, fives: u32) -> Recorder {
        let mut bytes = vec![
            if twos == 0 && fives == 0 {
                WHOLE
            } else {
                FRACTION
            } | u8::from(negative),
        ];
        bytes.extend_from_slice(significant(&numerator.to_be_bytes()));
        if twos != 0 || fives != 0 {
            bytes.extend_from_slice(&twos.to_be_bytes());
            bytes.extend_from_slice(&fives.to_be_bytes());
        }
        Recorder(vec![bytes])
    }

    fn decimal(text: &str) -> AtomicData {
        AtomicData::Decimal(text.parse().expect("a valid decimal"))
    }

    #[test]
    fn fixed_width_values_reduce_to_lowest_terms() {
        let cases = [
            (AtomicData::Integer(0_i64.into()), input(false, 0, 0, 0)),
            (AtomicData::Integer((-7_i64).into()), input(true, 7, 0, 0)),
            (
                AtomicData::Integer(i64::MIN.into()),
                input(true, 1 << 63, 0, 0),
            ),
            (decimal("0"), input(false, 0, 0, 0)),
            (decimal("0.5"), input(false, 1, 1, 0)),
            (decimal("-0.75"), input(true, 3, 2, 0)),
            (decimal("0.1"), input(false, 1, 1, 1)),
            (decimal("0.04"), input(false, 1, 0, 2)),
            (decimal("12.5"), input(false, 25, 1, 0)),
            (decimal("2500"), input(false, 2500, 0, 0)),
            (decimal("0.000000000000000001"), input(false, 1, 18, 18)),
            (AtomicData::Double(0.5.into()), input(false, 1, 1, 0)),
            (AtomicData::Double((-0.0).into()), input(false, 0, 0, 0)),
            (AtomicData::Float(0.75_f32.into()), input(false, 3, 2, 0)),
            (
                AtomicData::Double(0.1.into()),
                input(false, 3_602_879_701_896_397, 55, 0),
            ),
            (
                AtomicData::Double(f64::from_bits(1).into()),
                input(false, 1, 1074, 0),
            ),
            (
                AtomicData::Double(18_446_744_073_709_551_616.0.into()),
                input(false, 1 << 64, 0, 0),
            ),
        ];
        for (data, expected) in cases {
            assert_eq!(writes(&data), expected, "{data:?}");
        }
    }

    #[test]
    fn a_double_past_two_to_the_128_writes_its_whole_numerator() {
        let mut bytes = vec![WHOLE, 0x80];
        bytes.resize(1 + 128, 0);
        assert_eq!(
            writes(&AtomicData::Double(2.0_f64.powi(1023).into())),
            Recorder(vec![bytes])
        );

        let mut bytes = vec![WHOLE | NEGATIVE, 0x03];
        bytes.resize(1 + 17, 0);
        assert_eq!(
            writes(&AtomicData::Double((-3.0 * 2.0_f64.powi(128)).into())),
            Recorder(vec![bytes])
        );
    }

    #[test]
    fn digits_reduce_an_arbitrary_precision_fraction() {
        // 5^30 · 7 / 10^40 = 7 / (2^40 · 5^10).
        let mut magnitude = 7_u128;
        for _ in 0..30 {
            magnitude *= 5;
        }
        let mut digits = Digits::from_be_bytes(significant(&magnitude.to_be_bytes()));
        assert_eq!(digits.cancel_twos(40), 0);
        assert_eq!(digits.cancel_fives(40), 30);
        assert_eq!(significant(&digits.to_be_bytes()), &[7]);

        // 3 · 2^70 / 10^64: the twos stop at the scale.
        let mut digits = Digits::from_be_bytes(significant(&(3_u128 << 70).to_be_bytes()));
        assert_eq!(digits.cancel_twos(64), 64);
        assert_eq!(digits.cancel_fives(64), 0);
        assert_eq!(significant(&digits.to_be_bytes()), &[3 << 6]);

        // The fives stop at the scale too, and zero has none to give.
        let mut digits = Digits::from_be_bytes(&[0x7d]);
        assert_eq!(digits.cancel_fives(2), 2);
        assert_eq!(significant(&digits.to_be_bytes()), &[5]);
        assert_eq!(Digits::from_be_bytes(&[]).cancel_fives(9), 0);
    }

    #[test]
    fn special_values_have_their_own_writes() {
        let nan = writes(&AtomicData::Double(f64::NAN.into()));
        assert_eq!(nan, Recorder(vec![vec![NAN]]));
        assert_eq!(nan, writes(&AtomicData::Float(f32::NAN.into())));
        let positive = writes(&AtomicData::Double(f64::INFINITY.into()));
        let negative = writes(&AtomicData::Double(f64::NEG_INFINITY.into()));
        assert_eq!(positive, writes(&AtomicData::Float(f32::INFINITY.into())));
        assert_eq!(
            negative,
            writes(&AtomicData::Float(f32::NEG_INFINITY.into()))
        );
        assert_ne!(positive, negative);
        assert_ne!(nan, positive);
        assert_ne!(writes(&AtomicData::Integer(0_i64.into())), nan);
    }
}
