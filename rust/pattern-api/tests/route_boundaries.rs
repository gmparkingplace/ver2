//! 표시 시각의 경계와 저장 원문 보존. 시계와 입력을 주입하며 외부에 연결하지 않는다.
use chart_market_store::MarketStore;
use chart_offline_server::{Request, ServiceRoutes};
use chart_pattern_api::{
    result_key, settings,
    window::{project, within},
    Features, PatternApi,
};
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use std::{net::Ipv4Addr, path::Path};
fn req(m: &str, path: &str) -> Request {
    Request {
        method: m.to_owned(),
        target: path.to_owned(),
        headers: vec![("Host".into(), "127.0.0.1:31000".into())],
        body: vec![],
        peer_ip: Ipv4Addr::LOCALHOST.into(),
    }
}
fn call(api: &PatternApi, mut req: Request, path: &str, query: &str) -> (u16, Value) {
    req.target = path.to_string();
    api.handle(&req, path, query, 31000).unwrap()
}
fn clock() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2024-05-31T12:00:00.000001Z")
        .unwrap()
        .to_utc()
}
#[test]
fn zero_and_ninety_seconds_inclusive_without_renewal_or_promotion() {
    let db = MarketStore::open(Path::new(":memory:")).unwrap();
    let tf = "D";
    let symbol = "NVDA";
    let levels = settings(None).unwrap();
    let key = result_key(symbol, &levels, "horizontal", tf).unwrap();
    let make = |age| {
        let src = (clock() - Duration::microseconds(age)).to_rfc3339();
        json!({"symbol":symbol,"timeframe":tf,"ruleVersion":"horizontal-d-v1","sourceFetchedAt":src,"provisionalEligible":true,"trackedEvents":[1],"barHashes":{"y":"x"},"timeline":[{"barTime":"2024-02-28","confirmed":true},{"barTime":"2024-02-29","confirmed":true,"levels":[{"status":"confirmed"}]},{"barTime":"2024-05-31","confirmed":false,"levels":[{"anchorTime":"2024-02-29","status":"testing"},{"anchorTime":"2024-02-28","status":"outside"}]}]})
    };
    let dates: [(i64, bool); 5] = [
        (-1, false),
        (0, true),
        (89_999_999, true),
        (90_000_000, true),
        (90_000_001, false),
    ];
    for &(age, _) in &dates {
        let s = format!("S{}", age.unsigned_abs());
        let s = if age < 0 { format!("NEG{s}") } else { s };
        let mut v = make(age);
        v["symbol"] = s.clone().into();
        db.pattern_publish(
            &result_key(&s, &levels, "horizontal", tf).unwrap(),
            &mut v,
            &mut [],
        )
        .unwrap()
    }
    let mut original = make(90_000_001);
    db.pattern_publish(&key, &mut original, &mut []).unwrap();
    let api = PatternApi::with_runtime(
        db,
        Features::parse("horizontal").unwrap(),
        "test-token".into(),
        clock,
    );
    for (age, fresh) in dates {
        let s = if age < 0 {
            format!("NEGS{}", age.unsigned_abs())
        } else {
            format!("S{age}")
        };
        let q = format!("symbol={s}");
        let (status, out) = call(&api, req("GET", "/"), "/api/patterns", &q);
        assert_eq!(status, 200);
        assert_eq!(out["cachedResult"], true);
        assert_eq!(out["readAt"], "2024-05-31T12:00:00.000001+00:00");
        assert_eq!(out["provisionalEligible"], fresh);
        assert_eq!(out["timeline"][0]["levels"][0]["status"], "confirmed");
        assert_eq!(out["timeline"][1]["levels"].as_array().unwrap().len(), 1);
        assert_eq!(
            out["timeline"][1]["levels"][0]["status"],
            if fresh { "testing" } else { "paused" }
        );
        assert_eq!(out["window"]["start"], "2024-02-29");
        assert!(out.get("barHashes").is_none() && out.get("trackedEvents").is_none());
        assert_eq!(out["sourceFetchedAt"], make(age)["sourceFetchedAt"]);
    }
}
#[test]
fn rounded_timestamps_and_broken_source_never_change_saved_result() {
    let db = std::sync::Arc::new(MarketStore::open(Path::new(":memory:")).unwrap());
    let api = PatternApi::with_runtime(
        db.clone(),
        Features::parse("horizontal").unwrap(),
        "token".into(),
        || "3333-06-30T13:00:00Z".parse().unwrap(),
    );
    let key = result_key("T", &settings(None).unwrap(), "horizontal", "D").unwrap();
    for (source, fresh) in [
        ("3333-06-30T12:58:29.999999Z", Some(true)),
        ("3333-06-30T13:00:00.000001Z", Some(true)),
        ("3333-06-30T12:58:29.999900Z", Some(false)),
        ("3333-06-30T13:00:00.000100Z", Some(false)),
        ("3333-06-30T13:00:00", None),
        ("not-a-time", None),
    ] {
        let mut saved = json!({"symbol":"T","ruleVersion":"horizontal-d-v1","sourceFetchedAt":source,"provisionalEligible":true,"timeline":[{"barTime":"3333-06-30","confirmed":false,"levels":[{"status":"testing"}]}]});
        db.pattern_publish(&key, &mut saved, &mut []).unwrap();
        let stamp = db.publication_stamp().unwrap();
        let (status, out) = call(&api, req("GET", "/"), "/api/patterns", "symbol=T");
        if let Some(fresh) = fresh {
            assert_eq!(status, 200, "{source}: {out}");
            assert_eq!(out["provisionalEligible"], fresh);
            assert_eq!(
                out["timeline"][0]["levels"][0]["status"],
                if fresh { "testing" } else { "paused" }
            );
        } else {
            assert_eq!((status, out), (400, json!({"kind":"invalid-request"})));
        }
        assert_eq!(db.pattern_result(&key).unwrap().as_ref(), Some(&saved));
        assert_eq!(db.publication_stamp().unwrap(), stamp);
    }
}
#[test]
fn cursor_is_raw_tail_not_last_visible_and_limit_is_before_filter() {
    let db = MarketStore::open(Path::new(":memory:")).unwrap();
    let mut result = json!({"symbol":"NVDA","timeline":[{"barTime":"2024-05-31"}]});
    let mut pairs = Vec::new();
    for i in 1..=102 {
        let time = if [1, 101].contains(&i) {
            "2024-05-31"
        } else {
            "2024-01-01"
        };
        pairs.push((json!({"eventId":format!("e{i}"),"confirmedBarTime":time,"poleStartTime":"","anchorTime":time}),json!({"snapshotId":format!("s{i}")})))
    }
    db.pattern_publish("test", &mut result, &mut pairs).unwrap();
    let api = PatternApi::with_runtime(
        db,
        Features::parse("flag").unwrap(),
        "test-token".into(),
        clock,
    );
    for (q, last, visible) in [
        ("cursor=0", 100, vec![1]),
        ("cursor=%EF%BC%91_%EF%BC%90%EF%BC%90", 102, vec![101]),
        ("cursor=101", 102, vec![]),
        ("cursor=102", 102, vec![]),
        ("tf=H4", 100, vec![]),
    ] {
        let (s, v) = call(&api, req("GET", "/"), "/api/events", q);
        assert_eq!(s, 200, "{q}");
        assert_eq!(v["nextCursor"], last);
        assert_eq!(
            v["events"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["cursor"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            visible
        );
    }
    for q in [
        "cursor=-1",
        "cursor=99999999999999999999999",
        "cursor=0__1",
        "tf=W",
        "cursor=%2B-0",
    ] {
        assert_eq!(
            call(&api, req("GET", "/"), "/api/events", q),
            (400, json!({"kind":"invalid-request"}))
        );
    }
}
#[test]
fn projected_and_stored_event_windows_keep_distinct_falsy_semantics() {
    let end = json!("2024-05-31");
    assert!(within(
        &json!({"poleStartTime":false,"anchorTime":null,"confirmedBarTime":"2024-02-29"}),
        &end
    )
    .unwrap());
    assert!(!within(
        &json!({"poleStartTime":"2024-02-28","barTime":"2024-04-01"}),
        &end
    )
    .unwrap());
    assert!(within(&json!({"barTime":120}), &end).is_err());
    let mut blank = json!({"timeline":[],"barHashes":true});
    project(&mut blank).unwrap();
    assert_eq!(blank["barHashes"], true);
}
#[test]
fn settings_and_read_permissions_precede_body_and_method() {
    let make = |f| {
        PatternApi::with_runtime(
            MarketStore::open(Path::new(":memory:")).unwrap(),
            f,
            "test-token".into(),
            clock,
        )
    };
    let api = make(Features::parse("flag").unwrap());
    let path = "/api/pattern-levels";
    let mut r = req("POST", path);
    assert_eq!(api.body_limit(&r, path, 31000), 0);
    assert_eq!(
        call(&api, r.clone(), path, ""),
        (403, json!({"kind":"session-required"}))
    );
    r.headers.extend([
        ("X-Chart-Session".into(), "test-token".into()),
        (
            "Content-Type".into(),
            "application/json; charset=utf-8".into(),
        ),
    ]);
    r.body = br#"{"symbol":"005930","tf":"M5","levels":{"resistance":12,"support":6}}"#.to_vec();
    r.headers
        .push(("Content-Length".into(), r.body.len().to_string()));
    assert_eq!(api.body_limit(&r, path, 31000), 1024);
    let (s, v) = call(&api, r.clone(), path, "");
    assert_eq!(s, 200);
    assert_eq!(v["symbol"], "005930.KS");
    assert_eq!(v["levels"]["support"].as_f64(), Some(6.0));
    r.method = "PUT".into();
    assert_eq!(api.body_limit(&r, path, 31000), 0);
    assert_eq!(
        call(&api, r.clone(), path, ""),
        (405, json!({"kind":"method-not-allowed"}))
    );
    r.headers
        .push(("Origin".into(), "http://localhost:31000".into()));
    assert_eq!(
        call(&api, r.clone(), path, ""),
        (403, json!({"kind":"same-origin-required"}))
    );
    r.headers.pop();
    r.headers
        .push(("Sec-Fetch-Site".into(), "same-site".into()));
    assert_eq!(
        call(&api, r, path, ""),
        (403, json!({"kind":"same-origin-required"}))
    );
    assert_eq!(
        call(&make(Features::default()), req("POST", path), path, ""),
        (503, json!({"kind":"patterns-disabled"}))
    );
}
