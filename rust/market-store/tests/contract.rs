use chart_market_store::*;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "chart-market-store-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        // 생성 시 고정한 소유 임시 경로만 지운다.
        assert!(
            self.0.is_absolute()
                && self
                    .0
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("chart-market-store-")
        );
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn oracle(action: &str, path: &Path, cases: Option<&Path>) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let mut cmd = Command::new("python3");
    cmd.arg("-B")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle.py"))
        .arg(root)
        .arg(action)
        .arg(path);
    if let Some(cases) = cases {
        cmd.arg(cases);
    }
    let output = cmd.env("PYTHONDONTWRITEBYTECODE", "1").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn event(id: &str, first: Value, time: Value, rule: &str, snapshot: &str) -> Value {
    json!({"eventId":id,"symbol":"TEST","anchorTime":first,"confirmedBarTime":time,"ruleVersion":rule,"basisSnapshotId":snapshot})
}
fn publish(result: Value, pairs: Vec<(Value, Value)>) -> Value {
    json!({"op":"publish","key":"pattern","result":result,"pairs":pairs})
}
fn cases() -> Vec<Value> {
    let mut cases = vec![json!({"op":"get","key":"missing"})];
    let key = snapshot_key("yfinance", "TEST", "D");
    for i in 0..13 {
        cases.push(json!({"op":"put","key":key,"value":{"dataRevision":format!("r{i}"),"candles":[{"time":"2026-09-07","close":i}],"name":"합성😀","n":null}}));
    }
    cases.push(
        json!({"op":"put","key":key,"value":{"dataRevision":"r5","candles":[],"name":"교체"}}),
    );
    cases.push(json!({"op":"put","key":"other","value":{"dataRevision":"other","keep":true}}));
    cases.push(json!({"op":"get","key":key}));
    cases.push(json!({"op":"read","provider":"yfinance","symbol":"TEST","timeframe":"D"}));
    let good = event(
        "good",
        json!("2026-06-07"),
        json!("2026-09-07"),
        "v1",
        "s-good",
    );
    let old = event(
        "old",
        json!("2026-06-06"),
        json!("2026-08-01"),
        "v1",
        "s-old",
    );
    let future = event(
        "future",
        json!("2026-07-01"),
        json!("2026-09-08"),
        "v1",
        "s-future",
    );
    let reverse = event(
        "reverse",
        json!("2026-09-02"),
        json!("2026-09-01"),
        "v1",
        "s-reverse",
    );
    let rule = event(
        "rule",
        json!("2026-07-01"),
        json!("2026-09-01"),
        "v2",
        "s-rule",
    );
    let zero = json!({"eventId":"zero","poleStartTime":0,"anchorTime":"2026-07-01","barTime":"2026-08-01","ruleVersion":"v1"});
    let null = json!({"eventId":"null","poleStartTime":null,"structureStartTime":"2026-07-01","barTime":"2026-08-01","ruleVersion":"v1"});
    let all = vec![good.clone(), old, future, reverse, rule, zero, null];
    let pairs = all.iter().enumerate().map(|(i,e)| (e.clone(), json!({"snapshotId":e.get("basisSnapshotId").cloned().unwrap_or(json!(format!("extra-{i}"))),"event":e,"candles":[]}))).collect();
    cases.push(publish(
        json!({"symbol":"TEST","timeline":[{"barTime":"2026-09-07"}],"events":all}),
        pairs,
    ));
    let duplicate = json!({"eventId":"good","basisSnapshotId":"discarded","changed":true});
    cases.push(publish(
        json!({"symbol":"TEST","events":[duplicate],"timeline":[{"barTime":"2026-09-08"}]}),
        vec![(duplicate, json!({"snapshotId":"discarded"}))],
    ));
    for id in ["good", "absent"] {
        cases.push(json!({"op":"event","id":id}));
    }
    for id in ["s-good", "discarded", "absent"] {
        cases.push(json!({"op":"snapshot","id":id}));
    }
    cases.extend([
        json!({"op":"events","with_symbol":true}),
        json!({"op":"events","symbol":"TEST","cursor":2,"limit":3}),
        json!({"op":"events","symbol":"OTHER"}),
        json!({"op":"events","limit":0}),
        json!({"op":"events","limit":-1}),
        json!({"op":"recent","symbol":"TEST","limit":1}),
        json!({"op":"recent","symbol":"TEST","rule":"v1","reference":"2026-09-07","limit":2}),
        json!({"op":"recent","symbol":"TEST","rule":"v2","reference":"2026-09-07"}),
        json!({"op":"result","key":"pattern"}),
        json!({"op":"result","key":"absent"}),
        json!({"op":"latest","symbol":"TEST"}),
        json!({"op":"latest","symbol":"TEST","timeframe":"H4"}),
    ]);
    for reference in [
        json!("2026-05-31"),
        json!("2024-05-31"),
        json!("2026-01-31"),
        json!(1788782400),
        json!(-1),
        json!("20260907"),
    ] {
        cases.push(json!({"op":"start","reference":reference}));
    }
    for value in [
        json!({"z":1,"한글":"😀\n\t", "null":null,"a":[true,false,3.0,-0.0,0.00001,1e-7,1e16,1e20]}),
        json!(["test", 123]),
        json!({"x":1e-6,"y":1e15,"n":1e-5,"big":1e30}),
    ] {
        cases.push(json!({"op":"revision","value":value}));
    }
    let intraday = event(
        "intraday",
        json!(1780833600),
        json!(1788782400),
        "intraday",
        "s-intraday",
    );
    cases.push(publish(json!({"symbol":"TEST","timeframe":"H4","timeline":[{"barTime":1788782400}],"events":[intraday]}), vec![(intraday,json!({"snapshotId":"s-intraday"}))]));
    cases.push(json!({"op":"recent","symbol":"TEST","rule":"intraday","reference":1788782400}));
    cases.push(json!({"op":"latest","symbol":"TEST","timeframe":"H4"}));
    cases
}
fn run_rust(path: &Path, cases: &[Value]) -> Value {
    let store = MarketStore::open(path).unwrap();
    let responses: Vec<Value> = cases
        .iter()
        .map(|op| {
            let str_arg = |key: &str| op[key].as_str().unwrap();
            let number =
                |key: &str, default| op.get(key).and_then(Value::as_i64).unwrap_or(default);
            match str_arg("op") {
                "put" => {
                    store.put(str_arg("key"), &op["value"]).unwrap();
                    Value::Null
                }
                "get" => store.get(str_arg("key")).unwrap().unwrap_or(Value::Null),
                "publish" => {
                    let mut result = op["result"].clone();
                    let mut pairs: Vec<(Value, Value)> =
                        serde_json::from_value(op["pairs"].clone()).unwrap();
                    store
                        .pattern_publish(str_arg("key"), &mut result, &mut pairs)
                        .unwrap();
                    json!({"result":result,"pairs":pairs})
                }
                "events" => json!(store
                    .pattern_events(
                        op.get("symbol").and_then(Value::as_str),
                        number("cursor", 0),
                        number("limit", 100),
                        op.get("with_symbol")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                    )
                    .unwrap()),
                "recent" => json!(store
                    .pattern_recent(
                        str_arg("symbol"),
                        number("limit", 20),
                        op.get("rule").and_then(Value::as_str),
                        op.get("reference")
                    )
                    .unwrap()),
                "event" => store
                    .pattern_event(str_arg("id"))
                    .unwrap()
                    .unwrap_or(Value::Null),
                "snapshot" => store
                    .pattern_snapshot(str_arg("id"))
                    .unwrap()
                    .unwrap_or(Value::Null),
                "result" => store
                    .pattern_result(str_arg("key"))
                    .unwrap()
                    .unwrap_or(Value::Null),
                "latest" => store
                    .pattern_latest_date(
                        str_arg("symbol"),
                        op.get("timeframe").and_then(Value::as_str).unwrap_or("D"),
                    )
                    .unwrap()
                    .unwrap_or(Value::Null),
                "start" => pattern_window_start(&op["reference"]).unwrap(),
                "revision" => revision(&op["value"]).unwrap().into(),
                "read" => read_snapshot(
                    path,
                    str_arg("provider"),
                    str_arg("symbol"),
                    str_arg("timeframe"),
                )
                .unwrap()
                .unwrap_or(Value::Null),
                _ => unreachable!(),
            }
        })
        .collect();
    drop(store);
    json!({"responses":responses,"database":oracle("dump",path,None)})
}
#[test]
fn python_twice_rust_and_cross_read() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let missing: Vec<_> = ["market_store.py", "market_cache.py", "pattern_window.py"]
        .into_iter()
        .filter(|name| !root.join("scripts").join(name).exists())
        .collect();
    if !missing.is_empty() {
        eprintln!("건너뜀: 기존 언어 삭제됨(백업·동결 기록은 verification에 있음): {missing:?}");
        return;
    }
    let temp = Temp::new();
    let mut cases = cases();
    cases.push(json!({"op":"revision","value":"\u{7f}\u{80}\u{2028}"}));
    let mut seed = 0x123456789abcdef0u64;
    let mut numbers = Vec::new();
    for _ in 0..4096 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let value = f64::from_bits(seed);
        if value.is_finite() {
            numbers.push(json!(value));
        }
    }
    cases.push(json!({"op":"revision","value":numbers}));
    // 원문 숫자를 f64나 i64로 평준화하지 않고 두 독립 원본 DB에 넣는다.
    let boundary: Value = serde_json::from_str(r#"{"z":[1000000000000000.25,1000000000000000.75,-0.0,1e-7,5e-324],"큰정수":987654321098765432109876543210,"😀":"\u007f\u001f","dataRevision":"tie"}"#).unwrap();
    cases.extend([
        json!({"op":"revision","value":boundary}),
        json!({"op":"put","key":"numbers","value":boundary}),
        json!({"op":"get","key":"numbers"}),
    ]);
    println!(
        "원본 2회·Rust 대조 연산 {}개, 추가 유한 실수 {}개",
        cases.len(),
        numbers.len()
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let sources: Vec<_> = ["market_store.py", "market_cache.py", "pattern_window.py"]
        .into_iter()
        .map(|name| {
            let path = root.join("scripts").join(name);
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    let input = temp.path("cases.json");
    fs::write(&input, serde_json::to_vec(&cases).unwrap()).unwrap();
    let py1 = temp.path("py1.db");
    let py2 = temp.path("py2.db");
    let rust = temp.path("rust.db");
    let first = oracle("run", &py1, Some(&input));
    let second = oracle("run", &py2, Some(&input));
    assert_eq!(first, second, "원본 두 번 실행이 다름");
    let actual = run_rust(&rust, &cases);
    for (i, (old, new)) in first["responses"]
        .as_array()
        .unwrap()
        .iter()
        .zip(actual["responses"].as_array().unwrap())
        .enumerate()
    {
        assert_eq!(old, new, "{}: {}", i, cases[i]);
    }
    assert_eq!(first["database"], actual["database"]);
    for (path, before) in sources {
        assert_eq!(
            before,
            fs::read(&path).unwrap(),
            "원본 소스 변경: {}",
            path.display()
        );
    }
    let before = fs::read(&py1).unwrap();
    assert_eq!(
        read_snapshot(&py1, "yfinance", "TEST", "D").unwrap(),
        Some(oracle("read", &rust, None))
    );
    assert_eq!(before, fs::read(&py1).unwrap(), "원본 합성 DB가 변경됨");
    let restarted = MarketStore::open(&rust).unwrap();
    assert_eq!(
        restarted
            .get(&snapshot_key("yfinance", "TEST", "D"))
            .unwrap(),
        read_snapshot(&py1, "yfinance", "TEST", "D").unwrap()
    );
    assert_eq!(
        restarted.pattern_event("good").unwrap(),
        Some(event(
            "good",
            json!("2026-06-07"),
            json!("2026-09-07"),
            "v1",
            "s-good"
        ))
    );
}
#[test]
fn transactions_fail_without_partial_publication() {
    let temp = Temp::new();
    let path = temp.path("rollback.db");
    let store = MarketStore::open(&path).unwrap();
    store
        .put("k", &json!({"dataRevision":"old","keep":true}))
        .unwrap();
    assert!(store.put("k", &json!({"missing":"dataRevision"})).is_err());
    let overflow: Value =
        serde_json::from_str(r#"{"dataRevision":987654321098765432109876543210}"#).unwrap();
    assert!(store.put("k", &overflow).is_err());
    assert_eq!(
        store.get("k").unwrap(),
        Some(json!({"dataRevision":"old","keep":true}))
    );
    let external = Connection::open(&path).unwrap();
    external.execute_batch("CREATE TRIGGER reject_revision BEFORE INSERT ON revisions BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(store.put("k", &json!({"dataRevision":"new"})).is_err());
    assert_eq!(store.get("k").unwrap().unwrap()["dataRevision"], "old");
    external.execute_batch("CREATE TRIGGER reject_snapshot BEFORE INSERT ON pattern_snapshots BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    let e = event("event", json!("2026-06-07"), json!("2026-09-07"), "v1", "s");
    let mut result = json!({"symbol":"TEST","events":[e]});
    assert!(store
        .pattern_publish("p", &mut result, &mut [(e, json!({"snapshotId":"s"}))])
        .is_err());
    assert!(store
        .pattern_events(None, 0, 100, false)
        .unwrap()
        .is_empty());
    assert!(store.pattern_result("p").unwrap().is_none());
    external
        .execute_batch("DROP TRIGGER reject_snapshot;")
        .unwrap();
    let a = json!({"eventId":"a"});
    let b = json!({"eventId":"b"});
    assert!(store
        .pattern_publish(
            "p",
            &mut result,
            &mut [
                (a, json!({"snapshotId":"same"})),
                (b, json!({"snapshotId":"same"}))
            ]
        )
        .is_err());
    assert!(store.pattern_event("a").unwrap().is_none());
    assert!(store.pattern_snapshot("same").unwrap().is_none());
    let fail: Result<()> = store.transaction(|tx| {
        tx.execute("INSERT INTO entries VALUES ('tx','{}')", [])?;
        Err(StoreError::InvalidInput("fixture"))
    });
    assert!(fail.is_err());
    assert!(store.get("tx").unwrap().is_none());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let missing: Vec<_> = ["market_store.py", "market_cache.py", "pattern_window.py"]
        .into_iter()
        .filter(|name| !root.join("scripts").join(name).exists())
        .collect();
    if !missing.is_empty() {
        eprintln!("원본 대조만 건너뜀: 기존 언어 삭제됨(백업·동결 기록은 verification에 있음): {missing:?}; Rust 롤백 단언은 수행함");
        return;
    }
    let first = oracle("failures", &temp.path("pyfail1.db"), None);
    let second = oracle("failures", &temp.path("pyfail2.db"), None);
    assert_eq!(first, second);
    assert_eq!(
        first,
        json!({"failed":[true,true,true,true,true],"entry":store.get("k").unwrap(),"events":store.pattern_events(None,0,100,false).unwrap(),"result":store.pattern_result("p").unwrap(),"snapshot":store.pattern_snapshot("same").unwrap()})
    );
}
#[test]
fn publication_and_read_only_stamps_detect_wal_commits_and_replacement() {
    let temp = Temp::new();
    let path = temp.path("stamps.db");
    let mut reader = SnapshotReader::new();
    let absent = reader.snapshot_stamp(&path).unwrap();
    assert!(!path.exists());
    assert_eq!(absent, reader.snapshot_stamp(&path).unwrap());
    let store = MarketStore::open(&path).unwrap();
    let own = store.publication_stamp().unwrap();
    let disk = reader.snapshot_stamp(&path).unwrap();
    assert_eq!(disk, reader.snapshot_stamp(&path).unwrap());
    store.put("key", &json!({"dataRevision":"1"})).unwrap();
    let own2 = store.publication_stamp().unwrap();
    assert_eq!(own.identity, own2.identity);
    assert_ne!(own.total_changes, own2.total_changes);
    assert_ne!(disk, reader.snapshot_stamp(&path).unwrap());
    let mut external = Connection::open(&path).unwrap();
    let prior = store.publication_stamp().unwrap();
    let disk2 = reader.snapshot_stamp(&path).unwrap();
    let tx = external.transaction().unwrap();
    tx.execute("UPDATE entries SET value='{}'", []).unwrap();
    assert_eq!(prior, store.publication_stamp().unwrap());
    assert_eq!(disk2, reader.snapshot_stamp(&path).unwrap());
    tx.commit().unwrap();
    assert_ne!(
        prior.data_version,
        store.publication_stamp().unwrap().data_version
    );
    assert_ne!(disk2, reader.snapshot_stamp(&path).unwrap());
    drop(external);
    drop(store);
    reader.close();
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "journal_mode", "DELETE").unwrap();
    drop(db);
    let original = reader.snapshot_stamp(&path).unwrap();
    let replacement = temp.path("replacement.db");
    let db = Connection::open(&replacement).unwrap();
    db.execute_batch(
        "PRAGMA user_version=2; CREATE TABLE entries(key TEXT PRIMARY KEY,value TEXT);",
    )
    .unwrap();
    drop(db);
    fs::rename(&replacement, &path).unwrap();
    assert_ne!(original, reader.snapshot_stamp(&path).unwrap());
    reader.close();
    let old = temp.path("removed.db");
    fs::rename(&path, &old).unwrap();
    assert!(matches!(
        reader.snapshot_stamp(&path).unwrap(),
        SnapshotStamp::Absent { .. }
    ));
}
#[test]
fn read_only_is_exact_and_never_creates_or_migrates() {
    let temp = Temp::new();
    let missing = temp.path("not-created/sub.db");
    assert_eq!(
        read_snapshot(&missing, "yfinance", "TEST", "D").unwrap(),
        None
    );
    assert!(!temp.path("not-created").exists());
    assert_eq!(
        read_snapshot(&temp.0, "yfinance", "TEST", "D").unwrap(),
        None
    );
    for version in [0, 1, 3, 99] {
        let path = temp.path(&format!("v{version}.db"));
        let db = Connection::open(&path).unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
        drop(db);
        let before = fs::read(&path).unwrap();
        assert!(
            matches!(read_snapshot(&path,"yfinance","TEST","D"),Err(StoreError::UnsupportedSchema{version:v,backup_required:false}) if v==version)
        );
        assert_eq!(before, fs::read(&path).unwrap());
    }
    let path = temp.path("exact.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "PRAGMA user_version=2; CREATE TABLE entries(key TEXT PRIMARY KEY,value TEXT);",
    )
    .unwrap();
    db.execute(
        "INSERT INTO entries VALUES (?,?)",
        params![snapshot_key("yfinance", "TEST", "D"), "{\"kept\":true}"],
    )
    .unwrap();
    drop(db);
    let before = fs::read(&path).unwrap();
    assert_eq!(
        read_snapshot(&path, "yfinance", "TEST", "D").unwrap(),
        Some(json!({"kept":true}))
    );
    assert!(read_snapshot(&path, "toss", "TEST", "D").unwrap().is_none());
    assert!(read_snapshot(&path, "yfinance", "TEST", "W")
        .unwrap()
        .is_none());
    assert_eq!(before, fs::read(&path).unwrap());
    let db = Connection::open(&path).unwrap();
    db.execute("UPDATE entries SET value='broken'", []).unwrap();
    drop(db);
    assert!(matches!(
        read_snapshot(&path, "yfinance", "TEST", "D"),
        Err(StoreError::Json(_))
    ));
    let corrupt = temp.path("corrupt.db");
    fs::write(&corrupt, b"not a database").unwrap();
    assert!(read_snapshot(&corrupt, "yfinance", "TEST", "D").is_err());
    assert_eq!(fs::read(&corrupt).unwrap(), b"not a database");
}
#[test]
fn migration_backup_includes_live_wal_and_preserves_old_backup() {
    let temp = Temp::new();
    let path = temp.path("legacy.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE entries(key TEXT PRIMARY KEY,value TEXT NOT NULL); PRAGMA user_version=1; INSERT INTO entries VALUES ('fixture','{\"keep\":true}');").unwrap();
    assert!(temp.path("legacy.db-wal").metadata().unwrap().len() > 0);
    let preexisting = temp.path("legacy.db.schema1.bak");
    fs::write(&preexisting, b"existing-backup").unwrap();
    let store = MarketStore::open(&path).unwrap();
    assert_eq!(store.get("fixture").unwrap(), Some(json!({"keep":true})));
    assert_eq!(fs::read(&preexisting).unwrap(), b"existing-backup");
    let backups: Vec<_> = fs::read_dir(&temp.0)
        .unwrap()
        .map(|p| p.unwrap().path())
        .filter(|p| p.extension().is_some_and(|v| v == "bak") && *p != preexisting)
        .collect();
    assert_eq!(backups.len(), 1);
    let backup =
        Connection::open_with_flags(&backups[0], rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(
        backup
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        backup
            .query_row("SELECT value FROM entries", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "{\"keep\":true}"
    );
    assert_eq!(
        backup
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='pattern_events'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    drop(backup);
    drop(store);
    drop(db);
    let restarted = MarketStore::open(&path).unwrap();
    assert_eq!(
        restarted.get("fixture").unwrap(),
        Some(json!({"keep":true}))
    );
    drop(restarted);
    assert_eq!(
        fs::read_dir(&temp.0)
            .unwrap()
            .filter(|p| p
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "bak"))
            .count(),
        2
    );
    let unsupported = temp.path("future.db");
    let db = Connection::open(&unsupported).unwrap();
    db.execute_batch("PRAGMA user_version=3; CREATE TABLE keep(value TEXT); INSERT INTO keep VALUES ('unchanged');").unwrap();
    drop(db);
    let before = fs::read(&unsupported).unwrap();
    assert!(matches!(
        MarketStore::open(&unsupported),
        Err(StoreError::UnsupportedSchema {
            backup_required: true,
            ..
        })
    ));
    assert_eq!(before, fs::read(&unsupported).unwrap());
}
#[test]
fn invalid_window_references_fail() {
    for reference in [
        json!(true),
        json!(null),
        json!(1.5),
        json!("2026-02-30"),
        json!("0001-01-01"),
        json!(i64::MAX),
    ] {
        assert!(pattern_window_start(&reference).is_err(), "{reference}");
    }
}
