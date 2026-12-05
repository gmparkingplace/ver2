//! 원본 두 번 기록의 반환 전체를 Python JSON 원문으로 대조한다.
use chart_json_compat::{dumps, Layout};
use chart_structure_evidence::{
    analyze_with_context, config_id, describe, parameters, rule_version, JsonParams,
};
use serde_json::{json, Value};

fn execute(c: &Value) -> Result<Value, String> {
    let profile = c["profile"].as_str().unwrap_or("baseline");
    match c["op"].as_str().unwrap_or("") {
        "describe" => Ok(json!(describe(c["code"].as_str().unwrap_or("")))),
        "parameters" => parameters(profile),
        "config_id" => config_id(profile).map(Value::String),
        "rule_version" => {
            rule_version(c["timeframe"].as_str().unwrap_or("D"), profile).map(|v| json!(v))
        }
        _ => {
            let p = &c["params"];
            analyze_with_context(
                &c["candles"],
                JsonParams {
                    symbol: p["symbol"].as_str().unwrap_or("AAPL"),
                    timeframe: p["timeframe"].as_str().unwrap_or("D"),
                    confirmed_through: p.get("confirmed_through"),
                    provisional: false,
                    levels: None,
                    profile: p["profile"].as_str().unwrap_or("baseline"),
                },
                p.get("data_revision"),
                p["adjustment_policy"]
                    .as_str()
                    .unwrap_or("provider-adjusted"),
            )
        }
    }
}
#[test]
fn 원본_두번과_전체원문_일치() {
    let cases = include_str!("../verification/cases.jsonl");
    let expected = include_str!("../verification/expected-first.jsonl");
    assert_eq!(
        expected,
        include_str!("../verification/expected-second.jsonl"),
        "원본 두 번 기록이 달라졌습니다"
    );
    let mut failures = vec![];
    for (index, (input, want)) in cases.lines().zip(expected.lines()).enumerate() {
        let c: Value = serde_json::from_str(input).expect("합성 사례 JSON");
        let result = match execute(&c) {
            Ok(v) => json!({"ok":v}),
            Err(e) => json!({"error":e}),
        };
        let got = dumps(&result, Layout::Body).expect("유한 결과 JSON");
        if got != want {
            let offset = got
                .bytes()
                .zip(want.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(got.len().min(want.len()));
            let a = got
                .get(offset.saturating_sub(40)..(offset + 120).min(got.len()))
                .unwrap_or(&got);
            let b = want
                .get(offset.saturating_sub(40)..(offset + 120).min(want.len()))
                .unwrap_or(want);
            failures.push(format!(
                "{} {} 위치 {}\n실제: {}\n원본: {}",
                index, c["name"], offset, a, b
            ));
        }
    }
    assert_eq!(cases.lines().count(), expected.lines().count());
    assert!(
        failures.is_empty(),
        "차이 {}/{}\n{}",
        failures.len(),
        cases.lines().count(),
        failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
