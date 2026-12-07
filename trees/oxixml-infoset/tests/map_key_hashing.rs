//! [`same_key_hash`] has to agree with [`same_key`] on every pair of keys that relation joins,
//! across every representation of the numeric tower, and has to give distinct numbers distinct
//! input, so that no set of keys can be chosen to share a hash.

use oxixml_infoset::{
    AtomicType, AtomicValue, BigDecimal, BigInteger, XdmError, same_key, same_key_hash,
};
use std::collections::HashSet;

fn parse(ty: AtomicType, lexical: &str) -> Result<AtomicValue, XdmError> {
    AtomicValue::parse(ty, lexical)
}

/// The exact value of a finite double as an `xs:decimal`; most doubles with a fractional part
/// need more fractional digits than the fixed-width payload has, so this is usually the
/// arbitrary-precision one.
fn exact_decimal(value: f64) -> AtomicValue {
    match BigDecimal::from_f64_exact(value) {
        Some(exact) => AtomicValue::from_big_decimal(exact),
        None => AtomicValue::double(value),
    }
}

/// `2^exponent` as an arbitrary-precision integer.
fn power_of_two(exponent: u32) -> BigInteger {
    let two = BigInteger::from_i64(2);
    (0..exponent).fold(BigInteger::from_i64(1), |power, _| {
        power.checked_mul(&two).unwrap_or_else(BigInteger::zero)
    })
}

fn distinct_hashes(keys: impl IntoIterator<Item = AtomicValue>) -> usize {
    keys.into_iter()
        .map(|key| same_key_hash(&key))
        .collect::<HashSet<_>>()
        .len()
}

/// Numbers that differ by less than half an `xs:float` step all round to one `xs:float`. Each
/// is a different key, and each must reach the hasher as a different input: otherwise all of
/// them hash alike under any key, and a map of `n` of them takes time in the square of `n`.
#[test]
fn numbers_in_one_float_rounding_class_hash_apart() -> Result<(), XdmError> {
    let count = 65_536_i64;
    for base in [1_i64 << 40, 1_i64 << 60] {
        assert_eq!(
            distinct_hashes((0..count).map(|offset| AtomicValue::integer(base + offset))),
            count as usize,
            "integers from {base} up share hashes"
        );
        assert_eq!(
            distinct_hashes((0..count).map(|offset| AtomicValue::decimal(base + offset))),
            count as usize,
            "decimals from {base} up share hashes"
        );
    }
    // Doubles a few units in the last place above one, all of which round to `1.0E0` as floats.
    assert_eq!(
        distinct_hashes(
            (0..count).map(|offset| AtomicValue::double(1.0 + offset as f64 * f64::EPSILON))
        ),
        count as usize,
        "doubles just above one share hashes"
    );
    // Decimals past the fixed-width precision, all of which round to one float as well.
    let decimals = (0..4_096)
        .map(|offset| parse(AtomicType::Decimal, &format!("0.1{offset:0>34}")))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        distinct_hashes(decimals),
        4_096,
        "long decimals near 0.1 share hashes"
    );
    Ok(())
}

/// Every number the tower can hold, grouped by value: the members of a group are one key, and
/// must hash alike, whichever representation spells them; and since the groups are different
/// numbers, their hashes must differ.
#[test]
fn every_representation_of_one_number_hashes_alike_and_no_other_number_does() -> Result<(), XdmError>
{
    let f32_tenth = f64::from(0.1_f32);
    let tiniest_float = f64::from(f32::from_bits(1));
    let groups: Vec<Vec<AtomicValue>> = vec![
        vec![
            AtomicValue::integer(1_i64),
            AtomicValue::decimal(1_i64),
            parse(AtomicType::Decimal, "1.0")?,
            AtomicValue::double(1.0),
            AtomicValue::float(1.0_f32),
        ],
        vec![
            AtomicValue::integer(0_i64),
            AtomicValue::decimal(0_i64),
            AtomicValue::double(0.0),
            AtomicValue::double(-0.0),
            AtomicValue::float(0.0_f32),
            AtomicValue::float(-0.0_f32),
        ],
        vec![
            parse(AtomicType::Decimal, "0.5")?,
            AtomicValue::double(0.5),
            AtomicValue::float(0.5_f32),
        ],
        vec![
            parse(AtomicType::Decimal, "-0.75")?,
            AtomicValue::double(-0.75),
            AtomicValue::float(-0.75_f32),
        ],
        vec![
            parse(AtomicType::Decimal, "12.5")?,
            AtomicValue::double(12.5),
            AtomicValue::float(12.5_f32),
        ],
        // Three different tenths: the decimal one, the double nearest it, the float nearest it.
        vec![parse(AtomicType::Decimal, "0.1")?],
        vec![AtomicValue::double(0.1), exact_decimal(0.1)],
        vec![
            AtomicValue::float(0.1_f32),
            AtomicValue::double(f32_tenth),
            exact_decimal(f32_tenth),
        ],
        // Just past `i64`, as an arbitrary-precision integer, a fixed-width decimal and both
        // binary floats.
        vec![
            parse(AtomicType::Integer, "9223372036854775808")?,
            parse(AtomicType::Decimal, "9223372036854775808")?,
            AtomicValue::double(9_223_372_036_854_775_808.0),
            AtomicValue::float(9_223_372_036_854_775_808.0_f32),
        ],
        vec![
            AtomicValue::integer(i64::MIN),
            AtomicValue::decimal(i64::MIN),
            AtomicValue::double(-9_223_372_036_854_775_808.0),
            AtomicValue::float(-9_223_372_036_854_775_808.0_f32),
        ],
        vec![
            AtomicValue::from_big_integer(power_of_two(100)),
            parse(AtomicType::Decimal, "1267650600228229401496703205376")?,
            AtomicValue::double(2.0_f64.powi(100)),
            AtomicValue::float(2.0_f32.powi(100)),
        ],
        vec![
            AtomicValue::from_big_integer(power_of_two(1023)),
            AtomicValue::double(2.0_f64.powi(1023)),
            exact_decimal(2.0_f64.powi(1023)),
        ],
        vec![
            AtomicValue::double(f64::from_bits(1)),
            exact_decimal(f64::from_bits(1)),
        ],
        vec![
            AtomicValue::float(f32::from_bits(1)),
            AtomicValue::double(tiniest_float),
            exact_decimal(tiniest_float),
        ],
        vec![parse(
            AtomicType::Decimal,
            "0.000000000000000000000000000001",
        )?],
        // An integer and the float it rounds to are different keys (QT3 `same-key-026`).
        vec![AtomicValue::integer(16_777_217_i64)],
        vec![
            AtomicValue::integer(16_777_216_i64),
            AtomicValue::double(16_777_216.0),
            AtomicValue::float(16_777_216.0_f32),
        ],
        vec![
            AtomicValue::double(f64::INFINITY),
            AtomicValue::float(f32::INFINITY),
        ],
        vec![
            AtomicValue::double(f64::NEG_INFINITY),
            AtomicValue::float(f32::NEG_INFINITY),
        ],
        vec![
            AtomicValue::double(f64::NAN),
            AtomicValue::double(f64::from_bits(0x7ff8_0000_0000_0001)),
            AtomicValue::float(f32::NAN),
        ],
    ];

    for group in &groups {
        for left in group {
            for right in group {
                assert!(same_key(left, right), "{left:?} and {right:?}");
                assert_eq!(
                    same_key_hash(left),
                    same_key_hash(right),
                    "{left:?} and {right:?} are one key but hash apart"
                );
            }
        }
    }
    for (index, group) in groups.iter().enumerate() {
        for other in groups.iter().skip(index + 1) {
            for left in group {
                for right in other {
                    assert!(!same_key(left, right), "{left:?} and {right:?}");
                    assert_ne!(
                        same_key_hash(left),
                        same_key_hash(right),
                        "{left:?} and {right:?} are different numbers with one hash"
                    );
                }
            }
        }
    }
    Ok(())
}

/// Within one process a key's hash does not change, however often or wherever it is computed.
#[test]
fn a_key_hashes_alike_every_time_within_a_process() -> Result<(), XdmError> {
    let keys = [
        AtomicValue::string("k"),
        AtomicValue::integer(42_i64),
        parse(AtomicType::Decimal, "0.1234567890123456789")?,
        AtomicValue::double(f64::NAN),
    ];
    let first: Vec<u64> = keys.iter().map(same_key_hash).collect();
    let again = std::thread::scope(|scope| {
        scope
            .spawn(|| keys.iter().map(same_key_hash).collect::<Vec<u64>>())
            .join()
    });
    assert_eq!(again.ok(), Some(first.clone()), "another thread agrees");
    assert_eq!(keys.iter().map(same_key_hash).collect::<Vec<u64>>(), first);
    Ok(())
}
