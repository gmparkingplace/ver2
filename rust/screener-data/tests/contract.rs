use chart_json_compat::{dumps, Layout};
use chart_screener_data::{aware, codes_from_query, symbol, Clock, SavedSource, ScreenerData};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn records() -> Vec<Value> {
    include_str!("../oracle/expected.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}
fn dt(value: &Value) -> DateTime<Utc> {
    aware(value).unwrap()
}
struct FixedClock {
    now: DateTime<Utc>,
    tick: f64,
}
impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.now
    }
    fn monotonic(&self) -> f64 {
        self.tick
    }
}
struct Temp(PathBuf);
static IDS: AtomicU64 = AtomicU64::new(0);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "screener-data-{}-{}",
            std::process::id(),
            IDS.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn frozen_original_objects_and_wire_all_cases() {
    assert_eq!(
        include_bytes!("../oracle/expected.jsonl"),
        include_bytes!("../oracle/second.jsonl")
    );
    let prepare = ScreenerData::new();
    let mut count = 0;
    for record in records() {
        let args = &record["args"];
        let result = match record["op"].as_str().unwrap() {
            "symbol" => match symbol(&args["value"]) {
                Ok(v) => json!({"ok":v}),
                Err(e) => json!({"error":{"status":e.status,"reason":e.reason}}),
            },
            "query" => match codes_from_query(args["query"].as_str().unwrap()) {
                Ok(v) => json!({"ok":v}),
                Err(e) => json!({"error":{"status":e.status,"reason":e.reason}}),
            },
            "frames" => {
                let codes: Vec<String> = args["codes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().into())
                    .collect();
                json!({"ok":ScreenerData::new().frames_with(&codes,args["provider"].as_str().unwrap(),dt(&args["now"]),|code|Ok::<_,()>(args["payloads"].get(code).cloned()))})
            }
            "memory" => {
                let data = ScreenerData::new();
                for payload in args["payloads"].as_array().unwrap() {
                    data.remember(payload).unwrap();
                }
                let codes: Vec<String> = args["codes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().into())
                    .collect();
                json!({"ok":data.frames_memory(&codes,"yfinance",dt(&args["now"]))})
            }
            "disk" => {
                let temporary = Temp::new();
                let path = temporary.0.join("cache.sqlite3");
                let db = Connection::open(&path).unwrap();
                db.execute_batch(
                    "PRAGMA user_version=2;CREATE TABLE entries(key TEXT PRIMARY KEY,value TEXT)",
                )
                .unwrap();
                for entry in args["entries"].as_array().unwrap() {
                    let body = entry[1]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| dumps(&entry[1], Layout::Body).unwrap());
                    db.execute(
                        "INSERT INTO entries VALUES (?,?)",
                        params![entry[0].as_str().unwrap(), body],
                    )
                    .unwrap();
                }
                drop(db);
                let before = std::fs::read(&path).unwrap();
                let codes: Vec<String> = args["codes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().into())
                    .collect();
                let result = ScreenerData::new().frames_saved(
                    &codes,
                    "yfinance",
                    dt(&args["now"]),
                    SavedSource::Disk(&path),
                );
                assert_eq!(before, std::fs::read(&path).unwrap());
                assert_eq!(std::fs::read_dir(&temporary.0).unwrap().count(), 1);
                json!({"ok":result})
            }
            "prepare" => {
                let clock = FixedClock {
                    now: dt(&args["now"]),
                    tick: args["tick"].as_f64().unwrap(),
                };
                match prepare.prepare_one(
                    args["code"].as_str().unwrap(),
                    "yfinance",
                    true,
                    &clock,
                    |_| {
                        if args["fail"].as_bool().unwrap() {
                            Err("secret token=hidden")
                        } else {
                            Ok(args["payload"].clone())
                        }
                    },
                ) {
                    Ok(v) => json!({"ok":v}),
                    Err(e) => json!({"error":{"status":e.status,"reason":e.reason}}),
                }
            }
            "field_order" | "source" => continue,
            op => panic!("알 수 없는 기록: {op}"),
        };
        count += 1;
        assert_eq!(result, record["result"], "사례 {count}: {}", record["op"]);
        assert_eq!(
            dumps(&result, Layout::Body).unwrap(),
            record["wire"].as_str().unwrap(),
            "전송 사례 {count}: {}",
            record["op"]
        );
    }
    assert_eq!(count, 94);
}

#[test]
fn disk_absent_old_schema_and_unsupported_provider_never_create() {
    let temp = Temp::new();
    let path = temp.0.join("never.sqlite3");
    let data = ScreenerData::new();
    let now = dt(&json!("2026-11-30T15:00:00Z"));
    let codes = vec!["CLMB".into()];
    assert_eq!(
        data.frames_saved(&codes, "yfinance", now, SavedSource::Disk(&path))["rows"][0]["status"],
        "missing"
    );
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(&temp.0).unwrap().count(), 0);
    let db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA user_version=1;CREATE TABLE entries(key TEXT,value TEXT)")
        .unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    assert_eq!(
        data.frames_saved(&codes, "yfinance", now, SavedSource::Disk(&path))["rows"][0]["reason"],
        "saved-frame-unreadable"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let result = data.frames_with(&codes, "toss", now, |_| -> Result<Option<Value>, ()> {
        panic!("미지원 공급처 읽기 금지")
    });
    assert_eq!(result["rows"][0]["reason"], "unsupported-provider-mode");
}

#[test]
fn memory_copy_publication_replacement_and_read_does_not_refresh_lru() {
    let data = ScreenerData::new();
    let now = dt(&json!("2026-11-30T15:00:00Z"));
    let payload = records()
        .into_iter()
        .find(|v| v["op"] == "prepare")
        .unwrap()["args"]["payload"]
        .clone();
    let mut original = payload.clone();
    data.remember(&original).unwrap();
    let codes = vec!["CLMB".into()];
    let first = data.publication_stamp(&codes).unwrap();
    original["candles"][0]["close"] = 99.into();
    assert_ne!(
        data.frames_memory(&codes, "yfinance", now)["rows"][0]["frame"]["candles"][0]["close"],
        99
    );
    data.remember(&original).unwrap();
    assert_ne!(first, data.publication_stamp(&codes).unwrap());
    for i in 0..63 {
        let mut p = payload.clone();
        p["symbol"] = format!("A{i}").into();
        data.remember(&p).unwrap();
    }
    data.frames_memory(&codes, "yfinance", now);
    let mut p = payload.clone();
    p["symbol"] = "LAST".into();
    data.remember(&p).unwrap();
    assert_eq!(data.publication_stamp(&codes).unwrap(), vec![None]);
    for change in [
        json!({"source":"toss"}),
        json!({"tf":"W"}),
        json!({"candles":[]}),
    ] {
        let mut p = payload.clone();
        for (k, v) in change.as_object().unwrap() {
            p[k] = v.clone();
        }
        data.remember(&p).unwrap();
        assert_eq!(data.publication_stamp(&codes).unwrap(), vec![None]);
    }
}

#[test]
fn explicit_provider_redaction_single_flight_and_published_before_completion() {
    let data = ScreenerData::new();
    let now = dt(&json!("2026-11-30T15:00:00Z"));
    let clock = FixedClock { now, tick: 10.0 };
    let never = |_: &str| -> Result<Value, ()> { panic!("콜백 금지") };
    assert_eq!(
        data.prepare_one("CLMB", "yfinance", false, &clock, never)
            .unwrap_err()
            .status,
        403
    );
    assert_eq!(
        data.prepare_one("CLMB", "toss", true, &clock, never)
            .unwrap_err()
            .status,
        409
    );
    let payload = records()
        .into_iter()
        .find(|v| v["op"] == "prepare")
        .unwrap()["args"]["payload"]
        .clone();
    let result = data
        .prepare_one("CLMB", "yfinance", true, &clock, |_| {
            assert_eq!(
                data.prepare_one("OTHER", "yfinance", true, &clock, never)
                    .unwrap_err()
                    .reason,
                "prepare-busy"
            );
            Ok::<_, ()>(payload.clone())
        })
        .unwrap();
    assert_eq!(result["rows"][0]["status"], "ready");
    let codes = vec!["CLMB".into()];
    assert_eq!(
        data.frames_memory(&codes, "yfinance", now)["rows"][0]["status"],
        "ready"
    );
    let error = data
        .prepare_one("BAD", "yfinance", true, &clock, |_| {
            Err::<Value, _>("secret /home/key")
        })
        .unwrap_err();
    assert_eq!(
        error.body(),
        json!({"error":"prepare-unavailable","kind":"prepare-unavailable"})
    );
    // 실패해도 3초 쿨다운은 남으며 잠금은 해제된다.
    assert_eq!(
        data.prepare_one("BAD", "yfinance", true, &clock, never)
            .unwrap_err()
            .status,
        429
    );
    assert!(data
        .prepare_one("IWM", "yfinance", true, &clock, |_| Ok::<_, ()>(payload))
        .is_ok());
}
