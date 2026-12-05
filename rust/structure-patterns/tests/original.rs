//! 저장된 원본 두 번과 반환 전체 원문을 허용 오차 없이 비교한다.
use chart_json_compat::{dumps, Layout};
use chart_pattern_engine::JsonParams;
use chart_structure_patterns::analyze;
use serde_json::Value;
use std::collections::HashMap;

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

struct Case {
    name: String,
    input: Value,
    expected: String,
}

fn cases() -> Result<Vec<Case>, Box<dyn std::error::Error>> {
    let inputs = include_str!("../oracle/inputs.jsonl");
    let expected = include_str!("../oracle/expected-1.jsonl");
    let second = include_str!("../oracle/expected-2.jsonl");
    assert_eq!(expected, second, "원본 두 실행이 다름");
    assert_eq!(inputs.lines().count(), 438);
    inputs
        .lines()
        .zip(expected.lines())
        .map(|(input, expected)| {
            let input: Value = serde_json::from_str(input)?;
            Ok(Case {
                name: input["name"].as_str().unwrap_or_default().to_string(),
                input,
                expected: expected.to_string(),
            })
        })
        .collect()
}

#[test]
fn complete_original_text() -> Result<(), Box<dyn std::error::Error>> {
    let mut differences = Vec::new();
    let (mut successes, mut errors) = (0, 0);
    for case in cases()? {
        let frozen = dumps(&case.input, Layout::Body)?;
        let expected: Value = serde_json::from_str(&case.expected)?;
        assert_eq!(dumps(&expected, Layout::Body)?, case.expected, "{} 원본 재표기 차이", case.name);
        match (execute(&case.input), expected.get("result")) {
            (Ok(actual), Some(_)) => {
                let actual = dumps(&actual, Layout::Body)?;
                let original = case
                    .expected
                    .split_once(", \"result\": ")
                    .and_then(|(_, tail)| tail.strip_suffix('}'))
                    .ok_or("원문 결과 없음")?;
                if actual != original {
                    let at = actual
                        .bytes()
                        .zip(original.bytes())
                        .position(|(a, b)| a != b)
                        .unwrap_or(actual.len().min(original.len()));
                    let start = at.saturating_sub(70);
                    let a = String::from_utf8_lossy(&actual.as_bytes()[start..actual.len().min(at + 120)]);
                    let b = String::from_utf8_lossy(&original.as_bytes()[start..original.len().min(at + 120)]);
                    differences.push(format!("{} 위치 {at}\n실제: {a}\n원본: {b}", case.name));
                } else {
                    successes += 1;
                }
            }
            (Err(actual), None) => {
                if Some(actual.as_str()) != expected["error"].as_str() {
                    differences.push(format!("{} 오류 실제={actual:?} 원본={:?}", case.name, expected["error"]));
                } else {
                    errors += 1;
                }
            }
            (actual, _) => differences.push(format!("{} 성공/실패 다름: {actual:?}", case.name)),
        }
        assert_eq!(dumps(&case.input, Layout::Body)?, frozen, "{} 입력 변경", case.name);
    }
    eprintln!("원문 성공 {successes}, 오류 {errors}, 차이 {}", differences.len());
    assert!(differences.is_empty(), "{}", differences.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
    Ok(())
}

#[test]
fn causal_prefixes_and_identifiers() -> Result<(), Box<dyn std::error::Error>> {
    let cases = cases()?;
    let by_name = cases.iter().map(|case| (case.name.as_str(), case)).collect::<HashMap<_, _>>();
    let mut checked = 0;
    for fixture in ["double-top", "double-bottom", "head-shoulders", "inverse-head-shoulders"] {
        for profile in ["balanced", "legacy"] {
            let full = by_name.get(format!("{fixture}-full-{profile}").as_str()).ok_or("full")?;
            let full_events = execute(&full.input)?["events"].as_array().cloned().ok_or("events")?;
            let length = full.input["candles"].as_array().ok_or("candles")?.len();
            for n in 0..=length {
                let case = by_name.get(format!("prefix-{fixture}-{profile}-{n}").as_str()).ok_or("prefix")?;
                let result = execute(&case.input)?;
                assert_eq!(result["timeline"].as_array().map(Vec::len), Some(n), "{} 타임라인", case.name);
                let events = result["events"].as_array().ok_or("events")?;
                assert!(events.len() <= full_events.len(), "{} 사건 수", case.name);
                assert_eq!(&events[..], &full_events[..events.len()], "{} 접두 사건", case.name);
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 312);
    Ok(())
}

#[test]
fn pinned_display_and_empty_input() -> Result<(), Box<dyn std::error::Error>> {
    let cases = cases()?;
    let by_name = cases.iter().map(|case| (case.name.as_str(), case)).collect::<HashMap<_, _>>();
    // 확인 봉 뒤에도 표시 도형은 확인 봉 시각·종가에 고정되고, 타임라인만 진행한다.
    let mut pinned = 0;
    for n in 34..=44 {
        let case = *by_name.get(format!("display-window-{n}").as_str()).ok_or("display")?;
        let result = execute(&case.input)?;
        let patterns = result["timeline"][n - 1]["patterns"].as_array().ok_or("patterns")?;
        if patterns.is_empty() {
            continue;
        }
        let pattern = &patterns[0];
        let event = &result["events"][0];
        assert_eq!(pattern["barTime"], "2026-02-02", "표시 고정 {n}");
        assert_eq!(result["timeline"][n - 1]["barTime"], case.input["candles"][n - 1]["time"]);
        assert!(result["timeline"][n - 1]["barTime"].as_str() > pattern["barTime"].as_str(), "{n}");
        assert_eq!(pattern["discoveredTime"], event["confirmedBarTime"]);
        assert_eq!(pattern["patternId"], event["patternId"]);
        assert!(pattern["anchorTime"].as_str() < pattern["discoveredTime"].as_str(), "{n}");
        assert_eq!(result["events"].as_array().map(Vec::len), Some(1), "사건 중복 {n}");
        pinned += 1;
    }
    assert_eq!(pinned, 10);
    let empty = *by_name.get("prefix-double-top-balanced-0").ok_or("empty")?;
    let result = execute(&empty.input)?;
    assert_eq!(result["timeline"].as_array().map(Vec::len), Some(0));
    assert_eq!(result["events"].as_array().map(Vec::len), Some(0));
    assert!(result["confirmedThrough"].is_null());
    Ok(())
}

#[test]
fn ignored_inputs_do_not_change_result() -> Result<(), Box<dyn std::error::Error>> {
    let cases = cases()?;
    let by_name = cases.iter().map(|case| (case.name.as_str(), case)).collect::<HashMap<_, _>>();
    let baseline = execute(&by_name.get("double-top-full-balanced").ok_or("base")?.input)?;
    for name in ["double-top-ignored-levels", "double-top-provisional"] {
        let result = execute(&by_name.get(name).ok_or("case")?.input)?;
        assert_eq!(dumps(&result, Layout::Body)?, dumps(&baseline, Layout::Body)?, "{name} 결과 변경");
    }
    Ok(())
}

#[test]
fn segments_and_raw_confirmed_through() -> Result<(), Box<dyn std::error::Error>> {
    let cases = cases()?;
    let by_name = cases.iter().map(|case| (case.name.as_str(), case)).collect::<HashMap<_, _>>();
    let gap = *by_name.get("gap-H4-AAPL-balanced").ok_or("gap")?;
    let result = execute(&gap.input)?;
    assert_eq!(result["segmentCount"], 2);
    assert_eq!(result["dataWarnings"][0]["code"], "missing-h4-bars");
    assert_eq!(result["dataWarnings"][0]["missingBars"], 3);
    let middle = *by_name.get("gap-mid-M5-BTC-USD-balanced").ok_or("mid")?;
    let result = execute(&middle.input)?;
    assert_eq!(result["segmentCount"], 2);
    assert_eq!(result["dataWarnings"][0]["code"], "missing-intraday-bars");
    assert_eq!(result["dataWarnings"][0]["missingBars"], 2);
    assert!(result["events"].as_array().is_some_and(|events| events
        .iter()
        .any(|event| event["type"] == "head-shoulders" && event["timeframe"] == "M5")));
    let early = *by_name.get("gap-mid-H4-AAPL-balanced").ok_or("early")?;
    let result = execute(&early.input)?;
    assert_eq!(result["segmentCount"], 2);
    assert_eq!(result["events"].as_array().map(Vec::len), Some(0), "구간 ATR 준비 부족");
    assert_eq!(result["timeline"].as_array().map(Vec::len), Some(34));
    let float = *by_name.get("cutoff-float-h4").ok_or("float")?;
    let result = execute(&float.input)?;
    assert!(result["confirmedThrough"].is_f64(), "원문 실수 표기 보존");
    let legacy = *by_name.get("intraday-H4-AAPL-legacy").ok_or("legacy")?;
    assert_eq!(execute(&legacy.input)?["ruleVersion"], "structure-h4-v1");
    Ok(())
}
