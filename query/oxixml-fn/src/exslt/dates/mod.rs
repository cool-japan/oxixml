//! [EXSLT Dates and Times](http://exslt.org/date/).

mod duration;
mod format;
mod moment;

use super::{DATES_NAMESPACE, argument, number, number_result, string_result, text};
use crate::context::FnContext;
use crate::registry::FunctionRegistry;
use duration::Duration;
use moment::{Form, Moment, NANOS_PER_SECOND};
use oxixml_infoset::{AtomicValue, Sequence};

/// The months in English, the language of the EXSLT functions that name one.
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The days of the week, in the order `date:day-in-week` numbers them, from 1.
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// What a function of one optional date answers: a string, or `""` when the form of the date does
/// not have the component.
type Named = fn(&Moment) -> Option<String>;
/// The same for a number, where the substitute is `NaN`.
type Numbered = fn(&Moment) -> Option<f64>;

pub(super) fn register(registry: &mut FunctionRegistry) {
    registry.add(DATES_NAMESPACE, "date-time", 0, |context, _| {
        Ok(string_result(context.current_date_time().to_string()))
    });
    let named: [(&str, Named); 6] = [
        ("date", |moment| {
            moment.reduced(Form::Date).map(|date| date.to_string())
        }),
        ("time", |moment| {
            moment.reduced(Form::Time).map(|time| time.to_string())
        }),
        ("month-name", |moment| month_name(moment).map(str::to_owned)),
        ("month-abbreviation", |moment| {
            abbreviated(month_name(moment)?)
        }),
        ("day-name", |moment| day_name(moment).map(str::to_owned)),
        ("day-abbreviation", |moment| abbreviated(day_name(moment)?)),
    ];
    for (local, function) in named {
        add_optional(registry, local, move |moment| {
            string_result(moment.and_then(function).unwrap_or_default())
        });
    }
    let numbered: [(&str, Numbered); 12] = [
        ("year", |moment| Some(moment.year? as f64)),
        ("month-in-year", |moment| Some(f64::from(moment.month?))),
        ("week-in-year", |moment| {
            Some(f64::from(moment.week_of_year()?))
        }),
        ("week-in-month", |moment| {
            Some(f64::from(moment.week_of_month()?))
        }),
        ("day-in-year", |moment| Some(moment.day_of_year()? as f64)),
        ("day-in-month", |moment| Some(f64::from(moment.day?))),
        ("day-of-week-in-month", |moment| {
            moment.weekday()?;
            Some(f64::from((moment.day? - 1) / 7 + 1))
        }),
        ("day-in-week", |moment| {
            Some(f64::from(moment.weekday()? + 1))
        }),
        ("hour-in-day", |moment| Some(moment.hour()? as f64)),
        ("minute-in-hour", |moment| Some(moment.minute()? as f64)),
        ("second-in-minute", |moment| {
            Some(moment.second_nanos()? as f64 / NANOS_PER_SECOND as f64)
        }),
        ("seconds", |moment| moment.seconds_since_1970()),
    ];
    for (local, function) in numbered {
        add_optional(registry, local, move |moment| {
            number_result(moment.and_then(function).unwrap_or(f64::NAN))
        });
    }
    // With an argument this one takes a duration as well.
    registry.add(DATES_NAMESPACE, "seconds", 1, |_, arguments| {
        let value = text(arguments, 0)?;
        let seconds = match Moment::parse(&value) {
            Some(moment) => moment.seconds_since_1970(),
            None => Duration::parse(&value).and_then(Duration::seconds),
        };
        Ok(number_result(seconds.unwrap_or(f64::NAN)))
    });
    add_optional(registry, "leap-year", |moment| {
        match moment.and_then(|moment| moment.year) {
            Some(year) => Sequence::from(AtomicValue::boolean(moment::is_leap(year))),
            None => number_result(f64::NAN),
        }
    });
    register_arithmetic(registry);
    registry.add(DATES_NAMESPACE, "format-date", 2, |_, arguments| {
        let moment = Moment::parse(&text(arguments, 0)?);
        let pattern = text(arguments, 1)?;
        Ok(string_result(
            moment
                .map(|moment| format::format(&moment, &pattern))
                .unwrap_or_default(),
        ))
    });
    registry.add(DATES_NAMESPACE, "parse-date", 2, |context, arguments| {
        let this_year = current(context).and_then(|now| now.year).unwrap_or(1970);
        let moment = format::parse(&text(arguments, 0)?, &text(arguments, 1)?, this_year);
        Ok(moment_result(moment))
    });
}

fn register_arithmetic(registry: &mut FunctionRegistry) {
    registry.add(DATES_NAMESPACE, "add", 2, |_, arguments| {
        let moment = Moment::parse(&text(arguments, 0)?);
        let duration = Duration::parse(&text(arguments, 1)?);
        Ok(moment_result(
            moment
                .zip(duration)
                .and_then(|(moment, duration)| moment.plus(duration)),
        ))
    });
    registry.add(DATES_NAMESPACE, "difference", 2, |_, arguments| {
        let start = Moment::parse(&text(arguments, 0)?);
        let end = Moment::parse(&text(arguments, 1)?);
        Ok(duration_result(
            start.zip(end).and_then(|(start, end)| start.until(&end)),
        ))
    });
    registry.add(DATES_NAMESPACE, "add-duration", 2, |_, arguments| {
        let first = Duration::parse(&text(arguments, 0)?);
        let second = Duration::parse(&text(arguments, 1)?);
        Ok(duration_result(
            first
                .zip(second)
                .and_then(|(first, second)| first.plus(second)),
        ))
    });
    registry.add(DATES_NAMESPACE, "sum", 1, |_, arguments| {
        let mut sum = Some(Duration::ZERO);
        for item in argument(arguments, 0) {
            let duration = Duration::parse(&item.string_value()?);
            sum = sum
                .zip(duration)
                .and_then(|(sum, duration)| sum.plus(duration));
        }
        Ok(duration_result(
            sum.filter(|_| !argument(arguments, 0).is_empty()),
        ))
    });
    registry.add(DATES_NAMESPACE, "duration", 0, |context, _| {
        Ok(duration_result(
            current(context)
                .and_then(|now| now.seconds_since_1970())
                .and_then(Duration::from_seconds),
        ))
    });
    registry.add(DATES_NAMESPACE, "duration", 1, |_, arguments| {
        Ok(duration_result(Duration::from_seconds(number(
            arguments, 0,
        )?)))
    });
}

/// Adds a function of one date, which is the current one when there is no argument.
fn add_optional(
    registry: &mut FunctionRegistry,
    local: &str,
    function: impl Fn(Option<&Moment>) -> Sequence + Clone + Send + Sync + 'static,
) {
    let of_now = function.clone();
    registry.add(DATES_NAMESPACE, local, 0, move |context, _| {
        Ok(of_now(current(context).as_ref()))
    });
    registry.add(DATES_NAMESPACE, local, 1, move |_, arguments| {
        Ok(function(Moment::parse(&text(arguments, 0)?).as_ref()))
    });
}

/// The current date and time, which stays the same throughout one evaluation.
fn current(context: &FnContext) -> Option<Moment> {
    Moment::parse(&context.current_date_time().to_string())
}

fn moment_result(moment: Option<Moment>) -> Sequence {
    string_result(moment.map(|moment| moment.to_string()).unwrap_or_default())
}

fn duration_result(duration: Option<Duration>) -> Sequence {
    string_result(
        duration
            .map(|duration| duration.to_string())
            .unwrap_or_default(),
    )
}

fn month_name(moment: &Moment) -> Option<&'static str> {
    MONTHS
        .get(usize::from(moment.month?).checked_sub(1)?)
        .copied()
}

fn day_name(moment: &Moment) -> Option<&'static str> {
    DAYS.get(usize::from(moment.weekday()?)).copied()
}

/// The first three letters, which is how EXSLT abbreviates months and days.
fn abbreviated(name: &str) -> Option<String> {
    name.get(..3).map(str::to_owned)
}
