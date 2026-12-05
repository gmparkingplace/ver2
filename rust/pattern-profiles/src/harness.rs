//! 세 계열이 공유하는 입구. 봉 검증, 일반·legacy·결측 구간 분할, 구간 결과
//! 병합을 여기서 한 번만 하고 가족 계산기에는 이미 검증된 구간만 넘긴다.
//!
//! 원본은 `flag_patterns.analyze`·`triangle_patterns.analyze`·
//! `structure_patterns.analyze`의 공통 앞부분과 `pattern_math.analyze_contiguous`
//! 병합부다. 가족별 기하·사건 계산은 `compute`가 맡는다.
use crate::original;
use crate::thresholds::{
    is_family, parameters, rule_name, version_for, Thresholds, UNSUPPORTED_TIMEFRAME,
};
use chart_pattern_engine::{decode_candles, decode_confirmed, split_segments, Error, Timeframe};
use serde_json::{Map, Value};

/// `compute`가 객체가 아닌 값을 돌려줬거나 `timeline`·`events`가 배열이 아닐 때.
/// 원본에는 없는 Rust 쪽 계약 검사다. 원본 가족 함수는 항상 사전을 돌려준다.
pub const INVALID_RESULT: &str = "invalid-segment-result";

/// 세 계열의 공통 분석 입구.
///
/// 원본 `analyze(candles, symbol, confirmed_through, provisional, levels, timeframe,
/// profile)`의 공통 부분과 같은 순서로 검사한다.
///
/// 1. `timeframe`이 `D`·분봉 집합 밖이면 `unsupported-pattern-timeframe`
/// 2. `family`가 `flag`·`triangle`·`structure`가 아니면 `unsupported-pattern-timeframe`
/// 3. `profile`이 `legacy`·`balanced`가 아니면 `unknown-pattern-profile`
/// 4. 봉 시각·순서·OHLCV, 확정 기준 시각
/// 5. 분봉 비레거시에서 결측 구간을 나누고 구간마다 `compute`를 호출한 뒤 병합
///
/// `levels`는 원본 세 계열이 읽지 않으므로 검사하지도 전달하지도 않는다.
/// `compute`에는 검증된 구간 봉, 종목, 주기, 구간 확정 시각, 구간 미확정 여부,
/// 감도, 규칙 문자열이 간다. 반환 객체의 `confirmedThrough`는 병합 뒤 호출자가
/// 준 원문 표기(예: 분봉 `123.0`)로 덮어쓴다.
///
/// 입력 오류는 원본 CPython 예외 문구를 그대로 돌려준다(예: `"'time'"`,
/// `"day 30 must be in range 1..28 for month 2 in year 2026"`,
/// `"'int' object is not subscriptable"`). 복원 근거는 `src/original.rs`다.
pub fn run(
    candles: &serde_json::Value,
    params: chart_pattern_engine::JsonParams<'_>,
    family: &str,
    mut compute: impl FnMut(
        &[chart_pattern_engine::Candle],
        &str,
        chart_pattern_engine::Timeframe,
        Option<chart_pattern_engine::BarTime>,
        bool,
        &Thresholds,
        &str,
    ) -> Result<serde_json::Value, String>,
) -> Result<serde_json::Value, String> {
    let timeframe =
        Timeframe::parse(params.timeframe).map_err(|_| UNSUPPORTED_TIMEFRAME.to_string())?;
    if !is_family(family) {
        return Err(UNSUPPORTED_TIMEFRAME.into());
    }
    let config = parameters(params.profile)?;
    let rule = rule_name(
        family,
        timeframe,
        version_for(timeframe, params.profile, config),
    );

    let Some(candle_values) = candles.as_array() else {
        // 원본은 최상위 값을 그대로 반복한다. 문구가 없으면(빈 문자열·빈 사전)
        // 원본은 정상 결과를 내지만 이 관문은 배열만 받으므로 계약 오류를 낸다.
        return Err(original::non_array_message(candles)
            .unwrap_or_else(|| Error::InvalidRow.code().to_string()));
    };
    let rows = decode_candles(candle_values, timeframe, params.symbol)
        .map_err(|error| error_text(error, candles, timeframe))?;
    let confirmed_through =
        decode_confirmed(params.confirmed_through, timeframe).map_err(error_text_value)?;
    if let Some(cutoff) = confirmed_through {
        if !rows.iter().any(|row| row.time == cutoff) {
            return Err(Error::InvalidConfirmedCutoff.code().into());
        }
    }
    let raw_confirmed = params
        .confirmed_through
        .filter(|value| !value.is_null())
        .cloned();

    let segments = split_segments(
        &rows,
        params.symbol,
        timeframe,
        confirmed_through,
        params.provisional,
        params.profile == "legacy",
    );
    let Some(segments) = segments else {
        let mut result = compute(
            &rows,
            params.symbol,
            timeframe,
            confirmed_through,
            params.provisional,
            config,
            &rule,
        )?;
        let object = result
            .as_object_mut()
            .ok_or_else(|| INVALID_RESULT.to_string())?;
        object.insert(
            "confirmedThrough".into(),
            raw_confirmed.unwrap_or(Value::Null),
        );
        return Ok(result);
    };

    let mut timeline = Vec::new();
    let mut events = Vec::new();
    let mut last = None;
    for segment in &segments.segments {
        let result = compute(
            &rows[segment.start..segment.end],
            params.symbol,
            timeframe,
            segment.cutoff,
            segment.provisional,
            config,
            &rule,
        )?;
        let object = result
            .as_object()
            .ok_or_else(|| INVALID_RESULT.to_string())?;
        let part_timeline = part_array(object, "timeline")?;
        let part_events = part_array(object, "events")?;
        timeline.extend(part_timeline.iter().cloned());
        events.extend(part_events.iter().cloned());
        last = Some(result);
    }
    let mut result = last.ok_or_else(|| INVALID_RESULT.to_string())?;
    let object = result
        .as_object_mut()
        .ok_or_else(|| INVALID_RESULT.to_string())?;
    object.insert(
        "confirmedThrough".into(),
        raw_confirmed.unwrap_or(Value::Null),
    );
    object.insert("timeline".into(), Value::Array(timeline));
    object.insert("events".into(), Value::Array(events));
    object.insert("segmentCount".into(), Value::from(segments.segments.len()));
    object.insert(
        "dataWarnings".into(),
        Value::Array(
            segments
                .warnings
                .iter()
                .map(|warning| warning.to_json())
                .collect(),
        ),
    );
    Ok(result)
}

/// 원본이 `result['timeline']`·`result['events']`를 그대로 `extend`하는 자리.
/// 없는 키는 Rust 쪽 계약 오류다. 원본 가족 함수는 이 두 키를 항상 돌려주므로
/// 원본 대응 예외가 없다.
fn part_array<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a Vec<Value>, String> {
    match object.get(key) {
        None => Err(format!("missing-field:{key}")),
        Some(Value::Array(values)) => Ok(values),
        Some(_) => Err(INVALID_RESULT.into()),
    }
}

/// 봉 입력 오류를 원본 CPython 예외 문구로 옮긴다.
///
/// 원본 `pattern_math.validated`는 봉마다 `row['time']`을 먼저 읽고, 일봉이면
/// `date.fromisoformat` 표기와 순서를 본다. 그 자리에서 나는 `KeyError`·
/// `TypeError`·CPython 날짜 `ValueError`와 안정 `ValueError` 판정을 [original]이
/// 되살린다. 복원할 수 없을 때만 엔진 코드로 되돌린다.
fn error_text(error: Error, candles: &Value, timeframe: Timeframe) -> String {
    original::message(&error, candles, timeframe).unwrap_or_else(|| error.code().to_string())
}

/// `confirmed_through` 해석 오류. 원본 문구는 모두 안정 코드다.
fn error_text_value(error: Error) -> String {
    error.code().to_string()
}
