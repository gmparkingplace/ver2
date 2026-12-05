use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

/// 단조 시계와 UTC 초 단위 ISO 표기를 호출자가 주입한다. 환경·홈·설정을 읽지 않는다.
pub trait Clock: Send + Sync {
    fn monotonic(&self) -> f64;
    fn utc_now(&self) -> String;
}
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
/// CPython의 십진 두 자리 반올림: 이진 부동소수를 먼저 100배하지 않는다.
fn round2(value: f64) -> f64 {
    format!("{value:.2}").parse().unwrap_or(value)
}
fn inc(row: &mut Value, key: &str, amount: i64) {
    row[key] = json!(row[key].as_i64().unwrap_or(0) + amount);
}

/// 원본에는 버킷이 없으므로 호환 응답과 분리한 확장 계수다.
/// 경계는 [0,10), [10,50), [50,100), [100,500), [500,1000), [1000,∞) ms다.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct LatencyBuckets(pub [u64; 6]);
impl LatencyBuckets {
    fn record(&mut self, milliseconds: f64) {
        let index =
            [10.0, 50.0, 100.0, 500.0, 1000.0].partition_point(|bound| milliseconds >= *bound);
        self.0[index] += 1;
    }
}
#[derive(Default)]
struct RequestState {
    rows: Map<String, Value>,
    buckets: BTreeMap<String, LatencyBuckets>,
}
#[derive(Default)]
pub struct RequestMetrics {
    state: Mutex<RequestState>,
}
impl RequestMetrics {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn start(&self, operation: &str, clock: &dyn Clock) -> f64 {
        let mut state = lock(&self.state);
        let row = state.rows.entry(operation.to_owned()).or_insert_with(|| {
            json!({
                "calls":0,"inFlight":0,"failures":0,"cacheHits":0,"statuses":{},"totalDurationMs":0
            })
        });
        inc(row, "calls", 1);
        inc(row, "inFlight", 1);
        drop(state);
        clock.monotonic()
    }
    /// `start`하지 않은 연산은 원본 KeyError처럼 오류로 반환한다.
    pub fn finish(
        &self,
        operation: &str,
        started: f64,
        status: Option<i64>,
        error_kind: Option<&str>,
        cache_hit: bool,
        clock: &dyn Clock,
    ) -> Result<(), String> {
        let now = clock.monotonic();
        let elapsed = round2((now - started).max(0.0) * 1000.0);
        let mut state = lock(&self.state);
        let row = state
            .rows
            .get_mut(operation)
            .ok_or_else(|| format!("KeyError: '{operation}'"))?;
        inc(row, "inFlight", -1);
        inc(row, "failures", i64::from(error_kind.is_some()));
        inc(row, "cacheHits", i64::from(cache_hit));
        let key = status
            .map(|s| s.to_string())
            .unwrap_or_else(|| "network".into());
        let count = row["statuses"][&key].as_i64().unwrap_or(0) + 1;
        row["statuses"][key] = json!(count);
        let elapsed_value = if now <= started {
            json!(0)
        } else {
            json!(elapsed)
        };
        row["totalDurationMs"] = if row["totalDurationMs"].is_i64() && elapsed_value.is_i64() {
            json!(row["totalDurationMs"].as_i64().unwrap_or(0))
        } else {
            json!(round2(
                row["totalDurationMs"].as_f64().unwrap_or(0.0) + elapsed
            ))
        };
        row["lastStatus"] = json!(status);
        row["lastErrorKind"] = json!(error_kind);
        row["lastDurationMs"] = elapsed_value;
        row["lastCompletedAt"] = json!(clock.utc_now());
        state
            .buckets
            .entry(operation.into())
            .or_default()
            .record(elapsed);
        Ok(())
    }
    pub fn snapshot(&self) -> Value {
        Value::Object(lock(&self.state).rows.clone())
    }
    pub fn latency_buckets(&self) -> BTreeMap<String, LatencyBuckets> {
        lock(&self.state).buckets.clone()
    }
}

#[derive(Default)]
pub struct PerfProbe {
    rows: Mutex<BTreeMap<String, Value>>,
}
impl PerfProbe {
    pub const LIMIT: usize = 64;
    pub fn new() -> Self {
        Self::default()
    }
    pub fn record(&self, key: &str, elapsed_ms: impl Into<Value>, failed: bool) {
        let elapsed_value = elapsed_ms.into();
        let elapsed_ms = elapsed_value.as_f64().unwrap_or(0.0);
        let rounded = if elapsed_value.is_i64() || elapsed_value.is_u64() {
            elapsed_value
        } else {
            json!(round2(elapsed_ms))
        };
        let mut rows = lock(&self.rows);
        if !rows.contains_key(key) && rows.len() >= Self::LIMIT {
            return;
        }
        let row = rows.entry(key.into()).or_insert_with(
            || json!({"count":0,"totalMs":0.0,"maxMs":0.0,"lastMs":0.0,"failures":0}),
        );
        inc(row, "count", 1);
        row["totalMs"] = json!(round2(row["totalMs"].as_f64().unwrap_or(0.0) + elapsed_ms));
        let previous = row["maxMs"].as_f64().unwrap_or(0.0);
        row["maxMs"] = if elapsed_ms > previous {
            rounded.clone()
        } else {
            row["maxMs"].clone()
        };
        row["lastMs"] = rounded;
        inc(row, "failures", i64::from(failed));
    }
    pub fn snapshot(&self) -> Value {
        let mut out = Map::new();
        for (key, value) in lock(&self.rows).iter() {
            let mut row = value.clone();
            let count = row["count"].as_u64().unwrap_or(0);
            row["avgMs"] = json!(if count == 0 {
                0.0
            } else {
                round2(row["totalMs"].as_f64().unwrap_or(0.0) / count as f64)
            });
            out.insert(key.clone(), row);
        }
        Value::Object(out)
    }
    pub fn reset(&self) {
        lock(&self.rows).clear();
    }
    pub fn span<'a>(&'a self, area: &str, phase: &str, clock: &'a dyn Clock) -> Span<'a> {
        Span {
            probe: self,
            clock,
            key: format!("{area}.{phase}"),
            started: clock.monotonic(),
        }
    }
}
/// 원본은 생성 시 측정을 시작한다. 실패 여부는 예외 경계가 명시적으로 전달한다.
pub struct Span<'a> {
    probe: &'a PerfProbe,
    clock: &'a dyn Clock,
    key: String,
    started: f64,
}
impl Span<'_> {
    pub fn finish(self, failed: bool) {
        self.probe.record(
            &self.key,
            (self.clock.monotonic() - self.started) * 1000.0,
            failed,
        );
    }
}
