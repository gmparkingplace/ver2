//! Synthetic-only proofs.
//!
//! The official XNYS/XKRX schedules for the supported range contain no break
//! rows.  Split-session support and the Toss integrated-calendar shape are
//! therefore exercised with hand-written fixtures, clearly not exchange data.
//! The production path never fetches Toss and never reads its credentials.

use chart_market_calendar::{
    evaluate_sessions, integrated_calendar_days, CalendarDays, CalendarError, Interval, Market,
    MarketState,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::json;

fn date(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn stamp(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

fn split_day() -> CalendarDays {
    let day = date("2026-12-03");
    CalendarDays::from_ordered(vec![(
        day,
        vec![
            Interval {
                start: stamp("2026-12-03T00:00:00Z"),
                end: stamp("2026-12-03T04:00:00Z"),
            },
            Interval {
                start: stamp("2026-12-03T05:00:00Z"),
                end: stamp("2026-12-03T09:00:00Z"),
            },
        ],
    )])
}

#[test]
fn synthetic_split_session_reports_break_not_closed() {
    let days = split_day();
    let during_gap = evaluate_sessions(&days, stamp("2026-12-03T04:30:00Z"), date("2026-12-03"));
    assert_eq!(during_gap.state, MarketState::Break);
    assert_eq!(during_gap.session_date, Some(date("2026-12-03")));
    assert_eq!(
        during_gap.next_transition_at,
        Some(stamp("2026-12-03T05:00:00Z"))
    );
    assert_eq!(during_gap.last_session_end, None);

    let first_half = evaluate_sessions(&days, stamp("2026-12-03T03:59:59Z"), date("2026-12-03"));
    assert_eq!(first_half.state, MarketState::Open);
    assert_eq!(
        first_half.next_transition_at,
        Some(stamp("2026-12-03T04:00:00Z"))
    );

    let after_close = evaluate_sessions(&days, stamp("2026-12-03T09:00:00Z"), date("2026-12-03"));
    assert_eq!(after_close.state, MarketState::Closed);
    assert_eq!(
        after_close.last_session_end,
        Some(stamp("2026-12-03T09:00:00Z"))
    );
}

fn kr_toss_reply() -> serde_json::Value {
    let role = |day: &str, pre_start: &str, after_start: &str, next_pre_end: &str| {
        json!({
            "date": day,
            "integrated": {
                "preMarket": {
                    "startTime": pre_start,
                    "endTime": next_pre_end
                },
                "regularMarket": {
                    "startTime": format!("{day}T00:00:00+00:00"),
                    "endTime": format!("{day}T06:30:00+00:00")
                },
                "afterMarket": {
                    "startTime": after_start,
                    "endTime": format!("{day}T08:00:00+00:00")
                }
            }
        })
    };
    json!({
        "today": role("2026-12-03", "2026-12-02T23:00:00+00:00", "2026-12-03T07:00:00+00:00", "2026-12-03T00:00:00+00:00"),
        "previousBusinessDay": role("2026-12-02", "2026-12-01T23:00:00+00:00", "2026-12-02T07:00:00+00:00", "2026-12-02T00:00:00+00:00"),
        "nextBusinessDay": role("2026-12-04", "2026-12-03T23:00:00+00:00", "2026-12-04T07:00:00+00:00", "2026-12-04T00:00:00+00:00")
    })
}

#[test]
fn synthetic_toss_integrated_calendar_keeps_three_intervals_and_breaks() {
    let days = integrated_calendar_days(Market::Kr, date("2026-12-03"), &kr_toss_reply()).unwrap();
    assert_eq!(days.len(), 3);
    let intervals = days.get(date("2026-12-03")).unwrap();
    assert_eq!(intervals.len(), 3);
    assert_eq!(intervals[0].start, stamp("2026-12-02T23:00:00Z"));
    assert_eq!(intervals[0].end, stamp("2026-12-03T00:00:00Z"));
    assert_eq!(intervals[1].start, stamp("2026-12-03T00:00:00Z"));
    assert_eq!(intervals[1].end, stamp("2026-12-03T06:30:00Z"));
    assert_eq!(intervals[2].start, stamp("2026-12-03T07:00:00Z"));
    assert_eq!(intervals[2].end, stamp("2026-12-03T08:00:00Z"));

    let gap = evaluate_sessions(&days, stamp("2026-12-03T06:45:00Z"), date("2026-12-03"));
    assert_eq!(gap.state, MarketState::Break);
    let after = evaluate_sessions(&days, stamp("2026-12-03T07:30:00Z"), date("2026-12-03"));
    assert_eq!(after.state, MarketState::Open);
}

#[test]
fn synthetic_toss_us_day_market_is_included() {
    let reply = json!({
        "today": {
            "date": "2026-12-03",
            "dayMarket": {"startTime": "2026-12-03T10:00:00+00:00", "endTime": "2026-12-03T14:30:00+00:00"},
            "preMarket": {"startTime": "2026-12-03T08:00:00+00:00", "endTime": "2026-12-03T10:00:00+00:00"},
            "regularMarket": {"startTime": "2026-12-03T14:30:00+00:00", "endTime": "2026-12-03T21:00:00+00:00"},
            "afterMarket": {"startTime": "2026-12-03T21:00:00+00:00", "endTime": "2026-12-04T00:00:00+00:00"}
        },
        "previousBusinessDay": {
            "date": "2026-12-02",
            "dayMarket": {"startTime": "2026-12-02T10:00:00+00:00", "endTime": "2026-12-02T14:30:00+00:00"},
            "preMarket": null,
            "regularMarket": {"startTime": "2026-12-02T14:30:00+00:00", "endTime": "2026-12-02T21:00:00+00:00"},
            "afterMarket": null
        },
        "nextBusinessDay": {
            "date": "2026-12-04",
            "dayMarket": {"startTime": "2026-12-04T10:00:00+00:00", "endTime": "2026-12-04T14:30:00+00:00"},
            "preMarket": null,
            "regularMarket": {"startTime": "2026-12-04T14:30:00+00:00", "endTime": "2026-12-04T21:00:00+00:00"},
            "afterMarket": null
        }
    });
    let days = integrated_calendar_days(Market::Us, date("2026-12-03"), &reply).unwrap();
    let intervals = days.get(date("2026-12-03")).unwrap();
    assert_eq!(intervals.len(), 4);
    assert_eq!(intervals[0].start, stamp("2026-12-03T08:00:00Z"));
    assert_eq!(intervals[3].end, stamp("2026-12-04T00:00:00Z"));
}

#[test]
fn synthetic_toss_validates_dates_and_intervals() {
    let reply = kr_toss_reply();
    let duplicate = json!({
        "today": reply["today"],
        "previousBusinessDay": reply["today"],
        "nextBusinessDay": reply["nextBusinessDay"]
    });
    assert_eq!(
        integrated_calendar_days(Market::Kr, date("2026-12-03"), &duplicate),
        Err(CalendarError::DuplicateCalendarDate)
    );

    let mut mismatch = reply.clone();
    mismatch["today"]["date"] = json!("2026-12-02");
    mismatch["previousBusinessDay"]["date"] = json!("2026-12-01");
    assert_eq!(
        integrated_calendar_days(Market::Kr, date("2026-12-03"), &mismatch),
        Err(CalendarError::CalendarDateMismatch)
    );

    let mut invalid = reply.clone();
    invalid["today"]["integrated"]["regularMarket"]["endTime"] = json!("2026-12-03T00:00:00+00:00");
    assert_eq!(
        integrated_calendar_days(Market::Kr, date("2026-12-03"), &invalid),
        Err(CalendarError::InvalidCalendarInterval)
    );
}
