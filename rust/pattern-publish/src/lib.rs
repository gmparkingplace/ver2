//! 주입된 주식 봉에서 수평선·깃발·삼각·구조 계산, 사건 조정, 불변 근거 게시를 연결한다.
//!
//! `new`는 기존 수평선 전용 동작을 그대로 유지한다. `with_engines`는 다른 사람이
//! 구현하는 세 순수 엔진을 함수 포인터로 주입받아 같은 게시 경로를 네 계열에 쓴다.
//! 엔진이 없는데 지원 계열을 계산하려 하면 가짜 성공을 만들지 않고 오류를 돌려준다.
#![forbid(unsafe_code)]
mod reconcile;
use chart_market_store::{epoch, pattern_publish, revision, MarketStore, StoreError};
use chart_market_universe::is_coin;
use chart_pattern_api::{result_key, settings, settings_key, supported, window, Features};
use chart_pattern_engine::{analyze_json, JsonParams};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// 세 새 순수 엔진의 공개 서명. `chart_pattern_engine::JsonParams`를 그대로 받는다.
pub type AnalyzeFamily =
    for<'a, 'b> fn(&'a Value, JsonParams<'b>) -> std::result::Result<Value, String>;

/// 수평선 이외 세 계열의 실제 계산기. 기본값·대체 구현을 두지 않는다.
#[derive(Clone, Copy)]
pub struct FamilyEngines {
    pub flag: AnalyzeFamily,
    pub triangle: AnalyzeFamily,
    pub structure: AnalyzeFamily,
}

impl FamilyEngines {
    pub fn new(flag: AnalyzeFamily, triangle: AnalyzeFamily, structure: AnalyzeFamily) -> Self {
        Self {
            flag,
            triangle,
            structure,
        }
    }
    fn get(self, family: Family) -> Option<AnalyzeFamily> {
        match family {
            Family::Horizontal => None,
            Family::Flag => Some(self.flag),
            Family::Triangle => Some(self.triangle),
            Family::Structure => Some(self.structure),
        }
    }
}

/// 원본 `pattern_service.evaluate`의 `family` 인자와 같은 네 계열.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Horizontal,
    Flag,
    Triangle,
    Structure,
}

impl Family {
    pub const ALL: [Self; 4] = [
        Self::Horizontal,
        Self::Flag,
        Self::Triangle,
        Self::Structure,
    ];
    /// 원본의 저장 키·지원 검사에 쓰는 이름.
    pub fn name(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Flag => "flag",
            Self::Triangle => "triangle",
            Self::Structure => "structure",
        }
    }
    /// 원본 `attach`가 붙이는 결과 필드 이름.
    pub fn field(self) -> &'static str {
        match self {
            Self::Horizontal => "patternAnalysis",
            Self::Flag => "flagAnalysis",
            Self::Triangle => "triangleAnalysis",
            Self::Structure => "structureAnalysis",
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Store(StoreError),
    Engine(chart_pattern_engine::Error),
    /// 주입 엔진이 돌려준 원본과 같은 안정 문구.
    Family(Family, String),
    /// 해당 계열 엔진이 주입되지 않았다. 기본 성공으로 대체하지 않는다.
    Unavailable(Family),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(e) => e.fmt(f),
            Self::Engine(e) => e.fmt(f),
            Self::Family(_, message) => f.write_str(message),
            Self::Unavailable(family) => write!(f, "engine-unavailable:{}", family.name()),
        }
    }
}
impl std::error::Error for Error {}
impl From<StoreError> for Error {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}
impl From<chart_pattern_engine::Error> for Error {
    fn from(e: chart_pattern_engine::Error) -> Self {
        Self::Engine(e)
    }
}
pub type Result<T> = std::result::Result<T, Error>;
fn bad() -> StoreError {
    StoreError::InvalidInput("invalid-request")
}
fn need<'a>(v: &'a Value, key: &str) -> chart_market_store::Result<&'a Value> {
    v.get(key).ok_or_else(bad)
}
fn text<'a>(v: &'a Value, key: &str) -> chart_market_store::Result<&'a str> {
    need(v, key)?.as_str().ok_or_else(bad)
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn iso(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(
        if now.timestamp_subsec_micros() == 0 {
            SecondsFormat::Secs
        } else {
            SecondsFormat::Micros
        },
        false,
    )
}
fn read(tx: &Transaction<'_>, table: &str, key: &str) -> chart_market_store::Result<Option<Value>> {
    let body: Option<String> = tx
        .query_row(
            &format!("SELECT value FROM {table} WHERE key=?"),
            [key],
            |r| r.get(0),
        )
        .optional()?;
    body.map(|s| serde_json::from_str(&s).map_err(StoreError::from))
        .transpose()
}
/// 엔진 계산은 끝났으나 저장소 게시 여부는 아직 확정하지 않은 작업이다.
pub struct Prepared {
    store: Arc<MarketStore>,
    family: Family,
    payload: Value,
    result: Value,
    previous: Option<Value>,
    key: String,
    signature: String,
    next_signature: String,
    cutoff: Value,
    eligible: bool,
    cached: bool,
    now: String,
}
impl Prepared {
    /// 준비한 계열. `publish`는 이 값을 재조정 웜업에 쓴다.
    pub fn family(&self) -> Family {
        self.family
    }
}
/// 동일 저장소를 쓰는 호출자들은 하나의 게시자를 공유한다. 최근 계산 8개를 보관한다.
pub struct PatternPublisher {
    store: Arc<MarketStore>,
    cache: Mutex<Vec<(String, Value)>>,
    engines: Option<FamilyEngines>,
}

/// 기존 앱·시험이 쓰는 이름. `new`는 수평선 전용 동작을 유지한다.
pub type HorizontalPublisher = PatternPublisher;

impl PatternPublisher {
    /// 수평선만 계산하는 기존 게시자. 다른 계열 계산은 `Unavailable`이다.
    pub fn new(store: Arc<MarketStore>) -> Self {
        Self {
            store,
            cache: Mutex::new(Vec::new()),
            engines: None,
        }
    }
    /// 세 새 순수 엔진을 주입해 네 계열을 같은 게시 경로로 처리한다.
    pub fn with_engines(store: Arc<MarketStore>, engines: FamilyEngines) -> Self {
        Self {
            store,
            cache: Mutex::new(Vec::new()),
            engines: Some(engines),
        }
    }
    pub fn evaluate(&self, payload: &Value, now: DateTime<Utc>) -> Result<Value> {
        self.evaluate_family(Family::Horizontal, payload, now)
    }
    pub fn prepare(&self, payload: &Value, now: DateTime<Utc>) -> Result<Prepared> {
        self.prepare_family(Family::Horizontal, payload, now)
    }
    pub fn evaluate_with_levels(
        &self,
        payload: &Value,
        now: DateTime<Utc>,
        levels: Option<&Value>,
    ) -> Result<Value> {
        self.evaluate_family_with_levels(Family::Horizontal, payload, now, levels)
    }
    /// 비동기 제출 시 고정한 설정은 원본 levels_override처럼 저장 설정보다 우선한다.
    pub fn prepare_with_levels(
        &self,
        payload: &Value,
        now: DateTime<Utc>,
        levels_override: Option<&Value>,
    ) -> Result<Prepared> {
        self.prepare_family_with_levels(Family::Horizontal, payload, now, levels_override)
    }
    pub fn evaluate_family(
        &self,
        family: Family,
        payload: &Value,
        now: DateTime<Utc>,
    ) -> Result<Value> {
        self.evaluate_family_with_levels(family, payload, now, None)
    }
    pub fn evaluate_family_with_levels(
        &self,
        family: Family,
        payload: &Value,
        now: DateTime<Utc>,
        levels_override: Option<&Value>,
    ) -> Result<Value> {
        self.publish(self.prepare_family_with_levels(family, payload, now, levels_override)?)
    }
    pub fn prepare_family(
        &self,
        family: Family,
        payload: &Value,
        now: DateTime<Utc>,
    ) -> Result<Prepared> {
        self.prepare_family_with_levels(family, payload, now, None)
    }
    /// 원본 `evaluate` 한 번과 같은 준비 단계. 설정은 수평선만 읽는다.
    pub fn prepare_family_with_levels(
        &self,
        family: Family,
        payload: &Value,
        now: DateTime<Utc>,
        levels_override: Option<&Value>,
    ) -> Result<Prepared> {
        let symbol = text(payload, "symbol")?;
        let tf = payload.get("tf").and_then(Value::as_str).unwrap_or("D");
        let unsupported_symbol = !supported(symbol, tf, family.name());
        let empty = Vec::new();
        let rows = if unsupported_symbol {
            &empty
        } else {
            need(payload, "candles")?.as_array().ok_or_else(bad)?
        };
        // 원본은 비코인 분봉에만 연속성 메타데이터를 요구한다. 코인은 24/7이다.
        let unsupported = if unsupported_symbol {
            Some(
                json!({"enabled":true,"symbol":symbol,"timeframe":tf,"sourceStatus":"unsupported"}),
            )
        } else if tf != "D"
            && !is_coin(symbol)
            && rows.iter().any(|r| r.get("missingBarsBefore").is_none())
        {
            Some(
                json!({"enabled":true,"symbol":symbol,"timeframe":tf,"sourceStatus":"unsupported","reason":"session-continuity-required"}),
            )
        } else {
            None
        };
        if let Some(result) = unsupported {
            return Ok(Prepared {
                store: self.store.clone(),
                family,
                payload: payload.clone(),
                result,
                previous: None,
                key: String::new(),
                signature: String::new(),
                next_signature: String::new(),
                cutoff: Value::Null,
                eligible: false,
                cached: true,
                now: iso(now),
            });
        }
        let (levels, key, previous) = self.store.transaction(|tx| {
            let levels = if family == Family::Horizontal {
                if let Some(levels) = levels_override {
                    settings(Some(levels))?
                } else {
                    let value = read(tx, "entries", &settings_key(symbol, tf))?;
                    settings(value.as_ref().and_then(|v| v.get("levels")))?
                }
            } else {
                // 원본 flag/triangle/structure는 저장 설정을 읽지 않고 levels({})를 쓴다.
                json!({})
            };
            let key = result_key(symbol, &levels, family.name(), tf)?;
            let previous = read(tx, "pattern_results", &key)?;
            Ok((levels, key, previous))
        })?;
        let source = text(payload, "fetchedAt")?;
        let mut eligible = payload["marketSession"]["state"]
            .as_str()
            .is_some_and(|s| s != "unknown")
            && !truth(&payload["stale"])
            && !truth(&payload["lastError"])
            && (truth(&payload["lastConfirmedTime"]) || truth(&payload["snapshotEligible"]));
        if let Some(prior) = &previous {
            if epoch(text(prior, "sourceFetchedAt")?)? > epoch(source)? {
                eligible = false;
            }
        }
        let age = chart_market_store::seconds_from_micros(now.timestamp_micros()) - epoch(source)?;
        let provisional =
            eligible && truth(&payload["snapshotEligible"]) && (0.0..=90.0).contains(&age);
        let cutoff = if eligible {
            payload
                .get("lastConfirmedTime")
                .cloned()
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let hash = revision(&Value::Array(rows.clone()))?;
        let signature_for = |prior: &Value| {
            revision(&json!([
                key,
                payload["dataRevision"],
                hash,
                cutoff,
                provisional,
                eligible,
                payload["nextConfirmationAt"],
                payload["confirmedPolicy"],
                prior
            ]))
        };
        let signature = signature_for(
            &previous
                .as_ref()
                .map_or(Value::Null, |v| v["dataRevision"].clone()),
        )?;
        let next_signature = signature_for(&payload["dataRevision"])?;
        let cached = self
            .cache
            .lock()
            .map_err(|_| StoreError::LockPoisoned)?
            .iter()
            .find(|(k, _)| k == &signature)
            .map(|(_, v)| v.clone());
        let reused = cached.is_some();
        let mut result = match cached {
            Some(v) => v,
            None => self.analyze(
                family,
                rows,
                JsonParams {
                    symbol,
                    timeframe: tf,
                    confirmed_through: (!cutoff.is_null()).then_some(&cutoff),
                    provisional,
                    levels: Some(&levels),
                    profile: "balanced",
                },
            )?,
        };
        for (k, v) in [
            ("enabled", json!(true)),
            ("dataRevision", need(payload, "dataRevision")?.clone()),
            ("sourceFetchedAt", json!(source)),
            ("evaluatedAt", json!(iso(now))),
            (
                "sourceStatus",
                json!(if eligible { "ready" } else { "paused" }),
            ),
            ("provisionalEligible", json!(provisional)),
            (
                "sessionPolicy",
                payload
                    .get("confirmedPolicy")
                    .cloned()
                    .unwrap_or(json!("market-calendar")),
            ),
        ] {
            result[k] = v;
        }
        Ok(Prepared {
            store: self.store.clone(),
            family,
            payload: payload.clone(),
            result,
            previous,
            key,
            signature,
            next_signature,
            cutoff,
            eligible,
            cached: reused,
            now: iso(now),
        })
    }
    fn analyze(&self, family: Family, rows: &[Value], params: JsonParams<'_>) -> Result<Value> {
        match family {
            Family::Horizontal => Ok(analyze_json(rows, params)?),
            Family::Flag | Family::Triangle | Family::Structure => {
                let engines = self.engines.ok_or(Error::Unavailable(family))?;
                let engine = engines.get(family).ok_or(Error::Unavailable(family))?;
                // 주입 엔진의 공개 서명은 봉 배열을 `&Value`로 받는다.
                let candles = Value::Array(rows.to_vec());
                engine(&candles, params).map_err(|message| Error::Family(family, message))
            }
        }
    }
    pub fn publish(&self, mut work: Prepared) -> Result<Value> {
        if !Arc::ptr_eq(&self.store, &work.store) {
            return Err(StoreError::InvalidInput("prepared-store-mismatch").into());
        }
        if work.key.is_empty() {
            return Ok(work.result);
        }
        if !work.cached && work.eligible {
            let published = self.store.transaction(|tx| {
                let current = read(tx, "pattern_results", &work.key)?;
                let source_epoch = epoch(text(&work.payload, "fetchedAt")?)?;
                let newer = current
                    .as_ref()
                    .map(|v| epoch(text(v, "sourceFetchedAt")?))
                    .transpose()?
                    .is_some_and(|t| t > source_epoch);
                if current.as_ref().map(|v| &v["dataRevision"])
                    != work.previous.as_ref().map(|v| &v["dataRevision"])
                    || newer
                {
                    return Ok(false);
                }
                let mut pairs = reconcile::pairs(
                    &mut work.result,
                    &work.payload,
                    work.previous.as_ref(),
                    &work.cutoff,
                    &work.now,
                    work.family,
                )?;
                pattern_publish(tx, &work.key, &mut work.result, &mut pairs)?;
                Ok(true)
            })?;
            if published {
                self.remember(work.signature.clone(), work.result.clone())?;
                self.remember(work.next_signature.clone(), work.result.clone())?;
            }
        } else if !work.cached {
            self.remember(work.signature.clone(), work.result.clone())?;
        }
        let rule = text(&work.result, "ruleVersion")?;
        let reference = work.result["timeline"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(|v| v.get("barTime"));
        work.result["recentEvents"] = self
            .store
            .pattern_recent(text(&work.payload, "symbol")?, 20, Some(rule), reference)?
            .into();
        window::project(&mut work.result)?;
        Ok(work.result)
    }
    fn remember(&self, key: String, value: Value) -> Result<()> {
        let mut cache = self.cache.lock().map_err(|_| StoreError::LockPoisoned)?;
        cache.retain(|(k, _)| k != &key);
        cache.push((key, value));
        if cache.len() > 8 {
            cache.remove(0);
        }
        Ok(())
    }
    /// 기존 수평선 전용 `attach` 계약. 네 계열은 `attach_features`를 쓴다.
    pub fn attach(
        &self,
        payload: &Value,
        now: DateTime<Utc>,
        enabled: bool,
        shared_cache: bool,
    ) -> Result<Value> {
        if !enabled {
            return Ok(payload.clone());
        }
        let features = Features::parse("horizontal").ok_or_else(bad)?;
        self.attach_features(payload, now, features, shared_cache)
    }
    /// `Features`의 네 비트 순서대로 결과 필드를 붙인다. 계열별 오류는 원본처럼 분류한다.
    pub fn attach_features(
        &self,
        payload: &Value,
        now: DateTime<Utc>,
        features: Features,
        shared_cache: bool,
    ) -> Result<Value> {
        let mut out = payload.clone();
        if !features.any() {
            return Ok(out);
        }
        for family in Family::ALL {
            if !features.enabled(family.name()) {
                continue;
            }
            let value = if !shared_cache {
                json!({"enabled":false,"sourceStatus":"shared-cache-disabled"})
            } else {
                let symbol = text(payload, "symbol")?;
                let tf = payload.get("tf").and_then(Value::as_str).unwrap_or("D");
                if !supported(symbol, tf, family.name()) {
                    json!({"enabled":true,"timeframe":tf,"sourceStatus":"unsupported"})
                } else {
                    match self.evaluate_family(family, payload, now) {
                        Ok(value) => value,
                        Err(error) => {
                            let code = failure_code(&error);
                            let mut value =
                                json!({"enabled":true,"sourceStatus":"error","errorCode":code});
                            if tf != "D" {
                                value["timeframe"] = tf.into();
                            }
                            value
                        }
                    }
                }
            };
            out[family.field()] = value;
        }
        Ok(out)
    }
}

fn failure_code(error: &Error) -> &'static str {
    match error {
        Error::Engine(
            chart_pattern_engine::Error::InvalidBarOrder
            | chart_pattern_engine::Error::InvalidOhlcv
            | chart_pattern_engine::Error::InvalidConfirmedCutoff,
        ) => "invalid-data",
        Error::Family(_, message)
            if matches!(
                message.as_str(),
                "invalid-bar-order" | "invalid-ohlcv" | "invalid-confirmed-cutoff"
            ) =>
        {
            "invalid-data"
        }
        Error::Store(StoreError::Sqlite(_)) => "storage-error",
        Error::Unavailable(_) => "engine-unavailable",
        _ => "calculation-error",
    }
}
