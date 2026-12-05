//! 공개 등록부·식별자·기본값·수명의 단위 경계.

mod common;

use chart_pattern_async::{AsyncPatterns, Error, Family, Options};
use common::*;
use serde_json::json;
use std::sync::Arc;

fn services() -> Arc<TestServices> {
    Arc::new(
        TestServices::new()
            .gates(&[Family::Horizontal])
            .shared(true),
    )
}

fn jobs(ids: u64, clock: &ClockCell) -> AsyncPatterns {
    AsyncPatterns::with_options(services(), options(&Ids::new(ids), clock, 64, 16, 300.0))
        .expect("작업함")
        .with_context_fn(Arc::new(|_| {
            Ok(frozen(horizontal(), true, Some(json!({"version": 1}))))
        }))
        .with_attach_fn(ready_attach())
}

#[test]
fn get_rejects_wrong_identifiers_before_lookup() {
    let clock = ClockCell::new(1000.0);
    let jobs = jobs(0, &clock);
    for ident in [
        "",
        "abcdef",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "gggggggggggggggggggggggggggggggg",
        "0000000000000000000000000000000",
        "000000000000000000000000000000000",
        "0000000000000000000000000000000\n",
    ] {
        match jobs.get(ident) {
            Err(Error::InvalidJobId) => {}
            other => panic!("{ident:?}: {other:?}"),
        }
    }
    assert_eq!(
        jobs.get("00000000000000000000000000000000").expect("조회"),
        None
    );
    assert_eq!(
        jobs.get("ffffffffffffffffffffffffffffffff").expect("조회"),
        None
    );
    assert!(!jobs.worker_started());
}

#[test]
fn attach_without_features_returns_the_payload_unchanged() {
    let services = Arc::new(TestServices::new());
    let jobs = AsyncPatterns::new(services as Arc<dyn chart_pattern_async::PatternServices>);
    let data = payload(json!({}));
    let output = jobs.attach(&data).expect("첨부");
    assert_eq!(output, data);
    assert!(!jobs.worker_started());
    jobs.join();
    jobs.shutdown(true, None);
}

#[test]
fn options_validate_limits_like_the_original() {
    for (max_jobs, max_queue, ttl) in [
        (0, 16, 300.0),
        (64, 0, 300.0),
        (64, 16, 0.0),
        (64, 16, -1.0),
    ] {
        let services: Arc<dyn chart_pattern_async::PatternServices> = services();
        let options = Options {
            clock: ClockCell::new(0.0).clock(),
            ids: Ids::new(0).source(),
            max_jobs,
            max_queue,
            ttl,
        };
        match AsyncPatterns::with_options(services, options) {
            Err(Error::InvalidLimits) => {}
            other => panic!("{max_jobs}/{max_queue}/{ttl}: {:?}", other.err()),
        }
    }
}

#[test]
fn snapshot_and_join_are_stable_without_work() {
    let clock = ClockCell::new(1000.0);
    let jobs = jobs(0, &clock);
    jobs.join();
    let snapshot = jobs.snapshot();
    assert_eq!(snapshot["order"], json!([]));
    assert_eq!(snapshot["qsize"], 0);
    assert_eq!(snapshot["closed"], false);
    assert_eq!(snapshot["worker_started"], false);
    jobs.shutdown(true, None);
    assert_eq!(jobs.snapshot()["closed"], true);
}
