//! 토스증권 Open API 실데이터 어댑터.
//!
//! 원본 `scripts/toss_market.py`의 인증·캔들 수집 계약만 그대로 옮긴다.
//! 자격 증명은 `TOSS_CREDENTIALS_FILE` → `./.local.json` → 사용자 설정 순서로 찾고,
//! 네트워크 응답 본문은 로그·화면에 남기지 않는다. 수집 결과는 야후 chart JSON
//! 모양으로 바꿔 기존 검증 파이프라인이 그대로 소비하게 한다(새 계산 없음).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const BASE: &str = "https://openapi.tossinvest.com";
const TIMEOUT: Duration = Duration::from_secs(20);
const PAGE: u32 = 200;
const PAGES: usize = 4;

#[derive(Clone)]
struct Credentials {
    id: String,
    secret: String,
}

fn config_paths() -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        paths.push(cwd.join(".local.json"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(std::path::PathBuf::from(home).join(".local/share/chart-assistant/.local.json"));
    }
    paths
}

fn credentials_path() -> Option<std::path::PathBuf> {
    if let Some(value) = std::env::var_os("TOSS_CREDENTIALS_FILE") {
        let path = std::path::PathBuf::from(value);
        return path.is_file().then_some(path);
    }
    for config in config_paths() {
        let Ok(text) = std::fs::read_to_string(&config) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(path) = value.get("tossCredentialsFile").and_then(Value::as_str) else {
            continue;
        };
        let path = std::path::PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn read_credentials() -> Result<Credentials, String> {
    let path = credentials_path().ok_or_else(|| "credentials-file-missing".to_owned())?;
    let text =
        std::fs::read_to_string(&path).map_err(|_| "credentials-file-unreadable".to_owned())?;
    let (mut id, mut secret) = (None, None);
    for line in text.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        let (is_id, is_secret) = (
            lower.starts_with("client id"),
            lower.starts_with("client secret"),
        );
        let rest = if is_id {
            &trimmed["client id".len()..]
        } else if is_secret {
            &trimmed["client secret".len()..]
        } else {
            continue;
        };
        let value = rest.trim_start_matches([':', '=', ' ', '\t']).trim();
        if value.is_empty() {
            continue;
        }
        if is_id {
            id = Some(value.to_owned());
        } else {
            secret = Some(value.to_owned());
        }
    }
    match (id, secret) {
        (Some(id), Some(secret)) => Ok(Credentials { id, secret }),
        _ => Err("credentials-format".to_owned()),
    }
}

fn toss_symbol(code: &str) -> Result<String, String> {
    let code = code.trim().to_ascii_uppercase();
    let bytes = code.as_bytes();
    if bytes.len() == 9 && code.ends_with(".KS") || bytes.len() == 9 && code.ends_with(".KQ") {
        return Ok(code[..6].to_owned());
    }
    if code.starts_with('^') || code.ends_with("-USD") {
        return Err("unsupported-market".to_owned());
    }
    if code.is_empty()
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err("invalid-symbol".to_owned());
    }
    Ok(code)
}

/// 그룹별 속도 상태와 실패 쿨다운(원본 `provider_budget`/`_pace` 이식).
#[derive(Default)]
struct RateBook {
    limit: HashMap<String, f64>,
    remaining: HashMap<String, f64>,
    reset_at: HashMap<String, Instant>,
    last: HashMap<String, Instant>,
    global_last: Option<Instant>,
    cooldown: HashMap<String, Instant>,
    failures: HashMap<String, u32>,
}

fn group_of(path: &str) -> &'static str {
    match path {
        "/oauth2/token" => "AUTH",
        "/api/v1/candles" => "MARKET_DATA_CHART",
        "/api/v1/prices" => "MARKET_DATA",
        "/api/v1/stocks" => "STOCK",
        "/api/v1/stocks/all" => "STOCK_ALL",
        p if p.contains("market-calendar") => "MARKET_INFO",
        _ => "default",
    }
}

fn default_limit(group: &str) -> f64 {
    match group {
        "MARKET_DATA" => 10.0,
        "STOCK" | "MARKET_DATA_CHART" | "AUTH" => 5.0,
        "STOCK_ALL" => 1.0,
        "MARKET_INFO" => 3.0,
        _ => 5.0,
    }
}

pub struct TossLive {
    http: reqwest::blocking::Client,
    credentials: Credentials,
    token: Mutex<Option<(String, Instant)>>,
    cache: Mutex<HashMap<String, (Instant, Vec<u8>)>>,
    rate: Mutex<RateBook>,
}

impl TossLive {
    pub fn from_config() -> Result<Self, String> {
        let credentials = read_credentials()?;
        let http = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|_| "http-client".to_owned())?;
        Ok(Self {
            http,
            credentials,
            token: Mutex::new(None),
            cache: Mutex::new(HashMap::new()),
            rate: Mutex::new(RateBook::default()),
        })
    }

    /// 원본 `ProviderBudget.check`+`_pace`: 쿨다운·토큰 버킷을 지키고,
    /// 8초를 넘는 대기는 작업자를 붙잡지 않고 rate-limited로 돌려준다.
    fn pace(&self, path: &str) -> Result<(), String> {
        let group = group_of(path);
        let mut book = self.rate.lock().map_err(|_| "rate-lock".to_owned())?;
        let now = Instant::now();
        if let Some(until) = book.cooldown.get(group).copied() {
            if until > now {
                return Err("rate-limited".to_owned());
            }
        }
        let limit = book
            .limit
            .get(group)
            .copied()
            .unwrap_or_else(|| default_limit(group));
        let mut wait = 0.0_f64;
        if book.remaining.get(group).copied().unwrap_or(1.0) <= 0.0 {
            if let Some(reset) = book.reset_at.get(group).copied() {
                wait = wait.max(reset.saturating_duration_since(now).as_secs_f64());
            }
        }
        if let Some(last) = book.last.get(group).copied() {
            wait = wait.max(1.1 / limit - now.saturating_duration_since(last).as_secs_f64());
        }
        if let Some(last) = book.global_last {
            wait = wait.max(0.25 - now.saturating_duration_since(last).as_secs_f64());
        }
        if wait > 8.0 {
            return Err("rate-limited".to_owned());
        }
        if wait > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(wait));
        }
        let now = Instant::now();
        book.last.insert(group.to_owned(), now);
        book.global_last = Some(now);
        Ok(())
    }

    /// 응답 헤더의 한도·재설정과 실패 쿨다운을 반영한다.
    fn settle(
        &self,
        path: &str,
        status: Option<u16>,
        headers: Option<&reqwest::header::HeaderMap>,
        error: Option<&str>,
    ) {
        let group = group_of(path);
        let Ok(mut book) = self.rate.lock() else {
            return;
        };
        let number = |name: &str| -> Option<f64> {
            headers?
                .get(name)
                .and_then(|value| value.to_str().ok())
                .and_then(|text| text.trim().parse::<f64>().ok())
        };
        if let Some(limit) = number("x-ratelimit-limit").filter(|value| *value > 0.0) {
            book.limit.insert(group.to_owned(), limit);
        }
        if let Some(remaining) = number("x-ratelimit-remaining") {
            book.remaining.insert(group.to_owned(), remaining.max(0.0));
        }
        let retry = number("retry-after")
            .or_else(|| number("x-ratelimit-reset"))
            .filter(|value| (0.0..=86_400.0).contains(value));
        if let Some(reset) = retry {
            book.reset_at.insert(
                group.to_owned(),
                Instant::now() + Duration::from_secs_f64(reset),
            );
        }
        let failed = error.is_some()
            || status.is_some_and(|code| code == 429 || code == 401 || code == 403 || code >= 500);
        if failed {
            let failures = book.failures.entry(group.to_owned()).or_insert(0);
            *failures = (*failures + 1).min(5);
            let base = match status {
                Some(429) => {
                    retry.unwrap_or_else(|| (30.0 * 2f64.powi(*failures as i32 - 1)).min(480.0))
                }
                Some(401) | Some(403) => 60.0,
                _ => (5.0 * 2f64.powi(*failures as i32 - 1)).min(60.0),
            };
            book.cooldown.insert(
                group.to_owned(),
                Instant::now() + Duration::from_secs_f64(base),
            );
        } else {
            book.failures.insert(group.to_owned(), 0);
            book.cooldown.remove(group);
        }
    }

    pub fn access_token(&self) -> Result<String, String> {
        let mut guard = self.token.lock().map_err(|_| "token-lock".to_owned())?;
        if let Some((token, until)) = guard.as_ref() {
            if Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        self.pace("/oauth2/token")?;
        let reply = self
            .http
            .post(format!("{BASE}/oauth2/token"))
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", &self.credentials.id),
                ("client_secret", &self.credentials.secret),
            ])
            .send();
        let reply = match reply {
            Ok(reply) => reply,
            Err(_) => {
                self.settle("/oauth2/token", None, None, Some("network-or-timeout"));
                return Err("network-or-timeout".to_owned());
            }
        };
        let status = reply.status();
        let headers = reply.headers().clone();
        let body = reply.text().map_err(|_| "token-body".to_owned())?;
        if !status.is_success() {
            self.settle(
                "/oauth2/token",
                Some(status.as_u16()),
                Some(&headers),
                Some("token"),
            );
            return Err(match status.as_u16() {
                400 => "invalid-request".to_owned(),
                401 => "authentication-failed".to_owned(),
                403 => "permission-or-ip-denied".to_owned(),
                429 => "rate-limited".to_owned(),
                _ => "upstream-error".to_owned(),
            });
        }
        self.settle("/oauth2/token", Some(status.as_u16()), Some(&headers), None);
        let value: Value =
            serde_json::from_str(&body).map_err(|_| "token-response-invalid".to_owned())?;
        let token = value
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or_else(|| "token-response-invalid".to_owned())?
            .to_owned();
        let expires = value
            .get("expires_in")
            .and_then(Value::as_f64)
            .unwrap_or(60.0);
        let until = Instant::now() + Duration::from_secs_f64((expires - 30.0).max(1.0));
        *guard = Some((token.clone(), until));
        Ok(token)
    }

    fn get(&self, path: &str, params: &[(&str, String)]) -> Result<Value, String> {
        let token = self.access_token()?;
        self.pace(path)?;
        let reply = self
            .http
            .get(format!("{BASE}{path}"))
            .query(params)
            .bearer_auth(token)
            .send();
        let reply = match reply {
            Ok(reply) => reply,
            Err(_) => {
                self.settle(path, None, None, Some("network-or-timeout"));
                return Err("network-or-timeout".to_owned());
            }
        };
        let status = reply.status();
        let headers = reply.headers().clone();
        let body = reply.text().map_err(|_| "request-body".to_owned())?;
        if !status.is_success() {
            self.settle(path, Some(status.as_u16()), Some(&headers), Some("request"));
            return Err(match status.as_u16() {
                400 => "invalid-request".to_owned(),
                401 => "authentication-failed".to_owned(),
                403 => "permission-or-ip-denied".to_owned(),
                429 => "rate-limited".to_owned(),
                _ => "upstream-error".to_owned(),
            });
        }
        self.settle(path, Some(status.as_u16()), Some(&headers), None);
        serde_json::from_str(&body).map_err(|_| "invalid-json".to_owned())
    }

    fn daily(&self, symbol: &str) -> Result<Vec<u8>, String> {
        let toss = toss_symbol(symbol)?;
        if let Some((at, body)) = self
            .cache
            .lock()
            .map_err(|_| "cache-lock".to_owned())?
            .get(&toss)
        {
            if at.elapsed() < Duration::from_secs(30) {
                return Ok(body.clone());
            }
        }
        let mut rows: Vec<(String, f64, f64, f64, f64, f64)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut before: Option<String> = None;
        for _ in 0..PAGES {
            let mut params = vec![
                ("symbol", toss.clone()),
                ("interval", "1d".to_owned()),
                ("count", PAGE.to_string()),
                ("adjusted", "true".to_owned()),
            ];
            if let Some(cursor) = &before {
                params.push(("before", cursor.clone()));
            }
            let reply = self.get("/api/v1/candles", &params)?;
            // 응답은 {"result": {"candles": [...], "nextBefore": ...}} 이고 값은 문자열이다.
            let result = reply.get("result").cloned().unwrap_or(reply);
            let candles = result
                .get("candles")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for row in &candles {
                let Some(stamp) = row.get("timestamp").and_then(Value::as_str) else {
                    continue;
                };
                let num = |key: &str| -> Option<f64> {
                    let value = row.get(key)?;
                    value
                        .as_f64()
                        .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
                };
                let (Some(open), Some(high), Some(low), Some(close), Some(volume)) = (
                    num("openPrice"),
                    num("highPrice"),
                    num("lowPrice"),
                    num("closePrice"),
                    num("volume"),
                ) else {
                    continue;
                };
                let date = stamp.get(..10).unwrap_or(stamp).to_owned();
                rows.push((date, open, high, low, close, volume));
            }
            let cursor = result
                .get("nextBefore")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let Some(cursor) = cursor else { break };
            if !seen.insert(cursor.clone()) {
                break;
            }
            before = Some(cursor);
        }
        let mut by_date: std::collections::BTreeMap<String, (f64, f64, f64, f64, f64)> =
            Default::default();
        for (date, o, h, l, c, v) in rows {
            by_date.insert(date, (o, h, l, c, v));
        }
        if by_date.is_empty() {
            return Err("no-candles".to_owned());
        }
        // 날짜를 한국장 09:00(KST)=00:00 UTC 초로 바꿔 야후 파서가 같은 거래일로 읽게 한다.
        let mut timestamps = Vec::new();
        let (mut opens, mut highs, mut lows, mut closes, mut volumes) =
            (vec![], vec![], vec![], vec![], vec![]);
        for (date, (o, h, l, c, v)) in by_date {
            let Ok(day) = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d") else {
                continue;
            };
            let Some(stamp) = day.and_hms_opt(0, 0, 0) else {
                continue;
            };
            timestamps.push(stamp.and_utc().timestamp());
            opens.push(json!(o));
            highs.push(json!(h));
            lows.push(json!(l));
            closes.push(json!(c));
            volumes.push(json!(v));
        }
        let body = serde_json::to_vec(&json!({
            "chart": {
                "error": Value::Null,
                "result": [{
                    "timestamp": timestamps,
                    "indicators": {"quote": [{
                        "open": opens, "high": highs, "low": lows, "close": closes, "volume": volumes
                    }]}
                }]
            }
        }))
        .map_err(|_| "encode".to_owned())?;
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(toss, (Instant::now(), body.clone()));
        }
        Ok(body)
    }
}

impl chart_collector::YahooClient for TossLive {
    fn history(
        &self,
        symbol: &str,
        timeframe: chart_yahoo_fetch::Timeframe,
    ) -> Result<Vec<u8>, chart_collector::Error> {
        if timeframe != chart_yahoo_fetch::Timeframe::D {
            return Err(chart_collector::Error::named(
                "unsupported",
                "토스 일봉만 지원",
            ));
        }
        self.daily(symbol)
            .map_err(|code| chart_collector::Error::named("TossError", code))
    }
}
