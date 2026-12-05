use chart_json_compat::{dumps, Layout};
use chart_market_cache::*;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const NOW: f64 = 1788292800.0;
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "task49-candidate-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn busy(reason: &str) -> QueueBusy {
    let mut error = QueueBusy::new(reason);
    error.retry_at = "2026-09-01T20:00:02+00:00".into();
    error
}
fn config(now: &Arc<Mutex<f64>>) -> CacheConfig {
    let now = now.clone();
    CacheConfig {
        clock: Arc::new(move || *now.lock().unwrap()),
        wait_seconds: 2.0,
        busy_factory: Arc::new(busy),
        ..CacheConfig::default()
    }
}

#[test]
fn original_twice_full_responses_failures_callbacks_and_sqlite_text() {
    let original: Value = serde_json::from_str(include_str!("../oracle/original-1.json")).unwrap();
    assert_eq!(
        include_str!("../oracle/original-1.json"),
        include_str!("../oracle/original-2.json")
    );
    let temp = Temp::new();
    let path = temp.0.join("synthetic.sqlite3");
    let now = Arc::new(Mutex::new(NOW));
    let mut cache = MarketCache::open(&path, config(&now)).unwrap();
    let actions = original["actions"].as_array().unwrap();
    let mut results = Vec::new();
    for (index, action) in actions.iter().enumerate() {
        *now.lock().unwrap() = NOW + action["age"].as_f64().unwrap_or(0.0);
        let provider = action["provider"].as_str().unwrap_or("synthetic");
        let symbol = action["symbol"].as_str().unwrap_or("합성🦀");
        let tf = action["timeframe"].as_str().unwrap_or("D");
        let key = cache.key(provider, symbol, tf);
        assert_eq!(
            key,
            chart_market_store::snapshot_key(provider, symbol, tf),
            "캐시 키는 저장소 키와 같아야 한다"
        );
        let source_calls = Arc::new(AtomicUsize::new(0));
        let predicate_calls = Arc::new(AtomicUsize::new(0));
        let source: Source = {
            let action = action.clone();
            let calls = source_calls.clone();
            Arc::new(move |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                if let Some(failure) = action.get("fail") {
                    let name = failure["name"].as_str().unwrap();
                    let message = failure["message"].as_str().unwrap();
                    if name == "QueueBusy" {
                        return Err(JobError::QueueBusy(busy(message)));
                    }
                    return Err(JobError::from_error(CacheError::named(name, message)));
                }
                Ok(action["payload"].clone())
            })
        };
        let predicate = action.get("cache_ok").map(|value| {
            let accept = value.as_bool().unwrap();
            let fails = action["predicate_fail"].as_bool().unwrap_or(false);
            let calls = predicate_calls.clone();
            Arc::new(move |_: &Value| {
                calls.fetch_add(1, Ordering::SeqCst);
                if fails {
                    Err(JobError::from_error(CacheError::named(
                        "ValueError",
                        "predicate-failed",
                    )))
                } else {
                    Ok(accept)
                }
            }) as CachePredicate
        });
        let out = match action["op"].as_str().unwrap() {
            "lookup" => cache.lookup(
                provider,
                symbol,
                tf,
                source,
                LookupOptions {
                    force: action["force"].as_bool().unwrap_or(false),
                    background: action["background"].as_bool().unwrap_or(false),
                    prefer_stale: action["prefer_stale"].as_bool().unwrap_or(false),
                    cache_ok: predicate,
                    ..LookupOptions::default()
                },
            ),
            "stale" => cache.stale(&key, busy(action["reason"].as_str().unwrap()), false),
            "put" => cache
                .store()
                .unwrap()
                .put(&key, &action["value"])
                .map(|_| Value::Null)
                .map_err(CacheError::from),
            "reopen" => {
                cache.close().unwrap();
                cache = MarketCache::open(&path, config(&now)).unwrap();
                Ok(Value::Null)
            }
            "diagnostics" => Ok(diagnostics(action["enabled"].as_bool().unwrap(), None)),
            "snapshot" => {
                cache.scheduler().close().unwrap();
                Ok(cache.snapshot())
            }
            other => panic!("알 수 없는 시험 연산: {other}"),
        };
        let mut result = match out {
            Ok(value) => json!({"ok": value}),
            Err(error) => json!({"error": error.to_json()}),
        };
        if action["op"] == "lookup" {
            cache
                .scheduler()
                .execute_with(
                    &format!("__barrier_{index}"),
                    &MarketCache::lane(provider, tf),
                    Arc::new(|| Ok(Value::Null)),
                    9,
                    true,
                    None,
                    None,
                )
                .unwrap();
        }
        result["callbacks"] = json!({"source": source_calls.load(Ordering::SeqCst), "predicate": predicate_calls.load(Ordering::SeqCst)});
        assert_eq!(result, original["results"][index], "연산 {index}: {action}");
        assert_eq!(
            dumps(&result, Layout::Body).unwrap(),
            dumps(&original["results"][index], Layout::Body).unwrap(),
            "바이트 순서 연산 {index}"
        );
        results.push(result);
    }
    cache.close().unwrap();
    let db = Connection::open(&path).unwrap();
    let mut all_rows = serde_json::Map::new();
    for table in [
        "entries",
        "revisions",
        "pattern_results",
        "pattern_snapshots",
        "pattern_events",
    ] {
        let columns = if table == "revisions" {
            3
        } else if table == "pattern_events" {
            4
        } else {
            2
        };
        let mut stmt = db
            .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
            .unwrap();
        let rows: Vec<Vec<Value>> = stmt
            .query_map([], |row| {
                (0..columns)
                    .map(|col| row.get::<_, String>(col).map(Value::String))
                    .collect()
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            json!(rows),
            original["rows"][table],
            "UTF-8 저장 행 {table}"
        );
        all_rows.insert(table.into(), json!(rows));
    }
    let candidate = json!({"version": original["version"], "actions": original["actions"], "results": results, "rows": all_rows});
    if let Some(path) = std::env::var_os("TASK49_CANDIDATE_OUTPUT") {
        let path = PathBuf::from(path);
        let owned = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("oracle/candidate.json");
        assert_eq!(
            path, owned,
            "영구 산출물은 담당 범위의 명시 경로만 허용한다"
        );
        std::fs::write(
            path,
            serde_json::to_string_pretty(&candidate).unwrap() + "\n",
        )
        .unwrap();
    }
    // 시험 산출물은 명시된 임시 폴더 안에만 쓴다.
    std::fs::write(
        temp.0.join("candidate.json"),
        dumps(&candidate, Layout::Body).unwrap(),
    )
    .unwrap();
}
