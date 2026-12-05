//! Ports of the two freshness call sites:
//!
//! * `screener_data.expected_date` — latest regular session whose close+30m
//!   has passed.
//! * `sector_screener._sessions` — the last 64 XNYS regular sessions ending on
//!   the requested date.
//!
//! Both hold (return an error) when the original would hold; neither guesses a
//! weekday or invents a holiday.

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};

use crate::contract::{calendar_days, local_date};
use crate::data;
use crate::error::CalendarError;
use crate::model::{market_of, Market, CONFIRM_BUFFER_MIN};

pub fn expected_date(code: &str, now: DateTime<Utc>) -> Result<NaiveDate, CalendarError> {
    let market = market_of(code);
    if market == Market::Continuous {
        let shifted = now
            .checked_sub_signed(TimeDelta::minutes(CONFIRM_BUFFER_MIN))
            .ok_or(CalendarError::InvalidTimestamp)?;
        return shifted
            .date_naive()
            .checked_sub_signed(TimeDelta::days(1))
            .ok_or(CalendarError::InvalidDate);
    }

    let today = local_date(market.timezone(), now)?;
    let days = calendar_days(market, today)?;
    let mut completed = Vec::new();
    for (date, intervals) in days.iter_sorted() {
        if let Some(end) = intervals.iter().map(|interval| interval.end).max() {
            if end
                .checked_add_signed(TimeDelta::minutes(CONFIRM_BUFFER_MIN))
                .is_some_and(|threshold| threshold <= now)
            {
                completed.push(date);
            }
        }
    }
    completed
        .into_iter()
        .max()
        .ok_or(CalendarError::ExchangeCalendarUnavailable)
}

pub fn sector_sessions(as_of: NaiveDate) -> Result<Vec<NaiveDate>, CalendarError> {
    let set = data::set()?;
    let calendar = set
        .calendar("XNYS")
        .ok_or(CalendarError::DataCorrupt("missing-xnys"))?;
    let start = as_of
        .checked_sub_signed(TimeDelta::days(180))
        .ok_or(CalendarError::DateOutOfBounds)?;
    if start < calendar.first_date || as_of > calendar.last_date {
        return Err(CalendarError::DateOutOfBounds);
    }

    let mut days: Vec<NaiveDate> = calendar
        .sessions
        .iter()
        .filter(|row| row.date >= start && row.date <= as_of)
        .map(|row| row.date)
        .collect();
    if days.len() > 64 {
        days.drain(..days.len() - 64);
    }
    if days.len() != 64 || days.last() != Some(&as_of) {
        return Err(CalendarError::CalendarUnavailable);
    }
    Ok(days)
}
