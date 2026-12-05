//! 저장된 원본 두 번과 반환 전체 원문을 허용 오차 없이 비교한다.
use chart_flag_patterns::analyze;
use chart_json_compat::{dumps, Layout};
use chart_pattern_engine::JsonParams;
use serde_json::Value;

fn execute(input: &Value) -> Result<Value, String> {
    analyze(
        &input["candles"],
        JsonParams {
            symbol: input["symbol"].as_str().ok_or("symbol")?,
            timeframe: input["timeframe"].as_str().ok_or("timeframe")?,
            profile: input["profile"].as_str().ok_or("profile")?,
            confirmed_through: Some(&input["confirmedThrough"]),
            provisional: input["provisional"].as_bool().ok_or("provisional")?,
            levels: Some(&input["levels"]),
        },
    )
}

#[test]
fn complete_original_text() -> Result<(), Box<dyn std::error::Error>> {
    let input = concat!(
        include_str!("../oracle/inputs.jsonl"),
        include_str!("../oracle/edges-inputs.jsonl"),
        include_str!("../oracle/segments-inputs.jsonl")
    );
    let first = concat!(
        include_str!("../oracle/expected-1.jsonl"),
        include_str!("../oracle/edges-1.jsonl"),
        include_str!("../oracle/segments-1.jsonl")
    );
    let second = concat!(
        include_str!("../oracle/expected-2.jsonl"),
        include_str!("../oracle/edges-2.jsonl"),
        include_str!("../oracle/segments-2.jsonl")
    );
    assert_eq!(first, second, "원본 두 실행이 다름");
    let inputs = input.lines().collect::<Vec<_>>();
    let expected = first.lines().collect::<Vec<_>>();
    assert_eq!(inputs.len(), 737);
    assert_eq!(inputs.len(), expected.len());
    let mut differences = Vec::new();
    let mut successes = 0;
    let mut errors = 0;
    for (input, expected) in inputs.iter().zip(expected) {
        let input: Value = serde_json::from_str(input)?;
        let expected_text = expected;
        let expected: Value = serde_json::from_str(expected_text)?;
        let frozen = dumps(&input, Layout::Body)?;
        let name = input["name"].as_str().ok_or("name")?;
        match (execute(&input), expected.get("result")) {
            (Ok(actual), Some(result)) => {
                let actual = dumps(&actual, Layout::Body)?;
                let expected = expected_text
                    .split_once(", \"result\": ")
                    .and_then(|(_, tail)| tail.strip_suffix('}'))
                    .ok_or("원문 결과 없음")?;
                assert_eq!(dumps(result, Layout::Body)?, expected, "원본 JSON 재표기 차이 {name}");
                if actual != expected {
                    let at = actual
                        .bytes()
                        .zip(expected.bytes())
                        .position(|(a, b)| a != b)
                        .unwrap_or(actual.len().min(expected.len()));
                    let start = at.saturating_sub(70);
                    let a = String::from_utf8_lossy(&actual.as_bytes()[start..actual.len().min(at + 120)]);
                    let b = String::from_utf8_lossy(&expected.as_bytes()[start..expected.len().min(at + 120)]);
                    differences.push(format!("{name} 위치 {at}\n실제: {a}\n원본: {b}"));
                } else {
                    successes += 1;
                }
            }
            (Err(actual), None) => {
                if actual != expected["error"].as_str().ok_or("error")? {
                    differences.push(format!("{name} 오류 실제={actual:?} 원본={:?}", expected["error"]));
                } else {
                    errors += 1;
                }
            }
            (actual, _) => differences.push(format!("{name} 성공/실패 다름: {actual:?}")),
        }
        assert_eq!(dumps(&input, Layout::Body)?, frozen, "{name} 입력 변경");
    }
    eprintln!("원문 성공 {successes}, 오류 {errors}, 차이 {}", differences.len());
    assert!(differences.is_empty(), "{}", differences.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
    Ok(())
}

#[test]
fn causal_prefixes_and_unique_directions() -> Result<(), Box<dyn std::error::Error>> {
    let cases = include_str!("../oracle/inputs.jsonl")
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    let full = cases.iter().find(|c| c["name"] == "prefix-up-balanced-49").ok_or("full")?;
    let result = execute(full)?;
    for n in 30..=49 {
        let mut prefix = full.clone();
        let rows = full["candles"].as_array().ok_or("rows")?;
        prefix["candles"] = Value::Array(rows[..n].to_vec());
        prefix["confirmedThrough"] = rows[n - 1]["time"].clone();
        let actual = execute(&prefix)?;
        let timeline = result["timeline"].as_array().ok_or("timeline")?;
        assert_eq!(
            dumps(&actual["timeline"], Layout::Body)?,
            dumps(&Value::Array(timeline[..n].to_vec()), Layout::Body)?
        );
    }
    for case in cases.iter().filter(|c| c["name"].as_str().is_some_and(|s| s.starts_with("multiple-"))) {
        let result = execute(case)?;
        for row in result["timeline"].as_array().ok_or("timeline")? {
            let mut directions = std::collections::HashSet::new();
            for pattern in row["patterns"].as_array().ok_or("patterns")? {
                assert!(directions.insert(pattern["direction"].as_str().ok_or("direction")?));
            }
        }
        let mut ids = std::collections::HashSet::new();
        for event in result["events"].as_array().ok_or("events")? {
            assert!(ids.insert(event["eventId"].as_str().ok_or("eventId")?));
        }
    }
    Ok(())
}
