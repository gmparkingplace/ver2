//! 추가 정책과 실제 대기 경계. 모든 전송은 메모리나 임시 루프백 서버다.
use chart_toss::transport::{HttpRequest, HttpResponse, HttpTransport};
use chart_toss::{ManualClock, RetryPolicy, SystemClock, TossClient};
use serde_json::json;
use std::sync::{Arc, Mutex};
struct Sequence(Mutex<std::collections::VecDeque<HttpResponse>>);
impl HttpTransport for Sequence {
    fn execute(&self, _: &HttpRequest) -> Result<HttpResponse, &'static str> {
        self.0
            .lock()
            .map_err(|_| "network-or-timeout")?
            .pop_front()
            .ok_or("network-or-timeout")
    }
}
fn response(status: u16) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![],
        body: r#"{"result":{"정상":true}}"#.as_bytes().to_vec(),
    }
}

#[test]
fn 명시적_재시도만_백오프를_기다린다() {
    let clock = Arc::new(ManualClock::new(100.0, 1796083200.0));
    let transport = Arc::new(Sequence(Mutex::new([response(503), response(200)].into())));
    let client = TossClient::new(
        "http://127.0.0.1:12345",
        transport.clone(),
        clock.clone(),
        TossClient::bearer("합성".into()),
        Arc::new(|| 0.25),
    )
    .unwrap();
    let value = client
        .get_with_retry("/api/v1/candles", &[], RetryPolicy::default())
        .unwrap();
    assert_eq!(value, json!({"정상":true}));
    assert_eq!(clock.waits(), vec![5.0]);
    assert!(transport.0.lock().unwrap().is_empty());
}

#[test]
fn 재시도_최대횟수와_대기예산을_지킨다() {
    let clock = Arc::new(ManualClock::new(100.0, 1796083200.0));
    let transport = Arc::new(Sequence(Mutex::new(
        [response(503), response(503), response(200)].into(),
    )));
    let client = TossClient::new(
        "http://127.0.0.1:12345",
        transport.clone(),
        clock.clone(),
        TossClient::bearer("합성".into()),
        Arc::new(|| 0.25),
    )
    .unwrap();
    let error = client
        .get_with_retry(
            "/api/v1/candles",
            &[],
            RetryPolicy {
                max_attempts: 2,
                max_wait_seconds: 60.0,
            },
        )
        .unwrap_err();
    assert_eq!(error.status, 503);
    assert_eq!(clock.waits(), vec![5.0]);
    assert_eq!(transport.0.lock().unwrap().len(), 1);
}

#[test]
fn 최근_30봉_병합과_전체교체는_구별한다() {
    let old: Vec<_> = (0..50)
        .map(|index| json!({"t":format!("{index:03}"),"close":100}))
        .collect();
    let fresh = vec![
        json!({"t":"000","close":1}),
        json!({"t":"049","close":2}),
        json!({"t":"050","close":3}),
    ];
    let merged = chart_toss::collection::merge_daily(&old, &fresh, false);
    assert_eq!(merged.len(), 51);
    assert_eq!(merged[0]["close"], 100);
    assert_eq!(merged[49]["close"], 2);
    assert_eq!(
        chart_toss::collection::merge_daily(&old, &fresh, true),
        fresh
    );
}

#[test]
fn 실대기_경계_한번_측정한다() {
    let clock = Arc::new(SystemClock::default());
    let transport = Arc::new(Sequence(Mutex::new([response(200)].into())));
    let client = TossClient::new(
        "http://127.0.0.1:12345",
        transport,
        clock,
        TossClient::bearer("합성".into()),
        Arc::new(|| 0.25),
    )
    .unwrap();
    let start = std::time::Instant::now();
    client.get("/api/v1/candles", &[]).unwrap();
    let elapsed = start.elapsed().as_secs_f64();
    println!("실대기_요청초=0.25 실대기_관측초={elapsed:.9}");
    assert!(
        client.diagnostics()["last_call"].as_f64().unwrap() >= 0.25,
        "실제 호출이 0.25초 경계보다 빠름: {elapsed}"
    );
}

#[test]
fn 금지포트와_외부주소를_거절한다() {
    assert_eq!(
        chart_toss::transport::validate_url("http://127.0.0.1:8734", true, false),
        Err("endpoint-not-enabled")
    );
    assert_eq!(
        chart_toss::transport::validate_url("http://127.0.0.1:8735", true, false),
        Err("endpoint-not-enabled")
    );
    assert_eq!(
        chart_toss::transport::validate_url("https://openapi.tossinvest.com", true, false),
        Err("endpoint-not-enabled")
    );
}
