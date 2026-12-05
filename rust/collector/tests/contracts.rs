//! 저장 원문 재생과 주입 경계의 회귀 시험. 네트워크 클라이언트를 생성하지 않는다.
use chart_collector::{Collector, ExchangeCalendar, Options, Period, YahooClient};
use chrono::{DateTime, Utc};
use std::sync::{Arc, Mutex};

struct Saved {
    body: Vec<u8>,
    calls: Mutex<usize>,
}
impl YahooClient for Saved {
    fn history(&self, _: &str, _: Period) -> chart_collector::Result<Vec<u8>> {
        let mut calls = self
            .calls
            .lock()
            .map_err(|_| chart_collector::Error::named("RuntimeError", "시험 잠금 오류"))?;
        *calls += 1;
        Ok(self.body.clone())
    }
}
fn setup() -> (Collector, Arc<Saved>) {
    let source = Arc::new(Saved {
        body: include_bytes!("../../yahoo-fetch/verification/responses/AAPL-D.json").to_vec(),
        calls: Mutex::new(0),
    });
    let now: DateTime<Utc> = "2026-12-03T16:28:20Z".parse().unwrap();
    (
        Collector::new(
            source.clone(),
            Arc::new(move || now),
            Arc::new(ExchangeCalendar),
            None,
        ),
        source,
    )
}
#[test]
fn 전체응답과주월봉을보존한다() {
    let (collector, _) = setup();
    let out = collector
        .lookup("aapl", Period::D, Options::default())
        .unwrap();
    for key in [
        "candles",
        "lines",
        "marks",
        "state",
        "fib",
        "levels",
        "symbol",
        "name",
        "live",
        "strats",
        "trades",
        "weekly",
        "monthly",
        "fetchedAt",
        "dataWarnings",
        "source",
        "marketAsOf",
        "barAsOf",
        "delayStatus",
        "confirmedPolicy",
        "dailyBasisMeta",
        "cacheHit",
        "cacheAge",
        "expiresAt",
    ] {
        assert!(out.get(key).is_some(), "필드 누락: {key}");
    }
    assert_eq!(out["symbol"], "AAPL");
    assert_eq!(out["cacheAge"], 0.0);
    assert!(out["weekly"]["dailyBasisMeta"].is_null());
    assert!(out["monthly"]["monthlyBars"].as_u64().is_some());
}
#[test]
fn 일봉강제갱신과짧은캐시를구분한다() {
    let (collector, source) = setup();
    assert_eq!(
        collector
            .lookup("AAPL", Period::D, Options::default())
            .unwrap()["cacheHit"],
        false
    );
    assert_eq!(
        collector
            .lookup("AAPL", Period::D, Options::default())
            .unwrap()["cacheHit"],
        true
    );
    assert_eq!(
        collector
            .lookup(
                "AAPL",
                Period::D,
                Options {
                    force: true,
                    ..Options::default()
                }
            )
            .unwrap()["cacheHit"],
        false
    );
    assert_eq!(*source.calls.lock().unwrap(), 2);
}
#[test]
fn 빈종목은공급처를호출하지않는다() {
    let (collector, source) = setup();
    let error = collector
        .lookup("  ", Period::D, Options::default())
        .unwrap_err();
    assert_eq!(error.name, "ValueError");
    assert_eq!(error.message, "종목 코드 없음");
    assert_eq!(*source.calls.lock().unwrap(), 0);
}
#[test]
fn 키와직렬화는원본표기를유지한다() {
    assert_eq!(
        chart_collector::snapshot_key(" aapl ", Period::D),
        "yfinance|AAPL|D|adjusted|19d78485acc29f2f"
    );
    let value = serde_json::json!({"실수":0.0,"정수":0,"작은수":1e-7});
    assert_eq!(
        chart_collector::response_json(&value).unwrap(),
        "{\"실수\": 0.0, \"정수\": 0, \"작은수\": 1e-07}"
    );
}
