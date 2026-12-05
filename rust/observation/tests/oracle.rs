//! 원본 오라클 대조. `cargo test`가 cases.jsonl/expected.jsonl을 그대로 읽는다.
//!
//! `expected.jsonl`은 `node rust/observation/oracle/capture.cjs`가 원본
//! `obs-model.js`를 같은 입력에 두 번 실행해 만든 `JSON.stringify` 텍스트다.
//! 숫자 허용오차는 0이고, 문자열 비교이므로 키 순서·`undefined` 키 제외까지 같아야 한다.

use chart_observation_core::observe_model;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;

fn lines(path: &std::path::Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{} 읽기 실패: {error}", path.display()))
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn oracle_cases_are_byte_identical() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle");
    let cases = lines(&directory.join("cases.jsonl"));
    let expected = lines(&directory.join("expected.jsonl"));
    assert_eq!(cases.len(), expected.len(), "사례와 기대값 줄 수");
    assert!(cases.len() >= 400, "사례 수가 너무 적다: {}", cases.len());

    let mut failures = Vec::new();
    for (line, want) in cases.iter().zip(&expected) {
        let case: Value = serde_json::from_str(line).expect("사례 JSON");
        let name = case["name"].as_str().unwrap_or("<unnamed>");
        let model = observe_model(&case).unwrap_or_else(|error| panic!("{name}: {error}"));
        let got = model.to_js_json();
        if got != *want {
            failures.push(format!("{name}\n  want {want}\n  got  {got}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{}개 불일치\n{}",
        failures.len(),
        failures
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn oracle_covers_every_status_and_both_flat_titles() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle");
    let expected = lines(&directory.join("expected.jsonl"));
    let mut statuses = BTreeMap::new();
    let mut labels = BTreeMap::new();
    for line in expected {
        let model: Value = serde_json::from_str(&line).expect("기대값 JSON");
        let status = model["statusId"].as_str().unwrap_or("").to_owned();
        *statuses.entry(status).or_insert(0usize) += 1;
        let label = model["label"].as_str().unwrap_or("").to_owned();
        *labels.entry(label).or_insert(0usize) += 1;
    }
    for status in [
        "breaklow", "rebound", "uptrend", "watch", "support", "flat", "unknown",
    ] {
        assert!(
            statuses.get(status).copied().unwrap_or(0) > 0,
            "{status} 사례 없음"
        );
    }
    for label in ["관망 · 장기 평균 아래", "관망 · 추가 조건 확인 중"] {
        assert!(
            labels.get(label).copied().unwrap_or(0) > 0,
            "{label} 사례 없음"
        );
    }
}
