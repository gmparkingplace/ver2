//! 저장 사건·근거·계산 결과의 로컬 API. 조회는 수집이나 재판정을 시작하지 않는다.
#![forbid(unsafe_code)]
mod contract;
pub mod window;
use chart_analysis_jobs::{local, random_token, session_matches};
use chart_market_store::{epoch, revision, seconds_from_micros, MarketStore, StoreError};
use chart_market_universe::{is_coin, norm_code};
use chart_offline_server::{Request, ServiceRoutes};
use chrono::{DateTime, Utc};
use contract::{cursor, iso, FAMILIES};
pub use contract::{result_key, settings, settings_key, supported, valid_timeframe, Features};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, sync::Arc, time::SystemTime};
use window::{truth, within};

type Result<T> = chart_market_store::Result<T>;
type Reply = (u16, Value);
fn bad() -> StoreError {
    StoreError::InvalidInput("invalid-request")
}
fn needed<'a>(v: &'a Value, k: &str) -> Result<&'a Value> {
    v.get(k).ok_or_else(bad)
}
fn kind(status: u16, s: &str) -> Reply {
    (status, json!({"kind":s}))
}
/// 고정 시계 주입은 검산용이다. 제품에서 시각·세션 값을 환경 변수로 받지 않는다.
pub struct PatternApi {
    store: Box<dyn Fn() -> Result<Arc<MarketStore>> + Send + Sync>,
    provides_session: bool,
    features: Features,
    token: String,
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}
impl PatternApi {
    pub fn open(path: &Path, features: Features) -> Result<Self> {
        let token = random_token()?;
        Ok(Self::with_runtime(
            MarketStore::open(path)?,
            features,
            token,
            || DateTime::from(SystemTime::now()),
        ))
    }
    pub fn with_runtime(
        store: impl Into<Arc<MarketStore>>,
        features: Features,
        token: String,
        now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
    ) -> Self {
        let store = store.into();
        let mut api = Self::with_lazy_store(move || Ok(store.clone()), features, token, now);
        api.provides_session = true;
        api
    }
    /// 통합 모드에서는 분석 서비스가 세션을 발급한다. 패턴 요청의 권한·기능 검사 전에는 저장소를 열지 않는다.
    pub fn with_lazy_store(
        store: impl Fn() -> Result<Arc<MarketStore>> + Send + Sync + 'static,
        features: Features,
        token: String,
        now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
    ) -> Self {
        Self {
            store: Box::new(store),
            provides_session: false,
            features,
            token,
            now: Arc::new(now),
        }
    }
    fn authenticated(&self, req: &Request) -> bool {
        session_matches(&self.token, req.header("X-Chart-Session"))
    }
}
struct Query<'a> {
    store: Arc<MarketStore>,
    features: Features,
    now: &'a (dyn Fn() -> DateTime<Utc> + Send + Sync),
}
impl Query<'_> {
    fn patterns(&self, symbol: &str, tf: &str, family: &str) -> Result<Reply> {
        if symbol.is_empty() || !FAMILIES.contains(&family) {
            return Err(bad());
        }
        if !self.features.enabled(family) {
            return Ok(kind(503, "feature-disabled"));
        }
        if !supported(symbol, tf, family) {
            return Ok((
                200,
                json!({"enabled":true,"symbol":symbol,"sourceStatus":"unsupported","timeframe":tf}),
            ));
        }
        let levels = if family == "horizontal" {
            let v = self.store.get(&settings_key(symbol, tf))?;
            let saved = match v.as_ref().filter(|x| truth(x)) {
                Some(v) => v.as_object().ok_or_else(bad)?.get("levels"),
                None => None,
            };
            settings(saved)?
        } else {
            json!({})
        };
        let key = result_key(symbol, &levels, family, tf)?;
        let Some(mut value) = self.store.pattern_result(&key)?.filter(truth) else {
            return Ok((
                200,
                json!({"symbol":symbol,"timeframe":tf,"sourceStatus":"not-collected","levels":levels}),
            ));
        };
        if !value.is_object() {
            return Err(bad());
        }
        value["cachedResult"] = true.into();
        value["readAt"] = iso((self.now)()).into();
        let source = value
            .get("sourceFetchedAt")
            .and_then(Value::as_str)
            .ok_or_else(bad)?;
        let age = seconds_from_micros((self.now)().timestamp_micros()) - epoch(source)?;
        if !(0.0..=90.0).contains(&age) {
            value["provisionalEligible"] = false.into();
            let timeline = value
                .get_mut("timeline")
                .and_then(Value::as_array_mut)
                .ok_or_else(bad)?;
            for row in timeline {
                if !truth(needed(row, "confirmed")?) {
                    let key = if row.get("levels").is_some() {
                        "levels"
                    } else {
                        "patterns"
                    };
                    if let Some(items) = row.get_mut(key) {
                        for item in items.as_array_mut().ok_or_else(bad)? {
                            item.as_object_mut()
                                .ok_or_else(bad)?
                                .insert("status".into(), "paused".into());
                        }
                    }
                }
            }
        }
        let rule = value
            .get("ruleVersion")
            .and_then(Value::as_str)
            .ok_or_else(bad)?;
        let reference = value["timeline"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(|r| r.get("barTime"));
        value["recentEvents"] = self
            .store
            .pattern_recent(symbol, 20, Some(rule), reference)?
            .into();
        window::project(&mut value)?;
        Ok((200, value))
    }
    fn events(&self, symbol: Option<&str>, start: i64, tf: Option<&str>) -> Result<Reply> {
        let events = self.store.pattern_events(symbol, start, 100, true)?;
        if tf.is_some_and(|tf| !valid_timeframe(tf)) {
            return Err(bad());
        }
        let next = events
            .last()
            .map_or(Value::from(start), |e| e["cursor"].clone());
        let mut references = HashMap::new();
        let mut visible = Vec::new();
        for e in events {
            let frame = e
                .get("timeframe")
                .map(|v| v.as_str().ok_or_else(bad))
                .transpose()?
                .unwrap_or("D");
            if tf.is_some_and(|s| s != frame) {
                continue;
            }
            let sym = e.get("symbol").and_then(Value::as_str).ok_or_else(bad)?;
            let key = if frame == "D" {
                sym.to_owned()
            } else {
                format!("{sym}#{frame}")
            };
            let reference = match references.entry(key) {
                std::collections::hash_map::Entry::Occupied(v) => v.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => v.insert(
                    self.store
                        .pattern_latest_date(sym, frame)?
                        .unwrap_or_default(),
                ),
            };
            if within(&e, reference)? {
                visible.push(e)
            }
        }
        Ok((200, json!({"events":visible,"nextCursor":next})))
    }
    fn set_levels(&self, req: &Request) -> Result<Reply> {
        let length = req
            .header("Content-Length")
            .and_then(chart_offline_server::parse_length)
            .filter(|&n| n > 0 && n <= 1024)
            .ok_or_else(bad)?;
        if req.header("Content-Type").unwrap_or("").split(';').next() != Some("application/json") {
            return Err(bad());
        }
        let body = chart_offline_server::parse_json(&req.body[..length.min(req.body.len())])
            .ok_or_else(bad)?;
        let raw = body["symbol"]
            .as_str()
            .filter(|s| !s.is_empty() && s.chars().count() <= 80)
            .ok_or_else(bad)?;
        let symbol = norm_code(raw);
        if symbol.is_empty() || symbol.starts_with('^') || is_coin(&symbol) {
            return Err(bad());
        }
        let levels = settings(body.get("levels"))?;
        let tf = body
            .get("tf")
            .map(|v| v.as_str().ok_or_else(bad))
            .transpose()?
            .unwrap_or("D");
        if !valid_timeframe(tf) {
            return Err(bad());
        }
        self.store.put(
            &settings_key(&symbol, tf),
            &json!({"levels":levels,"dataRevision":revision(&levels)?}),
        )?;
        Ok((
            200,
            json!({"symbol":symbol,"timeframe":tf,"levels":levels,"requiresRefresh":true}),
        ))
    }
    fn lookup(&self, req: &Request, path: &str, q: &str) -> Result<Reply> {
        let fields = chart_offline_server::query_fields(q);
        let first = |k: &str| {
            fields
                .iter()
                .find(|(name, _)| name == k)
                .map(|(_, s)| s.as_str())
        };
        let raw = first("symbol").unwrap_or("");
        if raw.chars().count() > 80 {
            return Err(bad());
        }
        let symbol = (!raw.is_empty()).then(|| norm_code(raw));
        if req.method == "GET" {
            match path {
                "/api/patterns" => {
                    return self.patterns(
                        symbol.as_deref().unwrap_or(""),
                        first("tf").unwrap_or("D"),
                        first("kind").unwrap_or("horizontal"),
                    )
                }
                "/api/events" => {
                    return self.events(
                        symbol.as_deref(),
                        cursor(first("cursor").unwrap_or("0"))?,
                        first("tf"),
                    )
                }
                _ => {
                    let snapshot = path.starts_with("/api/snapshots/");
                    if snapshot || path.starts_with("/api/events/") {
                        let id = path.rsplit('/').next().unwrap_or("");
                        let value = if snapshot {
                            self.store.pattern_snapshot(id)?
                        } else {
                            self.store.pattern_event(id)?
                        };
                        return Ok(match value.filter(truth) {
                            Some(v) => (200, v),
                            None => kind(
                                404,
                                if snapshot {
                                    "snapshot-not-found"
                                } else {
                                    "event-not-found"
                                },
                            ),
                        });
                    }
                }
            }
        }
        if req.method == "POST" && path == "/api/pattern-levels" {
            return self.set_levels(req);
        }
        Ok(kind(405, "method-not-allowed"))
    }
}
impl ServiceRoutes for PatternApi {
    fn body_limit(&self, req: &Request, path: &str, port: u16) -> usize {
        if req.method == "POST"
            && chart_offline_server::parsed_path(path) == "/api/pattern-levels"
            && self.features.any()
            && local(req, port)
            && self.authenticated(req)
        {
            1024
        } else {
            0
        }
    }
    fn handle(&self, req: &Request, path: &str, query: &str, port: u16) -> Option<Reply> {
        if !matches!(
            path,
            "/api/analysis-session" | "/api/patterns" | "/api/events" | "/api/pattern-levels"
        ) && !path.starts_with("/api/events/")
            && !path.starts_with("/api/snapshots/")
        {
            return None;
        }
        if path == "/api/analysis-session" && !self.provides_session {
            return None;
        }
        if !local(req, port) {
            return Some(kind(403, "same-origin-required"));
        }
        if path == "/api/analysis-session" {
            return Some(if req.method == "GET" {
                (200, json!({"sessionToken":self.token}))
            } else if !self.authenticated(req) {
                kind(403, "session-required")
            } else {
                kind(405, "method-not-allowed")
            });
        }
        if !self.features.any() {
            return Some(kind(503, "patterns-disabled"));
        }
        if req.method != "GET" && !self.authenticated(req) {
            return Some(kind(403, "session-required"));
        }
        let store = match (self.store)() {
            Ok(store) => store,
            Err(_) => return Some(kind(500, "storage-error")),
        };
        let query_api = Query {
            store,
            features: self.features,
            now: &*self.now,
        };
        Some(
            query_api
                .lookup(req, path, query)
                .unwrap_or_else(|e| match e {
                    StoreError::InvalidInput(_) | StoreError::Json(_) => {
                        kind(400, "invalid-request")
                    }
                    _ => kind(500, "storage-error"),
                }),
        )
    }
}
