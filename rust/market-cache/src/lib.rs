//! 명시한 저장소·시계·수집기만 쓰는 공유 시장 캐시. 제품 Python/JS 위임은 없다.
use chart_market_store::{epoch, revision, MarketStore, StoreError, CALCULATION_VERSION};
pub use chart_request_scheduler::{
    CollectionDeferred, JobError, Owner, QueueBusy, RequestScheduler,
};
use serde_json::{json, Map, Value};
use std::error::Error;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;
pub type Source = Arc<dyn Fn(bool) -> Result<Value, JobError> + Send + Sync>;
pub type CachePredicate = Arc<dyn Fn(&Value) -> Result<bool, JobError> + Send + Sync>;
pub type BusyFactory = Arc<dyn Fn(&str) -> QueueBusy + Send + Sync>;

pub struct CacheConfig {
    pub clock: Clock,
    pub wait_seconds: f64,
    pub stale_wait_seconds: Option<f64>,
    /// 캐시 자체가 만드는 `collecting`/enqueue 거절 오류의 시계 주입 접점.
    pub busy_factory: BusyFactory,
}
impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            clock: Arc::new(|| match SystemTime::now().duration_since(UNIX_EPOCH) {
                Ok(d) => d.as_secs_f64(),
                Err(e) => -e.duration().as_secs_f64(),
            }),
            wait_seconds: 15.0,
            stale_wait_seconds: None,
            busy_factory: Arc::new(|reason| QueueBusy::new(reason)),
        }
    }
}

#[derive(Clone, Default)]
pub struct LookupOptions {
    pub force: bool,
    pub background: bool,
    pub prefer_stale: bool,
    pub priority: Option<i64>,
    pub cache_ok: Option<CachePredicate>,
    /// 원천이 일치하는 저장본만 재사용한다. 기존 자료는 삭제하지 않는다.
    pub cache_source: Option<&'static str>,
    pub owner: Option<Owner>,
}

/// 원본 예외 필드와 실패 전 마지막 성공 시각. 공급처의 원래 오류는 `error`에 남는다.
#[derive(Clone, Debug)]
pub struct CacheError {
    pub error: Box<JobError>,
    pub last_success_at: Option<Value>,
    pub name: String,
}
impl CacheError {
    pub fn named(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error: Box::new(JobError::failed(message)),
            last_success_at: None,
            name: name.into(),
        }
    }
    pub fn from_job(error: JobError) -> Self {
        if let JobError::Failed(original) = &error {
            if let Some(cache) = original.downcast_ref::<Self>() {
                return cache.clone();
            }
        }
        let name = match &error {
            JobError::QueueBusy(_) => "QueueBusy",
            JobError::Deferred(_) => "CollectionDeferred",
            JobError::Failed(error) if error.is::<chart_request_scheduler::SelfJoin>() => {
                "RuntimeError"
            }
            JobError::Failed(_) => "Error",
        }
        .to_string();
        Self {
            error: Box::new(error),
            last_success_at: None,
            name,
        }
    }
    pub fn to_json(&self) -> Value {
        let mut fields = json!({"name": self.name, "message": self.to_string(), "lastSuccessAt": self.last_success_at});
        if let JobError::QueueBusy(busy) = self.error.as_ref() {
            fields["reason"] = json!(busy.reason);
            fields["retryAt"] = json!(busy.retry_at);
            fields["code"] = json!(busy.code);
            fields["status"] = json!(busy.status);
            fields["retryAfter"] = json!(busy.retry_after);
        }
        fields
    }
    fn into_job(self) -> JobError {
        if self.error.is_deferred() {
            *self.error
        } else {
            JobError::from_error(self)
        }
    }
}
impl fmt::Display for CacheError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(out)
    }
}
impl Error for CacheError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.error)
    }
}
impl From<StoreError> for CacheError {
    fn from(error: StoreError) -> Self {
        let name = match &error {
            StoreError::InvalidInput(_) => "ValueError",
            _ => "StoreError",
        }
        .to_string();
        Self {
            error: Box::new(JobError::from_error(error)),
            last_success_at: None,
            name,
        }
    }
}

#[derive(Default)]
struct Stats {
    cache_hits: u64,
    source_collections: u64,
    stale_served: u64,
}
struct Inner {
    store: Mutex<Option<Arc<MarketStore>>>,
    scheduler: RequestScheduler,
    clock: Clock,
    busy_factory: BusyFactory,
    stale_wait_seconds: f64,
    stats: Mutex<Stats>,
}
#[derive(Clone)]
pub struct MarketCache {
    inner: Arc<Inner>,
}

// 이 잠금 안에서는 사용자 콜백을 실행하지 않는다. 오염된 통계 잠금도 복구한다.
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    match value.lock() {
        Ok(guard) => guard,
        Err(error) => error.into_inner(),
    }
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}
fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}
fn attribute_error(value: &Value, attribute: &str) -> CacheError {
    CacheError::named(
        "AttributeError",
        format!(
            "'{}' object has no attribute '{attribute}'",
            type_name(value)
        ),
    )
}
fn object(value: &mut Value) -> Result<&mut Map<String, Value>, CacheError> {
    if !value.is_object() {
        return Err(attribute_error(value, "update"));
    }
    value
        .as_object_mut()
        .ok_or_else(|| CacheError::named("AttributeError", "object-required"))
}
fn rounded_age(age: f64) -> Value {
    // Python round(x, 1)은 이진 입력을 십진수 한 자리로 반올림한다.
    match format!("{age:.1}").parse::<f64>() {
        Ok(n) => json!(n),
        Err(_) => Value::Null,
    }
}
fn fetched_epoch(value: &Value) -> Result<f64, CacheError> {
    let stamp = value
        .as_str()
        .ok_or_else(|| attribute_error(value, "replace"))?;
    epoch(stamp).map_err(|error| {
        if matches!(error, StoreError::InvalidInput("source-time-invalid")) {
            CacheError::named("ValueError", format!("Invalid isoformat string: '{stamp}'"))
        } else {
            CacheError::from(error)
        }
    })
}

impl MarketCache {
    pub fn open(path: &Path, config: CacheConfig) -> Result<Self, CacheError> {
        Ok(Self {
            inner: Arc::new(Inner {
                store: Mutex::new(Some(Arc::new(MarketStore::open(path)?))),
                scheduler: RequestScheduler::with_busy_factory(
                    config.wait_seconds,
                    32,
                    None,
                    config.busy_factory.clone(),
                ),
                stale_wait_seconds: config
                    .stale_wait_seconds
                    .unwrap_or(config.wait_seconds.min(4.0)),
                clock: config.clock,
                busy_factory: config.busy_factory,
                stats: Mutex::new(Stats::default()),
            }),
        })
    }
    pub fn key(&self, provider: &str, symbol: &str, timeframe: &str) -> String {
        chart_market_store::snapshot_key(provider, symbol, timeframe)
    }
    pub fn lane(provider: &str, timeframe: &str) -> String {
        match timeframe {
            "M5" | "M15" | "M30" | "H1" | "H2" | "H4" => format!("{provider}:h4"),
            _ => provider.into(),
        }
    }
    pub fn scheduler(&self) -> &RequestScheduler {
        &self.inner.scheduler
    }
    pub fn store(&self) -> Result<Arc<MarketStore>, CacheError> {
        lock(&self.inner.store).as_ref().cloned().ok_or_else(|| {
            CacheError::named("ProgrammingError", "Cannot operate on a closed database.")
        })
    }
    fn age(&self, hit: &Value) -> Option<f64> {
        fetched_epoch(hit.get("fetchedAt")?)
            .ok()
            .map(|stamp| (self.inner.clock)() - stamp)
    }
    fn cached(&self, hit: &Value, force: bool) -> Option<Value> {
        let age = self.age(hit)?;
        if !truthy(hit) || !(0.0..if force { 10.0 } else { 30.0 }).contains(&age) {
            return None;
        }
        lock(&self.inner.stats).cache_hits += 1;
        let mut out = hit.clone();
        out["cacheHit"] = json!(true);
        out["cacheAge"] = rounded_age(age);
        out["stale"] = json!(false);
        Some(out)
    }
    fn saved(&self, key: &str, options: &LookupOptions) -> Result<Option<Value>, CacheError> {
        Ok(self.store()?.get(key)?.filter(|hit| {
            truthy(hit)
                && options
                    .cache_source
                    .is_none_or(|source| hit.get("source").and_then(Value::as_str) == Some(source))
        }))
    }
    fn reusable(
        &self,
        hit: Option<&Value>,
        options: &LookupOptions,
    ) -> Result<Option<Value>, CacheError> {
        let Some(hit) = hit.filter(|hit| truthy(hit)) else {
            return Ok(None);
        };
        match &options.cache_ok {
            None => Ok(self.cached(hit, options.force)),
            Some(predicate) => {
                if !predicate(hit).map_err(CacheError::from_job)? {
                    return Ok(None);
                }
                let age = self.age(hit);
                lock(&self.inner.stats).cache_hits += 1;
                let mut out = hit.clone();
                out["cacheHit"] = json!(true);
                out["cacheAge"] = json!(age);
                out["stale"] = json!(false);
                Ok(Some(out))
            }
        }
    }
    pub fn stale(&self, key: &str, error: QueueBusy, force: bool) -> Result<Value, CacheError> {
        self.saved_or_stale(
            key,
            error,
            &LookupOptions {
                force,
                ..Default::default()
            },
        )
    }
    fn saved_or_stale(
        &self,
        key: &str,
        error: QueueBusy,
        options: &LookupOptions,
    ) -> Result<Value, CacheError> {
        let hit = self
            .saved(key, options)?
            .ok_or_else(|| CacheError::from_job(JobError::QueueBusy(error.clone())))?;
        if let Some(fresh) = self.cached(&hit, options.force) {
            return Ok(fresh);
        }
        let age = self.age(&hit);
        lock(&self.inner.stats).stale_served += 1;
        let mut out = hit;
        out["cacheHit"] = json!(true);
        out["cacheAge"] = age
            .map(|age| rounded_age(age.max(0.0)))
            .unwrap_or(Value::Null);
        out["stale"] = json!(true);
        out["staleReason"] = json!(error.reason);
        out["retryAt"] = json!(error.retry_at);
        out["lastSuccessAt"] = out
            .get("lastSuccessAt")
            .filter(|value| truthy(value))
            .cloned()
            .or_else(|| out.get("fetchedAt").cloned())
            .unwrap_or(Value::Null);
        out["note"] = json!("이전 저장값 표시 · 새 자료 수집 중");
        Ok(out)
    }
    fn collect(
        &self,
        key: &str,
        provider: &str,
        source: &Source,
        options: &LookupOptions,
    ) -> Result<Value, CacheError> {
        let hit = self.saved(key, options)?;
        if let Some(ready) = self.reusable(hit.as_ref(), options)? {
            return Ok(ready);
        }
        let collect = || -> Result<Value, CacheError> {
            let mut payload = source(options.force).map_err(CacheError::from_job)?;
            if !payload.is_object() {
                return Err(attribute_error(&payload, "get"));
            }
            let stamp = payload
                .get("fetchedAt")
                .filter(|v| truthy(v))
                .cloned()
                .ok_or_else(|| CacheError::named("ValueError", "source-fetched-at-required"))?;
            fetched_epoch(&stamp)?;
            let fields = object(&mut payload)?;
            fields.entry("source").or_insert(json!(provider));
            if options
                .cache_source
                .is_some_and(|source| fields["source"].as_str() != Some(source))
            {
                return Err(CacheError::named("ValueError", "source-mismatch"));
            }
            let data_revision = match fields.get("dataRevision").filter(|v| truthy(v)) {
                Some(value) => value.clone(),
                None => revision(
                    fields
                        .get("candles")
                        .ok_or_else(|| CacheError::named("KeyError", "'candles'"))?,
                )?
                .into(),
            };
            let snapshot = revision(&json!([key, data_revision, stamp]))?;
            fields.insert("dataRevision".into(), data_revision.clone());
            fields.insert("snapshotId".into(), json!(snapshot));
            fields.insert("cacheHit".into(), json!(false));
            fields.insert("cacheAge".into(), json!(0));
            fields.insert("stale".into(), json!(false));
            fields.insert("lastSuccessAt".into(), stamp.clone());
            fields.insert("calculationVersion".into(), json!(CALCULATION_VERSION));
            for name in ["weekly", "monthly"] {
                if let Some(extra) = fields.get_mut(name) {
                    let extra = object(extra)?;
                    extra.insert("dataRevision".into(), data_revision.clone());
                    extra.insert("snapshotId".into(), json!(snapshot));
                    extra.insert("lastSuccessAt".into(), stamp.clone());
                    extra.insert("source".into(), json!(provider));
                    extra.insert("calculationVersion".into(), json!(CALCULATION_VERSION));
                }
            }
            self.store()?.put(key, &payload)?;
            lock(&self.inner.stats).source_collections += 1;
            Ok(payload)
        };
        collect().map_err(|mut error| {
            if let Some(hit) = hit.filter(truthy) {
                match hit.get("fetchedAt") {
                    Some(stamp) => error.last_success_at = Some(stamp.clone()),
                    None => return CacheError::named("KeyError", "'fetchedAt'"),
                }
            }
            error
        })
    }
    pub fn lookup(
        &self,
        provider: &str,
        symbol: &str,
        timeframe: &str,
        source: Source,
        options: LookupOptions,
    ) -> Result<Value, CacheError> {
        let key = self.key(provider, symbol, timeframe);
        let hit = self.saved(&key, &options)?;
        if let Some(ready) = self.reusable(hit.as_ref(), &options)? {
            return Ok(ready);
        }
        let cache = self.clone();
        let job_key = key.clone();
        let job_provider = provider.to_string();
        let job_options = options.clone();
        let job = Arc::new(move || {
            cache
                .collect(&job_key, &job_provider, &source, &job_options)
                .map_err(CacheError::into_job)
        });
        let lane = Self::lane(provider, timeframe);
        if options.prefer_stale && hit.as_ref().is_some_and(truthy) && !options.force {
            let reason = match self.scheduler().enqueue_with_priority(&key, &lane, job, 2) {
                Ok(_) => "collecting".to_string(),
                Err(JobError::QueueBusy(error)) => error.reason,
                Err(error) => return Err(CacheError::from_job(error)),
            };
            return self.saved_or_stale(&key, (self.inner.busy_factory)(&reason), &options);
        }
        let wait = if hit.as_ref().is_some_and(truthy) && self.scheduler().in_flight(&key) {
            Some(self.inner.stale_wait_seconds)
        } else {
            None
        };
        match self.scheduler().execute_with(
            &key,
            &lane,
            job,
            options
                .priority
                .unwrap_or(if options.force { 0 } else { 1 }),
            options.background,
            wait,
            options.owner.as_ref(),
        ) {
            Ok(value) => Ok(value),
            Err(error) => {
                let mut error = CacheError::from_job(error);
                if let JobError::QueueBusy(busy) = error.error.as_ref() {
                    if options.cache_ok.is_some() {
                        return Err(error);
                    }
                    return self.saved_or_stale(&key, busy.clone(), &options);
                }
                if let Some(hit) = self.saved(&key, &options)? {
                    error.last_success_at = Some(
                        hit.get("fetchedAt")
                            .cloned()
                            .ok_or_else(|| CacheError::named("KeyError", "'fetchedAt'"))?,
                    );
                }
                Err(error)
            }
        }
    }
    pub fn snapshot(&self) -> Value {
        let stats = lock(&self.inner.stats);
        json!({"enabled": true, "cacheHits": stats.cache_hits, "sourceCollections": stats.source_collections,
               "staleServed": stats.stale_served, "queue": self.scheduler().snapshot()})
    }
    pub fn close(&self) -> Result<(), CacheError> {
        self.scheduler().close().map_err(CacheError::from_job)?;
        if !self.scheduler().any_worker_alive() {
            lock(&self.inner.store).take();
        }
        Ok(())
    }
}

pub fn diagnostics(enabled: bool, instance: Option<&MarketCache>) -> Value {
    if !enabled {
        json!({"enabled": false})
    } else {
        instance.map(MarketCache::snapshot).unwrap_or_else(
            || json!({"enabled": true, "queue": {"inFlight": 0, "pendingCount": 0}}),
        )
    }
}
