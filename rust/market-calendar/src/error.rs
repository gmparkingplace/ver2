//! Contract-level error names.
//!
//! The strings in `as_str` are the machine-readable reasons used by the Python
//! originals (`ValueError("...")`) or, where the original leaked a library
//! exception, a stable contract name documented in `README.md`.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarError {
    ExchangeCalendarUnavailable,
    CalendarUnavailable,
    UnsupportedMarket,
    UnsupportedSessionSource,
    TossCalendarUnconfigured,
    InvalidDate,
    InvalidTimestamp,
    InvalidCandleTime,
    InvalidTimezone,
    NoTradingSession,
    WeeklyLabelMustBeFriday,
    MonthlyLabelMustBeMonthEnd,
    WeeklySessionUnknown,
    MonthlySessionUnknown,
    BucketSessionUnknown,
    InvalidCalendarInterval,
    DuplicateCalendarDate,
    CalendarDateMismatch,
    CalendarDateOrder,
    DateOutOfBounds,
    InvalidQuery,
    DataCorrupt(&'static str),
}

impl CalendarError {
    pub fn as_str(self) -> &'static str {
        match self {
            CalendarError::ExchangeCalendarUnavailable => "exchange-calendar-unavailable",
            CalendarError::CalendarUnavailable => "calendar-unavailable",
            CalendarError::UnsupportedMarket => "unsupported-market",
            CalendarError::UnsupportedSessionSource => "unsupported-session-source",
            CalendarError::TossCalendarUnconfigured => "toss-calendar-unconfigured",
            CalendarError::InvalidDate => "invalid-date",
            CalendarError::InvalidTimestamp => "invalid-timestamp",
            CalendarError::InvalidCandleTime => "invalid-candle-time",
            CalendarError::InvalidTimezone => "invalid-timezone",
            CalendarError::NoTradingSession => "no-trading-session",
            CalendarError::WeeklyLabelMustBeFriday => "weekly-label-must-be-friday",
            CalendarError::MonthlyLabelMustBeMonthEnd => "monthly-label-must-be-month-end",
            CalendarError::WeeklySessionUnknown => "weekly-session-unknown",
            CalendarError::MonthlySessionUnknown => "monthly-session-unknown",
            CalendarError::BucketSessionUnknown => "bucket-session-unknown",
            CalendarError::InvalidCalendarInterval => "invalid-calendar-interval",
            CalendarError::DuplicateCalendarDate => "duplicate-calendar-date",
            CalendarError::CalendarDateMismatch => "calendar-date-mismatch",
            CalendarError::CalendarDateOrder => "calendar-date-order",
            CalendarError::DateOutOfBounds => "date-out-of-bounds",
            CalendarError::InvalidQuery => "invalid-query",
            CalendarError::DataCorrupt(_) => "calendar-data-corrupt",
        }
    }

    pub fn detail(self) -> Option<&'static str> {
        match self {
            CalendarError::DataCorrupt(reason) => Some(reason),
            _ => None,
        }
    }
}

impl fmt::Display for CalendarError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CalendarError::DataCorrupt(reason) => {
                write!(formatter, "{}: {reason}", self.as_str())
            }
            _ => formatter.write_str(self.as_str()),
        }
    }
}

impl std::error::Error for CalendarError {}
