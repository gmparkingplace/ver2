//! 저장된 원본 두 번과 반환 전체 원문을 허용 오차 없이 비교한다.
//!
//! 원본 기준선은 `oracle/record.py`가 합성 봉으로 두 번 실행해 만든 것이다.
//! 수치·문자열·정수/실수 표기·키 순서를 그대로 비교하며 어떤 허용 오차도 두지
//! 않는다. 공통 계층도 원본 CPython 예외 문구를 그대로 낸다.
use chart_json_compat::{dumps, Layout};
use chart_pattern_engine::JsonParams;
use chart_triangle_patterns::analyze;
use serde_json::Value;

fn oracle(name: &str) -> Result<String, Box<dyn std::error::Error>> {
    Ok(std::fs::read_to_string(format!(
        "{}/oracle/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))?)
}

fn execute(input: &Value) -> Result<Value, String> {
    let timeframe = input["timeframe"].as_str().unwrap_or("");
    let profile = input["profile"].as_str().unwrap_or("");
    analyze(
        &input["candles"],
        JsonParams {
            symbol: input["symbol"].as_str().ok_or("symbol")?,
            timeframe,
            confirmed_through: Some(&input["confirmedThrough"]),
            provisional: input["provisional"].as_bool().ok_or("provisional")?,
            levels: Some(&input["levels"]),
            profile,
        },
    )
}

fn result_text(line: &str) -> Option<&str> {
    line.split_once(", \"result\": ")
        .and_then(|(_, tail)| tail.strip_suffix('}'))
}

#[test]
fn complete_original_text() -> Result<(), Box<dyn std::error::Error>> {
    let inputs = oracle("inputs.jsonl")?;
    let first = oracle("expected-1.jsonl")?;
    let second = oracle("expected-2.jsonl")?;
    assert_eq!(first, second, "원본 두 실행이 다름");
    let inputs = inputs.lines().collect::<Vec<_>>();
    let expected = first.lines().collect::<Vec<_>>();
    assert_eq!(inputs.len(), 1224);
    assert_eq!(inputs.len(), expected.len());
    let mut differences = Vec::new();
    let mut successes = 0usize;
    let mut errors = 0usize;
    for (input, expected) in inputs.iter().zip(&expected) {
        let input: Value = serde_json::from_str(input)?;
        let expected_item: Value = serde_json::from_str(expected)?;
        let name = input["name"].as_str().ok_or("name")?;
        match execute(&input) {
            Ok(actual) => {
                let Some(original) = result_text(expected) else {
                    differences.push(format!("{name} 원본에 결과 없음"));
                    continue;
                };
                let actual = dumps(&actual, Layout::Body)?;
                if actual == original {
                    successes += 1;
                } else {
                    let at = actual
                        .bytes()
                        .zip(original.bytes())
                        .position(|(a, b)| a != b)
                        .unwrap_or(actual.len().min(original.len()));
                    let start = at.saturating_sub(80);
                    differences.push(format!(
                        "{name} 위치 {at}\n실제: {}\n원본: {}",
                        String::from_utf8_lossy(
                            &actual.as_bytes()[start..actual.len().min(at + 140)]
                        ),
                        String::from_utf8_lossy(
                            &original.as_bytes()[start..original.len().min(at + 140)]
                        )
                    ));
                }
            }
            Err(actual) => {
                let Some(wanted) = expected_item.get("error").and_then(Value::as_str) else {
                    differences.push(format!("{name} 예상 밖 오류: {actual:?}"));
                    continue;
                };
                let wanted = wanted.to_string();
                if actual != wanted {
                    differences.push(format!("{name} 오류 실제={actual:?} 원본={wanted:?}"));
                } else {
                    errors += 1;
                }
            }
        }
    }
    eprintln!(
        "원문 성공 {successes}, 오류 {errors}, 차이 {}",
        differences.len()
    );
    assert!(
        differences.is_empty(),
        "{}",
        differences
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    Ok(())
}
