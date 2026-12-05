//! 원본 응답·실제 Rust 실행 파일·소유한 임시 루프백 포트만 사용한다.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Server {
    child: Child,
    dir: PathBuf,
    port: u16,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // 스스로 방금 만든 빈 디렉터리만 제거한다. 내용이 생기면 지우지 않는다.
        let _ = fs::remove_dir(&self.dir);
    }
}
impl Server {
    fn start() -> Self {
        let serial = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "chart-rust-app-test-{}-{serial}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_chart-assistant"))
            .args(["serve", "--offline", "--port", "0"])
            .env_clear()
            .env("HOME", &dir)
            .env("PATH", &dir)
            .current_dir(&dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut server = Self {
            child,
            dir,
            port: 0,
        };
        let pipe = server.child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(BufReader::new(pipe).lines().next());
        });
        let line = rx
            .recv_timeout(Duration::from_secs(6))
            .expect("서버 시작 시간 초과")
            .unwrap()
            .unwrap();
        server.port = line
            .strip_prefix("http://127.0.0.1:")
            .expect("로컬 주소")
            .parse()
            .unwrap();
        assert!(![0, 8734, 8735].contains(&server.port));
        server
    }
    fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> (u16, BTreeMap<String, String>, Vec<u8>) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n",
            self.port
        )
        .unwrap();
        for (key, value) in headers {
            write!(stream, "{key}: {value}\r\n").unwrap();
        }
        if method != "GET" {
            write!(stream, "Content-Length: {}\r\n", body.len()).unwrap();
        }
        stream.write_all(b"Connection: close\r\n\r\n").unwrap();
        stream.write_all(body).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let separator = raw.windows(4).position(|b| b == b"\r\n\r\n").unwrap();
        let mut lines = std::str::from_utf8(&raw[..separator])
            .unwrap()
            .split("\r\n");
        let mut status = lines.next().unwrap().split(' ');
        assert_eq!(status.next(), Some("HTTP/1.0"));
        let code = status.next().unwrap().parse().unwrap();
        let mut fields = BTreeMap::<String, String>::new();
        for line in lines {
            let (k, v) = line.split_once(": ").unwrap();
            assert!(fields.insert(k.to_ascii_lowercase(), v.into()).is_none());
        }
        let body = raw[separator + 4..].to_vec();
        assert_eq!(fields["content-length"], body.len().to_string());
        assert!(!fields.remove("date").unwrap().is_empty());
        (code, fields, body)
    }
    fn control(&self, path: &str, req: Option<&Value>, expect: u16) -> Value {
        let (code, fields, bytes) = self.request(
            if req.is_some() { "POST" } else { "GET" },
            &format!("/api/control/{path}"),
            &[
                ("Content-Type", "application/json"),
                ("X-Chart-Control", "1"),
            ],
            &req.map(|v| v.to_string()).unwrap_or_default().into_bytes(),
        );
        assert_eq!(code, expect, "{path}: {}", String::from_utf8_lossy(&bytes));
        assert_eq!(fields["cache-control"], "no-store");
        serde_json::from_slice(&bytes).unwrap()
    }
}

#[test]
fn short_body_accepts_eof_but_not_an_open_incomplete_request() {
    let server = Server::start();
    for (eof, tab, expected) in [
        (true, "complete-at-eof", "200"),
        (false, "still-pending", "400"),
    ] {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        write!(stream, "POST /api/control/poll HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nX-Chart-Control: 1\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{{\"tab\":\"{tab}\"}}", server.port).unwrap();
        if eof {
            stream.shutdown(std::net::Shutdown::Write).unwrap();
        }
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        assert_eq!(raw.split_ascii_whitespace().nth(1), Some(expected));
    }
    let tabs = server.control("tabs", None, 200);
    assert_eq!(tabs["tabs"].as_array().unwrap().len(), 1);
    assert_eq!(tabs["tabs"][0]["tab"], "complete-at-eof");
}

#[test]
fn twenty_original_responses_and_tab_mailbox_over_tcp() {
    let server = Server::start();
    let wire: Value = serde_json::from_str(include_str!(
        "../../verification/offline-http/wire-contract.json"
    ))
    .unwrap();
    let oracle = &wire["responses"].as_array().unwrap();
    let cases: Vec<Value> = include_str!("../../verification/offline-http/inputs.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(cases.len(), 20);
    assert_eq!(cases.len(), oracle.len());
    for (case, reference) in cases.iter().zip(oracle.iter()) {
        assert_eq!(case["name"], reference["name"]);
        let headers: Vec<_> = case
            .get("headers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.as_str(), v.as_str().unwrap()))
            .collect();
        let (code, fields, bytes) = server.request(
            case["method"].as_str().unwrap(),
            case["path"].as_str().unwrap(),
            &headers,
            case["body"].as_str().unwrap_or("").as_bytes(),
        );
        assert_eq!(
            code as u64,
            reference["status"].as_u64().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(
            json!(fields),
            reference["headers_without_date"],
            "{}",
            case["name"]
        );
        assert_eq!(
            bytes,
            reference["body_utf8"].as_str().unwrap().as_bytes(),
            "{}",
            case["name"]
        );
    }
    let a = "sample-tab-01";
    let b = "sample-tab-02";
    let initial = json!({"종목":"합성","rows":[],"가격":12.5,"기준":null});
    assert_eq!(
        server.control("poll", Some(&json!({"tab":a,"snapshot":initial})), 200),
        json!({"command":null})
    );
    server.control("poll", Some(&json!({"tab":b})), 200);
    let tabs = server.control("tabs", None, 200);
    assert_eq!(tabs["tabs"][0]["tab"], a);
    assert_eq!(tabs["tabs"][0]["snapshot"], initial);
    assert_eq!(tabs["tabs"][1]["tab"], b);
    server.control("command", Some(&json!({"action":"inspect"})), 400);
    let args = json!({"symbol":"TEST","tf":"D","period":"3M","asOf":"2026-10-02"});
    let queued = server.control(
        "command",
        Some(&json!({"action":"view","tab":a,"args":args})),
        200,
    );
    assert_eq!(queued["args"], args);
    assert_eq!(queued["status"], "queued");
    let id = queued["id"].as_str().unwrap();
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        queued["deadline"].as_f64().unwrap() - queued["createdAt"].as_f64().unwrap(),
        45.0
    );
    let result_path = format!("result?id={id}");
    server.control("command", Some(&json!({"action":"inspect","tab":a})), 400);
    assert_eq!(
        server.control("poll", Some(&json!({"tab":b})), 200),
        json!({"command":null})
    );
    let running = server.control("poll", Some(&json!({"tab":a})), 200);
    assert_eq!(running["command"]["id"], id);
    assert_eq!(running["command"]["status"], "running");
    assert_eq!(
        server.control("poll", Some(&json!({"tab":a})), 200),
        json!({"command":null})
    );
    server.control("result", Some(&json!({"id":id,"tab":b})), 400);
    let snapshot = json!({"symbol":"TEST","readout":"합성 표시 결과","selectedAsOf":"2026-10-02"});
    let done = server.control(
        "result",
        Some(&json!({"id":id,"tab":a,"snapshot":snapshot})),
        200,
    );
    assert_eq!(done["status"], "done");
    assert_eq!(done["result"], snapshot);
    assert_eq!(done.get("error"), Some(&Value::Null));
    assert_eq!(server.control(&result_path, None, 200), done);
    assert_eq!(
        server.control(
            "result",
            Some(&json!({"id":id,"tab":a,"error":"늦은 응답"})),
            200
        ),
        done
    );
    let next = server.control(
        "command",
        Some(&json!({"action":"auto","tab":a,"args":{"enabled":false}})),
        200,
    );
    let second = &next["id"];
    assert_ne!(second, id);
    server.control("poll", Some(&json!({"tab":a})), 200);
    let failed = server.control(
        "result",
        Some(&json!({"id":second,"tab":a,"error":"합성 실패"})),
        200,
    );
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["error"], "합성 실패");
    assert_eq!(failed.get("result"), Some(&Value::Null));
    assert!(
        fs::read_dir(&server.dir).unwrap().next().is_none(),
        "서버는 저장 파일을 만들지 않는다"
    );
}
