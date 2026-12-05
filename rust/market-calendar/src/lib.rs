//! Offline regular-session calendar contract for the chart assistant.
//!
//! Data provenance: `data/manifest.json` (exchange_calendars 4.13.2,
//! Apache-2.0, generated with a pinned 2006-12-04..2027-12-03 range).  The
//! binary is embedded with `include_bytes!`; no Python, files, credentials or
//! network are used at runtime.
//!
//! The calendar functions intentionally reproduce the original's conservative
//! boundary behaviour: `calendar_days` needs both a previous and a next
//! session, so the very first and very last supported session are held
//! (`exchange-calendar-unavailable`) rather than guessed.

#![forbid(unsafe_code)]

mod contract;
mod data;
mod error;
mod integrated;
mod model;
mod query;
mod screener;

pub use contract::{
    bar_confirmed, calendar_days, confirmation_at, evaluate_sessions, judgment_metadata,
    market_session, CandleTime,
};
pub use data::{embedded_bytes, embedded_sha256, sha256_hex};
pub use error::CalendarError;
pub use integrated::integrated_calendar_days;
pub use model::{
    iso_date, iso_ts, market_of, CalendarDays, Interval, Market, MarketSession, MarketState,
    SessionEvaluation, SessionScope, SessionSource, CONFIRM_BUFFER_MIN,
};
pub use query::{execute_queries, execute_query};
pub use screener::{expected_date, sector_sessions};

/// Canonical textual table.  This is the exact byte sequence hashed by the
/// independent Python table run and recorded in `data/manifest.json`.
pub fn canonical_table() -> Result<String, CalendarError> {
    data::canonical_table()
}

pub fn table_sha256() -> Result<String, CalendarError> {
    data::table_sha256()
}

pub fn calendar_table_sha256(code: &str) -> Result<String, CalendarError> {
    data::calendar_table_sha256(code)
}

/// Declared support range for a calendar code, read from the embedded data.
pub fn supported_range(
    code: &str,
) -> Result<(chrono::NaiveDate, chrono::NaiveDate), CalendarError> {
    let set = data::set()?;
    let calendar = set
        .calendar(code)
        .ok_or(CalendarError::DataCorrupt("missing-calendar"))?;
    Ok((calendar.first_date, calendar.last_date))
}

pub fn calendar_timezone(code: &str) -> Result<&'static str, CalendarError> {
    let set = data::set()?;
    let calendar = set
        .calendar(code)
        .ok_or(CalendarError::DataCorrupt("missing-calendar"))?;
    Ok(calendar.timezone.as_str())
}

pub fn session_count(code: &str) -> Result<usize, CalendarError> {
    let set = data::set()?;
    let calendar = set
        .calendar(code)
        .ok_or(CalendarError::DataCorrupt("missing-calendar"))?;
    Ok(calendar.sessions.len())
}
