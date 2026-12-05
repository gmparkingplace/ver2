use chart_market_store::MarketStore;
use chart_pattern_api::{result_key, settings};
use chart_pattern_publish::HorizontalPublisher;
use serde_json::Value;
use std::{
    fs,
    sync::{Arc, Barrier},
    thread,
};

#[test]
fn concurrent_prepare_and_publish_retains_one_immutable_basis() {
    let path = std::env::temp_dir().join(format!(
        "chart-publish-rust-concurrent-{}.sqlite3",
        std::process::id()
    ));
    let store = Arc::new(MarketStore::open(&path).unwrap());
    let publisher = Arc::new(HorizontalPublisher::new(store.clone()));
    let record: Value = serde_json::from_str(
        include_str!("../oracle/first.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let payload = Arc::new(record["case"]["payload"].clone());
    let now = record["case"]["now"].as_str().unwrap().parse().unwrap();
    let barrier = Arc::new(Barrier::new(16));
    let workers: Vec<_> = (0..16)
        .map(|_| {
            let p = publisher.clone();
            let payload = payload.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let work = p.prepare(&payload, now).unwrap();
                barrier.wait();
                p.publish(work).unwrap()
            })
        })
        .collect();
    for worker in workers {
        let result = worker.join().unwrap();
        assert_eq!(result["recentEvents"].as_array().unwrap().len(), 1);
    }
    let events = store.pattern_events(None, 0, 100, false).unwrap();
    assert_eq!(events.len(), 1);
    let id = events[0]["basisSnapshotId"].as_str().unwrap();
    let frozen = store.pattern_snapshot(id).unwrap().unwrap();
    assert_eq!(frozen["event"]["eventId"], events[0]["eventId"]);
    let key = result_key("TEST", &settings(None).unwrap(), "horizontal", "D").unwrap();
    assert_eq!(
        store.pattern_result(&key).unwrap().unwrap()["events"][0]["basisSnapshotId"],
        events[0]["basisSnapshotId"]
    );
    let before = store.publication_stamp().unwrap();
    publisher.evaluate(&payload, now).unwrap();
    assert_eq!(
        before,
        store.publication_stamp().unwrap(),
        "재사용은 다시 게시하지 않는다"
    );
    assert_eq!(store.pattern_snapshot(id).unwrap().unwrap(), frozen);
    let other_path = path.with_extension("other.sqlite3");
    let other = Arc::new(MarketStore::open(&other_path).unwrap());
    let other_publisher = HorizontalPublisher::new(other.clone());
    let work = publisher.prepare(&payload, now).unwrap();
    assert_eq!(
        other_publisher.publish(work).unwrap_err().to_string(),
        "prepared-store-mismatch"
    );
    assert!(other
        .pattern_events(None, 0, 100, false)
        .unwrap()
        .is_empty());
    drop(other_publisher);
    drop(other);
    assert!(
        other_path.is_absolute()
            && other_path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("chart-publish-rust-concurrent-")
    );
    fs::remove_file(other_path).unwrap();
    drop(publisher);
    drop(store);
    assert!(
        path.is_absolute()
            && path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("chart-publish-rust-concurrent-")
    );
    fs::remove_file(path).unwrap();
}
