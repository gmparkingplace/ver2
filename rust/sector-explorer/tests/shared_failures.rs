use chart_sector_explorer::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Source(std::sync::OnceLock<Value>);
impl SharedSource for Source {
    fn rows(&self, codes: &[String], _: &str, _: &Context) -> Result<Vec<Value>, String> {
        let fixture = self.0.get_or_init(|| {
            serde_json::from_str(include_str!("../verification/original.json")).unwrap()
        });
        let case = fixture["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "complete-node")
            .unwrap();
        Ok(codes
            .iter()
            .map(|code| case["rows"][code].clone())
            .collect())
    }
    fn publication_stamp(&self, _: &[String]) -> Option<Value> {
        Some(json!(0))
    }
}
struct Failure(AtomicUsize);
impl SharedEngine for Failure {
    fn identity(&self) -> Value {
        json!("failure")
    }
    fn run(&self, _: &Value) -> Result<Value, EngineError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(EngineError {
            status: "error".into(),
            reason: "engine-execution-failed".into(),
            http_status: None,
        })
    }
}
struct Clock;
impl EngineClock for Clock {
    fn seconds(&self) -> f64 {
        0.0
    }
}
#[test]
fn errors_are_not_cached_and_clear_does_not_reset_budget() {
    let service = SharedExplorer::new(
        Source(std::sync::OnceLock::new()),
        ConcurrentEngine::with_clock(Failure(AtomicUsize::new(0)), Clock),
    );
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    let fixture: Value =
        serde_json::from_str(include_str!("../verification/original.json")).unwrap();
    let case = fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "complete-node")
        .unwrap();
    let context = Context {
        now: case["context"]["now"].as_str().unwrap().parse().unwrap(),
        as_of: case["context"]["asOf"].as_str().map(str::to_string),
        sessions: case["context"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect(),
        session: case["context"]["session"].clone(),
    };
    let request = Request::Node {
        id: "sector-xlk".into(),
        page: 0,
    };
    for _ in 0..30 {
        let reply = service.reply(&request, &catalog, "yfinance", &context);
        assert_eq!(reply.status, 200);
        assert_eq!(
            serde_json::from_slice::<Value>(&reply.body).unwrap()["engineReason"],
            "engine-execution-failed"
        );
    }
    assert_eq!(service.engine.inner.0.load(Ordering::SeqCst), 30);
    service.clear().unwrap();
    let reply = service.reply(&request, &catalog, "yfinance", &context);
    assert_eq!(reply.status, 429);
    assert_eq!(
        serde_json::from_slice::<Value>(&reply.body).unwrap()["kind"],
        "sector-engine-rate-limit"
    );
    assert_eq!(service.engine.inner.0.load(Ordering::SeqCst), 30);
}
