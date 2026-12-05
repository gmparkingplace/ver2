#![forbid(unsafe_code)]
//! 명시적으로 주입한 시계·저장소·조회만 사용하는 보조 API. 감시자나 공급처를 시작하지 않는다.
mod backtest;
mod monitor;
mod snapshot;
mod wire;
pub use backtest::{backtest, p4_metrics, p4_simulate, BacktestError, P4Event};
use chart_analysis_jobs::{local, session_matches};
use chart_offline_server::{
    parse_json, parse_length, parsed_path, Request, ServiceReply, ServiceRoutes,
};
pub use monitor::{Monitor, MonitorError, MONITOR_KEY};
use serde_json::{json, Value};
pub use snapshot::{validate_signal, SnapshotStore};
use std::sync::{Arc, Mutex, MutexGuard};
pub use wire::{parse_python_json, response_bytes};

pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;
pub type Lookup = Arc<dyn Fn(&str) -> Result<Value, BacktestError> + Send + Sync>;
pub type MonitorFactory = Arc<dyn Fn() -> Result<Monitor, MonitorError> + Send + Sync>;
pub const SNAPSHOT_BODY_LIMIT: usize = 65536;
pub const MONITOR_BODY_LIMIT: usize = 32768;

pub(crate) fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
pub(crate) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub(crate) fn stamp(clock: &Clock, z: bool) -> String {
    let t = clock();
    let sec = t.floor() as i64;
    let nano = ((t - sec as f64) * 1e6).round() as u32 * 1000;
    chrono::DateTime::from_timestamp(sec, nano)
        .map(|d| {
            if z {
                d.format("%Y-%m-%dT%H:%M:%SZ").to_string()
            } else {
                d.to_rfc3339_opts(
                    if nano == 0 {
                        chrono::SecondsFormat::Secs
                    } else {
                        chrono::SecondsFormat::Micros
                    },
                    false,
                )
            }
        })
        .unwrap_or_default()
}
pub(crate) fn query(q: &str, key: &str) -> String {
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let k = decode(k);
        let v = decode(v);
        if k == key && !v.is_empty() {
            return v;
        }
    }
    String::new()
}
fn decode(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(n) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
            {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 새 저장소를 만들지 않는 생성자. 모니터 저장소는 권한·기능 검사 뒤 첫 요청에서만 열린다.
pub struct AuxApi {
    pub snapshots: SnapshotStore,
    clock: Clock,
    lookup: Lookup,
    token: String,
    monitor_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
    cache_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
    factory: MonitorFactory,
    monitor: Mutex<Option<Monitor>>,
}
impl AuxApi {
    pub fn new(
        clock: Clock,
        lookup: Lookup,
        token: String,
        monitor_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
        cache_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
        factory: MonitorFactory,
        snapshot_limit: usize,
    ) -> Self {
        Self {
            snapshots: SnapshotStore::new(snapshot_limit, clock.clone()),
            clock,
            lookup,
            token,
            monitor_enabled,
            cache_enabled,
            factory,
            monitor: Mutex::new(None),
        }
    }
    pub fn route(&self, r: &Request, path: &str, q: &str, port: u16) -> Option<(u16, Value)> {
        if path == "/api/signal-snapshot" {
            return self.snapshots.route(r, q);
        }
        if path == "/api/backtest" && r.method == "GET" {
            let result = (self.lookup)(&query(q, "code")).and_then(|v| backtest(&v));
            return Some(match result {
                Ok(mut value) => {
                    value["servedAt"] = stamp(&self.clock, false).into();
                    (200, value)
                }
                Err(e) => e.response(),
            });
        }
        let path = parsed_path(path);
        if !path.starts_with("/api/monitor/") {
            return None;
        }
        let reply = |s, k| Some((s, json!({"kind":k})));
        if !local(r, port) {
            return reply(403, "same-origin-required");
        }
        if !(self.monitor_enabled)() || !(self.cache_enabled)() {
            return reply(503, "server-monitor-disabled");
        }
        let mut monitor = lock(&self.monitor);
        if monitor.is_none() {
            match (self.factory)() {
                Ok(m) => *monitor = Some(m),
                Err(_) => return reply(400, "invalid-request-or-limit"),
            }
        }
        let Some(svc) = monitor.as_ref() else {
            return reply(400, "invalid-request-or-limit");
        };
        let result = if r.method == "GET" && path == "/api/monitor/status" {
            svc.status()
        } else if r.method == "GET" && path == "/api/monitor/events" {
            let raw = query(q, "cursor");
            let raw = if raw.is_empty() { "0" } else { raw.trim() };
            match raw.parse::<i64>() {
                Ok(n) if n >= 0 => svc.events(n),
                _ => Err(MonitorError::Invalid),
            }
        } else {
            if !session_matches(&self.token, r.header("X-Chart-Session")) {
                return reply(403, "session-required");
            }
            if !matches!(r.method.as_str(), "POST" | "PUT") {
                return reply(405, "method-not-allowed");
            }
            let n = r
                .header("Content-Length")
                .and_then(parse_length)
                .unwrap_or(0);
            if n == 0
                || n > MONITOR_BODY_LIMIT
                || r.header("Content-Type").unwrap_or("").split(';').next()
                    != Some("application/json")
            {
                return reply(400, "invalid-request-or-limit");
            }
            let Some(body) = parse_json(&r.body[..n.min(r.body.len())]).filter(Value::is_object)
            else {
                return reply(400, "invalid-request-or-limit");
            };
            match path {
                "/api/monitor/control" => {
                    svc.control(body.get("action").and_then(Value::as_str).unwrap_or(""))
                }
                "/api/monitor/watchlist" => svc.configure(&body),
                _ => return reply(404, "monitor-endpoint-not-found"),
            }
        };
        Some(match result {
            Ok(v) => (200, v),
            Err(MonitorError::Conflict) => (409, json!({"kind":"configuration-changed"})),
            Err(_) => (400, json!({"kind":"invalid-request-or-limit"})),
        })
    }
}
impl ServiceRoutes for AuxApi {
    fn body_limit(&self, r: &Request, path: &str, port: u16) -> usize {
        if path == "/api/signal-snapshot" && matches!(r.method.as_str(), "POST" | "PUT") {
            SNAPSHOT_BODY_LIMIT
        } else if parsed_path(path).starts_with("/api/monitor/")
            && local(r, port)
            && (self.monitor_enabled)()
            && (self.cache_enabled)()
            && session_matches(&self.token, r.header("X-Chart-Session"))
            && matches!(r.method.as_str(), "POST" | "PUT")
        {
            MONITOR_BODY_LIMIT
        } else {
            0
        }
    }
    fn handle(&self, r: &Request, path: &str, q: &str, port: u16) -> Option<(u16, Value)> {
        self.route(r, path, q, port)
    }
    fn response(&self, r: &Request, path: &str, q: &str, port: u16) -> Option<ServiceReply> {
        self.route(r, path, q, port).map(|(s, v)| {
            if parsed_path(path).starts_with("/api/monitor/") {
                ServiceReply::Analysis(s, v)
            } else {
                match response_bytes(&v) {
                    Ok(body) => ServiceReply::DashboardBytes(s, body),
                    Err(_) => ServiceReply::Dashboard(500, json!({"kind":"serialization-failed"})),
                }
            }
        })
    }
}
