//! 저장 Yahoo 일봉 열람과 명시적 단일 준비. 제품에서 외부 실행·수집·설정 탐색을 하지 않는다.
#![forbid(unsafe_code)]

use chart_market_calendar::{
    confirmation_at, expected_date, iso_date, iso_ts, judgment_metadata, market_session, CandleTime,
};
use chart_market_store::{snapshot_key, MarketStore};
use chrono::{DateTime, Datelike, Timelike, Utc};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::path::Path;
use std::sync::{Mutex, TryLockError};

pub const MAX_CODES: usize = 20;
pub const MAX_QUERY: usize = 1024;
pub const MAX_BODY: usize = 256;
pub const MAX_SYMBOL: usize = 24;
/// 허용 필드의 원본 선언 순서. row는 이 배열 순서가 아니라 입력 삽입순서를 보존한다.
pub const FRAME_FIELDS: &[&str] = &[
    "symbol",
    "name",
    "source",
    "tf",
    "candles",
    "state",
    "lines",
    "marks",
    "fetchedAt",
    "lastConfirmedTime",
    "marketSession",
    "confirmed",
    "confirmedPolicy",
    "nextConfirmationAt",
    "snapshotEligible",
    "sourceDate",
    "marketAsOf",
    "barAsOf",
    "delayStatus",
    "dailyBasisMeta",
    "dataWarnings",
    "dataRevision",
    "snapshotId",
    "calculationVersion",
    "lastSuccessAt",
    "cacheHit",
    "cacheAge",
    "stale",
    "staleReason",
    "correction",
    "corrections",
    "correctionHistory",
    "reconciledAt",
];
/// CPython PYTHONHASHSEED=0의 frozenset 순서. 다른 시드 간 바이트 안정성은 원본에도 없다.
const MEMORY_FIELDS: &[&str] = &[
    "nextConfirmationAt",
    "lastConfirmedTime",
    "reconciledAt",
    "name",
    "symbol",
    "stale",
    "dataWarnings",
    "source",
    "lines",
    "confirmedPolicy",
    "calculationVersion",
    "marketAsOf",
    "state",
    "dataRevision",
    "snapshotEligible",
    "dailyBasisMeta",
    "staleReason",
    "correctionHistory",
    "lastSuccessAt",
    "tf",
    "fetchedAt",
    "barAsOf",
    "correction",
    "delayStatus",
    "cacheHit",
    "cacheAge",
    "marks",
    "marketSession",
    "sourceDate",
    "candles",
    "confirmed",
    "snapshotId",
    "corrections",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestError {
    pub status: u16,
    pub reason: &'static str,
}
impl RequestError {
    pub const fn new(status: u16, reason: &'static str) -> Self {
        Self { status, reason }
    }
    pub fn body(&self) -> Value {
        json!({"error": self.reason, "kind": self.reason})
    }
}
impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason)
    }
}
impl std::error::Error for RequestError {}
#[derive(Debug, Clone, Copy)]
pub struct DataError(pub &'static str);
impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for DataError {}

fn python_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}
pub fn symbol(value: &Value) -> Result<String, RequestError> {
    let invalid = || RequestError::new(400, "invalid-symbol");
    let raw = value.as_str().ok_or_else(invalid)?;
    if !(1..=MAX_SYMBOL).contains(&raw.chars().count()) {
        return Err(invalid());
    }
    let code = raw.trim_matches(python_space).to_uppercase();
    let numeric = code
        .strip_suffix(".KS")
        .or_else(|| code.strip_suffix(".KQ"))
        .unwrap_or(&code);
    let valid_numeric = numeric.len() == 6 && numeric.bytes().all(|b| b.is_ascii_digit());
    let alpha = code.strip_prefix('^').unwrap_or(&code);
    let mut parts = alpha.split(['.', '-']);
    let first = parts.next().unwrap_or("");
    let valid_alpha = first.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && first
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && parts.all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        });
    if !valid_numeric && !valid_alpha {
        return Err(invalid());
    }
    Ok(chart_market_universe::norm_code(&code))
}
fn unquote(value: &str) -> String {
    let mut bytes = Vec::with_capacity(value.len());
    let raw = value.as_bytes();
    let mut at = 0;
    while at < raw.len() {
        if raw[at] == b'%' && at + 2 < raw.len() {
            let digit = |b: u8| (b as char).to_digit(16);
            if let (Some(a), Some(b)) = (digit(raw[at + 1]), digit(raw[at + 2])) {
                bytes.push((a * 16 + b) as u8);
                at += 3;
                continue;
            }
        }
        bytes.push(if raw[at] == b'+' { b' ' } else { raw[at] });
        at += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
pub fn codes_from_query(query: &str) -> Result<Vec<String>, RequestError> {
    if query.chars().count() > MAX_QUERY {
        return Err(RequestError::new(414, "query-too-long"));
    }
    let mut values = Vec::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        if unquote(key) != "codes" {
            return Err(RequestError::new(400, "invalid-codes"));
        }
        values.push(unquote(value));
    }
    if values.len() != 1 {
        return Err(RequestError::new(400, "invalid-codes"));
    }
    let parts: Vec<_> = values[0].split(',').collect();
    if parts.len() > MAX_CODES {
        return Err(RequestError::new(400, "too-many-codes"));
    }
    let mut codes = Vec::new();
    for part in parts {
        let code = symbol(&Value::String(part.into()))?;
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    Ok(codes)
}
/// 원본 _aware와 같이 시간대 없는 입력은 거절한다. 제품 시각은 UTC로 반환한다.
pub fn aware(value: &Value) -> Result<DateTime<Utc>, DataError> {
    let raw = value.as_str().ok_or(DataError("timezone-required"))?;
    let mut text = raw.replace('Z', "+00:00");
    let separator_at = if text.as_bytes().get(4) == Some(&b'-') {
        10
    } else {
        8
    };
    if let Some((end, _)) = text
        .char_indices()
        .find(|(index, _)| *index == separator_at)
        .and_then(|(start, character)| {
            start
                .checked_add(character.len_utf8())
                .map(|end| (end, character))
        })
    {
        text.replace_range(separator_at..end, "T");
    }
    text = text.replace(',', ".");
    let checked = |stamp: DateTime<chrono::FixedOffset>| {
        let utc = stamp.with_timezone(&Utc);
        if !(1..=9999).contains(&utc.year()) || utc.nanosecond() >= 1_000_000_000 {
            return None;
        }
        utc.with_nanosecond(utc.nanosecond() / 1000 * 1000)
    };
    if let Ok(stamp) = DateTime::parse_from_rfc3339(&text) {
        return checked(stamp).ok_or(DataError("timezone-required"));
    }
    // Python fromisoformat의 공백 구분·분 이하 생략과 compact offset.
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%z",
        "%Y%m%dT%H%M%S%.f%z",
        "%Y-%m-%dT%H%z",
    ] {
        if let Ok(stamp) = DateTime::parse_from_str(&text, format) {
            return checked(stamp).ok_or(DataError("timezone-required"));
        }
    }
    // 시 단위 생략 형식은 분·초가 정확히 0이다.
    if let Some((day, rest)) = text.split_once('T') {
        if rest.len() >= 3 && matches!(rest.as_bytes()[2], b'+' | b'-') {
            let expanded = format!("{day}T{}:00:00{}", &rest[..2], &rest[2..]);
            if let Ok(stamp) = DateTime::parse_from_rfc3339(&expanded) {
                return checked(stamp).ok_or(DataError("timezone-required"));
            }
        }
    }
    Err(DataError("timezone-required"))
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|v| v != 0.0),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
    }
}
fn filtered(payload: &Value) -> Value {
    Value::Object(
        payload
            .as_object()
            .map(|object| {
                object
                    .iter()
                    .filter(|(k, _)| FRAME_FIELDS.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default(),
    )
}
fn base_row(code: &str) -> Value {
    json!({"symbol":code,"status":"missing","expectedDate":null,"frame":null})
}
fn status(mut result: Value, state: &str, reason: Option<&str>) -> Value {
    result["status"] = state.into();
    if let Some(reason) = reason {
        result["reason"] = reason.into();
    }
    result
}
fn unreadable(code: &str) -> Value {
    status(
        base_row(code),
        "cache-error",
        Some("saved-frame-unreadable"),
    )
}

pub fn row(code: &str, payload: Option<&Value>, now: DateTime<Utc>) -> Result<Value, DataError> {
    let mut result = base_row(code);
    let expected = match expected_date(code, now) {
        Ok(date) => iso_date(date),
        Err(_) => {
            if let Some(payload) = payload.filter(|p| p.is_object()) {
                result["frame"] = filtered(payload);
            }
            return Ok(status(result, "calendar", Some("calendar-unavailable")));
        }
    };
    result["expectedDate"] = expected.clone().into();
    let Some(payload) = payload.filter(|p| !p.is_null()) else {
        return Ok(status(result, "missing", Some("no-saved-frame")));
    };
    if !payload.is_object() || payload.get("symbol").and_then(Value::as_str) != Some(code) {
        return Ok(status(result, "cache-error", Some("invalid-saved-frame")));
    }
    if payload.get("source").and_then(Value::as_str) != Some("yfinance")
        || payload.get("tf").is_some_and(|v| v != "D")
    {
        return Ok(status(result, "unsupported", Some("unsupported-source")));
    }
    if !payload.get("state").is_some_and(Value::is_array)
        || !payload.get("lines").is_some_and(Value::is_object)
        || !payload.get("marks").is_some_and(Value::is_object)
    {
        return Ok(status(result, "cache-error", Some("invalid-saved-frame")));
    }
    chart_json_compat::dumps(payload, chart_json_compat::Layout::Body)
        .map_err(|_| DataError("invalid-json"))?;
    let mut out = filtered(payload);
    // 원본 judgment_metadata의 last 추출은 try 바깥이다. 해당 손상만 행 전체 오류로 격리한다.
    if let Some(candles) = out.get("candles").filter(|v| truthy(v)) {
        let values = candles.as_array().ok_or(DataError("invalid-candles"))?;
        if values.last().and_then(|v| v.get("time")).is_none() {
            return Err(DataError("missing-time"));
        }
    }
    let session = market_session(code, now, Some("yfinance")).to_json();
    // 달력의 RFC3339 파서보다 넓은 Python aware 입력을 정규화하되 원문은 바꾸지 않는다.
    let original_fetched = out.get("fetchedAt").cloned();
    if let Some(fetched) = original_fetched.as_ref() {
        out["fetchedAt"] = aware(fetched)
            .ok()
            .map(|at| Value::String(iso_ts(at)))
            .unwrap_or(Value::Null);
    }
    out = judgment_metadata(
        &out,
        code,
        chart_market_universe::market_of(code).0,
        "D",
        now,
        Some(&session),
    );
    if let Some(fetched) = original_fetched {
        out["fetchedAt"] = fetched;
    }
    result["frame"] = out.clone();
    if session.get("state").and_then(Value::as_str) == Some("unknown") {
        return Ok(status(result, "calendar", Some("calendar-unavailable")));
    }
    let Some(candles) = out
        .get("candles")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
    else {
        return Ok(status(result, "missing", Some("no-saved-candles")));
    };
    let mut dates = Vec::with_capacity(candles.len());
    for candle in candles {
        let time = candle.get("time").ok_or(DataError("missing-time"))?;
        let Some(day) = time.as_str().filter(|s| daily_label(s)) else {
            return Ok(status(result, "cache-error", Some("invalid-daily-dates")));
        };
        dates.push(day);
    }
    if dates.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Ok(status(result, "cache-error", Some("invalid-daily-order")));
    }
    if dates.last().is_some_and(|d| *d < expected.as_str())
        || out.get("stale").is_some_and(truthy)
        || payload.get("lastError").is_some_and(truthy)
    {
        return Ok(status(result, "stale", Some("saved-frame-behind")));
    }
    if !dates.contains(&expected.as_str()) {
        return Ok(status(
            result,
            "unconfirmed",
            Some("expected-candle-missing"),
        ));
    }
    let fetched = out.get("fetchedAt").and_then(|v| aware(v).ok());
    let threshold = confirmation_at(
        code,
        chart_market_universe::market_of(code).0,
        &CandleTime::Text(expected.clone()),
        "D",
        Some("yfinance"),
    )
    .ok();
    let (Some(fetched), Some(threshold)) = (fetched, threshold) else {
        return Ok(status(
            result,
            "unconfirmed",
            Some("source-time-unavailable"),
        ));
    };
    if fetched > now
        || fetched < threshold
        || out.get("lastConfirmedTime").and_then(Value::as_str) != Some(&expected)
    {
        return Ok(status(
            result,
            "unconfirmed",
            Some("source-refresh-required"),
        ));
    }
    Ok(status(result, "ready", None))
}
fn daily_label(day: &str) -> bool {
    let chars: Vec<_> = day.chars().collect();
    chars.len() == 10
        && chars.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == '-'
            } else {
                chart_market_universe::decimal(*c).is_some()
            }
        })
}

pub trait Clock {
    fn now(&self) -> DateTime<Utc>;
    fn monotonic(&self) -> f64;
}
pub enum SavedSource<'a> {
    Disk(&'a Path),
    Opened(&'a MarketStore),
}
struct SavedFrame {
    symbol: Value,
    value: Value,
    publication: u64,
}
#[derive(Default)]
struct Memory {
    frames: VecDeque<SavedFrame>,
    next: u64,
}
#[derive(Default)]
pub struct ScreenerData {
    memory: Mutex<Memory>,
    prepare: Mutex<HashMap<String, f64>>,
}
impl ScreenerData {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn remember(&self, payload: &Value) -> Result<(), DataError> {
        if !payload.is_object()
            || payload.get("source").and_then(Value::as_str) != Some("yfinance")
            || !payload.get("symbol").is_some_and(truthy)
            || payload.get("tf").is_some_and(|v| v != "D")
            || !payload.get("candles").is_some_and(truthy)
        {
            return Ok(());
        }
        let symbol = payload["symbol"].clone();
        // 원본 dict 키가 될 수 없는 배열·객체만 저장 실패다.
        if symbol.is_array() || symbol.is_object() {
            return Err(DataError("invalid-memory-key"));
        }
        let value = Value::Object(
            MEMORY_FIELDS
                .iter()
                .filter_map(|k| payload.get(*k).map(|v| ((*k).into(), v.clone())))
                .collect::<Map<_, _>>(),
        );
        let mut memory = self
            .memory
            .lock()
            .map_err(|_| DataError("memory-poisoned"))?;
        if let Some(at) = memory.frames.iter().position(|f| f.symbol == symbol) {
            memory.frames.remove(at);
        }
        memory.next = memory
            .next
            .checked_add(1)
            .ok_or(DataError("publication-overflow"))?;
        let publication = memory.next;
        memory.frames.push_back(SavedFrame {
            symbol,
            value,
            publication,
        });
        while memory.frames.len() > 64 {
            memory.frames.pop_front();
        }
        Ok(())
    }
    pub fn publication_stamp(&self, codes: &[String]) -> Result<Vec<Option<u64>>, DataError> {
        let memory = self
            .memory
            .lock()
            .map_err(|_| DataError("memory-poisoned"))?;
        Ok(codes
            .iter()
            .map(|code| {
                memory
                    .frames
                    .iter()
                    .find(|f| f.symbol.as_str() == Some(code))
                    .map(|f| f.publication)
            })
            .collect())
    }
    pub fn frames_memory(&self, codes: &[String], provider: &str, now: DateTime<Utc>) -> Value {
        self.frames_with(codes, provider, now, |code| {
            let memory = self
                .memory
                .lock()
                .map_err(|_| DataError("memory-poisoned"))?;
            Ok::<_, DataError>(
                memory
                    .frames
                    .iter()
                    .find(|f| f.symbol.as_str() == Some(code))
                    .map(|f| f.value.clone()),
            )
        })
    }
    pub fn frames_saved(
        &self,
        codes: &[String],
        provider: &str,
        now: DateTime<Utc>,
        source: SavedSource<'_>,
    ) -> Value {
        self.frames_with(codes, provider, now, |code| match source {
            SavedSource::Disk(path) => {
                chart_market_store::read_snapshot(path, "yfinance", code, "D")
                    .map_err(|_| DataError("saved-frame-unreadable"))
            }
            SavedSource::Opened(store) => store
                .get(&snapshot_key("yfinance", code, "D"))
                .map_err(|_| DataError("saved-frame-unreadable")),
        })
    }
    /// 주입 읽기 전용 저장소 어댑터. 각 행의 오류를 독립적으로 가린다.
    pub fn frames_with<E>(
        &self,
        codes: &[String],
        provider: &str,
        now: DateTime<Utc>,
        mut read: impl FnMut(&str) -> Result<Option<Value>, E>,
    ) -> Value {
        let rows: Vec<_> = codes
            .iter()
            .map(|code| {
                if provider != "yfinance" {
                    return status(
                        base_row(code),
                        "unsupported",
                        Some("unsupported-provider-mode"),
                    );
                }
                match read(code) {
                    Ok(payload) => {
                        row(code, payload.as_ref(), now).unwrap_or_else(|_| unreadable(code))
                    }
                    Err(_) => unreadable(code),
                }
            })
            .collect();
        json!({"rows":rows,"checkedAt":iso_ts(now)})
    }
    pub fn prepare_one<C: Clock, F, E>(
        &self,
        code: &str,
        provider: &str,
        explicit: bool,
        clock: &C,
        collect: F,
    ) -> Result<Value, RequestError>
    where
        F: FnOnce(&str) -> Result<Value, E>,
    {
        if !explicit {
            return Err(RequestError::new(403, "explicit-prepare-required"));
        }
        if provider != "yfinance" {
            return Err(RequestError::new(409, "unsupported-provider-mode"));
        }
        let mut last = match self.prepare.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return Err(RequestError::new(409, "prepare-busy")),
            Err(TryLockError::Poisoned(_)) => {
                return Err(RequestError::new(503, "prepare-unavailable"))
            }
        };
        let tick = clock.monotonic();
        if last.get(code).is_some_and(|previous| tick - previous < 3.0) {
            return Err(RequestError::new(429, "prepare-duplicate"));
        }
        last.retain(|_, stamp| tick - *stamp < 3.0);
        last.insert(code.into(), tick);
        let unavailable = || RequestError::new(503, "prepare-unavailable");
        let payload = collect(code).map_err(|_| unavailable())?;
        self.remember(&payload).map_err(|_| unavailable())?;
        let checked = clock.now();
        let result = row(code, Some(&payload), checked).map_err(|_| unavailable())?;
        Ok(json!({"rows":[result],"checkedAt":iso_ts(checked)}))
    }
}
