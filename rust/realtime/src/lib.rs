//! 실시간 표시 라우트. 공급처·구독·시계는 명시적으로 주입한다.
#![forbid(unsafe_code)]
use chart_json_compat::{Layout, dumps};
use chart_offline_server::{
    OfflineServer, Request, Response, Runtime, ServiceReply, ServiceRoutes,
};
use chart_toss::stream::{ListenerId, TradeHub};
use serde_json::{Value, json};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const HEARTBEAT: &[u8] = b": heartbeat\n\n";
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(15);

/// 원본 예외의 공개 속성. 메시지는 200글자까지만 응답한다.
#[derive(Clone, Debug)]
pub struct RouteError {
    pub message: String,
    pub code: Option<String>,
    pub upstream_status: Option<u16>,
    pub retry_at: Box<Value>,
    pub retry_after: Option<String>,
    pub last_success_at: Box<Value>,
    pub timeout: bool,
}
impl RouteError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            upstream_status: None,
            retry_at: Box::new(Value::Null),
            retry_after: None,
            last_success_at: Box::new(Value::Null),
            timeout: false,
        }
    }
}
/// Yahoo 조회 결과만 받는다. 실제 HTTP 구현은 이 crate에 없다.
#[derive(Clone, Debug, Default)]
pub struct MarketContextInput {
    pub closes: Vec<f64>,
    pub as_of: String,
    pub fetched_at: String,
    pub provider_failed: bool,
}
/// `next`의 None은 5초 무수신이며 EOF가 아니다. 종료는 I/O 오류로 전달한다.
pub trait Subscription: Send {
    fn next(&mut self, timeout: Duration) -> io::Result<Option<Value>>;
    fn close(&mut self);
}
/// 개인 설정·인증·DB의 자동 탐색이 없는 공급처 경계.
pub trait Sources: Send + Sync {
    fn enabled(&self) -> bool;
    fn subscribe(&self, code: &str) -> Result<Box<dyn Subscription>, RouteError>;
    fn snapshot(&self, symbol: &str) -> Result<Vec<Value>, RouteError>;
    fn market_context(&self, code: &str) -> MarketContextInput;
    /// 기존 수집기가 없으면 None. 이 조회에서 수집기를 만들면 안 된다.
    fn minute_progress(&self, code: &str, timeframe: &str) -> Result<Option<Value>, RouteError>;
}
/// 허브 구동·재접속은 rust/toss 소유다. 이 어댑터는 대기와 구독 해제만 한다.
pub struct HubSubscription {
    hub: Arc<Mutex<TradeHub>>,
    listener: Option<ListenerId>,
}
impl HubSubscription {
    pub fn subscribe(hub: Arc<Mutex<TradeHub>>, code: &str) -> Result<Self, RouteError> {
        let listener = hub
            .lock()
            .map_err(|_| RouteError::new("stream-lock"))?
            .subscribe(code)
            .map_err(RouteError::new)?;
        Ok(Self {
            hub,
            listener: Some(listener),
        })
    }
}
impl Subscription for HubSubscription {
    fn next(&mut self, timeout: Duration) -> io::Result<Option<Value>> {
        let start = std::time::Instant::now();
        loop {
            let Some(id) = self.listener else {
                return Err(io::ErrorKind::BrokenPipe.into());
            };
            if let Some(value) = self
                .hub
                .lock()
                .map_err(|_| io::Error::other("stream-lock"))?
                .poll(id)
            {
                return Ok(Some(value));
            }
            if start.elapsed() >= timeout {
                return Ok(None);
            }
            std::thread::sleep(
                Duration::from_millis(10).min(timeout.saturating_sub(start.elapsed())),
            );
        }
    }
    fn close(&mut self) {
        if let Some(id) = self.listener.take()
            && let Ok(mut hub) = self.hub.lock()
        {
            hub.unsubscribe(id);
        }
    }
}
impl Drop for HubSubscription {
    fn drop(&mut self) {
        self.close();
    }
}

pub trait Clock: Send + Sync {
    fn unix_seconds(&self) -> f64;
    fn iso_now(&self) -> String;
}
struct GuardClock(Arc<dyn Clock>);
impl Runtime for GuardClock {
    fn now(&self) -> f64 {
        self.0.unix_seconds()
    }
    fn command_id(&self) -> io::Result<String> {
        Err(io::Error::other("식별자 생성 경로 아님"))
    }
}
/// 헤더까지 준비된 응답 또는 열린 하향 스트림. 스트림을 모아 JSON으로 바꾸지 않는다.
pub enum RouteReply {
    Response(Response),
    Stream(StreamSession),
}
pub struct StreamSession {
    pub response: Response,
    symbol: String,
    sources: Arc<dyn Sources>,
    subscription: Box<dyn Subscription>,
}
impl StreamSession {
    /// 호출자는 먼저 소켓 쓰기 제한을 WRITE_TIMEOUT으로 설정한다.
    /// 헤더·프레임을 즉시 flush하며 I/O 종료는 원본처럼 정상 정리한다.
    pub fn write_to(mut self, output: &mut dyn Write) -> io::Result<()> {
        let result = self.run(output);
        match result {
            Err(e) if e.kind() != io::ErrorKind::InvalidData => Ok(()),
            other => other,
        }
    }
    fn run(&mut self, output: &mut dyn Write) -> io::Result<()> {
        output.write_all(&self.response.to_bytes())?;
        output.flush()?;
        match self.sources.snapshot(&self.symbol) {
            Ok(rows) => {
                if let Some(row) = rows.first() {
                    let price = row["lastPrice"]
                        .as_f64()
                        .or_else(|| row["lastPrice"].as_str()?.trim().parse().ok())
                        .or_else(|| {
                            row["lastPrice"]
                                .as_bool()
                                .map(|v| if v { 1.0 } else { 0.0 })
                        })
                        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "lastPrice"))?;
                    if !price.is_finite() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Out of range float values are not JSON compliant",
                        ));
                    }
                    let timestamp = row
                        .get("timestamp")
                        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "timestamp"))?;
                    let currency = row
                        .get("currency")
                        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "currency"))?;
                    write_frame(
                        output,
                        &json!({"kind":"quote","price":price,"timestamp":timestamp,
                    "currency":currency,"source":"toss-rest"}),
                    )?;
                }
            }
            Err(_) => write_frame(
                output,
                &json!({"kind":"status","state":"quote-unavailable"}),
            )?,
        }
        loop {
            match self.subscription.next(READ_TIMEOUT)? {
                Some(value) => write_frame(output, &value)?,
                None => {
                    output.write_all(HEARTBEAT)?;
                    output.flush()?;
                }
            }
        }
    }
}
impl Drop for StreamSession {
    fn drop(&mut self) {
        self.subscription.close();
    }
}
fn write_frame(output: &mut dyn Write, value: &Value) -> io::Result<()> {
    let text =
        dumps(value, Layout::Body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    output.write_all(format!("data: {text}\n\n").as_bytes())?;
    output.flush()
}

pub struct RealtimeRoutes {
    sources: Arc<dyn Sources>,
    clock: Arc<dyn Clock>,
    guard: OfflineServer,
}
impl RealtimeRoutes {
    pub fn new(sources: Arc<dyn Sources>, clock: Arc<dyn Clock>, server_header: &str) -> Self {
        let guard = OfflineServer::with_runtime("realtime", Arc::new(GuardClock(clock.clone())))
            .with_server_header(server_header);
        Self {
            sources,
            clock,
            guard,
        }
    }
    /// 전송 계층의 SSE 분기용 진입점. 루프백·Host·Origin을 공급처보다 먼저 검사한다.
    pub fn prepare(&self, request: &Request, port: u16) -> Option<RouteReply> {
        let (path, query) = chart_offline_server::service_target(&request.target);
        let path = chart_offline_server::parsed_path(path);
        if request.method != "GET"
            || !matches!(
                path,
                "/api/toss/stream" | "/api/market-context" | "/api/intraday-status"
            )
        {
            return None;
        }
        let base = self.guard.handle(request.clone(), port);
        if matches!(base.status, 400 | 403) {
            return Some(RouteReply::Response(base));
        }
        let fields = chart_offline_server::query_fields(query);
        let code = first(&fields, "code", "");
        if path == "/api/toss/stream" {
            if !self.sources.enabled() {
                return Some(RouteReply::Response(error(
                    base,
                    503,
                    "Toss not configured",
                )));
            }
            if request.header("Origin").is_some_and(|o| {
                o != format!("http://127.0.0.1:{port}") && o != format!("http://localhost:{port}")
            }) {
                return Some(RouteReply::Response(error(
                    base,
                    403,
                    "Same-origin required",
                )));
            }
            let subscription = chart_toss::toss_symbol(code).and_then(|symbol| {
                self.sources
                    .subscribe(code)
                    .map(|s| (symbol, s))
                    .map_err(|_| "subscription")
            });
            return Some(match subscription {
                Err(_) => RouteReply::Response(error(base, 400, "Unsupported subscription")),
                Ok((symbol, subscription)) => {
                    let mut response = base;
                    response.status = 200;
                    response.reason = "OK".into();
                    response.body.clear();
                    response.headers = with_headers(
                        &response,
                        vec![
                            (
                                "Content-Type".into(),
                                "text/event-stream; charset=utf-8".into(),
                            ),
                            ("Cache-Control".into(), "no-cache".into()),
                            ("X-Accel-Buffering".into(), "no".into()),
                        ],
                    );
                    RouteReply::Stream(StreamSession {
                        response,
                        symbol,
                        sources: self.sources.clone(),
                        subscription,
                    })
                }
            });
        }
        let result = self.json_payload(path, &fields);
        Some(RouteReply::Response(self.json_response(base, result)))
    }
    fn json_payload(&self, path: &str, fields: &[(String, String)]) -> Result<Value, RouteError> {
        let code = first(fields, "code", "");
        let mut value = if path == "/api/market-context" {
            let applicable = !(code.ends_with("-USD")
                || code.ends_with(".KS")
                || code.ends_with(".KQ")
                || matches!(code, "^KS11" | "^KQ11"));
            let input = if applicable {
                self.sources.market_context(code)
            } else {
                MarketContextInput::default()
            };
            // 원본은 이 라우트에서 코드를 정규화하지 않는다. 순수 함수의 시장 판정에
            // 원본의 접미사 판정을 전달한다.
            let market_code = if code.ends_with("-USD") {
                "BTC-USD"
            } else if code.ends_with(".KS")
                || code.ends_with(".KQ")
                || matches!(code, "^KS11" | "^KQ11")
            {
                "005930.KS"
            } else {
                "NVDA"
            };
            chart_yahoo_fetch::market_context(
                market_code,
                &input.closes,
                &input.as_of,
                &input.fetched_at,
                input.provider_failed,
            )
        } else {
            let code = chart_market_universe::norm_code(code);
            if code.is_empty() {
                return Err(RouteError::new("종목 코드 없음"));
            }
            let tf = first(fields, "tf", "H4");
            let timeframe = chart_yahoo_fetch::Timeframe::parse(tf)
                .map_err(|_| RouteError::new("unsupported-intraday-timeframe"))?;
            let unknown = chart_yahoo_fetch::intraday_status(&code, timeframe)
                .map_err(|_| RouteError::new("unsupported-intraday-timeframe"))?;
            if code.starts_with('^') || chart_market_universe::is_coin(&code) {
                unknown
            } else {
                match self.sources.minute_progress(&code, tf)? {
                    Some(mut value) => {
                        value["symbol"] = json!(code);
                        value
                    }
                    None => unknown,
                }
            }
        };
        if value.is_object() {
            value["servedAt"] = json!(self.clock.iso_now());
        }
        Ok(value)
    }
    fn json_response(&self, base: Response, result: Result<Value, RouteError>) -> Response {
        let (status, value, mut headers) = match result {
            Ok(value) => (200, value, vec![]),
            Err(e) => {
                let inferred = if e.timeout || e.message.contains("시간초과") {
                    "timeout"
                } else if e.message.contains("코드 없음") {
                    "invalid"
                } else if e.message.contains("없음") || e.message.contains("부족") {
                    "nodata"
                } else {
                    "provider"
                };
                let kind = e.code.as_deref().unwrap_or(inferred);
                let upstream = if kind == "queue-busy" {
                    None
                } else {
                    e.upstream_status.filter(|s| *s != 0)
                };
                let status = if kind == "queue-busy" {
                    503
                } else if upstream == Some(429) {
                    429
                } else if matches!(kind, "timeout" | "network-or-timeout") {
                    504
                } else if upstream.is_some()
                    || matches!(kind, "upstream-error" | "market-response-invalid")
                {
                    502
                } else {
                    400
                };
                let headers = e
                    .retry_after
                    .map(|v| vec![("Retry-After".into(), v)])
                    .unwrap_or_default();
                (
                    status,
                    json!({"error":e.message.chars().take(200).collect::<String>(),"kind":kind,
                    "upstreamStatus":upstream,"retryAt":e.retry_at,"lastSuccessAt":e.last_success_at,"stale":true}),
                    headers,
                )
            }
        };
        let body = match dumps(&value, Layout::Body) {
            Ok(s) => s.into_bytes(),
            Err(_) => {
                return Response {
                    status: 0,
                    reason: String::new(),
                    headers: vec![],
                    body: vec![],
                };
            }
        };
        headers.extend([
            (
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            ),
            ("Content-Length".into(), body.len().to_string()),
        ]);
        Response {
            status,
            reason: reason(status).into(),
            headers: with_headers(&base, headers),
            body,
        }
    }
}
impl ServiceRoutes for RealtimeRoutes {
    fn response(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        _port: u16,
    ) -> Option<ServiceReply> {
        let path = chart_offline_server::parsed_path(path);
        if request.method != "GET"
            || !matches!(path, "/api/market-context" | "/api/intraday-status")
        {
            return None;
        }
        let result = self.json_payload(path, &chart_offline_server::query_fields(query));
        // 기존 ServiceReply에는 임의 응답 헤더가 없다. Retry-After가 필요한 경우
        // 리드는 prepare 진입점을 사용해야 한다.
        let base = Response {
            status: 200,
            reason: String::new(),
            headers: vec![],
            body: vec![],
        };
        let response = self.json_response(base, result);
        Some(if response.status == 0 {
            ServiceReply::Abort
        } else {
            ServiceReply::ApiBytes(response.status, response.body)
        })
    }
}
fn first<'a>(fields: &'a [(String, String)], key: &str, default: &'a str) -> &'a str {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map_or(default, |(_, v)| v)
}
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        429 => "Too Many Requests",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "???",
    }
}
fn with_headers(base: &Response, headers: Vec<(String, String)>) -> Vec<(String, String)> {
    base.headers
        .iter()
        .take(2)
        .cloned()
        .chain(headers)
        .chain(
            base.headers
                .iter()
                .filter(|(k, _)| {
                    matches!(
                        k.as_str(),
                        "X-Content-Type-Options" | "X-Frame-Options" | "Referrer-Policy"
                    )
                })
                .cloned(),
        )
        .collect()
}
fn error(base: Response, status: u16, message: &str) -> Response {
    let explanation = match status {
        400 => "Bad request syntax or unsupported method",
        403 => "Request forbidden -- authorization will not help",
        503 => "The server cannot process the request due to a high load",
        _ => "???",
    };
    let body = format!("<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n        <style type=\"text/css\">\n            :root {{\n                color-scheme: light dark;\n            }}\n        </style>\n        <title>Error response</title>\n    </head>\n    <body>\n        <h1>Error response</h1>\n        <p>Error code: {status}</p>\n        <p>Message: {message}.</p>\n        <p>Error code explanation: {status} - {explanation}.</p>\n    </body>\n</html>\n").into_bytes();
    let headers = with_headers(
        &base,
        vec![
            ("Connection".into(), "close".into()),
            ("Content-Type".into(), "text/html;charset=utf-8".into()),
            ("Content-Length".into(), body.len().to_string()),
        ],
    );
    Response {
        status,
        reason: message.into(),
        headers,
        body,
    }
}
