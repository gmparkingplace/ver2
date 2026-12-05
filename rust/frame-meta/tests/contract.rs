//! Readable contracts that complement the whole-file oracle comparison.

use chart_frame_meta::{daily_basis_meta, fresh, BASIS_META_VERSION};
use chart_json_compat::{dumps, Layout};
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

fn keys(value: &Value) -> Vec<String> {
    value.as_object().expect("object").keys().cloned().collect()
}

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("timestamp")
        .with_timezone(&Utc)
}

#[test]
fn verified_wire_keeps_version_as_integer_and_factor_as_float() {
    let result = daily_basis_meta(
        "AAPL",
        "America/New_York",
        Some(&json!([{"time": "2026-11-24"}, {"time": "2026-11-25"}])),
        Some(&json!([1.0, 1.0])),
        Some(&json!([])),
        Some(
            &json!({"state": "closed", "scope": "regular", "source": "exchange-calendar",
                     "sessionDate": "2026-11-25"}),
        ),
        Some("yfinance"),
    );
    assert_eq!(result["version"], Value::from(BASIS_META_VERSION));
    assert_eq!(
        keys(&result),
        [
            "version",
            "basisTime",
            "previousSessionDate",
            "currency",
            "session",
            "adjustment",
            "priceScaleVerified",
            "reason",
        ]
    );
    assert_eq!(
        keys(&result["session"]),
        ["calendar", "tz", "state", "sessionDate"]
    );
    assert_eq!(
        keys(&result["adjustment"]),
        ["method", "basisFactor", "actionsSince"]
    );
    let wire = dumps(&result, Layout::Body).expect("finite");
    assert!(wire.contains("\"version\": 1,"), "{wire}");
    assert!(wire.contains("\"basisFactor\": 1.0,"), "{wire}");
    assert!(wire.contains("\"reason\": null"), "{wire}");
}

#[test]
fn fresh_merges_in_python_dict_order_without_mutating_inputs() {
    let out_value = json!({
        "z": 1,
        "marketAsOf": "OLD",
        "delayStatus": "OLD",
        "barAsOf": "OLD",
        "source": "toss",
        "fetchedAt": "2026-11-25T22:00:00+00:00",
        "candles": [{"time": "2026-11-25"}],
        "sourceDate": "2026-11-25",
    });
    let out = out_value.as_object().expect("object").clone();
    let cache_value = json!({"cacheHit": true, "cacheAge": 1.5});
    let cache = cache_value.as_object().expect("object").clone();

    let result = fresh(
        &out,
        "AAPL",
        "America/New_York",
        &json!("2026-11-25"),
        "D",
        &cache,
        at("2026-11-25T23:00:00+00:00"),
    );

    assert_eq!(
        keys(&result),
        [
            "z",
            "marketAsOf",
            "delayStatus",
            "barAsOf",
            "source",
            "fetchedAt",
            "candles",
            "sourceDate",
            "cacheHit",
            "cacheAge",
            "marketSession",
            "snapshotEligible",
            "lastConfirmedTime",
            "confirmed",
            "nextConfirmationAt",
            "confirmedPolicy",
        ]
    );
    assert_eq!(result["marketAsOf"], json!("2026-11-25"));
    assert_eq!(result["source"], json!("yfinance"), "source is overwritten");
    assert_eq!(result["delayStatus"], json!("unknown"));
    assert_eq!(result["barAsOf"], Value::Null);
    assert_eq!(
        result["marketSession"]["source"],
        json!("exchange-calendar"),
        "toss is overwritten before the judgment"
    );
    assert_eq!(result["confirmed"], json!(true));
    assert_eq!(result["lastConfirmedTime"], json!("2026-11-25"));
    assert_eq!(
        result["nextConfirmationAt"],
        json!("2026-11-25T21:30:00+00:00")
    );

    assert_eq!(out["marketAsOf"], json!("OLD"), "input frame unchanged");
    assert_eq!(out["source"], json!("toss"), "input frame unchanged");
    assert_eq!(cache["cacheHit"], json!(true), "cache unchanged");
}

#[test]
fn cache_is_merged_last_and_can_override_the_forced_source() {
    let out = json!({
        "symbol": "AAPL",
        "fetchedAt": "2026-11-25T22:00:00+00:00",
        "candles": [{"time": "2026-11-25"}],
    });
    let cache = json!({"source": "toss", "marketAsOf": "CACHE"});
    let result = fresh(
        out.as_object().expect("object"),
        "AAPL",
        "America/New_York",
        &json!("2026-11-25"),
        "D",
        cache.as_object().expect("object"),
        at("2026-11-25T23:00:00+00:00"),
    );
    assert_eq!(result["source"], json!("toss"));
    assert_eq!(result["marketAsOf"], json!("CACHE"));
    assert_eq!(result["marketSession"]["state"], json!("unknown"));
    assert_eq!(result["confirmed"], json!(false));
}

#[test]
fn open_session_marks_matching_daily_frame_eligible() {
    let out = json!({
        "symbol": "AAPL",
        "source": "yfinance",
        "fetchedAt": "2026-11-25T14:31:00+00:00",
        "candles": [{"time": "2026-11-24"}, {"time": "2026-11-25"}],
        "sourceDate": "2026-11-25",
    });
    let result = fresh(
        out.as_object().expect("object"),
        "AAPL",
        "America/New_York",
        &json!("2026-11-25"),
        "D",
        &Map::new(),
        at("2026-11-25T15:00:00+00:00"),
    );
    assert_eq!(result["snapshotEligible"], json!(true));
    assert_eq!(result["marketSession"]["state"], json!("open"));
    assert_eq!(
        result["nextConfirmationAt"],
        json!("2026-11-25T21:30:00+00:00")
    );
    assert_eq!(result["confirmed"], json!(false));
}

#[test]
fn malformed_candle_row_returns_defaults_instead_of_raising() {
    // The Python original raises TypeError while reading candles[-1]["time"];
    // the already-ported judgment_metadata keeps its conservative defaults.
    let out = json!({
        "symbol": "AAPL",
        "source": "yfinance",
        "fetchedAt": "2026-11-25T22:00:00+00:00",
        "candles": [1],
    });
    let result = fresh(
        out.as_object().expect("object"),
        "AAPL",
        "America/New_York",
        &json!(null),
        "D",
        &Map::new(),
        at("2026-11-25T23:00:00+00:00"),
    );
    assert_eq!(result["snapshotEligible"], json!(false));
    assert_eq!(result["lastConfirmedTime"], Value::Null);
    assert_eq!(result["confirmed"], json!(false));
    assert_eq!(result["nextConfirmationAt"], Value::Null);
    assert_eq!(result["marketSession"]["state"], json!("closed"));
}
