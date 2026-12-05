use chart_market_cache::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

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
        let ready = self.set.lock().unwrap();
        let (ready, _) = self
            .cv
            .wait_timeout_while(ready, Duration::from_secs(4), |set| !*set)
            .unwrap();
        assert!(*ready, "동기 이벤트 대기 한도");
    }
}
fn payload(stamp: &str) -> Value {
    let base: Value = serde_json::from_str(include_str!("../oracle/original-1.json")).unwrap();
    let mut value = base["actions"][2]["payload"].clone();
    value["fetchedAt"] = json!(stamp);
    value
}
fn busy(reason: &str) -> QueueBusy {
    let mut error = QueueBusy::new(reason);
    error.retry_at = "2026-09-01T20:00:02+00:00".into();
    error
}

#[test]
fn deterministic_merge_worker_recheck_and_deferred_order() {
    assert_eq!(
        include_str!("../oracle/concurrency-1.json"),
        include_str!("../oracle/concurrency-2.json")
    );
    let expected: Value =
        serde_json::from_str(include_str!("../oracle/concurrency-1.json")).unwrap();
    let mut candidates = serde_json::Map::new();
    for name in ["merge", "recheck", "deferred"] {
        let path = std::env::temp_dir().join(format!(
            "task49-event-{}-{name}.sqlite3",
            std::process::id()
        ));
        assert!(!path.exists());
        let cache = MarketCache::open(
            &path,
            CacheConfig {
                clock: Arc::new(|| 1788292920.0),
                wait_seconds: 2.0,
                busy_factory: Arc::new(busy),
                ..CacheConfig::default()
            },
        )
        .unwrap();
        let key = cache.key("synthetic", "합성🦀", "D");
        let mut old = payload("2026-09-01T20:00:00+00:00");
        old["dataRevision"] = json!("old");
        cache.store().unwrap().put(&key, &old).unwrap();
        let entered = Arc::new(Event::default());
        let release = Arc::new(Event::default());
        let trace = Arc::new(Mutex::new(Vec::<String>::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        if name == "recheck" {
            let entered = entered.clone();
            let release = release.clone();
            let trace = trace.clone();
            cache
                .scheduler()
                .enqueue(
                    "held",
                    "synthetic",
                    Arc::new(move || {
                        trace.lock().unwrap().push("held".into());
                        entered.signal();
                        release.wait();
                        Ok(json!("released"))
                    }),
                )
                .unwrap();
        }
        if name == "recheck" {
            entered.wait();
        }
        let source: Source = {
            let entered = entered.clone();
            let release = release.clone();
            let trace = trace.clone();
            let calls = calls.clone();
            Arc::new(move |_| {
                let count = calls.fetch_add(1, Ordering::SeqCst) + 1;
                trace.lock().unwrap().push("source".into());
                entered.signal();
                release.wait();
                if name == "deferred" && count == 1 {
                    return Err(JobError::deferred());
                }
                Ok(payload("2026-09-01T20:02:00+00:00"))
            })
        };
        let options = LookupOptions {
            prefer_stale: true,
            ..LookupOptions::default()
        };
        let mut responses = vec![cache
            .lookup("synthetic", "합성🦀", "D", source.clone(), options.clone())
            .unwrap()];
        if name == "merge" {
            entered.wait();
            responses.push(
                cache
                    .lookup("synthetic", "합성🦀", "D", source.clone(), options)
                    .unwrap(),
            );
        }
        if name == "recheck" {
            let mut fresh = payload("2026-09-01T20:02:00+00:00");
            fresh["dataRevision"] = json!("external");
            cache.store().unwrap().put(&key, &fresh).unwrap();
        }
        if name == "deferred" {
            entered.wait();
            let trace = trace.clone();
            cache
                .scheduler()
                .enqueue_with_priority(
                    "interactive",
                    "synthetic",
                    Arc::new(move || {
                        trace.lock().unwrap().push("interactive".into());
                        Ok(json!("interactive"))
                    }),
                    1,
                )
                .unwrap();
        }
        release.signal();
        cache
            .scheduler()
            .execute_with(
                "barrier",
                "synthetic",
                Arc::new(|| Ok(json!("barrier"))),
                3,
                true,
                None,
                None,
            )
            .unwrap();
        cache.scheduler().close().unwrap();
        let out = json!({"responses": responses, "trace": *trace.lock().unwrap(), "sourceCalls": calls.load(Ordering::SeqCst),
            "saved": cache.store().unwrap().get(&key).unwrap(), "snapshot": cache.snapshot()});
        assert_eq!(out, expected[name], "동시성 사례 {name}");
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            serde_json::to_string(&expected[name]).unwrap(),
            "순서 사례 {name}"
        );
        candidates.insert(name.into(), out);
        cache.close().unwrap();
        assert!(cache.store().is_err());
        std::fs::remove_file(&path).unwrap();
    }
    if std::env::var_os("TASK49_RECORD_CANDIDATES").is_some() {
        std::fs::write(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("oracle/concurrency-candidate.json"),
            serde_json::to_string_pretty(&candidates).unwrap() + "\n",
        )
        .unwrap();
    }
}

#[test]
fn daily_and_intraday_are_independent_and_fresh_cache_bypasses_queue() {
    let path = std::env::temp_dir().join(format!("task49-lanes-{}.sqlite3", std::process::id()));
    assert!(!path.exists());
    let cache = MarketCache::open(
        &path,
        CacheConfig {
            clock: Arc::new(|| 1788292800.0),
            ..CacheConfig::default()
        },
    )
    .unwrap();
    let source: Source = Arc::new(|_| Ok(payload("2026-09-01T20:00:00+00:00")));
    cache
        .lookup(
            "synthetic",
            "warm",
            "D",
            source.clone(),
            LookupOptions::default(),
        )
        .unwrap();
    let entered = Arc::new(Event::default());
    let release = Arc::new(Event::default());
    let (worker, _) = {
        let cache = cache.clone();
        let entered = entered.clone();
        let release = release.clone();
        (
            std::thread::spawn(move || {
                cache
                    .lookup(
                        "synthetic",
                        "blocked",
                        "D",
                        Arc::new(move |_| {
                            entered.signal();
                            release.wait();
                            Ok(payload("2026-09-01T20:00:00+00:00"))
                        }),
                        LookupOptions::default(),
                    )
                    .unwrap()
            }),
            (),
        )
    };
    entered.wait();
    let forbidden: Source = Arc::new(|_| Err(JobError::failed("호출 금지")));
    assert_eq!(
        cache
            .lookup(
                "synthetic",
                "warm",
                "D",
                forbidden,
                LookupOptions::default()
            )
            .unwrap()["cacheHit"],
        true
    );
    for tf in ["M5", "M15", "M30", "H1", "H2", "H4"] {
        assert_eq!(MarketCache::lane("synthetic", tf), "synthetic:h4");
        cache
            .lookup(
                "synthetic",
                "other",
                tf,
                source.clone(),
                LookupOptions::default(),
            )
            .unwrap();
    }
    for tf in ["D", "W", "M", "h4", "5m", "unknown"] {
        assert_eq!(MarketCache::lane("synthetic", tf), "synthetic");
    }
    release.signal();
    worker.join().unwrap();
    cache.close().unwrap();
    std::fs::remove_file(path).unwrap();
}
