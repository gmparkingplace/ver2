//! Small value types shared by the calendar contract and its JSON surface.
//!
//! The Python original returns plain dicts.  These types keep the same field
//! names and values while giving the Rust product a typed boundary.  JSON
//! rendering is deliberately explicit so timestamps match
//! `datetime.isoformat()` (`+00:00`, microsecond field only when non-zero).

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Map, Value};

use crate::error::CalendarError;

pub const CONFIRM_BUFFER_MIN: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Market {
    Us,
    Kr,
    Continuous,
}

impl Market {
    pub fn as_str(self) -> &'static str {
        match self {
            Market::Us => "US",
            Market::Kr => "KR",
            Market::Continuous => "continuous",
        }
    }

    pub fn timezone(self) -> &'static str {
        match self {
            Market::Us => "America/New_York",
            Market::Kr => "Asia/Seoul",
            Market::Continuous => "UTC",
        }
    }

    pub fn calendar_code(self) -> Option<&'static str> {
        match self {
            Market::Us => Some("XNYS"),
            Market::Kr => Some("XKRX"),
            Market::Continuous => None,
        }
    }
}

/// Same suffix rules as `time_contract._market`.
pub fn market_of(code: &str) -> Market {
    if code.ends_with("-USD") {
        return Market::Continuous;
    }
    if code.ends_with(".KS") || code.ends_with(".KQ") || code == "^KS11" || code == "^KQ11" {
        return Market::Kr;
    }
    Market::Us
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl Interval {
    pub fn contains(&self, at: DateTime<Utc>) -> bool {
        self.start <= at && at < self.end
    }

    pub fn to_json(self) -> Value {
        Value::Array(vec![
            Value::String(iso_ts(self.start)),
            Value::String(iso_ts(self.end)),
        ])
    }
}

/// A three-day view (query date plus previous/next session) that preserves the
/// Python insertion order `query, previous, next`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalendarDays {
    map: BTreeMap<NaiveDate, Vec<Interval>>,
    order: Vec<NaiveDate>,
}

impl CalendarDays {
    pub fn from_ordered(entries: Vec<(NaiveDate, Vec<Interval>)>) -> Self {
        let mut map = BTreeMap::new();
        let mut order = Vec::new();
        for (date, intervals) in entries {
            if map.insert(date, intervals).is_none() {
                order.push(date);
            }
        }
        Self { map, order }
    }

    pub fn get(&self, date: NaiveDate) -> Option<&[Interval]> {
        self.map.get(&date).map(Vec::as_slice)
    }

    pub fn contains_date(&self, date: NaiveDate) -> bool {
        self.map.contains_key(&date)
    }

    /// Python `dict.values()` order: query, previous, next.
    pub fn iter_python_order(&self) -> impl Iterator<Item = (NaiveDate, &[Interval])> {
        self.order
            .iter()
            .filter_map(|date| self.map.get(date).map(|values| (*date, values.as_slice())))
    }

    /// Python `sorted(days.items())` order.
    pub fn iter_sorted(&self) -> impl Iterator<Item = (NaiveDate, &[Interval])> {
        self.map
            .iter()
            .map(|(date, values)| (*date, values.as_slice()))
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        for date in &self.order {
            let intervals = self
                .map
                .get(date)
                .map(|values| values.iter().copied().map(Interval::to_json).collect())
                .unwrap_or_default();
            object.insert(iso_date(*date), Value::Array(intervals));
        }
        Value::Object(object)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketState {
    Unknown,
    Open,
    Break,
    Closed,
}

impl MarketState {
    pub fn as_str(self) -> &'static str {
        match self {
            MarketState::Unknown => "unknown",
            MarketState::Open => "open",
            MarketState::Break => "break",
            MarketState::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSource {
    Unknown,
    ExchangeCalendar,
    Toss,
    Continuous,
}

impl SessionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionSource::Unknown => "unknown",
            SessionSource::ExchangeCalendar => "exchange-calendar",
            SessionSource::Toss => "toss",
            SessionSource::Continuous => "continuous",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionScope {
    Unknown,
    Regular,
    Integrated,
    Continuous,
}

impl SessionScope {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionScope::Unknown => "unknown",
            SessionScope::Regular => "regular",
            SessionScope::Integrated => "integrated",
            SessionScope::Continuous => "continuous",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketSession {
    pub state: MarketState,
    pub market: Market,
    pub session_date: Option<NaiveDate>,
    pub checked_at: DateTime<Utc>,
    pub next_transition_at: Option<DateTime<Utc>>,
    pub last_session_end: Option<DateTime<Utc>>,
    pub source: SessionSource,
    pub scope: SessionScope,
}

impl MarketSession {
    pub fn unknown(market: Market, now: DateTime<Utc>) -> Self {
        Self {
            state: MarketState::Unknown,
            market,
            session_date: None,
            checked_at: now,
            next_transition_at: None,
            last_session_end: None,
            source: SessionSource::Unknown,
            scope: SessionScope::Unknown,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("state".into(), Value::String(self.state.as_str().into()));
        object.insert("market".into(), Value::String(self.market.as_str().into()));
        object.insert(
            "sessionDate".into(),
            self.session_date
                .map(|date| Value::String(iso_date(date)))
                .unwrap_or(Value::Null),
        );
        object.insert("checkedAt".into(), Value::String(iso_ts(self.checked_at)));
        object.insert(
            "nextTransitionAt".into(),
            self.next_transition_at
                .map(|stamp| Value::String(iso_ts(stamp)))
                .unwrap_or(Value::Null),
        );
        object.insert(
            "lastSessionEnd".into(),
            self.last_session_end
                .map(|stamp| Value::String(iso_ts(stamp)))
                .unwrap_or(Value::Null),
        );
        object.insert("source".into(), Value::String(self.source.as_str().into()));
        object.insert("scope".into(), Value::String(self.scope.as_str().into()));
        Value::Object(object)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEvaluation {
    pub state: MarketState,
    pub session_date: Option<NaiveDate>,
    pub next_transition_at: Option<DateTime<Utc>>,
    pub last_session_end: Option<DateTime<Utc>>,
}

pub fn iso_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/// `datetime.isoformat()` for an aware UTC value.
pub fn iso_ts(stamp: DateTime<Utc>) -> String {
    let micros = stamp.timestamp_subsec_micros();
    let base = stamp.format("%Y-%m-%dT%H:%M:%S").to_string();
    if micros == 0 {
        format!("{base}+00:00")
    } else {
        format!("{base}.{micros:06}+00:00")
    }
}

/// Strict `YYYY-MM-DD` parsing, matching `date.fromisoformat` for the plain
/// calendar-date form the product uses.  No weekday or month guessing.
pub fn parse_date(value: &str) -> Result<NaiveDate, CalendarError> {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[..4].iter().any(|byte| !byte.is_ascii_digit())
        || bytes[5..7].iter().any(|byte| !byte.is_ascii_digit())
        || bytes[8..10].iter().any(|byte| !byte.is_ascii_digit())
    {
        return Err(CalendarError::InvalidDate);
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| CalendarError::InvalidDate)
}

pub fn parse_aware(value: &Value) -> Result<DateTime<Utc>, CalendarError> {
    let text = value.as_str().ok_or(CalendarError::InvalidTimestamp)?;
    let normalized = text.replace('Z', "+00:00");
    DateTime::parse_from_rfc3339(&normalized)
        .map(|parsed| parsed.with_timezone(&Utc))
        .map_err(|_| CalendarError::InvalidTimestamp)
}

/// Python `str(value)` for the scalar shapes used by this contract.
pub fn python_str(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

pub fn prefix_10(value: &Value) -> String {
    python_str(value).chars().take(10).collect()
}

/// Python truthiness for JSON values.
pub fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|value| value != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(items) => !items.is_empty(),
    }
}

pub fn json_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => a == b,
        },
        _ => left == right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_timestamp_matches_python_shape() {
        let stamp = DateTime::parse_from_rfc3339("2026-12-03T21:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(iso_ts(stamp), "2026-12-03T21:30:00+00:00");
        let stamp = DateTime::parse_from_rfc3339("2026-12-03T21:30:00.123456Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(iso_ts(stamp), "2026-12-03T21:30:00.123456+00:00");
    }

    #[test]
    fn strict_dates_reject_ambiguous_forms() {
        assert!(parse_date("2026-12-03").is_ok());
        for invalid in ["2026-12-3", "2026-13-01", "2026-02-30", "2026/12/03", ""] {
            assert!(parse_date(invalid).is_err(), "{invalid}");
        }
    }
}
