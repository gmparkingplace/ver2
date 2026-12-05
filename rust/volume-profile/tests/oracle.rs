//! 원본 JS/Python 오라클을 한 번 녹화한 합성 사례와 Rust 출력을 deep 비교한다.
//!
//! - 부동소수 허용오차는 0이다. `assert_eq!`만 쓴다.
//! - 각 사례는 두 번 계산해 같은지 확인한다.
//! - `fixtures/*.jsonl`은 개발 오라클이 만든 자료이며 Rust는 원본 파일을 읽지 않는다.

use chart_volume_profile::{build, payload, Error};
use serde_json::{Number, Value};

const BUILD_CASES: &str = include_str!("../fixtures/build_cases.jsonl");
const PAYLOAD_CASES: &str = include_str!("../fixtures/payload_cases.jsonl");

/// JSON 숫자는 정수·실수 표현이 달라도 같은 JS 수면 같다. 정수끼리는 정확히,
/// 한쪽이라도 실수면 f64 비트값 그대로(허용오차 0) 비교한다.
fn numbers_equal(actual: &Number, expected: &Number) -> bool {
    if let (Some(actual), Some(expected)) = (actual.as_i64(), expected.as_i64()) {
        return actual == expected;
    }
    if let (Some(actual), Some(expected)) = (actual.as_u64(), expected.as_u64()) {
        return actual == expected;
    }
    match (actual.as_f64(), expected.as_f64()) {
        (Some(actual), Some(expected)) => actual == expected,
        _ => false,
    }
}

fn assert_json_equal(actual: &Value, expected: &Value, id: &str) {
    match (actual, expected) {
        (Value::Null, Value::Null) => {}
        (Value::Bool(actual), Value::Bool(expected)) => assert_eq!(actual, expected, "{id}"),
        (Value::String(actual), Value::String(expected)) => assert_eq!(actual, expected, "{id}"),
        (Value::Number(actual), Value::Number(expected)) => {
            assert!(
                numbers_equal(actual, expected),
                "{id}: {actual} versus {expected}"
            )
        }
        (Value::Array(actual), Value::Array(expected)) => {
            assert_eq!(actual.len(), expected.len(), "{id}: array length");
            for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
                assert_json_equal(actual, expected, &format!("{id}[{index}]"));
            }
        }
        (Value::Object(actual), Value::Object(expected)) => {
            assert_eq!(actual.len(), expected.len(), "{id}: object length");
            for (key, actual) in actual {
                let expected = expected
                    .get(key)
                    .unwrap_or_else(|| panic!("{id}: missing {key}"));
                assert_json_equal(actual, expected, &format!("{id}.{key}"));
            }
        }
        _ => panic!("{id}: type mismatch: {actual} versus {expected}"),
    }
}

fn assert_same_shape_order(actual: &Value, expected: &Value, id: &str) {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => {
            let actual_keys: Vec<_> = actual.keys().collect();
            let expected_keys: Vec<_> = expected.keys().collect();
            assert_eq!(actual_keys, expected_keys, "{id}: object key order");
            for (key, value) in actual {
                assert_same_shape_order(value, &expected[key], id);
            }
        }
        (Value::Array(actual), Value::Array(expected)) => {
            assert_eq!(actual.len(), expected.len(), "{id}: array length");
            for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
                assert_same_shape_order(actual, expected, &format!("{id}[{index}]"));
            }
        }
        _ => {}
    }
}

fn parse_cases(source: &str) -> Vec<Value> {
    source
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("fixture line is JSON"))
        .collect()
}

#[test]
fn build_cases_match_original_exactly() {
    let cases = parse_cases(BUILD_CASES);
    assert!(cases.len() >= 50, "build fixture has {} cases", cases.len());
    for case in &cases {
        let id = case["id"].as_str().expect("id");
        let parsed_raw: Vec<Value>;
        let candles: &[Value] = match case["candlesJson"].as_str() {
            Some(raw) => {
                parsed_raw = serde_json::from_str(raw).expect("raw candles JSON");
                &parsed_raw
            }
            None => case["candles"].as_array().expect("candles"),
        };
        let index = case["index"].as_f64().expect("index is a JS number");
        let first = build(candles, index);
        let second = build(candles, index);
        match (&first, &second) {
            (Ok(Some(first)), Ok(Some(second))) => {
                assert_eq!(
                    first.to_js_json(),
                    second.to_js_json(),
                    "{id}: two passes differ"
                )
            }
            (Ok(None), Ok(None)) => {}
            (Err(first), Err(second)) => {
                assert_eq!(
                    first.to_string(),
                    second.to_string(),
                    "{id}: two passes differ"
                )
            }
            _ => panic!("{id}: two passes differ"),
        }

        if let Some(error) = case["error"].as_str() {
            assert!(
                first.is_err(),
                "{id}: original threw {error}, Rust returned Ok"
            );
            if error == "TypeError" {
                assert!(
                    matches!(first, Err(Error::NullBar { .. })),
                    "{id}: expected Error::NullBar"
                );
            }
            continue;
        }
        let expected_text = case["json"].as_str().expect("json text");
        match first.expect("original did not throw") {
            None => assert_eq!(expected_text, "null", "{id}: expected null"),
            Some(profile) => {
                let actual_text = profile.to_js_json();
                assert_eq!(actual_text, expected_text, "{id}: JS JSON text");
                let expected: Value =
                    serde_json::from_str(expected_text).expect("oracle JSON is valid");
                let actual = profile.to_json_value();
                assert_json_equal(&actual, &expected, id);
                assert_same_shape_order(&actual, &expected, id);
                let serialized = serde_json::to_value(&profile).expect("profile serializes");
                assert_json_equal(&serialized, &expected, id);
                assert_same_shape_order(&serialized, &expected, id);
            }
        }
    }
}

#[test]
fn payload_cases_match_original_exactly() {
    let cases = parse_cases(PAYLOAD_CASES);
    assert!(
        cases.len() >= 15,
        "payload fixture has {} cases",
        cases.len()
    );
    for case in &cases {
        let id = case["id"].as_str().expect("id");
        let lookup = &case["lookup"];
        let code = case["code"].as_str().expect("code");
        let as_of = case["as_of"].as_str();
        let origin = case["origin"].as_str();
        let first = payload(lookup, code, as_of, origin);
        let second = payload(lookup, code, as_of, origin);
        match (&first, &second) {
            (Ok(first), Ok(second)) => {
                assert_eq!(
                    first.to_js_json(),
                    second.to_js_json(),
                    "{id}: two passes differ"
                )
            }
            (Err(first), Err(second)) => {
                assert_eq!(
                    first.to_string(),
                    second.to_string(),
                    "{id}: two passes differ"
                )
            }
            _ => panic!("{id}: two passes differ"),
        }

        if let Some(error) = case["error"].as_str() {
            let actual = first.expect_err("original failed").to_string();
            assert_eq!(actual, error, "{id}: error text");
            continue;
        }

        let actual_payload = first.expect("original succeeded");
        let actual = actual_payload.to_json_value();
        let expected = &case["value"];
        assert_json_equal(&actual, expected, id);
        assert_same_shape_order(&actual, expected, id);
        let serialized = serde_json::to_value(&actual_payload).expect("payload serializes");
        assert_json_equal(&serialized, expected, id);
        assert_same_shape_order(&serialized, expected, id);
        assert!(
            actual.get("volumeProfile").is_some(),
            "{id}: volumeProfile key is always present"
        );
    }
}
