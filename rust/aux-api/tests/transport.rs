//! 실제 앱 대신 소유한 루프백 포트 0에서 ServiceRoutes 전송 접점만 확인한다.
use chart_aux_api::{AuxApi, BacktestError, Clock};
use chart_offline_server::{OfflineServer, Runtime};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
struct Fixed;
impl Runtime for Fixed {
    fn now(&self) -> f64 {
        1788742800.0
    }
    fn command_id(&self) -> std::io::Result<String> {
        Ok("synthetic".into())
    }
}
#[test]
fn 포트0_서비스_스냅샷_왕복() {
    let clock: Clock = Arc::new(|| 1788742800.0);
    let aux = Arc::new(AuxApi::new(
        clock,
        Arc::new(|_| Err(BacktestError::new("합성 조회 없음"))),
        "token".into(),
        Arc::new(|| false),
        Arc::new(|| false),
        Arc::new(|| panic!("꺼진 모니터 저장소 생성 금지")),
        200,
    ));
    let server =
        Arc::new(OfflineServer::with_runtime("synthetic", Arc::new(Fixed)).with_service(aux));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let worker = std::thread::spawn(move || server.serve(listener, worker_stop).unwrap());
    let exchange = |method: &str, path: &str, body: &str| {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.0\r\nHost: {addr}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    };
    let body = r#"{"contract":"momentum-v1","ticker":"AAPL","timeframe":"D","as_of":"2026-09-07T01:00:00Z","price":{"value":100.0},"verdict":{"code":"wait","ruleVersion":"synthetic"}}"#;
    let saved = exchange("POST", "/api/signal-snapshot", body);
    assert!(saved.starts_with("HTTP/1.0 200 "));
    assert_eq!(
        saved.split_once("\r\n\r\n").unwrap().1,
        r#"{"ok": true, "savedAt": "2026-09-07T01:00:00Z"}"#
    );
    let loaded = exchange("GET", "/api/signal-snapshot?code=AAPL", "");
    let (headers, body) = loaded.split_once("\r\n\r\n").unwrap();
    assert!(headers.contains(&format!("Content-Length: {}", body.len())));
    assert!(body.contains("\"price\": {\"value\": 100.0}"));
    assert!(body.ends_with("\"savedAt\": \"2026-09-07T01:00:00Z\"}"));
    let disabled = exchange("GET", "/api/monitor/status", "");
    assert!(disabled.starts_with("HTTP/1.0 503 "));
    stop.store(true, Ordering::Release);
    worker.join().unwrap();
}
