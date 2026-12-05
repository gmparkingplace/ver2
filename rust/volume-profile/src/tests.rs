//! 원문 계약과 경계값을 직접 고정하는 Rust 단위 시험.

use super::*;
use serde_json::json;

fn bar(i: usize) -> Value {
    json!({
        "time": format!("T{i}"),
        "open": 100 + i,
        "high": 103 + i,
        "low": 99 + i,
        "close": 101 + i,
        "volume": 1000 + i * 50,
    })
}

fn series(n: usize) -> Vec<Value> {
    (0..n).map(bar).collect()
}

type Mutation = Box<dyn Fn(&mut Value)>;

fn object(value: &mut Value) -> &mut Map<String, Value> {
    value.as_object_mut().unwrap()
}

#[test]
fn slice_end_matches_js_slice() {
    assert_eq!(slice_end(20, -1.0), 0);
    assert_eq!(slice_end(20, -2.0), 19);
    assert_eq!(slice_end(20, -21.0), 0);
    assert_eq!(slice_end(20, -1.5), 0);
    assert_eq!(slice_end(20, -2.5), 19);
    assert_eq!(slice_end(20, 1.9), 2);
    assert_eq!(slice_end(20, 9.9), 10);
    assert_eq!(slice_end(20, 19.0), 20);
    assert_eq!(slice_end(20, 25.0), 20);
    assert_eq!(slice_end(20, f64::NAN), 0);
    assert_eq!(slice_end(20, f64::INFINITY), 20);
    assert_eq!(slice_end(20, f64::NEG_INFINITY), 0);
    assert_eq!(slice_end(0, -1.0), 0);
    assert_eq!(slice_end(0, 0.0), 0);
}

#[test]
fn build_matches_window_and_count_contract() {
    let candles = series(20);
    let out = build(&candles, 19.0).unwrap().unwrap();
    assert_eq!(out.version, "vp-1");
    assert_eq!(out.method, "hlc3");
    assert_eq!(out.bin_count, 12);
    assert_eq!(out.count, 20);
    assert_eq!(out.from, Some(json!("T0")));
    assert_eq!(out.to, Some(json!("T19")));
    let expected_total: f64 = (0..20).map(|i| (1000 + i * 50) as f64).sum();
    assert_eq!(out.total, expected_total);
    assert_eq!(out.bins.len(), 12);
    for bin in &out.bins {
        assert_eq!(bin.share, bin.volume / expected_total);
    }
    assert!(out.bins.iter().any(|bin| bin.peak));

    let part = build(&candles, 9.0).unwrap().unwrap();
    assert_eq!(part.count, 10);
    assert_eq!(part.to, Some(json!("T9")));
    assert!(build(&candles, 8.0).unwrap().is_none());
    assert!(build(&candles, -1.0).unwrap().is_none());
    assert_eq!(build(&candles, -2.0).unwrap().unwrap().count, 19);
    assert_eq!(build(&candles, -2.5).unwrap().unwrap().count, 19);
    assert!(build(&candles, -1.5).unwrap().is_none());
    assert_eq!(build(&candles, f64::INFINITY).unwrap().unwrap().count, 20);
    assert!(build(&candles, f64::NEG_INFINITY).unwrap().is_none());
    assert!(build(&candles, f64::NAN).unwrap().is_none());
    assert_eq!(build_at(&candles, 9).unwrap().unwrap().count, 10);
}

#[test]
fn invalid_candles_are_filtered_without_reordering() {
    let cases: Vec<(&str, Mutation)> = vec![
        ("low zero", Box::new(|c| object(c)["low"] = json!(0))),
        ("low negative", Box::new(|c| object(c)["low"] = json!(-1))),
        (
            "high below low",
            Box::new(|c| object(c)["high"] = json!(98)),
        ),
        (
            "close below low",
            Box::new(|c| object(c)["close"] = json!(98)),
        ),
        (
            "close above high",
            Box::new(|c| object(c)["close"] = json!(999)),
        ),
        (
            "volume negative",
            Box::new(|c| object(c)["volume"] = json!(-1)),
        ),
        (
            "volume string",
            Box::new(|c| object(c)["volume"] = json!("1000")),
        ),
        (
            "volume null",
            Box::new(|c| object(c)["volume"] = json!(null)),
        ),
        (
            "low missing",
            Box::new(|c| {
                object(c).remove("low");
            }),
        ),
        (
            "volume missing",
            Box::new(|c| {
                object(c).remove("volume");
            }),
        ),
        ("low nan", Box::new(|c| object(c)["low"] = json!(f64::NAN))),
        (
            "high infinite",
            Box::new(|c| object(c)["high"] = json!(f64::INFINITY)),
        ),
    ];
    for (name, mutate) in cases {
        let mut candles = series(20);
        mutate(&mut candles[5]);
        let out = build(&candles, 19.0)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .unwrap_or_else(|| panic!("{name}: 19 valid candles must build"));
        assert_eq!(out.count, 19, "{name}");
        // 앞 10개 유효 봉의 from과 마지막 유효 봉의 to를 보존한다.
        assert_eq!(out.from, Some(json!("T0")), "{name}");
        assert_eq!(out.to, Some(json!("T19")), "{name}");
    }
}

#[test]
fn non_object_candles_are_filtered_but_null_throws() {
    let mut candles = series(20);
    candles[5] = json!(42);
    assert_eq!(build(&candles, 19.0).unwrap().unwrap().count, 19);

    let mut candles = series(20);
    candles[5] = json!([1, 2, 3]);
    assert_eq!(build(&candles, 19.0).unwrap().unwrap().count, 19);

    let mut candles = series(20);
    candles[5] = Value::Null;
    assert_eq!(
        build(&candles, 19.0).unwrap_err(),
        Error::NullBar { index: 5 }
    );
    // index 밖의 null 봉은 slice에 들어가지 않는다.
    assert_eq!(build(&candles, 4.0).unwrap(), None);
}

#[test]
fn flat_price_uses_one_bin() {
    let mut candles = series(20);
    for candle in &mut candles {
        let value = object(candle);
        value["low"] = json!(100);
        value["high"] = json!(100);
        value["close"] = json!(100);
    }
    let out = build(&candles, 19.0).unwrap().unwrap();
    assert_eq!(out.bin_count, 1);
    assert_eq!(out.bins.len(), 1);
    assert_eq!(out.bins[0].low, 100.0);
    assert_eq!(out.bins[0].high, 100.0);
    assert_eq!(out.total, 29500.0);
    assert_eq!(out.bins[0].share, 1.0);
    assert!(out.bins[0].peak);
}

#[test]
fn zero_volume_has_zero_shares_and_no_peak() {
    let mut candles = series(20);
    for candle in &mut candles {
        object(candle)["volume"] = json!(0);
    }
    let out = build(&candles, 19.0).unwrap().unwrap();
    assert_eq!(out.total, 0.0);
    assert!(out.bins.iter().all(|bin| bin.share == 0.0));
    assert!(out.bins.iter().all(|bin| !bin.peak));
}

#[test]
fn equal_max_bins_are_all_peaks() {
    let mut candles = Vec::new();
    for i in 0..10 {
        candles.push(json!({
            "time": format!("A{i}"),
            "low": 100, "high": 101, "close": 101, "volume": 100,
        }));
        candles.push(json!({
            "time": format!("B{i}"),
            "low": 199, "high": 200, "close": 199, "volume": 100,
        }));
    }
    let out = build(&candles, 19.0).unwrap().unwrap();
    assert_eq!(out.total, 2000.0);
    assert_eq!(out.bins.iter().filter(|bin| bin.peak).count(), 2);
    assert!(out
        .bins
        .iter()
        .filter(|bin| bin.peak)
        .all(|bin| bin.volume == 1000.0));
}

#[test]
fn overflow_becomes_json_null_like_json_stringify() {
    let mut candles = Vec::new();
    for i in 0..10 {
        candles.push(json!({
            "time": format!("T{i}"),
            "low": 100, "high": 100, "close": 100, "volume": 1e308,
        }));
    }
    let out = build(&candles, 9.0).unwrap().unwrap();
    assert!(out.total.is_infinite());
    assert_eq!(out.bin_count, 1);
    assert!(out.bins[0].volume.is_infinite());
    assert!(out.bins[0].share.is_nan());
    assert!(out.bins[0].peak);

    let value = out.to_json_value();
    assert_eq!(value["total"], Value::Null);
    assert_eq!(value["bins"][0]["volume"], Value::Null);
    assert_eq!(value["bins"][0]["share"], Value::Null);
    assert_eq!(value["bins"][0]["peak"], json!(true));
    assert_eq!(
        out.to_js_json(),
        r#"{"version":"vp-1","method":"hlc3","binCount":1,"from":"T0","to":"T9","count":10,"total":null,"bins":[{"low":100,"high":100,"volume":null,"share":null,"peak":true}]}"#
    );
}

#[test]
fn missing_and_null_time_keep_json_shape() {
    let mut candles = series(20);
    object(&mut candles[0]).remove("time");
    object(&mut candles[19]).remove("time");
    let out = build(&candles, 19.0).unwrap().unwrap();
    assert_eq!(out.from, None);
    assert_eq!(out.to, None);
    let value = out.to_json_value();
    assert!(value.get("from").is_none());
    assert!(value.get("to").is_none());

    let mut candles = series(20);
    object(&mut candles[19])["time"] = Value::Null;
    let out = build(&candles, 19.0).unwrap().unwrap();
    assert_eq!(out.to, Some(Value::Null));
    assert_eq!(out.to_json_value()["to"], Value::Null);
}

#[test]
fn payload_latest_and_as_of_contract() {
    let lookup = json!({
        "symbol": "TST",
        "source": "toss",
        "candles": series(20),
        "extra": "ignored",
    });

    let latest = payload(&lookup, "CODE", None, Some("caller-provided")).unwrap();
    assert_eq!(latest.index, 19);
    assert_eq!(latest.as_of, json!("T19"));
    assert_eq!(latest.symbol, json!("TST"));
    assert_eq!(latest.source, json!("toss"));
    assert_eq!(latest.js_origin.as_deref(), Some("caller-provided"));
    assert_eq!(latest.volume_profile.as_ref().unwrap().count, 20);
    let value = latest.to_json_value();
    assert_eq!(
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec![
            "symbol",
            "asOf",
            "index",
            "source",
            "jsOrigin",
            "volumeProfile"
        ]
    );

    let first = payload(&lookup, "CODE", Some("T0"), None).unwrap();
    assert_eq!(first.index, 0);
    assert_eq!(first.as_of, json!("T0"));
    assert_eq!(first.js_origin, None);
    assert_eq!(first.to_json_value()["jsOrigin"], Value::Null);
    assert!(first.volume_profile.is_none());

    let ninth = payload(&lookup, "CODE", Some("T9"), None).unwrap();
    assert_eq!(ninth.index, 9);
    assert_eq!(ninth.volume_profile.as_ref().unwrap().count, 10);
    assert_eq!(ninth.volume_profile.as_ref().unwrap().to, Some(json!("T9")));

    let error = payload(&lookup, "CODE", Some("T20"), None).unwrap_err();
    assert_eq!(
        error.to_string(),
        "해당 날짜 봉 없음 (정확한 봉 날짜 사용): T20"
    );
}

#[test]
fn payload_symbol_source_and_origin_are_not_invented() {
    let lookup = json!({"candles": series(20)});
    let out = payload(&lookup, "FALLBACK", None, None).unwrap();
    assert_eq!(out.symbol, json!("FALLBACK"));
    assert_eq!(out.source, Value::Null);
    assert_eq!(out.js_origin, None);
    assert_eq!(out.to_json_value()["jsOrigin"], Value::Null);

    let lookup = json!({"symbol": null, "source": null, "candles": series(20)});
    let out = payload(&lookup, "FALLBACK", None, Some("origin")).unwrap();
    assert_eq!(out.symbol, Value::Null);
    assert_eq!(out.source, Value::Null);
    assert_eq!(out.to_json_value()["jsOrigin"], json!("origin"));
}

#[test]
fn payload_rejects_missing_candles_and_reports_objects() {
    let error = payload(&json!({"symbol": "X"}), "X", None, None).unwrap_err();
    assert_eq!(error.to_string(), "차트 자료 없음: X");
    let error = payload(&json!({"candles": []}), "Y", None, None).unwrap_err();
    assert_eq!(error.to_string(), "차트 자료 없음: Y");

    let mut candles = series(20);
    candles[3] = json!(7);
    let error = payload(&json!({"candles": candles}), "Z", Some("T4"), None).unwrap_err();
    assert_eq!(error, Error::BarNotObject { index: 3 });
}

#[test]
fn payload_uses_raw_bar_time_even_when_build_filters_it() {
    let mut candles = series(20);
    object(&mut candles[19])["close"] = json!(999);
    let out = payload(&json!({"candles": candles}), "X", None, None).unwrap();
    assert_eq!(out.index, 19);
    assert_eq!(out.as_of, json!("T19"));
    let profile = out.volume_profile.unwrap();
    assert_eq!(profile.count, 19);
    assert_eq!(profile.to, Some(json!("T18")));

    let mut candles = series(20);
    object(&mut candles[19]).remove("time");
    let out = payload(&json!({"candles": candles}), "X", None, None).unwrap();
    assert_eq!(out.as_of, Value::Null);
    let profile = out.volume_profile.unwrap();
    assert_eq!(profile.count, 20);
    assert_eq!(profile.to, None);
}

#[test]
fn payload_as_of_uses_first_duplicate_and_empty_time() {
    let mut candles = series(20);
    object(&mut candles[1])["time"] = json!("X");
    object(&mut candles[2])["time"] = json!("X");
    let out = payload(&json!({"candles": candles}), "X", Some("X"), None).unwrap();
    assert_eq!(out.index, 1);

    let mut candles = series(20);
    object(&mut candles[0])["time"] = json!("");
    let out = payload(&json!({"candles": candles}), "X", Some(""), None).unwrap();
    assert_eq!(out.index, 0);
    assert_eq!(out.as_of, json!(""));
}

#[test]
fn js_number_formatting_matches_json_stringify() {
    let value = json!([
        1e21,
        1e20,
        1e-6,
        1e-7,
        5e-324,
        1.7976931348623157e308,
        9007199254740993.0,
        -0.0,
        0.0,
        100.0,
        0.1
    ]);
    assert_eq!(
        value_to_js_json(&value),
        "[1e+21,100000000000000000000,0.000001,1e-7,5e-324,1.7976931348623157e+308,9007199254740992,0,0,100,0.1]"
    );
}

#[test]
fn subnormal_price_width_with_zero_step_uses_one_slot_in_twelve_bins() {
    let mut candles = Vec::new();
    for i in 0..10 {
        candles.push(json!({
            "time": format!("T{i}"),
            "low": 5e-324,
            "high": 1e-323,
            "close": 1e-323,
            "volume": 1,
        }));
    }
    let out = build(&candles, 9.0).unwrap().unwrap();
    // high !== low이므로 12구간이지만 (high-low)/12가 0으로 언더플로한다.
    assert_eq!(out.bin_count, 12);
    assert_eq!(out.bins[0].volume, 10.0);
    assert!(out.bins[1..].iter().all(|bin| bin.volume == 0.0));
}

#[test]
fn js_time_numbers_round_like_json_parse_but_payload_asof_stays_python_exact() {
    let mut candles = series(20);
    object(&mut candles[19])["time"] = json!(9007199254740993u64);
    let profile = build(&candles, 19.0).unwrap().unwrap();
    // Node의 JSON.parse는 2^53 초과 정수를 f64로 반올림한다.
    assert!(profile.to_js_json().contains(r#""to":9007199254740992"#));

    let mut candles = series(20);
    object(&mut candles[19])["time"] = json!([9007199254740993u64]);
    let profile = build(&candles, 19.0).unwrap().unwrap();
    assert!(profile.to_js_json().contains(r#""to":[9007199254740992]"#));

    // payload의 asOf는 Python이 lookup JSON에서 읽은 값이라 정수를 보존한다.
    let mut candles = series(20);
    object(&mut candles[19])["time"] = json!(9007199254740993u64);
    let out = payload(&json!({"candles": candles}), "X", None, None).unwrap();
    assert_eq!(out.as_of, json!(9007199254740993u64));
    assert!(out
        .volume_profile
        .unwrap()
        .to_js_json()
        .contains(r#""to":9007199254740992"#));
}

#[test]
fn total_sums_bins_in_bin_order_not_candle_order() {
    // bin 0: 1e16, bin 1: 1, bin 2: 1. 캔들 순서로 더하면 (1+1)+1e16 = 1e16+2지만
    // 원본 reduce는 bin 0부터 더해 1e16이 된다.
    let mut candles = vec![
        json!({"time": "L", "low": 100, "high": 100, "close": 100, "volume": 0}),
        json!({"time": "H", "low": 112, "high": 112, "close": 112, "volume": 0}),
        json!({"time": "B1", "low": 101.5, "high": 101.5, "close": 101.5, "volume": 1}),
        json!({"time": "B2", "low": 102.5, "high": 102.5, "close": 102.5, "volume": 1}),
        json!({"time": "B0", "low": 100.5, "high": 100.5, "close": 100.5, "volume": 1e16}),
    ];
    for i in 0..9 {
        candles.push(json!({
            "time": format!("F{i}"),
            "low": 104.5, "high": 104.5, "close": 104.5, "volume": 0,
        }));
    }
    let out = build(&candles, candles.len() as f64 - 1.0)
        .unwrap()
        .unwrap();
    assert_eq!(out.bin_count, 12);
    assert_eq!(out.bins[0].volume, 1e16);
    assert_eq!(out.bins[1].volume, 1.0);
    assert_eq!(out.bins[2].volume, 1.0);
    assert_eq!(out.total, 1e16);
    assert_eq!(out.bins[0].share, 1.0);
    assert_eq!(out.bins[1].share, 1e-16);
    assert!(out.bins[0].peak);
}
