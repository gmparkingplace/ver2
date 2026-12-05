//! 원본 `handle`의 HTTP 경계. 라우트·같은 출처·동의·세션·본문을 순서대로 검사한다.

use crate::{AnalysisJobs, JobFn, Lookup, QueueBusy};
use chart_market_universe::norm_code;
use chart_offline_server::{
    json_bytes, parse_json, parse_length, parsed_path, Request, ServiceReply, ServiceRoutes,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use subtle::ConstantTimeEq;

/// 원본 `_reply`가 쓰는 JSON 본문 상한.
pub const MAX_BODY_BYTES: usize = 1024;

/// 원본 `_reply`의 상태·본문. 전송 헤더는 [`AnalysisReply::headers`]가 만든다.
#[derive(Clone, Debug, PartialEq)]
pub struct AnalysisReply {
    pub status: u16,
    pub payload: Value,
}

impl AnalysisReply {
    /// 원본 `_reply`와 같은 세 헤더를 같은 순서로 만든다.
    pub fn headers(&self, body_len: usize) -> Vec<(String, String)> {
        vec![
            (
                "Content-Type".to_string(),
                "application/json; charset=utf-8".to_string(),
            ),
            ("Content-Length".to_string(), body_len.to_string()),
            ("Cache-Control".to_string(), "no-store".to_string()),
        ]
    }

    /// 원본 `json.dumps(..., ensure_ascii=False, allow_nan=False)`에 해당하는 바이트.
    pub fn body(&self) -> serde_json::Result<Vec<u8>> {
        json_bytes(&self.payload)
    }
}

/// 원본 `_local`과 같은 Host·Origin·Sec-Fetch-Site 검사.
pub fn local(request: &Request, port: u16) -> bool {
    let loopback = format!("127.0.0.1:{port}");
    let named = format!("localhost:{port}");
    let Some(host) = request.header("Host") else {
        return false;
    };
    if host != loopback && host != named {
        return false;
    }
    if let Some(origin) = request.header("Origin").filter(|value| !value.is_empty()) {
        if origin != format!("http://{host}") {
            return false;
        }
    }
    matches!(
        request.header("Sec-Fetch-Site"),
        None | Some("none" | "same-origin")
    )
}

/// 원본 `compare_digest` 세션 검사(128자 이하 ASCII, 상수 시간 비교).
pub fn session_matches(expected: &str, supplied: Option<&str>) -> bool {
    // 원본은 헤더가 없으면 빈 문자열로 비교한다.
    let supplied = supplied.unwrap_or("");
    supplied.chars().count() <= 128
        && supplied.is_ascii()
        && bool::from(supplied.as_bytes().ct_eq(expected.as_bytes()))
}

/// 원본 `handle`의 라우팅·검사 순서. 작업 조회·제출은 주입된 콜백만 쓴다.
pub struct AnalysisApi {
    jobs: Arc<AnalysisJobs>,
    token: String,
    consent: Arc<dyn Fn() -> bool + Send + Sync>,
    lookup: Arc<dyn Lookup>,
}

impl AnalysisApi {
    /// 토큰·수집 동의·조회 콜백을 모두 호출자가 명시한다. 기본 실제 수집 경로는 없다.
    pub fn new<C>(
        jobs: Arc<AnalysisJobs>,
        token: impl Into<String>,
        consent: C,
        lookup: Arc<dyn Lookup>,
    ) -> Self
    where
        C: Fn() -> bool + Send + Sync + 'static,
    {
        Self {
            jobs,
            token: token.into(),
            consent: Arc::new(consent),
            lookup,
        }
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// 원본 `handle`에 해당한다. 경로가 이 API의 것이 아니면 `None`이다.
    pub fn route(
        &self,
        request: &Request,
        path: &str,
        _query: &str,
        port: u16,
    ) -> Option<AnalysisReply> {
        let path = parsed_path(path);
        let job_path = path == "/api/analysis-jobs" || path.starts_with("/api/analysis-jobs/");
        if path != "/api/analysis-session" && !job_path {
            return None;
        }
        if !local(request, port) {
            return Some(reply(403, json!({"kind": "same-origin-required"})));
        }
        if !(self.consent)() {
            return Some(reply(503, json!({"kind": "shared-cache-disabled"})));
        }
        if path == "/api/analysis-session" && request.method == "GET" {
            return Some(reply(200, json!({"sessionToken": self.token})));
        }
        if !self.authenticated(request) {
            return Some(reply(403, json!({"kind": "session-required"})));
        }
        if path.starts_with("/api/analysis-jobs/") && request.method == "GET" {
            let id = path.rsplit('/').next().unwrap_or("");
            return Some(match self.jobs.get(id) {
                Some(job) => reply(200, job),
                None => reply(404, json!({"kind": "job-not-found"})),
            });
        }
        if path != "/api/analysis-jobs" || request.method != "POST" {
            return Some(reply(405, json!({"kind": "method-not-allowed"})));
        }
        Some(self.post(request))
    }

    fn authenticated(&self, request: &Request) -> bool {
        session_matches(&self.token, request.header("X-Chart-Session"))
    }

    fn post(&self, request: &Request) -> AnalysisReply {
        let invalid = || reply(400, json!({"kind": "invalid-request"}));
        let Some(length) = request.header("Content-Length").and_then(parse_length) else {
            return invalid();
        };
        if length == 0 || length > MAX_BODY_BYTES {
            return invalid();
        }
        if request
            .header("Content-Type")
            .unwrap_or("")
            .split(';')
            .next()
            != Some("application/json")
        {
            return invalid();
        }
        // Python `rfile.read(length)`는 EOF에서 더 짧게 돌려줄 수 있다. 있는 바이트를 읽는다.
        let end = length.min(request.body.len());
        let Some(Value::Object(data)) = parse_json(&request.body[..end]) else {
            return invalid();
        };
        let Some(Value::String(raw)) = data.get("symbol") else {
            return invalid();
        };
        if raw.is_empty() || raw.chars().count() > 80 {
            return invalid();
        }
        let symbol = norm_code(raw);
        if symbol.is_empty() {
            return invalid();
        }
        let timeframe = match data.get("timeframe") {
            None => "D".to_string(),
            Some(Value::String(value)) if matches!(value.as_str(), "D" | "W" | "M" | "H4") => {
                value.clone()
            }
            _ => return invalid(),
        };
        let force = match data.get("force") {
            None => false,
            Some(Value::Bool(value)) => *value,
            _ => return invalid(),
        };

        let lookup = Arc::clone(&self.lookup);
        let job_symbol = symbol.clone();
        let job_timeframe = timeframe.clone();
        let job: JobFn =
            Arc::new(move |force| lookup.lookup(&job_symbol, &job_timeframe, force, true));
        match self.jobs.submit(&symbol, &timeframe, force, job) {
            Ok(payload) => reply(202, payload),
            Err(busy) => reply(503, busy_payload(&busy)),
        }
    }
}

impl ServiceRoutes for AnalysisApi {
    /// 인증된 작업 제출에서만 원본 1KiB 본문을 읽는다.
    fn body_limit(&self, request: &Request, path: &str, port: u16) -> usize {
        if request.method == "POST"
            && parsed_path(path) == "/api/analysis-jobs"
            && local(request, port)
            && (self.consent)()
            && self.authenticated(request)
        {
            MAX_BODY_BYTES
        } else {
            0
        }
    }

    fn handle(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<(u16, Value)> {
        self.route(request, path, query, port)
            .map(|reply| (reply.status, reply.payload))
    }

    /// 분석 작업 응답은 `analysis_jobs._reply`의 헤더 순서(`Analysis`)를 쓴다.
    fn response(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<ServiceReply> {
        self.route(request, path, query, port)
            .map(|reply| ServiceReply::Analysis(reply.status, reply.payload))
    }
}

fn reply(status: u16, payload: Value) -> AnalysisReply {
    AnalysisReply { status, payload }
}

fn busy_payload(busy: &QueueBusy) -> Value {
    let mut map = Map::new();
    map.insert("kind".to_string(), Value::String(busy.code.to_string()));
    map.insert("retryAt".to_string(), Value::String(busy.retry_at.clone()));
    Value::Object(map)
}
