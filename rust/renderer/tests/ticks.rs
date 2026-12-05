//! 축 눈금 시험. lightweight-charts 축 규칙은 원본 대조 불가이므로
//! 정렬·간격·경계·0폭·큰/작은 값·결정성으로 검증한다.

mod common;

use chart_renderer::frame::Candle;
use chart_renderer::geom::{plot_rect, visible_range};
use chart_renderer::ticks::{
    civil_from_days, format_price, format_time_label, nice_step, parse_time_value,
    price_tick_values, price_ticks, span_days, time_labels, CivilDate, MAX_PRICE_TICKS,
    MAX_TIME_LABELS,
};
use chart_renderer::view::View;

#[test]
fn nice_step_uses_one_two_five_multiples() {
    let cases = [
        (0.37, 0.5),
        (1.0, 1.0),
        (2.0, 2.0),
        (2.4, 5.0),
        (5.0, 5.0),
        (6.0, 10.0),
        (0.9, 1.0),
        (123.0, 200.0),
        (0.011, 0.02),
    ];
    for (raw, expected) in cases {
        let step = nice_step(raw);
        assert!(
            (step - expected).abs() <= 1e-12 * expected,
            "raw={raw} step={step}"
        );
        assert!(step >= raw || (step - raw).abs() < 1e-12);
        assert!(step / raw <= 10.000_001, "raw={raw} step={step}");
    }
    assert_eq!(nice_step(0.0), 1.0);
    assert_eq!(nice_step(-1.0), 1.0);
    assert_eq!(nice_step(f64::NAN), 1.0);
}

fn assert_ticks_sorted(values: &[f64], label: &str) {
    assert!(!values.is_empty(), "{label}: 눈금이 비면 안 된다");
    assert!(values.len() <= MAX_PRICE_TICKS);
    for pair in values.windows(2) {
        assert!(pair[1] > pair[0], "{label}: 정렬 위반 {pair:?}");
    }
    for value in values {
        assert!(value.is_finite(), "{label}: 비유한 눈금");
    }
}

#[test]
fn price_ticks_cover_normal_negative_and_zero_width_ranges() {
    let cases = [
        (0.0, 100.0, 6),
        (-50.0, 50.0, 5),
        (100.0, 100.5, 4),
        (5.0, 5.0, 4),
        (0.0, 0.0, 4),
        (-1.5, -1.5, 3),
    ];
    for (min, max, target) in cases {
        let values = price_tick_values(min, max, target);
        assert_ticks_sorted(&values, &format!("range {min}..{max}"));
        assert!(
            values.len() >= 2,
            "range {min}..{max} target {target}: {values:?}"
        );
        if max > min {
            let step = nice_step((max - min) / target.clamp(2, 10) as f64);
            let tolerance = step * 1e-9;
            for value in &values {
                assert!(
                    *value >= min - step - tolerance && *value <= max + step + tolerance,
                    "눈금 {value}가 범위 {min}..{max} 밖"
                );
            }
        }
    }
}

#[test]
fn price_ticks_handle_huge_and_tiny_prices() {
    for (min, max) in [
        (1e300, 1.2e300),
        (-1.2e300, -1e300),
        (1e-300, 1.2e-300),
        (1e9, 1e9 + 5e5),
        (0.0001, 0.0002),
    ] {
        let values = price_tick_values(min, max, 4);
        assert_ticks_sorted(&values, &format!("{min}..{max}"));
        let step = values.windows(2).map(|pair| pair[1] - pair[0]).next();
        if let Some(step) = step {
            assert!(step > 0.0);
            for pair in values.windows(2) {
                let delta = pair[1] - pair[0];
                assert!(
                    (delta - step).abs() <= step.abs() * 1e-9,
                    "눈금 간격이 일정해야 한다: {delta} vs {step}"
                );
            }
        }
    }
}

#[test]
fn price_ticks_are_deterministic_and_include_pixel_positions() {
    let plot = plot_rect(800.0, 600.0);
    let first = price_ticks(plot, 90.0, 110.0, 6);
    let second = price_ticks(plot, 90.0, 110.0, 6);
    assert_eq!(first, second);
    assert!(first.len() >= 2);
    for tick in &first {
        assert!(tick.y.is_finite());
        assert!(tick.y >= plot.top - 1e-9 && tick.y <= plot.bottom + 1e-9);
        assert!(!tick.label.is_empty());
    }
    let labels: Vec<&str> = first.iter().map(|tick| tick.label.as_str()).collect();
    assert!(labels.contains(&"100"), "labels={labels:?}");
}

#[test]
fn price_format_uses_step_decimals_and_scientific_for_extremes() {
    assert_eq!(format_price(100.0, 1.0), "100");
    assert_eq!(format_price(100.0, 0.2), "100.0");
    assert_eq!(format_price(-0.25, 0.05), "-0.25");
    assert_eq!(format_price(0.0, 0.01), "0.00");
    assert_eq!(format_price(1e10, 1e8), "1.000e10");
    assert_eq!(format_price(2e-7, 1e-8), "2.000e-7");
    assert_eq!(format_price(f64::NAN, 1.0), "null");
}

#[test]
fn civil_date_conversion_matches_known_dates() {
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(19_723), (2024, 1, 1));
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
    assert_eq!(civil_from_days(20_697), (2026, 9, 1));
}

#[test]
fn time_parsing_accepts_documented_forms_only() {
    let text = chart_renderer::TimeValue::Text;
    assert_eq!(
        parse_time_value(&text("2024-01-02".to_owned())),
        Some(CivilDate {
            year: 2024,
            month: 1,
            day: 2,
            hour: 0,
            minute: 0,
            has_time: false,
        })
    );
    let intraday = parse_time_value(&text("2024-01-02T09:30".to_owned())).unwrap();
    assert_eq!(
        (intraday.hour, intraday.minute, intraday.has_time),
        (9, 30, true)
    );
    let spaced = parse_time_value(&text("2024-01-02 09:30".to_owned())).unwrap();
    assert_eq!((spaced.hour, spaced.minute), (9, 30));
    let slashed = parse_time_value(&text("2024/01/02".to_owned())).unwrap();
    assert_eq!((slashed.month, slashed.day), (1, 2));
    assert_eq!(parse_time_value(&text("관찰 전환".to_owned())), None);
    assert_eq!(parse_time_value(&text("2024-13-01".to_owned())), None);
    assert_eq!(parse_time_value(&text("2024-01-02T25:00".to_owned())), None);
    let epoch = parse_time_value(&chart_renderer::TimeValue::Number(1_704_067_200.0)).unwrap();
    assert_eq!(
        (epoch.year, epoch.month, epoch.day, epoch.has_time),
        (2024, 1, 1, false)
    );
}

#[test]
fn span_days_uses_first_and_last_candle() {
    let first = chart_renderer::TimeValue::Text("2024-01-01".to_owned());
    let last = chart_renderer::TimeValue::Text("2024-03-01".to_owned());
    let span = span_days(Some(&first), Some(&last)).unwrap();
    assert!((span - 60.0).abs() < 1e-9, "span={span}");
    let number_first = chart_renderer::TimeValue::Number(1_704_067_200.0);
    let number_last = chart_renderer::TimeValue::Number(1_704_153_600.0);
    let number_span = span_days(Some(&number_first), Some(&number_last)).unwrap();
    assert!(
        (number_span - 1.0).abs() < 1e-9,
        "number_span={number_span}"
    );
}

#[test]
fn time_labels_are_sorted_non_overlapping_and_bounded() {
    let candles = common::daily_candles(120, 100.0);
    let plot = plot_rect(900.0, 500.0);
    let view = View::default();
    let viewport = view.viewport(&plot, candles.len());
    let labels = time_labels(&viewport, &candles, common::measure_fixed);
    assert!(!labels.is_empty());
    assert!(labels.len() <= MAX_TIME_LABELS);
    assert!(visible_range(&viewport).count > labels.len());
    for window in labels.windows(2) {
        assert!(window[1].x > window[0].x, "라벨 x가 증가해야 한다");
        let left_width = common::measure_fixed(&window[0].text);
        let right_width = common::measure_fixed(&window[1].text);
        let gap = (window[1].x - right_width / 2.0) - (window[0].x + left_width / 2.0);
        assert!(gap >= 12.0 - 1e-9, "라벨 겹침 gap={gap}");
    }
    for label in &labels {
        let half = common::measure_fixed(&label.text) / 2.0;
        assert!(label.x - half >= plot.left + 2.0 - 1e-9);
        assert!(label.x + half <= plot.right - 2.0 + 1e-9);
        assert_eq!(label.x, viewport.x_for_index(label.index as f64));
    }
    assert_eq!(
        labels,
        time_labels(&viewport, &candles, common::measure_fixed)
    );
}

#[test]
fn time_labels_handle_duplicate_times_korean_and_emoji_text() {
    let duplicate: Vec<Candle> = (0..20)
        .map(|_| common::candle("2024-01-01", 100.0, 101.0, 99.0, 100.5))
        .collect();
    let plot = plot_rect(600.0, 400.0);
    let viewport = View::default().viewport(&plot, duplicate.len());
    let labels = time_labels(&viewport, &duplicate, common::measure_fixed);
    assert_eq!(
        labels,
        time_labels(&viewport, &duplicate, common::measure_fixed)
    );
    assert!(labels.windows(2).all(|pair| pair[0].x < pair[1].x));

    let korean: Vec<Candle> = (0..20)
        .map(|_| common::candle("관찰 🚀 전환", 100.0, 101.0, 99.0, 100.5))
        .collect();
    let labels = time_labels(&viewport, &korean, common::measure_fixed);
    assert!(!labels.is_empty());
    assert_eq!(labels[0].text, "관찰 🚀 전환");
}

#[test]
fn time_labels_shrink_when_the_plot_is_narrow() {
    let candles = common::daily_candles(60, 100.0);
    let wide = plot_rect(1200.0, 500.0);
    let narrow = plot_rect(120.0, 500.0);
    let view = View::default();
    let wide_labels = time_labels(
        &view.viewport(&wide, candles.len()),
        &candles,
        common::measure_fixed,
    );
    let narrow_labels = time_labels(
        &view.viewport(&narrow, candles.len()),
        &candles,
        common::measure_fixed,
    );
    assert!(wide_labels.len() > narrow_labels.len());
    assert!(narrow_labels.len() <= 2);
}

#[test]
fn time_label_format_uses_span_and_keeps_unknown_text() {
    let daily = chart_renderer::TimeValue::Text("2024-01-02".to_owned());
    assert_eq!(format_time_label(&daily, Some(700.0)), "2024.01");
    assert_eq!(format_time_label(&daily, Some(30.0)), "01.02");
    let intraday = chart_renderer::TimeValue::Text("2024-01-02T09:30".to_owned());
    assert_eq!(format_time_label(&intraday, Some(0.0)), "01.02 09:30");
    let korean = chart_renderer::TimeValue::Text("관찰 전환".to_owned());
    assert_eq!(format_time_label(&korean, Some(10.0)), "관찰 전환");
}
