use chart_sector_explorer::{v1, Context, Engine, EngineError, NativeEngine, Source};
use serde_json::{json, Value};

struct Saved(Value);
impl Source for Saved {
    fn rows(
        &mut self,
        codes: &[String],
        provider: &str,
        _: &Context,
    ) -> Result<Vec<Value>, String> {
        if provider == "broken" {
            return Err("합성 읽기 오류".into());
        }
        Ok(codes
            .iter()
            .filter_map(|c| self.0.get(c).cloned())
            .collect())
    }
    fn publication_stamp(&mut self, _: &[String]) -> Option<Value> {
        None
    }
}
struct RecordedEngine {
    mode: String,
    requests: Vec<Value>,
}
impl Engine for RecordedEngine {
    fn identity(&self) -> Value {
        json!("합성 엔진")
    }
    fn run(&mut self, request: &Value) -> Result<Value, EngineError> {
        self.requests.push(request.clone());
        let mut value = NativeEngine.run(request)?;
        match self.mode.as_str() {
            "timeout" | "output-over" | "two-lines" | "duplicate" | "bad-envelope" | "nonzero" => {
                return Err(EngineError {
                    status: "error".into(),
                    reason: "engine-execution-failed".into(),
                    http_status: None,
                })
            }
            "bad-observation" => value["sectors"][0]["aboveMa"] = json!(1),
            "extra-observation" => {
                value["sectors"][0]["unvalidated"] = json!({"keep":"추가"});
                value["focus"] = json!(["XLK"]);
            }
            _ => {}
        }
        Ok(value)
    }
}
fn recorded() -> Value {
    serde_json::from_str(include_str!("../verification/v1-original.json")).unwrap()
}
fn context(case: &Value) -> Context {
    let c = &case["context"];
    Context {
        now: c["now"].as_str().unwrap().parse().unwrap(),
        as_of: c["asOf"].as_str().map(str::to_string),
        sessions: c["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().into())
            .collect(),
        session: c["session"].clone(),
    }
}
#[test]
fn original_v1_thirty_nine_full_objects_body_order_and_requests() {
    let original = recorded();
    let v2 = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    for case in original["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let ctx = context(case);
        let catalog = v1::catalog(
            case["feature"].as_bool().unwrap(),
            if name == "v2-valid-projection" {
                Some(&v2)
            } else {
                None
            },
            case["catalogText"].as_str().unwrap().as_bytes(),
        )
        .unwrap();
        let mut source = Saved(case["rows"].clone());
        let mut engine = RecordedEngine {
            mode: case["engineMode"].as_str().unwrap().into(),
            requests: vec![],
        };
        let sector = case["sector"].as_str();
        let provider = case["provider"].as_str().unwrap();
        let output = v1::snapshot(&mut source, &mut engine, sector, &catalog, provider, &ctx);
        if !case["error"].is_null() {
            let error = output.unwrap_err();
            assert_eq!(
                json!({"status":error.status,"reason":error.reason}),
                case["error"],
                "{name}"
            );
        } else {
            assert_eq!(output.unwrap(), case["value"], "{name} 전체 객체");
            assert_eq!(
                engine.requests,
                case["requests"].as_array().unwrap().clone(),
                "{name} 계산 요청"
            );
            let reply = v1::reply(
                &mut source,
                &mut engine,
                &v1::Request {
                    sector: sector.map(str::to_string),
                },
                &catalog,
                provider,
                &ctx,
            );
            assert_eq!(reply.status, 200, "{name}");
            assert_eq!(
                String::from_utf8(reply.body).unwrap(),
                case["body"].as_str().unwrap(),
                "{name} 본문 키 순서·수치·공백"
            );
        }
    }
}
#[test]
fn original_v1_handler_paths_status_headers_and_body() {
    let original = recorded();
    let baseline = &original["cases"][0];
    let ctx = context(baseline);
    let catalog = v1::catalog(
        false,
        None,
        baseline["catalogText"].as_str().unwrap().as_bytes(),
    )
    .unwrap();
    for case in original["wireCases"].as_array().unwrap() {
        let reply = match v1::parse_query(
            case["method"].as_str().unwrap(),
            case["target"].as_str().unwrap(),
        ) {
            Err(error) => chart_sector_explorer::Reply::error(&error),
            Ok(Some(request)) => v1::reply(
                &mut Saved(baseline["rows"].clone()),
                &mut NativeEngine,
                &request,
                &catalog,
                "yfinance",
                &ctx,
            ),
            Ok(None) => {
                assert_eq!(case["handled"], false);
                continue;
            }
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
fn original_engine_output_protocol_and_validated_fields() {
    let original = recorded();
    let pair = &original["enginePairs"][0];
    let request = &pair["request"];
    let envelope = json!({"ok":true,"value":pair["value"]});
    let mut raw = serde_json::to_vec(&envelope).unwrap();
    raw.push(b'\n');
    assert_eq!(
        v1::parse_output(&raw, true, request).unwrap(),
        pair["value"]
    );
    // 마지막 개행 뒤 공백은 두 번째 행이다. 같은 한 행 안에 채워야 한다.
    let mut exact = raw[..raw.len() - 1].to_vec();
    exact.resize(v1::MAX_OUTPUT - 1, b' ');
    exact.push(b'\n');
    assert!(v1::parse_output(&exact, true, request).is_ok());
    exact.push(b' ');
    assert!(v1::parse_output(&exact, true, request).is_err());
    for bad in [
        b"".as_slice(),
        b"{}\n{}\n",
        b"{\"ok\":true,\"ok\":true,\"value\":{}}\n",
        b"{\"ok\":true,\"value\":{},\"extra\":0}",
    ] {
        assert!(v1::parse_output(bad, true, request).is_err());
    }
    assert!(v1::parse_output(&raw, false, request).is_err());
    for pair in original["enginePairs"].as_array().unwrap() {
        if pair["value"].is_null() {
            continue;
        }
        let native = NativeEngine.run(&pair["request"]).unwrap();
        let raw = serde_json::to_vec(&json!({"ok":true,"value":native})).unwrap();
        assert!(v1::parse_output(&raw, true, &pair["request"]).is_ok());
    }
    let mut value = pair["value"].clone();
    value["sectors"][0]["aboveMa"] = json!(1);
    assert!(v1::parse_output(
        &serde_json::to_vec(&json!({"ok":true,"value":value})).unwrap(),
        true,
        request
    )
    .is_err());
}
