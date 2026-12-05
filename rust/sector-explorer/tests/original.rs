use chart_sector_explorer::{
    Context, Engine, EngineError, Explorer, NativeEngine, Request, Source,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Saved {
    rows: BTreeMap<String, Value>,
    reads: usize,
    stamp: u64,
}
impl Source for Saved {
    fn rows(
        &mut self,
        codes: &[String],
        provider: &str,
        _: &Context,
    ) -> Result<Vec<Value>, String> {
        self.reads += 1;
        Ok(codes.iter().filter_map(|c| if provider=="yfinance" {self.rows.get(c).cloned()} else {Some(json!({"symbol":c,"status":"unsupported","expectedDate":null,"reason":"unsupported-provider-mode","frame":null}))}).collect())
    }
    fn publication_stamp(&mut self, _: &[String]) -> Option<Value> {
        Some(json!(self.stamp))
    }
}
struct Failing {
    mode: String,
}
impl Engine for Failing {
    fn identity(&self) -> Value {
        json!(["test-native", self.mode])
    }
    fn run(&mut self, request: &Value) -> Result<Value, EngineError> {
        if self.mode == "engine-error"
            || (self.mode == "partial-engine" && !request["bars"]["ITA"].is_null())
        {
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
fn original() -> Value {
    serde_json::from_str(include_str!("../verification/original.json")).unwrap()
}
fn context(case: &Value) -> Context {
    Context {
        now: case["context"]["now"].as_str().unwrap().parse().unwrap(),
        as_of: case["context"]["asOf"].as_str().map(str::to_string),
        sessions: case["context"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect(),
        session: case["context"]["session"].clone(),
    }
}
fn saved(case: &Value) -> Saved {
    Saved {
        rows: case["rows"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        reads: 0,
        stamp: 0,
    }
}
#[test]
fn fixed_original_twenty_one_cases_full_objects_and_bytes() {
    let original = original();
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    for case in original["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let context = context(case);
        let page_catalog = if name.starts_with("page-") {
            Some(
                chart_sector_catalog::load(Some(std::path::Path::new(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/verification/page-catalog.json"
                ))))
                .unwrap(),
            )
        } else {
            None
        };
        let catalog = page_catalog.as_ref().unwrap_or(&catalog);
        let mut service = Explorer::new(saved(case), Failing { mode: name.into() });
        let actual = match case["mode"].as_str().unwrap() {
            "catalog" => service.catalog(catalog).unwrap(),
            "overview" => service
                .overview(catalog, case["provider"].as_str().unwrap(), &context)
                .unwrap(),
            _ => service
                .node(
                    case["node"].as_str().unwrap(),
                    case["page"].as_u64().unwrap() as usize,
                    catalog,
                    case["provider"].as_str().unwrap(),
                    &context,
                )
                .unwrap(),
        };
        assert_eq!(actual, case["value"], "{name}");
        let request = match case["mode"].as_str().unwrap() {
            "catalog" => Request::Catalog,
            "overview" => Request::Overview,
            _ => Request::Node {
                id: case["node"].as_str().unwrap().into(),
                page: case["page"].as_u64().unwrap() as usize,
            },
        };
        let reply = service.reply(
            &request,
            catalog,
            case["provider"].as_str().unwrap(),
            &context,
        );
        assert_eq!(reply.status, 200, "{name}");
        assert_eq!(
            reply.body,
            case["body"].as_str().unwrap().as_bytes(),
            "{name} 전체 본문 원문"
        );
    }
}
#[test]
fn original_handler_error_status_headers_body() {
    let original = original();
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    let case = &original["cases"][2];
    let context = context(case);
    let mut service = Explorer::native(saved(case));
    for case in original["wireCases"].as_array().unwrap() {
        let reply = match chart_sector_explorer::parse_query(
            case["method"].as_str().unwrap(),
            case["target"].as_str().unwrap(),
        ) {
            Err(error) => chart_sector_explorer::Reply::error(&error),
            Ok(Some(request)) => service.reply(&request, &catalog, "yfinance", &context),
            Ok(None) => panic!("기록한 경로를 처리하지 않음"),
        };
        assert_eq!(reply.status, case["status"].as_u64().unwrap() as u16);
        assert_eq!(reply.body, case["body"].as_str().unwrap().as_bytes());
        assert_eq!(
            serde_json::to_value(reply.headers).unwrap(),
            case["headers"]
        );
    }
}
#[test]
fn original_engine_requests_direct_native_pairs() {
    let value = original();
    for pair in value["enginePairs"].as_array().unwrap() {
        let actual = NativeEngine.run(&pair["request"]).unwrap();
        assert_eq!(actual, pair["value"]);
    }
}
#[test]
fn actual_reply_bytes_and_server_clock_reuse() {
    let original = original();
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    for name in [
        "complete-node",
        "complete-eleven",
        "ita-empty",
        "missing-node",
        "missing-overview",
    ] {
        let case = original["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == name)
            .unwrap();
        let mut context = context(case);
        let mut service = Explorer::native(saved(case));
        let request = if case["mode"] == "overview" {
            Request::Overview
        } else {
            Request::Node {
                id: case["node"].as_str().unwrap().into(),
                page: 0,
            }
        };
        let reply = service.reply(&request, &catalog, "yfinance", &context);
        assert_eq!(reply.status, 200, "{name}");
        assert_eq!(
            String::from_utf8(reply.body).unwrap(),
            case["body"].as_str().unwrap(),
            "{name} 원문"
        );
        context.now += chrono::TimeDelta::microseconds(1);
        let later = service.reply(&request, &catalog, "yfinance", &context);
        assert_eq!(service.source.reads, 1, "{name} 완료 응답 재사용");
        let direct = match &request {
            Request::Overview => service.overview(&catalog, "yfinance", &context).unwrap(),
            Request::Node { id, page } => service
                .node(id, *page, &catalog, "yfinance", &context)
                .unwrap(),
            _ => unreachable!(),
        };
        let later: Value = serde_json::from_slice(&later.body).unwrap();
        // 합성 Source는 장 상태 열람 시각을 조립하지 않는다. 실제 어댑터와 같은 동작으로 갱신한다.
        let mut expected = direct;
        if expected["mode"] == "node" {
            if !expected["etf"]["reviewFrame"].is_null() {
                expected["etf"]["reviewFrame"]["marketSession"]["checkedAt"] =
                    json!(context.checked_at());
            }
            for row in expected["rows"].as_array_mut().unwrap() {
                if !row["frame"].is_null() {
                    row["frame"]["marketSession"]["checkedAt"] = json!(context.checked_at());
                }
            }
        }
        assert_eq!(later, expected, "{name} 재사용 전체 객체");
    }
}
