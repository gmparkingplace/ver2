use chart_sector_explorer::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::time::Duration;

fn fixture() -> Value {
    let value: Value = serde_json::from_str(include_str!("../verification/original.json")).unwrap();
    value["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "complete-node")
        .unwrap()
        .clone()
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
fn catalog() -> Arc<chart_sector_catalog::Catalog> {
    chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap()
}
fn req(id: &str) -> Request {
    Request::Node {
        id: id.into(),
        page: 0,
    }
}

struct Saved {
    rows: Value,
    reads: AtomicUsize,
    stamps: AtomicUsize,
    disk: Option<std::path::PathBuf>,
}
impl SharedSource for Saved {
    fn rows(&self, codes: &[String], _: &str, _: &Context) -> Result<Vec<Value>, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        codes
            .iter()
            .map(|code| {
                if let Some(path) = &self.disk {
                    chart_market_store::read_snapshot(path, "yfinance", code, "D")
                        .map_err(|e| e.to_string())
                        .map(|v| v.unwrap_or(Value::Null))
                } else {
                    Ok(self.rows[code].clone())
                }
            })
            .collect()
    }
    fn publication_stamp(&self, _: &[String]) -> Option<Value> {
        self.stamps.fetch_add(1, Ordering::SeqCst);
        Some(json!("fixed-publication"))
    }
}
struct Tick(Arc<AtomicU64>);
impl EngineClock for Tick {
    fn seconds(&self) -> f64 {
        self.0.load(Ordering::SeqCst) as f64 / 1_000_000.0
    }
}
struct Gate {
    next: AtomicBool,
    count: AtomicUsize,
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl SharedEngine for Gate {
    fn identity(&self) -> Value {
        json!("native-gated")
    }
    fn run(&self, request: &Value) -> Result<Value, EngineError> {
        self.count.fetch_add(1, Ordering::SeqCst);
        if self.next.swap(false, Ordering::SeqCst) {
            self.entered.send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        Engine::run(&mut NativeEngine, request)
    }
}
type TestService = SharedExplorer<Saved, ConcurrentEngine<Gate, Tick>>;
type Harness = (TestService, mpsc::Receiver<()>, mpsc::Sender<()>);
fn make_service(disk: Option<std::path::PathBuf>) -> Harness {
    let case = fixture();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    (
        SharedExplorer::new(
            Saved {
                rows: case["rows"].clone(),
                reads: AtomicUsize::new(0),
                stamps: AtomicUsize::new(0),
                disk,
            },
            ConcurrentEngine::with_clock(
                Gate {
                    next: AtomicBool::new(false),
                    count: AtomicUsize::new(0),
                    entered: entered_tx,
                    release: Mutex::new(release_rx),
                },
                Tick(Arc::default()),
            ),
        ),
        entered_rx,
        release_tx,
    )
}
fn race(
    service: &SharedExplorer<Saved, ConcurrentEngine<Gate, Tick>>,
    entered: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
) {
    let catalog = catalog();
    let ctx = context(&fixture());
    assert_eq!(
        service
            .reply(&req("sector-xlk"), &catalog, "yfinance", &ctx)
            .status,
        200
    );
    assert_eq!(
        service
            .node(
                "industry-us-aerospace-defense",
                0,
                &catalog,
                "yfinance",
                &ctx
            )
            .unwrap()["engineStatus"],
        "ready"
    );
    let count = service.engine.inner.count.load(Ordering::SeqCst);
    service.engine.inner.next.store(true, Ordering::SeqCst);
    std::thread::scope(|scope| {
        let owner = scope.spawn(|| service.reply(&req("sector-xlf"), &catalog, "yfinance", &ctx));
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        let reads = service.source.reads.load(Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        let catalog = &catalog;
        let ctx = &ctx;
        scope.spawn(move || {
            let hit = service.reply(&req("sector-xlk"), catalog, "yfinance", ctx);
            let after_reply = service.source.reads.load(Ordering::SeqCst);
            let engine_hit = service
                .node("industry-us-aerospace-defense", 0, catalog, "yfinance", ctx)
                .unwrap();
            let same = service.reply(&req("sector-xlf"), catalog, "yfinance", ctx);
            let different = service.reply(&req("sector-xle"), catalog, "yfinance", ctx);
            tx.send((hit, after_reply, engine_hit, same, different))
                .unwrap();
        });
        // 완료 신호가 슬롯 해제보다 앞서 와야 한다. sleep이나 속도 추정에 기대지 않는다.
        let result = rx.recv_timeout(Duration::from_secs(4));
        release.send(()).unwrap();
        let (hit, after_reply, engine_hit, same, different) = result.unwrap();
        assert_eq!(hit.status, 200);
        assert_eq!(after_reply, reads, "완료 응답 적중은 행을 다시 읽지 않는다");
        assert_eq!(engine_hit["engineStatus"], "ready");
        for reply in [same, different] {
            assert_eq!(reply.status, 429);
            assert_eq!(
                serde_json::from_slice::<Value>(&reply.body).unwrap()["kind"],
                "sector-engine-busy"
            );
            assert!(reply.headers.contains(&("Retry-After".into(), "3".into())));
        }
        assert_eq!(owner.join().unwrap().status, 200);
    });
    assert_eq!(service.engine.inner.count.load(Ordering::SeqCst), count + 1);
    assert_eq!(
        service
            .reply(&req("sector-xle"), &catalog, "yfinance", &ctx)
            .status,
        200,
        "종료 후 슬롯 반환"
    );
}
#[test]
fn response_hit_engine_hit_and_same_or_different_misses_do_not_wait() {
    let (service, entered, release) = make_service(None);
    race(&service, entered, release);
}
#[test]
fn simultaneous_same_key_misses_do_not_coalesce() {
    let (service, entered, release) = make_service(None);
    service.engine.inner.next.store(true, Ordering::SeqCst);
    let catalog = catalog();
    let ctx = context(&fixture());
    let start = Barrier::new(3);
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let tx = tx.clone();
            let service = &service;
            let catalog = &catalog;
            let ctx = &ctx;
            let start = &start;
            scope.spawn(move || {
                start.wait();
                tx.send(service.reply(&req("sector-xlk"), catalog, "yfinance", ctx))
                    .unwrap();
            });
        }
        start.wait();
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        let busy = rx.recv_timeout(Duration::from_secs(4));
        release.send(()).unwrap();
        assert_eq!(busy.unwrap().status, 429);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap().status, 200);
    });
    assert_eq!(service.engine.inner.count.load(Ordering::SeqCst), 1);
}

struct Bad {
    count: AtomicUsize,
    installed: AtomicBool,
    panic: AtomicBool,
}
impl SharedEngine for Bad {
    fn identity(&self) -> Value {
        json!("bad")
    }
    fn preflight(&self, _: &Value) -> Result<(), EngineError> {
        if self.installed.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(EngineError {
                status: "unavailable".into(),
                reason: "engine-not-installed".into(),
                http_status: None,
            })
        }
    }
    fn run(&self, _: &Value) -> Result<Value, EngineError> {
        self.count.fetch_add(1, Ordering::SeqCst);
        assert!(!self.panic.swap(false, Ordering::SeqCst), "합성 계산 중단");
        Err(EngineError {
            status: "error".into(),
            reason: "engine-execution-failed".into(),
            http_status: None,
        })
    }
}
#[test]
fn failure_budget_boundaries_preflight_order_and_slot_return() {
    let tick = Arc::new(AtomicU64::new(0));
    let engine = ConcurrentEngine::with_clock(
        Bad {
            count: AtomicUsize::new(0),
            installed: AtomicBool::new(false),
            panic: AtomicBool::new(false),
        },
        Tick(tick.clone()),
    );
    let oversized = json!({"note":"x".repeat(MAX_INPUT)});
    assert_eq!(
        engine.run(&oversized).unwrap_err().reason,
        "engine-input-too-large"
    );
    assert_eq!(
        engine.run(&json!({})).unwrap_err().reason,
        "engine-not-installed"
    );
    // {"note":"..."} 11바이트와 개행 1바이트를 포함한 정확한 2MiB.
    let exact = json!({"note":"x".repeat(MAX_INPUT - 12)});
    assert_eq!(
        engine.run(&exact).unwrap_err().reason,
        "engine-not-installed"
    );
    engine.inner.installed.store(true, Ordering::SeqCst);
    for _ in 0..30 {
        assert_eq!(
            engine.run(&json!({})).unwrap_err().reason,
            "engine-execution-failed"
        );
    }
    assert_eq!(
        engine.run(&json!({})).unwrap_err().reason,
        "sector-engine-rate-limit"
    );
    tick.store(59_999_999, Ordering::SeqCst);
    assert_eq!(
        engine.run(&json!({})).unwrap_err().reason,
        "sector-engine-rate-limit"
    );
    tick.store(60_000_000, Ordering::SeqCst);
    assert_eq!(
        engine.run(&json!({})).unwrap_err().reason,
        "engine-execution-failed"
    );
    assert_eq!(engine.inner.count.load(Ordering::SeqCst), 31);
    engine.inner.panic.store(true, Ordering::SeqCst);
    assert!(std::panic::catch_unwind(|| engine.run(&json!({}))).is_err());
    assert_eq!(
        engine.run(&json!({})).unwrap_err().reason,
        "engine-execution-failed",
        "unwind도 슬롯 반환; 제품 강제 취소와는 다름"
    );
}
#[test]
fn cached_success_bypasses_full_budget() {
    let (service, _, _) = make_service(None);
    let catalog = catalog();
    let ctx = context(&fixture());
    service
        .node("sector-xlk", 0, &catalog, "yfinance", &ctx)
        .unwrap();
    for _ in 0..29 {
        service.engine.run(&json!({"op":"invalid"})).unwrap_err();
    }
    let cached = service
        .node("sector-xlk", 0, &catalog, "yfinance", &ctx)
        .unwrap();
    assert_eq!(cached["engineStatus"], "ready");
    let error = service
        .node("sector-xlf", 0, &catalog, "yfinance", &ctx)
        .unwrap_err();
    assert_eq!(error.reason, "sector-engine-rate-limit");
    assert_eq!(service.engine.inner.count.load(Ordering::SeqCst), 30);
}

fn files(path: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut values: Vec<_> = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    values.sort();
    values
}
#[test]
fn contention_keeps_temporary_sqlite_bytes_and_files_unchanged() {
    let base = std::env::temp_dir().join(format!("sector-explorer-task62-{}", std::process::id()));
    assert!(!base.exists());
    std::fs::create_dir(&base).unwrap();
    let path = base.join("synthetic.sqlite3");
    {
        let store = chart_market_store::MarketStore::open(&path).unwrap();
        for (code, row) in fixture()["rows"].as_object().unwrap() {
            let mut row = row.clone();
            row["dataRevision"] = json!("synthetic");
            store
                .put(
                    &chart_market_store::snapshot_key("yfinance", code, "D"),
                    &row,
                )
                .unwrap();
        }
    }
    // WAL의 공유 메모리는 읽기 잠금 표식을 바꿀 수 있다. 본문 불변 검사는
    // 준비가 끝난 합성 DB를 DELETE journal로 닫은 뒤 수행한다.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")
        .unwrap();
    let before = files(&base);
    let (service, entered, release) = make_service(Some(path));
    race(&service, entered, release);
    drop(service);
    assert_eq!(files(&base), before, "DB 본문·파일 집합은 경합 전후 같다");
    let (service, _, _) = make_service(Some(base.join("absent.sqlite3")));
    assert_eq!(
        service
            .reply(
                &Request::Overview,
                &catalog(),
                "yfinance",
                &context(&fixture())
            )
            .status,
        200
    );
    assert_eq!(files(&base), before, "없는 DB·부모·보조 파일 생성 금지");
    // 이 시험에서 직접 만든 절대경로만 정리한다.
    assert_eq!(base.parent(), Some(std::env::temp_dir().as_path()));
    assert!(base
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("sector-explorer-task62-"));
    std::fs::remove_dir_all(base).unwrap();
}
#[test]
fn shared_path_preserves_original_complete_body_and_clear_keeps_budget() {
    let case = fixture();
    let ctx = context(&case);
    let catalog = catalog();
    let service = SharedExplorer::native(Saved {
        rows: case["rows"].clone(),
        reads: AtomicUsize::new(0),
        stamps: AtomicUsize::new(0),
        disk: None,
    });
    let reply = service.reply(&req("sector-xlk"), &catalog, "yfinance", &ctx);
    assert_eq!(reply.body, case["body"].as_str().unwrap().as_bytes());
    service.clear().unwrap();
    assert_eq!(
        service
            .reply(&req("sector-xlk"), &catalog, "yfinance", &ctx)
            .body,
        reply.body
    );
    let recorded: Value =
        serde_json::from_str(include_str!("../verification/concurrency-original.json")).unwrap();
    assert_eq!(recorded.as_array().unwrap().len(), 18);
    let case = |name: &str| {
        recorded
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == name)
            .unwrap()
    };
    assert_eq!(
        case("same-key-miss-during-miss")["value"],
        json!([429, "sector-engine-busy"])
    );
    assert_eq!(
        case("different-key-miss-during-miss")["value"],
        json!([429, "sector-engine-busy"])
    );
    assert_eq!(
        case("thirty-first")["value"],
        json!([429, "sector-engine-rate-limit"])
    );
    assert_eq!(
        case("before-sixty")["value"],
        json!([429, "sector-engine-rate-limit"])
    );
    assert_eq!(case("exact-sixty")["calls"], 1);
    assert_eq!(case("bad-output")["calls"], 1);
    assert_eq!(case("bad-output-retry")["calls"], 2);
    assert_eq!(
        case("synthetic-timeout-release")["trace"]
            .as_array()
            .unwrap()
            .last()
            .unwrap(),
        "slot-release"
    );
    assert_eq!(case("engine-hit-during-miss")["trace"], json!([]));
}
