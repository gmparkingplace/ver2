//! 인증 헤더 주입, 원본 호출 한도와 공급처 오류 계약.
use crate::transport::{Headers, HttpRequest, HttpTransport};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub trait Clock: Send + Sync {
    fn monotonic(&self) -> f64;
    fn unix(&self) -> f64;
    fn sleep(&self, seconds: f64);
}
pub struct SystemClock {
    origin: Instant,
}
impl Default for SystemClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}
impl Clock for SystemClock {
    fn monotonic(&self) -> f64 {
        self.origin.elapsed().as_secs_f64()
    }
    fn unix(&self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_secs_f64())
            .unwrap_or(0.0)
    }
    fn sleep(&self, seconds: f64) {
        if seconds > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(seconds));
        }
    }
}
#[derive(Default)]
pub struct ManualClock {
    state: Mutex<(f64, f64, Vec<f64>)>,
}
impl ManualClock {
    pub fn new(monotonic: f64, unix: f64) -> Self {
        Self {
            state: Mutex::new((monotonic, unix, vec![])),
        }
    }
    pub fn advance(&self, seconds: f64) {
        let mut state = lock(&self.state);
        state.0 += seconds;
        state.1 += seconds;
    }
    pub fn waits(&self) -> Vec<f64> {
        lock(&self.state).2.clone()
    }
}
impl Clock for ManualClock {
    fn monotonic(&self) -> f64 {
        lock(&self.state).0
    }
    fn unix(&self) -> f64 {
        lock(&self.state).1
    }
    fn sleep(&self, seconds: f64) {
        let mut state = lock(&self.state);
        state.2.push(seconds);
        state.0 += seconds;
        state.1 += seconds;
    }
}
pub(crate) fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|error| error.into_inner())
}
pub fn iso_seconds(unix: f64) -> String {
    DateTime::<Utc>::from_timestamp(unix.floor() as i64, 0)
        .map(|value| value.to_rfc3339_opts(SecondsFormat::Secs, false))
        .unwrap_or_default()
}
fn iso_micros(unix: f64) -> String {
    let micros = (unix * 1_000_000.0).round() as i64;
    DateTime::<Utc>::from_timestamp_micros(micros)
        .map(|value| {
            if micros % 1_000_000 == 0 {
                value.to_rfc3339_opts(SecondsFormat::Secs, false)
            } else {
                value.to_rfc3339_opts(SecondsFormat::Micros, false)
            }
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub struct TossError {
    pub code: String,
    pub status: u16,
    pub retry_after: Option<i64>,
    pub retry_at: Option<String>,
}
impl TossError {
    pub fn new(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            status: 0,
            retry_after: None,
            retry_at: None,
        }
    }
    pub fn with_status(
        code: impl Into<String>,
        status: u16,
        retry_after: Option<i64>,
        unix: f64,
    ) -> Self {
        Self {
            code: code.into(),
            status,
            retry_after,
            retry_at: retry_after.map(|delay| iso_seconds(unix + delay as f64)),
        }
    }
    pub fn to_json(&self) -> Value {
        serde_json::json!({"name":"TossError", "message":self.to_string(), "code":self.code,
        "status":self.status,"retry_after":self.retry_after,"retry_at":self.retry_at})
    }
}
impl From<&'static str> for TossError {
    fn from(code: &'static str) -> Self {
        Self::new(code)
    }
}
impl fmt::Display for TossError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "토스증권 연결 오류: {}", self.code)?;
        if self.status != 0 {
            write!(output, " (HTTP {})", self.status)?;
        }
        Ok(())
    }
}
impl std::error::Error for TossError {}

/// 기본 `get`은 원본처럼 오류 즉시 반환한다. 명시적 `get_with_retry`만 재시도한다.
#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub max_attempts: usize,
    pub max_wait_seconds: f64,
}
impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            max_wait_seconds: 60.0,
        }
    }
}

pub type AuthHeaders = Arc<dyn Fn() -> Result<Headers, TossError> + Send + Sync>;
pub type Jitter = Arc<dyn Fn() -> f64 + Send + Sync>;
#[derive(Clone, Debug)]
struct Rate {
    limit: i64,
    remaining: Option<i64>,
    reset: f64,
    reset_at: f64,
    last: f64,
}
#[derive(Clone, Debug, Default)]
struct Budget {
    until: f64,
    failures: u32,
    status: u16,
    code: Option<String>,
}
#[derive(Default)]
struct State {
    rates: BTreeMap<&'static str, Rate>,
    budgets: BTreeMap<&'static str, Budget>,
    last_call: f64,
    references: Vec<(String, f64, Value)>,
}

pub struct TossClient {
    base: String,
    transport: Arc<dyn HttpTransport>,
    auth: AuthHeaders,
    pub clock: Arc<dyn Clock>,
    jitter: Jitter,
    state: Mutex<State>,
}
impl TossClient {
    pub fn new(
        base: impl Into<String>,
        transport: Arc<dyn HttpTransport>,
        clock: Arc<dyn Clock>,
        auth: AuthHeaders,
        jitter: Jitter,
    ) -> Result<Self, TossError> {
        let base = base.into();
        crate::transport::validate_url(&base, false, false)?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            transport,
            clock,
            auth,
            jitter,
            state: Mutex::new(State::default()),
        })
    }
    /// 호출자가 제공한 토큰만 헤더에 담는다. 파일·환경변수 탐색은 하지 않는다.
    pub fn bearer(token: String) -> AuthHeaders {
        Arc::new(move || {
            if token.is_empty() || token.contains(['\r', '\n']) {
                return Err(TossError::new("authentication-failed"));
            }
            Ok(vec![("Authorization".into(), format!("Bearer {token}"))])
        })
    }
    pub fn get(&self, path: &str, params: &[(String, String)]) -> Result<Value, TossError> {
        if !allowed(path) {
            return Err(TossError::new("endpoint-not-enabled"));
        }
        let mut state = lock(&self.state);
        let ttl = match path {
            "/api/v1/stocks" | "/api/v1/stocks/all" => 21600.0,
            "/api/v1/market-calendar/KR" | "/api/v1/market-calendar/US" => 60.0,
            _ => 0.0,
        };
        let mut key_params = params.to_vec();
        key_params.sort();
        let key = format!("{path}|{key_params:?}");
        if let Some((_, at, value)) = state
            .references
            .iter()
            .find(|(candidate, _, _)| *candidate == key)
        {
            if (0.0..ttl).contains(&(self.clock.monotonic() - at)) {
                return Ok(value.clone());
            }
        }
        state.budgets.entry(group(path).0).or_default();
        self.budget_check(&state, path)?;
        let headers = (self.auth)()?;
        if let Err(mut error) = self.pace(&mut state, path) {
            self.budget_failure(&mut state, path, &mut error);
            return Err(error);
        }
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        for (name, value) in params {
            query.append_pair(name, value);
        }
        let query = query.finish();
        let mut request_headers = vec![
            ("Accept".into(), "application/json".into()),
            ("Accept-Encoding".into(), "identity".into()),
            ("User-Agent".into(), "Python-urllib/3.14".into()),
            ("Connection".into(), "close".into()),
        ];
        request_headers.extend(headers);
        let request = HttpRequest {
            method: "GET".into(),
            url: format!(
                "{}{path}{}",
                self.base,
                if query.is_empty() {
                    String::new()
                } else {
                    format!("?{query}")
                }
            ),
            headers: request_headers,
            body: vec![],
        };
        let response = self.transport.execute(&request);
        let response = match response {
            Ok(response) => response,
            Err(code) => {
                let mut error = TossError::new(code);
                self.budget_failure(&mut state, path, &mut error);
                return Err(error);
            }
        };
        self.update_rate(&mut state, path, &response.headers);
        if response.status >= 400 || (300..400).contains(&response.status) {
            let code = match response.status {
                400 => "invalid-request",
                401 => "authentication-failed",
                403 => "permission-or-ip-denied",
                429 => "rate-limited",
                _ => "upstream-error",
            };
            let delay = ["Retry-After", "X-RateLimit-Reset"]
                .iter()
                .filter_map(|name| header_i64(&response.headers, name))
                .filter(|value| (0..=86400).contains(value))
                .max();
            let mut error = TossError::with_status(code, response.status, delay, self.clock.unix());
            self.budget_failure(&mut state, path, &mut error);
            if error.status == 401 {
                self.budget_failure(&mut state, "/oauth2/token", &mut error);
            }
            return Err(error);
        }
        let reply: Value = match serde_json::from_slice(&response.body) {
            Ok(reply) => reply,
            Err(_) => return Err(TossError::new("market-response-invalid")),
        };
        state.budgets.insert(group(path).0, Budget::default());
        let value = reply
            .get("result")
            .ok_or_else(|| TossError::new("market-response-invalid"))?
            .clone();
        if ttl > 0.0 {
            if state.references.len() >= 512 {
                state.references.remove(0);
            }
            state
                .references
                .push((key, self.clock.monotonic(), value.clone()));
        }
        Ok(value)
    }
    pub fn get_with_retry(
        &self,
        path: &str,
        params: &[(String, String)],
        policy: RetryPolicy,
    ) -> Result<Value, TossError> {
        let mut waited = 0.0;
        for attempt in 0..policy.max_attempts.max(1) {
            match self.get(path, params) {
                Ok(value) => return Ok(value),
                Err(error) => {
                    let retryable = error.status == 429
                        || error.status >= 500
                        || error.code == "network-or-timeout";
                    let delay = error.retry_after.unwrap_or(0).max(0) as f64;
                    if !retryable
                        || attempt + 1 >= policy.max_attempts
                        || waited + delay > policy.max_wait_seconds
                    {
                        return Err(error);
                    }
                    self.clock.sleep(delay);
                    waited += delay;
                }
            }
        }
        Err(TossError::new("upstream-error"))
    }
    fn pace(&self, state: &mut State, path: &str) -> Result<(), TossError> {
        let (name, limit) = group(path);
        let rate = state.rates.entry(name).or_insert(Rate {
            limit,
            remaining: None,
            reset: 0.0,
            reset_at: 0.0,
            last: 0.0,
        });
        let now = self.clock.monotonic();
        let mut wait: f64 = 0.0;
        if rate.remaining.is_some_and(|value| value <= 0) {
            wait = wait.max((rate.reset_at - now).max(0.0));
        }
        wait = wait.max(1.1 / rate.limit as f64 - (now - rate.last));
        wait = wait.max(0.25 - (now - state.last_call));
        if wait > 8.0 {
            return Err(TossError::with_status(
                "rate-limited",
                429,
                Some((wait + 0.999) as i64),
                self.clock.unix(),
            ));
        }
        if wait > 0.0 {
            self.clock.sleep(wait);
        }
        rate.last = self.clock.monotonic();
        state.last_call = rate.last;
        Ok(())
    }
    fn update_rate(&self, state: &mut State, path: &str, headers: &Headers) {
        let (name, limit) = group(path);
        let rate = state.rates.entry(name).or_insert(Rate {
            limit,
            remaining: None,
            reset: 0.0,
            reset_at: 0.0,
            last: 0.0,
        });
        if let Some(limit) = header_i64(headers, "X-RateLimit-Limit").filter(|value| *value > 0) {
            rate.limit = limit;
        }
        if let Some(remaining) = header_i64(headers, "X-RateLimit-Remaining") {
            rate.remaining = Some(remaining.max(0));
        }
        let reset = header_i64(headers, "X-RateLimit-Reset");
        let retry = header_i64(headers, "Retry-After");
        if let Some(reset) = reset {
            rate.reset = (reset as f64).max(0.0);
        }
        if let Some(retry) = retry {
            rate.reset = rate.reset.max(retry.max(0) as f64);
        }
        if reset.is_some() || retry.is_some() {
            rate.reset_at = self.clock.monotonic() + rate.reset;
        }
    }
    fn budget_check(&self, state: &State, path: &str) -> Result<(), TossError> {
        if let Some(budget) = state.budgets.get(group(path).0) {
            let remaining = budget.until - self.clock.unix();
            if remaining > 0.0 {
                return Err(TossError::with_status(
                    budget.code.clone().unwrap_or_default(),
                    budget.status,
                    Some(remaining.ceil() as i64),
                    self.clock.unix(),
                ));
            }
        }
        Ok(())
    }
    fn budget_failure(&self, state: &mut State, path: &str, error: &mut TossError) {
        if !matches!(error.status, 401 | 403 | 429)
            && error.status < 500
            && error.code != "network-or-timeout"
        {
            return;
        }
        let budget = state.budgets.entry(group(path).0).or_default();
        budget.failures = (budget.failures + 1).min(5);
        let delay = match error.status {
            429 => {
                error
                    .retry_after
                    .map(|value| value as f64)
                    .unwrap_or((30.0 * 2f64.powi(budget.failures as i32 - 1)).min(480.0))
                    + (self.jitter)()
            }
            401 | 403 => 60.0,
            _ => (5.0 * 2f64.powi(budget.failures as i32 - 1)).min(60.0),
        };
        budget.until = self.clock.unix() + delay;
        budget.status = error.status;
        budget.code = Some(error.code.clone());
        error.retry_after = Some(delay.ceil() as i64);
        error.retry_at = Some(iso_micros(budget.until));
    }
    /// 검증·진단용: 키나 상향 본문이 없는 한도 상태만 반환한다.
    pub fn diagnostics(&self) -> Value {
        let state = lock(&self.state);
        let rates: serde_json::Map<String, Value> = state.rates.iter().map(|(name,rate)| ((*name).to_owned(),serde_json::json!({
            "limit":rate.limit,"remaining":rate.remaining,"reset":rate.reset,"reset_at":rate.reset_at,"last":rate.last}))).collect();
        let budgets: serde_json::Map<String, Value> = state.budgets.iter().map(|(name,budget)| ((*name).to_owned(),serde_json::json!({
            "until":budget.until,"failures":budget.failures,"status":budget.status,"code":budget.code}))).collect();
        serde_json::json!({"rate":rates,"budget":budgets,"last_call":state.last_call})
    }
}
fn header_i64(headers: &Headers, name: &str) -> Option<i64> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))?
        .1
        .trim()
        .parse()
        .ok()
}
fn allowed(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/candles"
            | "/api/v1/prices"
            | "/api/v1/stocks"
            | "/api/v1/stocks/all"
            | "/api/v1/market-calendar/KR"
            | "/api/v1/market-calendar/US"
    )
}
fn group(path: &str) -> (&'static str, i64) {
    match path {
        "/api/v1/candles" => ("MARKET_DATA_CHART", 5),
        "/api/v1/prices" => ("MARKET_DATA", 10),
        "/oauth2/token" => ("auth", 5),
        "/api/v1/stocks" => ("STOCK", 5),
        "/api/v1/stocks/all" => ("STOCK_ALL", 1),
        "/api/v1/market-calendar/KR" | "/api/v1/market-calendar/US" => ("MARKET_INFO", 3),
        _ => ("default", 5),
    }
}

/// 차트 응답 검증. 일봉 키는 거래소 시간대를 따른다.
/// 분봉은 초·마이크로초가 0이어야 하며 중복 시 뒤 행이 우선한다.
pub fn normalize_candles(
    rows: &[Value],
    timezone: &str,
    interval: &str,
) -> Result<Vec<Value>, TossError> {
    use chrono::Timelike;
    let zone: chrono_tz::Tz = timezone
        .parse()
        .map_err(|_| TossError::new("invalid-candle"))?;
    let mut indexed = BTreeMap::new();
    for row in rows {
        let error = || TossError::new("invalid-candle");
        let stamp = DateTime::parse_from_rfc3339(
            row.get("timestamp")
                .and_then(Value::as_str)
                .ok_or_else(error)?,
        )
        .map_err(|_| error())?;
        let mut values = Vec::new();
        for name in ["openPrice", "highPrice", "lowPrice", "closePrice", "volume"] {
            let value = row.get(name).ok_or_else(error)?;
            let number = value
                .as_f64()
                .or_else(|| value.as_str()?.trim().parse().ok())
                .or_else(|| value.as_bool().map(|value| if value { 1.0 } else { 0.0 }))
                .ok_or_else(error)?;
            if !number.is_finite() {
                return Err(error());
            }
            values.push(number);
        }
        let (open, high, low, close, volume) =
            (values[0], values[1], values[2], values[3], values[4]);
        if open.min(high).min(low).min(close) <= 0.0
            || volume < 0.0
            || !(low <= open.min(close) && open.max(close) <= high)
        {
            return Err(error());
        }
        let (sort, key) = match interval {
            "1m" if stamp.second() == 0 && stamp.nanosecond() == 0 => {
                (stamp.timestamp(), serde_json::json!(stamp.timestamp()))
            }
            "1d" => {
                let day = stamp.with_timezone(&zone).date_naive().to_string();
                (
                    stamp
                        .with_timezone(&zone)
                        .date_naive()
                        .and_hms_opt(0, 0, 0)
                        .ok_or_else(error)?
                        .and_utc()
                        .timestamp(),
                    serde_json::json!(day),
                )
            }
            _ => return Err(error()),
        };
        indexed.insert(sort,serde_json::json!({"t":key,"open":open,"high":high,"low":low,"close":close,"volume":volume}));
    }
    Ok(indexed.into_values().collect())
}
