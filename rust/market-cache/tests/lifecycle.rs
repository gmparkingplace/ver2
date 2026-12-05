use chart_market_cache::*;
use serde_json::{json, Value};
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
        let guard = self.set.lock().unwrap();
        let (guard, _) = self
            .cv
            .wait_timeout_while(guard, Duration::from_secs(8), |set| !*set)
            .unwrap();
        assert!(*guard);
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
fn response(value: Result<Value, CacheError>) -> Value {
    match value {
        Ok(v) => json!({"ok":v}),
        Err(e) => json!({"error":e.to_json()}),
    }
}
fn setup(name: &str, now: f64) -> (MarketCache, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "task49-lifecycle-{}-{name}.sqlite3",
        std::process::id()
    ));
    assert!(!path.exists());
    let cache = MarketCache::open(
        &path,
        CacheConfig {
            clock: Arc::new(move || now),
            wait_seconds: 0.0,
            busy_factory: Arc::new(busy),
            ..CacheConfig::default()
        },
    )
    .unwrap();
    (cache, path)
}
fn barrier(cache: &MarketCache) {
    cache
        .scheduler()
        .execute_with(
            "barrier",
            "synthetic",
            Arc::new(|| Ok(Value::Null)),
            9,
            true,
            None,
            None,
        )
        .unwrap();
    cache.scheduler().close().unwrap();
}
fn held(cache: &MarketCache, entered: &Arc<Event>, release: &Arc<Event>) {
    let worker_entered = entered.clone();
    let release = release.clone();
    cache
        .scheduler()
        .enqueue(
            "held",
            "synthetic",
            Arc::new(move || {
                worker_entered.signal();
                release.wait();
                Ok(json!("held"))
            }),
        )
        .unwrap();
    entered.wait();
}

#[test]
fn owner_cancel_manual_handoff_timeout_and_close_match_original_twice() {
    assert_eq!(
        include_str!("../oracle/lifecycle-1.json"),
        include_str!("../oracle/lifecycle-2.json")
    );
    let expected: Value = serde_json::from_str(include_str!("../oracle/lifecycle-1.json")).unwrap();
    let mut candidates = serde_json::Map::new();
    for manual in [false, true] {
        let name = if manual {
            "owner_manual"
        } else {
            "owner_cancel"
        };
        let (cache, path) = setup(name, 1788292800.0);
        let entered = Arc::new(Event::default());
        let release = Arc::new(Event::default());
        let trace = Arc::new(Mutex::new(Vec::<Value>::new()));
        let owner = Owner::new();
        held(&cache, &entered, &release);
        let source = |label: &'static str| -> Source {
            let trace = trace.clone();
            Arc::new(move |force| {
                trace.lock().unwrap().push(json!([label, force]));
                Ok(payload())
            })
        };
        let mut responses = vec![response(cache.lookup(
            "synthetic",
            "owner",
            "D",
            source("auto"),
            LookupOptions {
                force: true,
                priority: Some(3),
                cache_ok: Some(Arc::new(|_| Ok(false))),
                owner: Some(owner.clone()),
                ..LookupOptions::default()
            },
        ))];
        if manual {
            responses.push(response(cache.lookup(
                "synthetic",
                "owner",
                "D",
                source("manual"),
                LookupOptions {
                    force: true,
                    ..LookupOptions::default()
                },
            )));
        }
        cache.scheduler().cancel_pending(Some(&owner));
        release.signal();
        barrier(&cache);
        let out = json!({"responses":responses,"trace":*trace.lock().unwrap(),"saved":cache.store().unwrap().get(&cache.key("synthetic","owner","D")).unwrap(),"snapshot":cache.snapshot()});
        assert_eq!(out, expected[name], "소유자 {name}");
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            serde_json::to_string(&expected[name]).unwrap()
        );
        candidates.insert(name.into(), out);
        cache.close().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    {
        let (cache, path) = setup("timeout", 1788292831.0);
        let key = cache.key("synthetic", "timeout", "D");
        let mut old = payload();
        old["dataRevision"] = json!("old");
        cache.store().unwrap().put(&key, &old).unwrap();
        let entered = Arc::new(Event::default());
        let release = Arc::new(Event::default());
        let trace = Arc::new(Mutex::new(Vec::<bool>::new()));
        held(&cache, &entered, &release);
        let source: Source = {
            let trace = trace.clone();
            Arc::new(move |force| {
                trace.lock().unwrap().push(force);
                Ok(payload())
            })
        };
        let responses = vec![
            response(cache.lookup(
                "synthetic",
                "timeout",
                "D",
                source.clone(),
                LookupOptions::default(),
            )),
            response(cache.lookup(
                "synthetic",
                "timeout",
                "D",
                source,
                LookupOptions {
                    cache_ok: Some(Arc::new(|_| Ok(false))),
                    ..LookupOptions::default()
                },
            )),
        ];
        release.signal();
        barrier(&cache);
        let out = json!({"responses":responses,"trace":*trace.lock().unwrap(),"saved":cache.store().unwrap().get(&key).unwrap(),"snapshot":cache.snapshot()});
        assert_eq!(out, expected["timeout"]);
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            serde_json::to_string(&expected["timeout"]).unwrap()
        );
        candidates.insert("timeout".into(), out);
        cache.close().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    {
        let (cache, path) = setup("close", 1788292800.0);
        let entered = Arc::new(Event::default());
        let release = Arc::new(Event::default());
        let worker = {
            let cache = cache.clone();
            let entered = entered.clone();
            let release = release.clone();
            std::thread::spawn(move || {
                response(cache.lookup(
                    "synthetic",
                    "close",
                    "D",
                    Arc::new(move |_| {
                        entered.signal();
                        release.wait();
                        Ok(payload())
                    }),
                    LookupOptions {
                        background: true,
                        ..LookupOptions::default()
                    },
                ))
            })
        };
        entered.wait();
        cache.close().unwrap();
        let before = cache
            .store()
            .unwrap()
            .get(&cache.key("synthetic", "close", "D"))
            .unwrap();
        release.signal();
        let responses = vec![worker.join().unwrap()];
        let saved = cache
            .store()
            .unwrap()
            .get(&cache.key("synthetic", "close", "D"))
            .unwrap();
        // 응답을 받은 시점과 스레드가 종료된 시점은 다르다. 두 번째 종료가 후자를 기다린다.
        cache.close().unwrap();
        let closed = response(cache.store().map(|_| Value::Null));
        let out = json!({"before":before,"responses":responses,"saved":saved,"closed":closed});
        assert_eq!(out, expected["close"]);
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            serde_json::to_string(&expected["close"]).unwrap()
        );
        candidates.insert("close".into(), out);
        std::fs::remove_file(path).unwrap();
    }
    if std::env::var_os("TASK49_RECORD_CANDIDATES").is_some() {
        std::fs::write(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("oracle/lifecycle-candidate.json"),
            serde_json::to_string_pretty(&candidates).unwrap() + "\n",
        )
        .unwrap();
    }
}
