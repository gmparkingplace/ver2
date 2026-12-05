//! 원본 Python 두 회 기록과 네이티브 공통 관문을 대조한다.
//! Python은 검산 자료를 만드는 데만 쓰고 제품 경로가 아니다.
use chart_json_compat::{dumps, Layout};
use chart_pattern_engine::{BarTime, Candle, JsonParams, Timeframe};
use chart_pattern_profiles::{parameters, rule_version, run, Thresholds};
use serde_json::{json, Map, Value};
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

fn thresholds_json(config: &Thresholds) -> Value {
    let mut structure = Map::new();
    structure.insert("tolerance".into(), json!(config.structure.tolerance));
    structure.insert("neckline".into(), json!(config.structure.neckline));
    structure.insert("min_sep".into(), json!(config.structure.min_sep));
    structure.insert("max_bars".into(), json!(config.structure.max_bars));
    structure.insert("head_atr".into(), json!(config.structure.head_atr));
    structure.insert("confirm_bars".into(), json!(config.structure.confirm_bars));
    let mut object = Map::new();
    object.insert("version".into(), json!(config.version));
    object.insert("fit_atr".into(), json!(config.fit_atr));
    object.insert("containment".into(), json!(config.containment));
    object.insert("flat_slope".into(), json!(config.flat_slope));
    object.insert("trend_slope".into(), json!(config.trend_slope));
    object.insert("triangle_contacts".into(), json!(config.triangle_contacts));
    object.insert("triangle_min".into(), json!(config.triangle_min));
    object.insert("convergence".into(), json!(config.convergence));
    object.insert("pole_atr".into(), json!(config.pole_atr));
    object.insert("flag_slope".into(), json!(config.flag_slope));
    object.insert("parallel_atr".into(), json!(config.parallel_atr));
    object.insert("retracement".into(), json!(config.retracement));
    object.insert("flag_max".into(), json!(config.flag_max));
    object.insert("max_outside_run".into(), json!(config.max_outside_run));
    object.insert("structure".into(), Value::Object(structure));
    Value::Object(object)
}

/// 검산 분석기. 가족 기하 대신 `compute`가 받은 값과 설정을 그대로 드러낸다.
fn probe(
    rows: &[Candle],
    symbol: &str,
    timeframe: Timeframe,
    cutoff: Option<BarTime>,
    provisional: bool,
    config: &Thresholds,
    rule: &str,
) -> Value {
    let timeline = rows
        .iter()
        .map(|row| {
            let mut entry = Map::new();
            entry.insert("barTime".into(), row.time.to_value());
            entry.insert("open".into(), Value::Number(row.open.clone()));
            entry.insert("high".into(), Value::Number(row.high.clone()));
            entry.insert("low".into(), Value::Number(row.low.clone()));
            entry.insert("close".into(), Value::Number(row.close.clone()));
            entry.insert("volume".into(), Value::Number(row.volume.clone()));
            entry.insert("segmentRows".into(), Value::from(rows.len()));
            entry.insert(
                "cutoff".into(),
                cutoff.map_or(Value::Null, BarTime::to_value),
            );
            entry.insert("provisional".into(), Value::Bool(provisional));
            Value::Object(entry)
        })
        .collect();
    let mut object = Map::new();
    object.insert("symbol".into(), Value::String(symbol.into()));
    object.insert("timeframe".into(), Value::String(timeframe.as_str().into()));
    object.insert("ruleVersion".into(), Value::String(rule.into()));
    object.insert("levels".into(), Value::Object(Map::new()));
    object.insert("configId".into(), Value::String(rule.into()));
    object.insert(
        "confirmedThrough".into(),
        cutoff.map_or(Value::Null, BarTime::to_value),
    );
    object.insert("config".into(), thresholds_json(config));
    object.insert("timeline".into(), Value::Array(timeline));
    object.insert("events".into(), Value::Array(Vec::new()));
    Value::Object(object)
}

/// 기준선에 적힌 원본 예외 문구를 **그대로** 돌려준다. 정규화하지 않는다.
///
/// 원본 `type`은 기준선이 알려진 네 종류인지만 확인한다. 문구를 안정 코드로
/// 바꾸지 않으므로 `KeyError`의 작은따옴표, CPython 날짜 메시지, 비객체 봉의
/// `TypeError` 문구가 모두 글자 단위로 비교된다.
fn expected_error(expected: &Value) -> String {
    let kind = expected["type"].as_str().unwrap_or("");
    assert!(
        matches!(
            kind,
            "ValueError" | "KeyError" | "TypeError" | "RuntimeError"
        ),
        "기준선에 알 수 없는 오류 종류가 있다: {kind}"
    );
    expected["message"]
        .as_str()
        .unwrap_or_else(|| panic!("기준선 {kind} 사례에 message가 없다: {expected}"))
        .to_string()
}

fn run_case(case: &Value) -> Result<Value, String> {
    let kind = case["kind"].as_str().unwrap_or("");
    let input = &case["input"];
    match kind {
        "parameters" => Ok(thresholds_json(parameters(
            input["profile"].as_str().unwrap_or(""),
        )?)),
        "rule_version" => Ok(Value::String(rule_version(
            input["family"].as_str().unwrap_or(""),
            input["timeframe"].as_str().unwrap_or(""),
            input["profile"].as_str().unwrap_or(""),
        )?)),
        "shared" => {
            let fail = input["fail"].as_bool().unwrap_or(false);
            let family = input["family"].as_str().unwrap_or("");
            run(
                &input["candles"],
                JsonParams {
                    symbol: input["symbol"].as_str().unwrap_or(""),
                    timeframe: input["timeframe"].as_str().unwrap_or(""),
                    confirmed_through: input.get("cutoff"),
                    provisional: input["provisional"].as_bool().unwrap_or(false),
                    levels: input.get("levels"),
                    profile: input["profile"].as_str().unwrap_or(""),
                },
                family,
                |rows, symbol, timeframe, cutoff, provisional, config, rule| {
                    if fail {
                        return Err("probe-failure".into());
                    }
                    Ok(probe(
                        rows,
                        symbol,
                        timeframe,
                        cutoff,
                        provisional,
                        config,
                        rule,
                    ))
                },
            )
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
        if line.trim().is_empty() {
            continue;
        }
        let case: Value = serde_json::from_str(line).expect("사례 JSON");
        let id = case["id"].as_str().unwrap_or("");
        let first_run = run_case(&case);
        let second_run = run_case(&case);
        if first_run != second_run {
            failures.push(format!("{id}: 네이티브 두 회 계산이 다르다"));
            continue;
        }
        if let Some(error_value) = case.get("error") {
            let expected = expected_error(error_value);
            match &first_run {
                Err(error) if *error == expected => compared += 1,
                Err(error) => failures.push(format!("{id}: 오류 {error:?} != {expected:?}")),
                Ok(value) => failures.push(format!("{id}: 오류가 필요한데 값 {value:?}")),
            }
            continue;
        }
        let expected: Value = case.get("expected").cloned().unwrap_or(Value::Null);
        match first_run {
            Ok(value) => {
                if !same_json(&value, &expected) {
                    failures.push(format!(
                        "{id}: 값 불일치\n native={value}\n python={expected}"
                    ));
                    continue;
                }
                // `parameters`는 Rust가 계수 필드를 f64로 두므로 Python의
                // `pole_atr=3`(int) 표기와 텍스트가 다르다. 값 비교로 확인한다.
                if case["kind"] == "parameters" {
                    compared += 1;
                    continue;
                }
                if let Some(expected_text) = case["expected_text"].as_str() {
                    let text = dumps(&value, Layout::Body).expect("JSON 텍스트");
                    if text != expected_text {
                        failures.push(format!(
                            "{id}: JSON 텍스트 불일치\n native={text}\n python={expected_text}"
                        ));
                        continue;
                    }
                }
                compared += 1;
            }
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
