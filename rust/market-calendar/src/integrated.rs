//! Synthetic-only validator for the Toss integrated-calendar payload shape.
//!
//! Production Toss access needs credentials and the network, so this crate
//! never reads configuration and never sends a request.  This module exists to
//! prove that the interval/date rules from `time_contract.calendar_days`'s
//! Toss branch are understood and testable offline from a JSON fixture.
//! It is not wired into `market_session`; an explicit `"toss"` source there is
//! reported as `toss-calendar-unconfigured`, exactly like the original when
//! Toss is not configured.

use chrono::NaiveDate;
use serde_json::Value;

use crate::error::CalendarError;
use crate::model::{iso_date, parse_aware, parse_date, CalendarDays, Interval, Market};

const ROLES: [&str; 3] = ["today", "previousBusinessDay", "nextBusinessDay"];
const SESSION_NAMES: [&str; 3] = ["preMarket", "regularMarket", "afterMarket"];

pub fn integrated_calendar_days(
    market: Market,
    query_date: NaiveDate,
    reply: &Value,
) -> Result<CalendarDays, CalendarError> {
    if market == Market::Continuous {
        return Err(CalendarError::UnsupportedMarket);
    }
    let object = reply
        .as_object()
        .ok_or(CalendarError::InvalidCalendarInterval)?;
    let mut entries = Vec::with_capacity(3);
    let mut seen = Vec::new();
    for role in ROLES {
        let day = object
            .get(role)
            .and_then(Value::as_object)
            .ok_or(CalendarError::InvalidCalendarInterval)?;
        let raw_date = day
            .get("date")
            .and_then(Value::as_str)
            .ok_or(CalendarError::CalendarDateMismatch)?;
        let date = parse_date(raw_date)?;
        if seen.contains(&date) {
            return Err(CalendarError::DuplicateCalendarDate);
        }
        seen.push(date);

        let sessions = if market == Market::Kr {
            match day.get("integrated") {
                None => Some(day),
                Some(value) if value.is_null() => None,
                Some(value) => Some(
                    value
                        .as_object()
                        .ok_or(CalendarError::InvalidCalendarInterval)?,
                ),
            }
        } else {
            Some(day)
        };
        let mut intervals = Vec::new();
        if let Some(sessions) = sessions {
            let names: &[&str] = if market == Market::Kr {
                &SESSION_NAMES
            } else {
                &["dayMarket", "preMarket", "regularMarket", "afterMarket"]
            };
            for name in names {
                let item = sessions
                    .get(*name)
                    .ok_or(CalendarError::InvalidCalendarInterval)?;
                if item.is_null() {
                    continue;
                }
                let item = item
                    .as_object()
                    .ok_or(CalendarError::InvalidCalendarInterval)?;
                let start = item
                    .get("startTime")
                    .ok_or(CalendarError::InvalidCalendarInterval)
                    .and_then(parse_aware)?;
                let end = item
                    .get("endTime")
                    .ok_or(CalendarError::InvalidCalendarInterval)
                    .and_then(parse_aware)?;
                if start >= end {
                    return Err(CalendarError::InvalidCalendarInterval);
                }
                intervals.push(Interval { start, end });
            }
        }
        intervals.sort_by(|left, right| {
            left.start
                .cmp(&right.start)
                .then_with(|| left.end.cmp(&right.end))
        });
        entries.push((date, intervals));
    }

    let today_raw = object["today"]["date"]
        .as_str()
        .ok_or(CalendarError::CalendarDateMismatch)?;
    if today_raw != iso_date(query_date) {
        return Err(CalendarError::CalendarDateMismatch);
    }
    let previous = seen[1];
    let next = seen[2];
    if !(previous < query_date && query_date < next) {
        return Err(CalendarError::CalendarDateOrder);
    }
    Ok(CalendarDays::from_ordered(entries))
}
