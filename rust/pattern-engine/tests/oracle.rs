//! 원본 Python 두 회 기록과 네이티브 계산을 대조한다.
//! Python은 이 시험의 입력 자료를 만든 검산 전용이며 제품 경로가 아니다.
use chart_json_compat::{dumps, Layout};
use chart_pattern_engine::{
    analyze_json, atr14, channel_coverage, decode_candles, fit, line, parse_daily_stamp, pivots,
    retest_event, volume_evidence, BarTime, Candle, Direction, Displayed, Error, JsonParams,
    Levels, PivotPrefix, PivotSet, Retest, RetestPattern, Timeframe,
};
use serde_json::{json, Value};
use std::path::PathBuf;

fn baseline(number: usize) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("verification/baseline-{number}.jsonl"));
    std::fs::read_to_string(path).expect("기준선을 읽는다")
}

fn same_json(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((ka, va), (kb, vb))| ka == kb && same_json(va, vb))
        }
        _ => left == right,
    }
}

fn input_rows(input: &Value) -> Vec<Value> {
    input["candles"].as_array().cloned().unwrap_or_default()
}

fn decode(input: &Value, timeframe: &str, symbol: &str) -> Result<Vec<Candle>, Error> {
    decode_candles(&input_rows(input), Timeframe::parse(timeframe)?, symbol)
}

fn error_matches(error: &Error, expected: &Value) -> bool {
    let kind = expected["type"].as_str().unwrap_or("");
    let message = expected["message"].as_str().unwrap_or("");
    match kind {
        "ValueError"
            if matches!(
                message,
                "invalid-levels"
                    | "support-must-be-below-resistance"
                    | "unsupported-pattern-timeframe"
                    | "invalid-bar-order"
                    | "invalid-ohlcv"
                    | "invalid-confirmed-cutoff"
            ) =>
        {
            error.code() == message
        }
        "ValueError" => error.code() == "invalid-date",
        "KeyError" => {
            let field = message.trim_matches('\'').trim_matches('"');
            error.code() == "missing-field" && error.missing_field() == Some(field)
        }
        "TypeError" => error.code() == "invalid-row",
        "ZeroDivisionError" => error.code() == "zero-division",
        _ => false,
    }
}

fn values_from_pivots((high, low): PivotSet) -> Value {
    let pairs = |values: Vec<(usize, f64)>| {
        Value::Array(
            values
                .into_iter()
                .map(|(index, value)| json!([index, value]))
                .collect(),
        )
    };
    Value::Array(vec![pairs(high), pairs(low)])
}

fn run_case(case: &Value) -> Result<Option<Value>, Error> {
    let kind = case["kind"].as_str().unwrap_or("");
    let input = &case["input"];
    match kind {
        "analyze" => {
            let candles = input_rows(input);
            let symbol = input["symbol"].as_str().unwrap_or("");
            let timeframe = input["timeframe"].as_str().unwrap_or("");
            analyze_json(
                &candles,
                JsonParams {
                    symbol,
                    timeframe,
                    confirmed_through: input.get("confirmed_through"),
                    provisional: input["provisional"].as_bool().unwrap_or(false),
                    levels: input.get("levels"),
                    profile: input["profile"].as_str().unwrap_or("balanced"),
                },
            )
            .map(Some)
        }
        "atr14" => {
            let rows = decode(input, "D", "TEST")?;
            Ok(Some(json!(atr14(&rows))))
        }
        "settings" => {
            let value = input.get("value").filter(|value| !value.is_null());
            Ok(Some(Levels::from_json(value)?.to_json()))
        }
        "rule_version" => {
            let timeframe = Timeframe::parse(input["timeframe"].as_str().unwrap_or(""))?;
            Ok(Some(Value::String(
                chart_pattern_engine::horizontal::rule_version(timeframe),
            )))
        }
        "fit" => {
            let points: Vec<(f64, f64)> = input["points"]
                .as_array()
                .unwrap_or(&Vec::new())
                .iter()
                .map(|point| {
                    (
                        point[0].as_f64().unwrap_or(f64::NAN),
                        point[1].as_f64().unwrap_or(f64::NAN),
                    )
                })
                .collect();
            let model = fit(&points)?;
            Ok(Some(
                json!({"slope": model.slope, "intercept": model.intercept}),
            ))
        }
        "line" => {
            let model = chart_pattern_engine::math::Line {
                slope: input["model"]["slope"].as_f64().unwrap_or(0.0),
                intercept: input["model"]["intercept"].as_f64().unwrap_or(0.0),
            };
            Ok(Some(json!(line(
                &model,
                input["index"].as_f64().unwrap_or(f64::NAN)
            ))))
        }
        "channel_coverage" => {
            let rows = decode(input, "D", "TEST")?;
            let upper = chart_pattern_engine::math::Line {
                slope: input["upper"]["slope"].as_f64().unwrap_or(0.0),
                intercept: input["upper"]["intercept"].as_f64().unwrap_or(0.0),
            };
            let lower = chart_pattern_engine::math::Line {
                slope: input["lower"]["slope"].as_f64().unwrap_or(0.0),
                intercept: input["lower"]["intercept"].as_f64().unwrap_or(0.0),
            };
            let (ratio, longest) = channel_coverage(
                &rows,
                input["start"].as_u64().unwrap_or(0) as usize,
                input["end"].as_u64().unwrap_or(0) as usize,
                &upper,
                &lower,
                input["tolerance"].as_f64().unwrap_or(0.0),
            )?;
            Ok(Some(json!([ratio, longest])))
        }
        "pivots" => {
            let rows = decode(input, "D", "TEST")?;
            let through = input["through"].as_u64().unwrap_or(0) as usize;
            Ok(Some(values_from_pivots(pivots(&rows, through)?)))
        }
        "pivot_prefix" => {
            let rows = decode(input, "D", "TEST")?;
            let prefix = PivotPrefix::new(&rows);
            let throughs = input["through"].as_array().cloned().unwrap_or_default();
            Ok(Some(Value::Array(
                throughs
                    .iter()
                    .map(|through| {
                        values_from_pivots(prefix.through(through.as_u64().unwrap_or(0) as usize))
                    })
                    .collect(),
            )))
        }
        "volume_evidence" => {
            let rows = decode(input, "D", "TEST")?;
            let (ratio, label) =
                volume_evidence(&rows, input["end"].as_u64().unwrap_or(0) as usize)?;
            Ok(Some(json!([ratio, label])))
        }
        "retest_event" => {
            let row_value = &input["row"];
            let row = Candle::new(
                BarTime::Daily(parse_daily_stamp("2026-01-01").expect("기준 날짜")),
                row_value["open"].as_f64().unwrap_or(0.0),
                row_value["high"].as_f64().unwrap_or(0.0),
                row_value["low"].as_f64().unwrap_or(0.0),
                row_value["close"].as_f64().unwrap_or(0.0),
                row_value["volume"].as_f64().unwrap_or(0.0),
            )?;
            let pattern = RetestPattern {
                direction: if input["pattern"]["direction"].as_str() == Some("down") {
                    Direction::Down
                } else {
                    Direction::Up
                },
                atr14_previous: input["pattern"]["atr14Previous"].as_f64().unwrap_or(0.0),
                retested: input["pattern"]["retested"].as_bool().unwrap_or(false),
            };
            let displayed = Displayed {
                boundary: input["displayed"]["boundary"].as_f64().unwrap_or(0.0),
                trigger_price: input["displayed"]["triggerPrice"].as_f64().unwrap_or(0.0),
                invalidation_price: input["displayed"]["invalidationPrice"]
                    .as_f64()
                    .unwrap_or(0.0),
            };
            let result = retest_event(pattern, &row, displayed).map(|result| match result {
                Retest::Failed => Value::String("failed".into()),
                Retest::Retested => Value::String("retested".into()),
            });
            Ok(Some(result.unwrap_or(Value::Null)))
        }
        other => panic!("알 수 없는 사례 종류: {other}"),
    }
}

#[test]
fn python_baselines_are_identical_and_match_native() {
    let first = baseline(1);
    let second = baseline(2);
    assert_eq!(first, second, "원본 두 회 기록이 바이트 단위로 같아야 한다");
    let mut total = 0usize;
    let mut compared = 0usize;
    let mut failures = Vec::new();
    for line in first.lines() {
        total += 1;
        let case: Value = serde_json::from_str(line).expect("사례 JSON");
        let id = case["id"].as_str().unwrap_or("");
        let first_run = run_case(&case);
        let second_run = run_case(&case);
        if first_run != second_run {
            failures.push(format!("{id}: 네이티브 두 회 계산이 다르다"));
            continue;
        }
        if let Some(expected_error) = case.get("error") {
            match &first_run {
                Err(error) if error_matches(error, expected_error) => compared += 1,
                Err(error) => failures.push(format!("{id}: 오류 {error:?} != {expected_error}")),
                Ok(value) => failures.push(format!("{id}: 오류가 필요한데 값 {value:?}")),
            }
            continue;
        }
        let expected: Value = case.get("expected").cloned().unwrap_or(Value::Null);
        match first_run {
            Ok(Some(value)) => {
                if !same_json(&value, &expected) {
                    failures.push(format!(
                        "{id}: 값 불일치\n native={value}\n python={expected}"
                    ));
                    continue;
                }
                if case["kind"] == "analyze" {
                    let expected_text = case["expected_text"].as_str().unwrap_or("");
                    let text = dumps(&value, Layout::Body).expect("JSON 텍스트");
                    if text != expected_text {
                        failures.push(format!("{id}: 분석 JSON 텍스트 불일치\n native={text}\n python={expected_text}"));
                        continue;
                    }
                }
                compared += 1;
            }
            Ok(None) => failures.push(format!("{id}: 값이 필요하다")),
            Err(error) => failures.push(format!("{id}: 예상 밖 오류 {error:?}")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} / {} 사례 통과, 실패 {}건:\n{}",
        compared,
        total,
        failures.len(),
        failures.join("\n---\n")
    );
    println!("{compared}/{total} 사례 통과");
}
