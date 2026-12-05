use chart_json_compat::{dumps, Layout};
use chart_market_store::{snapshot_key, MarketStore, SnapshotReader};
use chart_screener_data::{aware, Clock, SavedSource, ScreenerData};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

struct FixedClock;
impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        aware(&json!("2026-11-30T15:00:00Z")).unwrap()
    }
    fn monotonic(&self) -> f64 {
        10.0
    }
}
fn payload() -> Value {
    include_str!("../oracle/expected.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|v| v["op"] == "prepare")
        .unwrap()["args"]["payload"]
        .clone()
}
#[test]
fn deterministic_prepare_read_and_same_revision_correction_against_original_twice() {
    assert_eq!(
        include_bytes!("../oracle/race-expected.json"),
        include_bytes!("../oracle/race-second.json")
    );
    let data = Arc::new(ScreenerData::new());
    let value = payload();
    data.remember(&value).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let worker_data = data.clone();
    let original = value.clone();
    let worker = thread::spawn(move || {
        worker_data
            .prepare_one("CLMB", "yfinance", true, &FixedClock, |_| {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok::<_, ()>(original)
            })
            .unwrap()
    });
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let codes = vec!["CLMB".into()];
    let now = FixedClock.now();
    let mut observed = json!({"during":data.frames_memory(&codes,"yfinance",now)});
    let busy = data
        .prepare_one(
            "IWM",
            "yfinance",
            true,
            &FixedClock,
            |_| -> Result<Value, ()> { panic!("동시 준비 콜백 금지") },
        )
        .unwrap_err();
    observed["busy"] = json!({"status":busy.status,"reason":busy.reason});
    let before = data.publication_stamp(&codes).unwrap();
    let mut corrected = value;
    corrected["candles"][0]["close"] = 99.into();
    data.remember(&corrected).unwrap();
    observed["replacementDetected"] = (before != data.publication_stamp(&codes).unwrap()).into();
    observed["corrected"] = data.frames_memory(&codes, "yfinance", now);
    release_tx.send(()).unwrap();
    observed["completed"] = worker.join().unwrap();
    observed["after"] = data.frames_memory(&codes, "yfinance", now);
    assert_eq!(
        dumps(&observed, Layout::Body).unwrap(),
        include_str!("../oracle/race-expected.json").trim_end()
    );
}

#[test]
fn opened_store_and_disk_stamp_detect_external_commit_and_missing_never_creates() {
    let path = std::env::temp_dir().join(format!("screener-stamp-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let absent = path.join("missing.sqlite3");
    let mut reader = SnapshotReader::new();
    let before = reader.snapshot_stamp(&absent).unwrap();
    assert_eq!(before, reader.snapshot_stamp(&absent).unwrap());
    assert!(!absent.exists());
    let dbpath = path.join("synthetic.sqlite3");
    let store = MarketStore::open(&dbpath).unwrap();
    let key = snapshot_key("yfinance", "CLMB", "D");
    store.put(&key, &payload()).unwrap();
    let disk_before = reader.snapshot_stamp(&dbpath).unwrap();
    let opened_before = store.publication_stamp().unwrap();
    let data = ScreenerData::new();
    let codes = vec!["CLMB".into()];
    assert_eq!(
        data.frames_saved(
            &codes,
            "yfinance",
            FixedClock.now(),
            SavedSource::Opened(&store)
        )["rows"][0]["status"],
        "ready"
    );
    let db = rusqlite::Connection::open(&dbpath).unwrap();
    let mut updated = payload();
    updated["candles"][0]["close"] = 99.into();
    db.execute(
        "UPDATE entries SET value=? WHERE key=?",
        rusqlite::params![dumps(&updated, Layout::Body).unwrap(), key],
    )
    .unwrap();
    drop(db);
    assert_ne!(disk_before, reader.snapshot_stamp(&dbpath).unwrap());
    assert_ne!(opened_before, store.publication_stamp().unwrap());
    assert_eq!(
        data.frames_saved(
            &codes,
            "yfinance",
            FixedClock.now(),
            SavedSource::Disk(&dbpath)
        )["rows"][0]["frame"]["candles"][0]["close"],
        99
    );
    drop(store);
    reader.close();
    // 이 시험이 만든 절대 임시 경로만 정리한다.
    assert!(
        path.starts_with(std::env::temp_dir())
            && path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("screener-stamp-")
    );
    std::fs::remove_dir_all(path).unwrap();
}
