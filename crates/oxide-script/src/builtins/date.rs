//! `Date`.
//!
//! Oxide has no time zone data, so local time is UTC: `getHours` and
//! `getUTCHours` agree, and `getTimezoneOffset` is 0. A time is a number of
//! milliseconds since 1970, or `NaN` for one that is not a time.

use super::arg;
use crate::{
    eval::Eval,
    realm::Interp,
    value::{Kind, Native, NativeFn, Object, ObjectId, Value, lossy},
};

const MS_PER_DAY: f64 = 86_400_000.0;
/// The latest time a `Date` can hold, in either direction.
const MAX_TIME: f64 = 8.64e15;

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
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

// Days since 1970-01-01 and back, for the proleptic Gregorian calendar.

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month (1 to 12) and day of the month.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The day number for a year, a month from 0 (which may be out of range) and a
/// day of the month.
fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !(year.is_finite() && month.is_finite() && date.is_finite()) {
        return f64::NAN;
    }
    let (year, month, date) = (year.trunc(), month.trunc(), date.trunc());
    let year = year + (month / 12.0).floor();
    // Far beyond what a time can reach.
    if year.abs() > 400_000.0 {
        return f64::NAN;
    }
    let month = month.rem_euclid(12.0) as i64;
    days_from_civil(year as i64, month + 1, 1) as f64 + date - 1.0
}

fn make_time(hours: f64, minutes: f64, seconds: f64, ms: f64) -> f64 {
    if ![hours, minutes, seconds, ms].iter().all(|n| n.is_finite()) {
        return f64::NAN;
    }
    hours.trunc() * 3_600_000.0 + minutes.trunc() * 60_000.0 + seconds.trunc() * 1000.0 + ms.trunc()
}

fn make_date(day: f64, time: f64) -> f64 {
    day * MS_PER_DAY + time
}

fn time_clip(time: f64) -> f64 {
    if !time.is_finite() || time.abs() > MAX_TIME {
        f64::NAN
    } else {
        // Adding zero makes `-0` into `0`.
        time.trunc() + 0.0
    }
}

/// Year, month from 0, day of the month, hours, minutes, seconds,
/// milliseconds and day of the week from 0 (Sunday), of a time that is a
/// number.
type Fields = [f64; 8];

fn fields(time: f64) -> Fields {
    let day = (time / MS_PER_DAY).floor();
    let in_day = time - day * MS_PER_DAY;
    let (year, month, date) = civil_from_days(day as i64);
    let weekday = (day as i64 + 4).rem_euclid(7);
    [
        year as f64,
        (month - 1) as f64,
        date as f64,
        (in_day / 3_600_000.0).floor(),
        ((in_day % 3_600_000.0) / 60_000.0).floor(),
        ((in_day % 60_000.0) / 1000.0).floor(),
        in_day % 1000.0,
        weekday as f64,
    ]
}

fn from_fields(f: &Fields) -> f64 {
    let day = make_day(f[0], f[1], f[2]);
    time_clip(make_date(day, make_time(f[3], f[4], f[5], f[6])))
}

// Reading dates written out.

/// Parses what a date is written as: the format of `toISOString` and its
/// shorter forms, and failing that the usual ways of writing a date out, such
/// as `toString` and `toUTCString` give and `Dec 15, 2026 10:00 PM`.
pub(crate) fn parse(written: &str) -> f64 {
    let written = written.trim();
    iso(written)
        .or_else(|| legacy(written))
        .map_or(f64::NAN, time_clip)
}

fn iso(written: &str) -> Option<f64> {
    let bytes = written.as_bytes();
    let mut at = 0;
    let digits = |at: &mut usize, count: usize| -> Option<f64> {
        let part = bytes.get(*at..*at + count)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        *at += count;
        Some(part.iter().fold(0.0, |n, d| n * 10.0 + f64::from(d - b'0')))
    };
    let year = match bytes.first()? {
        sign @ (b'+' | b'-') => {
            at = 1;
            let year = digits(&mut at, 6)?;
            if *sign == b'-' {
                if year == 0.0 {
                    return None;
                }
                -year
            } else {
                year
            }
        }
        _ => digits(&mut at, 4)?,
    };
    let (mut month, mut day) = (1.0, 1.0);
    if bytes.get(at) == Some(&b'-') {
        at += 1;
        month = digits(&mut at, 2)?;
        if bytes.get(at) == Some(&b'-') {
            at += 1;
            day = digits(&mut at, 2)?;
        }
    }
    let (mut time, mut offset) = (0.0, 0.0);
    if at < bytes.len() {
        if !matches!(bytes[at], b'T' | b't' | b' ') {
            return None;
        }
        at += 1;
        let hours = digits(&mut at, 2)?;
        if bytes.get(at) != Some(&b':') {
            return None;
        }
        at += 1;
        let minutes = digits(&mut at, 2)?;
        let (mut seconds, mut ms) = (0.0, 0.0);
        if bytes.get(at) == Some(&b':') {
            at += 1;
            seconds = digits(&mut at, 2)?;
            if matches!(bytes.get(at), Some(b'.' | b',')) {
                at += 1;
                let start = at;
                while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                if at == start {
                    return None;
                }
                let fraction = &written[start..at];
                ms = format!("{:0<3}", &fraction[..fraction.len().min(3)])
                    .parse()
                    .ok()?;
            }
        }
        let midnight = minutes == 0.0 && seconds == 0.0 && ms == 0.0;
        if hours > 24.0 || hours == 24.0 && !midnight || minutes > 59.0 || seconds > 59.0 {
            return None;
        }
        time = make_time(hours, minutes, seconds, ms);
        match bytes.get(at) {
            Some(b'Z' | b'z') => at += 1,
            Some(&sign @ (b'+' | b'-')) => {
                at += 1;
                let hours = digits(&mut at, 2)?;
                if bytes.get(at) == Some(&b':') {
                    at += 1;
                }
                let minutes = digits(&mut at, 2)?;
                if hours > 23.0 || minutes > 59.0 {
                    return None;
                }
                let sign = if sign == b'-' { -1.0 } else { 1.0 };
                offset = sign * (hours * 60.0 + minutes) * 60_000.0;
            }
            _ => {}
        }
    }
    if at != bytes.len() {
        return None;
    }
    if !(1.0..=12.0).contains(&month)
        || day < 1.0
        || day > days_in_month(year as i64, month as i64) as f64
    {
        return None;
    }
    Some(make_date(make_day(year, month - 1.0, day), time) - offset)
}

/// A zone as `+0100`, `-05:00` or `+01`, in minutes east of UTC.
fn zone(written: &str) -> Option<f64> {
    let sign = match written.as_bytes().first()? {
        b'+' => 1.0,
        b'-' => -1.0,
        _ => return None,
    };
    let digits: String = written[1..].chars().filter(|&c| c != ':').collect();
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = |part: &str| part.parse::<f64>().ok();
    match digits.len() {
        2 => Some(sign * number(&digits)? * 60.0),
        4 => Some(sign * (number(&digits[..2])? * 60.0 + number(&digits[2..])?)),
        _ => None,
    }
}

/// The names of months and days, in full or cut short to three letters or
/// more, found in `names`.
fn name_at(names: &[&str], word: &str) -> Option<usize> {
    let word = word.to_ascii_lowercase();
    if word.len() < 3 {
        return None;
    }
    names
        .iter()
        .position(|full| full.to_ascii_lowercase().starts_with(&word))
}

#[derive(Default)]
struct Written {
    year: Option<(f64, usize)>,
    month: Option<f64>,
    day: Option<f64>,
    /// Numbers that are not yet a day or a year, with how many digits.
    loose: Vec<(f64, usize)>,
    clock: Option<[f64; 4]>,
    pm: Option<bool>,
    /// Minutes east of UTC.
    zone: Option<f64>,
}

fn number(token: &str) -> Option<(f64, usize)> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((token.parse().ok()?, token.len()))
}

/// Hours, minutes, seconds and milliseconds from the start of a token, and
/// what follows them.
fn clock(token: &str) -> Option<([f64; 4], &str)> {
    let end = token
        .find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.'))
        .unwrap_or(token.len());
    let (time, rest) = token.split_at(end);
    let mut parts = time.split(':');
    let hours = number(parts.next()?)?.0;
    let minutes = number(parts.next()?)?.0;
    let (mut seconds, mut ms) = (0.0, 0.0);
    if let Some(part) = parts.next() {
        let (whole, fraction) = part.split_once('.').unwrap_or((part, ""));
        seconds = number(whole)?.0;
        if !fraction.is_empty() {
            ms = format!("{:0<3}", &fraction[..fraction.len().min(3)])
                .parse()
                .ok()?;
        }
    }
    if parts.next().is_some() {
        return None;
    }
    Some(([hours, minutes, seconds, ms], rest))
}

fn legacy(written: &str) -> Option<f64> {
    let mut outside = String::new();
    let mut depth = 0u32;
    for c in written.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if depth == 0 => outside.push(c),
            _ => {}
        }
    }
    let mut tokens = Vec::new();
    for raw in outside.split(|c: char| c.is_whitespace() || c == ',') {
        // `15-Dec-2026`, but not `-0500` or a time.
        let joined = !raw.starts_with(['-', '+']) && !raw.contains([':', '/']);
        if joined && raw.contains('-') {
            tokens.extend(raw.split('-'));
        } else {
            tokens.push(raw);
        }
    }
    let mut at = Written::default();
    for token in tokens.into_iter().filter(|t| !t.is_empty()) {
        if token.starts_with(|c: char| c.is_ascii_digit()) && token.contains(':') {
            let (time, rest) = clock(token)?;
            at.clock = Some(time);
            match rest {
                "" => {}
                "Z" | "z" => at.zone = Some(0.0),
                r if r.eq_ignore_ascii_case("am") => at.pm = Some(false),
                r if r.eq_ignore_ascii_case("pm") => at.pm = Some(true),
                r => at.zone = Some(zone(r)?),
            }
        } else if token.contains('/') {
            let parts: Vec<_> = token.split('/').map(number).collect::<Option<_>>()?;
            match parts[..] {
                [(a, long), (b, _), (c, _)] if long > 2 => {
                    (at.year, at.month, at.day) = (Some((a, long)), Some(b - 1.0), Some(c));
                }
                [(a, _), (b, _), c] => {
                    (at.month, at.day, at.year) = (Some(a - 1.0), Some(b), Some(c));
                }
                _ => return None,
            }
        } else if token.starts_with(['+', '-']) {
            at.zone = Some(zone(token)?);
        } else if token.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let lower = token.to_ascii_lowercase();
            if let Some(offset) = lower
                .strip_prefix("gmt")
                .or_else(|| lower.strip_prefix("utc"))
            {
                at.zone = Some(if offset.is_empty() {
                    0.0
                } else {
                    zone(offset)?
                });
            } else if matches!(&lower[..], "z" | "ut") {
                at.zone = Some(0.0);
            } else if lower == "am" || lower == "pm" {
                at.pm = Some(lower == "pm");
            } else if let Some(month) = name_at(&MONTHS, token) {
                at.month = Some(month as f64);
            } else if name_at(&WEEKDAYS, token).is_none() {
                return None;
            }
        } else {
            let digits = token.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let suffix = &token[digits.len()..];
            if !matches!(
                suffix.to_ascii_lowercase().as_str(),
                "" | "st" | "nd" | "rd" | "th"
            ) {
                return None;
            }
            at.loose.push(number(digits)?);
        }
    }
    // Numbers left over are the day and the year, or all three of them for a
    // date written year first.
    match (at.month, &at.loose[..]) {
        (Some(_), &[(a, _), b]) if at.day.is_none() && at.year.is_none() => {
            if a > 31.0 {
                (at.year, at.day) = (Some((a, 4)), Some(b.0));
            } else {
                (at.day, at.year) = (Some(a), Some(b));
            }
        }
        (None, &[(a, long), (b, _), (c, _)]) if long > 2 => {
            (at.year, at.month, at.day) = (Some((a, long)), Some(b - 1.0), Some(c));
        }
        (_, []) => {}
        _ => return None,
    }
    let (mut year, digits) = at.year?;
    if digits <= 2 {
        year += if year < 50.0 { 2000.0 } else { 1900.0 };
    }
    let (month, day) = (at.month?, at.day?);
    if !(0.0..12.0).contains(&month)
        || day < 1.0
        || day > days_in_month(year as i64, month as i64 + 1) as f64
    {
        return None;
    }
    let [mut hours, minutes, seconds, ms] = at.clock.unwrap_or_default();
    if let Some(pm) = at.pm {
        if !(1.0..=12.0).contains(&hours) {
            return None;
        }
        hours = hours % 12.0 + if pm { 12.0 } else { 0.0 };
    }
    if hours > 24.0 || minutes > 59.0 || seconds > 59.0 {
        return None;
    }
    let time = make_time(hours, minutes, seconds, ms);
    Some(make_date(make_day(year, month, day), time) - at.zone.unwrap_or(0.0) * 60_000.0)
}

// Writing dates out.

#[derive(Clone, Copy)]
enum Style {
    /// `toISOString`.
    Iso,
    /// `toString`.
    Full,
    /// `toDateString`.
    Date,
    /// `toTimeString`.
    Time,
    /// `toUTCString`.
    Utc,
    /// `toLocaleString`, `toLocaleDateString` and `toLocaleTimeString`, which
    /// write as English does in the United States whatever they are asked.
    LocaleDate,
    LocaleTime,
    Locale,
}

fn padded(number: f64, width: usize) -> String {
    format!("{:0width$}", number as i64)
}

fn year_text(year: f64) -> String {
    if year < 0.0 {
        format!("-{}", padded(-year, 6))
    } else {
        padded(year, 4)
    }
}

pub(crate) fn iso_string(time: f64) -> String {
    let f = fields(time);
    let year = if (0.0..=9999.0).contains(&f[0]) {
        padded(f[0], 4)
    } else {
        format!(
            "{}{}",
            if f[0] < 0.0 { '-' } else { '+' },
            padded(f[0].abs(), 6)
        )
    };
    format!(
        "{year}-{}-{}T{}:{}:{}.{}Z",
        padded(f[1] + 1.0, 2),
        padded(f[2], 2),
        padded(f[3], 2),
        padded(f[4], 2),
        padded(f[5], 2),
        padded(f[6], 3)
    )
}

fn written(time: f64, style: Style) -> String {
    let f = fields(time);
    let weekday = &WEEKDAYS[f[7] as usize][..3];
    let month = &MONTHS[f[1] as usize][..3];
    let clock = format!(
        "{}:{}:{}",
        padded(f[3], 2),
        padded(f[4], 2),
        padded(f[5], 2)
    );
    let zone = "GMT+0000 (Coordinated Universal Time)";
    let date = format!("{weekday} {month} {} {}", padded(f[2], 2), year_text(f[0]));
    let hours = if f[3] % 12.0 == 0.0 {
        12.0
    } else {
        f[3] % 12.0
    };
    let us_date = format!("{}/{}/{}", f[1] + 1.0, f[2], f[0]);
    let us_time = format!(
        "{hours}:{}:{} {}",
        padded(f[4], 2),
        padded(f[5], 2),
        if f[3] < 12.0 { "AM" } else { "PM" }
    );
    match style {
        Style::Iso => iso_string(time),
        Style::Full => format!("{date} {clock} {zone}"),
        Style::Date => date,
        Style::Time => format!("{clock} {zone}"),
        Style::Utc => format!(
            "{weekday}, {} {month} {} {clock} GMT",
            padded(f[2], 2),
            year_text(f[0])
        ),
        Style::LocaleDate => us_date,
        Style::LocaleTime => us_time,
        Style::Locale => format!("{us_date}, {us_time}"),
    }
}

fn render(interp: &mut Interp, time: f64, style: Style) -> Eval<Value> {
    if time.is_nan() {
        return match style {
            Style::Iso => Err(interp.range_error("invalid time value")),
            _ => Ok(Value::str("Invalid Date")),
        };
    }
    Ok(Value::str(&written(time, style)))
}

/// How a `Date` is shown by `console.log`.
pub(crate) fn shown(time: f64) -> String {
    if time.is_nan() {
        "Invalid Date".into()
    } else {
        iso_string(time)
    }
}

// The built-in.

impl Interp {
    /// Milliseconds since 1970, by the clock.
    pub(crate) fn now_ms(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |since| since.as_millis() as f64)
    }

    /// What an object stands for where either a number or a string would do:
    /// a string for a date, a number for the rest.
    pub(crate) fn default_primitive(&mut self, value: &Value) -> Eval<Value> {
        let date =
            matches!(value, Value::Object(id) if matches!(self.object(*id).kind, Kind::Date(_)));
        self.to_primitive(value, date)
    }
}

fn this_date(interp: &mut Interp, this: &Value) -> Eval<(ObjectId, f64)> {
    if let Value::Object(id) = this
        && let Kind::Date(time) = &interp.object(*id).kind
    {
        return Ok((*id, *time));
    }
    Err(interp.type_error("this is not a Date"))
}

fn set_time(interp: &mut Interp, id: ObjectId, time: f64) {
    interp.object_mut(id).kind = Kind::Date(time);
}

/// The time given as year, month and so on, as `new Date` and `Date.UTC` take
/// them.
fn from_parts(interp: &mut Interp, arguments: &[Value]) -> Eval<f64> {
    let mut f: Fields = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for (at, value) in arguments.iter().take(7).enumerate() {
        f[at] = interp.to_number(value)?;
    }
    // Two-digit years are of the twentieth century.
    if f[0].is_finite() && (0.0..100.0).contains(&f[0].trunc()) {
        f[0] = 1900.0 + f[0].trunc();
    }
    Ok(from_fields(&f))
}

fn construct(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let time = match arguments {
        [] => interp.now_ms(),
        [one] => match one {
            Value::Object(id) if matches!(interp.object(*id).kind, Kind::Date(_)) => {
                let Kind::Date(time) = interp.object(*id).kind else {
                    unreachable!("just matched")
                };
                time
            }
            other => match interp.default_primitive(other)? {
                Value::String(units) => parse(&lossy(&units)),
                other => time_clip(interp.to_number(&other)?),
            },
        },
        many => from_parts(interp, many)?,
    };
    let proto = Some(interp.protos.date);
    Ok(Value::Object(
        interp.alloc(Object::new(proto, Kind::Date(time))),
    ))
}

fn get<const FIELD: usize>(interp: &mut Interp, this: Value, _: &[Value]) -> Eval<Value> {
    let (_, time) = this_date(interp, &this)?;
    Ok(Value::Number(if time.is_nan() {
        f64::NAN
    } else {
        fields(time)[FIELD]
    }))
}

/// A setter that sets up to `MOST` fields, from `FIRST` on.
fn set<const FIRST: usize, const MOST: usize>(
    interp: &mut Interp,
    this: Value,
    arguments: &[Value],
) -> Eval<Value> {
    let (id, time) = this_date(interp, &this)?;
    let mut numbers = Vec::new();
    for value in arguments.iter().take(MOST) {
        numbers.push(interp.to_number(value)?);
    }
    if numbers.is_empty() {
        numbers.push(f64::NAN);
    }
    let mut f = if !time.is_nan() {
        fields(time)
    } else if FIRST == 0 {
        // Setting the year of what is not a time starts from the epoch.
        fields(0.0)
    } else {
        return Ok(Value::Number(f64::NAN));
    };
    for (at, number) in numbers.into_iter().enumerate() {
        f[FIRST + at] = number;
    }
    let time = from_fields(&f);
    set_time(interp, id, time);
    Ok(Value::Number(time))
}

fn write(interp: &mut Interp, this: &Value, style: Style) -> Eval<Value> {
    let (_, time) = this_date(interp, this)?;
    render(interp, time, style)
}

pub(crate) fn install(interp: &mut Interp) {
    let proto = interp.plain();
    interp.protos.date = proto;
    let native = Native {
        call: |interp, _, _| {
            let now = interp.now_ms();
            render(interp, now, Style::Full)
        },
        construct: Some(construct),
        name: "Date",
        length: 7,
    };
    let date = interp.constructor(native, proto);
    interp.method(date, "now", 0, |interp, _, _| {
        Ok(Value::Number(interp.now_ms()))
    });
    interp.method(date, "parse", 1, |interp, _, arguments| {
        let written = interp.to_string(&arg(arguments, 0))?;
        Ok(Value::Number(parse(&lossy(&written))))
    });
    interp.method(date, "UTC", 7, |interp, _, arguments| {
        Ok(Value::Number(from_parts(interp, arguments)?))
    });

    // Local time is UTC, so each of these is there under both names.
    let getters: [(&str, &str, NativeFn); 8] = [
        ("getFullYear", "getUTCFullYear", get::<0>),
        ("getMonth", "getUTCMonth", get::<1>),
        ("getDate", "getUTCDate", get::<2>),
        ("getHours", "getUTCHours", get::<3>),
        ("getMinutes", "getUTCMinutes", get::<4>),
        ("getSeconds", "getUTCSeconds", get::<5>),
        ("getMilliseconds", "getUTCMilliseconds", get::<6>),
        ("getDay", "getUTCDay", get::<7>),
    ];
    for (local, utc, call) in getters {
        interp.method(proto, local, 0, call);
        interp.method(proto, utc, 0, call);
    }
    let setters: [(&str, &str, u8, NativeFn); 7] = [
        ("setFullYear", "setUTCFullYear", 3, set::<0, 3>),
        ("setMonth", "setUTCMonth", 2, set::<1, 2>),
        ("setDate", "setUTCDate", 1, set::<2, 1>),
        ("setHours", "setUTCHours", 4, set::<3, 4>),
        ("setMinutes", "setUTCMinutes", 3, set::<4, 3>),
        ("setSeconds", "setUTCSeconds", 2, set::<5, 2>),
        ("setMilliseconds", "setUTCMilliseconds", 1, set::<6, 1>),
    ];
    for (local, utc, length, call) in setters {
        interp.method(proto, local, length, call);
        interp.method(proto, utc, length, call);
    }
    for name in ["getTime", "valueOf"] {
        interp.method(proto, name, 0, |interp, this, _| {
            Ok(Value::Number(this_date(interp, &this)?.1))
        });
    }
    interp.method(proto, "getTimezoneOffset", 0, |interp, this, _| {
        let (_, time) = this_date(interp, &this)?;
        Ok(Value::Number(if time.is_nan() { f64::NAN } else { 0.0 }))
    });
    interp.method(proto, "setTime", 1, |interp, this, arguments| {
        let (id, _) = this_date(interp, &this)?;
        let time = time_clip(interp.to_number(&arg(arguments, 0))?);
        set_time(interp, id, time);
        Ok(Value::Number(time))
    });
    interp.method(proto, "toISOString", 0, |interp, this, _| {
        write(interp, &this, Style::Iso)
    });
    interp.method(proto, "toJSON", 1, |interp, this, _| {
        let (_, time) = this_date(interp, &this)?;
        if time.is_nan() {
            return Ok(Value::Null);
        }
        render(interp, time, Style::Iso)
    });
    interp.method(proto, "toString", 0, |interp, this, _| {
        write(interp, &this, Style::Full)
    });
    interp.method(proto, "toDateString", 0, |interp, this, _| {
        write(interp, &this, Style::Date)
    });
    interp.method(proto, "toTimeString", 0, |interp, this, _| {
        write(interp, &this, Style::Time)
    });
    for name in ["toUTCString", "toGMTString"] {
        interp.method(proto, name, 0, |interp, this, _| {
            write(interp, &this, Style::Utc)
        });
    }
    interp.method(proto, "toLocaleString", 0, |interp, this, _| {
        write(interp, &this, Style::Locale)
    });
    interp.method(proto, "toLocaleDateString", 0, |interp, this, _| {
        write(interp, &this, Style::LocaleDate)
    });
    interp.method(proto, "toLocaleTimeString", 0, |interp, this, _| {
        write(interp, &this, Style::LocaleTime)
    });
}
