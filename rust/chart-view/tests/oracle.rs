//! Full recorded-oracle comparison. The cases in `cases/original.json` were
//! produced by running the original JavaScript twice under UTC, Asia/Seoul,
//! and America/New_York and checking that both runs were byte-identical.

use chart_view::dispatch_value;
use serde_json::{json, Value};

fn cases() -> Value {
    serde_json::from_str(include_str!("../cases/original.json")).expect("oracle cases")
}

#[test]
fn util_cases_match_original() {
    let cases = cases();
    let mut failures = Vec::new();
    for case in cases["util"].as_array().unwrap() {
        let op = case["op"].as_str().unwrap();
        let mut request = case["request"].clone();
        request["op"] = json!(op);
        let response = dispatch_value(&request);
        let expected = &case["result"];
        if response.get("ok").and_then(Value::as_bool) != Some(true)
            || response.get("result") != Some(expected)
        {
            failures.push(format!(
                "op={op} request={request} expected={expected} got={response}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn layout_cases_match_original() {
    let cases = cases();
    let mut failures = Vec::new();
    for case in cases["layout"].as_array().unwrap() {
        let request = json!({
            "op": "arrange",
            "markers": case["markers"],
            "width": case["width"],
            "selectedTime": case["selectedTime"],
            "coordinates": case["coordinates"],
            "textWidths": case["textWidths"],
        });
        let response = dispatch_value(&request);
        let expected = &case["result"];
        if response.get("ok").and_then(Value::as_bool) != Some(true)
            || response.get("result") != Some(expected)
        {
            failures.push(format!(
                "case={} request={request} expected={expected} got={response}",
                case["name"]
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn interaction_request(case: &Value) -> Value {
    let scenario = &case["scenario"];
    let frame = match scenario.get("frame") {
        Some(frame) => frame.clone(),
        None => json!({"candles": scenario["candles"]}),
    };
    let mut initial = json!({});
    for key in ["selectedAsOf", "preset", "progUntil"] {
        if let Some(value) = scenario.get(key) {
            initial[key] = value.clone();
        }
    }
    let now = scenario.get("now").cloned();
    let mut events = Vec::new();
    for event in case["events"].as_array().unwrap() {
        let mut event = event.clone();
        let kind = event["type"].as_str().unwrap();
        if matches!(
            kind,
            "resize" | "visibleTimeRangeChange" | "applyPresetRange"
        ) && event.get("now").is_none()
        {
            if let Some(now) = &now {
                event["now"] = now.clone();
            }
        }
        events.push(event);
    }
    json!({
        "op": "interaction",
        "frame": frame,
        "initial": initial,
        "events": events,
    })
}

#[test]
fn interaction_cases_match_original() {
    let cases = cases();
    let mut failures = Vec::new();
    for case in cases["interaction"].as_array().unwrap() {
        let request = interaction_request(case);
        let response = dispatch_value(&request);
        if response.get("ok").and_then(Value::as_bool) != Some(true) {
            failures.push(format!(
                "case={} request={request} got={response}",
                case["name"]
            ));
            continue;
        }
        let got = response.get("result").unwrap();
        let expected_transitions = case["transitions"].as_array().unwrap();
        let got_transitions = got["transitions"].as_array().unwrap();
        for (index, expected) in expected_transitions.iter().enumerate() {
            let actual = &got_transitions[index];
            if actual["effects"] != expected["effects"] {
                failures.push(format!(
                    "case={} transition={} effects expected={} got={}",
                    case["name"], index, expected["effects"], actual["effects"]
                ));
            }
            for key in ["selectedAsOf", "preset", "progUntil"] {
                if actual["state"][key] != expected["state"][key] {
                    failures.push(format!(
                        "case={} transition={} state.{key} expected={} got={}",
                        case["name"], index, expected["state"][key], actual["state"][key]
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
