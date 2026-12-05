//! 확대·이동 상태 시험.

mod common;

use chart_renderer::geom::plot_rect;
use chart_renderer::view::{
    View, DEFAULT_SCROLL_BARS, MAX_BAR_SPACING, MIN_BAR_SPACING, ZOOM_PER_DELTA,
};

fn assert_rel(actual: f64, expected: f64, tolerance: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{label}: actual={actual} expected={expected}"
    );
}

#[test]
fn zoom_keeps_the_bar_under_the_cursor_fixed() {
    let plot = plot_rect(1000.0, 600.0);
    let count = 200usize;
    let mut view = View::default();
    view.bar_spacing = Some(10.0);
    view.scroll_bars = Some(5.0);
    let cursor_x = 400.0;
    let viewport = view.viewport(&plot, count);
    let anchor_index = viewport.index_for_x(cursor_x);
    assert!(view.zoom(-120.0, cursor_x, &plot, count));
    let zoomed = view.viewport(&plot, count);
    assert!(zoomed.bar_spacing > viewport.bar_spacing);
    let new_x = zoomed.x_for_index(anchor_index);
    assert_rel(new_x, cursor_x, 1e-9 * 1000.0, "커서 아래 봉 고정");
}

#[test]
fn zoom_factor_matches_documented_exponent() {
    let plot = plot_rect(1000.0, 600.0);
    let count = 100usize;
    let mut view = View::default();
    view.bar_spacing = Some(10.0);
    view.scroll_bars = Some(5.0);
    assert!(view.zoom(-120.0, 500.0, &plot, count));
    let expected = 10.0 * (-(-120.0) * ZOOM_PER_DELTA).exp();
    assert_rel(
        view.spacing(&plot, count),
        expected,
        1e-9 * expected,
        "줌 배율 공식",
    );
}

#[test]
fn zoom_is_deterministic_and_clamped() {
    let plot = plot_rect(800.0, 500.0);
    let count = 300usize;
    let mut first = View::default();
    let mut second = View::default();
    for _ in 0..25 {
        first.zoom(-120.0, 400.0, &plot, count);
        second.zoom(-120.0, 400.0, &plot, count);
    }
    assert_eq!(first, second);
    assert!(first.spacing(&plot, count) <= MAX_BAR_SPACING);
    for _ in 0..80 {
        first.zoom(240.0, 400.0, &plot, count);
    }
    assert!(first.spacing(&plot, count) >= MIN_BAR_SPACING);
    let viewport = first.viewport(&plot, count);
    let max_scroll = plot.width() / viewport.bar_spacing;
    assert!(viewport.scroll_bars >= -(count as f64 - 1.0) - 1e-9);
    assert!(viewport.scroll_bars <= max_scroll + 1e-9);
}

#[test]
fn pan_moves_content_by_exactly_the_drag_distance() {
    let plot = plot_rect(900.0, 500.0);
    let count = 120usize;
    let mut view = View::default();
    view.bar_spacing = Some(8.0);
    view.scroll_bars = Some(5.0);
    let before = view.viewport(&plot, count);
    let x_before = before.x_for_index(80.0);
    assert!(view.pan(-180.0, &plot, count));
    let after = view.viewport(&plot, count);
    let x_after = after.x_for_index(80.0);
    assert_rel(x_after, x_before - 180.0, 1e-9 * 1000.0, "드래그 이동");
    assert_rel(
        after.scroll_bars,
        before.scroll_bars + 180.0 / before.bar_spacing,
        1e-9 * 1000.0,
        "드래그 스크롤",
    );
}

#[test]
fn pan_and_zoom_can_be_reversed() {
    let plot = plot_rect(900.0, 500.0);
    let count = 120usize;
    let mut view = View::default();
    view.bar_spacing = Some(8.0);
    view.scroll_bars = Some(5.0);
    let original = view.clone();
    assert!(view.pan(70.0, &plot, count));
    assert!(view.pan(-70.0, &plot, count));
    assert_rel(
        view.spacing(&plot, count),
        original.spacing(&plot, count),
        1e-12,
        "왕복 후 배율",
    );
    assert_rel(
        view.scroll(&plot),
        original.scroll(&plot),
        1e-9 * 1000.0,
        "왕복 후 스크롤",
    );
}

#[test]
fn reset_restores_automatic_fit() {
    let plot = plot_rect(900.0, 500.0);
    let count = 120usize;
    let mut view = View::default();
    view.bar_spacing = Some(30.0);
    view.scroll_bars = Some(10.0);
    view.crosshair = Some(chart_renderer::CrosshairPoint { x: 100.0, y: 200.0 });
    view.reset();
    assert_eq!(view.bar_spacing, None);
    assert_eq!(view.scroll_bars, None);
    assert_eq!(view.crosshair, None);
    assert_eq!(
        view.spacing(&plot, count),
        chart_renderer::fit_spacing(plot, count)
    );
    assert_eq!(view.scroll(&plot), DEFAULT_SCROLL_BARS);
}

#[test]
fn view_json_round_trips_and_rejects_wrong_types() {
    let mut view = View::default();
    view.bar_spacing = Some(12.5);
    view.scroll_bars = Some(-3.0);
    view.selected_time = Some(chart_renderer::TimeValue::Text("2024-01-02".to_owned()));
    view.crosshair = Some(chart_renderer::CrosshairPoint { x: 12.0, y: 34.5 });
    view.show_marks = false;
    view.mark_strategy = "F".to_owned();
    view.show_lines = false;
    view.price_min = Some(90.0);
    view.price_max = Some(110.0);
    let text = view.to_json().to_string();
    let parsed = View::from_json_str(&text).expect("view JSON");
    assert_eq!(view, parsed);
    assert!(View::from_json_str("{}").is_ok());
    assert!(View::from_json_str("").is_ok());
    assert!(View::from_json_str("null").is_err());
    assert!(View::from_json_str(r#"{"barSpacing":"10"}"#).is_err());
    assert!(View::from_json_str(r#"{"showMarks":1}"#).is_err());
    assert!(View::from_json_str(r#"{"crosshair":{"x":1}}"#).is_err());
    assert!(View::from_json_str(r#"{"markStrategy":4}"#).is_err());
}

#[test]
fn empty_frame_interaction_is_safe() {
    let plot = plot_rect(800.0, 500.0);
    let mut view = View::default();
    assert!(!view.zoom(-120.0, 100.0, &plot, 0));
    assert!(!view.pan(50.0, &plot, 0));
    view.normalize(&plot, 0);
    assert!(view.viewport(&plot, 0).bar_spacing >= MIN_BAR_SPACING);
}
