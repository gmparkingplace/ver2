//! 네 계열 단일 게시 경로의 원본 대조와 대체 주입 시험.
//!
//! 진짜 계산 증거와 대체 주입 증거를 구분한다.
//! - `family_oracle_*`는 실제 원본 기록 중 수평선·미지원·공유 캐시 비활성 경로를
//!   실제 Rust 수평선 엔진으로 재생한다. flag/triangle/structure의 계산 결과는
//!   세 Rust 엔진이 아직 이 크레이트에 연결되지 않아 재생하지 않는다.
//! - `substitute_*`는 게시·조정·재사용 배관만 검증하는 가짜 엔진이다. 원본 계산
//!   동등성의 증거가 아니며, 결과에 `engineSeen` 표식을 남겨 구분한다.
use chart_json_compat::{dumps, Layout};
use chart_market_store::{revision, MarketStore};
use chart_pattern_api::Features;
use chart_pattern_engine::JsonParams;
use chart_pattern_publish::{Family, FamilyEngines, HorizontalPublisher, PatternPublisher};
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
impl Temp {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "chart-publish-families-{label}-{}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(self.0.is_absolute());
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn family(name: &str) -> Family {
    match name {
        "horizontal" => Family::Horizontal,
        "flag" => Family::Flag,
        "triangle" => Family::Triangle,
        "structure" => Family::Structure,
        other => panic!("알 수 없는 계열: {other}"),
    }
}

fn field(name: &str) -> &'static str {
    family(name).field()
}

/// 원본 기록에서 실제 Rust 계산으로 재생할 수 있는 사례인지 판단한다.
fn replayable(case: &Value, outcome: &Value) -> bool {
    let value = &outcome["value"];
    match case["op"].as_str().unwrap() {
        "put" => true,
        "evaluate" => case["family"] == "horizontal" || value["sourceStatus"] == "unsupported",
        "attach" => {
            let gates = case["gates"].as_array().unwrap();
            if !case["shared"].as_bool().unwrap() || gates == &[json!("horizontal")] {
                return true;
            }
            gates
                .iter()
                .all(|gate| value[field(gate.as_str().unwrap())]["sourceStatus"] == "unsupported")
        }
        _ => false,
    }
}

#[test]
fn family_oracle_is_stable_and_named() {
    let first = include_str!("../oracle/families.jsonl");
    let report: Value =
        serde_json::from_str(include_str!("../oracle/families-report.json")).unwrap();
    assert_eq!(report["stable"], json!(true));
    assert_eq!(report["independent_runs"], json!(2));
    assert_eq!(report["records"].as_u64().unwrap(), 51);
    assert_eq!(
        report["files"]["families.jsonl"].as_str().unwrap().len(),
        64
    );
    assert_eq!(
        report["secondRunSha256"].as_str().unwrap().len(),
        64,
        "두 번째 실행 해시가 기록되어야 한다"
    );
    let rows = first
        .lines()
        .map(|line| line.to_string())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 51);
    for line in &rows {
        let record: Value = serde_json::from_str(line).unwrap();
        let group = record["case"]["group"].as_str().unwrap();
        assert!(
            group.contains("flag")
                || group.contains("triangle")
                || group.contains("structure")
                || group.contains("horizontal")
        );
        for table in [
            "entries",
            "revisions",
            "pattern_results",
            "pattern_snapshots",
            "pattern_events",
        ] {
            assert!(record["tables"][table].is_array(), "{group}: {table}");
        }
    }
}

/// 원본에 실제로 기록된 수평선·미지원·공유 캐시 비활성 경로만 재생한다.
/// 계열 계산기가 필요한 나머지 사례는 세지 않고 건너뛴다.
#[test]
fn family_oracle_replays_supported_paths_with_real_horizontal_engine() {
    let oracle = include_str!("../oracle/families.jsonl");
    let root = Temp::new("oracle");
    let mut group = String::new();
    let mut store: Option<Arc<MarketStore>> = None;
    let mut publisher: Option<HorizontalPublisher> = None;
    let mut replayed = 0;
    let mut skipped = 0;
    for line in oracle.lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        let case = &record["case"];
        let outcome = &record["outcome"];
        if case["group"].as_str().unwrap() != group {
            publisher.take();
            store.take();
            group = case["group"].as_str().unwrap().into();
            let opened =
                Arc::new(MarketStore::open(&root.0.join(format!("{group}.sqlite3"))).unwrap());
            publisher = Some(HorizontalPublisher::new(opened.clone()));
            store = Some(opened);
        }
        let current = store.as_ref().unwrap();
        let current_publisher = publisher.as_ref().unwrap();
        let now: DateTime<Utc> = case
            .get("clock")
            .unwrap_or(&case["now"])
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        if !replayable(case, outcome) {
            skipped += 1;
            continue;
        }
        let result = match case["op"].as_str().unwrap() {
            "put" => current
                .put(case["key"].as_str().unwrap(), &case["value"])
                .map(|_| Value::Null)
                .map_err(Into::into),
            "attach" => {
                let gates = case["gates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|gate| gate.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(",");
                let features = Features::parse(&gates).unwrap();
                current_publisher.attach_features(
                    &case["payload"],
                    now,
                    features,
                    case["shared"].as_bool().unwrap(),
                )
            }
            "evaluate" => current_publisher.evaluate_family_with_levels(
                family(case["family"].as_str().unwrap()),
                &case["payload"],
                now,
                case.get("levels_override"),
            ),
            other => panic!("재생할 수 없는 연산: {other}"),
        };
        let id = case["id"].as_str().unwrap();
        if outcome.get("error").is_some() {
            let error = result.expect_err(id);
            assert_eq!(
                error.to_string(),
                outcome["message"].as_str().unwrap(),
                "{id}: 오류"
            );
        } else {
            let actual = result.unwrap_or_else(|error| panic!("{id}: {error:?}"));
            assert_eq!(actual, outcome["value"], "{id}: 반환 객체");
            assert_eq!(
                dumps(&actual, Layout::Body).unwrap(),
                outcome["text"].as_str().unwrap(),
                "{id}: 반환 텍스트"
            );
        }
        let actual = dump(current);
        for table in [
            "entries",
            "revisions",
            "pattern_results",
            "pattern_snapshots",
            "pattern_events",
        ] {
            assert_eq!(actual[table], record["tables"][table], "{id}: {table}");
        }
        replayed += 1;
    }
    assert_eq!(replayed, 16, "실제로 재생한 원본 사례 수");
    assert_eq!(skipped, 35, "계열 엔진이 필요해 건너뛴 사례 수");
}

// ---------------------------------------------------------------------------
// 대체 주입 엔진: 게시 배관만 검증한다. 실제 계열 계산 결과가 아니다.
// ---------------------------------------------------------------------------

fn substitute(
    family: Family,
    candles: &Value,
    params: JsonParams<'_>,
) -> std::result::Result<Value, String> {
    let rows = candles.as_array().ok_or("invalid-candles")?;
    let last = rows.last().ok_or("invalid-candles")?;
    let time = last.get("time").cloned().ok_or("missing-time")?;
    let close = last.get("close").cloned().ok_or("missing-close")?;
    let confirmed = params
        .confirmed_through
        .and_then(Value::as_str)
        .is_some_and(|cutoff| time.as_str().is_some_and(|time| time <= cutoff));
    let rule = format!(
        "{}-{}-v{}",
        family.name(),
        params.timeframe.to_ascii_lowercase(),
        if params.timeframe == "H4" { 3 } else { 2 }
    );
    let event = json!({
        "eventId": revision(&json!([family.name(), "event", time]))
            .map_err(|error| error.to_string())?,
        "patternId": revision(&json!([family.name(), "pattern"]))
            .map_err(|error| error.to_string())?,
        "type": format!("{}-substitute", family.name()),
        "direction": "up",
        "ruleVersion": rule,
        "anchorTime": time,
        "confirmedBarTime": time,
        "barTime": time,
        "close": close,
        "status": "confirmed",
        "eventType": "confirmed"
    });
    let status = if confirmed {
        "confirmed"
    } else if params.provisional {
        "breakout-pending"
    } else {
        "paused"
    };
    let mut pattern = event.clone();
    pattern["status"] = json!(status);
    let patterns = json!([pattern]);
    Ok(json!({
        "symbol": params.symbol,
        "timeframe": params.timeframe,
        "ruleVersion": rule,
        "levels": {},
        "configId": rule,
        "confirmedThrough": params.confirmed_through,
        "timeline": [{
            "barTime": time,
            "confirmed": confirmed,
            "status": "ready",
            "patterns": patterns
        }],
        "events": if confirmed { json!([event]) } else { json!([]) },
        "engineSeen": family.name(),
        "symbolSeen": params.symbol,
        "timeframeSeen": params.timeframe,
        "profileSeen": params.profile,
        "levelsSeen": params.levels.cloned().unwrap_or(Value::Null)
    }))
}

fn flag_engine(candles: &Value, params: JsonParams<'_>) -> std::result::Result<Value, String> {
    substitute(Family::Flag, candles, params)
}
fn triangle_engine(candles: &Value, params: JsonParams<'_>) -> std::result::Result<Value, String> {
    substitute(Family::Triangle, candles, params)
}
fn structure_engine(candles: &Value, params: JsonParams<'_>) -> std::result::Result<Value, String> {
    substitute(Family::Structure, candles, params)
}
fn invalid_engine(_: &Value, _: JsonParams<'_>) -> std::result::Result<Value, String> {
    Err("invalid-ohlcv".into())
}
fn calculation_engine(_: &Value, _: JsonParams<'_>) -> std::result::Result<Value, String> {
    Err("substitute-failure".into())
}

fn substitute_engines() -> FamilyEngines {
    FamilyEngines::new(flag_engine, triangle_engine, structure_engine)
}

fn rows() -> Value {
    Value::Array(
        (0..30)
            .map(|i| {
                let close = 100 + i % 3;
                json!({
                    "time": format!("2026-01-{:02}", i + 1),
                    "open": close,
                    "high": close + 1,
                    "low": close - 1,
                    "close": close,
                    "volume": 100
                })
            })
            .collect(),
    )
}

fn payload(candles: &Value) -> Value {
    let last = candles.as_array().unwrap().last().unwrap()["time"].clone();
    json!({
        "symbol": "TEST",
        "name": "합성😀",
        "tf": "D",
        "candles": candles,
        "dataRevision": revision(candles).unwrap(),
        "fetchedAt": "2026-02-01T22:00:00+00:00",
        "source": "fixture",
        "marketSession": {"state": "closed"},
        "confirmedPolicy": "market-calendar",
        "lastConfirmedTime": last
    })
}

#[test]
fn substitute_engines_are_selected_and_levels_are_ignored() {
    let temp = Temp::new("select");
    let store = Arc::new(MarketStore::open(&temp.0.join("select.sqlite3")).unwrap());
    // 비수평 계열은 이 악성 설정을 읽지 않아야 한다.
    store
        .put(
            "pattern-levels|TEST",
            &json!({"levels":{"support":"not-a-number","resistance":false},"dataRevision":"broken"}),
        )
        .unwrap();
    let publisher = PatternPublisher::with_engines(store.clone(), substitute_engines());
    let data = payload(&rows());
    let now: DateTime<Utc> = "2026-02-01T22:00:01+00:00".parse().unwrap();

    let flag = publisher.evaluate_family(Family::Flag, &data, now).unwrap();
    assert_eq!(flag["engineSeen"], json!("flag"));
    assert_eq!(flag["levelsSeen"], json!({}));
    assert_eq!(flag["symbolSeen"], json!("TEST"));
    assert_eq!(flag["profileSeen"], json!("balanced"));
    assert_eq!(flag["ruleVersion"], json!("flag-d-v2"));
    assert_eq!(flag["events"].as_array().unwrap().len(), 1);

    let triangle = publisher
        .evaluate_family_with_levels(
            Family::Triangle,
            &data,
            now,
            Some(&json!({"support":"also-bad","resistance":false})),
        )
        .unwrap();
    assert_eq!(triangle["engineSeen"], json!("triangle"));
    assert_eq!(
        triangle["levelsSeen"],
        json!({}),
        "비수평 계열은 levels_override도 무시한다"
    );

    let structure = publisher
        .evaluate_family(Family::Structure, &data, now)
        .unwrap();
    assert_eq!(structure["engineSeen"], json!("structure"));
    for key in [
        "flag|TEST|D|flag-d-v2",
        "triangle|TEST|D|triangle-d-v2",
        "structure|TEST|D|structure-d-v2",
    ] {
        assert!(store.pattern_result(key).unwrap().is_some(), "{key}");
    }

    // 같은 게시자에서 수평선은 주입 엔진이 아니라 실제 엔진을 쓴다. 악성 설정은 먼저 실패한다.
    assert!(publisher
        .evaluate_family(Family::Horizontal, &data, now)
        .is_err());
    let clean_path = temp.0.join("clean.sqlite3");
    let clean = Arc::new(MarketStore::open(&clean_path).unwrap());
    let clean_publisher = PatternPublisher::with_engines(clean.clone(), substitute_engines());
    let horizontal = clean_publisher
        .evaluate_family(Family::Horizontal, &data, now)
        .unwrap();
    assert_eq!(horizontal["ruleVersion"], json!("horizontal-d-v1"));
    assert!(horizontal.get("engineSeen").is_none());
}

#[test]
fn attach_features_maps_fields_errors_and_shared_cache() {
    let temp = Temp::new("attach");
    let store = Arc::new(MarketStore::open(&temp.0.join("attach.sqlite3")).unwrap());
    let publisher = PatternPublisher::with_engines(store.clone(), substitute_engines());
    let data = payload(&rows());
    let now: DateTime<Utc> = "2026-02-01T22:00:01+00:00".parse().unwrap();

    let both = publisher
        .attach_features(&data, now, Features::parse("flag,triangle").unwrap(), true)
        .unwrap();
    assert_eq!(both["flagAnalysis"]["engineSeen"], json!("flag"));
    assert_eq!(both["triangleAnalysis"]["engineSeen"], json!("triangle"));
    assert!(both.get("patternAnalysis").is_none());
    assert!(both.get("structureAnalysis").is_none());

    let stamp = store.publication_stamp().unwrap();
    let disabled = publisher
        .attach_features(&data, now, Features::parse("flag,triangle").unwrap(), false)
        .unwrap();
    assert_eq!(
        disabled["flagAnalysis"],
        json!({"enabled":false,"sourceStatus":"shared-cache-disabled"})
    );
    assert_eq!(
        disabled["triangleAnalysis"],
        json!({"enabled":false,"sourceStatus":"shared-cache-disabled"})
    );
    assert_eq!(stamp, store.publication_stamp().unwrap());

    let unsupported = publisher
        .attach_features(
            &json!({"symbol":"^KS11","tf":"D"}),
            now,
            Features::parse("flag").unwrap(),
            true,
        )
        .unwrap();
    assert_eq!(
        unsupported["flagAnalysis"],
        json!({"enabled":true,"timeframe":"D","sourceStatus":"unsupported"})
    );

    let invalid = PatternPublisher::with_engines(
        store.clone(),
        FamilyEngines::new(invalid_engine, triangle_engine, structure_engine),
    )
    .attach_features(&data, now, Features::parse("flag").unwrap(), true)
    .unwrap();
    assert_eq!(invalid["flagAnalysis"]["errorCode"], json!("invalid-data"));

    let calculated = PatternPublisher::with_engines(
        store.clone(),
        FamilyEngines::new(calculation_engine, triangle_engine, structure_engine),
    )
    .attach_features(&data, now, Features::parse("flag").unwrap(), true)
    .unwrap();
    assert_eq!(
        calculated["flagAnalysis"]["errorCode"],
        json!("calculation-error")
    );

    let failing = Arc::new(MarketStore::open(&temp.0.join("storage-error.sqlite3")).unwrap());
    failing
        .transaction(|tx| {
            tx.execute_batch("CREATE TRIGGER reject_snapshot BEFORE INSERT ON pattern_snapshots BEGIN SELECT RAISE(ABORT,'fixture'); END")?;
            Ok(())
        })
        .unwrap();
    let storage = PatternPublisher::with_engines(failing.clone(), substitute_engines())
        .attach_features(&data, now, Features::parse("flag").unwrap(), true)
        .unwrap();
    assert_eq!(storage["flagAnalysis"]["errorCode"], json!("storage-error"));

    let without = PatternPublisher::new(store.clone())
        .attach_features(&data, now, Features::parse("flag").unwrap(), true)
        .unwrap();
    assert_eq!(
        without["flagAnalysis"]["errorCode"],
        json!("engine-unavailable")
    );

    assert_eq!(
        publisher
            .attach_features(&data, now, Features::default(), true)
            .unwrap(),
        data
    );
    assert_eq!(
        publisher
            .attach_features(
                &data,
                now,
                Features::parse("horizontal,flag,structure").unwrap(),
                true
            )
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .filter(|key| key.ends_with("Analysis"))
            .count(),
        3
    );
}

#[test]
fn publish_reuses_revises_and_keeps_basis() {
    let temp = Temp::new("publish");
    let base = payload(&rows());
    let now: DateTime<Utc> = "2026-02-01T22:00:01+00:00".parse().unwrap();
    let later: DateTime<Utc> = "2026-02-01T22:00:03+00:00".parse().unwrap();

    for (index, family) in [Family::Flag, Family::Triangle, Family::Structure]
        .into_iter()
        .enumerate()
    {
        let store =
            Arc::new(MarketStore::open(&temp.0.join(format!("publish-{index}.sqlite3"))).unwrap());
        let publisher = PatternPublisher::with_engines(store.clone(), substitute_engines());
        let first = publisher.evaluate_family(family, &base, now).unwrap();
        assert_eq!(first["events"].as_array().unwrap().len(), 1, "{family:?}");
        assert_eq!(
            store.pattern_events(None, 0, 100, false).unwrap().len(),
            1,
            "{family:?}"
        );
        assert_eq!(
            dump(&store)["pattern_snapshots"].as_array().unwrap().len(),
            1,
            "{family:?}: 최초 사건의 불변 근거"
        );
        let key = format!("{}|TEST|D|{}-d-v2", family.name(), family.name());
        assert!(store.pattern_result(&key).unwrap().is_some(), "{family:?}");
        let stamp = store.publication_stamp().unwrap();

        let repeated = publisher.evaluate_family(family, &base, now).unwrap();
        assert_eq!(repeated["events"], first["events"], "{family:?}");
        assert_eq!(
            stamp,
            store.publication_stamp().unwrap(),
            "{family:?}: 재사용은 재게시하지 않는다"
        );

        let mut corrected = base.clone();
        let last = corrected["candles"].as_array().unwrap().len() - 1;
        corrected["candles"][last]["close"] = json!(104);
        corrected["candles"][last]["high"] = json!(105);
        corrected["dataRevision"] = json!(revision(&corrected["candles"]).unwrap());
        corrected["fetchedAt"] = json!("2026-02-01T22:00:02+00:00");
        publisher
            .evaluate_family(family, &corrected, later)
            .unwrap();
        let events = store.pattern_events(None, 0, 100, false).unwrap();
        assert_eq!(events.len(), 2, "{family:?}");
        assert_eq!(events[1]["eventType"], json!("revised"), "{family:?}");
        assert_ne!(
            events[1]["before"]["close"], events[1]["after"]["close"],
            "{family:?}"
        );
        assert_eq!(
            dump(&store)["pattern_snapshots"].as_array().unwrap().len(),
            2,
            "{family:?}: 수정 사건의 새 근거"
        );
        let revised_stamp = store.publication_stamp().unwrap();

        publisher
            .evaluate_family(family, &corrected, later)
            .unwrap();
        assert_eq!(
            store.pattern_events(None, 0, 100, false).unwrap().len(),
            2,
            "{family:?}"
        );
        assert_eq!(
            revised_stamp,
            store.publication_stamp().unwrap(),
            "{family:?}"
        );
    }

    // 준비 작업은 원 저장소에 묶인다.
    let store = Arc::new(MarketStore::open(&temp.0.join("publish-mismatch.sqlite3")).unwrap());
    let publisher = PatternPublisher::with_engines(store.clone(), substitute_engines());
    let work = publisher.prepare_family(Family::Flag, &base, now).unwrap();
    assert_eq!(work.family(), Family::Flag);
    let other = Arc::new(MarketStore::open(&temp.0.join("other.sqlite3")).unwrap());
    let other_publisher = PatternPublisher::with_engines(other.clone(), substitute_engines());
    assert_eq!(
        other_publisher.publish(work).unwrap_err().to_string(),
        "prepared-store-mismatch"
    );
    assert!(other
        .pattern_events(None, 0, 100, false)
        .unwrap()
        .is_empty());
}

#[test]
fn substitute_session_and_provisional_do_not_fake_events() {
    let temp = Temp::new("eligibility");
    let store = Arc::new(MarketStore::open(&temp.0.join("eligibility.sqlite3")).unwrap());
    let publisher = PatternPublisher::with_engines(store.clone(), substitute_engines());
    let rows = rows();
    let now: DateTime<Utc> = "2026-02-01T22:00:01+00:00".parse().unwrap();

    let mut provisional = payload(&rows);
    let previous = provisional["candles"].as_array().unwrap()[28]["time"].clone();
    provisional["lastConfirmedTime"] = previous;
    provisional["snapshotEligible"] = json!(true);
    provisional["marketSession"] = json!({"state":"open"});
    let pending = publisher
        .evaluate_family(Family::Flag, &provisional, now)
        .unwrap();
    assert_eq!(pending["sourceStatus"], json!("ready"));
    assert!(pending["events"].as_array().unwrap().is_empty());
    assert_eq!(
        pending["timeline"][0]["patterns"][0]["status"],
        json!("breakout-pending")
    );
    assert_eq!(pending["provisionalEligible"], json!(true));

    let mut paused = payload(&rows);
    paused["marketSession"] = json!({"state":"unknown"});
    let stamp = store.publication_stamp().unwrap();
    let paused_out = publisher
        .evaluate_family(Family::Flag, &paused, now)
        .unwrap();
    assert_eq!(paused_out["sourceStatus"], json!("paused"));
    assert!(paused_out["events"].as_array().unwrap().is_empty());
    assert_eq!(
        stamp,
        store.publication_stamp().unwrap(),
        "비적격 입력은 쓰지 않는다"
    );

    let mut unsupported = payload(&rows);
    unsupported["symbol"] = json!("^KS11");
    let out = publisher
        .evaluate_family(Family::Structure, &unsupported, now)
        .unwrap();
    assert_eq!(
        out,
        json!({"enabled":true,"symbol":"^KS11","timeframe":"D","sourceStatus":"unsupported"})
    );
}
