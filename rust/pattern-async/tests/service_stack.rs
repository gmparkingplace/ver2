//! 실제 제품 연결: `Policy` + `MarketStore` + `PatternPublisher` + `ServiceStack`.
//! 개인 설정이 아니라 시험용 임시 루트의 합성 `.local.json`만 읽는다.

mod common;

use chart_market_store::MarketStore;
use chart_pattern_async::{Family, PatternExecutor, PatternServices, ServiceStack};
use chart_pattern_publish::PatternPublisher;
use chart_service_policy::{Env, Policy};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

fn temp_root() -> PathBuf {
    std::env::var("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("pattern-async-service-stack")
}

#[test]
fn service_stack_wires_policy_store_and_publisher() {
    let root = temp_root();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("임시 루트");
    std::fs::write(
        root.join(".local.json"),
        r#"{"horizontalPatterns":true,"sharedMarketCache":true}"#,
    )
    .expect("합성 동의");
    let db = root.join("patterns.sqlite3");
    let store = Arc::new(MarketStore::open(&db).expect("임시 저장소"));
    let publisher = Arc::new(PatternPublisher::new(Arc::clone(&store)));
    let policy = Arc::new(Policy::new(&root, Env::new()));
    let services = ServiceStack::new(Arc::clone(&policy), Arc::clone(&store), publisher, None);

    assert!(services.gate(Family::Horizontal).expect("게이트"));
    assert!(services.shared_enabled().expect("공유"));
    assert!(services.supported("AAPL", "D", Family::Horizontal));
    assert!(!services.supported("AAPL", "D", Family::Evidence));
    assert!(services.evidence_supported("AAPL", "D"));
    assert!(!services.evidence_supported("BTC-USD", "D"));

    store
        .put(
            &chart_pattern_api::settings_key("AAPL", "D"),
            &json!({"levels": {"support": 25}, "dataRevision": "settings-1"}),
        )
        .expect("설정");
    assert_eq!(
        services.settings("AAPL", "D").expect("설정 읽기"),
        json!({"support": 25.0, "resistance": null})
    );
    let executor: Arc<dyn PatternExecutor> = services.freeze().expect("저장소 고정");
    let candles: Vec<Value> = (0..80)
        .map(|index| {
            let month = 1 + index / 28;
            let day = 1 + index % 28;
            json!({
                "time": format!("2026-{month:02}-{day:02}"),
                "open": 10.0 + index as f64 * 0.01,
                "high": 10.5 + index as f64 * 0.01,
                "low": 9.5 + index as f64 * 0.01,
                "close": 10.2 + index as f64 * 0.01,
                "volume": 100 + index,
            })
        })
        .collect();
    let last_time = candles
        .last()
        .and_then(|bar| bar.get("time"))
        .cloned()
        .unwrap_or(Value::Null);
    let payload = json!({
        "symbol": "AAPL",
        "tf": "D",
        "source": "yfinance",
        "dataRevision": "r1",
        "snapshotId": "s1",
        "fetchedAt": "2026-12-03T00:00:00+00:00",
        "snapshotEligible": true,
        "lastConfirmedTime": last_time,
        "marketSession": {"state": "closed"},
        "candles": candles,
    });
    let result = executor
        .evaluate(
            Family::Horizontal,
            &payload,
            Some(&json!({"support": 25.0, "resistance": null})),
        )
        .expect("게시 경계 계산");
    assert!(result.get("sourceStatus").is_some());
    assert_eq!(result["symbol"], "AAPL");
    assert!(matches!(
        services.evaluate_evidence(&payload),
        Err(chart_pattern_async::Error::EvidenceUnavailable)
    ));
    drop(services);
    drop(store);
    let _ = std::fs::remove_dir_all(&root);
}
