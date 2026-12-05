//! Regular-session contract ported from `scripts/time_contract.py`.
//!
//! Ported behaviour:
//! * `_market`, `_calendar_source` (regular branch only)
//! * `calendar_days`
//! * `market_session`
//! * `confirmation_at`
//! * `bar_confirmed`
//! * `judgment_metadata`
//!
//! Deliberately not ported: the Toss HTTP client/configuration and the mutable
//! TTL cache.  Source selection is explicit; the default is the regular
//! exchange calendar.  Toss is modelled as unconfigured and never contacted.

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use serde_json::Value;

use crate::data;
use crate::error::CalendarError;
use crate::model::{
    is_truthy, json_equal, market_of, parse_aware, prefix_10, CalendarDays, Interval, Market,
    MarketSession, MarketState, SessionEvaluation, SessionScope, SessionSource, CONFIRM_BUFFER_MIN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceChoice {
    Exchange,
    Toss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Timeframe {
    Other,
    Weekly,
    Monthly,
    Intraday(i64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CandleTime {
    Text(String),
    Number(f64),
}

impl CandleTime {
    pub fn from_json(value: &Value) -> Result<Self, CalendarError> {
        match value {
            Value::String(text) => Ok(CandleTime::Text(text.clone())),
            Value::Number(number) => number
                .as_f64()
                .map(CandleTime::Number)
                .ok_or(CalendarError::InvalidCandleTime),
            _ => Err(CalendarError::InvalidCandleTime),
        }
    }

    fn first_ten_as_date(&self) -> Result<NaiveDate, CalendarError> {
        let text = match self {
            CandleTime::Text(text) => text.clone(),
            CandleTime::Number(number) => python_float_str(*number),
        };
        let prefix: String = text.chars().take(10).collect();
        crate::model::parse_date(&prefix)
    }

    fn as_epoch(&self) -> Result<DateTime<Utc>, CalendarError> {
        let seconds = match self {
            CandleTime::Number(number) => *number,
            CandleTime::Text(text) => text
                .trim()
                .parse::<f64>()
                .map_err(|_| CalendarError::InvalidCandleTime)?,
        };
        if !seconds.is_finite() || seconds < i64::MIN as f64 || seconds > i64::MAX as f64 {
            return Err(CalendarError::InvalidCandleTime);
        }
        let floor = seconds.floor();
        let mut whole = floor as i64;
        let mut micros = ((seconds - floor) * 1_000_000.0).round() as i64;
        if micros >= 1_000_000 {
            whole = whole
                .checked_add(1)
                .ok_or(CalendarError::InvalidCandleTime)?;
            micros -= 1_000_000;
        }
        if micros < 0 {
            return Err(CalendarError::InvalidCandleTime);
        }
        DateTime::from_timestamp(whole, (micros * 1_000) as u32)
            .ok_or(CalendarError::InvalidCandleTime)
    }
}

fn python_float_str(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

fn resolve_source(source: Option<&str>) -> Result<SourceChoice, CalendarError> {
    match source {
        None | Some("yfinance") | Some("yahoo") | Some("exchange-calendar") => {
            Ok(SourceChoice::Exchange)
        }
        Some("toss") => Ok(SourceChoice::Toss),
        Some(_) => Err(CalendarError::UnsupportedSessionSource),
    }
}

/// Source label used by `judgment_metadata` when checking a reused session.
fn expected_source_label(code: &str, source: &str) -> Option<&'static str> {
    if market_of(code) == Market::Continuous {
        return Some("continuous");
    }
    resolve_source(Some(source))
        .ok()
        .map(|choice| match choice {
            SourceChoice::Exchange => "exchange-calendar",
            SourceChoice::Toss => "toss",
        })
}

fn timeframe(tf: &str) -> Timeframe {
    match tf {
        "W" => Timeframe::Weekly,
        "M" => Timeframe::Monthly,
        "M5" => Timeframe::Intraday(5),
        "M15" => Timeframe::Intraday(15),
        "M30" => Timeframe::Intraday(30),
        "H1" => Timeframe::Intraday(60),
        "H2" => Timeframe::Intraday(120),
        "H4" => Timeframe::Intraday(240),
        // The original treats every non-W/M, non-intraday label as a daily
        // label; "D" is simply the documented member of that set.
        _ => Timeframe::Other,
    }
}

pub(crate) fn local_date(tz: &str, at: DateTime<Utc>) -> Result<NaiveDate, CalendarError> {
    if tz == "UTC" || tz == "Etc/UTC" {
        return Ok(at.date_naive());
    }
    let zone = data::set()?
        .zone(tz)
        .ok_or(CalendarError::InvalidTimezone)?;
    zone.local_date(at)
        .ok_or(CalendarError::ExchangeCalendarUnavailable)
}

fn next_midnight(day: NaiveDate) -> Result<DateTime<Utc>, CalendarError> {
    let next = day
        .checked_add_signed(TimeDelta::days(1))
        .ok_or(CalendarError::InvalidDate)?;
    Ok(DateTime::<Utc>::from_naive_utc_and_offset(
        next.and_hms_opt(0, 0, 0)
            .ok_or(CalendarError::InvalidDate)?,
        Utc,
    ))
}

fn first_of_next_month(day: NaiveDate) -> Result<DateTime<Utc>, CalendarError> {
    let (year, month) = if day.month() == 12 {
        (
            day.year()
                .checked_add(1)
                .ok_or(CalendarError::InvalidDate)?,
            1,
        )
    } else {
        (day.year(), day.month() + 1)
    };
    let first = NaiveDate::from_ymd_opt(year, month, 1).ok_or(CalendarError::InvalidDate)?;
    Ok(DateTime::<Utc>::from_naive_utc_and_offset(
        first
            .and_hms_opt(0, 0, 0)
            .ok_or(CalendarError::InvalidDate)?,
        Utc,
    ))
}

fn is_month_end(day: NaiveDate) -> Result<bool, CalendarError> {
    let first_next = first_of_next_month(day)?.date_naive();
    let last = first_next
        .checked_sub_signed(TimeDelta::days(1))
        .ok_or(CalendarError::InvalidDate)?;
    Ok(last == day)
}

pub fn calendar_days(market: Market, date: NaiveDate) -> Result<CalendarDays, CalendarError> {
    data::set()?.calendar_for_market(market)?.days(date)
}

/// Port of `market_session`.  `source=None` is the regular-calendar default.
/// An explicit `"toss"` is always unconfigured here: this crate never reads
/// credentials and never makes a request.
pub fn market_session(code: &str, now: DateTime<Utc>, source: Option<&str>) -> MarketSession {
    let market = market_of(code);
    let mut result = MarketSession::unknown(market, now);
    if market == Market::Continuous {
        result.state = MarketState::Open;
        result.session_date = Some(now.date_naive());
        result.source = SessionSource::Continuous;
        result.scope = SessionScope::Continuous;
        return result;
    }

    let choice = match resolve_source(source) {
        Ok(choice) => choice,
        Err(_) => return result,
    };
    result.source = SessionSource::ExchangeCalendar;
    result.scope = SessionScope::Regular;
    if choice == SourceChoice::Toss {
        result.source = SessionSource::Toss;
        result.scope = SessionScope::Integrated;
        // Toss remains unavailable without credentials/online access.
        // The original returns state=unknown in exactly this situation.
        return result;
    }

    let today = match local_date(market.timezone(), now) {
        Ok(date) => date,
        Err(_) => return result,
    };
    let days = match calendar_days(market, today) {
        Ok(days) => days,
        Err(_) => return result,
    };
    let evaluation = evaluate_sessions(&days, now, today);
    result.state = evaluation.state;
    result.session_date = evaluation.session_date;
    result.next_transition_at = evaluation.next_transition_at;
    result.last_session_end = evaluation.last_session_end;
    result
}

/// Shared session-state evaluation, also used by synthetic split/Toss tests.
pub fn evaluate_sessions(
    days: &CalendarDays,
    now: DateTime<Utc>,
    today: NaiveDate,
) -> SessionEvaluation {
    let mut boundaries = Vec::new();
    let mut completed = Vec::new();
    for (_, intervals) in days.iter_sorted() {
        for interval in intervals {
            boundaries.push(interval.start);
            boundaries.push(interval.end);
        }
        if let Some(end) = intervals.iter().map(|interval| interval.end).max() {
            if end <= now {
                completed.push(end);
            }
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let next_transition_at = boundaries.into_iter().find(|boundary| *boundary > now);
    let last_session_end = completed.into_iter().max();

    for (date, intervals) in days.iter_sorted() {
        for interval in intervals {
            if interval.contains(now) {
                return SessionEvaluation {
                    state: MarketState::Open,
                    session_date: Some(date),
                    next_transition_at,
                    last_session_end,
                };
            }
        }
    }
    for (date, intervals) in days.iter_sorted() {
        if intervals.is_empty() {
            continue;
        }
        let earliest = intervals.iter().map(|interval| interval.start).min();
        let latest = intervals.iter().map(|interval| interval.end).max();
        if let (Some(earliest), Some(latest)) = (earliest, latest) {
            if earliest <= now && now < latest {
                return SessionEvaluation {
                    state: MarketState::Break,
                    session_date: Some(date),
                    next_transition_at,
                    last_session_end,
                };
            }
        }
    }
    let previous = days
        .iter_sorted()
        .filter(|(_, intervals)| {
            intervals
                .iter()
                .map(|interval| interval.end)
                .max()
                .is_some_and(|end| end <= now)
        })
        .map(|(date, _)| date)
        .max()
        .unwrap_or(today);
    SessionEvaluation {
        state: MarketState::Closed,
        session_date: Some(previous),
        next_transition_at,
        last_session_end,
    }
}

/// Port of `confirmation_at`.  For non-continuous tickers the source is
/// validated exactly where the original calls `calendar_days`; Toss remains
/// unconfigured.
pub fn confirmation_at(
    code: &str,
    tz: &str,
    candle_time: &CandleTime,
    tf: &str,
    source: Option<&str>,
) -> Result<DateTime<Utc>, CalendarError> {
    let market = market_of(code);
    let timeframe = timeframe(tf);
    let intraday_minutes = match timeframe {
        Timeframe::Intraday(minutes) => Some(minutes),
        _ => None,
    };

    let day;
    // Assigned on every branch below; the sentinel keeps the compiler from
    // having to reason about the `Monthly + continuous` combination.
    let mut end = DateTime::<Utc>::from_timestamp(0, 0).expect("the Unix epoch is representable");
    if let Some(minutes) = intraday_minutes {
        let start = candle_time.as_epoch()?;
        end = start
            .checked_add_signed(TimeDelta::minutes(minutes))
            .ok_or(CalendarError::InvalidTimestamp)?;
        // The original computes the local date unconditionally, including for
        // continuous markets where the calendar branch is then skipped.
        day = local_date(tz, start)?;
    } else {
        day = candle_time.first_ten_as_date()?;
        if timeframe == Timeframe::Weekly && day.weekday().num_days_from_monday() != 4 {
            return Err(CalendarError::WeeklyLabelMustBeFriday);
        }
        if timeframe == Timeframe::Monthly {
            if !is_month_end(day)? {
                return Err(CalendarError::MonthlyLabelMustBeMonthEnd);
            }
            if market == Market::Continuous {
                end = first_of_next_month(day)?;
            }
        }
        if !(timeframe == Timeframe::Monthly && market == Market::Continuous) {
            end = next_midnight(day)?;
        }
    }

    if market != Market::Continuous {
        match resolve_source(source)? {
            SourceChoice::Exchange => {}
            SourceChoice::Toss => return Err(CalendarError::TossCalendarUnconfigured),
        }
        let days = calendar_days(market, day)?;
        let intervals: Vec<Interval> = match timeframe {
            Timeframe::Weekly => {
                let monday = day
                    .checked_sub_signed(TimeDelta::days(4))
                    .ok_or(CalendarError::WeeklySessionUnknown)?;
                let chosen = days
                    .iter_sorted()
                    .filter(|(date, values)| *date >= monday && *date <= day && !values.is_empty())
                    .map(|(date, _)| date)
                    .max()
                    .ok_or(CalendarError::WeeklySessionUnknown)?;
                days.get(chosen)
                    .map(<[Interval]>::to_vec)
                    .ok_or(CalendarError::WeeklySessionUnknown)?
            }
            Timeframe::Intraday(_) => {
                let start = candle_time.as_epoch()?;
                let mut found = None;
                for (_, values) in days.iter_python_order() {
                    if values
                        .iter()
                        .any(|interval| interval.start <= start && start < interval.end)
                    {
                        found = Some(values.to_vec());
                        break;
                    }
                }
                found.ok_or(CalendarError::BucketSessionUnknown)?
            }
            Timeframe::Monthly => {
                let mut session_end = None;
                for (date, values) in days.iter_sorted() {
                    if date.year() == day.year() && date.month() == day.month() && date <= day {
                        for interval in values {
                            session_end =
                                Some(session_end.map_or(interval.end, |current: DateTime<Utc>| {
                                    current.max(interval.end)
                                }));
                        }
                    }
                }
                let session_end = session_end.ok_or(CalendarError::MonthlySessionUnknown)?;
                vec![Interval {
                    start: DateTime::<Utc>::from_naive_utc_and_offset(
                        day.and_hms_opt(0, 0, 0)
                            .ok_or(CalendarError::MonthlySessionUnknown)?,
                        Utc,
                    ),
                    end: session_end,
                }]
            }
            Timeframe::Other => days
                .get(day)
                .map(<[Interval]>::to_vec)
                .ok_or(CalendarError::NoTradingSession)?,
        };
        if intervals.is_empty() {
            return Err(CalendarError::NoTradingSession);
        }
        let session_end = intervals
            .iter()
            .map(|interval| interval.end)
            .max()
            .expect("non-empty intervals");
        if intraday_minutes.is_some() {
            end = end.min(session_end);
        } else {
            end = session_end;
        }
    }

    end.checked_add_signed(TimeDelta::minutes(CONFIRM_BUFFER_MIN))
        .ok_or(CalendarError::InvalidTimestamp)
}

pub fn bar_confirmed(
    code: &str,
    tz: &str,
    last_t: &CandleTime,
    tf: &str,
    now: DateTime<Utc>,
    source: Option<&str>,
) -> bool {
    match confirmation_at(code, tz, last_t, tf, source) {
        Ok(threshold) => now >= threshold,
        Err(_) => false,
    }
}

/// Port of `judgment_metadata`.  Extra fields in `out` are preserved.  The
/// function is defensive about malformed frames: it returns the metadata
/// defaults instead of panicking.
pub fn judgment_metadata(
    out: &Value,
    code: &str,
    tz: &str,
    tf: &str,
    now: DateTime<Utc>,
    provided_session: Option<&Value>,
) -> Value {
    let mut result = out.clone();
    let Some(_) = out.as_object() else {
        return result;
    };
    let source_value = out.get("source").cloned();
    let source_text = source_value.as_ref().and_then(Value::as_str);

    let mut session = provided_session.cloned();
    if let Some(session_value) = session.as_ref() {
        if let Some(source) = source_text {
            let expected = expected_source_label(code, source);
            let actual = session_value.get("source").and_then(Value::as_str);
            if expected.is_none() || actual != expected {
                session = None;
            }
        }
    }
    let session = session.unwrap_or_else(|| market_session(code, now, source_text).to_json());

    let candles = out
        .get("candles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let last = candles
        .last()
        .and_then(|candle| candle.get("time"))
        .cloned();

    let Some(object) = result.as_object_mut() else {
        return result;
    };
    object.insert("marketSession".into(), session.clone());
    object.insert("snapshotEligible".into(), Value::Bool(false));
    object.insert("lastConfirmedTime".into(), Value::Null);
    object.insert("confirmed".into(), Value::Bool(false));
    object.insert("nextConfirmationAt".into(), Value::Null);
    object.insert(
        "confirmedPolicy".into(),
        Value::String("market-calendar".into()),
    );

    let Some(fetched) = out
        .get("fetchedAt")
        .and_then(|value| parse_aware(value).ok())
    else {
        return result;
    };
    if fetched > now {
        return result;
    }

    let mut data_date = match out.get("sourceDate") {
        Some(value) => value.clone(),
        None => last.clone().unwrap_or(Value::Null),
    };
    if timeframe(tf).is_intraday() {
        if let Some(last_value) = last.as_ref() {
            let Ok(candle) = CandleTime::from_json(last_value) else {
                return result;
            };
            let Ok(start) = candle.as_epoch() else {
                return result;
            };
            let Ok(date) = local_date(tz, start) else {
                return result;
            };
            data_date = Value::String(crate::model::iso_date(date));
        }
    }

    let session_state = session.get("state").and_then(Value::as_str).unwrap_or("");
    let session_date = session.get("sessionDate").and_then(Value::as_str);
    let last_error = out.get("lastError").is_some_and(is_truthy);
    let stale = out.get("stale").is_some_and(is_truthy);
    let snapshot_eligible = !candles.is_empty()
        && matches!(session_state, "open" | "break")
        && session_date.is_some_and(|date| prefix_10(&data_date) == date)
        && !last_error
        && !stale;
    if let Some(object) = result.as_object_mut() {
        object.insert("snapshotEligible".into(), Value::Bool(snapshot_eligible));
    }
    if session_state == "unknown" || last_error {
        return result;
    }

    for candle in candles.iter().rev() {
        let Some(time) = candle.get("time") else {
            break;
        };
        let Ok(candle_time) = CandleTime::from_json(time) else {
            break;
        };
        let Ok(threshold) = confirmation_at(code, tz, &candle_time, tf, source_text) else {
            break;
        };
        if last
            .as_ref()
            .is_some_and(|last_value| json_equal(time, last_value))
        {
            if let Some(object) = result.as_object_mut() {
                object.insert(
                    "nextConfirmationAt".into(),
                    Value::String(crate::model::iso_ts(threshold)),
                );
            }
        }
        if threshold <= now && threshold <= fetched {
            let is_last = last
                .as_ref()
                .is_some_and(|last_value| json_equal(time, last_value));
            if let Some(object) = result.as_object_mut() {
                object.insert("lastConfirmedTime".into(), time.clone());
                object.insert("confirmed".into(), Value::Bool(is_last));
            }
            break;
        }
    }
    result
}

impl Timeframe {
    fn is_intraday(self) -> bool {
        matches!(self, Timeframe::Intraday(_))
    }
}
