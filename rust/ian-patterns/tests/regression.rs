use chart_ian_patterns::{
    analyze, analyze_json, Analysis, BarTime, Candle, Config, Params, Timeframe,
};

fn candle(i: usize, open: f64, high: f64, low: f64, close: f64, volume: f64) -> Candle {
    Candle::new(
        BarTime::Intraday(1_699_999_200 + i as i64 * 3600),
        open,
        high,
        low,
        close,
        volume,
    )
    .unwrap()
}

fn flat(n: usize, price: f64) -> Vec<Candle> {
    (0..n)
        .map(|i| candle(i, price, price + 1.0, price - 1.0, price, 100.0))
        .collect()
}

fn push(rows: &mut Vec<Candle>, open: f64, high: f64, low: f64, close: f64, volume: f64) {
    rows.push(candle(rows.len(), open, high, low, close, volume));
}

fn params<'a>(rows: &[Candle], levels: &'a [f64]) -> Params<'a> {
    Params {
        symbol: "BTC-USD",
        timeframe: Timeframe::H1,
        confirmed_through: rows.last().map(|r| r.time),
        provisional: false,
        levels,
    }
}

fn run(rows: &[Candle], levels: &[f64]) -> Analysis {
    analyze(rows, params(rows, levels), &Config::default()).unwrap()
}

#[test]
fn overheat_reaches_seven_then_cools() {
    let mut rows = flat(60, 100.0);
    for j in 1..=25 {
        let p = 100.0 + j as f64 * 1.2;
        push(&mut rows, p - 0.4, p + 0.5, p - 0.5, p, 100.0);
    }
    for _ in 0..25 {
        push(&mut rows, 119.0, 120.0, 118.0, 119.0, 100.0);
    }
    let out = run(&rows, &[]);
    assert!(out.overheat.points.iter().any(|p| p.mult >= 7.0));
    assert_eq!(
        out.overheat
            .events
            .iter()
            .filter(|e| e.kind == "overheat")
            .count(),
        1
    );
    assert_eq!(
        out.overheat
            .events
            .iter()
            .filter(|e| e.kind == "overheat_cooled")
            .count(),
        1
    );
    let mut cfg = Config {
        index: true,
        ..Config::default()
    };
    assert_eq!(cfg.overheat_threshold(), 6.0);
    cfg.overheat_threshold = Some(8.0);
    assert_eq!(cfg.overheat_threshold(), 8.0);
}

fn oops_rows() -> Vec<Candle> {
    let mut rows = flat(30, 102.0);
    push(&mut rows, 102.0, 102.2, 99.8, 100.0, 100.0);
    rows
}

#[test]
fn oops_reclaims_above_previous_down_high_and_keeps_lod() {
    let mut rows = oops_rows();
    push(&mut rows, 100.0, 104.0, 100.0, 103.0, 170.0);
    let out = run(&rows, &[100.0]);
    assert_eq!(out.oops.events.len(), 1);
    let event = &out.oops.events[0];
    assert_eq!(event.kind, "oops_reversal");
    assert_eq!(event.evidence["lodStop"], 99.8);
    assert_eq!(event.snapshot.close.as_f64(), Some(103.0));
    assert_eq!(event.evidence["undercut"]["low"], 99.8);
}

#[test]
fn oops_failure_and_boundary_only_close_do_not_emit() {
    let mut rows = oops_rows();
    for _ in 0..6 {
        push(&mut rows, 100.0, 101.0, 99.8, 100.5, 100.0);
    }
    let out = run(&rows, &[100.0]);
    assert!(out.oops.events.is_empty());
    assert!(out.oops.points.iter().any(|p| p.status == "failed"));
}

fn vcp_rows() -> Vec<Candle> {
    let mut rows = flat(30, 95.0);
    // 상승 시작 뒤 고점/저점 간격을 순차 축소한다.
    let swings = [
        (110.0, 112.0, 109.0, 111.0, 200.0),
        (115.0, 116.0, 114.0, 115.0, 200.0),
        (118.0, 120.0, 117.0, 119.0, 200.0),
        (114.0, 116.0, 112.0, 114.0, 20.0),
        (106.0, 108.0, 104.0, 106.0, 20.0),
        (102.0, 103.0, 100.0, 102.0, 20.0),
        (106.0, 108.0, 104.0, 106.0, 20.0),
        (112.0, 114.0, 110.0, 112.0, 200.0),
        (117.0, 119.0, 116.0, 118.0, 200.0),
        (113.0, 115.0, 111.0, 113.0, 20.0),
        (109.0, 111.0, 107.0, 109.0, 20.0),
        (107.0, 108.0, 105.0, 107.0, 20.0),
        (110.0, 112.0, 108.0, 110.0, 20.0),
        (113.0, 115.0, 111.0, 113.0, 200.0),
        (116.0, 118.0, 115.0, 117.0, 200.0),
        (113.0, 115.0, 112.0, 113.0, 20.0),
        (111.0, 113.0, 110.0, 111.0, 20.0),
        (110.0, 112.0, 109.0, 110.0, 20.0),
        (112.0, 114.0, 111.0, 112.0, 20.0),
        (114.0, 116.0, 113.0, 114.0, 20.0),
    ];
    for (o, h, l, c, v) in swings {
        push(&mut rows, o, h, l, c, v);
    }
    rows
}

#[test]
fn vcp_three_contractions_and_volume_breakout() {
    let mut rows = vcp_rows();
    assert!(run(&rows, &[]).vcp.events.is_empty());
    push(&mut rows, 115.0, 121.0, 113.0, 120.0, 500.0);
    let out = run(&rows, &[]);
    assert_eq!(out.vcp.events.len(), 1, "{:?}", out.vcp.points);
    let event = &out.vcp.events[0];
    assert_eq!(event.kind, "vcp_breakout");
    let cs = event.evidence["contractions"].as_array().unwrap();
    assert_eq!(cs.len(), 3);
    assert_eq!(cs[0]["range"], 20.0);
    assert_eq!(cs[1]["range"], 14.0);
    assert_eq!(cs[2]["range"], 9.0);
}

#[test]
fn vcp_lower_break_invalidates_setup() {
    let mut rows = vcp_rows();
    push(&mut rows, 114.0, 115.0, 108.0, 110.0, 100.0);
    push(&mut rows, 115.0, 121.0, 113.0, 120.0, 500.0);
    let out = run(&rows, &[]);
    assert!(out.vcp.events.is_empty());
    assert!(out.vcp.points.iter().any(|p| p.status == "failed"));
}

fn parabolic_rows() -> Vec<Candle> {
    let mut rows = flat(35, 200.0);
    for j in 1..=8 {
        let p = 200.0 - 4.0 * j as f64;
        push(
            &mut rows,
            p + 3.0,
            p + 4.0,
            p - 0.5,
            p,
            if j == 8 { 300.0 } else { 100.0 },
        );
    }
    rows
}

#[test]
fn parabolic_pending_becomes_confirmed_only_after_reversal() {
    let mut rows = parabolic_rows();
    let before = run(&rows, &[168.0]);
    assert_eq!(before.parabolic.points.last().unwrap().status, "pending");
    assert!(before.parabolic.events.is_empty());
    push(&mut rows, 168.0, 175.0, 168.0, 174.0, 200.0);
    let after = run(&rows, &[168.0]);
    assert_eq!(after.parabolic.events.len(), 1);
    assert_eq!(after.parabolic.points.last().unwrap().status, "confirmed");
    assert_eq!(
        after.parabolic.events[0].evidence["capitulation"]["close"],
        168.0
    );
}

#[test]
fn parabolic_two_closes_above_level_also_confirms() {
    let mut rows = parabolic_rows();
    push(&mut rows, 168.0, 171.0, 167.5, 169.0, 100.0);
    assert!(run(&rows, &[168.0]).parabolic.events.is_empty());
    push(&mut rows, 169.0, 171.0, 168.5, 170.0, 100.0);
    assert_eq!(run(&rows, &[168.0]).parabolic.events.len(), 1);
}

#[test]
fn parabolic_pending_fails_on_continued_crash() {
    let mut rows = parabolic_rows();
    // 지지선 168 아래로 2*ATR 이상 추가 급락하면 pending이 failed로 종료되고 이후 저가 반등이 오탐되지 않아야 함
    push(&mut rows, 167.0, 167.5, 150.0, 152.0, 150.0);
    push(&mut rows, 152.0, 160.0, 151.0, 159.0, 150.0);
    let out = run(&rows, &[168.0]);
    assert!(out.parabolic.events.is_empty());
    assert!(out.parabolic.points.iter().any(|p| p.status == "failed"));
}

#[test]
fn provisional_and_missing_cutoff_never_confirm_events() {
    let mut rows = oops_rows();
    let cutoff = rows.last().unwrap().time;
    push(&mut rows, 100.0, 104.0, 100.0, 103.0, 170.0);
    let mut p = params(&rows, &[100.0]);
    p.confirmed_through = Some(cutoff);
    p.provisional = true;
    let out = analyze(&rows, p, &Config::default()).unwrap();
    assert!(out.oops.events.is_empty());
    assert_eq!(out.oops.points.last().unwrap().status, "pending");
    p.confirmed_through = None;
    let out = analyze(&rows, p, &Config::default()).unwrap();
    assert!(out.oops.events.is_empty());
}

#[test]
fn base_sequence_counts_once_per_broken_pivot_cluster() {
    let mut rows = flat(30, 100.0);
    for base in 0..=3 {
        let top = 112.0 + base as f64 * 12.0;
        for p in [
            top - 3.0,
            top - 1.0,
            top,
            top - 2.0,
            top - 4.0,
            top - 6.0,
            top - 4.0,
            top - 2.0,
            top - 0.1,
            top - 2.0,
            top - 4.0,
        ] {
            push(&mut rows, p - 0.2, p + 0.5, p - 0.5, p, 100.0);
        }
        if base < 3 {
            push(&mut rows, top, top + 6.0, top - 0.5, top + 5.0, 200.0);
        }
    }
    let out = run(&rows, &[]);
    let bases: Vec<_> = out
        .basecount
        .events
        .iter()
        .filter(|e| e.kind == "base_started")
        .map(|e| e.evidence["base"]["base"].as_u64().unwrap())
        .collect();
    assert_eq!(bases, vec![0, 1, 2, 3], "{:?}", out.basecount.points);
    assert!(out.basecount.points.last().unwrap().mature);
}

#[test]
fn tight3_requires_level_and_three_small_ranges() {
    let mut rows = flat(30, 102.0);
    for _ in 0..3 {
        push(&mut rows, 100.4, 100.8, 100.0, 100.5, 50.0);
    }
    let out = run(&rows, &[100.0]);
    assert_eq!(out.tight3.events.len(), 1);
    assert!(run(&rows, &[90.0]).tight3.events.is_empty());
    assert_eq!(
        out.tight3.events[0].evidence["bars"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn events_are_prefix_stable_and_json_keeps_contract() {
    let mut rows = oops_rows();
    push(&mut rows, 100.0, 104.0, 100.0, 103.0, 170.0);
    let prefix = analyze_json(&rows, params(&rows, &[100.0]), &Config::default()).unwrap();
    for _ in 0..8 {
        push(&mut rows, 103.0, 104.0, 102.0, 103.0, 100.0);
    }
    let full = analyze_json(&rows, params(&rows, &[100.0]), &Config::default()).unwrap();
    assert_eq!(prefix["oops"]["events"][0], full["oops"]["events"][0]);
    assert_eq!(full["oops"]["ruleVersion"], "ian-oops-v1");
    assert_eq!(full["provenance"]["observationOnly"], true);
    assert!(full["oops"]["events"][0]["provenance"]["configId"].is_string());
}

#[test]
fn ema_respect_counts_distinct_bounces_and_resets_on_failure() {
    let mut rows = Vec::new();
    for i in 0..60 {
        let p = 100.0 + i as f64 * 0.6;
        push(&mut rows, p - 0.2, p + 0.5, p - 0.5, p, 100.0);
    }
    let mut ema = rows[0..20].iter().map(Candle::close_f64).sum::<f64>() / 20.0;
    for row in &rows[20..] {
        ema = 2.0 / 21.0 * row.close_f64() + 19.0 / 21.0 * ema;
    }
    for j in 0..12 {
        let close = rows.last().unwrap().close_f64() + 0.6;
        ema = 2.0 / 21.0 * close + 19.0 / 21.0 * ema;
        let low = if j == 0 || j == 6 { ema } else { close - 0.5 };
        push(&mut rows, close - 0.2, close + 0.5, low, close, 100.0);
    }
    let out = run(&rows, &[]);
    let points: Vec<_> = out
        .ema_respect
        .points
        .iter()
        .filter(|p| p.key_ema == 20)
        .collect();
    assert_eq!(points.last().unwrap().respect_count, 2);
    assert!(points.last().unwrap().respected);
    assert_eq!(
        out.ema_respect
            .events
            .iter()
            .filter(|e| e.evidence["keyEma"] == 20)
            .count(),
        1
    );
    push(&mut rows, ema, ema + 0.2, ema - 4.0, ema - 3.0, 100.0);
    assert!(
        !run(&rows, &[])
            .ema_respect
            .points
            .iter()
            .rfind(|p| p.key_ema == 20)
            .unwrap()
            .respected
    );
}

#[test]
fn sweet_spot_requires_both_tight3_and_ema_respect() {
    let mut rows = Vec::new();
    for i in 0..60 {
        let p = 100.0 + i as f64 * 0.6;
        push(&mut rows, p - 0.2, p + 0.5, p - 0.5, p, 100.0);
    }
    let mut ema = rows[..20].iter().map(Candle::close_f64).sum::<f64>() / 20.0;
    for row in &rows[20..] {
        ema = 2.0 / 21.0 * row.close_f64() + 19.0 / 21.0 * ema;
    }
    for j in 0..12 {
        let close = rows.last().unwrap().close_f64() + 0.6;
        ema = 2.0 / 21.0 * close + 19.0 / 21.0 * ema;
        push(
            &mut rows,
            close - 0.2,
            close + 0.5,
            if j == 0 || j == 6 { ema } else { close - 0.5 },
            close,
            100.0,
        );
    }
    let level = ema - 0.1;
    for _ in 0..3 {
        let close = ema + 0.4;
        ema = 2.0 / 21.0 * close + 19.0 / 21.0 * ema;
        push(&mut rows, close - 0.1, close + 0.1, ema - 0.1, close, 50.0);
    }
    let out = run(&rows, &[level]);
    assert!(out.basecount.points.last().unwrap().sweet_spot);
    assert_eq!(
        out.basecount
            .events
            .iter()
            .filter(|e| e.kind == "sweet_spot")
            .count(),
        1
    );
    assert!(
        !run(&rows, &[80.0])
            .basecount
            .points
            .last()
            .unwrap()
            .sweet_spot
    );
}

#[test]
fn tight3_uses_only_previously_confirmed_pivot_cluster() {
    let mut rows = flat(30, 102.0);
    for j in 0..14 {
        let low = if j == 2 || j == 8 { 100.0 } else { 101.0 };
        push(&mut rows, 102.0, 103.0, low, 102.0, 100.0);
    }
    for _ in 0..3 {
        push(&mut rows, 100.4, 100.8, 100.0, 100.5, 50.0);
    }
    let out = run(&rows, &[]);
    assert!(out.tight3.points.last().is_some_and(|p| p.level == 100.0));
}

#[test]
fn daily_weekly_base_does_not_use_unfinished_week() {
    use chrono::{Duration, NaiveDate};
    let start = NaiveDate::from_ymd_opt(2020, 1, 6).unwrap();
    let mut rows = Vec::new();
    for week in 0..30 {
        for day in 0..5 {
            let price = if week < 22 {
                100.0
            } else {
                100.0 + (week - 21) as f64 * 4.0 + day as f64 * 0.2
            };
            rows.push(
                Candle::new(
                    BarTime::Daily(start + Duration::days(week * 7 + day)),
                    price - 0.1,
                    price + 0.5,
                    price - 0.5,
                    price,
                    100.0,
                )
                .unwrap(),
            );
        }
    }
    let p = |r: &[Candle]| Params {
        symbol: "TEST",
        timeframe: Timeframe::D,
        confirmed_through: r.last().map(|r| r.time),
        provisional: false,
        levels: &[],
    };
    let prefix = analyze(&rows[..115], p(&rows[..115]), &Config::default()).unwrap();
    // 23번째 주의 돌파는 다음 주 첫 일봉이 오기 전에는 주봉으로 확정하지 않는다.
    assert!(prefix
        .basecount
        .points
        .last()
        .unwrap()
        .weekly_base
        .is_none());
    let next = analyze(&rows[..116], p(&rows[..116]), &Config::default()).unwrap();
    assert_eq!(next.basecount.points.last().unwrap().weekly_base, Some(0));
    let full = analyze(&rows, p(&rows), &Config::default()).unwrap();
    let at = prefix.basecount.points.last().unwrap();
    let same = full
        .basecount
        .points
        .iter()
        .find(|point| point.time == at.time)
        .unwrap();
    assert_eq!(
        serde_json::to_value(at).unwrap(),
        serde_json::to_value(same).unwrap()
    );
}

#[test]
fn missing_intraday_segment_restarts_warmup() {
    let mut rows = flat(70, 100.0);
    for row in &mut rows {
        row.missing_bars_before = Some(0);
    }
    rows[60].missing_bars_before = Some(2);
    let p = Params {
        symbol: "TEST",
        timeframe: Timeframe::H1,
        confirmed_through: rows.last().map(|r| r.time),
        provisional: false,
        levels: &[],
    };
    let out = analyze(&rows, p, &Config::default()).unwrap();
    assert_eq!(out.overheat.points.len(), 11);
}

#[test]
fn every_detector_replays_all_prefixes_without_future_leakage() {
    let mut rows = vcp_rows();
    push(&mut rows, 115.0, 121.0, 113.0, 120.0, 500.0);
    let full = analyze_json(&rows, params(&rows, &[109.0]), &Config::default()).unwrap();
    for end in 1..=rows.len() {
        let prefix = &rows[..end];
        let actual = analyze_json(prefix, params(prefix, &[109.0]), &Config::default()).unwrap();
        let cutoff = rows[end - 1].time.to_value().as_i64().unwrap();
        for name in [
            "overheat",
            "tight3",
            "vcp",
            "oops",
            "basecount",
            "emaRespect",
            "parabolic",
        ] {
            for (key, time_key) in [("points", "time"), ("events", "barTime")] {
                let expected: Vec<_> = full[name][key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|p| p[time_key].as_i64().unwrap() <= cutoff)
                    .cloned()
                    .collect();
                assert_eq!(
                    actual[name][key],
                    serde_json::json!(expected),
                    "{name} {key} {end}"
                );
            }
        }
    }
}

#[test]
fn empty_constant_and_invalid_configuration_are_safe() {
    assert!(run(&[], &[]).overheat.points.is_empty());
    let rows: Vec<_> = (0..80)
        .map(|i| candle(i, 100.0, 100.0, 100.0, 100.0, 0.0))
        .collect();
    assert!(run(&rows, &[]).overheat.points.is_empty());
    let cfg = Config {
        contraction_ratio: f64::NAN,
        ..Config::default()
    };
    assert!(analyze(&rows, params(&rows, &[]), &cfg).is_err());
}
