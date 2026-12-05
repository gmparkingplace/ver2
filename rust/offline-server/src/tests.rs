use super::*;
#[path = "limits_tests.rs"]
mod limits_tests;
#[path = "reply_tests.rs"]
mod reply_tests;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

struct FakeRuntime {
    time: Mutex<f64>,
    next: AtomicU64,
}
impl FakeRuntime {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            time: Mutex::new(1_000.25),
            next: AtomicU64::new(1),
        })
    }
    fn set(&self, value: f64) {
        if let Ok(mut time) = self.time.lock() {
            *time = value;
        }
    }
}
impl Runtime for FakeRuntime {
    fn now(&self) -> f64 {
        self.time.lock().map_or(0.0, |t| *t)
    }
    fn command_id(&self) -> io::Result<String> {
        Ok(format!("{:032x}", self.next.fetch_add(1, Ordering::SeqCst)))
    }
}
fn fixture() -> (OfflineServer, Arc<FakeRuntime>) {
    let runtime = FakeRuntime::new();
    (
        OfflineServer::with_runtime("0.6.3", runtime.clone()),
        runtime,
    )
}
fn req(method: &str, target: &str, payload: Option<Value>) -> Request {
    let body = payload.map_or_else(Vec::new, |p| json_bytes(&p).unwrap_or_default());
    Request {
        method: method.into(),
        target: target.into(),
        headers: vec![
            ("Host".into(), "127.0.0.1:8734".into()),
            ("X-Chart-Control".into(), "1".into()),
            ("Content-Type".into(), "application/json".into()),
            ("Content-Length".into(), body.len().to_string()),
        ],
        body,
        peer_ip: Ipv4Addr::LOCALHOST.into(),
    }
}
fn post(server: &OfflineServer, path: &str, payload: Value) -> Value {
    let response = server.handle(req("POST", path, Some(payload)), 8734);
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    serde_json::from_slice(&response.body).unwrap_or(Value::Null)
}
#[test]
fn package_and_offline_are_exact_bytes() {
    let (server, _) = fixture();
    let response = server.handle(req("GET", "/api/package?x=1", None), 8734);
    assert_eq!(
        response.body,
        br#"{"app": "chart-assistant", "version": "0.6.3", "mode": "offline"}"#
    );
    assert_eq!(
        response.header("Content-Type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(response.header("Content-Length"), Some("65"));
    assert_eq!(response.header("Cache-Control"), None);
    for path in [
        "/api/package/",
        "/api/lookup",
        "/api/control",
        "/api/package#fragment",
    ] {
        let response = server.handle(req("GET", path, None), 8734);
        assert_eq!(response.status, 503);
        assert_eq!(
            response.body,
            br#"{"error":"offline mode","kind":"offline"}"#
        );
        assert_eq!(response.header("Content-Type"), Some("application/json"));
    }
}
#[test]
fn control_has_distinct_slashes_methods_and_header_errors() {
    let (server, _) = fixture();
    let response = server.handle(req("GET", "/api/control/", None), 8734);
    assert_eq!(response.status, 404);
    assert_eq!(response.body, br#"{"error": "unknown endpoint"}"#);
    let mut request = req("GET", "/api/control/tabs", None);
    request.headers.retain(|(k, _)| k != "X-Chart-Control");
    let response = server.handle(request, 8734);
    assert_eq!(response.status, 403);
    assert_eq!(
        response.body,
        br#"{"error": "local control header and same origin required"}"#
    );
    for method in ["PUT", "OPTIONS", "DELETE", "PATCH"] {
        let response = server.handle(req(method, "/api/control/tabs", None), 8734);
        assert_eq!(response.status, 501);
        assert_eq!(
            response.header("Content-Type"),
            Some("text/html;charset=utf-8")
        );
        assert!(
            String::from_utf8_lossy(&response.body)
                .contains("Server does not support this operation")
        );
    }
    let head = server.handle(req("HEAD", "/api/package", None), 8734);
    assert_eq!(head.status, 404);
    assert!(head.body.is_empty());
    assert_ne!(head.header("Content-Length"), Some("0"));
    let post = server.handle(req("POST", "/api/package", Some(json!({}))), 8734);
    assert_eq!(post.status, 404);
    assert_eq!(post.reason, "Not Found");
}
#[test]
fn local_boundary_precedes_route_dispatch() {
    let (server, _) = fixture();
    for (key, value) in [
        ("Host", "attacker.example"),
        ("Origin", "null"),
        ("Origin", "http://evil.invalid"),
        ("Referer", "http://evil.invalid/path"),
        ("Referer", "http://["),
        ("Sec-Fetch-Site", "cross-site"),
    ] {
        let mut request = req("GET", "/api/package", None);
        request.headers.retain(|(k, _)| k != key);
        request.headers.push((key.into(), value.into()));
        assert_eq!(server.handle(request, 8734).status, 403, "{key} {value}");
    }
    let mut request = req("GET", "/api/package", None);
    request
        .headers
        .push(("Host".into(), "127.0.0.1:8734".into()));
    assert_eq!(server.handle(request, 8734).status, 403);
    let mut request = req("GET", "/api/package", None);
    request.peer_ip = Ipv4Addr::new(192, 0, 2, 1).into();
    assert_eq!(server.handle(request, 8734).status, 403);
    assert_eq!(
        server
            .handle(req("GET", "http://evil.invalid/api/package", None), 8734)
            .status,
        400
    );
    assert_eq!(
        server
            .handle(req("GET", "//api/package", None), 8734)
            .status,
        200
    );
    let mut request = req("GET", "/api/package", None);
    request
        .headers
        .push(("Origin".into(), "http://localhost:8734".into()));
    request.headers.push((
        "Referer".into(),
        "http://localhost:8734/chart-first.html?q=1".into(),
    ));
    assert_eq!(server.handle(request, 8734).status, 200);
}
#[test]
fn mailbox_ack_is_actual_once_and_preserves_order() {
    let (server, _) = fixture();
    post(
        &server,
        "/api/control/poll",
        json!({"tab":"abcdefgh","snapshot":{"종목":"삼성전자"}}),
    );
    post(&server, "/api/control/poll", json!({"tab":"ijklmnop"}));
    post(&server, "/api/control/poll", json!({"tab":"abcdefgh"}));
    let tabs = server.handle(req("GET", "/api/control/tabs", None), 8734);
    assert_eq!(tabs.body, br#"{"tabs": [{"tab": "abcdefgh", "seenAt": 1000.25, "snapshot": null}, {"tab": "ijklmnop", "seenAt": 1000.25, "snapshot": null}]}"#);
    assert_eq!(
        server
            .handle(
                req(
                    "POST",
                    "/api/control/command",
                    Some(json!({"action":"inspect"}))
                ),
                8734
            )
            .status,
        400
    );
    let command = post(
        &server,
        "/api/control/command",
        json!({"action":"inspect","tab":"abcdefgh"}),
    );
    assert_eq!(command["status"], "queued");
    let premature = post(
        &server,
        "/api/control/result",
        json!({"id":command["id"],"tab":"abcdefgh","snapshot":{"fake":true}}),
    );
    assert_eq!(premature["status"], "queued");
    assert!(premature.get("result").is_none());
    assert_eq!(
        post(&server, "/api/control/poll", json!({"tab":"ijklmnop"}))["command"],
        Value::Null
    );
    assert_eq!(
        post(&server, "/api/control/poll", json!({"tab":"abcdefgh"}))["command"]["status"],
        "running"
    );
    assert_eq!(
        post(&server, "/api/control/poll", json!({"tab":"abcdefgh"}))["command"],
        Value::Null
    );
    let ack = post(
        &server,
        "/api/control/result",
        json!({"id":command["id"],"tab":"abcdefgh","snapshot":{"symbol":"AAPL"}}),
    );
    assert_eq!(ack["status"], "done");
    assert_eq!(ack["result"]["symbol"], "AAPL");
    assert_eq!(ack["error"], Value::Null);
    let repeated = post(
        &server,
        "/api/control/result",
        json!({"id":command["id"],"tab":"abcdefgh","error":"late"}),
    );
    assert_eq!(ack, repeated);
    let result = server.handle(
        req(
            "GET",
            &format!(
                "/api/control/result?id={}",
                command["id"].as_str().unwrap_or("")
            ),
            None,
        ),
        8734,
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&result.body).ok(),
        Some(ack)
    );
}
#[test]
fn expiry_and_retention_have_strict_boundaries() {
    let runtime = FakeRuntime::new();
    let mut store = ControlStore::default();
    store
        .register(&json!({"tab":"abcdefgh"}), runtime.as_ref())
        .unwrap_or(Value::Null);
    runtime.set(1015.25);
    assert!(
        store
            .submit(&json!({"action":"inspect"}), runtime.as_ref())
            .is_err()
    );
    runtime.set(1015.249);
    let command = store
        .submit(&json!({"action":"inspect"}), runtime.as_ref())
        .unwrap_or(Value::Null);
    runtime.set(1060.249);
    store.prune(runtime.now());
    assert_eq!(
        store
            .command(command["id"].as_str().unwrap_or(""))
            .map(|v| v["status"].clone()),
        Some(json!("queued"))
    );
    runtime.set(1060.250);
    assert_eq!(
        store
            .register(&json!({"tab":"abcdefgh"}), runtime.as_ref())
            .ok(),
        Some(json!({"command":null}))
    );
    assert_eq!(
        store
            .command(command["id"].as_str().unwrap_or(""))
            .map(|v| v["status"].clone()),
        Some(json!("expired"))
    );
    store.prune(1180.25);
    assert!(store.tabs().is_empty());
    store.prune(1615.249);
    assert!(
        store
            .command(command["id"].as_str().unwrap_or(""))
            .is_none()
    );
}
#[test]
fn validation_and_json_size_limits() {
    let (server, _) = fixture();
    post(&server, "/api/control/poll", json!({"tab":"abcdefgh"}));
    for body in [
        json!({"action":"order"}),
        json!({"action":"view","args":{"symbol":"a/b"}}),
        json!({"action":"view","args":{"tf":"5m"}}),
        json!({"action":"view","args":{"asOf":"yesterday"}}),
        json!({"action":"auto","args":{"enabled":1}}),
        json!({"action":"inspect","args":{"extra":1}}),
        json!({"action":"view","args":null}),
    ] {
        assert_eq!(
            server
                .handle(req("POST", "/api/control/command", Some(body)), 8734)
                .status,
            400
        );
    }
    let large = json!({"tab":"abcdefgh","snapshot":"x".repeat(100_000)});
    assert_eq!(
        server
            .handle(req("POST", "/api/control/poll", Some(large)), 8734)
            .status,
        200
    );
    assert_eq!(
        server
            .handle(
                req(
                    "POST",
                    "/api/control/command",
                    Some(json!({"action":"inspect","padding":"x".repeat(100_000)}))
                ),
                8734
            )
            .status,
        400
    );
    let mut request = req("POST", "/api/control/poll", Some(json!({"tab":"abcdefgh"})));
    request.headers.retain(|(k, _)| k != "Content-Type");
    assert_eq!(server.handle(request, 8734).status, 400);
    assert_eq!(
        server
            .handle(req("POST", "/api/control/unknown", Some(json!({}))), 8734)
            .status,
        404
    );
    assert_eq!(
        server
            .handle(req("POST", "/api/control/unknown", None), 8734)
            .status,
        400
    );
    let date = post(
        &server,
        "/api/control/command",
        json!({"action":"view","args":{"asOf":"２０２６-１２-０３"}}),
    );
    assert_eq!(date["status"], "queued");
}
#[test]
fn failed_uses_python_truthiness() {
    for (error, status) in [
        (json!(false), "done"),
        (json!(0), "done"),
        (json!([]), "done"),
        (json!({}), "done"),
        (json!(""), "done"),
        (json!([1]), "failed"),
        (json!({"message":"오류"}), "failed"),
    ] {
        let (server, _) = fixture();
        post(&server, "/api/control/poll", json!({"tab":"abcdefgh"}));
        let c = post(&server, "/api/control/command", json!({"action":"inspect"}));
        post(&server, "/api/control/poll", json!({"tab":"abcdefgh"}));
        let ack = post(
            &server,
            "/api/control/result",
            json!({"id":c["id"],"tab":"abcdefgh","error":error}),
        );
        assert_eq!(ack["status"], status);
    }
}
#[test]
fn actual_loopback_raw_http_and_shutdown() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let (server, _) = fixture();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let worker = std::thread::spawn(move || Arc::new(server).serve(listener, worker_stop));
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    client.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    client.write_all(
        format!("GET /api/package HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes(),
    )?;
    let mut raw = Vec::new();
    client.read_to_end(&mut raw)?;
    stop.store(true, Ordering::Release);
    worker.join().map_err(|_| "서버 스레드 종료 실패")??;
    let expected = "HTTP/1.0 200 OK\r\nServer: SimpleHTTP/0.6 Python/3.14.0\r\nDate: Thu, 01 Jan 1970 00:16:40 GMT\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: 65\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n\r\n{\"app\": \"chart-assistant\", \"version\": \"0.6.3\", \"mode\": \"offline\"}";
    assert_eq!(raw, expected.as_bytes());
    Ok(())
}
#[test]
fn no_placeholder_screen_or_static_js() {
    let (server, _) = fixture();
    for path in [
        "/",
        "/chart-first.html",
        "/chart-control.js",
        "/.local.json",
        "/%2elocal.json",
    ] {
        let response = server.handle(req("GET", path, None), 8734);
        assert_eq!(response.status, 404);
    }
}
