use chart_sector_explorer::*;
use serde_json::{json, Value};
fn catalog() -> std::sync::Arc<chart_sector_catalog::Catalog> {
    chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap()
}
#[test]
fn actual_memory_calendar_native_prepare_publish_and_future_fetch() {
    let now = "2026-12-02T23:00:00+00:00".parse().unwrap();
    let context = Context::from_calendar(now);
    assert_eq!(context.as_of.as_deref(), Some("2026-12-02"));
    assert_eq!(context.sessions.len(), 64);
    let data = chart_screener_data::ScreenerData::new();
    let mut service = Explorer::native(MemorySource { data: &data });
    let catalog = catalog();
    let request = Request::Node {
        id: "sector-xlk".into(),
        page: 0,
    };
    let initial: Value =
        serde_json::from_slice(&service.reply(&request, &catalog, "yfinance", &context).body)
            .unwrap();
    assert_eq!(initial["rows"][0]["status"], "missing");
    let mut raw = json!({"symbol":"AEHR","source":"yfinance","tf":"D","fetchedAt":"2026-12-02T22:00:00+00:00","lastConfirmedTime":"2026-12-02","dataRevision":"same","candles":context.sessions.iter().enumerate().map(|(i,d)|json!({"time":d,"open":100+i,"high":102+i,"low":99+i,"close":101+i,"volume":1000})).collect::<Vec<_>>(),"state":[],"lines":{},"marks":{}});
    for code in ["IWM", "XLK", "AEHR", "CLMB"] {
        raw["symbol"] = json!(code);
        struct Fixed(chrono::DateTime<chrono::Utc>);
        impl chart_screener_data::Clock for Fixed {
            fn now(&self) -> chrono::DateTime<chrono::Utc> {
                self.0
            }
            fn monotonic(&self) -> f64 {
                0.0
            }
        }
        let prepared = data
            .prepare_one(code, "yfinance", true, &Fixed(now), |_| {
                Ok::<_, String>(raw.clone())
            })
            .unwrap();
        assert_eq!(prepared["rows"][0]["status"], "ready");
    }
    let ready: Value =
        serde_json::from_slice(&service.reply(&request, &catalog, "yfinance", &context).body)
            .unwrap();
    assert_eq!(ready["engineStatus"], "ready");
    assert_eq!(ready["members"]["evaluated"], 2);
    raw["symbol"] = json!("AEHR");
    raw["candles"][63]["close"] = json!(163.5);
    data.remember(&raw).unwrap();
    let revised: Value =
        serde_json::from_slice(&service.reply(&request, &catalog, "yfinance", &context).body)
            .unwrap();
    assert_ne!(ready["snapshotRevision"], revised["snapshotRevision"]);
    raw["fetchedAt"] = json!("2026-12-02T23:00:05+00:00");
    data.remember(&raw).unwrap();
    let future: Value =
        serde_json::from_slice(&service.reply(&request, &catalog, "yfinance", &context).body)
            .unwrap();
    assert_eq!(future["rows"][0]["status"], "unconfirmed");
    let later = Context::from_calendar(now + chrono::TimeDelta::seconds(5));
    let visible: Value =
        serde_json::from_slice(&service.reply(&request, &catalog, "yfinance", &later).body)
            .unwrap();
    assert_eq!(visible["rows"][0]["status"], "ready");
    assert_eq!(visible["rows"][0]["frame"]["fetchedAt"], raw["fetchedAt"]);
}
#[test]
fn actual_calendar_open_and_confirmation_boundary() {
    let before = Context::from_calendar("2026-12-03T14:29:59+00:00".parse().unwrap());
    let opened = Context::from_calendar("2026-12-03T14:30:00+00:00".parse().unwrap());
    assert_eq!(before.as_of, opened.as_of);
    assert_eq!(before.session["state"], "closed");
    assert_eq!(opened.session["state"], "open");
    let before = Context::from_calendar("2026-12-03T21:29:59+00:00".parse().unwrap());
    let confirmed = Context::from_calendar("2026-12-03T21:30:00+00:00".parse().unwrap());
    assert_eq!(before.as_of.as_deref(), Some("2026-12-02"));
    assert_eq!(confirmed.as_of.as_deref(), Some("2026-12-03"));
}
