//! 저장 자료만 조회하는 섹터 탐색 서비스. 시각과 모든 외부 자료는 명시적으로 주입한다.
mod adapters;
mod engine_output;
pub mod v1;
mod v1_catalog;
pub use adapters::MemorySource;
mod frame;
pub mod payload;
mod reply;
mod service;
mod shared;
pub use shared::{ConcurrentEngine, SharedEngine, SharedExplorer, SharedSource};

use chrono::{DateTime, Utc};
pub use frame::{review_frame, row_digest, snapshot_revision};
pub use reply::{clock_parts, Replies};
use serde_json::{Map, Value};
pub use service::Explorer;
use sha2::{Digest, Sha256};

pub const SCHEMA: &str = "sector-explorer-v2";
pub const ENGINE_VERSION: &str = "0.1.0";
pub const MAX_RESPONSE: usize = 4 * 1024 * 1024;
pub const MAX_INPUT: usize = 2 * 1024 * 1024;
pub const PAGE_SIZE: usize = 20;

#[derive(Clone, Debug)]
pub struct Context {
    pub now: DateTime<Utc>,
    pub as_of: Option<String>,
    pub sessions: Vec<String>,
    /// `checkedAt`을 제외한 장 상태. 원본 전체 장 상태 필드를 넣어야 한다.
    pub session: Value,
}
impl Context {
    pub fn checked_at(&self) -> String {
        let text = self.now.format("%Y-%m-%dT%H:%M:%S").to_string();
        let micros = self.now.timestamp_subsec_micros();
        if micros == 0 {
            format!("{text}+00:00")
        } else {
            format!("{text}.{micros:06}+00:00")
        }
    }
    pub fn reusable(&self) -> bool {
        self.as_of.is_some()
            && self.sessions.len() == 64
            && self.session["state"]
                .as_str()
                .is_some_and(|v| v != "unknown")
    }
}

/// 이 trait에는 수집·쓰기 메서드가 없다. 반환 행은 요청 전용 소유 사본이다.
pub trait Source {
    fn rows(
        &mut self,
        codes: &[String],
        provider: &str,
        context: &Context,
    ) -> Result<Vec<Value>, String>;
    fn publication_stamp(&mut self, codes: &[String]) -> Option<Value>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub status: u16,
    pub reason: String,
}
impl Error {
    pub fn new(status: u16, reason: impl Into<String>) -> Self {
        Self {
            status,
            reason: reason.into(),
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status, self.reason)
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Debug)]
pub struct EngineError {
    pub status: String,
    pub reason: String,
    pub http_status: Option<u16>,
}
pub trait Engine {
    fn identity(&self) -> Value;
    fn run(&mut self, request: &Value) -> Result<Value, EngineError>;
}
/// 원본 분당 30회 한도용 단조 시계. 시험은 고정 시계를 주입할 수 있다.
pub trait EngineClock {
    fn seconds(&self) -> f64;
}
pub struct MonotonicClock(std::time::Instant);
impl Default for MonotonicClock {
    fn default() -> Self {
        Self(std::time::Instant::now())
    }
}
impl EngineClock for MonotonicClock {
    fn seconds(&self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }
}
/// 캐시 미스에서만 실행 예산을 소비한다. 원본과 같이 오류 실행도 횟수에 포함한다.
pub struct BudgetedEngine<E, C = MonotonicClock> {
    pub inner: E,
    pub clock: C,
    calls: std::collections::VecDeque<f64>,
}
impl<E: Engine> BudgetedEngine<E> {
    pub fn new(inner: E) -> Self {
        Self::with_clock(inner, MonotonicClock::default())
    }
}
impl<E: Engine, C: EngineClock> BudgetedEngine<E, C> {
    pub fn with_clock(inner: E, clock: C) -> Self {
        Self {
            inner,
            clock,
            calls: std::collections::VecDeque::new(),
        }
    }
}
impl<E: Engine, C: EngineClock> Engine for BudgetedEngine<E, C> {
    fn identity(&self) -> Value {
        self.inner.identity()
    }
    fn run(&mut self, request: &Value) -> Result<Value, EngineError> {
        let tick = self.clock.seconds();
        while self.calls.front().is_some_and(|time| tick - time >= 60.0) {
            self.calls.pop_front();
        }
        if self.calls.len() >= 30 {
            return Err(EngineError {
                status: "error".into(),
                reason: "sector-engine-rate-limit".into(),
                http_status: Some(429),
            });
        }
        self.calls.push_back(tick);
        self.inner.run(request)
    }
}
/// 두 API가 함께 쓰는 크기·실행·응답 검증 경계. 호출자는 캐시와 슬롯을 별도로 소유한다.
pub(crate) fn execute<E: Engine>(engine: &mut E, request: &Value) -> Result<Value, EngineError> {
    if compact(request, false).len() + 1 > MAX_INPUT {
        return Err(EngineError {
            status: "error".into(),
            reason: "engine-input-too-large".into(),
            http_status: None,
        });
    }
    engine
        .run(request)
        .and_then(|value| engine_output::validate_value(value, request))
}
#[derive(Default)]
pub struct NativeEngine;
impl Engine for NativeEngine {
    fn identity(&self) -> Value {
        Value::String(format!("native-sector-{ENGINE_VERSION}"))
    }
    fn run(&mut self, request: &Value) -> Result<Value, EngineError> {
        if compact(request, false).len() + 1 > MAX_INPUT {
            return Err(EngineError {
                status: "error".into(),
                reason: "engine-input-too-large".into(),
                http_status: None,
            });
        }
        chart_sector_core::run(request).map_err(|_| EngineError {
            status: "error".into(),
            reason: "engine-execution-failed".into(),
            http_status: None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Catalog,
    Overview,
    Node { id: String, page: usize },
}
/// HTTP 라우터가 사용할 원본 질의 검사. 알 수 없는 경로는 `Ok(None)`이다.
pub fn parse_query(method: &str, target: &str) -> Result<Option<Request>, Error> {
    let target = target.split('#').next().unwrap_or(target);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mode = match path {
        "/api/sector-explorer/v2/catalog" => 0,
        "/api/sector-explorer/v2/overview" => 1,
        "/api/sector-explorer/v2/node" => 2,
        _ => return Ok(None),
    };
    if method != "GET" {
        return Err(Error::new(405, "method-not-allowed"));
    }
    if query.chars().count() > 1024 {
        return Err(Error::new(414, "query-too-long"));
    }
    if mode != 2 {
        if !query.is_empty() {
            return Err(Error::new(400, "invalid-query"));
        }
        return Ok(Some(if mode == 0 {
            Request::Catalog
        } else {
            Request::Overview
        }));
    }
    let mut id = None;
    let mut page = None;
    for pair in query.split('&').filter(|v| !v.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(key);
        let value = decode(value);
        match key.as_str() {
            "id" if id.is_none() => id = Some(value),
            "page" if page.is_none() => page = Some(value),
            "page" => return Err(Error::new(400, "invalid-page")),
            _ => return Err(Error::new(400, "invalid-query")),
        }
    }
    let id = id.ok_or_else(|| Error::new(400, "invalid-query"))?;
    if id.is_empty()
        || id.len() > 80
        || id.split('-').any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err(Error::new(400, "invalid-node-id"));
    }
    let page = page.unwrap_or_else(|| "0".into());
    if page.is_empty()
        || !page.bytes().all(|b| b.is_ascii_digit())
        || (page.len() > 1 && page.starts_with('0'))
    {
        return Err(Error::new(400, "invalid-page"));
    }
    let page = page
        .parse::<usize>()
        .ok()
        .filter(|p| *p <= 10000)
        .ok_or_else(|| Error::new(400, "invalid-page"))?;
    Ok(Some(Request::Node { id, page }))
}
fn decode(text: &str) -> String {
    let mut result = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                result.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        result.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&result).into_owned()
}

#[derive(Clone, Debug)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}
impl Reply {
    pub fn error(error: &Error) -> Self {
        let mut headers = vec![("Cache-Control".into(), "no-store".into())];
        if error.status == 429 {
            headers.push(("Retry-After".into(), "3".into()));
        }
        Self {
            status: error.status,
            body: body(&serde_json::json!({"error":error.reason,"kind":error.reason})).into_bytes(),
            headers,
        }
    }
}

pub(crate) fn object(fields: impl IntoIterator<Item = (impl Into<String>, Value)>) -> Value {
    Value::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
pub(crate) fn body(value: &Value) -> String {
    // Value는 유한 JSON만 표현하며 정수 원문을 보존한다.
    chart_json_compat::dumps(value, chart_json_compat::Layout::Body).unwrap_or_default()
}
pub(crate) fn compact(value: &Value, sorted: bool) -> String {
    match value {
        Value::Object(map) => {
            let mut pairs: Vec<_> = map.iter().collect();
            if sorted {
                pairs.sort_by(|a, b| a.0.cmp(b.0));
            }
            format!(
                "{{{}}}",
                pairs
                    .into_iter()
                    .map(|(k, v)| format!(
                        "{}:{}",
                        body(&Value::String(k.clone())),
                        compact(v, sorted)
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
        Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(|v| compact(v, sorted))
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => body(value),
    }
}
pub(crate) fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(compact(value, true).as_bytes()))
}
pub(crate) fn get_text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}
pub(crate) fn remove(value: &mut Value, key: &str) -> Option<Value> {
    value.as_object_mut().and_then(|m| m.shift_remove(key))
}
pub(crate) fn selected(value: &Value, keys: &[&str]) -> Value {
    let mut out = Map::new();
    for key in keys {
        if let Some(v) = value.get(*key) {
            out.insert((*key).into(), v.clone());
        }
    }
    Value::Object(out)
}
