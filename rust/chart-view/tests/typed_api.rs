//! Independent tests of the typed API. These do not load the recorded cases:
//! they exercise the calendar rules, frame selection, layout, and interaction
//! state machine directly.

use chart_view::frame::{Candle, Frame};
use chart_view::interaction::{ChartInteraction, Effect, LogicalRange};
use chart_view::layout::{arrange, LayoutError, Marker};
use chart_view::time::{
    bar_date_val, parse_local_date_string, set_month_local, BarTime, TimeError, TimeZone,
};
use chart_view::{
    bidx_of, dispatch_json, dispatch_value, obs_transitions, pick_obs_labels, range_start_idx,
    select_frame, valid_frame,
};
use serde_json::{json, Value};

fn text(value: &str) -> BarTime {
    BarTime::Text(value.to_string())
}
fn number(value: f64) -> BarTime {
    BarTime::Number(value)
}
fn candle(value: BarTime) -> Candle {
    Candle { time: value }
}
fn ms_of(zone: TimeZone, value: &str) -> i64 {
    bar_date_val(zone, &text(value)).unwrap().unwrap()
}

#[test]
fn unknown_time_zone_is_an_error_not_a_default() {
    assert_eq!(
        TimeZone::parse("KST"),
        Err(TimeError::UnsupportedZone("KST".to_string()))
    );
    assert_eq!(
        TimeZone::parse("America/Chicago"),
        Err(TimeError::UnsupportedZone("America/Chicago".to_string()))
    );
}

#[test]
fn local_dates_match_the_original_epochs() {
    assert_eq!(ms_of(TimeZone::Utc, "2026-09-07"), 1_788_739_200_000);
    assert_eq!(ms_of(TimeZone::AsiaSeoul, "2026-09-07"), 1_788_706_800_000);
    assert_eq!(
        ms_of(TimeZone::AmericaNewYork, "2026-09-07"),
        1_788_753_600_000
    );
    // Month-only and overflowing days are V8 forms.
    assert_eq!(
        ms_of(TimeZone::Utc, "2026-09"),
        ms_of(TimeZone::Utc, "2026-09-01")
    );
    assert_eq!(
        ms_of(TimeZone::Utc, "2026-02-30"),
        ms_of(TimeZone::Utc, "2026-03-02")
    );
    assert!(parse_local_date_string("2026-02-32").is_none());
    assert!(parse_local_date_string("2026-13").is_none());
    assert!(parse_local_date_string("2026-9-7").is_none());
    assert!(parse_local_date_string("").is_none());
}

#[test]
fn numeric_bar_dates_keep_zero_and_do_not_depend_on_the_zone() {
    for zone in TimeZone::ALL {
        assert_eq!(bar_date_val(zone, &number(0.0)).unwrap(), Some(0));
        assert_eq!(bar_date_val(zone, &number(-1.0)).unwrap(), Some(-1000));
        assert_eq!(bar_date_val(zone, &number(1.5)).unwrap(), Some(1500));
        assert_eq!(bar_date_val(zone, &number(f64::NAN)).unwrap(), None);
        assert_eq!(bar_date_val(zone, &BarTime::Null).unwrap(), None);
        assert_eq!(bar_date_val(zone, &BarTime::Missing).unwrap(), None);
    }
}

#[test]
fn month_end_overflow_matches_javascript_set_month() {
    let march = ms_of(TimeZone::AsiaSeoul, "2026-03-31");
    let shifted = set_month_local(TimeZone::AsiaSeoul, march, -1).unwrap();
    assert_eq!(shifted, ms_of(TimeZone::AsiaSeoul, "2026-03-03"));

    let leap = ms_of(TimeZone::Utc, "2024-03-31");
    assert_eq!(
        set_month_local(TimeZone::Utc, leap, -1).unwrap(),
        ms_of(TimeZone::Utc, "2024-03-02")
    );

    let may = ms_of(TimeZone::Utc, "2026-05-31");
    assert_eq!(
        set_month_local(TimeZone::Utc, may, -1).unwrap(),
        ms_of(TimeZone::Utc, "2026-05-01")
    );
}

#[test]
fn new_york_gap_and_fold_survive_set_month() {
    let april = ms_of(TimeZone::AmericaNewYork, "2026-04-08") + 2 * 3_600_000 + 30 * 60_000;
    let start = set_month_local(TimeZone::AmericaNewYork, april, -1).unwrap();
    // 2026-03-08 02:30 does not exist; JavaScript lands on 03:30 EDT.
    assert_eq!(
        start,
        ms_of(TimeZone::AmericaNewYork, "2026-03-08") + 2 * 3_600_000 + 30 * 60_000
    );

    let december = ms_of(TimeZone::AmericaNewYork, "2026-12-01") + 3_600_000 + 30 * 60_000;
    let fold = set_month_local(TimeZone::AmericaNewYork, december, -1).unwrap();
    // 2026-11-01 01:30 is ambiguous; the earlier (EDT) instant wins.
    assert_eq!(
        fold,
        ms_of(TimeZone::AmericaNewYork, "2026-11-01") + 3_600_000 + 30 * 60_000
    );
}

#[test]
fn unsupported_local_years_are_explicit_errors() {
    let error = bar_date_val(TimeZone::AmericaNewYork, &text("1900-01-01")).unwrap_err();
    assert!(matches!(error, TimeError::UnsupportedYear { .. }));
    let error = set_month_local(TimeZone::AmericaNewYork, 0, -12 * 100).unwrap_err();
    assert!(matches!(error, TimeError::UnsupportedYear { .. }));
}

#[test]
fn zero_null_and_missing_stay_distinct() {
    assert!(!BarTime::Missing.is_truthy());
    assert!(!BarTime::Null.is_truthy());
    assert!(!number(0.0).is_truthy());
    assert!(!text("").is_truthy());
    assert!(BarTime::Missing.strict_eq(&BarTime::Missing));
    assert!(!BarTime::Missing.strict_eq(&BarTime::Null));
    assert!(number(0.0).strict_eq(&number(-0.0)));
    assert!(!number(f64::NAN).strict_eq(&number(f64::NAN)));
    assert!(!number(0.0).strict_eq(&text("0")));
}

#[test]
fn valid_frame_matches_the_original_truthiness() {
    let good = Frame {
        symbol: Some("A".to_string()),
        candles: vec![candle(text("2026-01-01"))],
        ..Frame::default()
    };
    assert!(valid_frame(&good));
    let empty = Frame {
        symbol: Some("A".to_string()),
        ..Frame::default()
    };
    assert!(!valid_frame(&empty));
    let wrong_symbol = Frame {
        symbol: None,
        candles: vec![candle(text("2026-01-01"))],
        ..Frame::default()
    };
    assert!(!valid_frame(&wrong_symbol));
}

#[test]
fn frame_selection_never_falls_back_to_daily() {
    let daily = Frame {
        symbol: Some("A".to_string()),
        candles: vec![candle(text("2026-01-01"))],
        tf: Some("D".to_string()),
        ..Frame::default()
    };
    assert_eq!(
        select_frame(Some(&daily), "W", None).map(|(_, source)| source),
        None
    );
    assert_eq!(
        select_frame(Some(&daily), "M", None).map(|(_, source)| source),
        None
    );
    assert_eq!(
        select_frame(Some(&daily), "D", None).map(|(_, source)| source),
        Some(chart_view::FrameSource::Root)
    );
    let h4 = Frame {
        symbol: Some("A".to_string()),
        tf: Some("H4".to_string()),
        candles: vec![candle(number(1.0))],
        ..Frame::default()
    };
    let payload = Frame {
        symbol: Some("A".to_string()),
        h4: Some(Box::new(h4)),
        ..Frame::default()
    };
    assert_eq!(
        select_frame(Some(&payload), "H4", None)
            .map(|(frame, source)| { (frame.tf.as_deref(), source) }),
        Some((Some("H4"), chart_view::FrameSource::H4))
    );
    let intraday = Frame {
        symbol: Some("A".to_string()),
        tf: Some("M5".to_string()),
        candles: vec![candle(number(5.0))],
        ..Frame::default()
    };
    assert_eq!(
        select_frame(Some(&payload), "M5", Some(&intraday)).map(|(_, source)| source),
        Some(chart_view::FrameSource::Intraday)
    );
    assert_eq!(
        select_frame(Some(&payload), "M15", None).map(|(_, source)| source),
        None
    );
}

#[test]
fn latest_time_and_bidx_keep_types() {
    let frame = Frame {
        candles: vec![
            candle(number(0.0)),
            candle(text("0")),
            candle(BarTime::Missing),
        ],
        ..Frame::default()
    };
    assert_eq!(frame.latest_time(), BarTime::Missing);
    assert_eq!(bidx_of(&frame, &number(0.0)), 0);
    assert_eq!(bidx_of(&frame, &text("0")), 1);
    assert_eq!(bidx_of(&frame, &BarTime::Missing), 2);
    assert_eq!(bidx_of(&frame, &number(1.0)), -1);
}

#[test]
fn range_preset_uses_local_calendar_and_reports_invalid_dates() {
    let frame = Frame {
        candles: vec![
            candle(BarTime::Null),
            candle(text("2026-02-28")),
            candle(text("2026-03-03")),
            candle(text("2026-03-31")),
        ],
        ..Frame::default()
    };
    let result = range_start_idx(TimeZone::AsiaSeoul, &frame, Some("1M")).unwrap();
    assert_eq!(result.index, 2);
    assert!(!result.invalid_latest);
    assert_eq!(result.invalid_candle_times, 1);
}

#[test]
fn observation_sampling_is_independent_of_viewport_and_selection() {
    let noisy: Vec<Value> = (0..200)
        .map(|i| json!({"statusId": if i % 2 == 0 { "breaklow" } else { "watch" }}))
        .collect();
    let fixed = pick_obs_labels(&noisy, None);
    assert_eq!(fixed.len(), 17);
    assert!(fixed.windows(2).all(|pair| pair[1].i - pair[0].i >= 12));
    let selected = pick_obs_labels(&noisy, Some(197));
    assert_eq!(
        selected
            .iter()
            .filter(|point| point.i != 197)
            .map(|point| point.i)
            .collect::<Vec<_>>(),
        fixed.iter().map(|point| point.i).collect::<Vec<_>>()
    );
    assert!(
        selected
            .iter()
            .find(|point| point.i == 197)
            .unwrap()
            .show_text
    );
    let skipped = obs_transitions(&[
        json!({"statusId": ""}),
        json!({"statusId": 0}),
        json!({"statusId": false}),
        json!({"statusId": "ok"}),
        json!({"statusId": 0}),
        json!({"statusId": "ok"}),
    ]);
    assert_eq!(
        skipped.iter().map(|point| point.i).collect::<Vec<_>>(),
        vec![3]
    );
}

fn marker(time: BarTime, position: &str, shape: &str, text: &str) -> Marker {
    let mut marker = Marker::new(time);
    marker.position = text_value(position);
    marker.shape = Some(json!(shape));
    marker.text = Some(text.to_string());
    marker
}

fn text_value(value: &str) -> BarTime {
    if value.is_empty() {
        BarTime::Missing
    } else {
        text(value)
    }
}

#[test]
fn layout_keeps_priority_selected_and_sorted_markers() {
    let markers: Vec<Marker> = (0..30)
        .map(|i| {
            marker(
                number(i as f64),
                "belowBar",
                if i % 3 == 0 { "arrowUp" } else { "circle" },
                "F 진입 조건",
            )
        })
        .collect();
    let coordinates: Vec<Option<f64>> = (0..30).map(|i| Some(i as f64 * 24.0 + 10.0)).collect();
    let original = markers.clone();
    let result = arrange(&markers, 800.0, Some(&number(12.0)), &coordinates, |text| {
        text.len() as f64 * 10.0
    })
    .unwrap();
    assert_eq!(markers, original);
    assert!(result.markers.iter().any(|item| item.time == number(12.0)));
    let mut times = result
        .markers
        .iter()
        .map(|item| match item.time {
            BarTime::Number(n) => n as i64,
            _ => -1,
        })
        .collect::<Vec<_>>();
    let sorted = {
        let mut copy = times.clone();
        copy.sort_unstable();
        copy
    };
    assert_eq!(times, sorted);
    times.clear();
    for icon in &result.icons {
        assert!(icon.x >= 8.0 && icon.x <= 792.0);
    }
    for window in result.icons.windows(2) {
        if window[0].lane.strict_eq(&window[1].lane) {
            assert!((window[0].x - window[1].x).abs() >= 18.0);
        }
    }
}

#[test]
fn layout_missing_selected_time_matches_undefined() {
    let mut first = Marker::new(BarTime::Missing);
    first.position = text_value("belowBar");
    first.shape = Some(json!("circle"));
    let mut second = Marker::new(number(1.0));
    second.position = text_value("belowBar");
    second.shape = Some(json!("arrowUp"));
    let markers = vec![first, second];
    let coordinates = vec![Some(100.0), Some(100.0)];
    let result = arrange(&markers, 300.0, None, &coordinates, |_| 0.0).unwrap();
    assert_eq!(result.markers.len(), 1);
    assert_eq!(result.markers[0].time, BarTime::Missing);
}

#[test]
fn layout_rejects_non_finite_widths_and_measurements() {
    let markers = vec![marker(number(1.0), "belowBar", "circle", "text")];
    let coordinates = vec![Some(100.0)];
    assert!(
        arrange(&markers, f64::NAN, Some(&number(1.0)), &coordinates, |_| {
            10.0
        })
        .unwrap()
        .markers
        .is_empty()
    );
    let error = arrange(&markers, 300.0, Some(&number(1.0)), &coordinates, |_| {
        f64::NAN
    })
    .unwrap_err();
    assert!(matches!(error, LayoutError::NonFiniteMeasurement(_)));
}

#[test]
fn layout_text_box_edges_match_the_fixture() {
    let markers = vec![marker(number(1.0), "belowBar", "circle", "edge")];
    let coordinates = vec![Some(100.0)];
    let fits = arrange(&markers, 200.0, Some(&number(1.0)), &coordinates, |_| 180.0).unwrap();
    assert_eq!(fits.boxes.len(), 1);
    let clipped = arrange(&markers, 200.0, Some(&number(1.0)), &coordinates, |_| 181.0).unwrap();
    assert!(clipped.boxes.is_empty());
}

#[test]
fn layout_lane_collision_threshold_is_eighteen_pixels() {
    let mut first = marker(number(1.0), "belowBar", "circle", "");
    first.text = None;
    let second = marker(number(2.0), "belowBar", "circle", "");
    let at_17_999 = arrange(
        &[first.clone(), second.clone()],
        500.0,
        None,
        &[Some(100.0), Some(117.999)],
        |_| 0.0,
    )
    .unwrap();
    assert_eq!(at_17_999.icons.len(), 1);
    let at_18 = arrange(
        &[first, second],
        500.0,
        None,
        &[Some(100.0), Some(118.0)],
        |_| 0.0,
    )
    .unwrap();
    assert_eq!(at_18.icons.len(), 2);
}

#[test]
fn interaction_drag_threshold_and_selection() {
    let times = vec![number(1000.0), number(1001.0), number(1002.0)];
    let mut state = ChartInteraction::new("3M");
    state.pointer_down(100.0, 100.0);
    state.pointer_move(103.0, 104.0);
    assert!(!state.dragged());
    assert_eq!(state.click(Some(&times), Some(&number(1001.0))).len(), 1);
    assert_eq!(state.selected_as_of(), &number(1001.0));

    let mut state = ChartInteraction::new("3M");
    state.pointer_down(100.0, 100.0);
    state.pointer_move(103.0, 104.001);
    assert!(state.dragged());
    assert!(state.click(Some(&times), Some(&number(1002.0))).is_empty());
    state.pointer_up();
    assert!(state.dragged());
    state.pointer_down(0.0, 0.0);
    assert!(!state.dragged());
    assert_eq!(state.click(Some(&times), Some(&number(1002.0))).len(), 1);
}

#[test]
fn interaction_hover_is_preview_only() {
    let times = vec![number(1000.0), number(1001.0)];
    let mut state = ChartInteraction::new("3M");
    state.set_selected_as_of(number(1000.0));
    let effects = state.crosshair(Some(&times), Some(&number(1001.0)));
    assert!(matches!(
        effects.as_slice(),
        [Effect::PaintCandleReadout { index: 1, tag, .. }] if tag == "미리보기"
    ));
    assert_eq!(state.selected_as_of(), &number(1000.0));
    assert_eq!(
        state.crosshair(Some(&times), Some(&number(9.0))),
        vec![Effect::PaintSelLine]
    );
    assert_eq!(
        state.crosshair(None, Some(&number(1001.0))),
        vec![Effect::PaintSelLine, Effect::RestoreObsPreview]
    );
}

#[test]
fn interaction_key_clamps_and_enter_clicks_grounds() {
    let times = vec![number(1000.0), number(1001.0), number(1002.0)];
    let mut state = ChartInteraction::new("3M");
    assert_eq!(
        state.key(Some(&times), "ArrowLeft"),
        vec![Effect::RenderAll { reset: false }, Effect::PreventDefault]
    );
    assert_eq!(state.selected_as_of(), &number(1001.0));
    assert_eq!(
        state.key(Some(&times), "ArrowLeft"),
        vec![Effect::RenderAll { reset: false }, Effect::PreventDefault]
    );
    assert_eq!(state.selected_as_of(), &number(1000.0));
    assert_eq!(
        state.key(Some(&times), "Enter"),
        vec![Effect::ClickGrounds, Effect::PreventDefault]
    );
    assert_eq!(state.selected_as_of(), &number(1000.0));
    assert!(state.key(Some(&times), "Escape").is_empty());
    assert!(state.key(Some(&[]), "ArrowLeft").is_empty());
    assert!(state.key(None, "ArrowLeft").is_empty());
}

#[test]
fn interaction_zoom_scales_the_logical_half_width() {
    assert_eq!(
        ChartInteraction::zoom(
            0.7,
            Some(LogicalRange {
                from: 10.0,
                to: 20.0
            })
        ),
        Some(LogicalRange {
            from: 11.5,
            to: 18.5
        })
    );
    assert_eq!(ChartInteraction::zoom(0.7, None), None);
}

#[test]
fn interaction_resize_extends_the_programmatic_guard() {
    let mut state = ChartInteraction::new("3M");
    let effects = state.resize(
        5000.0,
        640.4,
        480.5,
        Some(LogicalRange { from: 3.0, to: 9.0 }),
    );
    assert_eq!(state.prog_until(), 5300.0);
    assert_eq!(
        effects,
        vec![
            Effect::ApplyOptions {
                options: chart_view::ChartOptions {
                    width: 640.4,
                    height: 481.0
                }
            },
            Effect::SetLogicalRange {
                range: LogicalRange { from: 3.0, to: 9.0 }
            },
            Effect::ScheduleMarkers,
        ]
    );
}

#[test]
fn interaction_visible_range_guard_and_custom_preset() {
    let mut state = ChartInteraction::new("3M");
    state.set_prog_until(2000.0);
    assert_eq!(
        state.visible_time_range_changed(1999.0, true),
        vec![Effect::RenderMarkers]
    );
    assert_eq!(state.preset(), "3M");
    assert_eq!(
        state.visible_time_range_changed(2000.0, true),
        vec![Effect::PaintPreset, Effect::RenderMarkers]
    );
    assert_eq!(state.preset(), "custom");
    assert_eq!(
        state.visible_time_range_changed(3000.0, true),
        vec![Effect::RenderMarkers]
    );
    assert_eq!(
        state.visible_time_range_changed(3000.0, false),
        vec![Effect::RenderMarkers]
    );
}

#[test]
fn interaction_marker_scheduling_coalesces() {
    let mut state = ChartInteraction::new("3M");
    assert_eq!(
        state.visible_logical_range_changed(),
        vec![Effect::ScheduleMarkers]
    );
    assert!(state.size_changed().is_empty());
    assert_eq!(state.flush_markers(), vec![Effect::RenderMarkers]);
    assert!(state.flush_markers().is_empty());
    assert_eq!(state.size_changed(), vec![Effect::ScheduleMarkers]);
}

#[test]
fn interaction_apply_preset_range_uses_the_shared_preset_index() {
    let times = vec![text("2026-02-28"), text("2026-03-03"), text("2026-03-31")];
    let mut state = ChartInteraction::new("1M");
    let effects = state
        .apply_preset_range(TimeZone::AsiaSeoul, Some(&times), 10_000.0)
        .unwrap();
    assert_eq!(
        effects,
        vec![Effect::SetVisibleTimeRange {
            from: text("2026-03-03"),
            to: text("2026-03-31"),
        }]
    );
    assert_eq!(state.prog_until(), 11_500.0);

    let mut all = ChartInteraction::new("ALL");
    assert_eq!(
        all.apply_preset_range(TimeZone::AsiaSeoul, Some(&times), 0.0)
            .unwrap(),
        vec![Effect::FitContent]
    );
    let mut custom = ChartInteraction::new("custom");
    assert!(custom
        .apply_preset_range(TimeZone::AsiaSeoul, Some(&times), 0.0)
        .unwrap()
        .is_empty());
}

#[test]
fn dispatch_capabilities_and_error_envelopes() {
    let capabilities = dispatch_value(&json!({"op": "capabilities"}));
    assert_eq!(capabilities["ok"], true);
    assert_eq!(capabilities["result"]["protocol"], "chart-view/1");
    assert_eq!(capabilities["result"]["timeZones"][2], "America/New_York");

    let unknown = dispatch_value(&json!({"op": "nope"}));
    assert_eq!(unknown["error"]["code"], "unknown_op");
    let zone = dispatch_value(&json!({
        "op": "barDateVal", "time": "2026-09-07", "timeZone": "KST"
    }));
    assert_eq!(zone["error"]["code"], "unsupported_time_zone");
    let invalid: Value = serde_json::from_str(&dispatch_json("{")).unwrap();
    assert_eq!(invalid["error"]["code"], "invalid_json");
}

#[test]
fn dispatch_keeps_null_and_missing_frame_results() {
    let valid_null = dispatch_value(&json!({"op": "validFrame", "frame": null}));
    assert_eq!(valid_null["result"], Value::Null);
    let valid_missing = dispatch_value(&json!({"op": "validFrame"}));
    assert_eq!(valid_missing["result"], Value::Null);
    let valid_zero = dispatch_value(&json!({"op": "validFrame", "frame": 0}));
    assert_eq!(valid_zero["result"], 0);
    let selected = dispatch_value(&json!({
        "op": "selectFrame",
        "payload": {"symbol": "A", "candles": [{"time": "2026-01-01"}]},
        "tf": "W"
    }));
    assert_eq!(selected["result"], json!({"source": null}));
    let latest = dispatch_value(&json!({
        "op": "latestTime",
        "frame": {"candles": [{"time": 0}, {}]}
    }));
    assert_eq!(latest["result"], Value::Null);
}

#[test]
fn dispatch_layout_requires_measurements() {
    let response = dispatch_value(&json!({
        "op": "arrange",
        "markers": [{"time": 1, "position": "belowBar", "shape": "circle", "text": "x"}],
        "width": 300,
        "selectedTime": 1,
        "coordinates": [100],
        "textWidths": {}
    }));
    assert_eq!(response["error"]["code"], "missing_measurement");
}

#[test]
fn dispatch_interaction_apply_preset_range() {
    let response = dispatch_value(&json!({
        "op": "interaction",
        "frame": {"candles": [
            {"time": "2026-02-28"}, {"time": "2026-03-03"}, {"time": "2026-03-31"}
        ]},
        "initial": {"preset": "1M"},
        "events": [{"type": "applyPresetRange", "now": 1000, "timeZone": "UTC"}]
    }));
    assert_eq!(response["ok"], true);
    let transition = &response["result"]["transitions"][0];
    assert_eq!(transition["effects"][0]["type"], "setVisibleTimeRange");
    assert_eq!(transition["effects"][0]["from"], "2026-03-03");
    assert_eq!(transition["state"]["progUntil"], 2500);
}

#[test]
fn dispatch_interaction_reports_effects_and_state() {
    let response = dispatch_value(&json!({
        "op": "interaction",
        "frame": {"candles": [{"time": 1000}, {"time": 1001}]},
        "initial": {"selectedAsOf": null, "preset": "3M"},
        "events": [
            {"type": "pointerDown", "x": 0, "y": 0},
            {"type": "pointerMove", "x": 3, "y": 4},
            {"type": "pointerUp"},
            {"type": "click", "time": 1001},
            {"type": "key", "key": "ArrowLeft"}
        ]
    }));
    assert_eq!(response["ok"], true);
    let transitions = response["result"]["transitions"].as_array().unwrap();
    assert_eq!(transitions.len(), 5);
    assert_eq!(transitions[3]["effects"][0]["type"], "renderAll");
    assert_eq!(transitions[4]["state"]["selectedAsOf"], 1000);
}
