//! 합성 봉으로 검증하는 네이티브 단위 시험. Python·네트워크·DB를 쓰지 않는다.
use chart_pattern_engine::{
    analyze, analyze_json, analyze_values, atr14, channel_coverage, decode_candles, fit, line,
    pivots, retest_event, volume_evidence, BarTime, Candle, Direction, Displayed, Error,
    JsonParams, Levels, Params, PivotPrefix, Profile, Retest, RetestPattern, Timeframe,
};
use chrono::{Days, NaiveDate};
use serde_json::{json, Value};

fn day(index: usize) -> BarTime {
    BarTime::Daily(NaiveDate::from_ymd_opt(2026, 1, 1).expect("날짜") + Days::new(index as u64))
}

fn bar(index: usize, open: f64, high: f64, low: f64, close: f64, volume: f64) -> Candle {
    Candle::new(day(index), open, high, low, close, volume).expect("합성 봉")
}

fn flat(count: usize) -> Vec<Candle> {
    (0..count)
        .map(|index| bar(index, 100.0, 101.0, 99.0, 100.0, 100.0))
        .collect()
}

fn crossing(count: usize) -> Vec<Candle> {
    let mut rows = flat(count);
    let last = rows.len() - 1;
    rows[last] = bar(last, 100.0, 141.0, 99.0, 140.0, 240.0);
    rows
}

fn json_rows(rows: &[Candle]) -> Vec<Value> {
    rows.iter()
        .map(|row| {
            json!({
                "time": row.time.to_value(),
                "open": row.open.clone(),
                "high": row.high.clone(),
                "low": row.low.clone(),
                "close": row.close.clone(),
                "volume": row.volume.clone(),
            })
        })
        .collect()
}

fn same_json(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((ka, va), (kb, vb))| ka == kb && same_json(va, vb))
        }
        _ => left == right,
    }
}

#[test]
fn typed_and_json_entry_points_agree() {
    let rows = crossing(24);
    let cutoff = rows.last().expect("봉").time;
    let typed = analyze(
        &rows,
        &Params::new(
            "TEST",
            Timeframe::D,
            Some(cutoff),
            false,
            Levels::default(),
            Profile::Balanced,
        ),
    )
    .expect("타입 입구");
    let decoded = analyze_json(
        &json_rows(&rows),
        JsonParams {
            symbol: "TEST",
            timeframe: "D",
            confirmed_through: Some(&cutoff.to_value()),
            provisional: false,
            levels: None,
            profile: "balanced",
        },
    )
    .expect("JSON 입구");
    assert!(same_json(&typed.to_json(), &decoded));
    let positional = analyze_values(
        &json_rows(&rows),
        "TEST",
        Some(&cutoff.to_value()),
        false,
        None,
        "D",
        "balanced",
    )
    .expect("위치 인자 입구");
    assert_eq!(positional, decoded);
    assert_eq!(typed.events.len(), 1);
    assert_eq!(typed.events[0].pattern_id.len(), 64);
    assert_eq!(typed.config_id.len(), 16);
}

#[test]
fn settings_edges_and_nonfinite() {
    assert_eq!(Levels::from_json(None), Ok(Levels::default()));
    assert_eq!(Levels::from_json(Some(&Value::Null)), Ok(Levels::default()));
    assert_eq!(Levels::new(Some(f64::NAN), None), Err(Error::InvalidLevels));
    assert_eq!(
        Levels::new(Some(f64::INFINITY), None),
        Err(Error::InvalidLevels)
    );
    assert_eq!(Levels::new(Some(0.0), None), Err(Error::InvalidLevels));
    assert_eq!(Levels::new(Some(-1.0), None), Err(Error::InvalidLevels));
    assert_eq!(
        Levels::new(Some(100.0), Some(100.0)),
        Err(Error::SupportMustBeBelowResistance)
    );
    assert_eq!(
        Levels::from_json(Some(&json!({"support": true}))),
        Err(Error::InvalidLevels)
    );
    assert_eq!(
        Levels::from_json(Some(&json!({"support": "100"}))),
        Err(Error::InvalidLevels)
    );
    assert_eq!(
        Levels::from_json(Some(&json!({"support": 90, "x": 1}))),
        Err(Error::InvalidLevels)
    );
    let huge: Value = serde_json::from_str(r#"{"support": 1e400}"#).expect("큰 수");
    assert_eq!(Levels::from_json(Some(&huge)), Err(Error::InvalidLevels));
}

#[test]
fn decode_errors_keep_original_codes() {
    let rows = vec![json!(1)];
    assert_eq!(
        decode_candles(&rows, Timeframe::D, "TEST").expect_err("비객체 봉"),
        Error::InvalidRow
    );

    let mut rows = json_rows(&flat(12));
    rows[3].as_object_mut().expect("행").remove("open");
    let error = decode_candles(&rows, Timeframe::D, "TEST").expect_err("누락");
    assert_eq!(error.code(), "missing-field");
    assert_eq!(error.missing_field(), Some("open"));

    let mut rows = json_rows(&flat(12));
    rows[3]["close"] = Value::Bool(true);
    assert_eq!(
        decode_candles(&rows, Timeframe::D, "TEST").expect_err("불리언"),
        Error::InvalidOhlcv
    );

    let mut rows = json_rows(&flat(12));
    rows[3]["time"] = rows[2]["time"].clone();
    assert_eq!(
        decode_candles(&rows, Timeframe::D, "TEST").expect_err("중복"),
        Error::InvalidBarOrder
    );

    let mut rows = json_rows(&flat(12));
    rows[3]["time"] = json!("2026-1-1");
    assert_eq!(
        decode_candles(&rows, Timeframe::D, "TEST").expect_err("느슨한 날짜"),
        Error::InvalidDate("Invalid isoformat string: '2026-1-1'".into())
    );

    let mut rows = json_rows(&flat(12));
    rows[3]["time"] = json!("20260101");
    assert_eq!(
        decode_candles(&rows, Timeframe::D, "TEST").expect_err("압축 날짜"),
        Error::InvalidBarOrder
    );

    let stamp = 1_788_220_800_i64;
    let rows = vec![
        json!({"time": stamp, "open": 1.0, "high": 2.0, "low": 0.5, "close": 1.0, "volume": 1.0}),
    ];
    assert_eq!(
        decode_candles(&rows, Timeframe::M5, "005930.KS").expect_err("결측 표식 누락"),
        Error::InvalidBarOrder
    );
    let rows = vec![
        json!({"time": stamp, "open": 1.0, "high": 2.0, "low": 0.5, "close": 1.0, "volume": 1.0,
        "missingBarsBefore": "x"}),
    ];
    assert_eq!(
        decode_candles(&rows, Timeframe::M5, "BTC-USD").expect("코인은 무시"),
        vec![Candle::new(BarTime::Intraday(stamp), 1.0, 2.0, 0.5, 1.0, 1.0).expect("봉")]
    );
}

#[test]
fn atr_first_mean_and_wilder() {
    let rows = flat(14);
    let values = atr14(&rows);
    assert!(values[..13].iter().all(Option::is_none));
    assert_eq!(values[13], Some(2.0));

    let mut rows = flat(15);
    rows[14] = bar(14, 100.0, 110.0, 90.0, 100.0, 100.0);
    let values = atr14(&rows);
    assert_eq!(values[13], Some(2.0));
    assert_eq!(values[14], Some((2.0 * 13.0 + 20.0) / 14.0));
}

#[test]
fn fit_line_and_channel_coverage() {
    let model = fit(&[(0.0, 1.0), (1.0, 3.0), (2.0, 5.0), (3.0, 7.0)]).expect("직선");
    assert_eq!(model.slope, 2.0);
    assert_eq!(model.intercept, 1.0);
    assert_eq!(line(&model, 10.0), 21.0);
    assert_eq!(fit(&[]), Err(Error::ZeroDivision));
    assert_eq!(fit(&[(0.0, 1.0)]), Err(Error::ZeroDivision));

    let rows = flat(22);
    let upper = chart_pattern_engine::Line {
        slope: 0.0,
        intercept: 101.2,
    };
    let lower = chart_pattern_engine::Line {
        slope: 0.0,
        intercept: 98.8,
    };
    assert_eq!(
        channel_coverage(&rows, 0, 21, &upper, &lower, 0.0).expect("채널"),
        (1.0, 0)
    );
    assert_eq!(
        channel_coverage(&rows, 5, 4, &upper, &lower, 0.0).expect("빈 구간"),
        (0.0, 0)
    );
    let mut outside = rows;
    outside[10] = bar(10, 100.0, 110.0, 99.0, 100.0, 100.0);
    let (coverage, longest) = channel_coverage(&outside, 0, 21, &upper, &lower, 0.0).expect("이탈");
    assert!(coverage < 1.0);
    assert_eq!(longest, 1);
}

#[test]
fn pivots_and_prefix_agree() {
    let highs = [10.0, 20.0, 30.0, 20.0, 10.0, 20.0, 40.0, 20.0, 10.0];
    let rows: Vec<Candle> = highs
        .iter()
        .enumerate()
        .map(|(index, high)| bar(index, high - 1.0, *high, high - 2.0, *high - 1.0, 1.0))
        .collect();
    let (high, _) = pivots(&rows, 8).expect("피벗");
    assert_eq!(
        high.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
        vec![2, 6]
    );

    let prefix = PivotPrefix::new(&rows);
    for through in 0..=8 {
        let expected = pivots(&rows[..=through], through).expect("부분 피벗");
        assert_eq!(prefix.through(through), expected, "through={through}");
    }
}

#[test]
fn volume_and_retest_helpers() {
    let rows = flat(24);
    assert_eq!(
        volume_evidence(&rows, 5).expect("거래량"),
        (None, "volume-insufficient")
    );
    let mut rows = flat(24);
    rows[23] = bar(23, 100.0, 101.0, 99.0, 100.0, 240.0);
    let (ratio, label) = volume_evidence(&rows, 23).expect("거래량");
    assert_eq!(ratio, Some(2.4));
    assert_eq!(label, "volume-confirmed");
    let zero = (0..24)
        .map(|index| bar(index, 100.0, 101.0, 99.0, 100.0, 0.0))
        .collect::<Vec<_>>();
    assert_eq!(volume_evidence(&zero, 23).expect("0거래량").0, None);

    let row = bar(0, 90.0, 102.0, 89.0, 90.0, 1.0);
    let displayed = Displayed {
        boundary: 101.0,
        trigger_price: 101.2,
        invalidation_price: 100.8,
    };
    assert_eq!(
        retest_event(
            RetestPattern {
                direction: Direction::Up,
                atr14_previous: 2.0,
                retested: false,
            },
            &row,
            displayed
        ),
        Some(Retest::Failed)
    );
    let row = bar(0, 101.0, 102.0, 101.0, 102.0, 1.0);
    assert_eq!(
        retest_event(
            RetestPattern {
                direction: Direction::Up,
                atr14_previous: 2.0,
                retested: false,
            },
            &row,
            displayed
        ),
        Some(Retest::Retested)
    );
    let row = bar(0, 102.0, 103.0, 102.0, 102.0, 1.0);
    assert_eq!(
        retest_event(
            RetestPattern {
                direction: Direction::Up,
                atr14_previous: 2.0,
                retested: false,
            },
            &row,
            displayed
        ),
        None
    );
}

#[test]
fn prefix_replay_is_causal_and_deterministic() {
    let mut rows = flat(30);
    rows[21] = bar(21, 100.0, 141.0, 99.0, 140.0, 240.0);
    for row in rows.iter_mut().skip(22) {
        *row = bar(
            row.time
                .as_daily()
                .expect("일봉")
                .signed_duration_since(NaiveDate::from_ymd_opt(2026, 1, 1).expect("기준"))
                .num_days() as usize,
            100.0,
            101.0,
            99.0,
            100.0,
            100.0,
        );
    }
    let prefix_rows = &rows[..24];
    let cutoff = prefix_rows.last().expect("봉").time;
    let params = Params::new(
        "TEST",
        Timeframe::D,
        Some(cutoff),
        false,
        Levels::default(),
        Profile::Balanced,
    );
    let prefix = analyze(prefix_rows, &params).expect("앞부분");
    let full = analyze(
        &rows,
        &Params::new(
            "TEST",
            Timeframe::D,
            Some(rows.last().expect("봉").time),
            false,
            Levels::default(),
            Profile::Balanced,
        ),
    )
    .expect("전체");
    assert_eq!(full.timeline[..prefix.timeline.len()], prefix.timeline);
    let prefix_events: Vec<_> = full
        .events
        .iter()
        .filter(|event| event.confirmed_bar_time <= cutoff)
        .cloned()
        .collect();
    assert_eq!(prefix_events, prefix.events);
    assert_eq!(
        prefix.events,
        analyze(prefix_rows, &params).expect("두 번째").events
    );
    assert!(prefix.events.iter().all(|event| event.event_id.len() == 64));
}

#[test]
fn nonfinite_result_fails_instead_of_emitting_null() {
    let rows: Vec<Candle> = (0..21)
        .map(|index| {
            Candle::new(day(index), 1.0, 1.7e308, 5e-324, 1.0, 1.0)
                .expect("검증을 통과하는 극단 봉")
        })
        .collect();
    let error = analyze(
        &rows,
        &Params::new(
            "TEST",
            Timeframe::D,
            None,
            false,
            Levels::default(),
            Profile::Balanced,
        ),
    )
    .expect_err("ATR 합계가 무한대");
    assert_eq!(error, Error::NonFiniteResult);
}

#[test]
fn float_cutoff_keeps_original_json_representation() {
    let base = 1_788_220_800_i64;
    let rows: Vec<Candle> = (0..24)
        .map(|index| {
            let last = index == 23;
            Candle::new(
                BarTime::Intraday(base + index as i64 * 300),
                100.0,
                if last { 141.0 } else { 101.0 },
                99.0,
                if last { 140.0 } else { 100.0 },
                if last { 240.0 } else { 100.0 },
            )
            .expect("코인 분봉")
        })
        .collect();
    let cutoff = json!(rows.last().expect("봉").time.as_intraday().expect("초") as f64);
    let out = analyze_json(
        &json_rows(&rows),
        JsonParams {
            symbol: "BTC-USD",
            timeframe: "M5",
            confirmed_through: Some(&cutoff),
            provisional: false,
            levels: None,
            profile: "balanced",
        },
    )
    .expect("실수 확정 시각");
    assert_eq!(out["confirmedThrough"], cutoff);
    assert!(out["confirmedThrough"].is_f64());
    assert_eq!(out["events"].as_array().expect("사건").len(), 1);
}
