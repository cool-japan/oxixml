//! An `xs:duration`.

use super::moment::{NANOS_PER_SECOND, write_seconds};
use std::fmt;

/// Months and nanoseconds, which cannot be converted into each other. They never have opposite
/// signs, since no lexical form could say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Duration {
    pub(super) months: i64,
    pub(super) nanos: i128,
}

const SECOND: i128 = NANOS_PER_SECOND as i128;

impl Duration {
    pub(super) const ZERO: Self = Self {
        months: 0,
        nanos: 0,
    };

    pub(super) const fn days(days: i64) -> Self {
        Self {
            months: 0,
            nanos: days as i128 * 86_400 * SECOND,
        }
    }

    /// Reads `-PnYnMnDTnHnMnS`.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.trim_matches(['\t', '\n', '\r', ' ']);
        let (negative, text) = match text.strip_prefix('-') {
            Some(text) => (true, text),
            None => (false, text),
        };
        let text = text.strip_prefix('P')?;
        let (date, time) = match text.split_once('T') {
            Some((_, "")) => return None,
            Some((date, time)) => (date, time),
            None if text.is_empty() => return None,
            None => (text, ""),
        };
        let [years, months, days] = components(date, ['Y', 'M', 'D'])?;
        let [hours, minutes, seconds] = components(time, ['H', 'M', 'S'])?;
        // Only the seconds may have a fraction.
        if [years, months, days, hours, minutes]
            .iter()
            .any(|count| count % SECOND != 0)
        {
            return None;
        }
        let months = i64::try_from(years / SECOND * 12 + months / SECOND).ok()?;
        let nanos = days * 86_400 + hours * 3600 + minutes * 60 + seconds;
        Some(match negative {
            true => Self {
                months: -months,
                nanos: -nanos,
            },
            false => Self { months, nanos },
        })
    }

    /// `None` when the sum would have months one way and days the other.
    pub(super) fn plus(self, other: Self) -> Option<Self> {
        let sum = Self {
            months: self.months.checked_add(other.months)?,
            nanos: self.nanos.checked_add(other.nanos)?,
        };
        let opposed = (sum.months > 0 && sum.nanos < 0) || (sum.months < 0 && sum.nanos > 0);
        (!opposed).then_some(sum)
    }

    /// The length in seconds, unless there are months, which have none.
    pub(super) fn seconds(self) -> Option<f64> {
        (self.months == 0).then_some(self.nanos as f64 / SECOND as f64)
    }

    pub(super) fn from_seconds(seconds: f64) -> Option<Self> {
        // Up to here a double is more precise than a microsecond is of use for.
        (seconds.abs() < 1e18).then(|| {
            let whole = seconds.trunc();
            Self {
                months: 0,
                nanos: whole as i128 * SECOND + ((seconds - whole) * SECOND as f64).round() as i128,
            }
        })
    }
}

/// The counts in front of `units`, which come in that order, as billionths.
fn components(mut text: &str, units: [char; 3]) -> Option<[i128; 3]> {
    let mut counts = [0; 3];
    for (count, unit) in counts.iter_mut().zip(units) {
        let end = text
            .find(|character: char| !character.is_ascii_digit() && character != '.')
            .unwrap_or(text.len());
        let Some(rest) = text.get(end..)?.strip_prefix(unit) else {
            continue;
        };
        let (whole, fraction) = match text.get(..end)?.split_once('.') {
            Some((_, "")) => return None,
            Some((whole, fraction)) => (whole, fraction),
            None => (text.get(..end)?, ""),
        };
        // Fifteen digits leave room for every unit and for sums.
        if whole.is_empty() || whole.len() > 15 {
            return None;
        }
        let fraction: String = fraction
            .chars()
            .chain("000000000".chars())
            .take(9)
            .collect();
        *count = whole.parse::<i128>().ok()? * SECOND + fraction.parse::<i128>().ok()?;
        text = rest;
    }
    text.is_empty().then_some(counts)
}

impl fmt::Display for Duration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == Self::ZERO {
            return f.write_str("P0D");
        }
        if self.months < 0 || self.nanos < 0 {
            f.write_str("-")?;
        }
        f.write_str("P")?;
        let months = self.months.unsigned_abs();
        let nanos = self.nanos.unsigned_abs();
        let seconds = nanos / SECOND.unsigned_abs();
        for (count, unit) in [
            (u128::from(months / 12), 'Y'),
            (u128::from(months % 12), 'M'),
            (seconds / 86_400, 'D'),
        ] {
            if count > 0 {
                write!(f, "{count}{unit}")?;
            }
        }
        let within_day = nanos % (86_400 * SECOND.unsigned_abs());
        if within_day == 0 {
            return Ok(());
        }
        f.write_str("T")?;
        for (count, unit) in [(seconds / 3600 % 24, 'H'), (seconds / 60 % 60, 'M')] {
            if count > 0 {
                write!(f, "{count}{unit}")?;
            }
        }
        let within_minute = nanos % (60 * SECOND.unsigned_abs());
        if within_minute > 0 {
            write_seconds(f, within_minute, 1)?;
            f.write_str("S")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_forms_are_read_and_written() {
        for text in [
            "P1Y2M3DT4H5M6.75S",
            "-P400D",
            "PT0.5S",
            "P14Y",
            "PT23H59M",
            "P0D",
        ] {
            assert_eq!(
                Duration::parse(text)
                    .map(|duration| duration.to_string())
                    .as_deref(),
                Some(text)
            );
        }
        let shown = |text| Duration::parse(text).map(|duration| duration.to_string());
        assert_eq!(shown("P13M").as_deref(), Some("P1Y1M"));
        assert_eq!(shown("PT90061S").as_deref(), Some("P1DT1H1M1S"));
        for text in [
            "", "P", "PT", "P1", "P1S", "P1.5Y", "PT1.S", "P1M1Y", "P1YT", "1Y", "P-1Y",
        ] {
            assert_eq!(shown(text), None, "{text}");
        }
    }
}
