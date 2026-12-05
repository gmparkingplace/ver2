//! 합성 자료로 검증한 지표·맥락·병합·차트 순수 계산. 파일·공급처 접근은 없다.
#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// 기존 생산기에서 요구하는 봉 구조. 계산 자체는 기존 소스를 그대로 포함한다.
pub struct Bar {
    pub time: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}
#[allow(dead_code)]
mod existing {
    include!(concat!(env!("OUT_DIR"), "/producer.rs"));
}

pub mod candles;
pub mod chart;
pub mod context;
pub mod indicators;

/// 검증 수송: 실수의 모든 비트를 보존하며 정수와 실수를 구분한다.
pub fn float(v: f64) -> Value {
    // NaN의 부호·페이로드는 pandas 의미가 아니므로 한 종류의 결측으로 표시한다.
    json!({"$float": if v.is_nan() { "nan".into() } else { format!("{:016x}", v.to_bits()) }})
}
pub fn floats(v: &[f64]) -> Value {
    Value::Array(v.iter().map(|v| float(*v)).collect())
}
pub fn number(v: &Value) -> Result<f64, String> {
    if let Some(s) = v.get("$float").and_then(Value::as_str) {
        return if s == "nan" {
            Ok(f64::NAN)
        } else {
            u64::from_str_radix(s, 16)
                .map(f64::from_bits)
                .map_err(|e| e.to_string())
        };
    }
    v.as_f64().ok_or_else(|| "수치가 필요합니다".into())
}
pub fn numbers(v: &Value) -> Result<Vec<f64>, String> {
    v.as_array()
        .ok_or("수치 배열이 필요합니다")?
        .iter()
        .map(number)
        .collect()
}
pub(crate) fn window(v: &Value) -> Result<usize, String> {
    let n = v.as_u64().ok_or("창은 양의 정수여야 합니다")? as usize;
    if n == 0 {
        return Err("창은 양의 정수여야 합니다".into());
    }
    Ok(n)
}
pub(crate) fn same_len(a: &[f64], b: &[f64]) -> Result<(), String> {
    if a.len() == b.len() {
        Ok(())
    } else {
        Err("입력 길이가 다릅니다".into())
    }
}
/// pandas의 수치 준비 단계는 무한수를 결측으로 바꾼다. 기존 계산은 수정하지 않는다.
pub(crate) fn mean(v: &[f64], w: usize) -> Vec<f64> {
    existing::mean(
        &v.iter()
            .map(|x| if x.is_infinite() { f64::NAN } else { *x })
            .collect::<Vec<_>>(),
        w,
    )
}
pub(crate) fn np_round(x: f64, n: i32) -> f64 {
    let factor = 10_f64.powi(n);
    (x * factor).round_ties_even() / factor
}
/// 명시적 합성 수송 입구. 실수는 `$float` 비트 표기, 정수·문자열·논리는 그대로다.
pub fn execute(v: &Value) -> Result<Value, String> {
    let op = v["op"].as_str().ok_or("op가 필요합니다")?;
    match op {
        "cross_up" | "cross_down" => Ok(json!(indicators::cross(
            &numbers(&v["a"])?,
            &numbers(&v["b"])?,
            op == "cross_up"
        )?)),
        "adx" => Ok(floats(&indicators::wilder_adx(
            &numbers(&v["high"])?,
            &numbers(&v["low"])?,
            &numbers(&v["close"])?,
            window(&v["w"])?,
        )?)),
        "trend" => Ok(json!(context::trend(&numbers(&v["close"])?))),
        "cumret" => Ok(floats(&context::cumret(
            &numbers(&v["close"])?,
            v["w"].as_u64().ok_or("창이 필요합니다")? as usize,
        ))),
        "beta_corr" => {
            context::beta_corr_json(&numbers(&v["a"])?, &numbers(&v["b"])?, window(&v["w"])?)
        }
        "p5" | "p2" => indicators::table(v, op == "p5"),
        "svg_paths" => Ok(json!(chart::svg_paths(
            &numbers(&v["xs"])?,
            &v["ys"]
                .as_array()
                .ok_or("ys 배열 필요")?
                .iter()
                .map(|x| if x.is_null() {
                    Ok(None)
                } else {
                    number(x).map(Some)
                })
                .collect::<Result<Vec<_>, String>>()?
        ))),
        "chart" => chart::calculate(v),
        "merge" => candles::merge_json(v),
        "audit" => Ok(json!(candles::needs_audit(
            v.get("fullRefreshAt")
                .filter(|x| !x.is_null())
                .map(number)
                .transpose()?,
            number(&v["now"])?,
            v.get("reconcileAfter")
                .filter(|x| !x.is_null())
                .map(number)
                .transpose()?
        ))),
        "cache" => Ok(json!(candles::cache_hit(
            v.get("age")
                .filter(|x| !x.is_null())
                .map(number)
                .transpose()?,
            v["force"].as_bool().unwrap_or(false),
            v["audit"].as_bool().unwrap_or(false)
        ))),
        "pages" => candles::pages(v),
        "close_stamp" => Ok(json!(indicators::close_stamp(
            v["date"].as_str().ok_or("날짜 필요")?,
            v["tz"].as_str().ok_or("시간대 필요")?
        )?)),
        _ => Err(format!("지원하지 않는 계산: {op}")),
    }
}
