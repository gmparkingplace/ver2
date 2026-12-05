//! `ServiceReply::Api`·`Abort` 계약 시험. 원본 `Handler.api` 헤더와 예외 전파를 확인한다.
use super::*;
use crate::routes::StreamReply;
use crate::{Request, ServiceReply, ServiceRoutes};
use serde_json::json;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::Arc;

struct Replies;
impl ServiceRoutes for Replies {
    fn response(&self, _r: &Request, path: &str, _q: &str, _p: u16) -> Option<ServiceReply> {
        match path {
            "/api/backtest" => Some(ServiceReply::Api(
                200,
                json!({"bh":1.5,"가":"😀","nil":null}),
            )),
            "/api/research" => Some(ServiceReply::Abort),
            "/api/toss/stream" => None,
            "/api/research-ok" => Some(ServiceReply::ApiBytes(200, br#"{"value": NaN}"#.to_vec())),
            _ => None,
        }
    }
}

fn get(target: &str, port: u16) -> Request {
    Request {
        method: "GET".into(),
        target: target.into(),
        headers: vec![("Host".into(), format!("127.0.0.1:{port}"))],
        body: Vec::new(),
        peer_ip: std::net::IpAddr::V4(Ipv4Addr::LOCALHOST),
    }
}

#[test]
fn api_reply_matches_handler_api_headers_and_body() {
    let server = OfflineServer::new("0.6.3").with_service(Arc::new(Replies));
    let response = server.handle(get("/api/backtest", 1), 1);
    assert_eq!(response.status, 200);
    let names: Vec<&str> = response
        .headers
        .iter()
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Server",
            "Date",
            "Content-Type",
            "Content-Length",
            "X-Content-Type-Options",
            "X-Frame-Options",
            "Referrer-Policy"
        ]
    );
    let expected = chart_json_compat::dumps(
        &json!({"bh":1.5,"가":"😀","nil":null}),
        chart_json_compat::Layout::Body,
    )
    .expect("Python 표기");
    assert_eq!(response.body, expected.into_bytes());
}

#[test]
fn api_bytes_keeps_caller_body_and_api_headers() {
    let server = OfflineServer::new("0.6.3").with_service(Arc::new(Replies));
    let response = server.handle(get("/api/research-ok", 1), 1);
    assert_eq!(response.status, 200);
    let names: Vec<&str> = response
        .headers
        .iter()
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Server",
            "Date",
            "Content-Type",
            "Content-Length",
            "X-Content-Type-Options",
            "X-Frame-Options",
            "Referrer-Policy"
        ]
    );
    assert_eq!(response.body, br#"{"value": NaN}"#);
}

#[test]
fn abort_reply_closes_without_any_bytes() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(![8734, 8735].contains(&port));
    let server = Arc::new(OfflineServer::new("0.6.3").with_service(Arc::new(Replies)));
    let worker = {
        let server = Arc::clone(&server);
        std::thread::spawn(move || {
            serve_connection(&server, listener.accept().unwrap().0).expect("연결 처리")
        })
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    write!(
        stream,
        "GET /api/research HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    worker.join().unwrap();
    assert!(bytes.is_empty(), "응답 바이트가 있으면 안 된다: {bytes:?}");
}

struct Streamer;
impl ServiceRoutes for Streamer {
    fn stream(&self, _r: &Request, path: &str, _q: &str, _p: u16) -> Option<StreamReply> {
        (path == "/api/toss/stream").then(|| StreamReply {
            status: 200,
            headers: vec![(
                "Content-Type".into(),
                "text/event-stream; charset=utf-8".into(),
            )],
            write: Box::new(|out| {
                out.write_all(b"data: {\"a\":1}\n\n")?;
                out.write_all(b": heartbeat\n\n")
            }),
        })
    }
}

#[test]
fn stream_reply_writes_headers_then_chunks() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Arc::new(OfflineServer::new("0.6.3").with_service(Arc::new(Streamer)));
    let worker = {
        let server = Arc::clone(&server);
        std::thread::spawn(move || {
            serve_connection(&server, listener.accept().unwrap().0).expect("연결 처리")
        })
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    write!(
        stream,
        "GET /api/toss/stream?code=AAPL HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    worker.join().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect("헤더 구분자");
    let lines: Vec<&str> = head.split("\r\n").collect();
    assert_eq!(lines[0], "HTTP/1.0 200 OK");
    assert!(lines[1].starts_with("Server: "), "{lines:?}");
    assert!(lines[2].starts_with("Date: "), "{lines:?}");
    assert_eq!(lines[3], "Content-Type: text/event-stream; charset=utf-8");
    assert_eq!(lines.len(), 4, "Content-Length를 넣지 않는다: {lines:?}");
    assert_eq!(body, "data: {\"a\":1}\n\n: heartbeat\n\n");
}

struct RawWire;
impl ServiceRoutes for RawWire {
    fn wire(&self, _r: &Request, path: &str, _q: &str, _p: u16) -> Option<Vec<u8>> {
        (path == "/api/market-context").then(|| {
            let mut bytes =
                b"HTTP/1.0 503 Service Unavailable\r\nServer: SimpleHTTP/0.6 Python/3.14.4\r\n"
                    .to_vec();
            bytes.extend_from_slice(b"Date: Thu, 03 Dec 2026 12:00:00 GMT\r\n");
            bytes.extend_from_slice(b"Content-Type: application/json; charset=utf-8\r\n");
            bytes.extend_from_slice(b"Retry-After: 2\r\n");
            bytes.extend_from_slice(b"Content-Length: 2\r\n\r\n{}");
            bytes
        })
    }
}

#[test]
fn wire_reply_is_written_verbatim() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Arc::new(OfflineServer::new("0.6.3").with_service(Arc::new(RawWire)));
    let worker = {
        let server = Arc::clone(&server);
        std::thread::spawn(move || {
            serve_connection(&server, listener.accept().unwrap().0).expect("연결 처리")
        })
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    write!(
        stream,
        "GET /api/market-context?code=AAPL HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    worker.join().unwrap();
    let expected = b"HTTP/1.0 503 Service Unavailable\r\nServer: SimpleHTTP/0.6 Python/3.14.4\r\nDate: Thu, 03 Dec 2026 12:00:00 GMT\r\nContent-Type: application/json; charset=utf-8\r\nRetry-After: 2\r\nContent-Length: 2\r\n\r\n{}";
    assert_eq!(bytes, expected);
}
