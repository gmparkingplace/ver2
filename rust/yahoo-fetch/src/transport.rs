use crate::{normalize_symbol, Error, Result, Timeframe};
use chrono::Utc;
use reqwest::blocking::Client as Http;
use reqwest::redirect::Policy;
use serde::Serialize;
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

pub const USER_AGENT: &str =
    "Mozilla/5.0 (compatible; ChartAssistantVerification/0.1; public-market-data)";
#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub timeout: Duration,
    pub minimum_spacing: Duration,
    pub max_attempts: usize,
    pub request_budget: usize,
    pub max_body_bytes: usize,
    pub max_retry_wait: Duration,
}
impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(20),
            minimum_spacing: Duration::from_millis(1100),
            max_attempts: 2,
            request_budget: 30,
            max_body_bytes: 16 * 1024 * 1024,
            max_retry_wait: Duration::from_secs(10),
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Attempt {
    pub started_at: String,
    pub finished_at: String,
    pub url: String,
    pub status: Option<u16>,
    pub retry_after: Option<String>,
    pub elapsed_millis: u128,
    pub bytes: usize,
    pub error: Option<String>,
}
#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub body: Vec<u8>,
    pub attempts: Vec<Attempt>,
    pub fetched_at: String,
    pub status: u16,
}
struct Limits {
    last: Option<Instant>,
    count: usize,
}
// 복제 클라이언트도 Yahoo 호출 예산과 초당 한도를 함께 쓴다.
static YAHOO_LIMITS: OnceLock<Mutex<Limits>> = OnceLock::new();
pub struct Client {
    http: Http,
    options: ClientOptions,
    local: Limits,
    pub attempts: Vec<Attempt>,
}
fn iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}
impl Client {
    pub fn new(options: ClientOptions) -> Result<Self> {
        if options.max_attempts == 0
            || options.max_attempts > 30
            || options.request_budget == 0
            || options.max_body_bytes == usize::MAX
        {
            return Err(Error::new("options", "조회 예산은 양수여야 합니다"));
        }
        let http = Http::builder()
            .user_agent(USER_AGENT)
            .redirect(Policy::none())
            .timeout(options.timeout)
            .connect_timeout(options.timeout)
            .no_proxy()
            .build()
            .map_err(|e| Error::new("client", e.to_string()))?;
        Ok(Self {
            http,
            options,
            local: Limits {
                last: None,
                count: 0,
            },
            attempts: vec![],
        })
    }
    pub fn chart_url(symbol: &str, tf: Timeframe) -> Result<String> {
        let symbol = normalize_symbol(symbol)?;
        let mut url = reqwest::Url::parse("https://query1.finance.yahoo.com/v8/finance/chart/")
            .map_err(|e| Error::new("url", e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| Error::new("url", "조회 URL 오류"))?
            .pop_if_empty()
            .push(&symbol);
        let (interval, range) = tf.spec();
        url.query_pairs_mut()
            .append_pair("range", range)
            .append_pair("interval", interval)
            .append_pair("includePrePost", "false")
            .append_pair("events", "div,splits,capitalGains")
            .append_pair("includeAdjustedClose", "true");
        Ok(url.into())
    }
    fn binance_pair(symbol: &str) -> Option<String> {
        let base = symbol.strip_suffix("-USD")?;
        if base.is_empty() {
            return None;
        }
        // Yahoo 고유 숫자 접미사 코인 보정 (예: SUI20947-USD -> SUIUSDT)
        let clean = match base {
            "SUI20947" => "SUI",
            "TON11419" => "TON",
            "PEPE24478" => "PEPE",
            "RENDER" | "RNDR" => "RENDER",
            other => other,
        };
        if !clean.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(format!("{}USDT", clean.to_ascii_uppercase()))
    }
    fn fetch_binance_crypto(&mut self, symbol: &str, tf: Timeframe) -> Option<FetchResponse> {
        let pair = Self::binance_pair(symbol)?;
        let interval = match tf {
            Timeframe::D | Timeframe::W | Timeframe::M => "1d",
            Timeframe::M5 => "5m",
            Timeframe::M15 => "15m",
            Timeframe::M30 => "30m",
            Timeframe::H1 | Timeframe::H2 | Timeframe::H4 => "1h",
        };
        let url = format!(
            "https://data-api.binance.vision/api/v3/klines?symbol={pair}&interval={interval}&limit=1000"
        );
        let started_at = iso();
        let t0 = Instant::now();
        let resp = match self.http.get(&url).send() {
            Ok(r) => r,
            Err(e) => {
                self.attempts.push(Attempt {
                    started_at,
                    finished_at: iso(),
                    url,
                    status: None,
                    retry_after: None,
                    elapsed_millis: t0.elapsed().as_millis(),
                    bytes: 0,
                    error: Some(e.to_string()),
                });
                return None;
            }
        };
        let status = resp.status().as_u16();
        if status != 200 {
            self.attempts.push(Attempt {
                started_at,
                finished_at: iso(),
                url,
                status: Some(status),
                retry_after: None,
                elapsed_millis: t0.elapsed().as_millis(),
                bytes: 0,
                error: Some(format!("HTTP {status}")),
            });
            return None;
        }
        let mut raw = Vec::new();
        if resp
            .take(self.options.max_body_bytes as u64)
            .read_to_end(&mut raw)
            .is_err()
        {
            return None;
        }
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&raw).ok()?;
        if rows.len() < 10 {
            return None;
        }
        let mut timestamps = Vec::with_capacity(rows.len());
        let mut opens = Vec::with_capacity(rows.len());
        let mut highs = Vec::with_capacity(rows.len());
        let mut lows = Vec::with_capacity(rows.len());
        let mut closes = Vec::with_capacity(rows.len());
        let mut volumes = Vec::with_capacity(rows.len());
        let parse_f64 = |v: &serde_json::Value| -> Option<f64> {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                .filter(|n| n.is_finite())
        };
        for row in &rows {
            let arr = row.as_array()?;
            if arr.len() < 6 {
                continue;
            }
            let open_ms = arr[0].as_i64()?;
            let o = parse_f64(&arr[1])?;
            let h = parse_f64(&arr[2])?;
            let l = parse_f64(&arr[3])?;
            let c = parse_f64(&arr[4])?;
            let v = parse_f64(&arr[5]).unwrap_or(0.0);
            if o <= 0.0 || h <= 0.0 || l <= 0.0 || c <= 0.0 || h < l {
                continue;
            }
            timestamps.push(open_ms / 1000);
            opens.push(o);
            highs.push(h);
            lows.push(l);
            closes.push(c);
            volumes.push(v);
        }
        if timestamps.len() < 10 {
            return None;
        }
        let yahoo_compat = serde_json::json!({
            "chart": {
                "result": [{
                    "meta": {
                        "currency": "USD",
                        "symbol": symbol,
                        "exchangeName": "Binance",
                        "instrumentType": "CRYPTOCURRENCY",
                        "gmtoffset": 0,
                        "timezone": "UTC",
                        "exchangeTimezoneName": "UTC"
                    },
                    "timestamp": timestamps,
                    "indicators": {
                        "quote": [{
                            "open": opens,
                            "high": highs,
                            "low": lows,
                            "close": closes,
                            "volume": volumes
                        }],
                        "adjclose": [{
                            "adjclose": closes
                        }]
                    }
                }],
                "error": null
            }
        });
        let body = serde_json::to_vec(&yahoo_compat).ok()?;
        let finished_at = iso();
        self.attempts.push(Attempt {
            started_at,
            finished_at: finished_at.clone(),
            url,
            status: Some(200),
            retry_after: None,
            elapsed_millis: t0.elapsed().as_millis(),
            bytes: body.len(),
            error: None,
        });
        Some(FetchResponse {
            body,
            attempts: self.attempts.clone(),
            fetched_at: finished_at,
            status: 200,
        })
    }
    pub fn fetch(&mut self, symbol: &str, tf: Timeframe) -> Result<FetchResponse> {
        let norm = normalize_symbol(symbol)?;
        if norm.ends_with("-USD") {
            if let Some(resp) = self.fetch_binance_crypto(&norm, tf) {
                return Ok(resp);
            }
        }
        self.fetch_url(&Self::chart_url(&norm, tf)?)
    }
    /// Yahoo HTTPS 또는 합성 시험용 루프백 HTTP만 허용한다. 리다이렉트는 자동 추적하지 않는다.
    pub fn fetch_url(&mut self, url: &str) -> Result<FetchResponse> {
        let url_parsed = reqwest::Url::parse(url).map_err(|e| Error::new("url", e.to_string()))?;
        let yahoo = matches!(
            url_parsed.host_str(),
            Some("query1.finance.yahoo.com" | "query2.finance.yahoo.com")
        ) && url_parsed.scheme() == "https";
        let local = matches!(
            url_parsed.host_str(),
            Some("127.0.0.1" | "[::1]" | "localhost")
        ) && url_parsed.scheme() == "http";
        if !(yahoo || local)
            || !url_parsed.username().is_empty()
            || url_parsed.password().is_some()
            || matches!(url_parsed.port_or_known_default(), Some(8734 | 8735))
        {
            return Err(Error::new("url-policy", "허용되지 않은 조회 주소"));
        }
        let begin = self.attempts.len();
        for attempt in 0..self.options.max_attempts {
            if yahoo {
                let mut limit = YAHOO_LIMITS
                    .get_or_init(|| {
                        Mutex::new(Limits {
                            last: None,
                            count: 0,
                        })
                    })
                    .lock()
                    .map_err(|_| Error::new("lock", "조회 한도 잠금 오류"))?;
                reserve(
                    &mut limit,
                    self.options.request_budget.min(30),
                    self.options.minimum_spacing.max(Duration::from_secs(1)),
                )?;
            } else {
                reserve(
                    &mut self.local,
                    self.options.request_budget,
                    self.options.minimum_spacing,
                )?;
            }
            let started_at = iso();
            let start = Instant::now();
            let result = self.http.get(url).send();
            let mut record = Attempt {
                started_at,
                finished_at: String::new(),
                url: url.into(),
                status: None,
                retry_after: None,
                elapsed_millis: 0,
                bytes: 0,
                error: None,
            };
            let outcome = match result {
                Err(e) => Err(Error::new(
                    if e.is_timeout() {
                        "timeout"
                    } else {
                        "transport"
                    },
                    if e.is_timeout() {
                        "공급처 조회 시간초과".into()
                    } else {
                        e.to_string()
                    },
                )),
                Ok(mut response) => {
                    let status = response.status().as_u16();
                    record.status = Some(status);
                    record.retry_after = response
                        .headers()
                        .get("Retry-After")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    let retry = record.retry_after.as_deref().and_then(retry_after);
                    let mut bytes = Vec::new();
                    match Read::by_ref(&mut response)
                        .take(self.options.max_body_bytes as u64 + 1)
                        .read_to_end(&mut bytes)
                    {
                        Err(e) => Err(Error::new(
                            if e.kind() == std::io::ErrorKind::TimedOut
                                || e.get_ref()
                                    .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
                                    .is_some_and(reqwest::Error::is_timeout)
                                || e.to_string().contains("timed out")
                            {
                                "timeout"
                            } else {
                                "body"
                            },
                            format!("응답 읽기 오류: {e}"),
                        )),
                        Ok(_) => {
                            record.bytes = bytes.len();
                            if bytes.len() > self.options.max_body_bytes {
                                Err(Error::new("body-size", "야후 응답 크기 초과"))
                            } else if !(200..300).contains(&status) {
                                let mut e = Error::new(
                                    if status == 429 {
                                        "rate-limit"
                                    } else if (300..400).contains(&status) {
                                        "redirect"
                                    } else {
                                        "http"
                                    },
                                    format!("Yahoo HTTP {status}"),
                                );
                                e.status = Some(status);
                                e.retry_after_seconds = retry;
                                Err(e)
                            } else if bytes.is_empty() {
                                Err(Error::new("empty-body", "야후 빈 응답"))
                            } else {
                                Ok((bytes, status))
                            }
                        }
                    }
                }
            };
            record.finished_at = iso();
            record.elapsed_millis = start.elapsed().as_millis();
            if let Err(e) = &outcome {
                record.error = Some(e.code.clone());
            }
            self.attempts.push(record);
            match outcome {
                Ok((body, status)) => {
                    return Ok(FetchResponse {
                        body,
                        attempts: self.attempts[begin..].to_vec(),
                        fetched_at: iso(),
                        status,
                    })
                }
                Err(e) => {
                    let retryable = e.code == "timeout"
                        || e.code == "transport"
                        || e.status == Some(429)
                        || e.status.is_some_and(|s| (500..600).contains(&s));
                    if !retryable || attempt + 1 == self.options.max_attempts {
                        return Err(e);
                    }
                    let wait = Duration::from_secs(
                        e.retry_after_seconds.unwrap_or(1u64 << attempt.min(4)),
                    );
                    // 긴 Retry-After는 조기 재시도하지 않고 호출자에게 반환한다.
                    if wait > self.options.max_retry_wait {
                        return Err(e);
                    }
                    std::thread::sleep(wait);
                }
            }
        }
        Err(Error::new("attempts", "再試行回数終了"))
    }
}
fn reserve(limit: &mut Limits, budget: usize, spacing: Duration) -> Result<()> {
    if limit.count >= budget {
        return Err(Error::new("budget", "Yahoo 호출 예산 초과"));
    }
    if let Some(last) = limit.last {
        if let Some(wait) = spacing.checked_sub(last.elapsed()) {
            std::thread::sleep(wait);
        }
    }
    limit.last = Some(Instant::now());
    limit.count += 1;
    Ok(())
}
fn retry_after(s: &str) -> Option<u64> {
    s.trim().parse().ok().or_else(|| {
        httpdate::parse_http_date(s).ok().map(|at| {
            at.duration_since(SystemTime::now())
                .unwrap_or_default()
                .as_secs()
                + 1
        })
    })
}
