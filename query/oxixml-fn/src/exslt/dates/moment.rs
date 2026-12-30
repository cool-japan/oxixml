//! A date or time in one of the forms of XML Schema, and arithmetic with it.

use super::duration::Duration;
use std::fmt;

pub(super) const NANOS_PER_SECOND: i64 = 1_000_000_000;
const NANOS_PER_DAY: i64 = 86_400 * NANOS_PER_SECOND;

/// Which components a [`Moment`] has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    DateTime,
    Date,
    YearMonth,
    Year,
    MonthDay,
    Month,
    Day,
    Time,
}

impl Form {
    /// The form with the components given, if there is one.
    pub(super) fn with(year: bool, month: bool, day: bool, time: bool) -> Option<Self> {
        Some(match (year, month, day, time) {
            (true, true, true, true) => Self::DateTime,
            (true, true, true, false) => Self::Date,
            (true, true, false, false) => Self::YearMonth,
            (true, false, false, false) => Self::Year,
            (false, true, true, false) => Self::MonthDay,
            (false, true, false, false) => Self::Month,
            (false, false, true, false) => Self::Day,
            (false, false, false, true) => Self::Time,
            _ => return None,
        })
    }
}

/// A date or time. What its form does not have is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Moment {
    pub(super) form: Form,
    pub(super) year: Option<i64>,
    pub(super) month: Option<u8>,
    pub(super) day: Option<u8>,
    /// Nanoseconds since midnight.
    pub(super) time: Option<i64>,
    /// Minutes the zone is ahead of UTC.
    pub(super) zone: Option<i32>,
}

/// The years this module calculates with, far beyond what a stylesheet formats and far from
/// where a day count would overflow.
const YEARS: std::ops::RangeInclusive<i64> = -1_000_000..=1_000_000;

impl Moment {
    /// The moment of these components, if they are in range.
    pub(super) fn new(
        year: Option<i64>,
        month: Option<u8>,
        day: Option<u8>,
        time: Option<i64>,
        zone: Option<i32>,
    ) -> Option<Self> {
        let form = Form::with(
            year.is_some(),
            month.is_some(),
            day.is_some(),
            time.is_some(),
        )?;
        let moment = Self {
            form,
            year,
            month,
            day,
            time,
            zone,
        };
        let valid = year.is_none_or(|year| YEARS.contains(&year))
            && month.is_none_or(|month| (1..=12).contains(&month))
            // `--02-29` is a day that exists, in some years.
            && day.is_none_or(|day| {
                (1..=days_in_month(year.unwrap_or(2000), month.unwrap_or(1))).contains(&day)
            })
            && time.is_none_or(|time| (0..=NANOS_PER_DAY).contains(&time))
            && zone.is_none_or(|zone| zone.abs() <= 14 * 60);
        if !valid {
            return None;
        }
        match time {
            // 24:00:00 is the first instant of the next day.
            Some(NANOS_PER_DAY) => {
                let midnight = Self {
                    time: Some(0),
                    ..moment
                };
                match form {
                    Form::DateTime => midnight.plus(Duration::days(1)),
                    _ => Some(midnight),
                }
            }
            _ => Some(moment),
        }
    }

    /// Reads a lexical form of `xs:dateTime`, `xs:date`, `xs:time`, `xs:gYearMonth`, `xs:gYear`,
    /// `xs:gMonthDay`, `xs:gMonth` or `xs:gDay`.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let mut rest = Rest(text.trim_matches(['\t', '\n', '\r', ' ']));
        let (mut year, mut month, mut day, mut time) = (None, None, None, None);
        if rest.0.starts_with("---") {
            rest.expect("---")?;
            day = Some(rest.two_digits()?);
        } else if rest.0.starts_with("--") {
            rest.expect("--")?;
            month = Some(rest.two_digits()?);
            // `--MM--` is what the first edition of XML Schema had for a month.
            if rest.expect("--").is_none() && rest.0.starts_with('-') && !rest.at_zone() {
                rest.expect("-")?;
                day = Some(rest.two_digits()?);
            }
        } else if rest.0.as_bytes().get(2) == Some(&b':') {
            time = Some(rest.time()?);
        } else {
            year = Some(rest.year()?);
            if rest.0.starts_with('-') && !rest.at_zone() {
                rest.expect("-")?;
                month = Some(rest.two_digits()?);
                if rest.0.starts_with('-') && !rest.at_zone() {
                    rest.expect("-")?;
                    day = Some(rest.two_digits()?);
                    if rest.expect("T").is_some() {
                        time = Some(rest.time()?);
                    }
                }
            }
        }
        let zone = rest.zone()?;
        rest.0.is_empty().then_some(())?;
        Self::new(year, month, day, time, zone)
    }

    /// The date or the time in this moment, with its time zone.
    pub(super) fn reduced(&self, form: Form) -> Option<Self> {
        match form {
            Form::Date => Self::new(
                Some(self.year?),
                Some(self.month?),
                Some(self.day?),
                None,
                self.zone,
            ),
            Form::Time => Self::new(None, None, None, Some(self.time?), self.zone),
            _ => None,
        }
    }

    /// Days since 1970-01-01.
    fn epoch_day(&self) -> Option<i64> {
        Some(days_from_civil(self.year?, self.month?, self.day?))
    }

    /// The day of the week, Sunday being 0.
    pub(super) fn weekday(&self) -> Option<u8> {
        // 1970-01-01 was a Thursday.
        u8::try_from((self.epoch_day()? + 4).rem_euclid(7)).ok()
    }

    pub(super) fn day_of_year(&self) -> Option<i64> {
        Some(self.epoch_day()? - days_from_civil(self.year?, 1, 1) + 1)
    }

    /// The week of ISO 8601: it begins on Monday, and week 1 is the one with the first Thursday.
    pub(super) fn week_of_year(&self) -> Option<u8> {
        let monday = i64::from((self.weekday()? + 6) % 7);
        let thursday = self.epoch_day()? - monday + 3;
        let year = civil_from_days(thursday).0;
        u8::try_from((thursday - days_from_civil(year, 1, 1)) / 7 + 1).ok()
    }

    /// The week of the month: it begins on Monday, and week 1 has the first day of the month.
    pub(super) fn week_of_month(&self) -> Option<u8> {
        let day = self.day?;
        let first = (self.epoch_day()? - i64::from(day) + 1 + 3).rem_euclid(7);
        u8::try_from((i64::from(day) - 1 + first) / 7 + 1).ok()
    }

    pub(super) fn hour(&self) -> Option<i64> {
        Some(self.time? / (3600 * NANOS_PER_SECOND))
    }

    pub(super) fn minute(&self) -> Option<i64> {
        Some(self.time? / (60 * NANOS_PER_SECOND) % 60)
    }

    /// The seconds within the minute, as nanoseconds.
    pub(super) fn second_nanos(&self) -> Option<i64> {
        Some(self.time? % (60 * NANOS_PER_SECOND))
    }

    /// Nanoseconds since 1970-01-01T00:00:00Z, of the first instant the moment covers. Without a
    /// time zone it is taken to be in UTC.
    fn epoch_nanos(&self) -> Option<i128> {
        let days = days_from_civil(self.year?, self.month.unwrap_or(1), self.day.unwrap_or(1));
        let minutes = i64::from(self.zone.unwrap_or(0));
        Some(
            i128::from(days) * i128::from(NANOS_PER_DAY) + i128::from(self.time.unwrap_or(0))
                - i128::from(minutes) * 60 * i128::from(NANOS_PER_SECOND),
        )
    }

    pub(super) fn seconds_since_1970(&self) -> Option<f64> {
        Some(self.epoch_nanos()? as f64 / NANOS_PER_SECOND as f64)
    }

    /// The moment `duration` later, in the same form, by the algorithm of
    /// [XML Schema Part 2 §E](https://www.w3.org/TR/xmlschema-2/#adding-durations-to-dateTimes):
    /// first the months, the day being brought into the month that gives, then the rest.
    pub(super) fn plus(&self, duration: Duration) -> Option<Self> {
        let month = i64::from(self.month.unwrap_or(1)) - 1;
        let months = (self.year? * 12 + month).checked_add(duration.months)?;
        let (year, month) = (
            months.div_euclid(12),
            u8::try_from(months.rem_euclid(12) + 1).ok()?,
        );
        if !YEARS.contains(&year) {
            return None;
        }
        let day = self.day.unwrap_or(1).min(days_in_month(year, month));
        let nanos = i128::from(self.time.unwrap_or(0)).checked_add(duration.nanos)?;
        let per_day = i128::from(NANOS_PER_DAY);
        let days = i64::try_from(nanos.div_euclid(per_day)).ok()?;
        let day = days_from_civil(year, month, day).checked_add(days)?;
        if day.abs() > 366 * YEARS.end() {
            return None;
        }
        let (year, month, day) = civil_from_days(day);
        let time = i64::try_from(nanos.rem_euclid(per_day)).ok()?;
        Self::new(
            Some(year),
            self.month.map(|_| month),
            self.day.map(|_| day),
            self.time.map(|_| time),
            self.zone,
        )
    }

    /// The duration from this moment to `end`. The more specific of the two is truncated to the
    /// form of the other; without a day in it the difference is in years and months.
    pub(super) fn until(&self, end: &Self) -> Option<Duration> {
        if self.day.is_none() || end.day.is_none() {
            let monthly = self.month.is_some() && end.month.is_some();
            let months = |moment: &Self| {
                let month = moment.month.filter(|_| monthly).unwrap_or(1);
                Some(moment.year? * 12 + i64::from(month))
            };
            return Some(Duration {
                months: months(end)? - months(self)?,
                nanos: 0,
            });
        }
        let timed = self.time.is_some() && end.time.is_some();
        let nanos = |moment: &Self| {
            Self {
                time: moment.time.filter(|_| timed),
                ..moment.clone()
            }
            .epoch_nanos()
        };
        Some(Duration {
            months: 0,
            nanos: nanos(end)? - nanos(self)?,
        })
    }
}

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(year) = self.year {
            let sign = if year < 0 { "-" } else { "" };
            write!(f, "{sign}{:04}", year.unsigned_abs())?;
        } else if self.form != Form::Time {
            f.write_str("-")?;
        }
        match self.month {
            Some(month) => write!(f, "-{month:02}")?,
            None if self.form == Form::Day => f.write_str("-")?,
            None => {}
        }
        if let Some(day) = self.day {
            write!(f, "-{day:02}")?;
        }
        if let (Some(hour), Some(minute), Some(nanos)) =
            (self.hour(), self.minute(), self.second_nanos())
        {
            if self.form == Form::DateTime {
                f.write_str("T")?;
            }
            write!(f, "{hour:02}:{minute:02}:")?;
            write_seconds(f, nanos.unsigned_abs().into(), 2)?;
        }
        match self.zone {
            Some(0) => f.write_str("Z"),
            Some(zone) => write_offset(f, zone),
            None => Ok(()),
        }
    }
}

/// Writes a zone as `+hh:mm`.
pub(super) fn write_offset(f: &mut impl fmt::Write, zone: i32) -> fmt::Result {
    let sign = if zone < 0 { '-' } else { '+' };
    write!(f, "{sign}{:02}:{:02}", zone.abs() / 60, zone.abs() % 60)
}

/// Writes nanoseconds as seconds of at least `width` digits, with the fraction there is.
pub(super) fn write_seconds(f: &mut impl fmt::Write, nanos: u128, width: usize) -> fmt::Result {
    let per_second = u128::from(NANOS_PER_SECOND.unsigned_abs());
    write!(f, "{:0width$}", nanos / per_second)?;
    let fraction = nanos % per_second;
    if fraction > 0 {
        let digits = format!("{fraction:09}");
        write!(f, ".{}", digits.trim_end_matches('0'))?;
    }
    Ok(())
}

/// What is left to read of a lexical form.
struct Rest<'t>(&'t str);

impl Rest<'_> {
    fn expect(&mut self, wanted: &str) -> Option<()> {
        self.0 = self.0.strip_prefix(wanted)?;
        Some(())
    }

    /// Whether a zone such as `-05:00` is next, rather than another component.
    fn at_zone(&self) -> bool {
        self.0.as_bytes().get(3) == Some(&b':')
    }

    /// Takes the digits next, of which there must be some.
    fn digits(&mut self) -> Option<&str> {
        let end = self
            .0
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(self.0.len());
        let (digits, rest) = self.0.split_at(end);
        self.0 = rest;
        (!digits.is_empty()).then_some(digits)
    }

    fn two_digits(&mut self) -> Option<u8> {
        let digits = self.0.get(..2)?;
        if !digits.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        self.0 = self.0.get(2..)?;
        digits.parse().ok()
    }

    fn year(&mut self) -> Option<i64> {
        let negative = self.expect("-").is_some();
        let digits = self.digits().filter(|digits| digits.len() >= 4)?;
        let year: i64 = digits.parse().ok()?;
        Some(if negative { -year } else { year })
    }

    fn time(&mut self) -> Option<i64> {
        let hour = self.two_digits()?;
        self.expect(":")?;
        let minute = self.two_digits()?;
        self.expect(":")?;
        let second = self.two_digits()?;
        let mut fraction = 0;
        if self.expect(".").is_some() {
            // Digits beyond the nanosecond are dropped.
            let digits: String = self
                .digits()?
                .chars()
                .chain("000000000".chars())
                .take(9)
                .collect();
            fraction = digits.parse().ok()?;
        }
        time_of(hour, minute, second, fraction)
    }

    fn zone(&mut self) -> Option<Option<i32>> {
        if self.expect("Z").is_some() {
            return Some(Some(0));
        }
        let sign = match self.0.chars().next() {
            Some('+') => 1,
            Some('-') => -1,
            _ => return Some(None),
        };
        self.0 = self.0.get(1..)?;
        let hours = i32::from(self.two_digits()?);
        self.expect(":")?;
        let minutes = i32::from(self.two_digits()?);
        (minutes < 60).then_some(Some(sign * (hours * 60 + minutes)))
    }
}

/// Nanoseconds since midnight, if there is such a time.
pub(super) fn time_of(hour: u8, minute: u8, second: u8, nanos: i64) -> Option<i64> {
    let seconds = i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    let valid = minute < 60 && second < 60 && seconds * NANOS_PER_SECOND + nanos <= NANOS_PER_DAY;
    valid.then_some(seconds * NANOS_PER_SECOND + nanos)
}

pub(super) const fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: u8) -> u8 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar. The year is counted from
/// March, which puts the leap day at its end.
fn days_from_civil(year: i64, month: u8, day: u8) -> i64 {
    let month = i64::from(month);
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, u8, u8) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * from_march + 2) / 5 + 1;
    let month = (from_march + 2) % 12 + 1;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    // Both are small by construction.
    (year, month as u8, day as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_day_of_eight_centuries_survives_the_day_count() {
        let mut expected = days_from_civil(1600, 1, 1);
        for year in 1600..2400 {
            for month in 1..=12 {
                for day in 1..=days_in_month(year, month) {
                    assert_eq!(days_from_civil(year, month, day), expected);
                    assert_eq!(civil_from_days(expected), (year, month, day));
                    expected += 1;
                }
            }
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn lexical_forms_are_read_and_written() {
        for text in [
            "2001-10-26T21:32:52",
            "2001-10-26T21:32:52.125+02:00",
            "-0044-03-15T00:00:00Z",
            "2001-10-26",
            "2001-10-26-05:00",
            "12001-10",
            "2001-10-05:00",
            "2001",
            "2001-05:00",
            "--11-01",
            "--11Z",
            "---31",
            "21:32:52.5-05:30",
        ] {
            assert_eq!(
                Moment::parse(text)
                    .map(|moment| moment.to_string())
                    .as_deref(),
                Some(text)
            );
        }
        let shown = |text| Moment::parse(text).map(|moment| moment.to_string());
        assert_eq!(shown("--11--").as_deref(), Some("--11"));
        assert_eq!(
            shown("1999-12-31T24:00:00").as_deref(),
            Some("2000-01-01T00:00:00")
        );
        for text in [
            "",
            "01-10-26",
            "2001-13-01",
            "2001-02-29",
            "2001-10-26T21:32",
            "2001-10-26T25:32:52",
            "2001-10-26T24:00:01",
            "2001-10-26+15:00",
            "2001-10-26x",
            "--02-30",
            "yesterday",
            "２００１",
        ] {
            assert_eq!(shown(text), None, "{text}");
        }
    }
}
