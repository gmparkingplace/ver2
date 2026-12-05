//! frame.overlays 입력·장면 배치 시험.

mod common;

use serde_json::json;

use chart_renderer::frame::Frame;
use chart_renderer::geom::plot_rect;
use chart_renderer::overlays::{
    parse_overlays, resolve_index, OverlayPoint, OverlayShape, OverlayX, MAX_OVERLAYS,
};
use chart_renderer::scene::{build_scene, PlacedOverlay};
use chart_renderer::view::View;

fn shape(json: serde_json::Value) -> OverlayShape {
    let parsed = parse_overlays(Some(&json!([json]))).expect("overlays 파싱");
    assert_eq!(parsed.skipped, 0, "유효 도형이 skip됨: {parsed:?}");
    assert_eq!(parsed.overlays.len(), 1);
    parsed.overlays[0].shape.clone()
}

fn frame_with(overlays: Vec<serde_json::Value>) -> Frame {
    let mut frame = common::daily_frame(60, 100.0);
    let value = json!({ "overlays": overlays });
    let parsed = parse_overlays(value.get("overlays")).expect("overlays 파싱");
    frame.overlays = parsed.overlays;
    frame.overlays_skipped = parsed.skipped;
    frame
}

fn scene_of(frame: &Frame, view: &View) -> chart_renderer::Scene {
    build_scene(frame, view, 900.0, 500.0, 1.0, common::measure_fixed)
}

#[test]
fn overlay_shapes_parse_with_all_coordinate_forms() {
    let polyline = shape(json!({
        "type": "polyline",
        "points": [
            {"index": 3, "price": 100.0},
            {"time": "2024-01-05", "price": 101.5},
            {"anchorTime": "2024-01-01", "logicalOffset": 7.5, "price": 99.0}
        ],
        "color": "#9cafff"
    }));
    match polyline {
        OverlayShape::Polyline {
            points,
            color,
            width,
            dash,
        } => {
            assert_eq!(points.len(), 3);
            assert_eq!(points[0].x, OverlayX::Index(3.0));
            assert!(matches!(points[1].x, OverlayX::Time(_)));
            assert!(matches!(points[2].x, OverlayX::Anchor { .. }));
            assert_eq!(color, "#9cafff");
            assert_eq!(width, 1.0, "기본 굵기");
            assert!(dash.is_empty(), "기본 실선");
        }
        other => panic!("polyline이 아님: {other:?}"),
    }

    let polygon = shape(json!({
        "type": "polygon",
        "points": [{"index": 1, "price": 100.0}, {"index": 2, "price": 101.0}, {"index": 3, "price": 99.0}],
        "fill": "#38242c",
        "opacity": 0.55,
        "border": "#65404a",
        "width": 2,
        "dash": [6, 4]
    }));
    match polygon {
        OverlayShape::Polygon {
            fill,
            opacity,
            border,
            width,
            dash,
            ..
        } => {
            assert_eq!(fill.as_deref(), Some("#38242c"));
            assert!((opacity - 0.55).abs() < 1e-12);
            assert_eq!(border.as_deref(), Some("#65404a"));
            assert_eq!(width, 2.0);
            assert_eq!(dash, vec![6.0, 4.0]);
        }
        other => panic!("polygon이 아님: {other:?}"),
    }

    let boxed = shape(json!({
        "type": "box", "x1": 10, "y1": 100.0, "x2": 20, "y2": 110.0,
        "fill": "#22324a", "opacity": 0.3, "border": "#75aaff", "width": 1
    }));
    assert!(matches!(
        boxed,
        OverlayShape::Box {
            x1: 10.0,
            y1: 100.0,
            x2: 20.0,
            y2: 110.0,
            ..
        }
    ));

    let segment = shape(json!({
        "type": "segment", "x1": 0, "y1": 100.0, "x2": 30, "y2": 105.0,
        "color": "#f1b65d", "width": 1.5, "dash": [4, 4]
    }));
    assert!(matches!(segment, OverlayShape::Segment { width, .. } if width == 1.5));
}

#[test]
fn invalid_and_degenerate_input_shapes_are_skipped_not_failing() {
    let parsed = parse_overlays(Some(&json!([
        {"type": "polyline", "points": [{"index": 1, "price": 100.0}], "color": "#ff777f"},
        {"type": "polygon", "points": [{"index": 1, "price": 1.0}, {"index": 2, "price": 2.0}], "fill": "#fff"},
        {"type": "box", "x1": 1, "y1": 1, "x2": 2, "y2": 2},
        {"type": "segment", "x1": 1, "y1": 1, "x2": 2, "y2": 2},
        {"type": "unknown", "points": []},
        {"type": "polygon", "points": [{"index": 1, "price": 1.0}, {"index": 2, "price": 2.0}, {"index": 3, "price": 3.0}], "fill": "not-a-color"},
        {"type": "polyline", "points": [{"index": 1, "price": 1.0}, {"index": 2, "price": 2.0}], "color": "#ff777f"},
        42,
        null
    ])))
    .expect("배열이면 오류 없음");
    assert_eq!(parsed.overlays.len(), 1);
    assert_eq!(parsed.skipped, 8);
}

#[test]
fn overlays_must_be_an_array_but_empty_is_fine() {
    assert!(Frame::from_json_str(r#"{"candles":[],"overlays":{}}"#).is_err());
    for text in [
        r#"{"candles":[]}"#,
        r#"{"candles":[],"overlays":null}"#,
        r#"{"candles":[],"overlays":[]}"#,
    ] {
        let frame = Frame::from_json_str(text).expect("프레임");
        assert!(frame.overlays.is_empty());
        assert_eq!(frame.overlays_skipped, 0);
    }
}

#[test]
fn overlay_count_limit_is_enforced() {
    let items: Vec<serde_json::Value> = (0..MAX_OVERLAYS + 5)
        .map(|index| {
            json!({
                "type": "segment", "x1": index as f64, "y1": 1.0,
                "x2": index as f64 + 1.0, "y2": 2.0, "color": "#ff777f"
            })
        })
        .collect();
    let parsed = parse_overlays(Some(&json!(items))).expect("배열");
    assert_eq!(parsed.overlays.len(), MAX_OVERLAYS);
    assert_eq!(parsed.skipped, 5);
}

#[test]
fn scene_places_overlay_pixels_from_index_and_price() {
    let frame = frame_with(vec![json!({
        "type": "polyline",
        "points": [{"index": 3, "price": 102.0}, {"index": 9, "price": 104.0}],
        "color": "#ff777f", "width": 2
    })]);
    let mut view = View::default();
    view.bar_spacing = Some(12.0);
    view.scroll_bars = Some(2.0);
    let scene = scene_of(&frame, &view);
    assert_eq!(scene.overlays.len(), 1);
    assert_eq!(scene.overlays_skipped, 0);
    let plot = scene.plot;
    let viewport = view.viewport(&plot, frame.candles.len());
    let (expected_x0, expected_y0) = (
        viewport.x_for_index(3.0),
        chart_renderer::price_to_y(plot, scene.price_min, scene.price_max, 102.0),
    );
    let (expected_x1, expected_y1) = (
        viewport.x_for_index(9.0),
        chart_renderer::price_to_y(plot, scene.price_min, scene.price_max, 104.0),
    );
    match &scene.overlays[0] {
        PlacedOverlay::Polyline { points, width, .. } => {
            assert_eq!(*width, 2.0);
            assert!((points[0].x - expected_x0).abs() < 1e-9);
            assert!((points[0].y - expected_y0).abs() < 1e-9);
            assert!((points[1].x - expected_x1).abs() < 1e-9);
            assert!((points[1].y - expected_y1).abs() < 1e-9);
        }
        other => panic!("polyline이 아님: {other:?}"),
    }
}

#[test]
fn time_based_points_match_index_points() {
    let frame_indices = frame_with(vec![json!({
        "type": "polyline",
        "points": [{"index": 5, "price": 101.0}, {"index": 15, "price": 103.0}],
        "color": "#ff777f"
    })]);
    let time1 = frame_indices.candles[5].time.clone().unwrap().to_json();
    let time2 = frame_indices.candles[15].time.clone().unwrap().to_json();
    let frame_times = frame_with(vec![json!({
        "type": "polyline",
        "points": [{"time": time1, "price": 101.0}, {"time": time2, "price": 103.0}],
        "color": "#ff777f"
    })]);
    let view = View::default();
    let scene_indices = scene_of(&frame_indices, &view);
    let scene_times = scene_of(&frame_times, &view);
    assert_eq!(scene_indices.overlays, scene_times.overlays);
}

#[test]
fn scene_skips_unknown_times_and_degenerate_shapes() {
    let frame = frame_with(vec![
        json!({
            "type": "polyline",
            "points": [{"time": "2099-01-01", "price": 100.0}, {"index": 2, "price": 100.0}],
            "color": "#ff777f"
        }),
        json!({
            "type": "polygon",
            "points": [{"index": 1, "price": 100.0}, {"index": 2, "price": 100.0}, {"index": 3, "price": 100.0}],
            "fill": "#ff0000"
        }),
        json!({
            "type": "box", "x1": 1, "y1": 100.0, "x2": 1, "y2": 110.0,
            "fill": "#ff0000"
        }),
        json!({
            "type": "segment", "x1": 3, "y1": 100.0, "x2": 3, "y2": 100.0,
            "color": "#ff0000"
        }),
        json!({
            "type": "polyline",
            "points": [{"index": 2, "price": 100.0}, {"index": 2, "price": 100.0}],
            "color": "#ff0000"
        }),
    ]);
    assert_eq!(frame.overlays.len(), 5);
    let scene = scene_of(&frame, &View::default());
    assert!(scene.overlays.is_empty(), "모두 퇴화·미해석으로 skip");
    assert_eq!(scene.overlays_skipped, 5);
    assert_eq!(scene.overlays_total, 5);
    assert_eq!(scene.to_json()["overlaysSkipped"], 5);
}

#[test]
fn overlays_are_deterministic_and_serialize_pixel_geometry() {
    let frame = frame_with(vec![
        json!({
            "type": "polygon",
            "points": [
                {"index": 5, "price": 101.0},
                {"index": 12, "price": 104.0},
                {"index": 8, "price": 99.0}
            ],
            "fill": "#38242c", "opacity": 0.6, "border": "#65404a", "width": 2, "dash": [6, 4]
        }),
        json!({
            "type": "box", "x1": 20, "y1": 100.0, "x2": 30, "y2": 103.0,
            "fill": "#22324a", "opacity": 0.3, "border": "#75aaff"
        }),
    ]);
    let view = View::default();
    let first = scene_of(&frame, &view).to_json().to_string();
    let second = scene_of(&frame, &view).to_json().to_string();
    assert_eq!(first, second);
    let value: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(value["overlaysTotal"], 2);
    assert_eq!(value["overlaysSkipped"], 0);
    let overlays = value["overlays"].as_array().unwrap();
    assert_eq!(overlays[0]["type"], "polygon");
    assert_eq!(overlays[0]["opacity"], 0.6);
    assert_eq!(overlays[0]["dash"], json!([6.0, 4.0]));
    assert_eq!(overlays[0]["points"].as_array().unwrap().len(), 3);
    assert_eq!(overlays[1]["type"], "box");
    assert!(overlays[1]["x0"].as_f64().unwrap() < overlays[1]["x1"].as_f64().unwrap());
    assert!(overlays[1]["y0"].as_f64().unwrap() < overlays[1]["y1"].as_f64().unwrap());
}

#[test]
fn zoom_and_pan_move_overlays_with_data_coordinates() {
    let frame = frame_with(vec![json!({
        "type": "segment", "x1": 10, "y1": 100.0, "x2": 30, "y2": 100.0,
        "color": "#ff777f"
    })]);
    let mut first_view = View::default();
    first_view.bar_spacing = Some(8.0);
    first_view.scroll_bars = Some(2.0);
    first_view.price_min = Some(95.0);
    first_view.price_max = Some(105.0);
    let mut second_view = first_view.clone();
    second_view.bar_spacing = Some(16.0);
    second_view.scroll_bars = Some(-5.0);
    let plot = plot_rect(900.0, 500.0);
    let first = scene_of(&frame, &first_view);
    let second = scene_of(&frame, &second_view);
    let first_viewport = first_view.viewport(&plot, frame.candles.len());
    let second_viewport = second_view.viewport(&plot, frame.candles.len());
    let PlacedOverlay::Segment { from, to, .. } = &first.overlays[0] else {
        panic!("segment");
    };
    let PlacedOverlay::Segment {
        from: second_from,
        to: second_to,
        ..
    } = &second.overlays[0]
    else {
        panic!("segment");
    };
    assert!((from.x - first_viewport.x_for_index(10.0)).abs() < 1e-9);
    assert!((second_from.x - second_viewport.x_for_index(10.0)).abs() < 1e-9);
    assert!((to.x - first_viewport.x_for_index(30.0)).abs() < 1e-9);
    assert!((second_to.x - second_viewport.x_for_index(30.0)).abs() < 1e-9);
    // 같은 가격·같은 수동 가격 범위면 y는 동일하다.
    assert!((from.y - second_from.y).abs() < 1e-9);
    assert!((to.y - second_to.y).abs() < 1e-9);
}

#[test]
fn resolve_index_rules_match_original_projection() {
    let frame = common::daily_frame(20, 100.0);
    let map = frame.last_index_by_time();
    let time = frame.candles[7].time.clone().unwrap();
    assert_eq!(
        resolve_index(&OverlayX::Time(time.clone()), &map, frame.candles.len()),
        Some(7.0)
    );
    assert_eq!(
        resolve_index(
            &OverlayX::Anchor { time, offset: 2.5 },
            &map,
            frame.candles.len()
        ),
        Some(9.5)
    );
    assert_eq!(
        resolve_index(&OverlayX::Index(-4.5), &map, frame.candles.len()),
        Some(-4.5)
    );
    assert_eq!(
        resolve_index(
            &OverlayX::Time(chart_renderer::TimeValue::Text("2099-01-01".to_owned())),
            &map,
            frame.candles.len()
        ),
        None
    );
    assert_eq!(
        resolve_index(&OverlayX::Index(f64::INFINITY), &map, frame.candles.len()),
        None
    );
}

#[test]
fn polygon_hatch_defaults_and_custom_values() {
    let defaults = shape(json!({
        "type": "polygon",
        "points": [{"index": 1, "price": 100.0}, {"index": 2, "price": 101.0}, {"index": 3, "price": 99.0}],
        "fill": "#38242c",
        "hatch": {"color": "#65404a"}
    }));
    match defaults {
        OverlayShape::Polygon {
            hatch: Some(hatch), ..
        } => {
            assert_eq!(hatch.spacing, 20.0);
            assert_eq!(hatch.angle, 45.0);
            assert_eq!(hatch.width, 1.0);
            assert_eq!(hatch.opacity, 1.0);
            assert_eq!(hatch.color, "#65404a");
        }
        other => panic!("hatch 기본값: {other:?}"),
    }
    let custom = shape(json!({
        "type": "polygon",
        "points": [{"index": 1, "price": 100.0}, {"index": 2, "price": 101.0}, {"index": 3, "price": 99.0}],
        "fill": "#38242c",
        "hatch": {"color": "#ffffff", "spacing": 10, "angle": 30, "width": 2.5, "opacity": 0.4}
    }));
    match custom {
        OverlayShape::Polygon {
            hatch: Some(hatch), ..
        } => {
            assert_eq!(hatch.spacing, 10.0);
            assert_eq!(hatch.angle, 30.0);
            assert_eq!(hatch.width, 2.5);
            assert!((hatch.opacity - 0.4).abs() < 1e-12);
        }
        other => panic!("hatch 사용자값: {other:?}"),
    }
    // hatch 색이 잘못되면 hatch만 무시하고 폴리곤은 남는다.
    let invalid = shape(json!({
        "type": "polygon",
        "points": [{"index": 1, "price": 100.0}, {"index": 2, "price": 101.0}, {"index": 3, "price": 99.0}],
        "fill": "#38242c",
        "hatch": {"color": "not-a-color"}
    }));
    assert!(matches!(invalid, OverlayShape::Polygon { hatch: None, .. }));
}

#[test]
fn hatch_segments_are_diagonal_and_spaced() {
    let frame = frame_with(vec![json!({
        "type": "polygon",
        "points": [{"index": 10, "price": 101.0}, {"index": 40, "price": 104.0}, {"index": 25, "price": 100.0}],
        "fill": "#101010",
        "hatch": {"color": "#ffffff", "spacing": 20, "angle": 45, "width": 2}
    })]);
    let view = View::default();
    let scene = scene_of(&frame, &view);
    let PlacedOverlay::Polygon {
        hatch: Some(hatch), ..
    } = &scene.overlays[0]
    else {
        panic!("hatch polygon: {:?}", scene.overlays[0]);
    };
    assert!(!hatch.segments.is_empty());
    // 45도: 각 구간의 방향 벡터는 x,y 성분 크기가 같다.
    for (from, to) in &hatch.segments {
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        assert!(dx.is_finite() && dy.is_finite());
        assert!(
            (dx.abs() - dy.abs()).abs() < 1e-6,
            "45도 방향 아님: {dx} {dy}"
        );
    }
    // 인접 평행선의 법선 방향 거리는 spacing(20px)과 같다.
    let normal = (-45.0_f64.to_radians().sin(), 45.0_f64.to_radians().cos());
    let offsets: Vec<f64> = hatch
        .segments
        .iter()
        .map(|(from, _)| from.x * normal.0 + from.y * normal.1)
        .collect();
    for pair in offsets.windows(2) {
        let delta = (pair[1] - pair[0]).abs();
        assert!((delta - 20.0).abs() < 1e-6, "hatch 간격: {delta}");
    }
    let json = scene.to_json();
    assert_eq!(json["overlays"][0]["hatch"]["spacing"], 20.0);
    assert_eq!(json["overlays"][0]["hatch"]["angle"], 45.0);
    assert!(json["overlays"][0]["hatch"]["segments"].as_u64().unwrap() > 0);
    // 같은 입력 두 번 → 같은 hatch 구간.
    let second = scene_of(&frame, &view);
    assert_eq!(scene.overlays, second.overlays);
}

#[test]
fn hatch_lines_cover_the_polygon_area() {
    let frame = frame_with(vec![json!({
        "type": "polygon",
        "points": [{"index": 5, "price": 101.0}, {"index": 25, "price": 104.0}, {"index": 15, "price": 99.0}],
        "fill": "#101010",
        "hatch": {"color": "#ffffff", "spacing": 20, "angle": 45, "width": 2}
    })]);
    let view = View::default();
    let scene = scene_of(&frame, &view);
    let PlacedOverlay::Polygon {
        points,
        hatch: Some(hatch),
        ..
    } = &scene.overlays[0]
    else {
        panic!("hatch polygon");
    };
    // 폴리곤 중심에서 각 hatch 선까지의 거리에 대해, 간격 20px 안에 최소 한 선이
    // 중심을 지나야 한다(선분이 폴리곤 영역을 실제로 덮는지 확인).
    let centroid = (
        points.iter().map(|point| point.x).sum::<f64>() / points.len() as f64,
        points.iter().map(|point| point.y).sum::<f64>() / points.len() as f64,
    );
    let normal = (-45.0_f64.to_radians().sin(), 45.0_f64.to_radians().cos());
    let center_projection = centroid.0 * normal.0 + centroid.1 * normal.1;
    let minimum_distance = hatch
        .segments
        .iter()
        .map(|(from, _)| {
            let offset = from.x * normal.0 + from.y * normal.1;
            (offset - center_projection).abs()
        })
        .fold(f64::INFINITY, f64::min);
    assert!(
        minimum_distance <= 10.0 + 1e-6,
        "가장 가까운 hatch 선이 폴리곤 중심에서 {minimum_distance}px 떨어짐"
    );
    // 선분이 폴리곤 bbox를 가로지르는지(끝점이 bbox 양쪽에 걸치는지) 확인.
    let min_x = points
        .iter()
        .map(|point| point.x)
        .fold(f64::INFINITY, f64::min);
    let max_x = points
        .iter()
        .map(|point| point.x)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = points
        .iter()
        .map(|point| point.y)
        .fold(f64::INFINITY, f64::min);
    let max_y = points
        .iter()
        .map(|point| point.y)
        .fold(f64::NEG_INFINITY, f64::max);
    let covering = hatch
        .segments
        .iter()
        .filter(|(from, to)| {
            let sx = from.x.min(to.x);
            let ex = from.x.max(to.x);
            let sy = from.y.min(to.y);
            let ey = from.y.max(to.y);
            sx <= max_x && ex >= min_x && sy <= max_y && ey >= min_y
        })
        .count();
    assert!(covering > 0, "bbox를 가로지르는 hatch 선이 없음");
}
