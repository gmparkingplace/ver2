use chart_analysis_jobs::{
    local, session_matches, AnalysisApi, AnalysisJobs, AnalysisReply, Lookup, QueueBusy, Runtime,
    MAX_ACTIVE, MAX_BODY_BYTES, MAX_JOBS,
};
use chart_offline_server::{OfflineServer, Request, ServiceRoutes};
use serde_json::{json, Value};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

fn fixed_busy() -> QueueBusy {
    QueueBusy::at(1_796_337_120.0, 2, "busy")
}

fn jobs(now: f64) -> Arc<AnalysisJobs> {
    let ids = Arc::new(AtomicUsize::new(1));
    let clock = Arc::new(now);
    let runtime = Runtime {
        clock: Arc::new(move || *clock),
        ids: Arc::new(move || {
            let value = ids.fetch_add(1, Ordering::SeqCst);
            format!("JOB{value:021}")
        }),
        busy: Arc::new(fixed_busy),
    };
    Arc::new(AnalysisJobs::with_runtime(runtime))
}

fn request(method: &str, path: &str) -> Request {
    Request {
        method: method.to_string(),
        target: path.to_string(),
        headers: vec![("Host".to_string(), "127.0.0.1:9444".to_string())],
        body: Vec::new(),
        peer_ip: Ipv4Addr::LOCALHOST.into(),
    }
}

fn with(mut request: Request, name: &str, value: &str) -> Request {
    request
        .headers
        .retain(|(key, _)| !key.eq_ignore_ascii_case(name));
    request.headers.push((name.to_string(), value.to_string()));
    request
}

fn post(path: &str, token: Option<&str>, body: &[u8]) -> Request {
    let mut request = request("POST", path);
    request
        .headers
        .push(("Content-Type".to_string(), "application/json".to_string()));
    request
        .headers
        .push(("Content-Length".to_string(), body.len().to_string()));
    request.body = body.to_vec();
    if let Some(token) = token {
        request
            .headers
            .push(("X-Chart-Session".to_string(), token.to_string()));
    }
    request
}

struct Calls(Mutex<Vec<(String, String, bool, bool)>>);
impl Calls {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Vec::new())))
    }
    fn values(&self) -> Vec<(String, String, bool, bool)> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

fn api(
    jobs: Arc<AnalysisJobs>,
    token: &str,
    consent: Arc<AtomicBool>,
    calls: Arc<Calls>,
) -> AnalysisApi {
    let lookup: Arc<dyn Lookup> = Arc::new(
        move |symbol: &str, timeframe: &str, force: bool, background: bool| {
            calls
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((symbol.to_string(), timeframe.to_string(), force, background));
            Ok(json!({"symbol": symbol, "timeframe": timeframe}))
        },
    );
    api_with_lookup(jobs, token, consent, lookup)
}

fn api_with_lookup(
    jobs: Arc<AnalysisJobs>,
    token: &str,
    consent: Arc<AtomicBool>,
    lookup: Arc<dyn Lookup>,
) -> AnalysisApi {
    AnalysisApi::new(jobs, token, move || consent.load(Ordering::SeqCst), lookup)
}

#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}
impl Gate {
    fn enter(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = true;
        self.changed.notify_all();
        while !state.1 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }
    fn wait_entered(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while !state.0 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }
    fn release(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.1 = true;
        self.changed.notify_all();
    }
}

fn call(api: &AnalysisApi, request: Request) -> (u16, Value) {
    let path = request.target.split('?').next().unwrap_or("").to_string();
    api.route(&request, &path, "", 9444)
        .map(|reply| (reply.status, reply.payload))
        .unwrap_or((0, Value::Null))
}

#[test]
fn same_origin_gate_matches_original_cases() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(jobs, "S", Arc::clone(&consent), Arc::clone(&calls));

    for request in [
        with(
            request("GET", "/api/analysis-session"),
            "Host",
            "attacker.example:9444",
        ),
        with(
            request("GET", "/api/analysis-session"),
            "Origin",
            "https://attacker.example",
        ),
        with(
            request("GET", "/api/analysis-session"),
            "Sec-Fetch-Site",
            "cross-site",
        ),
        with(
            request("GET", "/api/analysis-session"),
            "Origin",
            "http://localhost:9444",
        ),
    ] {
        let (status, payload) = call(&api, request);
        assert_eq!(status, 403);
        assert_eq!(payload, json!({"kind": "same-origin-required"}));
    }
    assert_eq!(calls.values(), Vec::new());

    let allowed = with(
        with(
            request("GET", "/api/analysis-session"),
            "Origin",
            "http://127.0.0.1:9444",
        ),
        "Sec-Fetch-Site",
        "same-origin",
    );
    let (status, payload) = call(&api, allowed);
    assert_eq!(status, 200);
    assert_eq!(payload, json!({"sessionToken": "S"}));

    let empty_origin = with(request("GET", "/api/analysis-session"), "Origin", "");
    assert_eq!(call(&api, empty_origin).0, 200);

    let localhost = with(
        request("GET", "/api/analysis-session"),
        "Host",
        "localhost:9444",
    );
    assert_eq!(call(&api, localhost).0, 200);
    assert!(local(&request("GET", "/x"), 9444));
    assert!(!local(
        &with(request("GET", "/x"), "Host", "localhost:9445"),
        9444
    ));
    assert!(session_matches("S", Some("S")));
    assert!(!session_matches("S", Some("s")));
    assert!(!session_matches("S", None));
    assert!(!session_matches("S", Some("한글")));
    assert!(!session_matches("S", Some(&"a".repeat(129))));
}

#[test]
fn consent_and_session_precede_lookup_and_never_add_cors() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(false));
    let api = api(jobs, "S", Arc::clone(&consent), Arc::clone(&calls));

    let (status, payload) = call(&api, request("GET", "/api/analysis-session"));
    assert_eq!(status, 503);
    assert_eq!(payload, json!({"kind": "shared-cache-disabled"}));

    consent.store(true, Ordering::SeqCst);
    for token in [None, Some(""), Some("wrong"), Some("한글")] {
        let (status, payload) = call(
            &api,
            post("/api/analysis-jobs", token, br#"{"symbol":"AAPL"}"#),
        );
        assert_eq!(status, 403);
        assert_eq!(payload, json!({"kind": "session-required"}));
    }
    assert_eq!(calls.values(), Vec::new());

    let session = api
        .route(
            &request("GET", "/api/analysis-session"),
            "/api/analysis-session",
            "",
            9444,
        )
        .unwrap_or(AnalysisReply {
            status: 0,
            payload: Value::Null,
        });
    let body = session.body().unwrap_or_default();
    let headers = session.headers(body.len());
    assert_eq!(headers[0].0, "Content-Type");
    assert_eq!(headers[1].0, "Content-Length");
    assert_eq!(headers[2].1, "no-store");
    assert!(!headers
        .iter()
        .any(|(name, _)| name == "Access-Control-Allow-Origin"));
    assert_eq!(String::from_utf8_lossy(&body), r#"{"sessionToken": "S"}"#);
    assert_eq!(
        call(&api, post("/api/analysis-session", Some("S"), br#"{}"#)).0,
        405
    );
}

#[test]
fn invalid_post_bodies_and_lengths_are_400_without_lookup() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(jobs, "S", Arc::clone(&consent), Arc::clone(&calls));

    let mut missing_length = post("/api/analysis-jobs", Some("S"), br#"{"symbol":"AAPL"}"#);
    missing_length
        .headers
        .retain(|(name, _)| name != "Content-Length");
    let mut zero_length = post("/api/analysis-jobs", Some("S"), b"");
    zero_length
        .headers
        .retain(|(name, _)| name != "Content-Length");
    zero_length
        .headers
        .push(("Content-Length".into(), "0".into()));
    let mut too_long = post("/api/analysis-jobs", Some("S"), &vec![b' '; 1025]);
    too_long
        .headers
        .retain(|(name, _)| name != "Content-Length");
    too_long
        .headers
        .push(("Content-Length".into(), "1025".into()));
    let mut text = post("/api/analysis-jobs", Some("S"), br#"{"symbol":"AAPL"}"#);
    text.headers.retain(|(name, _)| name != "Content-Type");
    text.headers
        .push(("Content-Type".into(), "text/plain".into()));

    let cases = vec![
        missing_length,
        zero_length,
        too_long,
        text,
        post("/api/analysis-jobs", Some("S"), b"{"),
        post("/api/analysis-jobs", Some("S"), br#"["AAPL"]"#),
        post("/api/analysis-jobs", Some("S"), br#"{"symbol":""}"#),
        post("/api/analysis-jobs", Some("S"), br#"{"symbol":"   "}"#),
        post(
            "/api/analysis-jobs",
            Some("S"),
            format!(r#"{{"symbol":"{}"}}"#, "A".repeat(81)).as_bytes(),
        ),
        post(
            "/api/analysis-jobs",
            Some("S"),
            br#"{"symbol":"AAPL","timeframe":"X"}"#,
        ),
        post(
            "/api/analysis-jobs",
            Some("S"),
            br#"{"symbol":"AAPL","force":1}"#,
        ),
        post(
            "/api/analysis-jobs",
            Some("S"),
            br#"{"symbol":"AAPL","force":null}"#,
        ),
        post("/api/analysis-jobs", Some("S"), br#"{"symbol":42}"#),
    ];
    for request in cases {
        let (status, payload) = call(&api, request);
        assert_eq!(status, 400, "{payload}");
        assert_eq!(payload, json!({"kind": "invalid-request"}));
    }
    assert_eq!(calls.values(), Vec::new());

    let mut charset = post("/api/analysis-jobs", Some("S"), br#"{"symbol":"AAPL"}"#);
    charset.headers.retain(|(name, _)| name != "Content-Type");
    charset.headers.push((
        "Content-Type".into(),
        "application/json; charset=utf-8".into(),
    ));
    assert_eq!(call(&api, charset).0, 202);
}

#[test]
fn body_limit_is_inclusive_at_1024_bytes() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(jobs, "S", consent, calls);
    let mut body = br#"{"symbol":"AAPL"}"#.to_vec();
    body.resize(1024, b' ');
    let accepted = post("/api/analysis-jobs", Some("S"), &body);
    assert_eq!(call(&api, accepted).0, 202);
    body.push(b' ');
    let rejected = post("/api/analysis-jobs", Some("S"), &body);
    assert_eq!(call(&api, rejected).0, 400);
}

#[test]
fn short_body_than_declared_length_parses_available_bytes() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(jobs, "S", consent, calls);
    let mut request = post("/api/analysis-jobs", Some("S"), br#"{"symbol":"AAPL"}"#);
    request.headers.retain(|(name, _)| name != "Content-Length");
    request
        .headers
        .push(("Content-Length".into(), "999".into()));
    assert_eq!(call(&api, request).0, 202);
}

#[test]
fn valid_submission_returns_queued_and_reports_done() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(
        Arc::clone(&jobs),
        "S",
        Arc::clone(&consent),
        Arc::clone(&calls),
    );

    let (status, queued) = call(
        &api,
        post(
            "/api/analysis-jobs",
            Some("S"),
            br#"{"symbol":"aapl","timeframe":"H4","force":true}"#,
        ),
    );
    assert_eq!(status, 202);
    assert_eq!(queued["status"], "queued");
    assert_eq!(queued["symbol"], "AAPL");
    assert_eq!(queued["timeframe"], "H4");
    let id = queued["jobId"].as_str().unwrap_or("");
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        let mut poll = request("GET", &format!("/api/analysis-jobs/{id}"));
        poll.headers.push(("X-Chart-Session".into(), "S".into()));
        let (status, value) = call(&api, poll);
        if status == 200 && value["status"] == "done" {
            assert_eq!(value["result"]["symbol"], "AAPL");
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        calls.values(),
        vec![("AAPL".to_string(), "H4".to_string(), true, true)]
    );

    let mut token = request("GET", &format!("/api/analysis-jobs/{id}"));
    token.headers.push(("X-Chart-Session".into(), "S".into()));
    let (status, value) = call(&api, token);
    assert_eq!(status, 200);
    assert_eq!(value["status"], "done");
    assert_eq!(value["result"]["symbol"], "AAPL");
    assert_eq!(jobs.active_count(), 0);
}

#[test]
fn job_lookup_and_method_errors_follow_original_order() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(jobs, "S", Arc::clone(&consent), Arc::clone(&calls));

    let mut missing = request("GET", "/api/analysis-jobs/missing");
    missing.headers.push(("X-Chart-Session".into(), "S".into()));
    let (status, payload) = call(&api, missing);
    assert_eq!(status, 404);
    assert_eq!(payload, json!({"kind": "job-not-found"}));

    let mut empty_id = request("GET", "/api/analysis-jobs/");
    empty_id
        .headers
        .push(("X-Chart-Session".into(), "S".into()));
    assert_eq!(call(&api, empty_id).0, 404);

    let mut get_jobs = request("GET", "/api/analysis-jobs");
    get_jobs
        .headers
        .push(("X-Chart-Session".into(), "S".into()));
    assert_eq!(call(&api, get_jobs).0, 405);

    let mut put_jobs = request("PUT", "/api/analysis-jobs");
    put_jobs
        .headers
        .push(("X-Chart-Session".into(), "S".into()));
    assert_eq!(call(&api, put_jobs).0, 405);

    let mut delete = request("DELETE", "/api/analysis-jobs/abc");
    delete.headers.push(("X-Chart-Session".into(), "S".into()));
    let (status, payload) = call(&api, delete);
    assert_eq!(status, 405);
    assert_eq!(payload, json!({"kind": "method-not-allowed"}));

    assert_eq!(
        api.route(&request("GET", "/api/patterns"), "/api/patterns", "", 9444),
        None
    );
}

#[test]
fn duplicate_http_submission_reuses_running_job_and_ignores_new_force() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let gate = Arc::new(Gate::default());
    let running = Arc::clone(&gate);
    let recorded = Arc::clone(&calls);
    let lookup: Arc<dyn Lookup> = Arc::new(
        move |symbol: &str, _timeframe: &str, force: bool, _background: bool| {
            recorded
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((symbol.to_string(), String::new(), force, true));
            running.enter();
            Ok(json!({"symbol": symbol}))
        },
    );
    let api = api_with_lookup(Arc::clone(&jobs), "S", consent, lookup);
    let (_, first) = call(
        &api,
        post(
            "/api/analysis-jobs",
            Some("S"),
            br#"{"symbol":"AAPL","force":false}"#,
        ),
    );
    gate.wait_entered();
    let (_, second) = call(
        &api,
        post(
            "/api/analysis-jobs",
            Some("S"),
            br#"{"symbol":"aapl","force":true}"#,
        ),
    );
    assert_eq!(first["jobId"], second["jobId"]);
    assert_eq!(calls.values().len(), 1);
    assert!(!calls.values()[0].2);
    gate.release();
    let id = first["jobId"].as_str().unwrap_or("");
    let until = Instant::now() + Duration::from_secs(2);
    while jobs.get(id).map(|value| value["status"] == "done") != Some(true) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn body_limit_reads_only_for_authenticated_local_consented_submission() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(jobs, "S", Arc::clone(&consent), Arc::clone(&calls));
    let valid = post("/api/analysis-jobs", Some("S"), b"{}");
    assert_eq!(api.body_limit(&valid, "/api/analysis-jobs", 9444), 1024);

    let mut no_token = valid.clone();
    no_token
        .headers
        .retain(|(name, _)| name != "X-Chart-Session");
    assert_eq!(api.body_limit(&no_token, "/api/analysis-jobs", 9444), 0);

    let mut other_path = valid.clone();
    other_path.target = "/api/analysis-session".into();
    assert_eq!(
        api.body_limit(&other_path, "/api/analysis-session", 9444),
        0
    );

    let mut foreign = valid.clone();
    foreign.headers.retain(|(name, _)| name != "Host");
    foreign
        .headers
        .push(("Host".into(), "attacker:9444".into()));
    assert_eq!(api.body_limit(&foreign, "/api/analysis-jobs", 9444), 0);

    consent.store(false, Ordering::SeqCst);
    assert_eq!(api.body_limit(&valid, "/api/analysis-jobs", 9444), 0);
}

#[test]
fn offline_server_mounts_service_and_keeps_header_order_and_no_cors() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = Arc::new(api(jobs, "S", consent, calls));
    let service: Arc<dyn ServiceRoutes> = api;
    let server = OfflineServer::new("test").with_service(service);
    let body = br#"{"symbol":"AAPL"}"#;
    let mut request = request("POST", "/api/analysis-jobs");
    request
        .headers
        .push(("Content-Type".into(), "application/json".into()));
    request
        .headers
        .push(("Content-Length".into(), body.len().to_string()));
    request.headers.push(("X-Chart-Session".into(), "S".into()));
    request.body = body.to_vec();
    let response = server.handle(request, 9444);
    assert_eq!(response.status, 202);
    assert_eq!(
        response.header("Content-Type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(response.header("Cache-Control"), Some("no-store"));
    assert_eq!(response.header("X-Frame-Options"), Some("DENY"));
    assert!(response.header("Access-Control-Allow-Origin").is_none());
    let names: Vec<&str> = response
        .headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Server",
            "Date",
            "Content-Type",
            "Content-Length",
            "Cache-Control",
            "X-Content-Type-Options",
            "X-Frame-Options",
            "Referrer-Policy",
        ]
    );
    let value: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    assert_eq!(value["status"], "queued");
}

#[test]
fn urlparse_style_last_segment_parameters_are_ignored() {
    let jobs = jobs(1000.0);
    let calls = Calls::new();
    let consent = Arc::new(AtomicBool::new(true));
    let api = api(jobs, "S", consent, calls);
    assert_eq!(call(&api, request("GET", "/api/analysis-session;x")).0, 200);
    let submit = post("/api/analysis-jobs;x", Some("S"), br#"{"symbol":"AAPL"}"#);
    assert_eq!(call(&api, submit).0, 202);
    let submit = post("/api/analysis-jobs;x", Some("S"), br#"{"symbol":"AAPL"}"#);
    assert_eq!(api.body_limit(&submit, "/api/analysis-jobs;x", 9444), 1024);
}

#[test]
fn public_constants_match_original_limits() {
    assert_eq!(MAX_JOBS, 64);
    assert_eq!(MAX_ACTIVE, 32);
    assert_eq!(MAX_BODY_BYTES, 1024);
}
