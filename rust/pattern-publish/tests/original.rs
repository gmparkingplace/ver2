use chart_json_compat::{dumps, Layout};
use chart_market_store::MarketStore;
use chart_pattern_api::{result_key, settings, Features};
use chart_pattern_publish::{Family, HorizontalPublisher};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};

fn dump(store: &MarketStore) -> Value {
    store
        .transaction(|tx| {
            let mut out = json!({});
            for table in [
                "entries",
                "revisions",
                "pattern_results",
                "pattern_snapshots",
                "pattern_events",
            ] {
                let mut stmt = tx.prepare(&format!("SELECT * FROM {table} ORDER BY 1,2"))?;
                let count = stmt.column_count();
                let rows = stmt
                    .query_map([], |r| {
                        let mut row = Vec::new();
                        for i in 0..count {
                            row.push(match r.get_ref(i)? {
                                rusqlite::types::ValueRef::Integer(n) => json!(n),
                                rusqlite::types::ValueRef::Text(s) => {
                                    json!(std::str::from_utf8(s).unwrap())
                                }
                                _ => Value::Null,
                            });
                        }
                        Ok(Value::Array(row))
                    })?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                out[table] = rows.into();
            }
            Ok(out)
        })
        .unwrap()
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(
            self.0.is_absolute()
                && self
                    .0
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("chart-publish-rust-")
        );
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn original_twice_and_all_five_tables() {
    replay(false, "original");
}

/// 새 4계열 단일 경로가 기존 수평선 75건을 그대로 재현하는지 실제 엔진으로 확인한다.
#[test]
fn horizontal_family_dispatch_matches_original() {
    replay(true, "dispatch");
}

fn replay(dispatch: bool, label: &str) {
    let first = include_str!("../oracle/first.jsonl");
    assert_eq!(first, include_str!("../oracle/second.jsonl"));
    let root = Temp(
        std::env::temp_dir().join(format!("chart-publish-rust-{label}-{}", std::process::id())),
    );
    fs::create_dir(&root.0).unwrap();
    let mut group = String::new();
    let mut store: Option<Arc<MarketStore>> = None;
    let mut publisher = None;
    let mut path = PathBuf::new();
    let mut count = 0;
    for line in first.lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        let case = &record["case"];
        let id = case["id"].as_str().unwrap();
        if case["group"].as_str().unwrap() != group {
            publisher.take();
            store.take();
            group = case["group"].as_str().unwrap().into();
            path = root.0.join(format!("{group}.sqlite3"));
            let s = Arc::new(MarketStore::open(&path).unwrap());
            publisher = Some(HorizontalPublisher::new(s.clone()));
            store = Some(s);
        }
        let s = store.as_ref().unwrap();
        let p = publisher.as_ref().unwrap();
        let now: DateTime<Utc> = case
            .get("clock")
            .unwrap_or(&case["now"])
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let outcome=match case["op"].as_str().unwrap() {
            "put"=>s.put(case["key"].as_str().unwrap(),&case["value"]).map(|_|Value::Null).map_err(Into::into),
            "trigger"=>s.transaction(|tx|{tx.execute_batch("CREATE TRIGGER reject_snapshot BEFORE INSERT ON pattern_snapshots BEGIN SELECT RAISE(ABORT,'fixture'); END")?;Ok(Value::Null)}).map_err(Into::into),
            "restart"=> {
                publisher.take();store.take();
                let s=Arc::new(MarketStore::open(&path).unwrap());publisher=Some(HorizontalPublisher::new(s.clone()));store=Some(s);Ok(Value::Null)
            }
            "attach"=> if dispatch {
                let features=if case["enabled"].as_bool().unwrap(){Features::parse("horizontal").unwrap()}else{Features::default()};
                p.attach_features(&case["payload"],now,features,case["shared"].as_bool().unwrap())
            } else {
                p.attach(&case["payload"],now,case["enabled"].as_bool().unwrap(),case["shared"].as_bool().unwrap())
            },
            "race"=> {
                let work=if dispatch {p.prepare_family(Family::Horizontal,&case["payload"],now).unwrap()} else {p.prepare(&case["payload"],now).unwrap()};
                let levels=settings(None).unwrap();let key=result_key("TEST",&levels,"horizontal","D").unwrap();
                let mut current=s.pattern_result(&key).unwrap().unwrap();current["sourceFetchedAt"]=case["currentFetchedAt"].clone();
                if let Some(rev)=case.get("currentRevision") {current["dataRevision"]=rev.clone();}
                s.pattern_publish(&key,&mut current,&mut []).unwrap();
                p.publish(work)
            }
            _=> if dispatch {
                p.evaluate_family_with_levels(Family::Horizontal,&case["payload"],now,case.get("levels_override"))
            } else {
                p.evaluate_with_levels(&case["payload"],now,case.get("levels_override"))
            },
        };
        let expected = &record["outcome"];
        if expected.get("error").is_some() {
            let error = outcome.expect_err(id);
            let message = error.to_string();
            assert_eq!(
                message,
                expected["message"].as_str().unwrap(),
                "{id}: {error:?}"
            );
            assert!(!error.to_string().is_empty());
            let _ = error;
        } else {
            let actual = outcome.unwrap_or_else(|e| panic!("{id}: {e:?}"));
            assert_eq!(actual, expected["value"], "{id}: 반환 객체");
            assert_eq!(
                dumps(&actual, Layout::Body).unwrap(),
                expected["text"].as_str().unwrap(),
                "{id}: 반환 텍스트"
            );
        }
        let actual = dump(store.as_ref().unwrap());
        // 각 표를 분리해 SQLite JSON TEXT 원문까지 비교한다.
        for table in [
            "entries",
            "revisions",
            "pattern_results",
            "pattern_snapshots",
            "pattern_events",
        ] {
            assert_eq!(actual[table], record["tables"][table], "{id}: {table}");
        }
        count += 1;
    }
    assert_eq!(count, 75);
    drop(publisher);
    drop(store);
}

#[test]
fn disabled_does_not_read_or_write_invalid_payload() {
    let path = std::env::temp_dir().join(format!(
        "chart-publish-rust-disabled-{}.sqlite3",
        std::process::id()
    ));
    let store = Arc::new(MarketStore::open(&path).unwrap());
    let p = HorizontalPublisher::new(store.clone());
    let stamp = store.publication_stamp().unwrap();
    let now = "2026-02-01T22:00:01+00:00".parse().unwrap();
    assert_eq!(p.attach(&json!({}), now, false, true).unwrap(), json!({}));
    assert_eq!(
        p.attach(&json!({}), now, true, false).unwrap(),
        json!({"patternAnalysis":{"enabled":false,"sourceStatus":"shared-cache-disabled"}})
    );
    assert_eq!(stamp, store.publication_stamp().unwrap());
    drop(p);
    drop(store);
    assert!(
        path.is_absolute()
            && path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("chart-publish-rust-disabled-")
    );
    fs::remove_file(&path).unwrap();
}

#[test]
fn rollback_does_not_remember_failed_computation() {
    let path = std::env::temp_dir().join(format!(
        "chart-publish-rust-rollback-{}.sqlite3",
        std::process::id()
    ));
    let store = Arc::new(MarketStore::open(&path).unwrap());
    let p = HorizontalPublisher::new(store.clone());
    let record: Value = serde_json::from_str(
        include_str!("../oracle/first.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    store.transaction(|tx| {tx.execute_batch("CREATE TRIGGER reject_snapshot BEFORE INSERT ON pattern_snapshots BEGIN SELECT RAISE(ABORT,'fixture'); END")?;Ok(())}).unwrap();
    let now = record["case"]["now"].as_str().unwrap().parse().unwrap();
    assert!(p.evaluate(&record["case"]["payload"], now).is_err());
    assert_eq!(dump(&store)["pattern_events"], json!([]));
    store
        .transaction(|tx| {
            tx.execute_batch("DROP TRIGGER reject_snapshot")?;
            Ok(())
        })
        .unwrap();
    let result = p.evaluate(&record["case"]["payload"], now).unwrap();
    assert_eq!(result["events"].as_array().unwrap().len(), 1);
    assert_eq!(dump(&store)["pattern_events"].as_array().unwrap().len(), 1);
    drop(p);
    drop(store);
    assert!(
        path.is_absolute()
            && path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("chart-publish-rust-rollback-")
    );
    fs::remove_file(path).unwrap();
}
