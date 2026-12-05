//! Contract behaviour that matters to the product: boundaries, holidays,
//! early closes, timezone changes, exact close+30m, continuous markets and the
//! sector 64-session window.

use chart_market_calendar::{
    calendar_days, confirmation_at, expected_date, market_of, market_session, sector_sessions,
    CalendarError, CandleTime, Market, MarketState, SessionScope, SessionSource,
};
use chrono::{DateTime, NaiveDate, Utc};

fn date(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn stamp(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

fn at(text: &str) -> CandleTime {
    CandleTime::Text(text.into())
}

#[test]
fn calendar_days_returns_query_previous_and_next() {
    let days = calendar_days(Market::Us, date("2026-12-03")).unwrap();
    assert_eq!(days.len(), 3);
    let query = days.get(date("2026-12-03")).unwrap();
    assert_eq!(query.len(), 1);
    assert_eq!(query[0].start, stamp("2026-12-03T14:30:00Z"));
    assert_eq!(query[0].end, stamp("2026-12-03T21:00:00Z"));
    assert!(days.get(date("2026-12-02")).is_some());
    assert!(days.get(date("2026-12-04")).is_some());
}

#[test]
fn holidays_are_explicit_empty_entries_not_weekday_guesses() {
    let days = calendar_days(Market::Us, date("2026-11-26")).unwrap();
    assert!(days.get(date("2026-11-26")).unwrap().is_empty());
    assert_eq!(
        days.get(date("2026-11-25")).unwrap()[0].end,
        stamp("2026-11-25T21:00:00Z")
    );
    assert_eq!(
        days.get(date("2026-11-27")).unwrap()[0].end,
        stamp("2026-11-27T18:00:00Z")
    );

    let days = calendar_days(Market::Kr, date("2027-03-01")).unwrap();
    assert!(days.get(date("2027-03-01")).unwrap().is_empty());
}

#[test]
fn early_closes_and_dst_use_the_official_utc_times() {
    let days = calendar_days(Market::Us, date("2026-11-27")).unwrap();
    assert_eq!(
        days.get(date("2026-11-27")).unwrap()[0].end,
        stamp("2026-11-27T18:00:00Z")
    );
    let days = calendar_days(Market::Us, date("2026-12-24")).unwrap();
    assert_eq!(
        days.get(date("2026-12-24")).unwrap()[0].end,
        stamp("2026-12-24T18:00:00Z")
    );

    // 2027-03-15 is the first New York session after the DST change.
    let days = calendar_days(Market::Us, date("2027-03-15")).unwrap();
    assert_eq!(
        days.get(date("2027-03-15")).unwrap()[0].start,
        stamp("2027-03-15T13:30:00Z")
    );
    // 2026-11-02 is the first session after the autumn change.
    let days = calendar_days(Market::Us, date("2026-11-02")).unwrap();
    assert_eq!(
        days.get(date("2026-11-02")).unwrap()[0].start,
        stamp("2026-11-02T14:30:00Z")
    );
}

#[test]
fn korean_special_opens_and_closes_are_preserved() {
    let days = calendar_days(Market::Kr, date("2020-12-03")).unwrap();
    let intervals = days.get(date("2020-12-03")).unwrap();
    assert_eq!(intervals[0].start, stamp("2020-12-03T01:00:00Z"));
    assert_eq!(intervals[0].end, stamp("2020-12-03T07:30:00Z"));

    let days = calendar_days(Market::Kr, date("2007-11-15")).unwrap();
    let intervals = days.get(date("2007-11-15")).unwrap();
    assert_eq!(intervals[0].start, stamp("2007-11-15T01:00:00Z"));
    assert_eq!(intervals[0].end, stamp("2007-11-15T07:00:00Z"));

    let days = calendar_days(Market::Kr, date("2026-12-03")).unwrap();
    let intervals = days.get(date("2026-12-03")).unwrap();
    assert_eq!(intervals[0].start, stamp("2026-12-03T00:00:00Z"));
    assert_eq!(intervals[0].end, stamp("2026-12-03T06:30:00Z"));
}

#[test]
fn first_and_last_supported_sessions_are_held_like_the_original() {
    for day in ["2006-12-04", "2027-12-03"] {
        assert_eq!(
            calendar_days(Market::Us, date(day)),
            Err(CalendarError::ExchangeCalendarUnavailable)
        );
    }
    for day in ["2006-12-03", "2027-12-04", "2030-01-02"] {
        assert_eq!(
            calendar_days(Market::Us, date(day)),
            Err(CalendarError::ExchangeCalendarUnavailable)
        );
    }
    // The neighbours remain available.
    assert!(calendar_days(Market::Us, date("2006-12-05")).is_ok());
    assert!(calendar_days(Market::Us, date("2027-12-02")).is_ok());
}

#[test]
fn market_session_states_and_sources() {
    let open = market_session("AAPL", stamp("2026-12-03T14:30:00Z"), Some("yfinance"));
    assert_eq!(open.state, MarketState::Open);
    assert_eq!(open.session_date, Some(date("2026-12-03")));
    assert_eq!(open.source, SessionSource::ExchangeCalendar);
    assert_eq!(open.scope, SessionScope::Regular);

    let break_before_open = market_session("AAPL", stamp("2026-12-03T14:29:59Z"), None);
    assert_eq!(break_before_open.state, MarketState::Closed);
    assert_eq!(
        break_before_open.next_transition_at,
        Some(stamp("2026-12-03T14:30:00Z"))
    );

    let closed = market_session("AAPL", stamp("2026-12-03T21:00:00Z"), None);
    assert_eq!(closed.state, MarketState::Closed);
    assert_eq!(closed.session_date, Some(date("2026-12-03")));

    let holiday = market_session("AAPL", stamp("2026-11-26T15:00:00Z"), None);
    assert_eq!(holiday.state, MarketState::Closed);
    assert_eq!(holiday.session_date, Some(date("2026-11-25")));

    let boundary = market_session("AAPL", stamp("2027-12-03T14:30:00Z"), None);
    assert_eq!(boundary.state, MarketState::Unknown);

    let kr = market_session("005930.KS", stamp("2026-12-03T00:30:00Z"), None);
    assert_eq!(kr.state, MarketState::Open);

    let toss = market_session("AAPL", stamp("2026-12-03T14:30:00Z"), Some("toss"));
    assert_eq!(toss.state, MarketState::Unknown);
    assert_eq!(toss.source, SessionSource::Toss);
    assert_eq!(toss.scope, SessionScope::Integrated);

    let bogus = market_session("AAPL", stamp("2026-12-03T14:30:00Z"), Some("bogus"));
    assert_eq!(bogus.state, MarketState::Unknown);
    assert_eq!(bogus.source, SessionSource::Unknown);
}

#[test]
fn continuous_market_is_always_open_and_uses_utc_dates() {
    assert_eq!(market_of("BTC-USD"), Market::Continuous);
    let session = market_session("BTC-USD", stamp("2026-12-03T23:59:59Z"), Some("toss"));
    assert_eq!(session.state, MarketState::Open);
    assert_eq!(session.session_date, Some(date("2026-12-03")));
    assert_eq!(session.source, SessionSource::Continuous);
    assert_eq!(session.scope, SessionScope::Continuous);
    assert_eq!(session.next_transition_at, None);
    assert_eq!(session.last_session_end, None);
}

#[test]
fn expected_date_is_close_plus_30_minutes_exactly() {
    assert_eq!(
        expected_date("AAPL", stamp("2026-12-03T21:29:59Z")).unwrap(),
        date("2026-12-02")
    );
    assert_eq!(
        expected_date("AAPL", stamp("2026-12-03T21:30:00Z")).unwrap(),
        date("2026-12-03")
    );
    assert_eq!(
        expected_date("AAPL", stamp("2026-11-27T18:29:59Z")).unwrap(),
        date("2026-11-25")
    );
    assert_eq!(
        expected_date("AAPL", stamp("2026-11-27T18:30:00Z")).unwrap(),
        date("2026-11-27")
    );
    assert_eq!(
        expected_date("005930.KS", stamp("2020-12-03T07:59:59Z")).unwrap(),
        date("2020-12-02")
    );
    assert_eq!(
        expected_date("005930.KS", stamp("2020-12-03T08:00:00Z")).unwrap(),
        date("2020-12-03")
    );
    assert_eq!(
        expected_date("BTC-USD", stamp("2026-12-03T00:29:59Z")).unwrap(),
        date("2026-12-01")
    );
    assert_eq!(
        expected_date("BTC-USD", stamp("2026-12-03T00:30:00Z")).unwrap(),
        date("2026-12-02")
    );
    assert_eq!(
        expected_date("AAPL", stamp("2006-12-04T21:30:00Z")),
        Err(CalendarError::ExchangeCalendarUnavailable)
    );
}

#[test]
fn confirmation_uses_session_close_not_a_fixed_clock() {
    assert_eq!(
        confirmation_at(
            "AAPL",
            "America/New_York",
            &at("2026-11-27"),
            "D",
            Some("yfinance")
        )
        .unwrap(),
        stamp("2026-11-27T18:30:00Z")
    );
    assert_eq!(
        confirmation_at("005930.KS", "Asia/Seoul", &at("2020-12-03"), "D", None).unwrap(),
        stamp("2020-12-03T08:00:00Z")
    );
    assert_eq!(
        confirmation_at("AAPL", "America/New_York", &at("2026-11-26"), "D", None),
        Err(CalendarError::NoTradingSession)
    );
    assert_eq!(
        confirmation_at("AAPL", "America/New_York", &at("2026-11-26"), "W", None),
        Err(CalendarError::WeeklyLabelMustBeFriday)
    );
    assert_eq!(
        confirmation_at("BTC-USD", "UTC", &at("2026-12-03"), "D", Some("toss")).unwrap(),
        stamp("2026-12-04T00:30:00Z")
    );
}

#[test]
fn sector_window_is_exactly_64_xnys_sessions() {
    let days = sector_sessions(date("2026-12-03")).unwrap();
    assert_eq!(days.len(), 64);
    assert_eq!(days[0], date("2026-09-03"));
    assert_eq!(days[63], date("2026-12-03"));

    let days = sector_sessions(date("2027-12-03")).unwrap();
    assert_eq!(days.len(), 64);
    assert_eq!(days[63], date("2027-12-03"));

    assert_eq!(
        sector_sessions(date("2026-12-05")),
        Err(CalendarError::CalendarUnavailable)
    );
    assert_eq!(
        sector_sessions(date("2026-11-26")),
        Err(CalendarError::CalendarUnavailable)
    );
    assert_eq!(
        sector_sessions(date("2007-06-01")),
        Err(CalendarError::DateOutOfBounds)
    );
    assert_eq!(
        sector_sessions(date("2027-12-04")),
        Err(CalendarError::DateOutOfBounds)
    );
}
