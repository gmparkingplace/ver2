//! 자체 소유 임시 루프백만 사용하는 제품 경로 시험. 원본 런타임이 필요 없다.
use chartctl::{http::BaseUrl, json, run};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
#[derive(Clone)]
struct Reply {
    status: u16,
    body: String,
    extra: String,
}
fn reply(body: &str) -> Reply {
    Reply {
        status: 200,
        body: body.into(),
        extra: String::new(),
    }
}
struct Fixture {
    url: String,
    seen: Arc<Mutex<Vec<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Fixture {
    fn new(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let log = Arc::clone(&seen);
        listener.set_nonblocking(true).unwrap();
        let thread = std::thread::spawn(move || {
            for response in replies {
                let end = Instant::now() + Duration::from_secs(4);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < end, "시험 요청 누락");
                            std::thread::yield_now();
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = vec![];
                let mut buf = [0; 4096];
                loop {
                    let n = socket.read(&mut buf).unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&buf[..n]);
                    if let Some(i) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&request[..i]);
                        let length = header
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .map(|s| s.parse::<usize>().unwrap())
                            .unwrap_or(0);
                        if request.len() >= i + 4 + length {
                            break;
                        }
                    }
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8(request).unwrap());
                write!(
                    socket,
                    "HTTP/1.1 {} Synthetic\r\nContent-Length: {}\r\n{}\r\n{}",
                    response.status,
                    response.body.len(),
                    response.extra,
                    response.body
                )
                .unwrap();
            }
        });
        Self {
            url,
            seen,
            thread: Some(thread),
        }
    }
    fn args(&self, rest: &[&str]) -> Vec<String> {
        [
            vec!["--url".into(), self.url.clone()],
            rest.iter().map(|s| s.to_string()).collect(),
        ]
        .concat()
    }
    fn finish(mut self) -> Vec<String> {
        self.thread.take().unwrap().join().unwrap();
        Arc::try_unwrap(self.seen).unwrap().into_inner().unwrap()
    }
}
#[test]
fn actual_tabs_utf8_number_order() {
    let f = Fixture::new(vec![reply(r#"{"z":1.0,"가":"😀","tiny":1e-7,"n":null}"#)]);
    let out = run(&f.args(&["tabs"]));
    assert_eq!(out.code, 0);
    assert_eq!(
        out.stdout,
        "{\n  \"z\": 1.0,\n  \"가\": \"😀\",\n  \"tiny\": 1e-07,\n  \"n\": null\n}\n"
    );
    let seen = f.finish();
    assert!(seen[0].starts_with("GET /api/control/tabs HTTP/1.1\r\n"));
    assert!(seen[0].contains("X-Chart-Control: 1\r\n"));
}
#[test]
fn view_ack_not_enqueue_success() {
    let f = Fixture::new(vec![
        reply(r#"{"id":"a","status":"queued"}"#),
        reply(r#"{"id":"a","status":"running"}"#),
        reply(r#"{"id":"a","status":"error","error":"화면 거절"}"#),
    ]);
    let start = Instant::now();
    let out = run(&f.args(&[
        "--tab", "tab가", "view", "--symbol", "가😀", "--tf", "M", "--period", "ALL", "--as-of",
        "latest",
    ]));
    assert_eq!(out.code, 2);
    assert!(start.elapsed() >= Duration::from_millis(800));
    assert!(out.stderr.is_empty());
    assert!(out.stdout.contains("화면 거절"));
    let seen = f.finish();
    assert!(seen[0].ends_with(r#"{"tab": "tab\uac00", "action": "view", "args": {"symbol": "\uac00\ud83d\ude00", "tf": "M", "period": "ALL", "asOf": null}}"#));
    assert!(seen[1].starts_with("GET /api/control/result?id=a "));
    assert!(seen[2].starts_with("GET /api/control/result?id=a "));
}
#[test]
fn inspect_and_auto() {
    for (args, body) in [
        (
            vec!["inspect"],
            r#"{"tab": null, "action": "inspect", "args": {}}"#,
        ),
        (
            vec!["auto", "on"],
            r#"{"tab": null, "action": "auto", "args": {"enabled": true}}"#,
        ),
        (
            vec!["auto", "off"],
            r#"{"tab": null, "action": "auto", "args": {"enabled": false}}"#,
        ),
    ] {
        let f = Fixture::new(vec![reply(r#"{"id":"x","status":"done"}"#)]);
        assert_eq!(run(&f.args(&args)).code, 0);
        assert!(f.finish()[0].ends_with(body));
    }
}
#[test]
fn cached_paths_and_snapshot_order() {
    let cases = [
        (
            vec![
                "patterns", "--symbol", "가 /+?", "--tf", "H4", "--kind", "triangle",
            ],
            "/api/patterns?symbol=%EA%B0%80%20/%2B%3F&tf=H4&kind=triangle",
        ),
        (
            vec![
                "events", "list", "--cursor", "-002", "--symbol", "A/B", "--tf", "D",
            ],
            "/api/events?cursor=-2&symbol=A/B&tf=D",
        ),
        (vec!["monitor", "status"], "/api/monitor/status"),
        (vec!["result", "x&y=1"], "/api/control/result?id=x&y=1"),
    ];
    for (args, path) in cases {
        let f = Fixture::new(vec![reply("{}")]);
        assert_eq!(run(&f.args(&args)).code, 0);
        assert!(f.finish()[0].starts_with(&format!("GET {path} ")));
    }
    let f = Fixture::new(vec![
        reply(r#"{"basisSnapshotId":"s/가"}"#),
        reply(r#"{"snapshot":true}"#),
    ]);
    let out = run(&f.args(&["events", "show", "--id", "a/b"]));
    assert_eq!(out.stdout, "{\n  \"snapshot\": true\n}\n");
    let seen = f.finish();
    assert!(seen[0].starts_with("GET /api/events/a%2Fb "));
    assert!(seen[1].starts_with("GET /api/snapshots/s%2F%EA%B0%80 "));
}
#[test]
fn monitor_session_then_post() {
    for action in ["start", "pause"] {
        let f = Fixture::new(vec![reply(r#"{"sessionToken":"token"}"#), reply("{}")]);
        assert_eq!(run(&f.args(&["monitor", action])).code, 0);
        let seen = f.finish();
        assert!(seen[0].starts_with("GET /api/analysis-session "));
        assert!(!seen[0].contains("X-Chart-Control"));
        assert!(seen[1].starts_with("POST /api/monitor/control "));
        assert!(seen[1].contains("X-Chart-Session: token\r\n"));
        assert!(seen[1].ends_with(&format!("{{\"action\": \"{action}\"}}")));
    }
}
#[test]
fn no_retry_on_http_failure() {
    let f = Fixture::new(vec![Reply {
        status: 409,
        ..reply("{}")
    }]);
    let out = run(&f.args(&["tabs"]));
    assert_eq!(out.code, 2);
    assert_eq!(out.stderr,"Control API returned HTTP 409. Check tabs, arguments, and whether the updated server is running.\n");
    assert_eq!(f.finish().len(), 1);
}
#[test]
fn redirects_never_forward_session() {
    let f = Fixture::new(vec![
        reply(r#"{"sessionToken":"secret"}"#),
        Reply {
            status: 302,
            body: String::new(),
            extra: "Location: http://203.0.113.1:9/forbidden\r\n".into(),
        },
    ]);
    let out = run(&f.args(&["monitor", "start"]));
    assert_eq!(out.code, 2);
    assert_eq!(out.stderr, "서버 감시 HTTP 302\n");
    assert_eq!(f.finish().len(), 2);
}
#[test]
fn only_url_and_low_never_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    for rest in [
        vec![],
        vec!["low", "--symbol", "SYNTH", "--input", "/must/not/read"],
    ] {
        let mut argv = vec!["--url".into(), url.clone()];
        argv.extend(rest.into_iter().map(str::to_string));
        let out = run(&argv);
        assert_eq!(out.code, 2);
        assert!(listener.accept().is_err());
    }
}
#[test]
fn vp_real_lookup_first_exact_index() {
    let f = Fixture::new(vec![reply(
        r#"{"symbol":"SYNTH","source":"fixture","candles":[{"time":"2026-01-01"},{"time":"2026-01-01"},{"time":"2026-01-02"}]}"#,
    )]);
    let base = BaseUrl::parse(&f.url).unwrap();
    let input = chartctl::lookup_vp(&base, "가 /", Some("2026-01-01")).unwrap();
    assert_eq!(input.index, 0);
    assert_eq!(input.candles.len(), 3);
    assert!(f.finish()[0].starts_with("GET /api/lookup?code=%EA%B0%80%20/ "));
}
#[test]
fn vp_latest_and_missing_date() {
    let candles = r#"{"candles":[{"time":"a"},{"time":"b"}]}"#;
    let f = Fixture::new(vec![reply(candles), reply(candles)]);
    let base = BaseUrl::parse(&f.url).unwrap();
    assert_eq!(chartctl::lookup_vp(&base, "X", None).unwrap().index, 1);
    assert_eq!(
        chartctl::lookup_vp(&base, "X", Some("c")).unwrap_err(),
        "해당 날짜 봉 없음 (정확한 봉 날짜 사용): c"
    );
    assert_eq!(f.finish().len(), 2);
}
#[test]
fn vp_lookup_errors() {
    for (body, message) in [
        (r#"{"error":"오류"}"#, "조회 오류: 오류"),
        (r#"{"candles":[]}"#, "차트 자료 없음: X"),
        ("[]", "차트 자료 없음: X"),
    ] {
        let f = Fixture::new(vec![reply(body)]);
        let base = BaseUrl::parse(&f.url).unwrap();
        assert_eq!(chartctl::lookup_vp(&base, "X", None).unwrap_err(), message);
        f.finish();
    }
}
#[test]
fn socket_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = BaseUrl::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let t = std::thread::spawn(move || {
        let (_stream, _) = listener.accept().unwrap();
        std::thread::sleep(Duration::from_millis(180));
    });
    let start = Instant::now();
    assert!(url
        .request("/test", None, &[], Duration::from_millis(40))
        .is_err());
    assert!(start.elapsed() < Duration::from_millis(160));
    t.join().unwrap();
}
#[test]
fn frozen_help() {
    for context in [
        vec![],
        vec!["view"],
        vec!["events", "show"],
        vec!["monitor", "pause"],
        vec!["vp"],
        vec!["low"],
    ] {
        let mut args: Vec<String> = context.iter().map(|s| s.to_string()).collect();
        args.push("--help".into());
        let out = run(&args);
        assert_eq!(out.code, 0);
        assert!(out.stderr.is_empty());
        assert!(out.stdout.starts_with("usage: chartctl"));
    }
}
#[test]
fn standalone_binary_ignores_explicit_proxy() {
    let trap = TcpListener::bind("127.0.0.1:0").unwrap();
    trap.set_nonblocking(true).unwrap();
    let proxy = format!("http://{}", trap.local_addr().unwrap());
    let f = Fixture::new(vec![reply(r#"{"standalone":true}"#)]);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_chartctl"))
        .args(f.args(&["tabs"]))
        .env("http_proxy", &proxy)
        .env("HTTP_PROXY", &proxy)
        .env("ALL_PROXY", &proxy)
        .env("all_proxy", &proxy)
        .env("NO_PROXY", "")
        .env("no_proxy", "")
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"{\n  \"standalone\": true\n}\n");
    assert!(output.stderr.is_empty());
    assert!(trap.accept().is_err());
    assert_eq!(f.finish().len(), 1);
}
#[test]
fn vp_cli_calls_shared_library_after_lookup() {
    let bars = (0..12)
        .map(|i| format!("{{\"time\":\"d{i}\",\"low\":1,\"high\":1,\"close\":1,\"volume\":10}}"))
        .collect::<Vec<_>>()
        .join(",");
    let f = Fixture::new(vec![reply(&format!(
        "{{\"symbol\":\"합성\",\"source\":\"fixture\",\"candles\":[{bars}]}}"
    ))]);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_chartctl"))
        .args(f.args(&["vp", "--symbol", "SYNTH"]))
        .env("CHARTCTL_JS_ORIGIN", "repo-tree")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json::parse(&String::from_utf8(out.stdout).unwrap()).unwrap();
    assert_eq!(
        v.get("jsOrigin").and_then(json::Value::text),
        Some("repo-tree")
    );
    assert_eq!(v.get("index"), Some(&json::Value::Number("11".into())));
    let profile = v.get("volumeProfile").unwrap();
    assert_eq!(
        profile.get("version").and_then(json::Value::text),
        Some("vp-1")
    );
    assert_eq!(
        profile.get("total"),
        Some(&json::Value::Number("120".into()))
    );
    assert_eq!(
        profile.get("binCount"),
        Some(&json::Value::Number("1".into()))
    );
    assert_eq!(f.finish().len(), 1);
}
#[test]
fn json_float_halfway_round_even() {
    assert_eq!(
        json::parse("[-781377152871157.2,0.00001,1.0,1e-7]")
            .unwrap()
            .pretty(),
        "[\n  -781377152871157.2,\n  1e-05,\n  1.0,\n  1e-07\n]"
    );
}
