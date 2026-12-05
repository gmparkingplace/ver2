//! 8a 스크리너 모델 — 원본 `results/dashboard/screener-model.js` 이식(표시 판정 전용).
//!
//! 네트워크·난수·개인정보 없음. 원본 JS를 그대로 옮긴 것이며 새 계산·추정을 하지 않는다.
//! 전략 판정(`evaluateEntry`)은 호출자가 넘긴다(원본도 차트 진입 평가 함수를 주입받는다).
//! 계약은 `verification/original-screener-model.json`(원본 모듈 Node 2회)과
//! `verification/expected-screener-model.json`(이 모듈)의 0 비교로 고정한다.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

pub const MODEL_VERSION: &str = "SCREENER-2026-12-02";
const PRICE_ROUNDING: f64 = 1e-4;
const STRATEGY_FILTERS: [&str; 5] = ["any", "candidate", "wait", "avoid", "chase"];
const STRATEGY_CODES: [&str; 4] = ["candidate", "wait", "avoid", "chase"];
const SORT_KEYS: [&str; 4] = ["symbol", "close", "volumeRatio", "basis"];

fn object(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value.and_then(Value::as_object)
}
fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|text| !text.is_empty())
}
fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|value| value.is_finite())
}
fn positive(value: Option<&Value>) -> Option<f64> {
    finite(value).filter(|value| *value > 0.0)
}
fn has_key(map: &Map<String, Value>, key: &str) -> bool {
    map.contains_key(key)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 30,
    }
}

/// `dayValue` — YYYY-MM-DD 달력 날짜 검증.
fn day_value(value: Option<&Value>) -> Option<String> {
    let value = text(value)?;
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = value.get(0..4)?.parse().ok()?;
    let month: i64 = value.get(5..7)?.parse().ok()?;
    let day: i64 = value.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    Some(value.to_owned())
}

/// JS `String(Number(value.toPrecision(8)))`.
pub fn number_text(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let rounded: f64 = format!("{value:.7e}").parse().unwrap_or(value);
    js_number_text(rounded)
}

/// JS `String(Number)` — 정수는 소수점 없이, 그 외 최단 표현.
pub fn js_number_text(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    serde_json::Number::from_f64(value)
        .map(|number| number.to_string())
        .unwrap_or_else(|| "null".to_owned())
}

fn js_number(value: f64) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    if value == 0.0 {
        return json!(0);
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return json!(value as i64);
    }
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn copy_object(value: &Value) -> Value {
    value.clone()
}

/// `canonical` — 객체는 키 정렬, 배열은 순서 유지.
fn canonical(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(key.as_str()).unwrap_or_else(|_| "\"\"".to_owned()),
                        canonical(&map[*key])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Null => "null".to_owned(),
        Value::String(text) => serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned()),
        Value::Number(number) => {
            if let Some(value) = number.as_f64() {
                js_number_text(value)
            } else {
                number.to_string()
            }
        }
        Value::Bool(value) => value.to_string(),
    }
}

fn revision_of(frame: &Map<String, Value>, review_frame: &Value) -> String {
    if let Some(revision) = text(frame.get("dataRevision")) {
        return revision.to_owned();
    }
    let input = canonical(&json!({
        "candles": review_frame.get("candles"),
        "state": review_frame.get("state"),
        "lines": review_frame.get("lines"),
        "marks": review_frame.get("marks"),
    }));
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for unit in input.encode_utf16() {
        hash = (hash ^ u64::from(unit)).wrapping_mul(0x100_0000_01b3);
    }
    format!("screener-fnv1a64:{hash:016x}")
}

/// `MODEL.settings(source)` — 차트 상태에서 스크리너가 쓰는 설정만 복사.
pub fn settings(source: Option<&Value>) -> Value {
    let source = object(source).cloned().unwrap_or_default();
    let family = if text(source.get("entryFamily")) == Some("low") { "low" } else { "legacy" };
    let low_selected = source
        .get("lowStrategies")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| json!(["R", "H"]).as_array().cloned().unwrap_or_default());
    let selected = source
        .get("entryStrategies")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| json!(["F"]).as_array().cloned().unwrap_or_default());
    let mode = if text(source.get("entryMode")) == Some("any") { "any" } else { "all" };
    let max_atr = positive(source.get("entryMaxAtr")).unwrap_or(0.5);
    json!({
        "family": family,
        "lowSelected": low_selected,
        "selected": selected,
        "mode": mode,
        "maxAtr": max_atr,
    })
}

fn normalized_settings(input: Option<&Value>) -> Value {
    let Some(map) = object(input) else {
        return settings(None);
    };
    if ["family", "selected", "lowSelected", "mode", "maxAtr"].iter().any(|key| has_key(map, key)) {
        let family = if text(map.get("family")) == Some("low") { "low" } else { "legacy" };
        let low_selected = map
            .get("lowSelected")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_else(|| json!(["R", "H"]).as_array().cloned().unwrap_or_default());
        let selected = map
            .get("selected")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_else(|| json!(["F"]).as_array().cloned().unwrap_or_default());
        let mode = if text(map.get("mode")) == Some("any") { "any" } else { "all" };
        let max_atr = positive(map.get("maxAtr")).unwrap_or(0.5);
        return json!({
            "family": family, "lowSelected": low_selected, "selected": selected,
            "mode": mode, "maxAtr": max_atr,
        });
    }
    settings(Some(&Value::Object(map.clone())))
}

fn settings_id_of(settings: &Value) -> String {
    let family = text(settings.get("family")).unwrap_or("legacy");
    let allowed: Vec<&str> = if family == "low" { vec!["R", "H"] } else { vec!["A", "B", "C", "F"] };
    let source = if family == "low" { "lowSelected" } else { "selected" };
    let mut selected: Vec<String> = settings
        .get(source)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| allowed.contains(id))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    selected.sort();
    selected.dedup();
    let mode = if family == "low" { "any" } else { text(settings.get("mode")).unwrap_or("all") };
    let max_atr = settings.get("maxAtr").cloned().unwrap_or(json!(0.5));
    canonical(&json!([family, selected, mode, max_atr]))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filters {
    pub trend: bool,
    pub volume_min: Option<f64>,
    pub strategy: String,
}

fn normalized_filters(input: Option<&Value>) -> Result<Filters, String> {
    let Some(value) = input.filter(|value| !value.is_null()) else {
        return Err("화면의 검색 조건이 없어 판정하지 않습니다.".to_owned());
    };
    let Some(map) = object(Some(value)) else {
        return Err("화면의 검색 조건 형식이 올바르지 않아 판정하지 않습니다.".to_owned());
    };
    let trend_value = map.get("trend");
    if trend_value.is_some_and(|value| !value.is_null() && !value.is_boolean()) {
        return Err("화면의 추세 조건 값이 Boolean이 아니어서 판정하지 않습니다.".to_owned());
    }
    let volume_min = match map.get("volumeMin") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            finite(Some(value)).ok_or_else(|| {
                "화면의 거래량 기준이 숫자가 아니어서 판정하지 않습니다.".to_owned()
            })?,
        ),
    };
    let strategy = match map.get("strategy") {
        None | Some(Value::Null) => "any".to_owned(),
        Some(value) => {
            let text_value = value.as_str().unwrap_or("");
            if !STRATEGY_FILTERS.contains(&text_value) {
                return Err("화면의 전략 조건 값이 올바르지 않아 판정하지 않습니다.".to_owned());
            }
            text_value.to_owned()
        }
    };
    Ok(Filters {
        trend: map.get("trend").and_then(Value::as_bool).unwrap_or(false),
        volume_min,
        strategy,
    })
}

fn validate_candles(candles: Option<&Value>) -> Option<(&'static str, String)> {
    let Some(candles) = candles.and_then(Value::as_array).filter(|items| !items.is_empty()) else {
        return Some(("frame-missing", "일봉 자료가 없어 판정하지 않습니다.".to_owned()));
    };
    let mut previous: Option<String> = None;
    for candle in candles {
        let Some(map) = object(Some(candle)) else {
            return Some(("candles-invalid", "일봉 형식이 올바르지 않아 판정하지 않습니다.".to_owned()));
        };
        let Some(stamp) = day_value(map.get("time")) else {
            return Some(("candles-invalid", "일봉 날짜가 YYYY-MM-DD 형식이 아니어서 판정하지 않습니다.".to_owned()));
        };
        if previous.as_ref().is_some_and(|previous| &stamp <= previous) {
            return Some(("candles-unsorted", "일봉이 시간 오름차순으로 정렬되어 있지 않아 판정하지 않습니다.".to_owned()));
        }
        for key in ["open", "high", "low", "close"] {
            if positive(map.get(key)).is_none() {
                return Some((
                    "candles-invalid",
                    format!("일봉 {key} 값이 양수가 아니어서 판정하지 않습니다."),
                ));
            }
        }
        let (high, low, open, close) = (
            map.get("high").and_then(Value::as_f64).unwrap_or(0.0),
            map.get("low").and_then(Value::as_f64).unwrap_or(0.0),
            map.get("open").and_then(Value::as_f64).unwrap_or(0.0),
            map.get("close").and_then(Value::as_f64).unwrap_or(0.0),
        );
        if !(high + PRICE_ROUNDING >= low
            && high + PRICE_ROUNDING >= open
            && high + PRICE_ROUNDING >= close
            && low - PRICE_ROUNDING <= open
            && low - PRICE_ROUNDING <= close)
        {
            return Some(("candles-invalid", "일봉 고가·저가와 시가·종가의 관계가 올바르지 않아 판정하지 않습니다.".to_owned()));
        }
        match map.get("volume").and_then(Value::as_i64) {
            Some(volume) if volume >= 0 => {}
            _ => {
                return Some(("candles-invalid", "일봉 거래량이 정수가 아니어서 판정하지 않습니다.".to_owned()));
            }
        }
        previous = Some(stamp);
    }
    None
}

fn line_value(lines: Option<&Value>, key: &str, time: &str) -> Option<f64> {
    lines
        .and_then(|lines| lines.get(key))
        .and_then(Value::as_array)
        .and_then(|points| {
            points.iter().find_map(|point| {
                let map = object(Some(point))?;
                if text(map.get("time")) == Some(time) {
                    finite(map.get("value"))
                } else {
                    None
                }
            })
        })
}

#[derive(Clone, Debug, PartialEq)]
pub struct VolumeStats {
    pub ratio: Option<f64>,
    pub code: Option<&'static str>,
    pub message: Option<String>,
}

/// `volumeStats` — 확정 봉 제외 직전 20개 저장 일봉 평균.
pub fn volume_stats(candles: Option<&Value>, index: i64) -> VolumeStats {
    let Some(candles) = candles.and_then(Value::as_array) else {
        return VolumeStats { ratio: None, code: Some("volume-history-missing"), message: Some("확정 봉 위치를 확인할 수 없어 거래량 배수를 계산하지 않습니다.".to_owned()) };
    };
    if index < 0 {
        return VolumeStats { ratio: None, code: Some("volume-history-missing"), message: Some("확정 봉 위치를 확인할 수 없어 거래량 배수를 계산하지 않습니다.".to_owned()) };
    }
    if index < 20 {
        return VolumeStats { ratio: None, code: Some("volume-history-missing"), message: Some("확정일 이전 저장 일봉이 20개 미만이라 거래량 배수를 계산하지 않습니다.".to_owned()) };
    }
    let basis = candles.get(index as usize).cloned().unwrap_or(Value::Null);
    let basis_volume = basis.get("volume").and_then(Value::as_i64);
    match basis_volume {
        Some(volume) if volume > 0 => {}
        _ => {
            return VolumeStats { ratio: None, code: Some("volume-zero"), message: Some("확정일 거래량이 0이거나 정수가 아니에요. 누락으로 보고 배수를 계산하지 않습니다.".to_owned()) };
        }
    }
    let mut sum: f64 = 0.0;
    for offset in 1..=20 {
        let position = index as usize - offset;
        let volume = candles
            .get(position)
            .and_then(|candle| candle.get("volume"))
            .and_then(Value::as_i64);
        match volume {
            Some(volume) if volume > 0 => sum += volume as f64,
            _ => {
                return VolumeStats {
                    ratio: None,
                    code: Some("volume-zero"),
                    message: Some(format!("직전 {offset}번째 저장 일봉의 거래량이 0이거나 정수가 아니에요. 누락으로 보고 배수를 계산하지 않습니다.")),
                };
            }
        }
    }
    let average = sum / 20.0;
    if !average.is_finite() || average <= 0.0 {
        return VolumeStats { ratio: None, code: Some("volume-history-missing"), message: Some("직전 20개 저장 일봉의 평균 거래량이 양수가 아니어서 배수를 계산하지 않습니다.".to_owned()) };
    }
    let ratio = basis_volume.unwrap_or(0) as f64 / average;
    if !ratio.is_finite() || ratio < 0.0 {
        return VolumeStats { ratio: None, code: Some("volume-history-missing"), message: Some("거래량 배수를 유한한 값으로 계산하지 못했습니다.".to_owned()) };
    }
    VolumeStats { ratio: Some(ratio), code: None, message: None }
}

fn make_review_frame(frame: &Map<String, Value>, symbol: &str, candles: &[Value], basis_index: usize) -> Value {
    let allowed: BTreeMap<String, ()> = candles
        .iter()
        .take(basis_index + 1)
        .filter_map(|candle| candle.get("time").and_then(Value::as_str).map(|time| (time.to_owned(), ())))
        .collect();
    let mut lines = Map::new();
    for key in ["sma20", "sma60"] {
        let list = frame
            .get("lines")
            .and_then(|lines| lines.get(key))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let filtered: Vec<Value> = list
            .iter()
            .filter(|point| {
                object(Some(point))
                    .and_then(|map| text(map.get("time")))
                    .is_some_and(|time| allowed.contains_key(time))
            })
            .cloned()
            .collect();
        lines.insert(key.to_owned(), Value::Array(filtered));
    }
    let mut marks = Map::new();
    for key in ["A", "B", "C", "F"] {
        let list = frame
            .get("marks")
            .and_then(|marks| marks.get(key))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let filtered: Vec<Value> = list
            .iter()
            .filter(|mark| {
                object(Some(mark))
                    .and_then(|map| text(map.get("time")))
                    .is_some_and(|time| allowed.contains_key(time))
            })
            .cloned()
            .collect();
        marks.insert(key.to_owned(), Value::Array(filtered));
    }
    let state: Vec<Value> = frame
        .get("state")
        .and_then(Value::as_array)
        .map(|values| values.iter().take(basis_index + 1).map(copy_object).collect())
        .unwrap_or_default();
    let candles_trimmed: Vec<Value> = candles.iter().take(basis_index + 1).cloned().collect();
    json!({
        "symbol": symbol,
        "tf": "D",
        "candles": candles_trimmed,
        "state": state,
        "lines": Value::Object(lines),
        "marks": Value::Object(marks),
        "source": frame.get("source").cloned().unwrap_or(Value::Null),
        "fetchedAt": text(frame.get("fetchedAt")),
        "lastConfirmedTime": frame.get("lastConfirmedTime").cloned().unwrap_or(Value::Null),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct EntryContext {
    pub family: String,
    pub low_selected: Vec<String>,
    pub selected: Vec<String>,
    pub mode: String,
    pub max_atr: f64,
    pub frame: Value,
    pub index: i64,
    pub symbol: String,
    pub now: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EntryDecision {
    pub code: String,
    pub label: Option<String>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum StrategyOutcome {
    Ok { code: String, label: Option<String>, reason: Option<String> },
    Pending { pending_code: &'static str, code: Option<String>, label: Option<String>, reason: Option<String> },
}

fn evaluate_strategy<F>(evaluate_entry: &mut F, context: EntryContext) -> StrategyOutcome
where
    F: FnMut(EntryContext) -> Option<EntryDecision>,
{
    let unavailable = || StrategyOutcome::Pending {
        pending_code: "strategy-unavailable",
        code: None,
        label: None,
        reason: None,
    };
    let Some(decision) = evaluate_entry(context) else {
        return unavailable();
    };
    if decision.code == "blocked" {
        return StrategyOutcome::Pending {
            pending_code: "strategy-blocked",
            code: Some(decision.code),
            label: decision.label,
            reason: decision.reason,
        };
    }
    if !STRATEGY_CODES.contains(&decision.code.as_str()) {
        return StrategyOutcome::Pending {
            pending_code: "strategy-unavailable",
            code: Some(decision.code),
            label: decision.label,
            reason: decision.reason,
        };
    }
    StrategyOutcome::Ok {
        code: decision.code,
        label: decision.label,
        reason: decision.reason,
    }
}

/// 원본 `Object.keys(out)` 순서(decisionIdentity 유무에 따라 다름).
pub fn output_keys(has_identity: bool) -> Vec<&'static str> {
    let mut keys = vec![
        "symbol", "name", "kind", "status", "statusLabel", "rowStatus", "rowReason", "reason",
        "reasons", "reasonCode", "basis", "expectedDate", "source", "fetchedAt", "close", "sma20",
        "sma60", "volumeRatio", "strategyCode", "strategyLabel", "reviewFrame", "reviewReady",
        "dataRevision", "settingsId", "conditions", "decisionIdentity",
    ];
    if !has_identity {
        keys.pop();
    }
    keys
}

/// 원본 `evaluate(input)`. `now`는 원본과 같은 epoch 밀리초.
pub fn evaluate<F>(
    asset: Option<&Value>,
    row: Option<&Value>,
    filters: Option<&Value>,
    settings_input: Option<&Value>,
    evaluate_entry: &mut F,
    now: Option<f64>,
) -> Value
where
    F: FnMut(EntryContext) -> Option<EntryDecision>,
{
    let asset_map = object(asset).cloned().unwrap_or_default();
    let row_map = object(row).cloned().unwrap_or_default();
    let frame_map = object(row_map.get("frame"));
    let expected_date = text(row_map.get("expectedDate")).map(str::to_owned);
    let frame_source = frame_map.and_then(|frame| text(frame.get("source"))).map(str::to_owned);
    let symbol = text(asset_map.get("symbol")).map(str::to_owned);
    let name = text(asset_map.get("name"))
        .or_else(|| text(row_map.get("name")))
        .or(symbol.as_deref())
        .unwrap_or("")
        .to_owned();
    let kind = text(asset_map.get("kind"))
        .or_else(|| text(row_map.get("kind")))
        .unwrap_or("stock")
        .to_owned();
    let settings_value = normalized_settings(settings_input);
    let filter_value = normalized_filters(filters);

    let mut out = Map::new();
    out.insert("symbol".into(), symbol.as_ref().map_or(Value::Null, |value| json!(value)));
    out.insert("name".into(), json!(name));
    out.insert("kind".into(), json!(kind));
    out.insert("status".into(), json!("pending"));
    out.insert("statusLabel".into(), json!("판단 보류"));
    out.insert("rowStatus".into(), text(row_map.get("status")).map_or(Value::Null, |value| json!(value)));
    out.insert("rowReason".into(), text(row_map.get("reason")).map_or(Value::Null, |value| json!(value)));
    out.insert("reason".into(), json!(""));
    out.insert("reasons".into(), json!([]));
    out.insert("reasonCode".into(), json!("frame-missing"));
    out.insert("basis".into(), Value::Null);
    out.insert("expectedDate".into(), expected_date.clone().map_or(Value::Null, |value| json!(value)));
    out.insert("source".into(), frame_source.clone().or_else(|| text(row_map.get("source")).map(str::to_owned)).map_or(Value::Null, |value| json!(value)));
    out.insert("fetchedAt".into(), frame_map.and_then(|frame| text(frame.get("fetchedAt"))).or_else(|| text(row_map.get("fetchedAt"))).map_or(Value::Null, |value| json!(value)));
    for key in ["close", "sma20", "sma60", "volumeRatio"] {
        out.insert(key.into(), Value::Null);
    }
    for key in ["strategyCode", "strategyLabel", "dataRevision", "settingsId"] {
        out.insert(key.into(), Value::Null);
    }
    out.insert("reviewFrame".into(), Value::Null);
    out.insert("reviewReady".into(), json!(false));
    let condition = || json!({"active": false, "state": "off", "reasonCode": Value::Null, "reason": Value::Null});
    out.insert("conditions".into(), json!({
        "trend": condition(),
        "volume": condition(),
        "strategy": condition(),
    }));

    fn pending(mut out: Map<String, Value>, code: &str, message: &str) -> Value {
        out.insert("status".into(), json!("pending"));
        out.insert("statusLabel".into(), json!("판단 보류"));
        out.insert("reasonCode".into(), json!(code));
        out.insert("reason".into(), json!(message));
        out.insert("reasons".into(), json!([message]));
        out.insert("reviewFrame".into(), Value::Null);
        out.insert("reviewReady".into(), json!(false));
        Value::Object(out)
    }

    let Some(symbol) = symbol else {
        return pending(out, "symbol-missing", "종목 코드를 확인할 수 없어 판정하지 않습니다.");
    };
    let Some(frame) = frame_map else {
        return pending(out, "frame-missing", "일봉 자료가 없어 판정하지 않습니다.");
    };
    if frame.get("symbol").is_some_and(|value| !value.is_null() && text(Some(value)) != Some(symbol.as_str())) {
        return pending(out, "symbol-mismatch", "일봉 종목 코드가 선택 종목과 달라 판정하지 않습니다.");
    }
    if text(row_map.get("symbol")) != Some(symbol.as_str()) {
        return pending(out, "symbol-mismatch", "목록의 종목 코드가 선택 종목과 달라 판정하지 않습니다.");
    }
    if frame.get("tf").is_some_and(|value| !value.is_null() && text(Some(value)) != Some("D")) {
        return pending(out, "timeframe-mismatch", "일봉이 아닌 자료여서 판정하지 않습니다.");
    }
    let candles_value = frame.get("candles").filter(|value| value.is_array()).cloned();
    let candles_vec = candles_value.as_ref().and_then(Value::as_array).cloned().unwrap_or_default();
    let data_issue = validate_candles(candles_value.as_ref());
    let mut basis_index: i64 = -1;
    let mut volume: Option<VolumeStats> = None;
    if data_issue.is_none() {
        if let Some(confirmed) = day_value(frame.get("lastConfirmedTime")) {
            if let Some(position) = candles_vec
                .iter()
                .position(|candle| text(candle.get("time")) == Some(confirmed.as_str()))
            {
                basis_index = position as i64;
                out.insert("basis".into(), json!(confirmed));
                out.insert("close".into(), positive(candles_vec[position].get("close")).map_or(Value::Null, js_number));
                out.insert("sma20".into(), line_value(frame.get("lines"), "sma20", &confirmed).map_or(Value::Null, js_number));
                out.insert("sma60".into(), line_value(frame.get("lines"), "sma60", &confirmed).map_or(Value::Null, js_number));
                let stats = volume_stats(Some(&Value::Array(candles_vec.clone())), basis_index);
                out.insert("volumeRatio".into(), stats.ratio.map_or(Value::Null, js_number));
                volume = Some(stats);
            }
        }
    }

    if text(row_map.get("status")) != Some("ready") {
        let status = text(row_map.get("status")).unwrap_or("상태 없음");
        let labels = [
            ("missing", "저장 일봉 없음"),
            ("calendar", "거래 달력 확인 불가"),
            ("cache-error", "저장 일봉 이상"),
            ("unsupported", "지원하지 않는 자료"),
            ("stale", "이전 저장값 또는 갱신 지연"),
            ("unconfirmed", "확정 대기"),
            ("ready", "확정 자료"),
        ];
        let label = labels.iter().find(|(key, _)| *key == status).map(|(_, value)| *value).unwrap_or(status);
        return pending(out, "row-not-ready", &format!("{label} 상태로 판정하지 않습니다."));
    }
    if row_map.get("stale").and_then(Value::as_bool) == Some(true)
        || frame.get("stale").and_then(Value::as_bool) == Some(true)
    {
        return pending(out, "row-stale", "이전 저장값 또는 지연 자료여서 판정하지 않습니다.");
    }
    if row_map.get("lastError").is_some_and(|value| !value.is_null())
        || frame.get("lastError").is_some_and(|value| !value.is_null())
    {
        return pending(out, "last-error", "최근 조회 오류가 남아 있어 판정하지 않습니다.");
    }
    if frame_source.as_deref() != Some("yfinance") {
        let source = out.get("source").and_then(Value::as_str).unwrap_or("공급처 없음").to_owned();
        return pending(out, "source-mismatch", &format!("일봉 공급처가 yfinance가 아니라서 판정하지 않습니다({source})."));
    }
    let Some(expected_date) = expected_date else {
        return pending(out, "expected-date-missing", "기대 기준일이 없어 확정 봉을 확인할 수 없습니다.");
    };
    if day_value(Some(&Value::String(expected_date.clone()))).is_none() {
        return pending(out, "expected-date-invalid", "기대 기준일이 일봉 날짜(YYYY-MM-DD) 형식이 아니어서 판정하지 않습니다.");
    }
    let last_confirmed = frame.get("lastConfirmedTime");
    if !last_confirmed.is_some_and(Value::is_string) {
        return pending(out, "confirmed-missing", "확정 일봉 시각이 없어 판정하지 않습니다.");
    }
    let Some(confirmed) = day_value(last_confirmed) else {
        return pending(out, "confirmed-invalid", "확정 일봉 시각이 일봉 날짜(YYYY-MM-DD) 형식이 아니어서 판정하지 않습니다.");
    };
    if let Some((code, message)) = data_issue {
        return pending(out, code, &message);
    }
    if basis_index < 0 {
        return pending(out, "confirmed-invalid", "확정 일봉 시각이 일봉 목록에 없어 판정하지 않습니다.");
    }
    if expected_date != confirmed {
        return pending(out, "date-mismatch", &format!("확정 봉 {confirmed}이 기대일 {expected_date}와 달라 판정하지 않습니다."));
    }
    let filters = match filter_value {
        Ok(filters) => filters,
        Err(message) => return pending(out, "filter-invalid", &message),
    };

    let review_frame = make_review_frame(frame, &symbol, &candles_vec, basis_index as usize);
    let data_revision = revision_of(frame, &review_frame);
    let settings_id = settings_id_of(&settings_value);
    let identity = json!({
        "symbol": symbol, "tf": "D", "source": frame_source,
        "basis": confirmed, "dataRevision": data_revision, "settingsId": settings_id,
    });
    let mut review_frame_value = review_frame.clone();
    if let Some(map) = review_frame_value.as_object_mut() {
        map.insert("decisionIdentity".into(), identity.clone());
        map.insert("dataRevision".into(), json!(data_revision));
        map.insert("settingsId".into(), json!(settings_id));
    }
    out.insert("dataRevision".into(), json!(data_revision));
    out.insert("settingsId".into(), json!(settings_id));
    out.insert("reviewFrame".into(), review_frame_value);
    out.insert("reviewReady".into(), json!(true));
    out.insert("decisionIdentity".into(), identity);

    let selected: Vec<String> = settings_value
        .get("selected")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let low_selected: Vec<String> = settings_value
        .get("lowSelected")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let family = text(settings_value.get("family")).unwrap_or("legacy").to_owned();
    let mode = text(settings_value.get("mode")).unwrap_or("all").to_owned();
    let max_atr = settings_value.get("maxAtr").and_then(Value::as_f64).unwrap_or(0.5);
    let context = EntryContext {
        family: family.clone(),
        low_selected,
        selected,
        mode,
        max_atr,
        frame: out.get("reviewFrame").cloned().unwrap_or(Value::Null),
        index: basis_index,
        symbol: symbol.clone(),
        now,
    };
    let entry = evaluate_strategy(evaluate_entry, context);
    let (strategy_code, strategy_label) = match &entry {
        StrategyOutcome::Ok { code, label, .. } => (Some(code.clone()), label.clone()),
        StrategyOutcome::Pending { code, label, .. } => (code.clone(), label.clone()),
    };
    out.insert("strategyCode".into(), strategy_code.map_or(Value::Null, |value| json!(value)));
    out.insert("strategyLabel".into(), strategy_label.map_or(Value::Null, |value| json!(value)));

    let mut trend = json!({"active": false, "state": "off", "reasonCode": Value::Null, "reason": Value::Null});
    if filters.trend {
        trend["active"] = json!(true);
        let close = out.get("close").and_then(Value::as_f64);
        let sma20 = out.get("sma20").and_then(Value::as_f64);
        let sma60 = out.get("sma60").and_then(Value::as_f64);
        if close.is_none() || sma20.is_none() || sma60.is_none() {
            trend["state"] = json!("pending");
            trend["reasonCode"] = json!("indicator-missing");
            trend["reason"] = json!("추세 보류 · 기준일 종가 또는 차트의 SMA20·SMA60 값이 없어 계산하지 않습니다.");
        } else if close > sma20 && sma20 > sma60 {
            trend["state"] = json!("pass");
            trend["reason"] = json!(format!(
                "추세 충족 · 종가 {} > SMA20 {} > SMA60 {}",
                number_text(close.unwrap()),
                number_text(sma20.unwrap()),
                number_text(sma60.unwrap())
            ));
        } else {
            trend["state"] = json!("fail");
            trend["reason"] = json!(format!(
                "추세 불충족 · 종가 {} · SMA20 {} · SMA60 {} (종가 > SMA20 > SMA60 아님)",
                number_text(close.unwrap()),
                number_text(sma20.unwrap()),
                number_text(sma60.unwrap())
            ));
        }
    }
    let mut volume_condition = json!({"active": false, "state": "off", "reasonCode": Value::Null, "reason": Value::Null});
    if let Some(minimum) = filters.volume_min {
        volume_condition["active"] = json!(true);
        let stats = volume.clone().unwrap_or_else(|| volume_stats(candles_value.as_ref(), basis_index));
        match stats.ratio {
            None => {
                volume_condition["state"] = json!("pending");
                volume_condition["reasonCode"] = stats.code.map_or(Value::Null, |code| json!(code));
                volume_condition["reason"] = json!(format!(
                    "거래량 보류 · {}",
                    stats.message.unwrap_or_default()
                ));
            }
            Some(ratio) if ratio >= minimum => {
                volume_condition["state"] = json!("pass");
                volume_condition["reason"] = json!(format!(
                    "거래량 충족 · 확정일 거래량이 직전 20거래일 평균의 {}배입니다(기준 {}배 이상).",
                    number_text(ratio),
                    number_text(minimum)
                ));
            }
            Some(ratio) => {
                volume_condition["state"] = json!("fail");
                volume_condition["reason"] = json!(format!(
                    "거래량 불충족 · {}배 < 기준 {}배",
                    number_text(ratio),
                    number_text(minimum)
                ));
            }
        }
    }
    let mut strategy_condition = json!({"active": false, "state": "off", "reasonCode": Value::Null, "reason": Value::Null});
    if filters.strategy != "any" {
        strategy_condition["active"] = json!(true);
        match &entry {
            StrategyOutcome::Pending { pending_code, code, label, reason } => {
                strategy_condition["state"] = json!("pending");
                strategy_condition["reasonCode"] = json!(*pending_code);
                let label = label.clone().or_else(|| code.clone()).unwrap_or_else(|| "자료 부족".to_owned());
                let detail = reason.as_ref().map(|value| format!(" — {value}")).unwrap_or_default();
                strategy_condition["reason"] = json!(format!("전략 보류 · {label}{detail}"));
            }
            StrategyOutcome::Ok { code, label, reason } => {
                let label = label.clone().unwrap_or_else(|| code.clone());
                let detail = reason.as_ref().map(|value| format!(" — {value}")).unwrap_or_default();
                if code == &filters.strategy {
                    strategy_condition["state"] = json!("pass");
                    strategy_condition["reason"] = json!(format!("전략 충족 · {label}{detail}"));
                } else {
                    strategy_condition["state"] = json!("fail");
                    strategy_condition["reason"] = json!(format!("전략 불충족 · {label}{detail}"));
                }
            }
        }
    }
    out.insert("conditions".into(), json!({
        "trend": trend,
        "volume": volume_condition,
        "strategy": strategy_condition,
    }));
    let conditions = out.get("conditions").cloned().unwrap_or(Value::Null);
    let mut active = Vec::new();
    for key in ["trend", "volume", "strategy"] {
        if conditions.get(key).and_then(|item| item.get("active")).and_then(Value::as_bool) == Some(true) {
            active.push(conditions.get(key).cloned().unwrap_or(Value::Null));
        }
    }
    let state = |value: &Value, wanted: &str| -> Vec<String> {
        if value.get("state").and_then(Value::as_str) == Some(wanted) {
            value
                .get("reason")
                .and_then(Value::as_str)
                .filter(|reason| !reason.is_empty())
                .map(|reason| vec![reason.to_owned()])
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    };
    let mut pending_reasons = Vec::new();
    let mut failed_reasons = Vec::new();
    let mut passed_reasons = Vec::new();
    for item in &active {
        pending_reasons.extend(state(item, "pending"));
        failed_reasons.extend(state(item, "fail"));
        passed_reasons.extend(state(item, "pass"));
    }
    if !pending_reasons.is_empty() {
        out.insert("status".into(), json!("pending"));
        out.insert("statusLabel".into(), json!("판단 보류"));
        out.insert("reasons".into(), json!(pending_reasons.clone()));
        out.insert("reason".into(), json!(pending_reasons.join(" ")));
        out.insert(
            "reasonCode".into(),
            active
                .iter()
                .find(|item| item.get("state").and_then(Value::as_str) == Some("pending"))
                .and_then(|item| item.get("reasonCode"))
                .cloned()
                .filter(|value| !value.is_null())
                .unwrap_or_else(|| json!("data-pending")),
        );
    } else if !failed_reasons.is_empty() {
        out.insert("status".into(), json!("miss"));
        out.insert("statusLabel".into(), json!("조건 불충족"));
        out.insert("reasons".into(), json!(failed_reasons.clone()));
        out.insert("reason".into(), json!(failed_reasons.join(" ")));
        out.insert("reasonCode".into(), json!("ok"));
    } else {
        out.insert("status".into(), json!("match"));
        out.insert("statusLabel".into(), json!("조건 충족"));
        out.insert("reasons".into(), json!([]));
        let reasons: Vec<String> = if passed_reasons.is_empty() {
            vec!["적용한 조건이 없어 자료 상태만 확인했어요.".to_owned()]
        } else {
            passed_reasons
        };
        out.insert("reason".into(), json!(reasons.join(" ")));
        out.insert("reasons".into(), json!(if reasons.is_empty() { reasons.clone() } else { reasons.clone() }));
        out.insert("reasonCode".into(), json!("ok"));
    }
    Value::Object(out)
}

fn compare_symbol(a: Option<&Value>, b: Option<&Value>) -> std::cmp::Ordering {
    let left = text(a.and_then(|value| value.get("symbol"))).unwrap_or("");
    let right = text(b.and_then(|value| value.get("symbol"))).unwrap_or("");
    left.cmp(right)
}

fn missing(key: &str, value: Option<&Value>) -> bool {
    match key {
        "symbol" | "basis" => text(value).is_none(),
        _ => finite(value).is_none(),
    }
}

/// 원본 `sort(rows,key,direction)` — 결측은 방향과 무관하게 마지막, 동값은 symbol 오름차순.
pub fn sort_rows(rows: &[Value], key: &str, direction: &str) -> Vec<Value> {
    let sort_key = if SORT_KEYS.contains(&key) { key } else { "symbol" };
    let sign = if direction == "desc" { -1.0 } else { 1.0 };
    let mut list = rows.to_vec();
    list.sort_by(|a, b| {
        let left = a.get(sort_key);
        let right = b.get(sort_key);
        let left_missing = missing(sort_key, left);
        let right_missing = missing(sort_key, right);
        if left_missing && right_missing {
            return compare_symbol(Some(a), Some(b));
        }
        if left_missing {
            return std::cmp::Ordering::Greater;
        }
        if right_missing {
            return std::cmp::Ordering::Less;
        }
        let compared = if sort_key == "symbol" || sort_key == "basis" {
            let ordering = text(left).unwrap_or("").cmp(text(right).unwrap_or(""));
            if ordering == std::cmp::Ordering::Equal { 0.0 } else if ordering == std::cmp::Ordering::Less { -1.0 } else { 1.0 }
        } else {
            finite(left).unwrap_or(0.0) - finite(right).unwrap_or(0.0)
        };
        if compared != 0.0 {
            let ascending = compared < 0.0;
            if ascending == (sign > 0.0) { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }
        } else {
            compare_symbol(Some(a), Some(b))
        }
    });
    let _ = sign;
    list
}

/// 패널의 뷰 카운트(`result.rows` → 뷰 라벨/숫자) 표시 규칙.
pub fn view_counts(rows: &[Value]) -> Value {
    let mut match_count = 0;
    let mut miss_count = 0;
    let mut pending_count = 0;
    for row in rows {
        match row.get("status").and_then(Value::as_str) {
            Some("match") => match_count += 1,
            Some("miss") => miss_count += 1,
            Some("pending") => pending_count += 1,
            _ => {}
        }
    }
    json!({
        "counts": {"match": match_count, "miss": miss_count, "pending": pending_count, "all": rows.len()},
        "labels": {"match": "조건 충족", "miss": "조건 불충족", "pending": "판단 보류", "all": "전체"},
        "buttons": [
            format!("조건 충족 {match_count}"),
            format!("조건 불충족 {miss_count}"),
            format!("판단 보류 {pending_count}"),
            format!("전체 {}", rows.len()),
        ],
    })
}

#[allow(dead_code)]
fn typed_number(value: f64) -> Value {
    js_number(value)
}

#[allow(dead_code)]
fn finite_or_null(value: Option<f64>) -> Value {
    value.map_or(Value::Null, js_number)
}
