//! The patterns of `date:format-date` and `date:parse-date`, which are those of the
//! `SimpleDateFormat` of JDK 1.1.

use super::moment::{Moment, NANOS_PER_SECOND, time_of, write_offset};
use super::{DAYS, MONTHS, day_name, month_name};

/// One piece of a pattern.
enum Piece {
    /// A pattern letter and how often it is repeated.
    Field(char, usize),
    /// Text that stands for itself.
    Literal(String),
}

/// Takes a pattern apart: letters are fields, text between apostrophes stands for itself, as does
/// everything that is not a letter, and `''` is an apostrophe.
fn pieces(pattern: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut rest = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(character) = rest.next() {
        let text = match character {
            '\'' if rest.next_if_eq(&'\'').is_some() => '\'',
            '\'' => {
                quoted = !quoted;
                continue;
            }
            _ if quoted || !character.is_ascii_alphabetic() => character,
            _ => {
                let mut count = 1;
                while rest.next_if_eq(&character).is_some() {
                    count += 1;
                }
                out.push(Piece::Field(character, count));
                continue;
            }
        };
        match out.last_mut() {
            Some(Piece::Literal(literal)) => literal.push(text),
            _ => out.push(Piece::Literal(text.to_string())),
        }
    }
    out
}

/// Writes `moment` as `pattern` says. A field the form of the date does not have is left out; a
/// date is one at midnight.
pub(super) fn format(moment: &Moment, pattern: &str) -> String {
    let mut out = String::new();
    for piece in pieces(pattern) {
        match piece {
            Piece::Literal(literal) => out.push_str(&literal),
            Piece::Field(letter, count) => {
                out.push_str(&field(moment, letter, count).unwrap_or_default());
            }
        }
    }
    out
}

fn field(moment: &Moment, letter: char, count: usize) -> Option<String> {
    let midnight;
    let timed = match (moment.time, moment.day) {
        (None, Some(_)) => {
            midnight = Moment {
                time: Some(0),
                ..moment.clone()
            };
            &midnight
        }
        _ => moment,
    };
    let number = match letter {
        'G' => return Some(if moment.year? > 0 { "AD" } else { "BC" }.to_owned()),
        'y' => {
            // The year before 1 AD is 1 BC, and the year 0 here.
            let year = moment.year?;
            let of_era = if year > 0 { year } else { 1 - year };
            if count == 2 {
                return Some(format!("{:02}", of_era % 100));
            }
            of_era
        }
        'M' if count >= 3 => return Some(name(month_name(moment)?, count)),
        'M' => i64::from(moment.month?),
        'E' => return Some(name(day_name(moment)?, count)),
        'd' => i64::from(moment.day?),
        'D' => moment.day_of_year()?,
        'F' => {
            moment.weekday()?;
            i64::from((moment.day? - 1) / 7 + 1)
        }
        'w' => i64::from(moment.week_of_year()?),
        'W' => i64::from(moment.week_of_month()?),
        'a' => return Some(if timed.hour()? < 12 { "AM" } else { "PM" }.to_owned()),
        'H' => timed.hour()?,
        'k' => (timed.hour()? + 23) % 24 + 1,
        'K' => timed.hour()? % 12,
        'h' => (timed.hour()? + 11) % 12 + 1,
        'm' => timed.minute()?,
        's' => timed.second_nanos()? / NANOS_PER_SECOND,
        'S' => timed.second_nanos()? % NANOS_PER_SECOND / 1_000_000,
        'z' => {
            let mut out = "UTC".to_owned();
            match moment.zone? {
                0 => {}
                zone => write_offset(&mut out, zone).ok()?,
            }
            return Some(out);
        }
        // Letters JDK 1.1 reserved.
        _ => return Some(String::new()),
    };
    // By hand, as the width of a format string is at most `u16::MAX` and a pattern may be longer.
    let digits = number.to_string();
    let mut out = "0".repeat(count.saturating_sub(digits.len()));
    out.push_str(&digits);
    Some(out)
}

/// A name in full for four letters or more, and abbreviated for fewer.
fn name(name: &str, count: usize) -> String {
    match count {
        0..=3 => name.get(..3).unwrap_or(name).to_owned(),
        _ => name.to_owned(),
    }
}

/// Reads `text` as `pattern` says, giving the most specific form there are components for.
///
/// `this_year` places a two-digit year within the 80 years before and the 20 after it.
pub(super) fn parse(text: &str, pattern: &str, this_year: i64) -> Option<Moment> {
    let mut read = Read::default();
    let mut rest = text;
    let pieces = pieces(pattern);
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Literal(literal) => rest = rest.strip_prefix(literal.as_str())?,
            Piece::Field(letter, count) => {
                // Where the next field begins with a digit too, only the count tells them apart.
                let abutting = matches!(
                    pieces.get(index + 1),
                    Some(Piece::Field(next, count)) if is_numeric(*next, *count)
                );
                rest = read.field(*letter, *count, abutting, rest, this_year)?;
            }
        }
    }
    if !rest.is_empty() {
        return None;
    }
    read.moment()
}

fn is_numeric(letter: char, count: usize) -> bool {
    match letter {
        'M' => count < 3,
        _ => !matches!(letter, 'G' | 'E' | 'a' | 'z'),
    }
}

/// The components read so far.
#[derive(Default)]
struct Read {
    before_christ: bool,
    year: Option<i64>,
    month: Option<u8>,
    day: Option<u8>,
    hour: Option<u8>,
    afternoon: Option<bool>,
    minute: Option<u8>,
    second: Option<u8>,
    millisecond: Option<i64>,
    zone: Option<i32>,
}

impl Read {
    /// Reads one field from the front of `rest`, and returns what follows it.
    fn field<'t>(
        &mut self,
        letter: char,
        count: usize,
        abutting: bool,
        rest: &'t str,
        this_year: i64,
    ) -> Option<&'t str> {
        match letter {
            'G' => {
                let (era, rest) = one_of(&["AD", "BC"], rest)?;
                self.before_christ = era == 1;
                return Some(rest);
            }
            'a' => {
                let (half, rest) = one_of(&["AM", "PM"], rest)?;
                self.afternoon = Some(half == 1);
                return Some(rest);
            }
            'M' if count >= 3 => {
                let (month, rest) = named(&MONTHS, rest)?;
                self.month = Some(u8::try_from(month + 1).ok()?);
                return Some(rest);
            }
            // The day of the week adds nothing to a date.
            'E' => return named(&DAYS, rest).map(|(_, rest)| rest),
            'z' => {
                let (zone, rest) = zone(rest)?;
                self.zone = Some(zone);
                return Some(rest);
            }
            _ => {}
        }
        let most = if abutting { count } else { usize::MAX };
        let digits = rest
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count()
            .min(most);
        let (digits, rest) = rest.split_at(digits);
        let number: i64 = digits.parse().ok()?;
        let small = u8::try_from(number).ok();
        match letter {
            'y' if count == 2 && digits.len() == 2 => {
                let latest = this_year + 20;
                self.year = Some(latest - (latest - number).rem_euclid(100));
            }
            'y' => self.year = Some(number),
            'M' => self.month = Some(small?),
            'd' => self.day = Some(small?),
            'H' => self.hour = Some(small?),
            // 1 to 24, 0 to 11 and 1 to 12.
            'k' => self.hour = Some(small? % 24),
            'K' => self.hour = Some(small.filter(|hour| *hour < 12)?),
            'h' => self.hour = Some(small.filter(|hour| (1..=12).contains(hour))? % 12),
            'm' => self.minute = Some(small?),
            's' => self.second = Some(small?),
            'S' => self.millisecond = Some(Some(number).filter(|n| *n < 1000)?),
            'D' | 'F' | 'w' | 'W' => {}
            _ => return None,
        }
        Some(rest)
    }

    fn moment(self) -> Option<Moment> {
        let year = match (self.year, self.before_christ) {
            (Some(year), true) => Some(1 - year),
            (year, _) => year,
        };
        let time = match self.hour {
            Some(hour) => {
                let hour = match self.afternoon {
                    Some(true) if hour < 12 => hour + 12,
                    _ => hour,
                };
                Some(time_of(
                    hour,
                    self.minute.unwrap_or(0),
                    self.second.unwrap_or(0),
                    self.millisecond.unwrap_or(0) * 1_000_000,
                )?)
            }
            None => None,
        };
        Moment::new(year, self.month, self.day, time, self.zone)
    }
}

/// Which of `words` is next, in any case, and what follows it.
fn one_of<'t>(words: &[&str], rest: &'t str) -> Option<(usize, &'t str)> {
    words.iter().enumerate().find_map(|(index, word)| {
        let (start, rest) = rest.split_at_checked(word.len())?;
        start.eq_ignore_ascii_case(word).then_some((index, rest))
    })
}

/// Which of `names` is next, in full or abbreviated.
fn named<'t>(names: &[&str], rest: &'t str) -> Option<(usize, &'t str)> {
    one_of(names, rest).or_else(|| {
        let short: Vec<&str> = names.iter().filter_map(|name| name.get(..3)).collect();
        one_of(&short, rest)
    })
}

/// A zone as `format` writes it, or as XML Schema does, or `GMT`.
fn zone(rest: &str) -> Option<(i32, &str)> {
    let (rest, named) = match one_of(&["UTC", "GMT", "Z"], rest) {
        Some((_, rest)) => (rest, true),
        None => (rest, false),
    };
    let sign = match rest.chars().next() {
        Some('+') => 1,
        Some('-') => -1,
        _ => return named.then_some((0, rest)),
    };
    let hours = two_digits(rest.get(1..3)?)?;
    let minutes = two_digits(rest.get(3..)?.strip_prefix(':')?.get(..2)?)?;
    if minutes > 59 {
        return None;
    }
    Some((sign * (hours * 60 + minutes), rest.get(6..)?))
}

/// The number two digits write: `parse` alone takes a sign for one of them.
fn two_digits(text: &str) -> Option<i32> {
    let digits = text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}
