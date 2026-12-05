//! Whole-object and byte comparison against the isolated original recording.
//!
//! `oracle/expected.jsonl` was produced twice by `oracle/record.py` with a
//! fixed clock, stubbed Toss configuration and synthetic market data.  The
//! test reads only that frozen file; it never runs Python.

use chart_frame_meta::{daily_basis_meta, fresh};
use chart_json_compat::{dumps, Layout};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};

const EXPECTED: &str = include_str!("../oracle/expected.jsonl");

fn records() -> Vec<Value> {
    EXPECTED
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("valid oracle record"))
        .collect()
}

fn input_object(record: &Value) -> &Map<String, Value> {
    record["input"].as_object().expect("object input")
}

fn text<'a>(input: &'a Map<String, Value>, key: &str) -> &'a str {
    input[key].as_str().expect("string field")
}

/// Numeric equality for the object check (`1` vs `1.0` is the same value to
/// Python).  The byte check below is the strict contract: it keeps the integer
/// `version` and the floating `basisFactor` literals exactly as recorded.
fn json_eq(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => a.to_string() == b.to_string(),
        },
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| json_eq(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| json_eq(value, other)))
        }
        _ => left == right,
    }
}

#[test]
fn every_recorded_case_matches_as_object_and_bytes() {
    let records = records();
    assert!(
        !records.is_empty(),
        "the oracle recording must not be empty"
    );
    let mut basis = 0;
    let mut fresh_cases = 0;
    for record in &records {
        let id = record["id"].as_str().expect("id");
        let input = input_object(record);
        let expected = &record["result"];
        let wire = record["wire"].as_str().expect("wire");
        let actual = match record["kind"].as_str().expect("kind") {
            "basis" => {
                basis += 1;
                daily_basis_meta(
                    text(input, "code"),
                    text(input, "tz"),
                    input.get("candles"),
                    input.get("factors"),
                    input.get("actions"),
                    input.get("session"),
                    input.get("source").and_then(Value::as_str),
                )
            }
            "fresh" => {
                fresh_cases += 1;
                let out = input["out"].as_object().expect("out object");
                let cache = input["cache"].as_object().expect("cache object");
                let now = DateTime::parse_from_rfc3339(text(input, "now"))
                    .expect("now timestamp")
                    .with_timezone(&Utc);
                fresh(
                    out,
                    text(input, "code"),
                    text(input, "tz"),
                    &input["last_t"],
                    text(input, "tf"),
                    cache,
                    now,
                )
            }
            other => panic!("unknown record kind {other}"),
        };
        assert!(
            json_eq(&actual, expected),
            "{id}: whole object\n{actual}\n{expected}"
        );
        let bytes = dumps(&actual, Layout::Body).expect("finite body");
        assert_eq!(&bytes, wire, "{id}: bytes");
    }
    assert_eq!((basis, fresh_cases), (62, 38), "recorded case counts");
}

#[test]
fn ids_are_unique() {
    let records = records();
    let mut ids: Vec<&str> = records
        .iter()
        .map(|record| record["id"].as_str().expect("id"))
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count, "duplicate oracle id");
}
