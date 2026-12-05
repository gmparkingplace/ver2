use chart_low_entry::*;
use serde_json::{json, Value};
fn sample(family: &str) -> Vec<Value> {
    let mut bars: Vec<_> = (0..44)
        .map(|i| {
            let d =
                chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + chrono::Duration::days(i);
            json!({"time":d.to_string(),"open":100,"high":102,"low":98,"close":100,"volume":100})
        })
        .collect();
    let mut set = |i: usize, low: f64, high: f64, close: f64, volume: f64| {
        let time = bars[i]["time"].clone();
        bars[i] = json!({"time":time,"open":high.min(low.max(close-0.5)),"low":low,"high":high,"close":close,"volume":volume});
    };
    set(18, 95., 99., 97., 200.);
    set(19, 97., 103., 100., 100.);
    set(20, 98., 104., 101., 100.);
    if family == "H" {
        set(23, 98., 103., 100., 100.);
        set(24, 97., 100., 98., 80.);
        set(25, 98., 103., 101., 100.);
        set(26, 99., 106., 105., 200.);
        for i in 27..44 {
            set(i, 103., 107., 105., 150.);
        }
    } else {
        set(24, 93.7, 100., 97., 200.);
        set(25, 97., 103., 101., 100.);
        set(26, 98., 104., 102., 100.);
        set(27, 97., 101., 99., 100.);
        set(28, 95.5, 99., 97., 60.);
        set(29, 97., 103., 100., 70.);
        set(30, 98., 107., 105., 200.);
        for i in 31..44 {
            set(i, 103., 107., 105., 150.);
        }
    }
    bars
}
fn input(bars: &[Value], i: usize) -> Value {
    json!({"symbol":"TEST","timeframe":"D","candles":bars,"observedThrough":bars[i]["time"],"confirmedThrough":bars[i]["time"]})
}
fn decision(a: &Value, selected: Value) -> Value {
    evaluate(&json!({"analysis":a,"selected":selected,"timing":{"judgmentReady":true}}))
}
#[test]
fn right_hand_confirmation() {
    let b = sample("H");
    assert!(analyze(&input(&b, 25))["current"]["H"].is_null());
    let a = analyze(&input(&b, 26));
    assert_eq!(a["current"]["H"]["phase"], "ready");
    assert_eq!(a["current"]["H"]["testTime"], b[24]["time"]);
    assert_eq!(a["current"]["H"]["knownAt"], b[26]["time"]);
}
#[test]
fn reclaim_transitions() {
    let b = sample("R");
    let a = analyze(&input(&b, 30));
    let phases: Vec<_> = a["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["family"] == "R")
        .map(|e| e["phase"].as_str().unwrap())
        .collect();
    assert_eq!(phases, ["breached", "reclaimed", "tested", "ready"]);
}
#[test]
fn all_prefixes_causal() {
    for family in ["R", "H"] {
        let b = sample(family);
        for i in 0..b.len() {
            assert_eq!(analyze(&input(&b, i)), analyze(&input(&b[..=i], i)));
        }
    }
}
#[test]
fn future_invalid_not_read() {
    let mut b = sample("R");
    let expected = analyze(&input(&b, 30));
    b[40] = json!({"time":"bad","low":-1});
    assert_eq!(analyze(&input(&b, 30)), expected);
}
#[test]
fn stop_boundary_strict() {
    let mut b = sample("H");
    let a = analyze(&input(&b, 26));
    let stop = a["current"]["H"]["invalidationLevel"].as_f64().unwrap();
    b[27]["low"] = json!(stop);
    assert_eq!(analyze(&input(&b, 27))["current"]["H"]["phase"], "ready");
    b[27]["low"] = json!(stop - 1e-8);
    assert_eq!(
        analyze(&input(&b, 28))["current"]["H"]["phase"],
        "invalidated"
    );
}
#[test]
fn chase_boundary_strict() {
    let mut b = sample("H");
    let a = analyze(&input(&b, 26));
    let cap = a["current"]["H"]["chaseLimit"].as_f64().unwrap();
    b[27]["high"] = json!(cap + 1.);
    b[27]["close"] = json!(cap);
    assert_eq!(
        decision(&analyze(&input(&b, 27)), json!(["H"]))["code"],
        "candidate"
    );
    b[27]["close"] = json!(cap + 1e-8);
    assert_eq!(
        decision(&analyze(&input(&b, 27)), json!(["H"]))["code"],
        "chase"
    );
}
#[test]
fn fixed_levels_and_review_expiry() {
    for (family, i) in [("R", 30), ("H", 26)] {
        let b = sample(family);
        let a = analyze(&input(&b, i));
        for j in 0..=3 {
            let x = analyze(&input(&b, i + j));
            for key in [
                "id",
                "signalAt",
                "atrAnchor",
                "referencePrice",
                "triggerLevel",
                "invalidationLevel",
                "chaseLimit",
            ] {
                assert_eq!(x["current"][family][key], a["current"][family][key]);
            }
            assert_eq!(
                decision(&x, json!([family]))["signalAge"].as_f64(),
                Some(j as f64)
            );
        }
        assert_eq!(
            analyze(&input(&b, i + 4))["current"][family]["phase"],
            "expired"
        );
    }
}
#[test]
fn historical_retains_exit_evidence() {
    let mut b = sample("H");
    let a = analyze(&input(&b, 26));
    b[27]["low"] = json!(a["current"]["H"]["invalidationLevel"].as_f64().unwrap() - 1e-8);
    let a = analyze(&input(&b, 28));
    let d = evaluate(&json!({"analysis":a,"selected":["H"],"historical":true}));
    assert_eq!(d["code"], "historical");
    assert_eq!(d["setupDecision"]["code"], "avoid");
    assert_eq!(d["exitEvidence"][0]["basis"], b[27]["time"]);
    assert!(d["exitEvidence"][0]["observed"].is_null());
}
#[test]
fn gap_resets_atr() {
    let mut b = sample("H");
    b[20]["close"] = Value::Null;
    let a = foundation(&input(&b, 43));
    assert_eq!(a["series"][21]["segment"], 1);
    assert!(a["series"][33]["atr"].is_null());
    assert!(a["series"][34]["atr"].is_number());
}
#[test]
fn missing_and_zero_volume_distinct() {
    let mut b = sample("H");
    b[20]["volume"] = json!(0);
    b[21].as_object_mut().unwrap().remove("volume");
    let a = foundation(&input(&b, 43));
    assert_eq!(a["series"][20]["volumeStatus"], "zero");
    assert_eq!(a["series"][21]["volumeStatus"], "missing");
    assert_eq!(a["status"], "ready");
}
#[test]
fn invalid_data_not_repaired() {
    let mut b = sample("H");
    b[10]["close"] = json!("100");
    assert_eq!(foundation(&input(&b, 26))["error"]["code"], "invalid-price");
    b[10]["close"] = json!(200);
    assert_eq!(
        foundation(&input(&b, 26))["error"]["code"],
        "invalid-ohlc-range"
    );
}
#[test]
fn cache_corrections_and_lru() {
    let b = sample("H");
    let q = input(&b, 26);
    let mut c = LowCache::new(2);
    let original = c.analyze(&q);
    assert_eq!(c.analyze(&q), original);
    assert_eq!(c.stats()["hits"], 1);
    let mut changed = q.clone();
    changed["candles"][26]["volume"] = json!(201);
    let a = c.analyze(&changed);
    assert_eq!(a["revision"]["kind"], "source-correction");
    assert_eq!(a["revision"]["notify"], false);
    assert!(!a["revision"]["changedIds"].as_array().unwrap().is_empty());
    for i in 0..5 {
        changed["symbol"] = json!(format!("S{i}"));
        c.analyze(&changed);
    }
    assert_eq!(c.stats()["frames"], 2);
}
#[test]
fn chosen_h_and_selection_order() {
    let a = analyze(&input(&sample("R"), 30));
    let d = decision(&a, json!(["R", "H", "R", "Z"]));
    assert_eq!(d["selected"], json!(["R", "H"]));
    assert_eq!(d["structureId"], a["current"]["H"]["id"]);
    assert_eq!(d["chaseLimit"], a["current"]["H"]["chaseLimit"]);
}
#[test]
fn read_only_sqlite_selection() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("verification/tmp-native");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("cache-{}.sqlite3", std::process::id()));
    assert!(!path.exists());
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE entries(key TEXT PRIMARY KEY,value TEXT);")
            .unwrap();
        for (key, fetch) in [
            ("toss|TEST|D|1", "2026-01-01"),
            ("yfinance|TEST|D|2", "2026-01-02"),
        ] {
            let f = json!({"symbol":"TEST","tf":"D","candles":sample("H"),"fetchedAt":fetch});
            c.execute("INSERT INTO entries VALUES (?,?)", [key, &f.to_string()])
                .unwrap();
        }
    }
    let before = std::fs::read(&path).unwrap();
    let frames = read_cache(&path).unwrap();
    assert_eq!(frames.as_array().unwrap().len(), 1);
    assert_eq!(frames[0]["fetchedAt"], "2026-01-02");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!path.with_extension("sqlite3-wal").exists());
    let missing = folder.join("never-created.sqlite3");
    assert!(read_cache(&missing).is_err());
    assert!(!missing.exists());
}
#[test]
fn numeric_representation_is_js_number() {
    let bars: Vec<_> = sample("H")
        .into_iter()
        .enumerate()
        .map(|(i, mut b)| {
            b["time"] = json!(1767225600.0 + i as f64 * 14400.0);
            b
        })
        .collect();
    let q = json!({"symbol":"BTC-USD","timeframe":"H4","candles":bars,"observedThrough":1767225600_i64+26*14400,"confirmedThrough":1767225600_i64+26*14400,"params":{"atrPeriod":14.0,"leftBars":2.0,"rightBars":2.0}});
    assert_eq!(analyze(&q)["status"], "ready");
}
#[test]
fn frozen_original_deep_replay() {
    let rows = include_str!("../verification/baseline-1.jsonl");
    assert_eq!(rows, include_str!("../verification/baseline-2.jsonl"));
    let mut context = LowContext::new();
    let mut cache = LowCache::new(20);
    let mut count = 0;
    for line in rows.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let req = &row["request"];
        let result: Result<Value, String> = match req["op"].as_str().unwrap() {
            "foundation" => Ok(foundation(&req["input"])),
            "analyze" => Ok(analyze(&req["input"])),
            "evaluate" => Ok(evaluate(&req["input"])),
            "context" => context.evaluate(&req["input"]),
            "entryContext" => context.entry_context(&req["input"]),
            "chartDecision" => context.chart_decision(&req["input"]),
            "panel" => context.panel(&req["input"]),
            "cache" => Ok(cache.analyze(&req["input"])),
            "stats" => Ok(cache.stats()),
            "low" => low(&req["frames"], &req["options"]),
            "view" => Ok(
                json!({"visible":visible(&req["analysis"]),"markers":markers(&req["structure"]),"geometry":geometry(&req["structure"])}),
            ),
            op => panic!("검산 연산 누락: {op}"),
        };
        let actual = result.unwrap_or_else(|error| json!({"error":error}));
        assert_deep(&row["expected"], &actual, "$", row["id"].as_str().unwrap());
        count += 1;
    }
    assert!(count >= 1500);
}
fn assert_deep(expected: &Value, actual: &Value, path: &str, id: &str) {
    match (expected, actual) {
        (Value::Number(a), Value::Number(b)) => assert_eq!(a.as_f64(), b.as_f64(), "{id}: {path}"),
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{id}: {path}");
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                assert_deep(a, b, &format!("{path}[{i}]"), id);
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "{id}: {path}");
            for (k, v) in a {
                assert!(b.contains_key(k), "{id}: {path}.{k} 누락");
                assert_deep(v, &b[k], &format!("{path}.{k}"), id);
            }
        }
        _ => assert_eq!(expected, actual, "{id}: {path}"),
    }
}
