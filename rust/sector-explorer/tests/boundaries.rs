use chart_sector_explorer::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn fixture() -> Value {
    serde_json::from_str(include_str!("../verification/original.json")).unwrap()
}
fn full() -> Value {
    fixture()["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "complete-node")
        .unwrap()
        .clone()
}
fn context() -> Context {
    let case = full();
    Context {
        now: case["context"]["now"].as_str().unwrap().parse().unwrap(),
        as_of: Some("2026-12-02".into()),
        sessions: case["context"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect(),
        session: case["context"]["session"].clone(),
    }
}
struct Saved {
    rows: BTreeMap<String, Value>,
    stamp: u64,
    reads: usize,
    race: bool,
}
impl Source for Saved {
    fn rows(&mut self, codes: &[String], _: &str, context: &Context) -> Result<Vec<Value>, String> {
        self.reads += 1;
        if self.race {
            self.stamp += 1;
        }
        Ok(codes
            .iter()
            .filter_map(|c| self.rows.get(c).cloned())
            .map(|mut row| {
                if !row["frame"].is_null() {
                    row["frame"]["marketSession"]["checkedAt"] = json!(context.checked_at());
                }
                row
            })
            .collect())
    }
    fn publication_stamp(&mut self, _: &[String]) -> Option<Value> {
        Some(json!(self.stamp))
    }
}
fn saved() -> Saved {
    Saved {
        rows: full()["rows"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        stamp: 0,
        reads: 0,
        race: false,
    }
}
fn request() -> Request {
    Request::Node {
        id: "sector-xlk".into(),
        page: 0,
    }
}
#[test]
fn strict_query_contract() {
    for (target, reason) in [
        ("/api/sector-explorer/v2/node", "invalid-query"),
        (
            "/api/sector-explorer/v2/node?id=sector-xlk&id=x",
            "invalid-query",
        ),
        (
            "/api/sector-explorer/v2/node?id=SECTOR-XLK",
            "invalid-node-id",
        ),
        (
            "/api/sector-explorer/v2/node?id=sector-xlk&page=00",
            "invalid-page",
        ),
        (
            "/api/sector-explorer/v2/node?id=sector-xlk&page=-1",
            "invalid-page",
        ),
        (
            "/api/sector-explorer/v2/node?id=sector-xlk&page=1&page=0",
            "invalid-page",
        ),
        (
            "/api/sector-explorer/v2/node?id=sector-xlk&filter=ready",
            "invalid-query",
        ),
        ("/api/sector-explorer/v2/catalog?x=1", "invalid-query"),
        ("/api/sector-explorer/v2/node?id=%가", "invalid-node-id"),
    ] {
        assert_eq!(parse_query("GET", target).unwrap_err().reason, reason);
    }
    assert!(parse_query("POST", "/api/other").unwrap().is_none());
    assert_eq!(
        parse_query("POST", "/api/sector-explorer/v2/catalog")
            .unwrap_err()
            .status,
        405
    );
    assert_eq!(
        parse_query(
            "GET",
            &format!("/api/sector-explorer/v2/node?id={}", "x".repeat(1025))
        )
        .unwrap_err()
        .status,
        414
    );
    assert_eq!(
        parse_query("GET", "/api/sector-explorer/v2/node?id=sector%2Dxlk&page=0").unwrap(),
        Some(request())
    );
}
#[test]
fn utf8_exact_four_mib_and_longer_retime_rechecked() {
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    let mut service = Explorer::native(saved());
    let mut now = context();
    service.source.rows.get_mut("CLMB").unwrap()["frame"]["name"] = json!("");
    let first = service.reply(&request(), &catalog, "yfinance", &now);
    assert_eq!(first.status, 200);
    let extra = MAX_RESPONSE - first.body.len();
    service.source.rows.get_mut("CLMB").unwrap()["frame"]["name"] = json!(format!(
        "{}{}",
        "한".repeat(extra / 3),
        "x".repeat(extra % 3)
    ));
    service.source.stamp += 1;
    let exact = service.reply(&request(), &catalog, "yfinance", &now);
    assert_eq!(exact.status, 200);
    assert_eq!(exact.body.len(), MAX_RESPONSE);
    let reads = service.source.reads;
    assert_eq!(
        service
            .reply(&request(), &catalog, "yfinance", &now)
            .body
            .len(),
        MAX_RESPONSE
    );
    assert_eq!(service.source.reads, reads);
    now.now += chrono::TimeDelta::microseconds(1);
    assert_eq!(
        service.reply(&request(), &catalog, "yfinance", &now).status,
        503
    );
    assert_eq!(service.source.reads, reads);
    now.now -= chrono::TimeDelta::microseconds(1);
    let frame = &mut service.source.rows.get_mut("CLMB").unwrap()["frame"];
    let name = frame["name"].as_str().unwrap().to_string() + "x";
    frame["name"] = json!(name);
    service.source.stamp += 1;
    let failed = service.reply(&request(), &catalog, "yfinance", &now);
    assert_eq!(failed.status, 503);
    assert_eq!(
        serde_json::from_slice::<Value>(&failed.body).unwrap()["kind"],
        "response-too-large"
    );
}
#[test]
fn reply_lru_count_budget_replacement_and_backwards_clock() {
    let mut replies = Replies::new(8, 2);
    let now = context();
    for i in 0..5 {
        replies.put(i.to_string(), &now, vec![b"aa".to_vec(), b"bb".to_vec()]);
    }
    assert_eq!(replies.len(), 2);
    assert_eq!(replies.size, 8);
    assert!(replies.get("2", &now).is_none());
    replies.put("4".into(), &now, vec![b"x".to_vec()]);
    assert_eq!(replies.size, 5);
    replies.put("huge".into(), &now, vec![vec![0; 9]]);
    assert_eq!(replies.size, 5);
    let mut earlier = now.clone();
    earlier.now -= chrono::TimeDelta::microseconds(1);
    assert!(replies.get("4", &earlier).is_none());
    let mut real = Replies::default();
    for i in 0..33 {
        real.put(i.to_string(), &now, vec![vec![b'x'; 512 * 1024]]);
    }
    assert_eq!(real.len(), 32);
    assert_eq!(real.size, 16 * 1024 * 1024);
    assert!(real.get("0", &now).is_none());
    real.get("1", &now);
    real.put("33".into(), &now, vec![vec![b'x'; 512 * 1024]]);
    assert!(real.get("2", &now).is_none());
    assert!(real.get("1", &now).is_some());
}
#[test]
fn clock_parts_preserve_source_and_reject_mismatch() {
    let payload = full()["value"].clone();
    let parts = clock_parts(&payload).unwrap();
    assert_eq!(parts.len(), 5);
    let clock = b"2026-12-02T23:00:01+00:00";
    let mut raw = vec![];
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            raw.extend(clock);
        }
        raw.extend(p);
    }
    let value: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        value["etf"]["reviewFrame"]["fetchedAt"],
        payload["etf"]["reviewFrame"]["fetchedAt"]
    );
    assert_eq!(
        value["etf"]["reviewFrame"]["correctionHistory"],
        payload["etf"]["reviewFrame"]["correctionHistory"]
    );
    let mut broken = payload;
    broken["rows"][0]["frame"]["marketSession"]["checkedAt"] = json!("different");
    assert!(clock_parts(&broken).is_err());
}
#[test]
fn source_republication_race_and_context_invalidation() {
    let catalog = chart_sector_catalog::load(Some(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/verification/catalog.json"
    ))))
    .unwrap();
    let mut service = Explorer::native(saved());
    let mut now = context();
    let first: Value =
        serde_json::from_slice(&service.reply(&request(), &catalog, "yfinance", &now).body)
            .unwrap();
    service.source.rows.get_mut("AEHR").unwrap()["frame"]["candles"][99]["close"] = json!(199.5);
    service.source.stamp += 1;
    let revised: Value =
        serde_json::from_slice(&service.reply(&request(), &catalog, "yfinance", &now).body)
            .unwrap();
    assert_ne!(first["snapshotRevision"], revised["snapshotRevision"]);
    assert_eq!(service.source.reads, 2);
    now.session["state"] = json!("open");
    service.reply(&request(), &catalog, "yfinance", &now);
    assert_eq!(service.source.reads, 3);
    service.source.race = true;
    service.source.stamp += 1;
    service.reply(&request(), &catalog, "yfinance", &now);
    service.reply(&request(), &catalog, "yfinance", &now);
    assert_eq!(service.source.reads, 5);
    service.source.race = false;
    now.session["state"] = json!("unknown");
    service.reply(&request(), &catalog, "yfinance", &now);
    service.reply(&request(), &catalog, "yfinance", &now);
    assert_eq!(service.source.reads, 7);
}
#[test]
fn review_nested_dates_positional_nulls_and_revision_clock_independence() {
    let mut row = full()["rows"]["AEHR"].clone();
    let original = row.clone();
    let basis = "2026-12-02";
    let first = row_digest(&row, Some(basis), false);
    row["frame"]["fetchedAt"] = json!("2026-12-02T22:01:00+00:00");
    row["frame"]["dataRevision"] = json!("different");
    row["frame"]["marketSession"]["checkedAt"] = json!("later");
    assert_eq!(row_digest(&row, Some(basis), false), first);
    let future =
        json!({"time":"2026-12-03","open":999,"high":1000,"low":998,"close":999,"volume":1});
    row["frame"]["candles"].as_array_mut().unwrap().push(future);
    row["frame"]["state"]
        .as_array_mut()
        .unwrap()
        .push(json!({"sigA":"entry"}));
    row["frame"]["lines"]["nested"] = json!({"points":[{"time":"2026-12-03","value":1},{"time":basis,"value":2},{"time":"2026-11-29","value":3}]});
    let trimmed = review_frame(&row["frame"], basis).unwrap();
    assert_eq!(trimmed["candles"].as_array().unwrap().len(), 100);
    assert_eq!(trimmed["state"][0], Value::Null);
    assert_eq!(
        trimmed["lines"]["nested"]["points"],
        json!([{"time":basis,"value":2}])
    );
    assert_eq!(original["frame"]["candles"].as_array().unwrap().len(), 100);
    assert_eq!(row["frame"]["candles"].as_array().unwrap().len(), 101);
}
