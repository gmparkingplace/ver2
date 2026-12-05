//! 원본 `MarketCache.close`의 두 번 조인·재종료 중 해제·자기 스레드 종료를 고정한다.
//!
//! `tests/lifecycle.rs`의 기존 사례는 첫 종료 뒤 해제하고 **다음** 종료가 저장소를
//! 닫는 순서만 본다. 여기서는 콜백을 풀지 않은 채 두 번 각각 2초를 기다린 뒤,
//! 세 번째 종료가 진행 중일 때 콜백을 풀어 DB 쓰기 완료와 저장소 해제를 확인한다.
//! 자기 스레드 종료는 잡은 경우와 그대로 전달한 경우를 모두 기록한다.
use chart_market_cache::*;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const NOW: f64 = 1788292800.0;
const TIMEOUT: Duration = Duration::from_secs(8);
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Temp(std::path::PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "task55-termination-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> std::path::PathBuf {
        self.0.join("case.sqlite3")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Event {
    set: Mutex<bool>,
    cv: Condvar,
}
impl Event {
    fn signal(&self) {
        *self.set.lock().unwrap() = true;
        self.cv.notify_all();
    }
    fn wait(&self) {
        let guard = self.set.lock().unwrap();
        let (guard, _) = self
            .cv
            .wait_timeout_while(guard, TIMEOUT, |set| !*set)
            .unwrap();
        assert!(*guard, "이벤트 대기 시간 초과");
    }
}

fn payload() -> Value {
    let fixture: Value = serde_json::from_str(include_str!("../oracle/original-1.json")).unwrap();
    fixture["actions"][2]["payload"].clone()
}
fn busy(reason: &str) -> QueueBusy {
    let mut error = QueueBusy::new(reason);
    error.retry_at = "2026-09-01T20:00:02+00:00".into();
    error
}
fn config() -> CacheConfig {
    CacheConfig {
        clock: Arc::new(|| NOW),
        wait_seconds: 0.0,
        busy_factory: Arc::new(busy),
        ..CacheConfig::default()
    }
}
fn open() -> (MarketCache, Temp) {
    let temp = Temp::new();
    let cache = MarketCache::open(&temp.path(), config()).unwrap();
    (cache, temp)
}
fn capture(result: Result<Value, CacheError>) -> Value {
    match result {
        Ok(value) => json!({"ok": value}),
        Err(error) => json!({"error": error.to_json()}),
    }
}
fn capture_close(result: Result<(), CacheError>) -> Value {
    match result {
        Ok(()) => json!({"ok": null}),
        Err(error) => json!({"error": error.to_json()}),
    }
}
fn store_read(cache: &MarketCache, key: &str) -> Value {
    capture(cache.store().and_then(|store| {
        store
            .get(key)
            .map(|row| row.unwrap_or(Value::Null))
            .map_err(CacheError::from)
    }))
}
fn read_row(path: &Path, key: &str) -> Value {
    let db = Connection::open(path).unwrap();
    let text = db
        .query_row("SELECT value FROM entries WHERE key=?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .unwrap();
    match text {
        None => json!({"text": null, "value": null}),
        Some(text) => json!({"text": text, "value": serde_json::from_str::<Value>(&text).unwrap()}),
    }
}
fn close_once(cache: &MarketCache, key: &str) -> Value {
    let started = Instant::now();
    let close = capture_close(cache.close());
    json!({
        "close": close,
        "waited_2s": started.elapsed() >= Duration::from_millis(1900),
        "worker_alive": cache.scheduler().any_worker_alive(),
        "store": store_read(cache, key),
    })
}

fn release_during_third_close() -> Value {
    let (cache, temp) = open();
    let path = temp.path();
    let key = cache.key("synthetic", "release", "D");
    let entered = Arc::new(Event::default());
    let release = Arc::new(Event::default());
    let responses = Arc::new(Mutex::new(Vec::new()));
    let worker = {
        let cache = cache.clone();
        let entered = entered.clone();
        let release = release.clone();
        let responses = responses.clone();
        thread::spawn(move || {
            let source: Source = Arc::new(move |_| {
                entered.signal();
                release.wait();
                Ok(payload())
            });
            let response = cache.lookup(
                "synthetic",
                "release",
                "D",
                source,
                LookupOptions {
                    background: true,
                    ..LookupOptions::default()
                },
            );
            responses.lock().unwrap().push(capture(response));
        })
    };
    entered.wait();
    let first = close_once(&cache, &key);
    let second = close_once(&cache, &key);

    let started = Arc::new(Event::default());
    let (sender, receiver) = mpsc::channel();
    let closer = {
        let cache = cache.clone();
        let started = started.clone();
        thread::spawn(move || {
            started.signal();
            sender.send(cache.close()).unwrap();
        })
    };
    started.wait();
    thread::sleep(Duration::from_millis(300));
    let still_waiting = matches!(receiver.try_recv(), Err(mpsc::TryRecvError::Empty));
    let released = Instant::now();
    release.signal();
    let third_close = receiver
        .recv_timeout(TIMEOUT)
        .expect("세 번째 종료가 제한 시간 안에 돌아와야 한다");
    closer.join().unwrap();
    let prompt = released.elapsed() < Duration::from_secs(1);
    let third = json!({
        "close": capture_close(third_close),
        "still_waiting_before_release": still_waiting,
        "returned_within_1s_after_release": prompt,
        "worker_alive": cache.scheduler().any_worker_alive(),
        "store": store_read(&cache, &key),
        "snapshot": cache.snapshot(),
    });
    let saved = read_row(&path, &key);
    worker.join().unwrap();
    let responses = responses.lock().unwrap().clone();
    json!({"first": first, "second": second, "third": third, "responses": responses, "saved": saved})
}

fn self_close(caught: bool) -> Value {
    let (cache, _temp) = open();
    let observed = Arc::new(Mutex::new(None::<Value>));
    let source: Source = {
        let cache = cache.clone();
        let observed = observed.clone();
        Arc::new(move |_force| {
            let started = Instant::now();
            let close = cache.close();
            let record = json!({
                "error": match &close { Ok(()) => Value::Null, Err(error) => error.to_json() },
                "immediate": started.elapsed() < Duration::from_secs(1),
            });
            *observed.lock().unwrap() = Some(record);
            match close {
                Ok(()) => Ok(payload()),
                Err(error) => {
                    if caught {
                        Ok(payload())
                    } else {
                        Err(*error.error)
                    }
                }
            }
        })
    };
    let response = capture(cache.lookup(
        "synthetic",
        "self",
        "D",
        source,
        LookupOptions {
            background: true,
            ..LookupOptions::default()
        },
    ));
    let store_after_callback = store_read(&cache, "absent");
    let final_close = capture_close(cache.close());
    let store_after_final_close = store_read(&cache, "absent");
    let close = observed
        .lock()
        .unwrap()
        .clone()
        .expect("콜백이 종료 오류를 기록했다");
    json!({
        "close": close,
        "response": response,
        "store_after_callback": store_after_callback,
        "final_close": final_close,
        "store_after_final_close": store_after_final_close,
        "snapshot": cache.snapshot(),
    })
}

#[test]
fn two_full_joins_release_during_third_close_and_self_close_match_original_twice() {
    assert_eq!(
        include_str!("../oracle/termination-1.json"),
        include_str!("../oracle/termination-2.json")
    );
    let expected: Value =
        serde_json::from_str(include_str!("../oracle/termination-1.json")).unwrap();
    let candidate = json!({
        "release_during_close": release_during_third_close(),
        "self_close_caught": self_close(true),
        "self_close_uncaught": self_close(false),
    });
    assert_eq!(candidate, expected);
    assert_eq!(
        serde_json::to_string(&candidate).unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    assert_eq!(
        serde_json::to_string_pretty(&candidate).unwrap() + "\n",
        include_str!("../oracle/termination-1.json"),
        "후보 파일도 원본 기록과 같은 바이트여야 한다"
    );
    if std::env::var_os("TASK49_RECORD_CANDIDATES").is_some() {
        std::fs::write(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("oracle/termination-candidate.json"),
            serde_json::to_string_pretty(&candidate).unwrap() + "\n",
        )
        .unwrap();
    }
}
