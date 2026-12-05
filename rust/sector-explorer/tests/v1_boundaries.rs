use chart_sector_explorer::{v1, *};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
struct Saved(Value, AtomicUsize);
impl SharedSource for Saved {
    fn rows(&self, codes: &[String], _: &str, _: &Context) -> Result<Vec<Value>, String> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(codes
            .iter()
            .filter_map(|s| self.0.get(s).cloned())
            .collect())
    }
    fn publication_stamp(&self, _: &[String]) -> Option<Value> {
        Some(json!("고정"))
    }
}
struct Tick(Arc<AtomicU64>);
impl EngineClock for Tick {
    fn seconds(&self) -> f64 {
        self.0.load(Ordering::SeqCst) as f64 / 1_000_000.0
    }
}
struct Gate {
    pause: AtomicBool,
    count: AtomicUsize,
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl SharedEngine for Gate {
    fn identity(&self) -> Value {
        json!("합성 경합")
    }
    fn run(&self, request: &Value) -> Result<Value, EngineError> {
        self.count.fetch_add(1, Ordering::SeqCst);
        if self.pause.swap(false, Ordering::SeqCst) {
            self.entered.send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
        }
        Engine::run(&mut NativeEngine, request)
    }
}
fn setup() -> (
    Value,
    Context,
    Arc<chart_sector_catalog::Catalog>,
    Vec<Value>,
) {
    let original: Value =
        serde_json::from_str(include_str!("../verification/v1-original.json")).unwrap();
    let case = original["cases"][1].clone();
    let c = &case["context"];
    let ctx = Context {
        now: c["now"].as_str().unwrap().parse().unwrap(),
        as_of: c["asOf"].as_str().map(str::to_string),
        sessions: c["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect(),
        session: json!({"state":"closed"}),
    };
    let v2 = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    let v1 = v1::catalog(
        false,
        None,
        case["catalogText"].as_str().unwrap().as_bytes(),
    )
    .unwrap();
    (case, ctx, v2, v1)
}
#[test]
fn both_generations_share_thirty_sixty_budget_but_v1_never_caches() {
    let (case, ctx, v2, v1) = setup();
    let tick = Arc::new(AtomicU64::new(0));
    let service = SharedExplorer::new(
        Saved(case["rows"].clone(), AtomicUsize::new(0)),
        ConcurrentEngine::with_clock(NativeEngine, Tick(tick.clone())),
    );
    let request = v1::Request {
        sector: Some("XLK".into()),
    };
    for i in 0..30 {
        service.clear().unwrap();
        let value = if i % 2 == 0 {
            service
                .v1_snapshot(Some("XLK"), &v1, "yfinance", &ctx)
                .unwrap()
        } else {
            service
                .node("sector-xlk", 0, &v2, "yfinance", &ctx)
                .unwrap()
        };
        assert_eq!(value["engineStatus"], "ready", "{i}");
    }
    for micros in [0, 59_999_999] {
        tick.store(micros, Ordering::SeqCst);
        service.clear().unwrap();
        let replies = [
            service.v1_reply(&request, &v1, "yfinance", &ctx),
            service.reply(
                &Request::Node {
                    id: "sector-xlk".into(),
                    page: 0,
                },
                &v2,
                "yfinance",
                &ctx,
            ),
        ];
        for reply in replies {
            assert_eq!(reply.status, 429);
            assert_eq!(
                serde_json::from_slice::<Value>(&reply.body).unwrap()["kind"],
                "sector-engine-rate-limit"
            );
            assert!(reply.headers.contains(&("Retry-After".into(), "3".into())));
        }
    }
    tick.store(60_000_000, Ordering::SeqCst);
    assert_eq!(
        service
            .v1_snapshot(Some("XLK"), &v1, "yfinance", &ctx)
            .unwrap()["engineStatus"],
        "ready"
    );
    for _ in 1..30 {
        assert_eq!(
            service.v1_reply(&request, &v1, "yfinance", &ctx).status,
            200
        );
    }
    assert_eq!(
        service.v1_reply(&request, &v1, "yfinance", &ctx).status,
        429,
        "v1 반복은 매번 예산을 쓴다"
    );
}
#[test]
fn cross_generation_slot_is_nonblocking_in_both_directions() {
    let (case, ctx, v2, v1) = setup();
    let (tx, rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let service = SharedExplorer::new(
        Saved(case["rows"].clone(), AtomicUsize::new(0)),
        ConcurrentEngine::new(Gate {
            pause: AtomicBool::new(false),
            count: AtomicUsize::new(0),
            entered: tx,
            release: Mutex::new(release_rx),
        }),
    );
    let req = v1::Request {
        sector: Some("XLK".into()),
    };
    for owner_v1 in [true, false] {
        service.clear().unwrap();
        service.engine.inner.pause.store(true, Ordering::SeqCst);
        std::thread::scope(|scope| {
            let owner = scope.spawn(|| {
                if owner_v1 {
                    service.v1_reply(&req, &v1, "yfinance", &ctx)
                } else {
                    service.reply(
                        &Request::Node {
                            id: "sector-xlk".into(),
                            page: 0,
                        },
                        &v2,
                        "yfinance",
                        &ctx,
                    )
                }
            });
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            let (result_tx, result_rx) = mpsc::channel();
            let (service, v2, v1, req, ctx) = (&service, &v2, &v1, &req, &ctx);
            scope.spawn(move || {
                let result = if owner_v1 {
                    service.reply(
                        &Request::Node {
                            id: "sector-xlk".into(),
                            page: 0,
                        },
                        v2,
                        "yfinance",
                        ctx,
                    )
                } else {
                    service.v1_reply(req, v1, "yfinance", ctx)
                };
                result_tx.send(result).unwrap();
            });
            let busy = result_rx.recv_timeout(Duration::from_secs(5));
            release_tx.send(()).unwrap();
            let busy = busy.unwrap();
            assert_eq!(busy.status, 429);
            assert_eq!(
                serde_json::from_slice::<Value>(&busy.body).unwrap()["kind"],
                "sector-engine-busy"
            );
            assert!(busy.headers.contains(&("Retry-After".into(), "3".into())));
            assert_eq!(owner.join().unwrap().status, 200);
        });
    }
    assert_eq!(service.engine.inner.count.load(Ordering::SeqCst), 2);
}
#[test]
fn v1_oversized_input_keeps_all_rows_without_v2_bundle_recovery() {
    let (case, ctx, _, mut catalog) = setup();
    let mut rows = case["rows"].clone();
    let template = rows["AEHR"].clone();
    let mut assets = vec![];
    let mut codes = vec![];
    for i in 0..200 {
        let code = format!("SYN{i}");
        let mut row = template.clone();
        row["symbol"] = json!(code);
        row["frame"]["symbol"] = json!(code);
        for (i, bar) in row["frame"]["candles"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            let price = 1234567890.1234567 + i as f64;
            bar["open"] = json!(price);
            bar["high"] = json!(price + 2.0);
            bar["low"] = json!(price - 1.0);
            bar["close"] = json!(price + 0.4);
            bar["volume"] = json!(987654321);
        }
        rows[&code] = row;
        assets.push(json!({"symbol":code,"name":"합성","kind":"stock","group":"합성"}));
        codes.push(code);
    }
    catalog[0]["groups"] = json!([{"name":"합성","symbols":codes}]);
    catalog[0]["assets"] = json!(assets);
    let source = Saved(rows, AtomicUsize::new(0));
    let service = SharedExplorer::native(source);
    let value = service
        .v1_snapshot(Some("XLK"), &catalog, "yfinance", &ctx)
        .unwrap();
    assert_eq!(value["engineStatus"], "error");
    assert_eq!(value["engineReason"], "engine-input-too-large");
    assert_eq!(value["rows"].as_array().unwrap().len(), 200);
    assert_eq!(
        value["rows"][0]["frame"]["candles"]
            .as_array()
            .unwrap()
            .len(),
        100,
        "엔진 상한과 응답 전체 이력은 별개다"
    );
    assert!(
        value.get("bundleReason").is_none(),
        "v2만의 참여도 격리 경로를 섞지 않는다"
    );
}
#[test]
fn recovery_parser_is_sector_local_and_preserves_v1_looseness() {
    let (case, _, _, _) = setup();
    let mut raw: Value = serde_json::from_str(case["catalogText"].as_str().unwrap()).unwrap();
    raw["version"] = json!(true);
    raw["sectors"][0]["name"] = json!("");
    raw["sectors"][0]["groups"][0]["members"][0]["symbol"] = json!("IWM");
    let output = v1::catalog(true, None, &serde_json::to_vec(&raw).unwrap()).unwrap();
    assert_eq!(output.len(), 11);
    assert_eq!(output[0]["name"], "기술");
    assert_eq!(output[0]["catalogReason"], "invalid-sector-groups");
    assert!(output[6]["assets"]
        .as_array()
        .is_some_and(|v| !v.is_empty()));
    // Python casefold: 일반 소문자 변환만 하면 서로 다르게 보이는 그룹이다.
    raw["sectors"][0]["groups"] = json!([{"name":"Straße","members":[{"symbol":"ONE","name":"하나"}]},{"name":"STRASSE","members":[{"symbol":"TWO","name":"둘"}]}]);
    assert_eq!(
        v1::catalog(false, None, &serde_json::to_vec(&raw).unwrap()).unwrap()[0]["catalogReason"],
        "invalid-sector-groups"
    );
    assert!(v1::catalog(false, None, b"{\"version\":1,\"version\":1}").is_err());
    assert!(v1::catalog(false, None, &vec![b' '; 256 * 1024 + 1]).is_err());
    assert_eq!(v1::member_history_limit(0), 400);
    assert_eq!(v1::member_history_limit(200), 81);
    assert_eq!(v1::member_history_limit(usize::MAX), 64);
}
