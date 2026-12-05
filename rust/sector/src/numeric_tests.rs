use crate::{numeric, run};
use serde_json::{json, Value};

fn dates(n: usize) -> Vec<String> {
    chrono_days().take(n).collect()
}

fn chrono_days() -> impl Iterator<Item = String> {
    (1..=12).flat_map(|month| (1..=28).map(move |day| format!("2024-{month:02}-{day:02}")))
}

fn bars(dates: &[String], prices: &[f64]) -> Value {
    assert_eq!(dates.len(), prices.len());
    json!(dates
        .iter()
        .zip(prices)
        .map(|(time, price)| json!({
            "time":time,"open":price,"high":price,"low":price,"close":price,"volume":10
        }))
        .collect::<Vec<_>>())
}

fn observe(etf: &[f64; 4], reference: &[f64; 4]) -> Value {
    let days = dates(4);
    let result = run(&json!({
        "op":"sectors","asOf":days[3],"benchmark":"SPY",
        "bars":{"XLK":bars(&days,etf),"SPY":bars(&days,reference)},
        "config":{"drawdownWindow":4,"maWindow":2,"shortWindow":1,"midWindow":2,"longWindow":3}
    }))
    .unwrap();
    result["sectors"][0].clone()
}

#[test]
fn 이동평균은_십진_동점과_바로_옆_종가를_구별한다() {
    for (last, expected) in [
        (12.0_f64.next_down(), false),
        (12.0, false),
        (12.0_f64.next_up(), true),
    ] {
        for values in [[13.0, 11.0, last], [11.0, 13.0, last]] {
            assert_eq!(numeric::above_mean(values.into_iter(), last, 3), expected);
        }
    }
    assert!(!numeric::above_mean([82.0].into_iter(), 82.0, 1));
}

#[test]
fn 기본_이십일_평균_동점은_참여도와_우선순위를_올리지_않는다() {
    let days = dates(70);
    let mut etf = vec![100.0; 64];
    etf.extend_from_slice(&[70.0, 70.0, 70.0, 70.0, 70.0, 80.0]);
    let mut member = vec![120.0; 50];
    member.extend([80.0, 84.0].into_iter().cycle().take(18));
    member.extend([82.0, 82.0]);
    let mut input = json!({
        "op":"observe","asOf":days[69],"benchmark":"IWM","sectorSymbols":["XLK"],
        "bars":{"XLK":bars(&days,&etf),"IWM":bars(&days,&[100.0;70])},
        "bundles":{"XLK":[
            {"name":"합성 가","symbols":["A1","A2","A3"]},
            {"name":"합성 나","symbols":["B1","B2","B3"]}
        ]}
    });
    for ticker in ["A1", "A2", "A3", "B1", "B2", "B3"] {
        input["bars"][ticker] = bars(&days, &member);
    }
    let result = run(&input).unwrap();
    let sector = &result["sectors"][0];
    let summary = &sector["bundle"]["summary"];
    assert_eq!(sector["state"], "recovering");
    assert_eq!(summary["evaluated"], 6);
    assert_eq!(summary["groupsEvaluated"], 2);
    for k in ["breadth", "breadthChange", "spread"] {
        assert_eq!(summary[k], 0.0, "{k}");
    }
    assert_eq!(summary["above"], 0);
    assert_eq!(result["focus"], json!([]));
}

#[test]
fn 이동평균은_최대_창과_가격에서도_넘치지_않는다() {
    let mut values = vec![f64::MAX; 2500];
    assert!(!numeric::above_mean(values.iter().copied(), f64::MAX, 2500));
    values[0] = f64::MAX.next_down();
    assert!(numeric::above_mean(values.iter().copied(), f64::MAX, 2500));
    let small = f64::from_bits(1);
    assert!(numeric::above_mean(
        [small, small.next_up()].into_iter(),
        small.next_up(),
        2
    ));
    assert!(!numeric::above_mean(
        [f64::MAX, small].into_iter(),
        small,
        2
    ));
}

#[test]
fn 기본_낙폭_십진_문턱과_양옆을_구별한다() {
    for (last, state) in [
        (89.99, "recovering"),
        (90.0, "recovering"),
        (90.01, "neutral"),
    ] {
        let sector = observe(&[100.0, 95.0, 80.0, last], &[100.0; 4]);
        assert_eq!(sector["state"], state, "{last}");
    }
    let sector = observe(&[100.0, 95.0, 80.0, 90.0], &[100.0; 4]);
    assert_eq!(sector["drawdown"], -0.1);
    assert_eq!(sector["returnShort"], 0.125);
}

#[test]
fn 장기_상대_부진_십진_문턱과_양옆을_구별한다() {
    for (last, state) in [
        (80.0_f64.next_down(), "recovering"),
        (80.0, "recovering"),
        (80.0_f64.next_up(), "neutral"),
    ] {
        let sector = observe(&[100.0, 90.0, 75.0, last], &[100.0, 100.0, 100.0, 85.0]);
        assert_eq!(sector["state"], state, "{last}");
        assert_eq!(sector["relLong"], -0.05);
    }
}

#[test]
fn 단기_상대_개선과_장기_선도도_경계를_포함한다() {
    for (last, recovery, leadership) in [
        (110.0_f64.next_down(), "lagging", "neutral"),
        (110.0, "recovering", "leading"),
        (110.0_f64.next_up(), "recovering", "leading"),
    ] {
        let recovery_case = observe(&[200.0, 150.0, 100.0, last], &[100.0, 100.0, 100.0, 108.0]);
        assert_eq!(recovery_case["state"], recovery, "{last}");
        assert_eq!(recovery_case["relShort"], 0.02);
        let leading_case = observe(&[100.0, 90.0, 100.0, last], &[100.0, 100.0, 100.0, 105.0]);
        assert_eq!(leading_case["state"], leadership, "{last}");
        assert_eq!(leading_case["relLong"], 0.05);
    }
}

#[test]
fn 미세한_절대_상승은_표시가_영이어도_실제_상승이다() {
    for (last, state) in [
        (100.0_f64.next_down(), "lagging"),
        (100.0, "lagging"),
        (100.0_f64.next_up(), "recovering"),
    ] {
        let sector = observe(&[200.0, 100.0, 100.0, last], &[100.0, 100.0, 100.0, 90.0]);
        assert_eq!(sector["state"], state, "{last}");
        assert_eq!(sector["returnShort"], 0.0);
    }
}

#[test]
fn 비율은_최종_반올림과_수치_범위만_적용한다() {
    let min = f64::from_bits(1);
    assert_eq!(numeric::change(90.0, 100.0), -0.1);
    assert_eq!(numeric::excess(110.0, 100.0, 115.0, 100.0), -0.05);
    assert_eq!(numeric::excess(min, 2.0, min, f64::MAX), 0.0);
    assert_eq!(numeric::excess(3.0 * min, 2.0, min, f64::MAX), min);
    assert_eq!(numeric::excess(5.0 * min, 2.0, min, 1.0), 2.0 * min);
    assert_eq!(numeric::change(f64::MAX, 1.0), f64::MAX);
    assert_eq!(numeric::change(f64::MAX, min), f64::INFINITY);
    assert_eq!(
        numeric::excess(min, f64::MAX, f64::MAX, min),
        f64::NEG_INFINITY
    );
    assert_eq!(numeric::excess(f64::MAX, min, f64::MAX, min), 0.0);
}
