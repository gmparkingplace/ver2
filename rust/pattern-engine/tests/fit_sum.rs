//! CPython 3.14 `sum()`과 같은 보상 합산을 쓰는지 고정 비트로 확인한다.
//!
//! `verification/fit-sum-vectors.jsonl`은 원본 `scripts/pattern_math.py`를
//! CPython 3.14.4로 실행해 만든 기대값이며, 허용 오차 없이 f64 비트를 비교한다.
use chart_pattern_engine::{atr14, fit, volume_evidence, BarTime, Candle, Error};
use chrono::{Days, NaiveDate};
use serde_json::Value;
use std::path::PathBuf;

fn bits(text: &str) -> f64 {
    match text {
        "nan" => f64::NAN,
        "inf" => f64::INFINITY,
        "-inf" => f64::NEG_INFINITY,
        value => f64::from_bits(u64::from_str_radix(value, 16).expect("16진 비트")),
    }
}

fn same(left: f64, right: f64) -> bool {
    (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
}

fn point(value: &Value) -> (f64, f64) {
    let pair = value.as_array().expect("점");
    (
        bits(pair[0].as_str().expect("x")),
        bits(pair[1].as_str().expect("y")),
    )
}

fn rows(value: &Value) -> Vec<Candle> {
    value
        .as_array()
        .expect("봉 배열")
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let values = row.as_array().expect("봉");
            let number = |at: usize| bits(values[at].as_str().expect("수"));
            Candle::new(
                BarTime::Daily(
                    NaiveDate::from_ymd_opt(2026, 1, 1).expect("날짜") + Days::new(index as u64),
                ),
                number(0),
                number(1),
                number(2),
                number(3),
                number(4),
            )
            .expect("합성 봉")
        })
        .collect()
}

#[test]
fn compensated_vectors_match_cpython_bits() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("verification/fit-sum-vectors.jsonl");
    let text = std::fs::read_to_string(&path).expect("벡터 파일");
    let mut checked = 0usize;
    for line in text.lines() {
        let case: Value = serde_json::from_str(line).expect("벡터 JSON");
        let name = case["name"].as_str().expect("이름");
        match case["kind"].as_str().expect("종류") {
            "fit" => {
                let points = case["points"]
                    .as_array()
                    .expect("점 배열")
                    .iter()
                    .map(point)
                    .collect::<Vec<_>>();
                if case.get("error").is_some() {
                    assert_eq!(fit(&points), Err(Error::ZeroDivision), "{name}");
                } else {
                    let model = fit(&points).expect(name);
                    assert!(
                        same(model.slope, bits(case["slope"].as_str().expect("slope"))),
                        "{name} slope {:016x}",
                        model.slope.to_bits()
                    );
                    assert!(
                        same(
                            model.intercept,
                            bits(case["intercept"].as_str().expect("intercept"))
                        ),
                        "{name} intercept {:016x}",
                        model.intercept.to_bits()
                    );
                }
            }
            "atr" => {
                let values = atr14(&rows(&case["rows"]));
                let expected = case["expected"].as_array().expect("ATR 기대");
                assert_eq!(values.len(), expected.len(), "{name} 길이");
                for (index, (value, expected)) in values.iter().zip(expected).enumerate() {
                    if expected.as_str() == Some("none") {
                        assert!(value.is_none(), "{name} {index}");
                    } else {
                        assert!(
                            same(
                                value.expect("ATR"),
                                bits(expected.as_str().expect("ATR 비트"))
                            ),
                            "{name} {index}"
                        );
                    }
                }
            }
            "volume" => {
                let values = rows(&case["rows"]);
                let end = case["end"].as_u64().expect("끝") as usize;
                let (ratio, label) = volume_evidence(&values, end).expect(name);
                if case["ratio"].as_str() == Some("none") {
                    assert!(ratio.is_none(), "{name}");
                } else {
                    assert!(
                        same(
                            ratio.expect("배율"),
                            bits(case["ratio"].as_str().expect("배율 비트"))
                        ),
                        "{name}"
                    );
                }
                assert_eq!(label, case["label"].as_str().expect("증거"), "{name}");
            }
            other => panic!("알 수 없는 종류 {other}"),
        }
        checked += 1;
    }
    assert!(checked >= 130, "벡터 수 {checked}");
    eprintln!("보상 합산 고정 벡터 {checked}건 통과");
}
