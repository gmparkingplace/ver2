//! 공개 접점의 계약 시험. 원본 대조는 `tests/oracle.rs`가 맡는다.
use chart_json_compat::{dumps, Layout};
use chart_pattern_engine::BarTime;
use chart_pattern_profiles::{
    parameters, rule_version, run, Thresholds, BALANCED, INVALID_RESULT, LEGACY, UNKNOWN_PROFILE,
    UNSUPPORTED_TIMEFRAME,
};
use serde_json::{json, Map, Value};

const BASE: i64 = 1_767_571_200; // 2026-01-05T00:00:00Z, 14400의 배수

fn daily(count: usize) -> Vec<Value> {
    (0..count)
        .map(|index| {
            json!({
                "time": format!("2026-01-{:02}", index + 1),
                "open": 100,
                "high": 101,
                "low": 99,
                "close": 100,
                "volume": 100,
            })
        })
        .collect()
}

fn intraday(step: i64, count: usize, missing: Option<i64>) -> Vec<Value> {
    (0..count)
        .map(|index| {
            let mut row = json!({
                "time": BASE + index as i64 * step,
                "open": 100,
                "high": 101,
                "low": 99,
                "close": 100,
                "volume": 100,
            });
            if let Some(missing) = missing {
                row["missingBarsBefore"] = json!(missing);
            }
            row
        })
        .collect()
}

/// `index`부터 `bars`칸을 밀고 첫 결측 봉에 표식을 세운다(주식 분봉).
fn stock_gap(mut rows: Vec<Value>, index: usize, bars: i64) -> Vec<Value> {
    let step = rows[1]["time"].as_i64().unwrap() - rows[0]["time"].as_i64().unwrap();
    for row in rows.iter_mut().skip(index) {
        let time = row["time"].as_i64().unwrap() + step * bars;
        row["time"] = json!(time);
    }
    rows[index]["missingBarsBefore"] = json!(bars);
    rows
}

fn coin_gap(mut rows: Vec<Value>, index: usize, bars: i64) -> Vec<Value> {
    let step = rows[1]["time"].as_i64().unwrap() - rows[0]["time"].as_i64().unwrap();
    for row in rows.iter_mut().skip(index) {
        let time = row["time"].as_i64().unwrap() + step * bars;
        row["time"] = json!(time);
    }
    rows
}

fn empty_compute(
    _rows: &[chart_pattern_engine::Candle],
    _symbol: &str,
    _timeframe: chart_pattern_engine::Timeframe,
    _cutoff: Option<BarTime>,
    _provisional: bool,
    _config: &Thresholds,
    _rule: &str,
) -> Result<Value, String> {
    Ok(json!({"timeline": [], "events": []}))
}

fn params<'a>(
    symbol: &'a str,
    timeframe: &'a str,
    cutoff: Option<&'a Value>,
    profile: &'a str,
) -> chart_pattern_engine::JsonParams<'a> {
    chart_pattern_engine::JsonParams {
        symbol,
        timeframe,
        confirmed_through: cutoff,
        provisional: false,
        levels: None,
        profile,
    }
}

#[test]
fn thresholds_match_the_two_python_profiles() {
    assert_eq!(LEGACY.version, 1);
    assert_eq!(LEGACY.fit_atr, 0.25);
    assert_eq!(LEGACY.containment, 0.8);
    assert_eq!(LEGACY.flat_slope, 0.02);
    assert_eq!(LEGACY.trend_slope, 0.03);
    assert_eq!(LEGACY.triangle_contacts, 5);
    assert_eq!(LEGACY.triangle_min, 10);
    assert_eq!(LEGACY.convergence, 0.6);
    assert_eq!(LEGACY.pole_atr, 3.0);
    assert_eq!(LEGACY.flag_slope, 0.02);
    assert_eq!(LEGACY.parallel_atr, 0.08);
    assert_eq!(LEGACY.retracement, 0.5);
    assert_eq!(LEGACY.flag_max, 20);
    assert_eq!(LEGACY.max_outside_run, 0);
    assert_eq!(LEGACY.structure.tolerance, 0.2);
    assert_eq!(LEGACY.structure.neckline, 0.1);
    assert_eq!(LEGACY.structure.min_sep, 3);
    assert_eq!(LEGACY.structure.max_bars, 60);
    assert_eq!(LEGACY.structure.head_atr, 0.3);
    assert_eq!(LEGACY.structure.confirm_bars, 10);

    assert_eq!(BALANCED.version, 2);
    assert_eq!(BALANCED.fit_atr, 0.4);
    assert_eq!(BALANCED.containment, 0.7);
    assert_eq!(BALANCED.flat_slope, 0.03);
    assert_eq!(BALANCED.trend_slope, 0.02);
    assert_eq!(BALANCED.triangle_contacts, 5);
    assert_eq!(BALANCED.triangle_min, 8);
    assert_eq!(BALANCED.convergence, 0.75);
    assert_eq!(BALANCED.pole_atr, 2.5);
    assert_eq!(BALANCED.flag_slope, 0.03);
    assert_eq!(BALANCED.parallel_atr, 0.12);
    assert_eq!(BALANCED.retracement, 0.618);
    assert_eq!(BALANCED.flag_max, 30);
    assert_eq!(BALANCED.max_outside_run, 2);
    assert_eq!(BALANCED.structure.tolerance, 0.25);
    assert_eq!(BALANCED.structure.neckline, 0.1);
    assert_eq!(BALANCED.structure.min_sep, 3);
    assert_eq!(BALANCED.structure.max_bars, 60);
    assert_eq!(BALANCED.structure.head_atr, 0.25);
    assert_eq!(BALANCED.structure.confirm_bars, 10);

    assert_eq!(parameters("Legacy"), Err(UNKNOWN_PROFILE.into()));
    assert_eq!(parameters(""), Err(UNKNOWN_PROFILE.into()));
}

#[test]
fn rule_versions_cover_families_timeframes_and_profiles() {
    assert_eq!(rule_version("flag", "D", "balanced").unwrap(), "flag-d-v2");
    assert_eq!(rule_version("flag", "D", "legacy").unwrap(), "flag-d-v1");
    assert_eq!(
        rule_version("triangle", "M5", "legacy").unwrap(),
        "triangle-m5-v1"
    );
    assert_eq!(
        rule_version("structure", "H4", "balanced").unwrap(),
        "structure-h4-v3"
    );
    assert_eq!(rule_version("flag", "H4", "legacy").unwrap(), "flag-h4-v1");
    assert_eq!(
        rule_version("flag", "H4", "unknown"),
        Err(UNKNOWN_PROFILE.into())
    );
    assert_eq!(
        rule_version("horizontal", "D", "balanced"),
        Err(UNSUPPORTED_TIMEFRAME.into())
    );
    assert_eq!(
        rule_version("Flag", "D", "balanced"),
        Err(UNSUPPORTED_TIMEFRAME.into())
    );
    assert_eq!(
        rule_version("flag", "W", "balanced"),
        Err(UNSUPPORTED_TIMEFRAME.into())
    );
    assert_eq!(
        rule_version("flag", "d", "balanced"),
        Err(UNSUPPORTED_TIMEFRAME.into())
    );
}

#[test]
fn daily_single_path_calls_compute_once_with_validated_rows() {
    let rows = daily(24);
    let candle_rows = Value::Array(rows.clone());
    let cutoff = rows[23]["time"].clone();
    let mut calls = Vec::new();
    let result = run(
        &candle_rows,
        params("TEST", "D", Some(&cutoff), "balanced"),
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            calls.push((
                rows.len(),
                symbol.to_string(),
                timeframe,
                cutoff,
                provisional,
                config.version,
                rule.to_string(),
            ));
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("일봉 성공");
    assert_eq!(
        calls,
        vec![(
            24,
            "TEST".to_string(),
            chart_pattern_engine::Timeframe::D,
            Some(BarTime::Daily(
                chart_pattern_engine::parse_daily_stamp("2026-01-24").unwrap()
            )),
            false,
            2,
            "flag-d-v2".to_string()
        )]
    );
    assert!(result.get("segmentCount").is_none());
    assert!(result.get("dataWarnings").is_none());
    assert_eq!(result["confirmedThrough"], json!("2026-01-24"));
    let keys: Vec<_> = result.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, vec!["timeline", "events", "confirmedThrough"]);
}

#[test]
fn legacy_profile_never_splits_intraday() {
    let rows = stock_gap(intraday(14_400, 12, Some(0)), 6, 2);
    let candle_rows = Value::Array(rows.clone());
    let cutoff = rows[11]["time"].clone();
    let mut calls = Vec::new();
    let result = run(
        &candle_rows,
        params("TEST", "H4", Some(&cutoff), "legacy"),
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            calls.push((rows.len(), cutoff, provisional));
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("legacy 성공");
    assert_eq!(
        calls,
        vec![(12, Some(BarTime::Intraday(BASE + 13 * 14_400)), false)]
    );
    assert!(result.get("segmentCount").is_none());
}

#[test]
fn missing_bars_split_and_merge_in_order() {
    let rows = stock_gap(intraday(14_400, 12, Some(0)), 6, 2);
    let candle_rows = Value::Array(rows.clone());
    let cutoff = rows[11]["time"].clone();
    let mut calls = Vec::new();
    let result = run(
        &candle_rows,
        chart_pattern_engine::JsonParams {
            symbol: "TEST",
            timeframe: "H4",
            confirmed_through: Some(&cutoff),
            provisional: true,
            levels: None,
            profile: "balanced",
        },
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            calls.push((rows.len(), cutoff, provisional));
            let timeline: Vec<Value> = rows
                .iter()
                .map(|row| {
                    json!({
                        "barTime": row.time.to_value(),
                        "segmentRows": rows.len(),
                        "provisional": provisional,
                    })
                })
                .collect();
            let _ = (symbol, timeframe, config, rule);
            Ok(json!({"timeline": timeline, "events": []}))
        },
    )
    .expect("H4 결측 성공");
    assert_eq!(
        calls,
        vec![
            (6, Some(BarTime::Intraday(BASE + 5 * 14_400)), false),
            (
                6,
                Some(BarTime::Intraday(
                    BASE + 6 * 14_400 + 2 * 14_400 + 5 * 14_400
                )),
                true
            )
        ]
    );
    assert_eq!(result["segmentCount"], json!(2));
    assert_eq!(
        result["dataWarnings"],
        json!([{
            "code": "missing-h4-bars",
            "previous": BASE + 5 * 14_400,
            "next": BASE + 6 * 14_400 + 2 * 14_400,
            "missingBars": 2,
        }])
    );
    let timeline = result["timeline"].as_array().unwrap();
    assert_eq!(timeline.len(), 12);
    assert_eq!(timeline[5]["segmentRows"], json!(6));
    assert_eq!(timeline[6]["segmentRows"], json!(6));
    assert_eq!(timeline[6]["provisional"], json!(true));
    assert_eq!(result["confirmedThrough"], json!(rows[11]["time"]));
    let keys: Vec<_> = result.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        vec![
            "timeline",
            "events",
            "confirmedThrough",
            "segmentCount",
            "dataWarnings"
        ]
    );
}

#[test]
fn raw_confirmed_through_notation_is_preserved() {
    let rows = intraday(14_400, 6, Some(0));
    let candle_rows = Value::Array(rows.clone());
    let stamp = rows[5]["time"].as_i64().unwrap();
    let float_cutoff = json!(stamp as f64);
    let result = run(
        &candle_rows,
        params("TEST", "H4", Some(&float_cutoff), "balanced"),
        "flag",
        empty_compute,
    )
    .expect("분봉 실수 cutoff");
    let text = dumps(&result, Layout::Body).unwrap();
    assert!(
        text.contains(&format!("\"confirmedThrough\": {stamp}.0")),
        "{text}"
    );

    let integer_cutoff = json!(stamp);
    let result = run(
        &candle_rows,
        params("TEST", "H4", Some(&integer_cutoff), "balanced"),
        "flag",
        empty_compute,
    )
    .expect("분봉 정수 cutoff");
    let text = dumps(&result, Layout::Body).unwrap();
    assert!(
        text.ends_with(&format!("\"confirmedThrough\": {stamp}}}")),
        "{text}"
    );

    let result = run(
        &candle_rows,
        params("TEST", "H4", None, "balanced"),
        "flag",
        empty_compute,
    )
    .expect("cutoff 없음");
    assert_eq!(result["confirmedThrough"], Value::Null);
}

#[test]
fn candle_number_spelling_reaches_compute_unchanged() {
    let rows = vec![
        json!({"time": "2026-01-01", "open": 100.0, "high": 101, "low": 99, "close": 100,
               "volume": 100}),
        json!({"time": "2026-01-02", "open": 100, "high": 101, "low": 99, "close": 100.0,
               "volume": 100}),
    ];
    let candle_rows = Value::Array(rows);
    let cutoff = json!("2026-01-02");
    let mut spellings = Vec::new();
    run(
        &candle_rows,
        params("TEST", "D", Some(&cutoff), "balanced"),
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            spellings.push((
                rows[0].open.as_str().to_string(),
                rows[1].close.as_str().to_string(),
            ));
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("숫자 표기");
    assert_eq!(spellings, vec![("100.0".to_string(), "100.0".to_string())]);
}

#[test]
fn error_precedence_matches_the_shared_preamble() {
    let bad = Value::Array(vec![json!(1)]);
    assert_eq!(
        run(
            &bad,
            params("TEST", "W", None, "unknown"),
            "flag",
            empty_compute
        ),
        Err(UNSUPPORTED_TIMEFRAME.into())
    );
    assert_eq!(
        run(
            &bad,
            params("TEST", "D", None, "unknown"),
            "flag",
            empty_compute
        ),
        Err(UNKNOWN_PROFILE.into())
    );
    // 계열 검사는 프로필 검사보다 앞선다(원본 가족 함수에는 없는 동적 입력 확장).
    assert_eq!(
        run(
            &bad,
            params("TEST", "D", None, "unknown"),
            "horizontal",
            empty_compute
        ),
        Err(UNSUPPORTED_TIMEFRAME.into())
    );
    assert_eq!(
        run(
            &bad,
            params("TEST", "D", None, "balanced"),
            "flag",
            empty_compute
        ),
        Err("'int' object is not subscriptable".into())
    );

    let rows = daily(3);
    let mut missing = Value::Array(rows.clone());
    missing[0].as_object_mut().unwrap().remove("open");
    assert_eq!(
        run(
            &missing,
            params("TEST", "D", None, "balanced"),
            "flag",
            empty_compute
        ),
        Err("'open'".into())
    );

    let mut dates = Value::Array(rows.clone());
    dates[0]["time"] = json!("2026-1-1");
    assert_eq!(
        run(
            &dates,
            params("TEST", "D", None, "balanced"),
            "flag",
            empty_compute
        ),
        Err("Invalid isoformat string: '2026-1-1'".into())
    );

    let mut numbers = Value::Array(rows.clone());
    numbers[2]["close"] = json!(true);
    assert_eq!(
        run(
            &numbers,
            params("TEST", "D", None, "balanced"),
            "flag",
            empty_compute
        ),
        Err("invalid-ohlcv".into())
    );

    let mut order = Value::Array(rows.clone());
    order[2]["time"] = json!("2025-12-31");
    assert_eq!(
        run(
            &order,
            params("TEST", "D", None, "balanced"),
            "flag",
            empty_compute
        ),
        Err("invalid-bar-order".into())
    );

    let cutoff = json!("2026-01-09");
    assert_eq!(
        run(
            &Value::Array(rows),
            params("TEST", "D", Some(&cutoff), "balanced"),
            "flag",
            empty_compute
        ),
        Err("invalid-confirmed-cutoff".into())
    );
}

#[test]
fn levels_are_ignored_by_the_three_families() {
    let rows = Value::Array(daily(3));
    for levels in [json!({"support": 0}), json!([90]), json!({"other": 1})] {
        let result = run(
            &rows,
            chart_pattern_engine::JsonParams {
                symbol: "TEST",
                timeframe: "D",
                confirmed_through: None,
                provisional: false,
                levels: Some(&levels),
                profile: "balanced",
            },
            "flag",
            empty_compute,
        );
        assert!(result.is_ok(), "levels {levels}는 무시되어야 한다");
    }
}

#[test]
fn compute_errors_pass_through_unchanged() {
    let rows = Value::Array(daily(3));
    assert_eq!(
        run(
            &rows,
            params("TEST", "D", None, "balanced"),
            "flag",
            |_, _, _, _, _, _, _| { Err("probe-failure".into()) }
        ),
        Err("probe-failure".to_string())
    );

    let gapped = Value::Array(stock_gap(intraday(14_400, 6, Some(0)), 3, 1));
    let mut calls = 0;
    let result = run(
        &gapped,
        params("TEST", "H4", None, "balanced"),
        "flag",
        |_, _, _, _, _, _, _| {
            calls += 1;
            Err("segment-failure".into())
        },
    );
    assert_eq!(result, Err("segment-failure".to_string()));
    assert_eq!(calls, 1, "첫 구간 오류에서 멈춘다");
}

#[test]
fn segmented_result_contract_is_checked() {
    let gapped = Value::Array(stock_gap(intraday(14_400, 6, Some(0)), 3, 1));
    assert_eq!(
        run(
            &gapped,
            params("TEST", "H4", None, "balanced"),
            "flag",
            |_, _, _, _, _, _, _| { Ok(json!([1, 2])) }
        ),
        Err(INVALID_RESULT.into())
    );
    assert_eq!(
        run(
            &gapped,
            params("TEST", "H4", None, "balanced"),
            "flag",
            |_, _, _, _, _, _, _| { Ok(json!({})) }
        ),
        Err("missing-field:timeline".into())
    );
    assert_eq!(
        run(
            &gapped,
            params("TEST", "H4", None, "balanced"),
            "flag",
            |_, _, _, _, _, _, _| { Ok(json!({"timeline": 1, "events": []})) }
        ),
        Err(INVALID_RESULT.into())
    );
    assert_eq!(
        run(
            &gapped,
            params("TEST", "H4", None, "balanced"),
            "flag",
            |_, _, _, _, _, _, _| { Ok(json!({"timeline": [], "events": {}})) }
        ),
        Err(INVALID_RESULT.into())
    );
    assert_eq!(
        run(
            &gapped,
            params("TEST", "H4", None, "balanced"),
            "flag",
            |_, _, _, _, _, _, _| { Ok(json!({"timeline": []})) }
        ),
        Err("missing-field:events".into())
    );
}

#[test]
fn empty_input_is_valid_and_calls_compute_once() {
    let empty = Value::Array(Vec::new());
    let mut seen = None;
    let result = run(
        &empty,
        params("TEST", "D", None, "balanced"),
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            seen = Some((rows.len(), cutoff));
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("빈 목록");
    assert_eq!(seen, Some((0, None)));
    assert_eq!(result["timeline"], json!([]));
    assert_eq!(result["confirmedThrough"], Value::Null);
}

#[test]
fn stock_and_coin_use_different_gap_rules() {
    // 주식은 `missingBarsBefore > 0`, 코인은 시각 간격으로 나눈다.
    let stock = Value::Array(stock_gap(intraday(300, 6, Some(0)), 3, 1));
    let mut stock_calls = Vec::new();
    run(
        &stock,
        chart_pattern_engine::JsonParams {
            symbol: "005930.KS",
            timeframe: "M5",
            confirmed_through: None,
            provisional: false,
            levels: None,
            profile: "balanced",
        },
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            stock_calls.push(rows.len());
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("주식 분봉");
    assert_eq!(stock_calls, vec![3, 3]);

    let coin = Value::Array(coin_gap(intraday(300, 6, Some(0)), 3, 1));
    let mut coin_calls = Vec::new();
    run(
        &coin,
        chart_pattern_engine::JsonParams {
            symbol: "BTC-USD",
            timeframe: "M5",
            confirmed_through: None,
            provisional: false,
            levels: None,
            profile: "balanced",
        },
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            coin_calls.push(rows.len());
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("코인 분봉");
    assert_eq!(coin_calls, vec![3, 3]);

    // 코인의 결측 표식만으로는 나누지 않는다.
    let mut coin_marked = intraday(300, 6, Some(0));
    coin_marked[3]["missingBarsBefore"] = json!(1);
    let mut marked_calls = Vec::new();
    run(
        &Value::Array(coin_marked),
        chart_pattern_engine::JsonParams {
            symbol: "BTC-USD",
            timeframe: "M5",
            confirmed_through: None,
            provisional: false,
            levels: None,
            profile: "balanced",
        },
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            marked_calls.push(rows.len());
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("코인 표식 무시");
    assert_eq!(marked_calls, vec![6]);
}

#[test]
fn minor_unit_equivalents_are_accepted_like_the_original() {
    let rows = intraday(300, 4, Some(0));
    let candle_rows = Value::Array(rows.clone());
    let cutoff = json!(rows[3]["time"].as_i64().unwrap() as f64);
    let mut seen = None;
    run(
        &candle_rows,
        params("TEST", "M5", Some(&cutoff), "balanced"),
        "flag",
        |rows, symbol, timeframe, cutoff, provisional, config, rule| {
            seen = Some(cutoff);
            empty_compute(rows, symbol, timeframe, cutoff, provisional, config, rule)
        },
    )
    .expect("정수값 실수 cutoff");
    assert_eq!(seen, Some(Some(BarTime::Intraday(BASE + 3 * 300))));

    let half = json!(rows[3]["time"].as_i64().unwrap() as f64 + 0.5);
    assert_eq!(
        run(
            &candle_rows,
            params("TEST", "M5", Some(&half), "balanced"),
            "flag",
            empty_compute
        ),
        Err("invalid-confirmed-cutoff".into())
    );
}

#[test]
fn result_is_an_object_and_carries_the_last_segment_base() {
    let rows = Value::Array(daily(3));
    let result = run(
        &rows,
        params("TEST", "D", None, "balanced"),
        "structure",
        |_, _, _, _, _, _, rule| {
            let mut object = Map::new();
            object.insert("symbol".into(), json!("TEST"));
            object.insert("ruleVersion".into(), json!(rule));
            object.insert("timeline".into(), json!([]));
            object.insert("events".into(), json!([]));
            Ok(Value::Object(object))
        },
    )
    .expect("구조 계열");
    assert_eq!(result["ruleVersion"], json!("structure-d-v2"));
}

/// 일봉 한 봉짜리 목록. 시각 표기 하나만 바꿔 가며 문구를 본다.
fn single_daily(time: Value) -> Value {
    Value::Array(vec![json!({
        "time": time,
        "open": 100,
        "high": 101,
        "low": 99,
        "close": 100,
        "volume": 100,
    })])
}

/// 공통 관문이 내는 원본 CPython 예외 문구. 값을 고치지 않고 글자 그대로 비교한다.
#[test]
fn shared_gate_emits_original_cpython_messages() {
    // `KeyError`는 `repr(키)`다. `str(KeyError('close'))`가 `"'close'"`다.
    for field in ["time", "open", "high", "low", "close", "volume"] {
        let mut rows = Value::Array(daily(2));
        rows[1].as_object_mut().unwrap().remove(field);
        assert_eq!(
            run(
                &rows,
                params("TEST", "D", None, "balanced"),
                "flag",
                empty_compute
            ),
            Err(format!("'{field}'")),
            "{field} 누락"
        );
    }

    // 비객체 봉은 `row['time']`의 `TypeError`다. JSON 타입마다 문구가 다르다.
    for (row, expected) in [
        (
            json!(["hi"]),
            "list indices must be integers or slices, not str",
        ),
        (json!("hi"), "string indices must be integers, not 'str'"),
        (json!(null), "'NoneType' object is not subscriptable"),
        (json!(1), "'int' object is not subscriptable"),
        (json!(1.0), "'float' object is not subscriptable"),
        (json!(true), "'bool' object is not subscriptable"),
    ] {
        let rows = Value::Array(vec![row.clone()]);
        assert_eq!(
            run(
                &rows,
                params("TEST", "D", None, "balanced"),
                "flag",
                empty_compute
            ),
            Err(expected.to_string()),
            "일봉 {row}"
        );
        assert_eq!(
            run(
                &rows,
                params("TEST", "H4", None, "balanced"),
                "flag",
                empty_compute
            ),
            Err(expected.to_string()),
            "분봉 {row}"
        );
    }

    // CPython `date.fromisoformat` 문구. 범위 검사 순서는 연 → 월 → 일이다.
    for (stamp, expected) in [
        ("2026-1-1", "Invalid isoformat string: '2026-1-1'"),
        ("bad", "Invalid isoformat string: 'bad'"),
        ("'bad'", "Invalid isoformat string: \"'bad'\""),
        ("a\n\t'", "Invalid isoformat string: \"a\\n\\t'\""),
        ("한😀", "Invalid isoformat string: '한😀'"),
        ("\0", "Invalid isoformat string: '\\x00'"),
        ("0000-01-01", "year must be in 1..9999, not 0"),
        ("00000101", "year must be in 1..9999, not 0"),
        ("2026-13-01", "month must be in 1..12, not 13"),
        ("2026-00-01", "month must be in 1..12, not 0"),
        (
            "2026-01-00",
            "day 0 must be in range 1..31 for month 1 in year 2026",
        ),
        (
            "2026-02-30",
            "day 30 must be in range 1..28 for month 2 in year 2026",
        ),
        (
            "20260230",
            "day 30 must be in range 1..28 for month 2 in year 2026",
        ),
        (
            "2024-02-30",
            "day 30 must be in range 1..29 for month 2 in year 2024",
        ),
        (
            "2026-01-32",
            "day 32 must be in range 1..31 for month 1 in year 2026",
        ),
        // 엔진은 이 표기를 정상 파싱 뒤 비정규로 보고 `invalid-bar-order`를 내지만,
        // CPython은 그레고리력 연도가 10000이 되어 연도 문구를 낸다.
        ("9999-W52-7", "year must be in 1..9999, not 10000"),
        ("9999W526", "year must be in 1..9999, not 10000"),
        ("2026-W00-1", "Invalid isoformat string: '2026-W00-1'"),
        ("0000-W01-1", "Invalid isoformat string: '0000-W01-1'"),
        ("2021W537", "Invalid isoformat string: '2021W537'"),
    ] {
        assert_eq!(
            run(
                &single_daily(json!(stamp)),
                params("TEST", "D", None, "balanced"),
                "flag",
                empty_compute
            ),
            Err(expected.to_string()),
            "{stamp:?}"
        );
    }

    // 정상 파싱이지만 비정규 표기는 원본도 `invalid-bar-order`다.
    for stamp in ["2022-W10", "2022W10", "2026-W01-1", "20260101", "2026W017"] {
        assert_eq!(
            run(
                &single_daily(json!(stamp)),
                params("TEST", "D", None, "balanced"),
                "flag",
                empty_compute
            ),
            Err("invalid-bar-order".to_string()),
            "{stamp:?}"
        );
    }

    // 최상위 값이 배열이 아닐 때. 원본은 `deepcopy` 뒤 `for row in rows`를 돈다.
    for (candles, expected) in [
        (json!(null), "'NoneType' object is not iterable"),
        (json!(1), "'int' object is not iterable"),
        (json!(1.0), "'float' object is not iterable"),
        (json!(true), "'bool' object is not iterable"),
        (json!("ab"), "string indices must be integers, not 'str'"),
        (
            json!({"one": "two"}),
            "string indices must be integers, not 'str'",
        ),
    ] {
        assert_eq!(
            run(
                &candles,
                params("TEST", "D", None, "balanced"),
                "flag",
                empty_compute
            ),
            Err(expected.to_string()),
            "{candles}"
        );
    }

    // 남은 차이: 원본은 빈 문자열·빈 사전을 빈 봉 목록으로 보고 **정상 결과**를
    // 낸다. 이 관문은 배열만 받으므로 계약 오류를 낸다(문서 7절 참조).
    for candles in [json!(""), json!({})] {
        assert_eq!(
            run(
                &candles,
                params("TEST", "D", None, "balanced"),
                "flag",
                empty_compute
            ),
            Err("invalid-row".to_string()),
            "{candles}"
        );
    }
}

/// `verification/date_messages.py`가 CPython 3.14.4로 기록한
/// `date.fromisoformat` 결과와 공통 관문을 글자 단위로 대조한다.
#[test]
fn date_messages_match_the_cpython_baseline() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("verification/date-messages.jsonl");
    let text = std::fs::read_to_string(&path).expect("날짜 기준선을 읽는다");
    let mut records = 0usize;
    let mut failures = Vec::new();
    let mut meta = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let record: Value = serde_json::from_str(line).expect("날짜 기준선 JSON");
        if record["kind"] == "meta" {
            assert_eq!(record["implementation"], json!("cpython"));
            meta = true;
            continue;
        }
        records += 1;
        let stamp = record["input"].as_str().expect("input");
        let result = run(
            &single_daily(json!(stamp)),
            params("TEST", "D", None, "balanced"),
            "flag",
            empty_compute,
        );
        let expected = if record["outcome"] == "error" {
            Err(record["message"].as_str().expect("message").to_string())
        } else if record["canonical"].as_bool().expect("canonical") {
            // 원본이 정상 통과하는 표기. `empty_compute`가 빈 결과를 돌려준다.
            Ok(())
        } else {
            Err("invalid-bar-order".to_string())
        };
        let actual = result.map(|_| ());
        if actual != expected {
            failures.push(format!("{stamp:?}: 실제 {actual:?}, 원본 {expected:?}"));
        }
    }
    assert!(meta, "기준선에 meta 줄이 없다");
    assert!(records > 1000, "날짜 기준선이 너무 짧다: {records}");
    assert!(
        failures.is_empty(),
        "{records}건 중 {}건 불일치:\n{}",
        failures.len(),
        failures
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    eprintln!("날짜 문구 {records}건 원문 일치");
}
