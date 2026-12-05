//! 원본 두 번 기록과 0번 포트 Rust 서버의 전체 HTTP 바이트 대조.
use chart_offline_server::{Request, ServiceReply, ServiceRoutes};
use chart_realtime::*;
use chart_toss::stream::TradeHub;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FIXED: &str = "2026-12-03T00:00:00+00:00";
struct FixedClock;
impl Clock for FixedClock {
    fn unix_seconds(&self) -> f64 {
        1796256000.0
    }
    fn iso_now(&self) -> String {
        FIXED.into()
    }
}
struct Synthetic {
    case: Value,
    closes: Arc<Mutex<usize>>,
}
struct Listener {
    events: VecDeque<Value>,
    closes: Arc<Mutex<usize>>,
    closed: bool,
}
impl Subscription for Listener {
    fn next(&mut self, timeout: Duration) -> io::Result<Option<Value>> {
        assert_eq!(timeout, Duration::from_secs(5));
        match self.events.pop_front() {
            None => Err(io::ErrorKind::BrokenPipe.into()),
            Some(Value::Null) => Ok(None),
            Some(value) => Ok(Some(value)),
        }
    }
    fn close(&mut self) {
        assert!(!self.closed, "구독 해제는 한 번이어야 한다");
        self.closed = true;
        *self.closes.lock().unwrap() += 1;
    }
}
impl Sources for Synthetic {
    fn enabled(&self) -> bool {
        self.case["enabled"].as_bool().unwrap_or(true)
    }
    fn subscribe(&self, _: &str) -> Result<Box<dyn Subscription>, RouteError> {
        if self.case["subscribe_error"] == true {
            return Err(RouteError::new("subscription-limit"));
        }
        Ok(Box::new(Listener {
            events: self.case["events"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into(),
            closes: self.closes.clone(),
            closed: false,
        }))
    }
    fn snapshot(&self, _: &str) -> Result<Vec<Value>, RouteError> {
        if self.case["snapshot_error"] == true {
            Err(RouteError::new("합성 오류"))
        } else {
            Ok(self.case["snapshot"]
                .as_array()
                .cloned()
                .unwrap_or_default())
        }
    }
    fn market_context(&self, _: &str) -> MarketContextInput {
        MarketContextInput {
            closes: self
                .case
                .get("closes")
                .cloned()
                .unwrap_or(json!([18.5, 20.75]))
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_f64().unwrap())
                .collect(),
            as_of: self.case["as_of"].as_str().unwrap_or("2026-12-03").into(),
            fetched_at: FIXED.into(),
            provider_failed: self.case["provider_failed"] == true,
        }
    }
    fn minute_progress(&self, _: &str, _: &str) -> Result<Option<Value>, RouteError> {
        if let Some(e) = self.case.get("progress_error") {
            let mut error = RouteError::new(e["message"].as_str().unwrap());
            error.code = e["code"].as_str().map(String::from);
            error.upstream_status = e["status"].as_u64().map(|s| s as u16);
            error.retry_at = Box::new(e.get("retry_at").cloned().unwrap_or(Value::Null));
            error.retry_after = e["retry_after"].as_str().map(String::from);
            error.timeout = e["timeout"] == true;
            return Err(error);
        }
        Ok(self.case.get("progress").cloned())
    }
}
fn decode(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect()
}
fn request(case: &Value, port: u16) -> Request {
    let mut headers = vec![("Host".into(), format!("127.0.0.1:{port}"))];
    if let Some(extra) = case["headers"].as_array() {
        headers.extend(extra.iter().map(|h| {
            (
                h[0].as_str().unwrap().into(),
                h[1].as_str().unwrap().replace("{port}", &port.to_string()),
            )
        }));
    }
    Request {
        method: "GET".into(),
        target: case["target"].as_str().unwrap().into(),
        headers,
        body: vec![],
        peer_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
    }
}
fn routes(case: Value, closes: Arc<Mutex<usize>>) -> RealtimeRoutes {
    RealtimeRoutes::new(
        Arc::new(Synthetic { case, closes }),
        Arc::new(FixedClock),
        "SimpleHTTP/0.6 Python/3.14.4",
    )
}
#[test]
fn 원본_두번과_rust_전체_응답이_같다() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../verification/cases.json")).unwrap();
    let a: Vec<Value> =
        serde_json::from_str(include_str!("../verification/original-a.json")).unwrap();
    let b: Vec<Value> =
        serde_json::from_str(include_str!("../verification/original-b.json")).unwrap();
    assert_eq!(a, b, "원본 두 실행이 불안정하다");
    assert_eq!(a.len(), cases.len());
    let closes = Arc::new(Mutex::new(0));
    let mut wire_hash = Sha256::new();
    for (case, expected) in cases.into_iter().zip(a) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(![8734, 8735].contains(&port));
        let route = routes(case.clone(), closes.clone());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_write_timeout(Some(WRITE_TIMEOUT)).unwrap();
            let mut incoming = Vec::new();
            loop {
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                incoming.push(byte[0]);
                if incoming.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let wire_request = String::from_utf8(incoming).unwrap();
            let mut lines = wire_request.split("\r\n");
            let mut first_line = lines.next().unwrap().split(' ');
            let method = first_line.next().unwrap().to_string();
            let target = first_line.next().unwrap().to_string();
            assert_eq!(first_line.next(), Some("HTTP/1.0"));
            let headers = lines
                .take_while(|line| !line.is_empty())
                .map(|line| {
                    let (key, value) = line.split_once(':').unwrap();
                    (key.to_string(), value.trim_start().to_string())
                })
                .collect();
            let request = Request {
                method,
                target,
                headers,
                body: vec![],
                peer_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            };
            match route.prepare(&request, port).unwrap() {
                RouteReply::Response(response) => socket.write_all(&response.to_bytes()).unwrap(),
                RouteReply::Stream(session) => session.write_to(&mut socket).unwrap(),
            }
        });
        let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let req = request(&case, port);
        write!(socket, "GET {} HTTP/1.0\r\n", req.target).unwrap();
        for (key, value) in req.headers {
            write!(socket, "{key}: {value}\r\n").unwrap();
        }
        socket.write_all(b"\r\n").unwrap();
        let mut actual = Vec::new();
        socket.read_to_end(&mut actual).unwrap();
        server.join().unwrap();
        let expected = decode(expected["wire_hex"].as_str().unwrap());
        assert_eq!(
            String::from_utf8_lossy(&actual),
            String::from_utf8_lossy(&expected),
            "사례 {}",
            case["name"]
        );
        assert_eq!(actual, expected, "사례 {}", case["name"]);
        wire_hash.update(&actual);
    }
    assert_eq!(*closes.lock().unwrap(), 9);
    println!(
        "46사례 전체 바이트 SHA-256 {:x}, 구독 해제 9/9",
        wire_hash.finalize()
    );
}
#[test]
fn 서비스_어댑터는_json만_처리한다() {
    let route = routes(json!({}), Arc::new(Mutex::new(0)));
    let case = json!({"target":"/api/intraday-status?code=NVDA"});
    assert!(matches!(
        route.response(&request(&case, 1), "/api/intraday-status", "code=NVDA", 1),
        Some(ServiceReply::ApiBytes(200, _))
    ));
    assert!(
        route
            .response(&request(&case, 1), "/api/toss/stream", "code=NVDA", 1)
            .is_none()
    );
}
#[test]
fn 루프백_검사가_공급처보다_먼저다() {
    let route = routes(json!({"enabled":false}), Arc::new(Mutex::new(0)));
    let mut req = request(&json!({"target":"/api/toss/stream?code=NVDA"}), 1);
    req.peer_ip = "192.0.2.1".parse().unwrap();
    let RouteReply::Response(response) = route.prepare(&req, 1).unwrap() else {
        panic!("거절되어야 한다")
    };
    assert_eq!(response.status, 403);
    assert_eq!(response.reason, "Local same-origin request required");
}
#[test]
fn 기존_허브의_신선도_재연결과_구독해제를_재사용한다() {
    let mut hub = TradeHub::default();
    let id = hub.subscribe("NVDA").unwrap();
    hub.poll(id);
    let tick = json!({"type":"message","topic":"trade:us:NVDA","data":{"price":"100","volume":"2","timestamp":FIXED,"currency":"USD"}});
    hub.ingest(&tick, 100.0, FIXED).unwrap();
    for (age, fresh) in [(14.999, true), (15.0, false), (15.001, false)] {
        assert_eq!(
            hub.last_trade("NVDA", 100.0 + age).unwrap().unwrap().1,
            fresh
        );
    }
    hub.connection_failed("stream-disconnected", 120.0, 0.25);
    assert_eq!(hub.next_retry_at(), 121.25);
    assert!(!hub.begin_connect(121.249));
    assert!(hub.begin_connect(121.25));
    hub.unsubscribe(id);
    assert!(hub.topics().is_empty());
    assert_eq!(hub.status, "idle");
    let id = hub.subscribe("NVDA").unwrap();
    assert_eq!(
        hub.poll(id).unwrap(),
        json!({"kind":"status","state":"connecting"})
    );
    let cached = hub.poll(id).unwrap();
    assert_eq!(cached["timestamp"], FIXED);
    assert_eq!(cached["cached"], true);
}
#[test]
fn 쓰기_끊김에도_구독은_한번_해제된다() {
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let closes = Arc::new(Mutex::new(0));
    let route = routes(json!({}), closes.clone());
    let req = request(&json!({"target":"/api/toss/stream?code=NVDA"}), 1);
    let RouteReply::Stream(stream) = route.prepare(&req, 1).unwrap() else {
        panic!("스트림이어야 한다")
    };
    stream.write_to(&mut Broken).unwrap();
    assert_eq!(*closes.lock().unwrap(), 1);
}
#[test]
fn 헤더_전송전_취소도_구독을_정리한다() {
    let closes = Arc::new(Mutex::new(0));
    let route = routes(json!({}), closes.clone());
    let req = request(&json!({"target":"/api/toss/stream?code=NVDA"}), 1);
    drop(route.prepare(&req, 1));
    assert_eq!(*closes.lock().unwrap(), 1);
}
