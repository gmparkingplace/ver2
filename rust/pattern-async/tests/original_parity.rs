//! `verification/data/run-a.jsonl`의 두 번 기록을 원본 동작의 기준으로 재생한다.
//! 첫 부분은 지문 21건, 뒤이어 작업 등록부·HTTP·고정 설정 사례를 검사한다.

mod common;

use chart_offline_server::Request;
use chart_pattern_async::{
    attach_frozen, context, fingerprint, AsyncPatterns, Context, Error, Family, FeatureSlot,
    PatternJobsApi, PatternServices,
};
use chrono::DateTime;
use common::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn base_clock() -> f64 {
    DateTime::parse_from_rfc3339("2026-11-14T00:00:00+00:00")
        .expect("기준 시각")
        .timestamp() as f64
}

#[test]
fn fingerprints_match_the_original_two_runs() {
    let rows = records();
    let base = base_clock();
    let cases: Vec<(&str, Value, Context, f64)> = vec![
        (
            "base",
            payload(json!({})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "dataRevision",
            payload(json!({"dataRevision": "r2"})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "snapshotId",
            payload(json!({"snapshotId": "s2"})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "fresh-90",
            payload(json!({})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            90.0,
        ),
        (
            "fresh-90.0001",
            payload(json!({"fetchedAt": "2026-11-13T23:58:29.999900+00:00"})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            90.0001,
        ),
        (
            "fresh-future",
            payload(json!({"fetchedAt": "2026-11-14T00:00:01+00:00"})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            -1.0,
        ),
        (
            "fresh-missing",
            payload(json!({"fetchedAt": null})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "fresh-invalid",
            payload(json!({"fetchedAt": "not-a-time"})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "session-missing",
            payload(json!({"marketSession": null})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "session-partial",
            payload(json!({"marketSession": {"state": "open", "scope": "us"}})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "levels-none",
            payload(json!({})),
            frozen(horizontal(), true, None),
            0.0,
        ),
        (
            "levels-float",
            payload(json!({})),
            frozen(
                horizontal(),
                true,
                Some(json!({"support": 25.0, "resistance": 30.5})),
            ),
            0.0,
        ),
        (
            "levels-small",
            payload(json!({})),
            frozen(
                horizontal(),
                true,
                Some(json!({"support": 1e-05, "resistance": 1e20})),
            ),
            0.0,
        ),
        (
            "levels-big",
            payload(json!({})),
            frozen(
                horizontal(),
                true,
                Some(json!({"support": 1234567890123456789_i64, "resistance": 0.1 + 0.2})),
            ),
            0.0,
        ),
        (
            "levels-negative-zero",
            payload(json!({})),
            frozen(
                horizontal(),
                true,
                Some(json!({"support": -0.0, "resistance": 1.0})),
            ),
            0.0,
        ),
        (
            "shared-false",
            payload(json!({})),
            frozen(horizontal(), false, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "features-five",
            payload(json!({})),
            frozen(
                vec![
                    FeatureSlot::new("patternAnalysis", Family::Horizontal),
                    FeatureSlot::new("flagAnalysis", Family::Flag),
                    FeatureSlot::new("triangleAnalysis", Family::Triangle),
                    FeatureSlot::new("structureAnalysis", Family::Structure),
                    FeatureSlot::new("structureEvidenceV2", Family::Evidence),
                ],
                true,
                Some(json!({"version": 1})),
            ),
            0.0,
        ),
        (
            "unicode-symbol",
            payload(json!({"symbol": "삼성전자"})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "escaped-source",
            payload(json!({"source": "yf\"\\\n\u{1}"})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "ignored-response-fields",
            payload(json!({"cacheHit": true, "cacheAge": 3.5})),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
        (
            "candles-float",
            payload(
                json!({"candles": [{"time": "2026-11-13", "open": 10.5, "high": 12.25, "low": 9.75, "close": 11.125, "volume": 50.0}]}),
            ),
            frozen(horizontal(), true, Some(json!({"version": 1}))),
            0.0,
        ),
    ];
    for (name, data, context, delta) in cases {
        let expected = record(&rows, "fingerprint", name)["digest"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: digest 없음"));
        let actual = fingerprint(&data, &context, base + delta)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(actual, expected, "지문 불일치: {name}");
    }
}

fn id_of(output: &Value) -> &str {
    output["patternJob"]["id"].as_str().expect("작업 ID")
}

#[test]
fn limits_and_defaults_match() {
    let rows = records();
    for (name, max_jobs, max_queue, ttl) in [
        ("max_jobs=0", 0, 16, 300.0),
        ("max_queue=0", 64, 0, 300.0),
        ("ttl=0", 64, 16, 0.0),
        ("ttl=-1", 64, 16, -1.0),
    ] {
        let services = Arc::new(TestServices::new());
        let options = options(&Ids::new(0), &ClockCell::new(0.0), max_jobs, max_queue, ttl);
        let error = match AsyncPatterns::with_options(services, options) {
            Err(error) => error,
            Ok(_) => panic!("{name}: 제한을 받아들였다"),
        };
        assert_eq!(error.to_string(), record(&rows, "limits", name)["message"]);
    }
    let jobs = AsyncPatterns::new(Arc::new(TestServices::new()));
    assert_eq!(jobs.max_jobs(), 64);
    assert_eq!(jobs.max_queue(), 16);
    assert_eq!(jobs.ttl(), 300.0);
    jobs.shutdown(false, None);
}

#[test]
fn submit_is_deduplicated_and_snapshot_isolated() {
    let rows = records();
    let gate = Gate::new();
    let base = gate.attach();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&seen);
    let calculate: chart_pattern_async::AttachFn = Arc::new(move |data| {
        let mut result = base(data)?;
        if let Ok(mut seen) = recorder.lock() {
            seen.push(data.clone());
        }
        result["patternAnalysis"]["candles"][0]["close"] = json!(123);
        Ok(result)
    });
    let ids = Ids::new(0);
    let clock = ClockCell::new(1000.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
        .expect("작업함")
        .with_context_fn(Arc::new(|_| {
            Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
        }))
        .with_attach_fn(calculate);
    let data = payload(json!({}));
    let original = data.clone();
    let one = jobs.attach(&data).expect("첫 제출");
    gate.wait_entered();
    let two = jobs.attach(&data.clone()).expect("중복 제출");
    let pending = record(&rows, "dedup", "pending");
    assert_eq!(one, pending["one"]);
    assert_eq!(two, pending["two"]);
    assert_eq!(one["patternAnalysis"]["sourceStatus"], "computing");
    assert_eq!(one["patternAnalysis"]["sourceFetchedAt"], data["fetchedAt"]);
    assert_eq!(
        one["patternJob"],
        json!({"id": id_of(&one), "state": "pending", "retryAfterMs": 300})
    );
    assert_eq!(id_of(&one), id_of(&two));
    assert_eq!(data, original);
    let ident = id_of(&one).to_string();
    let dedup_state = jobs.snapshot();
    assert_eq!(dedup_state["order"], json!([ident]));
    assert_eq!(
        dedup_state["keys"].as_object().map(|keys| keys.len()),
        Some(1)
    );
    assert_eq!(
        dedup_state["keys"]
            .as_object()
            .and_then(|keys| keys.values().next()),
        Some(&json!(ident))
    );
    let pending_get = jobs.get(&ident).expect("조회").expect("있음");
    assert_eq!(
        pending_get["identity"],
        record(&rows, "dedup", "get-pending")["identity"]
    );
    assert!(pending_get.get("fields").is_none());

    let mut changed = data.clone();
    changed["candles"][0]["close"] = json!(19);
    gate.release();
    jobs.join();
    let ready = jobs.get(&ident).expect("조회").expect("있음");
    let expected_ready = record(&rows, "dedup", "ready");
    assert_eq!(ready["state"], "ready");
    assert_eq!(
        ready["fields"]["patternAnalysis"]["timeline"],
        json!(["r1"])
    );
    assert_eq!(
        ready["fields"]["patternAnalysis"]["candles"][0]["close"],
        123
    );
    assert_eq!(
        seen.lock()
            .map(|seen| seen.as_slice().to_vec())
            .unwrap_or_default(),
        expected_ready["seen"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    );
    assert_eq!(one["candles"][0]["close"], 11);
    assert_eq!(original["candles"][0]["close"], 11);
    let mut copy = ready.clone();
    copy["fields"]["patternAnalysis"]["timeline"] = json!(["changed"]);
    let again_get = jobs.get(&ident).expect("조회").expect("있음");
    assert_eq!(
        again_get["fields"]["patternAnalysis"]["timeline"],
        json!(["r1"])
    );
    let again = jobs.attach(&original).expect("재제출");
    let expected_again = record(&rows, "dedup", "ready-dedup")["value"].clone();
    assert_eq!(again, expected_again);
    assert_eq!(again["patternAnalysis"]["sourceStatus"], "ready");
    jobs.shutdown(false, None);
}

#[test]
fn immutable_input_change_uses_new_ticket() {
    let rows = records();
    let cases = [
        ("dataRevision", json!({"dataRevision": "r2"})),
        ("snapshotId", json!({"snapshotId": "s2"})),
        ("fetchedAt", json!({"fetchedAt": "2026-11-14T00:01:00Z"})),
        ("source", json!({"source": "toss"})),
        ("stale", json!({"stale": true})),
        ("snapshotEligible", json!({"snapshotEligible": false})),
        ("lastConfirmedTime", json!({"lastConfirmedTime": null})),
        ("lastError", json!({"lastError": "failure"})),
        (
            "candles",
            json!({"candles": [{"time": "2026-11-13", "open": 10, "high": 12, "low": 9, "close": 10, "volume": 50}]}),
        ),
        (
            "nextConfirmationAt",
            json!({"nextConfirmationAt": "2026-11-14T00:30:00Z"}),
        ),
        ("confirmedPolicy", json!({"confirmedPolicy": "source"})),
        ("adjustmentPolicy", json!({"adjustmentPolicy": "raw"})),
        ("session-state", json!({"marketSession": {"state": "open"}})),
        (
            "session-lastEnd",
            json!({"marketSession": {"state": "closed", "lastSessionEnd": "2026-11-13T21:00:00Z"}}),
        ),
        ("ignored-cacheHit", json!({"cacheHit": true})),
    ];
    for (name, change) in cases {
        let ids = Ids::new(0);
        let clock = ClockCell::new(1000.0);
        let services = Arc::new(
            TestServices::new()
                .gates(&[Family::Horizontal])
                .shared(true),
        );
        let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
            .expect("작업함")
            .with_context_fn(Arc::new(|_| {
                Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
            }))
            .with_attach_fn(ready_attach());
        let one = jobs.attach(&payload(json!({}))).expect("첫 제출");
        let two = jobs.attach(&payload(change.clone())).expect("둘째 제출");
        jobs.join();
        let expected = record(&rows, "immutable", name)["distinct"]
            .as_bool()
            .expect("distinct");
        assert_eq!(id_of(&one) != id_of(&two), expected, "{name}");
        assert_eq!(
            jobs.get(id_of(&one)).expect("조회").expect("있음")["state"],
            "ready"
        );
        assert_eq!(
            jobs.get(id_of(&two)).expect("조회").expect("있음")["state"],
            "ready"
        );
        jobs.shutdown(false, None);
    }
}

#[test]
fn levels_features_and_freshness_are_identity() {
    let rows = records();
    let ids = Ids::new(0x1e);
    let clock = ClockCell::new(base_clock());
    let settings = Arc::new(Mutex::new(frozen(
        horizontal(),
        true,
        Some(json!({"version": 1})),
    )));
    let settings_for_context = Arc::clone(&settings);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
        .expect("작업함")
        .with_context_fn(Arc::new(move |_| {
            settings_for_context
                .lock()
                .map(|context| context.clone())
                .map_err(|_| Error::Poisoned)
        }))
        .with_attach_fn(ready_attach());
    let one = id_of(&jobs.attach(&payload(json!({}))).expect("1")).to_string();
    if let Ok(mut context) = settings.lock() {
        context.levels = Some(json!({"version": 2}));
    }
    let two = id_of(&jobs.attach(&payload(json!({}))).expect("2")).to_string();
    if let Ok(mut context) = settings.lock() {
        context
            .features
            .push(FeatureSlot::new("structureAnalysis", Family::Structure));
    }
    let three = id_of(&jobs.attach(&payload(json!({}))).expect("3")).to_string();
    clock.add(91.0);
    let four = id_of(&jobs.attach(&payload(json!({}))).expect("4")).to_string();
    clock.add(-1.0);
    let five = id_of(&jobs.attach(&payload(json!({}))).expect("5")).to_string();
    jobs.join();
    let expected = record(&rows, "identity", "levels-features-freshness");
    let expected_ids: Vec<_> = expected["ids"]
        .as_array()
        .expect("ids")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(vec![one, two, three, four, five], expected_ids);
    assert_eq!(expected["distinct"], 4);
    jobs.shutdown(false, None);
}

#[test]
fn queue_full_and_pending_saturation_are_explicit() {
    let rows = records();
    for (name, max_jobs, start) in [("queue-full", 4, 0x22), ("pending-saturation", 2, 0x25)] {
        let gate = Gate::new();
        let base = gate.attach();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorder = Arc::clone(&calls);
        let calculate: chart_pattern_async::AttachFn = Arc::new(move |data| {
            if let Ok(mut calls) = recorder.lock() {
                calls.push(data["dataRevision"].clone());
            }
            base(data)
        });
        let ids = Ids::new(start);
        let clock = ClockCell::new(1000.0);
        let services = Arc::new(
            TestServices::new()
                .gates(&[Family::Horizontal])
                .shared(true),
        );
        let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, max_jobs, 1, 300.0))
            .expect("작업함")
            .with_context_fn(Arc::new(|_| {
                Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
            }))
            .with_attach_fn(calculate);
        let one = jobs.attach(&payload(json!({}))).expect("1");
        gate.wait_entered();
        let two = jobs
            .attach(&payload(json!({"dataRevision": "r2"})))
            .expect("2");
        let busy = jobs
            .attach(&payload(json!({"dataRevision": "r3"})))
            .expect("3");
        let expected = record(&rows, "queue", name);
        assert_eq!(one, expected["one"]);
        assert_eq!(two, expected["two"]);
        assert_eq!(busy, expected["busy"]);
        assert_eq!(busy["patternJob"]["state"], "error");
        assert_eq!(busy["patternJob"]["error"]["kind"], "busy");
        assert_eq!(busy["patternAnalysis"]["sourceStatus"], "error");
        assert!(busy["patternAnalysis"].get("timeline").is_none());
        assert!(jobs.get(id_of(&busy)).expect("조회").is_none());
        assert_eq!(
            jobs.get(id_of(&one)).expect("조회").expect("있음")["state"],
            "pending"
        );
        assert_eq!(
            jobs.get(id_of(&two)).expect("조회").expect("있음")["state"],
            "pending"
        );
        let state = jobs.snapshot();
        assert_eq!(state["order"].as_array().map(Vec::len), Some(2));
        assert_eq!(state["qsize"], 1);
        gate.release();
        jobs.join();
        let drained = record(&rows, "queue", &format!("{name}-drained"));
        assert_eq!(
            calls.lock().map(|calls| calls.clone()).unwrap_or_default(),
            drained["calls"].as_array().cloned().unwrap_or_default()
        );
        jobs.shutdown(false, None);
    }
}

#[test]
fn ttl_and_lru_only_evict_finished() {
    let ids = Ids::new(0x28);
    let clock = ClockCell::new(0.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 2, 16, 10.0))
        .expect("작업함")
        .with_context_fn(Arc::new(|_| {
            Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
        }))
        .with_attach_fn(ready_attach());
    let one = id_of(&jobs.attach(&payload(json!({}))).expect("1")).to_string();
    let two = id_of(
        &jobs
            .attach(&payload(json!({"dataRevision": "r2"})))
            .expect("2"),
    )
    .to_string();
    jobs.join();
    let _ = jobs.get(&one).expect("조회");
    let three = id_of(
        &jobs
            .attach(&payload(json!({"dataRevision": "r3"})))
            .expect("3"),
    )
    .to_string();
    jobs.join();
    assert_eq!(
        jobs.get(&one).expect("조회").expect("있음")["state"],
        "ready"
    );
    assert!(jobs.get(&two).expect("조회").is_none());
    assert_eq!(
        jobs.get(&three).expect("조회").expect("있음")["state"],
        "ready"
    );
    clock.set(9.999);
    assert!(jobs.get(&one).expect("조회").is_some());
    assert!(jobs.get(&three).expect("조회").is_some());
    clock.set(10.0);
    assert!(jobs.get(&one).expect("조회").is_none());
    assert!(jobs.get(&three).expect("조회").is_none());
    let one_value = record(&records(), "ttl", "lru")["one"].clone();
    assert_eq!(one_value["id"], one);
    jobs.shutdown(false, None);
}

#[test]
fn failure_has_no_fields_or_old_timeline() {
    let cases: Vec<(&str, chart_pattern_async::AttachFn)> = vec![
        (
            "raise",
            Arc::new(|_| {
                Err(Error::Message(
                    "개인 정보가 포함될 수 있는 메시지".to_string(),
                ))
            }),
        ),
        (
            "field-source",
            Arc::new(|_| {
                Ok(json!({"patternAnalysis": {"sourceStatus": "error", "timeline": ["old"]}}))
            }),
        ),
        ("missing-field", Arc::new(|data| Ok(data.clone()))),
        (
            "non-dict-field",
            Arc::new(|_| Ok(json!({"patternAnalysis": [1, 2]}))),
        ),
        (
            "non-dict-result",
            Arc::new(|_| Ok(json!(["not", "a", "mapping"]))),
        ),
    ];
    for (name, calculate) in cases {
        let services = Arc::new(
            TestServices::new()
                .gates(&[Family::Horizontal])
                .shared(true),
        );
        let ids = Ids::new(0);
        let clock = ClockCell::new(1000.0);
        let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
            .expect("작업함")
            .with_context_fn(Arc::new(|_| {
                Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
            }))
            .with_attach_fn(calculate);
        let ident = id_of(&jobs.attach(&payload(json!({}))).expect("제출")).to_string();
        jobs.join();
        let result = jobs.get(&ident).expect("조회").expect("있음");
        assert_eq!(result["state"], "error", "{name}");
        assert!(result.get("fields").is_none(), "{name}");
        assert_eq!(result["error"]["kind"], "calculation-error", "{name}");
        let output = jobs.attach(&payload(json!({}))).expect("재제출");
        assert_eq!(output["patternJob"]["id"], ident, "{name}");
        assert_eq!(output["patternAnalysis"]["sourceStatus"], "error", "{name}");
        assert!(
            output["patternAnalysis"].get("timeline").is_none(),
            "{name}"
        );
        assert_eq!(
            output["patternAnalysis"]["errorCode"], "calculation-error",
            "{name}"
        );
        jobs.shutdown(false, None);
    }
}

#[test]
fn shutdown_marks_queued_and_rejects_new_work() {
    let rows = records();
    let gate = Gate::new();
    let calculate = gate.attach();
    let ids = Ids::new(0x30);
    let clock = ClockCell::new(1000.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
        .expect("작업함")
        .with_context_fn(Arc::new(|_| {
            Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
        }))
        .with_attach_fn(calculate);
    let one = id_of(&jobs.attach(&payload(json!({}))).expect("1")).to_string();
    gate.wait_entered();
    let two = id_of(
        &jobs
            .attach(&payload(json!({"dataRevision": "r2"})))
            .expect("2"),
    )
    .to_string();
    jobs.shutdown(false, None);
    let drained = record(&rows, "shutdown", "drained");
    assert_eq!(jobs.get(&two).expect("조회").expect("있음"), drained["two"]);
    assert_eq!(jobs.snapshot()["closed"], true);
    let rejected = jobs
        .attach(&payload(json!({"dataRevision": "r3"})))
        .expect("3");
    assert_eq!(rejected, record(&rows, "shutdown", "rejected")["value"]);
    assert_eq!(rejected["patternJob"]["error"]["kind"], "closed");
    gate.release();
    jobs.shutdown(true, Some(Duration::from_secs(5)));
    let joined = record(&rows, "shutdown", "joined");
    assert_eq!(jobs.get(&one).expect("조회").expect("있음"), joined["one"]);
    jobs.shutdown(true, Some(Duration::from_secs(1)));
    assert_eq!(jobs.snapshot()["closed"], true);
}

#[test]
fn shutdown_timeout_returns_before_work_finishes() {
    let rows = records();
    let gate = Gate::new();
    let calculate = gate.attach();
    let ids = Ids::new(0x33);
    let clock = ClockCell::new(1000.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
        .expect("작업함")
        .with_context_fn(Arc::new(|_| {
            Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
        }))
        .with_attach_fn(calculate);
    let one = id_of(&jobs.attach(&payload(json!({}))).expect("1")).to_string();
    gate.wait_entered();
    jobs.shutdown(true, Some(Duration::ZERO));
    assert_eq!(
        jobs.snapshot()["worker_alive"],
        record(&rows, "shutdown", "timeout-zero")["alive"]
    );
    gate.release();
    jobs.shutdown(true, Some(Duration::from_secs(5)));
    let expected = record(&rows, "shutdown", "timeout-joined");
    assert_eq!(
        jobs.get(&one).expect("조회").expect("있음"),
        expected["one"]
    );
}

#[test]
fn one_worker_processes_fifo() {
    let rows = records();
    let order = Arc::new(Mutex::new(Vec::new()));
    let threads = Arc::new(Mutex::new(Vec::new()));
    let recorder_order = Arc::clone(&order);
    let recorder_threads = Arc::clone(&threads);
    let calculate: chart_pattern_async::AttachFn = Arc::new(move |data| {
        if let Ok(mut order) = recorder_order.lock() {
            order.push(data["dataRevision"].clone());
        }
        if let Ok(mut threads) = recorder_threads.lock() {
            threads.push(
                std::thread::current()
                    .name()
                    .unwrap_or("unnamed")
                    .to_string(),
            );
        }
        Ok(ready(data))
    });
    let ids = Ids::new(0x34);
    let clock = ClockCell::new(1000.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
        .expect("작업함")
        .with_context_fn(Arc::new(|_| {
            Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
        }))
        .with_attach_fn(calculate);
    let mut job_ids = Vec::new();
    for index in 1..=3 {
        let output = jobs
            .attach(&payload(json!({"dataRevision": format!("r{index}")})))
            .expect("제출");
        job_ids.push(json!(id_of(&output)));
    }
    jobs.join();
    let expected = record(&rows, "fifo", "single-worker");
    assert_eq!(Value::Array(job_ids), expected["ids"]);
    assert_eq!(
        Value::Array(order.lock().map(|v| v.clone()).unwrap_or_default()),
        expected["order"]
    );
    let unique = threads
        .lock()
        .map(|threads| {
            let mut names = threads.clone();
            names.sort();
            names.dedup();
            names.len()
        })
        .unwrap_or(0);
    assert_eq!(
        unique,
        expected["unique_threads"].as_u64().unwrap_or(0) as usize
    );
}

#[test]
fn disabled_unsupported_never_starts_worker() {
    let rows = records();
    let services = Arc::new(TestServices::new().shared(false).supported(false));
    let as_services: Arc<dyn PatternServices> = Arc::clone(&services) as Arc<dyn PatternServices>;
    let jobs = AsyncPatterns::new(as_services);
    let data = payload(json!({}));
    let all_off = jobs.attach(&data).expect("전체 꺼짐");
    assert_eq!(all_off, data);
    assert_eq!(jobs.snapshot()["order"], json!([]));
    assert_eq!(jobs.snapshot()["worker_started"], false);

    services
        .gates
        .lock()
        .expect("gates")
        .push(Family::Horizontal);
    let disabled = jobs.attach(&data).expect("공유 꺼짐");
    assert_eq!(
        disabled,
        record(&rows, "disabled", "shared-disabled")["output"]
    );
    assert_eq!(
        disabled["patternAnalysis"]["sourceStatus"],
        "shared-cache-disabled"
    );

    services.gates.lock().expect("gates").clear();
    services.gates.lock().expect("gates").push(Family::Evidence);
    *services.evidence_supported.lock().expect("evidence") = false;
    let unsupported = jobs
        .attach(&payload(json!({"symbol": "BTC-USD"})))
        .expect("미지원");
    assert_eq!(
        unsupported,
        record(&rows, "disabled", "unsupported")["output"]
    );
    assert_eq!(
        unsupported["structureEvidenceV2"]["sourceStatus"],
        "unsupported"
    );
    assert_eq!(
        unsupported["structureEvidenceV2"]["reason"],
        "stock-daily-only"
    );
    assert_eq!(jobs.snapshot()["worker_started"], false);
    jobs.shutdown(false, None);
}

#[test]
fn evidence_runs_async_without_shared_store() {
    let rows = records();
    let ids = Ids::new(0x37);
    let clock = ClockCell::new(1000.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Evidence])
            .shared(false)
            .evidence(json!({"sourceStatus": "ready", "symbol": "AAPL"})),
    );
    let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
        .expect("작업함");
    let output = jobs.attach(&payload(json!({}))).expect("제출");
    assert_eq!(output["structureEvidenceV2"]["sourceStatus"], "computing");
    jobs.join();
    let value = jobs.get(id_of(&output)).expect("조회").expect("있음");
    assert_eq!(value, record(&rows, "evidence", "ready")["value"]);
    jobs.shutdown(false, None);
}

#[test]
fn frozen_levels_reuse_the_submission_settings() {
    let rows = records();
    let path = std::env::var("CARGO_TARGET_TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("pattern-async-frozen.sqlite3");
    let _ = std::fs::remove_file(&path);
    let store = Arc::new(chart_market_store::MarketStore::open(&path).expect("임시 저장소"));
    store
        .put(
            &chart_pattern_api::settings_key("AAPL", "D"),
            &json!({"levels": {"support": 25}, "dataRevision": "settings-1"}),
        )
        .expect("설정1");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&calls);
    let executor: Arc<dyn chart_pattern_async::PatternExecutor> =
        Arc::new(FnExecutor(Arc::new(move |family, data, levels| {
            if let Ok(mut calls) = recorder.lock() {
                calls.push(json!({
                    "symbol": data["symbol"],
                    "family": family.name(),
                    "levels": levels.cloned().unwrap_or(Value::Null),
                }));
            }
            Ok(json!({
                "enabled": true,
                "sourceStatus": "ready",
                "timeline": [data["dataRevision"]],
                "levels": levels.cloned().unwrap_or(Value::Null),
            }))
        })));

    struct StoreServices {
        store: Arc<chart_market_store::MarketStore>,
        executor: Arc<dyn chart_pattern_async::PatternExecutor>,
    }
    impl PatternServices for StoreServices {
        fn gate(&self, family: Family) -> Result<bool, Error> {
            Ok(family == Family::Horizontal)
        }
        fn shared_enabled(&self) -> Result<bool, Error> {
            Ok(true)
        }
        fn supported(&self, _symbol: &str, _timeframe: &str, _family: Family) -> bool {
            true
        }
        fn evidence_supported(&self, _symbol: &str, _timeframe: &str) -> bool {
            true
        }
        fn freeze(&self) -> Result<Arc<dyn chart_pattern_async::PatternExecutor>, Error> {
            Ok(Arc::clone(&self.executor))
        }
        fn settings(&self, symbol: &str, timeframe: &str) -> Result<Value, Error> {
            let value = self
                .store
                .get(&chart_pattern_api::settings_key(symbol, timeframe))?;
            let saved = value
                .as_ref()
                .and_then(Value::as_object)
                .and_then(|map| map.get("levels"));
            chart_pattern_api::settings(saved).map_err(Error::Store)
        }
        fn evaluate_evidence(&self, _payload: &Value) -> Result<Value, Error> {
            Err(Error::EvidenceUnavailable)
        }
    }

    let services = StoreServices {
        store: Arc::clone(&store),
        executor,
    };
    let data = payload(json!({}));
    let captured = context(&services, &data).expect("제출 시점 문맥");
    assert_eq!(
        captured.levels,
        Some(json!({"support": 25.0, "resistance": null}))
    );
    assert_eq!(captured.features.len(), 1);
    assert!(captured.shared);
    store
        .put(
            &chart_pattern_api::settings_key("AAPL", "D"),
            &json!({"levels": {"support": 26}, "dataRevision": "settings-2"}),
        )
        .expect("설정2");
    let one = attach_frozen(&services, &data, &captured).expect("첫 계산");
    let two = attach_frozen(&services, &data, &captured).expect("둘째 계산");
    let later = context(&services, &data).expect("나중 문맥");
    assert_eq!(
        one["patternAnalysis"]["levels"],
        json!({"support": 25.0, "resistance": null})
    );
    assert_eq!(
        two["patternAnalysis"]["levels"],
        json!({"support": 25.0, "resistance": null})
    );
    assert_eq!(
        later.levels,
        Some(json!({"support": 26.0, "resistance": null}))
    );
    let calls = calls.lock().map(|calls| calls.clone()).unwrap_or_default();
    assert_eq!(calls.len(), 2);
    for call in &calls {
        assert_eq!(call["levels"], json!({"support": 25.0, "resistance": null}));
        assert_eq!(call["family"], "horizontal");
        assert_eq!(call["symbol"], "AAPL");
    }
    let entries: i64 = store
        .transaction(|tx| Ok(tx.query_row("SELECT count(*) FROM entries", [], |row| row.get(0))?))
        .expect("entries");
    let results: i64 = store
        .transaction(|tx| {
            Ok(tx.query_row("SELECT count(*) FROM pattern_results", [], |row| row.get(0))?)
        })
        .expect("results");
    assert_eq!(entries, 1);
    assert_eq!(results, 0);
    let expected = record(&rows, "frozen", "context-and-attach");
    assert_eq!(
        expected["captured"]["features"],
        json!([["patternAnalysis", "horizontal"]])
    );
    assert_eq!(
        expected["captured"]["levels"],
        json!({"support": 25.0, "resistance": null})
    );
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn attach_shapes_match_the_record() {
    let rows = records();
    let ids = Ids::new(0x39);
    let cases: [(&str, Vec<FeatureSlot>, bool, bool, bool); 4] = [
        ("horizontal-shared", horizontal(), true, true, true),
        ("horizontal-no-shared", horizontal(), false, true, false),
        (
            "evidence",
            vec![FeatureSlot::new("structureEvidenceV2", Family::Evidence)],
            true,
            false,
            true,
        ),
        ("unsupported", horizontal(), true, true, true),
    ];
    for (name, features, shared, supported, has_job) in cases {
        let services = Arc::new(
            TestServices::new()
                .shared(true)
                .supported(supported && name != "unsupported")
                .evidence_supported(true),
        );
        let clock = ClockCell::new(1000.0);
        let context = frozen(features.clone(), shared, Some(json!({"version": 1})));
        let calculate: chart_pattern_async::AttachFn = if name == "evidence" {
            Arc::new(|_data| Ok(json!({"structureEvidenceV2": {"sourceStatus": "ready"}})))
        } else {
            ready_attach()
        };
        let jobs = AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
            .expect("작업함")
            .with_context_fn(Arc::new(move |_| Ok(context.clone())))
            .with_attach_fn(calculate);
        let value = jobs.attach(&payload(json!({}))).expect("첨부");
        jobs.join();
        let expected = record(&rows, "attach", name);
        assert_eq!(value, expected["value"], "{name}");
        let fetched = if let Some(id) = value["patternJob"]["id"].as_str() {
            jobs.get(id).expect("조회")
        } else {
            None
        };
        let expected_fetched = if has_job {
            expected["fetched"].clone()
        } else {
            Value::Null
        };
        assert_eq!(fetched.unwrap_or(Value::Null), expected_fetched, "{name}");
        assert_eq!(
            value
                .as_object()
                .map(|map| map.keys().cloned().collect::<Vec<_>>()),
            Some(
                expected["order"]
                    .as_array()
                    .map(|items| items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect())
                    .unwrap_or_default()
            ),
            "{name}"
        );
        jobs.shutdown(false, None);
    }
}

fn http_headers(name: &str) -> Vec<(String, String)> {
    let mut headers = vec![("Host".to_string(), "127.0.0.1:8735".to_string())];
    match name {
        "same-origin" => headers.push(("Origin".to_string(), "http://127.0.0.1:8735".to_string())),
        "same-site" => headers.push(("Sec-Fetch-Site".to_string(), "same-origin".to_string())),
        "cross-site" => headers.push(("Sec-Fetch-Site".to_string(), "cross-site".to_string())),
        "evil-origin" => headers.push(("Origin".to_string(), "https://evil.example".to_string())),
        "evil-host" => headers[0].1 = "127.0.0.1:9999".to_string(),
        _ => {}
    }
    headers
}

#[test]
fn http_job_reads_match_the_original() {
    let rows = records();
    let ids = Ids::new(0x38);
    let clock = ClockCell::new(1000.0);
    let services = Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    );
    let jobs = Arc::new(
        AsyncPatterns::with_options(services, options(&ids, &clock, 64, 16, 300.0))
            .expect("작업함")
            .with_context_fn(Arc::new(|_| {
                Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
            }))
            .with_attach_fn(ready_attach()),
    );
    let output = jobs.attach(&payload(json!({}))).expect("제출");
    let ident = id_of(&output).to_string();
    jobs.join();
    assert!(record(&rows, "http", "ready")["path"]
        .as_str()
        .is_some_and(|path| path.contains(&ident)));
    let api = PatternJobsApi::new(Arc::clone(&jobs));
    for row in rows
        .iter()
        .filter(|row| row["op"] == "http" && row["name"] != "state")
    {
        let name = row["name"].as_str().expect("name");
        let target = row["path"].as_str().expect("path");
        let (path, query) = chart_offline_server::service_target(target);
        let method = if name == "post" { "POST" } else { "GET" };
        let request = Request {
            method: method.to_string(),
            target: target.to_string(),
            headers: http_headers(name),
            body: Vec::new(),
            peer_ip: "127.0.0.1".parse().expect("peer"),
        };
        let reply = api.route(&request, path, query, 8735);
        if row["handled"] == false {
            assert!(reply.is_none(), "{name}");
            continue;
        }
        let reply = reply.unwrap_or_else(|| panic!("{name}: 처리되지 않음"));
        assert_eq!(
            reply.status,
            row["status"].as_u64().unwrap_or(0) as u16,
            "{name}"
        );
        let body = reply.body().expect("본문");
        let headers: Vec<Value> = reply
            .headers(body.len())
            .into_iter()
            .map(|(key, value)| json!([key, value]))
            .collect();
        assert_eq!(Value::Array(headers), row["headers"], "{name}");
        assert_eq!(
            String::from_utf8(body).expect("UTF-8"),
            row["body"].as_str().expect("body"),
            "{name}"
        );
    }
    jobs.shutdown(false, None);
}
