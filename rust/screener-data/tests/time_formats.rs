use chart_json_compat::{dumps, Layout};
use chart_screener_data::{aware, row};
use serde_json::{json, Value};
#[test]
fn additional_python_datetime_formats_frozen_twice() {
    assert_eq!(
        include_bytes!("../oracle/datetime-expected.jsonl"),
        include_bytes!("../oracle/datetime-second.jsonl")
    );
    let payload = include_str!("../oracle/expected.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|v| v["op"] == "prepare")
        .unwrap()["args"]["payload"]
        .clone();
    let now = aware(&json!("2026-11-30T15:00:00Z")).unwrap();
    for line in include_str!("../oracle/datetime-expected.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let mut p = payload.clone();
        p["fetchedAt"] = expected["fetchedAt"].clone();
        let parsed = aware(&expected["fetchedAt"])
            .ok()
            .map(chart_market_calendar::iso_ts);
        assert_eq!(
            json!(parsed),
            expected["aware"],
            "입력 {}",
            expected["fetchedAt"]
        );
        let result = row("CLMB", Some(&p), now).unwrap();
        assert_eq!(
            dumps(&result, Layout::Body).unwrap(),
            dumps(&expected["row"], Layout::Body).unwrap(),
            "입력 {}",
            expected["fetchedAt"]
        );
    }
}
