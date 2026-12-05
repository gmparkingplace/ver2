//! Rust 대조 시험이 함께 쓰는 합성 서비스·시계·식별자·장벽.

#![allow(dead_code)]

use chart_pattern_async::{
    AttachFn, Clock, Context, Error, Family, IdSource, Options, PatternExecutor, PatternServices,
};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub fn data_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("verification/data/run-a.jsonl")
}

pub fn records() -> Vec<Value> {
    let body = std::fs::read_to_string(data_path()).expect("원본 두 번 기록이 필요하다");
    body.lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("기록 한 줄이 JSON이다"))
        .collect()
}

pub fn record<'a>(rows: &'a [Value], op: &str, name: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["op"] == op && row["name"] == name)
        .unwrap_or_else(|| panic!("기록 없음: {op}/{name}"))
}

pub fn payload(changes: Value) -> Value {
    let mut base = json!({
        "symbol": "AAPL",
        "tf": "D",
        "source": "yfinance",
        "dataRevision": "r1",
        "snapshotId": "s1",
        "fetchedAt": "2026-11-14T00:00:00+00:00",
        "snapshotEligible": true,
        "lastConfirmedTime": "2026-11-13",
        "marketSession": {"state": "closed"},
        "candles": [{"time": "2026-11-13", "open": 10, "high": 12, "low": 9, "close": 11, "volume": 50}],
    });
    if let Some(fields) = changes.as_object() {
        for (key, value) in fields {
            base[key] = value.clone();
        }
    }
    base
}

pub fn horizontal() -> Vec<chart_pattern_async::FeatureSlot> {
    vec![chart_pattern_async::FeatureSlot::new(
        "patternAnalysis",
        Family::Horizontal,
    )]
}

pub fn frozen(
    features: Vec<chart_pattern_async::FeatureSlot>,
    shared: bool,
    levels: Option<Value>,
) -> Context {
    Context {
        features,
        shared,
        executor: None,
        levels,
    }
}

pub fn ready(data: &Value) -> Value {
    let mut output = data.clone();
    let revision = data.get("dataRevision").cloned().unwrap_or(Value::Null);
    let candles = data.get("candles").cloned().unwrap_or(Value::Null);
    output["patternAnalysis"] = json!({
        "enabled": true,
        "sourceStatus": "ready",
        "timeline": [revision],
        "candles": candles,
    });
    output
}

pub fn ready_attach() -> AttachFn {
    Arc::new(|data| Ok(ready(data)))
}

/// 시험마다 값을 바꿀 수 있는 `PatternServices` 대역.
pub struct TestServices {
    pub gates: Mutex<Vec<Family>>,
    pub shared: Mutex<bool>,
    pub supported: Mutex<bool>,
    pub evidence_supported: Mutex<bool>,
    pub executor: Mutex<Option<Arc<dyn PatternExecutor>>>,
    pub settings: Mutex<Option<Value>>,
    pub evidence: Mutex<Option<Value>>,
}

impl Default for TestServices {
    fn default() -> Self {
        Self {
            gates: Mutex::new(Vec::new()),
            shared: Mutex::new(false),
            supported: Mutex::new(true),
            evidence_supported: Mutex::new(true),
            executor: Mutex::new(None),
            settings: Mutex::new(None),
            evidence: Mutex::new(None),
        }
    }
}

impl TestServices {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn gates(self, families: &[Family]) -> Self {
        *self.gates.lock().expect("gates") = families.to_vec();
        self
    }

    pub fn shared(self, value: bool) -> Self {
        *self.shared.lock().expect("shared") = value;
        self
    }

    pub fn supported(self, value: bool) -> Self {
        *self.supported.lock().expect("supported") = value;
        self
    }

    pub fn evidence_supported(self, value: bool) -> Self {
        *self.evidence_supported.lock().expect("evidence") = value;
        self
    }

    pub fn executor(self, executor: Arc<dyn PatternExecutor>) -> Self {
        *self.executor.lock().expect("executor") = Some(executor);
        self
    }

    pub fn settings(self, value: Value) -> Self {
        *self.settings.lock().expect("settings") = Some(value);
        self
    }

    pub fn evidence(self, value: Value) -> Self {
        *self.evidence.lock().expect("evidence result") = Some(value);
        self
    }
}

impl PatternServices for TestServices {
    fn gate(&self, family: Family) -> Result<bool, Error> {
        Ok(self
            .gates
            .lock()
            .map_err(|_| Error::Poisoned)?
            .contains(&family))
    }

    fn shared_enabled(&self) -> Result<bool, Error> {
        Ok(*self.shared.lock().map_err(|_| Error::Poisoned)?)
    }

    fn supported(&self, _symbol: &str, _timeframe: &str, _family: Family) -> bool {
        self.supported.lock().is_ok_and(|value| *value)
    }

    fn evidence_supported(&self, _symbol: &str, _timeframe: &str) -> bool {
        self.evidence_supported.lock().is_ok_and(|value| *value)
    }

    fn freeze(&self) -> Result<Arc<dyn PatternExecutor>, Error> {
        self.executor
            .lock()
            .map_err(|_| Error::Poisoned)?
            .as_ref()
            .map(Arc::clone)
            .ok_or(Error::InvalidPayload("pattern-store-required"))
    }

    fn settings(&self, _symbol: &str, _timeframe: &str) -> Result<Value, Error> {
        self.settings
            .lock()
            .map_err(|_| Error::Poisoned)?
            .clone()
            .ok_or(Error::InvalidPayload("pattern-settings-required"))
    }

    fn evaluate_evidence(&self, _payload: &Value) -> Result<Value, Error> {
        self.evidence
            .lock()
            .map_err(|_| Error::Poisoned)?
            .clone()
            .ok_or(Error::EvidenceUnavailable)
    }
}

pub type ExecutorFn =
    Arc<dyn Fn(Family, &Value, Option<&Value>) -> Result<Value, Error> + Send + Sync>;

pub struct FnExecutor(pub ExecutorFn);

impl PatternExecutor for FnExecutor {
    fn evaluate(
        &self,
        family: Family,
        payload: &Value,
        levels: Option<&Value>,
    ) -> Result<Value, Error> {
        (self.0)(family, payload, levels)
    }
}

pub struct ClockCell(pub Arc<Mutex<f64>>);

impl ClockCell {
    pub fn new(value: f64) -> Self {
        Self(Arc::new(Mutex::new(value)))
    }

    pub fn set(&self, value: f64) {
        if let Ok(mut current) = self.0.lock() {
            *current = value;
        }
    }

    pub fn add(&self, delta: f64) {
        if let Ok(mut current) = self.0.lock() {
            *current += delta;
        }
    }

    pub fn clock(&self) -> Clock {
        let value = Arc::clone(&self.0);
        Arc::new(move || value.lock().map_or(0.0, |current| *current))
    }
}

pub struct Ids(pub Arc<AtomicU64>);

impl Ids {
    pub fn new(start: u64) -> Self {
        Self(Arc::new(AtomicU64::new(start)))
    }

    pub fn source(&self) -> IdSource {
        let value = Arc::clone(&self.0);
        Arc::new(move || format!("{:032x}", value.fetch_add(1, Ordering::Relaxed)))
    }
}

pub fn options(
    ids: &Ids,
    clock: &ClockCell,
    max_jobs: usize,
    max_queue: usize,
    ttl: f64,
) -> Options {
    Options {
        clock: clock.clock(),
        ids: ids.source(),
        max_jobs,
        max_queue,
        ttl,
    }
}

/// 작업자가 계산에 들어왔음을 알리고, 시험이 풀 때까지 붙잡는 실제 장벽.
pub struct Gate {
    entered: Arc<(Mutex<bool>, Condvar)>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl Gate {
    pub fn new() -> Self {
        Self {
            entered: Arc::new((Mutex::new(false), Condvar::new())),
            release: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    pub fn attach(&self) -> AttachFn {
        let entered = Arc::clone(&self.entered);
        let release = Arc::clone(&self.release);
        Arc::new(move |data| {
            let (lock, condition) = &*entered;
            let mut arrived = lock.lock().map_err(|_| Error::Poisoned)?;
            *arrived = true;
            condition.notify_all();
            drop(arrived);
            let (lock, condition) = &*release;
            let mut released = lock.lock().map_err(|_| Error::Poisoned)?;
            while !*released {
                released = condition.wait(released).map_err(|_| Error::Poisoned)?;
            }
            Ok(ready(data))
        })
    }

    pub fn wait_entered(&self) {
        let (lock, condition) = &*self.entered;
        if let Ok(mut arrived) = lock.lock() {
            while !*arrived {
                arrived = match condition.wait(arrived) {
                    Ok(arrived) => arrived,
                    Err(_) => return,
                };
            }
        }
    }

    pub fn release(&self) {
        let (lock, condition) = &*self.release;
        if let Ok(mut released) = lock.lock() {
            *released = true;
            condition.notify_all();
        }
    }
}

pub fn object(value: &Value) -> &Map<String, Value> {
    value.as_object().expect("객체")
}
