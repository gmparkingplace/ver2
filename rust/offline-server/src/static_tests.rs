use super::*;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;

struct FixedRuntime;
impl Runtime for FixedRuntime {
    fn now(&self) -> f64 {
        1_700_000_000.0
    }
    fn command_id(&self) -> io::Result<String> {
        Ok("synthetic".into())
    }
}

fn fixture() -> (OfflineServer, std::path::PathBuf, Vec<Value>) {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../verification/static-page");
    let cases: Vec<Value> =
        serde_json::from_slice(&std::fs::read(base.join("run-1/records.json")).unwrap()).unwrap();
    let server = OfflineServer::with_runtime("0.6.3", Arc::new(FixedRuntime))
        .with_server_header("SimpleHTTP/0.6 Python/3.14.4")
        .with_static_root(base.join("fixture/results/dashboard"));
    (server, base, cases)
}

fn request(case: &Value, port: u16) -> Request {
    let mut headers = vec![("Host".into(), format!("127.0.0.1:{port}"))];
    for pair in case["request_headers"].as_array().unwrap() {
        headers.push((
            pair[0].as_str().unwrap().into(),
            pair[1].as_str().unwrap().into(),
        ));
    }
    Request {
        method: case["method"].as_str().unwrap().into(),
        target: case["target"].as_str().unwrap().into(),
        headers,
        body: vec![],
        peer_ip: Ipv4Addr::LOCALHOST.into(),
    }
}

#[test]
fn 원본_정적_38사례_전체_바이트_일치() {
    let (server, base, cases) = fixture();
    for case in &cases {
        let expected =
            std::fs::read(base.join("run-1").join(case["wire_file"].as_str().unwrap())).unwrap();
        let actual = server.handle(request(case, 18421), 18421).to_bytes();
        assert_eq!(actual, expected, "원본 전체 응답 불일치: {}", case["name"]);
    }
}

#[test]
fn 원본_정적_38사례_tcp_전체_바이트_일치() {
    let (server, base, cases) = fixture();
    let server = Arc::new(server);
    for case in &cases {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(![8734, 8735].contains(&port));
        let server = Arc::clone(&server);
        let worker = std::thread::spawn(move || {
            serve_connection(&server, listener.accept().unwrap().0).unwrap();
        });
        let req = request(case, port);
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(stream, "{} {} HTTP/1.1\r\n", req.method, req.target).unwrap();
        for (k, v) in req.headers {
            write!(stream, "{k}: {v}\r\n").unwrap();
        }
        stream.write_all(b"\r\n").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut actual = vec![];
        stream.read_to_end(&mut actual).unwrap();
        worker.join().unwrap();
        let expected =
            std::fs::read(base.join("run-1").join(case["wire_file"].as_str().unwrap())).unwrap();
        assert_eq!(actual, expected, "원본 TCP 응답 불일치: {}", case["name"]);
    }
}

struct Service;
impl ServiceRoutes for Service {
    fn handle(&self, _r: &Request, path: &str, _q: &str, _p: u16) -> Option<(u16, Value)> {
        (path == "/index.html").then(|| (200, json!({"원천":"API"})))
    }
}

#[test]
fn 정적_루트는_선택적이며_api와_컨트롤이_우선한다() {
    let (server, _, cases) = fixture();
    let req = request(&cases[1], 18421);
    assert_eq!(
        OfflineServer::new("test").handle(req.clone(), 18421).status,
        404
    );
    let server = server.with_service(Arc::new(Service));
    assert_eq!(
        server.handle(req.clone(), 18421).body,
        "{\"원천\": \"API\"}".as_bytes()
    );
    let mut req = req;
    req.target = "/api/control/tabs".into();
    req.headers.push(("X-Chart-Control".into(), "1".into()));
    assert_eq!(server.handle(req.clone(), 18421).body, br#"{"tabs": []}"#);
    req.target = "/obs-model.js".into();
    assert_eq!(server.handle(req.clone(), 18421).status, 200);
    req.target = "/api/not-connected".into();
    assert_eq!(server.handle(req, 18421).status, 404);
}
