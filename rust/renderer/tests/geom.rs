//! 좌표 계산 시험. lightweight-charts 내부 좌표는 원본 대조 불가이므로
//! 결정성과 기하 관계(선형성·역함수·단조성·경계)로 검증한다.

mod common;

use chart_renderer::frame::Candle;
use chart_renderer::geom::{
    auto_price_bounds, body_width, candle_shape, fit_spacing, js_round, normalize_price_bounds,
    plot_rect, price_to_y, visible_range, y_to_price, CandleShape, Plot, Viewport,
};

fn assert_rel(actual: f64, expected: f64, tolerance: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{label}: actual={actual} expected={expected} tolerance={tolerance}"
    );
}

#[test]
fn x_mapping_is_linear_and_invertible_across_zoom_levels() {
    for &spacing in &[0.5, 1.0, 2.5, 7.3, 14.0, 40.0, 120.0, 200.0] {
        for &scroll in &[0.0, 2.0, 12.5, -5.0] {
            let plot = plot_rect(1000.0, 600.0);
            let viewport = Viewport::new(plot, 37, spacing, scroll);
            let mut previous = viewport.x_for_index(0.0);
            for index in 1..37 {
                let x = viewport.x_for_index(index as f64);
                let delta = x - previous;
                assert_rel(
                    delta,
                    spacing,
                    1e-9 * spacing.abs().max(1.0),
                    "인접 봉 x 간격",
                );
                assert!(x > previous, "x는 인덱스에 대해 단조 증가해야 한다");
                previous = x;
            }
            for &index in &[0.0, 0.5, 12.25, 36.0] {
                let x = viewport.x_for_index(index);
                let back = viewport.index_for_x(x);
                assert_rel(back, index, 1e-9 * 37.0, "x→인덱스 역함수");
            }
            assert_rel(
                viewport.x_for_index(36.0),
                plot.right - scroll * spacing,
                1e-9 * (plot.right.abs() + scroll.abs() * spacing.abs() + 1.0),
                "마지막 봉 위치",
            );
        }
    }
}

#[test]
fn visible_range_contains_exactly_the_bars_inside_the_plot() {
    for &spacing in &[1.0, 2.5, 8.0, 14.0, 40.0] {
        for &scroll in &[0.0, 2.0, -10.0, 40.0] {
            let plot = plot_rect(800.0, 500.0);
            let count = 100usize;
            let viewport = Viewport::new(plot, count, spacing, scroll);
            let visible = visible_range(&viewport);
            if visible.count == 0 {
                // 봉 구간과 화면이 만나지 않는 배치도 결정적으로 빈 범위를 낸다.
                assert_eq!(visible, chart_renderer::VisibleRange::empty());
                continue;
            }
            assert_eq!(visible.count, visible.last - visible.first + 1);
            for index in visible.first..=visible.last {
                let x = viewport.x_for_index(index as f64);
                assert!(
                    x >= plot.left - 1e-9 && x <= plot.right + 1e-9,
                    "보이는 봉 {index}의 x={x}가 플롯 밖"
                );
            }
            if visible.first > 0 {
                let x = viewport.x_for_index((visible.first - 1) as f64);
                assert!(x < plot.left, "바로 앞 봉의 x={x}가 플롯 안");
            }
            if visible.last + 1 < count {
                let x = viewport.x_for_index((visible.last + 1) as f64);
                assert!(x > plot.right, "바로 뒤 봉의 x={x}가 플롯 안");
            }
        }
    }
}

#[test]
fn visible_count_is_non_increasing_as_bar_spacing_grows() {
    let plot = plot_rect(900.0, 500.0);
    let mut previous: Option<usize> = None;
    for &spacing in &[1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0] {
        let viewport = Viewport::new(plot, 400, spacing, 0.0);
        let count = visible_range(&viewport).count;
        if let Some(previous) = previous {
            assert!(
                count <= previous,
                "배율이 커지면 보이는 봉 수는 늘지 않는다: spacing={spacing} count={count} previous={previous}"
            );
        }
        previous = Some(count);
    }
}

#[test]
fn empty_and_tiny_frames_are_deterministic() {
    let plot = plot_rect(0.0, 0.0);
    let viewport = Viewport::new(plot, 0, 8.0, 0.0);
    assert!(visible_range(&viewport).count == 0);
    assert!(visible_range(&viewport).first == 0);
    assert!(plot.width() == 0.0 && plot.height() == 0.0);
    assert!(fit_spacing(plot, 0).is_finite());

    let one = vec![common::candle("2024-01-01", 10.0, 11.0, 9.0, 10.5)];
    let plot = plot_rect(300.0, 200.0);
    let bounds = auto_price_bounds(&one, 0, 0);
    let viewport = Viewport::new(plot, 1, 20.0, 2.0);
    assert_eq!(visible_range(&viewport).count, 1);
    let shape = candle_shape(&viewport, bounds.0, bounds.1, 0, &one[0]).expect("1봉 도형");
    assert!(shape.body.x1 > shape.body.x0);
    assert!(shape.wick.y1 > shape.wick.y0);
}

#[test]
fn price_mapping_is_linear_monotonic_and_invertible() {
    let plot = plot_rect(800.0, 600.0);
    let cases = [
        (0.0, 100.0),
        (-50.0, 50.0),
        (1e-8, 2e-8),
        (1e9, 2e9),
        (-1e300, -1e299),
    ];
    for (min, max) in cases {
        let span = max - min;
        let y_top = price_to_y(plot, min, max, max);
        let y_bottom = price_to_y(plot, min, max, min);
        assert_rel(y_top, plot.top, 1e-9 * plot.height(), "최고가 y");
        assert_rel(y_bottom, plot.bottom, 1e-9 * plot.height(), "최저가 y");
        let mut previous_y = f64::INFINITY;
        for step in 0..=10 {
            let price = min + span * step as f64 / 10.0;
            let y = price_to_y(plot, min, max, price);
            assert!(y.is_finite());
            assert!(y <= previous_y, "가격이 오르면 y는 작아져야 한다");
            previous_y = y;
            let back = y_to_price(plot, min, max, y);
            let tolerance = 1e-9 * span.abs().max(1.0);
            assert!(
                (back - price).abs() <= tolerance,
                "가격 왕복: price={price} back={back} tolerance={tolerance}"
            );
        }
    }
}

#[test]
fn zero_width_and_invalid_price_bounds_are_widened_deterministically() {
    for (min, max) in [
        (5.0, 5.0),
        (0.0, 0.0),
        (-3.25, -3.25),
        (f64::NAN, f64::NAN),
        (f64::INFINITY, f64::NEG_INFINITY),
    ] {
        let (low, high) = normalize_price_bounds(min, max);
        assert!(
            low.is_finite() && high.is_finite(),
            "유한해야 한다: {low} {high}"
        );
        assert!(low < high, "0폭이면 넓혀야 한다: {low} {high}");
        assert_eq!(
            (low, high),
            normalize_price_bounds(min, max),
            "결정적이어야 한다"
        );
    }
    for (min, max) in [(5.0, 5.0), (0.0, 0.0), (-3.25, -3.25)] {
        let (low, high) = normalize_price_bounds(min, max);
        assert!(low <= min && min <= high);
    }
}

fn assert_integral_rect(shape: &CandleShape) {
    for value in [
        shape.body.x0,
        shape.body.y0,
        shape.body.x1,
        shape.body.y1,
        shape.wick.x0,
        shape.wick.y0,
        shape.wick.x1,
        shape.wick.y1,
    ] {
        assert!(value.is_finite(), "픽셀 좌표가 유한해야 한다");
        assert_eq!(value, value.floor(), "픽셀 좌표는 정수여야 한다: {value}");
    }
}

#[test]
fn candle_rectangles_follow_spacing_and_price_scale() {
    let candles = common::daily_candles(12, 100.0);
    let plot = plot_rect(600.0, 400.0);
    let (min, max) = auto_price_bounds(&candles, 0, candles.len() - 1);
    for &spacing in &[0.5, 1.0, 2.5, 7.3, 14.0, 40.0] {
        let viewport = Viewport::new(plot, candles.len(), spacing, 2.0);
        let expected_width = body_width(spacing);
        assert!((1.0..=24.0).contains(&expected_width));
        for (index, candle) in candles.iter().enumerate() {
            let shape = candle_shape(&viewport, min, max, index, candle).expect("캔들 도형");
            assert_integral_rect(&shape);
            let width = shape.body.width();
            assert!(width >= 1.0 && width <= 24.0, "몸통 폭 {width}");
            let center = viewport.x_for_index(index as f64);
            assert_eq!(shape.x_center, center);
            let body_center = (shape.body.x0 + shape.body.x1) / 2.0;
            assert!(
                (body_center - center).abs() <= 1.0,
                "몸통 중심이 봉 중심에서 1px 이상 벗어남: {body_center} vs {center}"
            );
            assert_eq!(shape.wick.width(), 1.0, "꼬리는 1px");
            assert!(shape.body.y1 > shape.body.y0);
            assert!(shape.wick.y1 > shape.wick.y0);
            assert!(shape.body.y0 >= plot.top - 1.0 && shape.body.y1 <= plot.bottom + 1.0);
        }
    }
}

#[test]
fn candle_body_has_minimum_one_pixel_when_open_equals_close() {
    let candle = common::candle("2024-01-01", 123.456, 130.0, 120.0, 123.456);
    let plot = plot_rect(400.0, 300.0);
    let viewport = Viewport::new(plot, 1, 10.0, 2.0);
    let shape = candle_shape(&viewport, 120.0, 130.0, 0, &candle).expect("도형");
    assert!(shape.body.y1 - shape.body.y0 >= 1.0);
    assert!(shape.body.y1 > shape.body.y0);
}

#[test]
fn candle_rectangles_handle_huge_and_tiny_prices() {
    for (low, high, open, close) in [
        (1e300, 1.1e300, 1.05e300, 1.02e300),
        (1e-300, 2e-300, 1.5e-300, 1.2e-300),
        (-2.0e300, -1.0e300, -1.5e300, -1.2e300),
    ] {
        let candle = common::candle("2024-01-01", open, high, low, close);
        let plot = plot_rect(400.0, 300.0);
        let viewport = Viewport::new(plot, 1, 20.0, 2.0);
        let (min, max) = normalize_price_bounds(low, high);
        let shape = candle_shape(&viewport, min, max, 0, &candle).expect("큰/작은 가격 도형");
        assert_integral_rect(&shape);
        assert!(shape.body.y1 > shape.body.y0);
    }
}

#[test]
fn empty_candle_slot_has_no_shape_but_keeps_index() {
    let mut candles = common::daily_candles(5, 100.0);
    candles[2] = Candle::empty();
    let plot = plot_rect(400.0, 300.0);
    let viewport = Viewport::new(plot, candles.len(), 10.0, 2.0);
    let (min, max) = auto_price_bounds(&candles, 0, candles.len() - 1);
    assert!(candle_shape(&viewport, min, max, 2, &candles[2]).is_none());
    let left = candle_shape(&viewport, min, max, 1, &candles[1]).expect("1");
    let right = candle_shape(&viewport, min, max, 3, &candles[3]).expect("3");
    assert_eq!(
        right.x_center - left.x_center,
        20.0,
        "빈 봉 자리도 x를 차지한다"
    );
}

#[test]
fn half_pixel_boundaries_are_snapped_to_integers() {
    let candles = common::daily_candles(4, 100.0);
    let plot = Plot {
        left: 8.0,
        top: 8.0,
        right: 100.5,
        bottom: 300.5,
    };
    let viewport = Viewport::new(plot, candles.len(), 10.5, 1.5);
    let (min, max) = normalize_price_bounds(90.0, 110.0);
    for (index, candle) in candles.iter().enumerate() {
        let shape = candle_shape(&viewport, min, max, index, candle).expect("도형");
        assert_integral_rect(&shape);
    }
    assert_eq!(js_round(0.5), 1.0);
    assert_eq!(js_round(1.5), 2.0);
    assert_eq!(js_round(-0.5), 0.0);
}

#[test]
fn fit_spacing_fills_plot_and_stays_in_range() {
    let plot = plot_rect(1000.0, 600.0);
    for count in [1usize, 10, 120, 1000] {
        let spacing = fit_spacing(plot, count);
        assert!((0.5..=40.0).contains(&spacing));
        let viewport = Viewport::new(plot, count, spacing, 2.0);
        let visible = visible_range(&viewport);
        if count <= 120 {
            assert_eq!(visible.count, count, "count={count}는 전부 보여야 한다");
        }
    }
}
