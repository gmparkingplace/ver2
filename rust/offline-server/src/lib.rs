//! 오프라인 JSON 경로·탭 제어 메일함과 명시적으로 선택한 정적 파일 제공 단위다.
//! 외부 프로세스·개인 설정·공급처를 호출하지 않는다.
#![forbid(unsafe_code)]

mod control;
mod routes;
mod static_files;
mod transport;

pub use routes::{ServiceReply, ServiceRoutes, StreamReply, StreamWriter};

pub use control::{ControlError, ControlStore};
use serde_json::{Value, json};
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
pub use transport::{serve, serve_connection};

pub const MAX_COMMAND_BYTES: usize = 65_536;
pub const MAX_SNAPSHOT_BYTES: usize = 2 * 1024 * 1024;
pub const INVALID_COMMAND: &str =
    "Invalid command, unavailable/busy tab or ambiguous tab. Check tabs and arguments.";

/// 시계·식별자 주입은 개인정보 없는 결정적 대조를 위한 경계다.
pub trait Runtime: Send + Sync {
    fn now(&self) -> f64;
    fn command_id(&self) -> io::Result<String>;
}
pub struct SystemRuntime;
impl Runtime for SystemRuntime {
    fn now(&self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
    fn command_id(&self) -> io::Result<String> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub target: String,
    /// 중복 Host 검사를 위해 순서와 중복을 보존한다.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub peer_ip: IpAddr,
}
impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    /// 0은 원본의 예외 종료와 같은 무응답 연결 종료이며 HTTP 상태 코드는 아니다.
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        if self.status == 0 {
            return vec![];
        }
        let mut out = format!("HTTP/1.0 {} {}\r\n", self.status, self.reason).into_bytes();
        for (key, value) in &self.headers {
            out.extend_from_slice(format!("{key}: {value}\r\n").as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}

pub struct OfflineServer {
    version: String,
    runtime: Arc<dyn Runtime>,
    store: Mutex<ControlStore>,
    server_header: String,
    service: Option<Arc<dyn ServiceRoutes>>,
    static_root: Option<std::path::PathBuf>,
}
impl OfflineServer {
    pub fn new(version: impl Into<String>) -> Self {
        Self::with_runtime(version, Arc::new(SystemRuntime))
    }
    pub fn with_runtime(version: impl Into<String>, runtime: Arc<dyn Runtime>) -> Self {
        Self {
            version: version.into(),
            runtime,
            store: Mutex::new(ControlStore::default()),
            server_header: "SimpleHTTP/0.6 Python/3.14.0".into(),
            service: None,
            static_root: None,
        }
    }
    /// 원본 기록 환경의 버전 문자열을 명시할 수 있다. 제품은 Python을 실행하지 않는다.
    pub fn with_server_header(mut self, header: impl Into<String>) -> Self {
        self.server_header = header.into().replace(['\r', '\n'], "");
        self
    }
    /// 앱이 별도 DB와 명시 동의를 전달한 경우에만 저장 API를 연결한다.
    pub fn with_service(mut self, service: Arc<dyn ServiceRoutes>) -> Self {
        self.service = Some(service);
        self
    }
    pub fn handle(&self, request: Request, port: u16) -> Response {
        let response = self.handle_inner(&request, port);
        self.finish_static(&request, response)
    }
    fn handle_inner(&self, request: &Request, port: u16) -> Response {
        if let Some(response) = self.check_request(request, port) {
            return response;
        }
        let target = normalize_target(&request.target);
        let endpoint = target.split('?').next().unwrap_or("");
        if matches!(request.method.as_str(), "GET" | "POST")
            && control_path(endpoint).starts_with("/api/control/")
        {
            return self.handle_control(request, control_path(endpoint), &target, port);
        }
        if let Some(service) = &self.service {
            let (path, query) = service_target(&target);
            if matches!(request.method.as_str(), "GET" | "POST" | "PUT")
                && let Some(reply) = service.response(request, path, query, port)
            {
                return self.service_json(reply);
            }
            // 실시간판에서 분리한 저장 API 전용 실행이다. 시세를 제공하는 것처럼 표시하지 않는다.
            if endpoint == "/api/package" && request.method == "GET" {
                return self.json(
                    200,
                    json!({"app":"chart-assistant","version":self.version,"mode":service.mode()}),
                    false,
                );
            }
            if matches!(request.method.as_str(), "GET" | "POST" | "PUT")
                && !(request.method == "GET"
                    && self.static_root.is_some()
                    && !endpoint.starts_with("/api/"))
            {
                return self.error(
                    404,
                    if request.method == "GET" {
                        "File not found"
                    } else {
                        "Not Found"
                    },
                    false,
                );
            }
        }
        match request.method.as_str() {
            "GET" if endpoint == "/api/package" => self.json(
                200,
                json!({"app":"chart-assistant","version":self.version,"mode":"offline"}),
                false,
            ),
            "GET" if endpoint.starts_with("/api/") => self.reply(
                503,
                "Service Unavailable",
                "application/json",
                b"{\"error\":\"offline mode\",\"kind\":\"offline\"}".to_vec(),
                false,
            ),
            "GET" | "HEAD" if self.static_root.is_some() => self.static_response(request, &target),
            "PUT" if self.static_root.is_some() => self.error(404, "Not Found", false),
            "POST" => self.error(404, "Not Found", request.method == "HEAD"),
            "GET" | "HEAD" => self.error(404, "File not found", request.method == "HEAD"),
            method => self.error(501, &format!("Unsupported method ('{method}')"), false),
        }
    }
    /// 서비스가 완성한 원문 응답 바이트를 내려는 요청인지 확인한다. 검사는 이미 끝난 뒤다.
    pub fn wire_reply(&self, request: &Request, port: u16) -> Option<Vec<u8>> {
        let target = normalize_target(&request.target);
        let (path, query) = service_target(&target);
        self.service.as_ref()?.wire(request, path, query, port)
    }
    /// 서비스가 스트림 응답을 내려는 요청인지 확인한다. 본문 검사·권한 검사는 이미 끝난 뒤다.
    pub fn stream_reply(&self, request: &Request, port: u16) -> Option<crate::routes::StreamReply> {
        let target = normalize_target(&request.target);
        let (path, query) = service_target(&target);
        self.service.as_ref()?.stream(request, path, query, port)
    }
    /// 스트림 응답의 공통 헤더(`Server`, `Date`)를 만든다. 나머지 헤더는 호출자가 준다.
    pub fn stream_headers(&self) -> Vec<(String, String)> {
        self.standard_headers()
    }
    pub(crate) fn check_request(&self, request: &Request, port: u16) -> Option<Response> {
        let host = request.header("Host");
        let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        let local_host = host.is_some_and(|v| hosts.iter().any(|h| h == v));
        let origins = hosts.map(|h| format!("http://{h}"));
        let origin_ok = |value: &str| origins.iter().any(|v| v == value);
        let referer = request.header("Referer").filter(|s| !s.is_empty());
        if referer.is_some_and(invalid_url) {
            return Some(self.error(403, "Invalid request origin", request.method == "HEAD"));
        }
        let allowed = request.peer_ip.is_loopback()
            && request
                .headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("Host"))
                .count()
                == 1
            && local_host
            && request.header("Origin").is_none_or(origin_ok)
            && request.header("Sec-Fetch-Site") != Some("cross-site")
            && referer.is_none_or(|r| url_origin(r).is_some_and(|origin| origin_ok(&origin)));
        if !allowed {
            return Some(self.error(
                403,
                "Local same-origin request required",
                request.method == "HEAD",
            ));
        }
        if invalid_url(&request.target) {
            return Some(self.error(400, "Invalid request target", request.method == "HEAD"));
        }
        let target = normalize_target(&request.target);
        if has_scheme(&target) || target.starts_with("//") {
            return Some(self.error(
                400,
                "Relative request target required",
                request.method == "HEAD",
            ));
        }
        None
    }
    fn handle_control(&self, request: &Request, path: &str, target: &str, port: u16) -> Response {
        let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        if !request
            .header("Host")
            .is_some_and(|h| hosts.iter().any(|v| v == h))
            || request.header("X-Chart-Control") != Some("1")
            || request
                .header("Origin")
                .filter(|s| !s.is_empty())
                .is_some_and(|o| !hosts.iter().any(|h| format!("http://{h}") == o))
        {
            return self.json(
                403,
                json!({"error":"local control header and same origin required"}),
                true,
            );
        }
        let mut store = match self.store.lock() {
            Ok(store) => store,
            Err(_) => return self.json(500, json!({"error":"control store unavailable"}), true),
        };
        if request.method == "GET" {
            store.prune(self.runtime.now());
            return match path {
                "/api/control/tabs" => self.json(200, json!({"tabs":store.tabs()}), true),
                "/api/control/result" => match store.command(&query_id(target)) {
                    Some(c) => self.json(200, c.clone(), true),
                    None => self.json(404, json!({"error":"unknown command"}), true),
                },
                _ => self.json(404, json!({"error":"unknown endpoint"}), true),
            };
        }
        let limit = if matches!(path, "/api/control/poll" | "/api/control/result") {
            MAX_SNAPSHOT_BYTES
        } else {
            MAX_COMMAND_BYTES
        };
        let Some(length) = request
            .header("Content-Length")
            .and_then(parse_length)
            .filter(|&n| n > 0 && n <= limit)
        else {
            return self.invalid_command();
        };
        let content_type = request
            .header("Content-Type")
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        if !content_type.eq_ignore_ascii_case("application/json") {
            return self.invalid_command();
        }
        let body = match parse_json(&request.body[..length.min(request.body.len())]) {
            Some(Value::Object(body)) => Value::Object(body),
            _ => return self.invalid_command(),
        };
        let result = match path {
            "/api/control/poll" => store.register(&body, self.runtime.as_ref()),
            "/api/control/command" => store.submit(&body, self.runtime.as_ref()),
            "/api/control/result" => store.result(&body, self.runtime.as_ref()),
            _ => return self.json(404, json!({"error":"unknown endpoint"}), true),
        };
        match result {
            Ok(value) => self.json(200, value, true),
            Err(_) => self.invalid_command(),
        }
    }
    fn invalid_command(&self) -> Response {
        self.json(400, json!({"error":INVALID_COMMAND}), true)
    }
    fn service_json(&self, reply: ServiceReply) -> Response {
        // 호출자가 상태선·헤더 순서까지 완성한 응답은 재구성하지 않는다.
        let reply = match reply {
            ServiceReply::Raw(response) => return response,
            other => other,
        };
        if matches!(reply, ServiceReply::Abort) {
            // 원본은 이 경우 상태 줄·헤더·본문을 보내지 않고 연결만 닫는다.
            return Response {
                status: 0,
                reason: String::new(),
                headers: Vec::new(),
                body: Vec::new(),
            };
        }
        let dashboard = matches!(
            &reply,
            ServiceReply::Dashboard(..) | ServiceReply::DashboardBytes(..)
        );
        let analysis = matches!(&reply, ServiceReply::Analysis(..));
        let (status, body) = match reply {
            ServiceReply::DashboardBytes(status, body) => (status, body),
            ServiceReply::Api(status, value) => {
                // 원본 `Handler.api`는 `json.dumps(..., ensure_ascii=False)` 바이트를 보낸다.
                match chart_json_compat::dumps(&value, chart_json_compat::Layout::Body) {
                    Ok(text) => (status, text.into_bytes()),
                    Err(_) => return self.error(500, "Internal Server Error", false),
                }
            }
            // 호출자가 만든 본문을 그대로 보낸다. 재직렬화하면 원본과 달라질 수 있다.
            ServiceReply::ApiBytes(status, body) => (status, body),
            ServiceReply::Analysis(status, value) | ServiceReply::Dashboard(status, value) => {
                match json_bytes(&value) {
                    Ok(body) => (status, body),
                    Err(_) => return self.error(500, "Internal Server Error", false),
                }
            }
            ServiceReply::Abort | ServiceReply::Raw(_) => unreachable!(),
        };
        let mut headers = self.standard_headers();
        if dashboard {
            headers.push(("Cache-Control".into(), "no-store".into()));
            if status == 429 {
                headers.push(("Retry-After".into(), "3".into()));
            }
        }
        headers.push((
            "Content-Type".into(),
            "application/json; charset=utf-8".into(),
        ));
        headers.push(("Content-Length".into(), body.len().to_string()));
        // `Handler.api` 계열(`Api`)은 원본처럼 Cache-Control을 붙이지 않는다.
        if analysis {
            headers.push(("Cache-Control".into(), "no-store".into()));
        }
        security_headers(&mut headers);
        Response {
            status,
            reason: reason(status).into(),
            headers,
            body,
        }
    }
    fn json(&self, status: u16, payload: Value, control: bool) -> Response {
        match json_bytes(&payload) {
            Ok(body) => self.reply(status, reason(status), "application/json; charset=utf-8", body, control),
            Err(_) => self.reply(400, "Bad Request", "application/json; charset=utf-8", br#"{"error": "Invalid command, unavailable/busy tab or ambiguous tab. Check tabs and arguments."}"#.to_vec(), true),
        }
    }
    fn reply(
        &self,
        status: u16,
        reason: &str,
        content_type: &str,
        body: Vec<u8>,
        control: bool,
    ) -> Response {
        let mut headers = self.standard_headers();
        headers.push(("Content-Type".into(), content_type.into()));
        if control {
            headers.push(("Cache-Control".into(), "no-store".into()));
        }
        headers.push(("Content-Length".into(), body.len().to_string()));
        security_headers(&mut headers);
        Response {
            status,
            reason: reason.into(),
            headers,
            body,
        }
    }
    fn standard_headers(&self) -> Vec<(String, String)> {
        let time = self.runtime.now().max(0.0);
        let seconds = std::time::Duration::try_from_secs_f64(time).unwrap_or_default();
        let date = UNIX_EPOCH.checked_add(seconds).unwrap_or(UNIX_EPOCH);
        vec![
            ("Server".into(), self.server_header.clone()),
            ("Date".into(), httpdate::fmt_http_date(date)),
        ]
    }
    pub(crate) fn error(&self, status: u16, message: &str, head: bool) -> Response {
        let explanation = match status {
            400 => "Bad request syntax or unsupported method",
            403 => "Request forbidden -- authorization will not help",
            404 => "Nothing matches the given URI",
            431 => "got more than 100 headers",
            501 => "Server does not support this operation",
            _ => "???",
        };
        let body = format!("<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n        <style type=\"text/css\">\n            :root {{\n                color-scheme: light dark;\n            }}\n        </style>\n        <title>Error response</title>\n    </head>\n    <body>\n        <h1>Error response</h1>\n        <p>Error code: {status}</p>\n        <p>Message: {}.</p>\n        <p>Error code explanation: {status} - {explanation}.</p>\n    </body>\n</html>\n", html_escape(message)).into_bytes();
        let mut headers = self.standard_headers();
        headers.push(("Connection".into(), "close".into()));
        headers.push(("Content-Type".into(), "text/html;charset=utf-8".into()));
        headers.push(("Content-Length".into(), body.len().to_string()));
        security_headers(&mut headers);
        Response {
            status,
            reason: message.into(),
            headers,
            body: if head { vec![] } else { body },
        }
    }
}
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "???",
    }
}
fn security_headers(headers: &mut Vec<(String, String)>) {
    for (k, v) in [
        ("X-Content-Type-Options", "nosniff"),
        ("X-Frame-Options", "DENY"),
        ("Referrer-Policy", "no-referrer"),
    ] {
        headers.push((k.into(), v.into()));
    }
}
fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn normalize_target(target: &str) -> String {
    if target.starts_with("//") {
        format!("/{}", target.trim_start_matches('/'))
    } else {
        target.into()
    }
}
/// 서비스별 `urlsplit` 규약: 세미콜론을 보존하고 쿼리 앞 뒤의 조각 식별자를 제외한다.
pub fn service_target(target: &str) -> (&str, &str) {
    let raw = target.split('#').next().unwrap_or("");
    raw.split_once('?').unwrap_or((raw, ""))
}
/// 원본이 `urlparse`를 쓰는 경로에서만 마지막 경로 요소의 매개변수를 제외한다.
pub fn parsed_path(endpoint: &str) -> &str {
    control_path(endpoint)
}
fn control_path(endpoint: &str) -> &str {
    let endpoint = endpoint.split('#').next().unwrap_or("");
    // urlparse는 마지막 경로 요소의 세미콜론 매개변수를 분리한다.
    let last_slash = endpoint.rfind('/').unwrap_or(0);
    endpoint[last_slash..]
        .find(';')
        .map_or(endpoint, |i| &endpoint[..last_slash + i])
}
fn has_scheme(target: &str) -> bool {
    target.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty()
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    })
}
fn invalid_url(value: &str) -> bool {
    let authority = value
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""));
    authority.is_some_and(|a| {
        a.contains('[') != a.contains(']') || (a.contains('[') && !a.contains(':'))
    })
}
fn url_origin(value: &str) -> Option<String> {
    let (scheme, rest) = value.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    Some(format!("{}://{authority}", scheme.to_ascii_lowercase()))
}
pub fn parse_length(value: &str) -> Option<usize> {
    let value = value.trim().strip_prefix('+').unwrap_or(value.trim());
    // Python int는 숫자 사이 밑줄을 허용한다.
    if value.is_empty() || value.starts_with('_') || value.ends_with('_') || value.contains("__") {
        return None;
    }
    value.replace('_', "").parse().ok()
}
fn query_id(target: &str) -> String {
    let query = target
        .split_once('?')
        .map_or("", |(_, q)| q.split('#').next().unwrap_or(""));
    query_fields(query)
        .into_iter()
        .find_map(|(k, v)| (k == "id").then_some(v))
        .unwrap_or_default()
}
/// parse_qs와 같이 빈 값은 버리고 같은 이름의 입력 순서는 유지한다.
pub fn query_fields(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            (!v.is_empty()).then(|| (url_decode(k), url_decode(v)))
        })
        .collect()
}
fn url_decode(value: &str) -> String {
    let input = value.as_bytes();
    let mut bytes = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        match input[i] {
            b'%' if input
                .get(i + 1..i + 3)
                .is_some_and(|p| p.iter().all(u8::is_ascii_hexdigit)) =>
            {
                let hi = (input[i + 1] as char).to_digit(16).unwrap();
                let lo = (input[i + 2] as char).to_digit(16).unwrap();
                bytes.push((hi * 16 + lo) as u8);
                i += 2;
            }
            b'+' => bytes.push(b' '),
            b => bytes.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
/// `json.loads(bytes)`의 BOM 및 첫 널 바이트에 따른 선택. 일반 UTF-8은 복사하지 않는다.
pub fn json_text(raw: &[u8]) -> Option<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    let (width, little, start) = match raw {
        [0xff, 0xfe, 0, 0, ..] => (4, true, 4),
        [0, 0, 0xfe, 0xff, ..] => (4, false, 4),
        [0xff, 0xfe, ..] => (2, true, 2),
        [0xfe, 0xff, ..] => (2, false, 2),
        [0xef, 0xbb, 0xbf, ..] => (1, false, 3),
        [0, 0, _, _, ..] => (4, false, 0),
        [0, _, _, _, ..] => (2, false, 0),
        [_, 0, 0, 0, ..] => (4, true, 0),
        [_, 0, _, _, ..] => (2, true, 0),
        [0, _] => (2, false, 0),
        [_, 0] => (2, true, 0),
        _ => (1, false, 0),
    };
    let bytes = &raw[start..];
    if !bytes.len().is_multiple_of(width) {
        return None;
    }
    match width {
        4 => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|a| {
                char::from_u32(if little {
                    u32::from_le_bytes(*a)
                } else {
                    u32::from_be_bytes(*a)
                })
            })
            .collect::<Option<String>>()
            .map(Cow::Owned),
        2 => char::decode_utf16(bytes.as_chunks::<2>().0.iter().map(|a| {
            if little {
                u16::from_le_bytes(*a)
            } else {
                u16::from_be_bytes(*a)
            }
        }))
        .collect::<Result<String, _>>()
        .ok()
        .map(Cow::Owned),
        _ => std::str::from_utf8(bytes).ok().map(Cow::Borrowed),
    }
}
pub fn parse_json(raw: &[u8]) -> Option<Value> {
    serde_json::from_str(&json_text(raw)?).ok()
}

/// Python json.dumps의 기본 구분자와 비ASCII 보존을 사용한다.
pub fn json_bytes(value: &Value) -> serde_json::Result<Vec<u8>> {
    chart_json_compat::dumps(value, chart_json_compat::Layout::Body).map(String::into_bytes)
}

#[cfg(test)]
mod static_tests;
#[cfg(test)]
mod tests;
