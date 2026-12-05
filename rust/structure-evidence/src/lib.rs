//! 확정 일봉만 순서대로 평가하는 구조 근거 v2. 시계·파일·DB·네트워크를 읽지 않는다.
#![forbid(unsafe_code)]
mod evidence;
mod geometry;
mod lifecycle;
mod original;
mod profiles;

pub use chart_pattern_engine::JsonParams;
pub use evidence::{describe, REASONS};
pub use profiles::{config_id, parameters, rule_version, PROFILES, RULE_VERSION};
use serde_json::{json, Value};

/// 게시·비동기 계산기에 주입 가능한 단일 입구. `provisional`·`levels`는 원본 v2에 없다.
/// 자료 개정과 조정 정책을 지정하려면 [`analyze_with_context`]를 사용한다.
pub fn analyze(candles: &Value, params: JsonParams<'_>) -> Result<Value, String> {
    analyze_with_context(candles, params, None, "provider-adjusted")
}

/// 원본 v2의 모든 인수를 보존하는 입구. `data_revision`은 사건 해시에는 넣지 않는다.
pub fn analyze_with_context(
    candles: &Value,
    params: JsonParams<'_>,
    data_revision: Option<&Value>,
    adjustment_policy: &str,
) -> Result<Value, String> {
    if params.timeframe != "D" {
        return Err("unsupported-structure-evidence-timeframe".into());
    }
    let cfg = parameters(params.profile)?;
    let cid = config_id(params.profile)?;
    // 공통 봉 검증만 재사용한다. 가족별 balanced·legacy 프로필은 참조하지 않는다.
    let raw = if candles.as_str() == Some("") || candles.as_object().is_some_and(|x| x.is_empty()) {
        json!([])
    } else {
        candles.clone()
    };
    let timeframe = chart_pattern_engine::Timeframe::D;
    let values = raw
        .as_array()
        .ok_or_else(|| original::non_array_message(&raw).unwrap_or_else(|| "invalid-row".into()))?;
    let rows = chart_pattern_engine::decode_candles(values, timeframe, params.symbol)
        .map_err(|e| original::message(&e, &raw, timeframe).unwrap_or_else(|| e.code().into()))?;
    let cutoff = chart_pattern_engine::decode_confirmed(params.confirmed_through, timeframe)
        .map_err(|e| e.code().to_string())?;
    if cutoff.is_some_and(|cutoff| !rows.iter().any(|r| r.time == cutoff)) {
        return Err("invalid-confirmed-cutoff".into());
    }
    lifecycle::analyze(
        values,
        &rows,
        &params,
        cfg,
        &cid,
        data_revision.cloned().unwrap_or(Value::Null),
        adjustment_policy,
    )
}

fn f(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}
fn sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let (mut total, mut correction) = (0.0_f64, 0.0_f64);
    for value in values {
        let next = total + value;
        correction += if total.abs() >= value.abs() {
            (total - next) + value
        } else {
            (value - next) + total
        };
        total = next;
    }
    if correction != 0.0 && correction.is_finite() {
        total += correction;
    }
    total
}
