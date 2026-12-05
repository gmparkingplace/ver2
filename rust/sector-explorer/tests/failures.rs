use chart_sector_explorer::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
struct SourceRows {
    rows: BTreeMap<String, Value>,
    reads: usize,
    fail: bool,
}
impl Source for SourceRows {
    fn rows(&mut self, codes: &[String], _: &str, _: &Context) -> Result<Vec<Value>, String> {
        self.reads += 1;
        if self.fail {
            Err("read-failed".into())
        } else {
            Ok(codes
                .iter()
                .filter_map(|c| self.rows.get(c).cloned())
                .collect())
        }
    }
    fn publication_stamp(&mut self, _: &[String]) -> Option<Value> {
        Some(json!(0))
    }
}
struct Switch {
    fail: bool,
    calls: usize,
}
impl Engine for Switch {
    fn identity(&self) -> Value {
        json!("fixed")
    }
    fn run(&mut self, request: &Value) -> Result<Value, EngineError> {
        self.calls += 1;
        if self.fail {
            Err(EngineError {
                status: "error".into(),
                reason: "engine-execution-failed".into(),
                http_status: None,
            })
        } else {
            NativeEngine.run(request)
        }
    }
}
fn setup() -> (Explorer<SourceRows, Switch>, Context) {
    let fixture: Value =
        serde_json::from_str(include_str!("../verification/original.json")).unwrap();
    let case = &fixture["cases"][2];
    let context = Context {
        now: case["context"]["now"].as_str().unwrap().parse().unwrap(),
        as_of: Some("2026-12-02".into()),
        sessions: case["context"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect(),
        session: case["context"]["session"].clone(),
    };
    (
        Explorer::new(
            SourceRows {
                rows: case["rows"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                reads: 0,
                fail: false,
            },
            Switch {
                fail: false,
                calls: 0,
            },
        ),
        context,
    )
}
#[test]
fn errors_never_cached_and_missing_can_be_prepared_by_later_publication() {
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    let (mut service, context) = setup();
    let request = Request::Node {
        id: "sector-xlk".into(),
        page: 0,
    };
    service.engine.fail = true;
    for _ in 0..2 {
        let result = service.reply(&request, &catalog, "yfinance", &context);
        let value: Value = serde_json::from_slice(&result.body).unwrap();
        assert_eq!(value["members"]["evaluated"], Value::Null);
        assert_eq!(value["rows"][0]["status"], "ready");
    }
    assert_eq!(service.source.reads, 2);
    assert_eq!(service.engine.calls, 2);
    assert!(service.replies.is_empty());
    service.engine.fail = false;
    assert_eq!(
        service
            .reply(&request, &catalog, "yfinance", &context)
            .status,
        200
    );
    assert_eq!(service.engine.calls, 3);
    service.clear();
    service.source.fail = true;
    for _ in 0..2 {
        let reply = service.reply(&request, &catalog, "yfinance", &context);
        let value: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(value["rows"][0]["status"], "cache-error");
    }
    assert!(service.replies.is_empty());
}
#[test]
fn oversized_aggregate_keeps_etf_and_twenty_rows() {
    let mut catalog = (*chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap())
    .clone();
    let (mut service, context) = setup();
    let template = catalog.memberships[0].clone();
    let row = service.source.rows["AEHR"].clone();
    for index in 0..198 {
        let symbol = format!("SYN{index}");
        let mut member = template.clone();
        member.symbol = symbol.clone();
        member.name = format!("합성 {index}");
        catalog.memberships.push(member);
        let mut item = row.clone();
        item["symbol"] = json!(symbol);
        item["frame"]["symbol"] = json!(symbol);
        for (index, bar) in item["frame"]["candles"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            let price = 1234567890.1234567 + index as f64;
            bar["open"] = json!(price);
            bar["high"] = json!(price + 2.0);
            bar["low"] = json!(price - 1.0);
            bar["close"] = json!(price + 0.4);
            bar["volume"] = json!(987654321);
        }
        service.source.rows.insert(symbol, item);
    }
    let payload = service
        .node("sector-xlk", 0, &catalog, "yfinance", &context)
        .unwrap();
    assert_eq!(payload["bundleReason"], "bundle-input-too-large");
    assert_eq!(payload["members"]["evaluated"], Value::Null);
    assert_eq!(payload["etf"]["metricStatus"], "ready");
    assert_eq!(payload["rows"].as_array().unwrap().len(), 20);
    service.source.rows.remove("IWM");
    service.clear();
    let payload = service
        .node("sector-xlk", 0, &catalog, "yfinance", &context)
        .unwrap();
    assert_eq!(payload["engineStatus"], "not-needed");
    assert_eq!(payload["rows"].as_array().unwrap().len(), 20);
}
#[test]
fn busy_retry_after_and_unknown_or_page_errors() {
    struct Busy;
    impl Engine for Busy {
        fn identity(&self) -> Value {
            json!("busy")
        }
        fn run(&mut self, _: &Value) -> Result<Value, EngineError> {
            Err(EngineError {
                status: "error".into(),
                reason: "sector-engine-busy".into(),
                http_status: Some(429),
            })
        }
    }
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    let (service, context) = setup();
    let mut service = Explorer::new(service.source, Busy);
    let reply = service.reply(
        &Request::Node {
            id: "sector-xlk".into(),
            page: 0,
        },
        &catalog,
        "yfinance",
        &context,
    );
    assert_eq!(reply.status, 429);
    assert!(reply.headers.contains(&("Retry-After".into(), "3".into())));
    assert_eq!(
        service
            .node("sector-xlk", 1, &catalog, "yfinance", &context)
            .unwrap_err()
            .reason,
        "page-out-of-range"
    );
    assert_eq!(
        service
            .node("industry-unknown", 0, &catalog, "yfinance", &context)
            .unwrap_err()
            .status,
        404
    );
}
