//! Tests for the date/time datatypes.

use super::TimezoneOffset;
use super::{Date, DateTime, GDay, GMonth, GMonthDay, GYear, GYearMonth, ParseDateTimeError, Time};
use crate::{DayTimeDuration, Decimal, Duration};
use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::error::Error;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

#[test]
fn from_str() -> Result<(), ParseDateTimeError> {
    assert_eq!(Time::from_str("00:00:00Z")?.to_string(), "00:00:00Z");
    assert_eq!(Time::from_str("00:00:00+00:00")?.to_string(), "00:00:00Z");
    assert_eq!(Time::from_str("00:00:00-00:00")?.to_string(), "00:00:00Z");
    assert_eq!(Time::from_str("00:00:00")?.to_string(), "00:00:00");
    assert_eq!(
        Time::from_str("00:00:00+02:00")?.to_string(),
        "00:00:00+02:00"
    );
    assert_eq!(
        Time::from_str("00:00:00+14:00")?.to_string(),
        "00:00:00+14:00"
    );
    assert_eq!(Time::from_str("24:00:00")?.to_string(), "00:00:00");
    assert_eq!(Time::from_str("24:00:00.00")?.to_string(), "00:00:00");
    assert_eq!(
        Time::from_str("23:59:59.9999999999")?.to_string(),
        "23:59:59.9999999999"
    );

    assert_eq!(Date::from_str("0001-01-01Z")?.to_string(), "0001-01-01Z");
    assert_eq!(Date::from_str("0001-01-01")?.to_string(), "0001-01-01");
    assert_eq!(
        DateTime::from_str("0001-01-01T00:00:00Z")?.to_string(),
        "0001-01-01T00:00:00Z"
    );
    assert_eq!(
        DateTime::from_str("0001-01-01T00:00:00")?.to_string(),
        "0001-01-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("1000000000-01-01T00:00:00")?.to_string(),
        "1000000000-01-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("2001-12-31T23:59:59")?.to_string(),
        "2001-12-31T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("2004-12-31T23:59:59")?.to_string(),
        "2004-12-31T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("1900-12-31T23:59:59")?.to_string(),
        "1900-12-31T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("2000-12-31T23:59:59")?.to_string(),
        "2000-12-31T23:59:59",
    );
    assert_eq!(
        DateTime::from_str("1899-12-31T23:59:59")?.to_string(),
        "1899-12-31T23:59:59"
    );

    assert_eq!(
        DateTime::from_str("2001-02-28T23:59:59")?.to_string(),
        "2001-02-28T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("2004-02-29T23:59:59")?.to_string(),
        "2004-02-29T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("1900-02-28T23:59:59")?.to_string(),
        "1900-02-28T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("2000-02-29T23:59:59")?.to_string(),
        "2000-02-29T23:59:59",
    );
    assert_eq!(
        DateTime::from_str("1899-02-28T23:59:59")?.to_string(),
        "1899-02-28T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("2001-03-01T00:00:00")?.to_string(),
        "2001-03-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("2004-03-01T00:00:00")?.to_string(),
        "2004-03-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("1900-03-01T00:00:00")?.to_string(),
        "1900-03-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("2000-03-01T00:00:00")?.to_string(),
        "2000-03-01T00:00:00",
    );
    assert_eq!(
        DateTime::from_str("1899-03-01T00:00:00")?.to_string(),
        "1899-03-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("-0899-03-01T00:00:00")?.to_string(),
        "-0899-03-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00.1234567")?.to_string(),
        "2000-01-01T00:00:00.1234567"
    );
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:12.1234567")?.to_string(),
        "2000-01-01T00:00:12.1234567"
    );
    assert_eq!(
        Time::from_str("01:02:03.1234567")?.to_string(),
        "01:02:03.1234567"
    );
    assert_eq!(
        Time::from_str("01:02:13.1234567")?.to_string(),
        "01:02:13.1234567"
    );

    assert_eq!(
        DateTime::from_str("-1000000000-01-01T00:00:00")?.to_string(),
        "-1000000000-01-01T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("-2001-12-31T23:59:59")?.to_string(),
        "-2001-12-31T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("-2004-12-31T23:59:59")?.to_string(),
        "-2004-12-31T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("-1900-12-31T23:59:59")?.to_string(),
        "-1900-12-31T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("-2000-12-31T23:59:59")?.to_string(),
        "-2000-12-31T23:59:59"
    );
    assert_eq!(
        DateTime::from_str("-1899-12-31T23:59:59")?.to_string(),
        "-1899-12-31T23:59:59"
    );

    assert_eq!(
        GYearMonth::from_str("-1899-12+01:00")?.to_string(),
        "-1899-12+01:00"
    );
    assert_eq!(GYearMonth::from_str("-1899-12")?.to_string(), "-1899-12");
    assert_eq!(GYear::from_str("-1899+01:00")?.to_string(), "-1899+01:00");
    assert_eq!(GYear::from_str("-1899")?.to_string(), "-1899");
    assert_eq!(
        GMonthDay::from_str("--01-01+01:00")?.to_string(),
        "--01-01+01:00"
    );
    assert_eq!(GMonthDay::from_str("--01-01")?.to_string(), "--01-01");
    assert_eq!(GDay::from_str("---01+01:00")?.to_string(), "---01+01:00");
    assert_eq!(GDay::from_str("---01")?.to_string(), "---01");
    assert_eq!(GMonth::from_str("--01+01:00")?.to_string(), "--01+01:00");
    assert_eq!(GMonth::from_str("--01")?.to_string(), "--01");

    assert!(GYear::from_str("02020").is_err());
    assert!(GYear::from_str("+2020").is_err());
    assert!(GYear::from_str("33").is_err());

    assert_eq!(Time::from_str("00:00:00+14:00")?, Time::MIN);
    assert_eq!(Time::from_str("24:00:00-14:00")?, Time::MAX);
    Ok(())
}

#[test]
fn to_be_bytes() -> Result<(), ParseDateTimeError> {
    assert_eq!(
        DateTime::from_be_bytes(DateTime::MIN.to_be_bytes()),
        DateTime::MIN
    );
    assert_eq!(
        DateTime::from_be_bytes(DateTime::MAX.to_be_bytes()),
        DateTime::MAX
    );
    assert_eq!(
        DateTime::from_be_bytes(DateTime::from_str("2022-01-03T01:02:03")?.to_be_bytes()),
        DateTime::from_str("2022-01-03T01:02:03")?
    );
    assert_eq!(Date::from_be_bytes(Date::MIN.to_be_bytes()), Date::MIN);
    assert_eq!(Date::from_be_bytes(Date::MAX.to_be_bytes()), Date::MAX);
    assert_eq!(
        Date::from_be_bytes(Date::from_str("2022-01-03")?.to_be_bytes()),
        Date::from_str("2022-01-03")?
    );
    assert_eq!(Time::from_be_bytes(Time::MIN.to_be_bytes()), Time::MIN);
    assert_eq!(Time::from_be_bytes(Time::MAX.to_be_bytes()), Time::MAX);
    assert_eq!(
        Time::from_be_bytes(Time::from_str("01:02:03")?.to_be_bytes()),
        Time::from_str("01:02:03")?
    );
    assert_eq!(
        GYearMonth::from_be_bytes(GYearMonth::MIN.to_be_bytes()),
        GYearMonth::MIN
    );
    assert_eq!(
        GYearMonth::from_be_bytes(GYearMonth::MAX.to_be_bytes()),
        GYearMonth::MAX
    );
    assert_eq!(GYear::from_be_bytes(GYear::MIN.to_be_bytes()), GYear::MIN);
    assert_eq!(GYear::from_be_bytes(GYear::MAX.to_be_bytes()), GYear::MAX);
    Ok(())
}

#[test]
fn equals() -> Result<(), ParseDateTimeError> {
    // The XSD 1.1 relation, exposed by `xsd_eq`: two values are equal only when they agree on
    // *having* a timezone. `PartialEq` implements the F&O relation instead, see
    // `equality_applies_the_implicit_timezone`.
    assert!(
        DateTime::from_str("2002-04-02T12:00:00-01:00")?
            .xsd_eq(DateTime::from_str("2002-04-02T17:00:00+04:00")?)
    );
    assert!(
        DateTime::from_str("2002-04-02T12:00:00-05:00")?
            .xsd_eq(DateTime::from_str("2002-04-02T23:00:00+06:00")?)
    );
    assert!(
        !DateTime::from_str("2002-04-02T12:00:00-05:00")?
            .xsd_eq(DateTime::from_str("2002-04-02T17:00:00-05:00")?)
    );
    assert!(
        DateTime::from_str("2002-04-02T12:00:00-05:00")?
            .xsd_eq(DateTime::from_str("2002-04-02T12:00:00-05:00")?)
    );
    assert!(
        DateTime::from_str("2002-04-02T23:00:00-04:00")?
            .xsd_eq(DateTime::from_str("2002-04-03T02:00:00-01:00")?)
    );
    assert!(
        DateTime::from_str("1999-12-31T24:00:00-05:00")?
            .xsd_eq(DateTime::from_str("2000-01-01T00:00:00-05:00")?)
    );
    assert!(
        !DateTime::from_str("2005-04-04T24:00:00-05:00")?
            .xsd_eq(DateTime::from_str("2005-04-04T00:00:00-05:00")?)
    );

    assert!(!Date::from_str("2004-12-25Z")?.xsd_eq(Date::from_str("2004-12-25+07:00")?));
    assert!(Date::from_str("2004-12-25-12:00")?.xsd_eq(Date::from_str("2004-12-26+12:00")?));

    assert!(!Time::from_str("08:00:00+09:00")?.xsd_eq(Time::from_str("17:00:00-06:00")?));
    assert!(Time::from_str("21:30:00+10:30")?.xsd_eq(Time::from_str("06:00:00-05:00")?));
    assert!(Time::from_str("24:00:00+01:00")?.xsd_eq(Time::from_str("00:00:00+01:00")?));

    assert!(Time::from_str("05:00:00-03:00")?.xsd_eq(Time::from_str("10:00:00+02:00")?));
    assert!(!Time::from_str("23:00:00-03:00")?.xsd_eq(Time::from_str("02:00:00Z")?));

    assert!(!GYearMonth::from_str("1986-02")?.xsd_eq(GYearMonth::from_str("1986-03")?));
    assert!(!GYearMonth::from_str("1978-03")?.xsd_eq(GYearMonth::from_str("1978-03Z")?));

    assert!(!GYear::from_str("2005-12:00")?.xsd_eq(GYear::from_str("2005+12:00")?));
    assert!(!GYear::from_str("1976-05:00")?.xsd_eq(GYear::from_str("1976")?));

    assert!(GMonthDay::from_str("--12-25-14:00")?.xsd_eq(GMonthDay::from_str("--12-26+10:00")?));
    assert!(!GMonthDay::from_str("--12-25")?.xsd_eq(GMonthDay::from_str("--12-26Z")?));

    assert!(!GMonth::from_str("--12-14:00")?.xsd_eq(GMonth::from_str("--12+10:00")?));
    assert!(!GMonth::from_str("--12")?.xsd_eq(GMonth::from_str("--12Z")?));

    assert!(!GDay::from_str("---25-14:00")?.xsd_eq(GDay::from_str("---25+10:00")?));
    assert!(!GDay::from_str("---12")?.xsd_eq(GDay::from_str("---12Z")?));
    Ok(())
}

/// Regression test for the F&O `op:*-equal` family: when exactly one operand carries an
/// explicit timezone, [F&O 3.1 §8.3](https://www.w3.org/TR/xpath-functions-31/#func-dateTime-equal)
/// mandates reading the other in the dynamic context's *implicit timezone*. Returning `false`
/// unconditionally — the old behaviour — made
/// `xs:dateTime('2000-01-01T00:00:00Z') eq xs:dateTime('2000-01-01T00:00:00')` answer `false`
/// and `distinct-values` keep the very same instant twice.
#[test]
fn equality_applies_the_implicit_timezone() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00Z")?,
        DateTime::from_str("2000-01-01T00:00:00")?
    );
    assert_eq!(
        Date::from_str("2000-01-01Z")?,
        Date::from_str("2000-01-01")?
    );
    assert_eq!(Time::from_str("12:00:00Z")?, Time::from_str("12:00:00")?);
    assert_eq!(
        GYearMonth::from_str("1978-03Z")?,
        GYearMonth::from_str("1978-03")?
    );
    assert_eq!(GMonth::from_str("--12Z")?, GMonth::from_str("--12")?);
    assert_eq!(GDay::from_str("---12Z")?, GDay::from_str("---12")?);

    // Equal values must hash equally, so that `distinct-values` collapses them.
    let mut hasher_with_timezone = DefaultHasher::new();
    DateTime::from_str("2000-01-01T00:00:00Z")?.hash(&mut hasher_with_timezone);
    let mut hasher_without_timezone = DefaultHasher::new();
    DateTime::from_str("2000-01-01T00:00:00")?.hash(&mut hasher_without_timezone);
    assert_eq!(
        hasher_with_timezone.finish(),
        hasher_without_timezone.finish()
    );

    // A non-UTC implicit timezone shifts the timezone-less operand instead.
    let plus_one = TimezoneOffset::new(60)?;
    let utc = DateTime::from_str("2000-01-01T00:00:00Z")?;
    let bare = DateTime::from_str("2000-01-01T00:00:00")?;
    assert!(!utc.equal_with_implicit_timezone(bare, plus_one));
    assert!(DateTime::from_str("2000-01-01T01:00:00")?.equal_with_implicit_timezone(utc, plus_one));

    // The XSD relation is unchanged: a timezoned value never equals a timezone-less one.
    assert!(!utc.xsd_eq(bare));
    Ok(())
}

/// Regression test for `op:subtract-dateTimes` / `-dates` / `-times`
/// ([F&O 3.1 §8.4](https://www.w3.org/TR/xpath-functions-31/#func-subtract-dateTimes)): a
/// missing timezone is filled in from the implicit timezone instead of making the subtraction
/// fail (`FODT0001`).
#[test]
fn subtraction_applies_the_implicit_timezone() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00Z")?
            .checked_sub(DateTime::from_str("1999-12-31T00:00:00")?),
        Some(DayTimeDuration::from_str("P1D")?)
    );
    assert_eq!(
        DateTime::from_str("1999-12-31T00:00:00")?
            .checked_sub(DateTime::from_str("2000-01-01T00:00:00Z")?),
        Some(DayTimeDuration::from_str("-P1D")?)
    );
    assert_eq!(
        Date::from_str("2000-01-01Z")?.checked_sub(Date::from_str("1999-12-31")?),
        Some(DayTimeDuration::from_str("P1D")?)
    );
    assert_eq!(
        Time::from_str("12:00:00Z")?.checked_sub(Time::from_str("11:00:00")?),
        Some(DayTimeDuration::from_str("PT1H")?)
    );

    // With an implicit timezone of +01:00, `1999-12-31T00:00:00` is read as
    // `1999-12-31T00:00:00+01:00`, i.e. `1999-12-30T23:00:00Z`, one hour *before* the UTC
    // reading — so the difference grows from 24 to 25 hours.
    let plus_one = TimezoneOffset::new(60)?;
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00Z")?.checked_sub_with_implicit_timezone(
            DateTime::from_str("1999-12-31T00:00:00")?,
            plus_one
        ),
        Some(DayTimeDuration::from_str("PT25H")?)
    );
    Ok(())
}

#[test]
fn cmp() -> Result<(), ParseDateTimeError> {
    // The XSD 1.1 partial order, exposed by `xsd_partial_cmp`: indeterminate whenever the
    // ±14:00 window of a timezone-less value straddles a timezoned one.
    assert_eq!(
        Date::from_str("2004-12-25Z")?.xsd_partial_cmp(Date::from_str("2004-12-25-05:00")?),
        Some(Ordering::Less)
    );
    assert_ne!(
        Date::from_str("2004-12-25-12:00")?.xsd_partial_cmp(Date::from_str("2004-12-26+12:00")?),
        Some(Ordering::Less)
    );

    assert_eq!(
        Date::from_str("2004-12-25Z")?.xsd_partial_cmp(Date::from_str("2004-12-25+07:00")?),
        Some(Ordering::Greater)
    );
    assert_ne!(
        Date::from_str("2004-12-25-12:00")?.xsd_partial_cmp(Date::from_str("2004-12-26+12:00")?),
        Some(Ordering::Greater)
    );

    assert_ne!(
        Time::from_str("12:00:00")?.xsd_partial_cmp(Time::from_str("23:00:00+06:00")?),
        Some(Ordering::Less)
    );
    assert_eq!(
        Time::from_str("11:00:00-05:00")?.xsd_partial_cmp(Time::from_str("17:00:00Z")?),
        Some(Ordering::Less)
    );
    assert_ne!(
        Time::from_str("23:59:59")?.xsd_partial_cmp(Time::from_str("24:00:00")?),
        Some(Ordering::Less)
    );

    assert_ne!(
        Time::from_str("08:00:00+09:00")?.xsd_partial_cmp(Time::from_str("17:00:00-06:00")?),
        Some(Ordering::Greater)
    );

    assert_eq!(
        GMonthDay::from_str("--12-12+13:00")?
            .xsd_partial_cmp(GMonthDay::from_str("--12-12+11:00")?),
        Some(Ordering::Less)
    );
    assert_eq!(
        GDay::from_str("---15")?.xsd_partial_cmp(GDay::from_str("---16")?),
        Some(Ordering::Less)
    );
    assert_eq!(
        GDay::from_str("---15-13:00")?.xsd_partial_cmp(GDay::from_str("---16+13:00")?),
        Some(Ordering::Greater)
    );
    assert_eq!(
        GDay::from_str("---15-11:00")?.xsd_partial_cmp(GDay::from_str("---16+13:00")?),
        Some(Ordering::Equal)
    );
    assert_eq!(
        GDay::from_str("---15-13:00")?.xsd_partial_cmp(GDay::from_str("---16")?),
        None
    );
    Ok(())
}

/// Regression test for `op:*-less-than` / `-greater-than`
/// ([F&O 3.1 §8.3](https://www.w3.org/TR/xpath-functions-31/#func-dateTime-less-than)): the
/// implicit timezone makes *every* pair comparable, so `fn:min`, `fn:max` and sorting never
/// see the XSD partial order's indeterminate cases (which used to surface as `FORG0006`).
#[test]
fn ordering_applies_the_implicit_timezone() -> Result<(), Box<dyn Error>> {
    assert!(
        DateTime::from_str("2000-01-01T00:00:00Z")? < DateTime::from_str("2000-01-01T05:00:00")?
    );
    assert_ne!(
        DateTime::from_str("2000-01-01T00:00:00Z")?
            .partial_cmp(&DateTime::from_str("2000-01-01T05:00:00")?),
        Some(Ordering::Greater)
    );
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00Z")?
            .partial_cmp(&DateTime::from_str("2000-01-01T05:00:00")?),
        Some(Ordering::Less)
    );
    assert_eq!(
        Time::from_str("12:00:00")?.partial_cmp(&Time::from_str("23:00:00+06:00")?),
        Some(Ordering::Less)
    );

    // Indeterminate under XSD, determinate under F&O.
    assert_eq!(
        GDay::from_str("---15-13:00")?.xsd_partial_cmp(GDay::from_str("---16")?),
        None
    );
    assert_eq!(
        GDay::from_str("---15-13:00")?
            .compare_with_implicit_timezone(GDay::from_str("---16")?, TimezoneOffset::UTC),
        Ordering::Less
    );

    // A different implicit timezone can flip the outcome.
    let minus_five = TimezoneOffset::new(-5 * 60)?;
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00Z")?.compare_with_implicit_timezone(
            DateTime::from_str("1999-12-31T20:00:00")?,
            TimezoneOffset::UTC
        ),
        Ordering::Greater
    );
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00Z")?
            .compare_with_implicit_timezone(DateTime::from_str("1999-12-31T20:00:00")?, minus_five),
        Ordering::Less
    );
    Ok(())
}

#[test]
fn year() -> Result<(), ParseDateTimeError> {
    assert_eq!(
        DateTime::from_str("1999-05-31T13:20:00-05:00")?.year(),
        1999
    );
    assert_eq!(
        DateTime::from_str("1999-05-31T21:30:00-05:00")?.year(),
        1999
    );
    assert_eq!(DateTime::from_str("1999-12-31T19:20:00")?.year(), 1999);
    assert_eq!(DateTime::from_str("1999-12-31T24:00:00")?.year(), 2000);
    assert_eq!(DateTime::from_str("-0002-06-06T00:00:00")?.year(), -2);

    assert_eq!(Date::from_str("1999-05-31")?.year(), 1999);
    assert_eq!(Date::from_str("2000-01-01+05:00")?.year(), 2000);
    assert_eq!(Date::from_str("-0002-06-01")?.year(), -2);

    assert_eq!(GYear::from_str("-0002")?.year(), -2);
    assert_eq!(GYearMonth::from_str("-0002-02")?.year(), -2);
    Ok(())
}

#[test]
fn month() -> Result<(), ParseDateTimeError> {
    assert_eq!(DateTime::from_str("1999-05-31T13:20:00-05:00")?.month(), 5);
    assert_eq!(DateTime::from_str("1999-12-31T19:20:00-05:00")?.month(), 12);

    assert_eq!(Date::from_str("1999-05-31-05:00")?.month(), 5);
    assert_eq!(Date::from_str("2000-01-01+05:00")?.month(), 1);

    assert_eq!(GMonth::from_str("--02")?.month(), 2);
    assert_eq!(GYearMonth::from_str("-0002-02")?.month(), 2);
    assert_eq!(GMonthDay::from_str("--02-03")?.month(), 2);
    Ok(())
}

#[test]
fn day() -> Result<(), ParseDateTimeError> {
    assert_eq!(DateTime::from_str("1999-05-31T13:20:00-05:00")?.day(), 31);
    assert_eq!(DateTime::from_str("1999-12-31T20:00:00-05:00")?.day(), 31);

    assert_eq!(Date::from_str("1999-05-31-05:00")?.day(), 31);
    assert_eq!(Date::from_str("2000-01-01+05:00")?.day(), 1);

    assert_eq!(GDay::from_str("---03")?.day(), 3);
    assert_eq!(GMonthDay::from_str("--02-03")?.day(), 3);
    Ok(())
}

#[test]
fn hour() -> Result<(), ParseDateTimeError> {
    assert_eq!(DateTime::from_str("1999-05-31T08:20:00-05:00")?.hour(), 8);
    assert_eq!(DateTime::from_str("1999-12-31T21:20:00-05:00")?.hour(), 21);
    assert_eq!(DateTime::from_str("1999-12-31T12:00:00")?.hour(), 12);
    assert_eq!(DateTime::from_str("1999-12-31T24:00:00")?.hour(), 0);

    assert_eq!(Time::from_str("11:23:00-05:00")?.hour(), 11);
    assert_eq!(Time::from_str("21:23:00-05:00")?.hour(), 21);
    assert_eq!(Time::from_str("01:23:00+05:00")?.hour(), 1);
    assert_eq!(Time::from_str("24:00:00")?.hour(), 0);
    Ok(())
}

#[test]
fn minute() -> Result<(), ParseDateTimeError> {
    assert_eq!(
        DateTime::from_str("1999-05-31T13:20:00-05:00")?.minute(),
        20
    );
    assert_eq!(
        DateTime::from_str("1999-05-31T13:30:00+05:30")?.minute(),
        30
    );

    assert_eq!(Time::from_str("13:00:00Z")?.minute(), 0);
    Ok(())
}

#[test]
fn second() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("1999-05-31T13:20:00-05:00")?.second(),
        Decimal::from(0)
    );

    assert_eq!(
        Time::from_str("13:20:10.5")?.second(),
        Decimal::from_str("10.5")?
    );
    Ok(())
}

#[test]
fn timezone() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("1999-05-31T13:20:00-05:00")?.timezone(),
        Some(DayTimeDuration::from_str("-PT5H")?)
    );
    assert_eq!(
        DateTime::from_str("2000-06-12T13:20:00Z")?.timezone(),
        Some(DayTimeDuration::from_str("PT0S")?)
    );
    assert_eq!(DateTime::from_str("2004-08-27T00:00:00")?.timezone(), None);

    assert_eq!(
        Date::from_str("1999-05-31-05:00")?.timezone(),
        Some(DayTimeDuration::from_str("-PT5H")?)
    );
    assert_eq!(
        Date::from_str("2000-06-12Z")?.timezone(),
        Some(DayTimeDuration::from_str("PT0S")?)
    );

    assert_eq!(
        Time::from_str("13:20:00-05:00")?.timezone(),
        Some(DayTimeDuration::from_str("-PT5H")?)
    );
    assert_eq!(Time::from_str("13:20:00")?.timezone(), None);
    Ok(())
}

#[test]
fn sub() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("2000-10-30T06:12:00-05:00")?
            .checked_sub(DateTime::from_str("1999-11-28T09:00:00Z")?),
        Some(DayTimeDuration::from_str("P337DT2H12M")?)
    );

    assert_eq!(
        Date::from_str("2000-10-30")?.checked_sub(Date::from_str("1999-11-28")?),
        Some(DayTimeDuration::from_str("P337D")?)
    );
    assert_eq!(
        Date::from_str("2000-10-30+05:00")?.checked_sub(Date::from_str("1999-11-28Z")?),
        Some(DayTimeDuration::from_str("P336DT19H")?)
    );
    assert_eq!(
        Date::from_str("2000-10-15-05:00")?.checked_sub(Date::from_str("2000-10-10+02:00")?),
        Some(DayTimeDuration::from_str("P5DT7H")?)
    );

    assert_eq!(
        Time::from_str("11:12:00Z")?.checked_sub(Time::from_str("04:00:00-05:00")?),
        Some(DayTimeDuration::from_str("PT2H12M")?)
    );
    assert_eq!(
        Time::from_str("11:00:00-05:00")?.checked_sub(Time::from_str("21:30:00+05:30")?),
        Some(DayTimeDuration::from_str("PT0S")?)
    );
    assert_eq!(
        Time::from_str("17:00:00-06:00")?.checked_sub(Time::from_str("08:00:00+09:00")?),
        Some(DayTimeDuration::from_str("P1D")?)
    );
    assert_eq!(
        Time::from_str("24:00:00")?.checked_sub(Time::from_str("23:59:59")?),
        Some(DayTimeDuration::from_str("-PT23H59M59S")?)
    );
    Ok(())
}

#[test]
fn add_duration() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("2000-01-12T12:13:14Z")?
            .checked_add_duration(Duration::from_str("P1Y3M5DT7H10M3.3S")?),
        Some(DateTime::from_str("2001-04-17T19:23:17.3Z")?)
    );
    assert_eq!(
        Date::from_str("2000-01-01")?.checked_add_duration(Duration::from_str("-P3M")?),
        Some(Date::from_str("1999-10-01")?)
    );
    assert_eq!(
        Date::from_str("2000-01-12")?.checked_add_duration(Duration::from_str("PT33H")?),
        Some(Date::from_str("2000-01-13")?)
    );
    assert_eq!(
        Date::from_str("2000-03-30")?.checked_add_duration(Duration::from_str("P1D")?),
        Some(Date::from_str("2000-03-31")?)
    );
    assert_eq!(
        Date::from_str("2000-03-31")?.checked_add_duration(Duration::from_str("P1M")?),
        Some(Date::from_str("2000-04-30")?)
    );
    assert_eq!(
        Date::from_str("2000-03-30")?.checked_add_duration(Duration::from_str("P1M")?),
        Some(Date::from_str("2000-04-30")?)
    );
    assert_eq!(
        Date::from_str("2000-04-30")?.checked_add_duration(Duration::from_str("P1D")?),
        Some(Date::from_str("2000-05-01")?)
    );

    assert_eq!(
        DateTime::from_str("2000-10-30T11:12:00")?
            .checked_add_duration(Duration::from_str("P1Y2M")?),
        Some(DateTime::from_str("2001-12-30T11:12:00")?)
    );
    assert_eq!(
        DateTime::from_str("2000-10-30T11:12:00")?
            .checked_add_duration(Duration::from_str("P3DT1H15M")?),
        Some(DateTime::from_str("2000-11-02T12:27:00")?)
    );

    assert_eq!(
        Date::from_str("2000-10-30")?.checked_add_duration(Duration::from_str("P1Y2M")?),
        Some(Date::from_str("2001-12-30")?)
    );
    assert_eq!(
        Date::from_str("2004-10-30Z")?.checked_add_duration(Duration::from_str("P2DT2H30M0S")?),
        Some(Date::from_str("2004-11-01Z")?)
    );

    assert_eq!(
        Time::from_str("11:12:00")?.checked_add_duration(Duration::from_str("P3DT1H15M")?),
        Some(Time::from_str("12:27:00")?)
    );
    assert_eq!(
        Time::from_str("23:12:00+03:00")?.checked_add_duration(Duration::from_str("P1DT3H15M")?),
        Some(Time::from_str("02:27:00+03:00")?)
    );

    // End-of-month clamping (2000-01-31 + P1M = 2000-02-29 in a leap year).
    assert_eq!(
        Date::from_str("2000-01-31")?.checked_add_duration(Duration::from_str("P1M")?),
        Some(Date::from_str("2000-02-29")?)
    );
    Ok(())
}

#[test]
fn sub_duration() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("2000-10-30T11:12:00")?
            .checked_sub_duration(Duration::from_str("P1Y2M")?),
        Some(DateTime::from_str("1999-08-30T11:12:00")?)
    );
    assert_eq!(
        DateTime::from_str("2000-10-30T11:12:00")?
            .checked_sub_duration(Duration::from_str("P3DT1H15M")?),
        Some(DateTime::from_str("2000-10-27T09:57:00")?)
    );

    assert_eq!(
        Date::from_str("2000-10-30")?.checked_sub_duration(Duration::from_str("P1Y2M")?),
        Some(Date::from_str("1999-08-30")?)
    );
    assert_eq!(
        Date::from_str("2000-02-29Z")?.checked_sub_duration(Duration::from_str("P1Y")?),
        Some(Date::from_str("1999-02-28Z")?)
    );
    assert_eq!(
        Date::from_str("2000-10-31-05:00")?.checked_sub_duration(Duration::from_str("P1Y1M")?),
        Some(Date::from_str("1999-09-30-05:00")?)
    );
    assert_eq!(
        Date::from_str("2000-10-30")?.checked_sub_duration(Duration::from_str("P3DT1H15M")?),
        Some(Date::from_str("2000-10-26")?)
    );

    assert_eq!(
        Time::from_str("11:12:00")?.checked_sub_duration(Duration::from_str("P3DT1H15M")?),
        Some(Time::from_str("09:57:00")?)
    );
    assert_eq!(
        Time::from_str("08:20:00-05:00")?.checked_sub_duration(Duration::from_str("P23DT10H10M")?),
        Some(Time::from_str("22:10:00-05:00")?)
    );
    Ok(())
}

#[test]
fn adjust() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        DateTime::from_str("2002-03-07T10:00:00-07:00")?
            .adjust(Some(DayTimeDuration::from_str("PT10H")?.try_into()?)),
        Some(DateTime::from_str("2002-03-08T03:00:00+10:00")?)
    );
    assert_eq!(
        DateTime::from_str("2002-03-07T00:00:00+01:00")?
            .adjust(Some(DayTimeDuration::from_str("-PT8H")?.try_into()?)),
        Some(DateTime::from_str("2002-03-06T15:00:00-08:00")?)
    );
    assert_eq!(
        DateTime::from_str("2002-03-07T10:00:00")?.adjust(None),
        Some(DateTime::from_str("2002-03-07T10:00:00")?)
    );
    assert_eq!(
        DateTime::from_str("2002-03-07T10:00:00-07:00")?.adjust(None),
        Some(DateTime::from_str("2002-03-07T10:00:00")?)
    );

    assert_eq!(
        Date::from_str("2002-03-07")?
            .adjust(Some(DayTimeDuration::from_str("-PT10H")?.try_into()?)),
        Some(Date::from_str("2002-03-07-10:00")?)
    );
    assert_eq!(
        Date::from_str("2002-03-07-07:00")?
            .adjust(Some(DayTimeDuration::from_str("-PT10H")?.try_into()?)),
        Some(Date::from_str("2002-03-06-10:00")?)
    );
    assert_eq!(
        Date::from_str("2002-03-07")?.adjust(None),
        Some(Date::from_str("2002-03-07")?)
    );
    assert_eq!(
        Date::from_str("2002-03-07-07:00")?.adjust(None),
        Some(Date::from_str("2002-03-07")?)
    );

    assert_eq!(
        Time::from_str("10:00:00")?.adjust(Some(DayTimeDuration::from_str("-PT10H")?.try_into()?)),
        Some(Time::from_str("10:00:00-10:00")?)
    );
    assert_eq!(
        Time::from_str("10:00:00-07:00")?
            .adjust(Some(DayTimeDuration::from_str("-PT10H")?.try_into()?)),
        Some(Time::from_str("07:00:00-10:00")?)
    );
    assert_eq!(
        Time::from_str("10:00:00")?.adjust(None),
        Some(Time::from_str("10:00:00")?)
    );
    assert_eq!(
        Time::from_str("10:00:00-07:00")?.adjust(None),
        Some(Time::from_str("10:00:00")?)
    );
    assert_eq!(
        Time::from_str("10:00:00-07:00")?
            .adjust(Some(DayTimeDuration::from_str("PT10H")?.try_into()?)),
        Some(Time::from_str("03:00:00+10:00")?)
    );
    Ok(())
}

#[test]
fn time_from_datetime() -> Result<(), ParseDateTimeError> {
    assert_eq!(
        Time::from(DateTime::MIN),
        Time::from_str("19:51:08.312696284115894272-14:00")?
    );
    assert_eq!(
        Time::from(DateTime::MAX),
        Time::from_str("04:08:51.687303715884105727+14:00")?
    );
    Ok(())
}

#[test]
fn date_from_datetime() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        Date::try_from(
            DateTime::MIN
                .checked_add_day_time_duration(DayTimeDuration::from_str("P1D")?)
                .expect("no overflow")
        )?,
        Date::MIN
    );
    assert_eq!(Date::try_from(DateTime::MAX)?, Date::MAX);
    Ok(())
}

#[test]
fn g_year_month_from_date() {
    assert_eq!(GYearMonth::from(Date::MIN), GYearMonth::MIN);
    assert_eq!(GYearMonth::from(Date::MAX), GYearMonth::MAX);
}

#[test]
fn g_year_from_g_year_month() -> Result<(), ParseDateTimeError> {
    assert_eq!(GYear::try_from(GYearMonth::MIN)?, GYear::MIN);
    assert_eq!(
        GYear::try_from(GYearMonth::from_str("5391559471918-12+14:00")?)?,
        GYear::MAX
    );
    Ok(())
}

#[test]
fn now() -> Result<(), ParseDateTimeError> {
    let now = DateTime::now();
    assert!(DateTime::from_str("2022-01-01T00:00:00Z")? < now);
    assert!(now < DateTime::from_str("2100-01-01T00:00:00Z")?);
    Ok(())
}

#[test]
fn minimally_conformant() -> Result<(), ParseDateTimeError> {
    // Nonnegative year values less than 10000.
    assert_eq!(GYear::from_str("9999")?.to_string(), "9999");
    assert_eq!(
        DateTime::from_str("9999-12-31T23:59:59Z")?.to_string(),
        "9999-12-31T23:59:59Z"
    );

    // Second values to milliseconds.
    assert_eq!(
        Time::from_str("00:00:00.678Z")?.to_string(),
        "00:00:00.678Z"
    );
    assert_eq!(
        DateTime::from_str("2000-01-01T00:00:00.678Z")?.to_string(),
        "2000-01-01T00:00:00.678Z"
    );
    Ok(())
}

/// A syntactically well-formed year that overflows the internal representation must be
/// distinguishable, via [`ParseDateTimeError::is_overflow`], from a genuinely malformed
/// lexical form -- so that a downstream XPath/XQuery consumer can raise
/// [`FODT0001`](https://www.w3.org/TR/xpath-functions-31/#ERRFODT0001) instead of the
/// generic invalid-lexical-value error ([`FORG0001`](https://www.w3.org/TR/xpath-functions-31/#ERRFORG0001)).
#[test]
fn year_overflow_is_distinguishable_from_lexical_errors() {
    // A 21-digit year: far more digits than `i64` (19 digits max) can hold.
    assert!(
        DateTime::from_str("999999999999999999999-01-01T00:00:00Z")
            .expect_err("21 nines overflows i64")
            .is_overflow()
    );
    assert!(
        DateTime::from_str("-999999999999999999999-01-01T00:00:00Z")
            .expect_err("21 nines overflows i64")
            .is_overflow()
    );
    assert!(
        Date::from_str("999999999999999999999-01-01")
            .expect_err("21 nines overflows i64")
            .is_overflow()
    );
    assert!(
        GYear::from_str("999999999999999999999")
            .expect_err("21 nines overflows i64")
            .is_overflow()
    );
    assert!(
        GYearMonth::from_str("999999999999999999999-01")
            .expect_err("21 nines overflows i64")
            .is_overflow()
    );
    assert!(
        GYear::from_str("-999999999999999999999")
            .expect_err("21 nines overflows i64")
            .is_overflow()
    );

    // A year that fits `i64` (13 digits) but is far beyond the ~5.39e12-year range the
    // internal `Decimal`-encoded timeline can hold is *also* an overflow -- this was already
    // classified correctly internally, `is_overflow` just makes it observable.
    assert!(
        DateTime::from_str("9999999999999-01-01T00:00:00Z")
            .expect_err("13 nines is beyond the ~5.39e12-year internal timeline range")
            .is_overflow()
    );
    assert!(
        DateTime::from_str("-9999999999999-01-01T00:00:00Z")
            .expect_err("13 nines is beyond the ~5.39e12-year internal timeline range")
            .is_overflow()
    );

    // Genuinely malformed lexical forms, and semantically-invalid-but-well-formed ones, are
    // not overflows.
    assert!(
        !DateTime::from_str("not-a-date")
            .expect_err("not a date at all")
            .is_overflow()
    );
    assert!(
        !GYear::from_str("33")
            .expect_err("too few digits")
            .is_overflow()
    );
    assert!(
        !DateTime::from_str("2020-13-01T00:00:00Z")
            .expect_err("month 13 is out of range")
            .is_overflow()
    );
    // Invalid day-of-month (2020 is a leap year, so this is `InvalidDayOfMonth`, not a
    // generic lexical message, but it is still not an overflow).
    assert!(
        !DateTime::from_str("2020-02-30T00:00:00Z")
            .expect_err("2020 is a leap year, but February still stops at 29")
            .is_overflow()
    );
}

/// [XSD 1.0 originally specified](https://www.w3.org/TR/2001/REC-xmlschema-2-20010502/#gMonth)
/// `gMonth` as `'--' monthFrag ('--')? timezoneFrag?` — a redundant trailing `--`
/// placeholder for the day field `gMonth` has no room for. A later erratum
/// ([W3C Bug 6901](https://www.w3.org/Bugs/Public/show_bug.cgi?id=6901)) dropped it from the
/// grammar, and this parser follows the modern, erratum'd production only: the withdrawn
/// trailing `--` is a lexical error, exactly as the W3C XML Schema Test Suite's own
/// `gMonth_*` facet tests (`Facets/gMonth/`, e.g. `gMonth_maxExclusive002_208`) — filed
/// against the same bug — require.
#[test]
fn g_month_rejects_the_withdrawn_trailing_double_dash() -> Result<(), ParseDateTimeError> {
    // gMonth002.xml's `--03--` no longer parses; only the modern `--03` does.
    assert!(GMonth::from_str("--03--").is_err());
    assert_eq!(GMonth::from_str("--03")?.to_string(), "--03");
    // gMonth004.xml's `--05---05:00` (the withdrawn `--` immediately followed by a negative
    // timezone, so three dashes appear in a row) no longer parses either; only the modern
    // `--05-05:00` does.
    assert!(GMonth::from_str("--05---05:00").is_err());
    assert_eq!(GMonth::from_str("--05-05:00")?.to_string(), "--05-05:00");
    // The withdrawn separator is rejected the same way composed with `Z` and a positive
    // offset.
    assert!(GMonth::from_str("--07--Z").is_err());
    assert_eq!(GMonth::from_str("--07Z")?.to_string(), "--07Z");
    assert!(GMonth::from_str("--07--+05:00").is_err());
    assert_eq!(GMonth::from_str("--07+05:00")?.to_string(), "--07+05:00");

    // An out-of-range month is rejected regardless: adding the withdrawn separator does not
    // make an otherwise-invalid value any more invalid.
    assert!(GMonth::from_str("--13--").is_err());
    assert!(GMonth::from_str("--13").is_err());
    Ok(())
}

/// [XSD 1.1 §3.3.15](https://www.w3.org/TR/xmlschema11-2/#gMonthDay) requires only that a
/// `gMonthDay`'s day be possible in its month in *some* year, so February 29 is legal (it
/// occurs in leap years) even though no `xs:date` year is specified. The W3C XML Schema Test
/// Suite agrees (`msData/datatypes/gMonthDay004.xml`: `--02-29`, `expected validity="valid"`).
#[test]
fn g_month_day_allows_february_29_but_rejects_its_invalid_neighbors()
-> Result<(), ParseDateTimeError> {
    assert_eq!(GMonthDay::from_str("--02-29")?.to_string(), "--02-29");
    // February 30 never occurs in any year.
    assert!(GMonthDay::from_str("--02-30").is_err());
    // April 31 never occurs in any year either (April always has 30 days).
    assert!(GMonthDay::from_str("--04-31").is_err());
    // February 29 must still roundtrip through the value (not just parse).
    assert_eq!(GMonthDay::from_str("--02-29")?.day(), 29);
    assert_eq!(GMonthDay::from_str("--02-29")?.month(), 2);
    Ok(())
}

/// Audits `Date`/`DateTime`/`Time` `+`/`-` `Duration` for silent saturation: overflow must
/// always surface as `None`, never as a silently clamped or wrapped-around `Some` value.
#[test]
fn date_time_duration_arithmetic_overflows_cleanly_rather_than_saturating()
-> Result<(), Box<dyn Error>> {
    // A year-month duration far larger than the ~5.39e12-year internal range. It parses
    // successfully on its own (`Duration::from_str` never sees a `DateTime`'s narrower
    // range), but applying it must overflow to `None`.
    let huge = Duration::from_str("P9000000000000Y")?;
    let base = DateTime::from_str("2000-01-01T00:00:00Z")?;
    assert_eq!(base.checked_add_duration(huge), None);
    assert_eq!(base.checked_sub_duration(huge), None);
    assert_eq!(
        Date::from_str("2000-01-01")?.checked_add_duration(huge),
        None
    );
    assert_eq!(Time::from_str("00:00:00")?.checked_add_duration(huge), None);
    assert_eq!(Time::from_str("00:00:00")?.checked_sub_duration(huge), None);

    // Boundary check on the day-time-only fast path: one more second than `DateTime::MAX`
    // (respectively one fewer than `DateTime::MIN`) must overflow too, not silently clamp.
    assert_eq!(
        DateTime::MAX.checked_add_duration(Duration::from_str("PT1S")?),
        None
    );
    assert_eq!(
        DateTime::MIN.checked_sub_duration(Duration::from_str("PT1S")?),
        None
    );
    Ok(())
}

/// Regression test for the `endOfDayFrag` production
/// ([XSD 1.1 Part 2 §D.3](https://www.w3.org/TR/xmlschema11-2/#dateTime-lexical-mapping)
/// production [17]): `endOfDayFrag ::= '24:00:00' ('.' '0'+)?`, so hour 24 is legal only when
/// **both** the minute and the second are zero. The guard used to be a conjunction (`minute
/// != 0 && second != 0`), which silently accepted `24:30:00` / `24:00:30` and normalised them
/// into the next day.
#[test]
fn hour_24_requires_zero_minutes_and_seconds() -> Result<(), ParseDateTimeError> {
    for lexical in [
        "2020-01-01T24:30:00",
        "2020-01-01T24:00:30",
        "2020-01-01T24:30:30",
        "2020-01-01T24:00:00.5",
        "2020-01-01T24:01:00Z",
        "2020-01-01T24:00:01+02:00",
    ] {
        assert!(
            DateTime::from_str(lexical).is_err(),
            "{lexical} is outside the xs:dateTime lexical space"
        );
    }
    for lexical in [
        "24:30:00",
        "24:00:30",
        "24:30:30",
        "24:00:00.5",
        "24:01:00Z",
        "24:00:01+02:00",
    ] {
        assert!(
            Time::from_str(lexical).is_err(),
            "{lexical} is outside the xs:time lexical space"
        );
    }

    // The one legal end-of-day form still normalises to the next day / midnight.
    assert_eq!(
        DateTime::from_str("2020-01-01T24:00:00")?.to_string(),
        "2020-01-02T00:00:00"
    );
    assert_eq!(
        DateTime::from_str("2020-01-01T24:00:00.0Z")?.to_string(),
        "2020-01-02T00:00:00Z"
    );
    assert_eq!(Time::from_str("24:00:00")?.to_string(), "00:00:00");
    Ok(())
}
