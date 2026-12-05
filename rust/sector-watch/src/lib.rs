//! 동의형 ETF 감시 상태기계. 파일·스레드·수집기는 호출자가 명시적으로 주입한다.
#![forbid(unsafe_code)]
mod json;
mod routes;
/// 저장 원문의 32KiB 상한과 중복 키를 검사한다. 파일을 직접 열지 않는다.
pub fn decode_state(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > 32768 {
        return Err(WatchError::new("ValueError", "watch-state-invalid"));
    }
    // 중복 검사와 수치 원문 보존을 분리해 arbitrary_precision 표식을 자료와 혼동하지 않는다.
    serde_json::from_slice::<json::Unique>(bytes)
        .map(|unique| unique.0)
        .map_err(|_| WatchError::new("ValueError", "watch-state-invalid"))?;
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| WatchError::new("ValueError", "watch-state-invalid"))?;
    validate(&value)?;
    Ok(value)
}
use chrono::{DateTime, SecondsFormat, Utc};
pub use routes::WatchRoutes;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};

pub const MAX_ETFS: usize = 13;
pub const MAX_TRIES: u64 = 2;
pub const MIN_INTERVAL: f64 = 6.0;
pub const POLL: f64 = 60.0;

/// 기존 달력의 반일장·휴일·마감 후 30분 확정 경계를 그대로 재사용한다.
pub fn calendar_target(now: f64) -> Result<Target> {
    let instant =
        DateTime::<Utc>::from_timestamp(now.floor() as i64, ((now - now.floor()) * 1e9) as u32)
            .ok_or_else(|| WatchError::new("ValueError", "calendar-unavailable"))?;
    let day = chart_market_calendar::expected_date("IWM", instant)
        .map_err(|_| WatchError::new("ValueError", "calendar-unavailable"))?;
    let sessions = chart_market_calendar::sector_sessions(day)
        .map_err(|_| WatchError::new("ValueError", "calendar-unavailable"))?;
    Ok(Target {
        day: day.to_string(),
        sessions: sessions.iter().map(ToString::to_string).collect(),
    })
}
/// 정책은 호출자가 이미 선택한 루트·환경 스냅숏을 사용한다. 전역 환경을 읽지 않는다.
pub fn policy_gate(policy: &chart_service_policy::Policy) -> Result<Option<String>> {
    policy
        .sector_watch_gate()
        .map(|g| g.map(|g| g.reason().to_string()))
        .map_err(|e| WatchError::new("AttributeError", &e.message()))
}
/// 경로 자동 탐색 없이 이미 읽은 카탈로그만 받는다.
pub fn watch_symbols(catalog: &chart_sector_catalog::Catalog) -> Result<Vec<String>> {
    let codes = chart_sector_catalog::watch_symbols(Some(catalog))
        .map_err(|_| WatchError::new("ValueError", "watch-catalog-limit"))?;
    if codes.is_empty()
        || codes.len() > MAX_ETFS
        || codes.first().map(String::as_str) != Some("IWM")
        || codes.iter().collect::<HashSet<_>>().len() != codes.len()
    {
        return Err(WatchError::new("ValueError", "watch-catalog-limit"));
    }
    Ok(codes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchError {
    pub name: String,
    pub message: String,
}
impl WatchError {
    pub fn new(name: &str, message: &str) -> Self {
        Self {
            name: name.into(),
            message: message.into(),
        }
    }
}
impl std::fmt::Display for WatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.name, self.message)
    }
}
impl std::error::Error for WatchError {}
type Result<T> = std::result::Result<T, WatchError>;

/// 원본 예외의 공개 속성만 전달한다. 공급처 응답 본문이나 비밀정보는 저장하지 않는다.
#[derive(Clone, Debug, Default)]
pub struct SourceError {
    pub name: String,
    pub status: Option<u16>,
    pub response_status: Option<u16>,
    pub retry_after: Option<Box<Value>>,
    pub retry_at: Option<Box<Value>>,
    pub header_retry_after: Option<Box<Value>>,
}
pub fn is_rate_limited(error: &SourceError) -> bool {
    error.name == "YFRateLimitError"
        || error.status == Some(429)
        || error.response_status == Some(429)
}
fn moment(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_bool().map(|v| if v { 1.0 } else { 0.0 }))
        .or_else(|| value.as_str()?.trim().parse().ok())
}
pub fn epoch(value: &str) -> Option<f64> {
    chart_market_store::epoch(value).ok()
}
pub fn retry_until(error: &SourceError, now: f64) -> f64 {
    let mut stamps = Vec::new();
    for (index, hint) in [
        &error.retry_after,
        &error.retry_at,
        &error.header_retry_after,
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(value) = hint {
            let t = moment(value)
                .map(|v| if index == 1 { v } else { now + v })
                .or_else(|| value.as_str().and_then(epoch))
                .or_else(|| {
                    value
                        .as_str()
                        .and_then(|v| DateTime::parse_from_rfc2822(v).ok())
                        .map(|d| d.timestamp() as f64)
                });
            if let Some(t) = t.filter(|t| t.is_finite() && *t >= 0.0 && *t < 253402300799.0) {
                stamps.push(t);
            }
        }
    }
    if stamps.is_empty() {
        now + 60.0
    } else {
        stamps.into_iter().fold(now + MIN_INTERVAL, f64::max)
    }
}
pub fn stamp(t: f64) -> Value {
    if t == 0.0 {
        return Value::Null;
    }
    DateTime::<Utc>::from_timestamp(t.floor() as i64, 0)
        .map(|d| json!(d.to_rfc3339_opts(SecondsFormat::Secs, false)))
        .unwrap_or(Value::Null)
}
pub fn reset() -> Value {
    json!({"version":1,"enabled":false,"day":null,"slots":{},"lastAttempt":0,"providerUntil":0,"lastSuccessAt":null})
}
#[derive(Clone, Debug)]
pub struct Target {
    pub day: String,
    pub sessions: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct Evidence {
    pub valid: bool,
    pub fetched_at: Value,
    pub reason: String,
}

/// 모든 부수효과의 경계. `collect`는 실제 원천 직전에만 `reserve`를 호출한다.
/// 캐시 적중·합치기·대기열 거절은 예약을 호출하지 않아 예산을 소비하지 않는다.
/// `own`은 배타 소유권 확보 후 최신 저장 상태를 반환해야 한다.
pub trait Callbacks: Send + Sync {
    fn now(&self) -> f64;
    fn jitter(&self) -> f64;
    fn symbols(&self) -> Result<Vec<String>>;
    fn gate(&self) -> Result<Option<String>>;
    fn calendar(&self, now: f64) -> Result<Target>;
    fn load(&self, code: &str) -> Result<Value>;
    fn evidence(&self, code: &str, frame: &Value, now: f64, target: &Target) -> Result<Evidence>;
    fn collect(
        &self,
        code: &str,
        cache_ok: &dyn Fn(&Value) -> bool,
        reserve: &dyn Fn() -> std::result::Result<(), SourceError>,
        owner: u64,
    ) -> std::result::Result<Value, SourceError>;
    fn read(&self) -> Result<Value>;
    fn own(&self) -> Result<Value>;
    fn save(&self, value: &Value) -> Result<()>;
    fn cancel(&self, owner: u64);
    fn release(&self);
    /// 스레드 생성/깨우기는 상위 실행기가 맡는다. 상태기계 잠금 밖에서 호출된다.
    fn wake(&self, launch: bool);
}
struct Inner {
    data: Value,
    state: String,
    reason: Option<String>,
    verified: HashSet<String>,
    checked: f64,
    due: f64,
    current: Option<String>,
    token: u64,
    closed: bool,
    read_error: bool,
    lease: bool,
}
pub struct SectorWatch {
    callbacks: Arc<dyn Callbacks>,
    inner: Mutex<Inner>,
    stepping: Mutex<()>,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}
fn tries(v: &Value) -> u64 {
    v["tries"].as_u64().unwrap_or(0)
}
fn attempts(data: &Value) -> u64 {
    data["slots"]
        .as_object()
        .map_or(0, |s| s.values().map(tries).sum())
}
fn enabled(i: &Inner) -> bool {
    i.data["enabled"] == true
}
fn active(i: &Inner, token: u64) -> bool {
    enabled(i) && !i.closed && i.token == token && !i.read_error
}
fn wait(i: &mut Inner, state: &str, reason: Option<&str>, due: f64) {
    i.state = state.into();
    i.reason = reason.map(str::to_owned);
    i.due = due;
}
impl SectorWatch {
    pub fn new(callbacks: Arc<dyn Callbacks>) -> Self {
        let mut i = Inner {
            data: reset(),
            state: "off".into(),
            reason: None,
            verified: HashSet::new(),
            checked: 0.0,
            due: 0.0,
            current: None,
            token: 0,
            closed: false,
            read_error: false,
            lease: false,
        };
        Self::reload(&mut i, callbacks.read());
        if enabled(&i) && !i.read_error {
            i.state = "waiting".into();
        }
        Self {
            callbacks,
            inner: Mutex::new(i),
            stepping: Mutex::new(()),
        }
    }
    fn reload(i: &mut Inner, data: Result<Value>) {
        match data.and_then(|v| validate(&v).map(|()| v)) {
            Ok(data) => {
                i.data = data;
                i.read_error = false;
            }
            Err(_) => {
                i.read_error = true;
                i.state = "blocked".into();
                i.reason = Some("watch-state-unreadable".into());
            }
        }
    }
    fn own(&self, i: &mut Inner) -> Result<()> {
        if !i.lease {
            match self.callbacks.own() {
                Ok(data) => {
                    i.lease = true;
                    Self::reload(i, Ok(data));
                }
                Err(e) if e.name == "ValueError" => {
                    i.lease = true;
                    Self::reload(i, Err(e));
                }
                Err(e) => return Err(e),
            }
        }
        if i.read_error {
            return Err(WatchError::new("ValueError", "watch-state-unreadable"));
        }
        Ok(())
    }
    pub fn start(&self) {
        let launch = {
            let mut i = lock(&self.inner);
            if i.read_error || i.closed || !enabled(&i) {
                return;
            }
            match self.own(&mut i) {
                Ok(()) => enabled(&i),
                Err(e) => {
                    wait(
                        &mut i,
                        "blocked",
                        Some(if e.name == "RuntimeError" {
                            "watch-owned-by-other-server"
                        } else {
                            "watch-state-unreadable"
                        }),
                        0.0,
                    );
                    false
                }
            }
        };
        if launch {
            self.callbacks.wake(true);
        }
    }
    pub fn configure(&self, value: &Value, launch: bool) -> Result<Value> {
        let Some(value) = value.as_bool() else {
            return Err(WatchError::new("ValueError", "enabled-boolean-required"));
        };
        {
            let mut i = lock(&self.inner);
            if i.closed {
                return Err(WatchError::new("RuntimeError", "server-stopping"));
            }
            self.own(&mut i)?;
            if enabled(&i) != value {
                i.data["enabled"] = json!(value);
                if let Err(e) = self.callbacks.save(&i.data) {
                    Self::reload(&mut i, self.callbacks.read());
                    return Err(e);
                }
                let old = i.token;
                i.token += 1;
                self.callbacks.cancel(old);
                i.verified.clear();
                wait(&mut i, if value { "waiting" } else { "off" }, None, 0.0);
            }
        }
        self.callbacks.wake(value && launch);
        Ok(self.status())
    }
    pub fn status(&self) -> Value {
        let i = lock(&self.inner);
        let (codes, gate) = match self
            .callbacks
            .symbols()
            .and_then(|codes| self.callbacks.gate().map(|gate| (codes, gate)))
        {
            Ok(v) => v,
            Err(_) => (vec![], Some("catalog-unavailable".into())),
        };
        let en = enabled(&i);
        let reason = if i.state == "blocked" && i.reason.is_some() {
            i.reason.clone()
        } else {
            gate.clone().or_else(|| i.reason.clone())
        };
        let status = if i.read_error {
            "blocked"
        } else if !en {
            "off"
        } else if gate.is_some() {
            "blocked"
        } else {
            &i.state
        };
        json!({"enabled":en,"status":status,"reason":reason,"total":codes.len(),
            "completed":codes.iter().filter(|c| i.verified.contains(*c)).count(),"asOf":i.data["day"],
            "currentSymbol":if en { i.current.clone() } else { None },"checkedAt":stamp(i.checked),
            "lastSuccessAt":i.data["lastSuccessAt"],"nextCheckAt":if en { stamp(i.due) } else { Value::Null },
            "lastAttemptAt":stamp(number(&i.data["lastAttempt"])),"attempts":attempts(&i.data),"available":gate.is_none() && !i.read_error})
    }
    pub fn persisted(&self) -> Value {
        lock(&self.inner).data.clone()
    }
    fn done(&self, i: &mut Inner, code: &str, fetched: Value) -> Result<()> {
        let slot = &mut i.data["slots"][code];
        slot["done"] = json!(true);
        slot["fetchedAt"] = fetched.clone();
        slot["reason"] = Value::Null;
        slot["due"] = json!(0);
        let last = &i.data["lastSuccessAt"];
        if last.is_null() || fetched.as_str().and_then(epoch) > last.as_str().and_then(epoch) {
            i.data["lastSuccessAt"] = fetched;
        }
        i.verified.insert(code.into());
        self.callbacks.save(&i.data)
    }
    fn reserve(
        &self,
        token: u64,
        code: &str,
        target: &Target,
    ) -> std::result::Result<(), SourceError> {
        let mut i = lock(&self.inner);
        let now = self.callbacks.now();
        let allowed = active(&i, token)
            && self.callbacks.gate().ok() == Some(None)
            && self
                .callbacks
                .calendar(now)
                .is_ok_and(|t| t.day == target.day)
            && self
                .callbacks
                .symbols()
                .is_ok_and(|s| s.iter().any(|c| c == code))
            && i.data["slots"].get(code).is_some()
            && tries(&i.data["slots"][code]) < MAX_TRIES
            && attempts(&i.data) < (MAX_ETFS as u64 * MAX_TRIES)
            && now
                >= number(&i.data["providerUntil"])
                    .max(number(&i.data["lastAttempt"]) + MIN_INTERVAL)
                    .max(number(&i.data["slots"][code]["due"]));
        if !allowed {
            return Err(SourceError {
                name: "QueueBusy".into(),
                ..Default::default()
            });
        }
        let slot = &mut i.data["slots"][code];
        slot["tries"] = json!(tries(slot) + 1);
        slot["done"] = json!(false);
        slot["due"] = json!(now + 30.0);
        slot["reason"] = json!("attempt-started");
        i.data["lastAttempt"] = json!(now);
        self.callbacks.save(&i.data).map_err(|e| SourceError {
            name: e.name,
            ..Default::default()
        })
    }
    /// 한 번의 감시 반복. 중복 진입은 원본처럼 즉시 무시한다. 수집 중 잠금을 보유하지 않는다.
    pub fn step(&self) -> Result<()> {
        let Ok(_step) = self.stepping.try_lock() else {
            return Ok(());
        };
        let (token, codes, target, code) = {
            let mut i = lock(&self.inner);
            let token = i.token;
            let now = self.callbacks.now();
            if !active(&i, token) || !i.lease {
                return Ok(());
            }
            i.checked = now;
            if let Some(gate) = self.callbacks.gate()? {
                wait(&mut i, "blocked", Some(&gate), now + POLL);
                return Ok(());
            }
            let codes = match self.callbacks.symbols() {
                Ok(v) => v,
                Err(_) => {
                    wait(&mut i, "blocked", Some("catalog-unavailable"), now + POLL);
                    return Ok(());
                }
            };
            let target = match self.callbacks.calendar(now) {
                Ok(v) => v,
                Err(_) => {
                    wait(&mut i, "blocked", Some("calendar-unavailable"), now + POLL);
                    return Ok(());
                }
            };
            if i.data["day"]
                .as_str()
                .is_some_and(|d| d > target.day.as_str())
            {
                wait(&mut i, "blocked", Some("clock-behind"), now + POLL);
                return Ok(());
            }
            if i.data["day"] != target.day {
                i.data["day"] = json!(target.day);
                i.data["slots"] = json!({});
                i.verified.clear();
                self.callbacks.save(&i.data)?;
            }
            for c in &codes {
                if i.data["slots"].get(c).is_none() {
                    i.data["slots"][c] =
                        json!({"tries":0,"due":0,"done":false,"reason":null,"fetchedAt":null});
                }
            }
            let mut order: Vec<_> = codes
                .iter()
                .filter(|c| !i.verified.contains(*c))
                .cloned()
                .collect();
            order.sort_by_key(|c| tries(&i.data["slots"][c]));
            let mut chosen = None;
            let mut next_due = now + POLL;
            for candidate in order {
                let evidence = self.callbacks.evidence(
                    &candidate,
                    &self.callbacks.load(&candidate)?,
                    now,
                    &target,
                )?;
                if evidence.valid {
                    self.done(&mut i, &candidate, evidence.fetched_at)?;
                    continue;
                }
                let slot = &mut i.data["slots"][&candidate];
                slot["done"] = json!(false);
                slot["fetchedAt"] = evidence.fetched_at;
                if tries(slot) >= MAX_TRIES {
                    continue;
                }
                if now < number(&slot["due"]) {
                    next_due = next_due.min(number(&slot["due"]));
                    continue;
                }
                chosen = Some(candidate);
                break;
            }
            if codes.iter().all(|c| i.verified.contains(c)) {
                wait(&mut i, "ready", None, now + POLL);
                return Ok(());
            }
            if number(&i.data["providerUntil"]) > now {
                let due = number(&i.data["providerUntil"]);
                wait(&mut i, "waiting-rate-limit", Some("rate-limited"), due);
                return Ok(());
            }
            if chosen.is_none() || attempts(&i.data) >= MAX_ETFS as u64 * MAX_TRIES {
                let exhausted = codes
                    .iter()
                    .all(|c| i.verified.contains(c) || tries(&i.data["slots"][c]) >= MAX_TRIES);
                wait(
                    &mut i,
                    if exhausted { "error" } else { "waiting" },
                    Some(if exhausted {
                        "attempt-budget"
                    } else {
                        "retry-wait"
                    }),
                    next_due,
                );
                return Ok(());
            }
            if now < number(&i.data["lastAttempt"]) + MIN_INTERVAL {
                let due = number(&i.data["lastAttempt"]) + MIN_INTERVAL;
                wait(&mut i, "waiting", Some("spacing"), due);
                return Ok(());
            }
            let Some(code) = chosen else {
                return Ok(());
            };
            i.current = Some(code.clone());
            wait(&mut i, "collecting", None, 0.0);
            (token, codes, target, code)
        };
        let response = self.callbacks.collect(
            &code,
            &|hit| {
                self.callbacks
                    .evidence(&code, hit, self.callbacks.now(), &target)
                    .is_ok_and(|e| e.valid)
            },
            &|| self.reserve(token, &code, &target),
            token,
        );
        let response = response.and_then(|value| {
            self.callbacks
                .evidence(&code, &value, self.callbacks.now(), &target)
                .map_err(|e| SourceError {
                    name: e.name,
                    ..Default::default()
                })
        });
        let (ok, fetched, reason, limited) = match response {
            Ok(e) => (e.valid, e.fetched_at, e.reason, None),
            Err(e) => {
                let limit = is_rate_limited(&e).then(|| retry_until(&e, self.callbacks.now()));
                (
                    false,
                    Value::Null,
                    (if limit.is_some() {
                        "rate-limited"
                    } else if e.name == "QueueBusy" {
                        "queue-busy"
                    } else if e.name == "UnconfirmedFrame" {
                        "source-refresh-required"
                    } else {
                        "provider-unavailable"
                    })
                    .into(),
                    limit,
                )
            }
        };
        let mut i = lock(&self.inner);
        i.current = None;
        let now = self.callbacks.now();
        if let Some(until) = limited {
            i.data["providerUntil"] = json!(number(&i.data["providerUntil"]).max(until));
            self.callbacks.save(&i.data)?;
        }
        if !active(&i, token) {
            return Ok(());
        }
        if ok {
            self.done(&mut i, &code, fetched)?;
        } else {
            let slot = &mut i.data["slots"][&code];
            let delay = if reason == "queue-busy" {
                MIN_INTERVAL
            } else {
                30.0 * 2_f64.powi(tries(slot).saturating_sub(1) as i32)
                    + self.callbacks.jitter() * 3.0
            };
            slot["reason"] = json!(reason);
            slot["due"] = json!(now + delay);
            slot["done"] = json!(false);
            slot["fetchedAt"] = fetched;
            self.callbacks.save(&i.data)?;
        }
        let complete = codes.iter().all(|c| i.verified.contains(c));
        wait(
            &mut i,
            if complete {
                "ready"
            } else if limited.is_some() {
                "waiting-rate-limit"
            } else {
                "waiting"
            },
            if ok { None } else { Some(&reason) },
            (now + if complete { POLL } else { MIN_INTERVAL }).max(limited.unwrap_or(0.0)),
        );
        Ok(())
    }
    /// 원본 `_run`의 오류 포착과 대기 계산. 실제 대기·스레드는 상위 소유자가 수행한다.
    pub fn run_iteration(&self) -> Option<Value> {
        if lock(&self.inner).closed {
            return None;
        }
        if self.step().is_err() {
            wait(
                &mut lock(&self.inner),
                "blocked",
                Some("watch-state-or-cache-unavailable"),
                self.callbacks.now() + POLL,
            );
        }
        let i = lock(&self.inner);
        if i.closed || !enabled(&i) {
            None
        } else {
            let delay = i.due - self.callbacks.now();
            // Python min(POLL, delay)는 동률에서도 앞의 정수 POLL을 반환한다.
            Some(if delay >= POLL {
                json!(60)
            } else {
                json!(delay.max(0.2))
            })
        }
    }
    pub fn close(&self) {
        let mut i = lock(&self.inner);
        i.closed = true;
        self.callbacks.cancel(i.token);
        if i.lease && self.stepping.try_lock().is_ok() {
            self.callbacks.release();
            i.lease = false;
        }
        drop(i);
        self.callbacks.wake(false);
    }
    /// 수집 중 종료했다면 실행기가 작업 종료 뒤 호출해 소유권을 반환한다.
    pub fn finish_shutdown(&self) {
        let mut i = lock(&self.inner);
        if i.closed && i.lease && self.stepping.try_lock().is_ok() {
            self.callbacks.release();
            i.lease = false;
        }
    }
}

fn valid_date(s: &str) -> bool {
    let ascii = s
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'-' || b == b'W');
    if !ascii {
        return false;
    }
    let parsed = match s.len() {
        8 if !s.contains('W') => chrono::NaiveDate::parse_from_str(s, "%Y%m%d"),
        10 if !s.contains('W') => chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d"),
        7 | 8 if s.as_bytes().get(4) == Some(&b'W') => {
            let normalized = if s.len() == 7 {
                format!("{s}1")
            } else {
                s.into()
            };
            chrono::NaiveDate::parse_from_str(&normalized, "%GW%V%u")
        }
        8 | 10 if s.as_bytes().get(4..6) == Some(b"-W") => {
            let normalized = if s.len() == 8 {
                format!("{s}-1")
            } else {
                s.into()
            };
            chrono::NaiveDate::parse_from_str(&normalized, "%G-W%V-%u")
        }
        _ => return false,
    };
    parsed.is_ok_and(|d| chrono::Datelike::year(&d) > 0)
}

/// 원본 저장 자료의 크기·예산·타입 경계. 실제 원자적 저장과 배타 잠금은 주입한다.
pub fn validate(v: &Value) -> Result<()> {
    let invalid = || WatchError::new("ValueError", "watch-state-invalid");
    let Some(obj) = v.as_object() else {
        return Err(invalid());
    };
    let expected = reset();
    let keys = expected.as_object().ok_or_else(invalid)?;
    let valid_number = |v: &Value| {
        v.is_number()
            && v.as_f64()
                .is_some_and(|n| n.is_finite() && (0.0..253402300799.0).contains(&n))
    };
    if obj.len() != keys.len()
        || !keys.keys().all(|k| obj.contains_key(k))
        || !(v["version"].as_f64() == Some(1.0) || v["version"] == true)
        || !v["enabled"].is_boolean()
        || !valid_number(&v["providerUntil"])
        || !valid_number(&v["lastAttempt"])
    {
        return Err(invalid());
    }
    let slots = v["slots"]
        .as_object()
        .filter(|s| s.len() <= 26)
        .ok_or_else(invalid)?;
    if !v["day"].is_null() && !v["day"].as_str().is_some_and(valid_date) {
        return Err(invalid());
    }
    if !v["lastSuccessAt"].is_null()
        && !v["lastSuccessAt"]
            .as_str()
            .and_then(epoch)
            .is_some_and(|n| (0.0..253402300799.0).contains(&n))
    {
        return Err(invalid());
    }
    if v["day"].is_null() && !slots.is_empty() {
        return Err(WatchError::new("ValueError", "watch-slot-invalid"));
    }
    for (code, slot) in slots {
        let mut previous_separator = true;
        let symbol = code.len() <= 24
            && code.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
            && code.bytes().all(|b| {
                let separator = b == b'.' || b == b'-';
                let valid = (b.is_ascii_uppercase() || b.is_ascii_digit() || separator)
                    && !(separator && previous_separator);
                previous_separator = separator;
                valid
            })
            && !previous_separator;
        if !symbol
            || slot.as_object().is_none_or(|s| {
                s.len() != 5
                    || !["tries", "due", "done", "reason", "fetchedAt"]
                        .iter()
                        .all(|k| s.contains_key(*k))
            })
            || slot["tries"].as_u64().is_none_or(|n| n > MAX_TRIES)
            || !valid_number(&slot["due"])
            || !slot["done"].is_boolean()
        {
            return Err(WatchError::new("ValueError", "watch-slot-invalid"));
        }
    }
    if attempts(v) > MAX_TRIES * MAX_ETFS as u64 {
        return Err(WatchError::new("ValueError", "watch-budget-invalid"));
    }
    Ok(())
}
