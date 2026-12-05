//! Calendar and JavaScript-Date-compatible time arithmetic.
//!
//! The original computes bar dates with the browser's local `Date`:
//!
//! * a numeric bar time is Unix **seconds** and `new Date(t * 1000)` is an
//!   absolute instant;
//! * a string bar time is parsed as local wall time by appending
//!   `"T00:00:00"`;
//! * `Date#setMonth` keeps the day-of-month and normalises overflow into the
//!   next month (JavaScript `MakeDay`), e.g. 2026-03-31 minus one month is
//!   2026-03-03, not 2026-02-28;
//! * converting local wall time to an instant on a US spring-forward day
//!   shifts forward through the gap, while an ambiguous fall-back wall time
//!   chooses the earlier instant.
//!
//! This module implements that behaviour explicitly for the three zones the
//! chart uses. An unknown zone, or a local year outside the documented range,
//! is an error rather than a silent substitution.

use std::fmt;

use serde::Serialize;
use serde_json::{json, Value};

/// JavaScript's `Date` time clip limit, in milliseconds.
pub const JS_MAX_TIME_MS: f64 = 8.64e15;

/// Time zones supported by the view model.
///
/// * `Utc` — fixed +00:00.
/// * `AsiaSeoul` — +09:00 since 1962, with the 1987 and 1988 Korean DST
///   periods modelled. Before 1962 the original used a different offset
///   (+08:30 until 1961-08-10); that range is rejected explicitly.
/// * `AmericaNewYork` — US Eastern rules from 1967 through 2100, including
///   the 1974/1975 emergency start dates and the pre-2007 April/October
///   rule. Earlier years are rejected because the IANA history is more
///   complicated than the federal rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeZone {
    Utc,
    AsiaSeoul,
    AmericaNewYork,
}

impl TimeZone {
    pub const ALL: [TimeZone; 3] = [TimeZone::Utc, TimeZone::AsiaSeoul, TimeZone::AmericaNewYork];

    pub fn parse(name: &str) -> Result<Self, TimeError> {
        match name {
            "UTC" => Ok(TimeZone::Utc),
            "Asia/Seoul" => Ok(TimeZone::AsiaSeoul),
            "America/New_York" => Ok(TimeZone::AmericaNewYork),
            other => Err(TimeError::UnsupportedZone(other.to_string())),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            TimeZone::Utc => "UTC",
            TimeZone::AsiaSeoul => "Asia/Seoul",
            TimeZone::AmericaNewYork => "America/New_York",
        }
    }

    fn year_range(self) -> (i32, i32) {
        match self {
            TimeZone::Utc => (1, 9999),
            TimeZone::AsiaSeoul => (1962, 2100),
            TimeZone::AmericaNewYork => (1967, 2100),
        }
    }

    fn check_year(self, year: i32) -> Result<(), TimeError> {
        let (lo, hi) = self.year_range();
        if (lo..=hi).contains(&year) {
            Ok(())
        } else {
            Err(TimeError::UnsupportedYear {
                zone: self,
                year,
                supported: format!("{lo}..={hi}"),
            })
        }
    }
}

/// Errors from calendar conversion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimeError {
    UnsupportedZone(String),
    UnsupportedYear {
        zone: TimeZone,
        year: i32,
        supported: String,
    },
    OutOfRange,
}

impl fmt::Display for TimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TimeError::UnsupportedZone(z) => write!(f, "unsupported time zone: {z}"),
            TimeError::UnsupportedYear {
                zone,
                year,
                supported,
            } => write!(
                f,
                "local year {year} is outside the supported range {supported} for {}",
                zone.name()
            ),
            TimeError::OutOfRange => write!(f, "instant is outside the JavaScript Date range"),
        }
    }
}

impl std::error::Error for TimeError {}

/// A JavaScript value used as a bar time, marker time, or marker lane.
///
/// `Missing` is `undefined` (the property was absent); `Null` is an explicit
/// `null`. They are distinct in JavaScript and stay distinct here.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum BarTime {
    #[default]
    Missing,
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    /// Array/object. JavaScript compares those by identity, which JSON cannot
    /// preserve, so they never compare equal unless the caller uses the same
    /// value twice through the typed API. Such values are outside the chart's
    /// documented time domain.
    Other,
}

impl BarTime {
    pub fn from_json(value: Option<&Value>) -> Self {
        match value {
            None => BarTime::Missing,
            Some(Value::Null) => BarTime::Null,
            Some(Value::Bool(b)) => BarTime::Bool(*b),
            Some(Value::Number(n)) => BarTime::Number(n.as_f64().unwrap_or(f64::NAN)),
            Some(Value::String(s)) => BarTime::Text(s.clone()),
            Some(_) => BarTime::Other,
        }
    }

    /// JSON form. `Missing` becomes `null` because JSON has no `undefined`.
    pub fn to_json(&self) -> Value {
        match self {
            BarTime::Missing | BarTime::Null => Value::Null,
            BarTime::Bool(b) => json!(b),
            BarTime::Number(n) => {
                if n.is_finite() {
                    json!(n)
                } else {
                    Value::Null
                }
            }
            BarTime::Text(s) => json!(s),
            BarTime::Other => Value::Null,
        }
    }

    /// JavaScript truthiness.
    pub fn is_truthy(&self) -> bool {
        match self {
            BarTime::Missing | BarTime::Null => false,
            BarTime::Bool(b) => *b,
            BarTime::Number(n) => *n != 0.0 && !n.is_nan(),
            BarTime::Text(s) => !s.is_empty(),
            BarTime::Other => true,
        }
    }

    /// JavaScript `===` for the value kinds that can appear in JSON.
    ///
    /// `0 === -0`, `NaN !== NaN`, and values of different types never match.
    pub fn strict_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (BarTime::Missing, BarTime::Missing) => true,
            (BarTime::Null, BarTime::Null) => true,
            (BarTime::Bool(a), BarTime::Bool(b)) => a == b,
            (BarTime::Number(a), BarTime::Number(b)) => a == b,
            (BarTime::Text(a), BarTime::Text(b)) => a == b,
            // Identity comparison is not representable after JSON parsing.
            (BarTime::Other, BarTime::Other) => false,
            _ => false,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            BarTime::Missing => "missing",
            BarTime::Null => "null",
            BarTime::Bool(_) => "boolean",
            BarTime::Number(_) => "number",
            BarTime::Text(_) => "string",
            BarTime::Other => "object-or-array",
        }
    }
}

impl Serialize for BarTime {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_json().serialize(serializer)
    }
}

/// A Gregorian local date and wall-clock time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CivilDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub milli: u32,
}

impl CivilDateTime {
    pub const fn midnight(year: i32, month: u32, day: u32) -> Self {
        Self {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
            milli: 0,
        }
    }
}

/// JavaScript `Math.round`.
///
/// The negative half-open interval `[-0.5, 0)` becomes `-0`, matching V8;
/// Rust's `f64::round` would return `-1` for `-0.5`.
pub fn js_round(value: f64) -> f64 {
    if value.is_nan() || value.is_infinite() {
        value
    } else if (-0.5..0.0).contains(&value) {
        -0.0
    } else {
        (value + 0.5).floor()
    }
}

// ---------------------------------------------------------------------------
// Proleptic Gregorian arithmetic (Howard Hinnant's days_from_civil).
// ---------------------------------------------------------------------------

pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Day-of-week with Sunday = 0, for a day number from 1970-01-01.
pub fn weekday_from_days(z: i64) -> u32 {
    (z + 4).rem_euclid(7) as u32
}

fn nth_weekday_day(year: i32, month: u32, weekday: u32, n: u32) -> u32 {
    let first = days_from_civil(year, month, 1);
    let first_wd = weekday_from_days(first);
    let offset = (weekday as i64 - first_wd as i64).rem_euclid(7) as u32;
    1 + offset + 7 * (n - 1)
}

fn last_weekday_day(year: i32, month: u32, weekday: u32) -> u32 {
    let last = days_in_month(year, month);
    let z = days_from_civil(year, month, last);
    let last_wd = weekday_from_days(z);
    let offset = (last_wd as i64 - weekday as i64).rem_euclid(7) as u32;
    last - offset
}

fn date_ms(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    milli: u32,
) -> i64 {
    days_from_civil(year, month, day) * 86_400_000
        + hour as i64 * 3_600_000
        + minute as i64 * 60_000
        + second as i64 * 1_000
        + milli as i64
}

/// Normalise a day-of-month the way JavaScript `MakeDay` does: day 31 in a
/// 30-day month rolls into the next month, day 31 in February becomes March 2
/// or March 3.
fn normalize_date(year: i32, month: u32, day: u32) -> Result<(i32, u32, u32), TimeError> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(TimeError::OutOfRange);
    }
    let z = days_from_civil(year, month, 1) + day as i64 - 1;
    Ok(civil_from_days(z))
}

fn time_clip(ms: i64) -> Result<i64, TimeError> {
    if (ms as f64).abs() > JS_MAX_TIME_MS {
        Err(TimeError::OutOfRange)
    } else {
        Ok(ms)
    }
}

// ---------------------------------------------------------------------------
// Time-zone rules.
// ---------------------------------------------------------------------------

fn seoul_offset_at_utc(ms: i64) -> Result<i64, TimeError> {
    let days = ms.div_euclid(86_400_000);
    let (year, _, _) = civil_from_days(days);
    TimeZone::AsiaSeoul.check_year(year)?;
    // Korean DST 1987-05-10 02:00 -> 1987-10-11 03:00 and
    // 1988-05-08 02:00 -> 1988-10-09 03:00 (local wall clock).
    let bounds = match year {
        1987 => Some((
            date_ms(1987, 5, 10, 2, 0, 0, 0) - 9 * 3_600_000,
            date_ms(1987, 10, 11, 3, 0, 0, 0) - 10 * 3_600_000,
        )),
        1988 => Some((
            date_ms(1988, 5, 8, 2, 0, 0, 0) - 9 * 3_600_000,
            date_ms(1988, 10, 9, 3, 0, 0, 0) - 10 * 3_600_000,
        )),
        _ => None,
    };
    if let Some((start, end)) = bounds {
        if ms >= start && ms < end {
            return Ok(10 * 3_600_000);
        }
    }
    Ok(9 * 3_600_000)
}

/// US Eastern DST bounds as UTC instants.
fn new_york_dst_bounds(year: i32) -> (i64, i64) {
    let (start_month, start_day) = if year == 1974 {
        (1, 6)
    } else if year == 1975 {
        (2, 23)
    } else if year >= 2007 {
        (3, nth_weekday_day(year, 3, 0, 2))
    } else if year >= 1987 {
        (4, nth_weekday_day(year, 4, 0, 1))
    } else {
        (4, last_weekday_day(year, 4, 0))
    };
    let (end_month, end_day) = if year >= 2007 {
        (11, nth_weekday_day(year, 11, 0, 1))
    } else {
        (10, last_weekday_day(year, 10, 0))
    };
    // 02:00 local standard time (EST, -05:00) starts DST; 02:00 local
    // daylight time (EDT, -04:00) ends it.
    let start = date_ms(year, start_month, start_day, 2, 0, 0, 0) + 5 * 3_600_000;
    let end = date_ms(year, end_month, end_day, 2, 0, 0, 0) + 4 * 3_600_000;
    (start, end)
}

fn new_york_offset_at_utc(ms: i64) -> Result<i64, TimeError> {
    let days = ms.div_euclid(86_400_000);
    let (year, _, _) = civil_from_days(days);
    TimeZone::AmericaNewYork.check_year(year)?;
    let (start, end) = new_york_dst_bounds(year);
    if ms >= start && ms < end {
        Ok(-4 * 3_600_000)
    } else {
        Ok(-5 * 3_600_000)
    }
}

fn offset_at_utc(zone: TimeZone, ms: i64) -> Result<i64, TimeError> {
    match zone {
        TimeZone::Utc => Ok(0),
        TimeZone::AsiaSeoul => seoul_offset_at_utc(ms),
        TimeZone::AmericaNewYork => new_york_offset_at_utc(ms),
    }
}

/// Convert local wall time to an instant, following JavaScript's handling of
/// DST gaps and folds.
fn local_to_epoch(zone: TimeZone, dt: CivilDateTime) -> Result<i64, TimeError> {
    zone.check_year(dt.year)?;
    let (y, m, d) = normalize_date(dt.year, dt.month, dt.day)?;
    zone.check_year(y)?;
    let local_ms = date_ms(y, m, d, dt.hour, dt.minute, dt.second, dt.milli);

    let (offsets, gap_fallback): (&[i64], i64) = match zone {
        TimeZone::Utc => (&[0], 0),
        TimeZone::AsiaSeoul => (&[9 * 3_600_000, 10 * 3_600_000], 9 * 3_600_000),
        TimeZone::AmericaNewYork => (&[-5 * 3_600_000, -4 * 3_600_000], -5 * 3_600_000),
    };
    if zone == TimeZone::Utc {
        return time_clip(local_ms);
    }

    let mut valid: Vec<i64> = Vec::new();
    for &offset in offsets {
        let utc = local_ms - offset;
        if offset_at_utc(zone, utc).ok() == Some(offset) {
            valid.push(utc);
        }
    }
    match valid.len() {
        0 => time_clip(local_ms - gap_fallback),
        1 => time_clip(valid[0]),
        _ => time_clip(*valid.iter().min().unwrap_or(&valid[0])),
    }
}

/// Break an instant into local calendar fields for `zone`.
pub fn local_datetime(zone: TimeZone, ms: i64) -> Result<CivilDateTime, TimeError> {
    let offset = offset_at_utc(zone, ms)?;
    let local = ms + offset;
    let days = local.div_euclid(86_400_000);
    let rem = local.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    zone.check_year(year)?;
    Ok(CivilDateTime {
        year,
        month,
        day,
        hour: (rem / 3_600_000) as u32,
        minute: ((rem / 60_000) % 60) as u32,
        second: ((rem / 1_000) % 60) as u32,
        milli: (rem % 1_000) as u32,
    })
}

/// Parse the string forms the original reaches by appending `"T00:00:00"`.
///
/// V8 accepts `YYYY`, `YYYY-MM`, and `YYYY-MM-DD`; a day beyond the month is
/// normalised (2026-02-30 becomes 2026-03-02), while day 32 or month 13 is an
/// invalid date. Unsupported forms return `None` (an invalid `Date`), not an
/// error: the original also produces `Invalid Date` there.
pub fn parse_local_date_string(text: &str) -> Option<CivilDateTime> {
    let bytes = text.as_bytes();
    let parse_digits = |range: std::ops::Range<usize>| -> Option<u32> {
        if !range
            .clone()
            .all(|i| bytes.get(i).is_some_and(u8::is_ascii_digit))
        {
            return None;
        }
        std::str::from_utf8(&bytes[range]).ok()?.parse().ok()
    };
    let (year, month, day) = match bytes.len() {
        4 => (parse_digits(0..4)?, 1, 1),
        7 if bytes[4] == b'-' => (parse_digits(0..4)?, parse_digits(5..7)?, 1),
        10 if bytes[4] == b'-' && bytes[7] == b'-' => (
            parse_digits(0..4)?,
            parse_digits(5..7)?,
            parse_digits(8..10)?,
        ),
        _ => return None,
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year > 9999 {
        return None;
    }
    let (y, m, d) = normalize_date(year as i32, month, day).ok()?;
    Some(CivilDateTime::midnight(y, m, d))
}

/// JavaScript `barDateVal`: the instant used by the range preset comparison.
///
/// Returns `Ok(None)` for a value that becomes an `Invalid Date` (missing,
/// null, invalid string, non-finite number), and an error only when the value
/// names a real date outside the supported calendar range.
pub fn bar_date_val(zone: TimeZone, time: &BarTime) -> Result<Option<i64>, TimeError> {
    match time {
        BarTime::Number(n) => {
            if !n.is_finite() {
                return Ok(None);
            }
            let ms = (n * 1000.0).trunc();
            if ms.abs() > JS_MAX_TIME_MS {
                return Ok(None);
            }
            Ok(Some(ms as i64))
        }
        BarTime::Text(text) => match parse_local_date_string(text) {
            None => Ok(None),
            Some(dt) => local_to_epoch(zone, dt).map(Some),
        },
        _ => Ok(None),
    }
}

/// JavaScript `Date#setMonth` in a local zone, with `MakeDay` overflow.
pub fn set_month_local(zone: TimeZone, epoch_ms: i64, delta_months: i32) -> Result<i64, TimeError> {
    let dt = local_datetime(zone, epoch_ms)?;
    let total_months = dt.year as i64 * 12 + dt.month as i64 - 1 + delta_months as i64;
    let year = total_months.div_euclid(12) as i32;
    let month = (total_months.rem_euclid(12) + 1) as u32;
    zone.check_year(year)?;
    let (y, m, d) = normalize_date(year, month, dt.day)?;
    let shifted = CivilDateTime {
        year: y,
        month: m,
        day: d,
        ..dt
    };
    local_to_epoch(zone, shifted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        for z in [-1_000_000, -1, 0, 1, 719_468, 1_000_000] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z, "{z} -> {y}-{m}-{d}");
        }
    }

    #[test]
    fn js_round_matches_v8_edges() {
        assert!(js_round(0.5).eq(&1.0));
        assert!(js_round(1.5).eq(&2.0));
        assert!(js_round(-1.5).eq(&-1.0));
        assert!(js_round(-0.5).is_sign_negative());
        assert_eq!(js_round(-0.5), 0.0);
    }

    #[test]
    fn new_york_spring_gap_and_fall_fold() {
        // 2026-03-08 02:30 local does not exist; JavaScript lands on 03:30 EDT.
        let gap = CivilDateTime {
            year: 2026,
            month: 3,
            day: 8,
            hour: 2,
            minute: 30,
            second: 0,
            milli: 0,
        };
        assert_eq!(
            local_to_epoch(TimeZone::AmericaNewYork, gap).unwrap(),
            1_772_955_000_000
        );
        // 2026-11-01 01:30 local is ambiguous; JavaScript chooses the earlier
        // (EDT) instant.
        let fold = CivilDateTime {
            year: 2026,
            month: 11,
            day: 1,
            hour: 1,
            minute: 30,
            second: 0,
            milli: 0,
        };
        assert_eq!(
            local_to_epoch(TimeZone::AmericaNewYork, fold).unwrap(),
            1_793_511_000_000
        );
    }
}
