//! 원본 `results/dashboard/chart-layout.js::arrange` 오라클 대조.
//!
//! 오라클은 원본 JS를 서로 다른 프로세스에서 두 번 실행해 바이트 동일을 확인한
//! 뒤 기록했다(`verification/run-layout-oracle.sh`, `oracle/layout-runs.json`).
//! 비교는 허용오차 0이다. 숫자는 JSON에서 읽은 f64 값 자체를 비교한다.

use std::collections::BTreeMap;

use serde_json::{json, Value};

fn oracle() -> Value {
    serde_json::from_str(include_str!("../oracle/layout-cases.json")).expect("오라클 JSON")
}

/// 숫자를 f64로 읽어 정확히 비교한다. 정수 표기(1)와 실수 표기(1.0)는 같은 값이다.
fn numbers_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => (left == right) || (left.is_nan() && right.is_nan()),
            _ => false,
        },
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| numbers_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, left_value)| {
                    right
                        .get(key)
                        .is_some_and(|right_value| numbers_equal(left_value, right_value))
                })
        }
        _ => left == right,
    }
}

fn describe_difference(expected: &Value, actual: &Value) -> String {
    let expected = serde_json::to_string(expected).unwrap_or_default();
    let actual = serde_json::to_string(actual).unwrap_or_default();
    let mut out = String::new();
    for (index, (left, right)) in expected.chars().zip(actual.chars()).enumerate() {
        if left != right {
            out.push_str(&format!(
                "첫 차이 {index}번째 문자: expected={left:?} actual={right:?}\n"
            ));
            break;
        }
    }
    out.push_str(&format!("expected={expected}\nactual  ={actual}"));
    out
}

#[test]
fn oracle_file_contract() {
    let oracle = oracle();
    assert_eq!(oracle["schema"], "chart-renderer/layout-oracle@1");
    assert_eq!(oracle["runs"], 2, "원본 JS는 두 번 실행되어야 한다");
    let cases = oracle["cases"].as_array().expect("cases 배열");
    assert_eq!(
        oracle["caseCount"].as_u64().unwrap() as usize,
        cases.len(),
        "caseCount와 배열 길이가 같아야 한다"
    );
    assert!(cases.len() >= 100, "사례가 100개 이상이어야 한다");
    let names: Vec<&str> = cases
        .iter()
        .map(|case| case["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"selected-priority"));
    assert!(names.contains(&"text-box-collision"));
    assert!(names.contains(&"duplicate-times"));
    assert!(names.contains(&"missing-time-undefined-selected"));
    assert!(names.contains(&"null-time-null-selected"));
    assert!(names.contains(&"half-pixel"));
}

#[test]
fn arrange_json_dispatch_matches_original_oracle() {
    let oracle = oracle();
    let cases = oracle["cases"].as_array().expect("cases 배열");
    let mut failures = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap_or("?");
        let mut request = json!({
            "op": "arrange",
            "markers": case["markers"],
            "width": case["width"],
            "coordinates": case["coordinates"],
            "textWidths": case["textWidths"],
        });
        if case["selectedTimePresent"].as_bool().unwrap_or(false) {
            request["selectedTime"] = case["selectedTime"].clone();
        }
        let response = chart_view::dispatch_value(&request);
        if response.get("ok").and_then(Value::as_bool) != Some(true) {
            failures.push(format!("{name}: 오류 응답 {response}"));
            continue;
        }
        let actual = &response["result"];
        if !numbers_equal(&case["expected"], actual) {
            failures.push(format!(
                "{name}: 불일치\n{}",
                describe_difference(&case["expected"], actual)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "원본 오라클과 다른 사례 {}개:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

fn typed_layout(case: &Value) -> Result<Value, String> {
    let marker_values = case["markers"]
        .as_array()
        .ok_or_else(|| "markers".to_owned())?;
    let markers = marker_values
        .iter()
        .map(chart_view::Marker::from_json)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let width = case["width"].as_f64().ok_or_else(|| "width".to_owned())?;
    let selected = if case["selectedTimePresent"].as_bool().unwrap_or(false) {
        Some(chart_view::BarTime::from_json(case.get("selectedTime")))
    } else {
        None
    };
    let coordinates = case["coordinates"]
        .as_array()
        .ok_or_else(|| "coordinates".to_owned())?
        .iter()
        .map(Value::as_f64)
        .collect::<Vec<_>>();
    let mut widths: BTreeMap<String, f64> = BTreeMap::new();
    if let Some(map) = case["textWidths"].as_object() {
        for (key, value) in map {
            if let Some(width) = value.as_f64() {
                widths.insert(key.clone(), width);
            }
        }
    }
    let result = chart_view::arrange(&markers, width, selected.as_ref(), &coordinates, |text| {
        widths.get(text).copied().unwrap_or(f64::NAN)
    })
    .map_err(|error| error.to_string())?;
    let boxes: Vec<Value> = result
        .boxes
        .iter()
        .map(|item| {
            // 원본은 `time: original.time`이 undefined이면 JSON에서 키가 빠진다.
            let mut object = serde_json::Map::new();
            object.insert("lane".to_owned(), item.lane.to_json());
            object.insert("left".to_owned(), Value::from(item.left));
            object.insert("right".to_owned(), Value::from(item.right));
            if item.time != chart_view::BarTime::Missing {
                object.insert("time".to_owned(), item.time.to_json());
            }
            Value::Object(object)
        })
        .collect();
    let icons: Vec<Value> = result
        .icons
        .iter()
        .map(|item| {
            json!({
                "lane": item.lane.to_json(),
                "x": item.x,
            })
        })
        .collect();
    Ok(json!({
        "markers": result.markers.iter().map(|marker| marker.to_json()).collect::<Vec<_>>(),
        "boxes": boxes,
        "icons": icons,
    }))
}

/// 렌더러 마커 모듈이 실제로 호출하는 타입 API 경로도 같은 기대값과 대조한다.
#[test]
fn arrange_typed_api_matches_original_oracle() {
    let oracle = oracle();
    let cases = oracle["cases"].as_array().expect("cases 배열");
    let mut failures = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap_or("?");
        match typed_layout(case) {
            Err(error) => failures.push(format!("{name}: 타입 API 오류 {error}")),
            Ok(actual) => {
                if !numbers_equal(&case["expected"], &actual) {
                    failures.push(format!(
                        "{name}: 불일치\n{}",
                        describe_difference(&case["expected"], &actual)
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "타입 API가 원본 오라클과 다른 사례 {}개:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}
