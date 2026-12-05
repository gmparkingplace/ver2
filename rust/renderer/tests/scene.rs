//! 장면(scene) 계산 시험: 캔들 픽셀 위치·축·선·마커·크로스헤어·결정성.

mod common;

use chart_renderer::frame::{Candle, Side, TimeValue};
use chart_renderer::geom::plot_rect;
use chart_renderer::scene::theme;
use chart_renderer::view::View;
use chart_renderer::{build_scene, Line, Scene};

fn view_with_spacing(spacing: f64, scroll: f64) -> View {
    let mut view = View::default();
    view.bar_spacing = Some(spacing);
    view.scroll_bars = Some(scroll);
    view
}

fn render_scene(width: f64, height: f64, frame: &chart_renderer::Frame, view: &View) -> Scene {
    build_scene(frame, view, width, height, 1.0, common::measure_fixed)
}

#[test]
fn scene_is_deterministic_for_the_same_input() {
    let frame = common::daily_frame(120, 100.0);
    let view = View::default();
    let first = render_scene(1280.0, 720.0, &frame, &view)
        .to_json()
        .to_string();
    let second = render_scene(1280.0, 720.0, &frame, &view)
        .to_json()
        .to_string();
    assert_eq!(first, second);
    let parsed: serde_json::Value = serde_json::from_str(&first).expect("장면 JSON");
    assert_eq!(parsed["candleCount"], 120);
    assert_eq!(parsed["visible"]["count"], 120);
    assert_eq!(parsed["empty"], false);
}

#[test]
fn default_view_fits_all_bars_and_places_each_body_at_its_x() {
    let frame = common::daily_frame(120, 100.0);
    let view = View::default();
    let scene = render_scene(1280.0, 720.0, &frame, &view);
    let plot = plot_rect(1280.0, 720.0);
    let viewport = view.viewport(&plot, frame.candles.len());
    assert_eq!(scene.candles.len(), 120);
    assert_eq!(scene.visible.count, 120);
    for shape in &scene.candles {
        assert_eq!(shape.x_center, viewport.x_for_index(shape.index as f64));
        assert!(shape.body.x0 >= plot.left - 2.0 && shape.body.x1 <= plot.right + 2.0);
        assert!(shape.body.y0 >= plot.top - 2.0 && shape.body.y1 <= plot.bottom + 2.0);
        assert!(shape.body.width() >= 1.0);
        assert_eq!(shape.body.width(), shape.body.x1 - shape.body.x0);
        assert_eq!(shape.wick.width(), 1.0);
        assert_eq!(
            shape.up,
            !matches!(frame.candles[shape.index].ohlc.as_ref(), Some(ohlc) if ohlc.close < ohlc.open)
        );
    }
    let json = scene.to_json();
    let candles = json["candles"].as_array().unwrap();
    assert_eq!(candles.len(), 120);
    assert!(json["priceTicks"].as_array().unwrap().len() >= 2);
    assert!(!json["timeLabels"].as_array().unwrap().is_empty());
}

#[test]
fn price_scale_autoscales_visible_bars_and_manual_range_is_exact() {
    let frame = common::daily_frame(40, 100.0);
    let mut view = view_with_spacing(10.0, 2.0);
    let scene = render_scene(900.0, 500.0, &frame, &view);
    assert!(scene.price_min < scene.price_max);
    let visible = scene.visible;
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for candle in &frame.candles[visible.first..=visible.last] {
        let ohlc = candle.ohlc.as_ref().unwrap();
        low = low.min(ohlc.low);
        high = high.max(ohlc.high);
    }
    assert!(scene.price_min < low && scene.price_max > high);

    view.price_min = Some(95.0);
    view.price_max = Some(105.0);
    let manual = render_scene(900.0, 500.0, &frame, &view);
    assert_eq!(manual.price_min, 95.0);
    assert_eq!(manual.price_max, 105.0);
}

#[test]
fn empty_and_partial_frames_render_deterministically() {
    let empty = common::daily_frame(0, 100.0);
    let view = View::default();
    let scene = render_scene(800.0, 600.0, &empty, &view);
    assert!(scene.empty);
    assert!(scene.candles.is_empty());
    assert!(scene.crosshair.is_none());
    assert!(scene.price_min.is_finite() && scene.price_max.is_finite());
    assert_eq!(
        scene.to_json().to_string(),
        render_scene(800.0, 600.0, &empty, &view)
            .to_json()
            .to_string()
    );

    let mut partial = common::daily_frame(10, 100.0);
    partial.candles[3] = Candle::empty();
    partial.candles[7] = Candle::empty();
    let scene = render_scene(800.0, 600.0, &partial, &view);
    assert!(!scene.empty);
    assert_eq!(scene.candles.len(), 8);
    assert_eq!(scene.skipped_candles, 2);
    let indices: Vec<usize> = scene.candles.iter().map(|shape| shape.index).collect();
    assert_eq!(indices, vec![0, 1, 2, 4, 5, 6, 8, 9]);
}

#[test]
fn zoom_levels_change_visible_count_deterministically() {
    let frame = common::daily_frame(200, 100.0);
    for &spacing in &[2.0, 4.0, 8.0, 16.0, 32.0] {
        let view = view_with_spacing(spacing, 2.0);
        let first = render_scene(1000.0, 600.0, &frame, &view);
        let second = render_scene(1000.0, 600.0, &frame, &view);
        assert_eq!(first.visible.count, second.visible.count);
        assert_eq!(first.candles.len(), first.visible.count);
        assert!(first.visible.count >= 1);
    }
    let counts: Vec<usize> = [2.0, 4.0, 8.0, 16.0, 32.0]
        .iter()
        .map(|spacing| {
            render_scene(1000.0, 600.0, &frame, &view_with_spacing(*spacing, 2.0))
                .visible
                .count
        })
        .collect();
    for pair in counts.windows(2) {
        assert!(
            pair[1] <= pair[0],
            "확대하면 보이는 봉 수가 늘지 않는다: {counts:?}"
        );
    }
}

#[test]
fn lines_are_placed_only_at_visible_bars() {
    let mut frame = common::daily_frame(60, 100.0);
    let points: Vec<(TimeValue, f64)> = frame
        .candles
        .iter()
        .enumerate()
        .map(|(index, candle)| (candle.time.clone().unwrap(), 100.0 + index as f64 * 0.1))
        .collect();
    frame.lines.push(Line {
        key: "sma20".to_owned(),
        color: None,
        points,
    });
    let view = view_with_spacing(8.0, 2.0);
    let scene = render_scene(900.0, 500.0, &frame, &view);
    assert_eq!(scene.lines.len(), 1);
    assert_eq!(scene.lines[0].color, theme::line_color("sma20"));
    assert_eq!(scene.lines[0].skipped_points, 0);
    let points: usize = scene.lines[0].segments.iter().map(Vec::len).sum();
    assert!(points > 0);
    for segment in &scene.lines[0].segments {
        for point in segment {
            assert!(point.x >= scene.plot.left - 8.0 && point.x <= scene.plot.right + 8.0);
            assert!(point.y.is_finite());
        }
    }

    let mut hidden = view.clone();
    hidden.show_lines = false;
    assert!(render_scene(900.0, 500.0, &frame, &hidden).lines.is_empty());
}

#[test]
fn markers_respect_collision_priority_and_tentative_prefix() {
    let mut frame = common::daily_frame(20, 100.0);
    let time10 = frame.candles[10].time.clone().unwrap();
    let time11 = frame.candles[11].time.clone().unwrap();
    let time19 = frame.candles[19].time.clone().unwrap();
    let mut marks = Vec::new();
    let mut entry = common::mark("", Side::Entry);
    entry.time = time10.clone();
    marks.push(entry);
    let mut entry = common::mark("", Side::Entry);
    entry.time = time11.clone();
    marks.push(entry);
    let mut exit = common::mark("", Side::Exit);
    exit.time = time19.clone();
    marks.push(exit);
    frame.marks.insert("A".to_owned(), marks);
    let view = view_with_spacing(8.0, 2.0);
    let plot = plot_rect(900.0, 500.0);
    let viewport = view.viewport(&plot, frame.candles.len());

    // 선택 시각이 없으면(기본 최신 봉) 앞쪽 두 진입 표식은 같은 lane 충돌로 하나만 남는다.
    let scene = render_scene(900.0, 500.0, &frame, &view);
    let layout = scene.markers.as_ref().expect("마커 배치");
    assert_eq!(layout.candidate_count, 3);
    let kept: Vec<f64> = layout.markers.iter().map(|marker| marker.x).collect();
    assert_eq!(kept.len(), 2, "겹친 표식 하나가 빠진다: {kept:?}");
    assert!(kept.contains(&viewport.x_for_index(10.0)));
    assert!(kept.contains(&viewport.x_for_index(19.0)));

    // 선택 시각을 11번 봉으로 두면 우선순위가 높아 11번이 남는다.
    let mut selected = view.clone();
    selected.selected_time = Some(time11.clone());
    let scene = render_scene(900.0, 500.0, &frame, &selected);
    let layout = scene.markers.as_ref().expect("마커 배치");
    let kept: Vec<f64> = layout.markers.iter().map(|marker| marker.x).collect();
    assert!(
        kept.contains(&viewport.x_for_index(11.0)),
        "선택 봉 표식: {kept:?}"
    );
    assert!(!kept.contains(&viewport.x_for_index(10.0)));

    // 미확정 프레임의 마지막 봉 표식에는 "잠정 " 접두가 붙는다.
    // 오른쪽 경계에서 문자 상자가 잘리지 않도록 오른쪽 여백을 넉넉히 둔다.
    frame.confirmed = Some(false);
    let tentative_view = view_with_spacing(8.0, 8.0);
    let scene = render_scene(900.0, 500.0, &frame, &tentative_view);
    let tentative_plot = plot_rect(900.0, 500.0);
    let tentative_viewport = tentative_view.viewport(&tentative_plot, frame.candles.len());
    let layout = scene.markers.as_ref().expect("마커 배치");
    let last = layout
        .markers
        .iter()
        .find(|marker| marker.x == tentative_viewport.x_for_index(19.0))
        .expect("마지막 표식");
    assert!(last.text.starts_with("잠정 "), "text={}", last.text);
}

#[test]
fn markers_hidden_when_disabled() {
    let mut frame = common::daily_frame(20, 100.0);
    let mut exit = common::mark("", Side::Exit);
    exit.time = frame.candles[19].time.clone().unwrap();
    frame.marks.insert("A".to_owned(), vec![exit]);
    let mut view = view_with_spacing(8.0, 2.0);
    view.show_marks = false;
    assert!(render_scene(900.0, 500.0, &frame, &view).markers.is_none());
}

#[test]
fn crosshair_maps_pixel_to_price_and_time() {
    let frame = common::daily_frame(120, 100.0);
    let mut view = View::default();
    let plot = plot_rect(1280.0, 720.0);
    view.crosshair = Some(chart_renderer::CrosshairPoint { x: 400.0, y: 300.0 });
    let scene = render_scene(1280.0, 720.0, &frame, &view);
    let crosshair = scene.crosshair.expect("크로스헤어");
    assert_eq!(crosshair.x, 400.0);
    assert_eq!(crosshair.y, 300.0);
    assert!(crosshair.price.is_finite());
    assert!(!crosshair.price_label.is_empty());
    assert!(!crosshair.time_label.is_empty());
    assert!(crosshair.index < frame.candles.len());
    let viewport = view.viewport(&plot, frame.candles.len());
    let expected_index = viewport.index_for_x(400.0).round() as usize;
    assert_eq!(crosshair.index, expected_index);

    // 플롯 밖 좌표는 플롯 경계로 제한한다.
    view.crosshair = Some(chart_renderer::CrosshairPoint {
        x: -100.0,
        y: 5000.0,
    });
    let scene = render_scene(1280.0, 720.0, &frame, &view);
    let crosshair = scene.crosshair.expect("크로스헤어");
    assert_eq!(crosshair.x, scene.plot.left);
    assert_eq!(crosshair.y, scene.plot.bottom);
}

#[test]
fn invalid_scene_inputs_do_not_panic() {
    let frame = common::daily_frame(5, 100.0);
    for (width, height) in [(0.0, 0.0), (1.0, 1.0), (f64::NAN, 300.0), (400.0, f64::NAN)] {
        let view = View::default();
        let scene = build_scene(&frame, &view, width, height, 1.0, common::measure_fixed);
        assert!(scene.to_json().is_object());
        assert!(scene.plot.width().is_finite() && scene.plot.height().is_finite());
    }
}

#[test]
fn volume_pane_bars_follow_volume_scale() {
    let mut frame = common::daily_frame(120, 100.0);
    for (index, candle) in frame.candles.iter_mut().enumerate() {
        if let Some(ohlc) = candle.ohlc.as_mut() {
            ohlc.volume = Some(1_000.0 + index as f64 * 100.0);
        }
    }
    let view = View::default();
    let scene = render_scene(1280.0, 720.0, &frame, &view);
    assert!(scene.has_volume, "거래량 자료가 있으면 pane을 만든다");
    assert!(scene.volume_plot.height() > 0.0);
    assert_eq!(scene.volume_bars.len(), scene.visible.count);
    for bar in &scene.volume_bars {
        assert!(bar.x1 > bar.x0);
        assert!(bar.y1 > bar.y0);
        assert_eq!(bar.y1, scene.volume_plot.bottom);
        assert!(bar.y0 >= scene.volume_plot.top - 1.0);
    }
    // 뒤쪽(최신) 봉의 거래량이 더 크므로 y0가 더 위(작은 값)에 있다.
    let first = &scene.volume_bars[0];
    let last = &scene.volume_bars[scene.volume_bars.len() - 1];
    assert!(
        last.y0 < first.y0,
        "거래량이 크면 막대가 길어야 한다: {first:?} {last:?}"
    );

    let json = scene.to_json();
    assert_eq!(json["hasVolume"], true);
    assert!(json["volumeBars"].as_array().unwrap().len() == scene.visible.count);
}

#[test]
fn volume_pane_is_omitted_without_volume_or_height() {
    let mut frame = common::daily_frame(40, 100.0);
    for candle in frame.candles.iter_mut() {
        if let Some(ohlc) = candle.ohlc.as_mut() {
            ohlc.volume = None;
        }
    }
    let view = View::default();
    let scene = render_scene(900.0, 600.0, &frame, &view);
    assert!(!scene.has_volume);
    assert!(scene.volume_bars.is_empty());
    assert_eq!(scene.volume_plot.height(), 0.0);

    let mut frame = common::daily_frame(40, 100.0);
    for (index, candle) in frame.candles.iter_mut().enumerate() {
        if let Some(ohlc) = candle.ohlc.as_mut() {
            ohlc.volume = Some(100.0 + index as f64);
        }
    }
    let small = render_scene(900.0, 150.0, &frame, &view);
    assert!(small.has_volume, "자료는 있지만 높이 때문에 pane만 생략");
    assert_eq!(
        small.volume_bars.len(),
        0,
        "높이가 모자라면 거래량을 그리지 않는다"
    );
    assert_eq!(small.volume_plot.height(), 0.0);
}

#[test]
fn selection_emphasis_defaults_to_latest_bar() {
    let frame = common::daily_frame(120, 100.0);
    let view = View::default();
    let scene = render_scene(1280.0, 720.0, &frame, &view);
    let selection = scene.selection.as_ref().expect("선택 강조");
    assert_eq!(selection.index, 119);
    let plot = plot_rect(1280.0, 720.0);
    let viewport = view.viewport(&plot, frame.candles.len());
    assert_eq!(selection.x, viewport.x_for_index(119.0));
    assert!(scene.to_json()["selection"]["index"] == 119);

    let mut selected = view.clone();
    selected.selected_time = frame.candles[50].time.clone();
    let scene = render_scene(1280.0, 720.0, &frame, &selected);
    assert_eq!(scene.selection.as_ref().expect("선택").index, 50);
}

#[test]
fn tentative_flag_and_hover_readout_are_exposed() {
    let mut frame = common::daily_frame(30, 100.0);
    frame.confirmed = Some(false);
    let mut view = View::default();
    view.crosshair = Some(chart_renderer::CrosshairPoint { x: 400.0, y: 300.0 });
    let scene = render_scene(900.0, 600.0, &frame, &view);
    assert!(scene.tentative);
    let json = scene.to_json();
    assert_eq!(json["tentative"], true);
    let crosshair = scene.crosshair.expect("크로스헤어");
    assert!(crosshair.readout.contains("시각"));
    assert!(crosshair.readout.contains("가격"));
    assert_eq!(json["crosshair"]["readout"], crosshair.readout);
}
