use chart_diagnostics::*;
use chart_json_compat::{dumps, Layout};
use chart_offline_server::{Request, ServiceReply, ServiceRoutes};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct FixedClock(Mutex<f64>);
impl Clock for FixedClock {
    fn monotonic(&self) -> f64 {
        *self.0.lock().unwrap()
    }
    fn utc_now(&self) -> String {
        "2026-12-04T00:00:00+00:00".into()
    }
}
impl FixedClock {
    fn set(&self, n: f64) {
        *self.0.lock().unwrap() = n;
    }
    fn tick(&self, n: f64) {
        *self.0.lock().unwrap() += n;
    }
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}
fn n(v: &Value) -> f64 {
    v.as_f64().unwrap()
}
fn request_metrics(actions: &Value) -> Value {
    let clock = FixedClock::default();
    clock.set(100.0);
    let metric = RequestMetrics::new();
    let mut snapshots = vec![];
    let mut last = 0.0;
    for action in actions.as_array().unwrap() {
        match s(&action[0]) {
            "start" => last = metric.start(s(&action[1]), &clock),
            "tick" => clock.tick(n(&action[1])),
            "finish" => {
                let started = if action[2].as_str() == Some("last") {
                    last
                } else {
                    n(&action[2])
                };
                if let Err(error) = metric.finish(
                    s(&action[1]),
                    started,
                    action[3].as_i64(),
                    action[4].as_str(),
                    action[5].as_bool().unwrap(),
                    &clock,
                ) {
                    snapshots.push(json!({"error":error}));
                }
            }
            "snapshot" => snapshots.push(metric.snapshot()),
            other => panic!("미지 행동 {other}"),
        }
    }
    snapshots.push(metric.snapshot());
    json!(snapshots)
}
fn perf(actions: &Value) -> Value {
    let clock = FixedClock::default();
    clock.set(100.0);
    let perf = PerfProbe::new();
    let mut snapshots = vec![];
    for action in actions.as_array().unwrap() {
        match s(&action[0]) {
            "record" => perf.record(
                s(&action[1]),
                action[2].clone(),
                action[3].as_bool().unwrap(),
            ),
            "reset" => perf.reset(),
            "span" => {
                let span = perf.span(s(&action[1]), s(&action[2]), &clock);
                clock.tick(n(&action[3]));
                span.finish(action[4].as_bool().unwrap());
            }
            "snapshot" => snapshots.push(perf.snapshot()),
            other => panic!("미지 행동 {other}"),
        }
    }
    snapshots.push(perf.snapshot());
    json!(snapshots)
}
struct FakeLive {
    input: Value,
    calls: usize,
}
impl LiveCheckIo for FakeLive {
    fn run(&mut self, command: &[String]) -> Result<CheckOutput, String> {
        assert_eq!(command.len(), 2);
        assert_eq!(command[0], "/격리/.venv/bin/python");
        self.calls += 1;
        let bad = matches!(self.input["mode"].as_str(), Some("failed" | "unicode-tail"))
            && self.calls == 2;
        Ok(CheckOutput {
            return_code: if bad { 7 } else { 0 },
            stdout: if bad {
                if self.input["mode"] == "unicode-tail" {
                    "한글🙂".repeat(600)
                } else {
                    "합성 출력\n".into()
                }
            } else {
                String::new()
            },
            stderr: if bad {
                "합성 오류".into()
            } else {
                String::new()
            },
        })
    }
    fn pine_text(&mut self) -> Result<String, String> {
        Ok(s(&self.input["pine"]).into())
    }
    fn indicators(&mut self, _experiment: &str, _file: &str) -> Result<Vec<IndicatorRow>, String> {
        Ok(self.input["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| IndicatorRow {
                date: s(&row["date"]).into(),
                close: dumps(&row["close"], Layout::Body).unwrap(),
                signals: [
                    s(&row["sigA"]).into(),
                    s(&row["sigB"]).into(),
                    s(&row["sigC"]).into(),
                ],
            })
            .collect())
    }
}
fn live(input: &Value) -> Value {
    let mut fake = FakeLive {
        input: input.clone(),
        calls: 0,
    };
    let result = LiveCheck {
        python: "/격리/.venv/bin/python".into(),
        today: "2026-12-04".into(),
    }
    .run(&mut fake)
    .unwrap();
    json!({"stdout":result.stdout,"report":result.report,"exitCode":result.exit_code,"failures":result.failures,"error":result.error})
}
fn route_sequence(input: &Value) -> Value {
    let clock = Arc::new(FixedClock::default());
    clock.set(100.0);
    let service = DiagnosticRoutes {
        api: Arc::new(RequestMetrics::new()),
        toss: Arc::new(RequestMetrics::new()),
        perf: Arc::new(PerfProbe::new()),
        clock,
        collection_enabled: input["enabled"].as_bool().unwrap(),
        collection: None,
    };
    let request = Request {
        method: "GET".into(),
        target: String::new(),
        headers: vec![],
        body: vec![],
        peer_ip: "127.0.0.1".parse().unwrap(),
    };
    let mut responses = vec![];
    for path in input["paths"].as_array().unwrap() {
        let query = format!("code={}", s(&path[1]));
        let target = format!("/api/{}", s(&path[0]));
        match service.response(&request, &target, &query, 0).unwrap() {
            ServiceReply::Api(status, value) => {
                responses.push(json!({"status":status,"body":dumps(&value,Layout::Body).unwrap()}))
            }
            _ => panic!("API 응답 필요"),
        }
    }
    json!(responses)
}
fn route(enabled: bool) -> Value {
    let clock = Arc::new(FixedClock::default());
    clock.set(100.0);
    let service = DiagnosticRoutes {
        api: Arc::new(RequestMetrics::new()),
        toss: Arc::new(RequestMetrics::new()),
        perf: Arc::new(PerfProbe::new()),
        clock,
        collection_enabled: enabled,
        collection: None,
    };
    let request = Request {
        method: "GET".into(),
        target: "/api/diagnostics".into(),
        headers: vec![],
        body: vec![],
        peer_ip: "127.0.0.1".parse().unwrap(),
    };
    match service
        .response(&request, "/api/diagnostics", "", 0)
        .unwrap()
    {
        ServiceReply::Api(200, value) => value,
        _ => panic!("API 응답 필요"),
    }
}
#[test]
fn 원본_두번_전체반환_바이트대조() {
    let a = include_str!("../verification/original-1.jsonl");
    assert_eq!(a, include_str!("../verification/original-2.jsonl"));
    let mut count = 0;
    for (index, line) in a.lines().enumerate() {
        let row: Value = serde_json::from_str(line).unwrap();
        let input = &row["input"];
        let actual = match s(&row["kind"]) {
            "related" => related(s(input)),
            "metrics" => request_metrics(input),
            "perf" => perf(input),
            "live" => live(input),
            "diagnostics" => diagnostics(
                &RequestMetrics::new(),
                &RequestMetrics::new(),
                &PerfProbe::new(),
                input.as_bool().unwrap(),
                None,
            ),
            "diagnostics-pending" => route(input.as_bool().unwrap()),
            "route-sequence" => route_sequence(input),
            other => panic!("미지 사례 {other}"),
        };
        assert_eq!(
            dumps(&actual, Layout::Body).unwrap(),
            s(&row["expected"]),
            "사례 {}: {}",
            index + 1,
            s(&row["kind"])
        );
        count += 1;
    }
    assert_eq!(count, 135);
}
#[test]
fn 버킷_정확경계_원본응답과분리() {
    let metrics = RequestMetrics::new();
    let clock = FixedClock::default();
    for duration in [
        0.0, 9.99, 10.0, 49.99, 50.0, 99.99, 100.0, 499.99, 500.0, 999.99, 1000.0,
    ] {
        clock.set(0.0);
        let started = metrics.start("lookup", &clock);
        clock.set(duration / 1000.0);
        metrics
            .finish("lookup", started, Some(200), None, false, &clock)
            .unwrap();
    }
    assert_eq!(
        metrics.latency_buckets()["lookup"],
        LatencyBuckets([2, 2, 2, 2, 2, 1])
    );
    assert!(metrics.snapshot()["lookup"].get("buckets").is_none());
}
#[test]
fn 서비스라우트_한글공백_미처리경로() {
    let service = DiagnosticRoutes {
        api: Arc::new(RequestMetrics::new()),
        toss: Arc::new(RequestMetrics::new()),
        perf: Arc::new(PerfProbe::new()),
        clock: Arc::new(FixedClock::default()),
        collection_enabled: false,
        collection: None,
    };
    let mut request = Request {
        method: "GET".into(),
        target: String::new(),
        headers: vec![],
        body: vec![],
        peer_ip: "127.0.0.1".parse().unwrap(),
    };
    match service
        .response(
            &request,
            "/api/related",
            "code=&code=%EB%B9%84%ED%8A%B8%EC%BD%94%EC%9D%B8",
            0,
        )
        .unwrap()
    {
        ServiceReply::Api(200, value) => assert_eq!(value["symbol"], "BTC-USD"),
        _ => panic!("API 응답 필요"),
    };
    request.method = "POST".into();
    assert!(service.response(&request, "/api/related", "", 0).is_none());
    request.method = "GET".into();
    assert!(service.response(&request, "/api/other", "", 0).is_none());
}
