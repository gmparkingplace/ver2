//! 합성 원본 두 실행의 전체 본문·저장값·생성 부작용을 허용오차 없이 대조한다.
use chart_aux_api::{AuxApi, BacktestError, Clock, Monitor, MONITOR_KEY};
use chart_market_store::{revision, MarketStore};
use chart_offline_server::{Request, ServiceRoutes};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
static IDS: AtomicU64 = AtomicU64::new(0);
struct Temp(std::path::PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "aux-rust-{}-{}",
            std::process::id(),
            IDS.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let intended = self.0.canonicalize().unwrap();
        assert!(
            intended.starts_with(std::env::temp_dir())
                && intended
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("aux-rust-")
        );
        std::fs::remove_dir_all(intended).unwrap();
    }
}
fn request(op: &Value) -> Request {
    let body = op["body"].as_str().unwrap().as_bytes().to_vec();
    let mut headers = vec![("Host".into(), "127.0.0.1:18735".into())];
    for (k, v) in op["headers"].as_object().unwrap() {
        headers.retain(|(old, _)| old != k);
        headers.push((k.clone(), v.as_str().unwrap().into()));
    }
    if !headers.iter().any(|(k, _)| k == "Content-Length") {
        headers.push(("Content-Length".into(), body.len().to_string()));
    }
    Request {
        method: op["method"].as_str().unwrap().into(),
        target: op["path"].as_str().unwrap().into(),
        headers,
        body,
        peer_ip: "127.0.0.1".parse().unwrap(),
    }
}
fn dispatch(api: &AuxApi, op: &Value) -> Value {
    let r = request(op);
    let (path, q) = r.target.split_once('?').unwrap_or((&r.target, ""));
    let Some((status, payload)) = api.route(&r, path, q, 18735) else {
        return json!({"unhandled":true});
    };
    let body = String::from_utf8(chart_aux_api::response_bytes(&payload).unwrap()).unwrap();
    json!({"status":status,"payload":payload,"body":body})
}
fn 동일(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            a == b
                || a.as_f64()
                    .zip(b.as_f64())
                    .is_some_and(|(a, b)| a.to_bits() == b.to_bits())
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| 동일(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| 동일(a, b)))
        }
        _ => a == b,
    }
}
#[test]
fn 원본_두_실행의_전체_응답과_저장값_대조() {
    let cases = chart_aux_api::parse_python_json(include_str!("../oracle/cases.json"))
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let expected = chart_aux_api::parse_python_json(include_str!("../oracle/expected.json"))
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let mut failures = Vec::new();
    for (case, expected) in cases.iter().zip(&expected) {
        let temp = Temp::new();
        let dbpath = temp.0.join("synthetic.sqlite3");
        let factorypath = dbpath.clone();
        let clock: Clock = Arc::new(|| 1788742800.0);
        let factoryclock = clock.clone();
        let lookup = case.get("lookup").cloned();
        let events = case.get("events").cloned();
        let publications = case.get("publications").cloned();
        let seed = case.get("seed").cloned();
        let triangles = case["triangles"].as_bool().unwrap_or(false);
        let monitor_enabled = case["monitorEnabled"].as_bool().unwrap_or(true);
        let cache_enabled = case["cacheEnabled"].as_bool().unwrap_or(true);
        let api = Arc::new(AuxApi::new(
            clock,
            Arc::new(move |_| {
                lookup
                    .clone()
                    .ok_or_else(|| BacktestError::new("합성 조회 없음"))
            }),
            "synthetic-session-token".into(),
            Arc::new(move || monitor_enabled),
            Arc::new(move || cache_enabled),
            Arc::new(move || {
                let store = Arc::new(MarketStore::open(&factorypath)?);
                if let Some(seed) = &seed {
                    let mut seed = seed.clone();
                    seed["dataRevision"] = revision(&seed)?.into();
                    store.put(MONITOR_KEY, &seed)?;
                }
                if let Some(publications) = &publications {
                    for p in publications.as_array().unwrap() {
                        let mut result = p["result"].clone();
                        result["dataRevision"] = revision(&result)?.into();
                        store.pattern_publish(p["key"].as_str().unwrap(), &mut result, &mut [])?;
                    }
                }
                if let Some(events) = &events {
                    for event in events.as_array().unwrap() {
                        let mut result =
                            json!({"symbol":event["symbol"],"dataRevision":"synthetic"});
                        let snapshot =
                            json!({"snapshotId":format!("snapshot-{}",event["eventId"])});
                        store.pattern_publish(
                            &format!("event-{}", event["eventId"]),
                            &mut result,
                            &mut [(event.clone(), snapshot)],
                        )?;
                    }
                }
                Monitor::new(store, factoryclock.clone(), triangles)
            }),
            case["snapshotLimit"].as_u64().unwrap_or(200) as usize,
        ));
        let ops = case["ops"].as_array().unwrap();
        let mut replies = Vec::new();
        if case["concurrent"] == true {
            let cut = ops
                .iter()
                .position(|op| op["method"] == "GET")
                .unwrap_or(ops.len());
            std::thread::scope(|scope| {
                let handles: Vec<_> = ops[..cut]
                    .iter()
                    .map(|op| {
                        let api = api.clone();
                        scope.spawn(move || dispatch(&api, op))
                    })
                    .collect();
                for h in handles {
                    replies.push(h.join().unwrap());
                }
            });
            if ops[0]["path"]
                .as_str()
                .unwrap()
                .starts_with("/api/monitor/")
            {
                replies.sort_by_key(|v| v["payload"]["configRevision"].as_u64());
            }
            replies.extend(ops[cut..].iter().map(|op| dispatch(&api, op)));
        } else {
            replies.extend(ops.iter().map(|op| dispatch(&api, op)));
        }
        let stored = if dbpath.exists() {
            MarketStore::open(&dbpath)
                .unwrap()
                .get(MONITOR_KEY)
                .unwrap()
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let actual = json!({"replies":replies,"dbExists":dbpath.exists(),"stored":stored});
        if !동일(&actual, expected) {
            eprintln!("불일치: {}", case["name"]);
            for (i, (a, e)) in replies
                .iter()
                .zip(expected["replies"].as_array().unwrap())
                .enumerate()
            {
                if !동일(a, e) {
                    eprintln!("  요청 {i}: 실제 {a}\n  기대 {e}");
                }
            }
            if actual["stored"] != expected["stored"] {
                eprintln!(
                    "  저장 실제 {}\n  저장 기대 {}",
                    actual["stored"], expected["stored"]
                );
            }
            failures.push(case["name"].clone());
        }
        drop(api);
    }
    assert!(
        failures.is_empty(),
        "불일치 {}개: {failures:?}",
        failures.len()
    );
    println!(
        "{}개 시나리오, {}개 요청 전체 일치",
        cases.len(),
        cases
            .iter()
            .map(|c| c["ops"].as_array().unwrap().len())
            .sum::<usize>()
    );
}
#[test]
fn p4_순수함수_원본_37개_대조() {
    use chart_aux_api::{p4_metrics, p4_simulate, P4Event};
    let data: Value = serde_json::from_str(include_str!("../oracle/p4.json")).unwrap();
    for (i, (c, e)) in data["cases"]
        .as_array()
        .unwrap()
        .iter()
        .zip(data["expected"].as_array().unwrap())
        .enumerate()
    {
        let dates = c["dates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        let nums = |k: &str| {
            c[k].as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect::<Vec<_>>()
        };
        let events = c["events"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    P4Event {
                        side: v[0].as_str().unwrap().into(),
                        price: v[1].as_f64().unwrap(),
                    },
                )
            })
            .collect();
        let actual = match p4_simulate(
            &dates,
            &nums("opens"),
            &nums("closes"),
            &events,
            c["commission"].as_f64().unwrap(),
            c["tax"].as_f64().unwrap(),
            c["slippage"].as_f64().unwrap(),
        ) {
            Ok((eq, held)) => {
                let metrics =
                    p4_metrics(&eq, &held).unwrap_or_else(|e| json!({"exception":e.message}));
                json!({"equity":eq,"held":held,"metrics":metrics})
            }
            Err(e) => json!({"exception":e.message}),
        };
        assert!(동일(&actual, e), "사례 {i}: 실제 {actual}, 기대 {e}");
    }
}
#[test]
fn 권한_거절은_본문을_읽지_않는다() {
    let clock: Clock = Arc::new(|| 1788742800.0);
    let api = AuxApi::new(
        clock,
        Arc::new(|_| Err(BacktestError::new("없음"))),
        "token".into(),
        Arc::new(|| true),
        Arc::new(|| true),
        Arc::new(|| panic!("권한 거절 시 저장소 생성 금지")),
        200,
    );
    let r =
        request(&json!({"method":"POST","path":"/api/monitor/control","headers":{},"body":"{}"}));
    assert_eq!(api.body_limit(&r, "/api/monitor/control", 18735), 0);
    // 원본은 같은 출처·동의 뒤 services()를 먼저 생성하고 세션을 검사한다.
    // 이 시험은 전송 계층의 사전 본문 길이 판단만 검사한다.
}
