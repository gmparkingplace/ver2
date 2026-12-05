//! JSON dispatch for the WebAssembly loader and the app shell.
//!
//! Every operation is synchronous and returns an envelope:
//!
//! ```json
//! {"ok":true,"result":...}
//! {"ok":false,"error":{"code":"unsupported_time_zone","message":"..."}}
//! ```
//!
//! The JSON shape is documented in `README.md`. Functions/measurements are
//! never evaluated from JSON: coordinates and text widths are passed as data.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::frame::{
    bidx_of, meta_key, obs_transitions, pick_obs_labels, range_start_idx, select_frame,
    valid_frame, Frame,
};
use crate::interaction::{ChartInteraction, Effect, LogicalRange};
use crate::layout::{arrange, LayoutBox, LayoutIcon, LayoutResult, Marker};
use crate::time::{bar_date_val, BarTime, TimeZone};
use crate::{CRATE_NAME, PROTOCOL_VERSION};

pub fn dispatch_json(input: &str) -> String {
    match serde_json::from_str::<Value>(input) {
        Ok(value) => dispatch_value(&value).to_string(),
        Err(parse_error) => error("invalid_json", &parse_error.to_string()).to_string(),
    }
}

fn normalize_numbers(value: &mut Value) {
    match value {
        Value::Number(number) => {
            if let Some(float) = number.as_f64() {
                if float.is_finite()
                    && float.fract() == 0.0
                    && float >= i64::MIN as f64
                    && float <= i64::MAX as f64
                {
                    *value = json!(float as i64);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize_numbers),
        Value::Object(map) => map.values_mut().for_each(normalize_numbers),
        _ => {}
    }
}

fn ok(mut result: Value) -> Value {
    normalize_numbers(&mut result);
    json!({"ok": true, "result": result})
}

fn error(code: &str, message: &str) -> Value {
    json!({"ok": false, "error": {"code": code, "message": message}})
}

fn arg_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a str, Value> {
    obj.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| error("invalid_argument", &format!("`{key}` must be a string")))
}

fn arg_f64(obj: &Map<String, Value>, key: &str) -> Result<f64, Value> {
    obj.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| error("invalid_argument", &format!("`{key}` must be a number")))
}

fn optional_f64(obj: &Map<String, Value>, key: &str) -> Result<Option<f64>, Value> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_f64().map(Some).ok_or_else(|| {
            error(
                "invalid_argument",
                &format!("`{key}` must be a number or null"),
            )
        }),
    }
}

fn optional_string<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, Value> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(error(
            "invalid_argument",
            &format!("`{key}` must be a string or null"),
        )),
    }
}

fn time_zone(obj: &Map<String, Value>) -> Result<TimeZone, Value> {
    let name = arg_str(obj, "timeZone")?;
    TimeZone::parse(name).map_err(|e| error("unsupported_time_zone", &e.to_string()))
}

fn time_error(error_value: crate::time::TimeError) -> Value {
    let code = match error_value {
        crate::time::TimeError::UnsupportedZone(_) => "unsupported_time_zone",
        crate::time::TimeError::UnsupportedYear { .. } => "unsupported_local_year",
        crate::time::TimeError::OutOfRange => "out_of_range",
    };
    error(code, &error_value.to_string())
}

fn json_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0 && !v.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn frame_from(obj: &Map<String, Value>, key: &str) -> Result<Frame, Value> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(Frame::default()),
        Some(value @ Value::Object(_)) => Ok(Frame::from_json(value)),
        Some(_) => Err(error(
            "invalid_argument",
            &format!("`{key}` must be a frame object or null"),
        )),
    }
}

fn check_frame_branch(value: Option<&Value>, name: &str) -> Result<(), Value> {
    if let Some(value) = value {
        if json_truthy(value) && !value.is_object() {
            return Err(error(
                "unsupported_frame_shape",
                &format!("`{name}` is truthy but not a frame object; the original would return it unchanged"),
            ));
        }
    }
    Ok(())
}

fn select_frame_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let tf = arg_str(obj, "tf")?;
    let Some(payload) = obj.get("payload") else {
        return Ok(json!({"source": null}));
    };
    if payload.is_null() || !json_truthy(payload) {
        return Ok(json!({"source": null}));
    }
    let Some(payload_obj) = payload.as_object() else {
        return Err(error(
            "unsupported_frame_shape",
            "`payload` is truthy but not an object",
        ));
    };
    check_frame_branch(payload_obj.get("weekly"), "weekly")?;
    check_frame_branch(payload_obj.get("monthly"), "monthly")?;
    check_frame_branch(payload_obj.get("h4"), "h4")?;
    let intraday = match obj.get("intraday") {
        None | Some(Value::Null) => None,
        Some(value) if !json_truthy(value) => None,
        Some(value @ Value::Object(_)) => Some(Frame::from_json(value)),
        Some(_) => {
            return Err(error(
                "unsupported_frame_shape",
                "`intraday` is truthy but not a frame object",
            ));
        }
    };
    let payload_frame = Frame::from_json(payload);
    match select_frame(Some(&payload_frame), tf, intraday.as_ref()) {
        Some((_, source)) => Ok(json!({"source": source.as_str()})),
        None => Ok(json!({"source": null})),
    }
}

fn valid_frame_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    match obj.get("frame") {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(value) if !json_truthy(value) => Ok(value.clone()),
        Some(value) => {
            let frame = if value.is_object() {
                Frame::from_json(value)
            } else {
                Frame::default()
            };
            Ok(json!(valid_frame(&frame)))
        }
    }
}

fn bar_date_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let zone = time_zone(obj)?;
    let time = BarTime::from_json(obj.get("time"));
    match bar_date_val(zone, &time) {
        Ok(Some(epoch_ms)) => Ok(json!({"valid": true, "epochMs": epoch_ms})),
        Ok(None) => Ok(json!({"valid": false})),
        Err(e) => Err(time_error(e)),
    }
}

fn range_start_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let zone = time_zone(obj)?;
    let frame = frame_from(obj, "frame")?;
    let preset = optional_string(obj, "preset")?;
    match range_start_idx(zone, &frame, preset) {
        Ok(result) => Ok(serde_json::to_value(result)
            .map_err(|e| error("internal_serialization", &e.to_string()))?),
        Err(e) => Err(time_error(e)),
    }
}

fn obs_transitions_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let markers = obj
        .get("markers")
        .and_then(Value::as_array)
        .ok_or_else(|| error("invalid_argument", "`markers` must be an array"))?;
    serde_json::to_value(obs_transitions(markers))
        .map_err(|e| error("internal_serialization", &e.to_string()))
}

fn selected_index(obj: &Map<String, Value>) -> Result<Option<usize>, Value> {
    match obj.get("selectedIndex") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => {
            let value = n
                .as_i64()
                .ok_or_else(|| error("invalid_argument", "`selectedIndex` must be an integer"))?;
            if value < 0 {
                Ok(None)
            } else {
                Ok(Some(value as usize))
            }
        }
        Some(_) => Err(error(
            "invalid_argument",
            "`selectedIndex` must be an integer or null",
        )),
    }
}

fn pick_obs_labels_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let markers = obj
        .get("markers")
        .and_then(Value::as_array)
        .ok_or_else(|| error("invalid_argument", "`markers` must be an array"))?;
    let selected = selected_index(obj)?;
    serde_json::to_value(pick_obs_labels(markers, selected))
        .map_err(|e| error("internal_serialization", &e.to_string()))
}

fn bidx_of_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let frame = frame_from(obj, "frame")?;
    let time = BarTime::from_json(obj.get("time"));
    Ok(json!({"index": bidx_of(&frame, &time)}))
}

fn parse_coordinates(obj: &Map<String, Value>, count: usize) -> Result<Vec<Option<f64>>, Value> {
    let values = obj
        .get("coordinates")
        .and_then(Value::as_array)
        .ok_or_else(|| error("invalid_argument", "`coordinates` must be an array"))?;
    if values.len() != count {
        return Err(error(
            "coordinate_count_mismatch",
            &format!(
                "coordinate count {} does not match marker count {count}",
                values.len()
            ),
        ));
    }
    values
        .iter()
        .map(|value| match value {
            Value::Null => Ok(None),
            Value::Number(n) => Ok(n.as_f64().filter(|v| v.is_finite())),
            _ => Err(error(
                "invalid_argument",
                "every coordinate must be a finite number or null",
            )),
        })
        .collect()
}

fn parse_text_widths(obj: &Map<String, Value>) -> Result<BTreeMap<String, f64>, Value> {
    let mut widths = BTreeMap::new();
    if let Some(value) = obj.get("textWidths") {
        let map = value
            .as_object()
            .ok_or_else(|| error("invalid_argument", "`textWidths` must be an object"))?;
        for (text, width) in map {
            let width = width.as_f64().filter(|v| v.is_finite()).ok_or_else(|| {
                error(
                    "invalid_argument",
                    "every text width must be a finite number",
                )
            })?;
            widths.insert(text.clone(), width);
        }
    }
    Ok(widths)
}

fn layout_box_json(item: &LayoutBox) -> Value {
    let mut map = Map::new();
    if item.lane != BarTime::Missing {
        map.insert("lane".to_string(), item.lane.to_json());
    }
    map.insert("left".to_string(), json!(item.left));
    map.insert("right".to_string(), json!(item.right));
    if item.time != BarTime::Missing {
        map.insert("time".to_string(), item.time.to_json());
    }
    Value::Object(map)
}

fn layout_icon_json(icon: &LayoutIcon) -> Value {
    let mut map = Map::new();
    if icon.lane != BarTime::Missing {
        map.insert("lane".to_string(), icon.lane.to_json());
    }
    map.insert("x".to_string(), json!(icon.x));
    Value::Object(map)
}

fn layout_result_json(result: &LayoutResult) -> Value {
    json!({
        "markers": result.markers.iter().map(Marker::to_json).collect::<Vec<_>>(),
        "boxes": result.boxes.iter().map(layout_box_json).collect::<Vec<_>>(),
        "icons": result.icons.iter().map(layout_icon_json).collect::<Vec<_>>(),
    })
}

fn arrange_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let marker_values = obj
        .get("markers")
        .and_then(Value::as_array)
        .ok_or_else(|| error("invalid_argument", "`markers` must be an array"))?;
    let markers = marker_values
        .iter()
        .map(Marker::from_json)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| error("invalid_marker", &e.to_string()))?;
    let width = arg_f64(obj, "width")?;
    let selected_time = obj
        .get("selectedTime")
        .map(|value| BarTime::from_json(Some(value)));
    let coordinates = parse_coordinates(obj, markers.len())?;
    let widths = parse_text_widths(obj)?;
    for marker in &markers {
        if let Some(text) = marker.text.as_ref().filter(|text| !text.is_empty()) {
            if !widths.contains_key(text) {
                return Err(error(
                    "missing_measurement",
                    &format!("no text width was supplied for {text:?}"),
                ));
            }
        }
    }
    let result = arrange(
        &markers,
        width,
        selected_time.as_ref(),
        &coordinates,
        |text| widths.get(text).copied().unwrap_or(f64::NAN),
    )
    .map_err(|e| error("layout_error", &e.to_string()))?;
    Ok(layout_result_json(&result))
}

fn parse_logical_range(value: Option<&Value>) -> Result<Option<LogicalRange>, Value> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let obj = value
                .as_object()
                .ok_or_else(|| error("invalid_argument", "range must be an object or null"))?;
            let from = obj
                .get("from")
                .and_then(Value::as_f64)
                .ok_or_else(|| error("invalid_argument", "range.from must be a number"))?;
            let to = obj
                .get("to")
                .and_then(Value::as_f64)
                .ok_or_else(|| error("invalid_argument", "range.to must be a number"))?;
            Ok(Some(LogicalRange { from, to }))
        }
    }
}

fn interaction_candles(obj: &Map<String, Value>) -> Result<Option<Vec<BarTime>>, Value> {
    let Some(frame) = obj.get("frame") else {
        return Ok(None);
    };
    if frame.is_null() {
        return Ok(None);
    }
    let frame = frame
        .as_object()
        .ok_or_else(|| error("invalid_argument", "`frame` must be an object or null"))?;
    let Some(candles) = frame.get("candles") else {
        return Ok(Some(Vec::new()));
    };
    let candles = candles
        .as_array()
        .ok_or_else(|| error("invalid_argument", "`frame.candles` must be an array"))?;
    let mut times = Vec::with_capacity(candles.len());
    for candle in candles {
        let candle = candle
            .as_object()
            .ok_or_else(|| error("invalid_candle", "every candle must be an object"))?;
        times.push(BarTime::from_json(candle.get("time")));
    }
    Ok(Some(times))
}

fn effect_list(effects: Vec<Effect>) -> Result<Value, Value> {
    serde_json::to_value(effects).map_err(|e| error("internal_serialization", &e.to_string()))
}

fn interaction_result(obj: &Map<String, Value>) -> Result<Value, Value> {
    let times = interaction_candles(obj)?;
    let mut state = ChartInteraction::new("3M");
    if let Some(initial) = obj.get("initial") {
        let initial = initial
            .as_object()
            .ok_or_else(|| error("invalid_argument", "`initial` must be an object"))?;
        if let Some(time) = initial.get("selectedAsOf") {
            state.set_selected_as_of(BarTime::from_json(Some(time)));
        }
        if let Some(preset) = initial.get("preset") {
            let preset = preset
                .as_str()
                .ok_or_else(|| error("invalid_argument", "`preset` must be a string"))?;
            state = ChartInteraction::new(preset);
            if let Some(time) = initial.get("selectedAsOf") {
                state.set_selected_as_of(BarTime::from_json(Some(time)));
            }
        }
        if let Some(prog) = initial.get("progUntil") {
            let prog = prog
                .as_f64()
                .ok_or_else(|| error("invalid_argument", "`progUntil` must be a number"))?;
            state.set_prog_until(prog);
        }
        if let Some(pending) = initial.get("markerRafPending") {
            let pending = pending
                .as_bool()
                .ok_or_else(|| error("invalid_argument", "`markerRafPending` must be a boolean"))?;
            state.set_marker_raf_pending(pending);
        }
        if let Some(dragged) = initial.get("dragged") {
            let dragged = dragged
                .as_bool()
                .ok_or_else(|| error("invalid_argument", "`dragged` must be a boolean"))?;
            state.set_dragged(dragged);
        }
    }
    let events = obj
        .get("events")
        .and_then(Value::as_array)
        .ok_or_else(|| error("invalid_argument", "`events` must be an array"))?;
    let mut transitions = Vec::with_capacity(events.len());
    for (event_index, event) in events.iter().enumerate() {
        let event_obj = event.as_object().ok_or_else(|| {
            error(
                "invalid_argument",
                &format!("event {event_index} must be an object"),
            )
        })?;
        let kind = arg_str(event_obj, "type")?;
        let mut zoom_range = None;
        let effects = match kind {
            "pointerDown" => {
                state.pointer_down(arg_f64(event_obj, "x")?, arg_f64(event_obj, "y")?);
                Vec::new()
            }
            "pointerMove" => {
                state.pointer_move(arg_f64(event_obj, "x")?, arg_f64(event_obj, "y")?);
                Vec::new()
            }
            "pointerUp" => {
                state.pointer_up();
                Vec::new()
            }
            "pointerCancel" => {
                state.pointer_cancel();
                Vec::new()
            }
            "click" => {
                let time = event_obj
                    .get("time")
                    .map(|value| BarTime::from_json(Some(value)));
                state.click(times.as_deref(), time.as_ref())
            }
            "crosshair" => {
                let time = event_obj
                    .get("time")
                    .map(|value| BarTime::from_json(Some(value)));
                state.crosshair(times.as_deref(), time.as_ref())
            }
            "key" => {
                let key = arg_str(event_obj, "key")?;
                state.key(times.as_deref(), key)
            }
            "zoom" => {
                let factor = arg_f64(event_obj, "factor")?;
                let range = parse_logical_range(event_obj.get("range"))?;
                match ChartInteraction::zoom(factor, range) {
                    Some(range) => {
                        zoom_range = Some(range);
                        vec![Effect::SetLogicalRange { range }]
                    }
                    None => Vec::new(),
                }
            }
            "resize" => {
                let now = optional_f64(event_obj, "now")?.unwrap_or(0.0);
                let width = arg_f64(event_obj, "width")?;
                let height = arg_f64(event_obj, "height")?;
                let range = parse_logical_range(event_obj.get("range"))?;
                state.resize(now, width, height, range)
            }
            "visibleTimeRangeChange" => {
                let now = optional_f64(event_obj, "now")?.unwrap_or(0.0);
                let has_candles = match event_obj.get("hasCandles") {
                    Some(value) => value.as_bool().ok_or_else(|| {
                        error("invalid_argument", "`hasCandles` must be a boolean")
                    })?,
                    None => times.as_ref().is_some_and(|times| !times.is_empty()),
                };
                state.visible_time_range_changed(now, has_candles)
            }
            "visibleLogicalRangeChange" => state.visible_logical_range_changed(),
            "sizeChange" => state.size_changed(),
            "flushMarkers" => state.flush_markers(),
            "applyPresetRange" => {
                let now = optional_f64(event_obj, "now")?.unwrap_or(0.0);
                let zone = time_zone(event_obj)?;
                state
                    .apply_preset_range(zone, times.as_deref(), now)
                    .map_err(time_error)?
            }
            other => {
                return Err(error(
                    "unknown_event",
                    &format!("unknown interaction event `{other}`"),
                ));
            }
        };
        let mut transition = Map::new();
        transition.insert("event".to_string(), event.clone());
        transition.insert(
            "effects".to_string(),
            effect_list(effects).map_err(|_| error("internal_serialization", "effects"))?,
        );
        transition.insert(
            "state".to_string(),
            serde_json::to_value(state.snapshot())
                .map_err(|e| error("internal_serialization", &e.to_string()))?,
        );
        if let Some(range) = zoom_range {
            transition.insert(
                "zoomRange".to_string(),
                serde_json::to_value(range)
                    .map_err(|e| error("internal_serialization", &e.to_string()))?,
            );
        }
        transitions.push(Value::Object(transition));
    }
    Ok(json!({
        "transitions": transitions,
        "finalState": serde_json::to_value(state.snapshot())
            .map_err(|e| error("internal_serialization", &e.to_string()))?,
    }))
}

fn capabilities() -> Value {
    json!({
        "protocol": PROTOCOL_VERSION,
        "crate": CRATE_NAME,
        "version": env!("CARGO_PKG_VERSION"),
        "timeZones": TimeZone::ALL.iter().map(|zone| zone.name()).collect::<Vec<_>>(),
        "supportedLocalYears": {
            "UTC": "1..=9999",
            "Asia/Seoul": "1962..=2100 (1987/1988 DST modelled)",
            "America/New_York": "1967..=2100 (US federal DST rules)",
        },
        "units": [
            "metaKey", "validFrame", "selectFrame", "barDateVal", "latestTime",
            "rangeStartIdx", "obsTransitions", "pickObsLabels", "bidxOf",
            "arrange", "interaction"
        ],
        "nonGoals": [
            "DOM, canvas, requestAnimationFrame, ResizeObserver, ChartTheme, LightweightCharts",
            "price formatting, OHLC readout strings, observation model judgment",
            "network and quote-provider access"
        ]
    })
}

pub fn dispatch_value(input: &Value) -> Value {
    let Some(obj) = input.as_object() else {
        return error("invalid_argument", "top-level value must be an object");
    };
    let Some(op) = obj.get("op").and_then(Value::as_str) else {
        return error("invalid_argument", "`op` must be a string");
    };
    let result = match op {
        "capabilities" => Ok(capabilities()),
        "metaKey" => arg_str(obj, "symbol")
            .and_then(|symbol| arg_str(obj, "tf").map(|tf| meta_key(symbol, tf)))
            .map(Value::String),
        "validFrame" => valid_frame_result(obj),
        "selectFrame" => select_frame_result(obj),
        "barDateVal" => bar_date_result(obj),
        "latestTime" => frame_from(obj, "frame").map(|frame| frame.latest_time().to_json()),
        "rangeStartIdx" => range_start_result(obj),
        "obsTransitions" => obs_transitions_result(obj),
        "pickObsLabels" => pick_obs_labels_result(obj),
        "bidxOf" => bidx_of_result(obj),
        "arrange" => arrange_result(obj),
        "interaction" => interaction_result(obj),
        other => Err(error("unknown_op", &format!("unknown op `{other}`"))),
    };
    match result {
        Ok(value) => ok(value),
        Err(error_value) => error_value,
    }
}

/// Capability advert for the loader; useful in build scripts.
pub fn capabilities_json() -> String {
    ok(capabilities()).to_string()
}
